// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Deterministic synthetic-package tests for the read-only PPTX importer.

mod support;

use std::io::Cursor;

use sha2::{Digest, Sha256};
use support::{
    CHART_RELATIONSHIP, Deck, IMAGE_RELATIONSHIP, MACRO_PRESENTATION_CONTENT_TYPE,
    NOTES_MASTER_CONTENT_TYPE, NOTES_MASTER_RELATIONSHIP, NOTES_SLIDE_CONTENT_TYPE,
    NOTES_SLIDE_RELATIONSHIP, PRESENTATION_CONTENT_TYPE, SLIDE_CONTENT_TYPE,
    SLIDE_LAYOUT_CONTENT_TYPE, SLIDE_LAYOUT_RELATIONSHIP, SLIDE_MASTER_CONTENT_TYPE,
    SLIDE_MASTER_RELATIONSHIP, SLIDE_RELATIONSHIP, THEME_CONTENT_TYPE, THEME_RELATIONSHIP,
    VIDEO_RELATIONSHIP, chart_frame, connector, content_types, group, notes, notes_master, picture,
    presentation, relationships, relationships_part_name, root_relationships, sample_paragraphs,
    slide, slide_layout, slide_master, slide_with_extras, table_frame, text_box, theme, zip_parts,
};
use tiangong_pptx::{
    Color, Emu, GraphicFrameKind, ImportedPptx, PptxError, PptxRelationshipKind, PreservedPartKind,
    RunKind, Shape, ShapeKind, TextAlignment, import_pptx, import_pptx_file,
};

/// Imports a built package.
fn import(package: &[u8]) -> ImportedPptx {
    import_pptx(Cursor::new(package)).expect("the synthetic package imports")
}

/// A package with one slide in `ppt/slides/slide1.xml`.
fn single_slide_deck(slide_xml: &str, slide_rels: Option<&str>) -> Deck {
    let presentation_xml = presentation(&[(256, "rId1")], &[], None);
    let rels = relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]);
    let deck = Deck::new(&presentation_xml, &rels).part(
        "ppt/slides/slide1.xml",
        SLIDE_CONTENT_TYPE,
        slide_xml,
    );
    match slide_rels {
        Some(slide_rels) => deck.relationships_for("ppt/slides/slide1.xml", slide_rels),
        None => deck,
    }
}

/// Returns the warning messages of an import.
fn messages(imported: &ImportedPptx) -> Vec<&str> {
    imported
        .warnings()
        .iter()
        .map(|warning| warning.message())
        .collect()
}

