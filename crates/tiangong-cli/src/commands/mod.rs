// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The eight subcommands.
//!
//! Every subcommand receives the parsed arguments and the console, validates
//! its own flag set, and returns either the exit code to use or a
//! [`crate::Failure`]. Multi-file commands report each file and continue after a
//! failure; single-file commands stop at the first error, because there is
//! nothing left to report.

pub(crate) mod benchmark;
pub(crate) mod export;
pub(crate) mod hash;
pub(crate) mod import;
pub(crate) mod inspect;
pub(crate) mod replace;
pub(crate) mod validate;
pub(crate) mod verify;

use tiangong_docx::{Document, Paragraph};

/// Returns the text of one paragraph, concatenated from its runs.
pub(crate) fn paragraph_text(paragraph: &Paragraph) -> String {
    let capacity = paragraph
        .runs()
        .iter()
        .map(|run| run.text().len())
        .sum::<usize>();
    let mut text = String::with_capacity(capacity);
    for run in paragraph.runs() {
        text.push_str(run.text());
    }
    text
}

/// Returns the text of every paragraph of a document, in model order.
pub(crate) fn document_texts(document: &Document) -> Vec<String> {
    document.paragraphs().iter().map(paragraph_text).collect()
}
