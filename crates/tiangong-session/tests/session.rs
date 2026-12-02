// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Synthetic-package tests for format detection and document sessions.
//!
//! The packages are built here, byte by byte, because the package builders of
//! the format crates are private to their own test binaries. Each builder creates
//! the minimum a real package has: `[Content_Types].xml`, `_rels/.rels` and one
//! main part.

use std::error::Error;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::TempDir;
use tiangong_docx::{Document, EditCommand, TextPosition};
use tiangong_pptx::{Shape, import_pptx};
use tiangong_session::{
    AutoSaveHook, AutosaveDecision, AutosaveOutcome, AutosavePolicy, DetectedFormat,
    DocumentFormat, DocumentState, FormatDetectError, FormatError, FormatEvidence, LockProbe,
    RecentFiles, Session, SessionDocument, SessionError, detect_format, detect_format_bytes,
    probe_writable,
};
use tiangong_xlsx::CellInput;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const WORD_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const WORD_MACRO_MAIN: &str = "application/vnd.ms-word.document.macroEnabled.main+xml";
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
const WORD_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const SHEET_NAMESPACE: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const DRAWING_NAMESPACE: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PRESENTATION_NAMESPACE: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const OFFICE_RELATIONSHIP_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

// ---------------------------------------------------------------------------
// Package builders
// ---------------------------------------------------------------------------

fn zip(parts: &[(String, String)]) -> Vec<u8> {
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

fn word_package(paragraphs: &[&str]) -> Vec<u8> {
    word_package_with(WORD_MAIN, &word_body(paragraphs))
}

fn word_body(paragraphs: &[&str]) -> String {
    let body: String = paragraphs
        .iter()
        .map(|text| format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{WORD_NAMESPACE}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    )
}

fn word_package_with(main_content_type: &str, document_xml: &str) -> Vec<u8> {
    zip(&[
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[("word/document.xml", main_content_type)]),
        ),
        (
            "_rels/.rels".to_owned(),
            root_relationships("word/document.xml"),
        ),
        ("word/document.xml".to_owned(), document_xml.to_owned()),
    ])
}