#[test]
fn minimal_presentation_decodes_slide_size_shape_and_text() {
    let shapes = text_box(
        2,
        "Title 1",
        (914_400, 457_200),
        (6_096_000, 1_143_000),
        sample_paragraphs(),
    );
    let package = single_slide_deck(&slide(None, None, &shapes), None).build();
    let imported = import(&package);
    assert_eq!(imported.package(), package.as_slice());

    let presentation = imported.presentation();
    assert_eq!(presentation.main_part(), "ppt/presentation.xml");
    let size = presentation
        .slide_size()
        .expect("the slide size is declared");
    assert_eq!(size.width(), Emu::new(12_192_000));
    assert_eq!(size.height(), Emu::new(6_858_000));
    assert_eq!(size.kind(), Some("screen16x9"));

    assert_eq!(presentation.slides().len(), 1);
    let slide = presentation.slide(0).expect("the first slide exists");
    assert_eq!(slide.index(), 0);
    assert_eq!(slide.part_name(), "ppt/slides/slide1.xml");
    assert!(!slide.hidden());
    assert_eq!(slide.shapes().len(), 1);

    let shape = &slide.shapes()[0];
    assert_eq!(shape.kind(), ShapeKind::AutoShape);
    assert_eq!(shape.id(), Some("2"));
    assert_eq!(shape.name(), Some("Title 1"));
    let transform = shape.transform();
    assert_eq!(
        transform.offset(),
        Some(tiangong_pptx::Point::new(
            Emu::new(914_400),
            Emu::new(457_200)
        ))
    );
    assert_eq!(transform.width(), Some(Emu::new(6_096_000)));
    assert_eq!(transform.height(), Some(Emu::new(1_143_000)));
    assert_eq!(transform.rotation(), None);

    let Shape::AutoShape(auto) = shape else {
        panic!("a p:sp becomes an AutoShape");
    };
    assert_eq!(auto.preset(), Some("rect"));
    let text = auto.text().expect("the shape has a text body");
    assert_eq!(text.paragraphs().len(), 2);

    let first = &text.paragraphs()[0];
    assert_eq!(first.level(), 0);
    assert_eq!(first.alignment(), None);
    assert_eq!(first.text(), "Hello world");
    assert_eq!(first.runs().len(), 2);
    let bold = &first.runs()[0];
    assert_eq!(bold.kind(), &RunKind::Text);
    assert_eq!(bold.text(), "Hello ");
    assert_eq!(bold.properties().bold(), Some(true));
    assert_eq!(bold.properties().size(), Some(1800));
    assert_eq!(
        bold.properties().color(),
        Some(&Color::Rgb("FF0000".to_owned()))
    );
    assert_eq!(bold.properties().font(), Some("Arial"));
    assert_eq!(first.runs()[1].text(), "world");
    assert_eq!(first.runs()[1].properties().italic(), Some(true));

    let second = &text.paragraphs()[1];
    assert_eq!(second.level(), 1);
    assert_eq!(second.alignment(), Some(&TextAlignment::Center));
    assert_eq!(second.runs()[1].kind(), &RunKind::LineBreak);
    assert_eq!(second.runs()[1].text(), "\n");
    assert_eq!(second.text(), "Line1\nLine2");
    assert_eq!(text.text(), "Hello world\nLine1\nLine2");
    assert_eq!(slide.text(), "Hello world\nLine1\nLine2");

    assert!(
        imported.warnings().is_empty(),
        "a minimal deck has nothing to warn about: {:?}",
        messages(&imported)
    );
}

/// Entity references inside a run resolve to their characters.
///
/// quick-xml 0.41 emits each reference as a separate `Event::GeneralRef`, so a
/// run whose text contains `&amp;` arrives split into three events. The
/// importer must still produce one text run.
#[test]
fn entity_references_in_run_text_resolve() {
    let paragraphs = r#"<a:p><a:r><a:t>a&amp;b&lt;c&gt;</a:t></a:r></a:p><a:p><a:r><a:t>&#65;&#x42;</a:t></a:r></a:p>"#;
    let deck = single_slide_deck(
        &slide(
            None,
            None,
            &text_box(2, "Box", (0, 0), (1_000_000, 1_000_000), paragraphs),
        ),
        None,
    );
    let imported = import(&deck.build());
    let slide = imported.presentation().slides().first().unwrap();
    let shape = slide.shapes().first().unwrap();
    let Shape::AutoShape(auto) = shape else {
        panic!("a p:sp becomes an AutoShape");
    };
    let text = auto.text().expect("the shape has a text body");
    assert_eq!(text.paragraphs()[0].text(), "a&b<c>");
    assert_eq!(text.paragraphs()[1].text(), "AB");
}

/// An undeclared entity stays an error rather than being dropped.
#[test]
fn an_unknown_reference_in_a_run_is_rejected() {
    let paragraphs = r#"<a:p><a:r><a:t>a&unknown;b</a:t></a:r></a:p>"#;
    let deck = single_slide_deck(
        &slide(
            None,
            None,
            &text_box(2, "Box", (0, 0), (1_000_000, 1_000_000), paragraphs),
        ),
        None,
    );
    let error = import_pptx(Cursor::new(deck.build())).unwrap_err();
    assert!(matches!(error, PptxError::InvalidXml { .. }), "{error:?}");
    assert!(error.to_string().contains("unrecognized entity"), "{error}");
}

