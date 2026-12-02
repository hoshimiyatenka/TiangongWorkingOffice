// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Package-level fidelity tests.
//!
//! These cases exercise the whole OPC package instead of the editable model:
//! every part that is not the main document must survive a fidelity save
//! byte-for-byte, the ZIP container layout must be kept, the main part is
//! resolved through the root relationships and content types, and an import is
//! a snapshot of the bytes that were read rather than a live view of the file.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};
use tiangong_docx::{
    Document, DocxError, Editor, TextPosition, TextRange, TextRun, import_docx, import_docx_file,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const CONTENT_TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const PACKAGE_RELATIONSHIPS_NS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
const MAIN_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";

const DEFAULT_MAIN_PART: &str = "word/document.xml";
const CUSTOM_MAIN_PART: &str = "word/custom/main-document.xml";
const ORIGINAL_TEXT: &str = "ORIGINAL BODY TEXT";
const EDITED_TEXT: &str = "EDITED BODY TEXT";
/// The text of the referenced header and footer parts. Since workflow G tranche
/// 4 they are imported after the body paragraphs, so every package in this file
/// that resolves its references lists them at the end of the model.
const HEADER_TEXT: &str = "Confidential header";
const FOOTER_TEXT: &str = "Confidential footer";
const PACKAGE_COMMENT: &str = "produced by the original writer";

const PNG: [u8; 70] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 252, 207, 192, 80, 15, 0, 4,
    133, 1, 128, 132, 169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const JPEG: [u8; 16] = [
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0xFF, 0xD9, 0x00, 0x00,
];

/// A body with editable text, a drawing, a table, a field and an empty
/// paragraph. The heading, the normal paragraph and the table cell paragraph
/// are editable; everything else is preserved verbatim and must not attract any
/// part rewrite.
const RICH_BODY: &str = concat!(
    r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>Package fidelity heading</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>ORIGINAL BODY TEXT</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId5"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
    r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>table cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    r#"<w:p><w:r><w:t>Page </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    r#"<w:p/>"#,
);

fn document_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}" xmlns:wp="{WP_NS}" xmlns:a="{A_NS}" xmlns:pic="{PIC_NS}"><w:body>{body}<w:sectPr><w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/></w:sectPr></w:body></w:document>"#
    )
}

fn content_types_xml(main_part: &str) -> String {
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<Types xmlns="{content_types_ns}">"#,
            r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
            r#"<Default Extension="xml" ContentType="application/xml"/>"#,
            r#"<Default Extension="png" ContentType="image/png"/>"#,
            r#"<Default Extension="jpeg" ContentType="image/jpeg"/>"#,
            r#"<Override PartName="/{main_part}" ContentType="{main_content_type}"/>"#,
            r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#,
            r#"<Override PartName="/word/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#,
            r#"<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>"#,
            r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>"#,
            r#"<Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/>"#,
            r#"</Types>"#,
        ),
        main_part = main_part,
        content_types_ns = CONTENT_TYPES_NS,
        main_content_type = MAIN_CONTENT_TYPE,
    )
}

fn root_relationships_xml(target: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{target}"/></Relationships>"#
    )
}

fn root_relationships_without_main() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="word/styles.xml"/></Relationships>"#
    )
}

fn duplicate_root_relationships() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="word/document.xml"/><Relationship Id="rId2" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="word/document2.xml"/></Relationships>"#
    )
}

fn main_relationships_xml() -> String {
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<Relationships xmlns="{relationships_ns}">"#,
            r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
            r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>"#,
            r#"<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>"#,
            r#"<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>"#,
            r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>"#,
            r#"<Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>"#,
            r#"</Relationships>"#,
        ),
        relationships_ns = PACKAGE_RELATIONSHIPS_NS,
    )
}

fn styles_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W_NS}"><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style><w:style w:type="paragraph" w:styleId="Normal" w:default="1"><w:name w:val="Normal"/></w:style></w:styles>"#
    )
}

fn theme_xml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office Theme"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1></a:clrScheme></a:themeElements></a:theme>"#.to_owned()
}

fn header_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W_NS}"><w:p><w:r><w:t>Confidential header</w:t></w:r></w:p></w:hdr>"#
    )
}