fn sheet_package(text: &str) -> Vec<u8> {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{SHEET_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
    let workbook_relationships =
        relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]);
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{SHEET_NAMESPACE}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>{text}</t></is></c></row></sheetData></worksheet>"#
    );
    zip(&[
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

fn deck_package() -> Vec<u8> {
    let presentation = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    );
    let presentation_relationships =
        relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]);
    let slide = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Title 1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Deck title</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
    );
    zip(&[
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

// ---------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------

fn write_file(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, bytes).expect("the test file is written");
    path
}

/// Returns the text of every paragraph of a session's word document.
fn paragraph_texts(document: &Document) -> Vec<String> {
    document
        .paragraphs()
        .iter()
        .map(|paragraph| {
            paragraph
                .runs()
                .iter()
                .map(|run| run.text())
                .collect::<String>()
        })
        .collect()
}

/// Returns the paragraph texts of an open word session.
fn word_texts(session: &Session) -> Vec<String> {
    paragraph_texts(
        session
            .as_word()
            .expect("the session holds a word document")
            .document(),
    )
}

/// Returns one cell's displayed value, or an empty string when it is empty.
fn cell_text(session: &Session, sheet: &str, row: u32, column: u32) -> String {
    let worksheet = session
        .as_spreadsheet()
        .expect("the session holds a workbook")
        .workbook()
        .sheet_by_name(sheet)
        .expect("the sheet is named")
        .worksheet()
        .expect("the sheet is a grid");
    worksheet
        .cell(row, column)
        .map_or_else(String::new, |cell| cell.value().to_string())
}

/// Returns the shape text of an open presentation as its next save would write
/// it, read back from the built package.
///
/// The editor keeps the edited slides as patched XML next to the untouched
/// import, so the import's model describes the file the session opened, not the
/// in-memory edits. Re-importing the built package is the public way to read
/// what a save would produce.
fn shape_texts(session: &Session) -> Vec<String> {
    let package = session
        .as_presentation()
        .expect("the session holds a presentation")
        .package()
        .expect("the edited package builds");
    let imported = import_pptx(Cursor::new(package)).expect("the built package re-imports");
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

/// Appends text to the first paragraph of an open word session and commits it.
fn append_and_commit(session: &mut Session, at: usize, text: &str) -> bool {
    let mut editor = session
        .word_editor()
        .expect("the session is a word session");
    let outcome = editor
        .apply_batch([EditCommand::Insert {
            at: TextPosition::new(0, at),
            text: text.to_owned(),
        }])
        .expect("the insert is inside the document");
    assert!(outcome.changed(), "the insert changes the text");
    session.commit_word_editor(editor)
}

fn detected_format(path: &Path) -> DetectedFormat {
    detect_format(path).expect("the format is detected")
}

// ---------------------------------------------------------------------------
// Format detection
// ---------------------------------------------------------------------------

#[test]
fn extension_and_content_agree_for_each_family() {
    let directory = TempDir::new().expect("a temporary directory");
    let word = write_file(directory.path(), "report.docx", &word_package(&["text"]));
    let sheet = write_file(directory.path(), "budget.xlsx", &sheet_package("42"));
    let deck = write_file(directory.path(), "talk.pptx", &deck_package());

    for (path, expected) in [
        (&word, DocumentFormat::Word),
        (&sheet, DocumentFormat::Spreadsheet),
        (&deck, DocumentFormat::Presentation),
    ] {
        let detected = detected_format(path);
        assert_eq!(detected.format(), expected);
        assert_eq!(detected.evidence(), &FormatEvidence::ExtensionAndContent);
        assert!(!detected.is_mismatch());
        assert_eq!(detected.evidence().extension(), None);
    }

    // The extension match is case-insensitive.
    let upper = write_file(directory.path(), "UPPER.DOCX", &word_package(&["text"]));
    assert_eq!(detected_format(&upper).format(), DocumentFormat::Word);

    assert!(DocumentFormat::Word.is_writable());
    assert!(DocumentFormat::Spreadsheet.is_writable());
    assert!(DocumentFormat::Presentation.is_writable());
    assert_eq!(DocumentFormat::Presentation.extension(), "pptx");
}

#[test]
fn content_overrides_a_mislabelled_extension() {
    let directory = TempDir::new().expect("a temporary directory");
    // A spreadsheet stored under a word-processing name.
    let mislabelled = write_file(directory.path(), "mislabelled.docx", &sheet_package("42"));

    let detected = detected_format(&mislabelled);
    assert_eq!(detected.format(), DocumentFormat::Spreadsheet);
    assert!(detected.is_mismatch());
    assert_eq!(
        detected.evidence(),
        &FormatEvidence::ContentOverridesExtension {
            extension: "docx".to_owned(),
            extension_format: DocumentFormat::Word,
        }
    );
    assert_eq!(detected.evidence().extension(), Some("docx"));
    assert_eq!(
        detected.evidence().extension_format(),
        Some(DocumentFormat::Word)
    );
    let message = detected.evidence().to_string();
    assert!(message.contains(".docx"), "{message}");

    let session = Session::open(&mislabelled).expect("the package opens");
    assert_eq!(session.format(), DocumentFormat::Spreadsheet);
    assert!(session.as_spreadsheet().is_some());
    let warnings = session.warnings();
    let first = warnings.first().expect("the mismatch is reported");
    assert_eq!(first.format(), DocumentFormat::Spreadsheet);
    assert!(first.message().contains("the file extension is .docx"));
    assert!(first.to_string().contains("spreadsheet"));

    // The reverse case: a word package under a spreadsheet name opens as a word
    // document and warns about the name, but an in-place save refuses to write a
    // DOCX package under that name. Save-as with a matching name is the remedy.
    let word_named_sheet = write_file(
        directory.path(),
        "words-in-a-sheet.xlsx",
        &word_package(&["Hello"]),
    );
    let mut reversed = Session::open(&word_named_sheet).expect("the word package opens");
    assert_eq!(reversed.format(), DocumentFormat::Word);
    let warning = reversed
        .warnings()
        .into_iter()
        .next()
        .expect("the mismatch is reported");
    assert!(warning.message().contains(".xlsx"), "{warning}");
    assert!(warning.message().contains("saving in place is refused"));
    assert!(matches!(
        reversed.save(),
        Err(SessionError::ExtensionMismatch { .. })
    ));
    assert_eq!(
        reversed.save_state(),
        &tiangong_session::SaveState::NotSaved,
        "a refused save is not a failed attempt"
    );
    let renamed = directory.path().join("recovered.docx");
    reversed
        .save_as(&renamed)
        .expect("save-as with a valid name");
    assert_eq!(reversed.path(), renamed.as_path());
    assert!(
        Session::open(&renamed)
            .expect("the renamed file opens")
            .as_word()
            .is_some()
    );

    // Bytes alone have no extension, so the content is all the evidence there is.
    let bytes = fs::read(&mislabelled).expect("the file is readable");
    let by_bytes = detect_format_bytes(&bytes).expect("the bytes are detected");
    assert_eq!(by_bytes.format(), DocumentFormat::Spreadsheet);
    assert_eq!(by_bytes.evidence(), &FormatEvidence::ContentOnly);
    assert_eq!(by_bytes.to_string(), "spreadsheet (content only)");
}

#[test]
fn legacy_extensions_are_refused_before_the_file_is_read() {
    let directory = TempDir::new().expect("a temporary directory");

    // The files do not exist: the extension alone decides, so no I/O error hides
    // the useful message.
    for (name, expected) in [
        ("old.doc", "binary Word 97-2003 document"),
        ("old.dot", "binary Word 97-2003 document"),
        ("old.xls", "binary Excel 97-2003 workbook"),
        ("old.ppt", "binary PowerPoint 97-2003 presentation"),
    ] {
        let path = directory.path().join(name);
        match detect_format(&path) {
            Err(FormatDetectError::LegacyFormat { format, extension }) => {
                assert_eq!(format.to_string(), expected);
                assert_eq!(extension, &name[name.len() - 3..]);
            }
            other => panic!("{name} must be a legacy format error, got {other:?}"),
        }
        match Session::open(&path) {
            Err(SessionError::Detect(FormatDetectError::LegacyFormat { .. })) => {}
            other => panic!("{name} must not open, got {other:?}"),
        }
    }

    // Extension first: a real file with unrecognizable bytes is still legacy.
    let legacy_bytes = write_file(directory.path(), "real.doc", b"not a package at all");
    assert!(matches!(
        detect_format(&legacy_bytes),
        Err(FormatDetectError::LegacyFormat { .. })
    ));
}

#[test]
fn plain_empty_and_broken_sources_are_reported_specifically() {
    let directory = TempDir::new().expect("a temporary directory");

    assert!(matches!(
        detect_format_bytes(b""),
        Err(FormatDetectError::EmptySource)
    ));
    assert!(matches!(
        detect_format_bytes(b"plain text, no ZIP signature"),
        Err(FormatDetectError::NotAnOoxmlPackage)
    ));

    let text = write_file(directory.path(), "notes.txt", b"hello");
    let error = detect_format(&text).expect_err("a text file is not a package");
    assert!(matches!(error, FormatDetectError::NotAnOoxmlPackage));
    assert!(error.to_string().contains("not a ZIP container"), "{error}");

    // A ZIP without package metadata reaches the importers and fails there.
    let empty_zip = zip(&[("readme.txt".to_owned(), "nothing".to_owned())]);
    let error = detect_format_bytes(&empty_zip).expect_err("the metadata is missing");
    assert!(matches!(error, FormatDetectError::CorruptPackage { .. }));
    assert!(error.to_string().contains("no OOXML package"), "{error}");

    // A package whose main part belongs to no known family.
    let unknown = zip(&[
        (
            "[Content_Types].xml".to_owned(),
            content_types(&[("word/document.xml", "application/vnd.example.thing+xml")]),
        ),
        (
            "_rels/.rels".to_owned(),
            root_relationships("word/document.xml"),
        ),
        ("word/document.xml".to_owned(), word_body(&["x"])),
    ]);
    match detect_format_bytes(&unknown) {
        Err(FormatDetectError::UnknownContentType { content_type }) => {
            assert_eq!(content_type, "application/vnd.example.thing+xml");
        }
        other => panic!("an unknown main content type must be reported, got {other:?}"),
    }

    let missing = directory.path().join("absent.docx");
    assert!(matches!(
        detect_format(&missing),
        Err(FormatDetectError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound
    ));
}

#[test]
fn detects_each_family_from_bytes_alone() {
    for (package, expected) in [
        (word_package(&["text"]), DocumentFormat::Word),
        (sheet_package("42"), DocumentFormat::Spreadsheet),
        (deck_package(), DocumentFormat::Presentation),
    ] {
        let detected = detect_format_bytes(&package).expect("the package is detected");
        assert_eq!(detected.format(), expected);
        assert_eq!(detected.evidence(), &FormatEvidence::ContentOnly);
    }

    // A macro-enabled word package is still the word family: whether the importer
    // accepts it is a separate question.
    let macro_package = word_package_with(WORD_MACRO_MAIN, &word_body(&["text"]));
    assert_eq!(
        detect_format_bytes(&macro_package)
            .expect("the family is detected")
            .format(),
        DocumentFormat::Word
    );
}

// ---------------------------------------------------------------------------
// Opening
// ---------------------------------------------------------------------------

#[test]
fn opens_each_family_and_exposes_typed_accessors() {
    let directory = TempDir::new().expect("a temporary directory");
    let word_path = write_file(directory.path(), "a.docx", &word_package(&["Hello"]));
    let sheet_path = write_file(directory.path(), "b.xlsx", &sheet_package("42"));
    let deck_path = write_file(directory.path(), "c.pptx", &deck_package());

    let word = Session::open(&word_path).expect("the word package opens");
    assert_eq!(word.format(), DocumentFormat::Word);
    assert_eq!(word.path(), word_path.as_path());
    assert!(word.as_word().is_some());
    assert!(word.as_spreadsheet().is_none());
    assert!(word.as_presentation().is_none());
    assert_eq!(word.state(), DocumentState::Clean);
    assert!(!word.is_modified());
    assert_eq!(word.save_state(), &tiangong_session::SaveState::NotSaved);
    assert_eq!(word.document().format(), DocumentFormat::Word);
    assert!(!word.detected().is_mismatch());
    assert!(word.word_editor().is_some());
    assert_eq!(word_texts(&word), vec!["Hello".to_owned()]);
    // The session owns the file identity; the wrapped import was made from the
    // bytes that detection already read.
    assert!(
        word.as_word()
            .expect("a word document")
            .source_path()
            .is_none()
    );

    let sheet = Session::open(&sheet_path).expect("the spreadsheet package opens");
    assert_eq!(sheet.format(), DocumentFormat::Spreadsheet);
    assert!(sheet.as_spreadsheet().is_some());
    assert!(sheet.as_word().is_none());
    assert!(sheet.word_editor().is_none());
    assert!(
        sheet
            .as_spreadsheet()
            .is_some_and(|workbook| { workbook.workbook().sheet_by_name("Data").is_some() })
    );

    let deck = Session::open(&deck_path).expect("the presentation package opens");
    assert_eq!(deck.format(), DocumentFormat::Presentation);
    assert!(deck.as_presentation().is_some());
    assert_eq!(
        deck.as_presentation()
            .expect("a presentation")
            .source()
            .presentation()
            .slides()
            .len(),
        1
    );

    // The document can be taken out of the session.
    let document = word.into_document();
    assert!(matches!(document, SessionDocument::Word(_)));
    let deck = deck.into_document().into_presentation();
    assert!(deck.is_some());
}

#[test]
fn a_failed_open_returns_an_error_and_writes_nothing() {
    let directory = TempDir::new().expect("a temporary directory");
    let broken = write_file(
        directory.path(),
        "broken.docx",
        &word_package_with(
            WORD_MAIN,
            &format!(r#"<w:document xmlns:w="{WORD_NAMESPACE}"><w:body>"#),
        ),
    );
    let before = fs::read(&broken).expect("the file is readable");

    let error = Session::open(&broken).expect_err("the document part is truncated");
    assert!(
        matches!(
            error,
            SessionError::Import {
                format: DocumentFormat::Word,
                ..
            }
        ),
        "{error:?}"
    );
    assert!(error.to_string().contains("importing"), "{error}");
    assert!(error.source().is_some(), "the importer error is the source");
    assert_eq!(fs::read(&broken).expect("the file is readable"), before);

    let macro_package = write_file(
        directory.path(),
        "macro.docm",
        &word_package_with(WORD_MACRO_MAIN, &word_body(&["text"])),
    );
    assert_eq!(
        detect_format(&macro_package)
            .expect("the family is detected")
            .format(),
        DocumentFormat::Word
    );
    match Session::open(&macro_package) {
        Err(SessionError::Import {
            format: DocumentFormat::Word,
            source: FormatError::Word(_),
        }) => {}
        other => panic!("a macro-enabled word package cannot be imported yet: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Word editing and saving
// ---------------------------------------------------------------------------

#[test]
fn word_session_edits_commits_saves_in_place_and_reopens() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(
        directory.path(),
        "edit.docx",
        &word_package(&["Hello", "Second"]),
    );

    let mut session = Session::open(&path).expect("the document opens");
    assert_eq!(session.state(), DocumentState::Clean);

    // An editor that is not committed leaves the session untouched.
    let mut editor = session.word_editor().expect("a word session");
    editor
        .insert(TextPosition::new(0, 5), " world")
        .expect("the caret is valid");
    assert_eq!(
        word_texts(&session),
        vec!["Hello".to_owned(), "Second".to_owned()]
    );
    assert_eq!(session.state(), DocumentState::Clean);

    assert!(session.commit_word_editor(editor));
    assert!(session.is_modified());
    assert_eq!(session.state(), DocumentState::Modified);
    assert_eq!(
        session.save_state(),
        &tiangong_session::SaveState::NotSaved,
        "an edit is not a save attempt"
    );
    assert_eq!(
        word_texts(&session),
        vec!["Hello world".to_owned(), "Second".to_owned()]
    );

    // Committing a document that did not change is not a modification.
    let unchanged = session.word_editor().expect("a word session");
    assert!(!session.commit_word_editor(unchanged));

    session.save().expect("the fidelity save succeeds");
    assert!(!session.is_modified());
    assert!(session.save_state().is_saved());
    assert!(session.save_state().saved_at().is_some());
    assert!(session.save_state().failure().is_none());

    let reopened = Session::open(&path).expect("the saved document reopens");
    assert_eq!(
        word_texts(&reopened),
        vec!["Hello world".to_owned(), "Second".to_owned()]
    );
    assert!(!reopened.is_modified());

    // A non-word session cannot be committed into.
    let sheet_path = write_file(directory.path(), "no-edit.xlsx", &sheet_package("42"));
    let sheet = Session::open(&sheet_path).expect("the sheet opens");
    let editor = sheet.word_editor();
    assert!(editor.is_none());
}

#[test]
fn word_save_as_adopts_the_path_and_refuses_a_foreign_extension() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "source.docx", &word_package(&["Hello"]));
    let mut session = Session::open(&path).expect("the document opens");
    assert!(append_and_commit(&mut session, 5, " again"));

    let target = directory.path().join("copy.docx");
    session.save_as(&target).expect("the copy is written");
    assert_eq!(session.path(), target.as_path());
    assert!(target.is_file());
    assert!(!session.is_modified());
    assert_eq!(
        word_texts(&Session::open(&target).expect("the copy opens")),
        vec!["Hello again".to_owned()]
    );
    // The original is unchanged because save_as never touches it.
    assert_eq!(
        word_texts(&Session::open(&path).expect("the original opens")),
        vec!["Hello".to_owned()]
    );

    // A destination that names another Office family is refused before any write.
    let foreign = directory.path().join("copy.xlsx");
    let error = session
        .save_as(&foreign)
        .expect_err("the extension is refused");
    match &error {
        SessionError::ExtensionMismatch {
            session: format,
            extension,
            ..
        } => {
            assert_eq!(*format, DocumentFormat::Word);
            assert_eq!(extension, "xlsx");
        }
        other => panic!("expected an extension mismatch, got {other:?}"),
    }
    assert!(error.to_string().contains("different format"), "{error}");
    assert!(!foreign.exists());
    assert_eq!(session.path(), target.as_path());

    // A legacy name is refused too.
    assert!(matches!(
        session.save_as(directory.path().join("copy.doc")),
        Err(SessionError::ExtensionMismatch { .. })
    ));

    // A path with no extension is the caller's business and is accepted.
    let bare = directory.path().join("scratch");
    session.save_as(&bare).expect("a bare name is accepted");
    assert!(bare.is_file());
}

#[test]
fn word_minimal_export_keeps_the_session_state() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "export.docx", &word_package(&["Body"]));
    let mut session = Session::open(&path).expect("the document opens");
    assert!(append_and_commit(&mut session, 4, " text"));
    assert!(session.is_modified());

    let target = directory.path().join("minimal.docx");
    session
        .save_as_new_docx(&target)
        .expect("the export is written");
    assert!(target.is_file());
    assert!(session.is_modified(), "a lossy export is not a save");
    assert_eq!(session.path(), path.as_path());
    assert_eq!(session.save_state(), &tiangong_session::SaveState::NotSaved);
    assert_eq!(
        word_texts(&Session::open(&target).expect("the export opens")),
        vec!["Body text".to_owned()]
    );
}

#[test]
fn a_failed_word_save_keeps_the_file_and_a_retry_succeeds() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "retry.docx", &word_package(&["Hello"]));
    let mut session = Session::open(&path).expect("the document opens");
    assert!(append_and_commit(&mut session, 5, " world"));

    // The destination directory does not exist, so the writer refuses before
    // creating anything.
    let missing_directory = directory.path().join("missing");
    let target = missing_directory.join("out.docx");
    let error = session
        .save_as(&target)
        .expect_err("the parent directory is missing");
    assert!(matches!(
        error,
        SessionError::Save {
            format: DocumentFormat::Word,
            ..
        }
    ));
    assert!(session.save_state().failure().is_some());
    assert!(session.is_modified(), "the edit stays in memory");
    assert_eq!(session.path(), path.as_path());
    assert!(!missing_directory.exists());

    // The source file is untouched.
    assert_eq!(
        word_texts(&Session::open(&path).expect("the original opens")),
        vec!["Hello".to_owned()]
    );

    // Once the cause is fixed, the same save succeeds.
    fs::create_dir(&missing_directory).expect("the directory is created");
    session.save_as(&target).expect("the retry succeeds");
    assert!(!session.is_modified());
    assert!(session.save_state().is_saved());
    assert_eq!(session.path(), target.as_path());
    assert_eq!(
        word_texts(&Session::open(&target).expect("the saved copy opens")),
        vec!["Hello world".to_owned()]
    );
}

