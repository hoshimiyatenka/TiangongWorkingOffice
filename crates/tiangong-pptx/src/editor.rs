// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Fidelity editing of an imported presentation.
//!
//! [`PptxEditor`] wraps an [`ImportedPptx`] and applies edits as byte-range
//! patches to the original parts. Saving builds a new package that contains the
//! source package's entries: every part the editor did not rewrite is copied
//! with `raw_copy_file`, so it stays byte-identical (including its UTF-8 BOM,
//! compression method, timestamp and permissions), and a changed part keeps its
//! original compression method and metadata while only the patched bytes differ.
//!
//! # Scope
//!
//! This tranche edits:
//!
//! - text inside the `<a:t>` elements of a shape's text body;
//! - the position, size and rotation of a top-level shape;
//! - the slide list: delete, reorder and duplicate;
//! - the bytes of a media part a picture already references.
//!
//! Charts, SmartArt, OLE objects, tables, connectors, group transforms,
//! animations, transitions, notes, masters, layouts and themes are preserved
//! byte-for-byte and are reported as read-only. An edit that targets them is
//! refused with [`PptxEditError::Unsupported`] instead of being approximated.
//!
//! # Part policy
//!
//! Only these parts are ever rewritten: the presentation part, its relationship
//! part, `[Content_Types].xml`, slide parts, duplicated slide parts and their
//! relationship parts, and replaced media parts. Everything else, including
//! every master, layout, theme and notes part, is copied unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Seek, Write};
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::atomic::write_atomic;
use crate::edit_error::PptxEditError;
use crate::error::PptxWarning;
use crate::import::{ImportedPptx, import_pptx, import_pptx_file};
use crate::limits;
use crate::model::{Emu, Point, Size, TargetMode};
use crate::package::{
    CONTENT_TYPES_PART, Relationship, open_archive, parse_content_types, parse_relationships,
    relationship_type_suffix, relationships_part_name, resolve_part_target,
    validate_archive_budget,
};
use crate::raw::{
    Patch, RawDocument, RawElement, apply_patches, escape_text, is_xml_text, parse_document,
};
use crate::xml::parse_tree;

/// Relationship type suffix of a slide relationship.
const SLIDE_RELATIONSHIP: &str = "slide";
/// Transitional slide relationship type, used when a package has no existing
/// slide relationship to copy the URI from.
const TRANSITIONAL_SLIDE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
/// The first numeric slide id a new slide gets when the package declares none.
const FIRST_SLIDE_ID: u32 = 256;

/// A partial edit of a shape transform.
///
/// Only the fields that are set are written; everything else in `a:xfrm` is
/// copied unchanged. Offsets and extents are slide coordinates in EMU for a
/// top-level shape, and `rotation` is in 1/60000 of a degree, exactly as
/// DrawingML stores it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShapeGeometryEdit {
    offset: Option<Point>,
    extent: Option<Size>,
    rotation: Option<i32>,
}

impl ShapeGeometryEdit {
    /// Creates an edit that changes nothing.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            offset: None,
            extent: None,
            rotation: None,
        }
    }

    /// Sets the shape position (`a:off/@x`, `a:off/@y`).
    #[must_use]
    pub const fn with_offset(mut self, offset: Point) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Sets the shape size (`a:ext/@cx`, `a:ext/@cy`).
    #[must_use]
    pub const fn with_extent(mut self, extent: Size) -> Self {
        self.extent = Some(extent);
        self
    }

    /// Sets the shape rotation in 1/60000 of a degree.
    #[must_use]
    pub const fn with_rotation(mut self, rotation: i32) -> Self {
        self.rotation = Some(rotation);
        self
    }

    /// Returns the requested offset.
    #[must_use]
    pub const fn offset(&self) -> Option<Point> {
        self.offset
    }

    /// Returns the requested extent.
    #[must_use]
    pub const fn extent(&self) -> Option<Size> {
        self.extent
    }

    /// Returns the requested rotation.
    #[must_use]
    pub const fn rotation(&self) -> Option<i32> {
        self.rotation
    }

    /// Returns whether the edit changes nothing.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.offset.is_none() && self.extent.is_none() && self.rotation.is_none()
    }
}

/// Whether a shape can be edited by this tranche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShapeEditability {
    /// The shape accepts the edits this tranche offers for its kind.
    Editable,
    /// The shape is preserved read-only; `reason` names the structure.
    ReadOnly {
        /// Why the shape is read-only.
        reason: String,
    },
}

impl ShapeEditability {
    /// Returns whether the shape is editable.
    #[must_use]
    pub fn is_editable(&self) -> bool {
        matches!(self, Self::Editable)
    }
}

/// One slide of the current presentation order.
#[derive(Debug, Clone)]
struct SlideEntry {
    part: String,
    relationship_id: String,
}

/// The current bytes of one XML part.
#[derive(Debug, Clone)]
struct EditablePart {
    xml: Vec<u8>,
    bom: bool,
    dirty: bool,
}

impl EditablePart {
    fn render(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.xml.len() + 3);
        if self.bom {
            bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        bytes.extend_from_slice(&self.xml);
        bytes
    }
}

/// An editable presentation built over an imported package.
///
/// The editor keeps the import (and therefore the original package snapshot and
/// its warnings) plus the current XML of every part it touched. Lookups use the
/// current slide order, so [`PptxEditor::slide_count`],
/// [`PptxEditor::slide_part`] and [`PptxEditor::shape_ids`] always describe the
/// state the next save would write.
#[derive(Debug, Clone)]
pub struct PptxEditor {
    source: ImportedPptx,
    presentation_part: String,
    presentation_rels_part: String,
    slides: Vec<SlideEntry>,
    parts: BTreeMap<String, EditablePart>,
    added_parts: BTreeSet<String>,
    removed_parts: BTreeSet<String>,
    media_parts: BTreeMap<String, Vec<u8>>,
    part_names: BTreeSet<String>,
    warnings: Vec<PptxWarning>,
}

impl PptxEditor {
    /// Opens an imported presentation for editing.
    ///
    /// The import is validated again at the package level (entry budget,
    /// content types, presentation relationships) so an editor is never built on
    /// a container the writer would refuse to reproduce.
    pub fn open(imported: ImportedPptx) -> Result<Self, PptxEditError> {
        let presentation_part = imported.presentation().main_part().to_owned();
        let presentation_rels_part = relationships_part_name(&presentation_part);
        let (part_names, presentation, presentation_rels, content_types) = {
            let mut archive = open_archive(imported.package())?;
            validate_archive_budget(&mut archive)?;
            let part_names = archive
                .file_names()
                .map(|name| name.map(|name| name.into_owned()))
                .collect::<Result<BTreeSet<_>, _>>()
                .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?;
            let presentation =
                read_editable_part(&mut archive, &presentation_part, limits::PRESENTATION_BYTES)?;
            let presentation_rels = read_editable_part(
                &mut archive,
                &presentation_rels_part,
                limits::RELATIONSHIPS_BYTES,
            )?;
            let content_types = read_editable_part(
                &mut archive,
                CONTENT_TYPES_PART,
                limits::CONTENT_TYPES_BYTES,
            )?;
            (part_names, presentation, presentation_rels, content_types)
        };

        let slides = read_slide_entries(
            &presentation_part,
            &presentation.xml,
            &presentation_rels_part,
            &presentation_rels.xml,
            &imported,
        )?;

        let mut parts = BTreeMap::new();
        parts.insert(presentation_part.clone(), presentation);
        parts.insert(presentation_rels_part.clone(), presentation_rels);
        parts.insert(CONTENT_TYPES_PART.to_owned(), content_types);

        let mut warnings = imported.warnings().to_vec();
        warnings.push(PptxWarning::new(
            "editing is limited to shape text, shape geometry, the slide list and picture bytes; charts, SmartArt, OLE objects, tables, connectors, group transforms, animations, transitions, notes, masters, layouts and themes are preserved read-only",
        ));

        Ok(Self {
            source: imported,
            presentation_part,
            presentation_rels_part,
            slides,
            parts,
            added_parts: BTreeSet::new(),
            removed_parts: BTreeSet::new(),
            media_parts: BTreeMap::new(),
            part_names,
            warnings,
        })
    }

