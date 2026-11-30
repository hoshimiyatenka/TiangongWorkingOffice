// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Rendering a part as a patch of its original bytes.
//!
//! A save never re-serialises a part. It renders the smallest replacement it
//! can justify — one `<c>`, one `<row>`, the `<sheetData>` body, the
//! `<mergeCells>` block, the `<dimension>` element, one `<sheet>` element, one
//! relationship, one content-type override — and copies every other byte
//! verbatim. A part without a replacement is not rendered at all and is
//! raw-copied by the ZIP writer, so it stays byte-identical.

use std::collections::{BTreeMap, BTreeSet};

use crate::address::CellAddress;
use crate::edit::{Axis, SheetEdit, adjust_span, worksheet_dimension};
use crate::error::XlsxError;
use crate::index::{IndexedCell, IndexedRow, WorksheetIndex, index_worksheet};
use crate::model::{Cell, CellValue, Worksheet};
use crate::raw_xml::{
    Element, RawAttribute, Span, Visitor, attribute, attributes, escape_attribute_into,
    escape_text_into, replace_attribute, walk,
};
use crate::xml::{invalid_package, invalid_xml};

/// A byte replacement for one span.
pub(crate) struct Patch {
    /// The bytes to replace.
    pub(crate) span: Span,
    /// The replacement; empty when the span is removed.
    pub(crate) replacement: Vec<u8>,
}

impl Patch {
    /// Replaces a span.
    pub(crate) fn replace(span: Span, replacement: Vec<u8>) -> Self {
        Self { span, replacement }
    }

    /// Inserts bytes at an offset.
    pub(crate) fn insert(at: usize, replacement: Vec<u8>) -> Self {
        Self {
            span: Span { start: at, end: at },
            replacement,
        }
    }

    /// Removes a span.
    pub(crate) fn remove(span: Span) -> Self {
        Self {
            span,
            replacement: Vec::new(),
        }
    }
}

/// Applies non-overlapping patches to `xml`.
///
/// Patches are sorted by position. Overlapping spans are rejected rather than
/// silently corrupting the part, which can only happen when a redundant patch
/// was added by mistake.
pub(crate) fn apply_patches(
    xml: &[u8],
    part: &str,
    mut patches: Vec<Patch>,
) -> Result<Vec<u8>, XlsxError> {
    patches.sort_by_key(|patch| (patch.span.start, patch.span.end));
    let mut output = Vec::with_capacity(xml.len());
    let mut cursor = 0_usize;
    for patch in patches {
        if patch.span.start < cursor || patch.span.end < patch.span.start {
            return Err(invalid_package(
                part,
                "two rewrites of the same part overlap; nothing was written",
            ));
        }
        if patch.span.start > xml.len() || patch.span.end > xml.len() {
            return Err(invalid_package(
                part,
                "a rewrite points outside the part; nothing was written",
            ));
        }
        output.extend_from_slice(xml.get(cursor..patch.span.start).unwrap_or_default());
        output.extend_from_slice(&patch.replacement);
        cursor = patch.span.end;
    }
    output.extend_from_slice(xml.get(cursor..).unwrap_or_default());
    Ok(output)
}

