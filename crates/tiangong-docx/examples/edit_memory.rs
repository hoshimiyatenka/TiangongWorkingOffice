// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Measures peak working set while repeatedly replacing one large paragraph.
//!
//! Usage: `edit_memory <edit-count>`
//!
//! The editor keeps only an undo-budget-bounded history and stores per-slot
//! byte boundaries instead of inserted text, so peak memory should not grow
//! with the number of edits. The process peak is read through PowerShell's
//! `Get-Process` so the example needs no platform-specific unsafe code.

use std::env;
use std::io::{Cursor, Write};
use std::process::Command;

use tiangong_docx::{Editor, TextPosition, TextRange, import_docx};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const MAIN_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const PARAGRAPH_BYTES: usize = 1_050_000;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let edits: usize = env::args()
        .nth(1)
        .ok_or("usage: edit_memory <edit-count>")?
        .parse()?;

    let base = "a".repeat(PARAGRAPH_BYTES);
    let package = build_package(&base);
    let graphemes = base.chars().count();
    drop(base);

    let peak_before = peak_working_set()?;
    let imported = import_docx(Cursor::new(package))?;
    let mut editor = Editor::with_history_budget(imported.into_document(), 0);
    for index in 0..edits {
        // Always differ from the previous letter (and from the source `a`).
        let character = char::from(b'b' + (index as u8 % 25));
        let replacement = character.to_string().repeat(graphemes);
        editor.replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, graphemes)),
            replacement,
        )?;
    }
    let peak_after = peak_working_set()?;

    println!("edits={edits}");
    println!("paragraph_graphemes={graphemes}");
    println!(
        "undo_transactions={}",
        editor.history_stats().undo_transactions
    );
    println!(
        "logical_history_bytes={}",
        editor.history_stats().logical_bytes
    );
    println!("peak_before_bytes={peak_before}");
    println!("peak_after_bytes={peak_after}");
    println!(
        "peak_delta_bytes={}",
        peak_after.saturating_sub(peak_before)
    );
    std::hint::black_box(&editor);
    Ok(())
}

fn build_package(text: &str) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{MAIN_CONTENT_TYPE}"/></Types>"#
    );
    let root_relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="word/document.xml"/></Relationships>"#
    );
    let main = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#
    );
    for (name, contents) in [
        ("[Content_Types].xml", content_types.as_str()),
        ("_rels/.rels", root_relationships.as_str()),
        ("word/document.xml", main.as_str()),
    ] {
        archive.start_file(name, options).unwrap();
        archive.write_all(contents.as_bytes()).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn peak_working_set() -> Result<u64, Box<dyn std::error::Error>> {
    let process = std::process::id();
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {process}).PeakWorkingSet64"),
        ])
        .output()?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.trim().parse()?)
}
