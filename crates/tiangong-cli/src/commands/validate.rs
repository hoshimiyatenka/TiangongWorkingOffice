// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong validate <file>`
//!
//! Deeper structural validation than `verify`. For a DOCX the command
//! re-serializes what the crate can — the fidelity copy — into memory, imports
//! the result again and compares every paragraph text with the original, which
//! proves that the package the writer produces is the package the reader accepts.
//! Spreadsheet and presentation packages have no writer in this build, so for
//! them the command imports, reports the warnings and says so; it does not claim
//! a round trip it cannot perform.

use std::io::Cursor;

use tiangong_docx::import_docx;
use tiangong_session::{DocumentFormat, Session};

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

    match session.format() {
        DocumentFormat::Word => {
            let passed = validate_word(&session, console)?;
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
        _ => {
            console.line(format!(
                "round-trip not applicable: the {} importer is read-only and this build has no writer for it",
                session.format().display_name()
            ));
            console.line("result     PASS (import and warnings only)");
            Ok(crate::EXIT_OK)
        }
    }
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
    let reimported_warnings = reimported.warnings().len();
    if reimported_warnings > imported.warnings().len() {
        console.line(format!(
            "warning    the re-import reported {reimported_warnings} warning(s), more than the source's {}",
            imported.warnings().len()
        ));
    }
    Ok(true)
}
