// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Errors and non-fatal warnings produced by the XLSX importer and editor.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Errors returned while reading or writing an XLSX package.
///
/// Every variant is recoverable by the caller: import never panics on
/// malformed input, and a package is only rejected when a required part is
/// missing, unreadable, too large or structurally invalid. Unsupported
/// features (charts, pivot tables, VBA, external links) are reported through
/// [`XlsxWarning`] instead and never fail an import.
#[derive(Debug)]
pub enum XlsxError {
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
    /// The main workbook part has a content type outside this crate's scope.
    UnsupportedContentType(String),
    /// A required package part does not exist.
    MissingPart {
        /// Part name that could not be found in the archive.
        part: String,
    },
    /// A package feature is recognized but not imported.
    ///
    /// This variant is reserved for features that make the requested import
    /// impossible; unsupported content that is merely preserved is reported as
    /// a [`XlsxWarning`] instead.
    UnsupportedFeature {
        /// Why the feature is unsupported.
        reason: String,
    },
    /// An A1 cell reference or range is malformed or out of bounds.
    InvalidCellReference {
        /// The rejected reference, verbatim.
        reference: String,
        /// Why the reference is invalid.
        reason: String,
    },
    /// A value handed to the editor cannot be written as cell content.
    InvalidCellInput {
        /// Why the input was rejected.
        reason: String,
    },
    /// An edit targeted a cell that is covered by a merged region but is not
    /// the region's anchor.
    MergedCell {
        /// The rejected cell, in A1 notation.
        cell: String,
        /// The merged region that covers it, in A1 notation.
        region: String,
    },
    /// A workbook or worksheet structural operation was rejected.
    StructuralEdit {
        /// Why the operation was rejected.
        reason: String,
    },
    /// A destination has no usable file name, or names an existing directory.
    InvalidDestination(PathBuf),
    /// The destination's parent directory does not exist.
    MissingParentDirectory(PathBuf),
}

impl fmt::Display for XlsxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::InvalidZip(reason) => write!(formatter, "invalid XLSX ZIP package: {reason}"),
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
                "the workbook content type is unsupported: {content_type}"
            ),
            Self::MissingPart { part } => {
                write!(formatter, "required package part is missing: {part}")
            }
            Self::UnsupportedFeature { reason } => {
                write!(formatter, "unsupported XLSX feature: {reason}")
            }
            Self::InvalidCellReference { reference, reason } => {
                write!(formatter, "invalid cell reference {reference:?}: {reason}")
            }
            Self::InvalidCellInput { reason } => {
                write!(formatter, "the cell value cannot be written: {reason}")
            }
            Self::MergedCell { cell, region } => write!(
                formatter,
                "cell {cell} is covered by the merged region {region} and is not its anchor; write to {region}'s top-left cell instead"
            ),
            Self::StructuralEdit { reason } => {
                write!(formatter, "the structural edit was rejected: {reason}")
            }
            Self::InvalidDestination(path) => write!(
                formatter,
                "the destination {} is not a usable file name",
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

impl std::error::Error for XlsxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for XlsxError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// A non-fatal observation made while importing an XLSX package.
///
/// Warnings describe content that is preserved but not modelled (drawings,
/// charts, images, chartsheets), workbook features outside this tranche
/// (pivot tables, external links, VBA parts) and values that could not be
/// decoded. The order is deterministic for a given package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XlsxWarning {
    message: String,
}

impl XlsxWarning {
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

impl fmt::Display for XlsxWarning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}