    /// Imports a package from any reader and opens it for editing.
    pub fn open_package<R: Read + Seek>(reader: R) -> Result<Self, PptxEditError> {
        Self::open(import_pptx(reader)?)
    }

    /// Imports a package from a file and opens it for editing.
    pub fn open_file(path: impl AsRef<Path>) -> Result<Self, PptxEditError> {
        Self::open(import_pptx_file(path)?)
    }

    /// Returns the import the editor was built from.
    #[must_use]
    pub fn source(&self) -> &ImportedPptx {
        &self.source
    }

    /// Returns the import warnings plus the editor's read-only scope notice.
    #[must_use]
    pub fn warnings(&self) -> &[PptxWarning] {
        &self.warnings
    }

    /// Returns the number of slides in the current order.
    #[must_use]
    pub fn slide_count(&self) -> usize {
        self.slides.len()
    }

    /// Returns the package part of the slide at a zero-based index.
    #[must_use]
    pub fn slide_part(&self, index: usize) -> Option<&str> {
        self.slides.get(index).map(|slide| slide.part.as_str())
    }

    /// Returns the shape ids of a slide in document order.
    ///
    /// Group children are included; their ids are unique within the slide, as
    /// PresentationML requires.
    pub fn shape_ids(&self, slide_index: usize) -> Result<Vec<String>, PptxEditError> {
        let (_, xml) = self.current_slide_xml(slide_index)?;
        let document = parse_document(self.slide_part_ref(slide_index)?, &xml)?;
        Ok(document
            .collect_shapes()
            .iter()
            .filter_map(|shape| {
                shape
                    .first_descendant("cNvPr")
                    .and_then(|properties| properties.attribute("id"))
                    .map(str::to_owned)
            })
            .collect())
    }

    /// Returns whether a shape can carry the edits this tranche offers.
    pub fn shape_editability(
        &self,
        slide_index: usize,
        shape_id: &str,
    ) -> Result<ShapeEditability, PptxEditError> {
        let (part, xml) = self.current_slide_xml(slide_index)?;
        let document = parse_document(&part, &xml)?;
        let path =
            document
                .find_shape_path(shape_id)
                .ok_or_else(|| PptxEditError::ShapeNotFound {
                    slide_index,
                    shape_id: shape_id.to_owned(),
                })?;
        let shape = *path.last().ok_or_else(|| PptxEditError::ShapeNotFound {
            slide_index,
            shape_id: shape_id.to_owned(),
        })?;
        Ok(match classify_shape(shape) {
            ShapeClass::AutoShape | ShapeClass::Picture => ShapeEditability::Editable,
            ShapeClass::Group => ShapeEditability::ReadOnly {
                reason: "group shapes are read-only; edit their children by id".to_owned(),
            },
            ShapeClass::GraphicFrame => ShapeEditability::ReadOnly {
                reason: format!(
                    "the {} graphic frame is preserved read-only",
                    graphic_frame_label(shape)
                ),
            },
            ShapeClass::Other(element) => ShapeEditability::ReadOnly {
                reason: format!("the shape element <{element}> is preserved read-only"),
            },
        })
    }