// ---------------------------------------------------------------------------
// Spreadsheet and presentation editing
// ---------------------------------------------------------------------------

#[test]
fn spreadsheet_session_edits_saves_in_place_and_reopens() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "data.xlsx", &sheet_package("42"));

    let mut session = Session::open(&path).expect("the workbook opens");
    assert_eq!(session.state(), DocumentState::Clean);
    assert_eq!(cell_text(&session, "Data", 0, 0), "42");

    // The edit goes into the session's own workbook and is applied only when the
    // caller says so.
    session
        .as_spreadsheet_mut()
        .expect("a spreadsheet session")
        .sheet_mut("Data")
        .expect("the sheet is editable")
        .set_cell_a1("A1", CellInput::Text("edited".to_owned()))
        .expect("the cell accepts text");
    assert_eq!(cell_text(&session, "Data", 0, 0), "edited");
    assert!(
        !session.is_modified(),
        "an edit is not a modification by itself"
    );

    session.mark_modified();
    assert!(session.is_modified());
    assert_eq!(session.save_state(), &tiangong_session::SaveState::NotSaved);

    session.save().expect("the fidelity save succeeds");
    assert!(!session.is_modified());
    assert!(session.save_state().is_saved());

    let reopened = Session::open(&path).expect("the saved workbook reopens");
    assert_eq!(cell_text(&reopened, "Data", 0, 0), "edited");
    // The unrelated package parts survive: the workbook part and its sheet list
    // are still addressable after the save.
    assert_eq!(
        reopened
            .as_spreadsheet()
            .expect("a spreadsheet")
            .workbook()
            .sheets()
            .len(),
        1
    );

    // save_as adopts the new path and leaves the source alone.
    session
        .as_spreadsheet_mut()
        .expect("a spreadsheet session")
        .sheet_mut("Data")
        .expect("the sheet is editable")
        .set_cell_a1("A1", CellInput::Text("copied".to_owned()))
        .expect("the cell accepts text");
    session.mark_modified();
    let copy = directory.path().join("copy.xlsx");
    session.save_as(&copy).expect("the copy is written");
    assert_eq!(session.path(), copy.as_path());
    assert!(!session.is_modified());
    assert_eq!(
        cell_text(&Session::open(&copy).expect("the copy opens"), "Data", 0, 0),
        "copied"
    );
    assert_eq!(
        cell_text(
            &Session::open(&path).expect("the source opens"),
            "Data",
            0,
            0
        ),
        "edited"
    );

    // A foreign extension is refused before anything is written.
    let foreign = directory.path().join("copy.docx");
    assert!(matches!(
        session.save_as(&foreign),
        Err(SessionError::ExtensionMismatch { .. })
    ));
    assert!(!foreign.exists());
    assert_eq!(session.path(), copy.as_path());
}