/// Renders one edited worksheet part.
///
/// `xml` is the decompressed original part, without a byte order mark. The
/// result carries the same prologue, namespace declarations, column and pane
/// definitions and every untouched row and cell byte-for-byte.
pub(crate) fn render_worksheet_part(
    part: &str,
    xml: &[u8],
    worksheet: &Worksheet,
    edit: &SheetEdit,
) -> Result<Vec<u8>, XlsxError> {
    let index = index_worksheet(part, xml)?;
    if edit.has_structural_ops() && index.has_unaddressed_cells() {
        return Err(XlsxError::StructuralEdit {
            reason: format!(
                "{part} has a row or cell whose reference is missing or unreadable; inserting or deleting rows and columns needs every reference to be addressable"
            ),
        });
    }
    let mut patches = Vec::new();

    // `<dimension>`: declared from the model, not from the original element.
    let dimension = worksheet_dimension(worksheet);
    let dimension_element = format!(
        "<{prefix}dimension ref=\"{reference}\"/>",
        prefix = index.root_prefix,
        reference = dimension.to_a1()
    )
    .into_bytes();
    match index.dimension {
        Some(span) => patches.push(Patch::replace(span, dimension_element)),
        None => patches.push(Patch::insert(
            index.child_insert_offset("dimension"),
            dimension_element,
        )),
    }

    // `<sheetData>`: the body is rebuilt from the original rows, the edited
    // cells and any row an edit creates.
    let rows = RowRenderer {
        part,
        xml,
        index: &index,
        worksheet,
        edit,
        touched_by_row: touched_by_row(&edit.touched),
    };
    let existing_rows: BTreeSet<u32> = index
        .rows
        .iter()
        .filter_map(|row| row.index)
        .filter_map(|row| edit.map_axis(Axis::Row, row))
        .collect();
    match index.sheet_data {
        Some(_) => {
            let (start, end) = if index.sheet_data_self_closing {
                (
                    index.sheet_data_start_tag_end,
                    index.sheet_data_start_tag_end,
                )
            } else {
                (
                    index.sheet_data_start_tag_end,
                    index.sheet_data_end_tag_start,
                )
            };
            let body = rows.render(start, end, &existing_rows)?;
            match index.sheet_data {
                Some(span) if index.sheet_data_self_closing => {
                    let mut element = Vec::with_capacity(body.len() + 32);
                    element.extend_from_slice(b"<");
                    element.extend_from_slice(index.sheet_data_prefix.as_bytes());
                    element.extend_from_slice(b"sheetData>");
                    element.extend_from_slice(&body);
                    element.extend_from_slice(b"</");
                    element.extend_from_slice(index.sheet_data_prefix.as_bytes());
                    element.extend_from_slice(b"sheetData>");
                    patches.push(Patch::replace(span, element));
                }
                Some(_) => patches.push(Patch::replace(Span { start, end }, body)),
                None => {}
            }
        }
        None => {
            let body = rows.render(0, 0, &existing_rows)?;
            if !body.is_empty() {
                let mut element = Vec::with_capacity(body.len() + 32);
                element.extend_from_slice(b"<");
                element.extend_from_slice(index.sheet_data_prefix.as_bytes());
                element.extend_from_slice(b"sheetData>");
                element.extend_from_slice(&body);
                element.extend_from_slice(b"</");
                element.extend_from_slice(index.sheet_data_prefix.as_bytes());
                element.extend_from_slice(b"sheetData>");
                patches.push(Patch::insert(
                    index.child_insert_offset("sheetData"),
                    element,
                ));
            }
        }
    }

    // `<cols>`: column metadata follows the columns it describes. An entry that
    // spans an inserted column grows; an entry that loses all of its columns is
    // dropped, and an empty container is removed.
    if !edit.columns.is_empty() {
        if let Some(columns) = render_columns(&index, xml, part, edit)? {
            match columns {
                ColumnPatch::Elements(from_columns) => {
                    patches.extend(from_columns);
                }
                ColumnPatch::RemoveContainer(span) => patches.push(Patch::remove(span)),
            }
        }
    }

    // `<mergeCells>`: rewritten only when a structural operation changed it.
    if edit.has_structural_ops() {
        if let Some(block) = &index.merge_block {
            let unchanged = block.entries.len() == worksheet.merged_regions().len()
                && block
                    .entries
                    .iter()
                    .zip(worksheet.merged_regions())
                    .all(|(entry, region)| entry.range == Some(*region));
            if !unchanged {
                if worksheet.merged_regions().is_empty() {
                    patches.push(Patch::remove(block.span));
                } else {
                    let mut element = Vec::new();
                    element.extend_from_slice(b"<");
                    element.extend_from_slice(block.prefix.as_bytes());
                    element.extend_from_slice(
                        format!("mergeCells count=\"{}\">", worksheet.merged_regions().len())
                            .as_bytes(),
                    );
                    for region in worksheet.merged_regions() {
                        element.extend_from_slice(b"<");
                        element.extend_from_slice(block.prefix.as_bytes());
                        element.extend_from_slice(
                            format!("mergeCell ref=\"{}\"/>", region.to_a1()).as_bytes(),
                        );
                    }
                    element.extend_from_slice(b"</");
                    element.extend_from_slice(block.prefix.as_bytes());
                    element.extend_from_slice(b"mergeCells>");
                    patches.push(Patch::replace(block.span, element));
                }
            }
        }
    }

    apply_patches(xml, part, patches)
}

/// Groups the touched addresses by row.
fn touched_by_row(touched: &BTreeSet<CellAddress>) -> BTreeMap<u32, Vec<CellAddress>> {
    let mut grouped: BTreeMap<u32, Vec<CellAddress>> = BTreeMap::new();
    for address in touched {
        grouped.entry(address.row()).or_default().push(*address);
    }
    grouped
}

/// What the writer does with the `<cols>` block.
enum ColumnPatch {
    /// Per-entry replacements.
    Elements(Vec<Patch>),
    /// The block no longer describes any column.
    RemoveContainer(Span),
}

