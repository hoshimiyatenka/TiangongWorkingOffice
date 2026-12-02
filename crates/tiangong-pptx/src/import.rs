// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! PPTX package import and part resolution.
//!
//! The presentation part is found through `_rels/.rels`, every slide through
//! `p:sldIdLst` plus the presentation relationships, and every layout, master,
//! notes and theme part through the relationships of the part that owns it. No
//! part is ever opened by a conventional name, so custom part names work.
//!
//! Fatal parts are the content types, the root relationships, the presentation
//! part and its relationship part, and each slide part. Optional parts (notes,
//! layouts, masters, themes) are read when present and downgraded to a warning
//! when missing or malformed, because their absence does not make the slide
//! text unreadable.

use std::collections::BTreeMap;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::error::{PptxError, PptxWarning};
use crate::limits;
use crate::model::{
    Background, LayoutRef, MasterRef, Notes, NotesMasterRef, PptxRelationship,
    PptxRelationshipKind, Presentation, PreservedPart, PreservedPartKind, Slide, TargetMode, Theme,
};
use crate::package::{
    CONTENT_TYPES_PART, ROOT_RELATIONSHIPS_PART, Relationship, declared_part_size, open_archive,
    parse_content_types, read_part_optional, read_part_required, read_relationships_optional,
    read_relationships_required, relationship_type_suffix, relationships_part_name,
    resolve_part_target, validate_archive_budget,
};
use crate::presentation::parse_presentation;
use crate::shape::{collect_picture_media, parse_shape_tree};
use crate::text::parse_paragraphs;
use crate::theme::parse_theme;
use crate::xml::{
    Node, color_from_element, invalid_package, parse_boolean, parse_tree, parse_u32,
    solid_fill_color,
};

/// OfficeDocument relationship types of transitional and strict OOXML.
const OFFICE_DOCUMENT_RELATIONSHIP_TYPES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
];

/// Main-part content types this importer accepts.
///
/// Templates, slideshows and macro-enabled packages are accepted read-only.
/// Anything else is [`PptxError::UnsupportedContentType`].
const PRESENTATION_MAIN_CONTENT_TYPES: [&str; 6] = [
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
    "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
    "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml",
    "application/vnd.ms-powerpoint.template.macroEnabled.main+xml",
    "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
    "application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml",
];

/// Main-part content types that may contain VBA.
const MACRO_MAIN_CONTENT_TYPES: [&str; 3] = [
    "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
    "application/vnd.ms-powerpoint.template.macroEnabled.main+xml",
    "application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml",
];

/// An imported PPTX presentation and the original package it came from.
///
/// The package bytes are an in-memory snapshot, so a later tranche can write a
/// fidelity copy without reading the source again. This tranche itself is
/// read-only: no writer is exposed.
///
/// Import resolves the presentation through the root relationship, resolves
/// slides through the presentation relationships, and parses only the parts it
/// models. Pictures, charts, SmartArt, OLE objects, media, ink and comments are
/// left untouched in the snapshot and reported through
/// [`ImportedPptx::warnings`].
#[derive(Debug, Clone)]
pub struct ImportedPptx {
    package: Vec<u8>,
    source_path: Option<PathBuf>,
    presentation: Presentation,
    preserved_parts: Vec<PreservedPart>,
    warnings: Vec<PptxWarning>,
}

impl ImportedPptx {
    /// Returns the original package bytes.
    ///
    /// These are exactly the bytes that were imported, so every part that the
    /// importer did not rewrite is still available for a future fidelity save.
    #[must_use]
    pub fn package(&self) -> &[u8] {
        &self.package
    }

    /// Returns the source path when this value came from [`import_pptx_file`].
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    /// Borrows the imported presentation.
    #[must_use]
    pub fn presentation(&self) -> &Presentation {
        &self.presentation
    }

    /// Consumes the import and returns its presentation.
    #[must_use]
    pub fn into_presentation(self) -> Presentation {
        self.presentation
    }

    /// Returns the non-fatal warnings, in deterministic import order.
    #[must_use]
    pub fn warnings(&self) -> &[PptxWarning] {
        &self.warnings
    }

