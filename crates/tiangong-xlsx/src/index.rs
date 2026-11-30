// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A byte-span index of one worksheet part, built at save time.
//!
//! The index never decodes values: it records where each row, cell, merge and
//! column definition lives, so the writer can copy every untouched byte and
//! replace only the elements an edit touched. Building it costs one linear pass
//! over the part and it is dropped as soon as that part has been written, so
//! saving one sheet never holds the whole workbook in memory twice.

use crate::address::CellAddress;
use crate::address::CellRange;
use crate::error::XlsxError;
use crate::raw_xml::{Element, Span, Visitor, attribute, walk};
use crate::xml::invalid_package;

/// Maximum number of cells indexed in one part.
///
/// A 128 MiB worksheet part (the import cap) holds roughly five million minimal
/// cells. Indexing four million keeps the index below a few hundred megabytes in
/// the worst case while covering any sheet a spreadsheet application would let a
/// user edit cell by cell.
pub(crate) const MAX_INDEXED_CELLS: usize = 4_000_000;
/// Maximum number of row elements indexed in one part.
pub(crate) const MAX_INDEXED_ROWS: usize = 1_048_576;

/// One `<c>` element.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IndexedCell {
    /// Address from the `r` attribute, or inferred from the previous cell.
    ///
    /// `None` when the reference is missing and cannot be inferred, or does not
    /// parse; such a cell is copied verbatim and blocks structural shifts.
    pub(crate) address: Option<CellAddress>,
    /// Byte range of the whole element.
    pub(crate) span: Span,
    /// Offset one past the start tag.
    pub(crate) start_tag_end: usize,
}

/// One `<row>` element and its cells.
#[derive(Debug, Clone)]
pub(crate) struct IndexedRow {
    /// Row index from the `r` attribute (0-based), or inferred.
    ///
    /// `None` when the reference is missing and cannot be inferred or does not
    /// parse; such a row is copied verbatim and blocks structural shifts.
    pub(crate) index: Option<u32>,
    /// Byte range of the whole element.
    pub(crate) span: Span,
    /// Offset one past the start tag.
    pub(crate) start_tag_end: usize,
    /// Offset where the end tag begins.
    pub(crate) end_tag_start: usize,
    /// Whether the row is written as `<row .../>`.
    pub(crate) self_closing: bool,
    /// Cells in document order.
    pub(crate) cells: Vec<IndexedCell>,
}

/// One `<mergeCell>` element.
#[derive(Debug, Clone)]
pub(crate) struct IndexedMerge {
    /// The parsed `ref`, or `None` when it does not parse.
    pub(crate) range: Option<CellRange>,
}

/// The `<mergeCells>` container.
#[derive(Debug, Clone)]
pub(crate) struct MergeBlock {
    /// Byte range of the container element.
    pub(crate) span: Span,
    /// Namespace prefix of the container and its children.
    pub(crate) prefix: String,
    /// The entries in document order.
    pub(crate) entries: Vec<IndexedMerge>,
}

/// One `<col>` element.
#[derive(Debug, Clone)]
pub(crate) struct IndexedColumn {
    /// Byte range of the element.
    pub(crate) span: Span,
    /// The parsed `min` attribute (1-based), if any.
    pub(crate) minimum: Option<u32>,
    /// The parsed `max` attribute (1-based), if any.
    pub(crate) maximum: Option<u32>,
}

