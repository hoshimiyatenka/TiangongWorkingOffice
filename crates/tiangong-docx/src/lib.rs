// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! UI-independent plain-text DOCX support for Tiangong Office.
//!
//! The supported import scope is visible text organized as WordprocessingML
//! paragraphs and runs. Import resolves the main document through the OPC root
//! relationship and content-type declaration. Structures that cannot be
//! represented by [`Document`] are rejected instead of flattened.
//!
//! [`Editor`] provides stateful grapheme-aligned editing with incremental undo/redo.`n//!`n//! Use [`import_docx`] or [`import_docx_file`] to obtain an editable
//! [`ImportedDocx`], and [`write_new_docx`] or [`write_new_docx_file`] to create
//! a new package. There is deliberately no operation that writes the source
//! document back in place.

#![forbid(unsafe_code)]

mod document;
mod docx;
mod editor;

pub use document::{Document, Paragraph, TextRun};
pub use docx::{
    DocxError, ImportedDocx, import_docx, import_docx_file, write_new_docx, write_new_docx_file,
};
pub use editor::{
    DEFAULT_HISTORY_BUDGET_BYTES, DEFAULT_MAX_HISTORY_TRANSACTIONS, EditError, EditOutcome, Editor,
    HistoryStats, TextPosition, TextRange,
};
