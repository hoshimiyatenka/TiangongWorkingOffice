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
//! [`ImportedDocx`]. Two write strategies are available, with separate payloads
//! and one shared file strategy:
//!
//! - [`write_new_docx`] / [`write_new_docx_file`] create a new minimal
//!   plain-text package from the model. The new package declares its own
//!   `[Content_Types].xml` and `_rels/.rels`.
//! - [`ImportedDocx::write_fidelity_copy`] /
//!   [`ImportedDocx::write_fidelity_copy_file`] copy the original package and
//!   rewrite only changed text nodes, keeping styles, images, tables, content
//!   types and relationship parts intact.
//!
//! The file writers write a temporary file in the destination directory, verify
//! that it is a structurally valid DOCX package, and only then move it over the
//! destination. A failed save therefore leaves an existing destination
//! untouched, and a fidelity copy may safely replace the path it was imported
//! from, because the package is held in memory.
//!
//! Regions that cannot be written back reliably (fields, tracked revisions,
//! drawings, equations, note and comment references) are preserved verbatim but
//! reported through [`ImportedDocx::warnings`], together with XML digital
//! signatures, which any rewrite invalidates. Hyperlink markup, bookmark
//! markers, comment anchors, list numbering and table structure are preserved
//! byte-for-byte while their text — the link text, the text inside and around
//! bookmark ranges, list paragraph text, and table cell paragraph text — stays
//! editable.
//! A table cell paragraph is one model paragraph per document paragraph and is
//! addressed by its position in document order; its `w:pPr`/`w:rPr` and the
//! whole table markup around it are copied verbatim.
//!
//! Since workflow G tranche 4 the header and footer parts that `w:sectPr`
//! references are imported as well: each such part contributes one model
//! paragraph per header/footer paragraph, appended after all body paragraphs in
//! deterministic part order. [`ImportedDocx::paragraph_locations`] reports which
//! paragraphs are body, header or footer paragraphs. Every part keeps its own
//! byte mapping, so a save rewrites only the text nodes of the parts that
//! changed and raw-copies the rest, and a part referenced by several sections is
//! imported and written exactly once.
//!
//! Tranche 5 added the referenced footnotes and endnotes parts and tranche 6 the
//! referenced comments part, appended after the header/footer paragraphs in the
//! order body, headers, footers, footnotes, endnotes, comments. Comment text is
//! editable while the comment anchors, comment references and the `w:id`,
//! `w:author`, `w:date` and `w:initials` metadata of every `w:comment` stay
//! byte-identical.
//!
//! [`ImportedDocx::capabilities`] is the structured view of that editable
//! scope: each optional structure has a stable [`CapabilityId`], a
//! [`CapabilityState`] and a human-readable rule. The matrix, including which
//! items are implemented and which are planned, is documented in
//! `docs/architecture/docx-editable-scope.md`.
//!
//! # Limits, hostile packages and failures
//!
//! Importing is safe for untrusted input. Before any part is decompressed the
//! ZIP container must pass a budget check: at most 4096 entries, at most 512 MiB
//! of declared uncompressed bytes in total, no entry declaring more than 1000:1
//! its compressed size (entries up to 1 MiB are exempt), and a package file of
//! at most 512 MiB. Every part the importer reads is then capped both by its
//! declared size and by the number of bytes actually decompressed: content
//! types and relationship parts 1 MiB, the main document 64 MiB, and header,
//! footer, footnotes, endnotes and comment parts 16 MiB each. XML parts are
//! rejected when they nest deeper than 256 elements, contain a DOCTYPE
//! declaration or a processing instruction, or reference an undeclared entity;
//! `quick-xml` is never configured to expand external entities, and no importer
//! opens a file or a URL. Relationship targets are resolved to package-internal
//! part names, so `..`, absolute paths, backslashes, query strings and fragments
//! cannot reach the filesystem, and an external (`TargetMode="External"`) target
//! is never fetched.
//!
//! Every failure is a [`DocxError`]; nothing in this crate panics on malformed
//! input. The threat model, the per-crate cap table and the remaining risks are
//! documented in `docs/workflows/R-security.md`.

#![forbid(unsafe_code)]

mod capability;
mod document;
mod docx;
mod editor;
mod fidelity;

pub use capability::{Capability, CapabilityId, CapabilityState};
pub use document::{Document, Paragraph, TextRun};
pub use docx::{
    DocxError, HeaderFooterKind, ImportedDocx, ParagraphLocation, import_docx, import_docx_file,
    write_new_docx, write_new_docx_file,
};
pub use editor::{
    BatchOutcome, DEFAULT_HISTORY_BUDGET_BYTES, DEFAULT_MAX_HISTORY_TRANSACTIONS, EditCommand,
    EditError, EditOutcome, Editor, HistoryStats, TextPosition, TextRange,
};
pub use fidelity::FidelityWarning;
