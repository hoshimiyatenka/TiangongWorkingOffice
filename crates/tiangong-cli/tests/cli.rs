// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! End-to-end tests of the `tiangong` command surface.
//!
//! Every test calls [`tiangong_cli::run`] directly — the binary is a thin
//! wrapper over it — and asserts on the captured standard output, standard error
//! and exit code. The fixtures are real packages: DOCX files are produced by the
//! crate's own writer, and XLSX/PPTX packages are assembled here byte by byte
//! with the `zip` dev-dependency, because the package builders of the format
//! crates are private to their own test binaries.

use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use tiangong_cli::CommandOutcome;
use tiangong_docx::{Document, Paragraph, TextRun, import_docx_file, write_new_docx_file};
use tiangong_pptx::{Shape, import_pptx_file};
use tiangong_xlsx::import_xlsx_file;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const WORD_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const SHEET_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const SLIDE_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const SHEET_PART: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const SLIDE_PART: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
const OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const WORKSHEET_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
const SLIDE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
const PACKAGE_RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const SHEET_NAMESPACE: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const DRAWING_NAMESPACE: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PRESENTATION_NAMESPACE: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const OFFICE_RELATIONSHIP_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WORD_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Runs one invocation with the arguments and returns the captured outcome.
fn run(args: &[&str]) -> CommandOutcome {
    let args = args
        .iter()
        .map(|argument| (*argument).to_owned())
        .collect::<Vec<_>>();
    tiangong_cli::run(&args)
}

/// Returns the path of a file, as the string the command line takes.
fn command_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Builds a DOCX with one paragraph per text through the crate's own writer.
fn write_docx(directory: &Path, name: &str, texts: &[&str]) -> PathBuf {
    let paragraphs = texts
        .iter()
        .map(|text| Paragraph::from_runs([TextRun::new(*text)]))
        .collect::<Vec<_>>();
    let document = Document::from_paragraphs(paragraphs);
    let path = directory.join(name);
    write_new_docx_file(&document, &path).expect("the DOCX is written");
    path
}

/// Returns the paragraph texts of an imported DOCX.
fn docx_texts(path: &Path) -> Vec<String> {
    let imported = import_docx_file(path).expect("the DOCX imports");
    imported
        .document()
        .paragraphs()
        .iter()
        .map(|paragraph| {
            paragraph
                .runs()
                .iter()
                .map(TextRun::text)
                .collect::<String>()
        })
        .collect()
}

/// Returns one cell's displayed value, or an empty string when it is empty.
fn xlsx_cell_text(path: &Path, sheet: &str, row: u32, column: u32) -> String {
    let workbook = import_xlsx_file(path).expect("the XLSX imports");
    let worksheet = workbook
        .workbook()
        .sheet_by_name(sheet)
        .expect("the sheet is named")
        .worksheet()
        .expect("the sheet is a grid");
    worksheet
        .cell(row, column)
        .map_or_else(String::new, |cell| cell.value().to_string())
}

/// Returns the text of every shape of an imported PPTX, depth-first.
fn pptx_shape_texts(path: &Path) -> Vec<String> {
    let imported = import_pptx_file(path).expect("the PPTX imports");
    let mut texts = Vec::new();
    for slide in imported.presentation().slides() {
        collect_shape_texts(slide.shapes(), &mut texts);
    }
    texts
}

/// Appends the non-empty paragraphs of these shapes, descending into groups.
fn collect_shape_texts(shapes: &[Shape], texts: &mut Vec<String>) {
    for shape in shapes {
        if let Some(body) = shape.text_body() {
            for paragraph in body.paragraphs() {
                let text = paragraph.text();
                if !text.is_empty() {
                    texts.push(text);
                }
            }
        }
        if let Shape::Group(group) = shape {
            collect_shape_texts(group.children(), texts);
        }
    }
}

