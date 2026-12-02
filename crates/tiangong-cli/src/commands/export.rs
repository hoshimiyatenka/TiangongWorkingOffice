// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong export <input> <output> [--new-docx]`
//!
//! One fidelity writer per family, plus the DOCX-only lossy export:
//!
//! - DOCX without `--new-docx`: a fidelity copy that keeps the original package
//!   and rewrites only changed text, written by
//!   [`tiangong_docx::ImportedDocx::write_fidelity_copy_file`];
//! - DOCX with `--new-docx`: a body-only minimal package written by
//!   [`tiangong_docx::ImportedDocx::write_as_new_docx`];
//! - XLSX: a fidelity copy written by
//!   [`tiangong_xlsx::EditableWorkbook::write_fidelity_copy_file`];
//! - PPTX: a fidelity copy written by
//!   [`tiangong_pptx::PptxEditor::write_fidelity_copy_file`].
//!
//! `--new-docx` is a usage error for a non-DOCX input: the flag names a DOCX
//! package, and converting a workbook or a deck to one is not a behaviour this
//! build has. A legacy binary or unreadable input fails before anything is
//! created: the session refuses it, and no writer is reached.

use tiangong_pptx::PptxEditor;
use tiangong_session::{DocumentFormat, Session};
use tiangong_xlsx::EditableWorkbook;

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs, UsageError};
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
    let format = session.format();
    if new_docx && format != DocumentFormat::Word {
        return Err(Failure::Usage(UsageError::new(
            format!(
                "`--new-docx` writes a new DOCX package, but `{input}` is a {}; remove the flag to write a fidelity copy",
                format.display_name()
            ),
            SYNTAX,
        )));
    }

    let (mode, result) = match format {
        DocumentFormat::Word => {
            let imported = session.as_word().ok_or_else(|| {
                Failure::command(format!(
                    "`{input}` is a word-processing document but holds no imported word model"
                ))
            })?;
            if new_docx {
                (
                    "body-only new DOCX",
                    imported.write_as_new_docx(&output).map_err(|error| {
                        format!("cannot write `{output}` as a body-only new DOCX: {error}")
                    }),
                )
            } else {
                (
                    "fidelity copy",
                    imported.write_fidelity_copy_file(&output).map_err(|error| {
                        format!("cannot write `{output}` as a fidelity copy: {error}")
                    }),
                )
            }
        }
        DocumentFormat::Spreadsheet => {
            let workbook = EditableWorkbook::open_file(&input).map_err(|error| {
                Failure::command(format!(
                    "cannot re-open `{input}` as an editable workbook: {error}"
                ))
            })?;
            (
                "fidelity copy",
                workbook.write_fidelity_copy_file(&output).map_err(|error| {
                    format!("cannot write `{output}` as a fidelity copy: {error}")
                }),
            )
        }
        DocumentFormat::Presentation => {
            let presentation = PptxEditor::open_file(&input).map_err(|error| {
                Failure::command(format!(
                    "cannot re-open `{input}` as an editable presentation: {error}"
                ))
            })?;
            (
                "fidelity copy",
                presentation
                    .write_fidelity_copy_file(&output)
                    .map_err(|error| {
                        format!("cannot write `{output}` as a fidelity copy: {error}")
                    }),
            )
        }
        other => {
            return Err(Failure::command(format!(
                "unsupported: `{input}` is a {}, and this build has no writer for that family; \
                 no file was created",
                other.display_name()
            )));
        }
    };

    match result {
        Ok(()) => {
            console.line(format!("exported   {output}  ({mode})"));
            Ok(crate::EXIT_OK)
        }
        Err(message) => Err(Failure::command(message)),
    }
}
