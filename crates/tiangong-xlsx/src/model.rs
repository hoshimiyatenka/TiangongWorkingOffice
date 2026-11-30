// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The read-only workbook model.
//!
//! The model is deliberately small and UI-independent: it describes what was
//! read, not how it should be rendered. Number formats, fonts, fills and
//! borders are exposed as identifiers plus the raw custom format code; nothing
//! is resolved into a visual style.

use std::collections::BTreeMap;
use std::fmt;

use crate::address::{CellAddress, CellRange};

/// An imported workbook: ordered sheets plus the workbook-wide cell formats.
///
/// The sheet order is the order of the `<sheet>` elements in the workbook part,
/// which is the order a spreadsheet application displays.
#[derive(Debug, Clone)]
pub struct Workbook {
    main_part: String,
    sheets: Vec<Sheet>,
    styles: Styles,
}

impl Workbook {
    pub(crate) fn new(main_part: String, sheets: Vec<Sheet>, styles: Styles) -> Self {
        Self {
            main_part,
            sheets,
            styles,
        }
    }

    /// Returns the package part the workbook was resolved from.
    ///
    /// This is usually `xl/workbook.xml`, but a package may use any part name
    /// declared through the root `officeDocument` relationship.
    #[must_use]
    pub fn main_part(&self) -> &str {
        &self.main_part
    }

    /// Returns the sheets in workbook order.
    #[must_use]
    pub fn sheets(&self) -> &[Sheet] {
        &self.sheets
    }

    /// Returns the sheet at a workbook-order index.
    #[must_use]
    pub fn sheet(&self, index: usize) -> Option<&Sheet> {
        self.sheets.get(index)
    }

    /// Returns the first sheet with this exact name.
    ///
    /// Sheet names are compared case-sensitively, as SpreadsheetML stores them.
    #[must_use]
    pub fn sheet_by_name(&self, name: &str) -> Option<&Sheet> {
        self.sheets.iter().find(|sheet| sheet.name == name)
    }

    /// Returns the workbook-wide cell formats parsed from `xl/styles.xml`.
    ///
    /// When the package has no styles part this is empty; every cell then has
    /// [`Cell::style_index`] equal to `None`.
    #[must_use]
    pub fn styles(&self) -> &Styles {
        &self.styles
    }

    /// Returns the workbook-order index of the first sheet with this name.
    pub(crate) fn sheet_index(&self, name: &str) -> Option<usize> {
        self.sheets.iter().position(|sheet| sheet.name == name)
    }

    /// Borrows the sheet at a workbook-order index.
    pub(crate) fn sheet_mut(&mut self, index: usize) -> Option<&mut Sheet> {
        self.sheets.get_mut(index)
    }

    /// Appends a sheet in workbook order and returns its index.
    pub(crate) fn push_sheet(&mut self, sheet: Sheet) -> usize {
        self.sheets.push(sheet);
        self.sheets.len() - 1
    }

    /// Removes the sheet at a workbook-order index.
    pub(crate) fn remove_sheet(&mut self, index: usize) -> Option<Sheet> {
        if index >= self.sheets.len() {
            return None;
        }
        Some(self.sheets.remove(index))
    }

    /// Returns the highest `sheetId` in use, or `None` for an empty workbook.
    pub(crate) fn maximum_sheet_id(&self) -> Option<u32> {
        self.sheets.iter().map(Sheet::sheet_id).max()
    }
}

/// Visibility of a sheet inside the workbook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetVisibility {
    /// The sheet is shown in the workbook tab list.
    Visible,
    /// The sheet is hidden but can be shown from the UI.
    Hidden,
    /// The sheet is hidden and can only be shown by changing its state.
    VeryHidden,
}

/// What kind of sheet a workbook entry points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetKind {
    /// A normal grid worksheet; its contents are imported.
    Worksheet,
    /// A chart sheet; the part and its relationships are preserved unparsed.
    Chartsheet,
    /// A legacy dialog sheet; the part is preserved unparsed.
    Dialogsheet,
    /// Another sheet kind, for example a macro sheet. The relationship type is
    /// kept so a caller can report it; the part is preserved unparsed.
    Other(String),
}