fn footer_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr xmlns:w="{W_NS}"><w:p><w:r><w:t>Confidential footer</w:t></w:r></w:p></w:ftr>"#
    )
}

fn settings_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{W_NS}"><w:zoom w:percent="100"/></w:settings>"#
    )
}

fn core_properties_xml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>Package fidelity</dc:title><dc:creator>tiangong</dc:creator><dcterms:created xsi:type="dcterms:W3CDTF">2026-01-01T00:00:00Z</dcterms:created></cp:coreProperties>"#.to_owned()
}

fn app_properties_xml() -> String {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Tiangong Office</Application><AppVersion>0.1</AppVersion></Properties>"#.to_owned()
}

/// Returns the companion relationships part name for a main document part.
fn part_relationships_name(main_part: &str) -> String {
    match main_part.rsplit_once('/') {
        Some((directory, file)) => format!("{directory}/_rels/{file}.rels"),
        None => format!("_rels/{main_part}.rels"),
    }
}

/// The full part list of a realistic Word package, in the order a producer
/// would write it.
fn package_parts(main_part: &str, main_document: &str) -> Vec<(String, Vec<u8>)> {
    let mut parts = Vec::new();
    let mut push = |name: String, contents: Vec<u8>| parts.push((name, contents));
    push(
        "[Content_Types].xml".to_owned(),
        content_types_xml(main_part).into_bytes(),
    );
    push(
        "_rels/.rels".to_owned(),
        root_relationships_xml(&format!("./{main_part}")).into_bytes(),
    );
    push(
        "docProps/core.xml".to_owned(),
        core_properties_xml().into_bytes(),
    );
    push(
        "docProps/app.xml".to_owned(),
        app_properties_xml().into_bytes(),
    );
    push(main_part.to_owned(), main_document.as_bytes().to_vec());
    push(
        part_relationships_name(main_part),
        main_relationships_xml().into_bytes(),
    );
    push("word/styles.xml".to_owned(), styles_xml().into_bytes());
    push("word/theme/theme1.xml".to_owned(), theme_xml().into_bytes());
    push("word/settings.xml".to_owned(), settings_xml().into_bytes());
    push("word/header1.xml".to_owned(), header_xml().into_bytes());
    push("word/footer1.xml".to_owned(), footer_xml().into_bytes());
    push("word/media/image1.png".to_owned(), PNG.to_vec());
    push("word/media/logo.jpeg".to_owned(), JPEG.to_vec());
    parts
}

/// The compression method this crate's own writer uses for a part.
fn producer_method(name: &str) -> CompressionMethod {
    if name.starts_with("word/media/") {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    }
}

fn zip_parts(parts: &[(String, Vec<u8>)], method: impl Fn(&str) -> CompressionMethod) -> Vec<u8> {
    zip_parts_with_comment(parts, method, None)
}

fn zip_parts_with_comment(
    parts: &[(String, Vec<u8>)],
    method: impl Fn(&str) -> CompressionMethod,
    comment: Option<&str>,
) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    if let Some(comment) = comment {
        archive.set_comment(comment).unwrap();
    }
    for (name, contents) in parts {
        let options = SimpleFileOptions::default().compression_method(method(name));
        archive.start_file(name.as_str(), options).unwrap();
        archive.write_all(contents).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

fn build_package(main_part: &str, main_document: &str) -> Vec<u8> {
    zip_parts(&package_parts(main_part, main_document), producer_method)
}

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

/// Returns entry names and compression methods in archive order without
/// decompressing anything.
fn zip_layout(package: &[u8]) -> Vec<(String, CompressionMethod)> {
    let mut archive = ZipArchive::new(Cursor::new(package.to_vec())).unwrap();
    let mut layout = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let file = archive.by_index_raw(index).unwrap();
        layout.push((file.name().unwrap().into_owned(), file.compression()));
    }
    layout
}

fn entry_names(entries: &[(String, Vec<u8>)]) -> Vec<&str> {
    entries.iter().map(|(name, _)| name.as_str()).collect()
}

fn entry<'a>(entries: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
    &entries
        .iter()
        .find(|(entry_name, _)| entry_name == name)
        .unwrap_or_else(|| panic!("part {name} is missing"))
        .1
}

