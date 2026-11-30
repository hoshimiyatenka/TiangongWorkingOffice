// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Presentation part parsing: slide size, slide order and master lists.
//!
//! Only the declarations are read here. Slide, layout, master, notes and theme
//! parts are resolved later through relationships, so a package that uses
//! custom part names resolves exactly like a conventional one.

use crate::error::{PptxError, PptxWarning};
use crate::model::SlideSize;
use crate::xml::{Node, invalid_package, parse_i64, parse_tree};

/// One `p:sldId` entry: presentation order comes from this list.
#[derive(Debug, Clone)]
pub(crate) struct SlideDeclaration {
    /// The numeric `p:sldId/@id`, kept for diagnostics only.
    pub(crate) id: Option<String>,
    /// The `r:id` of the slide relationship.
    pub(crate) relationship_id: String,
}

/// What the presentation part declares.
#[derive(Debug, Default)]
pub(crate) struct PresentationDeclarations {
    pub(crate) slide_size: Option<SlideSize>,
    pub(crate) slides: Vec<SlideDeclaration>,
    pub(crate) masters: Vec<String>,
    pub(crate) notes_master: Option<String>,
}

/// Parses a presentation part.
///
/// A missing `p:sldSz` leaves the slide size unknown; a `p:sldSz` whose
/// extents are not integers is reported as a warning and treated as unknown,
/// because the slide content is still readable. A slide list entry without a
/// relationship id is a structural error.
pub(crate) fn parse_presentation(
    part: &str,
    xml: &[u8],
    warnings: &mut Vec<PptxWarning>,
) -> Result<PresentationDeclarations, PptxError> {
    let root = parse_tree(part, xml)?;
    if root.name() != "presentation" {
        return Err(invalid_package(
            part,
            "the root element must be p:presentation",
        ));
    }
    let slide_size = match root.child("sldSz") {
        None => None,
        Some(size) => parse_slide_size(size, part, warnings),
    };
    let slides = match root.child("sldIdLst") {
        None => Vec::new(),
        Some(list) => list
            .children_named("sldId")
            .map(|slide| {
                let relationship_id = slide
                    .prefixed_attribute_local("id")
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        invalid_package(part, "a p:sldId entry has no r:id relationship id")
                    })?;
                Ok(SlideDeclaration {
                    id: slide.attribute("id").map(str::to_owned),
                    relationship_id,
                })
            })
            .collect::<Result<Vec<_>, PptxError>>()?,
    };
    let masters = relationship_id_list(&root, "sldMasterIdLst", "sldMasterId");
    let notes_master = relationship_id_list(&root, "notesMasterIdLst", "notesMasterId")
        .into_iter()
        .next();
    Ok(PresentationDeclarations {
        slide_size,
        slides,
        masters,
        notes_master,
    })
}

/// Parses `p:sldSz`.
fn parse_slide_size(size: &Node, part: &str, warnings: &mut Vec<PptxWarning>) -> Option<SlideSize> {
    let width = size.attribute("cx").and_then(parse_i64);
    let height = size.attribute("cy").and_then(parse_i64);
    match (width, height) {
        (Some(width), Some(height)) => Some(SlideSize::new(
            crate::model::Emu::new(width),
            crate::model::Emu::new(height),
            size.attribute("type").map(str::to_owned),
        )),
        _ => {
            warnings.push(PptxWarning::new(format!(
                "the slide size in {part} is not a pair of integers; the slide size is unavailable"
            )));
            None
        }
    }
}

/// Reads the relationship ids of a `...IdLst` child.
fn relationship_id_list(root: &Node, list: &str, entry: &str) -> Vec<String> {
    root.child(list)
        .map(|list| {
            list.children_named(entry)
                .filter_map(|entry| entry.prefixed_attribute_local("id"))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}