/// One `<sheet>` entry of the workbook plus its imported worksheet, if any.
#[derive(Debug, Clone)]
pub struct Sheet {
    name: String,
    sheet_id: u32,
    visibility: SheetVisibility,
    part_name: String,
    kind: SheetKind,
    worksheet: Option<Worksheet>,
    relationships: Vec<SheetRelationship>,
}

impl Sheet {
    pub(crate) fn new(
        name: String,
        sheet_id: u32,
        visibility: SheetVisibility,
        part_name: String,
        kind: SheetKind,
        worksheet: Option<Worksheet>,
        relationships: Vec<SheetRelationship>,
    ) -> Self {
        Self {
            name,
            sheet_id,
            visibility,
            part_name,
            kind,
            worksheet,
            relationships,
        }
    }

    /// Returns the sheet name as stored in the workbook.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the `sheetId` attribute.
    ///
    /// This is an identifier, not the tab position; use the index in
    /// [`Workbook::sheets`] for the display order.
    #[must_use]
    pub fn sheet_id(&self) -> u32 {
        self.sheet_id
    }

    /// Returns the visibility state.
    #[must_use]
    pub fn visibility(&self) -> SheetVisibility {
        self.visibility
    }

    /// Returns the package part this sheet points at.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the kind of sheet.
    #[must_use]
    pub fn kind(&self) -> &SheetKind {
        &self.kind
    }

    /// Returns the imported worksheet, or `None` for chartsheets, dialogsheets
    /// and other non-grid sheets.
    #[must_use]
    pub fn worksheet(&self) -> Option<&Worksheet> {
        self.worksheet.as_ref()
    }

    /// Returns the sheet's relationships, with internal targets resolved to
    /// package part names.
    ///
    /// Drawings, charts, images and hyperlinks are listed here whether or not
    /// this crate parses them. The related parts themselves are preserved in
    /// [`ImportedXlsx`](crate::ImportedXlsx).
    #[must_use]
    pub fn relationships(&self) -> &[SheetRelationship] {
        &self.relationships
    }

    /// Renames the sheet in the workbook model.
    ///
    /// The package part, its relationship and its content type are not touched;
    /// a fidelity save rewrites the `name` attribute of the `<sheet>` element
    /// only.
    pub(crate) fn set_name(&mut self, name: String) {
        self.name = name;
    }

    /// Borrows the grid contents of a worksheet sheet.
    pub(crate) fn worksheet_mut(&mut self) -> Option<&mut Worksheet> {
        self.worksheet.as_mut()
    }
}

/// A worksheet's cells and layout metadata.
#[derive(Debug, Clone)]
pub struct Worksheet {
    part_name: String,
    dimension: Option<CellRange>,
    cells: BTreeMap<CellAddress, Cell>,
    merged_regions: Vec<CellRange>,
    columns: BTreeMap<u32, ColumnInfo>,
    rows: BTreeMap<u32, RowInfo>,
    pane: Option<SheetPane>,
    unreadable_references: bool,
}

impl Worksheet {
    pub(crate) fn new(part_name: String) -> Self {
        Self {
            part_name,
            dimension: None,
            cells: BTreeMap::new(),
            merged_regions: Vec::new(),
            columns: BTreeMap::new(),
            rows: BTreeMap::new(),
            pane: None,
            unreadable_references: false,
        }
    }

    /// Returns the worksheet part name.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the `<dimension ref>` value, if the part declared one.
    ///
    /// A missing declaration is common in generated files. Use
    /// [`Worksheet::computed_range`] for the bounding box of the cells that
    /// were actually read.
    #[must_use]
    pub fn dimension(&self) -> Option<CellRange> {
        self.dimension
    }

    /// Returns the bounding box of the stored cells, if any.
    #[must_use]
    pub fn computed_range(&self) -> Option<CellRange> {
        let mut cells = self.cells.keys();
        let first = *cells.next()?;
        let mut min_row = first.row();
        let mut min_column = first.column();
        let mut max_row = first.row();
        let mut max_column = first.column();
        for address in cells {
            min_row = min_row.min(address.row());
            min_column = min_column.min(address.column());
            max_row = max_row.max(address.row());
            max_column = max_column.max(address.column());
        }
        let start = CellAddress::new(min_row, min_column)?;
        let end = CellAddress::new(max_row, max_column)?;
        Some(CellRange::new(start, end))
    }

