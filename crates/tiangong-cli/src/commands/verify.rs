// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong verify <file>...`
//!
//! Opens every file through a session and prints the warnings plus one PASS or
//! FAIL line. Opening reads the source file and never writes it, so a verify run
//! cannot modify the documents under test.

use tiangong_session::Session;

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::console::Console;

const SYNTAX: &str = "verify <file>...";
const FLAGS: &[FlagSpec] = &[];

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let args = ParsedArgs::parse(tokens, "verify", FLAGS, SYNTAX)?;
    args.expect_positionals(1, usize::MAX, SYNTAX)?;
    let paths = args.positionals().to_vec();
    let total = paths.len();
    let mut failed = 0;
    for path in &paths {
        match Session::open(path) {
            Ok(session) => {
                let warnings = session.warnings();
                console.line(format!(
                    "PASS {path} (format: {}; warnings: {}; save policy: {})",
                    session.format().display_name(),
                    warnings.len(),
                    if session.format().is_writable() {
                        "fidelity copy"
                    } else {
                        "read-only, no writer"
                    }
                ));
                for warning in &warnings {
                    console.line(format!("  warning: {warning}"));
                }
            }
            Err(error) => {
                failed += 1;
                console.line(format!("FAIL {path} ({error})"));
            }
        }
    }
    console.line(format!(
        "{total} file(s): {} passed, {failed} failed",
        total - failed
    ));
    Ok(if failed == 0 {
        crate::EXIT_OK
    } else {
        crate::EXIT_FAILURE
    })
}
