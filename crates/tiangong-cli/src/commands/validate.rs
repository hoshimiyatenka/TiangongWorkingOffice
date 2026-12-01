// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong validate <file>`
//!
//! Deeper structural validation than `verify`. For every family the command
//! re-serializes the fidelity copy **into memory** (a `Cursor<Vec<u8>>`, so no
//! temporary file is created), imports the result again and compares one coarse
//! invariant that proves the writer produced a package the reader accepts:
//!
//! - DOCX: every paragraph text, in order;
//! - XLSX: the sheet names, in workbook order;
//! - PPTX: the slide count.
//!
//! The comparison is deliberately coarse. `validate` proves the fidelity writer
//! round-trips the model it was given; it does not compare styles, package parts
//! or byte equality, and it does not exercise an edit.

use std::io::Cursor;

use tiangong_docx::import_docx;
use tiangong_pptx::import_pptx;
use tiangong_session::{DocumentFormat, Session};
use tiangong_xlsx::import_xlsx;

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::commands::document_texts;
use crate::console::Console;

const SYNTAX: &str = "validate <file>";
const FLAGS: &[FlagSpec] = &[];

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let args = ParsedArgs::parse(tokens, "validate", FLAGS, SYNTAX)?;
    args.expect_positionals(1, 1, SYNTAX)?;
    let path = args.positionals()[0].clone();

    let session = Session::open(&path)
        .map_err(|error| Failure::command(format!("import of `{path}` failed: {error}")))?;
    console.line(format!("file       {path}"));
    console.line(format!("format     {}", session.format().display_name()));
    console.line("import     PASS");
    let warnings = session.warnings();
    console.line(format!("warnings   {}", warnings.len()));
    for warning in &warnings {
        console.line(format!("  warning: {warning}"));
    }

    let passed = match session.format() {
        DocumentFormat::Word => validate_word(&session, console)?,
        DocumentFormat::Spreadsheet => validate_spreadsheet(&session, console)?,
        DocumentFormat::Presentation => validate_presentation(&session, console)?,
        _ => {
            console.line(format!(
                "round-trip not applicable: this build has no writer for the {}",
                session.format().display_name()
            ));
            console.line("result     PASS (import and warnings only)");
            return Ok(crate::EXIT_OK);
        }
    };
    console.line(if passed {
        "result     PASS"
    } else {
        "result     FAIL"
    });
    Ok(if passed {
        crate::EXIT_OK
    } else {
        crate::EXIT_FAILURE
    })
}

/// Serializes the word document into memory, re-imports it and compares text.
fn validate_word(session: &Session, console: &mut Console) -> Result<bool, Failure> {
    let imported = session.as_word().ok_or_else(|| {
        Failure::command("the session reports word processing but holds no word document")
    })?;

    let mut buffer = Cursor::new(Vec::new());
    match imported.write_fidelity_copy(&mut buffer) {
        Ok(()) => {}
        Err(error) => {
            console.line(format!("serialize  FAIL ({error})"));
            return Ok(false);
        }
    }
    let bytes = buffer.into_inner();
    console.line(format!(
        "serialize  PASS ({} byte fidelity copy in memory)",
        bytes.len()
    ));

    let reimported = match import_docx(Cursor::new(bytes.as_slice())) {
        Ok(reimported) => reimported,
        Err(error) => {
            console.line(format!("re-import  FAIL ({error})"));
            return Ok(false);
        }
    };
    console.line("re-import  PASS");

    let before = document_texts(imported.document());
    let after = document_texts(reimported.document());
    if before != after {
        let differing = before
            .iter()
            .zip(&after)
            .filter(|(left, right)| left != right)
            .count();
        console.line(format!(
            "round-trip FAIL ({} paragraph(s) before, {} after, {differing} differing)",
            before.len(),
            after.len()
        ));
        return Ok(false);
    }
    console.line(format!(
        "round-trip PASS ({} paragraph(s) identical, {} byte package)",
        before.len(),
        bytes.len()
    ));
    report_warning_growth(
        imported.warnings().len(),
        reimported.warnings().len(),
        console,
    );
    Ok(true)
}