    /// Returns the number of stored cells.
    #[must_use]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Returns whether the worksheet stores no cells.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Looks up a cell by 0-based position.
    #[must_use]
    pub fn cell(&self, row: u32, column: u32) -> Option<&Cell> {
        CellAddress::new(row, column).and_then(|address| self.cells.get(&address))
    }

    /// Looks up a cell by address.
    #[must_use]
    pub fn cell_at(&self, address: CellAddress) -> Option<&Cell> {
        self.cells.get(&address)
    }

    /// Iterates the stored cells in row-major order.
    pub fn cells(&self) -> impl Iterator<Item = &Cell> {
        self.cells.values()
    }

    /// Returns the merged regions in document order.
    #[must_use]
    pub fn merged_regions(&self) -> &[CellRange] {
        &self.merged_regions
    }

    /// Returns the merged region that covers `address`, if any.
    #[must_use]
    pub fn merge_containing(&self, address: CellAddress) -> Option<&CellRange> {
        self.merged_regions
            .iter()
            .find(|range| range.contains(address))
    }

    /// Returns whether `address` is covered by a merged region.
    ///
    /// The top-left anchor is covered too: this reports membership, not
    /// whether the visible value lives in this cell.
    #[must_use]
    pub fn is_merged(&self, address: CellAddress) -> bool {
        self.merge_containing(address).is_some()
    }

    /// Returns the column metadata for a 0-based column index.
    #[must_use]
    pub fn column(&self, column: u32) -> Option<&ColumnInfo> {
        self.columns.get(&column)
    }

    /// Returns the column width for a 0-based column index.
    #[must_use]
    pub fn column_width(&self, column: u32) -> Option<f64> {
        self.columns.get(&column).and_then(ColumnInfo::width)
    }

    /// Iterates the columns that carry metadata, keyed by 0-based index.
    pub fn columns(&self) -> impl Iterator<Item = (u32, &ColumnInfo)> {
        self.columns.iter().map(|(index, info)| (*index, info))
    }

    /// Returns the row metadata for a 0-based row index.
    #[must_use]
    pub fn row(&self, row: u32) -> Option<&RowInfo> {
        self.rows.get(&row)
    }

    /// Returns the row height for a 0-based row index.
    #[must_use]
    pub fn row_height(&self, row: u32) -> Option<f64> {
        self.rows.get(&row).and_then(RowInfo::height)
    }

    /// Iterates the rows that carry metadata, keyed by 0-based index.
    pub fn rows(&self) -> impl Iterator<Item = (u32, &RowInfo)> {
        self.rows.iter().map(|(index, info)| (*index, info))
    }

    /// Returns the sheet pane declared by the first `<sheetView>`, if any.
    ///
    /// A pane can be frozen or a plain split; use [`Worksheet::frozen_pane`] to
    /// get only frozen panes.
    #[must_use]
    pub fn pane(&self) -> Option<&SheetPane> {
        self.pane.as_ref()
    }

    /// Returns whether the part contains a cell whose reference cannot be read.
    ///
    /// Such a cell is kept in the package exactly as it was, but it has no
    /// address in this model, so a row or column shift cannot move it. The
    /// editor refuses structural operations on a sheet that reports this.
    #[must_use]
    pub fn has_unreadable_references(&self) -> bool {
        self.unreadable_references
    }

    /// Records that a cell reference could not be read.
    pub(crate) fn mark_unreadable_reference(&mut self) {
        self.unreadable_references = true;
    }

    /// Returns the frozen pane, if the sheet declares one.
    #[must_use]
    pub fn frozen_pane(&self) -> Option<&SheetPane> {
        self.pane.as_ref().filter(|pane| pane.is_frozen())
    }

    pub(crate) fn set_dimension(&mut self, range: CellRange) {
        self.dimension = Some(range);
    }

    pub(crate) fn insert_cell(&mut self, cell: Cell) {
        self.cells.insert(cell.address, cell);
    }

    pub(crate) fn insert_merge(&mut self, range: CellRange) {
        self.merged_regions.push(range);
    }