/// Renders the `<col>` definitions after a column insertion or deletion.
///
/// Returns `None` when no entry changed.
fn render_columns(
    index: &WorksheetIndex,
    xml: &[u8],
    part: &str,
    edit: &SheetEdit,
) -> Result<Option<ColumnPatch>, XlsxError> {
    let mut patches = Vec::new();
    let mut dropped = 0_usize;
    for column in &index.columns {
        let (Some(minimum), Some(maximum)) = (column.minimum, column.maximum) else {
            // A definition without usable bounds is left exactly as it was.
            continue;
        };
        if minimum == 0 || maximum < minimum {
            continue;
        }
        let mut span = (minimum - 1, maximum - 1);
        let mut removed = false;
        for op in &edit.columns {
            match adjust_span(span.0, span.1, *op) {
                Some(adjusted) => span = adjusted,
                None => {
                    removed = true;
                    break;
                }
            }
        }
        if removed {
            patches.push(Patch::remove(column.span));
            dropped += 1;
            continue;
        }
        let (new_minimum, new_maximum) = (span.0 + 1, span.1 + 1);
        if (new_minimum, new_maximum) == (minimum, maximum) {
            continue;
        }
        let raw = column.span.bytes(xml);
        let rendered = replace_attribute(raw, "min", &new_minimum.to_string(), part)?;
        let rendered = replace_attribute(&rendered, "max", &new_maximum.to_string(), part)?;
        patches.push(Patch::replace(column.span, rendered));
    }
    if patches.is_empty() {
        return Ok(None);
    }
    if dropped == index.columns.len() {
        if let Some(span) = index.cols_container {
            return Ok(Some(ColumnPatch::RemoveContainer(span)));
        }
    }
    Ok(Some(ColumnPatch::Elements(patches)))
}

/// Renders the `<sheetData>` body of one part.
struct RowRenderer<'a> {
    part: &'a str,
    xml: &'a [u8],
    index: &'a WorksheetIndex,
    worksheet: &'a Worksheet,
    edit: &'a SheetEdit,
    touched_by_row: BTreeMap<u32, Vec<CellAddress>>,
}