    /// Replaces every occurrence of `search` in the text of one shape.
    ///
    /// Only text inside `<a:t>` elements of the shape's own text body is
    /// touched, so run properties, paragraph properties, fields and every other
    /// byte of the slide stay as they were. An occurrence that spans two runs or
    /// two text nodes is not replaced and not merged: the policy is that a match
    /// must lie inside one `<a:t>`, which keeps run formatting predictable. The
    /// returned count is the number of occurrences replaced.
    ///
    /// Pictures, graphical frames, groups and unknown shapes are refused with
    /// [`PptxEditError::Unsupported`].
    pub fn replace_text_in_shape(
        &mut self,
        slide_index: usize,
        shape_id: &str,
        search: &str,
        replacement: &str,
    ) -> Result<usize, PptxEditError> {
        validate_replacement(search, replacement)?;
        let (part, xml) = self.current_slide_xml(slide_index)?;
        let document = parse_document(&part, &xml)?;
        let path =
            document
                .find_shape_path(shape_id)
                .ok_or_else(|| PptxEditError::ShapeNotFound {
                    slide_index,
                    shape_id: shape_id.to_owned(),
                })?;
        let shape = *path.last().ok_or_else(|| PptxEditError::ShapeNotFound {
            slide_index,
            shape_id: shape_id.to_owned(),
        })?;
        match classify_shape(shape) {
            ShapeClass::AutoShape => {}
            ShapeClass::Group => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a group; replace text in its child shapes by their own ids"
                    ),
                });
            }
            ShapeClass::Picture => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a picture; use replace_picture_image instead of text replacement"
                    ),
                });
            }
            ShapeClass::GraphicFrame => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a {} graphic frame; charts, tables, SmartArt and OLE objects are preserved read-only",
                        graphic_frame_label(shape)
                    ),
                });
            }
            ShapeClass::Other(element) => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a <{element}> element, which is preserved read-only"
                    ),
                });
            }
        }
        let (patches, count) =
            text_replacement_patches(&xml, RawDocument::text_nodes(shape), search, replacement);
        self.commit_slide_patches(&part, &xml, patches)?;
        Ok(count)
    }

    /// Replaces every occurrence in the text shapes of one slide.
    ///
    /// The same single-`<a:t>` policy as [`PptxEditor::replace_text_in_shape`]
    /// applies. Non-text shapes are skipped, not refused, because a slide-wide
    /// replacement is expected to walk the whole slide. The returned count is
    /// the number of occurrences replaced.
    pub fn replace_text_in_slide(
        &mut self,
        slide_index: usize,
        search: &str,
        replacement: &str,
    ) -> Result<usize, PptxEditError> {
        validate_replacement(search, replacement)?;
        let (part, xml) = self.current_slide_xml(slide_index)?;
        let document = parse_document(&part, &xml)?;
        let mut patches = Vec::new();
        let mut count = 0_usize;
        for shape in document.collect_shapes() {
            if !matches!(classify_shape(shape), ShapeClass::AutoShape) {
                continue;
            }
            let (mut shape_patches, shape_count) =
                text_replacement_patches(&xml, RawDocument::text_nodes(shape), search, replacement);
            patches.append(&mut shape_patches);
            count += shape_count;
        }
        self.commit_slide_patches(&part, &xml, patches)?;
        Ok(count)
    }

    /// Replaces every occurrence in every slide of the presentation.
    pub fn replace_text_in_presentation(
        &mut self,
        search: &str,
        replacement: &str,
    ) -> Result<usize, PptxEditError> {
        validate_replacement(search, replacement)?;
        let mut count = 0_usize;
        for index in 0..self.slides.len() {
            count += self.replace_text_in_slide(index, search, replacement)?;
        }
        Ok(count)
    }

    /// Changes the position, size and/or rotation of a top-level shape.
    ///
    /// Only the `a:off`, `a:ext` and `a:xfrm` attribute values are rewritten;
    /// the rest of the shape, the slide and every other part are copied
    /// unchanged. A shape whose transform element or one of its members is
    /// absent is refused, because inventing geometry would silently move it.
    ///
    /// A shape inside a group is refused with
    /// [`PptxEditError::GroupChildGeometry`]: its coordinates are in the group's
    /// `a:chOff`/`a:chExt` space, not in slide EMU.
    pub fn edit_shape_geometry(
        &mut self,
        slide_index: usize,
        shape_id: &str,
        edit: ShapeGeometryEdit,
    ) -> Result<(), PptxEditError> {
        if edit.is_empty() {
            return Ok(());
        }
        let (part, xml) = self.current_slide_xml(slide_index)?;
        let document = parse_document(&part, &xml)?;
        let path =
            document
                .find_shape_path(shape_id)
                .ok_or_else(|| PptxEditError::ShapeNotFound {
                    slide_index,
                    shape_id: shape_id.to_owned(),
                })?;
        if path[..path.len().saturating_sub(1)]
            .iter()
            .any(|ancestor| ancestor.local() == "grpSp")
        {
            return Err(PptxEditError::GroupChildGeometry {
                slide_index,
                shape_id: shape_id.to_owned(),
            });
        }
        let shape = *path.last().ok_or_else(|| PptxEditError::ShapeNotFound {
            slide_index,
            shape_id: shape_id.to_owned(),
        })?;
        match classify_shape(shape) {
            ShapeClass::AutoShape | ShapeClass::Picture => {}
            ShapeClass::Group => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a group; a group transform also declares its child coordinate space, which this tranche does not edit"
                    ),
                });
            }
            ShapeClass::GraphicFrame => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a {} graphic frame, which is preserved read-only",
                        graphic_frame_label(shape)
                    ),
                });
            }
            ShapeClass::Other(element) => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a <{element}> element, which is preserved read-only"
                    ),
                });
            }
        }
        let transform = transform_element(shape).ok_or_else(|| PptxEditError::Unsupported {
            reason: format!(
                "slide {slide_index}: shape {shape_id:?} has no stored transform; placeholders legitimately inherit their geometry from the layout"
            ),
        })?;
        let mut patches = Vec::new();
        if let Some(offset) = edit.offset() {
            let element = transform.child("off").ok_or_else(|| PptxEditError::Unsupported {
                reason: format!(
                    "slide {slide_index}: shape {shape_id:?} declares no a:off; the position is inherited and cannot be replaced safely"
                ),
            })?;
            push_emu_attribute(&mut patches, element, "x", offset.x())?;
            push_emu_attribute(&mut patches, element, "y", offset.y())?;
        }
        if let Some(extent) = edit.extent() {
            if extent.width().value() < 0 || extent.height().value() < 0 {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} would get the negative extent {} x {}",
                        extent.width().value(),
                        extent.height().value()
                    ),
                });
            }
            let element = transform.child("ext").ok_or_else(|| PptxEditError::Unsupported {
                reason: format!(
                    "slide {slide_index}: shape {shape_id:?} declares no a:ext; the size is inherited and cannot be replaced safely"
                ),
            })?;
            push_emu_attribute(&mut patches, element, "cx", extent.width())?;
            push_emu_attribute(&mut patches, element, "cy", extent.height())?;
        }
        if let Some(rotation) = edit.rotation() {
            match transform.attribute_range("rot") {
                Some((start, end)) => patches.push(Patch::replace(
                    start,
                    end,
                    rotation.to_string().into_bytes(),
                )),
                None => {
                    let insert_at = if transform.is_self_closing() {
                        transform.open_end().saturating_sub(2)
                    } else {
                        transform.open_end().saturating_sub(1)
                    };
                    patches.push(Patch::insert(
                        insert_at,
                        format!(" rot=\"{rotation}\"").into_bytes(),
                    ));
                }
            }
        }
        self.commit_slide_patches(&part, &xml, patches)
    }

    /// Moves a top-level shape to a slide offset.
    pub fn set_shape_position(
        &mut self,
        slide_index: usize,
        shape_id: &str,
        offset: Point,
    ) -> Result<(), PptxEditError> {
        self.edit_shape_geometry(
            slide_index,
            shape_id,
            ShapeGeometryEdit::new().with_offset(offset),
        )
    }

    /// Resizes a top-level shape.
    pub fn set_shape_size(
        &mut self,
        slide_index: usize,
        shape_id: &str,
        extent: Size,
    ) -> Result<(), PptxEditError> {
        self.edit_shape_geometry(
            slide_index,
            shape_id,
            ShapeGeometryEdit::new().with_extent(extent),
        )
    }

    /// Rotates a top-level shape by a value in 1/60000 of a degree.
    pub fn set_shape_rotation(
        &mut self,
        slide_index: usize,
        shape_id: &str,
        rotation: i32,
    ) -> Result<(), PptxEditError> {
        self.edit_shape_geometry(
            slide_index,
            shape_id,
            ShapeGeometryEdit::new().with_rotation(rotation),
        )
    }

    /// Deletes a slide and every part that exists only for it.
    ///
    /// The `p:sldId` entry, the presentation relationship, the slide part, its
    /// relationship part, the notes part and its relationship part are removed,
    /// and their content-type overrides are dropped. The last slide cannot be
    /// deleted, and a slide that another relationship still targets is refused
    /// with [`PptxEditError::SlideReferenced`]. Media and other parts shared
    /// through the slide relationships are left in the package, because another
    /// slide may reference the same bytes; they stay byte-identical.
    pub fn delete_slide(&mut self, index: usize) -> Result<(), PptxEditError> {
        let slide_count = self.slides.len();
        if slide_count <= 1 {
            return Err(PptxEditError::CannotDeleteLastSlide);
        }
        let entry = self
            .slides
            .get(index)
            .cloned()
            .ok_or(PptxEditError::SlideOutOfRange { index, slide_count })?;
        self.ensure_slide_not_referenced(&entry.part)?;

        let mut removed = BTreeSet::new();
        removed.insert(entry.part.clone());
        removed.insert(relationships_part_name(&entry.part));
        for relationship in self.read_relationships(&relationships_part_name(&entry.part))? {
            if relationship.target_mode != TargetMode::Internal {
                continue;
            }
            if relationship_type_suffix(&relationship.relationship_type) == "notesSlide" {
                let notes_part = resolve_part_target(&entry.part, &relationship.target)?;
                removed.insert(relationships_part_name(&notes_part));
                removed.insert(notes_part);
            }
        }

        let presentation = self.current_part_xml(&self.presentation_part)?;
        let document = parse_document(&self.presentation_part, &presentation)?;
        let list =
            document
                .root()
                .child("sldIdLst")
                .ok_or_else(|| PptxEditError::InvalidPackage {
                    part: self.presentation_part.clone(),
                    reason: "the presentation declares no p:sldIdLst".to_owned(),
                })?;
        let target = list
            .children_named("sldId")
            .find(|slide| {
                slide.prefixed_attribute_local("id") == Some(entry.relationship_id.as_str())
            })
            .ok_or_else(|| PptxEditError::InvalidPackage {
                part: self.presentation_part.clone(),
                reason: format!(
                    "no p:sldId references the relationship {}",
                    entry.relationship_id
                ),
            })?;
        let new_presentation = apply_patches(
            &self.presentation_part,
            &presentation,
            vec![Patch::replace(target.start(), target.end(), Vec::new())],
        )?;
        validate_part(&self.presentation_part, &new_presentation)?;

        let presentation_rels = self.current_part_xml(&self.presentation_rels_part)?;
        let new_presentation_rels = remove_relationship(
            &self.presentation_rels_part,
            &presentation_rels,
            &entry.relationship_id,
        )?;

        let content_types = self.current_part_xml(CONTENT_TYPES_PART)?;
        let new_content_types = remove_content_type_overrides(&content_types, &removed)?;

        self.set_presentation_xml(new_presentation);
        self.set_presentation_rels_xml(new_presentation_rels);
        self.set_content_types_xml(new_content_types);
        for part in removed {
            self.removed_parts.insert(part.clone());
            self.parts.remove(&part);
            self.added_parts.remove(&part);
            self.media_parts.remove(&part);
        }
        self.slides.remove(index);
        Ok(())
    }

    /// Moves a slide to another position in the presentation order.
    ///
    /// Only the content of `p:sldIdLst` is rewritten: the `p:sldId` elements
    /// themselves are copied in their original spelling and their relative order
    /// is changed. The presentation relationships, the content types and every
    /// slide part stay byte-identical.
    pub fn move_slide(&mut self, from: usize, to: usize) -> Result<(), PptxEditError> {
        let slide_count = self.slides.len();
        for index in [from, to] {
            if index >= slide_count {
                return Err(PptxEditError::SlideOutOfRange { index, slide_count });
            }
        }
        if from == to {
            return Ok(());
        }
        let presentation = self.current_part_xml(&self.presentation_part)?;
        let document = parse_document(&self.presentation_part, &presentation)?;
        let list =
            document
                .root()
                .child("sldIdLst")
                .ok_or_else(|| PptxEditError::InvalidPackage {
                    part: self.presentation_part.clone(),
                    reason: "the presentation declares no p:sldIdLst".to_owned(),
                })?;
        let elements = list.children_named("sldId").collect::<Vec<_>>();
        if elements.len() != slide_count {
            return Err(PptxEditError::InvalidPackage {
                part: self.presentation_part.clone(),
                reason: format!(
                    "p:sldIdLst declares {} slides but the editor tracks {slide_count}",
                    elements.len()
                ),
            });
        }
        let mut order = (0..slide_count).collect::<Vec<_>>();
        let moved = order.remove(from);
        order.insert(to, moved);
        let mut content = Vec::new();
        for index in &order {
            let element = elements[*index];
            content.extend_from_slice(&presentation[element.start()..element.end()]);
        }
        let new_presentation = apply_patches(
            &self.presentation_part,
            &presentation,
            vec![Patch::replace(
                list.content_start(),
                list.content_end(),
                content,
            )],
        )?;
        validate_part(&self.presentation_part, &new_presentation)?;
        self.set_presentation_xml(new_presentation);

        let mut slides = std::mem::take(&mut self.slides);
        let entry = slides.remove(from);
        slides.insert(to, entry);
        self.slides = slides;
        Ok(())
    }

    /// Duplicates a slide, inserting the copy directly after the source.
    ///
    /// The copy gets a new part name (`ppt/slides/slideN.xml` in the source
    /// directory), a new numeric `p:sldId`, and a new presentation relationship
    /// id and new relationship ids, all allocated so they cannot collide. A
    /// content-type override resolves the copy like its source.
    ///
    /// The copied slide's relationship ids are renumbered inside the copy and
    /// every `r:embed`/`r:id`/`r:link` reference in the copied markup is
    /// remapped, so no id is shared between the two parts. The targets are
    /// unchanged, so the copy shares the source's layout, images and other
    /// parts. The notes-slide, comment and comment-author relationships are
    /// dropped from the copy, so two slides never edit the same notes or comment
    /// part. A blank slide or a new layout is not supported by this tranche;
    /// only an existing slide can be duplicated.
    pub fn duplicate_slide(&mut self, index: usize) -> Result<usize, PptxEditError> {
        let slide_count = self.slides.len();
        let entry = self
            .slides
            .get(index)
            .cloned()
            .ok_or(PptxEditError::SlideOutOfRange { index, slide_count })?;
        self.ensure_part(&entry.part, limits::SLIDE_BYTES)?;
        let source =
            self.parts
                .get(&entry.part)
                .cloned()
                .ok_or_else(|| PptxEditError::InvalidPackage {
                    part: entry.part.clone(),
                    reason: "the slide part was removed from the editor".to_owned(),
                })?;

        let new_part = self.allocate_slide_part(&entry.part);
        let new_rels_part = relationships_part_name(&new_part);
        let source_rels_part = relationships_part_name(&entry.part);
        let source_relationships = self.read_relationships(&source_rels_part)?;
        let mut kept_relationships = source_relationships
            .into_iter()
            .filter(|relationship| {
                !matches!(
                    relationship_type_suffix(&relationship.relationship_type),
                    "notesSlide" | "comments" | "commentAuthors"
                )
            })
            .collect::<Vec<_>>();
        let id_map = remap_relationship_ids(&mut kept_relationships);
        let copied_slide_xml = remap_slide_references(&entry.part, &source.xml, &id_map)?;

        let presentation_rels = self.current_part_xml(&self.presentation_rels_part)?;
        let new_relationship_id =
            allocate_relationship_id(&self.presentation_rels_part, &presentation_rels)?;
        let presentation = self.current_part_xml(&self.presentation_part)?;
        let new_slide_id = next_slide_id(&self.presentation_part, &presentation)?;
        let target = relative_part_target(&self.presentation_part, &new_part);
        let relationship_type = slide_relationship_type(&presentation_rels);

        let document = parse_document(&self.presentation_part, &presentation)?;
        let list =
            document
                .root()
                .child("sldIdLst")
                .ok_or_else(|| PptxEditError::InvalidPackage {
                    part: self.presentation_part.clone(),
                    reason: "the presentation declares no p:sldIdLst".to_owned(),
                })?;
        let source_slide = list
            .children_named("sldId")
            .find(|slide| {
                slide.prefixed_attribute_local("id") == Some(entry.relationship_id.as_str())
            })
            .ok_or_else(|| PptxEditError::InvalidPackage {
                part: self.presentation_part.clone(),
                reason: format!(
                    "no p:sldId references the relationship {}",
                    entry.relationship_id
                ),
            })?;
        let new_slide_element = rewrite_slide_id_element(
            &presentation,
            source_slide,
            new_slide_id,
            &new_relationship_id,
        )?;
        let new_presentation = apply_patches(
            &self.presentation_part,
            &presentation,
            vec![Patch::insert(source_slide.end(), new_slide_element)],
        )?;
        validate_part(&self.presentation_part, &new_presentation)?;

        let new_presentation_rels = add_relationship_element(
            &self.presentation_rels_part,
            &presentation_rels,
            &new_relationship_id,
            &relationship_type,
            &target,
        )?;

        let content_type =
            self.content_type_for(&entry.part)?
                .ok_or_else(|| PptxEditError::InvalidPackage {
                    part: CONTENT_TYPES_PART.to_owned(),
                    reason: format!(
                        "no content type resolves for the duplicated slide {}",
                        entry.part
                    ),
                })?;
        let content_types = self.current_part_xml(CONTENT_TYPES_PART)?;
        let new_content_types =
            add_content_type_override(&content_types, &new_part, &content_type)?;

        self.set_presentation_xml(new_presentation);
        self.set_presentation_rels_xml(new_presentation_rels);
        self.set_content_types_xml(new_content_types);

        self.parts.insert(
            new_part.clone(),
            EditablePart {
                xml: copied_slide_xml,
                bom: source.bom,
                dirty: true,
            },
        );
        self.added_parts.insert(new_part.clone());
        self.part_names.insert(new_part.clone());
        if !kept_relationships.is_empty() {
            let rels_xml = relationships_xml(&kept_relationships);
            self.parts.insert(
                new_rels_part.clone(),
                EditablePart {
                    xml: rels_xml,
                    bom: false,
                    dirty: true,
                },
            );
            self.added_parts.insert(new_rels_part.clone());
            self.part_names.insert(new_rels_part);
        }

        let slides = &mut self.slides;
        slides.insert(
            index + 1,
            SlideEntry {
                part: new_part,
                relationship_id: new_relationship_id,
            },
        );
        Ok(index + 1)
    }

    /// Replaces the bytes of the media part a picture references.
    ///
    /// The slide markup is not touched: the picture keeps its `r:embed`
    /// relationship, its drawing markup, geometry and effects, and only the
    /// media entry's bytes change. The caller must supply bytes of the same
    /// image format as the current part (the extension is part of the part name
    /// and of the content-type resolution), because this tranche does not decode
    /// or transcode images; the only validation is that the payload is not
    /// empty. Sharing between slides is preserved: replacing a media part
    /// updates every picture that references it.
    pub fn replace_picture_image(
        &mut self,
        slide_index: usize,
        shape_id: &str,
        bytes: &[u8],
    ) -> Result<(), PptxEditError> {
        if bytes.is_empty() {
            return Err(PptxEditError::InvalidImage {
                reason: "the replacement image has no bytes".to_owned(),
            });
        }
        let (part, xml) = self.current_slide_xml(slide_index)?;
        let document = parse_document(&part, &xml)?;
        let path =
            document
                .find_shape_path(shape_id)
                .ok_or_else(|| PptxEditError::ShapeNotFound {
                    slide_index,
                    shape_id: shape_id.to_owned(),
                })?;
        let shape = *path.last().ok_or_else(|| PptxEditError::ShapeNotFound {
            slide_index,
            shape_id: shape_id.to_owned(),
        })?;
        match classify_shape(shape) {
            ShapeClass::Picture => {}
            ShapeClass::Group => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a group; replace the image of its picture child by that picture's id"
                    ),
                });
            }
            ShapeClass::GraphicFrame => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a {} graphic frame, not a picture",
                        graphic_frame_label(shape)
                    ),
                });
            }
            ShapeClass::AutoShape => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a text or autoshape, not a picture"
                    ),
                });
            }
            ShapeClass::Other(element) => {
                return Err(PptxEditError::Unsupported {
                    reason: format!(
                        "slide {slide_index}: shape {shape_id:?} is a <{element}> element, which is preserved read-only"
                    ),
                });
            }
        }
        let blip = shape.first_descendant("blip").ok_or_else(|| PptxEditError::Unsupported {
            reason: format!(
                "slide {slide_index}: picture {shape_id:?} declares no a:blip, so it has no replaceable image"
            ),
        })?;
        let relationship_id = blip
            .prefixed_attribute_local("embed")
            .ok_or_else(|| PptxEditError::Unsupported {
                reason: format!(
                    "slide {slide_index}: picture {shape_id:?} has no internal r:embed relationship; linked and external images are read-only"
                ),
            })?
            .to_owned();
        let slide_rels = self.read_relationships(&relationships_part_name(&part))?;
        let relationship = slide_rels
            .iter()
            .find(|relationship| {
                relationship.id == relationship_id
                    && relationship.target_mode == TargetMode::Internal
            })
            .ok_or_else(|| PptxEditError::InvalidPackage {
                part: relationships_part_name(&part),
                reason: format!(
                    "picture {shape_id:?} references relationship {relationship_id} which is not declared"
                ),
            })?;
        if relationship_type_suffix(&relationship.relationship_type) != "image" {
            return Err(PptxEditError::Unsupported {
                reason: format!(
                    "slide {slide_index}: picture {shape_id:?} references a {} relationship, not an image",
                    relationship_type_suffix(&relationship.relationship_type)
                ),
            });
        }
        let media_part = resolve_part_target(&part, &relationship.target)?;
        if !self.part_names.contains(&media_part) {
            return Err(PptxEditError::InvalidPackage {
                part: media_part,
                reason: "the picture's media part does not exist in the package".to_owned(),
            });
        }
        self.media_parts.insert(media_part, bytes.to_vec());
        Ok(())
    }

    /// Builds the edited package in memory.
    ///
    /// The result is a complete PPTX package: unchanged entries are raw-copied
    /// from the snapshot, changed and added parts are written, and the bytes are
    /// re-imported before they are returned, so an invalid result is reported as
    /// an error instead of being handed to a writer.
    pub fn package(&self) -> Result<Vec<u8>, PptxEditError> {
        let mut archive = open_archive(self.source.package())?;
        validate_archive_budget(&mut archive)?;
        let archive_comment = archive.comment().to_vec();
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .set_raw_comment(archive_comment.into_boxed_slice())
            .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?;
        let mut written = BTreeSet::new();
        for index in 0..archive.len() {
            let file = archive
                .by_index_raw(index)
                .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?;
            let name = file
                .name()
                .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?
                .into_owned();
            if self.removed_parts.contains(&name) {
                continue;
            }
            match self.replacement(&name) {
                Some(bytes) => {
                    let method = file.compression();
                    let modified = file.last_modified();
                    let mode = file.unix_mode().unwrap_or(0o644);
                    drop(file);
                    let mut options = SimpleFileOptions::default()
                        .compression_method(method)
                        .unix_permissions(mode);
                    if let Some(modified) = modified {
                        options = options.last_modified_time(modified);
                    }
                    writer
                        .start_file(name.clone(), options)
                        .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?;
                    writer.write_all(&bytes)?;
                }
                None => writer
                    .raw_copy_file(file)
                    .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?,
            }
            written.insert(name);
        }
        for name in &self.added_parts {
            if written.contains(name) {
                continue;
            }
            let part = self
                .parts
                .get(name)
                .ok_or_else(|| PptxEditError::InvalidPackage {
                    part: name.clone(),
                    reason: "an added part is missing from the editor state".to_owned(),
                })?;
            writer
                .start_file(
                    name.clone(),
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
                )
                .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?;
            writer.write_all(&part.render())?;
        }
        let bytes = writer
            .finish()
            .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?
            .into_inner();
        import_pptx(Cursor::new(&bytes)).map_err(PptxEditError::from)?;
        Ok(bytes)
    }

    /// Writes the edited package to a writer.
    ///
    /// The package is built and verified in memory first, so a rejected edit
    /// writes nothing.
    pub fn save_to<W: Write>(&self, mut writer: W) -> Result<(), PptxEditError> {
        let bytes = self.package()?;
        writer.write_all(&bytes)?;
        Ok(())
    }

    /// Writes the edited package over `destination`, atomically.
    ///
    /// `destination` may be the path the presentation was imported from. The
    /// payload is built and verified in memory, written to a unique temporary
    /// file next to the destination, verified again from disk, and only then
    /// moved into place. A failure leaves an existing destination byte-identical
    /// and removes the temporary file.
    pub fn save_to_file(&self, destination: impl AsRef<Path>) -> Result<(), PptxEditError> {
        let bytes = self.package()?;
        write_atomic(destination.as_ref(), &bytes)
    }

    /// Writes a fidelity copy to a writer.
    ///
    /// This is the DOCX-compatible name for [`PptxEditor::save_to`]: every part
    /// the editor did not rewrite is copied from the snapshot, so unmodified
    /// parts stay byte-identical.
    pub fn write_fidelity_copy<W: Write>(&self, writer: W) -> Result<(), PptxEditError> {
        self.save_to(writer)
    }

    /// Writes a fidelity copy to `destination`, replacing it atomically.
    ///
    /// This is the DOCX-compatible name for [`PptxEditor::save_to_file`].
    pub fn write_fidelity_copy_file(
        &self,
        destination: impl AsRef<Path>,
    ) -> Result<(), PptxEditError> {
        self.save_to_file(destination)
    }

    /// Returns the bytes a save would write for `name`, when it differs from the
    /// snapshot.
    fn replacement(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.media_parts.get(name) {
            return Some(bytes.clone());
        }
        self.parts
            .get(name)
            .filter(|part| part.dirty)
            .map(EditablePart::render)
    }

    /// Returns the slide part of an index, checking the range.
    fn slide_part_ref(&self, index: usize) -> Result<&str, PptxEditError> {
        self.slides
            .get(index)
            .map(|slide| slide.part.as_str())
            .ok_or(PptxEditError::SlideOutOfRange {
                index,
                slide_count: self.slides.len(),
            })
    }

    /// Returns the current bytes of one slide part.
    fn current_slide_xml(&self, index: usize) -> Result<(String, Vec<u8>), PptxEditError> {
        let part = self.slide_part_ref(index)?.to_owned();
        let xml = self.current_part_xml(&part)?;
        Ok((part, xml))
    }

    /// Returns the current bytes of a part, loading it from the snapshot when
    /// it has not been touched yet.
    fn current_part_xml(&self, name: &str) -> Result<Vec<u8>, PptxEditError> {
        if let Some(part) = self.parts.get(name) {
            return Ok(part.xml.clone());
        }
        let mut archive = open_archive(self.source.package())?;
        let Some(bytes) = read_part_bytes(&mut archive, name, part_limit(name))? else {
            return Err(PptxEditError::InvalidPackage {
                part: name.to_owned(),
                reason: "the part is declared but does not exist".to_owned(),
            });
        };
        Ok(split_bom(bytes).0)
    }

    /// Loads a part into the editor cache so it can be patched.
    fn ensure_part(&mut self, name: &str, maximum_bytes: u64) -> Result<(), PptxEditError> {
        if self.parts.contains_key(name) {
            return Ok(());
        }
        let mut archive = open_archive(self.source.package())?;
        let Some(bytes) = read_part_bytes(&mut archive, name, maximum_bytes)? else {
            return Err(PptxEditError::InvalidPackage {
                part: name.to_owned(),
                reason: "the part is declared but does not exist".to_owned(),
            });
        };
        let (xml, bom) = split_bom(bytes);
        self.parts.insert(
            name.to_owned(),
            EditablePart {
                xml,
                bom,
                dirty: false,
            },
        );
        Ok(())
    }

    /// Stores new bytes for a part and marks it for the next save.
    fn set_part_xml(&mut self, name: &str, xml: Vec<u8>) {
        if let Some(part) = self.parts.get_mut(name) {
            if part.xml != xml {
                part.xml = xml;
                part.dirty = true;
            }
            return;
        }
        self.parts.insert(
            name.to_owned(),
            EditablePart {
                xml,
                bom: false,
                dirty: true,
            },
        );
    }

    /// Stores new bytes for the presentation part.
    fn set_presentation_xml(&mut self, xml: Vec<u8>) {
        let name = self.presentation_part.clone();
        self.set_part_xml(&name, xml);
    }

    /// Stores new bytes for the presentation relationship part.
    fn set_presentation_rels_xml(&mut self, xml: Vec<u8>) {
        let name = self.presentation_rels_part.clone();
        self.set_part_xml(&name, xml);
    }

    /// Stores new bytes for `[Content_Types].xml`.
    fn set_content_types_xml(&mut self, xml: Vec<u8>) {
        self.set_part_xml(CONTENT_TYPES_PART, xml);
    }

    /// Applies patches to a slide part and stores the result when it changed.
    fn commit_slide_patches(
        &mut self,
        part: &str,
        xml: &[u8],
        patches: Vec<Patch>,
    ) -> Result<(), PptxEditError> {
        if patches.is_empty() {
            return Ok(());
        }
        let new_xml = apply_patches(part, xml, patches)?;
        if new_xml == xml {
            return Ok(());
        }
        validate_part(part, &new_xml)?;
        self.ensure_part(part, limits::SLIDE_BYTES)?;
        self.set_part_xml(part, new_xml);
        Ok(())
    }

    /// Reads one relationship part from the current state or the snapshot.
    fn read_relationships(&self, part: &str) -> Result<Vec<Relationship>, PptxEditError> {
        if self.removed_parts.contains(part) {
            return Ok(Vec::new());
        }
        let xml = match self.parts.get(part) {
            Some(current) => current.xml.clone(),
            None => {
                let mut archive = open_archive(self.source.package())?;
                let Some(bytes) = read_part_bytes(&mut archive, part, limits::RELATIONSHIPS_BYTES)?
                else {
                    return Ok(Vec::new());
                };
                split_bom(bytes).0
            }
        };
        parse_relationships(&xml, part).map_err(PptxEditError::from)
    }

    /// Returns the content type that resolves for a part.
    ///
    /// An explicit override wins, and a `Default` extension is the fallback, so a
    /// duplicated slide always declares the same content type as its source.
    fn content_type_for(&self, part: &str) -> Result<Option<String>, PptxEditError> {
        let xml = self.current_part_xml(CONTENT_TYPES_PART)?;
        let content_types = parse_content_types(&xml).map_err(PptxEditError::from)?;
        Ok(content_types.content_type_for(part).map(str::to_owned))
    }

    /// Refuses to delete a slide that another relationship still targets.
    fn ensure_slide_not_referenced(&self, slide_part: &str) -> Result<(), PptxEditError> {
        let mut archive = open_archive(self.source.package())?;
        let names = archive
            .file_names()
            .map(|name| name.map(|name| name.into_owned()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| PptxEditError::InvalidZip(error.to_string()))?;
        let own_rels = relationships_part_name(slide_part);
        for name in names {
            if !name.ends_with(".rels")
                || name == own_rels
                || name == self.presentation_rels_part
                || self.removed_parts.contains(&name)
            {
                continue;
            }
            let Some(bytes) = read_part_bytes(&mut archive, &name, limits::RELATIONSHIPS_BYTES)?
            else {
                continue;
            };
            let relationships = parse_relationships(&split_bom(bytes).0, &name)?;
            let owner = relationships_owner(&name)?;
            for relationship in relationships {
                if relationship.target_mode != TargetMode::Internal {
                    continue;
                }
                if resolve_part_target(&owner, &relationship.target)? == slide_part {
                    return Err(PptxEditError::SlideReferenced {
                        part: slide_part.to_owned(),
                        referrer: name,
                    });
                }
            }
        }
        Ok(())
    }

    /// Allocates a slide part name in the source directory.
    fn allocate_slide_part(&self, source_part: &str) -> String {
        let (directory, file) = source_part
            .rsplit_once('/')
            .map_or(("", source_part), |(directory, file)| (directory, file));
        let stem = file.strip_suffix(".xml").unwrap_or(file);
        let base = stem.trim_end_matches(|character: char| character.is_ascii_digit());
        let base = if base.is_empty() { "slide" } else { base };
        let mut number = 1_u32;
        loop {
            let candidate = if directory.is_empty() {
                format!("{base}{number}.xml")
            } else {
                format!("{directory}/{base}{number}.xml")
            };
            if !self.part_names.contains(&candidate) {
                return candidate;
            }
            number = number.saturating_add(1);
        }
    }
}

