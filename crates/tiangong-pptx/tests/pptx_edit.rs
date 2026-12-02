// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Workflow L tests: PPTX fidelity editing.
//!
//! Every case builds a complete synthetic package, edits it through
//! [`PptxEditor`], saves it and inspects the produced package part by part, so
//! "only the expected bytes changed" is asserted on real ZIP entries and not on
//! the editor's own state.

mod support;

use std::collections::BTreeMap;
use std::io::Cursor;

use sha2::{Digest, Sha256};
use support::{
    CHART_RELATIONSHIP, Deck, IMAGE_RELATIONSHIP, NOTES_MASTER_CONTENT_TYPE,
    NOTES_MASTER_RELATIONSHIP, NOTES_SLIDE_CONTENT_TYPE, NOTES_SLIDE_RELATIONSHIP,
    SLIDE_CONTENT_TYPE, SLIDE_LAYOUT_CONTENT_TYPE, SLIDE_LAYOUT_RELATIONSHIP,
    SLIDE_MASTER_CONTENT_TYPE, SLIDE_MASTER_RELATIONSHIP, SLIDE_RELATIONSHIP, THEME_CONTENT_TYPE,
    THEME_RELATIONSHIP, chart_frame, notes, notes_master, picture, presentation, relationships,
    slide, slide_layout, slide_master, table_frame, text_box, theme,
};
use tiangong_pptx::{
    Emu, Point, PptxEditError, PptxEditor, ShapeEditability, ShapeGeometryEdit, Size, import_pptx,
};

/// One text box whose run carries enough markup to prove it is preserved.
fn marked_text_box(id: u32, name: &str, text: &str) -> String {
    text_box(
        id,
        name,
        (0, 0),
        (1_000_000, 500_000),
        &format!(
            r#"<a:p><a:pPr lvl="1" algn="ctr"/><a:r><a:rPr lang="en-US" b="1" sz="1800"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:latin typeface="Arial"/></a:rPr><a:t>{text}</a:t></a:r></a:p>"#
        ),
    )
}

/// Builds a two-slide deck from complete slide XML.
fn two_slide_deck(first: &str, second: &str) -> Vec<u8> {
    let presentation_xml = presentation(&[(256, "rId1"), (257, "rId2")], &[], None);
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        ("rId2", SLIDE_RELATIONSHIP, "slides/slide2.xml"),
    ]);
    Deck::new(&presentation_xml, &rels)
        .part("ppt/slides/slide1.xml", SLIDE_CONTENT_TYPE, first)
        .part("ppt/slides/slide2.xml", SLIDE_CONTENT_TYPE, second)
        .build()
}

/// Builds a one-slide deck from complete slide XML.
fn single_slide_deck(slide_xml: &str) -> Vec<u8> {
    let presentation_xml = presentation(&[(256, "rId1")], &[], None);
    let rels = relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]);
    Deck::new(&presentation_xml, &rels)
        .part("ppt/slides/slide1.xml", SLIDE_CONTENT_TYPE, slide_xml)
        .build()
}

/// Builds a deck with a layout, master, theme, notes and a notes master.
fn rich_deck() -> Vec<u8> {
    let presentation_xml = presentation(&[(256, "rId1"), (257, "rId4")], &["rId2"], Some("rId3"));
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        (
            "rId2",
            SLIDE_MASTER_RELATIONSHIP,
            "slideMasters/slideMaster1.xml",
        ),
        (
            "rId3",
            NOTES_MASTER_RELATIONSHIP,
            "notesMasters/notesMaster1.xml",
        ),
        ("rId4", SLIDE_RELATIONSHIP, "slides/slide2.xml"),
    ]);
    let slide1_rels = relationships(&[
        (
            "rId1",
            SLIDE_LAYOUT_RELATIONSHIP,
            "../slideLayouts/slideLayout1.xml",
        ),
        (
            "rId2",
            NOTES_SLIDE_RELATIONSHIP,
            "../notesSlides/notesSlide1.xml",
        ),
    ]);
    let slide2_rels = relationships(&[
        (
            "rId1",
            SLIDE_LAYOUT_RELATIONSHIP,
            "../slideLayouts/slideLayout1.xml",
        ),
        ("rId2", IMAGE_RELATIONSHIP, "../media/image1.png"),
    ]);
    let layout_rels = relationships(&[(
        "rId1",
        SLIDE_MASTER_RELATIONSHIP,
        "../slideMasters/slideMaster1.xml",
    )]);
    let master_rels = relationships(&[
        (
            "rId1",
            SLIDE_LAYOUT_RELATIONSHIP,
            "../slideLayouts/slideLayout1.xml",
        ),
        ("rId2", THEME_RELATIONSHIP, "../theme/theme1.xml"),
    ]);
    let notes_rels = relationships(&[(
        "rId1",
        NOTES_MASTER_RELATIONSHIP,
        "../notesMasters/notesMaster1.xml",
    )]);
    let notes_master_rels = relationships(&[("rId1", THEME_RELATIONSHIP, "../theme/theme1.xml")]);
    let first = slide(
        None,
        Some("First"),
        &marked_text_box(2, "First Title", "First text"),
    );
    let second = slide(
        None,
        Some("Second"),
        &format!(
            "{}{}",
            marked_text_box(2, "Second Title", "Second text"),
            picture(3, "Logo", "rId2", (0, 0), (100, 100))
        ),
    );
    Deck::new(&presentation_xml, &rels)
        .part("ppt/slides/slide1.xml", SLIDE_CONTENT_TYPE, &first)
        .relationships_for("ppt/slides/slide1.xml", &slide1_rels)
        .part("ppt/slides/slide2.xml", SLIDE_CONTENT_TYPE, &second)
        .relationships_for("ppt/slides/slide2.xml", &slide2_rels)
        .part(
            "ppt/slideLayouts/slideLayout1.xml",
            SLIDE_LAYOUT_CONTENT_TYPE,
            &slide_layout("Title and Content"),
        )
        .relationships_for("ppt/slideLayouts/slideLayout1.xml", &layout_rels)
        .part(
            "ppt/slideMasters/slideMaster1.xml",
            SLIDE_MASTER_CONTENT_TYPE,
            &slide_master("Office Theme"),
        )
        .relationships_for("ppt/slideMasters/slideMaster1.xml", &master_rels)
        .part(
            "ppt/theme/theme1.xml",
            THEME_CONTENT_TYPE,
            &theme("Office Theme"),
        )
        .part(
            "ppt/notesSlides/notesSlide1.xml",
            NOTES_SLIDE_CONTENT_TYPE,
            &notes("<a:p><a:r><a:t>Speaker note</a:t></a:r></a:p>"),
        )
        .relationships_for("ppt/notesSlides/notesSlide1.xml", &notes_rels)
        .part(
            "ppt/notesMasters/notesMaster1.xml",
            NOTES_MASTER_CONTENT_TYPE,
            &notes_master("Notes Master"),
        )
        .relationships_for("ppt/notesMasters/notesMaster1.xml", &notes_master_rels)
        .raw_part("ppt/media/image1.png", b"PNG-bytes")
        .build()
}

