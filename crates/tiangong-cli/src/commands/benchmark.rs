// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong benchmark [--paragraphs N --bytes B --reps R]`
//!
//! A pure in-memory editor benchmark: no file is read or written. It builds a
//! synthetic document, applies a deterministic insert/replace/delete pattern and
//! prints per-operation minimum, mean and maximum wall time plus the history
//! size. This is a smoke benchmark that proves the editor path runs and reports
//! a stable output shape; it is **not** the shipped performance measurement,
//! which is `crates/tiangong-docx/benches/editor_perf.rs`, and it makes no
//! statistical claim — three numbers over `--reps` operations per kind.

use std::time::{Duration, Instant};

use tiangong_docx::{Document, Editor, Paragraph, TextPosition, TextRange};

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs, UsageError};
use crate::console::Console;

const SYNTAX: &str = "benchmark [--paragraphs N] [--bytes B] [--reps R]";
const FLAGS: &[FlagSpec] = &[
    FlagSpec::value("paragraphs"),
    FlagSpec::value("bytes"),
    FlagSpec::value("reps"),
];

const DEFAULT_PARAGRAPHS: usize = 50;
const DEFAULT_BYTES: usize = 64;
const DEFAULT_REPS: usize = 20;
const MAX_PARAGRAPHS: usize = 100_000;
const MAX_BYTES: usize = 1_000_000;
const MAX_REPS: usize = 10_000;

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let mut args = ParsedArgs::parse(tokens, "benchmark", FLAGS, SYNTAX)?;
    args.expect_positionals(0, 0, SYNTAX)?;
    let paragraphs = numeric(
        args.take_value("paragraphs", SYNTAX)?,
        "--paragraphs",
        DEFAULT_PARAGRAPHS,
        MAX_PARAGRAPHS,
    )?;
    let bytes = numeric(
        args.take_value("bytes", SYNTAX)?,
        "--bytes",
        DEFAULT_BYTES,
        MAX_BYTES,
    )?;
    let reps = numeric(
        args.take_value("reps", SYNTAX)?,
        "--reps",
        DEFAULT_REPS,
        MAX_REPS,
    )?;

    let document = synthetic_document(paragraphs, bytes);
    let mut editor = Editor::new(document);
    let mut insert = Vec::with_capacity(reps);
    let mut replace = Vec::with_capacity(reps);
    let mut delete = Vec::with_capacity(reps);

    for rep in 0..reps {
        let paragraph = rep % paragraphs;
        let start = TextPosition::new(paragraph, 0);
        let first = TextRange::new(start, TextPosition::new(paragraph, 1));

        let started = Instant::now();
        editor
            .insert(start, "x")
            .map_err(|error| Failure::command(format!("insert failed: {error}")))?;
        insert.push(started.elapsed());

        let started = Instant::now();
        editor
            .replace(first, "y")
            .map_err(|error| Failure::command(format!("replace failed: {error}")))?;
        replace.push(started.elapsed());

        let started = Instant::now();
        editor
            .delete(first)
            .map_err(|error| Failure::command(format!("delete failed: {error}")))?;
        delete.push(started.elapsed());
    }

    let history = editor.history_stats();
    console.line("editor smoke benchmark (in-memory, no files, no I/O)");
    console.line(format!("paragraphs: {paragraphs}"));
    console.line(format!("bytes per paragraph: {bytes}"));
    console.line(format!("reps: {reps}"));
    console.line("operations per rep: 3 (insert, replace, delete)");
    console.blank();
    print_stats(console, "insert", &insert);
    print_stats(console, "replace", &replace);
    print_stats(console, "delete", &delete);
    console.blank();
    console.line(format!(
        "history: undo={} redo={} logical_bytes={} budget_bytes={} max_transactions={}",
        history.undo_transactions,
        history.redo_transactions,
        history.logical_bytes,
        history.budget_bytes,
        history.max_transactions
    ));
    console.line(
        "note: smoke benchmark only, not the shipped criterion-style measurement \
         (crates/tiangong-docx/benches/editor_perf.rs); timings are wall clock on this machine",
    );
    Ok(crate::EXIT_OK)
}

fn print_stats(console: &mut Console, label: &str, timings: &[Duration]) {
    let micros = timings
        .iter()
        .map(|timing| timing.as_secs_f64() * 1_000_000.0)
        .collect::<Vec<_>>();
    let count = micros.len();
    let minimum = micros.iter().copied().fold(f64::INFINITY, f64::min);
    let maximum = micros.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let total: f64 = micros.iter().sum();
    let mean = if count == 0 {
        0.0
    } else {
        total / count as f64
    };
    console.line(format!(
        "{label:<8} n={count}  min={minimum:.3}us  mean={mean:.3}us  max={maximum:.3}us"
    ));
}

/// Reads one optional positive-integer flag.
fn numeric(
    value: Option<String>,
    flag: &str,
    default: usize,
    maximum: usize,
) -> Result<usize, Failure> {
    let Some(raw) = value else {
        return Ok(default);
    };
    let parsed = raw.parse::<usize>().map_err(|_| {
        Failure::Usage(UsageError::new(
            format!("`{flag}` expects a positive integer, got `{raw}`"),
            SYNTAX,
        ))
    })?;
    if parsed == 0 || parsed > maximum {
        return Err(Failure::Usage(UsageError::new(
            format!("`{flag}` must be between 1 and {maximum}, got {parsed}"),
            SYNTAX,
        )));
    }
    Ok(parsed)
}

/// Builds `paragraphs` paragraphs of `bytes` ASCII characters each.
fn synthetic_document(paragraphs: usize, bytes: usize) -> Document {
    let alphabet = b"abcdefghijklmnopqrstuvwxyz";
    let text = (0..bytes)
        .map(|index| char::from(alphabet[index % alphabet.len()]))
        .collect::<String>();
    let mut document = Document::new();
    for _ in 0..paragraphs {
        let mut paragraph = Paragraph::new();
        paragraph.push_text(text.clone());
        document.push_paragraph(paragraph);
    }
    document
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_document_matches_the_requested_shape() {
        let document = synthetic_document(3, 5);
        assert_eq!(document.paragraphs().len(), 3);
        for paragraph in document.paragraphs() {
            assert_eq!(paragraph.runs()[0].text(), "abcde");
        }
    }

    #[test]
    fn numeric_rejects_zero_and_out_of_range() {
        assert!(numeric(Some("0".to_owned()), "--reps", 1, 10).is_err());
        assert!(numeric(Some("11".to_owned()), "--reps", 1, 10).is_err());
        assert!(numeric(Some("x".to_owned()), "--reps", 1, 10).is_err());
        assert_eq!(
            numeric(Some("4".to_owned()), "--reps", 1, 10).expect("accepted"),
            4
        );
        assert_eq!(numeric(None, "--reps", 7, 10).expect("default"), 7);
    }
}