impl RowRenderer<'_> {
    /// Renders the body between `body_start` and `body_end` of the original
    /// part.
    fn render(
        &self,
        body_start: usize,
        body_end: usize,
        existing_rows: &BTreeSet<u32>,
    ) -> Result<Vec<u8>, XlsxError> {
        let mut output = Vec::new();
        let mut new_rows: Vec<(u32, &Vec<CellAddress>)> = self
            .touched_by_row
            .iter()
            .filter(|(row, _)| !existing_rows.contains(row))
            .map(|(row, cells)| (*row, cells))
            .collect();
        new_rows.sort_by_key(|(row, _)| *row);
        let mut pending = new_rows.into_iter().peekable();
        let mut cursor = body_start;
        for row in &self.index.rows {
            let new_index = row.index.and_then(|old| self.edit.map_axis(Axis::Row, old));
            let Some(new_index) = new_index else {
                // A deleted row takes its bytes and the whitespace before it.
                cursor = cursor.max(row.span.end);
                continue;
            };
            if self.index.rows_ascending {
                while let Some((pending_index, cells)) = pending.peek() {
                    if *pending_index >= new_index {
                        break;
                    }
                    let (pending_index, cells) = (pending_index.to_owned(), cells.to_owned());
                    pending.next();
                    self.emit_new_row(&mut output, pending_index, cells)?;
                }
            }
            output.extend_from_slice(self.xml.get(cursor..row.span.start).unwrap_or_default());
            cursor = row.span.end;
            self.emit_row(&mut output, row, new_index)?;
        }
        output.extend_from_slice(self.xml.get(cursor..body_end).unwrap_or_default());
        // A part whose rows are not in ascending order appends new rows instead
        // of guessing where they belong.
        for (row, cells) in pending {
            self.emit_new_row(&mut output, row, cells)?;
        }
        Ok(output)
    }

    /// Emits one original row, verbatim when nothing in it changed.
    fn emit_row(
        &self,
        output: &mut Vec<u8>,
        row: &IndexedRow,
        new_index: u32,
    ) -> Result<(), XlsxError> {
        let row_shifted = row.index != Some(new_index);
        let touched = self.touched_by_row.get(&new_index);
        let mut changed = row_shifted || touched.is_some_and(|cells| !cells.is_empty());
        if !changed {
            for cell in &row.cells {
                let mapped = cell.address.and_then(|address| self.map_address(address));
                if mapped != cell.address || mapped.is_none() {
                    changed = true;
                    break;
                }
                if let Some(address) = mapped {
                    if self.edit.removed.contains(&address) {
                        changed = true;
                        break;
                    }
                }
            }
        }
        if !changed {
            output.extend_from_slice(row_bytes(self.xml, row.span));
            return Ok(());
        }

        let raw_tag = self
            .xml
            .get(row.span.start..row.start_tag_end)
            .unwrap_or_default();
        if row_shifted {
            let reference = (new_index + 1).to_string();
            output.extend_from_slice(&replace_attribute(raw_tag, "r", &reference, self.part)?);
        } else {
            output.extend_from_slice(raw_tag);
        }
        if row.self_closing {
            // `<row r="1"/>` becomes an explicit element that can hold cells.
            let last = output.len().saturating_sub(2);
            if output.get(last) == Some(&b'/') {
                output.remove(last);
            }
        }
        let mut cells: Vec<(u32, Vec<u8>)> =
            Vec::with_capacity(row.cells.len() + touched.map_or(0, Vec::len));
        let mut present: BTreeSet<u32> = BTreeSet::new();
        let mut previous_column = 0_u32;
        for cell in &row.cells {
            // `None` here means the reference cannot be read at all; `Some(None)`
            // means a structural operation deleted the cell's column.
            let mapped = cell.address.map(|address| self.map_address(address));
            let address = match mapped {
                Some(Some(address)) => address,
                Some(None) => continue,
                None => {
                    // A cell whose reference cannot be read keeps its document
                    // position: it is copied verbatim, never reordered or lost.
                    if let Some(bytes) = some_bytes(cell.span.bytes(self.xml)) {
                        cells.push((previous_column, bytes));
                    }
                    continue;
                }
            };
            let column = address.column();
            previous_column = column;
            present.insert(column);
            if self.edit.removed.contains(&address) {
                continue;
            }
            let bytes = if self.edit.touched.contains(&address) {
                self.render_cell(address, Some(cell))?
            } else {
                self.copy_cell(cell, address)?
            };
            if !bytes.is_empty() {
                cells.push((column, bytes));
            }
        }
        if let Some(touched) = touched {
            for address in touched {
                if present.contains(&address.column()) {
                    continue;
                }
                let bytes = self.render_cell(*address, None)?;
                if !bytes.is_empty() {
                    cells.push((address.column(), bytes));
                }
            }
        }
        cells.sort_by_key(|(column, _)| *column);
        for (_, bytes) in cells {
            output.extend_from_slice(&bytes);
        }
        if row.self_closing {
            output.extend_from_slice(b"</");
            output.extend_from_slice(row_prefix(self.index).as_bytes());
            output.extend_from_slice(b"row>");
        } else {
            output.extend_from_slice(
                self.xml
                    .get(row.end_tag_start..row.span.end)
                    .unwrap_or_default(),
            );
        }
        Ok(())
    }

    /// Emits a row an edit created.
    fn emit_new_row(
        &self,
        output: &mut Vec<u8>,
        row: u32,
        cells: &[CellAddress],
    ) -> Result<(), XlsxError> {
        let prefix = if self.index.row_prefix.is_empty() {
            self.index.sheet_data_prefix.clone()
        } else {
            self.index.row_prefix.clone()
        };
        output.extend_from_slice(format!("<{prefix}row r=\"{}\">", row + 1).as_bytes());
        let mut rendered: Vec<(u32, Vec<u8>)> = Vec::with_capacity(cells.len());
        for address in cells {
            if self.edit.removed.contains(address) {
                continue;
            }
            let bytes = self.render_cell(*address, None)?;
            if !bytes.is_empty() {
                rendered.push((address.column(), bytes));
            }
        }
        rendered.sort_by_key(|(column, _)| *column);
        for (_, bytes) in rendered {
            output.extend_from_slice(&bytes);
        }
        output.extend_from_slice(format!("</{prefix}row>").as_bytes());
        Ok(())
    }

    /// Copies one unchanged cell, rewriting its `r` attribute when a structural
    /// operation moved it.
    fn copy_cell(&self, cell: &IndexedCell, address: CellAddress) -> Result<Vec<u8>, XlsxError> {
        if cell.address == Some(address) {
            return Ok(cell.span.bytes(self.xml).to_vec());
        }
        let raw_tag = self
            .xml
            .get(cell.span.start..cell.start_tag_end)
            .unwrap_or_default();
        let mut output = replace_attribute(raw_tag, "r", &address.to_a1(), self.part)?;
        output.extend_from_slice(
            self.xml
                .get(cell.start_tag_end..cell.span.end)
                .unwrap_or_default(),
        );
        Ok(output)
    }

    /// Renders one edited cell from the model.
    fn render_cell(
        &self,
        address: CellAddress,
        original: Option<&IndexedCell>,
    ) -> Result<Vec<u8>, XlsxError> {
        let Some(cell) = self.worksheet.cell_at(address) else {
            return Ok(Vec::new());
        };
        let original_tag =
            original.and_then(|cell| self.xml.get(cell.span.start..cell.start_tag_end));
        render_cell_element(
            self.part,
            &self.index.cell_prefix,
            address,
            cell,
            original_tag,
        )
    }

    /// Maps a pre-operation cell address to its current address.
    fn map_address(&self, address: CellAddress) -> Option<CellAddress> {
        let row = self.edit.map_axis(Axis::Row, address.row())?;
        let column = self.edit.map_axis(Axis::Column, address.column())?;
        CellAddress::new(row, column)
    }
}