#[test]
fn a_failed_spreadsheet_save_keeps_the_bytes_and_is_retryable() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "retry.xlsx", &sheet_package("42"));
    let before = fs::read(&path).expect("the source is readable");
    let mut session = Session::open(&path).expect("the workbook opens");
    session
        .as_spreadsheet_mut()
        .expect("a spreadsheet session")
        .sheet_mut("Data")
        .expect("the sheet is editable")
        .set_cell_a1("A1", CellInput::Text("edited".to_owned()))
        .expect("the cell accepts text");
    session.mark_modified();

    // The destination directory does not exist, so the atomic writer refuses
    // before creating anything.
    let missing = directory.path().join("missing");
    let target = missing.join("out.xlsx");
    let error = session
        .save_as(&target)
        .expect_err("the parent directory is missing");
    match &error {
        SessionError::Save {
            format: DocumentFormat::Spreadsheet,
            source,
            ..
        } => assert_eq!(source.format(), DocumentFormat::Spreadsheet),
        other => panic!("expected a spreadsheet save error, got {other:?}"),
    }
    assert!(session.save_state().failure().is_some());
    assert!(session.is_modified(), "the edit stays in memory");
    assert_eq!(session.path(), path.as_path());
    assert!(!missing.exists());
    assert_eq!(fs::read(&path).expect("the source is readable"), before);

    fs::create_dir(&missing).expect("the directory is created");
    session.save_as(&target).expect("the retry succeeds");
    assert!(!session.is_modified());
    assert!(session.save_state().is_saved());
    assert_eq!(
        cell_text(
            &Session::open(&target).expect("the saved copy opens"),
            "Data",
            0,
            0
        ),
        "edited"
    );
}