    /// Returns the package parts that were recorded but not parsed.
    ///
    /// None of these parts is parsed; they are recorded so a caller can tell
    /// the user what is preserved, and so a later fidelity writer knows they
    /// matter. The snapshot in [`ImportedPptx::package`] holds their exact
    /// bytes.
    #[must_use]
    pub fn preserved_parts(&self) -> &[PreservedPart] {
        &self.preserved_parts
    }
}

/// Imports a PPTX package from any reader.
///
/// The whole package is buffered because the snapshot is retained. Read-only
/// limits apply per part; see [`crate::limits`].
pub fn import_pptx<R: Read + Seek>(mut reader: R) -> Result<ImportedPptx, PptxError> {
    let package = read_bounded(&mut reader)?;
    import_package(package, None)
}

/// Imports a PPTX package from a file.
///
/// The file is opened read-only and never modified.
pub fn import_pptx_file(path: impl AsRef<Path>) -> Result<ImportedPptx, PptxError> {
    let path = path.as_ref();
    // Reject an oversized package from its metadata, before the bytes are read.
    let length = std::fs::metadata(path)?.len();
    if length > limits::MAX_PACKAGE_BYTES {
        return Err(PptxError::InvalidZip(format!(
            "the package is {length} bytes, above the {}-byte package limit",
            limits::MAX_PACKAGE_BYTES
        )));
    }
    let package = std::fs::read(path)?;
    import_package(package, Some(path.to_path_buf()))
}

/// Buffers a package, refusing to read past [`limits::MAX_PACKAGE_BYTES`].
///
/// The snapshot is retained for a later fidelity save, so the compressed file
/// itself is bounded as well as its declared parts.
fn read_bounded<R: Read>(reader: &mut R) -> Result<Vec<u8>, PptxError> {
    let mut package = Vec::new();
    reader
        .take(limits::MAX_PACKAGE_BYTES + 1)
        .read_to_end(&mut package)?;
    if package.len() as u64 > limits::MAX_PACKAGE_BYTES {
        return Err(PptxError::InvalidZip(format!(
            "the package is larger than the {}-byte package limit",
            limits::MAX_PACKAGE_BYTES
        )));
    }
    Ok(package)
}

/// Shared import path for the reader and file entry points.
fn import_package(
    package: Vec<u8>,
    source_path: Option<PathBuf>,
) -> Result<ImportedPptx, PptxError> {
    let mut warnings = Vec::new();
    let mut preserved_parts = Vec::new();
    let presentation = {
        let mut archive = open_archive(package.as_slice())?;
        validate_archive_budget(&mut archive)?;
        read_presentation(&mut archive, &mut warnings, &mut preserved_parts)?
    };
    Ok(ImportedPptx {
        package,
        source_path,
        presentation,
        preserved_parts,
        warnings,
    })
}

