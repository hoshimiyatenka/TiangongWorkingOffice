// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The editable workbook: cell editing, batch fill, style copy, structural
//! row/column operations and worksheet add/rename/delete.
//!
//! The editor mutates the same sparse, UI-independent model the importer
//! produces, so a value written here is immediately visible through the public
//! read API. Alongside the model it keeps two small per-sheet structures:
//!
//! - the set of cells an edit touched (plus the cells an edit emptied
//!   completely), which is what the writer re-renders;
//! - the ordered list of row and column insertions/deletions, which the writer
//!   replays over its byte-span index of the original part.
//!
//! Nothing else is stored: no copy of the workbook model, no copy of the
//! package and no XML. Memory therefore grows with the number of edited cells
//! and the number of structural operations, not with the size of the document.
//!
//! # Invariants
//!
//! - [`Cell::style_index`] stays the *resolved* style index (cell, else row,
//!   else column); a re-rendered cell writes it explicitly, so appearance never
//!   changes because of an edit.
//! - A cell that ends up holding no value, no formula and no style is removed
//!   from the model and from the part.
//! - Setting a formula drops the cached value: the part is written without a
//!   `<v>` child and a spreadsheet application recalculates it on open. Keeping
//!   a stale cached result would display a wrong number until a recalculation
//!   happens and would mislead readers that trust the cache.
//! - Formula text is never translated: a row or column insertion moves the
//!   formula text verbatim, so relative references keep pointing at the cells
//!   they pointed at before the shift.
//! - The imported `<dimension>` declaration is dropped from the model on the
//!   first edit; a save declares the bounding box of the stored cells.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek};
use std::path::Path;

use crate::address::{CellAddress, CellRange, MAX_COLUMN_INDEX, MAX_ROW_INDEX};
use crate::error::XlsxError;
use crate::import::ImportedXlsx;
use crate::model::{
    Cell, CellValue, Formula, FormulaKind, Sheet, SheetKind, SheetVisibility, Workbook, Worksheet,
};
use crate::package::open_archive;
use crate::raw_xml::validate_text;
use crate::save::{plan_fidelity_copy, write_package};

/// The longest sheet name SpreadsheetML allows.
pub const MAX_SHEET_NAME_CHARACTERS: usize = 31;

/// The value an edit writes into one cell.
///
/// Every variant except [`CellInput::Blank`] replaces the cell's formula
/// together with its value; `Blank` clears the value and keeps a formula that
/// was already there. Use [`EditableWorksheet::clear_formula`] to drop a formula.
#[derive(Debug, Clone, PartialEq)]
pub enum CellInput {
    /// A finite number, written as `<v>`.
    Number(f64),
    /// Text, written as an inline string (`t="inlineStr"`, `<is><t>`).
    ///
    /// The shared-string table is never rewritten, so an edited string cell
    /// carries its own text instead of a new shared-string entry.
    Text(String),
    /// A boolean, written as `t="b"` with `1` or `0`.
    Boolean(bool),
    /// An error literal such as `#DIV/0!`, written as `t="e"`.
    Error(String),
    /// Formula text with an optional leading `=`, written as `<f>`.
    ///
    /// The cached value is dropped; see the module documentation.
    Formula(String),
    /// Clears the cell's value, keeping its style and any formula.
    Blank,
}

/// A formula result the editor may write as the cached `<v>` of a formula cell.
///
/// A formula cell normally stores its text only, so a reader recalculates it.
/// When an engine has already evaluated the cell, the result can be stored
/// instead, which is what a spreadsheet application itself does. Only
/// [`EditableWorksheet::set_formula_with_cache`] accepts this, and it never
/// writes a value the engine did not produce: a cell the engine could not
/// compute keeps an empty cache and is therefore visibly "not calculated".
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaCache {
    /// A finite number, written as `<v>` with no `t` attribute.
    Number(f64),
    /// A string result, written as `t="str"` with `<v>`.
    Text(String),
    /// A boolean result, written as `t="b"` with `1` or `0`.
    Boolean(bool),
    /// An error result such as `#DIV/0!`, written as `t="e"` with `<v>`.
    Error(String),
}

impl FormulaCache {
    /// Turns the cached result into the cell value written beside `<f>`.
    fn into_value(self, part: &str) -> Result<CellValue, XlsxError> {
        match self {
            Self::Number(value) => {
                if !value.is_finite() {
                    return Err(XlsxError::InvalidCellInput {
                        reason: format!("{value} is not a finite formula result"),
                    });
                }
                let raw = format_number(value);
                Ok(CellValue::Number { value, raw })
            }
            // `t="str"` is the attribute a spreadsheet writes for a formula
            // whose result is text, so it must not be replaced by a shared
            // string index.
            Self::Text(text) => {
                check_text(&text, part, "a formula result")?;
                Ok(CellValue::FormulaString(text))
            }
            Self::Boolean(value) => Ok(CellValue::Boolean(value)),
            Self::Error(text) => {
                if text.is_empty() {
                    return Err(XlsxError::InvalidCellInput {
                        reason: "an error formula result cannot be empty".to_owned(),
                    });
                }
                check_text(&text, part, "a formula error result")?;
                Ok(CellValue::Error(text))
            }
        }
    }
}