    pub(crate) fn insert_column(&mut self, column: u32, info: ColumnInfo) {
        self.columns.insert(column, info);
    }

    pub(crate) fn insert_row(&mut self, row: u32, info: RowInfo) {
        self.rows.insert(row, info);
    }

    pub(crate) fn set_pane(&mut self, pane: SheetPane) {
        if self.pane.is_none() {
            self.pane = Some(pane);
        }
    }

    pub(crate) fn column_style(&self, column: u32) -> Option<u32> {
        self.columns.get(&column).and_then(ColumnInfo::style_index)
    }

    pub(crate) fn cells_mut(&mut self) -> impl Iterator<Item = &mut Cell> {
        self.cells.values_mut()
    }

    pub(crate) fn cell_map(&self) -> &BTreeMap<CellAddress, Cell> {
        &self.cells
    }

    pub(crate) fn cell_map_mut(&mut self) -> &mut BTreeMap<CellAddress, Cell> {
        &mut self.cells
    }

    /// Replaces the row metadata table, used when rows are shifted.
    pub(crate) fn replace_rows(&mut self, rows: BTreeMap<u32, RowInfo>) {
        self.rows = rows;
    }

    /// Takes the row metadata table, used when rows are shifted.
    pub(crate) fn take_rows(&mut self) -> BTreeMap<u32, RowInfo> {
        std::mem::take(&mut self.rows)
    }

    /// Replaces the column metadata table, used when columns are shifted.
    pub(crate) fn replace_columns(&mut self, columns: BTreeMap<u32, ColumnInfo>) {
        self.columns = columns;
    }

    /// Takes the column metadata table, used when columns are shifted.
    pub(crate) fn take_columns(&mut self) -> BTreeMap<u32, ColumnInfo> {
        std::mem::take(&mut self.columns)
    }

    /// Replaces the merged regions, used when they are shifted or expanded.
    pub(crate) fn replace_merges(&mut self, merges: Vec<CellRange>) {
        self.merged_regions = merges;
    }

    /// Drops the imported `<dimension>` declaration.
    ///
    /// An edited sheet no longer describes the declaration that was read, so
    /// the model reports `None` and callers use
    /// [`Worksheet::computed_range`]; a fidelity save declares the computed
    /// bounding box instead.
    pub(crate) fn clear_dimension(&mut self) {
        self.dimension = None;
    }

    /// Returns the highest row and column index any stored row, cell or merge
    /// uses.
    pub(crate) fn maximum_used(&self) -> Option<(u32, u32)> {
        let mut maximum: Option<(u32, u32)> = None;
        let mut consider = |row: u32, column: u32| {
            maximum = Some(match maximum {
                Some((current_row, current_column)) => {
                    (current_row.max(row), current_column.max(column))
                }
                None => (row, column),
            });
        };
        for address in self.cells.keys() {
            consider(address.row(), address.column());
        }
        for row in self.rows.keys() {
            consider(*row, 0);
        }
        for column in self.columns.keys() {
            consider(0, *column);
        }
        for merge in &self.merged_regions {
            consider(merge.end().row(), merge.end().column());
        }
        maximum
    }
}

/// The decoded value of a cell.
///
/// The variant set follows the SpreadsheetML `t` attribute. Date and time
/// detection is not implemented: a date serial stays [`CellValue::Number`]
/// even when its number format is a date format. This is intentional for the
/// read-only tranche and documented in `docs/workflows/I-xlsx-readonly.md`.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    /// A numeric value (SpreadsheetML default type).
    ///
    /// `raw` is the lexical string exactly as stored in `<v>`, so a caller can
    /// round-trip the original text even though `value` is the decoded number.
    Number {
        /// The parsed number.
        value: f64,
        /// The original `<v>` text, untrimmed.
        raw: String,
    },
    /// A shared string: the `<v>` index plus the resolved text.
    SharedString {
        /// Zero-based index into the shared-string table.
        index: u32,
        /// Concatenated plain text of the referenced `<si>`.
        text: String,
    },
    /// An inline string from `<is>`.
    InlineString(String),
    /// The cached string result of a formula (`t="str"`).
    FormulaString(String),
    /// A boolean.
    Boolean(bool),
    /// An error literal such as `#DIV/0!`.
    Error(String),
    /// No `<v>` or `<is>` was present.
    ///
    /// Combined with [`Cell::formula`] this is a formula-only cell. It also
    /// covers styled empty cells.
    Empty,
    /// A value this importer could not decode; the raw `<v>` text is kept.
    Unknown {
        /// The original `<v>` text, untrimmed.
        raw: String,
    },
}

