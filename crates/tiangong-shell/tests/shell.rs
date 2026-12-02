//! Shell behaviour against hand-built packages.
//!
//! Every test drives the public command surface and asserts on the tab list
//! and the reported events, because that pair is what a UI redraws from. The
//! packages are built here rather than imported from the format crates: those
//! builders are private to their own test binaries, and a shell test that
//! depended on them would break whenever a format fixture changed.

use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use tiangong_session::DocumentFormat;
use tiangong_shell::{
    Capabilities, CloseDecision, CloseOutcome, OpenFailure, SessionId, Shell, ShellError,
    ShellEvent,
};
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

const PACKAGE_RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const WORKSHEET_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
const SLIDE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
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
    let body: String = paragraphs
        .iter()
        .map(|text| format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#))
        .collect();
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{WORD_NAMESPACE}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    zip(&[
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

fn sheet_package(text: &str) -> Vec<u8> {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{SHEET_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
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
            relationships(&[("rId1", WORKSHEET_RELATIONSHIP, "worksheets/sheet1.xml")]),
        ),
        ("xl/worksheets/sheet1.xml".to_owned(), sheet),
    ])
}

fn deck_package() -> Vec<u8> {
    let presentation = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{OFFICE_RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    );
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
            relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]),
        ),
        ("ppt/slides/slide1.xml".to_owned(), slide),
    ])
}

fn write_file(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, bytes).expect("the test file is written");
    path
}

/// Opens a word document and returns the shell with its tab identity.
fn shell_with_word() -> (TempDir, Shell, SessionId) {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "report.docx", &word_package(&["Hello"]));
    let mut shell = Shell::new();
    let id = shell.open(&path).expect("the document opens");
    (directory, shell, id)
}

// ---------------------------------------------------------------------------
// Open
// ---------------------------------------------------------------------------

#[test]
fn opening_a_word_document_creates_a_tab_and_reports_it() {
    let (directory, shell, id) = shell_with_word();
    assert_eq!(shell.tabs().len(), 1);
    assert!(shell.contains(id));

    let tab = shell.tab(id).expect("the tab is open");
    assert_eq!(tab.format(), DocumentFormat::Word);
    assert_eq!(tab.title(), "report.docx");
    assert!(!tab.is_modified());
    assert_eq!(
        tab.save_state(),
        &tiangong_session::SaveState::NotSaved,
        "opening is not a save attempt"
    );

    let events = shell.events();
    assert_eq!(events.len(), 1);
    match &events[0] {
        ShellEvent::Opened {
            id: opened,
            format,
            path,
            warnings,
        } => {
            assert_eq!(*opened, id);
            assert_eq!(*format, DocumentFormat::Word);
            assert_eq!(path, &directory.path().join("report.docx"));
            assert!(
                warnings.is_empty(),
                "a clean package imports without warnings"
            );
        }
        other => panic!("expected an Opened event, got {other:?}"),
    }
}

#[test]
fn a_path_that_is_not_a_package_fails_and_creates_no_tab() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "notes.docx", b"plain text, not a package");

    let mut shell = Shell::new();
    let error = shell.open(&path).expect_err("the file is not a package");
    assert_eq!(error.kind(), OpenFailure::NotAPackage);
    assert_eq!(error.path(), path.as_path());
    assert!(
        shell.tabs().is_empty(),
        "a failed open leaves no half-valid tab"
    );
    assert!(
        shell.recent().is_empty(),
        "a path that does not open must not be offered in the recent list"
    );
    match &shell.events()[0] {
        ShellEvent::OpenFailed {
            path: failed,
            failure,
        } => {
            assert_eq!(failed, &path);
            assert_eq!(*failure, OpenFailure::NotAPackage);
        }
        other => panic!("expected an OpenFailed event, got {other:?}"),
    }
}

#[test]
fn a_legacy_binary_extension_is_refused_before_the_file_is_read() {
    let directory = TempDir::new().expect("a temporary directory");
    // The bytes are a valid package, so only the extension can be the reason.
    let path = write_file(directory.path(), "old.doc", &word_package(&["Hello"]));

    let mut shell = Shell::new();
    let error = shell.open(&path).expect_err("the legacy format is refused");
    assert_eq!(error.kind(), OpenFailure::LegacyFormat);
    assert!(shell.tabs().is_empty());
    assert!(shell.recent().is_empty());
}

#[test]
fn a_missing_file_fails_as_an_io_problem() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = directory.path().join("absent.docx");

    let mut shell = Shell::new();
    let error = shell.open(&path).expect_err("the file does not exist");
    assert_eq!(error.kind(), OpenFailure::Io);
    assert!(shell.tabs().is_empty());
}