fn zip_package(parts: &[(String, String)]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, contents) in parts {
        archive
            .start_file(name.as_str(), options)
            .expect("the entry name is usable");
        archive
            .write_all(contents.as_bytes())
            .expect("the entry is written to memory");
    }
    archive
        .finish()
        .expect("the in-memory archive is finished")
        .into_inner()
}

fn content_types(overrides: &[(&str, &str)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#
    );
    for (part, content_type) in overrides {
        xml.push_str(&format!(
            r#"<Override PartName="/{part}" ContentType="{content_type}"/>"#
        ));
    }
    xml.push_str("</Types>");
    xml
}

fn root_relationships(target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT}" Target="{target}"/></Relationships>"#
    )
}

fn relationships(items: &[(&str, &str, &str)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS}">"#
    );
    for (id, relationship_type, target) in items {
        xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{relationship_type}" Target="{target}"/>"#
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

/// Builds a one-sheet XLSX whose sheet is named `Data` with two cells.
fn xlsx_bytes() -> Vec<u8> {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{SHEET_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
    let workbook_relationships =
        relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{SHEET_NAMESPACE}"><dimension ref="A1:B1"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>name</t></is></c><c r="B1"><v>42</v></c></row></sheetData></worksheet>"#
    );
    zip_package(&[
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[
                ("xl/workbook.xml", SHEET_MAIN),
                ("xl/worksheets/sheet1.xml", SHEET_PART),
            ]),
        ),
        (
            "_rels/.rels".to_owned(),
            root_relationships("xl/workbook.xml"),
        ),
        ("xl/workbook.xml".to_owned(), workbook),
        (
            "xl/_rels/workbook.xml.rels".to_owned(),
            workbook_relationships,
        ),
        ("xl/worksheets/sheet1.xml".to_owned(), sheet),
    ])
}

/// Builds a one-slide PPTX whose slide has one text shape.
fn pptx_bytes() -> Vec<u8> {
    let presentation = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    );
    let presentation_relationships =
        relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]);
    let slide = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Deck title</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
    );
    zip_package(&[
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[
                ("ppt/presentation.xml", SLIDE_MAIN),
                ("ppt/slides/slide1.xml", SLIDE_PART),
            ]),
        ),
        (
            "_rels/.rels".to_owned(),
            root_relationships("ppt/presentation.xml"),
        ),
        ("ppt/presentation.xml".to_owned(), presentation),
        (
            "ppt/_rels/presentation.xml.rels".to_owned(),
            presentation_relationships,
        ),
        ("ppt/slides/slide1.xml".to_owned(), slide),
    ])
}

fn write_bytes(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, bytes).expect("the test file is written");
    path
}

/// Builds a DOCX package whose body is the given WordprocessingML.
fn word_bytes_with(body: &str) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{WORD_NAMESPACE}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    zip_package(&[
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[("word/document.xml", WORD_MAIN)]),
        ),
        (
            "_rels/.rels".to_owned(),
            root_relationships("word/document.xml"),
        ),
        ("word/document.xml".to_owned(), document),
    ])
}

/// Returns one part of a package as text, read with an independent ZIP reader.
fn part_text(path: &Path, part: &str) -> String {
    let file = fs::File::open(path).expect("the package is readable");
    let mut archive = zip::ZipArchive::new(file).expect("the package is a ZIP archive");
    let mut entry = archive.by_name(part).expect("the part exists");
    let mut text = String::new();
    std::io::Read::read_to_string(&mut entry, &mut text).expect("the part is valid UTF-8");
    text
}

// ---------------------------------------------------------------------------
// Global behaviour
// ---------------------------------------------------------------------------

#[test]
fn help_lists_every_subcommand_and_exits_zero() {
    let outcome = run(&["--help"]);
    assert_eq!(outcome.exit_code(), 0);
    for command in [
        "inspect",
        "verify",
        "hash",
        "export",
        "replace",
        "benchmark",
        "validate",
        "import",
    ] {
        assert!(
            outcome.stdout().contains(&format!(" {command} ")),
            "help lists `{command}`:\n{}",
            outcome.stdout()
        );
    }
    assert!(outcome.stdout().contains("exit codes"));
    assert!(outcome.stderr().is_empty());
}