/// Returns the sorted entry names of a directory, so leftover temporary or
/// backup files are visible in assertions.
fn directory_entries(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn paragraph_texts(document: &Document) -> Vec<String> {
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
        .collect()
}

fn main_text(entries: &[(String, Vec<u8>)], name: &str) -> String {
    String::from_utf8(entry(entries, name).to_vec()).unwrap()
}

/// Asserts that every entry except `main_part` is byte-identical in both
/// packages and that the entry order is unchanged.
fn assert_only_main_part_changed(
    source: &[(String, Vec<u8>)],
    output: &[(String, Vec<u8>)],
    main_part: &str,
) {
    assert_eq!(
        entry_names(output),
        entry_names(source),
        "the fidelity copy added or removed package parts"
    );
    for (name, contents) in source {
        if name == main_part {
            continue;
        }
        assert_eq!(
            sha256_hex(entry(output, name)),
            sha256_hex(contents),
            "part {name} changed during the fidelity save"
        );
    }
}

#[test]
fn every_non_main_part_is_byte_identical_after_a_fidelity_save() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.docx");
    let output_path = directory.path().join("output.docx");
    let source_package = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    fs::write(&source_path, &source_package).unwrap();

    let mut imported = import_docx_file(&source_path).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            "Package fidelity heading",
            ORIGINAL_TEXT,
            "table cell",
            "",
            HEADER_TEXT,
            FOOTER_TEXT
        ]
    );
    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() = EDITED_TEXT.to_owned();

    imported.write_fidelity_copy_file(&output_path).unwrap();
    assert_eq!(
        fs::read(&source_path).unwrap(),
        source_package,
        "the import's source file must never be rewritten"
    );

    let source_entries = read_entries(&source_package);
    let output_entries = read_entries(&fs::read(&output_path).unwrap());

    // The fixture must really contain the part families this test claims to
    // cover, otherwise a missing part could hide a rewrite.
    let covered = [
        "[Content_Types].xml",
        "_rels/.rels",
        "docProps/app.xml",
        "docProps/core.xml",
        "word/_rels/document.xml.rels",
        "word/footer1.xml",
        "word/header1.xml",
        "word/media/image1.png",
        "word/media/logo.jpeg",
        "word/settings.xml",
        "word/styles.xml",
        "word/theme/theme1.xml",
    ];
    for name in covered {
        assert!(
            source_entries
                .iter()
                .any(|(entry_name, _)| entry_name == name),
            "the fixture is missing {name}"
        );
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(entry(&source_entries, name)),
            "part {name} changed during the fidelity save"
        );
    }

    assert_only_main_part_changed(&source_entries, &output_entries, DEFAULT_MAIN_PART);

    let reopened = import_docx(Cursor::new(fs::read(&output_path).unwrap())).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            "Package fidelity heading",
            EDITED_TEXT,
            "table cell",
            "",
            HEADER_TEXT,
            FOOTER_TEXT
        ]
    );
}

#[test]
fn only_the_text_node_of_the_edited_paragraph_changes() {
    let source_package = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 8)),
            "EDITED",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();

    let source_entries = read_entries(&source_package);
    let output_entries = read_entries(&output_package);
    let source_main = main_text(&source_entries, DEFAULT_MAIN_PART);
    let output_main = main_text(&output_entries, DEFAULT_MAIN_PART);

    // Applying exactly the one edited text node must reproduce the output, so
    // no other byte of the main document may have moved.
    let expected = source_main.replacen(ORIGINAL_TEXT, EDITED_TEXT, 1);
    assert_eq!(
        output_main, expected,
        "the main document changed outside the edited text node"
    );
    assert!(
        !output_main.contains(ORIGINAL_TEXT),
        "the original text survived the save: {output_main}"
    );
    assert!(
        output_main.contains(&format!("<w:t>{EDITED_TEXT}</w:t>")),
        "the edited text node was not written verbatim: {output_main}"
    );

    // Preserved (non-editable) markup must reach the output unchanged.
    for fragment in [
        r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>Package fidelity heading</w:t>"#,
        "<w:drawing>",
        "<w:tbl>",
        r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#,
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    ] {
        assert!(output_main.contains(fragment), "lost {fragment}");
    }

    assert_only_main_part_changed(&source_entries, &output_entries, DEFAULT_MAIN_PART);

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            "Package fidelity heading",
            EDITED_TEXT,
            "table cell",
            "",
            HEADER_TEXT,
            FOOTER_TEXT
        ]
    );
}