#[test]
fn identities_are_never_reused_after_a_tab_closes() {
    let directory = TempDir::new().expect("a temporary directory");
    let first = write_file(directory.path(), "one.docx", &word_package(&["One"]));
    let second = write_file(directory.path(), "two.docx", &word_package(&["Two"]));

    let mut shell = Shell::new();
    let one = shell.open(&first).expect("the first opens");
    assert_eq!(
        shell.close(one).expect("a clean tab closes"),
        CloseOutcome::Closed
    );
    let two = shell.open(&second).expect("the second opens");

    assert_ne!(one, two, "a closed identity must not be handed out again");
    assert!(!shell.contains(one), "the stale identity stays invalid");
    assert!(shell.contains(two));
}

#[test]
fn opening_the_same_file_twice_creates_two_tabs_and_one_recent_entry() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "shared.docx", &word_package(&["Shared"]));

    let mut shell = Shell::new();
    let first = shell.open(&path).expect("the first opens");
    let second = shell.open(&path).expect("the second opens");
    assert_ne!(first, second);
    assert_eq!(
        shell.tabs().len(),
        2,
        "two tabs are two independent sessions"
    );
    assert_eq!(
        shell.recent().len(),
        1,
        "the same path is one recent entry, not two"
    );
}

// ---------------------------------------------------------------------------
// Capabilities
// ---------------------------------------------------------------------------

#[test]
fn capabilities_match_what_each_format_editor_actually_has() {
    let word = Capabilities::of(DocumentFormat::Word);
    assert!(word.edit);
    assert!(word.undo_redo, "the word editor keeps an undo stack");
    assert!(word.save && word.save_as && word.revert);

    for format in [DocumentFormat::Spreadsheet, DocumentFormat::Presentation] {
        let capabilities = Capabilities::of(format);
        assert!(capabilities.edit, "{format} has an editor");
        assert!(
            !capabilities.undo_redo,
            "{format} has no undo stack, so it must not advertise one"
        );
        assert!(capabilities.save && capabilities.save_as && capabilities.revert);
    }
}

#[test]
fn a_tab_reports_the_capabilities_of_its_format() {
    let directory = TempDir::new().expect("a temporary directory");
    let sheet = write_file(directory.path(), "data.xlsx", &sheet_package("42"));
    let deck = write_file(directory.path(), "talk.pptx", &deck_package());

    let mut shell = Shell::new();
    let sheet_id = shell.open(&sheet).expect("the workbook opens");
    let deck_id = shell.open(&deck).expect("the deck opens");

    let sheet_tab = shell.tab(sheet_id).expect("the workbook is open");
    assert_eq!(sheet_tab.format(), DocumentFormat::Spreadsheet);
    assert!(sheet_tab.capabilities().save);
    assert!(!sheet_tab.capabilities().undo_redo);

    let deck_tab = shell.tab(deck_id).expect("the deck is open");
    assert_eq!(deck_tab.format(), DocumentFormat::Presentation);
    assert!(!deck_tab.capabilities().undo_redo);
}

// ---------------------------------------------------------------------------
// Close policy
// ---------------------------------------------------------------------------

#[test]
fn a_clean_tab_closes_without_asking() {
    let (_directory, mut shell, id) = shell_with_word();
    let outcome = shell.close(id).expect("the clean tab closes");
    assert_eq!(outcome, CloseOutcome::Closed);
    assert!(shell.tabs().is_empty());
    assert!(!shell.contains(id));
    assert_eq!(shell.events(), [ShellEvent::Closed { id }]);
}

#[test]
fn a_modified_tab_does_not_close_until_the_caller_decides() {
    let (_directory, mut shell, id) = shell_with_word();
    shell.mark_modified(id).expect("the tab becomes dirty");
    assert!(shell.tab(id).expect("the tab is open").is_modified());

    let outcome = shell.close(id).expect("the close request is answered");
    assert_eq!(outcome, CloseOutcome::NeedsDecision);
    assert!(
        shell.contains(id),
        "a dirty tab must stay open until the user answers"
    );
}

#[test]
fn discarding_unsaved_edits_closes_the_tab_and_writes_nothing() {
    let (directory, mut shell, id) = shell_with_word();
    let original = fs::read(directory.path().join("report.docx")).expect("the file is readable");

    shell.mark_modified(id).expect("the tab becomes dirty");
    assert_eq!(
        shell.close(id).expect("a decision is requested"),
        CloseOutcome::NeedsDecision
    );
    let outcome = shell
        .resolve_close(id, CloseDecision::Discard)
        .expect("the decision is accepted");
    assert_eq!(outcome, CloseOutcome::Closed);
    assert!(!shell.contains(id));

    let after = fs::read(directory.path().join("report.docx")).expect("the file is readable");
    assert_eq!(after, original, "discarding must not touch the file");
}

