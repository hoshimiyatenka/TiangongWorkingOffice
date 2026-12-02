// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Acceptance checks for deterministic DOCX samples.
//!
//! The rich sample is generated in a temporary directory, imported, edited
//! through [`Editor`] and written with fidelity save-as. The checks cover the
//! guarantees that can be verified without a desktop Office installation:
//! strict XML well-formedness, re-import, text replacement, preserved table,
//! drawing and field counts, and byte-identical non-main package parts.
//!
//! Set `TIANGONG_OFFICE_SAMPLE_DIR` to also write the source, edited and
//! malformed samples to that directory for the manual Word/WPS scripts under
//! `scripts/office/`. Without the variable the test leaves no files outside its
//! temporary directory.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tiangong_docx::{Document, DocxError, Editor, TextPosition, TextRange, import_docx_file};
use zip::ZipArchive;

#[path = "support/office_samples.rs"]
mod office_samples;

use office_samples::{
    EDITED_FRAGMENT, EDITED_PARAGRAPH, FIELD_INSTRUCTION, FINAL_TEXT, HEADING_TEXT, MAIN_PART,
    MALFORMED_FILE, ORIGINAL_FRAGMENT, ORIGINAL_PARAGRAPH, REVISION_TEXT, RICH_EDITED_FILE,
    RICH_SOURCE_FILE, TABLE_TEXTS, malformed_docx, rich_docx, sample_png,
};

const WORD_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn read_entries(package: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(package.to_vec())).unwrap();
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut contents = Vec::new();
        file.read_to_end(&mut contents).unwrap();
        entries.push((name, contents));
    }
    entries
}

fn entry<'a>(entries: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
    &entries
        .iter()
        .find(|(entry_name, _)| entry_name == name)
        .unwrap()
        .1
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn main_xml(entries: &[(String, Vec<u8>)]) -> String {
    String::from_utf8(entry(entries, MAIN_PART).to_vec()).expect("word/document.xml must be UTF-8")
}

fn well_formed_main(xml: &str) -> roxmltree::Document<'_> {
    let document = roxmltree::Document::parse(xml)
        .unwrap_or_else(|error| panic!("word/document.xml is not well-formed: {error}\n{xml}"));
    let root = document.root_element();
    assert_eq!(root.tag_name().name(), "document");
    assert_eq!(root.tag_name().namespace(), Some(WORD_NAMESPACE));
    document
}

fn count_elements(document: &roxmltree::Document<'_>, name: &str) -> usize {
    document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == name)
        .count()
}