#[test]
fn slides_keep_presentation_order_hidden_flag_and_z_order() {
    let presentation_xml = presentation(&[(256, "rId1"), (257, "rId2"), (258, "rId3")], &[], None);
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        ("rId2", SLIDE_RELATIONSHIP, "slides/slide2.xml"),
        ("rId3", SLIDE_RELATIONSHIP, "slides/slide3.xml"),
    ]);
    let back = text_box(2, "Back", (0, 0), (100, 100), "<a:p/>");
    let front = text_box(3, "Front", (100, 100), (100, 100), "<a:p/>");
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, Some("First"), &format!("{back}{front}")),
        )
        .part(
            "ppt/slides/slide2.xml",
            SLIDE_CONTENT_TYPE,
            &slide(Some("0"), Some("Hidden"), ""),
        )
        .part(
            "ppt/slides/slide3.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, ""),
        )
        .build();
    let imported = import(&package);
    let presentation = imported.presentation();
    let names: Vec<Option<&str>> = presentation
        .slides()
        .iter()
        .map(tiangong_pptx::Slide::name)
        .collect();
    assert_eq!(names, [Some("First"), Some("Hidden"), None]);
    let parts: Vec<&str> = presentation
        .slides()
        .iter()
        .map(tiangong_pptx::Slide::part_name)
        .collect();
    assert_eq!(
        parts,
        [
            "ppt/slides/slide1.xml",
            "ppt/slides/slide2.xml",
            "ppt/slides/slide3.xml"
        ]
    );
    assert!(!presentation.slides()[0].hidden());
    assert!(presentation.slides()[1].hidden(), "show=\"0\" is hidden");
    assert!(!presentation.slides()[2].hidden());
    // Document order is z-order: the last shape is on top.
    let shape_names: Vec<Option<&str>> = presentation.slides()[0]
        .shapes()
        .iter()
        .map(Shape::name)
        .collect();
    assert_eq!(shape_names, [Some("Back"), Some("Front")]);
}

#[test]
fn picture_resolves_blip_relationship_and_preserves_media() {
    let shapes = picture(2, "Logo", "rId2", (10, 20), (300, 400));
    let slide_rels = relationships(&[("rId2", IMAGE_RELATIONSHIP, "../media/image1.png")]);
    let package = single_slide_deck(&slide(None, None, &shapes), Some(&slide_rels))
        .raw_part("ppt/media/image1.png", b"\x89PNG\r\n\x1a\n")
        .build();
    let imported = import(&package);
    assert_eq!(imported.package(), package.as_slice());
    let slide = imported.presentation().slide(0).unwrap();
    assert_eq!(slide.relationships().len(), 1);
    let relationship = &slide.relationships()[0];
    assert_eq!(relationship.id(), "rId2");
    assert_eq!(relationship.kind(), &PptxRelationshipKind::Image);
    assert_eq!(relationship.target(), "ppt/media/image1.png");

    let Shape::Picture(picture) = &slide.shapes()[0] else {
        panic!("a p:pic becomes a Picture");
    };
    assert_eq!(picture.blip_relationship_id(), Some("rId2"));
    assert_eq!(picture.media_part(), Some("ppt/media/image1.png"));
    assert_eq!(picture.common().id(), Some("2"));

    let preserved = imported.preserved_parts();
    assert!(
        preserved
            .iter()
            .any(|part| part.part() == "ppt/media/image1.png"
                && part.kind() == &PreservedPartKind::Image
                && part.scope() == Some("ppt/slides/slide1.xml"))
    );
    // The image bytes are preserved and reported, never decoded.
    let messages = messages(&imported);
    assert!(
        messages.iter().any(
            |message| message.contains("preserved") && message.contains("ppt/media/image1.png")
        ),
        "{messages:?}"
    );
}

#[test]
fn group_children_stay_nested_with_their_own_transforms() {
    let children = format!(
        "{}{}",
        text_box(3, "Child A", (10, 20), (100, 200), "<a:p/>"),
        text_box(4, "Child B", (30, 40), (300, 400), "<a:p/>")
    );
    let shapes = group(2, "Group 1", (1000, 2000), (5000, 6000), &children);
    let package = single_slide_deck(&slide(None, None, &shapes), None).build();
    let imported = import(&package);
    let slide = imported.presentation().slide(0).unwrap();
    assert_eq!(slide.shapes().len(), 1, "the group is one top-level shape");
    let Shape::Group(group) = &slide.shapes()[0] else {
        panic!("a p:grpSp becomes a Group");
    };
    assert_eq!(group.common().name(), Some("Group 1"));
    assert_eq!(group.common().transform().x(), Some(Emu::new(1000)));
    assert_eq!(group.common().transform().height(), Some(Emu::new(6000)));
    assert_eq!(group.children().len(), 2, "children are not flattened");
    assert_eq!(group.children()[0].name(), Some("Child A"));
    assert_eq!(
        group.children()[0].transform().offset(),
        Some(tiangong_pptx::Point::new(Emu::new(10), Emu::new(20)))
    );
    assert_eq!(group.children()[1].name(), Some("Child B"));
    assert_eq!(group.children()[1].transform().width(), Some(Emu::new(300)));
}