#[test]
fn presentation_session_edits_shape_text_saves_and_reopens() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "deck.pptx", &deck_package());

    let mut session = Session::open(&path).expect("the deck opens");
    assert_eq!(shape_texts(&session), vec!["Deck title".to_owned()]);
    let replaced = session
        .as_presentation_mut()
        .expect("a presentation session")
        .replace_text_in_shape(0, "2", "Deck title", "Edited title")
        .expect("the shape is editable");
    assert_eq!(replaced, 1);
    assert_eq!(shape_texts(&session), vec!["Edited title".to_owned()]);
    assert!(!session.is_modified());

    session.mark_modified();
    session.save().expect("the fidelity save succeeds");
    assert!(!session.is_modified());
    assert!(session.save_state().is_saved());

    let reopened = Session::open(&path).expect("the saved deck reopens");
    assert_eq!(shape_texts(&reopened), vec!["Edited title".to_owned()]);
    assert_eq!(
        reopened
            .as_presentation()
            .expect("a presentation")
            .slide_count(),
        1
    );

    // The other path a caller may take: save-as adopts a new name.
    let copy = directory.path().join("copy.pptx");
    session.save_as(&copy).expect("the copy is written");
    assert_eq!(session.path(), copy.as_path());
    assert_eq!(
        shape_texts(&Session::open(&copy).expect("the copy opens")),
        vec!["Edited title".to_owned()]
    );
}