#[test]
fn custom_main_document_part_name_is_resolved_and_rewritten() {
    let source_package = build_package(CUSTOM_MAIN_PART, &document_xml(RICH_BODY));
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["Package fidelity heading", ORIGINAL_TEXT, "table cell", ""]
    );
    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() = EDITED_TEXT.to_owned();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();

    let source_entries = read_entries(&source_package);
    let output_entries = read_entries(&output_package);
    assert!(
        !output_entries
            .iter()
            .any(|(name, _)| name == DEFAULT_MAIN_PART),
        "a default main document part was invented"
    );

    let expected =
        main_text(&source_entries, CUSTOM_MAIN_PART).replacen(ORIGINAL_TEXT, EDITED_TEXT, 1);
    assert_eq!(
        entry(&output_entries, CUSTOM_MAIN_PART),
        expected.as_bytes(),
        "the custom main part was not rewritten in place"
    );
    assert_only_main_part_changed(&source_entries, &output_entries, CUSTOM_MAIN_PART);

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["Package fidelity heading", EDITED_TEXT, "table cell", ""]
    );
}

#[test]
fn custom_main_document_part_without_a_content_type_override_is_rejected() {
    // The root relationship points at the custom part while the content types
    // still declare a different main document, so the package is ambiguous.
    let mut parts = package_parts(CUSTOM_MAIN_PART, &document_xml(RICH_BODY));
    parts[0].1 = content_types_xml(DEFAULT_MAIN_PART).into_bytes();
    let package = zip_parts(&parts, producer_method);

    let error = import_docx(Cursor::new(package)).unwrap_err();
    assert!(
        matches!(
            error,
            DocxError::UnsupportedContentType(ref content_type) if content_type == "application/xml"
        ),
        "{error:?}"
    );
}

#[test]
fn zip_entry_order_and_compression_methods_are_preserved() {
    let parts = package_parts(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    let source_package = zip_parts(&parts, |name| match name {
        "[Content_Types].xml"
        | "word/document.xml"
        | "word/theme/theme1.xml"
        | "word/header1.xml" => CompressionMethod::Stored,
        _ => CompressionMethod::Deflated,
    });
    let source_layout = zip_layout(&source_package);

    // Guard the fixture: it must mix both methods and store the main part,
    // otherwise the assertions below could pass trivially.
    assert!(
        source_layout
            .iter()
            .any(|(_, method)| *method == CompressionMethod::Stored),
        "the fixture has no stored entry"
    );
    assert!(
        source_layout
            .iter()
            .any(|(_, method)| *method == CompressionMethod::Deflated),
        "the fixture has no deflated entry"
    );
    assert!(
        source_layout
            .iter()
            .any(|(name, method)| name == DEFAULT_MAIN_PART && *method == CompressionMethod::Stored),
        "the main part must be stored in this fixture"
    );

    let source_main_hash = sha256_hex(entry(&read_entries(&source_package), DEFAULT_MAIN_PART));
    let mut imported = import_docx(Cursor::new(source_package)).unwrap();
    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() = EDITED_TEXT.to_owned();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();

    // The main part must really have been rewritten here, otherwise the layout
    // comparison below would only cover raw copies.
    assert_ne!(
        sha256_hex(entry(&read_entries(&output_package), DEFAULT_MAIN_PART)),
        source_main_hash,
        "the fixture did not change the main document"
    );
    assert_eq!(
        zip_layout(&output_package),
        source_layout,
        "ZIP entry order or per-entry compression method changed"
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document())[1], EDITED_TEXT);
}

