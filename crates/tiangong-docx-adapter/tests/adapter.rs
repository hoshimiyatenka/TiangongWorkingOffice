//! Adapter behaviour against plain documents and real packages.
//!
//! The first group drives the adapter over an in-memory [`Document`], which is
//! enough for caret, selection and refusal rules. The round-trip group opens a
//! hand-built package through `tiangong_session`, edits it, commits, saves and
//! reopens — the only proof that the accepted edit set is exactly what the
//! fidelity writer can persist.

use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use tiangong_docx::{Document, Paragraph, TextPosition, TextRange, TextRun};
use tiangong_docx_adapter::{
    DocxAdapter, EditCapabilities, EditRequest, FormatRequest, Motion, Refusal,
};
use tiangong_session::Session;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const WORD_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const PACKAGE_RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const WORD_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn document(texts: &[&str]) -> Document {
    Document::from_paragraphs(
        texts
            .iter()
            .map(|text| Paragraph::from_runs([TextRun::new(*text)]))
            .collect::<Vec<_>>(),
    )
}

fn adapter(texts: &[&str]) -> DocxAdapter {
    DocxAdapter::new(document(texts))
}

fn at(paragraph: usize, offset: usize) -> TextPosition {
    TextPosition::new(paragraph, offset)
}

fn range(start: (usize, usize), end: (usize, usize)) -> TextRange {
    TextRange::new(at(start.0, start.1), at(end.0, end.1))
}

fn select(adapter: &mut DocxAdapter, start: (usize, usize), end: (usize, usize)) {
    adapter
        .execute(EditRequest::SetSelection(range(start, end)))
        .expect("the range is inside the document");
}

fn move_to(adapter: &mut DocxAdapter, paragraph: usize, offset: usize) {
    select(adapter, (paragraph, offset), (paragraph, offset));
}

fn insert(adapter: &mut DocxAdapter, text: &str) {
    adapter
        .execute(EditRequest::InsertText(text.to_owned()))
        .expect("the insertion is inside one paragraph");
}

fn zip(parts: &[(&str, String)]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, contents) in parts {
        archive
            .start_file(*name, options)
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

fn word_package(paragraphs: &[&str]) -> Vec<u8> {
    let body: String = paragraphs
        .iter()
        .map(|text| format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#))
        .collect();
    let types = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{WORD_MAIN}"/></Types>"#
    );
    let root = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT}" Target="word/document.xml"/></Relationships>"#
    );
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{WORD_NAMESPACE}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    zip(&[
        ("[Content_Types].xml", types),
        ("_rels/.rels", root),
        ("word/document.xml", document),
    ])
}

fn write_package(directory: &TempDir, name: &str, paragraphs: &[&str]) -> PathBuf {
    let path = directory.path().join(name);
    fs::write(&path, word_package(paragraphs)).expect("the package is written");
    path
}

fn open_adapter(path: &Path) -> (Session, DocxAdapter) {
    let session = Session::open(path).expect("the package opens");
    let editor = session
        .word_editor()
        .expect("the session is a word session");
    (session, DocxAdapter::from_editor(editor))
}

