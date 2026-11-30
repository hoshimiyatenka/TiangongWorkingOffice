// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A1 cell references and rectangular cell ranges.
//!
//! SpreadsheetML addresses are 1-based in file text (`A1` is row 1, column 1)
//! and 0-based in this crate's model ([`CellAddress::row`] is 0 for row 1).
//! Conversion happens only in the parsers and in [`CellAddress::to_a1`].

use std::fmt;
use std::str::FromStr;

use crate::error::XlsxError;

/// Highest 0-based row index an XLSX worksheet can address (row 1_048_576).
pub const MAX_ROW_INDEX: u32 = 1_048_575;
/// Highest 0-based column index an XLSX worksheet can address (`XFD`).
pub const MAX_COLUMN_INDEX: u32 = 16_383;

/// A 0-based cell position inside one worksheet.
///
/// The ordering is row-major (row first, then column), so a
/// `BTreeMap<CellAddress, _>` iterates the way a spreadsheet is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellAddress {
    // Field order defines `Ord`: row-major iteration.
    row: u32,
    column: u32,
}

impl CellAddress {
    /// Creates an address from 0-based indices.
    ///
    /// Returns `None` when the position is outside the XLSX grid
    /// (`row > 1_048_575` or `column > 16_383`).
    #[must_use]
    pub fn new(row: u32, column: u32) -> Option<Self> {
        if row > MAX_ROW_INDEX || column > MAX_COLUMN_INDEX {
            return None;
        }
        Some(Self { row, column })
    }

    /// Returns the 0-based row index.
    #[must_use]
    pub fn row(self) -> u32 {
        self.row
    }

    /// Returns the 0-based column index.
    #[must_use]
    pub fn column(self) -> u32 {
        self.column
    }

    /// Returns the `A1` address of the first cell of the grid.
    ///
    /// The value is always valid, so a writer that needs a placeholder
    /// `<dimension>` for an empty sheet can build one without an `unwrap`.
    #[must_use]
    pub(crate) const fn origin() -> Self {
        Self { row: 0, column: 0 }
    }

    /// Parses an A1 reference such as `B7`, `$B$7` or `xfd1048576`.
    ///
    /// Leading `$` markers are accepted. References with more than three
    /// column letters, a zero row number, a leading zero in the row number or
    /// a position outside the XLSX grid are rejected.
    pub fn parse(reference: &str) -> Result<Self, XlsxError> {
        let trimmed = reference.trim();
        let bytes = trimmed.as_bytes();
        let mut index = 0;
        if bytes.first() == Some(&b'$') {
            index += 1;
        }
        let column_start = index;
        while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
            index += 1;
        }
        let column_letters = &bytes[column_start..index];
        if column_letters.is_empty() {
            return Err(invalid_reference(
                reference,
                "the reference has no column letters",
            ));
        }
        if column_letters.len() > 3 {
            return Err(invalid_reference(
                reference,
                "the column has more than three letters",
            ));
        }
        let mut column: u32 = 0;
        for letter in column_letters {
            column = column * 26 + u32::from(letter.to_ascii_uppercase() - b'A') + 1;
        }
        if column == 0 || column > MAX_COLUMN_INDEX + 1 {
            return Err(invalid_reference(reference, "the column is outside A..XFD"));
        }
        if bytes.get(index) == Some(&b'$') {
            index += 1;
        }
        let row_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index != bytes.len() {
            return Err(invalid_reference(
                reference,
                "only an A1 cell reference is allowed",
            ));
        }
        if row_start == index {
            return Err(invalid_reference(
                reference,
                "the reference has no row number",
            ));
        }
        let digits = &trimmed[row_start..index];
        if digits.len() > 1 && digits.starts_with('0') {
            return Err(invalid_reference(
                reference,
                "the row number has a leading zero",
            ));
        }
        let row: u32 = digits
            .parse()
            .map_err(|_| invalid_reference(reference, "the row number is not an integer"))?;
        if row == 0 {
            return Err(invalid_reference(reference, "row numbers start at 1"));
        }
        if row > MAX_ROW_INDEX + 1 {
            return Err(invalid_reference(
                reference,
                "the row is outside 1..1_048_576",
            ));
        }
        Ok(Self {
            row: row - 1,
            column: column - 1,
        })
    }

    /// Formats the address as an A1 reference such as `B7`.
    #[must_use]
    pub fn to_a1(self) -> String {
        format!("{}{}", column_name(self.column), self.row + 1)
    }
}