#[test]
fn chart_graphic_frame_is_recorded_preserved_with_a_warning() {
    let shapes = chart_frame(2, "Chart 1", "rId3", (0, 0), (1000, 1000));
    let slide_rels = relationships(&[("rId3", CHART_RELATIONSHIP, "../charts/chart1.xml")]);
    let package = single_slide_deck(&slide(None, None, &shapes), Some(&slide_rels))
        // Deliberately invalid chart XML: it must never reach an XML parser.
        .raw_part("ppt/charts/chart1.xml", b"<not-even-xml")
        .build();
    let imported = import(&package);
    let slide = imported.presentation().slide(0).unwrap();
    let Shape::GraphicFrame(frame) = &slide.shapes()[0] else {
        panic!("a p:graphicFrame becomes a GraphicFrame");
    };
    assert_eq!(frame.kind(), &GraphicFrameKind::Chart);
    assert_eq!(frame.relationship_id(), Some("rId3"));
    assert_eq!(frame.target_part(), Some("ppt/charts/chart1.xml"));
    assert!(imported.preserved_parts().iter().any(|part| {
        part.part() == "ppt/charts/chart1.xml" && part.kind() == &PreservedPartKind::Chart
    }));
    let messages = messages(&imported);
    assert!(
        messages.iter().any(|message| {
            message.contains("chart part ppt/charts/chart1.xml") && message.contains("preserved")
        }),
        "{messages:?}"
    );
}

#[test]
fn notes_expose_speaker_text_and_the_notes_master_relationship() {
    let presentation_xml = presentation(&[(256, "rId1")], &[], Some("rId5"));
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        (
            "rId5",
            NOTES_MASTER_RELATIONSHIP,
            "notesMasters/notesMaster1.xml",
        ),
    ]);
    let speaker = r#"<a:p><a:r><a:t>Speaker note</a:t></a:r></a:p><a:p><a:r><a:t>Second line</a:t></a:r></a:p>"#;
    let slide_rels = relationships(&[(
        "rId1",
        NOTES_SLIDE_RELATIONSHIP,
        "../notesSlides/notesSlide1.xml",
    )]);
    let notes_rels = relationships(&[(
        "rId1",
        NOTES_MASTER_RELATIONSHIP,
        "../notesMasters/notesMaster1.xml",
    )]);
    let notes_master_rels = relationships(&[("rId1", THEME_RELATIONSHIP, "../theme/theme1.xml")]);
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, ""),
        )
        .relationships_for("ppt/slides/slide1.xml", &slide_rels)
        .part(
            "ppt/notesSlides/notesSlide1.xml",
            NOTES_SLIDE_CONTENT_TYPE,
            &notes(speaker),
        )
        .relationships_for("ppt/notesSlides/notesSlide1.xml", &notes_rels)
        .part(
            "ppt/notesMasters/notesMaster1.xml",
            NOTES_MASTER_CONTENT_TYPE,
            &notes_master("Notes Master"),
        )
        .relationships_for("ppt/notesMasters/notesMaster1.xml", &notes_master_rels)
        .part(
            "ppt/theme/theme1.xml",
            THEME_CONTENT_TYPE,
            &theme("Office Theme"),
        )
        .build();
    let imported = import(&package);
    let presentation = imported.presentation();
    let notes = presentation
        .slide(0)
        .unwrap()
        .notes()
        .expect("the slide has notes");
    assert_eq!(notes.part_name(), "ppt/notesSlides/notesSlide1.xml");
    assert_eq!(notes.paragraphs().len(), 2);
    assert_eq!(notes.text(), "Speaker note\nSecond line");
    assert!(
        notes.has_slide_number(),
        "the sldNum placeholder is flagged"
    );
    assert!(
        notes
            .relationships()
            .iter()
            .any(|relationship| relationship.kind() == &PptxRelationshipKind::NotesMaster),
        "the notes master relationship is recorded on the notes part"
    );

    let notes_master = presentation.notes_master().expect("a notes master");
    assert_eq!(
        notes_master.part_name(),
        "ppt/notesMasters/notesMaster1.xml"
    );
    assert_eq!(notes_master.name(), Some("Notes Master"));
    assert_eq!(notes_master.theme_part(), Some("ppt/theme/theme1.xml"));

    let messages = messages(&imported);
    assert!(
        messages
            .iter()
            .any(|message| message.contains("slide-number placeholder")),
        "{messages:?}"
    );
}