/// Returns the bytes of one row element.
fn row_bytes(xml: &[u8], span: Span) -> &[u8] {
    span.bytes(xml)
}

/// Returns owned bytes unless the slice is empty, which keeps an empty replaced
/// cell out of the rebuilt row.
fn some_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    (!bytes.is_empty()).then(|| bytes.to_vec())
}

/// Returns the namespace prefix a row element uses.
fn row_prefix(index: &WorksheetIndex) -> &str {
    if index.row_prefix.is_empty() {
        &index.sheet_data_prefix
    } else {
        &index.row_prefix
    }
}

/// Renders one `<c>` element from the model.
///
/// The original start tag supplies every attribute this crate does not own
/// (`cm`, `vm`, `ph` and producer extensions); `r`, `s` and `t` are written from
/// the model.
fn render_cell_element(
    part: &str,
    cell_prefix: &str,
    address: CellAddress,
    cell: &Cell,
    original_tag: Option<&[u8]>,
) -> Result<Vec<u8>, XlsxError> {
    let keep_original_type = matches!(cell.value(), CellValue::Unknown { .. });
    let mut tag = Vec::with_capacity(32);
    tag.push(b'<');
    tag.extend_from_slice(cell_prefix.as_bytes());
    tag.extend_from_slice(b"c r=\"");
    tag.extend_from_slice(address.to_a1().as_bytes());
    tag.push(b'"');
    if let Some(raw_tag) = original_tag {
        for attribute in attributes(raw_tag, part)? {
            if matches!(attribute.local_name(), "r" | "s") {
                continue;
            }
            if attribute.local_name() == "t" && !keep_original_type {
                continue;
            }
            push_attribute(&mut tag, &attribute, raw_tag);
        }
    }
    if let Some(style) = cell.style_index() {
        tag.extend_from_slice(format!(" s=\"{style}\"").as_bytes());
    }
    let (cell_type, body) = render_cell_body(cell, cell.formula().is_some());
    if let Some(cell_type) = cell_type {
        if !keep_original_type {
            tag.extend_from_slice(format!(" t=\"{cell_type}\"").as_bytes());
        }
    }
    let mut output = tag;
    if body.is_none() && cell.formula().is_none() {
        output.extend_from_slice(b"/>");
        return Ok(output);
    }
    output.push(b'>');
    if let Some(formula) = cell.formula() {
        output.extend_from_slice(b"<");
        output.extend_from_slice(cell_prefix.as_bytes());
        output.extend_from_slice(b"f>");
        escape_text_into(&mut output, formula.text());
        output.extend_from_slice(b"</");
        output.extend_from_slice(cell_prefix.as_bytes());
        output.extend_from_slice(b"f>");
    }
    if let Some(kind) = body {
        match kind {
            CellBody::Value(text) => {
                output.extend_from_slice(b"<");
                output.extend_from_slice(cell_prefix.as_bytes());
                output.extend_from_slice(b"v>");
                escape_text_into(&mut output, &text);
                output.extend_from_slice(b"</");
                output.extend_from_slice(cell_prefix.as_bytes());
                output.extend_from_slice(b"v>");
            }
            CellBody::InlineString(text) => {
                output.extend_from_slice(b"<");
                output.extend_from_slice(cell_prefix.as_bytes());
                output.extend_from_slice(b"is><");
                output.extend_from_slice(cell_prefix.as_bytes());
                output.extend_from_slice(b"t xml:space=\"preserve\">");
                escape_text_into(&mut output, &text);
                output.extend_from_slice(b"</");
                output.extend_from_slice(cell_prefix.as_bytes());
                output.extend_from_slice(b"t></");
                output.extend_from_slice(cell_prefix.as_bytes());
                output.extend_from_slice(b"is>");
            }
        }
    }
    output.extend_from_slice(b"</");
    output.extend_from_slice(cell_prefix.as_bytes());
    output.extend_from_slice(b"c>");
    Ok(output)
}