#[test]
fn new_docx_export_is_word_only_and_creates_nothing_otherwise() {
    let directory = TempDir::new().expect("a temporary directory");
    let sheet_path = write_file(directory.path(), "no-export.xlsx", &sheet_package("42"));
    let deck_path = write_file(directory.path(), "no-export.pptx", &deck_package());

    for (path, format) in [
        (&sheet_path, DocumentFormat::Spreadsheet),
        (&deck_path, DocumentFormat::Presentation),
    ] {
        let session = Session::open(path).expect("the package opens");
        let destination = directory.path().join("never-written.docx");
        let error = session
            .save_as_new_docx(&destination)
            .expect_err("a body-only DOCX export is word-only");
        match &error {
            SessionError::UnsupportedSave {
                format: reported,
                reason,
            } => {
                assert_eq!(*reported, format);
                assert!(reason.contains("word-processing session"), "{reason}");
            }
            other => panic!("expected an unsupported export, got {other:?}"),
        }
        assert!(!destination.exists(), "the destination was not touched");
        assert_eq!(session.save_state(), &tiangong_session::SaveState::NotSaved);
    }
}

#[test]
fn revert_discards_spreadsheet_and_presentation_edits() {
    let directory = TempDir::new().expect("a temporary directory");
    let sheet_path = write_file(directory.path(), "revert.xlsx", &sheet_package("42"));
    let deck_path = write_file(directory.path(), "revert.pptx", &deck_package());

    let mut sheet = Session::open(&sheet_path).expect("the workbook opens");
    sheet
        .as_spreadsheet_mut()
        .expect("a spreadsheet session")
        .sheet_mut("Data")
        .expect("the sheet is editable")
        .set_cell_a1("A1", CellInput::Text("unsaved".to_owned()))
        .expect("the cell accepts text");
    sheet.mark_modified();
    sheet.revert().expect("the reload succeeds");
    assert_eq!(cell_text(&sheet, "Data", 0, 0), "42");
    assert_eq!(sheet.state(), DocumentState::Clean);
    assert_eq!(sheet.save_state(), &tiangong_session::SaveState::NotSaved);

    let mut deck = Session::open(&deck_path).expect("the deck opens");
    deck.as_presentation_mut()
        .expect("a presentation session")
        .replace_text_in_shape(0, "2", "Deck title", "Unsaved title")
        .expect("the shape is editable");
    deck.mark_modified();
    deck.revert().expect("the reload succeeds");
    assert_eq!(shape_texts(&deck), vec!["Deck title".to_owned()]);
    assert!(!deck.is_modified());

    // A failed reload keeps the edits and the state.
    deck.as_presentation_mut()
        .expect("a presentation session")
        .replace_text_in_shape(0, "2", "Deck title", "Kept title")
        .expect("the shape is editable");
    deck.mark_modified();
    fs::remove_file(&deck_path).expect("the source is removed");
    let error = deck.revert().expect_err("the source is gone");
    assert!(matches!(error, SessionError::Io(_)), "{error:?}");
    assert_eq!(shape_texts(&deck), vec!["Kept title".to_owned()]);
    assert!(deck.is_modified());
}

#[test]
fn mark_and_save_state_helpers_work_for_every_family() {
    let directory = TempDir::new().expect("a temporary directory");
    let sheet_path = write_file(directory.path(), "state.xlsx", &sheet_package("42"));
    let mut session = Session::open(&sheet_path).expect("the workbook opens");

    session.mark_modified();
    assert!(session.is_modified());
    assert_eq!(session.state(), DocumentState::Modified);
    assert_eq!(
        session.save_state(),
        &tiangong_session::SaveState::NotSaved,
        "an edit is not a save attempt"
    );

    session.mark_saved();
    assert!(!session.is_modified());
    assert!(session.save_state().is_saved());
}

#[test]
fn revert_reloads_the_word_document_from_disk() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(
        directory.path(),
        "revert.docx",
        &word_package(&["Original"]),
    );
    let mut session = Session::open(&path).expect("the document opens");

    assert!(append_and_commit(&mut session, 8, " edit"));
    assert_eq!(word_texts(&session), vec!["Original edit".to_owned()]);

    session.revert().expect("the reload succeeds");
    assert_eq!(word_texts(&session), vec!["Original".to_owned()]);
    assert!(!session.is_modified());
    assert_eq!(session.state(), DocumentState::Clean);
    assert_eq!(session.save_state(), &tiangong_session::SaveState::NotSaved);

    // After a save, revert returns to the saved text, not to the opened text.
    assert!(append_and_commit(&mut session, 8, " saved"));
    session.save().expect("the save succeeds");
    assert!(append_and_commit(&mut session, 14, " unsaved"));
    assert_eq!(
        word_texts(&session),
        vec!["Original saved unsaved".to_owned()]
    );
    session.revert().expect("the reload succeeds");
    assert_eq!(word_texts(&session), vec!["Original saved".to_owned()]);
    assert!(!session.is_modified());

    // A failed reload leaves the in-memory document and the state alone.
    assert!(append_and_commit(&mut session, 14, "!"));
    assert!(session.is_modified());
    fs::remove_file(&path).expect("the source is removed");
    let error = session.revert().expect_err("the source is gone");
    assert!(matches!(error, SessionError::Io(_)), "{error:?}");
    assert_eq!(word_texts(&session), vec!["Original saved!".to_owned()]);
    assert!(session.is_modified());
}