impl CellValue {
    /// Returns the numeric value, if this is a number.
    #[must_use]
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number { value, .. } => Some(*value),
            _ => None,
        }
    }

    /// Returns the text of a string-like value.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::SharedString { text, .. } | Self::InlineString(text) => Some(text),
            Self::FormulaString(text) | Self::Error(text) | Self::Unknown { raw: text } => {
                Some(text)
            }
            _ => None,
        }
    }
}

impl fmt::Display for CellValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number { value, .. } => write!(formatter, "{value}"),
            Self::SharedString { text, .. } | Self::InlineString(text) => formatter.write_str(text),
            Self::FormulaString(text) | Self::Error(text) | Self::Unknown { raw: text } => {
                formatter.write_str(text)
            }
            Self::Boolean(value) => write!(formatter, "{value}"),
            Self::Empty => Ok(()),
        }
    }
}

/// One stored cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    address: CellAddress,
    value: CellValue,
    formula: Option<Formula>,
    style_index: Option<u32>,
}

impl Cell {
    pub(crate) fn new(
        address: CellAddress,
        value: CellValue,
        formula: Option<Formula>,
        style_index: Option<u32>,
    ) -> Self {
        Self {
            address,
            value,
            formula,
            style_index,
        }
    }

    /// Returns the cell position.
    #[must_use]
    pub fn address(&self) -> CellAddress {
        self.address
    }

    /// Returns the decoded value.
    #[must_use]
    pub fn value(&self) -> &CellValue {
        &self.value
    }

    /// Returns the formula, if the cell has one.
    #[must_use]
    pub fn formula(&self) -> Option<&Formula> {
        self.formula.as_ref()
    }

    pub(crate) fn formula_mut(&mut self) -> Option<&mut Formula> {
        self.formula.as_mut()
    }

    /// Returns the resolved style index into [`Styles::cell_formats`].
    ///
    /// The index comes from the cell's `s` attribute, else the enclosing row's
    /// `s`, else the column's `style`, matching SpreadsheetML precedence. It is
    /// `None` when none of those carried a style. The index is not validated
    /// against the styles part here; the importer reports out-of-range indices
    /// as a warning.
    #[must_use]
    pub fn style_index(&self) -> Option<u32> {
        self.style_index
    }

    /// Replaces the decoded value.
    pub(crate) fn set_value(&mut self, value: CellValue) {
        self.value = value;
    }

    /// Replaces or clears the formula.
    pub(crate) fn set_formula(&mut self, formula: Option<Formula>) {
        self.formula = formula;
    }

    /// Replaces or clears the resolved style index.
    pub(crate) fn set_style(&mut self, style_index: Option<u32>) {
        self.style_index = style_index;
    }

    /// Moves the cell to another address, which shifts its row/column prefix.
    pub(crate) fn set_address(&mut self, address: CellAddress) {
        self.address = address;
    }

    /// Returns whether the cell carries nothing at all: no value, no formula and
    /// no style.
    pub(crate) fn is_blank(&self) -> bool {
        self.value == CellValue::Empty && self.formula.is_none() && self.style_index.is_none()
    }
}

/// How a formula was stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaKind {
    /// A normal formula with its own text.
    Normal,
    /// A member of a shared-formula group (`t="shared"`).
    Shared,
    /// An array formula (`t="array"`).
    Array,
    /// A data-table formula (`t="dataTable"`).
    DataTable,
}

/// Formula text and its SpreadsheetML metadata.
///
/// The text is captured verbatim from `<f>` without a leading `=`. Shared and
/// array formulas expose their `ref` range and `si` index. Shared-formula
/// children do not repeat the master text in the file, and this crate does not
/// translate relative references, so a child keeps an empty [`Formula::text`]
/// and points at the master through [`Formula::master`]; the importer emits a
/// warning describing that.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    text: String,
    kind: FormulaKind,
    shared_index: Option<u32>,
    source_range: Option<CellRange>,
    master: Option<CellAddress>,
}