/// The payload of a rendered cell.
enum CellBody {
    /// A `<v>` value.
    Value(String),
    /// An `<is><t>` inline string.
    InlineString(String),
}

/// Returns the `t` attribute and the payload a value needs.
///
/// The `t` attribute is `None` for a number, which is the SpreadsheetML default.
fn render_cell_body(cell: &Cell, has_formula: bool) -> (Option<&'static str>, Option<CellBody>) {
    match cell.value() {
        CellValue::Empty => (None, None),
        CellValue::Number { raw, .. } => (None, Some(CellBody::Value(raw.clone()))),
        CellValue::Boolean(value) => (
            Some("b"),
            Some(CellBody::Value(if *value { "1" } else { "0" }.to_owned())),
        ),
        CellValue::Error(text) => (Some("e"), Some(CellBody::Value(text.clone()))),
        CellValue::Unknown { raw } => (None, Some(CellBody::Value(raw.clone()))),
        CellValue::InlineString(text) => {
            if has_formula {
                (Some("str"), Some(CellBody::Value(text.clone())))
            } else {
                (
                    Some("inlineStr"),
                    Some(CellBody::InlineString(text.clone())),
                )
            }
        }
        CellValue::SharedString { index, text } => {
            if has_formula {
                (Some("str"), Some(CellBody::Value(text.clone())))
            } else {
                (Some("s"), Some(CellBody::Value(index.to_string())))
            }
        }
        CellValue::FormulaString(text) => (Some("str"), Some(CellBody::Value(text.clone()))),
    }
}

/// Appends one preserved attribute, keeping its raw value bytes.
fn push_attribute(output: &mut Vec<u8>, attribute: &RawAttribute<'_>, raw_tag: &[u8]) {
    output.push(b' ');
    output.extend_from_slice(attribute.name.as_bytes());
    output.extend_from_slice(b"=\"");
    output.extend_from_slice(attribute.value.bytes(raw_tag));
    output.push(b'"');
}

/// One `<sheet>` declaration of a workbook part.
#[derive(Debug, Clone)]
pub(crate) struct DeclaredSheet {
    /// The `name` attribute.
    pub(crate) name: String,
    /// The qualified relationship-id attribute name, for example `r:id`.
    pub(crate) relationship_attribute: Option<String>,
    /// The relationship id value.
    pub(crate) relationship_id: Option<String>,
    /// Namespace prefix of the element, including the colon.
    pub(crate) prefix: String,
    /// Byte range of the element.
    pub(crate) span: Span,
    /// Offset one past the start tag.
    pub(crate) start_tag_end: usize,
}

/// A scanned workbook part.
#[derive(Debug)]
pub(crate) struct WorkbookPart {
    /// Namespace prefix of the root element.
    pub(crate) root_prefix: String,
    /// Byte range of the `<sheets>` container, if present.
    pub(crate) sheets_container: Option<Span>,
    /// Offset where the root end tag begins.
    pub(crate) root_end_tag_start: usize,
    /// Whether the root element is written as `<workbook/>`.
    pub(crate) root_self_closing: bool,
    /// Whether the `<sheets>` container is written as `<sheets/>`.
    pub(crate) sheets_container_self_closing: bool,
    /// The declared sheets in document order.
    pub(crate) sheets: Vec<DeclaredSheet>,
}

/// Maximum number of `<sheet>` elements a rewrite accepts.
pub(crate) const MAX_DECLARED_SHEETS: usize = 65_536;

/// Scans the workbook part for its `<sheet>` declarations.
pub(crate) fn scan_workbook_part(part: &str, xml: &[u8]) -> Result<WorkbookPart, XlsxError> {
    let mut scanner = WorkbookScanner {
        part,
        xml,
        part_model: WorkbookPart {
            root_prefix: String::new(),
            sheets_container: None,
            root_end_tag_start: xml.len(),
            root_self_closing: false,
            sheets_container_self_closing: false,
            sheets: Vec::new(),
        },
        root_seen: false,
    };
    walk(xml, part, &mut scanner)?;
    if !scanner.root_seen {
        return Err(invalid_package(
            part,
            "the workbook part has no root element",
        ));
    }
    Ok(scanner.part_model)
}

struct WorkbookScanner<'a> {
    part: &'a str,
    xml: &'a [u8],
    part_model: WorkbookPart,
    root_seen: bool,
}

