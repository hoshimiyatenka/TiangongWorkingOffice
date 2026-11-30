// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The document enum and the two session state values.

use std::fmt;
use std::time::SystemTime;

use tiangong_docx::ImportedDocx;
use tiangong_pptx::ImportedPptx;
use tiangong_xlsx::ImportedXlsx;

use crate::detect::DocumentFormat;
use crate::error::SessionWarning;

/// The imported document a session holds.
///
/// The variant is decided by the package content, never by the file extension.
// A session owns exactly one document, so the enum is never stored in bulk and is
// moved at most a few times per session; boxing each variant would add an
// allocation to every accessor to save a few hundred bytes.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum SessionDocument {
    /// An editable DOCX import with its fidelity package snapshot.
    Word(ImportedDocx),
    /// A read-only XLSX import with its package snapshot.
    Spreadsheet(ImportedXlsx),
    /// A read-only PPTX import with its package snapshot.
    Presentation(ImportedPptx),
}

impl SessionDocument {
    /// Returns the document family of this value.
    #[must_use]
    pub fn format(&self) -> DocumentFormat {
        match self {
            Self::Word(_) => DocumentFormat::Word,
            Self::Spreadsheet(_) => DocumentFormat::Spreadsheet,
            Self::Presentation(_) => DocumentFormat::Presentation,
        }
    }

    /// Borrows the DOCX import, if this is a word document.
    #[must_use]
    pub fn as_word(&self) -> Option<&ImportedDocx> {
        match self {
            Self::Word(document) => Some(document),
            _ => None,
        }
    }

    /// Borrows the XLSX import, if this is a spreadsheet.
    #[must_use]
    pub fn as_spreadsheet(&self) -> Option<&ImportedXlsx> {
        match self {
            Self::Spreadsheet(workbook) => Some(workbook),
            _ => None,
        }
    }

    /// Borrows the PPTX import, if this is a presentation.
    #[must_use]
    pub fn as_presentation(&self) -> Option<&ImportedPptx> {
        match self {
            Self::Presentation(presentation) => Some(presentation),
            _ => None,
        }
    }

    /// Consumes the value and returns the DOCX import, if this is a word
    /// document.
    #[must_use]
    pub fn into_word(self) -> Option<ImportedDocx> {
        match self {
            Self::Word(document) => Some(document),
            _ => None,
        }
    }

    /// Consumes the value and returns the XLSX import, if this is a
    /// spreadsheet.
    #[must_use]
    pub fn into_spreadsheet(self) -> Option<ImportedXlsx> {
        match self {
            Self::Spreadsheet(workbook) => Some(workbook),
            _ => None,
        }
    }

    /// Consumes the value and returns the PPTX import, if this is a
    /// presentation.
    #[must_use]
    pub fn into_presentation(self) -> Option<ImportedPptx> {
        match self {
            Self::Presentation(presentation) => Some(presentation),
            _ => None,
        }
    }

    /// Returns the warnings of the wrapped import, tagged with their family.
    ///
    /// The list is rebuilt on every call, so it always describes the current
    /// document. Order is the importer's deterministic order.
    #[must_use]
    pub fn warnings(&self) -> Vec<SessionWarning> {
        match self {
            Self::Word(document) => document
                .warnings()
                .iter()
                .map(|warning| SessionWarning::new(DocumentFormat::Word, warning.message()))
                .collect(),
            Self::Spreadsheet(workbook) => workbook
                .warnings()
                .iter()
                .map(|warning| SessionWarning::new(DocumentFormat::Spreadsheet, warning.message()))
                .collect(),
            Self::Presentation(presentation) => presentation
                .warnings()
                .iter()
                .map(|warning| SessionWarning::new(DocumentFormat::Presentation, warning.message()))
                .collect(),
        }
    }
}

impl fmt::Display for SessionDocument {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.format().display_name())
    }
}

/// Whether the in-memory document differs from the saved file.
///
/// The state is explicit: a session never inspects the model to guess. An edit
/// through [`crate::Session::word_editor`] is only visible after
/// [`crate::Session::commit_word_editor`], and a caller that edits by other means
/// calls [`crate::Session::mark_modified`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DocumentState {
    /// The document matches what this session last opened or saved.
    #[default]
    Clean,
    /// The document has edits that no save has written yet.
    Modified,
}

impl DocumentState {
    /// Returns whether the document has unsaved edits.
    #[must_use]
    pub const fn is_modified(self) -> bool {
        matches!(self, Self::Modified)
    }

    /// Returns whether the document has no unsaved edits.
    #[must_use]
    pub const fn is_clean(self) -> bool {
        matches!(self, Self::Clean)
    }
}

impl fmt::Display for DocumentState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Clean => "clean",
            Self::Modified => "modified",
        })
    }
}

/// What the last save attempt of this session did.
///
/// A fresh session is [`SaveState::NotSaved`]: it opened a file but has not
/// written one. A successful [`crate::Session::save`],
/// [`crate::Session::save_as`], [`crate::Session::mark_saved`] or autosave copy
/// records [`SaveState::Saved`] with the wall-clock time of the write. A failed
/// write records [`SaveState::Failed`] with the writer's message and leaves the
/// document and the previous file untouched.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum SaveState {
    /// No save attempt has succeeded or failed in this session.
    #[default]
    NotSaved,
    /// The last save attempt succeeded.
    Saved {
        /// When the successful write finished.
        at: SystemTime,
    },
    /// The last save attempt failed.
    Failed {
        /// The writer's message, verbatim.
        message: String,
    },
}

impl SaveState {
    /// Returns whether the last save attempt succeeded.
    #[must_use]
    pub fn is_saved(&self) -> bool {
        matches!(self, Self::Saved { .. })
    }

    /// Returns the time of the last successful save.
    #[must_use]
    pub fn saved_at(&self) -> Option<SystemTime> {
        match self {
            Self::Saved { at } => Some(*at),
            Self::NotSaved | Self::Failed { .. } => None,
        }
    }

    /// Returns the message of the last failed save.
    #[must_use]
    pub fn failure(&self) -> Option<&str> {
        match self {
            Self::Failed { message } => Some(message),
            Self::NotSaved | Self::Saved { .. } => None,
        }
    }
}

impl fmt::Display for SaveState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSaved => formatter.write_str("not saved"),
            Self::Saved { at } => match at.duration_since(SystemTime::UNIX_EPOCH) {
                Ok(elapsed) => write!(formatter, "saved at unix time {}", elapsed.as_secs()),
                Err(_) => formatter.write_str("saved"),
            },
            Self::Failed { message } => write!(formatter, "save failed: {message}"),
        }
    }
}