/// Reads every entry of a package into a map keyed by entry name.
fn parts(package: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(package)).expect("the package is a ZIP archive");
    let mut map = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("the entry is readable");
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).expect("the entry decompresses");
        map.insert(name, bytes);
    }
    map
}

/// Returns the hash of one part.
fn part_hash(parts: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    let bytes = parts
        .get(name)
        .unwrap_or_else(|| panic!("the package has no part {name}"));
    format!("{:x}", Sha256::digest(bytes))
}

/// Returns a part as UTF-8 text.
fn part_text(parts: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(
        parts
            .get(name)
            .unwrap_or_else(|| panic!("the package has no part {name}"))
            .clone(),
    )
    .expect("the part is UTF-8")
}

/// Asserts that every part except `changed` is byte-identical.
fn assert_only_changed(
    before: &BTreeMap<String, Vec<u8>>,
    after: &BTreeMap<String, Vec<u8>>,
    changed: &[&str],
) {
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>(),
        "the part list is unchanged"
    );
    for (name, bytes) in before {
        if changed.contains(&name.as_str()) {
            continue;
        }
        assert_eq!(bytes, &after[name], "part {name} must stay byte-identical");
    }
}

/// Returns the warning messages of an editor.
fn messages(editor: &PptxEditor) -> Vec<String> {
    editor
        .warnings()
        .iter()
        .map(|warning| warning.message().to_owned())
        .collect()
}

