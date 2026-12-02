//! The application model, driven the way a window drives it.
//!
//! Every test here goes through [`tiangong_app::App`] and a real package on
//! disk: the point of the layer is that the rules it enforces survive contact
//! with a session, a fidelity writer and a save, so a test that only checked an
//! in-memory model would prove less than it looks.

use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use tiangong_app::{App, Command, Effect, Key, KeyPress, Notice, PaneView, command_for};
use tiangong_shell::{CloseDecision, CloseOutcome};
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
const WORD_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const SHEET_NAMESPACE: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const DRAWING_NAMESPACE: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PRESENTATION_NAMESPACE: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const OFFICE_RELATIONSHIP_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

// ---------------------------------------------------------------------------
// Package builders
//
// The app layer has no package code of its own — it opens files through
// `tiangong-session` — so the tests build the smallest packages each family
// accepts, the same way the session tests do.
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

/// Builds a word package whose body holds one paragraph per entry.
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

// ---------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------

fn write_file(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = directory.join(name);
    fs::write(&path, bytes).expect("the test file is written");
    path
}

/// Creates a temporary directory holding one word document with `paragraphs`.
fn word_document(paragraphs: &[&str]) -> (TempDir, PathBuf) {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "document.docx", &word_package(paragraphs));
    (directory, path)
}

fn paragraphs_of(app: &App) -> Vec<String> {
    app.active_pane()
        .expect("the active tab has a pane")
        .paragraphs()
}

fn text_of(app: &App) -> String {
    app.active_pane()
        .expect("the active tab has a pane")
        .document_text()
}

fn press(key: Key) -> Command {
    command_for(KeyPress::new(key)).expect("the key has a command")
}

fn chord(ctrl: bool, shift: bool, key: Key) -> Command {
    command_for(KeyPress {
        ctrl,
        shift,
        alt: false,
        key,
    })
    .expect("the chord has a command")
}

// ---------------------------------------------------------------------------
// Opening and tabs
// ---------------------------------------------------------------------------

#[test]
fn opening_a_word_file_creates_one_active_tab_with_a_pane() {
    let (_directory, path) = word_document(&["第一段", "第二段"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");

    assert_eq!(app.active(), Some(id));
    assert_eq!(app.shell().tabs().len(), 1);
    assert_eq!(paragraphs_of(&app), vec!["第一段", "第二段"]);
    assert!(matches!(app.view().pane, PaneView::Editor(_)));
    assert!(!app.notice().is_problem());
}

#[test]
fn a_spreadsheet_tab_shows_a_placeholder_and_refuses_edits() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "book.xlsx", &sheet_package("A1"));
    let mut app = App::new();
    app.open(&path).expect("the workbook opens");

    let view = app.view();
    match &view.pane {
        PaneView::Placeholder { format, message } => {
            assert_eq!(format, "XLSX");
            assert!(message.contains("DOCX 文本视图"), "message was {message}");
        }
        other => panic!("expected a placeholder, got {other:?}"),
    }
    // The tab is still saveable, but there is nothing to type into.
    assert!(app.can(Command::Save));
    assert!(!app.can(Command::Left { extend: false }));
    assert!(matches!(app.command(Command::Backspace), Effect::Repaint));
    assert!(app.notice().is_problem());
    assert!(app.active_pane().is_none());
}

#[test]
fn a_presentation_tab_shows_a_placeholder_too() {
    let directory = TempDir::new().expect("a temporary directory");
    let path = write_file(directory.path(), "deck.pptx", &deck_package());
    let mut app = App::new();
    app.open(&path).expect("the deck opens");

    match &app.view().pane {
        PaneView::Placeholder { format, message } => {
            assert_eq!(format, "PPTX");
            assert!(message.contains("画布"), "message was {message}");
        }
        other => panic!("expected a placeholder, got {other:?}"),
    }
    // Saving a presentation is still offered: the session writes it back
    // unchanged, which is better than pretending the file cannot be kept.
    assert!(app.can(Command::SaveAs));
}