/// What kind of shape a raw element is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ShapeClass {
    AutoShape,
    Picture,
    Group,
    GraphicFrame,
    Other(String),
}

/// Classifies a shape element from its raw markup.
fn classify_shape(element: &RawElement) -> ShapeClass {
    match element.local() {
        "sp" => ShapeClass::AutoShape,
        "pic" => ShapeClass::Picture,
        "grpSp" => ShapeClass::Group,
        "graphicFrame" => ShapeClass::GraphicFrame,
        other => ShapeClass::Other(other.to_owned()),
    }
}

/// Names the graphic of a frame for error messages.
fn graphic_frame_label(element: &RawElement) -> &'static str {
    if element.first_descendant("chart").is_some() {
        "chart"
    } else if element.first_descendant("tbl").is_some() {
        "table"
    } else if element.first_descendant("relIds").is_some() {
        "SmartArt"
    } else if element.first_descendant("oleObj").is_some() {
        "OLE object"
    } else {
        "graphic"
    }
}

/// Returns the transform element of a shape, whichever container holds it.
fn transform_element(shape: &RawElement) -> Option<&RawElement> {
    shape
        .child("spPr")
        .or_else(|| shape.child("grpSpPr"))
        .and_then(|properties| properties.child("xfrm"))
        .or_else(|| shape.child("xfrm"))
}