impl CellInput {
    /// Validates and normalizes the input for `part`.
    fn prepare(self, part: &str) -> Result<PreparedInput, XlsxError> {
        match self {
            Self::Number(value) => {
                if !value.is_finite() {
                    return Err(XlsxError::InvalidCellInput {
                        reason: format!("{value} is not a finite number"),
                    });
                }
                Ok(PreparedInput::Number(value))
            }
            Self::Text(text) => {
                check_text(&text, part, "cell text")?;
                Ok(PreparedInput::Text(text))
            }
            Self::Boolean(value) => Ok(PreparedInput::Boolean(value)),
            Self::Error(text) => {
                if text.is_empty() {
                    return Err(XlsxError::InvalidCellInput {
                        reason: "an error value cannot be empty".to_owned(),
                    });
                }
                check_text(&text, part, "a cell error value")?;
                Ok(PreparedInput::Error(text))
            }
            Self::Formula(text) => {
                let trimmed = text.strip_prefix('=').unwrap_or(&text).trim();
                if trimmed.is_empty() {
                    return Err(XlsxError::InvalidCellInput {
                        reason: "a formula cannot be empty".to_owned(),
                    });
                }
                if trimmed.contains(['\n', '\r']) {
                    return Err(XlsxError::InvalidCellInput {
                        reason: "a formula cannot contain a line break".to_owned(),
                    });
                }
                check_text(trimmed, part, "formula text")?;
                Ok(PreparedInput::Formula(trimmed.to_owned()))
            }
            Self::Blank => Ok(PreparedInput::Blank),
        }
    }
}

/// Rejects text XML 1.0 cannot carry, as a cell-input error.
fn check_text(text: &str, part: &str, label: &str) -> Result<(), XlsxError> {
    match validate_text(text, part, label) {
        Ok(()) => Ok(()),
        Err(error) => Err(XlsxError::InvalidCellInput {
            reason: error.to_string(),
        }),
    }
}

/// A validated [`CellInput`].
enum PreparedInput {
    Number(f64),
    Text(String),
    Boolean(bool),
    Error(String),
    Formula(String),
    Blank,
}

/// Which axis a structural operation moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    Row,
    Column,
}

impl Axis {
    /// Returns the index of the affected axis in an address.
    fn index(self, address: CellAddress) -> u32 {
        match self {
            Self::Row => address.row(),
            Self::Column => address.column(),
        }
    }

    /// Returns the largest index this axis can address.
    fn maximum(self) -> u32 {
        match self {
            Self::Row => MAX_ROW_INDEX,
            Self::Column => MAX_COLUMN_INDEX,
        }
    }

    /// Builds an address from both indices, keeping the unaffected axis.
    fn rebuild(self, address: CellAddress, index: u32) -> Option<CellAddress> {
        match self {
            Self::Row => CellAddress::new(index, address.column()),
            Self::Column => CellAddress::new(address.row(), index),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Row => "row",
            Self::Column => "column",
        }
    }
}

/// One row or column insertion or deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AxisOp {
    /// First affected 0-based index.
    pub(crate) at: u32,
    /// Number of rows or columns inserted or deleted.
    pub(crate) count: u32,
    /// Whether the operation deletes instead of inserts.
    pub(crate) delete: bool,
}

impl AxisOp {
    /// Maps an index before the operation to its index after it.
    ///
    /// Returns `None` when the index is deleted.
    fn map(self, index: u32) -> Option<u32> {
        if self.delete {
            if index >= self.at && index < self.at.saturating_add(self.count) {
                return None;
            }
            if index >= self.at.saturating_add(self.count) {
                return Some(index - self.count);
            }
            Some(index)
        } else if index >= self.at {
            index.checked_add(self.count)
        } else {
            Some(index)
        }
    }
}

/// Maps one index through an ordered list of operations.
pub(crate) fn map_index(ops: &[AxisOp], mut index: u32) -> Option<u32> {
    for op in ops {
        index = op.map(index)?;
    }
    Some(index)
}

/// The pending edits of one worksheet part.
#[derive(Debug, Default)]
pub(crate) struct SheetEdit {
    /// Cells a save must re-render.
    pub(crate) touched: BTreeSet<CellAddress>,
    /// Cells a save must drop entirely.
    pub(crate) removed: BTreeSet<CellAddress>,
    /// Row insertions and deletions in the order they were applied.
    pub(crate) rows: Vec<AxisOp>,
    /// Column insertions and deletions in the order they were applied.
    pub(crate) columns: Vec<AxisOp>,
}

impl SheetEdit {
    /// Returns whether the sheet has any pending change.
    pub(crate) fn is_empty(&self) -> bool {
        self.touched.is_empty()
            && self.removed.is_empty()
            && self.rows.is_empty()
            && self.columns.is_empty()
    }

    /// Returns whether a structural operation has to be replayed.
    pub(crate) fn has_structural_ops(&self) -> bool {
        !self.rows.is_empty() || !self.columns.is_empty()
    }

    /// Returns the operations of one axis.
    fn ops(&self, axis: Axis) -> &[AxisOp] {
        match axis {
            Axis::Row => &self.rows,
            Axis::Column => &self.columns,
        }
    }