#[test]
fn layout_master_chain_and_theme_are_resolved_per_slide() {
    let presentation_xml = presentation(&[(256, "rId1")], &["rId2"], None);
    let rels = relationships(&[
        ("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml"),
        (
            "rId2",
            SLIDE_MASTER_RELATIONSHIP,
            "slideMasters/slideMaster1.xml",
        ),
        ("rId3", THEME_RELATIONSHIP, "theme/theme1.xml"),
    ]);
    let slide_rels = relationships(&[(
        "rId1",
        SLIDE_LAYOUT_RELATIONSHIP,
        "../slideLayouts/slideLayout1.xml",
    )]);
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
    let package = Deck::new(&presentation_xml, &rels)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, ""),
        )
        .relationships_for("ppt/slides/slide1.xml", &slide_rels)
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
        .build();
    let imported = import(&package);
    let presentation = imported.presentation();

    let masters = presentation.masters();
    assert_eq!(masters.len(), 1);
    let master = &masters[0];
    assert_eq!(master.part_name(), "ppt/slideMasters/slideMaster1.xml");
    assert_eq!(master.name(), Some("Office Theme"));
    assert_eq!(master.theme_part(), Some("ppt/theme/theme1.xml"));
    assert_eq!(master.layout_parts(), ["ppt/slideLayouts/slideLayout1.xml"]);
    assert_eq!(
        master.background(),
        Some(&tiangong_pptx::Background::Solid(Color::Rgb(
            "1F3864".to_owned()
        )))
    );

    let slide = presentation.slide(0).unwrap();
    let layout = slide.layout().expect("the slide chain is exposed");
    assert_eq!(layout.part_name(), "ppt/slideLayouts/slideLayout1.xml");
    assert_eq!(layout.name(), Some("Title and Content"));
    assert_eq!(
        layout.master_part(),
        Some("ppt/slideMasters/slideMaster1.xml")
    );
    assert_eq!(layout.theme_part(), Some("ppt/theme/theme1.xml"));
    assert_eq!(
        slide.layout_part(),
        Some("ppt/slideLayouts/slideLayout1.xml")
    );
    assert_eq!(
        slide.master_part(),
        Some("ppt/slideMasters/slideMaster1.xml")
    );

    let theme = presentation.theme().expect("the presentation theme");
    assert_eq!(theme.part_name(), "ppt/theme/theme1.xml");
    assert_eq!(theme.name(), Some("Office Theme"));
    assert_eq!(theme.colors().get("dk1"), Some("000000"));
    assert_eq!(theme.colors().get("lt1"), Some("FFFFFF"));
    assert_eq!(theme.colors().get("dk2"), Some("44546A"));
    assert_eq!(theme.colors().get("lt2"), Some("E7E6E6"));
    assert_eq!(theme.colors().get("accent1"), Some("4472C4"));
    assert_eq!(theme.colors().get("accent6"), Some("70AD47"));
    assert_eq!(theme.colors().entries().len(), 12);
    assert_eq!(theme.major_font_latin(), Some("Calibri Light"));
    assert_eq!(theme.minor_font_latin(), Some("Calibri"));
}

