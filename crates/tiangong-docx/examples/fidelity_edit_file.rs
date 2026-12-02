// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Lists or edits one editable paragraph of an existing DOCX and writes a
//! fidelity copy.
//!
//! Usage:
//! ```text
//! fidelity_edit_file <input.docx>
//! fidelity_edit_file <input.docx> <output.docx> <paragraph-index> <new-text>
//! ```

use std::env;

use tiangong_docx::{Editor, TextPosition, TextRange, import_docx_file};
use unicode_segmentation::UnicodeSegmentation;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    let mut imported = match arguments.first() {
        Some(path) => import_docx_file(path)?,
        None => {
            eprintln!("usage: fidelity_edit_file <input.docx> [<output.docx> <index> <text>]");
            return Ok(());
        }
    };

    for (index, paragraph) in imported.document().paragraphs().iter().enumerate() {
        let text = paragraph
            .runs()
            .iter()
            .map(tiangong_docx::TextRun::text)
            .collect::<String>();
        println!("paragraph[{index}]={text:?}");
    }
    for warning in imported.warnings() {
        println!("read-only: {}", warning.message());
    }

    let [_, output, index, new_text] = arguments.as_slice() else {
        return Ok(());
    };
    let index: usize = index.parse()?;
    let text = imported
        .document()
        .paragraphs()
        .get(index)
        .ok_or("paragraph index is out of range")?
        .runs()
        .iter()
        .map(tiangong_docx::TextRun::text)
        .collect::<String>();
    let graphemes = text.graphemes(true).count();
    let mut editor = Editor::new(imported.document().clone());
    editor.replace(
        TextRange::new(
            TextPosition::new(index, 0),
            TextPosition::new(index, graphemes),
        ),
        new_text.clone(),
    )?;
    imported.replace_document(editor.into_document());
    imported.write_fidelity_copy_file(output)?;
    println!("wrote {output}");
    Ok(())
}