fn structure_counts(document: &roxmltree::Document<'_>) -> BTreeMap<&'static str, usize> {
    let heading_styles = document
        .descendants()
        .filter(|node| {
            node.is_element()
                && node.tag_name().name() == "pStyle"
                && node
                    .attributes()
                    .any(|attribute| attribute.name() == "val" && attribute.value() == "Heading1")
        })
        .count();
    let mut counts = BTreeMap::new();
    counts.insert("paragraphs", count_elements(document, "p"));
    counts.insert("tables", count_elements(document, "tbl"));
    counts.insert("tableRows", count_elements(document, "tr"));
    counts.insert("tableCells", count_elements(document, "tc"));
    counts.insert("drawings", count_elements(document, "drawing"));
    counts.insert("blips", count_elements(document, "blip"));
    counts.insert("fieldChars", count_elements(document, "fldChar"));
    counts.insert("fieldInstructions", count_elements(document, "instrText"));
    counts.insert("trackedInsertions", count_elements(document, "ins"));
    counts.insert("headingStyles", heading_styles);
    counts.insert("boldRuns", count_elements(document, "b"));
    counts
}

fn paragraph_texts(document: &Document) -> Vec<String> {
    document
        .paragraphs()
        .iter()
        .map(|paragraph| {
            paragraph
                .runs()
                .iter()
                .map(tiangong_docx::TextRun::text)
                .collect::<String>()
        })
        .collect()
}

fn export_for_external_office(source: &[u8], edited: &[u8], malformed: &[u8]) {
    let Some(directory) = std::env::var_os("TIANGONG_OFFICE_SAMPLE_DIR") else {
        return;
    };
    let directory = PathBuf::from(directory);
    fs::create_dir_all(&directory).unwrap();
    for (name, contents) in [
        (RICH_SOURCE_FILE, source),
        (RICH_EDITED_FILE, edited),
        (MALFORMED_FILE, malformed),
    ] {
        let path = directory.join(name);
        fs::write(&path, contents).unwrap();
        println!("wrote {} ({})", path.display(), sha256_hex(contents));
    }
    println!(
        "manual Office acceptance can now use the files in {}",
        directory.display()
    );
}

#[test]
fn rich_sample_edit_preserves_xml_structure_and_non_main_parts() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join(RICH_SOURCE_FILE);
    let edited_path = directory.path().join(RICH_EDITED_FILE);
    let malformed_path = directory.path().join(MALFORMED_FILE);

    let source_package = rich_docx();
    let malformed_package = malformed_docx();
    assert_eq!(
        source_package,
        rich_docx(),
        "the rich sample generator must be deterministic"
    );
    assert_eq!(
        malformed_package,
        malformed_docx(),
        "the malformed sample generator must be deterministic"
    );
    fs::write(&source_path, &source_package).unwrap();
    fs::write(&malformed_path, &malformed_package).unwrap();

    let source_entries = read_entries(&source_package);
    assert_eq!(
        source_entries.len(),
        10,
        "the rich sample should contain the main document plus nine other parts"
    );
    let source_names = source_entries
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    for required in [
        "word/styles.xml",
        "word/settings.xml",
        "word/fontTable.xml",
        "word/media/image1.png",
        "docProps/core.xml",
        "docProps/app.xml",
    ] {
        assert!(
            source_names.contains(&required),
            "the rich sample is missing {required}"
        );
    }

    let source_main = main_xml(&source_entries);
    let source_document = well_formed_main(&source_main);
    let source_counts = structure_counts(&source_document);
    assert_eq!(source_counts["paragraphs"], 10);
    assert_eq!(source_counts["tables"], 1);
    assert_eq!(source_counts["tableRows"], 2);
    assert_eq!(source_counts["tableCells"], 4);
    assert_eq!(source_counts["drawings"], 1);
    assert_eq!(source_counts["blips"], 1);
    assert_eq!(source_counts["fieldChars"], 3);
    assert_eq!(source_counts["fieldInstructions"], 1);
    assert_eq!(source_counts["trackedInsertions"], 1);
    assert_eq!(source_counts["headingStyles"], 1);
    assert_eq!(source_counts["boldRuns"], 4);

    let mut imported = import_docx_file(&source_path).unwrap();
    assert_eq!(imported.source_path(), Some(source_path.as_path()));
    // The four cell paragraphs of the 2x2 table sit between the body paragraph
    // and the final paragraph, in document order.
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            HEADING_TEXT,
            ORIGINAL_PARAGRAPH,
            TABLE_TEXTS[0],
            TABLE_TEXTS[1],
            TABLE_TEXTS[2],
            TABLE_TEXTS[3],
            FINAL_TEXT
        ]
    );
    let warnings = imported
        .warnings()
        .iter()
        .map(tiangong_docx::FidelityWarning::message)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        warnings.contains("drawing or embedded object"),
        "{warnings}"
    );
    assert!(warnings.contains("a field"), "{warnings}");
    assert!(warnings.contains("tracked revision"), "{warnings}");

    let mut editor = Editor::new(imported.document().clone());
    let outcome = editor
        .replace(
            TextRange::new(TextPosition::new(1, 3), TextPosition::new(1, 7)),
            EDITED_FRAGMENT,
        )
        .unwrap();
    assert!(outcome.changed());
    imported.replace_document(editor.into_document());
    imported.write_fidelity_copy_file(&edited_path).unwrap();
    assert_eq!(
        fs::read(&source_path).unwrap(),
        source_package,
        "the source package must not be modified"
    );

    let edited_package = fs::read(&edited_path).unwrap();
    let edited_entries = read_entries(&edited_package);
    let edited_main = main_xml(&edited_entries);

    // (a) Strict XML well-formedness, independent of the crate's own parser.
    let edited_document = well_formed_main(&edited_main);
    assert_eq!(
        edited_main,
        source_main.replace(ORIGINAL_FRAGMENT, EDITED_FRAGMENT),
        "fidelity save must change only the edited text node"
    );

    // (b) The output imports again with the expected editable paragraphs.
    let reopened = import_docx_file(&edited_path).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            HEADING_TEXT,
            EDITED_PARAGRAPH,
            TABLE_TEXTS[0],
            TABLE_TEXTS[1],
            TABLE_TEXTS[2],
            TABLE_TEXTS[3],
            FINAL_TEXT
        ]
    );
    let reopened_warnings = reopened
        .warnings()
        .iter()
        .map(tiangong_docx::FidelityWarning::message)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        reopened_warnings.contains("drawing or embedded object"),
        "{reopened_warnings}"
    );
    assert!(reopened_warnings.contains("a field"), "{reopened_warnings}");
    assert!(
        reopened_warnings.contains("tracked revision"),
        "{reopened_warnings}"
    );

    // (c) Edited text is present and the original text is gone.
    assert!(edited_main.contains(EDITED_FRAGMENT), "{edited_main}");
    assert!(!edited_main.contains(ORIGINAL_PARAGRAPH), "{edited_main}");
    assert!(!edited_main.contains(ORIGINAL_FRAGMENT), "{edited_main}");
    assert!(
        edited_main
            .contains(r#"<w:rPr><w:b/><w:color w:val="C00000"/></w:rPr><w:t>已经修改后</w:t>"#),
        "the edited run lost its bold formatting: {edited_main}"
    );

    // (d) Tables, drawings and fields survive with identical counts and text.
    let edited_counts = structure_counts(&edited_document);
    assert_eq!(edited_counts, source_counts);
    for text in TABLE_TEXTS {
        assert!(edited_main.contains(text), "missing table text {text}");
    }
    assert!(edited_main.contains(FIELD_INSTRUCTION), "{edited_main}");
    assert!(edited_main.contains(REVISION_TEXT), "{edited_main}");

    // (e) Every non-main part is byte-identical.
    let edited_names = edited_entries
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(source_names, edited_names);
    let mut compared_parts = 0;
    for (name, contents) in &source_entries {
        if name == MAIN_PART {
            continue;
        }
        assert_eq!(
            sha256_hex(entry(&edited_entries, name)),
            sha256_hex(contents),
            "part {name} changed during fidelity save"
        );
        compared_parts += 1;
    }
    assert_eq!(
        compared_parts, 9,
        "the rich sample should contain nine non-main parts"
    );
    assert_ne!(
        sha256_hex(entry(&edited_entries, MAIN_PART)),
        sha256_hex(entry(&source_entries, MAIN_PART))
    );

    export_for_external_office(&source_package, &edited_package, &malformed_package);
}