impl Formula {
    pub(crate) fn new(
        text: String,
        kind: FormulaKind,
        shared_index: Option<u32>,
        source_range: Option<CellRange>,
    ) -> Self {
        Self {
            text,
            kind,
            shared_index,
            source_range,
            master: None,
        }
    }

    /// Returns the formula text without a leading `=`.
    ///
    /// Empty for a shared-formula child; see the type documentation.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns how the formula was stored.
    #[must_use]
    pub fn kind(&self) -> FormulaKind {
        self.kind
    }

    /// Returns the shared-formula index (`si`), if present.
    #[must_use]
    pub fn shared_index(&self) -> Option<u32> {
        self.shared_index
    }

    /// Returns the range from the formula's `ref` attribute, if present.
    #[must_use]
    pub fn source_range(&self) -> Option<CellRange> {
        self.source_range
    }

    /// Returns the master cell of a shared-formula child, if resolved.
    #[must_use]
    pub fn master(&self) -> Option<CellAddress> {
        self.master
    }

    pub(crate) fn set_master(&mut self, master: CellAddress) {
        self.master = Some(master);
    }
}

/// Column-level formatting metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnInfo {
    width: Option<f64>,
    custom_width: bool,
    hidden: bool,
    outline_level: u8,
    style_index: Option<u32>,
}

impl ColumnInfo {
    pub(crate) fn new(
        width: Option<f64>,
        custom_width: bool,
        hidden: bool,
        outline_level: u8,
        style_index: Option<u32>,
    ) -> Self {
        Self {
            width,
            custom_width,
            hidden,
            outline_level,
            style_index,
        }
    }

    /// Returns the column width in character units, if declared.
    #[must_use]
    pub fn width(&self) -> Option<f64> {
        self.width
    }

    /// Returns whether the width was set explicitly (`customWidth`).
    #[must_use]
    pub fn custom_width(&self) -> bool {
        self.custom_width
    }

    /// Returns whether the column is hidden.
    #[must_use]
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Returns the outline (grouping) level.
    #[must_use]
    pub fn outline_level(&self) -> u8 {
        self.outline_level
    }

    /// Returns the column style index, if declared.
    #[must_use]
    pub fn style_index(&self) -> Option<u32> {
        self.style_index
    }
}

/// Row-level formatting metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct RowInfo {
    height: Option<f64>,
    custom_height: bool,
    hidden: bool,
    outline_level: u8,
    style_index: Option<u32>,
}

impl RowInfo {
    pub(crate) fn new(
        height: Option<f64>,
        custom_height: bool,
        hidden: bool,
        outline_level: u8,
        style_index: Option<u32>,
    ) -> Self {
        Self {
            height,
            custom_height,
            hidden,
            outline_level,
            style_index,
        }
    }

    /// Returns the row height in points, if declared.
    #[must_use]
    pub fn height(&self) -> Option<f64> {
        self.height
    }

    /// Returns whether the height was set explicitly (`customHeight`).
    #[must_use]
    pub fn custom_height(&self) -> bool {
        self.custom_height
    }

    /// Returns whether the row is hidden.
    #[must_use]
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Returns the outline (grouping) level.
    #[must_use]
    pub fn outline_level(&self) -> u8 {
        self.outline_level
    }

    /// Returns the row style index, if declared.
    #[must_use]
    pub fn style_index(&self) -> Option<u32> {
        self.style_index
    }

    pub(crate) fn is_meaningful(&self) -> bool {
        self.height.is_some() || self.hidden || self.outline_level > 0 || self.style_index.is_some()
    }
}

/// The `state` attribute of a `<pane>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneState {
    /// The pane is frozen.
    Frozen,
    /// The pane is frozen and split.
    FrozenSplit,
    /// The pane is a movable split, not a freeze.
    Split,
}

/// A frozen or split pane declared by `<sheetView><pane/></sheetView>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetPane {
    x_split: u32,
    y_split: u32,
    top_left_cell: Option<CellAddress>,
    state: PaneState,
}