    /// Returns the operations of one axis for appending.
    fn ops_mut(&mut self, axis: Axis) -> &mut Vec<AxisOp> {
        match axis {
            Axis::Row => &mut self.rows,
            Axis::Column => &mut self.columns,
        }
    }

    /// Maps a pre-operation index to its current index.
    pub(crate) fn map_axis(&self, axis: Axis, index: u32) -> Option<u32> {
        map_index(self.ops(axis), index)
    }

    /// Applies one operation to the touched and removed address sets.
    fn shift_address_sets(&mut self, axis: Axis, op: AxisOp) {
        let shift = |set: &BTreeSet<CellAddress>| {
            let mut shifted = BTreeSet::new();
            for address in set {
                if let Some(index) = op.map(axis.index(*address))
                    && let Some(moved) = axis.rebuild(*address, index)
                {
                    shifted.insert(moved);
                }
            }
            shifted
        };
        self.touched = shift(&self.touched);
        self.removed = shift(&self.removed);
    }
}

/// An imported workbook that can be edited and saved as a fidelity copy.
///
/// The read-only API of [`ImportedXlsx`] stays available through
/// [`EditableWorkbook::workbook`]; every edit is applied to the same model, so
/// a caller can read back what it wrote before saving.
#[derive(Debug)]
pub struct EditableWorkbook {
    imported: ImportedXlsx,
    edits: BTreeMap<String, SheetEdit>,
    structural: bool,
}

impl EditableWorkbook {
    /// Opens a workbook from any seekable reader.
    pub fn open<R: Read + Seek>(reader: R) -> Result<Self, XlsxError> {
        Ok(Self::from_import(crate::import::import_xlsx(reader)?))
    }

    /// Opens a workbook from a file without opening it for writing.
    pub fn open_file(path: impl AsRef<Path>) -> Result<Self, XlsxError> {
        Ok(Self::from_import(crate::import::import_xlsx_file(path)?))
    }

    /// Wraps an already imported workbook.
    #[must_use]
    pub fn from_import(imported: ImportedXlsx) -> Self {
        Self {
            imported,
            edits: BTreeMap::new(),
            structural: false,
        }
    }

    /// Borrows the imported workbook.
    #[must_use]
    pub fn workbook(&self) -> &Workbook {
        self.imported.workbook()
    }

    /// Returns the original package bytes.
    #[must_use]
    pub fn package(&self) -> &[u8] {
        self.imported.package()
    }

    /// Returns the import warnings.
    #[must_use]
    pub fn warnings(&self) -> &[crate::XlsxWarning] {
        self.imported.warnings()
    }