#[test]
fn a_failed_open_creates_no_tab_and_keeps_the_current_one() {
    let (_directory, path) = word_document(&["唯一的段落"]);
    let mut app = App::new();
    let open = app.open(&path).expect("the document opens");

    let missing = path.with_file_name("missing.docx");
    assert!(app.open(&missing).is_err());
    assert_eq!(app.active(), Some(open));
    assert_eq!(app.shell().tabs().len(), 1);
    assert!(matches!(app.notice(), Notice::Failed(_)));
    assert_eq!(text_of(&app), "唯一的段落");
}

#[test]
fn cycling_tabs_wraps_and_needs_two_of_them() {
    let (_first_directory, first) = word_document(&["第一份"]);
    let second_directory = TempDir::new().expect("a temporary directory");
    let second = write_file(
        second_directory.path(),
        "second.docx",
        &word_package(&["第二份"]),
    );
    let mut app = App::new();
    let one = app.open(&first).expect("the first document opens");

    // One tab: cycling is not a command the window should offer.
    assert!(!app.can(Command::NextTab));
    assert!(!app.next_tab());

    let two = app.open(&second).expect("the second document opens");
    assert_eq!(app.active(), Some(two));
    assert!(app.can(Command::NextTab));
    assert!(app.next_tab());
    assert_eq!(app.active(), Some(one));
    assert!(app.next_tab());
    assert_eq!(app.active(), Some(two));
    assert!(app.prev_tab());
    assert_eq!(app.active(), Some(one));
}

#[test]
fn closing_a_clean_tab_hands_the_editor_to_a_neighbour() {
    let (_first_directory, first) = word_document(&["第一份"]);
    let second_directory = TempDir::new().expect("a temporary directory");
    let second = write_file(
        second_directory.path(),
        "second.docx",
        &word_package(&["第二份"]),
    );
    let mut app = App::new();
    let one = app.open(&first).expect("the first document opens");
    let two = app.open(&second).expect("the second document opens");

    assert_eq!(
        app.close(two).expect("the clean tab closes"),
        CloseOutcome::Closed
    );
    assert_eq!(app.active(), Some(one));
    assert_eq!(app.shell().tabs().len(), 1);
    assert!(app.close(two).is_err(), "a closed identity is not a tab");
}

// ---------------------------------------------------------------------------
// Typing
// ---------------------------------------------------------------------------

