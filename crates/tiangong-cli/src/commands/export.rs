// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong export <input> <output> [--new-docx]`
//!
//! Two DOCX write strategies are reachable:
//!
//! - without `--new-docx`, a fidelity copy that keeps the original package and
//!   rewrites only changed text, written by
//!   [`tiangong_docx::ImportedDocx::write_fidelity_copy_file`];
//! - with `--new-docx`, a body-only minimal package written by
//!   [`tiangong_docx::ImportedDocx::write_as_new_docx`].
//!
//! A spreadsheet or presentation input is refused before anything is created:
//! this build has no workbook or presentation writer, and a silent empty file
//! would be worse than a clear failure.

use tiangong_session::{DocumentFormat, Session};

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::console::Console;

const SYNTAX: &str = "export <input> <output> [--new-docx]";
const FLAGS: &[FlagSpec] = &[FlagSpec::flag("new-docx")];

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let mut args = ParsedArgs::parse(tokens, "export", FLAGS, SYNTAX)?;
    args.expect_positionals(2, 2, SYNTAX)?;
    let new_docx = args.take_flag("new-docx", SYNTAX)?;
    let input = args.positionals()[0].clone();
    let output = args.positionals()[1].clone();

    let session = Session::open(&input)
        .map_err(|error| Failure::command(format!("cannot open `{input}`: {error}")))?;
    if session.format() != DocumentFormat::Word {
        return Err(Failure::command(format!(
            "unsupported: `{input}` is a {}, and this build has no writer for that family; \
             no file was created",
            session.format().display_name()
        )));
    }
    let imported = session.as_word().ok_or_else(|| {
        Failure::command(format!(
            "`{input}` is a word-processing document but holds no imported word model"
        ))
    })?;

    let mode = if new_docx {
        "body-only new DOCX"
    } else {
        "fidelity copy"
    };
    let result = if new_docx {
        imported.write_as_new_docx(&output)
    } else {
        imported.write_fidelity_copy_file(&output)
    };
    match result {
        Ok(()) => {
            console.line(format!("exported   {output}  ({mode})"));
            Ok(crate::EXIT_OK)
        }
        Err(error) => Err(Failure::command(format!(
            "cannot write `{output}` as a {mode}: {error}"
        ))),
    }
}