/// Returns the names of the leftover temporary files of a directory.
fn temporary_leftovers(directory: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(directory)
        .expect("the directory is readable")
        .map(|entry| {
            entry
                .expect("the entry is readable")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with(".tiangong-"))
        .collect()
}

#[test]
fn text_replacement_touches_only_the_target_text_node() {
    let first = slide(
        None,
        None,
        &format!(
            "{}{}",
            marked_text_box(2, "Title", "Hello world"),
            marked_text_box(3, "Body", "Hello world")
        ),
    );
    let second = slide(None, None, &marked_text_box(2, "Other", "Hello world"));
    let package = two_slide_deck(&first, &second);
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    assert_eq!(editor.slide_count(), 2);

    let count = editor
        .replace_text_in_shape(0, "2", "world", "there & <you>")
        .expect("the text is replaced");
    assert_eq!(count, 1, "one occurrence inside the title shape");
    let saved = editor.package().expect("the edited package builds");
    let after = parts(&saved);
    assert_only_changed(&before, &after, &["ppt/slides/slide1.xml"]);

    let slide_xml = part_text(&after, "ppt/slides/slide1.xml");
    assert!(
        slide_xml.contains("<a:t>Hello there &amp; &lt;you&gt;</a:t>"),
        "the replacement is escaped and written in place: {slide_xml}"
    );
    assert!(
        slide_xml.contains("<a:t>Hello world</a:t>"),
        "the second shape on the same slide is untouched"
    );
    assert!(
        slide_xml.contains(r#"<a:rPr lang="en-US" b="1" sz="1800">"#),
        "run properties are preserved byte-for-byte"
    );
    assert!(
        slide_xml.contains(r#"<a:pPr lvl="1" algn="ctr"/>"#),
        "paragraph properties are preserved byte-for-byte"
    );
    assert!(
        !slide_xml.contains("&amp;amp;"),
        "escaping is applied exactly once"
    );

    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    assert_eq!(
        reopened.presentation().slide(0).unwrap().text(),
        "Hello there & <you>\nHello world"
    );
    assert_eq!(
        reopened.presentation().slide(1).unwrap().text(),
        "Hello world"
    );

    // Quotes are ordinary text in XML content and round-trip unchanged.
    let mut editor = PptxEditor::open_package(Cursor::new(&saved)).expect("the save opens");
    assert_eq!(
        editor
            .replace_text_in_slide(0, "there", "\"quoted\"")
            .expect("the slide replacement works"),
        1
    );
    let quoted = editor.package().expect("the quoted save builds");
    let reopened = import_pptx(Cursor::new(&quoted)).expect("the quoted save re-imports");
    assert_eq!(
        reopened.presentation().slide(0).unwrap().text(),
        "Hello \"quoted\" & <you>\nHello world"
    );
}

#[test]
fn text_replacement_does_not_merge_runs_or_replace_across_them() {
    let split = text_box(
        2,
        "Split",
        (0, 0),
        (100, 100),
        r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>Hel</a:t></a:r><a:r><a:rPr lang="en-US" b="1"/><a:t>lo</a:t></a:r></a:p>"#,
    );
    let package = single_slide_deck(&slide(None, None, &split));
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");

    // "Hello" spans two runs: the documented policy never merges runs, so the
    // occurrence is not replaced and nothing changes.
    assert_eq!(
        editor
            .replace_text_in_shape(0, "2", "Hello", "Bye")
            .expect("the policy is not an error"),
        0
    );
    let unchanged = parts(&editor.package().expect("a no-op save builds"));
    for (name, bytes) in &before {
        assert_eq!(bytes, &unchanged[name], "part {name} stays byte-identical");
    }

    // A match inside one run is replaced and the run split is preserved.
    assert_eq!(
        editor
            .replace_text_in_shape(0, "2", "Hel", "He")
            .expect("the single-run match is replaced"),
        1
    );
    let saved_package = editor.package().expect("the save builds");
    let saved = parts(&saved_package);
    let slide_xml = part_text(&saved, "ppt/slides/slide1.xml");
    assert!(slide_xml.contains("<a:t>He</a:t>"));
    assert!(slide_xml.contains("<a:t>lo</a:t>"));
    assert_eq!(slide_xml.matches("<a:r>").count(), 2, "runs are not merged");
    let reopened = import_pptx(Cursor::new(&saved_package)).expect("re-import");
    assert_eq!(reopened.presentation().slide(0).unwrap().text(), "Helo");
}

#[test]
fn read_only_structures_are_refused_and_still_warned() {
    let shapes = format!(
        "{}{}{}{}",
        marked_text_box(2, "Title", "Text"),
        picture(3, "Logo", "rId9", (0, 0), (100, 100)),
        chart_frame(4, "Chart 1", "rId3", (0, 0), (100, 100)),
        table_frame(5, "Table 1", (0, 0), (100, 100))
    );
    let slide_rels = relationships(&[("rId3", CHART_RELATIONSHIP, "../charts/chart1.xml")]);
    let presentation_xml = presentation(&[(256, "rId1")], &[], None);
    let rels = relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]);
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, &shapes),
        )
        .relationships_for("ppt/slides/slide1.xml", &slide_rels)
        .raw_part("ppt/charts/chart1.xml", b"<not-parsed/>")
        .build();
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");

    let messages = messages(&editor);
    assert!(
        messages.iter().any(|message| message.contains("chart")),
        "the importer's chart warning is kept: {messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("preserved read-only")),
        "the editor reports its read-only scope: {messages:?}"
    );

    for (shape_id, expected) in [("3", "picture"), ("4", "chart"), ("5", "table")] {
        let error = editor
            .replace_text_in_shape(0, shape_id, "a", "b")
            .expect_err("text replacement is refused");
        assert!(
            matches!(error, PptxEditError::Unsupported { ref reason } if reason.contains(expected)),
            "shape {shape_id} is refused naming {expected}: {error}"
        );
    }

    assert!(matches!(
        editor.shape_editability(0, "3"),
        Ok(ShapeEditability::Editable)
    ));
    assert!(matches!(
        editor.shape_editability(0, "4"),
        Ok(ShapeEditability::ReadOnly { .. })
    ));
    assert!(matches!(
        editor.edit_shape_geometry(0, "4", ShapeGeometryEdit::new().with_rotation(60_000)),
        Err(PptxEditError::Unsupported { .. })
    ));
    assert!(matches!(
        editor.replace_picture_image(0, "4", b"bytes"),
        Err(PptxEditError::Unsupported { .. })
    ));
    assert!(matches!(
        editor.replace_text_in_shape(0, "99", "a", "b"),
        Err(PptxEditError::ShapeNotFound { .. })
    ));
    assert!(matches!(
        editor.replace_text_in_shape(0, "2", "", "b"),
        Err(PptxEditError::InvalidText { .. })
    ));
    assert!(matches!(
        editor.replace_text_in_shape(0, "2", "a", "\u{0}"),
        Err(PptxEditError::InvalidText { .. })
    ));

    // Nothing was changed by any refused edit.
    let saved = editor.package().expect("the package still builds");
    let before = parts(&package);
    let after = parts(&saved);
    for (name, bytes) in &before {
        assert_eq!(bytes, &after[name], "part {name} stays byte-identical");
    }
}