fn session_text(session: &Session) -> String {
    let document = session
        .as_word()
        .expect("the session is a word session")
        .document();
    document
        .paragraphs()
        .iter()
        .map(|paragraph| {
            paragraph
                .runs()
                .iter()
                .map(TextRun::text)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Commits the adapter into the session; the return value says whether the
/// document changed.
fn commit(session: &mut Session, adapter: &DocxAdapter) -> bool {
    session.commit_word_editor(adapter.editor_snapshot())
}

// ---------------------------------------------------------------------------
// View and caret
// ---------------------------------------------------------------------------

#[test]
fn a_new_adapter_puts_the_caret_at_the_start() {
    let adapter = adapter(&["alpha", "beta"]);
    assert_eq!(adapter.paragraph_count(), 2);
    assert_eq!(adapter.selection(), TextRange::caret(at(0, 0)));
    assert_eq!(adapter.caret(), at(0, 0));
    assert_eq!(adapter.paragraph_text(0).as_deref(), Some("alpha"));
    assert_eq!(adapter.paragraph_text(2), None);
    assert_eq!(adapter.text(), "alpha\nbeta");
    assert_eq!(adapter.paragraph_len(0), Some(5));
}

#[test]
fn inserting_text_moves_the_caret_after_it() {
    let mut adapter = adapter(&["alpha"]);
    move_to(&mut adapter, 0, 5);
    let outcome = adapter
        .execute(EditRequest::InsertText(" beta".to_owned()))
        .unwrap();
    assert!(outcome.changed());
    assert_eq!(adapter.text(), "alpha beta");
    assert_eq!(adapter.caret(), at(0, 10));
}

#[test]
fn inserting_text_replaces_the_selection() {
    let mut adapter = adapter(&["alpha beta"]);
    select(&mut adapter, (0, 5), (0, 10));
    assert_eq!(adapter.selection_text().as_deref(), Some(" beta"));
    let outcome = adapter
        .execute(EditRequest::InsertText("!".to_owned()))
        .unwrap();
    assert!(outcome.changed());
    assert_eq!(adapter.text(), "alpha!");
    assert_eq!(adapter.caret(), at(0, 6));
}

#[test]
fn an_empty_insertion_is_an_unchanged_no_op() {
    let mut adapter = adapter(&["alpha"]);
    move_to(&mut adapter, 0, 2);
    let outcome = adapter
        .execute(EditRequest::InsertText(String::new()))
        .unwrap();
    assert!(!outcome.changed());
    assert_eq!(adapter.text(), "alpha");
    assert!(!adapter.can_undo());
}

#[test]
fn selection_text_returns_the_covered_text() {
    let mut adapter = adapter(&["alpha", "beta"]);
    select(&mut adapter, (0, 3), (1, 2));
    assert_eq!(adapter.selection_text().as_deref(), Some("ha\nbe"));
}

// ---------------------------------------------------------------------------
// Refusals: the edits the fidelity writer cannot save
// ---------------------------------------------------------------------------

#[test]
fn a_paragraph_break_in_inserted_text_is_refused() {
    for text in ["\n", "a\r\nb", "\r"] {
        let mut adapter = adapter(&["alpha"]);
        move_to(&mut adapter, 0, 2);
        assert_eq!(
            adapter.execute(EditRequest::InsertText(text.to_owned())),
            Err(Refusal::LineBreak),
            "{text:?}"
        );
        assert_eq!(adapter.text(), "alpha");
        assert_eq!(adapter.selection(), TextRange::caret(at(0, 2)));
        assert!(!adapter.can_undo(), "a refused edit records no transaction");
    }
}

#[test]
fn replacing_a_selection_that_spans_paragraphs_is_refused() {
    let mut adapter = adapter(&["alpha", "beta"]);
    select(&mut adapter, (0, 2), (1, 2));
    assert_eq!(
        adapter.execute(EditRequest::InsertText("x".to_owned())),
        Err(Refusal::ParagraphBoundary)
    );
    assert_eq!(adapter.text(), "alpha\nbeta");
}

#[test]
fn deleting_a_selection_that_spans_paragraphs_is_refused() {
    let mut adapter = adapter(&["alpha", "beta"]);
    select(&mut adapter, (0, 2), (1, 2));
    assert_eq!(
        adapter.execute(EditRequest::Delete),
        Err(Refusal::ParagraphBoundary)
    );
    assert_eq!(
        adapter.execute(EditRequest::Backspace).err(),
        Some(Refusal::ParagraphBoundary)
    );
    assert_eq!(adapter.text(), "alpha\nbeta");
}

#[test]
fn backspace_at_a_paragraph_start_is_refused() {
    let mut adapter = adapter(&["alpha", "beta"]);
    move_to(&mut adapter, 1, 0);
    assert_eq!(
        adapter.execute(EditRequest::Backspace),
        Err(Refusal::ParagraphBoundary)
    );
    assert_eq!(adapter.text(), "alpha\nbeta");
    assert!(!adapter.can_undo());
}

#[test]
fn backspace_at_the_document_start_is_a_no_op() {
    let mut adapter = adapter(&["alpha"]);
    let outcome = adapter.execute(EditRequest::Backspace).unwrap();
    assert!(!outcome.changed());
    assert_eq!(adapter.text(), "alpha");
}

#[test]
fn delete_at_a_paragraph_end_is_refused() {
    let mut adapter = adapter(&["alpha", "beta"]);
    move_to(&mut adapter, 0, 5);
    assert_eq!(
        adapter.execute(EditRequest::Delete),
        Err(Refusal::ParagraphBoundary)
    );
    assert_eq!(adapter.text(), "alpha\nbeta");
}

#[test]
fn delete_at_the_document_end_is_a_no_op() {
    let mut adapter = adapter(&["alpha"]);
    move_to(&mut adapter, 0, 5);
    let outcome = adapter.execute(EditRequest::Delete).unwrap();
    assert!(!outcome.changed());
    assert_eq!(adapter.text(), "alpha");
}

#[test]
fn an_empty_document_refuses_text_edits() {
    let mut adapter = DocxAdapter::new(Document::new());
    assert_eq!(adapter.paragraph_count(), 0);
    assert_eq!(
        adapter.execute(EditRequest::InsertText("hello".to_owned())),
        Err(Refusal::ParagraphBoundary),
        "the first paragraph is a structural change"
    );
    assert!(!adapter.execute(EditRequest::Backspace).unwrap().changed());
    assert!(!adapter.execute(EditRequest::Delete).unwrap().changed());
}

// ---------------------------------------------------------------------------
// Graphemes and caret motion
// ---------------------------------------------------------------------------

#[test]
fn backspace_deletes_one_grapheme() {
    let mut adapter = adapter(&["alpha"]);
    move_to(&mut adapter, 0, 5);
    adapter.execute(EditRequest::Backspace).unwrap();
    assert_eq!(adapter.text(), "alph");
    assert_eq!(adapter.caret(), at(0, 4));
}

#[test]
fn delete_removes_one_grapheme() {
    let mut adapter = adapter(&["alpha"]);
    move_to(&mut adapter, 0, 0);
    adapter.execute(EditRequest::Delete).unwrap();
    assert_eq!(adapter.text(), "lpha");
    assert_eq!(adapter.caret(), at(0, 0));
}

#[test]
fn cjk_text_moves_one_grapheme_at_a_time() {
    let mut adapter = adapter(&["天工办公"]);
    assert_eq!(adapter.paragraph_len(0), Some(4));
    move_to(&mut adapter, 0, 0);
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Right,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(0, 1));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Right,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(0, 2));
    adapter.execute(EditRequest::Backspace).unwrap();
    assert_eq!(adapter.text(), "天办公");
}

#[test]
fn a_combining_mark_is_one_grapheme() {
    // "e" followed by COMBINING ACUTE ACCENT is one extended grapheme cluster.
    let mut adapter = adapter(&["cafe\u{301}"]);
    assert_eq!(adapter.paragraph_len(0), Some(4));
    move_to(&mut adapter, 0, 4);
    adapter.execute(EditRequest::Backspace).unwrap();
    assert_eq!(adapter.text(), "caf");
}

#[test]
fn an_emoji_zwj_sequence_is_one_grapheme() {
    let family = "👨\u{200d}👩\u{200d}👧";
    let mut adapter = adapter(&[family]);
    assert_eq!(adapter.paragraph_len(0), Some(1));
    move_to(&mut adapter, 0, 1);
    adapter.execute(EditRequest::Backspace).unwrap();
    assert_eq!(adapter.text(), "");
}

#[test]
fn left_and_right_cross_paragraph_boundaries() {
    let mut adapter = adapter(&["ab", "cd"]);
    move_to(&mut adapter, 0, 2);
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Right,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(1, 0));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(0, 2));
    move_to(&mut adapter, 0, 0);
    let outcome = adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: false,
        })
        .unwrap();
    assert!(!outcome.changed());
    assert_eq!(adapter.caret(), at(0, 0));
}