    /// Returns the source path of a workbook opened from a file.
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        self.imported.source_path()
    }

    /// Returns the sheets in workbook order.
    #[must_use]
    pub fn sheets(&self) -> &[Sheet] {
        self.imported.workbook().sheets()
    }

    /// Returns whether any edit, structural operation or sheet operation is
    /// pending.
    ///
    /// A save always reproduces the current model; this flag only tells a caller
    /// whether the output can differ from the source package.
    #[must_use]
    pub fn is_modified(&self) -> bool {
        self.structural || self.edits.values().any(|edit| !edit.is_empty())
    }

    /// Returns the workbook-order index of a sheet name.
    #[must_use]
    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        self.imported.workbook().sheet_index(name)
    }

    /// Borrows one worksheet for editing.
    ///
    /// Returns [`XlsxError::StructuralEdit`] when the workbook has no sheet with
    /// this name, when the sheet is a chartsheet or another non-grid sheet, or
    /// when the workbook holds more than one sheet with this name (which
    /// SpreadsheetML forbids but a damaged file may contain).
    pub fn sheet_mut(&mut self, name: &str) -> Result<EditableWorksheet<'_>, XlsxError> {
        let Self {
            imported, edits, ..
        } = self;
        let workbook = imported.workbook_mut();
        let (index, part) = {
            let mut matches = workbook
                .sheets()
                .iter()
                .enumerate()
                .filter(|(_, sheet)| sheet.name() == name);
            let Some((index, sheet)) = matches.next() else {
                return Err(XlsxError::StructuralEdit {
                    reason: format!("the workbook has no sheet named {name:?}"),
                });
            };
            if matches.next().is_some() {
                return Err(XlsxError::StructuralEdit {
                    reason: format!("the workbook declares more than one sheet named {name:?}"),
                });
            }
            if !matches!(sheet.kind(), SheetKind::Worksheet) {
                return Err(XlsxError::StructuralEdit {
                    reason: format!(
                        "sheet {name:?} is not a grid worksheet, so it has no cells to edit"
                    ),
                });
            }
            (index, sheet.part_name().to_owned())
        };
        let Some(sheet) = workbook.sheet_mut(index) else {
            return Err(XlsxError::StructuralEdit {
                reason: format!("sheet {name:?} disappeared from the workbook"),
            });
        };
        let Some(worksheet) = sheet.worksheet_mut() else {
            return Err(XlsxError::StructuralEdit {
                reason: format!("sheet {name:?} has no imported worksheet contents"),
            });
        };
        Ok(EditableWorksheet {
            worksheet,
            edit: edits.entry(part).or_default(),
        })
    }

    /// Appends an empty worksheet named `name` and returns its index.
    ///
    /// The new sheet gets a fresh part name (`xl/worksheets/sheetN.xml` in the
    /// directory of the existing worksheets), a new relationship id, a new
    /// `sheetId` and a content-type override. It is appended last in workbook
    /// order; `bookViews`/`activeTab` are not adjusted, so a caller that wants
    /// the new sheet to be active must handle that itself.
    pub fn insert_sheet(&mut self, name: &str) -> Result<usize, XlsxError> {
        validate_sheet_name(name)?;
        if self.imported.workbook().sheet_index(name).is_some() {
            return Err(XlsxError::StructuralEdit {
                reason: format!("the workbook already has a sheet named {name:?}"),
            });
        }
        let part = self.free_worksheet_part_name()?;
        let sheet_id = self
            .imported
            .workbook()
            .maximum_sheet_id()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| XlsxError::StructuralEdit {
                reason: "the workbook has no free sheetId left".to_owned(),
            })?;
        let sheet = Sheet::new(
            name.to_owned(),
            sheet_id,
            SheetVisibility::Visible,
            part.clone(),
            SheetKind::Worksheet,
            Some(Worksheet::new(part)),
            Vec::new(),
        );
        let index = self.imported.workbook_mut().push_sheet(sheet);
        self.structural = true;
        Ok(index)
    }

    /// Renames a sheet.
    ///
    /// Only the `name` attribute of the `<sheet>` element is rewritten. Defined
    /// names, print areas, chart series references and formulas that mention the
    /// old name are not rewritten.
    pub fn rename_sheet(&mut self, name: &str, new_name: &str) -> Result<(), XlsxError> {
        validate_sheet_name(new_name)?;
        let index = self.imported.workbook().sheet_index(name).ok_or_else(|| {
            XlsxError::StructuralEdit {
                reason: format!("the workbook has no sheet named {name:?}"),
            }
        })?;
        if name != new_name && self.imported.workbook().sheet_index(new_name).is_some() {
            return Err(XlsxError::StructuralEdit {
                reason: format!("the workbook already has a sheet named {new_name:?}"),
            });
        }
        let workbook = self.imported.workbook_mut();
        let Some(sheet) = workbook.sheet_mut(index) else {
            return Err(XlsxError::StructuralEdit {
                reason: format!("sheet {name:?} disappeared from the workbook"),
            });
        };
        sheet.set_name(new_name.to_owned());
        self.structural = true;
        Ok(())
    }

    /// Removes a sheet, its workbook relationship, its content-type declaration
    /// and its package part.
    ///
    /// Deleting the last visible sheet is rejected: a workbook must keep at
    /// least one sheet a user can see. Relationships that other sheets hold to
    /// the deleted part, defined names and charts are not repaired.
    pub fn remove_sheet(&mut self, name: &str) -> Result<(), XlsxError> {
        let workbook = self.imported.workbook_mut();
        let index = workbook
            .sheet_index(name)
            .ok_or_else(|| XlsxError::StructuralEdit {
                reason: format!("the workbook has no sheet named {name:?}"),
            })?;
        let Some(sheet) = workbook.sheet(index) else {
            return Err(XlsxError::StructuralEdit {
                reason: format!("sheet {name:?} disappeared from the workbook"),
            });
        };
        if sheet.visibility() == SheetVisibility::Visible {
            let visible = workbook
                .sheets()
                .iter()
                .filter(|sheet| sheet.visibility() == SheetVisibility::Visible)
                .count();
            if visible <= 1 {
                return Err(XlsxError::StructuralEdit {
                    reason: format!(
                        "sheet {name:?} is the last visible sheet; a workbook must keep at least one"
                    ),
                });
            }
        }
        let part = sheet.part_name().to_owned();
        if workbook.remove_sheet(index).is_none() {
            return Err(XlsxError::StructuralEdit {
                reason: format!("sheet {name:?} disappeared from the workbook"),
            });
        }
        self.edits.remove(&part);
        self.structural = true;
        Ok(())
    }

    /// Returns a package part name no existing part or sheet uses.
    fn free_worksheet_part_name(&self) -> Result<String, XlsxError> {
        let workbook = self.imported.workbook();
        let directory = workbook
            .sheets()
            .iter()
            .find_map(|sheet| {
                sheet
                    .part_name()
                    .rsplit_once('/')
                    .map(|(dir, _)| dir.to_owned())
            })
            .unwrap_or_else(|| "xl/worksheets".to_owned());
        let archive = open_archive(self.imported.package())?;
        let existing: BTreeSet<String> = archive
            .file_names()
            .map(|name| name.map(|name| name.into_owned()))
            .collect::<Result<_, _>>()
            .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
        for number in 1..=u32::from(u16::MAX) {
            let candidate = format!("{directory}/sheet{number}.xml");
            let used = existing.contains(&candidate)
                || workbook
                    .sheets()
                    .iter()
                    .any(|sheet| sheet.part_name() == candidate);
            if !used {
                return Ok(candidate);
            }
        }
        Err(XlsxError::StructuralEdit {
            reason: format!("no free worksheet part name is left in {directory}"),
        })
    }

    /// Returns every part that has pending edits.
    pub(crate) fn edited_parts(&self) -> impl Iterator<Item = (&str, &SheetEdit)> {
        self.edits
            .iter()
            .filter(|(_, edit)| !edit.is_empty())
            .map(|(part, edit)| (part.as_str(), edit))
    }

    /// Writes a fidelity copy to a seekable writer.
    ///
    /// The original package is copied entry by entry. Only the parts a change
    /// requires are rewritten: an edited worksheet part, and for structural
    /// sheet changes the workbook part, its relationships part and the content
    /// types. Every other part, and every byte of a rewritten part that no edit
    /// touched, stays identical.
    pub fn write_fidelity_copy<W: std::io::Write + Seek>(
        &self,
        writer: W,
    ) -> Result<(), XlsxError> {
        let plan = plan_fidelity_copy(self)?;
        write_package(self.imported.package(), &plan, writer)
    }

    /// Writes a fidelity copy to `destination`, replacing it atomically.
    ///
    /// `destination` may be the file this workbook was imported from: the copy
    /// is built from the in-memory package snapshot into a temporary file in the
    /// destination's directory, verified as an XLSX package, and only then moved
    /// over the destination. Any failure removes the temporary file and leaves
    /// the previous destination bytes in place.
    pub fn write_fidelity_copy_file(&self, destination: impl AsRef<Path>) -> Result<(), XlsxError> {
        let plan = plan_fidelity_copy(self)?;
        crate::save::write_atomic(destination.as_ref(), |file| {
            write_package(self.imported.package(), &plan, file)
        })
    }
}

