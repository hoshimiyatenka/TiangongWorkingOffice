// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! UI-independent, read-only XLSX (SpreadsheetML/OPC) import for Tiangong Office.
//!
//! [`import_xlsx`] and [`import_xlsx_file`] return an [`ImportedXlsx`] that
//! holds an in-memory snapshot of the original package plus a structured
//! [`Workbook`]:
//!
//! - sheets in workbook order, with their `sheetId`, visibility state
//!   (visible, hidden, very hidden), worksheet part name and kind; chartsheets,
//!   dialogsheets and other non-grid sheets are reported through
//!   [`ImportedXlsx::warnings`] and preserved unparsed;
//! - per worksheet, a sparse cell store keyed by [`CellAddress`] with decoded
//!   values, formula text, merged regions, column widths, row heights, outline
//!   levels and the frozen pane;
//! - the workbook-wide `cellXfs` table with number-format/font/fill/border ids,
//!   alignment basics and the raw custom number formats.
//!
//! The workbook is resolved through `_rels/.rels` (`officeDocument`) and the
//! workbook relationships, so a package whose workbook part is not
//! `xl/workbook.xml` still imports. `[Content_Types].xml` must declare a
//! spreadsheet main content type.
//!
//! # Scope
//!
//! This is the read-only tranche of the spreadsheet workflow. Nothing is
//! written and no visual style is rendered. Dates are not detected: a date
//! serial stays [`CellValue::Number`] even when its number format is a date
//! format. Drawings, charts and images are recorded as
//! [`PreservedPart`]s and never parsed.
//!
//! # Limits, hostile packages and failures
//!
//! Importing is safe for untrusted input. Before any part is decompressed the
//! ZIP container must pass a budget check (at most 4096 entries, at most 1 GiB
//! of declared uncompressed bytes in total, no entry declaring more than 1000:1
//! its compressed size, and a package file of at most 1 GiB). Every parsed part
//! is then capped by its declared size and by the number of bytes actually
//! decompressed (see [`limits`]) and rejected beyond [`limits::MAX_XML_DEPTH`]
//! element nesting. A part that contains a DOCTYPE declaration, a processing
//! instruction or an undeclared entity is rejected, so entity expansion and
//! external references are impossible. Relationship targets are resolved to
//! package-internal part names: `..`, absolute paths, backslashes, query strings
//! and fragments are rejected, and an external sheet target fails the import
//! instead of being fetched. A malformed part is reported as
//! [`XlsxError::InvalidPackage`] or [`XlsxError::InvalidXml`]; nothing panics.
//!
//! The threat model, the per-crate cap table and the remaining risks are
//! documented in `docs/workflows/R-security.md`.

#![forbid(unsafe_code)]

mod address;
mod error;
mod import;
mod model;
mod package;
mod shared_strings;
mod styles;
mod workbook;
mod worksheet;
mod xml;

pub use address::{CellAddress, CellRange, MAX_COLUMN_INDEX, MAX_ROW_INDEX};
pub use error::{XlsxError, XlsxWarning};
pub use import::{ImportedXlsx, import_xlsx, import_xlsx_file};
pub use model::{
    Cell, CellAlignment, CellFormat, CellValue, ColumnInfo, Formula, FormulaKind, PaneState,
    PreservedPart, PreservedPartKind, RowInfo, Sheet, SheetKind, SheetPane, SheetRelationship,
    SheetRelationshipKind, SheetVisibility, Styles, TargetMode, Workbook, Worksheet,
};

/// Uncompressed size caps applied while importing an XLSX package.
///
/// A cap is enforced twice: against the size declared in the ZIP central
/// directory and against the number of bytes actually decompressed. A part that
/// exceeds its cap produces [`XlsxError::InvalidPackage`] with the part name.
///
/// The container itself is bounded as well, before any part is decompressed: at
/// most [`limits::MAX_ZIP_ENTRIES`] entries, at most [`limits::MAX_DECLARED_PACKAGE_BYTES`]
/// declared uncompressed bytes in total, no entry above
/// [`limits::MAX_ENTRY_COMPRESSION_RATIO`]:1, unique entry names, and a package file of
/// at most [`limits::MAX_PACKAGE_BYTES`]. Every XML part is additionally rejected beyond
/// [`limits::MAX_XML_DEPTH`] element nesting. See `docs/workflows/R-security.md`.
pub mod limits {
    /// `[Content_Types].xml`.
    pub const CONTENT_TYPES_BYTES: u64 = 1024 * 1024;
    /// Any `.rels` part, including the root, workbook, sheet and drawing ones.
    pub const RELATIONSHIPS_BYTES: u64 = 1024 * 1024;
    /// The workbook part (typically `xl/workbook.xml`).
    pub const WORKBOOK_BYTES: u64 = 16 * 1024 * 1024;
    /// The shared-string table (`xl/sharedStrings.xml`).
    pub const SHARED_STRINGS_BYTES: u64 = 64 * 1024 * 1024;
    /// One worksheet part.
    pub const WORKSHEET_BYTES: u64 = 128 * 1024 * 1024;
    /// The styles part (`xl/styles.xml`).
    pub const STYLES_BYTES: u64 = 16 * 1024 * 1024;
    /// Maximum XML element nesting accepted in one part.
    ///
    /// A worksheet nests about 6 to 10 elements deep (worksheet, sheetData, row,
    /// cell, value, rich-text runs). 256 is far above any real part and low
    /// enough that a deliberately deep document is rejected rather than parsed.
    pub const MAX_XML_DEPTH: usize = 256;
    /// Maximum number of attributes accepted on one XML element.
    ///
    /// `quick-xml` checks a start tag for duplicate attribute names with a linear
    /// scan per attribute, so an element with N attributes costs O(N^2)
    /// comparisons (RUSTSEC-2026-0194). A real SpreadsheetML element carries
    /// fewer than 10 attributes, and 1024 keeps the worst case at about half a
    /// million byte comparisons.
    pub const MAX_XML_ATTRIBUTES: usize = 1024;
    /// Maximum number of ZIP entries a package may contain.
    ///
    /// A workbook has a handful of parts per sheet; 4096 leaves room for very
    /// large workbooks with drawings, charts and images.
    pub const MAX_ZIP_ENTRIES: usize = 4096;
    /// Maximum sum of the uncompressed sizes the ZIP central directory declares.
    ///
    /// 1 GiB is chosen because a workbook may legitimately contain several
    /// large worksheets (each capped at [`WORKSHEET_BYTES`]) plus a
    /// shared-string table, while the package is still bounded well below what a
    /// 64-bit process can buffer twice. The cap applies to the whole package
    /// because the complete package is retained as the snapshot.
    pub const MAX_DECLARED_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
    /// Maximum declared-to-compressed size ratio of one ZIP entry.
    ///
    /// XML text compresses at roughly 5:1 to 350:1 and DEFLATE cannot exceed
    /// about 1032:1, so a ratio above 1000:1 only describes a bomb. Entries at or
    /// below [`ENTRY_COMPRESSION_RATIO_MIN_BYTES`] are exempt, because a small
    /// part may legitimately compress very well.
    pub const MAX_ENTRY_COMPRESSION_RATIO: u64 = 1000;
    /// Declared entry size below which the compression-ratio check does not
    /// apply.
    pub const ENTRY_COMPRESSION_RATIO_MIN_BYTES: u64 = 1024 * 1024;
    /// Maximum size of the package bytes handed to the importer.
    pub const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
}