/// Adds a patch replacing one integer attribute of an element.
fn push_emu_attribute(
    patches: &mut Vec<Patch>,
    element: &RawElement,
    name: &str,
    value: Emu,
) -> Result<(), PptxEditError> {
    let (start, end) = element
        .attribute_range(name)
        .ok_or_else(|| PptxEditError::Unsupported {
            reason: format!(
                "{} declares no {name} attribute, so its geometry cannot be replaced safely",
                element.qualified()
            ),
        })?;
    patches.push(Patch::replace(
        start,
        end,
        value.value().to_string().into_bytes(),
    ));
    Ok(())
}

/// Builds the text patches and replacement count of a set of text nodes.
fn text_replacement_patches(
    xml: &[u8],
    nodes: Vec<&RawElement>,
    search: &str,
    replacement: &str,
) -> (Vec<Patch>, usize) {
    let mut patches = Vec::new();
    let mut count = 0_usize;
    for node in nodes {
        let text = node.text();
        let occurrences = text.matches(search).count();
        if occurrences == 0 {
            continue;
        }
        count += occurrences;
        let new_text = text.replace(search, replacement);
        if new_text == text {
            continue;
        }
        if node.content_start() > node.content_end() || node.content_end() > xml.len() {
            continue;
        }
        patches.push(Patch::replace(
            node.content_start(),
            node.content_end(),
            escape_text(&new_text),
        ));
    }
    (patches, count)
}