// ---------------------------------------------------------------------------
// Recent files, autosave and lock probing
// ---------------------------------------------------------------------------

#[test]
fn recent_files_are_most_recent_first_deduped_and_cleared() {
    let directory = TempDir::new().expect("a temporary directory");
    let first = write_file(directory.path(), "first.docx", b"a");
    let second = write_file(directory.path(), "second.docx", b"b");
    let third = write_file(directory.path(), "third.docx", b"c");

    let mut recent = RecentFiles::new(3);
    assert!(recent.is_empty());
    assert_eq!(recent.capacity(), 3);

    recent.add(&first);
    recent.add(&second);
    recent.add(&third);
    assert_eq!(
        recent.list().to_vec(),
        vec![third.clone(), second.clone(), first.clone()]
    );
    assert_eq!(recent.len(), 3);

    // Re-adding a file moves it to the front instead of duplicating it.
    recent.add(&first);
    assert_eq!(
        recent.list().to_vec(),
        vec![first.clone(), third.clone(), second.clone()]
    );

    // A different spelling of the same file is the same entry when the file
    // system can canonicalize it.
    recent.add(directory.path().join(".").join("first.docx"));
    assert_eq!(recent.len(), 3);
    assert_eq!(recent.list().first(), Some(&first));

    // Beyond the capacity the oldest entry is dropped.
    let fourth = write_file(directory.path(), "fourth.docx", b"d");
    recent.add(&fourth);
    assert_eq!(recent.len(), 3);
    assert_eq!(
        recent.list().to_vec(),
        vec![fourth.clone(), first.clone(), third.clone()]
    );
    assert!(!recent.list().contains(&second));

    assert!(recent.remove(&third));
    assert!(!recent.remove(&third), "removing twice reports no change");
    assert_eq!(recent.len(), 2);

    recent.clear();
    assert!(recent.is_empty());
    assert!(recent.list().is_empty());

    // A capacity of zero keeps nothing.
    let mut disabled = RecentFiles::new(0);
    disabled.add(&first);
    assert!(disabled.is_empty());

    let default = RecentFiles::default();
    assert_eq!(
        default.capacity(),
        tiangong_session::DEFAULT_RECENT_FILES_CAPACITY
    );
}

#[test]
fn autosave_policy_decisions_and_recovery_copies() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "auto.docx", &word_package(&["Hello"]));
    let mut session = Session::open(&path).expect("the document opens");

    let policy = AutosavePolicy::new(Duration::from_secs(30));
    assert_eq!(policy.interval(), Duration::from_secs(30));
    assert!(policy.checks_modification());
    assert!(!policy.should_autosave(&session, Duration::from_secs(30)));
    assert!(append_and_commit(&mut session, 5, " world"));
    assert!(!policy.should_autosave(&session, Duration::from_secs(29)));
    assert!(policy.should_autosave(&session, Duration::from_secs(30)));

    // Every editable family is autosaved, including a spreadsheet.
    let sheet_path = write_file(directory.path(), "auto.xlsx", &sheet_package("42"));
    let mut sheet = Session::open(&sheet_path).expect("the sheet opens");
    sheet.mark_modified();
    assert!(policy.should_autosave(&sheet, Duration::from_secs(60)));
    let unchecked = AutosavePolicy::new(Duration::from_secs(0)).without_modification_check();
    assert!(!unchecked.checks_modification());
    assert!(unchecked.should_autosave(&sheet, Duration::from_secs(0)));
    assert!(unchecked.should_autosave(&session, Duration::from_secs(0)));

    // Skip does nothing.
    assert_eq!(
        session
            .apply_autosave(AutosaveDecision::Skip)
            .expect("a skip cannot fail"),
        AutosaveOutcome::Skipped
    );

    // A recovery copy leaves the source and the session state alone.
    let recovery = directory.path().join("recovery.docx");
    let outcome = session
        .apply_autosave(AutosaveDecision::SaveTo(recovery.clone()))
        .expect("the recovery copy is written");
    assert_eq!(
        outcome,
        AutosaveOutcome::Saved {
            path: recovery.clone(),
            in_place: false
        }
    );
    assert!(recovery.is_file());
    assert!(session.is_modified(), "a recovery copy is not a save");
    assert_eq!(session.path(), path.as_path());
    assert_eq!(session.save_state(), &tiangong_session::SaveState::NotSaved);
    assert_eq!(
        word_texts(&Session::open(&recovery).expect("the recovery copy opens")),
        vec!["Hello world".to_owned()]
    );

    // A hook drives the decision; the session applies it in place.
    struct OnceHook {
        fired: bool,
    }
    impl AutoSaveHook for OnceHook {
        fn on_tick(&mut self, session: &Session) -> AutosaveDecision {
            if self.fired || !session.is_modified() {
                return AutosaveDecision::Skip;
            }
            self.fired = true;
            AutosaveDecision::Save
        }
    }

    let mut hook = OnceHook { fired: false };
    let decision = hook.on_tick(&session);
    assert_eq!(decision, AutosaveDecision::Save);
    assert_eq!(
        session.apply_autosave(decision).expect("the save succeeds"),
        AutosaveOutcome::Saved {
            path: path.clone(),
            in_place: true
        }
    );
    assert!(!session.is_modified());
    assert!(session.save_state().is_saved());
    assert_eq!(hook.on_tick(&session), AutosaveDecision::Skip);
}

