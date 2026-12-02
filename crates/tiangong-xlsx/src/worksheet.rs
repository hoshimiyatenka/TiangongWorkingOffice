// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Worksheet part parsing: cells, merges, dimensions, panes and relationships.

use std::collections::BTreeMap;
use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::events::{BytesCData, BytesRef, BytesStart, BytesText, Event};

use crate::address::{CellAddress, CellRange, MAX_COLUMN_INDEX, MAX_ROW_INDEX};
use crate::error::{XlsxError, XlsxWarning};
use crate::model::{
    Cell, CellValue, ColumnInfo, Formula, FormulaKind, PaneState, RowInfo, SheetPane, Worksheet,
};
use crate::shared_strings::SharedStringTable;
use crate::xml::{
    check_depth, decode_cdata, decode_ref, decode_text, invalid_package, invalid_xml, local_name,
    optional_attribute, parse_boolean, xml_error,
};

/// What the current text events are collected into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Capture {
    None,
    Value,
    Formula,
    Inline,
}

/// A cell being assembled while its child elements stream past.
struct CellBuilder {
    address: CellAddress,
    style: Option<u32>,
    cell_type: Option<String>,
    value_text: Option<String>,
    inline_text: String,
    has_inline: bool,
    formula: Option<FormulaBuilder>,
}

/// A formula being assembled from an `<f>` element.
struct FormulaBuilder {
    kind: FormulaKind,
    shared_index: Option<u32>,
    source_range: Option<CellRange>,
    text: String,
}

/// Streaming parser state for one worksheet part.
struct Parser {
    worksheet: Worksheet,
    root_seen: bool,
    row_index: Option<u32>,
    previous_row: Option<u32>,
    row_info: Option<RowInfo>,
    row_style: Option<u32>,
    previous_column: Option<u32>,
    cell: Option<CellBuilder>,
    formula: Option<FormulaBuilder>,
    capture: Capture,
    text: String,
    in_inline_string: bool,
    in_phonetic: bool,
    missing_shared_strings: usize,
}

/// Parses one worksheet part.
///
/// `sheet_name` is used in warnings only; errors name the package part. The
/// parser accepts rows and cells in any order, infers a cell reference when
/// `r` is omitted, and turns malformed cell or merge references into warnings
/// instead of failing the import.
pub(crate) fn parse_worksheet(
    part: &str,
    sheet_name: &str,
    xml: &[u8],
    shared: &SharedStringTable,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Worksheet, XlsxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut depth = 0_usize;
    let mut parser = Parser {
        worksheet: Worksheet::new(part.to_owned()),
        root_seen: false,
        row_index: None,
        previous_row: None,
        row_info: None,
        row_style: None,
        previous_column: None,
        cell: None,
        formula: None,
        capture: Capture::None,
        text: String::new(),
        in_inline_string: false,
        in_phonetic: false,
        missing_shared_strings: 0,
    };

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(part, error))?
        {
            Event::Start(element) => {
                depth += 1;
                check_depth(part, depth)?;
                parser.start(&element, part, warnings)?;
            }
            Event::Empty(element) => parser.empty(&element, part, shared, warnings)?,
            Event::Text(text) => parser.handle_text(&text, part)?,
            Event::GeneralRef(reference) => parser.handle_ref(&reference, part)?,
            Event::CData(cdata) => parser.handle_cdata(&cdata, part)?,
            Event::End(element) => {
                depth = depth.saturating_sub(1);
                let qualified_name = element.name();
                let name = local_name(qualified_name.as_ref(), part)?;
                parser.end(name, part, shared, warnings)?;
            }
            Event::DocType(_) => {
                return Err(invalid_package(
                    part,
                    "DOCTYPE declarations are not allowed",
                ));
            }
            Event::PI(_) => {
                return Err(invalid_package(
                    part,
                    "processing instructions are not allowed",
                ));
            }
            Event::Eof => break,
            Event::Decl(_) | Event::Comment(_) => {}
        }
        buffer.clear();
    }

    if depth != 0 {
        return Err(invalid_xml(
            part,
            "the worksheet part ends before its root element closes",
        ));
    }
    parser.finish(part, sheet_name, warnings)
}