/// Validates the search and replacement strings.
fn validate_replacement(search: &str, replacement: &str) -> Result<(), PptxEditError> {
    if search.is_empty() {
        return Err(PptxEditError::InvalidText {
            reason: "the search text must not be empty".to_owned(),
        });
    }
    if !is_xml_text(search) {
        return Err(PptxEditError::InvalidText {
            reason: "the search text contains a character XML 1.0 cannot represent".to_owned(),
        });
    }
    if !is_xml_text(replacement) {
        return Err(PptxEditError::InvalidText {
            reason: "the replacement contains a character XML 1.0 cannot represent".to_owned(),
        });
    }
    Ok(())
}

/// Re-parses a patched part so a bug in a patch cannot corrupt the package.
fn validate_part(part: &str, xml: &[u8]) -> Result<(), PptxEditError> {
    parse_tree(part, xml)
        .map(|_| ())
        .map_err(PptxEditError::from)
}

/// Splits a leading UTF-8 byte order mark off a part.
fn split_bom(bytes: Vec<u8>) -> (Vec<u8>, bool) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (bytes[3..].to_vec(), true)
    } else {
        (bytes, false)
    }
}

/// Reads one part exactly as stored, keeping its byte order mark.
fn read_part_bytes<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    maximum_bytes: u64,
) -> Result<Option<Vec<u8>>, PptxEditError> {
    let mut entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(PptxEditError::InvalidZip(error.to_string())),
    };
    if entry.size() > maximum_bytes {
        return Err(PptxEditError::InvalidPackage {
            part: name.to_owned(),
            reason: format!(
                "uncompressed size {} exceeds the {maximum_bytes}-byte limit",
                entry.size()
            ),
        });
    }
    let mut bytes = Vec::new();
    entry
        .by_ref()
        .take(maximum_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum_bytes {
        return Err(PptxEditError::InvalidPackage {
            part: name.to_owned(),
            reason: format!("decompressed data exceeds the {maximum_bytes}-byte limit"),
        });
    }
    Ok(Some(bytes))
}

