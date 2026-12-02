// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong replace <docx> <output> --find <text> --with <text>`
//!
//! Replaces every occurrence of `--find` with `--with` in the imported model
//! and writes a fidelity copy.
//!
//! The replacement edits each paragraph's text in place: the paragraph count,
//! order and identities are untouched, so fidelity save still addresses the
//! original XML. Run-level text is rebuilt as one run per changed paragraph, and
//! the fidelity writer redistributes the new text across the original text nodes
//! with its diff fallback, so untouched text keeps the run and formatting it came
//! from. Paragraph boundaries are never edited: a `--find` or `--with` that
//! contains CR or LF is rejected instead of being turned into a structural edit.

use tiangong_docx::{Document, TextRun};
use tiangong_session::{DocumentFormat, Session};

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::commands::paragraph_text;
use crate::console::Console;

const SYNTAX: &str = "replace <docx> <output> --find <text> --with <text>";
const FLAGS: &[FlagSpec] = &[FlagSpec::value("find"), FlagSpec::value("with")];

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let mut args = ParsedArgs::parse(tokens, "replace", FLAGS, SYNTAX)?;
    args.expect_positionals(2, 2, SYNTAX)?;
    let find = args.take_value("find", SYNTAX)?.ok_or_else(|| {
        Failure::Usage(crate::args::UsageError::new(
            "missing required flag `--find`",
            SYNTAX,
        ))
    })?;
    let with = args.take_value("with", SYNTAX)?.ok_or_else(|| {
        Failure::Usage(crate::args::UsageError::new(
            "missing required flag `--with`",
            SYNTAX,
        ))
    })?;
    let input = args.positionals()[0].clone();
    let output = args.positionals()[1].clone();

    if find.is_empty() {
        return Err(Failure::Usage(crate::args::UsageError::new(
            "`--find` must not be empty",
            SYNTAX,
        )));
    }
    for (flag, text) in [("--find", &find), ("--with", &with)] {
        if text.contains(['\r', '\n']) {
            return Err(Failure::Usage(crate::args::UsageError::new(
                format!(
                    "{flag} contains a line break; paragraph boundaries are structural edits and are out of scope"
                ),
                SYNTAX,
            )));
        }
    }

    let session = Session::open(&input)
        .map_err(|error| Failure::command(format!("cannot open `{input}`: {error}")))?;
    if session.format() != DocumentFormat::Word {
        return Err(Failure::command(format!(
            "unsupported: `{input}` is a {}, and only a DOCX has editable paragraphs",
            session.format().display_name()
        )));
    }
    let mut imported = session.into_word().ok_or_else(|| {
        Failure::command(format!(
            "`{input}` is a word-processing document but holds no imported word model"
        ))
    })?;

    let (replacements, paragraphs) = replace_in_document(imported.document_mut(), &find, &with);
    imported
        .write_fidelity_copy_file(&output)
        .map_err(|error| {
            Failure::command(format!(
                "cannot write the fidelity copy `{output}`: {error}"
            ))
        })?;

    console.line(format!(
        "replacements: {replacements} in {paragraphs} paragraph(s)"
    ));
    if replacements == 0 {
        console.line(format!(
            "note: `{input}` contains no occurrence of the search text; the output is an unchanged fidelity copy"
        ));
    }
    console.line(format!("wrote      {output}  (fidelity copy)"));
    Ok(crate::EXIT_OK)
}

/// Replaces every occurrence of `find` with `with` in every model paragraph.
///
/// Returns the number of replaced occurrences and the number of changed
/// paragraphs.
fn replace_in_document(document: &mut Document, find: &str, with: &str) -> (usize, usize) {
    let mut replacements = 0;
    let mut changed_paragraphs = 0;
    for paragraph in document.paragraphs_mut() {
        let text = paragraph_text(paragraph);
        let count = text.matches(find).count();
        if count == 0 {
            continue;
        }
        let replaced = text.replace(find, with);
        let runs = paragraph.runs_mut();
        runs.clear();
        runs.push(TextRun::new(replaced));
        replacements += count;
        changed_paragraphs += 1;
    }
    (replacements, changed_paragraphs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiangong_docx::Paragraph;

    fn document(texts: &[&str]) -> Document {
        let paragraphs = texts
            .iter()
            .map(|text| {
                let mut paragraph = Paragraph::new();
                paragraph.push_text(*text);
                paragraph
            })
            .collect::<Vec<_>>();
        Document::from_paragraphs(paragraphs)
    }

    #[test]
    fn every_occurrence_is_replaced_and_paragraphs_are_kept() {
        let mut document = document(&["red red", "blue", "red"]);
        let (replacements, paragraphs) = replace_in_document(&mut document, "red", "green");
        assert_eq!(replacements, 3);
        assert_eq!(paragraphs, 2);
        assert_eq!(
            crate::commands::document_texts(&document),
            ["green green", "blue", "green"]
        );
    }

    #[test]
    fn a_missing_search_text_changes_nothing() {
        let mut document = document(&["alpha"]);
        let (replacements, paragraphs) = replace_in_document(&mut document, "beta", "gamma");
        assert_eq!(replacements, 0);
        assert_eq!(paragraphs, 0);
        assert_eq!(crate::commands::document_texts(&document), ["alpha"]);
    }

    #[test]
    fn deletion_is_an_empty_replacement() {
        let mut document = document(&["keep drop keep"]);
        let (replacements, _) = replace_in_document(&mut document, " drop", "");
        assert_eq!(replacements, 1);
        assert_eq!(crate::commands::document_texts(&document), ["keep keep"]);
    }
}
