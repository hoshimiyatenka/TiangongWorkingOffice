//! Offline XLSX formula recalculation for Tiangong Office.
//!
//! The crate answers one question for a workbook the editor just changed:
//! which formula cells can be recalculated on this machine, and what value
//! should be cached next to the formula text?
//!
//! # Three states, never two
//!
//! A formula cell in a saved workbook is in one of three states, and the
//! difference between the last two is a correctness requirement rather than a
//! presentation detail:
//!
//! - **Calculated** 閳?the formula uses only calls from
//!   [`SUPPORTED_FUNCTIONS`], the engine produced a value, and that value is
//!   written as the cached `<v>`.
//! - **Error** 閳?the formula is supported and the engine returned an error
//!   such as `#DIV/0!`. The error is cached, so the workbook shows it without
//!   the reader having to recalculate first.
//! - **Unsupported** 閳?the formula calls something outside the frozen list.
//!   No value is written at all, so a reader recalculates it.
//!
//! The third state cannot be inferred from the engine: an unknown function
//! comes back as `#NAME?`, which is exactly what a genuine name error returns.
//! It is therefore decided here, from the formula text, before evaluation.
//!
//! # The engine's formula text is never written back
//!
//! IronCalc rewrites formula text while parsing it: `=FOOBAR(1)` comes back as
//! `=foobar(1)` and `=INDIRECT("A1")` as `=@INDIRECT("A1")`. The engine is a
//! calculator here, not a normalizer, so this crate reads only its values and
//! writes back the formula text the workbook already stored.

use std::io::Cursor;

use ironcalc::base::Model;
use ironcalc::base::cell::CellValue as EngineValue;
use ironcalc::base::types::CellType;
use tiangong_xlsx::{CellAddress, EditableWorkbook, FormulaCache};

/// The functions a `0.1.0-alpha` workbook may recalculate.
///
/// This is a frozen subset of the functions the A3 spike verified and
/// spot-checked; see `docs/workflows/phase1-p0-spikes.md`. Anything absent from
/// this list is reported as unsupported, never as an error, and the list only
/// changes with a release that re-runs the contract tests.
pub const SUPPORTED_FUNCTIONS: &[&str] = &[
    "ABS", "AND", "AVERAGE", "CONCAT", "COUNT", "COUNTA", "COUNTIF", "IF", "IFERROR", "INT",
    "LEFT", "LEN", "LOWER", "MAX", "MID", "MIN", "MOD", "NOT", "OR", "POWER", "PRODUCT", "RIGHT",
    "ROUND", "SQRT", "SUM", "SUMIF", "TRIM", "UPPER",
];

/// What happened to one formula cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormulaStatus {
    /// The engine produced a value, which was cached.
    Calculated,
    /// The engine produced an error value, which was cached.
    Error,
    /// The formula produced a circular reference.
    ///
    /// IronCalc answers with `#CIRC!`, but Excel shows 0 and raises a warning
    /// dialog instead of storing an error. Writing `#CIRC!` would therefore
    /// invent a value no spreadsheet would ever contain, so the cell is left
    /// uncached and a reader recalculates it.
    Circular,
    /// The formula calls something outside [`SUPPORTED_FUNCTIONS`], so its
    /// cached value was dropped and a reader will recalculate it.
    Unsupported {
        /// The first unsupported function name, uppercased.
        function: String,
    },
    /// The formula could not be scanned or evaluated, so no value was cached.
    Unreadable {
        /// Why the cell was skipped.
        reason: String,
    },
}

/// One formula cell and its outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct CellOutcome {
    /// The sheet the cell belongs to.
    pub sheet: String,
    /// The cell in A1 form.
    pub reference: String,
    /// The formula text as the workbook stores it, without a leading `=`.
    pub formula: String,
    /// What was written back.
    pub status: FormulaStatus,
}

/// Everything one recalculation pass did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recalculation {
    outcomes: Vec<CellOutcome>,
}

impl Recalculation {
    /// Returns one entry per formula cell the pass visited.
    #[must_use]
    pub fn outcomes(&self) -> &[CellOutcome] {
        &self.outcomes
    }

    /// Returns the number of cells that received a cached value.
    #[must_use]
    pub fn calculated(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|outcome| {
                matches!(
                    outcome.status,
                    FormulaStatus::Calculated | FormulaStatus::Error
                )
            })
            .count()
    }

    /// Returns the number of cells left visibly uncalculated.
    #[must_use]
    pub fn uncalculated(&self) -> usize {
        self.outcomes.len() - self.calculated()
    }

    /// Returns true when every visited formula cell received a cached value.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.uncalculated() == 0
    }
}

