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
//! # Limits and failures
//!
//! Every parsed part is capped (see [`limits`]) and a part that exceeds its cap
//! fails with [`XlsxError::InvalidPackage`]. Malformed input is reported as an
//! error; unsupported features (chartsheets, drawings, pivot tables, external
//! links, VBA) are warnings and never fail an import.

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
}