/// Reads and resolves every modelled part of the package.
fn read_presentation<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    warnings: &mut Vec<PptxWarning>,
    preserved_parts: &mut Vec<PreservedPart>,
) -> Result<Presentation, PptxError> {
    scan_unsupported_parts(archive, warnings, preserved_parts)?;

    let content_types_xml =
        read_part_required(archive, CONTENT_TYPES_PART, limits::CONTENT_TYPES_BYTES)?;
    let content_types = parse_content_types(&content_types_xml)?;

    let root_relationships = read_relationships_required(archive, ROOT_RELATIONSHIPS_PART)?;
    let mut office_documents = root_relationships.iter().filter(|relationship| {
        OFFICE_DOCUMENT_RELATIONSHIP_TYPES.contains(&relationship.relationship_type.as_str())
    });
    let Some(office_document) = office_documents.next() else {
        return Err(PptxError::MissingMainDocumentRelationship);
    };
    if office_documents.next().is_some() {
        return Err(PptxError::InvalidPackage {
            part: ROOT_RELATIONSHIPS_PART.to_owned(),
            reason: "multiple officeDocument relationships are not supported".to_owned(),
        });
    }
    if office_document.target_mode == TargetMode::External {
        return Err(PptxError::MissingMainDocumentRelationship);
    }
    let main_part = resolve_part_target("", &office_document.target)?;

    let content_type =
        content_types
            .content_type_for(&main_part)
            .ok_or_else(|| PptxError::InvalidPackage {
                part: CONTENT_TYPES_PART.to_owned(),
                reason: format!("no content type is declared for /{main_part}"),
            })?;
    let content_type = content_type.to_owned();
    if !PRESENTATION_MAIN_CONTENT_TYPES.contains(&content_type.as_str()) {
        return Err(PptxError::UnsupportedContentType(content_type));
    }
    if MACRO_MAIN_CONTENT_TYPES.contains(&content_type.as_str()) {
        warnings.push(PptxWarning::new(format!(
            "the package declares a macro-enabled presentation main part ({content_type}); it is imported read-only and no VBA is executed or parsed"
        )));
    } else if content_type.contains(".template.main+xml") {
        warnings.push(PptxWarning::new(
            "the package declares a presentation template main part; it was imported like an ordinary presentation",
        ));
    } else if content_type.contains(".slideshow.main+xml") {
        warnings.push(PptxWarning::new(
            "the package declares a slide-show main part; it was imported like an ordinary presentation",
        ));
    }

    let presentation_xml = read_part_required(archive, &main_part, limits::PRESENTATION_BYTES)?;
    let declarations = parse_presentation(&main_part, &presentation_xml, warnings)?;

    let presentation_relationships_part = relationships_part_name(&main_part);
    let raw_relationships = read_relationships_optional(archive, &presentation_relationships_part)?;
    if raw_relationships.is_empty() && !declarations.slides.is_empty() {
        return Err(PptxError::MissingPart {
            part: presentation_relationships_part,
        });
    }
    let presentation_relationships = raw_relationships
        .into_iter()
        .map(|relationship| to_relationship(&main_part, relationship))
        .collect::<Result<Vec<_>, PptxError>>()?;

    let theme = read_presentation_theme(archive, &presentation_relationships, warnings)?;

    let mut masters = Vec::new();
    let mut master_themes: BTreeMap<String, Option<String>> = BTreeMap::new();
    for relationship_id in &declarations.masters {
        let Some(relationship) = presentation_relationships
            .iter()
            .find(|relationship| relationship.id() == relationship_id)
        else {
            warnings.push(PptxWarning::new(format!(
                "{presentation_relationships_part} does not declare the slide master relationship {relationship_id}; the master is skipped"
            )));
            continue;
        };
        if relationship.target_mode() != TargetMode::Internal {
            warnings.push(PptxWarning::new(format!(
                "the slide master relationship {relationship_id} points outside the package; the master is skipped"
            )));
            continue;
        }
        let master = read_master(archive, relationship.target(), warnings)?;
        master_themes.insert(
            master.part_name().to_owned(),
            master.theme_part().map(str::to_owned),
        );
        masters.push(master);
    }

    let notes_master = match &declarations.notes_master {
        None => None,
        Some(relationship_id) => match presentation_relationships.iter().find(|relationship| {
            relationship.id() == relationship_id
                && relationship.target_mode() == TargetMode::Internal
        }) {
            Some(relationship) => {
                Some(read_notes_master(archive, relationship.target(), warnings)?)
            }
            None => {
                warnings.push(PptxWarning::new(format!(
                    "{presentation_relationships_part} does not declare the notes master relationship {relationship_id}; the notes master is unavailable"
                )));
                None
            }
        },
    };

    let mut layout_cache: BTreeMap<String, Option<LayoutInfo>> = BTreeMap::new();
    let mut slides = Vec::with_capacity(declarations.slides.len());
    for (index, declaration) in declarations.slides.iter().enumerate() {
        let relationship = presentation_relationships
            .iter()
            .find(|relationship| relationship.id() == declaration.relationship_id)
            .ok_or_else(|| PptxError::InvalidPackage {
                part: presentation_relationships_part.clone(),
                reason: format!(
                    "slide id {} references relationship {} which is not declared",
                    declaration.id.as_deref().unwrap_or("?"),
                    declaration.relationship_id
                ),
            })?;
        if relationship.target_mode() != TargetMode::Internal {
            return Err(PptxError::InvalidPackage {
                part: presentation_relationships_part.clone(),
                reason: format!(
                    "slide id {} points outside the package; external slide targets are not supported",
                    declaration.id.as_deref().unwrap_or("?")
                ),
            });
        }
        let part = relationship.target();
        let xml = read_part_required(archive, part, limits::SLIDE_BYTES)?;
        slides.push(read_slide(
            archive,
            part,
            &xml,
            index,
            &mut layout_cache,
            &master_themes,
            warnings,
            preserved_parts,
        )?);
    }

    Ok(Presentation::new(
        main_part,
        declarations.slide_size,
        slides,
        masters,
        notes_master,
        theme,
        presentation_relationships,
    ))
}

