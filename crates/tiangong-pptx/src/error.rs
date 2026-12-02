// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Errors and non-fatal warnings produced by the PPTX importer.

use std::fmt;
use std::io;

/// Errors returned while reading a PPTX package.
///
/// Every variant is recoverable by the caller: import never panics on
/// malformed input, and a package is only rejected when a required part is
/// missing, unreadable, too large or structurally invalid. Optional parts
/// (notes, layouts, masters, themes) and unsupported features (charts,
/// SmartArt, OLE objects, media, VBA, comments) are reported through
/// [`PptxWarning`] instead and never fail an import.
#[derive(Debug)]
pub enum PptxError {
    /// A filesystem or in-memory I/O operation failed.
    Io(io::Error),
    /// The input is not a readable ZIP archive.
    InvalidZip(String),
    /// An OOXML XML part is malformed.
    InvalidXml {
        /// Package part that could not be parsed.
        part: String,
        /// Why parsing failed.
        reason: String,
    },
    /// A package part or relationship is present but structurally wrong.
    InvalidPackage {
        /// Package part that failed validation.
        part: String,
        /// Why the part is invalid.
        reason: String,
    },
    /// The package has no internal `officeDocument` relationship.
    MissingMainDocumentRelationship,
    /// The main presentation part has a content type outside this crate's scope.
    UnsupportedContentType(String),
    /// A required package part does not exist.
    MissingPart {
        /// Part name that could not be found in the archive.
        part: String,
    },
    /// A shape transform is present but not a valid DrawingML transform.
    ///
    /// The importer fails instead of dropping the transform, because a shape
    /// without its position or extent would silently move on screen. Absent
    /// geometry is not an error: placeholders legitimately inherit it.
    InvalidShapeGeometry {
        /// Package part holding the shape.
        part: String,
        /// Why the geometry is invalid.
        reason: String,
    },
    /// A package feature is recognized but cannot be imported.
    ///
    /// This variant is reserved for features that make the requested import
    /// impossible; unsupported content that is merely preserved is reported as
    /// a [`PptxWarning`] instead.
    UnsupportedFeature {
        /// Why the feature is unsupported.
        reason: String,
    },
}

impl fmt::Display for PptxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::InvalidZip(reason) => write!(formatter, "invalid PPTX ZIP package: {reason}"),
            Self::InvalidXml { part, reason } => {
                write!(formatter, "malformed XML in {part}: {reason}")
            }
            Self::InvalidPackage { part, reason } => {
                write!(formatter, "invalid OOXML package part {part}: {reason}")
            }
            Self::MissingMainDocumentRelationship => write!(
                formatter,
                "the package has no internal officeDocument relationship in _rels/.rels"
            ),
            Self::UnsupportedContentType(content_type) => write!(
                formatter,
                "the presentation content type is unsupported: {content_type}"
            ),
            Self::MissingPart { part } => {
                write!(formatter, "required package part is missing: {part}")
            }
            Self::InvalidShapeGeometry { part, reason } => {
                write!(formatter, "invalid shape geometry in {part}: {reason}")
            }
            Self::UnsupportedFeature { reason } => {
                write!(formatter, "unsupported PPTX feature: {reason}")
            }
        }
    }
}

impl std::error::Error for PptxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PptxError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// A non-fatal observation made while importing a PPTX package.
///
/// Warnings describe content that is preserved but not modelled (pictures,
/// charts, SmartArt, OLE objects, media, ink, comments), package features
/// outside this tranche (VBA, external links) and optional parts that are
/// declared but unreadable. The order is deterministic for a given package:
/// package-level warnings come first, then warnings for each slide in slide
/// order, then layout, master and theme warnings.
///
/// Slide numbers in warning text count from 1, while [`Slide::index`] counts
/// from 0.
///
/// [`Slide::index`]: crate::Slide::index
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PptxWarning {
    message: String,
}

impl PptxWarning {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Returns the human-readable warning text.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for PptxWarning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