#[test]
fn shape_geometry_edits_only_the_transform_attributes() {
    let first = slide(
        None,
        None,
        &format!(
            "{}{}",
            marked_text_box(2, "Moved", "Move me"),
            marked_text_box(3, "Other", "Stay")
        ),
    );
    let second = slide(None, None, &marked_text_box(2, "Second", "Second"));
    let package = two_slide_deck(&first, &second);
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");

    editor
        .edit_shape_geometry(
            0,
            "2",
            ShapeGeometryEdit::new()
                .with_offset(Point::new(Emu::new(111_111), Emu::new(222_222)))
                .with_extent(Size::new(Emu::new(333_333), Emu::new(444_444)))
                .with_rotation(-5_400_000),
        )
        .expect("the geometry edit applies");
    let saved = editor.package().expect("the save builds");
    let after = parts(&saved);
    assert_only_changed(&before, &after, &["ppt/slides/slide1.xml"]);
    let slide_xml = part_text(&after, "ppt/slides/slide1.xml");
    assert!(
        slide_xml.contains(
            r#"<a:xfrm rot="-5400000"><a:off x="111111" y="222222"/><a:ext cx="333333" cy="444444"/></a:xfrm>"#
        ),
        "only the transform attributes changed: {slide_xml}"
    );
    assert!(
        slide_xml.contains(r#"<a:off x="0" y="0"/><a:ext cx="1000000" cy="500000"/>"#),
        "the second shape keeps its transform"
    );

    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    let shape = &reopened.presentation().slide(0).unwrap().shapes()[0];
    assert_eq!(shape.id(), Some("2"));
    let transform = shape.transform();
    assert_eq!(transform.x(), Some(Emu::new(111_111)));
    assert_eq!(transform.y(), Some(Emu::new(222_222)));
    assert_eq!(transform.width(), Some(Emu::new(333_333)));
    assert_eq!(transform.height(), Some(Emu::new(444_444)));
    assert_eq!(transform.rotation(), Some(-5_400_000));

    // Changing only the rotation keeps the offset and extent untouched.
    editor
        .set_shape_rotation(1, "2", 1_200_000)
        .expect("the rotation applies");
    let saved = editor.package().expect("the second save builds");
    let reopened = import_pptx(Cursor::new(&saved)).expect("the second save re-imports");
    let transform = *reopened.presentation().slide(1).unwrap().shapes()[0].transform();
    assert_eq!(transform.rotation(), Some(1_200_000));
    assert_eq!(transform.width(), Some(Emu::new(1_000_000)));
}

#[test]
fn geometry_of_group_children_and_untracked_shapes_is_refused() {
    let child = marked_text_box(3, "Child", "Child text");
    let group = support::group(2, "Group", (0, 0), (1000, 1000), &child);
    let package = single_slide_deck(&slide(None, None, &group));
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    assert!(matches!(
        editor.set_shape_position(0, "3", Point::new(Emu::new(5), Emu::new(5))),
        Err(PptxEditError::GroupChildGeometry { .. })
    ));
    assert!(matches!(
        editor.set_shape_position(0, "2", Point::new(Emu::new(5), Emu::new(5))),
        Err(PptxEditError::Unsupported { .. })
    ));

    // A placeholder without a stored transform inherits its geometry, so it is
    // refused instead of being given an invented offset.
    let placeholder = r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name="Placeholder"/><p:cNvSpPr/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Inherited</a:t></a:r></a:p></p:txBody></p:sp>"#;
    let package = single_slide_deck(&slide(None, None, placeholder));
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    assert!(matches!(
        editor.set_shape_position(0, "9", Point::new(Emu::new(5), Emu::new(5))),
        Err(PptxEditError::Unsupported { .. })
    ));
    assert!(matches!(
        editor.set_shape_size(0, "9", Size::new(Emu::new(-1), Emu::new(5))),
        Err(PptxEditError::Unsupported { .. })
    ));
}

#[test]
fn deleting_a_slide_removes_its_parts_and_keeps_everything_else() {
    let presentation_xml = presentation(&[(256, "rId1"), (257, "rId2"), (258, "rId3")], &[], None);
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        ("rId2", SLIDE_RELATIONSHIP, "slides/slide2.xml"),
        ("rId3", SLIDE_RELATIONSHIP, "slides/slide3.xml"),
    ]);
    let slide2_rels = relationships(&[(
        "rId5",
        NOTES_SLIDE_RELATIONSHIP,
        "../notesSlides/notesSlide1.xml",
    )]);
    let notes_rels = relationships(&[("rId1", THEME_RELATIONSHIP, "../theme/theme1.xml")]);
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("First"), &marked_text_box(2, "T", "One")),
        )
        .part(
            "ppt/slides/slide2.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("Deleted"), &marked_text_box(2, "T", "Two")),
        )
        .relationships_for("ppt/slides/slide2.xml", &slide2_rels)
        .part(
            "ppt/slides/slide3.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("Third"), &marked_text_box(2, "T", "Three")),
        )
        .part(
            "ppt/notesSlides/notesSlide1.xml",
            NOTES_SLIDE_CONTENT_TYPE,
            &notes("<a:p><a:r><a:t>Doomed note</a:t></a:r></a:p>"),
        )
        .relationships_for("ppt/notesSlides/notesSlide1.xml", &notes_rels)
        .part(
            "ppt/theme/theme1.xml",
            THEME_CONTENT_TYPE,
            &theme("Office Theme"),
        )
        .build();
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    assert_eq!(
        editor
            .replace_text_in_slide(1, "Two", "Two!")
            .expect("the doomed slide is editable"),
        1
    );
    editor.delete_slide(1).expect("the middle slide is deleted");
    assert_eq!(editor.slide_count(), 2);
    assert_eq!(editor.slide_part(0), Some("ppt/slides/slide1.xml"));
    assert_eq!(editor.slide_part(1), Some("ppt/slides/slide3.xml"));

    let saved = editor.package().expect("the save builds");
    let after = parts(&saved);
    for removed in [
        "ppt/slides/slide2.xml",
        "ppt/slides/_rels/slide2.xml.rels",
        "ppt/notesSlides/notesSlide1.xml",
        "ppt/notesSlides/_rels/notesSlide1.xml.rels",
    ] {
        assert!(
            !after.contains_key(removed),
            "{removed} is removed with the slide"
        );
    }
    for kept in [
        "ppt/slides/slide1.xml",
        "ppt/slides/slide3.xml",
        "ppt/theme/theme1.xml",
    ] {
        assert_eq!(
            before.get(kept),
            after.get(kept),
            "{kept} stays byte-identical"
        );
    }
    let presentation_xml = part_text(&after, "ppt/presentation.xml");
    assert!(presentation_xml.contains(r#"<p:sldId id="256" r:id="rId1"/>"#));
    assert!(presentation_xml.contains(r#"<p:sldId id="258" r:id="rId3"/>"#));
    assert!(!presentation_xml.contains("rId2"));
    let rels_xml = part_text(&after, "ppt/_rels/presentation.xml.rels");
    assert!(!rels_xml.contains(r#"Id="rId2""#));
    assert!(rels_xml.contains(r#"Id="rId1""#) && rels_xml.contains(r#"Id="rId3""#));
    let content_types = part_text(&after, "[Content_Types].xml");
    assert!(!content_types.contains("/ppt/slides/slide2.xml"));
    assert!(!content_types.contains("/ppt/notesSlides/notesSlide1.xml"));
    assert!(content_types.contains("/ppt/slides/slide1.xml"));

    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    let names = reopened
        .presentation()
        .slides()
        .iter()
        .map(tiangong_pptx::Slide::name)
        .collect::<Vec<_>>();
    assert_eq!(names, [Some("First"), Some("Third")]);

    // An out-of-range index on a presentation that still has slides is a range
    // error, not the last-slide refusal.
    assert!(matches!(
        editor.delete_slide(4),
        Err(PptxEditError::SlideOutOfRange { .. })
    ));

    // The last slide of a presentation cannot be deleted.
    let single = single_slide_deck(&slide(None, None, ""));
    let mut editor = PptxEditor::open_package(Cursor::new(&single)).expect("the deck opens");
    assert!(matches!(
        editor.delete_slide(0),
        Err(PptxEditError::CannotDeleteLastSlide)
    ));
}

#[test]
fn a_slide_referenced_elsewhere_cannot_be_deleted() {
    let presentation_xml = presentation(&[(256, "rId1"), (257, "rId2")], &[], None);
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        ("rId2", SLIDE_RELATIONSHIP, "slides/slide2.xml"),
    ]);
    // A non-standard relationship from the first slide to the second slide.
    let slide_rels = relationships(&[(
        "rId9",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
        "../slides/slide2.xml",
    )]);
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, ""),
        )
        .relationships_for("ppt/slides/slide1.xml", &slide_rels)
        .part(
            "ppt/slides/slide2.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, ""),
        )
        .build();
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    match editor.delete_slide(1) {
        Err(PptxEditError::SlideReferenced { part, referrer }) => {
            assert_eq!(part, "ppt/slides/slide2.xml");
            assert_eq!(referrer, "ppt/slides/_rels/slide1.xml.rels");
        }
        other => panic!("deleting a referenced slide must fail: {other:?}"),
    }
    assert_eq!(editor.slide_count(), 2);
}

#[test]
fn reordering_slides_rewrites_only_the_slide_id_list() {
    let presentation_xml = presentation(&[(256, "rId1"), (257, "rId2"), (258, "rId3")], &[], None);
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        ("rId2", SLIDE_RELATIONSHIP, "slides/slide2.xml"),
        ("rId3", SLIDE_RELATIONSHIP, "slides/slide3.xml"),
    ]);
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("First"), ""),
        )
        .part(
            "ppt/slides/slide2.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("Second"), ""),
        )
        .part(
            "ppt/slides/slide3.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("Third"), ""),
        )
        .build();
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    editor.move_slide(0, 2).expect("the first slide moves last");
    assert_eq!(editor.slide_part(0), Some("ppt/slides/slide2.xml"));
    assert_eq!(editor.slide_part(1), Some("ppt/slides/slide3.xml"));
    assert_eq!(editor.slide_part(2), Some("ppt/slides/slide1.xml"));
    let saved = editor.package().expect("the save builds");
    let after = parts(&saved);
    assert_only_changed(&before, &after, &["ppt/presentation.xml"]);

    let before_xml = part_text(&before, "ppt/presentation.xml");
    let after_xml = part_text(&after, "ppt/presentation.xml");
    let before_prefix = before_xml.split("<p:sldIdLst>").next().unwrap();
    let after_prefix = after_xml.split("<p:sldIdLst>").next().unwrap();
    let before_suffix = before_xml.split("</p:sldIdLst>").nth(1).unwrap();
    let after_suffix = after_xml.split("</p:sldIdLst>").nth(1).unwrap();
    assert_eq!(
        before_prefix, after_prefix,
        "the bytes before the list are kept"
    );
    assert_eq!(
        before_suffix, after_suffix,
        "the bytes after the list are kept"
    );
    assert!(after_xml.contains(
        r#"<p:sldIdLst><p:sldId id="257" r:id="rId2"/><p:sldId id="258" r:id="rId3"/><p:sldId id="256" r:id="rId1"/></p:sldIdLst>"#
    ));
    assert_eq!(
        part_hash(&before, "ppt/_rels/presentation.xml.rels"),
        part_hash(&after, "ppt/_rels/presentation.xml.rels"),
        "presentation relationships are untouched"
    );
    assert_eq!(
        part_hash(&before, "[Content_Types].xml"),
        part_hash(&after, "[Content_Types].xml"),
        "content types are untouched"
    );

    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    let names = reopened
        .presentation()
        .slides()
        .iter()
        .map(tiangong_pptx::Slide::name)
        .collect::<Vec<_>>();
    assert_eq!(names, [Some("Second"), Some("Third"), Some("First")]);
}