#[test]
fn typing_inserts_at_the_caret_and_marks_the_tab_modified() {
    let (_directory, path) = word_document(&["天工 office"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    assert!(app.replace_text(None, "文档"));
    assert_eq!(text_of(&app), "文档天工 office");
    assert!(app.shell().tabs()[0].is_modified());
    assert!(!app.notice().is_problem());
}

#[test]
fn a_newline_in_a_character_message_is_refused_and_the_document_stays_put() {
    let (_directory, path) = word_document(&["第一段", "第二段"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    assert!(!app.replace_text(None, "换行\n"));
    assert_eq!(paragraphs_of(&app), vec!["第一段", "第二段"]);
    assert!(
        !app.shell().tabs()[0].is_modified(),
        "a refusal is not an edit"
    );
    match app.notice() {
        Notice::Refused(message) => assert!(message.contains("paragraph break"), "{message}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn the_enter_key_is_refused_with_a_reason_rather_than_a_silent_no_op() {
    let (_directory, path) = word_document(&["第一段"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    // The toolbar shows Enter as unavailable, and the shortcut still explains
    // itself instead of being swallowed.
    assert!(!app.can(Command::Enter));
    app.command(Command::Enter);
    assert!(matches!(app.notice(), Notice::Refused(_)));
    assert_eq!(text_of(&app), "第一段");
}

#[test]
fn backspace_at_a_paragraph_start_is_refused() {
    let (_directory, path) = word_document(&["第一段", "第二段"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    // Down reaches the second paragraph, where a backspace would merge two
    // paragraphs — the boundary the fidelity writer cannot represent.
    app.command(Command::Down { extend: false });
    app.command(Command::ParagraphStart { extend: false });

    app.command(Command::Backspace);
    assert!(matches!(app.notice(), Notice::Refused(_)));
    assert_eq!(paragraphs_of(&app), vec!["第一段", "第二段"]);
    assert!(!app.shell().tabs()[0].is_modified());
}

#[test]
fn backspace_deletes_one_grapheme_inside_a_paragraph() {
    let (_directory, path) = word_document(&["中文测试"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    // The caret starts at the document start, so move to the end of the
    // paragraph first: deleting backwards from the start is refused.
    app.command(Command::ParagraphEnd { extend: false });
    app.command(Command::Backspace);
    assert_eq!(text_of(&app), "中文测");
    assert!(app.shell().tabs()[0].is_modified());
    // One grapheme, not one byte and not one code unit.
    app.command(Command::Backspace);
    assert_eq!(text_of(&app), "中文");
}

#[test]
fn replacing_a_selection_that_spans_paragraphs_is_refused() {
    let (_directory, path) = word_document(&["第一段", "第二段"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    app.command(Command::SelectAll);
    assert!(!app.replace_text(None, "整体替换"));
    assert!(matches!(app.notice(), Notice::Refused(_)));
    assert_eq!(paragraphs_of(&app), vec!["第一段", "第二段"]);
}

// ---------------------------------------------------------------------------
// The UTF-16 bridge
// ---------------------------------------------------------------------------

#[test]
fn a_utf16_range_replaces_exactly_those_code_units() {
    let (_directory, path) = word_document(&["abcdef"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    // "abcdef": 3..5 is "de".
    assert!(app.replace_text(Some(3..5), "XY"));
    assert_eq!(text_of(&app), "abcXYf");
}

#[test]
fn an_astral_character_survives_a_range_replacement() {
    let (_directory, path) = word_document(&["a😀b"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    // The emoji occupies two UTF-16 code units: offsets 1..3.
    assert!(app.replace_text(Some(1..3), "Z"));
    assert_eq!(text_of(&app), "aZb");
}

#[test]
fn a_range_inside_a_surrogate_pair_rounds_to_the_character() {
    let (_directory, path) = word_document(&["a😀b"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    // 2..3 splits the pair; the model rounds both ends onto the character, so
    // the replacement covers the whole emoji instead of leaving half of it.
    assert!(app.replace_text(Some(2..3), "Z"));
    assert_eq!(text_of(&app), "aZb");
}

#[test]
fn the_selected_range_is_reported_in_utf16_and_flags_a_reversed_selection() {
    let (_directory, path) = word_document(&["中文 ab"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    app.command(Command::Right { extend: false });
    app.command(Command::Right { extend: false });

    let (range, reversed) = app.selected_utf16_range().expect("a caret exists");
    assert_eq!(range, 2..2, "two CJK characters are two code units");
    assert!(!reversed);

    // Shift+Left from offset 2 selects 1..2 and puts the moving end at the
    // start, which is what a reversed selection means.
    app.command(Command::Left { extend: true });
    let (range, reversed) = app.selected_utf16_range().expect("a selection exists");
    assert_eq!(range, 1..2);
    assert!(reversed);
}

#[test]
fn the_text_around_the_caret_is_readable_by_the_input_method() {
    let (_directory, path) = word_document(&["第一段", "第二段"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    assert_eq!(app.text_for_utf16_range(0..3), "第一段");
    // The separator is one code unit and belongs to no paragraph.
    assert_eq!(app.text_for_utf16_range(3..4), "\n");
    assert_eq!(app.text_for_utf16_range(4..7), "第二段");
}

// ---------------------------------------------------------------------------
// Composition
// ---------------------------------------------------------------------------

#[test]
fn composing_shows_text_without_writing_the_document() {
    let (_directory, path) = word_document(&["前"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    assert!(app.replace_and_mark_text(None, "zhong"));
    assert!(app.is_composing());
    assert_eq!(text_of(&app), "前", "the document is untouched");
    assert!(!app.shell().tabs()[0].is_modified());
    // The window draws the composition, underlined, before the document knows.
    let view = app.view();
    match view.pane {
        PaneView::Editor(editor) => {
            assert_eq!(editor.paragraphs[0].text, "zhong前");
            assert_eq!(editor.marked, Some(0..5));
            assert_eq!(editor.paragraphs[0].caret, Some(5));
        }
        other => panic!("expected an editor, got {other:?}"),
    }
}

#[test]
fn each_composition_update_replaces_the_previous_string() {
    let (_directory, path) = word_document(&["后"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    app.replace_and_mark_text(None, "z");
    app.replace_and_mark_text(None, "zh");
    app.replace_and_mark_text(None, "zhong");
    match app.view().pane {
        PaneView::Editor(editor) => assert_eq!(editor.paragraphs[0].text, "zhong后"),
        other => panic!("expected an editor, got {other:?}"),
    }
    assert_eq!(text_of(&app), "后");
}

#[test]
fn committing_a_composition_writes_it_once() {
    let (_directory, path) = word_document(&["后"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    app.replace_and_mark_text(None, "zhong");
    assert!(app.replace_text(None, "中"));
    assert!(!app.is_composing());
    assert_eq!(text_of(&app), "中后");
    assert!(app.shell().tabs()[0].is_modified());

    // And the composition string left no trace.
    assert!(!text_of(&app).contains("zhong"));
}

#[test]
fn cancelling_a_composition_writes_nothing() {
    let (_directory, path) = word_document(&["后"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    app.replace_and_mark_text(None, "zhong");
    // An empty composition is what a cancelled candidate window sends.
    app.replace_and_mark_text(None, "");
    assert!(!app.is_composing());
    assert_eq!(text_of(&app), "后");
    assert!(!app.shell().tabs()[0].is_modified());
}

#[test]
fn an_empty_commit_does_not_delete_the_selection() {
    let (_directory, path) = word_document(&["abcdef"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    app.set_selection_utf16(0..3);

    // Windows sends `insertText` with an empty string when a composition ends
    // with nothing in it; deleting the user's selection on that message would
    // be a data loss nobody asked for. The request is accepted and has nothing
    // to do, so the selection is still there afterwards.
    assert!(app.replace_text(None, ""));
    assert_eq!(text_of(&app), "abcdef");
    assert_eq!(
        app.selected_utf16_range().map(|(range, _)| range),
        Some(0..3)
    );
}

#[test]
fn a_composition_over_a_selection_replaces_it_on_commit() {
    let (_directory, path) = word_document(&["abcdef"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    app.set_selection_utf16(0..3);

    app.replace_and_mark_text(None, "zhong");
    // While composing, the selection is gone and the composition is drawn.
    match app.view().pane {
        PaneView::Editor(editor) => assert_eq!(editor.paragraphs[0].text, "zhongdef"),
        other => panic!("expected an editor, got {other:?}"),
    }
    app.replace_text(None, "中");
    assert_eq!(text_of(&app), "中def");
}

#[test]
fn unmarking_keeps_the_composed_characters() {
    let (_directory, path) = word_document(&["后"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    app.replace_and_mark_text(None, "中");
    assert!(app.unmark_text());
    assert!(!app.is_composing());
    assert_eq!(text_of(&app), "中后");
    assert!(app.shell().tabs()[0].is_modified());
}

// ---------------------------------------------------------------------------
// Saving
// ---------------------------------------------------------------------------

#[test]
fn saving_writes_the_typed_text_and_clears_the_dirty_flag() {
    let (_directory, path) = word_document(&["天工"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "文档");
    assert!(app.shell().tabs()[0].is_modified());

    app.save(id).expect("the save succeeds");
    assert!(!app.shell().tabs()[0].is_modified());
    assert!(matches!(app.notice(), Notice::Info(_)));

    // Reopening the file with a second application sees the edit.
    let mut reopened = App::new();
    reopened.open(&path).expect("the saved file opens");
    assert_eq!(text_of(&reopened), "文档天工");
}

#[test]
fn a_save_after_a_composition_writes_only_the_committed_text() {
    let (_directory, path) = word_document(&["尾"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_and_mark_text(None, "nihao");
    app.replace_text(None, "你好");
    app.save(id).expect("the save succeeds");

    let mut reopened = App::new();
    reopened.open(&path).expect("the saved file opens");
    assert_eq!(text_of(&reopened), "你好尾");
}

#[test]
fn save_as_adopts_the_path_and_refuses_a_foreign_extension() {
    let (_directory, path) = word_document(&["内容"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "新");

    let destination = path.with_file_name("copy.docx");
    app.save_as(id, &destination).expect("the copy is written");
    assert_eq!(app.shell().tabs()[0].path(), destination.as_path());

    let refused = path.with_file_name("copy.xlsx");
    assert!(app.save_as(id, &refused).is_err());
    assert_eq!(
        app.shell().tabs()[0].path(),
        destination.as_path(),
        "a rejected destination does not change the tab"
    );
    assert!(matches!(app.notice(), Notice::Failed(_)));
}

#[test]
fn the_undo_history_survives_a_save() {
    let (_directory, path) = word_document(&["基准"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "一");
    app.save(id).expect("the save succeeds");

    assert!(app.can(Command::Undo));
    app.command(Command::Undo);
    assert_eq!(text_of(&app), "基准");
    assert!(app.shell().tabs()[0].is_modified());
}

#[test]
fn reverting_rebuilds_the_pane_from_disk() {
    let (_directory, path) = word_document(&["原始"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "改动");
    assert!(app.shell().tabs()[0].is_modified());

    app.revert(id).expect("the reload succeeds");
    assert_eq!(text_of(&app), "原始");
    assert!(!app.shell().tabs()[0].is_modified());
    assert!(!app.can(Command::Undo), "the reload starts a new history");
}

// ---------------------------------------------------------------------------
// The close policy, as the window sees it
// ---------------------------------------------------------------------------

#[test]
fn closing_a_modified_tab_asks_before_it_drops_anything() {
    let (_directory, path) = word_document(&["要保存的"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "编辑");

    assert_eq!(
        app.close(id).expect("the close is a request"),
        CloseOutcome::NeedsDecision
    );
    assert_eq!(app.pending_close(), Some(id));
    assert!(app.notice().needs_decision());
    assert_eq!(app.shell().tabs().len(), 1, "the tab is still open");

    assert_eq!(
        app.resolve_close(CloseDecision::Discard),
        Some(CloseOutcome::Closed)
    );
    assert!(app.shell().tabs().is_empty());
    assert_eq!(app.active(), None);
    // The file on disk was never written.
    let mut reopened = App::new();
    reopened.open(&path).expect("the untouched file opens");
    assert_eq!(text_of(&reopened), "要保存的");
}

#[test]
fn closing_a_modified_tab_with_save_writes_first() {
    let (_directory, path) = word_document(&["原文"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "改后");
    assert_eq!(
        app.close(id).expect("the close is a request"),
        CloseOutcome::NeedsDecision
    );

    assert_eq!(
        app.resolve_close(CloseDecision::Save),
        Some(CloseOutcome::Closed)
    );
    let mut reopened = App::new();
    reopened.open(&path).expect("the saved file opens");
    assert_eq!(text_of(&reopened), "改后原文");
}

#[test]
fn cancelling_a_close_keeps_the_tab_and_its_edits() {
    let (_directory, path) = word_document(&["原文"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "改后");
    app.close(id).expect("the close is a request");

    assert_eq!(
        app.resolve_close(CloseDecision::Cancel),
        Some(CloseOutcome::Cancelled)
    );
    assert_eq!(app.shell().tabs().len(), 1);
    assert_eq!(text_of(&app), "改后原文");
    assert!(app.shell().tabs()[0].is_modified());
    assert_eq!(app.active(), Some(id));
}

#[test]
fn a_close_answer_with_nothing_pending_does_nothing() {
    let (_directory, path) = word_document(&["原文"]);
    let mut app = App::new();
    let id = app.open(&path).expect("the document opens");
    app.replace_text(None, "改");

    // No close was requested, so a stray dialog answer must not discard an edit.
    assert_eq!(app.resolve_close(CloseDecision::Discard), None);
    assert_eq!(app.shell().tabs().len(), 1);
    assert_eq!(app.active(), Some(id));
    assert_eq!(text_of(&app), "改原文");
}

// ---------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------

#[test]
fn the_toolbar_greys_out_what_the_model_cannot_store() {
    let (_directory, path) = word_document(&["文本"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    let view = app.view();

    let enabled = |command: Command| {
        view.toolbar
            .iter()
            .find(|item| item.command == command)
            .unwrap_or_else(|| panic!("{command:?} has no button"))
            .enabled
    };
    assert!(enabled(Command::Save), "a word tab saves");
    assert!(enabled(Command::SelectAll));
    assert!(!enabled(Command::Undo), "nothing has been edited yet");
    assert!(!enabled(Command::Bold), "the model stores text only");
    assert!(enabled(Command::CloseTab), "a tab is open");
    // Every disabled button carries a reason rather than an empty tooltip.
    for item in &view.toolbar {
        if !item.enabled {
            assert!(!item.hint.is_empty(), "{} has no hint", item.label);
        }
    }
}

#[test]
fn the_status_line_reports_the_caret_and_the_dirty_marker() {
    let (_directory, path) = word_document(&["前段", "后段"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    app.command(Command::Down { extend: false });
    app.replace_text(None, "改");

    let status = app.view().status;
    assert!(status.label.contains("document.docx"), "{}", status.label);
    assert!(status.label.contains("DOCX"));
    assert!(status.label.contains("未保存"));
    // Second paragraph, second grapheme after the inserted character.
    assert!(status.detail.contains("第 2 段"), "{}", status.detail);
}

#[test]
fn a_selection_across_paragraphs_paints_one_range_per_line() {
    let (_directory, path) = word_document(&["abcd", "efgh"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    // Select from "c" to "f": every rendered line is clipped to the selection.
    app.set_selection_utf16(2..7);

    match app.view().pane {
        PaneView::Editor(editor) => {
            assert_eq!(editor.paragraphs[0].selection, Some(2..4));
            assert_eq!(editor.paragraphs[1].selection, Some(0..2));
        }
        other => panic!("expected an editor, got {other:?}"),
    }
}

#[test]
fn a_caret_selection_highlights_nothing() {
    let (_directory, path) = word_document(&["abcd"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    app.command(Command::Right { extend: false });

    match app.view().pane {
        PaneView::Editor(editor) => {
            assert_eq!(editor.paragraphs[0].selection, None);
            assert_eq!(editor.paragraphs[0].caret, Some(1));
        }
        other => panic!("expected an editor, got {other:?}"),
    }
}

#[test]
fn an_empty_application_shows_no_tabs_and_no_editor() {
    let mut app = App::new();
    let view = app.view();
    assert!(view.tabs.is_empty());
    assert!(matches!(view.pane, PaneView::Empty));
    assert_eq!(app.active(), None);
    // Open is the one command that works with nothing open.
    assert!(app.can(Command::Open));
    assert!(!app.can(Command::Save));
    assert!(matches!(app.command(Command::Save), Effect::None));
}

#[test]
fn the_view_snapshot_owns_its_text() {
    let (_directory, path) = word_document(&["原文"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    let view = app.view();
    app.replace_text(None, "新");
    // The snapshot taken before the edit is unchanged: the renderer can hold it
    // while the model moves on.
    match view.pane {
        PaneView::Editor(editor) => assert_eq!(editor.paragraphs[0].text, "原文"),
        other => panic!("expected an editor, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

#[test]
fn the_shortcuts_reach_the_commands_the_window_advertises() {
    assert_eq!(chord(true, false, Key::Character('s')), Command::Save);
    assert_eq!(chord(true, true, Key::Character('s')), Command::SaveAs);
    assert_eq!(chord(true, false, Key::Character('o')), Command::Open);
    assert_eq!(chord(true, false, Key::Character('w')), Command::CloseTab);
    assert_eq!(chord(true, false, Key::Character('a')), Command::SelectAll);
    assert_eq!(press(Key::Enter), Command::Enter);
    assert_eq!(command_for(KeyPress::new(Key::Escape)), None);
}

#[test]
fn a_control_chord_runs_through_the_application() {
    let (_directory, path) = word_document(&["文本"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");
    app.replace_text(None, "改");

    let undo = chord(true, false, Key::Character('z'));
    assert_eq!(app.command(undo), Effect::Repaint);
    assert_eq!(text_of(&app), "文本");
    let redo = chord(true, false, Key::Character('y'));
    app.command(redo);
    assert_eq!(text_of(&app), "改文本");
}

#[test]
fn opening_and_saving_from_the_toolbar_ask_the_window_for_a_dialog() {
    let (_directory, path) = word_document(&["文本"]);
    let mut app = App::new();
    app.open(&path).expect("the document opens");

    assert_eq!(app.command(Command::Open), Effect::PickOpen);
    assert_eq!(app.command(Command::SaveAs), Effect::PickSaveAs);
    // A clean tab still saves: the user may want to rewrite the same bytes.
    assert_eq!(app.command(Command::Save), Effect::Repaint);
}
