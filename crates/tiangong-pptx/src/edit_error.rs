// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Errors returned by the fidelity PPTX editor.

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::error::PptxError;

/// Errors returned while editing and writing a presentation.
///
/// Every variant is recoverable: an edit that cannot be expressed as a
/// byte-range rewrite of the original package is refused instead of falling
/// back to re-serializing the slide. A refused edit leaves the editor and the
/// source package unchanged.
#[derive(Debug)]
pub enum PptxEditError {
    /// A filesystem or in-memory I/O operation failed.
    Io(io::Error),
    /// The input is not a readable ZIP archive.
    InvalidZip(String),
    /// An OOXML XML part is malformed or cannot be patched safely.
    InvalidXml {
        /// Package part that could not be parsed.
        part: String,
        /// Why parsing or patching failed.
        reason: String,
    },
    /// A package part or relationship is present but structurally wrong.
    InvalidPackage {
        /// Package part that failed validation.
        part: String,
        /// Why the part is invalid.
        reason: String,
    },
    /// Importing a package, or re-importing the edited package, failed.
    Package(PptxError),
    /// A slide index is outside the current presentation.
    SlideOutOfRange {
        /// The requested zero-based index.
        index: usize,
        /// The number of slides the editor currently has.
        slide_count: usize,
    },
    /// No shape with this id exists on the slide.
    ShapeNotFound {
        /// Zero-based slide index.
        slide_index: usize,
        /// The requested `p:cNvPr/@id`.
        shape_id: String,
    },
    /// The requested edit targets a structure this tranche keeps read-only.
    ///
    /// Charts, SmartArt, OLE objects, tables, group transforms, connectors,
    /// notes, masters, layouts, themes, animations and transitions are
    /// preserved byte-for-byte and cannot be edited.
    Unsupported {
        /// Why the edit is refused.
        reason: String,
    },
    /// A shape inside a group cannot be moved or resized by slide coordinates.
    ///
    /// A group declares its own child coordinate space (`a:chOff`/`a:chExt`),
    /// so an offset in slide EMU would silently mean something else. The group
    /// itself is read-only in this tranche.
    GroupChildGeometry {
        /// Zero-based slide index.
        slide_index: usize,
        /// The requested `p:cNvPr/@id`.
        shape_id: String,
    },
    /// Deleting the only slide of a presentation was refused.
    CannotDeleteLastSlide,
    /// A slide is still referenced by a relationship outside the presentation
    /// slide list, so removing it would leave a dangling reference.
    SlideReferenced {
        /// The slide part that was to be deleted.
        part: String,
        /// The part that still references it, for example
        /// `ppt/slides/_rels/slide3.xml.rels`.
        referrer: String,
    },
    /// Replacement text cannot be represented in an XML text node.
    InvalidText {
        /// Why the text is invalid.
        reason: String,
    },
    /// Replacement image bytes cannot be written as a media part.
    InvalidImage {
        /// Why the image is invalid.
        reason: String,
    },
    /// A destination has no usable file name, or names an existing directory.
    InvalidDestination(PathBuf),
    /// The destination's parent directory does not exist.
    MissingParentDirectory(PathBuf),
}

impl fmt::Display for PptxEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::InvalidZip(reason) => {
                write!(formatter, "invalid PPTX ZIP package: {reason}")
            }
            Self::InvalidXml { part, reason } => {
                write!(formatter, "malformed XML in {part}: {reason}")
            }
            Self::InvalidPackage { part, reason } => {
                write!(formatter, "invalid OOXML package part {part}: {reason}")
            }
            Self::Package(error) => {
                write!(
                    formatter,
                    "the edited presentation is not a valid PPTX package: {error}"
                )
            }
            Self::SlideOutOfRange { index, slide_count } => write!(
                formatter,
                "slide index {index} is outside the presentation, which has {slide_count} slide(s)"
            ),
            Self::ShapeNotFound {
                slide_index,
                shape_id,
            } => write!(
                formatter,
                "slide {slide_index} has no shape with id {shape_id:?}"
            ),
            Self::Unsupported { reason } => {
                write!(formatter, "unsupported PPTX edit: {reason}")
            }
            Self::GroupChildGeometry {
                slide_index,
                shape_id,
            } => write!(
                formatter,
                "slide {slide_index}: shape {shape_id:?} is inside a group, whose child coordinate space makes a slide-level offset ambiguous; group transforms are read-only"
            ),
            Self::CannotDeleteLastSlide => write!(
                formatter,
                "the only slide of a presentation cannot be deleted"
            ),
            Self::SlideReferenced { part, referrer } => write!(
                formatter,
                "the slide part {part} is still referenced by {referrer}; it cannot be deleted"
            ),
            Self::InvalidText { reason } => {
                write!(formatter, "replacement text is not usable: {reason}")
            }
            Self::InvalidImage { reason } => {
                write!(formatter, "replacement image is not usable: {reason}")
            }
            Self::InvalidDestination(path) => write!(
                formatter,
                "the destination {} is not a usable file path",
                path.display()
            ),
            Self::MissingParentDirectory(path) => write!(
                formatter,
                "the destination directory {} does not exist",
                path.display()
            ),
        }
    }
}

impl std::error::Error for PptxEditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Package(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PptxEditError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<PptxError> for PptxEditError {
    fn from(error: PptxError) -> Self {
        match error {
            PptxError::Io(error) => Self::Io(error),
            PptxError::InvalidZip(reason) => Self::InvalidZip(reason),
            PptxError::InvalidXml { part, reason } => Self::InvalidXml { part, reason },
            PptxError::InvalidPackage { part, reason } => Self::InvalidPackage { part, reason },
            error => Self::Package(error),
        }
    }
}