#[test]
fn paragraph_and_document_motions_stop_at_the_edges() {
    let mut adapter = adapter(&["ab", "cde"]);
    move_to(&mut adapter, 1, 1);
    adapter
        .execute(EditRequest::Move {
            motion: Motion::ParagraphStart,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(1, 0));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::ParagraphEnd,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(1, 3));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::DocumentStart,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(0, 0));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::DocumentEnd,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.caret(), at(1, 3));
}

#[test]
fn left_collapses_an_existing_selection() {
    let mut adapter = adapter(&["alpha beta"]);
    select(&mut adapter, (0, 2), (0, 8));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.selection(), TextRange::caret(at(0, 2)));
    select(&mut adapter, (0, 2), (0, 8));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Right,
            extend: false,
        })
        .unwrap();
    assert_eq!(adapter.selection(), TextRange::caret(at(0, 8)));
}

#[test]
fn extending_a_selection_keeps_its_anchor() {
    let mut adapter = adapter(&["abcdef"]);
    move_to(&mut adapter, 0, 1);
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Right,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 1), (0, 2)));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Right,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 1), (0, 3)));
    // Shrinking back over the anchor must not flip the selection.
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 1), (0, 2)));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 1), (0, 1)));
}

#[test]
fn extending_backwards_from_a_caret_keeps_the_anchor() {
    let mut adapter = adapter(&["abcdef"]);
    move_to(&mut adapter, 0, 4);
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 3), (0, 4)));
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 2), (0, 4)));
    // Moving right again shrinks from the left, because the anchor is at 4.
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Right,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 3), (0, 4)));
}

