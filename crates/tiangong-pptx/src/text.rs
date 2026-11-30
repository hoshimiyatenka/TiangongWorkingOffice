// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Text body parsing: paragraphs, runs, line breaks, fields and run properties.
//!
//! A PresentationML text body is a `p:txBody`/`a:txBody` element containing
//! `a:p` paragraphs. A paragraph contains `a:r` runs, `a:br` line breaks and
//! `a:fld` fields. This module turns that into [`TextBody`] and keeps the
//! DrawingML basics: paragraph level and alignment, and run bold, italic, size,
//! color and Latin typeface.
//!
//! Line breaks are runs of [`RunKind::LineBreak`] whose text is a single `\n`,
//! so concatenating run texts reproduces the paragraph text exactly. Unknown
//! paragraph or run children (bullets, spacing, effects) are ignored here but
//! stay in the package snapshot.

use crate::model::{Paragraph, Run, RunKind, RunProperties, TextAlignment, TextBody};
use crate::xml::{Node, parse_boolean, parse_i32, parse_u32, solid_fill_color};

/// Joins paragraphs the way [`TextBody::text`] documents it.
pub(crate) fn join_paragraphs(paragraphs: &[Paragraph]) -> String {
    let mut text = String::new();
    for (index, paragraph) in paragraphs.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(&paragraph.text());
    }
    text
}

/// Parses a text body element into a [`TextBody`].
///
/// The element itself is the `txBody`; its `a:p` children are the paragraphs.
/// A text body with no paragraphs is valid and becomes an empty body.
pub(crate) fn parse_text_body(body: &Node) -> TextBody {
    TextBody::new(parse_paragraphs(body))
}

/// Parses the `a:p` children of a `txBody`, notes text body or table cell.
pub(crate) fn parse_paragraphs(container: &Node) -> Vec<Paragraph> {
    container.children_named("p").map(parse_paragraph).collect()
}

/// Parses one `a:p` element.
fn parse_paragraph(paragraph: &Node) -> Paragraph {
    let mut level = 0_u32;
    let mut alignment = None;
    if let Some(properties) = paragraph.child("pPr") {
        if let Some(declared) = properties.attribute("lvl").and_then(parse_u32) {
            level = declared;
        }
        alignment = properties.attribute("algn").map(TextAlignment::from_token);
    }
    let mut runs = Vec::new();
    for child in paragraph.children() {
        match child.name() {
            "r" => runs.push(parse_text_run(child)),
            "br" => runs.push(parse_break_run(child)),
            "fld" => runs.push(parse_field_run(child)),
            _ => {}
        }
    }
    Paragraph::new(level, alignment, runs)
}

/// Parses an `a:r` run.
fn parse_text_run(run: &Node) -> Run {
    Run::new(
        RunKind::Text,
        collect_run_text(run),
        parse_run_properties(run.child("rPr")),
    )
}

/// Parses an `a:br` line break as a run whose text is `"\n"`.
fn parse_break_run(line_break: &Node) -> Run {
    Run::new(
        RunKind::LineBreak,
        "\n".to_owned(),
        parse_run_properties(line_break.child("rPr")),
    )
}

/// Parses an `a:fld` field, keeping its type and current text.
fn parse_field_run(field: &Node) -> Run {
    Run::new(
        RunKind::Field {
            field_type: field.attribute("type").map(str::to_owned),
        },
        collect_run_text(field),
        parse_run_properties(field.child("rPr")),
    )
}

/// Concatenates the `a:t` text elements of a run.
fn collect_run_text(run: &Node) -> String {
    let mut text = String::new();
    for element in run.children_named("t") {
        text.push_str(element.text());
    }
    text
}

/// Parses `a:rPr` basics.
fn parse_run_properties(properties: Option<&Node>) -> RunProperties {
    let Some(properties) = properties else {
        return RunProperties::default();
    };
    let bold = properties.attribute("b").and_then(parse_boolean);
    let italic = properties.attribute("i").and_then(parse_boolean);
    let size = properties.attribute("sz").and_then(parse_i32);
    let color = solid_fill_color(properties);
    let font = properties
        .child("latin")
        .and_then(|latin| latin.attribute("typeface"))
        .map(str::to_owned);
    RunProperties::new(bold, italic, size, color, font)
}