/// What stopped a recalculation pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormulaError {
    /// The workbook could not be serialized for the engine.
    Serialize {
        /// The editor's description of the failure.
        reason: String,
    },
    /// The engine rejected the workbook, so nothing was evaluated.
    Load {
        /// The engine's description of the failure.
        reason: String,
    },
    /// A computed value could not be written back.
    Write {
        /// The cell that rejected the write.
        reference: String,
        /// The editor's description of the failure.
        reason: String,
    },
}

impl std::fmt::Display for FormulaError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Serialize { reason } => {
                write!(formatter, "the workbook could not be serialized: {reason}")
            }
            Self::Load { reason } => {
                write!(formatter, "the engine rejected the workbook: {reason}")
            }
            Self::Write { reference, reason } => {
                write!(
                    formatter,
                    "the value of {reference} could not be written: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for FormulaError {}

/// Recalculates the workbook's formulas and caches what the engine proved.
///
/// Formula text is taken from the workbook and written back unchanged; only
/// the cached values come from the engine. Cells outside
/// [`SUPPORTED_FUNCTIONS`] lose their cache so a reader recalculates them.
///
/// # Errors
///
/// Returns [`FormulaError::Serialize`] or [`FormulaError::Load`] when the
/// workbook cannot be handed to the engine, and [`FormulaError::Write`] when a
/// computed value cannot be stored.
pub fn recalculate(book: &mut EditableWorkbook) -> Result<Recalculation, FormulaError> {
    let mut buffer = Cursor::new(Vec::new());
    book.write_fidelity_copy(&mut buffer)
        .map_err(|error| FormulaError::Serialize {
            reason: format!("{error}"),
        })?;
    let bytes = buffer.into_inner();
    let engine = load_engine(&bytes)?;

    // Collect the work first: reading the workbook and writing to it cannot
    // borrow the same workbook at once.
    let mut work = Vec::new();
    for (index, sheet) in book.sheets().iter().enumerate() {
        let Some(worksheet) = sheet.worksheet() else {
            continue;
        };
        for cell in worksheet.cells() {
            let Some(formula) = cell.formula() else {
                continue;
            };
            let address = cell.address();
            let text = formula.text().to_owned();
            let mut status = decide(&text);
            let cache = match &status {
                FormulaStatus::Calculated => match engine_cache(&engine, index as u32, address) {
                    Ok(EngineResult::Value(cache)) => {
                        // The text said "supported"; the engine then decides
                        // whether the result is a value or an error.
                        if matches!(cache, FormulaCache::Error(_)) {
                            status = FormulaStatus::Error;
                        }
                        Some(cache)
                    }
                    Ok(EngineResult::Circular) => {
                        status = FormulaStatus::Circular;
                        None
                    }
                    Ok(EngineResult::NoValue) => {
                        status = FormulaStatus::Unreadable {
                            reason: "the engine produced no value for the cell".to_owned(),
                        };
                        None
                    }
                    Err(reason) => {
                        work.push(Work {
                            sheet: sheet.name().to_owned(),
                            address,
                            formula: text,
                            status: FormulaStatus::Unreadable { reason },
                            cache: None,
                        });
                        continue;
                    }
                },
                FormulaStatus::Error => {
                    unreachable!("decide never returns Error; the engine does")
                }
                FormulaStatus::Circular
                | FormulaStatus::Unsupported { .. }
                | FormulaStatus::Unreadable { .. } => None,
            };
            work.push(Work {
                sheet: sheet.name().to_owned(),
                address,
                formula: text,
                status,
                cache,
            });
        }
    }

    let mut outcomes = Vec::with_capacity(work.len());
    for item in work {
        {
            let mut worksheet =
                book.sheet_mut(&item.sheet)
                    .map_err(|error| FormulaError::Write {
                        reference: item.address.to_string(),
                        reason: format!("{error}"),
                    })?;
            worksheet
                .set_formula_with_cache(item.address, &item.formula, item.cache)
                .map_err(|error| FormulaError::Write {
                    reference: item.address.to_string(),
                    reason: format!("{error}"),
                })?;
        }
        outcomes.push(CellOutcome {
            sheet: item.sheet,
            reference: item.address.to_string(),
            formula: item.formula,
            status: item.status,
        });
    }
    Ok(Recalculation { outcomes })
}

/// One planned write.
struct Work {
    sheet: String,
    address: CellAddress,
    formula: String,
    status: FormulaStatus,
    cache: Option<FormulaCache>,
}

/// Decides a formula's state from its text alone.
fn decide(formula: &str) -> FormulaStatus {
    let trimmed = formula.trim();
    if trimmed.is_empty() {
        return FormulaStatus::Unreadable {
            reason: "a shared-formula child has no text of its own".to_owned(),
        };
    }
    match first_unsupported_function(trimmed) {
        Some(function) => FormulaStatus::Unsupported { function },
        None => FormulaStatus::Calculated,
    }
}

/// Returns the first function name in `formula` outside the frozen list.
fn first_unsupported_function(formula: &str) -> Option<String> {
    function_names(formula).into_iter().find(|name| {
        !SUPPORTED_FUNCTIONS
            .iter()
            .any(|supported| supported.eq_ignore_ascii_case(name))
    })
}

/// Returns every identifier in `formula` that is called as a function.
///
/// A name is a call when it is followed by `(`, ignoring a `_xlfn.` prefix an
/// OOXML writer may put in front of a newer function. Text inside double quotes
/// is skipped, so `="SUM("` is not read as a call, and a quoted string with a
/// doubled quote (`"a""b"`) stays quoted.
fn function_names(formula: &str) -> Vec<String> {
    let mut names = Vec::new();
    let bytes = formula.as_bytes();
    let mut index = 0;
    let mut quoted = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if quoted {
            if byte == b'"' {
                // A doubled quote is an escaped quote and stays inside the
                // string literal.
                if bytes.get(index + 1) == Some(&b'"') {
                    index += 2;
                    continue;
                }
                quoted = false;
            }
            index += 1;
            continue;
        }
        if byte == b'"' {
            quoted = true;
            index += 1;
            continue;
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric()
                    || bytes[index] == b'_'
                    || bytes[index] == b'.')
            {
                index += 1;
            }
            let mut name = &formula[start..index];
            if let Some(stripped) = name.strip_prefix("_xlfn.") {
                name = stripped;
            }
            let mut next = index;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if bytes.get(next) == Some(&b'(') {
                names.push(name.to_ascii_uppercase());
            }
            continue;
        }
        index += 1;
    }
    names
}