/// Reads and prepares a part that must exist.
fn read_editable_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    maximum_bytes: u64,
) -> Result<EditablePart, PptxEditError> {
    let Some(bytes) = read_part_bytes(archive, name, maximum_bytes)? else {
        return Err(PptxEditError::InvalidPackage {
            part: name.to_owned(),
            reason: "the part is declared but does not exist".to_owned(),
        });
    };
    let (xml, bom) = split_bom(bytes);
    Ok(EditablePart {
        xml,
        bom,
        dirty: false,
    })
}

/// Returns the size cap that applies to a part by its conventional role.
fn part_limit(name: &str) -> u64 {
    match name {
        CONTENT_TYPES_PART => limits::CONTENT_TYPES_BYTES,
        _ if name.ends_with(".rels") => limits::RELATIONSHIPS_BYTES,
        _ if name.contains("presentation.xml") => limits::PRESENTATION_BYTES,
        _ if name.contains("slideMaster") => limits::SLIDE_MASTER_BYTES,
        _ if name.contains("slideLayout") => limits::SLIDE_LAYOUT_BYTES,
        _ if name.contains("notesMaster") => limits::NOTES_MASTER_BYTES,
        _ if name.contains("notesSlide") => limits::NOTES_BYTES,
        _ if name.contains("theme") => limits::THEME_BYTES,
        _ => limits::SLIDE_BYTES,
    }
}

/// Builds the slide order from the presentation part and its relationships.
fn read_slide_entries(
    presentation_part: &str,
    presentation_xml: &[u8],
    presentation_rels_part: &str,
    presentation_rels_xml: &[u8],
    imported: &ImportedPptx,
) -> Result<Vec<SlideEntry>, PptxEditError> {
    let document = parse_document(presentation_part, presentation_xml)?;
    let relationships = parse_relationships(presentation_rels_xml, presentation_rels_part)?;
    let Some(list) = document.root().child("sldIdLst") else {
        if imported.presentation().slides().is_empty() {
            return Ok(Vec::new());
        }
        return Err(PptxEditError::InvalidPackage {
            part: presentation_part.to_owned(),
            reason: "the presentation declares no p:sldIdLst".to_owned(),
        });
    };
    let mut slides = Vec::new();
    for entry in list.children_named("sldId") {
        let relationship_id = entry
            .prefixed_attribute_local("id")
            .ok_or_else(|| PptxEditError::InvalidPackage {
                part: presentation_part.to_owned(),
                reason: "a p:sldId entry has no r:id relationship id".to_owned(),
            })?
            .to_owned();
        let relationship = relationships
            .iter()
            .find(|relationship| {
                relationship.id == relationship_id
                    && relationship.target_mode == TargetMode::Internal
            })
            .ok_or_else(|| PptxEditError::InvalidPackage {
                part: presentation_rels_part.to_owned(),
                reason: format!(
                    "slide id references relationship {relationship_id} which is not declared"
                ),
            })?;
        let part = resolve_part_target(presentation_part, &relationship.target)?;
        slides.push(SlideEntry {
            part,
            relationship_id,
        });
    }
    let model = imported.presentation().slides();
    if slides.len() != model.len()
        || slides
            .iter()
            .zip(model)
            .any(|(entry, slide)| entry.part != slide.part_name())
    {
        return Err(PptxEditError::InvalidPackage {
            part: presentation_part.to_owned(),
            reason: "the slide list is not consistent with the imported presentation".to_owned(),
        });
    }
    Ok(slides)
}

/// Returns the part that owns a relationships part.
fn relationships_owner(name: &str) -> Result<String, PptxEditError> {
    if name == "_rels/.rels" {
        return Ok(String::new());
    }
    let (directory, file) =
        name.rsplit_once("/_rels/")
            .ok_or_else(|| PptxEditError::InvalidPackage {
                part: name.to_owned(),
                reason: "a relationships part is not under a _rels directory".to_owned(),
            })?;
    let owner = file
        .strip_suffix(".rels")
        .ok_or_else(|| PptxEditError::InvalidPackage {
            part: name.to_owned(),
            reason: "a relationships part name does not end in .rels".to_owned(),
        })?;
    if directory.is_empty() {
        Ok(owner.to_owned())
    } else {
        Ok(format!("{directory}/{owner}"))
    }
}

/// Removes one relationship element from a relationships part.
fn remove_relationship(
    part: &str,
    xml: &[u8],
    relationship_id: &str,
) -> Result<Vec<u8>, PptxEditError> {
    let document = parse_document(part, xml)?;
    let mut patches = Vec::new();
    for relationship in document.root().children_named("Relationship") {
        if relationship.attribute("Id") == Some(relationship_id) {
            patches.push(Patch::replace(
                relationship.start(),
                relationship.end(),
                Vec::new(),
            ));
        }
    }
    apply_patches(part, xml, patches)
}

/// Adds one relationship element to a relationships part.
fn add_relationship_element(
    part: &str,
    xml: &[u8],
    relationship_id: &str,
    relationship_type: &str,
    target: &str,
) -> Result<Vec<u8>, PptxEditError> {
    let document = parse_document(part, xml)?;
    let root = document.root();
    let fields = relationship_attribute_names(root);
    let prefix = root.prefix();
    let name = if prefix.is_empty() {
        "Relationship".to_owned()
    } else {
        format!("{prefix}:Relationship")
    };
    let mut element = format!("<{name}");
    element.push_str(&format!(
        " {}=\"{}\"",
        fields.id,
        crate::raw::escape_attribute(relationship_id)
    ));
    element.push_str(&format!(
        " {}=\"{}\"",
        fields.relationship_type,
        crate::raw::escape_attribute(relationship_type)
    ));
    element.push_str(&format!(
        " {}=\"{}\"",
        fields.target,
        crate::raw::escape_attribute(target)
    ));
    element.push_str("/>");
    apply_patches(
        part,
        xml,
        vec![Patch::insert(root.content_end(), element.into_bytes())],
    )
}

/// The attribute names a relationships part uses.
struct RelationshipAttributeNames {
    id: String,
    relationship_type: String,
    target: String,
}

/// Reads the attribute spelling of an existing relationship element.
fn relationship_attribute_names(root: &RawElement) -> RelationshipAttributeNames {
    let sample = root.children_named("Relationship").next();
    let name_of = |local: &str, fallback: &str| {
        sample
            .and_then(|sample| {
                sample
                    .attributes()
                    .iter()
                    .find(|attribute| attribute.local() == local)
                    .map(|attribute| attribute.qualified().to_owned())
            })
            .unwrap_or_else(|| fallback.to_owned())
    };
    RelationshipAttributeNames {
        id: name_of("Id", "Id"),
        relationship_type: name_of("Type", "Type"),
        target: name_of("Target", "Target"),
    }
}

/// Removes the content-type overrides of the given parts.
fn remove_content_type_overrides(
    xml: &[u8],
    parts: &BTreeSet<String>,
) -> Result<Vec<u8>, PptxEditError> {
    let document = parse_document(CONTENT_TYPES_PART, xml)?;
    let names = parts
        .iter()
        .map(|part| format!("/{}", part.trim_start_matches('/')))
        .collect::<BTreeSet<_>>();
    let mut patches = Vec::new();
    for entry in document.root().children_named("Override") {
        if entry
            .attribute("PartName")
            .is_some_and(|name| names.contains(name))
        {
            patches.push(Patch::replace(entry.start(), entry.end(), Vec::new()));
        }
    }
    apply_patches(CONTENT_TYPES_PART, xml, patches)
}