#[test]
fn probe_writable_reports_files_directories_read_only_and_missing_paths() {
    let directory = TempDir::new().expect("a temporary directory");
    let file = write_file(directory.path(), "probe.docx", b"content");

    assert_eq!(probe_writable(&file), LockProbe::Writable);
    assert!(probe_writable(&file).is_writable());
    assert!(!probe_writable(&file).may_be_locked());

    assert_eq!(probe_writable(directory.path()), LockProbe::ReadOnly);

    // A second file carries the read-only attribute.
    let read_only = write_file(directory.path(), "probe-read-only.docx", b"content");
    let mut permissions = fs::metadata(&read_only)
        .expect("the file has metadata")
        .permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&read_only, permissions).expect("the attribute is set");
    assert_eq!(probe_writable(&read_only), LockProbe::ReadOnly);
    // A probe never modifies the content or the attribute it inspected.
    assert_eq!(
        fs::read(&read_only).expect("the file is still readable"),
        b"content"
    );
    assert!(
        fs::metadata(&read_only)
            .expect("the file has metadata")
            .permissions()
            .readonly()
    );
    assert_eq!(
        probe_writable(&file),
        LockProbe::Writable,
        "the writable file was not affected by the other probe"
    );

    assert_eq!(
        probe_writable(directory.path().join("not-created-yet.docx")),
        LockProbe::Writable,
        "a name with no entry cannot be locked"
    );
}

#[cfg(windows)]
#[test]
fn probe_and_save_detect_a_file_held_by_another_handle() {
    use std::os::windows::fs::OpenOptionsExt;

    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "locked.docx", &word_package(&["Hello"]));
    let before = fs::read(&path).expect("the file is readable");
    let mut session = Session::open(&path).expect("the document opens");
    assert!(append_and_commit(&mut session, 5, " world"));

    // Share mode 0 is what an editor that never shares its document looks like to
    // every other process.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("the file is opened exclusively");

    assert_eq!(probe_writable(&path), LockProbe::PossiblyLocked);
    let error = session.save().expect_err("the destination is held");
    assert!(matches!(
        error,
        SessionError::Save {
            format: DocumentFormat::Word,
            ..
        }
    ));
    assert!(session.save_state().failure().is_some());
    assert!(session.is_modified());

    // The held handle also blocks reading, which proves the lock is real.
    assert!(fs::read(&path).is_err());
    drop(held);
    assert_eq!(
        fs::read(&path).expect("the file is readable"),
        before,
        "a failed save leaves the previous bytes"
    );

    session.save().expect("the retry succeeds");
    assert!(!session.is_modified());
    assert_eq!(
        word_texts(&Session::open(&path).expect("the saved file opens")),
        vec!["Hello world".to_owned()]
    );
}

/// The builder helper of the read-only tests must keep producing a workbook the
/// importer accepts, including the sheet name and cell text.
#[test]
fn the_synthetic_packages_import_with_the_expected_content() {
    let directory = TempDir::new().expect("a temporary directory");
    let sheet = write_file(directory.path(), "check.xlsx", &sheet_package("first cell"));
    let session = Session::open(&sheet).expect("the sheet opens");
    let workbook = session.as_spreadsheet().expect("a spreadsheet").workbook();
    let worksheet = workbook
        .sheet_by_name("Data")
        .expect("the sheet is named")
        .worksheet()
        .expect("the sheet is a grid");
    let cell = worksheet.cell(0, 0).expect("A1 exists");
    assert_eq!(cell.value().to_string(), "first cell");

    let deck = write_file(directory.path(), "check.pptx", &deck_package());
    let session = Session::open(&deck).expect("the deck opens");
    assert_eq!(
        session
            .as_presentation()
            .expect("a presentation")
            .source()
            .presentation()
            .slides()
            .len(),
        1
    );
    assert_eq!(shape_texts(&session), vec!["Deck title".to_owned()]);
}

#[test]
fn a_read_only_attribute_is_advisory_and_a_save_replaces_the_file() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(
        directory.path(),
        "read-only.docx",
        &word_package(&["Hello"]),
    );
    let mut session = Session::open(&path).expect("the document opens");
    assert!(append_and_commit(&mut session, 5, " world"));

    let mut permissions = fs::metadata(&path)
        .expect("the file has metadata")
        .permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).expect("the attribute is set");
    assert_eq!(probe_writable(&path), LockProbe::ReadOnly);

    // Measured on Windows and Unix: the DOCX writer replaces the destination by
    // renaming it aside and moving the verified temporary file into place, which
    // a read-only attribute does not prevent. The probe is therefore a warning for
    // the user, not an enforcement; this test pins the behaviour so a change is
    // noticed rather than assumed.
    session
        .save()
        .expect("the writer replaces a read-only destination");
    assert!(!session.is_modified());
    assert_eq!(
        word_texts(&Session::open(&path).expect("the saved file opens")),
        vec!["Hello world".to_owned()]
    );
    assert_eq!(
        probe_writable(&path),
        LockProbe::Writable,
        "the replacement is a new file, so the attribute is gone"
    );
    assert_eq!(
        fs::read_dir(directory.path())
            .expect("the directory is readable")
            .count(),
        1,
        "the writer leaves no temporary or backup file behind"
    );
}
