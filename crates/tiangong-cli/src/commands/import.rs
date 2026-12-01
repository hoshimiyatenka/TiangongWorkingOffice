// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong import <input> <output>`
//!
//! Opens any supported package and writes a **new minimal DOCX whose paragraphs
//! are a text dump of the imported content**:
//!
//! - DOCX: the body paragraph texts (the editable body only, not headers,
//!   footers, notes or comments);
//! - XLSX: one `[Sheet] <name>` line per sheet followed by one
//!   `<sheet>!<cell>: <value>` line per stored cell;
//! - PPTX: one `[Slide N]` line per slide followed by the text of every shape's
//!   text body, in z-order.
//!
//! This is a text export, **not** a format converter: styles, tables, images,
//! numbering, formulas as formulas, notes and every other structure are reduced
//! to their text or dropped. The output is always a new minimal DOCX, whichever
//! input family was read, so a legacy binary or unknown input fails instead of
//! producing something.

use tiangong_docx::{Document, Paragraph, TextRun, write_new_docx_file};
use tiangong_pptx::Shape;
use tiangong_session::{DocumentFormat, Session};

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::commands::paragraph_text;
use crate::console::Console;

const SYNTAX: &str = "import <input> <output>";
const FLAGS: &[FlagSpec] = &[];

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let args = ParsedArgs::parse(tokens, "import", FLAGS, SYNTAX)?;
    args.expect_positionals(2, 2, SYNTAX)?;
    let input = args.positionals()[0].clone();
    let output = args.positionals()[1].clone();

    let session = Session::open(&input)
        .map_err(|error| Failure::command(format!("cannot open `{input}`: {error}")))?;
    let (document, source) = match session.format() {
        DocumentFormat::Word => (word_dump(&session)?, "DOCX body paragraphs"),
        DocumentFormat::Spreadsheet => (spreadsheet_dump(&session)?, "XLSX sheet and cell text"),
        DocumentFormat::Presentation => (presentation_dump(&session)?, "PPTX slide and shape text"),
        _ => {
            return Err(Failure::command(format!(
                "unsupported: `{input}` has a format this build does not import"
            )));
        }
    };

    write_new_docx_file(&document, &output).map_err(|error| {
        Failure::command(format!("cannot write the new DOCX `{output}`: {error}"))
    })?;
    console.line(format!(
        "imported   {input}  ({source}, {} paragraph(s))",
        document.paragraphs().len()
    ));
    console.line(format!("wrote      {output}  (new minimal DOCX)"));
    console.line(
        "note: this is a plain-text export into a new DOCX, not a format conversion; \
         styles, tables, images and structure are not carried over",
    );
    Ok(crate::EXIT_OK)
}

fn word_dump(session: &Session) -> Result<Document, Failure> {
    let imported = session.as_word().ok_or_else(|| {
        Failure::command("the session reports word processing but holds no word document")
    })?;
    let mut lines = Vec::new();
    for (index, paragraph) in imported.document().paragraphs().iter().enumerate() {
        let location = imported.paragraph_locations().get(index);
        if !matches!(location, Some(tiangong_docx::ParagraphLocation::Body)) {
            continue;
        }
        lines.push(paragraph_text(paragraph));
    }
    Ok(document_from_lines(&lines))
}

fn spreadsheet_dump(session: &Session) -> Result<Document, Failure> {
    let imported = session.as_spreadsheet().ok_or_else(|| {
        Failure::command("the session reports a spreadsheet but holds no spreadsheet document")
    })?;
    let mut lines = Vec::new();
    for sheet in imported.workbook().sheets() {
        lines.push(format!("[Sheet] {}", sheet.name()));
        let Some(worksheet) = sheet.worksheet() else {
            continue;
        };
        for cell in worksheet.cells() {
            let value = match cell.formula() {
                Some(formula) => format!("{} ={}", cell.value(), formula.text()),
                None => cell.value().to_string(),
            };
            lines.push(format!("{}!{}: {value}", sheet.name(), cell.address()));
        }
    }
    Ok(document_from_lines(&lines))
}

fn presentation_dump(session: &Session) -> Result<Document, Failure> {
    let imported = session.as_presentation().ok_or_else(|| {
        Failure::command("the session reports a presentation but holds no presentation document")
    })?;
    let mut lines = Vec::new();
    for slide in imported.source().presentation().slides() {
        lines.push(format!("[Slide {}]", slide.index() + 1));
        collect_shape_text(slide.shapes(), &mut lines);
    }
    Ok(document_from_lines(&lines))
}

/// Appends the non-empty text paragraphs of these shapes, depth-first.
fn collect_shape_text(shapes: &[Shape], lines: &mut Vec<String>) {
    for shape in shapes {
        if let Some(body) = shape.text_body() {
            for paragraph in body.paragraphs() {
                let text = paragraph.text();
                if !text.is_empty() {
                    lines.push(text);
                }
            }
        }
        if let Shape::Group(group) = shape {
            collect_shape_text(group.children(), lines);
        }
    }
}

/// Builds a document with one single-run paragraph per line.
fn document_from_lines(lines: &[String]) -> Document {
    let paragraphs = lines
        .iter()
        .map(|line| Paragraph::from_runs([TextRun::new(line.clone())]))
        .collect::<Vec<_>>();
    Document::from_paragraphs(paragraphs)
}