#[test]
fn custom_presentation_and_slide_part_names_resolve_through_relationships() {
    let presentation_xml = presentation(&[(256, "rId1")], &[], None);
    let rels = relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/a.xml")]);
    let slide_rels = relationships(&[("rId1", SLIDE_LAYOUT_RELATIONSHIP, "../layouts/l.xml")]);
    let layout_rels = relationships(&[("rId1", SLIDE_MASTER_RELATIONSHIP, "../masters/m.xml")]);
    let package = Deck::new(&presentation_xml, &rels)
        .main_part("custom/pres.xml")
        .part(
            "custom/slides/a.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, ""),
        )
        .relationships_for("custom/slides/a.xml", &slide_rels)
        .part(
            "custom/layouts/l.xml",
            SLIDE_LAYOUT_CONTENT_TYPE,
            &slide_layout("Custom Layout"),
        )
        .relationships_for("custom/layouts/l.xml", &layout_rels)
        .part(
            "custom/masters/m.xml",
            SLIDE_MASTER_CONTENT_TYPE,
            &slide_master("Custom Master"),
        )
        .build();
    let imported = import(&package);
    let presentation = imported.presentation();
    assert_eq!(presentation.main_part(), "custom/pres.xml");
    let slide = presentation.slide(0).unwrap();
    assert_eq!(slide.part_name(), "custom/slides/a.xml");
    let layout = slide.layout().expect("a layout");
    assert_eq!(layout.part_name(), "custom/layouts/l.xml");
    assert_eq!(layout.name(), Some("Custom Layout"));
    assert_eq!(layout.master_part(), Some("custom/masters/m.xml"));
}

#[test]
fn malformed_packages_are_reported_with_specific_errors() {
    assert!(matches!(
        import_pptx(Cursor::new(b"not a zip archive".to_vec())).unwrap_err(),
        PptxError::InvalidZip(_)
    ));

    let valid = single_slide_deck(&slide(None, None, ""), None).build();
    let truncated = valid[..valid.len() / 2].to_vec();
    assert!(
        matches!(
            import_pptx(Cursor::new(truncated)).unwrap_err(),
            PptxError::InvalidZip(_)
        ),
        "a truncated archive must fail as a ZIP error"
    );

    // A root relationship part without an officeDocument relationship.
    let package = zip_parts(&[
        (
            "[Content_Types].xml",
            content_types(&[("ppt/presentation.xml", PRESENTATION_CONTENT_TYPE)]).as_bytes(),
        ),
        (
            "_rels/.rels",
            relationships(&[("rId1", THEME_RELATIONSHIP, "ppt/theme/theme1.xml")]).as_bytes(),
        ),
        (
            "ppt/presentation.xml",
            presentation(&[], &[], None).as_bytes(),
        ),
    ]);
    assert!(matches!(
        import_pptx(Cursor::new(package)).unwrap_err(),
        PptxError::MissingMainDocumentRelationship
    ));

    // Well-formed XML that is not a presentation part.
    let wrong_root = r#"<?xml version="1.0"?><p:foo xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#;
    let package = Deck::new(wrong_root, &relationships(&[])).build();
    assert!(matches!(
        import_pptx(Cursor::new(package)).unwrap_err(),
        PptxError::InvalidPackage { part, .. } if part == "ppt/presentation.xml"
    ));

    // Truncated XML inside the presentation part.
    let broken = r#"<?xml version="1.0"?><p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldIdLst>"#;
    let package = Deck::new(broken, &relationships(&[])).build();
    assert!(matches!(
        import_pptx(Cursor::new(package)).unwrap_err(),
        PptxError::InvalidXml { part, .. } if part == "ppt/presentation.xml"
    ));

    // A slide relationship whose slide part is missing.
    let presentation_xml = presentation(&[(256, "rId1")], &[], None);
    let rels = relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/missing.xml")]);
    let package = Deck::new(&presentation_xml, &rels).build();
    assert!(matches!(
        import_pptx(Cursor::new(package)).unwrap_err(),
        PptxError::MissingPart { part } if part == "ppt/slides/missing.xml"
    ));

    // A presentation part that declares slides but has no relationships part.
    let package = Deck::new(&presentation_xml, &relationships(&[]))
        .without_relationships()
        .build();
    assert!(matches!(
        import_pptx(Cursor::new(package)).unwrap_err(),
        PptxError::MissingPart { part } if part == "ppt/_rels/presentation.xml.rels"
    ));

    // An oversized [Content_Types].xml part.
    let mut oversized = content_types(&[("ppt/presentation.xml", PRESENTATION_CONTENT_TYPE)]);
    oversized.push_str(&" ".repeat(1024 * 1024 + 1));
    let package = zip_parts(&[
        ("[Content_Types].xml", oversized.as_bytes()),
        (
            "_rels/.rels",
            root_relationships("ppt/presentation.xml").as_bytes(),
        ),
        (
            "ppt/presentation.xml",
            presentation(&[], &[], None).as_bytes(),
        ),
    ]);
    assert!(matches!(
        import_pptx(Cursor::new(package)).unwrap_err(),
        PptxError::InvalidPackage { part, reason }
            if part == "[Content_Types].xml" && reason.contains("limit")
    ));

    // A slide whose layout is declared but missing: a warning, not an error.
    let slide_rels = relationships(&[(
        "rId1",
        SLIDE_LAYOUT_RELATIONSHIP,
        "../slideLayouts/missing.xml",
    )]);
    let package = single_slide_deck(&slide(None, None, ""), Some(&slide_rels)).build();
    let imported = import(&package);
    assert!(imported.presentation().slide(0).unwrap().layout().is_none());
    assert!(
        messages(&imported)
            .iter()
            .any(|message| message.contains("slideLayouts/missing.xml")),
        "{:?}",
        messages(&imported)
    );

    // Invalid geometry fails instead of silently moving the shape.
    let shapes = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Broken"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="abc" y="0"/><a:ext cx="1" cy="1"/></a:xfrm></p:spPr></p:sp>"#;
    let package = single_slide_deck(&slide(None, None, shapes), None).build();
    assert!(matches!(
        import_pptx(Cursor::new(package)).unwrap_err(),
        PptxError::InvalidShapeGeometry { part, .. } if part == "ppt/slides/slide1.xml"
    ));
}