#[test]
fn select_all_and_select_paragraph_cover_the_expected_ranges() {
    let mut adapter = adapter(&["alpha", "beta"]);
    move_to(&mut adapter, 1, 2);
    adapter.execute(EditRequest::SelectParagraph).unwrap();
    assert_eq!(adapter.selection(), range((1, 0), (1, 4)));
    adapter.execute(EditRequest::SelectAll).unwrap();
    assert_eq!(adapter.selection(), range((0, 0), (1, 4)));
    assert_eq!(adapter.selection_text().as_deref(), Some("alpha\nbeta"));
}

#[test]
fn set_selection_rejects_positions_outside_the_document() {
    let mut adapter = adapter(&["alpha"]);
    assert_eq!(
        adapter.execute(EditRequest::SetSelection(range((1, 0), (1, 0)))),
        Err(Refusal::InvalidRange(range((1, 0), (1, 0))))
    );
    assert_eq!(
        adapter.execute(EditRequest::SetSelection(range((0, 0), (0, 6)))),
        Err(Refusal::InvalidRange(range((0, 0), (0, 6))))
    );
    assert_eq!(
        adapter.execute(EditRequest::SetSelection(range((0, 3), (0, 1)))),
        Err(Refusal::InvalidRange(range((0, 3), (0, 1))))
    );
    assert_eq!(adapter.selection(), TextRange::caret(at(0, 0)));
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

#[test]
fn undo_restores_the_text_and_the_selection() {
    let mut adapter = adapter(&["alpha"]);
    select(&mut adapter, (0, 1), (0, 3));
    insert(&mut adapter, "X");
    assert_eq!(adapter.text(), "aXha");
    let outcome = adapter.execute(EditRequest::Undo).unwrap();
    assert!(outcome.changed());
    assert_eq!(adapter.text(), "alpha");
    assert_eq!(adapter.selection(), range((0, 1), (0, 3)));
}

#[test]
fn redo_replays_the_undone_edit() {
    let mut adapter = adapter(&["alpha"]);
    move_to(&mut adapter, 0, 5);
    insert(&mut adapter, "!");
    adapter.execute(EditRequest::Undo).unwrap();
    assert_eq!(adapter.text(), "alpha");
    let outcome = adapter.execute(EditRequest::Redo).unwrap();
    assert!(outcome.changed());
    assert_eq!(adapter.text(), "alpha!");
}

#[test]
fn a_new_edit_clears_the_redo_branch() {
    let mut adapter = adapter(&["alpha"]);
    move_to(&mut adapter, 0, 5);
    insert(&mut adapter, "!");
    adapter.execute(EditRequest::Undo).unwrap();
    assert!(adapter.can_redo());
    insert(&mut adapter, "?");
    assert!(!adapter.can_redo());
    assert!(!adapter.execute(EditRequest::Redo).unwrap().changed());
}

// ---------------------------------------------------------------------------
// Formatting and capabilities
// ---------------------------------------------------------------------------

#[test]
fn character_formatting_is_refused_with_the_reason() {
    let mut adapter = adapter(&["alpha"]);
    for request in [
        FormatRequest::Bold,
        FormatRequest::Italic,
        FormatRequest::Underline,
        FormatRequest::FontSize(14),
    ] {
        assert_eq!(
            adapter.execute(EditRequest::Format(request)),
            Err(Refusal::CharacterFormat(request))
        );
    }
    assert_eq!(adapter.text(), "alpha");
    assert!(!adapter.can_undo());
    let message = Refusal::CharacterFormat(FormatRequest::Bold).to_string();
    assert!(message.contains("bold"), "{message}");
}

#[test]
fn capabilities_do_not_promise_what_the_writer_cannot_save() {
    let capabilities = adapter(&["alpha"]).capabilities();
    assert_eq!(capabilities, EditCapabilities::word());
    assert!(capabilities.text_edit);
    assert!(capabilities.undo_redo);
    assert!(!capabilities.paragraph_breaks);
    assert!(!capabilities.character_format);
}

// ---------------------------------------------------------------------------
// Save round trips through a real package
// ---------------------------------------------------------------------------

#[test]
fn every_accepted_edit_survives_a_save_and_reopen() {
    let directory = TempDir::new().unwrap();
    let path = write_package(&directory, "report.docx", &["第一段 alpha", "第二段 beta"]);
    let (mut session, mut adapter) = open_adapter(&path);

    move_to(&mut adapter, 0, 4);
    insert(&mut adapter, "插入");
    select(&mut adapter, (1, 0), (1, 3));
    insert(&mut adapter, "替换");
    move_to(&mut adapter, 1, 2);
    adapter.execute(EditRequest::Backspace).unwrap();

    let expected = adapter.text();
    assert_eq!(expected, "第一段 插入alpha\n替 beta");
    assert!(commit(&mut session, &adapter));
    assert!(session.is_modified());
    session
        .save()
        .expect("the fidelity save accepts every accepted edit");

    let reopened = Session::open(&path).expect("the saved package reopens");
    assert_eq!(session_text(&reopened), expected);
}

#[test]
fn a_refused_edit_never_reaches_the_file() {
    let directory = TempDir::new().unwrap();
    let path = write_package(&directory, "report.docx", &["alpha", "beta"]);
    let (mut session, mut adapter) = open_adapter(&path);

    move_to(&mut adapter, 0, 2);
    assert_eq!(
        adapter.execute(EditRequest::InsertText("line\nbreak".to_owned())),
        Err(Refusal::LineBreak)
    );
    move_to(&mut adapter, 1, 0);
    assert_eq!(
        adapter.execute(EditRequest::Backspace),
        Err(Refusal::ParagraphBoundary)
    );

    assert!(
        !commit(&mut session, &adapter),
        "nothing changed, so nothing is committed"
    );
    assert!(!session.is_modified());
    session
        .save()
        .expect("saving an unchanged session still writes");
    let reopened = Session::open(&path).expect("the saved package reopens");
    assert_eq!(session_text(&reopened), "alpha\nbeta");
}

#[test]
fn committing_an_unchanged_adapter_returns_false() {
    let directory = TempDir::new().unwrap();
    let path = write_package(&directory, "report.docx", &["alpha"]);
    let (mut session, adapter) = open_adapter(&path);
    assert!(!commit(&mut session, &adapter));
    assert!(!session.is_modified());
}

#[test]
fn the_undo_history_survives_committing() {
    let directory = TempDir::new().unwrap();
    let path = write_package(&directory, "report.docx", &["alpha"]);
    let (mut session, mut adapter) = open_adapter(&path);

    move_to(&mut adapter, 0, 5);
    insert(&mut adapter, "!");
    assert!(commit(&mut session, &adapter));
    // The adapter, not the session, owns the history: committing a snapshot must
    // not leave the tab without an undo stack.
    assert!(adapter.can_undo());
    adapter.execute(EditRequest::Undo).unwrap();
    assert_eq!(adapter.text(), "alpha");
}

#[test]
fn moving_backwards_reports_the_moving_end_as_the_caret() {
    let mut adapter = adapter(&["abcdef"]);
    move_to(&mut adapter, 0, 4);
    adapter
        .execute(EditRequest::Move {
            motion: Motion::Left,
            extend: true,
        })
        .unwrap();
    assert_eq!(adapter.selection(), range((0, 3), (0, 4)));
    assert_eq!(
        adapter.caret(),
        at(0, 3),
        "the caret follows the focus, not the anchor"
    );
}

#[test]
fn extending_to_a_position_keeps_the_anchor_where_it_was() {
    let mut adapter = adapter(&["abcdef", "ghijkl"]);
    // A press places the caret; a drag then reports absolute positions.
    move_to(&mut adapter, 0, 2);
    adapter
        .execute(EditRequest::ExtendTo(at(1, 3)))
        .expect("the position is inside the document");
    assert_eq!(adapter.selection(), range((0, 2), (1, 3)));
    assert_eq!(adapter.caret(), at(1, 3));

    // A second report from the same drag extends from the same anchor, which
    // `SetSelection` would not do: it would treat the previous end as the anchor.
    adapter
        .execute(EditRequest::ExtendTo(at(0, 5)))
        .expect("the position is inside the document");
    assert_eq!(adapter.selection(), range((0, 2), (0, 5)));
    assert_eq!(adapter.caret(), at(0, 5));
}

#[test]
fn extending_past_the_document_is_refused_without_moving_the_selection() {
    let mut adapter = adapter(&["abcdef"]);
    move_to(&mut adapter, 0, 4);
    assert_eq!(
        adapter.execute(EditRequest::ExtendTo(at(3, 0))),
        Err(Refusal::InvalidRange(TextRange::caret(at(3, 0))))
    );
    assert_eq!(adapter.selection(), range((0, 4), (0, 4)));
    assert_eq!(adapter.caret(), at(0, 4));
}

#[test]
fn a_vertical_motion_expressed_as_an_extension_keeps_the_direction() {
    let mut adapter = adapter(&["abcd", "efgh"]);
    // Down to the second paragraph, then extend back up: the caret must stay at
    // the top, which is what repeated shift-up needs to keep selecting upwards.
    move_to(&mut adapter, 1, 2);
    adapter.execute(EditRequest::ExtendTo(at(0, 1))).unwrap();
    assert_eq!(adapter.selection(), range((0, 1), (1, 2)));
    assert_eq!(adapter.caret(), at(0, 1));
    adapter.execute(EditRequest::ExtendTo(at(0, 3))).unwrap();
    assert_eq!(adapter.selection(), range((0, 3), (1, 2)));
    assert_eq!(
        adapter.caret(),
        at(0, 3),
        "the moving end followed the report while the anchor stayed at (1, 2)"
    );
}