/// Imports `bytes` into the engine and evaluates every formula.
fn load_engine(bytes: &[u8]) -> Result<Model<'static>, FormulaError> {
    let workbook = ironcalc::import::load_from_xlsx_bytes(bytes, "recalculate", "en", "UTC")
        .map_err(|error| FormulaError::Load {
            reason: format!("{error:?}"),
        })?;
    let mut model =
        Model::from_workbook(workbook, "en").map_err(|reason| FormulaError::Load { reason })?;
    model.evaluate();
    Ok(model)
}

/// What the engine reported for one cell.
enum EngineResult {
    /// A value the editor can cache.
    Value(FormulaCache),
    /// A circular reference; the cell must stay uncached.
    Circular,
    /// The engine had no value for the cell.
    NoValue,
}

/// Reads the engine's result for one cell as a cache the editor can write.
fn engine_cache(
    model: &Model<'_>,
    sheet: u32,
    address: CellAddress,
) -> Result<EngineResult, String> {
    // The engine addresses cells from one, the workbook model from zero.
    let row = engine_index(address.row())?;
    let column = engine_index(address.column())?;
    if model
        .is_empty_cell(sheet, row, column)
        .map_err(|reason| reason.to_string())?
    {
        return Ok(EngineResult::NoValue);
    }
    match model
        .get_cell_type(sheet, row, column)
        .map_err(|reason| reason.to_string())?
    {
        CellType::ErrorValue => {
            let text = model
                .get_formatted_cell_value(sheet, row, column)
                .map_err(|reason| reason.to_string())?;
            // `#CIRC!` is IronCalc's own answer to a cycle; no spreadsheet
            // stores it, so it must not become a cached value.
            if text == "#CIRC!" {
                return Ok(EngineResult::Circular);
            }
            Ok(EngineResult::Value(FormulaCache::Error(text)))
        }
        CellType::LogicalValue => match read_value(model, sheet, row, column)? {
            EngineValue::Boolean(value) => Ok(EngineResult::Value(FormulaCache::Boolean(value))),
            other => Err(format!("a logical cell returned {other:?}")),
        },
        CellType::Text => {
            let text = model
                .get_formatted_cell_value(sheet, row, column)
                .map_err(|reason| reason.to_string())?;
            Ok(EngineResult::Value(FormulaCache::Text(text)))
        }
        CellType::Number => match read_value(model, sheet, row, column)? {
            EngineValue::Number(value) => Ok(EngineResult::Value(FormulaCache::Number(value))),
            EngineValue::None => Ok(EngineResult::NoValue),
            other => Err(format!("a numeric cell returned {other:?}")),
        },
        CellType::Array | CellType::CompoundData => {
            Err("an array or compound result cannot be stored as one cell value".to_owned())
        }
    }
}

/// Reads the engine's value for one cell.
fn read_value(model: &Model<'_>, sheet: u32, row: i32, column: i32) -> Result<EngineValue, String> {
    model
        .get_cell_value_by_index(sheet, row, column)
        .map_err(|reason| reason.to_string())
}

/// Converts a zero-based workbook index into the engine's one-based index.
fn engine_index(zero_based: u32) -> Result<i32, String> {
    i32::try_from(zero_based)
        .map(|index| index + 1)
        .map_err(|_| format!("index {zero_based} does not fit the engine"))
}