#[test]
fn malformed_sample_is_rejected_and_writes_no_output() {
    let directory = tempfile::tempdir().unwrap();
    let malformed_path = directory.path().join(MALFORMED_FILE);
    let output_path = directory.path().join("malformed-output.docx");
    let malformed_package = malformed_docx();
    fs::write(&malformed_path, &malformed_package).unwrap();

    {
        let mut archive = ZipArchive::new(Cursor::new(malformed_package.clone())).unwrap();
        assert!(
            archive.by_name(MAIN_PART).is_ok(),
            "the malformed sample must remain a readable ZIP package"
        );
    }

    let error = import_docx_file(&malformed_path).unwrap_err();
    match &error {
        DocxError::InvalidPackage { part, reason } => {
            assert_eq!(part, MAIN_PART);
            assert!(reason.contains("incomplete"), "{reason}");
        }
        other => panic!("unexpected error for the malformed sample: {other:?}"),
    }
    assert!(!output_path.exists());
    assert_eq!(fs::read(&malformed_path).unwrap(), malformed_package);
}

#[test]
fn sample_png_is_a_deterministic_32x32_rgba_image() {
    let png = sample_png();
    assert_eq!(png, sample_png());
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    assert_eq!(&png[12..16], b"IHDR");
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 32);
    assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 32);
    assert_eq!(png[24], 8);
    assert_eq!(png[25], 6);
    assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
}
