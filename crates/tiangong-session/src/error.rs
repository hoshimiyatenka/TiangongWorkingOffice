// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Session errors and the unified warning type.

use std::fmt;
use std::io;
use std::path::PathBuf;

use tiangong_docx::DocxError;
use tiangong_pptx::{PptxEditError, PptxError};
use tiangong_xlsx::XlsxError;

use crate::detect::{DocumentFormat, LegacyFormat};

/// One importer or writer failure from a format crate.
///
/// The session wraps the three crates, so this enum keeps the typed source error
/// instead of flattening it to a string. The variant always matches the
/// [`DocumentFormat`] the operation was performed for.
#[derive(Debug)]
#[non_exhaustive]
pub enum FormatError {
    /// A `tiangong-docx` operation failed.
    Word(DocxError),
    /// A `tiangong-xlsx` operation failed.
    Spreadsheet(XlsxError),
    /// A `tiangong-pptx` operation failed.
    Presentation(PptxError),
    /// A `tiangong-pptx` editor operation failed.
    ///
    /// The editor reports the failures of its own edits and of its atomic
    /// writer — a refused edit, a missing parent directory, a rejected
    /// replacement image — which have no [`PptxError`] equivalent. Opening a
    /// presentation through the editor can also produce this variant, because
    /// the editor validates the package as a writer would.
    PresentationEdit(PptxEditError),
}

impl FormatError {
    /// Returns the document family of this failure.
    #[must_use]
    pub fn format(&self) -> DocumentFormat {
        match self {
            Self::Word(_) => DocumentFormat::Word,
            Self::Spreadsheet(_) => DocumentFormat::Spreadsheet,
            Self::Presentation(_) | Self::PresentationEdit(_) => DocumentFormat::Presentation,
        }
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Word(error) => error.fmt(formatter),
            Self::Spreadsheet(error) => error.fmt(formatter),
            Self::Presentation(error) => error.fmt(formatter),
            Self::PresentationEdit(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for FormatError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Word(error) => Some(error),
            Self::Spreadsheet(error) => Some(error),
            Self::Presentation(error) => Some(error),
            Self::PresentationEdit(error) => Some(error),
        }
    }
}

/// A non-fatal finding about an open document.
///
/// Every warning of the format crates becomes one entry tagged with the family
/// it came from, so a frontend can show one list without knowing which importer
/// produced the message. Warnings are rebuilt from the current document on every
/// call, in deterministic import order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionWarning {
    format: DocumentFormat,
    message: String,
}

impl SessionWarning {
    /// Creates a warning for one family.
    #[must_use]
    pub fn new(format: DocumentFormat, message: impl Into<String>) -> Self {
        Self {
            format,
            message: message.into(),
        }
    }

    /// Returns the family this warning describes.
    #[must_use]
    pub fn format(&self) -> DocumentFormat {
        self.format
    }

    /// Returns the human-readable warning text.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for SessionWarning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.format, self.message)
    }
}

/// Why a file could not be classified.
#[derive(Debug)]
#[non_exhaustive]
pub enum FormatDetectError {
    /// The file could not be read.
    Io(io::Error),
    /// The input is empty.
    EmptySource,
    /// The input does not start with a ZIP signature.
    ///
    /// Plain text, images and the legacy binary Office formats all land here.
    NotAnOoxmlPackage,
    /// The extension names a legacy binary Office format.
    LegacyFormat {
        /// The legacy family the extension names.
        format: LegacyFormat,
        /// The extension as it appears on the path, lowercased.
        extension: String,
    },
    /// The container is a ZIP archive but the OPC metadata is unusable.
    CorruptPackage {
        /// The first importer failure, verbatim.
        reason: String,
    },
    /// The main part declares a content type outside all three families.
    UnknownContentType {
        /// The declared content type.
        content_type: String,
    },
}

impl fmt::Display for FormatDetectError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::EmptySource => formatter.write_str("the source is empty and cannot be a package"),
            Self::NotAnOoxmlPackage => formatter.write_str(
                "the input is not a ZIP container, so it is not a DOCX, XLSX or PPTX package",
            ),
            Self::LegacyFormat { format, extension } => write!(
                formatter,
                "the .{extension} extension names a {format}, and the binary Office formats are not supported; save the file as OOXML first"
            ),
            Self::CorruptPackage { reason } => write!(
                formatter,
                "the ZIP container is readable but no OOXML package could be resolved: {reason}"
            ),
            Self::UnknownContentType { content_type } => write!(
                formatter,
                "the main part declares the content type {content_type}, which is not a word-processing, spreadsheet or presentation main part"
            ),
        }
    }
}

impl std::error::Error for FormatDetectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for FormatDetectError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Why a session operation failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum SessionError {
    /// The source or destination could not be read or written.
    Io(io::Error),
    /// The format could not be detected.
    Detect(FormatDetectError),
    /// The package belongs to `format` but the importer rejected it.
    Import {
        /// The detected family.
        format: DocumentFormat,
        /// The importer failure.
        source: FormatError,
    },
    /// A write to `path` failed; the previous file was left unchanged.
    Save {
        /// The family that was written.
        format: DocumentFormat,
        /// The destination that was attempted.
        path: PathBuf,
        /// The writer failure.
        source: FormatError,
    },
    /// This tranche cannot write the family, or cannot revert it.
    ///
    /// The destination is not opened, created or replaced in this case.
    UnsupportedSave {
        /// The family that was asked to save or revert.
        format: DocumentFormat,
        /// Why the operation is unavailable.
        reason: String,
    },
    /// The destination extension names a different Office format.
    ExtensionMismatch {
        /// The family the session holds.
        session: DocumentFormat,
        /// The rejected destination.
        path: PathBuf,
        /// The extension of the rejected destination, lowercased.
        extension: String,
    },
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::Detect(error) => error.fmt(formatter),
            Self::Import { format, source } => {
                write!(formatter, "importing the {format} failed: {source}")
            }
            Self::Save {
                format,
                path,
                source,
            } => write!(
                formatter,
                "saving the {format} to {} failed: {source}",
                path.display()
            ),
            Self::UnsupportedSave { format, reason } => {
                write!(formatter, "unavailable for the {format}: {reason}")
            }
            Self::ExtensionMismatch {
                session,
                path,
                extension,
            } => write!(
                formatter,
                "refusing to write a {session} as .{extension} ({}); the destination extension names a different format",
                path.display()
            ),
        }
    }
}

impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Detect(error) => Some(error),
            Self::Import { source, .. } | Self::Save { source, .. } => Some(source),
            Self::UnsupportedSave { .. } | Self::ExtensionMismatch { .. } => None,
        }
    }
}

impl From<io::Error> for SessionError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