impl SheetPane {
    pub(crate) fn new(
        x_split: u32,
        y_split: u32,
        top_left_cell: Option<CellAddress>,
        state: PaneState,
    ) -> Self {
        Self {
            x_split,
            y_split,
            top_left_cell,
            state,
        }
    }

    /// Returns the number of frozen (or split) columns (`xSplit`).
    #[must_use]
    pub fn frozen_columns(&self) -> u32 {
        self.x_split
    }

    /// Returns the number of frozen (or split) rows (`ySplit`).
    #[must_use]
    pub fn frozen_rows(&self) -> u32 {
        self.y_split
    }

    /// Returns the top-left visible cell of the scrolling pane.
    #[must_use]
    pub fn top_left_cell(&self) -> Option<CellAddress> {
        self.top_left_cell
    }

    /// Returns the pane state.
    #[must_use]
    pub fn state(&self) -> PaneState {
        self.state
    }

    /// Returns whether the pane is frozen (either `frozen` or `frozenSplit`).
    #[must_use]
    pub fn is_frozen(&self) -> bool {
        matches!(self.state, PaneState::Frozen | PaneState::FrozenSplit)
    }
}

/// Workbook-wide cell formats parsed from `xl/styles.xml`.
///
/// Only the `cellXfs` table and the custom number formats are modelled. Fonts,
/// fills and borders are exposed as identifiers, not resolved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Styles {
    custom_number_formats: BTreeMap<u32, String>,
    cell_formats: Vec<CellFormat>,
}

impl Styles {
    pub(crate) fn new(
        custom_number_formats: BTreeMap<u32, String>,
        cell_formats: Vec<CellFormat>,
    ) -> Self {
        Self {
            custom_number_formats,
            cell_formats,
        }
    }

    /// Returns the custom number formats by `numFmtId`, with the raw format
    /// code exactly as stored in `formatCode`.
    #[must_use]
    pub fn custom_number_formats(&self) -> &BTreeMap<u32, String> {
        &self.custom_number_formats
    }

    /// Returns the raw format code of a custom number format.
    #[must_use]
    pub fn custom_number_format(&self, num_fmt_id: u32) -> Option<&str> {
        self.custom_number_formats
            .get(&num_fmt_id)
            .map(String::as_str)
    }

    /// Returns the `cellXfs` entries; a cell style index indexes this slice.
    #[must_use]
    pub fn cell_formats(&self) -> &[CellFormat] {
        &self.cell_formats
    }

    /// Returns one `cellXfs` entry.
    #[must_use]
    pub fn cell_format(&self, style_index: u32) -> Option<&CellFormat> {
        self.cell_formats.get(usize::try_from(style_index).ok()?)
    }

    /// Returns the number format id that a cell style index refers to.
    #[must_use]
    pub fn number_format_id(&self, style_index: u32) -> Option<u32> {
        self.cell_format(style_index).map(CellFormat::num_fmt_id)
    }
}

/// One `<xf>` entry of the `cellXfs` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellFormat {
    num_fmt_id: u32,
    font_id: u32,
    fill_id: u32,
    border_id: u32,
    alignment: Option<CellAlignment>,
}

impl CellFormat {
    pub(crate) fn new(
        num_fmt_id: u32,
        font_id: u32,
        fill_id: u32,
        border_id: u32,
        alignment: Option<CellAlignment>,
    ) -> Self {
        Self {
            num_fmt_id,
            font_id,
            fill_id,
            border_id,
            alignment,
        }
    }

    /// Returns the number format id.
    #[must_use]
    pub fn num_fmt_id(&self) -> u32 {
        self.num_fmt_id
    }

    /// Returns the font id.
    #[must_use]
    pub fn font_id(&self) -> u32 {
        self.font_id
    }

    /// Returns the fill id.
    #[must_use]
    pub fn fill_id(&self) -> u32 {
        self.fill_id
    }

    /// Returns the border id.
    #[must_use]
    pub fn border_id(&self) -> u32 {
        self.border_id
    }

    /// Returns the alignment basics, if declared.
    #[must_use]
    pub fn alignment(&self) -> Option<&CellAlignment> {
        self.alignment.as_ref()
    }