/// Reads the presentation-level theme, downgrading problems to a warning.
fn read_presentation_theme<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    relationships: &[PptxRelationship],
    warnings: &mut Vec<PptxWarning>,
) -> Result<Option<Theme>, PptxError> {
    let Some(relationship) = relationships.iter().find(|relationship| {
        relationship.kind() == &PptxRelationshipKind::Theme
            && relationship.target_mode() == TargetMode::Internal
    }) else {
        return Ok(None);
    };
    let part = relationship.target();
    let Some(xml) = read_part_optional(archive, part, limits::THEME_BYTES)? else {
        warnings.push(PptxWarning::new(format!(
            "the theme part {part} is declared but does not exist; theme colours and fonts are unavailable"
        )));
        return Ok(None);
    };
    match parse_theme(part, &xml) {
        Ok(theme) => Ok(Some(theme)),
        Err(error) => {
            warnings.push(PptxWarning::new(format!(
                "the theme part {part} could not be parsed ({error}); theme colours and fonts are unavailable"
            )));
            Ok(None)
        }
    }
}

/// Reads one slide: shapes, relationships, notes and layout chain.
#[allow(clippy::too_many_arguments)]
fn read_slide<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part: &str,
    xml: &[u8],
    index: usize,
    layout_cache: &mut BTreeMap<String, Option<LayoutInfo>>,
    master_themes: &BTreeMap<String, Option<String>>,
    warnings: &mut Vec<PptxWarning>,
    preserved_parts: &mut Vec<PreservedPart>,
) -> Result<Slide, PptxError> {
    let root = parse_tree(part, xml)?;
    if root.name() != "sld" {
        return Err(invalid_package(part, "the root element must be p:sld"));
    }
    let slide_number = index + 1;
    let hidden = match root.attribute("show").and_then(parse_boolean) {
        Some(show) => !show,
        None => false,
    };
    let common_slide_data = root.child("cSld");
    let name = common_slide_data
        .and_then(|data| data.attribute("name"))
        .map(str::to_owned);
    if root.child("transition").is_some() || root.child("timing").is_some() {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: transitions and animations are preserved but not imported"
        )));
    }

    let relationships =
        read_slide_relationships(archive, part, slide_number, warnings, preserved_parts)?;

    let shapes = match common_slide_data.and_then(|data| data.child("spTree")) {
        Some(shape_tree) => {
            parse_shape_tree(shape_tree, part, slide_number, &relationships, warnings)?
        }
        None => {
            warnings.push(PptxWarning::new(format!(
                "slide {slide_number}: {part} has no p:spTree element; the slide has no shapes"
            )));
            Vec::new()
        }
    };
    let mut picture_media = Vec::new();
    collect_picture_media(&shapes, &mut picture_media);
    for media_part in &picture_media {
        record_preserved(
            preserved_parts,
            media_part,
            PreservedPartKind::Image,
            Some(part),
        );
    }

    let notes = match relationships
        .iter()
        .find(|relationship| relationship.kind() == &PptxRelationshipKind::NotesSlide)
    {
        Some(relationship) if relationship.target_mode() == TargetMode::Internal => {
            read_notes(archive, relationship.target(), slide_number, warnings)?
        }
        Some(relationship) => {
            warnings.push(PptxWarning::new(format!(
                "slide {slide_number}: the notes relationship {} points outside the package; notes are unavailable",
                relationship.id()
            )));
            None
        }
        None => None,
    };

    let layout = read_layout(
        archive,
        &relationships,
        layout_cache,
        master_themes,
        slide_number,
        warnings,
    )?;

    Ok(Slide::new(
        index,
        part.to_owned(),
        name,
        hidden,
        shapes,
        notes,
        relationships,
        layout,
    ))
}