#[test]
fn cancelling_a_close_keeps_the_tab_and_its_edits() {
    let (_directory, mut shell, id) = shell_with_word();
    shell.mark_modified(id).expect("the tab becomes dirty");

    let outcome = shell
        .resolve_close(id, CloseDecision::Cancel)
        .expect("the decision is accepted");
    assert_eq!(outcome, CloseOutcome::Cancelled);
    assert!(shell.contains(id));
    assert!(shell.tab(id).expect("the tab is open").is_modified());
}

#[test]
fn answering_save_writes_the_file_and_then_closes() {
    let (directory, mut shell, id) = shell_with_word();
    shell.mark_modified(id).expect("the tab becomes dirty");

    let outcome = shell
        .resolve_close(id, CloseDecision::Save)
        .expect("the decision is accepted");
    assert_eq!(outcome, CloseOutcome::Closed);
    assert!(!shell.contains(id));

    let events = shell.events();
    assert_eq!(events.len(), 2, "a save and a close are two facts");
    match &events[0] {
        ShellEvent::SaveCompleted {
            id: saved,
            path,
            in_place,
        } => {
            assert_eq!(*saved, id);
            assert_eq!(path, &directory.path().join("report.docx"));
            assert!(*in_place);
        }
        other => panic!("expected SaveCompleted, got {other:?}"),
    }
    assert_eq!(events[1], ShellEvent::Closed { id });

    let mut reopened_shell = Shell::new();
    let reopened = reopened_shell
        .open(directory.path().join("report.docx"))
        .expect("the file reopens");
    assert!(
        !reopened_shell
            .tab(reopened)
            .expect("the tab is open")
            .is_modified()
    );
}

#[test]
fn a_failed_save_during_close_keeps_the_tab_open_and_dirty() {
    let directory = TempDir::new().expect("a temporary directory");
    // A word package under a spreadsheet name: detection trusts the content,
    // but saving refuses to write a word package called .xlsx.
    let path = write_file(
        directory.path(),
        "mislabelled.xlsx",
        &word_package(&["Hello"]),
    );

    let mut shell = Shell::new();
    let id = shell.open(&path).expect("the content decides the format");
    shell.mark_modified(id).expect("the tab becomes dirty");

    let outcome = shell
        .resolve_close(id, CloseDecision::Save)
        .expect("the decision is accepted");
    assert_eq!(
        outcome,
        CloseOutcome::SaveFailed,
        "a refused destination must not close the tab"
    );
    assert!(shell.contains(id), "the edits are still only in memory");
    assert!(shell.tab(id).expect("the tab is open").is_modified());

    match &shell.events()[0] {
        ShellEvent::SaveFailed {
            id: failed,
            path: attempted,
            message,
        } => {
            assert_eq!(*failed, id);
            assert_eq!(attempted, &path);
            assert!(
                message.contains("xlsx") || message.contains("extension"),
                "the message must explain the refused destination: {message}"
            );
        }
        other => panic!("expected SaveFailed, got {other:?}"),
    }
}

#[test]
fn a_close_request_for_an_unknown_identity_is_an_error() {
    let (_directory, mut shell, _id) = shell_with_word();
    let stale = SessionId::new(99);
    assert!(!shell.contains(stale));
    assert_eq!(
        shell.close(stale).expect_err("the identity is not open"),
        ShellError::UnknownSession { id: stale }
    );
    assert_eq!(shell.tabs().len(), 1, "a rejected request changes nothing");
}

// ---------------------------------------------------------------------------
// Save and save-as
// ---------------------------------------------------------------------------

#[test]
fn saving_a_tab_reports_the_path_and_clears_the_dirty_flag() {
    let (directory, mut shell, id) = shell_with_word();
    shell.mark_modified(id).expect("the tab becomes dirty");
    shell.save(id).expect("the save succeeds");

    let tab = shell.tab(id).expect("the tab is open");
    assert!(!tab.is_modified());
    assert!(tab.save_state().is_saved());

    match &shell.events()[0] {
        ShellEvent::SaveCompleted { path, in_place, .. } => {
            assert_eq!(path, &directory.path().join("report.docx"));
            assert!(*in_place);
        }
        other => panic!("expected SaveCompleted, got {other:?}"),
    }
}

#[test]
fn save_as_adopts_the_new_path_and_updates_the_title_and_recent_list() {
    let (directory, mut shell, id) = shell_with_word();
    shell.mark_modified(id).expect("the tab becomes dirty");
    let destination = directory.path().join("renamed.docx");

    shell
        .save_as(id, &destination)
        .expect("the new destination is accepted");
    let tab = shell.tab(id).expect("the tab is open");
    assert_eq!(tab.path(), destination.as_path());
    assert_eq!(tab.title(), "renamed.docx");
    assert_eq!(
        shell.recent().list().first(),
        Some(&destination),
        "the newest destination is the first recent entry"
    );

    match &shell.events()[0] {
        ShellEvent::SaveCompleted { path, in_place, .. } => {
            assert_eq!(path, &destination);
            assert!(!*in_place, "a save-as is not an in-place write");
        }
        other => panic!("expected SaveCompleted, got {other:?}"),
    }
}