impl Parser {
    fn start(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        let qualified_name = element.name();
        let name = local_name(qualified_name.as_ref(), part)?;
        if !self.root_seen {
            if name != "worksheet" {
                return Err(invalid_package(part, "the root element must be worksheet"));
            }
            self.root_seen = true;
            return Ok(());
        }
        match name {
            "dimension" => self.dimension(element, part, warnings),
            "col" => self.column(element, part, warnings),
            "row" => self.start_row(element, part, warnings),
            "c" => self.start_cell(element, part, warnings),
            "v" => {
                if self.cell.is_some() {
                    self.capture = Capture::Value;
                    self.text.clear();
                }
                Ok(())
            }
            "f" => self.start_formula(element, part, warnings),
            "is" => {
                if let Some(cell) = self.cell.as_mut() {
                    cell.has_inline = true;
                    cell.inline_text.clear();
                }
                self.in_inline_string = true;
                Ok(())
            }
            "t" if self.in_inline_string => {
                if !self.in_phonetic {
                    self.capture = Capture::Inline;
                }
                Ok(())
            }
            "rPh" => {
                self.in_phonetic = true;
                Ok(())
            }
            "pane" => self.pane(element, part, warnings),
            _ => Ok(()),
        }
    }

    fn empty(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        shared: &SharedStringTable,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        let qualified_name = element.name();
        let name = local_name(qualified_name.as_ref(), part)?;
        if !self.root_seen {
            if name != "worksheet" {
                return Err(invalid_package(part, "the root element must be worksheet"));
            }
            self.root_seen = true;
            return Ok(());
        }
        match name {
            "dimension" => self.dimension(element, part, warnings),
            "col" => self.column(element, part, warnings),
            "row" => {
                self.start_row(element, part, warnings)?;
                self.finish_row(part)
            }
            "c" => {
                self.start_cell(element, part, warnings)?;
                self.finish_cell(part, shared, warnings)
            }
            "mergeCell" => self.merge(element, part, warnings),
            "pane" => self.pane(element, part, warnings),
            "f" => {
                self.start_formula(element, part, warnings)?;
                self.finish_formula();
                Ok(())
            }
            "is" => {
                if let Some(cell) = self.cell.as_mut() {
                    cell.has_inline = true;
                    cell.inline_text.clear();
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn end(
        &mut self,
        name: &str,
        part: &str,
        shared: &SharedStringTable,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        match name {
            "v" => {
                self.capture = Capture::None;
                if let Some(cell) = self.cell.as_mut() {
                    let text = std::mem::take(&mut self.text);
                    cell.value_text = Some(text);
                }
                Ok(())
            }
            "f" => {
                self.finish_formula();
                Ok(())
            }
            "t" => {
                if self.capture == Capture::Inline {
                    self.capture = Capture::None;
                }
                Ok(())
            }
            "is" => {
                self.in_inline_string = false;
                Ok(())
            }
            "rPh" => {
                self.in_phonetic = false;
                Ok(())
            }
            "c" => self.finish_cell(part, shared, warnings),
            "row" => self.finish_row(part),
            _ => Ok(()),
        }
    }

    fn handle_text(&mut self, text: &BytesText<'_>, part: &str) -> Result<(), XlsxError> {
        match self.capture {
            Capture::None => Ok(()),
            Capture::Value | Capture::Formula => {
                let decoded = decode_text(text, part)?;
                self.text.push_str(&decoded);
                Ok(())
            }
            Capture::Inline => {
                let decoded = decode_text(text, part)?;
                if let Some(cell) = self.cell.as_mut() {
                    cell.inline_text.push_str(&decoded);
                }
                Ok(())
            }
        }
    }

    fn handle_ref(&mut self, reference: &BytesRef<'_>, part: &str) -> Result<(), XlsxError> {
        match self.capture {
            Capture::None => Ok(()),
            Capture::Value | Capture::Formula => {
                let decoded = decode_ref(reference, part)?;
                self.text.push_str(&decoded);
                Ok(())
            }
            Capture::Inline => {
                let decoded = decode_ref(reference, part)?;
                if let Some(cell) = self.cell.as_mut() {
                    cell.inline_text.push_str(&decoded);
                }
                Ok(())
            }
        }
    }

    fn handle_cdata(&mut self, cdata: &BytesCData<'_>, part: &str) -> Result<(), XlsxError> {
        match self.capture {
            Capture::None => Ok(()),
            Capture::Value | Capture::Formula => {
                let decoded = decode_cdata(cdata, part)?;
                self.text.push_str(&decoded);
                Ok(())
            }
            Capture::Inline => {
                let decoded = decode_cdata(cdata, part)?;
                if let Some(cell) = self.cell.as_mut() {
                    cell.inline_text.push_str(&decoded);
                }
                Ok(())
            }
        }
    }

    fn dimension(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        let Some(reference) = optional_attribute(element, b"ref", part)? else {
            return Ok(());
        };
        match CellRange::parse(&reference) {
            Ok(range) => self.worksheet.set_dimension(range),
            Err(error) => warnings.push(XlsxWarning::new(format!(
                "{part}: the dimension reference {reference:?} was ignored: {error}"
            ))),
        }
        Ok(())
    }

    fn column(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        let Some(minimum) = optional_attribute(element, b"min", part)? else {
            warnings.push(XlsxWarning::new(format!(
                "{part}: a column definition without min was ignored"
            )));
            return Ok(());
        };
        let Some(maximum) = optional_attribute(element, b"max", part)? else {
            warnings.push(XlsxWarning::new(format!(
                "{part}: a column definition without max was ignored"
            )));
            return Ok(());
        };
        let (Ok(minimum), Ok(maximum)) =
            (minimum.trim().parse::<u32>(), maximum.trim().parse::<u32>())
        else {
            warnings.push(XlsxWarning::new(format!(
                "{part}: column range {minimum:?}..{maximum:?} is not numeric and was ignored"
            )));
            return Ok(());
        };
        if minimum == 0 || maximum < minimum || maximum > MAX_COLUMN_INDEX + 1 {
            warnings.push(XlsxWarning::new(format!(
                "{part}: column range {minimum}..{maximum} is outside the worksheet grid and was ignored"
            )));
            return Ok(());
        }
        let info = ColumnInfo::new(
            number_attribute(element, b"width", part, "column width", warnings)?,
            optional_flag(element, b"customWidth", part, warnings)?.unwrap_or(false),
            optional_flag(element, b"hidden", part, warnings)?.unwrap_or(false),
            optional_byte_attribute(element, b"outlineLevel", part, warnings)?.unwrap_or(0),
            optional_u32_attribute(element, b"style", part, "column style", warnings)?,
        );
        for column in (minimum - 1)..=(maximum - 1) {
            self.worksheet.insert_column(column, info.clone());
        }
        Ok(())
    }

    fn start_row(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        if self.cell.is_some() {
            return Err(invalid_package(part, "a row started inside a cell"));
        }
        if self.row_index.is_some() {
            return Err(invalid_package(part, "a row started inside another row"));
        }
        let row = match optional_attribute(element, b"r", part)? {
            Some(raw) => {
                let value: u32 = raw
                    .trim()
                    .parse()
                    .map_err(|_| invalid_package(part, format!("row r={raw:?} is not a number")))?;
                if value == 0 || value > MAX_ROW_INDEX + 1 {
                    return Err(invalid_package(
                        part,
                        format!("row r={value} is outside 1..=1_048_576"),
                    ));
                }
                value - 1
            }
            None => match self.previous_row {
                Some(previous) => previous.checked_add(1).ok_or_else(|| {
                    invalid_package(part, "a row without r would exceed the worksheet grid")
                })?,
                None => 0,
            },
        };
        if row > MAX_ROW_INDEX {
            return Err(invalid_package(
                part,
                format!("row {} is outside the worksheet grid", row + 1),
            ));
        }
        let height = number_attribute(element, b"ht", part, "row height", warnings)?;
        let custom_height =
            optional_flag(element, b"customHeight", part, warnings)?.unwrap_or(false);
        let hidden = optional_flag(element, b"hidden", part, warnings)?.unwrap_or(false);
        let outline_level =
            optional_byte_attribute(element, b"outlineLevel", part, warnings)?.unwrap_or(0);
        let style = optional_u32_attribute(element, b"s", part, "row style", warnings)?;
        self.row_index = Some(row);
        self.row_style = style;
        self.previous_column = None;
        self.row_info = Some(RowInfo::new(
            height,
            custom_height,
            hidden,
            outline_level,
            style,
        ));
        Ok(())
    }

    fn finish_row(&mut self, part: &str) -> Result<(), XlsxError> {
        let Some(row) = self.row_index.take() else {
            return Err(invalid_package(part, "a row ended without starting"));
        };
        if let Some(info) = self.row_info.take().filter(RowInfo::is_meaningful) {
            self.worksheet.insert_row(row, info);
        }
        self.previous_row = Some(row);
        self.row_style = None;
        self.previous_column = None;
        Ok(())
    }

    fn start_cell(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        if self.cell.is_some() {
            return Err(invalid_package(part, "a cell started inside another cell"));
        }
        let Some(row) = self.row_index else {
            return Err(invalid_package(part, "a cell appears outside a row"));
        };
        let reference = optional_attribute(element, b"r", part)?;
        let column = match reference {
            Some(reference) => match CellAddress::parse(&reference) {
                Ok(address) => {
                    if address.row() != row {
                        warnings.push(XlsxWarning::new(format!(
                            "{part}: cell {reference} is stored in row {} but the enclosing row is {}; the enclosing row was used",
                            address.row() + 1,
                            row + 1
                        )));
                    }
                    address.column()
                }
                Err(error) => {
                    warnings.push(XlsxWarning::new(format!(
                        "{part}: a cell with an unusable reference {reference:?} was skipped: {error}"
                    )));
                    self.worksheet.mark_unreadable_reference();
                    return Ok(());
                }
            },
            None => match self.previous_column {
                Some(previous) => previous.saturating_add(1),
                None => 0,
            },
        };
        if column > MAX_COLUMN_INDEX {
            warnings.push(XlsxWarning::new(format!(
                "{part}: a cell in row {} was skipped because the inferred column is outside the worksheet grid",
                row + 1
            )));
            self.worksheet.mark_unreadable_reference();
            return Ok(());
        }
        let Some(address) = CellAddress::new(row, column) else {
            warnings.push(XlsxWarning::new(format!(
                "{part}: a cell position in row {} is outside the worksheet grid and was skipped",
                row + 1
            )));
            return Ok(());
        };
        let style = optional_u32_attribute(element, b"s", part, "cell style", warnings)?;
        let cell_type = optional_attribute(element, b"t", part)?;
        self.cell = Some(CellBuilder {
            address,
            style,
            cell_type,
            value_text: None,
            inline_text: String::new(),
            has_inline: false,
            formula: None,
        });
        Ok(())
    }

    fn start_formula(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        if self.cell.is_none() {
            warnings.push(XlsxWarning::new(format!(
                "{part}: a formula outside a cell was ignored"
            )));
            return Ok(());
        }
        let kind = match optional_attribute(element, b"t", part)?.as_deref() {
            None | Some("normal") => FormulaKind::Normal,
            Some("shared") => FormulaKind::Shared,
            Some("array") => FormulaKind::Array,
            Some("dataTable") => FormulaKind::DataTable,
            Some(other) => {
                warnings.push(XlsxWarning::new(format!(
                    "{part}: unknown formula type {other:?} was treated as a normal formula"
                )));
                FormulaKind::Normal
            }
        };
        let source_range = match optional_attribute(element, b"ref", part)? {
            Some(reference) => match CellRange::parse(&reference) {
                Ok(range) => Some(range),
                Err(error) => {
                    warnings.push(XlsxWarning::new(format!(
                        "{part}: the formula reference {reference:?} was ignored: {error}"
                    )));
                    None
                }
            },
            None => None,
        };
        let shared_index = match optional_attribute(element, b"si", part)? {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(index) => Some(index),
                Err(_) => {
                    warnings.push(XlsxWarning::new(format!(
                        "{part}: the shared-formula index {raw:?} is not a number and was ignored"
                    )));
                    None
                }
            },
            None => None,
        };
        self.formula = Some(FormulaBuilder {
            kind,
            shared_index,
            source_range,
            text: String::new(),
        });
        self.capture = Capture::Formula;
        self.text.clear();
        Ok(())
    }

    fn finish_formula(&mut self) {
        self.capture = Capture::None;
        let Some(mut builder) = self.formula.take() else {
            return;
        };
        builder.text = std::mem::take(&mut self.text);
        if let Some(cell) = self.cell.as_mut() {
            cell.formula = Some(builder);
        }
    }

    fn finish_cell(
        &mut self,
        part: &str,
        shared: &SharedStringTable,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        let Some(builder) = self.cell.take() else {
            return Ok(());
        };
        let CellBuilder {
            address,
            style,
            cell_type,
            value_text,
            inline_text,
            has_inline,
            formula,
        } = builder;
        let style = style
            .or(self.row_style)
            .or_else(|| self.worksheet.column_style(address.column()));
        let value = decode_value(
            address,
            cell_type.as_deref(),
            value_text.as_deref(),
            &inline_text,
            has_inline,
            shared,
            part,
            warnings,
            &mut self.missing_shared_strings,
        );
        let formula = formula.map(|formula| {
            Formula::new(
                formula.text,
                formula.kind,
                formula.shared_index,
                formula.source_range,
            )
        });
        self.worksheet
            .insert_cell(Cell::new(address, value, formula, style));
        self.previous_column = Some(address.column());
        Ok(())
    }

    fn merge(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        let Some(reference) = optional_attribute(element, b"ref", part)? else {
            warnings.push(XlsxWarning::new(format!(
                "{part}: a mergeCell without ref was ignored"
            )));
            return Ok(());
        };
        match CellRange::parse(&reference) {
            Ok(range) => self.worksheet.insert_merge(range),
            Err(error) => warnings.push(XlsxWarning::new(format!(
                "{part}: the merged range {reference:?} was ignored: {error}"
            ))),
        }
        Ok(())
    }

    fn pane(
        &mut self,
        element: &BytesStart<'_>,
        part: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<(), XlsxError> {
        let x_split = split_value(element, b"xSplit", part, warnings)?;
        let y_split = split_value(element, b"ySplit", part, warnings)?;
        let top_left_cell = match optional_attribute(element, b"topLeftCell", part)? {
            Some(reference) => match CellAddress::parse(&reference) {
                Ok(address) => Some(address),
                Err(error) => {
                    warnings.push(XlsxWarning::new(format!(
                        "{part}: the pane top-left cell {reference:?} was ignored: {error}"
                    )));
                    None
                }
            },
            None => None,
        };
        let state = match optional_attribute(element, b"state", part)?.as_deref() {
            None | Some("split") => PaneState::Split,
            Some("frozen") => PaneState::Frozen,
            Some("frozenSplit") => PaneState::FrozenSplit,
            Some(other) => {
                warnings.push(XlsxWarning::new(format!(
                    "{part}: unknown pane state {other:?} was treated as a split pane"
                )));
                PaneState::Split
            }
        };
        self.worksheet
            .set_pane(SheetPane::new(x_split, y_split, top_left_cell, state));
        Ok(())
    }

    fn finish(
        self,
        part: &str,
        sheet_name: &str,
        warnings: &mut Vec<XlsxWarning>,
    ) -> Result<Worksheet, XlsxError> {
        if !self.root_seen {
            return Err(invalid_xml(
                part,
                "the worksheet part contains no root element",
            ));
        }
        let Parser {
            mut worksheet,
            missing_shared_strings,
            ..
        } = self;

        // Shared-formula masters are resolved after the whole part has been
        // read, because a master cell may appear after one of its children.
        let mut masters: BTreeMap<u32, CellAddress> = BTreeMap::new();
        for (address, cell) in worksheet.cell_map() {
            let Some(formula) = cell.formula() else {
                continue;
            };
            if formula.kind() != FormulaKind::Shared || formula.text().is_empty() {
                continue;
            }
            if let Some(index) = formula.shared_index() {
                masters.entry(index).or_insert(*address);
            }
        }
        let mut children = 0_usize;
        let mut unresolved = 0_usize;
        for cell in worksheet.cells_mut() {
            let Some(formula) = cell.formula_mut() else {
                continue;
            };
            if formula.kind() != FormulaKind::Shared || !formula.text().is_empty() {
                continue;
            }
            children += 1;
            match formula
                .shared_index()
                .and_then(|index| masters.get(&index).copied())
            {
                Some(master) => formula.set_master(master),
                None => unresolved += 1,
            }
        }
        if children > 0 {
            let suffix = if unresolved > 0 {
                format!("; {unresolved} master formula(s) could not be located")
            } else {
                String::new()
            };
            warnings.push(XlsxWarning::new(format!(
                "{sheet_name}: {children} shared-formula cell(s) do not repeat their master formula text; formula expansion is not implemented, so the master cell is recorded instead{suffix}"
            )));
        }
        if missing_shared_strings > 0 {
            warnings.push(XlsxWarning::new(format!(
                "{sheet_name}: {missing_shared_strings} cell(s) reference a shared string that is not in the shared-string table; the raw index was kept as an unknown value"
            )));
        }
        Ok(worksheet)
    }
}

/// Decodes one cell value from its type and collected text.
#[allow(clippy::too_many_arguments)]
fn decode_value(
    address: CellAddress,
    cell_type: Option<&str>,
    value_text: Option<&str>,
    inline_text: &str,
    has_inline: bool,
    shared: &SharedStringTable,
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
    missing_shared_strings: &mut usize,
) -> CellValue {
    let cell_type = cell_type.map(str::to_ascii_lowercase);
    match cell_type.as_deref() {
        Some("s") => match value_text {
            None => CellValue::Empty,
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(index) => match shared.get(index) {
                    Some(text) => CellValue::SharedString {
                        index,
                        text: text.to_owned(),
                    },
                    None => {
                        *missing_shared_strings += 1;
                        CellValue::Unknown {
                            raw: raw.to_owned(),
                        }
                    }
                },
                Err(_) => {
                    *missing_shared_strings += 1;
                    CellValue::Unknown {
                        raw: raw.to_owned(),
                    }
                }
            },
        },
        Some("inlinestr") => {
            if has_inline {
                CellValue::InlineString(inline_text.to_owned())
            } else if let Some(raw) = value_text {
                CellValue::InlineString(raw.to_owned())
            } else {
                CellValue::Empty
            }
        }
        Some("str") => value_text
            .map(|text| CellValue::FormulaString(text.to_owned()))
            .unwrap_or(CellValue::Empty),
        Some("b") => match value_text {
            None => CellValue::Empty,
            Some(raw) => match parse_boolean(raw) {
                Some(value) => CellValue::Boolean(value),
                None => {
                    warnings.push(XlsxWarning::new(format!(
                        "{part}: cell {address} has a boolean value {raw:?} that is not 0/1/true/false; it was kept as an unknown value"
                    )));
                    CellValue::Unknown {
                        raw: raw.to_owned(),
                    }
                }
            },
        },
        Some("e") => value_text
            .map(|text| CellValue::Error(text.to_owned()))
            .unwrap_or(CellValue::Empty),
        Some("d") => match value_text {
            None | Some("") => CellValue::Empty,
            Some(raw) => {
                warnings.push(XlsxWarning::new(format!(
                    "{part}: cell {address} uses the ISO 8601 date type, which is not decoded; the text was kept verbatim"
                )));
                CellValue::Unknown {
                    raw: raw.to_owned(),
                }
            }
        },
        Some("n") | None => number_value(address, value_text, part, warnings),
        Some(other) => match value_text {
            None => CellValue::Empty,
            Some(raw) => {
                warnings.push(XlsxWarning::new(format!(
                    "{part}: cell {address} has an unknown cell type {other:?}; the raw value was kept"
                )));
                CellValue::Unknown {
                    raw: raw.to_owned(),
                }
            }
        },
    }
}

/// Decodes a numeric value, preserving the lexical text.
fn number_value(
    address: CellAddress,
    value_text: Option<&str>,
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> CellValue {
    let Some(raw) = value_text else {
        return CellValue::Empty;
    };
    if raw.is_empty() {
        return CellValue::Empty;
    }
    match raw.trim().parse::<f64>() {
        Ok(value) if value.is_finite() => CellValue::Number {
            value,
            raw: raw.to_owned(),
        },
        _ => {
            warnings.push(XlsxWarning::new(format!(
                "{part}: cell {address} has a value {raw:?} that is not a finite number; it was kept as an unknown value"
            )));
            CellValue::Unknown {
                raw: raw.to_owned(),
            }
        }
    }
}

/// Reads an optional non-negative number attribute.
fn number_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
    label: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Option<f64>, XlsxError> {
    let Some(raw) = optional_attribute(element, name, part)? else {
        return Ok(None);
    };
    match raw.trim().parse::<f64>() {
        Ok(value) if value.is_finite() && value >= 0.0 => Ok(Some(value)),
        _ => {
            warnings.push(XlsxWarning::new(format!(
                "{part}: {label} {raw:?} is not a non-negative number; it was ignored"
            )));
            Ok(None)
        }
    }
}

/// Reads an optional `u32` attribute.
fn optional_u32_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
    label: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Option<u32>, XlsxError> {
    let Some(raw) = optional_attribute(element, name, part)? else {
        return Ok(None);
    };
    match raw.trim().parse::<u32>() {
        Ok(value) => Ok(Some(value)),
        Err(_) => {
            warnings.push(XlsxWarning::new(format!(
                "{part}: {label} {raw:?} is not a number; it was ignored"
            )));
            Ok(None)
        }
    }
}

/// Reads an optional `u8` attribute.
fn optional_byte_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Option<u8>, XlsxError> {
    let Some(raw) = optional_attribute(element, name, part)? else {
        return Ok(None);
    };
    match raw.trim().parse::<u8>() {
        Ok(value) => Ok(Some(value)),
        Err(_) => {
            warnings.push(XlsxWarning::new(format!(
                "{part}: attribute {}={raw:?} is not a byte; it was ignored",
                String::from_utf8_lossy(name)
            )));
            Ok(None)
        }
    }
}

/// Reads an optional SpreadsheetML boolean attribute.
fn optional_flag(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Option<bool>, XlsxError> {
    let Some(raw) = optional_attribute(element, name, part)? else {
        return Ok(None);
    };
    match parse_boolean(&raw) {
        Some(value) => Ok(Some(value)),
        None => {
            warnings.push(XlsxWarning::new(format!(
                "{part}: attribute {}={raw:?} is not a boolean; it was ignored",
                String::from_utf8_lossy(name)
            )));
            Ok(None)
        }
    }
}

/// Reads a pane split count, truncating a fractional split to whole cells.
fn split_value(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<u32, XlsxError> {
    let Some(raw) = optional_attribute(element, name, part)? else {
        return Ok(0);
    };
    match raw.trim().parse::<f64>() {
        Ok(value) if value.is_finite() && value >= 0.0 && value <= f64::from(u32::MAX) => {
            let truncated = value.trunc();
            if truncated != value {
                warnings.push(XlsxWarning::new(format!(
                    "{part}: pane split {raw:?} is fractional and was truncated to {truncated}"
                )));
            }
            Ok(truncated as u32)
        }
        _ => {
            warnings.push(XlsxWarning::new(format!(
                "{part}: pane split {raw:?} is not a non-negative number; 0 was used"
            )));
            Ok(0)
        }
    }
}
