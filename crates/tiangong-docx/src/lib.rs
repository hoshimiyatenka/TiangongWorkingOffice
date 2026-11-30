// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! UI-independent DOCX support for Tiangong Office.
//!
//! The editable model contains ordinary WordprocessingML body paragraphs and
//! their text runs. Import resolves the main document through the OPC root
//! relationship and content-type declaration and retains the original package.
//!
//! [`Editor`] provides stateful grapheme-aligned editing with incremental
//! undo/redo.
//!
//! Use [`import_docx`] or [`import_docx_file`] to obtain an editable
//! [`ImportedDocx`]. Two exports are available:
//!
//! - [`write_new_docx`] / [`write_new_docx_file`] create a new minimal
//!   plain-text package from the model.
//! - [`ImportedDocx::write_fidelity_copy`] /
//!   [`ImportedDocx::write_fidelity_copy_file`] copy the original package and
//!   rewrite only changed text nodes, keeping styles, images, tables and other
//!   parts intact.
//!
//! Regions that cannot be written back reliably (fields, tracked revisions,
//! drawings, equations, note references) are preserved verbatim but reported
//! through [`ImportedDocx::warnings`]. Hyperlinks, bookmarks, comment anchors
//! and list numbering are preserved the same way while the plain text around
//! them stays editable.
//!
//! [`ImportedDocx::capabilities`] is the structured view of that editable
//! scope: each optional structure has a stable [`CapabilityId`], a
//! [`CapabilityState`] and a human-readable rule. The matrix, including which
//! items are implemented and which are planned, is documented in
//! `docs/architecture/docx-editable-scope.md`.
//!
//! There is deliberately no operation that writes the source document in
//! place.

#![forbid(unsafe_code)]

mod capability;
mod document;
mod docx;
mod editor;
mod fidelity;

pub use capability::{Capability, CapabilityId, CapabilityState};
pub use document::{Document, Paragraph, TextRun};
pub use docx::{
    DocxError, ImportedDocx, import_docx, import_docx_file, write_new_docx, write_new_docx_file,
};
pub use editor::{
    BatchOutcome, DEFAULT_HISTORY_BUDGET_BYTES, DEFAULT_MAX_HISTORY_TRANSACTIONS, EditCommand,
    EditError, EditOutcome, Editor, HistoryStats, TextPosition, TextRange,
};
pub use fidelity::FidelityWarning;