#[test]
fn version_prints_the_crate_version() {
    let outcome = run(&["--version"]);
    assert_eq!(outcome.exit_code(), 0);
    assert_eq!(
        outcome.stdout().trim_end(),
        format!("tiangong {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn unknown_subcommand_is_a_usage_error() {
    let outcome = run(&["frobnicate"]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(outcome.stdout().is_empty());
    assert!(outcome.stderr().contains("unknown subcommand `frobnicate`"));
    assert!(outcome.stderr().contains("usage: tiangong"));
}

#[test]
fn no_subcommand_is_a_usage_error() {
    let outcome = run(&[]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(outcome.stderr().contains("no subcommand given"));
}

#[test]
fn missing_and_extra_arguments_are_usage_errors() {
    let outcome = run(&["inspect"]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(
        outcome
            .stderr()
            .contains("expected at least 1 argument(s), got 0")
    );

    let outcome = run(&["validate", "a.docx", "b.docx"]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(outcome.stderr().contains("expected 1 argument(s), got 2"));

    let outcome = run(&["validate", "a.docx", "--verbose"]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(
        outcome
            .stderr()
            .contains("unknown flag `--verbose` for `validate`")
    );
}

#[test]
fn subcommand_help_is_available() {
    let outcome = run(&["hash", "--help"]);
    assert_eq!(outcome.exit_code(), 0);
    assert!(outcome.stdout().contains("usage: tiangong <command>"));
}

// ---------------------------------------------------------------------------
// inspect
// ---------------------------------------------------------------------------

#[test]
fn inspect_summarises_each_format_and_continues_after_a_bad_file() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(directory.path(), "report.docx", &["one", "two"]);
    let xlsx = write_bytes(directory.path(), "budget.xlsx", &xlsx_bytes());
    let pptx = write_bytes(directory.path(), "deck.pptx", &pptx_bytes());
    let corrupt = write_bytes(directory.path(), "broken.docx", b"not a package at all");

    let outcome = run(&[
        "inspect",
        &command_path(&docx),
        &command_path(&xlsx),
        &command_path(&pptx),
        &command_path(&corrupt),
    ]);

    assert_eq!(outcome.exit_code(), 1, "stderr:\n{}", outcome.stderr());
    let stdout = outcome.stdout();
    assert!(stdout.contains("== "));
    assert!(stdout.contains("docx: paragraphs=2 (body=2"), "{stdout}");
    assert!(
        stdout.contains("plain-body-paragraphs: editable"),
        "{stdout}"
    );
    assert!(stdout.contains("xlsx: sheets=1"), "{stdout}");
    assert!(stdout.contains("sheet 1: name=\"Data\""), "{stdout}");
    assert!(stdout.contains("cells=2"), "{stdout}");
    assert!(stdout.contains("pptx: slides=1"), "{stdout}");
    assert!(stdout.contains("12192000x6858000"), "{stdout}");
    assert!(stdout.contains("shapes=1 (text=1"), "{stdout}");
    assert!(stdout.contains("format detection failed"), "{stdout}");
    assert!(stdout.contains("4 file(s): 3 ok, 1 failed"), "{stdout}");
}

// ---------------------------------------------------------------------------
// verify
// ---------------------------------------------------------------------------

#[test]
fn verify_passes_good_files_and_fails_a_corrupt_one_without_modifying_files() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(directory.path(), "report.docx", &["text"]);
    let corrupt = write_bytes(
        directory.path(),
        "broken.xlsx",
        b"PK\x03\x04 but not really",
    );
    let before = fs::read(&docx).expect("the fixture is readable");

    let outcome = run(&["verify", &command_path(&docx), &command_path(&corrupt)]);

    assert_eq!(outcome.exit_code(), 1);
    let stdout = outcome.stdout();
    assert!(stdout.contains("PASS "), "{stdout}");
    assert!(stdout.contains("FAIL "), "{stdout}");
    assert!(stdout.contains("2 file(s): 1 passed, 1 failed"), "{stdout}");
    assert_eq!(
        fs::read(&docx).expect("the fixture is readable"),
        before,
        "verify must not modify the document"
    );
}

// ---------------------------------------------------------------------------
// hash
// ---------------------------------------------------------------------------

#[test]
fn hash_is_deterministic_for_the_whole_file_and_per_part() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(directory.path(), "report.docx", &["hash me"]);
    let path = command_path(&docx);

    let whole = run(&["hash", &path]);
    assert_eq!(whole.exit_code(), 0);
    assert!(whole.stdout().contains("fnv1a64:"), "{}", whole.stdout());
    let repeated = run(&["hash", &path]);
    assert_eq!(whole.stdout(), repeated.stdout());

    let part = run(&["hash", &path, "--part", "word/document.xml"]);
    assert_eq!(part.exit_code(), 0, "stderr:\n{}", part.stderr());
    assert!(
        part.stdout().contains("part  fnv1a64:"),
        "{}",
        part.stdout()
    );
    assert!(
        part.stdout().contains("word/document.xml"),
        "{}",
        part.stdout()
    );
    assert!(part.stdout().contains("deflated"), "{}", part.stdout());
    let repeated = run(&["hash", &path, "--part", "word/document.xml"]);
    assert_eq!(part.stdout(), repeated.stdout());

    let missing = run(&["hash", &path, "--part", "word/styles.xml"]);
    assert_eq!(missing.exit_code(), 1);
    assert!(missing.stdout().contains("is not in the package"));
    assert!(missing.stdout().contains("[Content_Types].xml"));
}

#[test]
fn hash_differs_for_different_content() {
    let directory = TempDir::new().expect("a temporary directory");
    let first = write_docx(directory.path(), "first.docx", &["alpha"]);
    let second = write_docx(directory.path(), "second.docx", &["beta"]);

    let first = run(&["hash", &command_path(&first)]);
    let second = run(&["hash", &command_path(&second)]);
    assert_eq!(first.exit_code(), 0);
    assert_eq!(second.exit_code(), 0);
    assert_ne!(first.stdout(), second.stdout());

    let parts_first = run(&[
        "hash",
        &command_path(&directory.path().join("first.docx")),
        "--part",
        "word/document.xml",
    ]);
    let parts_second = run(&[
        "hash",
        &command_path(&directory.path().join("second.docx")),
        "--part",
        "word/document.xml",
    ]);
    assert_ne!(parts_first.stdout(), parts_second.stdout());
}

#[test]
fn hash_of_a_missing_file_fails() {
    let directory = TempDir::new().expect("a temporary directory");
    let missing = directory.path().join("absent.docx");
    let outcome = run(&["hash", &command_path(&missing)]);
    assert_eq!(outcome.exit_code(), 1);
    assert!(outcome.stderr().contains("cannot read"));
}

// ---------------------------------------------------------------------------
// export
// ---------------------------------------------------------------------------

#[test]
fn export_writes_a_fidelity_copy_for_every_family() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(
        directory.path(),
        "report.docx",
        &["first paragraph", "second"],
    );
    let fidelity = directory.path().join("fidelity.docx");
    let body_only = directory.path().join("body.docx");

    let outcome = run(&["export", &command_path(&docx), &command_path(&fidelity)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(outcome.stdout().contains("fidelity copy"));
    assert_eq!(docx_texts(&fidelity), ["first paragraph", "second"]);

    let outcome = run(&[
        "export",
        &command_path(&docx),
        &command_path(&body_only),
        "--new-docx",
    ]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(outcome.stdout().contains("body-only new DOCX"));
    assert_eq!(docx_texts(&body_only), ["first paragraph", "second"]);

    // XLSX: a fidelity copy that re-imports with the same cell text and leaves
    // the workbook part untouched.
    let xlsx = write_bytes(directory.path(), "budget.xlsx", &xlsx_bytes());
    let xlsx_out = directory.path().join("budget-out.xlsx");
    let outcome = run(&["export", &command_path(&xlsx), &command_path(&xlsx_out)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(outcome.stdout().contains("fidelity copy"));
    assert_eq!(xlsx_cell_text(&xlsx_out, "Data", 0, 0), "name");
    assert_eq!(xlsx_cell_text(&xlsx_out, "Data", 0, 1), "42");
    assert_eq!(
        part_text(&xlsx_out, "xl/workbook.xml"),
        part_text(&xlsx, "xl/workbook.xml"),
        "an unedited part is copied unchanged"
    );

    // PPTX: a fidelity copy that re-imports with the same slide text and leaves
    // the presentation part untouched.
    let pptx = write_bytes(directory.path(), "deck.pptx", &pptx_bytes());
    let pptx_out = directory.path().join("deck-out.pptx");
    let outcome = run(&["export", &command_path(&pptx), &command_path(&pptx_out)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(outcome.stdout().contains("fidelity copy"));
    assert_eq!(pptx_shape_texts(&pptx_out), ["Deck title"]);
    assert_eq!(
        part_text(&pptx_out, "ppt/presentation.xml"),
        part_text(&pptx, "ppt/presentation.xml"),
        "an unedited part is copied unchanged"
    );
}

#[test]
fn export_failures_create_nothing_and_new_docx_is_a_usage_error_for_other_families() {
    let directory = TempDir::new().expect("a temporary directory");
    let xlsx = write_bytes(directory.path(), "budget.xlsx", &xlsx_bytes());
    let pptx = write_bytes(directory.path(), "deck.pptx", &pptx_bytes());

    // A missing destination directory fails without creating anything.
    let missing = directory.path().join("missing");
    let target = missing.join("out.xlsx");
    let outcome = run(&["export", &command_path(&xlsx), &command_path(&target)]);
    assert_eq!(outcome.exit_code(), 1);
    assert!(!missing.exists(), "no output may be created");
    assert!(
        outcome.stderr().contains("cannot write"),
        "{}",
        outcome.stderr()
    );

    // `--new-docx` names a DOCX package, so a workbook or deck input is a usage
    // error before a writer is reached.
    for input in [&xlsx, &pptx] {
        let output = directory.path().join("never.docx");
        let outcome = run(&[
            "export",
            &command_path(input),
            &command_path(&output),
            "--new-docx",
        ]);
        assert_eq!(outcome.exit_code(), 2);
        assert!(
            outcome.stderr().contains("--new-docx"),
            "{}",
            outcome.stderr()
        );
        assert!(!output.exists(), "no output may be created");
    }

    // A legacy binary input fails clearly and creates nothing.
    let legacy = write_bytes(directory.path(), "old.xls", b"not a package");
    let output = directory.path().join("legacy.xlsx");
    let outcome = run(&["export", &command_path(&legacy), &command_path(&output)]);
    assert_eq!(outcome.exit_code(), 1);
    assert!(
        outcome.stderr().contains("cannot open"),
        "{}",
        outcome.stderr()
    );
    assert!(!output.exists(), "no output may be created");
}

// ---------------------------------------------------------------------------
// replace
// ---------------------------------------------------------------------------

#[test]
fn replace_rewrites_every_occurrence_and_keeps_paragraphs() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(
        directory.path(),
        "report.docx",
        &["Hello world", "say hello again"],
    );
    let output = directory.path().join("replaced.docx");

    let outcome = run(&[
        "replace",
        &command_path(&docx),
        &command_path(&output),
        "--find",
        "Hello",
        "--with",
        "Hi",
    ]);

    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(
        outcome
            .stdout()
            .contains("replacements: 1 in 1 paragraph(s)"),
        "{}",
        outcome.stdout()
    );
    assert_eq!(docx_texts(&output), ["Hi world", "say hello again"]);
    // The source is untouched: replace writes a new fidelity copy.
    assert_eq!(docx_texts(&docx), ["Hello world", "say hello again"]);
}

#[test]
fn replace_with_no_match_is_a_success_with_a_note() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(directory.path(), "report.docx", &["Hello world"]);
    let output = directory.path().join("replaced.docx");

    let outcome = run(&[
        "replace",
        &command_path(&docx),
        &command_path(&output),
        "--find",
        "Absent",
        "--with",
        "x",
    ]);

    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(
        outcome
            .stdout()
            .contains("replacements: 0 in 0 paragraph(s)")
    );
    assert!(outcome.stdout().contains("no occurrence"));
    assert_eq!(docx_texts(&output), ["Hello world"]);
}

#[test]
fn replace_across_two_runs_keeps_the_run_properties() {
    let directory = TempDir::new().expect("a temporary directory");
    let body = concat!(
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Hello </w:t></w:r>"#,
        r#"<w:r><w:t xml:space="preserve">world</w:t></w:r></w:p>"#
    );
    let docx = write_bytes(directory.path(), "runs.docx", &word_bytes_with(body));
    let output = directory.path().join("runs-out.docx");

    let outcome = run(&[
        "replace",
        &command_path(&docx),
        &command_path(&output),
        "--find",
        "Hello world",
        "--with",
        "Goodbye moon",
    ]);

    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(
        outcome
            .stdout()
            .contains("replacements: 1 in 1 paragraph(s)")
    );
    assert_eq!(docx_texts(&output), ["Goodbye moon"]);
    let xml = part_text(&output, "word/document.xml");
    assert!(
        xml.contains("<w:b/>"),
        "the bold run property survives: {xml}"
    );
    assert!(!xml.contains("Hello"), "the old text is gone: {xml}");
}

#[test]
fn replace_rejects_line_breaks_and_creates_nothing() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(directory.path(), "report.docx", &["Hello world"]);
    let output = directory.path().join("replaced.docx");

    let outcome = run(&[
        "replace",
        &command_path(&docx),
        &command_path(&output),
        "--find",
        "Hello",
        "--with",
        "Hi\nthere",
    ]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(outcome.stderr().contains("line break"));
    assert!(!output.exists());

    let outcome = run(&[
        "replace",
        &command_path(&docx),
        &command_path(&output),
        "--find=Hello",
    ]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(outcome.stderr().contains("missing required flag `--with`"));

    let outcome = run(&[
        "replace",
        &command_path(&docx),
        &command_path(&output),
        "--find=",
        "--with=x",
    ]);
    assert_eq!(outcome.exit_code(), 2);
    assert!(outcome.stderr().contains("must not be empty"));
}

// ---------------------------------------------------------------------------
// validate
// ---------------------------------------------------------------------------

#[test]
fn validate_round_trips_a_docx_and_fails_a_corrupt_file() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(directory.path(), "report.docx", &["round", "trip"]);

    let outcome = run(&["validate", &command_path(&docx)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(outcome.stdout().contains("import     PASS"));
    assert!(
        outcome.stdout().contains("round-trip PASS"),
        "{}",
        outcome.stdout()
    );
    assert!(outcome.stdout().contains("result     PASS"));

    let corrupt = write_bytes(directory.path(), "broken.docx", b"not a package");
    let outcome = run(&["validate", &command_path(&corrupt)]);
    assert_eq!(outcome.exit_code(), 1);
    assert!(outcome.stderr().contains("import of"));
}

#[test]
fn validate_round_trips_every_family() {
    let directory = TempDir::new().expect("a temporary directory");

    let xlsx = write_bytes(directory.path(), "budget.xlsx", &xlsx_bytes());
    let outcome = run(&["validate", &command_path(&xlsx)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(outcome.stdout().contains("import     PASS"));
    assert!(
        outcome.stdout().contains("sheet name(s) identical"),
        "{}",
        outcome.stdout()
    );
    assert!(outcome.stdout().contains("result     PASS"));

    let pptx = write_bytes(directory.path(), "deck.pptx", &pptx_bytes());
    let outcome = run(&["validate", &command_path(&pptx)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(
        outcome.stdout().contains("slide(s) identical"),
        "{}",
        outcome.stdout()
    );
    assert!(outcome.stdout().contains("result     PASS"));
}

// ---------------------------------------------------------------------------
// benchmark
// ---------------------------------------------------------------------------

#[test]
fn benchmark_prints_a_stable_shape_with_tiny_parameters() {
    let outcome = run(&[
        "benchmark",
        "--paragraphs",
        "2",
        "--bytes",
        "16",
        "--reps",
        "2",
    ]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    let stdout = outcome.stdout();
    for expected in [
        "paragraphs: 2",
        "bytes per paragraph: 16",
        "reps: 2",
        "operations per rep: 3",
        "insert",
        "replace",
        "delete",
        "logical_bytes=",
        "smoke benchmark",
    ] {
        assert!(stdout.contains(expected), "missing `{expected}`:\n{stdout}");
    }
    assert!(stdout.contains("n=2"), "{}", stdout);

    let invalid = run(&["benchmark", "--reps", "0"]);
    assert_eq!(invalid.exit_code(), 2);
    assert!(invalid.stderr().contains("must be between 1"));
}

// ---------------------------------------------------------------------------
// import
// ---------------------------------------------------------------------------

#[test]
fn import_dumps_docx_body_text_into_a_new_docx() {
    let directory = TempDir::new().expect("a temporary directory");
    let docx = write_docx(directory.path(), "report.docx", &["first", "second"]);
    let output = directory.path().join("dump.docx");

    let outcome = run(&["import", &command_path(&docx), &command_path(&output)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    assert!(outcome.stdout().contains("DOCX body paragraphs"));
    assert_eq!(docx_texts(&output), ["first", "second"]);
}

#[test]
fn import_dumps_spreadsheet_cells_and_presentation_text_into_a_new_docx() {
    let directory = TempDir::new().expect("a temporary directory");
    let xlsx = write_bytes(directory.path(), "budget.xlsx", &xlsx_bytes());
    let pptx = write_bytes(directory.path(), "deck.pptx", &pptx_bytes());
    let xlsx_out = directory.path().join("budget.docx");
    let pptx_out = directory.path().join("deck.docx");

    let outcome = run(&["import", &command_path(&xlsx), &command_path(&xlsx_out)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    let texts = docx_texts(&xlsx_out);
    assert!(texts.contains(&"[Sheet] Data".to_owned()), "{texts:?}");
    assert!(texts.contains(&"Data!A1: name".to_owned()), "{texts:?}");
    assert!(texts.contains(&"Data!B1: 42".to_owned()), "{texts:?}");

    let outcome = run(&["import", &command_path(&pptx), &command_path(&pptx_out)]);
    assert_eq!(outcome.exit_code(), 0, "stderr:\n{}", outcome.stderr());
    let texts = docx_texts(&pptx_out);
    assert!(texts.contains(&"[Slide 1]".to_owned()), "{texts:?}");
    assert!(texts.contains(&"Deck title".to_owned()), "{texts:?}");
}

#[test]
fn import_of_a_legacy_or_unknown_file_fails_and_creates_nothing() {
    let directory = TempDir::new().expect("a temporary directory");
    let legacy = write_bytes(directory.path(), "old.doc", b"\xd0\xcf\x11\xe0legacy");
    let output = directory.path().join("out.docx");

    let outcome = run(&["import", &command_path(&legacy), &command_path(&output)]);
    assert_eq!(outcome.exit_code(), 1);
    assert!(outcome.stderr().contains("cannot open"));
    assert!(!output.exists());

    let unknown = write_bytes(directory.path(), "notes.txt", b"plain text");
    let outcome = run(&["import", &command_path(&unknown), &command_path(&output)]);
    assert_eq!(outcome.exit_code(), 1);
    assert!(!output.exists());
}