/// Reads and resolves one slide's relationships, recording preserved parts.
fn read_slide_relationships<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    slide_part: &str,
    slide_number: usize,
    warnings: &mut Vec<PptxWarning>,
    preserved_parts: &mut Vec<PreservedPart>,
) -> Result<Vec<PptxRelationship>, PptxError> {
    let relationships_part = relationships_part_name(slide_part);
    let raw = read_relationships_optional(archive, &relationships_part)?;
    let mut relationships = Vec::with_capacity(raw.len());
    let mut preserved: Vec<(String, PreservedPartKind)> = Vec::new();
    for relationship in raw {
        let target_mode = relationship.target_mode;
        let target = match target_mode {
            TargetMode::Internal => resolve_part_target(slide_part, &relationship.target)?,
            TargetMode::External => relationship.target.clone(),
        };
        let kind = relationship_kind(&relationship.relationship_type);
        if target_mode == TargetMode::Internal
            && let Some(preserved_kind) = preserved_kind(&kind)
            && !preserved.iter().any(|entry| entry.0 == target)
        {
            preserved.push((target.clone(), preserved_kind));
        }
        relationships.push(PptxRelationship::new(
            relationship.id,
            relationship.relationship_type,
            target,
            target_mode,
            kind,
        ));
    }
    for (part, kind) in &preserved {
        record_preserved(preserved_parts, part, kind.clone(), Some(slide_part));
    }
    if let Some((first, _)) = preserved.first() {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: {} image, media, chart, diagram or embedded part(s) are preserved, starting with {first}; their contents are not parsed",
            preserved.len()
        )));
    }
    for (part, kind) in &preserved {
        if matches!(
            kind,
            PreservedPartKind::Image | PreservedPartKind::Media | PreservedPartKind::OleObject
        ) && let Some(size) = declared_part_size(archive, part)
            && size > limits::MEDIA_BYTES
        {
            warnings.push(PptxWarning::new(format!(
                        "slide {slide_number}: the preserved part {part} declares {size} uncompressed bytes, above the {}-byte media guidance; it is not decompressed",
                        limits::MEDIA_BYTES
                    )));
        }
    }
    Ok(relationships)
}

/// Reads a notes slide, keeping speaker text and flagging slide-number fields.
fn read_notes<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part: &str,
    slide_number: usize,
    warnings: &mut Vec<PptxWarning>,
) -> Result<Option<Notes>, PptxError> {
    let Some(xml) = read_part_optional(archive, part, limits::NOTES_BYTES)? else {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: the notes part {part} is declared but does not exist; speaker notes are unavailable"
        )));
        return Ok(None);
    };
    let root = match parse_tree(part, &xml) {
        Ok(root) => root,
        Err(error) => {
            warnings.push(PptxWarning::new(format!(
                "slide {slide_number}: the notes part {part} could not be parsed ({error}); speaker notes are unavailable"
            )));
            return Ok(None);
        }
    };
    if root.name() != "notes" {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: the notes part {part} has no p:notes root element; speaker notes are unavailable"
        )));
        return Ok(None);
    }
    let mut paragraphs = Vec::new();
    let mut has_slide_number = false;
    if let Some(shape_tree) = root.child("cSld").and_then(|data| data.child("spTree")) {
        for shape in shape_tree.children_named("sp") {
            let placeholder_type = shape
                .first_descendant("ph")
                .and_then(|placeholder| placeholder.attribute("type"));
            match placeholder_type {
                Some("body") => {
                    if let Some(body) = shape.child("txBody") {
                        paragraphs = parse_paragraphs(body);
                    }
                }
                Some("sldNum") => has_slide_number = true,
                _ => {}
            }
        }
    }
    let relationships = read_optional_relationships_as_pptx(archive, part, warnings)?;
    if has_slide_number {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: the notes slide-number placeholder is not imported as speaker text"
        )));
    }
    Ok(Some(Notes::new(
        part.to_owned(),
        paragraphs,
        has_slide_number,
        relationships,
    )))
}

/// The details of a layout that a slide chain needs.
#[derive(Debug, Clone, Default)]
struct LayoutInfo {
    name: Option<String>,
    master_part: Option<String>,
    theme_part: Option<String>,
}