#[test]
fn import_snapshots_package_bytes_before_the_file_changes_on_disk() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.docx");
    let output_path = directory.path().join("copy.docx");
    let original_package = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    fs::write(&source_path, &original_package).unwrap();

    let mut imported = import_docx_file(&source_path).unwrap();
    assert_eq!(imported.source_path(), Some(source_path.as_path()));

    // Rewrite the file on disk after the import read it.
    let replacement = build_package(
        DEFAULT_MAIN_PART,
        &document_xml(r#"<w:p><w:r><w:t>REPLACED ON DISK</w:t></w:r></w:p>"#),
    );
    assert_ne!(replacement, original_package);
    fs::write(&source_path, &replacement).unwrap();

    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() = EDITED_TEXT.to_owned();

    imported.write_fidelity_copy_file(&output_path).unwrap();

    let original_entries = read_entries(&original_package);
    let output_entries = read_entries(&fs::read(&output_path).unwrap());
    let expected =
        main_text(&original_entries, DEFAULT_MAIN_PART).replacen(ORIGINAL_TEXT, EDITED_TEXT, 1);
    assert_eq!(
        entry(&output_entries, DEFAULT_MAIN_PART),
        expected.as_bytes(),
        "the copy used the file as it is now instead of the imported snapshot"
    );
    assert!(
        !main_text(&output_entries, DEFAULT_MAIN_PART).contains("REPLACED ON DISK"),
        "the fidelity copy picked up bytes written after the import"
    );
    assert_only_main_part_changed(&original_entries, &output_entries, DEFAULT_MAIN_PART);
    assert_eq!(
        fs::read(&source_path).unwrap(),
        replacement,
        "writing a copy to another path must not modify the source file"
    );

    let reopened = import_docx(Cursor::new(fs::read(&output_path).unwrap())).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            "Package fidelity heading",
            EDITED_TEXT,
            "table cell",
            "",
            HEADER_TEXT,
            FOOTER_TEXT
        ]
    );
}