#[test]
fn a_refused_save_as_keeps_the_old_path() {
    let (directory, mut shell, id) = shell_with_word();
    let original = shell.tab(id).expect("the tab is open").path().to_path_buf();
    let foreign = directory.path().join("data.xlsx");

    let error = shell
        .save_as(id, &foreign)
        .expect_err("a word document cannot be saved as a workbook");
    assert!(matches!(error, ShellError::Save { id: failed, .. } if failed == id));
    assert_eq!(
        shell.tab(id).expect("the tab is open").path(),
        original.as_path(),
        "a rejected destination must not change the session path"
    );
    assert!(!shell.recent().list().contains(&foreign));
}

#[test]
fn a_save_through_an_unknown_identity_is_an_error_and_writes_nothing() {
    let (_directory, mut shell, _id) = shell_with_word();
    let stale = SessionId::new(42);
    assert_eq!(
        shell.save(stale).expect_err("the identity is not open"),
        ShellError::UnknownSession { id: stale }
    );
    assert!(
        shell.events().is_empty(),
        "a rejected command reports no event"
    );
}

// ---------------------------------------------------------------------------
// Edit tracking and revert
// ---------------------------------------------------------------------------

#[test]
fn marking_a_tab_modified_reports_the_new_dirty_state() {
    let (_directory, mut shell, id) = shell_with_word();
    shell.mark_modified(id).expect("the tab becomes dirty");
    match &shell.events()[0] {
        ShellEvent::Modified {
            id: reported,
            modified,
        } => {
            assert_eq!(*reported, id);
            assert!(*modified);
        }
        other => panic!("expected Modified, got {other:?}"),
    }
}

#[test]
fn reverting_discards_the_edits_in_memory_without_writing_the_file() {
    let (directory, mut shell, id) = shell_with_word();
    let before = fs::read(directory.path().join("report.docx")).expect("the file is readable");
    shell.mark_modified(id).expect("the tab becomes dirty");

    shell.revert(id).expect("the reload succeeds");
    let tab = shell.tab(id).expect("the tab is open");
    assert!(!tab.is_modified());
    assert_eq!(
        tab.save_state(),
        &tiangong_session::SaveState::NotSaved,
        "a revert returns to the freshly opened state"
    );

    let after = fs::read(directory.path().join("report.docx")).expect("the file is readable");
    assert_eq!(after, before, "a revert reads the file and never writes it");
}

#[test]
fn reverting_a_deleted_file_fails_and_keeps_the_tab() {
    let (directory, mut shell, id) = shell_with_word();
    shell.mark_modified(id).expect("the tab becomes dirty");
    fs::remove_file(directory.path().join("report.docx")).expect("the file is removed");

    let error = shell.revert(id).expect_err("the file is gone");
    assert!(matches!(error, ShellError::Revert { id: failed, .. } if failed == id));
    assert!(
        shell.tab(id).expect("the tab is open").is_modified(),
        "a failed reload keeps the edits, so the user can save elsewhere"
    );
}

// ---------------------------------------------------------------------------
// Event surface
// ---------------------------------------------------------------------------

#[test]
fn every_command_replaces_the_event_list_rather_than_appending() {
    let (_directory, mut shell, id) = shell_with_word();
    assert_eq!(shell.events().len(), 1, "the open reports one event");

    shell.mark_modified(id).expect("the tab becomes dirty");
    assert_eq!(
        shell.events().len(),
        1,
        "the modified event replaces the open event"
    );

    shell.save(id).expect("the save succeeds");
    assert_eq!(
        shell.events().len(),
        1,
        "the save event replaces the modified event"
    );
}

#[test]
fn an_event_names_the_tab_it_is_about_or_names_none() {
    let (_directory, mut shell, id) = shell_with_word();
    assert_eq!(shell.events()[0].session(), Some(id));

    let directory = TempDir::new().expect("a temporary directory");
    let missing = directory.path().join("absent.docx");
    let _ = shell.open(&missing).expect_err("the file does not exist");
    assert_eq!(
        shell.events()[0].session(),
        None,
        "an open failure belongs to no tab"
    );
}

#[test]
fn a_session_identity_displays_as_a_tab_number() {
    let id = SessionId::new(7);
    assert_eq!(id.get(), 7);
    assert_eq!(id.to_string(), "tab 7");
}
