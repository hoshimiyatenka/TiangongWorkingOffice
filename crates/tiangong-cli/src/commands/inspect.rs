// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! `tiangong inspect <file>...`
//!
//! Detection and a per-file summary. Two facts are reported separately because
//! they can disagree: the extension is a hint and the package content decides,
//! so the detection evidence is printed next to the detected family.

use std::fs;

use tiangong_docx::{CapabilityId, CapabilityState, ParagraphLocation};
use tiangong_pptx::Shape;
use tiangong_session::{DocumentFormat, Session, detect_format};
use tiangong_xlsx::{SheetKind, SheetVisibility};

use crate::Failure;
use crate::args::{FlagSpec, ParsedArgs};
use crate::console::Console;

const SYNTAX: &str = "inspect <file>...";
const FLAGS: &[FlagSpec] = &[];

pub(crate) fn run(tokens: &[String], console: &mut Console) -> Result<i32, Failure> {
    let args = ParsedArgs::parse(tokens, "inspect", FLAGS, SYNTAX)?;
    args.expect_positionals(1, usize::MAX, SYNTAX)?;
    let paths = args.positionals().to_vec();
    let mut failed = 0;
    for (index, path) in paths.iter().enumerate() {
        if index > 0 {
            console.blank();
        }
        if !inspect_one(path, console) {
            failed += 1;
        }
    }
    console.line(format!(
        "{} file(s): {} ok, {failed} failed",
        paths.len(),
        paths.len() - failed
    ));
    Ok(if failed == 0 {
        crate::EXIT_OK
    } else {
        crate::EXIT_FAILURE
    })
}

/// Reports one file; returns whether it could be inspected.
fn inspect_one(path: &str, console: &mut Console) -> bool {
    console.line(format!("== {path} =="));
    match inspect_body(path, console) {
        Ok(()) => true,
        Err(message) => {
            console.line(format!("error: {message}"));
            false
        }
    }
}

fn inspect_body(path: &str, console: &mut Console) -> Result<(), String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("cannot read the file metadata: {error}"))?;
    console.line(format!("size: {} bytes", metadata.len()));

    let detected =
        detect_format(path).map_err(|error| format!("format detection failed: {error}"))?;
    console.line(format!("format: {}", detected.format().display_name()));
    console.line(format!("evidence: {}", detected.evidence()));

    let session = Session::open(path).map_err(|error| format!("import failed: {error}"))?;
    match session.format() {
        DocumentFormat::Word => describe_word(&session, console),
        DocumentFormat::Spreadsheet => describe_spreadsheet(&session, console),
        DocumentFormat::Presentation => describe_presentation(&session, console),
        // `DocumentFormat` is non-exhaustive; a family this build does not know
        // has no summary to print, and the warning count below still applies.
        _ => Ok(()),
    }?;

    let warnings = session.warnings();
    console.line(format!("warnings: {}", warnings.len()));
    for warning in &warnings {
        console.line(format!("  - {warning}"));
    }
    Ok(())
}

/// Per-location paragraph counts of a word document.
#[derive(Debug, Default)]
struct ParagraphCounts {
    body: usize,
    header: usize,
    footer: usize,
    footnote: usize,
    endnote: usize,
    comment: usize,
    other: usize,
}

fn describe_word(session: &Session, console: &mut Console) -> Result<(), String> {
    let imported = session.as_word().ok_or_else(|| {
        "the session reports word processing but holds no word document".to_owned()
    })?;
    let mut counts = ParagraphCounts::default();
    for location in imported.paragraph_locations() {
        match location {
            ParagraphLocation::Body => counts.body += 1,
            ParagraphLocation::Header { .. } => counts.header += 1,
            ParagraphLocation::Footer { .. } => counts.footer += 1,
            ParagraphLocation::Footnote { .. } => counts.footnote += 1,
            ParagraphLocation::Endnote { .. } => counts.endnote += 1,
            ParagraphLocation::Comment { .. } => counts.comment += 1,
            _ => counts.other += 1,
        }
    }
    let mut summary = format!(
        "docx: paragraphs={} (body={}, header={}, footer={}, footnotes={}, endnotes={}, comments={}",
        imported.document().paragraphs().len(),
        counts.body,
        counts.header,
        counts.footer,
        counts.footnote,
        counts.endnote,
        counts.comment,
    );
    if counts.other > 0 {
        summary.push_str(&format!(", other={}", counts.other));
    }
    summary.push(')');
    console.line(summary);

    console.line("capabilities:");
    for capability in imported.capabilities() {
        console.line(format!(
            "  {}: {}",
            capability_name(capability.id()),
            capability_state_name(capability.state())
        ));
    }
    Ok(())
}