/// The byte-span index of one worksheet part.
#[derive(Debug)]
pub(crate) struct WorksheetIndex {
    /// Namespace prefix of the root element, including the colon.
    pub(crate) root_prefix: String,
    /// Offset one past the root start tag.
    pub(crate) root_start_tag_end: usize,
    /// Offset where the root end tag begins.
    pub(crate) root_end_tag_start: usize,
    /// Local names and spans of the root's direct children, in document order.
    pub(crate) children: Vec<(String, Span)>,
    /// Byte range of the `<dimension>` element, if present.
    pub(crate) dimension: Option<Span>,
    /// Byte range of the `<sheetData>` element, if present.
    pub(crate) sheet_data: Option<Span>,
    /// Offset one past the `<sheetData>` start tag.
    pub(crate) sheet_data_start_tag_end: usize,
    /// Offset where the `</sheetData>` end tag begins.
    pub(crate) sheet_data_end_tag_start: usize,
    /// Whether the part writes `<sheetData/>`.
    pub(crate) sheet_data_self_closing: bool,
    /// Namespace prefix used by `<sheetData>` and its children.
    pub(crate) sheet_data_prefix: String,
    /// Namespace prefix used by the first `<row>`, if any.
    pub(crate) row_prefix: String,
    /// Namespace prefix used by the first `<c>`, if any.
    pub(crate) cell_prefix: String,
    /// The rows in document order.
    pub(crate) rows: Vec<IndexedRow>,
    /// Whether row indices strictly increase in document order.
    pub(crate) rows_ascending: bool,
    /// The `<mergeCells>` block, if present.
    pub(crate) merge_block: Option<MergeBlock>,
    /// Byte range of the `<cols>` container, if present.
    pub(crate) cols_container: Option<Span>,
    /// The `<col>` definitions in document order.
    pub(crate) columns: Vec<IndexedColumn>,
}

impl WorksheetIndex {
    /// Returns the offset at which an element of this name must be inserted to
    /// keep the SpreadsheetML child order (`CT_Worksheet`).
    ///
    /// The order below is the sequence of `CT_Worksheet` children; an element is
    /// inserted before the first existing child that must follow it. When no
    /// child must follow, it is appended before the root end tag.
    pub(crate) fn child_insert_offset(&self, name: &str) -> usize {
        const ORDER: [&str; 38] = [
            "sheetPr",
            "dimension",
            "sheetViews",
            "sheetFormatPr",
            "cols",
            "sheetData",
            "sheetCalcPr",
            "sheetProtection",
            "protectedRanges",
            "scenarios",
            "autoFilter",
            "sortState",
            "dataConsolidate",
            "customSheetViews",
            "mergeCells",
            "phoneticPr",
            "conditionalFormatting",
            "dataValidations",
            "hyperlinks",
            "printOptions",
            "pageMargins",
            "pageSetup",
            "headerFooter",
            "rowBreaks",
            "colBreaks",
            "customProperties",
            "cellWatches",
            "ignoredErrors",
            "smartTags",
            "drawing",
            "legacyDrawing",
            "legacyDrawingHF",
            "picture",
            "oleObjects",
            "controls",
            "webPublishItems",
            "tableParts",
            "extLst",
        ];
        let position = ORDER.iter().position(|candidate| *candidate == name);
        let Some(position) = position else {
            return self.root_end_tag_start;
        };
        for (child_name, span) in &self.children {
            let Some(child_position) = ORDER.iter().position(|candidate| candidate == child_name)
            else {
                continue;
            };
            if child_position > position {
                return span.start;
            }
        }
        self.root_end_tag_start
    }

    /// Returns whether any row or cell carries an unusable reference.
    pub(crate) fn has_unaddressed_cells(&self) -> bool {
        self.rows
            .iter()
            .any(|row| row.index.is_none() || row.cells.iter().any(|cell| cell.address.is_none()))
    }
}

/// Returns the offset of the end tag that finishes the element ending at `end`.
fn end_tag_start(xml: &[u8], end: usize) -> usize {
    xml.get(..end)
        .and_then(|prefix| prefix.iter().rposition(|byte| *byte == b'<'))
        .unwrap_or(end)
}

/// Scans one worksheet part.
///
/// `part` is the package part name and is used for diagnostics only. The XML is
/// the decompressed part with any byte order mark already removed.
pub(crate) fn index_worksheet(part: &str, xml: &[u8]) -> Result<WorksheetIndex, XlsxError> {
    let mut visitor = IndexVisitor {
        xml,
        part,
        index: WorksheetIndex {
            root_prefix: String::new(),
            root_start_tag_end: 0,
            root_end_tag_start: xml.len(),
            children: Vec::new(),
            dimension: None,
            sheet_data: None,
            sheet_data_start_tag_end: 0,
            sheet_data_end_tag_start: 0,
            sheet_data_self_closing: false,
            sheet_data_prefix: String::new(),
            row_prefix: String::new(),
            cell_prefix: String::new(),
            rows: Vec::new(),
            rows_ascending: true,
            merge_block: None,
            cols_container: None,
            columns: Vec::new(),
        },
        root_seen: false,
        in_sheet_data: false,
        in_merge_cells: false,
        in_cols: false,
        current_row: None,
        indexed_cells: 0,
        previous_row: None,
    };
    walk(xml, part, &mut visitor)?;
    if !visitor.root_seen {
        return Err(invalid_package(
            part,
            "the worksheet part contains no root element",
        ));
    }
    visitor.finish()
}

