// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The document enum and the two session state values.

use std::fmt;
use std::time::SystemTime;

use tiangong_docx::ImportedDocx;
use tiangong_pptx::PptxEditor;
use tiangong_xlsx::EditableWorkbook;

use crate::detect::DocumentFormat;
use crate::error::SessionWarning;

/// The editable document a session holds.
///
/// Every variant carries the format crate's editable type, so an edit made
/// through [`SessionDocument::as_spreadsheet_mut`] or
/// [`SessionDocument::as_presentation_mut`] is what the session's next save
/// writes; there is no second copy that could go stale. The variant is decided
/// by the package content, never by the file extension.
///
/// The DOCX variant is the import itself because [`ImportedDocx`] is already
/// the editable DOCX type; the spreadsheet and presentation crates separate
/// their read-only import from an editor, so those variants hold the editor.
// A session owns exactly one document, so the enum is never stored in bulk and is
// moved at most a few times per session; boxing each variant would add an
// allocation to every accessor to save a few hundred bytes.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
#[non_exhaustive]
pub enum SessionDocument {
    /// An editable DOCX import with its fidelity package snapshot.
    Word(ImportedDocx),
    /// An editable XLSX workbook with its package snapshot and edit trail.
    Spreadsheet(EditableWorkbook),
    /// An editable PPTX presentation with its package snapshot and edit trail.
    Presentation(PptxEditor),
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

    /// Borrows the XLSX workbook, if this is a spreadsheet.
    ///
    /// The return type is the editable workbook, whose [`EditableWorkbook::workbook`]
    /// view is the model the read-only importer used to expose.
    #[must_use]
    pub fn as_spreadsheet(&self) -> Option<&EditableWorkbook> {
        match self {
            Self::Spreadsheet(workbook) => Some(workbook),
            _ => None,
        }
    }

    /// Borrows the XLSX workbook for editing, if this is a spreadsheet.
    ///
    /// The edit is not marked modified by itself: call
    /// [`crate::Session::mark_modified`] when the edit is done. A cancelled
    /// edit needs no rollback because it never left the in-memory workbook.
    pub fn as_spreadsheet_mut(&mut self) -> Option<&mut EditableWorkbook> {
        match self {
            Self::Spreadsheet(workbook) => Some(workbook),
            _ => None,
        }
    }

    /// Borrows the PPTX presentation, if this is a presentation.
    ///
    /// The return type is the editable editor; [`PptxEditor::source`] is the
    /// import it was built from.
    #[must_use]
    pub fn as_presentation(&self) -> Option<&PptxEditor> {
        match self {
            Self::Presentation(presentation) => Some(presentation),
            _ => None,
        }
    }

    /// Borrows the PPTX presentation for editing, if this is a presentation.
    ///
    /// The edit is not marked modified by itself: call
    /// [`crate::Session::mark_modified`] when the edit is done.
    pub fn as_presentation_mut(&mut self) -> Option<&mut PptxEditor> {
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

    /// Consumes the value and returns the XLSX workbook, if this is a
    /// spreadsheet.
    #[must_use]
    pub fn into_spreadsheet(self) -> Option<EditableWorkbook> {
        match self {
            Self::Spreadsheet(workbook) => Some(workbook),
            _ => None,
        }
    }

    /// Consumes the value and returns the PPTX presentation, if this is a
    /// presentation.
    #[must_use]
    pub fn into_presentation(self) -> Option<PptxEditor> {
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