/// Serializes the workbook into memory, re-imports it and compares sheet names.
fn validate_spreadsheet(session: &Session, console: &mut Console) -> Result<bool, Failure> {
    let workbook = session.as_spreadsheet().ok_or_else(|| {
        Failure::command("the session reports a spreadsheet but holds no workbook")
    })?;

    let mut buffer = Cursor::new(Vec::new());
    match workbook.write_fidelity_copy(&mut buffer) {
        Ok(()) => {}
        Err(error) => {
            console.line(format!("serialize  FAIL ({error})"));
            return Ok(false);
        }
    }
    let bytes = buffer.into_inner();
    let package_len = bytes.len();
    console.line(format!(
        "serialize  PASS ({package_len} byte fidelity copy in memory)"
    ));

    let reimported = match import_xlsx(Cursor::new(bytes.as_slice())) {
        Ok(reimported) => reimported,
        Err(error) => {
            console.line(format!("re-import  FAIL ({error})"));
            return Ok(false);
        }
    };
    console.line("re-import  PASS");

    let before = sheet_names(
        workbook
            .workbook()
            .sheets()
            .iter()
            .map(|sheet| sheet.name()),
    );
    let after = sheet_names(
        reimported
            .workbook()
            .sheets()
            .iter()
            .map(|sheet| sheet.name()),
    );
    if before != after {
        console.line(format!(
            "round-trip FAIL ({} sheet name(s) {before:?} before, {} {after:?} after)",
            before.len(),
            after.len()
        ));
        return Ok(false);
    }
    console.line(format!(
        "round-trip PASS ({} sheet name(s) identical, {package_len} byte package)",
        before.len()
    ));
    report_warning_growth(
        workbook.warnings().len(),
        reimported.warnings().len(),
        console,
    );
    Ok(true)
}

/// Serializes the presentation into memory, re-imports it and compares the slide
/// count.
fn validate_presentation(session: &Session, console: &mut Console) -> Result<bool, Failure> {
    let presentation = session.as_presentation().ok_or_else(|| {
        Failure::command("the session reports a presentation but holds no editor")
    })?;

    let mut buffer = Vec::new();
    match presentation.write_fidelity_copy(&mut buffer) {
        Ok(()) => {}
        Err(error) => {
            console.line(format!("serialize  FAIL ({error})"));
            return Ok(false);
        }
    }
    let bytes = buffer;
    let package_len = bytes.len();
    console.line(format!(
        "serialize  PASS ({package_len} byte fidelity copy in memory)"
    ));

    let reimported = match import_pptx(Cursor::new(bytes.as_slice())) {
        Ok(reimported) => reimported,
        Err(error) => {
            console.line(format!("re-import  FAIL ({error})"));
            return Ok(false);
        }
    };
    console.line("re-import  PASS");

    let before = presentation.slide_count();
    let after = reimported.presentation().slides().len();
    if before != after {
        console.line(format!(
            "round-trip FAIL ({before} slide(s) before, {after} after)"
        ));
        return Ok(false);
    }
    console.line(format!(
        "round-trip PASS ({before} slide(s) identical, {package_len} byte package)"
    ));
    report_warning_growth(
        presentation.warnings().len(),
        reimported.warnings().len(),
        console,
    );
    Ok(true)
}

/// Collects sheet names, keeping the workbook order.
fn sheet_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    names.map(str::to_owned).collect()
}

/// Notes when re-importing reported more warnings than the source.
fn report_warning_growth(before: usize, after: usize, console: &mut Console) {
    if after > before {
        console.line(format!(
            "warning    the re-import reported {after} warning(s), more than the source's {before}"
        ));
    }
}