#[test]
fn import_error_cases_report_specific_variants_and_create_no_output() {
    let directory = tempfile::tempdir().unwrap();
    let output_path = directory.path().join("never-written.docx");

    // 1. A file that is not a ZIP archive at all.
    let error = import_docx(Cursor::new(b"PK\x03\x04not a zip archive".to_vec())).unwrap_err();
    assert!(matches!(error, DocxError::InvalidZip(_)), "{error:?}");
    assert!(!output_path.exists());

    // 1b. A real package truncated in the middle of its entries.
    let full = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    let error = import_docx(Cursor::new(full[..full.len() / 2].to_vec())).unwrap_err();
    assert!(matches!(error, DocxError::InvalidZip(_)), "{error:?}");
    assert!(!output_path.exists());

    // 2. No internal officeDocument relationship.
    let mut parts = package_parts(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    parts[1].1 = root_relationships_without_main().into_bytes();
    let error = import_docx(Cursor::new(zip_parts(&parts, producer_method))).unwrap_err();
    assert!(
        matches!(error, DocxError::MissingMainDocumentRelationship),
        "{error:?}"
    );
    assert!(!output_path.exists());

    // 3. Two officeDocument relationships are ambiguous.
    let mut parts = package_parts(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    parts[1].1 = duplicate_root_relationships().into_bytes();
    let error = import_docx(Cursor::new(zip_parts(&parts, producer_method))).unwrap_err();
    assert!(
        matches!(
            error,
            DocxError::InvalidPackage { ref part, ref reason }
                if part == "_rels/.rels" && reason.contains("multiple officeDocument")
        ),
        "{error:?}"
    );
    assert!(!output_path.exists());

    // 4. Mismatched element nesting in the main document XML.
    let malformed = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="{W_NS}"><w:body><w:p><w:r><w:t>text</w:t></w:r></w:document>"#
    );
    let error = import_docx(Cursor::new(build_package(DEFAULT_MAIN_PART, &malformed))).unwrap_err();
    assert!(
        matches!(error, DocxError::InvalidXml { ref part, .. } if part == DEFAULT_MAIN_PART),
        "{error:?}"
    );
    assert!(!output_path.exists());

    // 4b. The same main document is not parseable, so an unclosed document is
    // reported as a package error instead of being silently repaired.
    let truncated_document = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="{W_NS}"><w:body><w:p><w:r><w:t>text</w:t></w:r></w:p></w:body>"#
    );
    let error = import_docx(Cursor::new(build_package(
        DEFAULT_MAIN_PART,
        &truncated_document,
    )))
    .unwrap_err();
    assert!(
        matches!(error, DocxError::InvalidPackage { ref part, .. } if part == DEFAULT_MAIN_PART),
        "{error:?}"
    );

    // Nothing was ever created for any of the failures above.
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn source_zip_archive_comment_is_preserved() {
    let parts = package_parts(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    let source_package = zip_parts_with_comment(&parts, producer_method, Some(PACKAGE_COMMENT));
    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();

    // Every part survives byte-for-byte; only container metadata is lost, even
    // when the model is unchanged and the main document is raw-copied.
    assert_only_main_part_changed(
        &read_entries(&source_package),
        &read_entries(&output_package),
        DEFAULT_MAIN_PART,
    );

    let archive = ZipArchive::new(Cursor::new(output_package)).unwrap();
    assert_eq!(
        archive.comment(),
        PACKAGE_COMMENT.as_bytes(),
        "the fidelity copy dropped the source ZIP archive comment"
    );
}

#[test]
fn failed_fidelity_writes_create_no_target_file() {
    let directory = tempfile::tempdir().unwrap();
    let package = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));

    // A structural edit cannot be expressed by a fidelity copy.
    let structural_target = directory.path().join("structural.docx");
    let mut imported = import_docx(Cursor::new(package.clone())).unwrap();
    imported.document_mut().push_empty_paragraph();
    let error = imported
        .write_fidelity_copy_file(&structural_target)
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
    assert!(!structural_target.exists());

    // Text that XML 1.0 cannot represent is rejected before anything is written.
    let text_target = directory.path().join("invalid-text.docx");
    let mut imported = import_docx(Cursor::new(package)).unwrap();
    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() =
        "line\rbreak".to_owned();
    let error = imported.write_fidelity_copy_file(&text_target).unwrap_err();
    assert!(
        matches!(
            error,
            DocxError::InvalidText {
                paragraph: 1,
                run: 0,
                ..
            }
        ),
        "{error:?}"
    );
    assert!(!text_target.exists());

    // Neither a target nor a leftover temporary file remains.
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn fidelity_save_replaces_an_existing_destination_and_leaves_no_temporary() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.docx");
    let output_path = directory.path().join("output.docx");
    let source_package = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    fs::write(&source_path, &source_package).unwrap();
    // The destination already holds a different package.
    let stale_package = build_package(
        DEFAULT_MAIN_PART,
        &document_xml(r#"<w:p><w:r><w:t>STALE PACKAGE</w:t></w:r></w:p>"#),
    );
    fs::write(&output_path, &stale_package).unwrap();

    let mut imported = import_docx_file(&source_path).unwrap();
    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() = EDITED_TEXT.to_owned();
    imported.write_fidelity_copy_file(&output_path).unwrap();

    assert_eq!(
        fs::read(&source_path).unwrap(),
        source_package,
        "the import's source file must never be rewritten by a save to another path"
    );
    let saved = fs::read(&output_path).unwrap();
    assert_ne!(saved, stale_package, "the stale destination survived");
    let source_entries = read_entries(&source_package);
    let saved_entries = read_entries(&saved);
    assert_only_main_part_changed(&source_entries, &saved_entries, DEFAULT_MAIN_PART);
    assert!(
        !main_text(&saved_entries, DEFAULT_MAIN_PART).contains("STALE PACKAGE"),
        "the save merged or kept the previous destination"
    );
    assert!(
        !saved_entries
            .iter()
            .any(|(name, _)| name.starts_with(".tiangong-")),
        "a temporary file became a package part"
    );
    assert_eq!(
        directory_entries(directory.path()),
        ["output.docx", "source.docx"],
        "the replacement left a temporary or backup file behind"
    );

    let reopened = import_docx_file(&output_path).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            "Package fidelity heading",
            EDITED_TEXT,
            "table cell",
            "",
            HEADER_TEXT,
            FOOTER_TEXT
        ]
    );
}