/// Resolves the layout and master chain of a slide.
fn read_layout<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    relationships: &[PptxRelationship],
    cache: &mut BTreeMap<String, Option<LayoutInfo>>,
    master_themes: &BTreeMap<String, Option<String>>,
    slide_number: usize,
    warnings: &mut Vec<PptxWarning>,
) -> Result<Option<LayoutRef>, PptxError> {
    let Some(relationship) = relationships
        .iter()
        .find(|relationship| relationship.kind() == &PptxRelationshipKind::SlideLayout)
    else {
        return Ok(None);
    };
    if relationship.target_mode() != TargetMode::Internal {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: the layout relationship {} points outside the package; the slide has no layout chain",
            relationship.id()
        )));
        return Ok(None);
    }
    let layout_part = relationship.target().to_owned();
    let info = match cache.get(&layout_part) {
        Some(cached) => cached.clone(),
        None => {
            let info = read_layout_info(archive, &layout_part, warnings)?;
            cache.insert(layout_part.clone(), info.clone());
            info
        }
    };
    let Some(info) = info else {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: the layout part {layout_part} is declared but does not exist or cannot be read; the slide has no layout chain"
        )));
        return Ok(None);
    };
    let theme_part = info.theme_part.or_else(|| {
        info.master_part
            .as_ref()
            .and_then(|master| master_themes.get(master).cloned().flatten())
    });
    Ok(Some(LayoutRef::new(
        layout_part,
        info.name,
        info.master_part,
        theme_part,
    )))
}

/// Reads a layout part's name and its master/theme relationships.
fn read_layout_info<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    layout_part: &str,
    warnings: &mut Vec<PptxWarning>,
) -> Result<Option<LayoutInfo>, PptxError> {
    let Some(xml) = read_part_optional(archive, layout_part, limits::SLIDE_LAYOUT_BYTES)? else {
        return Ok(None);
    };
    let root = match parse_tree(layout_part, &xml) {
        Ok(root) => root,
        Err(error) => {
            warnings.push(PptxWarning::new(format!(
                "the layout part {layout_part} could not be parsed ({error}); the slide layout name is unavailable"
            )));
            return Ok(None);
        }
    };
    let name = root
        .child("cSld")
        .and_then(|data| data.attribute("name"))
        .map(str::to_owned);
    let relationships_part = relationships_part_name(layout_part);
    let relationships = match read_relationships_optional(archive, &relationships_part) {
        Ok(relationships) => relationships,
        Err(error) => {
            warnings.push(PptxWarning::new(format!(
                "the layout relationships part {relationships_part} could not be parsed ({error}); the layout master is unavailable"
            )));
            Vec::new()
        }
    };
    let mut info = LayoutInfo {
        name,
        ..LayoutInfo::default()
    };
    for relationship in relationships {
        if relationship.target_mode != TargetMode::Internal {
            continue;
        }
        match relationship_type_suffix(&relationship.relationship_type) {
            "slideMaster" if info.master_part.is_none() => {
                info.master_part = Some(resolve_part_target(layout_part, &relationship.target)?);
            }
            "theme" if info.theme_part.is_none() => {
                info.theme_part = Some(resolve_part_target(layout_part, &relationship.target)?);
            }
            _ => {}
        }
    }
    Ok(Some(info))
}

/// Reads a slide master: name, background, theme and layout relationships.
fn read_master<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part: &str,
    warnings: &mut Vec<PptxWarning>,
) -> Result<MasterRef, PptxError> {
    let mut name = None;
    let mut background = None;
    match read_part_optional(archive, part, limits::SLIDE_MASTER_BYTES)? {
        None => warnings.push(PptxWarning::new(format!(
            "the slide master {part} is declared but does not exist; it is listed without details"
        ))),
        Some(xml) => match parse_tree(part, &xml) {
            Ok(root) if root.name() == "sldMaster" => {
                if let Some(common_slide_data) = root.child("cSld") {
                    name = common_slide_data
                        .attribute("name")
                        .map(str::to_owned);
                    background = common_slide_data
                        .child("bg")
                        .and_then(parse_background);
                }
            }
            Ok(_) => warnings.push(PptxWarning::new(format!(
                "the slide master {part} has no p:sldMaster root element; it is listed without details"
            ))),
            Err(error) => warnings.push(PptxWarning::new(format!(
                "the slide master {part} could not be parsed ({error}); it is listed without details"
            ))),
        },
    }
    let relationships = read_optional_relationships_as_pptx(archive, part, warnings)?;
    let mut theme_part = None;
    let mut layout_parts = Vec::new();
    for relationship in relationships {
        if relationship.target_mode() != TargetMode::Internal {
            continue;
        }
        match relationship.kind() {
            PptxRelationshipKind::Theme if theme_part.is_none() => {
                theme_part = Some(relationship.target().to_owned());
            }
            PptxRelationshipKind::SlideLayout
                if !layout_parts
                    .iter()
                    .any(|existing| existing == relationship.target()) =>
            {
                layout_parts.push(relationship.target().to_owned());
            }
            _ => {}
        }
    }
    Ok(MasterRef::new(
        part.to_owned(),
        name,
        theme_part,
        layout_parts,
        background,
    ))
}