#[test]
fn duplicating_a_slide_copies_its_part_with_new_ids() {
    let presentation_xml = presentation(&[(256, "rId1"), (257, "rId2")], &[], None);
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        ("rId2", SLIDE_RELATIONSHIP, "slides/slide2.xml"),
    ]);
    let slide1_rels = relationships(&[
        ("rId2", IMAGE_RELATIONSHIP, "../media/image1.png"),
        (
            "rId4",
            NOTES_SLIDE_RELATIONSHIP,
            "../notesSlides/notesSlide1.xml",
        ),
        (
            "rId5",
            SLIDE_LAYOUT_RELATIONSHIP,
            "../slideLayouts/slideLayout1.xml",
        ),
    ]);
    let source_shapes = format!(
        "{}{}",
        marked_text_box(2, "T", "Duplicated"),
        picture(3, "Logo", "rId2", (0, 0), (100, 100))
    );
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("Source"), &source_shapes),
        )
        .relationships_for("ppt/slides/slide1.xml", &slide1_rels)
        .part(
            "ppt/slides/slide2.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("Other"), &marked_text_box(2, "T", "Other text")),
        )
        .part(
            "ppt/notesSlides/notesSlide1.xml",
            NOTES_SLIDE_CONTENT_TYPE,
            &notes("<a:p><a:r><a:t>One note</a:t></a:r></a:p>"),
        )
        .part(
            "ppt/slideLayouts/slideLayout1.xml",
            SLIDE_LAYOUT_CONTENT_TYPE,
            &slide_layout("Layout"),
        )
        .raw_part("ppt/media/image1.png", b"PNG-bytes")
        .build();
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");

    let new_index = editor.duplicate_slide(0).expect("the slide is duplicated");
    assert_eq!(new_index, 1);
    assert_eq!(editor.slide_count(), 3);
    assert_eq!(
        editor.slide_part(1),
        Some("ppt/slides/slide3.xml"),
        "a new part name is allocated"
    );
    assert_eq!(
        editor.shape_ids(1).expect("the copy is readable"),
        ["2", "3"]
    );

    let saved = editor.package().expect("the save builds");
    let after = parts(&saved);
    assert_eq!(
        before.get("ppt/slides/slide1.xml"),
        after.get("ppt/slides/slide1.xml"),
        "the source slide is untouched"
    );
    assert_eq!(
        before.get("ppt/slides/slide2.xml"),
        after.get("ppt/slides/slide2.xml"),
        "the other slide is untouched"
    );
    assert!(
        after.contains_key("ppt/slides/slide3.xml"),
        "the copied part is added"
    );
    let presentation_xml = part_text(&after, "ppt/presentation.xml");
    assert!(
        presentation_xml.contains(
            r#"<p:sldIdLst><p:sldId id="256" r:id="rId1"/><p:sldId id="258" r:id="rId3"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst>"#
        ),
        "{presentation_xml}"
    );
    let rels_xml = part_text(&after, "ppt/_rels/presentation.xml.rels");
    assert!(rels_xml.contains(r#"Id="rId3""#));
    assert!(rels_xml.contains(r#"Target="slides/slide3.xml""#));
    let content_types = part_text(&after, "[Content_Types].xml");
    assert!(content_types.contains(r#"PartName="/ppt/slides/slide3.xml""#));

    // The copy keeps the image and layout relationships under new ids but not
    // the shared notes part.
    let copy_rels = part_text(&after, "ppt/slides/_rels/slide3.xml.rels");
    assert!(!copy_rels.contains("notesSlide1.xml"), "{copy_rels}");
    assert!(copy_rels.contains(r#"Id="rId6""#), "{copy_rels}");
    assert!(copy_rels.contains(r#"Id="rId7""#), "{copy_rels}");
    assert!(!copy_rels.contains(r#"Id="rId5""#), "{copy_rels}");
    let copy_xml = part_text(&after, "ppt/slides/slide3.xml");
    assert!(copy_xml.contains(r#"r:embed="rId6""#), "{copy_xml}");
    assert!(!copy_xml.contains(r#"r:embed="rId2""#), "{copy_xml}");

    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    let slides = reopened.presentation().slides();
    assert_eq!(slides.len(), 3);
    assert_eq!(slides[0].text(), "Duplicated");
    assert_eq!(slides[1].text(), "Duplicated");
    assert_eq!(slides[2].text(), "Other text");
    assert!(slides[0].notes().is_some(), "the source keeps its notes");
    assert!(
        slides[1].notes().is_none(),
        "the copy does not share the source's notes part"
    );
    let tiangong_pptx::Shape::Picture(copied_picture) = &slides[1].shapes()[1] else {
        panic!("the copied picture is still a picture");
    };
    assert_eq!(copied_picture.media_part(), Some("ppt/media/image1.png"));
}

#[test]
fn picture_image_replacement_updates_media_bytes_only() {
    let shapes = format!(
        "{}{}",
        marked_text_box(2, "Title", "Text stays"),
        picture(3, "Logo", "rId2", (0, 0), (100, 100))
    );
    let slide_rels = relationships(&[("rId2", IMAGE_RELATIONSHIP, "../media/image1.png")]);
    let presentation_xml = presentation(&[(256, "rId1")], &[], None);
    let rels = relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]);
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, &shapes),
        )
        .relationships_for("ppt/slides/slide1.xml", &slide_rels)
        .raw_part("ppt/media/image1.png", b"PNG-bytes")
        .build();
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    editor
        .replace_picture_image(0, "3", b"replacement-bytes")
        .expect("the image bytes are replaced");

    let saved = editor.package().expect("the save builds");
    let after = parts(&saved);
    assert_only_changed(&before, &after, &["ppt/media/image1.png"]);
    assert_eq!(
        after.get("ppt/media/image1.png"),
        Some(&b"replacement-bytes".to_vec())
    );
    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    let tiangong_pptx::Shape::Picture(picture) =
        &reopened.presentation().slide(0).unwrap().shapes()[1]
    else {
        panic!("the picture is still a picture");
    };
    assert_eq!(picture.blip_relationship_id(), Some("rId2"));
    assert_eq!(picture.media_part(), Some("ppt/media/image1.png"));

    assert!(matches!(
        editor.replace_picture_image(0, "3", b""),
        Err(PptxEditError::InvalidImage { .. })
    ));
    assert!(matches!(
        editor.replace_picture_image(0, "2", b"bytes"),
        Err(PptxEditError::Unsupported { .. })
    ));
    assert!(matches!(
        editor.replace_picture_image(0, "9", b"bytes"),
        Err(PptxEditError::ShapeNotFound { .. })
    ));
}

#[test]
fn slide_and_presentation_replacement_report_occurrence_counts() {
    let first = slide(
        None,
        None,
        &format!(
            "{}{}",
            marked_text_box(2, "A", "x x"),
            marked_text_box(3, "B", "x")
        ),
    );
    let second = slide(None, None, &marked_text_box(2, "C", "x"));
    let package = two_slide_deck(&first, &second);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    assert_eq!(
        editor
            .replace_text_in_slide(0, "x", "y")
            .expect("the slide replacement works"),
        3
    );
    assert_eq!(
        editor
            .replace_text_in_presentation("x", "z")
            .expect("the presentation replacement works"),
        1
    );
    let saved = editor.package().expect("the save builds");
    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    assert_eq!(reopened.presentation().slide(0).unwrap().text(), "y y\ny");
    assert_eq!(reopened.presentation().slide(1).unwrap().text(), "z");
    assert_eq!(
        editor
            .replace_text_in_presentation("absent", "nothing")
            .expect("a missing search is not an error"),
        0
    );
}

#[test]
fn save_to_file_replaces_the_destination_and_leaves_no_temporary_files() {
    let package = single_slide_deck(&slide(None, None, &marked_text_box(2, "T", "Before")));
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("deck.pptx");
    std::fs::write(&path, &package).expect("the deck is written");

    let mut editor = PptxEditor::open_file(&path).expect("the deck opens");
    editor
        .replace_text_in_shape(0, "2", "Before", "After")
        .expect("the text is replaced");
    editor
        .save_to_file(&path)
        .expect("the save replaces the destination");

    let saved = std::fs::read(&path).expect("the saved deck is readable");
    let reopened = import_pptx(Cursor::new(&saved)).expect("the saved deck re-imports");
    assert_eq!(reopened.presentation().slide(0).unwrap().text(), "After");

    // The DOCX-compatible names produce the same fidelity copy.
    let mut bytes = Vec::new();
    editor
        .write_fidelity_copy(&mut bytes)
        .expect("the fidelity copy is written to a buffer");
    assert_eq!(bytes, saved);
    let copy = directory.path().join("copy.pptx");
    editor
        .write_fidelity_copy_file(&copy)
        .expect("the fidelity copy is written to a file");
    let copied = std::fs::read(&copy).expect("the copy is readable");
    assert_eq!(copied, saved);
    assert!(temporary_leftovers(directory.path()).is_empty());

    // A destination that cannot be written keeps the previous bytes and leaves
    // no temporary file either.
    let previous = std::fs::read(&path).expect("the deck is readable");
    assert!(matches!(
        editor.save_to_file(directory.path().join("missing").join("deck.pptx")),
        Err(PptxEditError::MissingParentDirectory(_))
    ));
    assert_eq!(
        std::fs::read(&path).expect("the deck is readable"),
        previous
    );
    assert!(matches!(
        editor.save_to_file(directory.path()),
        Err(PptxEditError::InvalidDestination(_))
    ));
    assert!(temporary_leftovers(directory.path()).is_empty());
}

#[test]
fn masters_layouts_themes_and_notes_stay_byte_identical_across_an_edit_session() {
    let package = rich_deck();
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");

    assert_eq!(
        editor
            .replace_text_in_slide(0, "First", "Edited")
            .expect("text replacement works"),
        1
    );
    editor
        .edit_shape_geometry(
            1,
            "3",
            ShapeGeometryEdit::new()
                .with_offset(Point::new(Emu::new(10), Emu::new(20)))
                .with_rotation(600_000),
        )
        .expect("picture geometry is editable");
    assert_eq!(editor.duplicate_slide(0).expect("duplicate works"), 1);
    editor.move_slide(1, 2).expect("move works");
    editor
        .replace_picture_image(1, "3", b"new image bytes")
        .expect("image replacement works");
    editor.delete_slide(2).expect("deleting a slide works");

    let saved = editor.package().expect("the session save builds");
    let after = parts(&saved);
    for protected in [
        "ppt/slideLayouts/slideLayout1.xml",
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        "ppt/slideMasters/slideMaster1.xml",
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "ppt/theme/theme1.xml",
        "ppt/notesMasters/notesMaster1.xml",
        "ppt/notesMasters/_rels/notesMaster1.xml.rels",
        "ppt/notesSlides/notesSlide1.xml",
        "ppt/notesSlides/_rels/notesSlide1.xml.rels",
    ] {
        assert_eq!(
            part_hash(&before, protected),
            part_hash(&after, protected),
            "{protected} is never modified"
        );
    }

    let reopened = import_pptx(Cursor::new(&saved)).expect("the session save re-imports");
    assert_eq!(reopened.presentation().slides().len(), 2);
    assert_eq!(
        reopened.presentation().slide(0).unwrap().text(),
        "Edited text"
    );
    let notes = reopened
        .presentation()
        .slide(0)
        .unwrap()
        .notes()
        .expect("the source notes survive");
    assert_eq!(notes.text(), "Speaker note");
    assert_eq!(
        reopened.presentation().slide_size().unwrap().width(),
        Emu::new(12_192_000)
    );
}

#[test]
fn transitions_and_animations_are_preserved_when_text_is_edited() {
    let shapes = marked_text_box(2, "T", "Before");
    let slide_xml = support::slide_with_extras(
        None,
        None,
        &shapes,
        r#"<p:transition spd="slow"/><p:timing><p:tnLst/></p:timing>"#,
    );
    let package = single_slide_deck(&slide_xml);
    let before = parts(&package);
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    editor
        .replace_text_in_shape(0, "2", "Before", "After")
        .expect("the text is replaced");
    let saved = editor.package().expect("the save builds");
    let after = parts(&saved);
    let after_xml = part_text(&after, "ppt/slides/slide1.xml");
    assert!(after_xml.contains(r#"<p:transition spd="slow"/>"#));
    assert!(after_xml.contains(r#"<p:timing><p:tnLst/></p:timing>"#));
    // Restoring the text restores the part byte for byte, so the animation,
    // transition and every other byte were only ever copied.
    let restored = after_xml.replace("<a:t>After</a:t>", "<a:t>Before</a:t>");
    assert_eq!(part_text(&before, "ppt/slides/slide1.xml"), restored);
}

#[test]
fn a_changed_part_keeps_its_byte_order_mark() {
    let slide_xml = format!(
        "\u{feff}{}",
        slide(None, None, &marked_text_box(2, "T", "Before"))
    );
    let package = single_slide_deck(&slide_xml);
    let before = parts(&package);
    assert!(
        before["ppt/slides/slide1.xml"].starts_with(&[0xEF, 0xBB, 0xBF]),
        "the fixture has a byte order mark"
    );
    let mut editor = PptxEditor::open_package(Cursor::new(&package)).expect("the deck opens");
    editor
        .replace_text_in_shape(0, "2", "Before", "After")
        .expect("the text is replaced");
    let saved = editor.package().expect("the save builds");
    let after = parts(&saved);
    let slide = &after["ppt/slides/slide1.xml"];
    assert!(
        slide.starts_with(&[0xEF, 0xBB, 0xBF]),
        "the rewritten part keeps its byte order mark"
    );
    assert!(
        std::str::from_utf8(&slide[3..])
            .expect("the part is UTF-8")
            .contains("<a:t>After</a:t>")
    );
    let reopened = import_pptx(Cursor::new(&saved)).expect("the save re-imports");
    assert_eq!(reopened.presentation().slide(0).unwrap().text(), "After");
}