#[test]
fn macro_external_video_and_comment_parts_are_warned_but_imported() {
    let presentation_xml = presentation(&[(256, "rId1")], &[], None);
    let rels = relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]);
    let slide_rels = relationships(&[("rId7", VIDEO_RELATIONSHIP, "../media/movie.mp4")]);
    let package = Deck::new(&presentation_xml, &rels)
        .main_content_type(MACRO_PRESENTATION_CONTENT_TYPE)
        .part(
            "ppt/slides/slide1.xml",
            SLIDE_CONTENT_TYPE,
            &slide(None, None, ""),
        )
        .relationships_for("ppt/slides/slide1.xml", &slide_rels)
        .raw_part("ppt/vbaProject.bin", b"not really VBA")
        .raw_part("ppt/embeddings/oleObject1.bin", b"not really an OLE object")
        .raw_part("ppt/ink/ink1.xml", b"<ink/>")
        .raw_part("ppt/comments/comment1.xml", b"<cmLst/>")
        .raw_part("ppt/externalLinks/externalLink1.xml", b"<externalLink/>")
        .raw_part("ppt/media/movie.mp4", b"\x00\x00\x00\x18ftypmp42")
        .build();
    let imported = import(&package);
    assert_eq!(imported.presentation().slides().len(), 1);
    let messages = messages(&imported);
    for expected in [
        "macro-enabled",
        "VBA project",
        "external-link",
        "comment",
        "embedded OLE object",
        "preserved",
    ] {
        assert!(
            messages.iter().any(|message| message.contains(expected)),
            "missing a warning containing {expected:?}: {messages:?}"
        );
    }
    let preserved = imported.preserved_parts();
    for (part, kind) in [
        ("ppt/vbaProject.bin", PreservedPartKind::Macro),
        (
            "ppt/embeddings/oleObject1.bin",
            PreservedPartKind::OleObject,
        ),
        ("ppt/ink/ink1.xml", PreservedPartKind::Ink),
        ("ppt/comments/comment1.xml", PreservedPartKind::Comment),
        (
            "ppt/externalLinks/externalLink1.xml",
            PreservedPartKind::ExternalLink,
        ),
        ("ppt/media/movie.mp4", PreservedPartKind::Media),
    ] {
        assert!(
            preserved
                .iter()
                .any(|existing| existing.part() == part && existing.kind() == &kind),
            "{part} is not recorded as {kind:?}"
        );
    }
}