/// Reads the notes master, when declared.
fn read_notes_master<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part: &str,
    warnings: &mut Vec<PptxWarning>,
) -> Result<NotesMasterRef, PptxError> {
    let mut name = None;
    match read_part_optional(archive, part, limits::NOTES_MASTER_BYTES)? {
        None => warnings.push(PptxWarning::new(format!(
            "the notes master {part} is declared but does not exist; it is listed without details"
        ))),
        Some(xml) => match parse_tree(part, &xml) {
            Ok(root) if root.name() == "notesMaster" => {
                name = root
                    .child("cSld")
                    .and_then(|data| data.attribute("name"))
                    .map(str::to_owned);
            }
            Ok(_) => warnings.push(PptxWarning::new(format!(
                "the notes master {part} has no p:notesMaster root element; it is listed without details"
            ))),
            Err(error) => warnings.push(PptxWarning::new(format!(
                "the notes master {part} could not be parsed ({error}); it is listed without details"
            ))),
        },
    }
    let relationships = read_optional_relationships_as_pptx(archive, part, warnings)?;
    let theme_part = relationships
        .iter()
        .find(|relationship| {
            relationship.kind() == &PptxRelationshipKind::Theme
                && relationship.target_mode() == TargetMode::Internal
        })
        .map(|relationship| relationship.target().to_owned());
    Ok(NotesMasterRef::new(part.to_owned(), name, theme_part))
}

/// Reads the relationships of an optional part, resolving internal targets.
fn read_optional_relationships_as_pptx<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part: &str,
    warnings: &mut Vec<PptxWarning>,
) -> Result<Vec<PptxRelationship>, PptxError> {
    let relationships_part = relationships_part_name(part);
    let raw = match read_relationships_optional(archive, &relationships_part) {
        Ok(raw) => raw,
        Err(error) => {
            warnings.push(PptxWarning::new(format!(
                "the relationships part {relationships_part} could not be parsed ({error}); its relationships are unavailable"
            )));
            return Ok(Vec::new());
        }
    };
    raw.into_iter()
        .map(|relationship| to_relationship(part, relationship))
        .collect()
}

/// Converts a package relationship into a resolved public relationship.
fn to_relationship(
    base_part: &str,
    relationship: Relationship,
) -> Result<PptxRelationship, PptxError> {
    let target = match relationship.target_mode {
        TargetMode::Internal => resolve_part_target(base_part, &relationship.target)?,
        TargetMode::External => relationship.target.clone(),
    };
    let kind = relationship_kind(&relationship.relationship_type);
    Ok(PptxRelationship::new(
        relationship.id,
        relationship.relationship_type,
        target,
        relationship.target_mode,
        kind,
    ))
}

/// Maps a relationship type URI to its role.
fn relationship_kind(relationship_type: &str) -> PptxRelationshipKind {
    match relationship_type_suffix(relationship_type) {
        "slideLayout" => PptxRelationshipKind::SlideLayout,
        "slideMaster" => PptxRelationshipKind::SlideMaster,
        "notesSlide" => PptxRelationshipKind::NotesSlide,
        "notesMaster" => PptxRelationshipKind::NotesMaster,
        "theme" => PptxRelationshipKind::Theme,
        "image" => PptxRelationshipKind::Image,
        "chart" => PptxRelationshipKind::Chart,
        "audio" | "video" | "media" => PptxRelationshipKind::Media,
        "oleObject" => PptxRelationshipKind::OleObject,
        "diagramData" | "diagramLayout" | "diagramQuickStyle" | "diagramColors"
        | "diagramDrawing" => PptxRelationshipKind::Diagram,
        "hyperlink" => PptxRelationshipKind::Hyperlink,
        "comments" | "commentAuthors" => PptxRelationshipKind::Comment,
        _ => PptxRelationshipKind::Other(relationship_type.to_owned()),
    }
}