/// Borrows one worksheet and its pending edits.
///
/// The value keeps the model and the edit trail in step: every method that
/// changes the model also records what a save has to re-render, so there is no
/// way to edit a sheet without the save seeing it.
#[derive(Debug)]
pub struct EditableWorksheet<'a> {
    worksheet: &'a mut Worksheet,
    edit: &'a mut SheetEdit,
}

impl EditableWorksheet<'_> {
    /// Returns the worksheet part name.
    #[must_use]
    pub fn part_name(&self) -> &str {
        self.worksheet.part_name()
    }

    /// Borrows the worksheet model.
    #[must_use]
    pub fn worksheet(&self) -> &Worksheet {
        self.worksheet
    }

    /// Returns the `<dimension>` a save would declare: the bounding box of the
    /// stored cells, or `A1` for an empty sheet.
    #[must_use]
    pub fn dimension(&self) -> CellRange {
        worksheet_dimension(self.worksheet)
    }

    /// Sets one cell to `input`.
    pub fn set_cell(&mut self, address: CellAddress, input: CellInput) -> Result<(), XlsxError> {
        let prepared = input.prepare(self.worksheet.part_name())?;
        self.check_target(address)?;
        self.apply(address, &prepared);
        Ok(())
    }

    /// Sets one cell from an A1 reference such as `B7`.
    pub fn set_cell_a1(&mut self, reference: &str, input: CellInput) -> Result<(), XlsxError> {
        self.set_cell(CellAddress::parse(reference)?, input)
    }

    /// Clears one cell's value, keeping its style and any formula.
    pub fn clear_cell(&mut self, address: CellAddress) -> Result<(), XlsxError> {
        self.set_cell(address, CellInput::Blank)
    }

    /// Sets a formula on one cell, dropping any cached value.
    pub fn set_formula(&mut self, address: CellAddress, text: &str) -> Result<(), XlsxError> {
        self.set_cell(address, CellInput::Formula(text.to_owned()))
    }

    /// Sets a formula and the result an engine already computed for it.
    ///
    /// This is the only way a formula cell receives a cached `<v>`. Passing
    /// `None` for the cache is the same as [`Self::set_formula`]: the cell then
    /// stores the formula text alone and the next reader recalculates it.
    ///
    /// The cache is never invented. A caller that could not evaluate the
    /// formula passes `None` rather than a guessed value, which keeps the cell
    /// visibly "not calculated" instead of silently wrong.
    pub fn set_formula_with_cache(
        &mut self,
        address: CellAddress,
        text: &str,
        cache: Option<FormulaCache>,
    ) -> Result<(), XlsxError> {
        let part = self.worksheet.part_name();
        let prepared = CellInput::Formula(text.to_owned()).prepare(part)?;
        let PreparedInput::Formula(text) = prepared else {
            unreachable!("a formula input always prepares as a formula");
        };
        let value = match cache {
            None => CellValue::Empty,
            Some(cache) => cache.into_value(part)?,
        };
        self.check_target(address)?;
        self.apply_formula_with_value(address, &text, value);
        Ok(())
    }

    /// Removes a formula while keeping the cell's cached value as a literal.
    pub fn clear_formula(&mut self, address: CellAddress) -> Result<(), XlsxError> {
        self.check_target(address)?;
        let Some(cell) = self.worksheet.cell_map_mut().get_mut(&address) else {
            return Ok(());
        };
        if cell.formula().is_none() {
            return Ok(());
        }
        cell.set_formula(None);
        if cell.is_blank() {
            self.worksheet.cell_map_mut().remove(&address);
            self.edit.touched.remove(&address);
            self.edit.removed.insert(address);
        } else {
            self.edit.touched.insert(address);
            self.edit.removed.remove(&address);
        }
        Ok(())
    }

    /// Writes the same value into every cell of `range`, returning the number of
    /// cells written.
    ///
    /// A range that covers a merged region other than through its anchor is
    /// rejected; see [`Worksheet::merge_containing`].
    pub fn fill(&mut self, range: CellRange, input: CellInput) -> Result<usize, XlsxError> {
        let prepared = input.prepare(self.worksheet.part_name())?;
        // The whole range is validated before the first cell is written, so a
        // rejected fill never leaves a half-written range behind.
        for address in range_addresses(range) {
            self.check_target(address)?;
        }
        let mut written = 0_usize;
        for address in range_addresses(range) {
            self.apply(address, &prepared);
            written += 1;
        }
        Ok(written)
    }

    /// Copies the resolved style index of `source` onto every cell of `target`.
    ///
    /// The styles part is never rewritten: a style is an index into the existing
    /// `cellXfs` table. When the source cell has no style the target cells lose
    /// their `s` attribute, which does not defeat a row or column style.
    pub fn copy_style(
        &mut self,
        source: CellAddress,
        target: CellRange,
    ) -> Result<usize, XlsxError> {
        self.check_target(source)?;
        let style = self.worksheet.cell_at(source).and_then(Cell::style_index);
        for address in range_addresses(target) {
            self.check_target(address)?;
        }
        let mut written = 0_usize;
        for address in range_addresses(target) {
            self.apply_style(address, style);
            written += 1;
        }
        Ok(written)
    }

    /// Writes one resolved style index to a cell, dropping the cell when it ends
    /// up carrying nothing.
    fn apply_style(&mut self, address: CellAddress, style: Option<u32>) {
        if let Some(cell) = self.worksheet.cell_map_mut().get_mut(&address) {
            cell.set_style(style);
            if cell.is_blank() {
                self.worksheet.cell_map_mut().remove(&address);
                self.edit.touched.remove(&address);
                self.edit.removed.insert(address);
            } else {
                self.edit.touched.insert(address);
                self.edit.removed.remove(&address);
            }
            return;
        }
        let cell = Cell::new(address, CellValue::Empty, None, style);
        if cell.is_blank() {
            return;
        }
        self.worksheet.cell_map_mut().insert(address, cell);
        self.edit.touched.insert(address);
        self.edit.removed.remove(&address);
    }

    /// Inserts `count` empty rows before row `at`.
    ///
    /// Cells, row metadata, merged regions and the frozen pane's top-left cell
    /// keep their relative position: rows at or below `at` move down, a merged
    /// region that spans the insertion point grows by `count`, and formulas keep
    /// their text verbatim, so a formula that referenced `B2` keeps referencing
    /// `B2` rather than the cell that moved there.
    pub fn insert_rows(&mut self, at: u32, count: u32) -> Result<(), XlsxError> {
        self.insert_axis(Axis::Row, at, count)
    }

    /// Deletes `count` rows starting at row `at`.
    ///
    /// Merged regions shrink and are removed when nothing is left; a formula in
    /// a surviving row keeps its text verbatim.
    pub fn remove_rows(&mut self, at: u32, count: u32) -> Result<(), XlsxError> {
        self.remove_axis(Axis::Row, at, count)
    }

    /// Inserts `count` empty columns before column `at`.
    pub fn insert_columns(&mut self, at: u32, count: u32) -> Result<(), XlsxError> {
        self.insert_axis(Axis::Column, at, count)
    }

    /// Deletes `count` columns starting at column `at`.
    pub fn remove_columns(&mut self, at: u32, count: u32) -> Result<(), XlsxError> {
        self.remove_axis(Axis::Column, at, count)
    }

    /// Returns the merged regions as they are now.
    #[must_use]
    pub fn merged_regions(&self) -> &[CellRange] {
        self.worksheet.merged_regions()
    }

    /// Writes one prepared input at `address`.
    fn apply(&mut self, address: CellAddress, prepared: &PreparedInput) {
        match prepared {
            PreparedInput::Blank => self.apply_blank(address),
            PreparedInput::Formula(text) => self.apply_formula(address, text),
            PreparedInput::Number(value) => {
                let raw = format_number(*value);
                self.apply_value(address, CellValue::Number { value: *value, raw });
            }
            PreparedInput::Text(text) => {
                self.apply_value(address, CellValue::InlineString(text.clone()));
            }
            PreparedInput::Boolean(value) => {
                self.apply_value(address, CellValue::Boolean(*value));
            }
            PreparedInput::Error(text) => {
                self.apply_value(address, CellValue::Error(text.clone()));
            }
        }
    }

    fn apply_value(&mut self, address: CellAddress, value: CellValue) {
        let style = self.worksheet.cell_at(address).and_then(Cell::style_index);
        self.worksheet
            .cell_map_mut()
            .insert(address, Cell::new(address, value, None, style));
        self.mark(address);
    }

    fn apply_formula(&mut self, address: CellAddress, text: &str) {
        self.apply_formula_with_value(address, text, CellValue::Empty);
    }

    /// Writes a formula cell together with the value cached beside it.
    ///
    /// `value` is [`CellValue::Empty`] for the usual "recalculate me" cell and
    /// a real value only when an engine supplied one.
    fn apply_formula_with_value(&mut self, address: CellAddress, text: &str, value: CellValue) {
        let style = self.worksheet.cell_at(address).and_then(Cell::style_index);
        let formula = Formula::new(text.to_owned(), FormulaKind::Normal, None, None);
        self.worksheet
            .cell_map_mut()
            .insert(address, Cell::new(address, value, Some(formula), style));
        self.mark(address);
    }

    fn apply_blank(&mut self, address: CellAddress) {
        let Some(cell) = self.worksheet.cell_at(address) else {
            self.edit.touched.remove(&address);
            self.edit.removed.remove(&address);
            return;
        };
        let keep = cell.formula().is_some() || cell.style_index().is_some();
        if keep {
            if let Some(cell) = self.worksheet.cell_map_mut().get_mut(&address) {
                cell.set_value(CellValue::Empty);
            }
            self.mark(address);
        } else {
            self.worksheet.cell_map_mut().remove(&address);
            self.edit.touched.remove(&address);
            self.edit.removed.insert(address);
        }
    }

    /// Records that a save must re-render `address`.
    fn mark(&mut self, address: CellAddress) {
        self.edit.touched.insert(address);
        self.edit.removed.remove(&address);
    }

    /// Rejects an address covered by a merged region that is not its anchor.
    fn check_target(&self, address: CellAddress) -> Result<(), XlsxError> {
        let Some(region) = self.worksheet.merge_containing(address) else {
            return Ok(());
        };
        if region.start() == address {
            return Ok(());
        }
        Err(XlsxError::MergedCell {
            cell: address.to_a1(),
            region: region.to_a1(),
        })
    }

    fn insert_axis(&mut self, axis: Axis, at: u32, count: u32) -> Result<(), XlsxError> {
        self.validate_axis(axis, at, count, false)?;
        let op = AxisOp {
            at,
            count,
            delete: false,
        };
        self.shift_model(axis, op)?;
        self.shift_merges(axis, op);
        self.edit.shift_address_sets(axis, op);
        self.edit.ops_mut(axis).push(op);
        Ok(())
    }

    fn remove_axis(&mut self, axis: Axis, at: u32, count: u32) -> Result<(), XlsxError> {
        self.validate_axis(axis, at, count, true)?;
        let op = AxisOp {
            at,
            count,
            delete: true,
        };
        self.shift_model(axis, op)?;
        self.shift_merges(axis, op);
        self.edit.shift_address_sets(axis, op);
        self.edit.ops_mut(axis).push(op);
        Ok(())
    }

    /// Rejects an operation that would leave the worksheet grid.
    fn validate_axis(
        &self,
        axis: Axis,
        at: u32,
        count: u32,
        delete: bool,
    ) -> Result<(), XlsxError> {
        if count == 0 {
            return Err(XlsxError::StructuralEdit {
                reason: format!(
                    "the number of {}s to move must be at least one",
                    axis.label()
                ),
            });
        }
        if self.worksheet.has_unreadable_references() {
            return Err(XlsxError::StructuralEdit {
                reason: format!(
                    "{} has a cell whose reference cannot be read, so {}s cannot be shifted",
                    self.worksheet.part_name(),
                    axis.label()
                ),
            });
        }
        let maximum = axis.maximum();
        if at > maximum {
            return Err(XlsxError::StructuralEdit {
                reason: format!(
                    "the {} index {at} is outside the worksheet grid",
                    axis.label()
                ),
            });
        }
        let Some(end) = at.checked_add(count) else {
            return Err(XlsxError::StructuralEdit {
                reason: format!("the {} range is outside the worksheet grid", axis.label()),
            });
        };
        if end > maximum.saturating_add(1) {
            return Err(XlsxError::StructuralEdit {
                reason: format!("the {} range is outside the worksheet grid", axis.label()),
            });
        }
        if delete {
            if let Some((row, column)) = self.worksheet.maximum_used() {
                let used = match axis {
                    Axis::Row => row,
                    Axis::Column => column,
                };
                if at > used {
                    return Err(XlsxError::StructuralEdit {
                        reason: format!("there is no {} at index {at} to delete", axis.label()),
                    });
                }
            } else {
                return Err(XlsxError::StructuralEdit {
                    reason: format!("there is no {} at index {at} to delete", axis.label()),
                });
            }
        } else if let Some((row, column)) = self.worksheet.maximum_used() {
            let used = match axis {
                Axis::Row => row,
                Axis::Column => column,
            };
            if used >= at {
                let Some(moved) = used.checked_add(count) else {
                    return Err(XlsxError::StructuralEdit {
                        reason: format!(
                            "inserting {count} {}s at index {at} would push content outside the worksheet grid",
                            axis.label()
                        ),
                    });
                };
                if moved > maximum {
                    return Err(XlsxError::StructuralEdit {
                        reason: format!(
                            "inserting {count} {}s at index {at} would push content outside the worksheet grid",
                            axis.label()
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// Shifts cells, row metadata and column metadata along one axis.
    fn shift_model(&mut self, axis: Axis, op: AxisOp) -> Result<(), XlsxError> {
        let worksheet: &mut Worksheet = self.worksheet;
        let mut moved = BTreeMap::new();
        for (_, mut cell) in std::mem::take(worksheet.cell_map_mut()) {
            let Some(index) = op.map(axis.index(cell.address())) else {
                continue;
            };
            let Some(address) = axis.rebuild(cell.address(), index) else {
                return Err(XlsxError::StructuralEdit {
                    reason: format!("the {} shift left the worksheet grid", axis.label()),
                });
            };
            cell.set_address(address);
            moved.insert(address, cell);
        }
        *worksheet.cell_map_mut() = moved;
        match axis {
            Axis::Row => {
                let mut rows = BTreeMap::new();
                for (index, info) in worksheet.take_rows() {
                    if let Some(index) = op.map(index) {
                        rows.insert(index, info);
                    }
                }
                worksheet.replace_rows(rows);
            }
            Axis::Column => {
                let mut columns = BTreeMap::new();
                for (index, info) in worksheet.take_columns() {
                    if let Some(index) = op.map(index) {
                        columns.insert(index, info);
                    }
                }
                worksheet.replace_columns(columns);
            }
        }
        worksheet.clear_dimension();
        Ok(())
    }

    /// Shifts, grows, shrinks or drops merged regions along one axis.
    fn shift_merges(&mut self, axis: Axis, op: AxisOp) {
        let adjusted: Vec<CellRange> = self
            .worksheet
            .merged_regions()
            .iter()
            .filter_map(|region| adjust_merge(*region, axis, op))
            .collect();
        self.worksheet.replace_merges(adjusted);
    }
}

/// Returns every address of a range in row-major order.
fn range_addresses(range: CellRange) -> impl Iterator<Item = CellAddress> {
    (range.start().row()..=range.end().row()).flat_map(move |row| {
        (range.start().column()..=range.end().column())
            .filter_map(move |column| CellAddress::new(row, column))
    })
}

/// Returns the `<dimension>` a save writes for a worksheet.
pub(crate) fn worksheet_dimension(worksheet: &Worksheet) -> CellRange {
    worksheet.computed_range().unwrap_or_else(|| {
        let origin = CellAddress::origin();
        CellRange::new(origin, origin)
    })
}

/// Returns the merged region after one axis operation, or `None` when it is
/// gone.
///
/// A region entirely on one side of the operation moves; a region that spans an
/// insertion grows to keep all of its cells; a deletion inside a region shrinks
/// it, and a region left with a single cell is dropped.
fn adjust_merge(region: CellRange, axis: Axis, op: AxisOp) -> Option<CellRange> {
    let first = axis.index(region.start());
    let second = axis.index(region.end());
    let (first, second) = adjust_span(first, second, op)?;
    let start = axis.rebuild(region.start(), first)?;
    let end = axis.rebuild(region.end(), second)?;
    let adjusted = CellRange::new(start, end);
    if adjusted.is_single_cell() {
        return None;
    }
    Some(adjusted)
}

/// Applies one axis operation to an inclusive index range.
///
/// Returns `None` when the range is deleted entirely. This is the rule a writer
/// applies to merged regions and column definitions:
///
/// - a range entirely before the operation is unchanged;
/// - a range entirely after an insertion moves by the inserted count;
/// - a range entirely after a deletion moves up by the deleted count;
/// - a range that contains an insertion point grows to keep all of its
///   members;
/// - a range that contains deleted indices shrinks, and is dropped when nothing
///   is left.
pub(crate) fn adjust_span(first: u32, second: u32, op: AxisOp) -> Option<(u32, u32)> {
    if second < op.at {
        return Some((first, second));
    }
    if op.delete {
        let delete_end = op.at.saturating_add(op.count).saturating_sub(1);
        if first > delete_end {
            return Some((first - op.count, second - op.count));
        }
        let overlap_start = first.max(op.at);
        let overlap_end = second.min(delete_end);
        let removed = overlap_end.saturating_sub(overlap_start).saturating_add(1);
        let moved_first = if first < op.at { first } else { op.at };
        let moved_second = second.checked_sub(removed)?;
        if moved_second < moved_first {
            return None;
        }
        return Some((moved_first, moved_second));
    }
    if first >= op.at {
        Some((first.checked_add(op.count)?, second.checked_add(op.count)?))
    } else {
        Some((first, second.checked_add(op.count)?))
    }
}

/// Formats a number the way SpreadsheetML stores it.
pub(crate) fn format_number(value: f64) -> String {
    if value == 0.0 {
        // Normalizes -0.0 so the part never carries "-0".
        return "0".to_owned();
    }
    format!("{value}")
}

/// Rejects a sheet name SpreadsheetML cannot carry.
pub fn validate_sheet_name(name: &str) -> Result<(), XlsxError> {
    if name.is_empty() {
        return Err(XlsxError::StructuralEdit {
            reason: "a sheet name cannot be empty".to_owned(),
        });
    }
    if name.chars().count() > MAX_SHEET_NAME_CHARACTERS {
        return Err(XlsxError::StructuralEdit {
            reason: format!(
                "the sheet name {name:?} is longer than {MAX_SHEET_NAME_CHARACTERS} characters"
            ),
        });
    }
    if let Some(character) = name.chars().find(|character| {
        matches!(
            character,
            ':' | '\\' | '/' | '?' | '*' | '[' | ']' | '\'' | '\u{0}'
        ) || (*character as u32) < 0x20
    }) {
        return Err(XlsxError::StructuralEdit {
            reason: format!(
                "the sheet name {name:?} contains {character:?}, which SpreadsheetML does not allow"
            ),
        });
    }
    Ok(())
}