fn describe_spreadsheet(session: &Session, console: &mut Console) -> Result<(), String> {
    let imported = session.as_spreadsheet().ok_or_else(|| {
        "the session reports a spreadsheet but holds no spreadsheet document".to_owned()
    })?;
    let workbook = imported.workbook();
    console.line(format!(
        "xlsx: sheets={} main-part={}",
        workbook.sheets().len(),
        workbook.main_part()
    ));
    for (index, sheet) in workbook.sheets().iter().enumerate() {
        let mut summary = format!(
            "  sheet {}: name={:?} id={} visibility={} kind={}",
            index + 1,
            sheet.name(),
            sheet.sheet_id(),
            visibility_name(sheet.visibility()),
            sheet_kind_name(sheet.kind())
        );
        if let Some(worksheet) = sheet.worksheet() {
            let dimension = worksheet
                .dimension()
                .map_or_else(|| "none".to_owned(), |range| range.to_string());
            summary.push_str(&format!(
                " dimension={dimension} cells={}",
                worksheet.cell_count()
            ));
        }
        console.line(summary);
    }
    Ok(())
}

fn describe_presentation(session: &Session, console: &mut Console) -> Result<(), String> {
    let imported = session.as_presentation().ok_or_else(|| {
        "the session reports a presentation but holds no presentation document".to_owned()
    })?;
    let presentation = imported.source().presentation();
    let size = match presentation.slide_size() {
        Some(size) => {
            let kind = size
                .kind()
                .map_or_else(String::new, |kind| format!(" ({kind})"));
            format!(
                "{}x{} emu{kind}",
                size.width().value(),
                size.height().value()
            )
        }
        None => "unspecified".to_owned(),
    };
    console.line(format!(
        "pptx: slides={} size={size}",
        presentation.slides().len()
    ));
    for slide in presentation.slides() {
        let tally = tally_shapes(slide.shapes());
        console.line(format!(
            "  slide {}: hidden={} shapes={} (text={}, picture={}, group={}, graphic-frame={}, unsupported={}) notes={}",
            slide.index() + 1,
            if slide.hidden() { "yes" } else { "no" },
            tally.total(),
            tally.auto_shape,
            tally.picture,
            tally.group,
            tally.graphic_frame,
            tally.unsupported,
            if slide.notes().is_some() { "yes" } else { "no" },
        ));
    }
    Ok(())
}

/// Shape counts of one slide, with group children counted recursively.
#[derive(Debug, Default)]
struct ShapeTally {
    auto_shape: usize,
    picture: usize,
    group: usize,
    graphic_frame: usize,
    unsupported: usize,
}

impl ShapeTally {
    fn total(&self) -> usize {
        self.auto_shape + self.picture + self.group + self.graphic_frame + self.unsupported
    }

    fn count(&mut self, shapes: &[Shape]) {
        for shape in shapes {
            match shape {
                Shape::AutoShape(_) => self.auto_shape += 1,
                Shape::Picture(_) => self.picture += 1,
                Shape::Group(group) => {
                    self.group += 1;
                    self.count(group.children());
                }
                Shape::GraphicFrame(_) => self.graphic_frame += 1,
                Shape::Unsupported(_) => self.unsupported += 1,
            }
        }
    }
}

fn tally_shapes(shapes: &[Shape]) -> ShapeTally {
    let mut tally = ShapeTally::default();
    tally.count(shapes);
    tally
}

fn visibility_name(visibility: SheetVisibility) -> &'static str {
    match visibility {
        SheetVisibility::Visible => "visible",
        SheetVisibility::Hidden => "hidden",
        SheetVisibility::VeryHidden => "very-hidden",
    }
}

fn sheet_kind_name(kind: &SheetKind) -> &str {
    match kind {
        SheetKind::Worksheet => "worksheet",
        SheetKind::Chartsheet => "chartsheet",
        SheetKind::Dialogsheet => "dialogsheet",
        SheetKind::Other(kind) => kind.as_str(),
    }
}

fn capability_name(id: CapabilityId) -> &'static str {
    match id {
        CapabilityId::PlainBodyParagraphs => "plain-body-paragraphs",
        CapabilityId::CharacterStyles => "character-styles",
        CapabilityId::ParagraphStyles => "paragraph-styles",
        CapabilityId::Hyperlinks => "hyperlinks",
        CapabilityId::Bookmarks => "bookmarks",
        CapabilityId::SimpleLists => "simple-lists",
        CapabilityId::Tables => "tables",
        CapabilityId::HeaderFooterText => "header-footer-text",
        CapabilityId::FootnotesEndnotes => "footnotes-endnotes",
        CapabilityId::Comments => "comments",
        CapabilityId::TrackedRevisions => "tracked-revisions",
        CapabilityId::Fields => "fields",
        CapabilityId::Drawings => "drawings",
        CapabilityId::Equations => "equations",
        // `CapabilityId` is non-exhaustive: a structure added by a later
        // tranche is reported as unknown rather than silently dropped.
        _ => "unknown",
    }
}

fn capability_state_name(state: CapabilityState) -> &'static str {
    match state {
        CapabilityState::Editable => "editable",
        CapabilityState::PreservedReadOnly => "preserved-read-only",
        CapabilityState::Unsupported => "unsupported",
        _ => "unknown",
    }
}