#[test]
fn unsupported_shapes_and_tables_are_preserved_with_markers_and_warnings() {
    let shapes = format!(
        "{}{}",
        connector(2, "Straight Connector 1"),
        table_frame(3, "Table 1", (0, 0), (1000, 1000))
    );
    let package = single_slide_deck(&slide(None, None, &shapes), None).build();
    let imported = import(&package);
    let slide = imported.presentation().slide(0).unwrap();
    assert_eq!(slide.shapes().len(), 2);
    assert_eq!(slide.shapes()[0].kind(), ShapeKind::Unsupported);
    let Shape::Unsupported(unsupported) = &slide.shapes()[0] else {
        panic!("a p:cxnSp becomes Unsupported");
    };
    assert_eq!(unsupported.element(), "p:cxnSp");
    assert_eq!(unsupported.common().id(), Some("2"));
    assert_eq!(
        unsupported.common().transform().width(),
        Some(Emu::new(100))
    );
    let Shape::GraphicFrame(frame) = &slide.shapes()[1] else {
        panic!("a table graphic frame becomes a GraphicFrame");
    };
    assert_eq!(frame.kind(), &GraphicFrameKind::Table);
    assert_eq!(frame.relationship_id(), None);
    let messages = messages(&imported);
    assert!(
        messages.iter().any(|message| message.contains("p:cxnSp")),
        "{messages:?}"
    );
    assert!(
        messages.iter().any(|message| message.contains("table")),
        "{messages:?}"
    );
}

#[test]
fn transitions_and_animations_are_preserved_with_a_warning() {
    let shapes = text_box(2, "Title", (0, 0), (10, 10), "<a:p/>");
    let slide_xml = slide_with_extras(
        None,
        None,
        &shapes,
        r#"<p:transition spd="slow"/><p:timing/>"#,
    );
    let package = single_slide_deck(&slide_xml, None).build();
    let imported = import(&package);
    assert_eq!(imported.presentation().slide(0).unwrap().shapes().len(), 1);
    assert!(
        messages(&imported)
            .iter()
            .any(|message| message.contains("transitions and animations")),
        "{:?}",
        messages(&imported)
    );
}

#[test]
fn the_package_snapshot_is_byte_identical_to_the_input() {
    let shapes = format!(
        "{}{}",
        text_box(2, "Title", (0, 0), (10, 10), "<a:p/>"),
        picture(3, "Logo", "rId2", (0, 0), (10, 10))
    );
    let slide_rels = relationships(&[("rId2", IMAGE_RELATIONSHIP, "../media/image1.jpeg")]);
    let package = single_slide_deck(&slide(None, None, &shapes), Some(&slide_rels))
        .raw_part("ppt/media/image1.jpeg", b"\xFF\xD8\xFF\xE0binary")
        .build();
    let imported = import(&package);
    let input_hash = Sha256::digest(&package);
    let snapshot_hash = Sha256::digest(imported.package());
    assert_eq!(input_hash, snapshot_hash);
    assert_eq!(imported.package().len(), package.len());
    let expected: Vec<u8> = package.clone();
    assert_eq!(imported.into_presentation().slides().len(), 1);
    assert_eq!(expected, package, "the input package is untouched");
}

#[test]
fn file_import_records_the_source_path_and_keeps_the_snapshot() {
    let package = single_slide_deck(&slide(None, None, ""), None).build();
    let directory = tempfile::tempdir().expect("a temporary directory");
    let path = directory.path().join("deck.pptx");
    std::fs::write(&path, &package).expect("the deck is written");
    let imported = import_pptx_file(&path).expect("the deck imports");
    assert_eq!(imported.source_path(), Some(path.as_path()));
    assert_eq!(imported.package(), package.as_slice());
    assert_eq!(imported.presentation().slides().len(), 1);
}

#[test]
fn synthetic_xml_fixtures_are_well_formed() {
    let fixtures = [
        presentation(&[(256, "rId1")], &["rId2"], Some("rId3")),
        slide(
            None,
            Some("Title"),
            &text_box(2, "x", (0, 0), (1, 1), "<a:p/>"),
        ),
        notes("<a:p><a:r><a:t>note</a:t></a:r></a:p>"),
        slide_layout("Layout"),
        slide_master("Master"),
        notes_master("Notes Master"),
        theme("Office Theme"),
        relationships(&[("rId1", SLIDE_RELATIONSHIP, "slides/slide1.xml")]),
    ];
    for fixture in fixtures {
        roxmltree::Document::parse(&fixture)
            .unwrap_or_else(|error| panic!("the fixture is not well formed: {error}\n{fixture}"));
    }
    assert_eq!(
        relationships_part_name("ppt/presentation.xml"),
        "ppt/_rels/presentation.xml.rels"
    );
}