impl fmt::Display for CellAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_a1())
    }
}

impl FromStr for CellAddress {
    type Err = XlsxError;

    fn from_str(reference: &str) -> Result<Self, Self::Err> {
        Self::parse(reference)
    }
}

/// A rectangular range of cells, inclusive on both ends.
///
/// A single-cell range has equal [`CellRange::start`] and [`CellRange::end`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    start: CellAddress,
    end: CellAddress,
}

impl CellRange {
    /// Creates a normalized range from two corners in any order.
    #[must_use]
    pub fn new(first: CellAddress, second: CellAddress) -> Self {
        let start = CellAddress {
            row: first.row.min(second.row),
            column: first.column.min(second.column),
        };
        let end = CellAddress {
            row: first.row.max(second.row),
            column: first.column.max(second.column),
        };
        Self { start, end }
    }

    /// Parses `A1` or `A1:B2` (leading `$` markers are accepted).
    pub fn parse(reference: &str) -> Result<Self, XlsxError> {
        match reference.trim().split_once(':') {
            Some((first, second)) => Ok(Self::new(
                CellAddress::parse(first)?,
                CellAddress::parse(second)?,
            )),
            None => {
                let address = CellAddress::parse(reference)?;
                Ok(Self::new(address, address))
            }
        }
    }

    /// Returns the top-left corner.
    #[must_use]
    pub fn start(self) -> CellAddress {
        self.start
    }

    /// Returns the bottom-right corner.
    #[must_use]
    pub fn end(self) -> CellAddress {
        self.end
    }

    /// Returns whether `address` lies inside the range.
    #[must_use]
    pub fn contains(self, address: CellAddress) -> bool {
        self.contains_indices(address.row, address.column)
    }

    /// Returns whether the 0-based position lies inside the range.
    #[must_use]
    pub fn contains_indices(self, row: u32, column: u32) -> bool {
        row >= self.start.row
            && row <= self.end.row
            && column >= self.start.column
            && column <= self.end.column
    }

    /// Returns whether the range addresses exactly one cell.
    #[must_use]
    pub fn is_single_cell(self) -> bool {
        self.start == self.end
    }

    /// Returns the number of rows the range spans.
    #[must_use]
    pub fn row_count(self) -> u32 {
        self.end.row - self.start.row + 1
    }

    /// Returns the number of columns the range spans.
    #[must_use]
    pub fn column_count(self) -> u32 {
        self.end.column - self.start.column + 1
    }

    /// Formats the range as `A1` or `A1:B2`.
    #[must_use]
    pub fn to_a1(self) -> String {
        if self.is_single_cell() {
            self.start.to_a1()
        } else {
            format!("{}:{}", self.start.to_a1(), self.end.to_a1())
        }
    }
}

impl fmt::Display for CellRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_a1())
    }
}

impl FromStr for CellRange {
    type Err = XlsxError;

    fn from_str(reference: &str) -> Result<Self, Self::Err> {
        Self::parse(reference)
    }
}

fn column_name(mut column: u32) -> String {
    let mut name = String::new();
    loop {
        let digit = (column % 26) as u8;
        name.insert(0, char::from(b'A' + digit));
        if column < 26 {
            break;
        }
        column = column / 26 - 1;
    }
    name
}

fn invalid_reference(reference: &str, reason: &str) -> XlsxError {
    XlsxError::InvalidCellReference {
        reference: reference.to_owned(),
        reason: reason.to_owned(),
    }
}