/// Adds a content-type override for a part.
fn add_content_type_override(
    xml: &[u8],
    part: &str,
    content_type: &str,
) -> Result<Vec<u8>, PptxEditError> {
    let document = parse_document(CONTENT_TYPES_PART, xml)?;
    let root = document.root();
    let prefix = root.prefix();
    let name = if prefix.is_empty() {
        "Override".to_owned()
    } else {
        format!("{prefix}:Override")
    };
    let element = format!(
        "<{name} PartName=\"/{}\" ContentType=\"{}\"/>",
        crate::raw::escape_attribute(part.trim_start_matches('/')),
        crate::raw::escape_attribute(content_type)
    );
    apply_patches(
        CONTENT_TYPES_PART,
        xml,
        vec![Patch::insert(root.content_end(), element.into_bytes())],
    )
}

/// Copies a `p:sldId` element with a new numeric id and relationship id.
fn rewrite_slide_id_element(
    xml: &[u8],
    element: &RawElement,
    slide_id: u32,
    relationship_id: &str,
) -> Result<Vec<u8>, PptxEditError> {
    let numeric = element
        .attribute_range("id")
        .ok_or_else(|| PptxEditError::InvalidPackage {
            part: "presentation".to_owned(),
            reason: "a p:sldId entry has no id attribute".to_owned(),
        })?;
    let relational = element
        .attributes()
        .iter()
        .find(|attribute| !attribute.prefix().is_empty() && attribute.local() == "id")
        .map(|attribute| attribute.value_range())
        .ok_or_else(|| PptxEditError::InvalidPackage {
            part: "presentation".to_owned(),
            reason: "a p:sldId entry has no r:id attribute".to_owned(),
        })?;
    let mut ranges = vec![
        (numeric, slide_id.to_string()),
        (relational, relationship_id.to_owned()),
    ];
    ranges.sort_by_key(|(range, _)| range.0);
    let mut output = Vec::new();
    let mut cursor = element.start();
    for (range, value) in ranges {
        if range.0 < cursor || range.1 > element.end() {
            return Err(PptxEditError::InvalidPackage {
                part: "presentation".to_owned(),
                reason: "a p:sldId attribute range is out of order".to_owned(),
            });
        }
        output.extend_from_slice(&xml[cursor..range.0]);
        output.extend_from_slice(value.as_bytes());
        cursor = range.1;
    }
    output.extend_from_slice(&xml[cursor..element.end()]);
    Ok(output)
}

/// Allocates a presentation relationship id that is not in use.
fn allocate_relationship_id(part: &str, xml: &[u8]) -> Result<String, PptxEditError> {
    let relationships = parse_relationships(xml, part)?;
    let used = relationships
        .iter()
        .map(|relationship| relationship.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut highest = 0_u64;
    for id in &used {
        if let Some(number) = id
            .strip_prefix("rId")
            .and_then(|value| value.parse::<u64>().ok())
        {
            highest = highest.max(number);
        }
    }
    loop {
        let Some(next) = highest.checked_add(1) else {
            return Err(PptxEditError::InvalidPackage {
                part: part.to_owned(),
                reason: "the relationship ids are exhausted".to_owned(),
            });
        };
        highest = next;
        let candidate = format!("rId{highest}");
        if !used.contains(candidate.as_str()) {
            return Ok(candidate);
        }
    }
}

/// Allocates the next numeric `p:sldId/@id`.
fn next_slide_id(part: &str, xml: &[u8]) -> Result<u32, PptxEditError> {
    let document = parse_document(part, xml)?;
    let mut highest = FIRST_SLIDE_ID - 1;
    if let Some(list) = document.root().child("sldIdLst") {
        for entry in list.children_named("sldId") {
            if let Some(value) = entry
                .attribute("id")
                .and_then(|value| value.trim().parse::<u32>().ok())
            {
                highest = highest.max(value);
            }
        }
    }
    highest
        .checked_add(1)
        .ok_or_else(|| PptxEditError::InvalidPackage {
            part: part.to_owned(),
            reason: "the numeric slide ids are exhausted".to_owned(),
        })
}

/// Returns the relationship type URI a new slide relationship uses.
fn slide_relationship_type(xml: &[u8]) -> String {
    let Ok(relationships) = parse_relationships(xml, "presentation") else {
        return TRANSITIONAL_SLIDE_RELATIONSHIP.to_owned();
    };
    relationships
        .iter()
        .find(|relationship| {
            relationship_type_suffix(&relationship.relationship_type) == SLIDE_RELATIONSHIP
        })
        .map_or_else(
            || TRANSITIONAL_SLIDE_RELATIONSHIP.to_owned(),
            |relationship| relationship.relationship_type.clone(),
        )
}

/// Builds a relationships part from relationships taken from another part.
fn relationships_xml(relationships: &[Relationship]) -> Vec<u8> {
    let mut xml = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">".to_owned();
    for relationship in relationships {
        xml.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"",
            crate::raw::escape_attribute(&relationship.id),
            crate::raw::escape_attribute(&relationship.relationship_type),
            crate::raw::escape_attribute(&relationship.target)
        ));
        if relationship.target_mode == TargetMode::External {
            xml.push_str(" TargetMode=\"External\"");
        }
        xml.push_str("/>");
    }
    xml.push_str("</Relationships>");
    xml.into_bytes()
}

/// Renumbers the relationship ids of a copied part, returning the mapping.
///
/// The new ids are allocated above every numeric id the copied part had, so they
/// cannot collide with the ids the source part still uses.
fn remap_relationship_ids(relationships: &mut [Relationship]) -> BTreeMap<String, String> {
    let mut highest = 0_u64;
    for relationship in relationships.iter() {
        if let Some(number) = relationship
            .id
            .strip_prefix("rId")
            .and_then(|value| value.parse::<u64>().ok())
        {
            highest = highest.max(number);
        }
    }
    let old_ids = relationships
        .iter()
        .map(|relationship| relationship.id.clone())
        .collect::<BTreeSet<_>>();
    let mut map = BTreeMap::new();
    for relationship in relationships.iter_mut() {
        while let Some(next) = highest.checked_add(1) {
            highest = next;
            let candidate = format!("rId{highest}");
            if old_ids.contains(&candidate) || map.values().any(|id| id == &candidate) {
                continue;
            }
            let old = std::mem::replace(&mut relationship.id, candidate.clone());
            map.insert(old, candidate);
            break;
        }
    }
    map
}

/// Returns whether an attribute local name can carry a relationship id.
fn is_relationship_reference(local: &str) -> bool {
    matches!(
        local,
        "embed" | "id" | "link" | "dm" | "lo" | "qs" | "cs" | "pict"
    )
}

/// Remaps relationship references of a copied slide part.
fn remap_slide_references(
    part: &str,
    xml: &[u8],
    id_map: &BTreeMap<String, String>,
) -> Result<Vec<u8>, PptxEditError> {
    if id_map.is_empty() {
        return Ok(xml.to_vec());
    }
    let document = parse_document(part, xml)?;
    let mut patches = Vec::new();
    document.walk(&mut |element| {
        for attribute in element.attributes() {
            if attribute.prefix().is_empty() || !is_relationship_reference(attribute.local()) {
                continue;
            }
            let Some(new_id) = id_map.get(attribute.value()) else {
                continue;
            };
            let (start, end) = attribute.value_range();
            patches.push(Patch::replace(start, end, new_id.as_bytes().to_vec()));
        }
    });
    if patches.is_empty() {
        return Ok(xml.to_vec());
    }
    apply_patches(part, xml, patches)
}

/// Returns `to` relative to the directory of `from`.
fn relative_part_target(from: &str, to: &str) -> String {
    let from_directory = from
        .rsplit_once('/')
        .map_or_else(Vec::new, |(directory, _)| {
            directory
                .split('/')
                .filter(|segment| !segment.is_empty())
                .collect()
        });
    let to_segments = to
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    let mut common = 0_usize;
    while common < from_directory.len()
        && common + 1 < to_segments.len()
        && from_directory[common] == to_segments[common]
    {
        common += 1;
    }
    let mut target = String::new();
    for _ in common..from_directory.len() {
        target.push_str("../");
    }
    target.push_str(&to_segments[common..].join("/"));
    target
}