struct IndexVisitor<'a> {
    xml: &'a [u8],
    part: &'a str,
    index: WorksheetIndex,
    root_seen: bool,
    in_sheet_data: bool,
    in_merge_cells: bool,
    in_cols: bool,
    current_row: Option<usize>,
    indexed_cells: usize,
    previous_row: Option<u32>,
}

impl IndexVisitor<'_> {
    fn finish(mut self) -> Result<WorksheetIndex, XlsxError> {
        let ascending =
            self.index
                .rows
                .windows(2)
                .all(|pair| match (pair[0].index, pair[1].index) {
                    (Some(first), Some(second)) => first < second,
                    _ => false,
                });
        self.index.rows_ascending = ascending;
        Ok(self.index)
    }

    fn start_row(&mut self, element: &Element<'_>, tag: &[u8]) -> Result<(), XlsxError> {
        if self.index.rows.len() >= MAX_INDEXED_ROWS {
            return Err(invalid_package(
                self.part,
                format!("the worksheet has more than {MAX_INDEXED_ROWS} row elements"),
            ));
        }
        let index = match attribute(tag, "r")? {
            Some(raw) => match raw.trim().parse::<u32>() {
                Ok(value) if value >= 1 => Some(value - 1),
                _ => None,
            },
            None => self.previous_row.and_then(|row| row.checked_add(1)),
        };
        if self.index.row_prefix.is_empty() {
            self.index.row_prefix = element.prefix().to_owned();
        }
        self.previous_row = index;
        self.index.rows.push(IndexedRow {
            index,
            span: Span {
                start: element.start,
                end: element.end,
            },
            start_tag_end: element.start_tag_end,
            end_tag_start: element.start_tag_end,
            self_closing: element.self_closing,
            cells: Vec::new(),
        });
        self.current_row = Some(self.index.rows.len() - 1);
        Ok(())
    }

    fn start_cell(&mut self, element: &Element<'_>, tag: &[u8]) -> Result<(), XlsxError> {
        self.indexed_cells += 1;
        if self.indexed_cells > MAX_INDEXED_CELLS {
            return Err(invalid_package(
                self.part,
                format!(
                    "the worksheet has more than {MAX_INDEXED_CELLS} cells; the editor refuses to index it"
                ),
            ));
        }
        if self.index.cell_prefix.is_empty() {
            self.index.cell_prefix = element.prefix().to_owned();
        }
        let Some(row_index) = self.current_row else {
            return Ok(());
        };
        let Some(row) = self.index.rows.get(row_index) else {
            return Ok(());
        };
        let previous_column = row
            .cells
            .last()
            .and_then(|cell| cell.address)
            .map(|address| address.column());
        let address = match attribute(tag, "r")? {
            Some(reference) => CellAddress::parse(&reference).ok(),
            None => match (row.index, previous_column) {
                (Some(row), Some(column)) => CellAddress::new(row, column.saturating_add(1)),
                _ => None,
            },
        };
        if let Some(row) = self.index.rows.get_mut(row_index) {
            row.cells.push(IndexedCell {
                address,
                span: Span {
                    start: element.start,
                    end: element.end,
                },
                start_tag_end: element.start_tag_end,
            });
        }
        Ok(())
    }
}