    pub(crate) fn set_alignment(&mut self, alignment: CellAlignment) {
        self.alignment = Some(alignment);
    }
}

/// Alignment basics of a cell format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellAlignment {
    horizontal: Option<String>,
    vertical: Option<String>,
    wrap_text: Option<bool>,
    text_rotation: Option<u32>,
}

impl CellAlignment {
    pub(crate) fn new(
        horizontal: Option<String>,
        vertical: Option<String>,
        wrap_text: Option<bool>,
        text_rotation: Option<u32>,
    ) -> Self {
        Self {
            horizontal,
            vertical,
            wrap_text,
            text_rotation,
        }
    }

    /// Returns the `horizontal` attribute value (`left`, `center`, ...).
    #[must_use]
    pub fn horizontal(&self) -> Option<&str> {
        self.horizontal.as_deref()
    }

    /// Returns the `vertical` attribute value (`top`, `bottom`, ...).
    #[must_use]
    pub fn vertical(&self) -> Option<&str> {
        self.vertical.as_deref()
    }

    /// Returns the `wrapText` flag.
    #[must_use]
    pub fn wrap_text(&self) -> Option<bool> {
        self.wrap_text
    }

    /// Returns the `textRotation` value in degrees.
    #[must_use]
    pub fn text_rotation(&self) -> Option<u32> {
        self.text_rotation
    }
}

/// Whether a relationship target is inside the package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetMode {
    /// The target is a part inside this package.
    Internal,
    /// The target is an external URI.
    External,
}

/// The role of a sheet relationship, derived from the relationship type URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetRelationshipKind {
    /// A drawing part (`.../relationships/drawing`).
    Drawing,
    /// A chart part (`.../relationships/chart`).
    Chart,
    /// An image part (`.../relationships/image`).
    Image,
    /// A hyperlink (`.../relationships/hyperlink`).
    Hyperlink,
    /// Another relationship, for example comments or a printer setting.
    Other,
}

/// One relationship declared by a worksheet (or chartsheet) part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetRelationship {
    id: String,
    relationship_type: String,
    target: String,
    target_mode: TargetMode,
    kind: SheetRelationshipKind,
}

impl SheetRelationship {
    pub(crate) fn new(
        id: String,
        relationship_type: String,
        target: String,
        target_mode: TargetMode,
        kind: SheetRelationshipKind,
    ) -> Self {
        Self {
            id,
            relationship_type,
            target,
            target_mode,
            kind,
        }
    }

    /// Returns the relationship id (`rId1`, ...).
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the full relationship type URI.
    #[must_use]
    pub fn relationship_type(&self) -> &str {
        &self.relationship_type
    }

    /// Returns the target, resolved to a package part name for internal
    /// relationships.
    #[must_use]
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Returns whether the target is inside the package.
    #[must_use]
    pub fn target_mode(&self) -> TargetMode {
        self.target_mode
    }

    /// Returns the derived role.
    #[must_use]
    pub fn kind(&self) -> &SheetRelationshipKind {
        &self.kind
    }
}

/// Which kind of related part is preserved for later tranches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreservedPartKind {
    /// A DrawingML drawing part referenced by a sheet.
    Drawing,
    /// A chart part referenced by a drawing.
    Chart,
    /// An image part referenced by a sheet.
    Image,
}

/// A package part with drawing, chart or image content that was not parsed.
///
/// The original package bytes are kept by [`ImportedXlsx`](crate::ImportedXlsx),
/// so these parts survive any later fidelity write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreservedPart {
    part: String,
    kind: PreservedPartKind,
    sheet: Option<String>,
}

impl PreservedPart {
    pub(crate) fn new(part: String, kind: PreservedPartKind, sheet: Option<String>) -> Self {
        Self { part, kind, sheet }
    }

    /// Returns the package part name, for example `xl/drawings/drawing1.xml`.
    #[must_use]
    pub fn part(&self) -> &str {
        &self.part
    }

    /// Returns the kind of content.
    #[must_use]
    pub fn kind(&self) -> PreservedPartKind {
        self.kind
    }

    /// Returns the sheet that referenced the part, when known.
    #[must_use]
    pub fn sheet(&self) -> Option<&str> {
        self.sheet.as_deref()
    }
}