/// Maps a relationship role to the kind recorded for preserved parts.
fn preserved_kind(kind: &PptxRelationshipKind) -> Option<PreservedPartKind> {
    match kind {
        PptxRelationshipKind::Image => Some(PreservedPartKind::Image),
        PptxRelationshipKind::Media => Some(PreservedPartKind::Media),
        PptxRelationshipKind::Chart => Some(PreservedPartKind::Chart),
        PptxRelationshipKind::Diagram => Some(PreservedPartKind::Diagram),
        PptxRelationshipKind::OleObject => Some(PreservedPartKind::OleObject),
        PptxRelationshipKind::Comment => Some(PreservedPartKind::Comment),
        PptxRelationshipKind::SlideLayout
        | PptxRelationshipKind::SlideMaster
        | PptxRelationshipKind::NotesSlide
        | PptxRelationshipKind::NotesMaster
        | PptxRelationshipKind::Theme
        | PptxRelationshipKind::Hyperlink
        | PptxRelationshipKind::Other(_) => None,
    }
}

/// Adds a preserved part unless the same part was already recorded.
fn record_preserved(
    preserved_parts: &mut Vec<PreservedPart>,
    part: &str,
    kind: PreservedPartKind,
    scope: Option<&str>,
) {
    if preserved_parts
        .iter()
        .any(|existing| existing.part() == part)
    {
        return;
    }
    preserved_parts.push(PreservedPart::new(
        part.to_owned(),
        kind,
        scope.map(str::to_owned),
    ));
}

/// Parses a `p:bg` background.
fn parse_background(background: &Node) -> Option<Background> {
    if let Some(properties) = background.child("bgPr") {
        if let Some(color) = solid_fill_color(properties) {
            return Some(Background::Solid(color));
        }
        let form = properties
            .children()
            .first()
            .map_or_else(|| "bgPr".to_owned(), |child| child.name().to_owned());
        return Some(Background::Other(form));
    }
    let reference = background.child("bgRef")?;
    Some(Background::StyleReference {
        index: reference.attribute("idx").and_then(parse_u32),
        color: reference.children().first().and_then(color_from_element),
    })
}

/// Warns about package parts this tranche does not model and records them.
///
/// Only central-directory names are inspected, so nothing is decompressed and
/// these features never fail an import.
fn scan_unsupported_parts<R: Read + Seek>(
    archive: &ZipArchive<R>,
    warnings: &mut Vec<PptxWarning>,
    preserved_parts: &mut Vec<PreservedPart>,
) -> Result<(), PptxError> {
    let mut macros = Vec::new();
    let mut ole_objects = Vec::new();
    let mut ink_parts = Vec::new();
    let mut comment_parts = Vec::new();
    let mut external_links = Vec::new();
    for name in archive.file_names() {
        let name = name.map_err(|error| PptxError::InvalidZip(error.to_string()))?;
        let lower = name.to_ascii_lowercase();
        if lower.contains("vbaproject") {
            macros.push(name.to_string());
        } else if lower.starts_with("ppt/embeddings/") {
            ole_objects.push(name.to_string());
        } else if lower.starts_with("ppt/ink/") || lower.ends_with(".ink") {
            ink_parts.push(name.to_string());
        } else if lower.starts_with("ppt/comments/") || lower.ends_with("commentauthors.xml") {
            comment_parts.push(name.to_string());
        } else if lower.starts_with("ppt/externallinks/") {
            external_links.push(name.to_string());
        }
    }
    let groups = [
        (
            &mut macros,
            PreservedPartKind::Macro,
            "VBA project",
            "they are preserved but never parsed or executed",
        ),
        (
            &mut ole_objects,
            PreservedPartKind::OleObject,
            "embedded OLE object",
            "they are preserved but not imported",
        ),
        (
            &mut ink_parts,
            PreservedPartKind::Ink,
            "ink",
            "it is preserved but not imported",
        ),
        (
            &mut comment_parts,
            PreservedPartKind::Comment,
            "comment",
            "they are preserved but not imported",
        ),
        (
            &mut external_links,
            PreservedPartKind::ExternalLink,
            "external-link",
            "the links are preserved but not resolved",
        ),
    ];
    for (names, kind, label, verb) in groups {
        names.sort();
        for name in names.iter() {
            record_preserved(preserved_parts, name, kind.clone(), None);
        }
        if let Some(first) = names.first() {
            warnings.push(PptxWarning::new(format!(
                "{} {label} part(s) are present, starting with {first}; {verb}",
                names.len()
            )));
        }
    }
    Ok(())
}