impl Visitor for IndexVisitor<'_> {
    fn start(&mut self, element: &Element<'_>, tag: &[u8]) -> Result<(), XlsxError> {
        match element.depth {
            1 => {
                if element.local_name() != "worksheet" {
                    return Err(invalid_package(
                        self.part,
                        "the root element must be worksheet",
                    ));
                }
                self.root_seen = true;
                self.index.root_prefix = element.prefix().to_owned();
                self.index.root_start_tag_end = element.start_tag_end;
            }
            2 => {
                self.index.children.push((
                    element.local_name().to_owned(),
                    Span {
                        start: element.start,
                        end: element.end,
                    },
                ));
                match element.local_name() {
                    "dimension" => {
                        self.index.dimension = Some(Span {
                            start: element.start,
                            end: element.end,
                        });
                    }
                    "sheetData" => {
                        self.in_sheet_data = true;
                        self.index.sheet_data = Some(Span {
                            start: element.start,
                            end: element.end,
                        });
                        self.index.sheet_data_start_tag_end = element.start_tag_end;
                        self.index.sheet_data_end_tag_start = element.start_tag_end;
                        self.index.sheet_data_self_closing = element.self_closing;
                        self.index.sheet_data_prefix = element.prefix().to_owned();
                    }
                    "mergeCells" => {
                        self.in_merge_cells = true;
                        self.index.merge_block = Some(MergeBlock {
                            span: Span {
                                start: element.start,
                                end: element.end,
                            },
                            prefix: element.prefix().to_owned(),
                            entries: Vec::new(),
                        });
                    }
                    "cols" => {
                        self.in_cols = true;
                        self.index.cols_container = Some(Span {
                            start: element.start,
                            end: element.end,
                        });
                    }
                    _ => {}
                }
            }
            3 if self.in_sheet_data && element.local_name() == "row" => {
                self.start_row(element, tag)?;
            }
            3 if self.in_merge_cells && element.local_name() == "mergeCell" => {
                let reference = attribute(tag, "ref")?.unwrap_or_default();
                if let Some(block) = self.index.merge_block.as_mut() {
                    block.entries.push(IndexedMerge {
                        range: CellRange::parse(&reference).ok(),
                    });
                }
            }
            3 if self.in_cols && element.local_name() == "col" => {
                let minimum = attribute(tag, "min")?.and_then(|raw| raw.trim().parse::<u32>().ok());
                let maximum = attribute(tag, "max")?.and_then(|raw| raw.trim().parse::<u32>().ok());
                self.index.columns.push(IndexedColumn {
                    span: Span {
                        start: element.start,
                        end: element.end,
                    },
                    minimum,
                    maximum,
                });
            }
            4 if self.current_row.is_some() && element.local_name() == "c" => {
                self.start_cell(element, tag)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, element: &Element<'_>) -> Result<(), XlsxError> {
        match element.depth {
            2 => {
                match element.local_name() {
                    "sheetData" => {
                        self.in_sheet_data = false;
                        if let Some(span) = self.index.sheet_data.as_mut() {
                            span.end = element.end;
                        }
                        if !element.self_closing {
                            self.index.sheet_data_end_tag_start =
                                end_tag_start(self.xml, element.end);
                        }
                    }
                    "mergeCells" => {
                        self.in_merge_cells = false;
                        if let Some(block) = self.index.merge_block.as_mut() {
                            block.span.end = element.end;
                        }
                    }
                    "cols" => {
                        self.in_cols = false;
                        if let Some(span) = self.index.cols_container.as_mut() {
                            span.end = element.end;
                        }
                    }
                    "dimension" => {
                        if let Some(span) = self.index.dimension.as_mut() {
                            span.end = element.end;
                        }
                    }
                    _ => {}
                }
                if let Some(entry) = self
                    .index
                    .children
                    .iter_mut()
                    .rev()
                    .find(|(_, span)| span.start == element.start)
                {
                    entry.1.end = element.end;
                }
            }
            1 => {
                self.index.root_end_tag_start = end_tag_start(self.xml, element.end);
            }
            3 if self.current_row.is_some() && element.local_name() == "row" => {
                if let Some(index) = self.current_row.take() {
                    if let Some(row) = self.index.rows.get_mut(index) {
                        row.span.end = element.end;
                        if !element.self_closing {
                            row.end_tag_start = end_tag_start(self.xml, element.end);
                        }
                    }
                }
            }
            4 => {
                if element.local_name() != "c" {
                    return Ok(());
                }
                let Some(index) = self.current_row else {
                    return Ok(());
                };
                if let Some(cell) = self
                    .index
                    .rows
                    .get_mut(index)
                    .and_then(|row| row.cells.last_mut())
                {
                    if cell.span.start == element.start {
                        cell.span.end = element.end;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