impl Visitor for WorkbookScanner<'_> {
    fn start(&mut self, element: &Element<'_>, tag: &[u8]) -> Result<(), XlsxError> {
        match element.depth {
            1 => {
                if element.local_name() != "workbook" {
                    return Err(invalid_package(
                        self.part,
                        "the root element must be workbook",
                    ));
                }
                self.root_seen = true;
                self.part_model.root_prefix = element.prefix().to_owned();
                self.part_model.root_self_closing = element.self_closing;
            }
            2 if element.local_name() == "sheets" => {
                self.part_model.sheets_container = Some(Span {
                    start: element.start,
                    end: element.end,
                });
                self.part_model.sheets_container_self_closing = element.self_closing;
            }
            3 if element.local_name() == "sheet" => {
                if self.part_model.sheets.len() >= MAX_DECLARED_SHEETS {
                    return Err(invalid_package(
                        self.part,
                        format!("the workbook declares more than {MAX_DECLARED_SHEETS} sheets"),
                    ));
                }
                let raw = attributes(tag, self.part)?;
                let mut relationship_attribute = None;
                let mut relationship_id = None;
                for attribute in &raw {
                    if attribute.local_name() == "id" && attribute.name.contains(':') {
                        relationship_attribute = Some(attribute.name.to_owned());
                        relationship_id =
                            Some(crate::raw_xml::unescape(attribute.value.bytes(tag))?);
                    }
                }
                self.part_model.sheets.push(DeclaredSheet {
                    name: attribute(tag, "name")?.unwrap_or_default(),
                    relationship_attribute,
                    relationship_id,
                    prefix: element.prefix().to_owned(),
                    span: Span {
                        start: element.start,
                        end: element.end,
                    },
                    start_tag_end: element.start_tag_end,
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, element: &Element<'_>) -> Result<(), XlsxError> {
        if element.depth == 2 && element.local_name() == "sheets" {
            if let Some(span) = self.part_model.sheets_container.as_mut() {
                span.end = element.end;
            }
        }
        if element.depth == 3 && element.local_name() == "sheet" {
            if let Some(entry) = self
                .part_model
                .sheets
                .iter_mut()
                .rev()
                .find(|entry| entry.span.start == element.start)
            {
                entry.span.end = element.end;
            }
        }
        if element.depth == 1 {
            self.part_model.root_end_tag_start = self
                .xml
                .get(..element.end)
                .and_then(|prefix| prefix.iter().rposition(|byte| *byte == b'<'))
                .unwrap_or(element.end);
        }
        Ok(())
    }
}

/// Renders a `<sheet>` element for a new sheet.
pub(crate) fn render_sheet_element(
    prefix: &str,
    name: &str,
    sheet_id: u32,
    relationship_attribute: &str,
    relationship_id: &str,
) -> Vec<u8> {
    let mut element = Vec::new();
    element.extend_from_slice(b"<");
    element.extend_from_slice(prefix.as_bytes());
    element.extend_from_slice(b"sheet name=\"");
    escape_attribute_into(&mut element, name);
    element.extend_from_slice(
        format!("\" sheetId=\"{sheet_id}\" {relationship_attribute}=\"{relationship_id}\"/>")
            .as_bytes(),
    );
    element
}

/// Renders a `<Relationship>` element.
pub(crate) fn render_relationship(
    prefix: &str,
    id: &str,
    relationship_type: &str,
    target: &str,
) -> Vec<u8> {
    let mut element = Vec::new();
    element.extend_from_slice(b"<");
    element.extend_from_slice(prefix.as_bytes());
    element.extend_from_slice(b"Relationship Id=\"");
    escape_attribute_into(&mut element, id);
    element.extend_from_slice(b"\" Type=\"");
    escape_attribute_into(&mut element, relationship_type);
    element.extend_from_slice(b"\" Target=\"");
    escape_attribute_into(&mut element, target);
    element.extend_from_slice(b"\"/>");
    element
}

/// Renders an `<Override>` element.
pub(crate) fn render_override(prefix: &str, part_name: &str, content_type: &str) -> Vec<u8> {
    let mut element = Vec::new();
    element.extend_from_slice(b"<");
    element.extend_from_slice(prefix.as_bytes());
    element.extend_from_slice(b"Override PartName=\"/");
    escape_attribute_into(&mut element, part_name);
    element.extend_from_slice(b"\" ContentType=\"");
    escape_attribute_into(&mut element, content_type);
    element.extend_from_slice(b"\"/>");
    element
}

/// One element of a `.rels` or content-types part.
#[derive(Debug, Clone)]
pub(crate) struct FlatElement {
    /// Byte range of the element.
    pub(crate) span: Span,
    /// Decoded attributes this crate reads, keyed by local name.
    pub(crate) attributes: BTreeMap<String, String>,
}

/// A scanned `.rels` or content-types part.
#[derive(Debug)]
pub(crate) struct FlatPart {
    /// Namespace prefix of the root element.
    pub(crate) root_prefix: String,
    /// Offset where the root end tag begins.
    pub(crate) root_end_tag_start: usize,
    /// Whether the root element is written as `<Types/>` or `<Relationships/>`.
    pub(crate) root_self_closing: bool,
    /// The child elements in document order.
    pub(crate) children: Vec<FlatElement>,
}

/// Scans a flat OPC part and records the given child element names.
pub(crate) fn scan_flat_part(
    part: &str,
    xml: &[u8],
    wanted: &[&str],
    attribute_names: &[&str],
) -> Result<FlatPart, XlsxError> {
    let mut scanner = FlatScanner {
        part_model: FlatPart {
            root_prefix: String::new(),
            root_end_tag_start: xml.len(),
            root_self_closing: false,
            children: Vec::new(),
        },
        wanted: wanted.iter().map(|name| (*name).to_owned()).collect(),
        attribute_names: attribute_names
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
        root_seen: false,
        xml,
    };
    walk(xml, part, &mut scanner)?;
    if !scanner.root_seen {
        return Err(invalid_package(part, "the part has no root element"));
    }
    Ok(scanner.part_model)
}

struct FlatScanner<'a> {
    xml: &'a [u8],
    wanted: Vec<String>,
    attribute_names: Vec<String>,
    part_model: FlatPart,
    root_seen: bool,
}

impl Visitor for FlatScanner<'_> {
    fn start(&mut self, element: &Element<'_>, tag: &[u8]) -> Result<(), XlsxError> {
        if element.depth == 1 {
            self.root_seen = true;
            self.part_model.root_prefix = element.prefix().to_owned();
            self.part_model.root_self_closing = element.self_closing;
            return Ok(());
        }
        let local_name = element.local_name().to_owned();
        if element.depth != 2 || !self.wanted.contains(&local_name) {
            return Ok(());
        }
        let mut values = BTreeMap::new();
        for name in &self.attribute_names {
            if let Some(value) = attribute(tag, name)? {
                values.insert(name.clone(), value);
            }
        }
        self.part_model.children.push(FlatElement {
            span: Span {
                start: element.start,
                end: element.end,
            },
            attributes: values,
        });
        Ok(())
    }

    fn end(&mut self, element: &Element<'_>) -> Result<(), XlsxError> {
        if element.depth == 1 {
            self.part_model.root_end_tag_start = self
                .xml
                .get(..element.end)
                .and_then(|prefix| prefix.iter().rposition(|byte| *byte == b'<'))
                .unwrap_or(element.end);
        }
        if element.depth == 2 {
            if let Some(entry) = self
                .part_model
                .children
                .iter_mut()
                .rev()
                .find(|entry| entry.span.start == element.start)
            {
                entry.span.end = element.end;
            }
        }
        Ok(())
    }
}

/// Returns the worksheet content type this crate writes for a new sheet.
pub(crate) const NEW_WORKSHEET_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";

/// Renders a worksheet part that did not exist in the package, from the model.
pub(crate) fn render_generated_worksheet(
    part: &str,
    worksheet: &Worksheet,
) -> Result<Vec<u8>, XlsxError> {
    let dimension = worksheet_dimension(worksheet);
    let mut xml = Vec::new();
    xml.extend_from_slice(
        b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
    );
    xml.extend_from_slice(
        format!("<dimension ref=\"{}\"/><sheetData>", dimension.to_a1()).as_bytes(),
    );
    let mut current_row: Option<u32> = None;
    for cell in worksheet.cells() {
        let address = cell.address();
        if current_row != Some(address.row()) {
            if current_row.is_some() {
                xml.extend_from_slice(b"</row>");
            }
            xml.extend_from_slice(format!("<row r=\"{}\">", address.row() + 1).as_bytes());
            current_row = Some(address.row());
        }
        xml.extend_from_slice(&render_cell_element(part, "", address, cell, None)?);
    }
    if current_row.is_some() {
        xml.extend_from_slice(b"</row>");
    }
    xml.extend_from_slice(b"</sheetData>");
    if !worksheet.merged_regions().is_empty() {
        xml.extend_from_slice(
            format!(
                "<mergeCells count=\"{}\">",
                worksheet.merged_regions().len()
            )
            .as_bytes(),
        );
        for region in worksheet.merged_regions() {
            xml.extend_from_slice(format!("<mergeCell ref=\"{}\"/>", region.to_a1()).as_bytes());
        }
        xml.extend_from_slice(b"</mergeCells>");
    }
    xml.extend_from_slice(b"</worksheet>");
    if xml.is_empty() {
        return Err(invalid_xml(part, "the generated worksheet is empty"));
    }
    Ok(xml)
}