#[test]
fn fidelity_save_onto_the_import_path_reimports_with_the_edit() {
    let directory = tempfile::tempdir().unwrap();
    let document_path = directory.path().join("document.docx");
    let source_package = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    fs::write(&document_path, &source_package).unwrap();

    let mut imported = import_docx_file(&document_path).unwrap();
    assert_eq!(imported.source_path(), Some(document_path.as_path()));
    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() = EDITED_TEXT.to_owned();

    // Same source and destination: the copy is rendered from the in-memory
    // snapshot, so replacing the file cannot corrupt the save.
    imported.write_fidelity_copy_file(&document_path).unwrap();

    let saved = fs::read(&document_path).unwrap();
    assert_ne!(saved, source_package, "the destination was not replaced");
    assert_only_main_part_changed(
        &read_entries(&source_package),
        &read_entries(&saved),
        DEFAULT_MAIN_PART,
    );
    assert_eq!(
        directory_entries(directory.path()),
        ["document.docx"],
        "the same-path save left a temporary or backup file behind"
    );

    let reopened = import_docx_file(&document_path).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            "Package fidelity heading",
            EDITED_TEXT,
            "table cell",
            "",
            HEADER_TEXT,
            FOOTER_TEXT
        ]
    );
}

#[test]
fn failed_fidelity_save_keeps_an_existing_destination_byte_identical() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("existing.docx");
    let previous = build_package(
        DEFAULT_MAIN_PART,
        &document_xml(r#"<w:p><w:r><w:t>PREVIOUS PACKAGE</w:t></w:r></w:p>"#),
    );
    fs::write(&destination, &previous).unwrap();
    let package = build_package(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));

    // A structural edit is rejected while the payload is rendered, before the
    // temporary file is opened.
    let mut imported = import_docx(Cursor::new(package.clone())).unwrap();
    imported.document_mut().push_empty_paragraph();
    let error = imported.write_fidelity_copy_file(&destination).unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
    assert_eq!(fs::read(&destination).unwrap(), previous);
    assert_eq!(directory_entries(directory.path()), ["existing.docx"]);

    // XML-unrepresentable text fails inside the writer, after the temporary
    // file exists. It must be removed and the destination kept.
    let mut imported = import_docx(Cursor::new(package)).unwrap();
    *imported.document_mut().paragraphs_mut()[1].runs_mut()[0].text_mut() =
        "line\rbreak".to_owned();
    let error = imported.write_fidelity_copy_file(&destination).unwrap_err();
    assert!(matches!(error, DocxError::InvalidText { .. }), "{error:?}");
    assert_eq!(fs::read(&destination).unwrap(), previous);
    assert_eq!(directory_entries(directory.path()), ["existing.docx"]);
}

#[test]
fn fidelity_save_into_a_missing_directory_creates_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    let destination = missing.join("copy.docx");
    let imported = import_docx(Cursor::new(build_package(
        DEFAULT_MAIN_PART,
        &document_xml(RICH_BODY),
    )))
    .unwrap();

    let error = imported.write_fidelity_copy_file(&destination).unwrap_err();
    assert!(
        matches!(error, DocxError::MissingParentDirectory(ref path) if path == &missing),
        "{error:?}"
    );
    assert!(!missing.exists());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn digital_signature_parts_are_reported_and_copied_verbatim() {
    let mut parts = package_parts(DEFAULT_MAIN_PART, &document_xml(RICH_BODY));
    parts.push((
        "_xmlsignatures/origin.sigs".to_owned(),
        b"<SignatureOrigin/>".to_vec(),
    ));
    parts.push((
        "_xmlsignatures/sig1.xml".to_owned(),
        b"<Signature/>".to_vec(),
    ));
    let package = zip_parts(&parts, producer_method);

    let imported = import_docx(Cursor::new(package)).unwrap();
    let warnings = imported
        .warnings()
        .iter()
        .map(tiangong_docx::FidelityWarning::message)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(warnings.contains("digital signature"), "{warnings}");
    assert!(warnings.contains("_xmlsignatures/"), "{warnings}");

    // Signature parts are preserved byte-for-byte but not repaired: the
    // signature is invalid after any rewrite, which is the documented scope.
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_entries = read_entries(&output.into_inner());
    assert_eq!(
        entry(&output_entries, "_xmlsignatures/origin.sigs"),
        b"<SignatureOrigin/>"
    );
    assert_eq!(
        entry(&output_entries, "_xmlsignatures/sig1.xml"),
        b"<Signature/>"
    );
}
