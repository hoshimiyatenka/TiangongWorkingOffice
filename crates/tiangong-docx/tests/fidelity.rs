// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

use std::fs;
use std::io::{Cursor, Read, Write};

use sha2::{Digest, Sha256};
use tiangong_docx::{
    Capability, CapabilityId, CapabilityState, DocxError, Editor, HeaderFooterKind, ImportedDocx,
    ParagraphLocation, TextPosition, TextRange, import_docx, import_docx_file,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

// The deterministic Office-shaped sample from workflow D is reused here so the
// capability scan is also exercised on a package that looks like a Word file.
// No real Word/WPS file is required; Office acceptance stays external.
#[path = "support/office_samples.rs"]
#[allow(dead_code)]
mod office_samples;

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const M_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const MAIN_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const HEADER_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
const FOOTER_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml";
const FOOTNOTES_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml";
const ENDNOTES_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml";
const COMMENTS_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
const NUMBERING_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";

const PNG: [u8; 70] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 252, 207, 192, 80, 15, 0, 4,
    133, 1, 128, 132, 169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn document_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}" xmlns:wp="{WP_NS}" xmlns:a="{A_NS}" xmlns:pic="{PIC_NS}" xmlns:m="{M_NS}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    )
}

fn rich_body() -> &'static str {
    r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>保真另存标题</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Arial" w:eastAsia="宋体"/></w:rPr><w:t>这里是需要修改的正文。</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>表格单元格</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>第二列</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>页脚字段：</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:ins w:id="1" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>修订新增文字</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>最后一段保留。</w:t></w:r></w:p>"#
}

fn zip_part(archive: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, contents: &[u8]) {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    archive.start_file(name, options).unwrap();
    archive.write_all(contents).unwrap();
}

fn build_package(body: &str) -> Vec<u8> {
    build_package_with_main(&document_xml(body))
}

fn build_package_with_main(main_document: &str) -> Vec<u8> {
    build_package_with_parts(main_document, &[])
}

/// Builds a package whose content types additionally declare `parts`.
///
/// Each tuple is `(part name, content type, contents)`. This is how the
/// package-level capabilities (headers, footers, notes and comments) are
/// exercised without needing a real Office file.
fn build_package_with_parts(main_document: &str, parts: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let mut part_overrides = String::new();
    for (name, content_type, _) in parts {
        part_overrides.push_str(&format!(
            r#"<Override PartName="/{name}" ContentType="{content_type}"/>"#
        ));
    }
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="{MAIN_CONTENT_TYPE}"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>{part_overrides}</Types>"#
    );
    let root_relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="word/document.xml"/></Relationships>"#
    );
    let document_relationships = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#;
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:styles xmlns:w="{W_NS}"><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/></w:style></w:styles>"#
    );

    zip_part(
        &mut archive,
        "[Content_Types].xml",
        content_types.as_bytes(),
    );
    zip_part(&mut archive, "_rels/.rels", root_relationships.as_bytes());
    zip_part(&mut archive, "word/document.xml", main_document.as_bytes());
    zip_part(
        &mut archive,
        "word/_rels/document.xml.rels",
        document_relationships.as_bytes(),
    );
    zip_part(&mut archive, "word/styles.xml", styles.as_bytes());
    zip_part(&mut archive, "word/media/image1.png", &PNG);
    for (name, _, contents) in parts {
        zip_part(&mut archive, name, contents);
    }
    archive.finish().unwrap().into_inner()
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

fn paragraph_texts(document: &tiangong_docx::Document) -> Vec<String> {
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

#[test]
fn fidelity_copy_rewrites_only_changed_text_and_preserves_every_other_part() {
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.docx");
    let output_path = directory.path().join("edited.docx");
    let source_package = build_package(rich_body());
    fs::write(&source_path, &source_package).unwrap();
    let source_entries = read_entries(&source_package);

    let mut imported = import_docx_file(&source_path).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            "保真另存标题",
            "这里是需要修改的正文。",
            "表格单元格",
            "第二列",
            "最后一段保留。"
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

    let paragraph = &mut imported.document_mut().paragraphs_mut()[1];
    *paragraph.runs_mut()[0].text_mut() = "这里是已经修改后的正文。".to_owned();

    imported.write_fidelity_copy_file(&output_path).unwrap();
    assert_eq!(fs::read(&source_path).unwrap(), source_package);

    let output_package = fs::read(&output_path).unwrap();
    let output_entries = read_entries(&output_package);

    let expected_main = String::from_utf8(entry(&source_entries, "word/document.xml").to_vec())
        .unwrap()
        .replace("这里是需要修改的正文。", "这里是已经修改后的正文。");
    assert_eq!(
        entry(&output_entries, "word/document.xml"),
        expected_main.as_bytes(),
        "the main document must differ only in the edited text node"
    );

    for (name, contents) in &source_entries {
        if name == "word/document.xml" {
            continue;
        }
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(contents),
            "part {name} changed during fidelity save"
        );
    }
    assert_eq!(
        output_entries
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        source_entries
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            "保真另存标题",
            "这里是已经修改后的正文。",
            "表格单元格",
            "第二列",
            "最后一段保留。"
        ]
    );
    let main = String::from_utf8(entry(&output_entries, "word/document.xml").to_vec()).unwrap();
    assert!(main.contains("<w:tbl>"));
    assert!(main.contains("<w:drawing>"));
    assert!(main.contains("<w:instrText xml:space=\"preserve\"> PAGE </w:instrText>"));
    assert!(main.contains("修订新增文字"));
}

#[test]
fn unchanged_fidelity_copy_keeps_all_part_hashes_identical() {
    let source_package = build_package(rich_body());
    let source_entries = read_entries(&source_package);
    let imported = import_docx(Cursor::new(source_package)).unwrap();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_entries = read_entries(&output.into_inner());

    for (name, contents) in &source_entries {
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(contents),
            "part {name} changed during an unchanged fidelity save"
        );
    }
}

#[test]
fn fidelity_copy_rejects_structural_edits_without_creating_the_target() {
    let directory = tempfile::tempdir().unwrap();
    let output_path = directory.path().join("rejected.docx");
    let mut imported = import_docx(Cursor::new(build_package(rich_body()))).unwrap();
    imported.document_mut().push_empty_paragraph();

    let error = imported.write_fidelity_copy_file(&output_path).unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
    assert!(!output_path.exists());
}

#[test]
fn cross_run_replacement_keeps_both_runs_and_their_formatting() {
    let body =
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>粗体</w:t></w:r><w:r><w:t>正文</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    {
        let runs = imported.document_mut().paragraphs_mut()[0].runs_mut();
        *runs[0].text_mut() = "粗X".to_owned();
        *runs[1].text_mut() = "文".to_owned();
    }

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let main =
        String::from_utf8(entry(&read_entries(&output.into_inner()), "word/document.xml").to_vec())
            .unwrap();
    assert!(
        main.contains("<w:rPr><w:b/></w:rPr><w:t>粗X</w:t>"),
        "{main}"
    );
    assert!(main.contains("<w:r><w:t>文</w:t></w:r>"), "{main}");
}

#[test]
fn inserted_boundary_space_adds_xml_space_preserve() {
    let body = r#"<w:p><w:r><w:t>abc</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    *imported.document_mut().paragraphs_mut()[0].runs_mut()[0].text_mut() = " abc".to_owned();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let main =
        String::from_utf8(entry(&read_entries(&package), "word/document.xml").to_vec()).unwrap();
    assert!(
        main.contains(r#"<w:t xml:space="preserve"> abc</w:t>"#),
        "{main}"
    );
    assert_eq!(
        paragraph_texts(
            &import_docx(Cursor::new(package))
                .unwrap()
                .document()
                .clone()
        ),
        [" abc"]
    );
}

#[test]
fn utf8_bom_in_main_document_is_preserved_and_editable() {
    let body = r#"<w:p><w:r><w:t>abc</w:t></w:r></w:p>"#;
    let main = format!("\u{feff}{}", document_xml(body));
    let mut imported = import_docx(Cursor::new(build_package_with_main(&main))).unwrap();
    *imported.document_mut().paragraphs_mut()[0].runs_mut()[0].text_mut() = "abd".to_owned();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let entries = read_entries(&package);
    let main = entry(&entries, "word/document.xml");
    assert!(
        main.starts_with(&[0xEF, 0xBB, 0xBF]),
        "BOM was not preserved"
    );
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["abd"]);
}

#[test]
fn editor_flow_can_write_a_fidelity_copy() {
    let body = r#"<w:p><w:r><w:t>abcdef</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 1), TextPosition::new(0, 4)),
            "X",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let entries = read_entries(&package);
    let main = String::from_utf8(entry(&entries, "word/document.xml").to_vec()).unwrap();
    assert!(main.contains("<w:t>aXef</w:t>"), "{main}");
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["aXef"]);
}

#[test]
fn typing_into_empty_paragraphs_generates_runs_and_keeps_paragraph_properties() {
    let body = r#"<w:p/><w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    assert_eq!(paragraph_texts(imported.document()), ["", ""]);
    imported.document_mut().paragraphs_mut()[0].push_text("甲");
    imported.document_mut().paragraphs_mut()[1].push_text("乙");

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let entries = read_entries(&package);
    let main = String::from_utf8(entry(&entries, "word/document.xml").to_vec()).unwrap();
    assert!(
        main.contains("<w:r><w:t xml:space=\"preserve\">甲</w:t></w:r>"),
        "{main}"
    );
    assert!(main.contains("<w:jc w:val=\"center\"/>"), "{main}");
    assert!(
        main.contains(
            r#"<w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">乙</w:t></w:r>"#
        ),
        "{main}"
    );
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["甲", "乙"]);
}

#[test]
fn disjoint_edits_keep_the_untouched_middle_run_formatting() {
    let body = r#"<w:p><w:r><w:t>BEFORE</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>KEEP BOLD</w:t></w:r><w:r><w:t>AFTER</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 6)),
            "X",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 10), TextPosition::new(0, 15)),
            "Y",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let entries = read_entries(&package);
    let main = String::from_utf8(entry(&entries, "word/document.xml").to_vec()).unwrap();
    assert!(
        main.contains("<w:rPr><w:b/></w:rPr><w:t>KEEP BOLD</w:t>"),
        "the untouched bold run was modified: {main}"
    );
    assert!(main.contains("<w:t>X</w:t>"), "{main}");
    assert!(main.contains("<w:t>Y</w:t>"), "{main}");
    assert!(
        !main.contains("<w:t>XKEEP"),
        "bold text moved into a normal run: {main}"
    );
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["XKEEP BOLDY"]);
}

#[test]
fn rejects_paragraph_reordering_before_writing_anything() {
    let directory = tempfile::tempdir().unwrap();
    let output_path = directory.path().join("swapped.docx");
    let body = r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>第一段</w:t></w:r></w:p><w:p><w:r><w:t>第二段</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    imported.document_mut().paragraphs_mut().swap(0, 1);

    let error = imported.write_fidelity_copy_file(&output_path).unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(ref reason) if reason.contains("reordering")),
        "{error:?}"
    );
    assert!(!output_path.exists());
}

#[test]
fn xml_space_default_is_switched_to_preserve_when_spaces_are_added() {
    let body = r#"<w:p><w:r><w:t xml:space="default">abc</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    *imported.document_mut().paragraphs_mut()[0].runs_mut()[0].text_mut() = " abc".to_owned();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let entries = read_entries(&package);
    let main = String::from_utf8(entry(&entries, "word/document.xml").to_vec()).unwrap();
    assert!(
        main.contains(r#"<w:t xml:space="preserve"> abc</w:t>"#),
        "{main}"
    );
    assert!(!main.contains(r#"xml:space="default""#), "{main}");
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), [" abc"]);
}

#[test]
fn deleting_the_first_of_two_duplicate_characters_keeps_the_later_formatting() {
    let body = r#"<w:p><w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>A</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .delete(TextRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 1),
        ))
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let main =
        String::from_utf8(entry(&read_entries(&package), "word/document.xml").to_vec()).unwrap();
    assert!(
        main.contains("<w:rPr><w:b/></w:rPr><w:t>A</w:t>"),
        "the surviving bold character lost its formatting: {main}"
    );
    assert!(
        main.contains("<w:r><w:t></w:t></w:r>"),
        "the deleted character's run should be empty: {main}"
    );
    assert!(
        !main.contains("<w:r><w:t>A</w:t></w:r>"),
        "the wrong (normal) run kept the character: {main}"
    );
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["A"]);
}

#[test]
fn identity_does_not_collide_across_imports() {
    let directory = tempfile::tempdir().unwrap();
    let output_path = directory.path().join("foreign.docx");
    let first = build_package(r#"<w:p><w:r><w:t>第一份文件</w:t></w:r></w:p>"#);
    let second = build_package(r#"<w:p><w:r><w:t>第二份文件</w:t></w:r></w:p>"#);
    let mut first_import = import_docx(Cursor::new(first)).unwrap();
    let second_import = import_docx(Cursor::new(second)).unwrap();

    first_import.replace_document(second_import.into_document());
    let error = first_import
        .write_fidelity_copy_file(&output_path)
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "a model from another import must be rejected: {error:?}"
    );
    assert!(!output_path.exists());
}

#[test]
fn xml_space_text_inside_attribute_values_is_not_treated_as_the_attribute() {
    let body = r#"<w:p><w:r><w:t xmlns:x="urn:example:xml:space" xml:space="default">abc</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    *imported.document_mut().paragraphs_mut()[0].runs_mut()[0].text_mut() = " abc".to_owned();

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let main =
        String::from_utf8(entry(&read_entries(&package), "word/document.xml").to_vec()).unwrap();
    assert_eq!(
        main.matches("xml:space=").count(),
        1,
        "the xml:space attribute was duplicated: {main}"
    );
    assert!(main.contains(r#"xml:space="preserve""#), "{main}");
    assert!(
        main.contains(r#"xmlns:x="urn:example:xml:space""#),
        "{main}"
    );
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), [" abc"]);
}

#[test]
fn net_unchanged_text_still_writes_the_edited_distribution() {
    let body = r#"<w:p><w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>A</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .delete(TextRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 1),
        ))
        .unwrap();
    editor.insert(TextPosition::new(0, 1), "A").unwrap();
    assert_eq!(
        paragraph_texts(editor.document()),
        ["AA"],
        "the edit sequence should end at the original text"
    );
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let main =
        String::from_utf8(entry(&read_entries(&package), "word/document.xml").to_vec()).unwrap();
    assert!(
        main.contains("<w:r><w:t></w:t></w:r>"),
        "the deleted normal character's run should stay empty: {main}"
    );
    assert!(
        main.contains("<w:rPr><w:b/></w:rPr><w:t>AA</w:t>"),
        "the surviving bold run should hold the paragraph text: {main}"
    );
    assert!(
        !main.contains("<w:r><w:t>A</w:t></w:r>"),
        "the deleted normal character was restored to its original position: {main}"
    );
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["AA"]);
}

#[test]
fn many_edits_with_zero_undo_budget_still_write_the_final_text() {
    let body = r#"<w:p><w:r><w:t>abcdef</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>ghijkl</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    let mut editor = Editor::with_history_budget(imported.document().clone(), 0);
    for index in 0..64 {
        let replacement = format!("{index:02}ABCDEFGHIJ");
        editor
            .replace(
                TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 12)),
                replacement,
            )
            .unwrap();
    }
    assert_eq!(editor.history_stats().undo_transactions, 1);
    assert_eq!(editor.history_stats().redo_transactions, 0);
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["63ABCDEFGHIJ"]);
}

#[test]
fn undo_after_merge_restores_slot_bounds_for_later_edits() {
    let body = r#"<w:p><w:r><w:t>甲</w:t></w:r></w:p><w:p><w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>A</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor.merge_paragraph(0).unwrap();
    editor.undo().unwrap();
    editor
        .delete(TextRange::new(
            TextPosition::new(1, 0),
            TextPosition::new(1, 1),
        ))
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let package = output.into_inner();
    let main =
        String::from_utf8(entry(&read_entries(&package), "word/document.xml").to_vec()).unwrap();
    assert!(
        main.contains("<w:rPr><w:b/></w:rPr><w:t>A</w:t>"),
        "the restored paragraph lost its bold slot after undo + edit: {main}"
    );
    let reopened = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["甲", "A"]);
}

#[test]
fn undo_restores_paragraph_identity_after_a_merge() {
    let body = r#"<w:p><w:r><w:t>甲</w:t></w:r></w:p><w:p><w:r><w:t>乙</w:t></w:r></w:p>"#;
    let mut imported = import_docx(Cursor::new(build_package(body))).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor.merge_paragraph(0).unwrap();

    imported.replace_document(editor.document().clone());
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );

    editor.undo().unwrap();
    imported.replace_document(editor.into_document());
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let reopened = import_docx(Cursor::new(output.into_inner())).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["甲", "乙"]);
}

// --- Workflow G, tranche 1: editable-scope capabilities and style fidelity ---

fn capability_of(imported: &ImportedDocx, id: CapabilityId) -> &Capability {
    imported
        .capability(id)
        .unwrap_or_else(|| panic!("capability {id} is missing"))
}

fn capability_ids(imported: &ImportedDocx) -> Vec<CapabilityId> {
    imported.capabilities().iter().map(Capability::id).collect()
}

fn entry_names(entries: &[(String, Vec<u8>)]) -> Vec<&str> {
    entries.iter().map(|(name, _)| name.as_str()).collect()
}

/// Asserts that the output equals the source main document after applying
/// exactly the given text-node replacements, and that every other part is
/// byte-identical.
fn assert_only_expected_text_changed(
    source_package: &[u8],
    output_package: &[u8],
    replacements: &[(&str, &str)],
) {
    let source_entries = read_entries(source_package);
    let output_entries = read_entries(output_package);
    let source_main = String::from_utf8(entry(&source_entries, "word/document.xml").to_vec())
        .expect("main document is UTF-8");
    let output_main = String::from_utf8(entry(&output_entries, "word/document.xml").to_vec())
        .expect("main document is UTF-8");
    let mut expected_main = source_main.clone();
    for (old, new) in replacements {
        assert!(
            expected_main.contains(old),
            "fixture text {old:?} is missing"
        );
        expected_main = expected_main.replacen(old, new, 1);
    }
    assert_eq!(
        output_main, expected_main,
        "the main document changed outside the expected text nodes"
    );
    assert_eq!(
        entry_names(&output_entries),
        entry_names(&source_entries),
        "the fidelity copy added or removed package parts"
    );
    for (name, contents) in &source_entries {
        if name == "word/document.xml" {
            continue;
        }
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(contents),
            "part {name} changed during fidelity save"
        );
    }
}

fn footnote_part() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:r><w:t>footnote body</w:t></w:r></w:p></w:footnote></w:footnotes>"#
}

fn endnote_part() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:endnote w:id="1"><w:p><w:r><w:t>endnote body</w:t></w:r></w:p></w:endnote></w:endnotes>"#
}

fn header_part() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>header text</w:t></w:r></w:p></w:hdr>"#
}

fn footer_part() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>footer text</w:t></w:r></w:p></w:ftr>"#
}

fn comments_part() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="3" w:author="Alice"><w:p><w:r><w:t>comment text</w:t></w:r></w:p></w:comment></w:comments>"#
}

/// A body that carries every optional structure the capability scan reports.
fn capability_body() -> &'static str {
    concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:spacing w:after="240"/><w:jc w:val="center"/><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:pPr><w:r><w:rPr><w:rStyle w:val="Strong"/><w:b/><w:i/><w:color w:val="1F4E79"/><w:sz w:val="24"/><w:rFonts w:ascii="Arial" w:eastAsia="宋体"/></w:rPr><w:t>styled heading</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:bookmarkStart w:id="1" w:name="anchor"/><w:r><w:t>list </w:t></w:r><w:hyperlink w:anchor="anchor"><w:r><w:t>link</w:t></w:r></w:hyperlink><w:r><w:t> text</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        r#"<w:p><w:r><w:t>Page </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><w:ins w:id="2" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>reviewer insertion</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:commentRangeStart w:id="3"/><w:r><w:t>commented text</w:t></w:r><w:commentRangeEnd w:id="3"/><w:r><w:commentReference w:id="3"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>note text</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>tail</w:t></w:r></w:p>"#,
    )
}

#[test]
fn capabilities_report_the_implemented_scope_for_a_plain_document() {
    let body = r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>plain</w:t></w:r></w:p>"#;
    let imported = import_docx(Cursor::new(build_package(body))).unwrap();

    assert_eq!(
        capability_ids(&imported),
        [
            CapabilityId::PlainBodyParagraphs,
            CapabilityId::CharacterStyles,
            CapabilityId::ParagraphStyles,
        ],
        "a plain document only reports the implemented scope"
    );
    for capability in imported.capabilities() {
        assert_eq!(capability.state(), CapabilityState::Editable);
        assert!(capability.state().is_editable());
        assert!(!capability.message().is_empty(), "{capability:?}");
    }
    for absent in [
        CapabilityId::Hyperlinks,
        CapabilityId::Bookmarks,
        CapabilityId::SimpleLists,
        CapabilityId::Tables,
        CapabilityId::HeaderFooterText,
        CapabilityId::FootnotesEndnotes,
        CapabilityId::Comments,
        CapabilityId::TrackedRevisions,
        CapabilityId::Fields,
        CapabilityId::Drawings,
        CapabilityId::Equations,
    ] {
        assert!(imported.capability(absent).is_none(), "{absent} reported");
    }
    assert!(imported.warnings().is_empty());
}

/// A package that contains every optional structure plus header, footer,
/// footnote, endnote and comment parts.
fn capability_package() -> Vec<u8> {
    build_package_with_parts(
        &document_xml(capability_body()),
        &[
            (
                "word/header1.xml",
                HEADER_CONTENT_TYPE,
                header_part().as_bytes(),
            ),
            (
                "word/footer1.xml",
                FOOTER_CONTENT_TYPE,
                footer_part().as_bytes(),
            ),
            (
                "word/footnotes.xml",
                FOOTNOTES_CONTENT_TYPE,
                footnote_part().as_bytes(),
            ),
            (
                "word/endnotes.xml",
                ENDNOTES_CONTENT_TYPE,
                endnote_part().as_bytes(),
            ),
            (
                "word/comments.xml",
                COMMENTS_CONTENT_TYPE,
                comments_part().as_bytes(),
            ),
        ],
    )
}

#[test]
fn capability_detection_covers_every_optional_structure_in_the_package() {
    let imported = import_docx(Cursor::new(capability_package())).unwrap();

    assert_eq!(
        capability_ids(&imported),
        [
            CapabilityId::PlainBodyParagraphs,
            CapabilityId::CharacterStyles,
            CapabilityId::ParagraphStyles,
            CapabilityId::Hyperlinks,
            CapabilityId::Bookmarks,
            CapabilityId::SimpleLists,
            CapabilityId::Tables,
            CapabilityId::HeaderFooterText,
            CapabilityId::FootnotesEndnotes,
            CapabilityId::Comments,
            CapabilityId::TrackedRevisions,
            CapabilityId::Fields,
            CapabilityId::Drawings,
            CapabilityId::Equations,
        ],
        "the capability list is ordered by identifier and complete"
    );

    for (id, state) in [
        (CapabilityId::PlainBodyParagraphs, CapabilityState::Editable),
        (CapabilityId::CharacterStyles, CapabilityState::Editable),
        (CapabilityId::ParagraphStyles, CapabilityState::Editable),
        (CapabilityId::Hyperlinks, CapabilityState::Editable),
        (CapabilityId::Bookmarks, CapabilityState::Editable),
        (CapabilityId::SimpleLists, CapabilityState::Editable),
        (CapabilityId::Tables, CapabilityState::Editable),
        (
            CapabilityId::HeaderFooterText,
            CapabilityState::PreservedReadOnly,
        ),
        (CapabilityId::Comments, CapabilityState::PreservedReadOnly),
        (
            CapabilityId::FootnotesEndnotes,
            CapabilityState::Unsupported,
        ),
        (CapabilityId::TrackedRevisions, CapabilityState::Unsupported),
        (CapabilityId::Fields, CapabilityState::Unsupported),
        (CapabilityId::Drawings, CapabilityState::Unsupported),
        (CapabilityId::Equations, CapabilityState::Unsupported),
    ] {
        assert_eq!(capability_of(&imported, id).state(), state, "{id}");
    }
    assert!(
        capability_of(&imported, CapabilityId::Hyperlinks)
            .message()
            .contains("link targets cannot be changed")
    );
    assert!(
        capability_of(&imported, CapabilityId::Tables)
            .message()
            .contains("table cell paragraph text is editable")
    );
    assert!(
        capability_of(&imported, CapabilityId::Tables)
            .message()
            .contains("not supported")
    );

    // Capabilities are an additional view: the paragraph warnings still list
    // every region that is preserved because it cannot be edited yet.
    let warnings = imported
        .warnings()
        .iter()
        .map(tiangong_docx::FidelityWarning::message)
        .collect::<Vec<_>>()
        .join("\n");
    for expected in [
        "a field",
        "tracked revision",
        "drawing or embedded object",
        "non-Word markup (<oMath>)",
        "a note reference",
        "a comment reference",
    ] {
        assert!(
            warnings.contains(expected),
            "{expected} missing: {warnings}"
        );
    }

    // Only plain-text paragraphs (with bookmark, hyperlink and comment anchors)
    // reach the editable model; the hyperlink text is part of the paragraph
    // text since tranche 2 and the table cell paragraph since tranche 3. Since
    // tranche 6 a `w:commentReference` keeps its paragraph read-only unless the
    // comments part is imported, and this package declares the part without a
    // comments relationship, so "commented text" stays out of the model.
    assert_eq!(
        paragraph_texts(imported.document()),
        ["styled heading", "list link text", "cell", "tail"]
    );
}

#[test]
fn editing_text_keeps_every_read_only_structure_verbatim() {
    let source_package = capability_package();
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 14)),
            "STYLED HEADING",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(3, 0), TextPosition::new(3, 4)),
            "TAIL",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>styled heading</w:t>", "<w:t>STYLED HEADING</w:t>"),
            ("<w:t>tail</w:t>", "<w:t>TAIL</w:t>"),
        ],
    );

    // Editing the editable paragraphs must not move a byte of the structures
    // the capability switches keep read-only.
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for preserved in [
        r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>"#,
        r#"<w:bookmarkStart w:id="1" w:name="anchor"/>"#,
        r#"<w:bookmarkEnd w:id="1"/>"#,
        r#"<w:hyperlink w:anchor="anchor"><w:r><w:t>link</w:t></w:r></w:hyperlink>"#,
        r#"<w:commentRangeStart w:id="3"/>"#,
        r#"<w:commentRangeEnd w:id="3"/>"#,
        r#"<w:commentReference w:id="3"/>"#,
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#,
        "<w:drawing>",
        r#"<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>"#,
        r#"<w:ins w:id="2" w:author="Alice" w:date="2026-01-01T00:00:00Z">"#,
        r#"<w:footnoteReference w:id="1"/>"#,
    ] {
        assert!(
            output_main.contains(preserved),
            "read-only structure lost: {preserved}\n{output_main}"
        );
    }

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["STYLED HEADING", "list link text", "cell", "TAIL"]
    );
    // The capability list of the produced package is unchanged.
    assert_eq!(capability_ids(&reopened), capability_ids(&imported));
}

// --- Workflow G, tranche 2: hyperlink text, bookmarks and simple lists ---

/// Returns the first `<w:hyperlink ...>` open tag of a main document, so a test
/// can compare it byte-for-byte across a save.
fn first_hyperlink_open_tag(main: &str) -> &str {
    let start = main
        .find("<w:hyperlink")
        .expect("the fixture contains a hyperlink");
    let end = start
        + main[start..]
            .find('>')
            .expect("the hyperlink open tag is closed");
    &main[start..=end]
}

/// Saves an unchanged import and asserts that every part, including the main
/// document, stays byte-identical.
fn assert_unchanged_save_keeps_every_part(source_package: &[u8]) {
    let imported = import_docx(Cursor::new(source_package.to_vec())).unwrap();
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_entries = read_entries(&output.into_inner());
    let source_entries = read_entries(source_package);
    assert_eq!(entry_names(&output_entries), entry_names(&source_entries));
    for (name, contents) in &source_entries {
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(contents),
            "part {name} changed during an unchanged save"
        );
    }
}

fn hyperlink_body() -> &'static str {
    concat!(
        r#"<w:p><w:r><w:t>alpha</w:t></w:r>"#,
        r#"<w:hyperlink w:anchor="mark"><w:r><w:rPr><w:b/></w:rPr><w:t>link</w:t></w:r></w:hyperlink>"#,
        r#"<w:r><w:t>omega</w:t></w:r></w:p>"#,
    )
}

#[test]
fn hyperlink_text_is_editable_and_edits_before_inside_and_after_keep_the_link_bytes() {
    let source_package = build_package(hyperlink_body());
    assert_unchanged_save_keeps_every_part(&source_package);

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["alphalinkomega"],
        "hyperlink text is part of the paragraph text"
    );
    let hyperlinks = capability_of(&imported, CapabilityId::Hyperlinks);
    assert_eq!(hyperlinks.state(), CapabilityState::Editable);
    assert!(
        hyperlinks
            .message()
            .contains("link targets cannot be changed")
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 5)),
            "ALPHA",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 5), TextPosition::new(0, 9)),
            "LINK",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 9), TextPosition::new(0, 14)),
            "OMEGA",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>alpha</w:t>", "<w:t>ALPHA</w:t>"),
            ("<w:t>link</w:t>", "<w:t>LINK</w:t>"),
            ("<w:t>omega</w:t>", "<w:t>OMEGA</w:t>"),
        ],
    );

    let source_main =
        String::from_utf8(entry(&read_entries(&source_package), "word/document.xml").to_vec())
            .unwrap();
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    let open_tag = first_hyperlink_open_tag(&source_main);
    assert_eq!(
        output_main.matches(open_tag).count(),
        1,
        "the hyperlink open tag changed: {output_main}"
    );
    assert!(
        output_main.contains(
            r#"<w:hyperlink w:anchor="mark"><w:r><w:rPr><w:b/></w:rPr><w:t>LINK</w:t></w:r></w:hyperlink>"#
        ),
        "the hyperlink subtree changed: {output_main}"
    );
    assert_eq!(
        output_main.matches("<w:hyperlink").count(),
        1,
        "{output_main}"
    );
    assert_eq!(
        output_main.matches("</w:hyperlink>").count(),
        1,
        "{output_main}"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["ALPHALINKOMEGA"]);
    assert_eq!(
        capability_of(&reopened, CapabilityId::Hyperlinks).state(),
        CapabilityState::Editable
    );
}

#[test]
fn caret_at_a_hyperlink_boundary_types_into_the_slot_that_starts_there() {
    // A caret offset that falls exactly on a text-node boundary belongs to the
    // slot that begins at that offset, matching the writer's slot distribution.
    // The hyperlink's left edge therefore types inside the link...
    let source_package = build_package(hyperlink_body());
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor.insert(TextPosition::new(0, 5), "X").unwrap();
    imported.replace_document(editor.into_document());
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>link</w:t>", "<w:t>Xlink</w:t>")],
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["alphaXlinkomega"]);

    // ...while its right edge belongs to the following run outside the link.
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor.insert(TextPosition::new(0, 9), "X").unwrap();
    imported.replace_document(editor.into_document());
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>omega</w:t>", "<w:t>Xomega</w:t>")],
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["alphalinkXomega"]);
}

#[test]
fn deleting_all_hyperlink_text_keeps_an_empty_hyperlink_element() {
    let source_package = build_package(hyperlink_body());
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .delete(TextRange::new(
            TextPosition::new(0, 5),
            TextPosition::new(0, 9),
        ))
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>link</w:t>", "<w:t></w:t>")],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert!(
        output_main.contains(
            r#"<w:hyperlink w:anchor="mark"><w:r><w:rPr><w:b/></w:rPr><w:t></w:t></w:r></w:hyperlink>"#
        ),
        "the empty hyperlink element was removed or rewritten: {output_main}"
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["alphaomega"]);
}

#[test]
fn replacing_text_across_the_hyperlink_boundary_keeps_the_link_element() {
    let source_package = build_package(hyperlink_body());
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 3), TextPosition::new(0, 7)),
            "X",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>alpha</w:t>", "<w:t>alpX</w:t>"),
            ("<w:t>link</w:t>", "<w:t>nk</w:t>"),
        ],
    );

    let source_main =
        String::from_utf8(entry(&read_entries(&source_package), "word/document.xml").to_vec())
            .unwrap();
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert_eq!(
        output_main
            .matches(first_hyperlink_open_tag(&source_main))
            .count(),
        1,
        "{output_main}"
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["alpXnkomega"]);
}

#[test]
fn hyperlink_with_a_relationship_id_keeps_the_rid_and_the_relationships_part() {
    let body = concat!(
        r#"<w:p><w:r><w:t>see </w:t></w:r>"#,
        r#"<w:hyperlink r:id="rId9" w:history="1"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>example</w:t></w:r></w:hyperlink></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(paragraph_texts(imported.document()), ["see example"]);
    assert_eq!(
        capability_of(&imported, CapabilityId::Hyperlinks).state(),
        CapabilityState::Editable
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 4), TextPosition::new(0, 11)),
            "sample",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    // The helper also hashes every non-main part, including document.xml.rels.
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>example</w:t>", "<w:t>sample</w:t>")],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert!(
        output_main.contains(r#"<w:hyperlink r:id="rId9" w:history="1">"#),
        "the relationship id or the hyperlink attributes changed: {output_main}"
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["see sample"]);
}

#[test]
fn editing_text_next_to_bookmarks_keeps_the_bookmark_markup_byte_identical() {
    let body = concat!(
        r#"<w:p><w:bookmarkStart w:id="7" w:name="mark"/>"#,
        r#"<w:r><w:t>alpha</w:t></w:r>"#,
        r#"<w:r><w:bookmarkStart w:id="8" w:name="inner"/><w:t>beta</w:t></w:r>"#,
        r#"<w:bookmarkEnd w:id="8"/>"#,
        r#"<w:r><w:t>omega</w:t></w:r>"#,
        r#"<w:bookmarkEnd w:id="7"/></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(paragraph_texts(imported.document()), ["alphabetaomega"]);
    let bookmarks = capability_of(&imported, CapabilityId::Bookmarks);
    assert_eq!(bookmarks.state(), CapabilityState::Editable);
    assert!(bookmarks.message().contains("cannot be renamed"));

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 5), TextPosition::new(0, 9)),
            "BETA",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>beta</w:t>", "<w:t>BETA</w:t>")],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for marker in [
        r#"<w:bookmarkStart w:id="7" w:name="mark"/>"#,
        r#"<w:bookmarkStart w:id="8" w:name="inner"/>"#,
        r#"<w:bookmarkEnd w:id="8"/>"#,
        r#"<w:bookmarkEnd w:id="7"/>"#,
    ] {
        assert_eq!(
            output_main.matches(marker).count(),
            1,
            "bookmark markup {marker} changed: {output_main}"
        );
    }
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["alphaBETAomega"]);
}

#[test]
fn editing_before_and_after_bookmarks_keeps_every_marker_byte_identical() {
    let body = concat!(
        r#"<w:p><w:bookmarkStart w:id="1" w:name="a"/>"#,
        r#"<w:r><w:t>before</w:t></w:r><w:bookmarkEnd w:id="1"/>"#,
        r#"<w:r><w:t>middle</w:t></w:r>"#,
        r#"<w:bookmarkStart w:id="2" w:name="b"/>"#,
        r#"<w:r><w:t>after</w:t></w:r><w:bookmarkEnd w:id="2"/></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(paragraph_texts(imported.document()), ["beforemiddleafter"]);

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 6)),
            "BEFORE",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 12), TextPosition::new(0, 17)),
            "AFTER",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>before</w:t>", "<w:t>BEFORE</w:t>"),
            ("<w:t>after</w:t>", "<w:t>AFTER</w:t>"),
        ],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for marker in [
        r#"<w:bookmarkStart w:id="1" w:name="a"/>"#,
        r#"<w:bookmarkEnd w:id="1"/>"#,
        r#"<w:bookmarkStart w:id="2" w:name="b"/>"#,
        r#"<w:bookmarkEnd w:id="2"/>"#,
    ] {
        assert_eq!(
            output_main.matches(marker).count(),
            1,
            "bookmark markup {marker} changed: {output_main}"
        );
    }
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["BEFOREmiddleAFTER"]);
}

#[test]
fn deleting_text_across_a_bookmark_boundary_keeps_both_markers() {
    let body = concat!(
        r#"<w:p><w:r><w:t>abc</w:t></w:r>"#,
        r#"<w:bookmarkStart w:id="5" w:name="edge"/>"#,
        r#"<w:bookmarkEnd w:id="5"/>"#,
        r#"<w:r><w:t>def</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .delete(TextRange::new(
            TextPosition::new(0, 2),
            TextPosition::new(0, 4),
        ))
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>abc</w:t>", "<w:t>ab</w:t>"),
            ("<w:t>def</w:t>", "<w:t>ef</w:t>"),
        ],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert!(
        output_main.contains(
            r#"<w:t>ab</w:t></w:r><w:bookmarkStart w:id="5" w:name="edge"/><w:bookmarkEnd w:id="5"/><w:r><w:t>ef</w:t>"#
        ),
        "a bookmark marker moved when text was deleted across it: {output_main}"
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["abef"]);
}

#[test]
fn a_bookmark_marker_between_two_runs_of_the_edited_text_survives() {
    let body = concat!(
        r#"<w:p><w:r><w:t>he</w:t></w:r>"#,
        r#"<w:r><w:bookmarkStart w:id="3" w:name="mid"/><w:t>aded</w:t></w:r>"#,
        r#"<w:bookmarkEnd w:id="3"/>"#,
        r#"<w:r><w:t>tail</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(paragraph_texts(imported.document()), ["headedtail"]);

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 6)),
            "HEADED",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>he</w:t>", "<w:t>HEADED</w:t>"),
            ("<w:t>aded</w:t>", "<w:t></w:t>"),
        ],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert!(
        output_main.contains(r#"<w:r><w:bookmarkStart w:id="3" w:name="mid"/><w:t></w:t></w:r>"#),
        "the bookmark marker inside the emptied run moved: {output_main}"
    );
    assert_eq!(
        output_main.matches(r#"<w:bookmarkEnd w:id="3"/>"#).count(),
        1,
        "{output_main}"
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["HEADEDtail"]);
}

#[test]
fn list_text_edits_keep_num_pr_and_the_numbering_part_byte_identical() {
    let body = concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>bullet item</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="2"/></w:numPr><w:ind w:left="720"/></w:pPr><w:r><w:t>numbered item</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>plain paragraph</w:t></w:r></w:p>"#,
    );
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let source_package = build_package_with_parts(
        &document_xml(body),
        &[(
            "word/numbering.xml",
            NUMBERING_CONTENT_TYPE,
            numbering.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["bullet item", "numbered item", "plain paragraph"]
    );
    let lists = capability_of(&imported, CapabilityId::SimpleLists);
    assert_eq!(lists.state(), CapabilityState::Editable);
    assert!(lists.message().contains("w:numPr"));
    assert!(lists.message().contains("not supported"));

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 11)),
            "BULLET ITEM",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 13)),
            "NUMBERED ITEM",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    // This also hashes word/numbering.xml and every other non-main part.
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>bullet item</w:t>", "<w:t>BULLET ITEM</w:t>"),
            ("<w:t>numbered item</w:t>", "<w:t>NUMBERED ITEM</w:t>"),
        ],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for preserved in [
        r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
        r#"<w:numPr><w:ilvl w:val="1"/><w:numId w:val="2"/></w:numPr>"#,
        r#"<w:ind w:left="720"/>"#,
    ] {
        assert_eq!(
            output_main.matches(preserved).count(),
            1,
            "list property {preserved} changed: {output_main}"
        );
    }
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["BULLET ITEM", "NUMBERED ITEM", "plain paragraph"]
    );

    // Adding or removing list paragraphs is a structural edit: the paragraph
    // count check rejects it before any XML is written.
    imported.document_mut().push_empty_paragraph();
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
}

#[test]
fn a_hyperlink_with_a_drawing_keeps_its_paragraph_out_of_the_model() {
    let body = concat!(
        r#"<w:p><w:r><w:t>first</w:t></w:r></w:p>"#,
        r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Picture 1"/></wp:inline></w:drawing></w:r></w:hyperlink></w:p>"#,
        r#"<w:p><w:r><w:t>last</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["first", "last"],
        "a hyperlink that contains a drawing keeps its paragraph read-only"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::Hyperlinks).state(),
        CapabilityState::Editable
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::Drawings).state(),
        CapabilityState::Unsupported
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

    // The preserved paragraph is still written byte-for-byte when the editable
    // paragraphs change.
    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>last</w:t>", "<w:t>last edited</w:t>")],
    );

    // Any structural edit is rejected, including a merge that would rewrite the
    // preserved paragraph's position.
    let mut editor = Editor::new(imported.document().clone());
    editor.merge_paragraph(0).unwrap();
    imported.replace_document(editor.into_document());
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
}

#[test]
fn a_hyperlink_with_a_field_keeps_its_paragraph_out_of_the_model() {
    let body = concat!(
        r#"<w:p><w:r><w:t>first</w:t></w:r></w:p>"#,
        r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:hyperlink></w:p>"#,
        r#"<w:p><w:r><w:t>last</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(paragraph_texts(imported.document()), ["first", "last"]);
    assert_eq!(
        capability_of(&imported, CapabilityId::Fields).state(),
        CapabilityState::Unsupported
    );
    let warnings = imported
        .warnings()
        .iter()
        .map(tiangong_docx::FidelityWarning::message)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(warnings.contains("a field"), "{warnings}");
    assert_unchanged_save_keeps_every_part(&source_package);

    imported.document_mut().push_empty_paragraph();
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
}

#[test]
fn tranche_2_reports_hyperlinks_bookmarks_and_simple_lists_as_editable() {
    let body = concat!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>"#,
        r#"<w:bookmarkStart w:id="1" w:name="m"/>"#,
        r#"<w:r><w:t>list </w:t></w:r>"#,
        r#"<w:hyperlink w:anchor="m"><w:r><w:t>link</w:t></w:r></w:hyperlink>"#,
        r#"<w:bookmarkEnd w:id="1"/></w:p>"#,
    );
    let imported = import_docx(Cursor::new(build_package(body))).unwrap();
    for (id, expected_fragment) in [
        (CapabilityId::Hyperlinks, "link targets cannot be changed"),
        (CapabilityId::Bookmarks, "cannot be renamed"),
        (CapabilityId::SimpleLists, "w:numPr"),
    ] {
        let capability = capability_of(&imported, id);
        assert_eq!(capability.state(), CapabilityState::Editable, "{id}");
        assert!(capability.state().is_editable(), "{id}");
        assert!(
            capability.message().contains(expected_fragment),
            "{id}: {}",
            capability.message()
        );
    }
    // Structures that remain read-only or unsupported keep their state.
    for absent in [
        CapabilityId::Tables,
        CapabilityId::HeaderFooterText,
        CapabilityId::FootnotesEndnotes,
        CapabilityId::Comments,
        CapabilityId::TrackedRevisions,
        CapabilityId::Fields,
        CapabilityId::Drawings,
        CapabilityId::Equations,
    ] {
        assert!(imported.capability(absent).is_none(), "{absent} reported");
    }
    assert_eq!(paragraph_texts(imported.document()), ["list link"]);
}

#[test]
fn tracked_revision_paragraphs_stay_read_only_and_keep_their_bytes() {
    let body = concat!(
        r#"<w:p><w:r><w:t>editable first</w:t></w:r></w:p>"#,
        r#"<w:p><w:ins w:id="1" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>reviewer inserted text</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:r><w:t>editable last</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["editable first", "editable last"],
        "a revision paragraph is not part of the editable model"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::TrackedRevisions).state(),
        CapabilityState::Unsupported
    );
    let warnings = imported
        .warnings()
        .iter()
        .map(tiangong_docx::FidelityWarning::message)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(warnings.contains("tracked revision"), "{warnings}");

    imported.document_mut().paragraphs_mut()[0].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[(
            "<w:t>editable first</w:t>",
            "<w:t>editable first edited</w:t>",
        )],
    );
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert!(
        output_main.contains(
            r#"<w:ins w:id="1" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>reviewer inserted text</w:t></w:r></w:ins>"#
        ),
        "the revision markup changed: {output_main}"
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["editable first edited", "editable last"]
    );

    // Editing a preserved region would need a paragraph that is not in the
    // model, so the save rejects the structural edit instead of rewriting XML.
    imported.document_mut().push_empty_paragraph();
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
}

#[test]
fn editing_a_styled_run_preserves_rpr_and_ppr_bytes() {
    let body = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:spacing w:before="240" w:after="120" w:line="360" w:lineRule="auto"/><w:jc w:val="both"/><w:rPr><w:b/><w:color w:val="1F4E79"/><w:sz w:val="28"/><w:rFonts w:ascii="Arial" w:eastAsia="宋体"/></w:rPr></w:pPr>"#,
        r#"<w:r><w:rPr><w:rStyle w:val="Strong"/><w:b/><w:i/><w:color w:val="C00000"/><w:sz w:val="24"/><w:rFonts w:ascii="Arial" w:eastAsia="宋体" w:hAnsi="Arial"/></w:rPr><w:t>styled text</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t> underlined</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 11)),
            "STYLED TEXT",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>styled text</w:t>", "<w:t>STYLED TEXT</w:t>")],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for preserved in [
        r#"<w:pStyle w:val="Heading1"/>"#,
        r#"<w:spacing w:before="240" w:after="120" w:line="360" w:lineRule="auto"/>"#,
        r#"<w:jc w:val="both"/>"#,
        r#"<w:rStyle w:val="Strong"/>"#,
        r#"<w:color w:val="C00000"/>"#,
        r#"<w:sz w:val="24"/>"#,
        r#"<w:rFonts w:ascii="Arial" w:eastAsia="宋体" w:hAnsi="Arial"/>"#,
        r#"<w:u w:val="single"/>"#,
    ] {
        assert!(
            output_main.contains(preserved),
            "style markup {preserved} was lost: {output_main}"
        );
    }
    assert_eq!(output_main.matches("<w:rPr>").count(), 3, "{output_main}");
    assert_eq!(output_main.matches("<w:pPr>").count(), 1, "{output_main}");

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["STYLED TEXT underlined"]
    );
}

#[test]
fn appending_a_model_run_next_to_styled_runs_keeps_their_rpr() {
    let body = concat!(
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:i/><w:color w:val="C00000"/></w:rPr><w:t>italic red</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(imported.document().paragraphs()[0].runs().len(), 2);

    imported.document_mut().paragraphs_mut()[0].push_text("追加");
    assert_eq!(imported.document().paragraphs()[0].runs().len(), 3);

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();

    // Fidelity save writes text nodes, not model runs: the appended text joins
    // the last original text node and keeps its run properties byte-for-byte.
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>italic red</w:t>", "<w:t>italic red追加</w:t>")],
    );
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert_eq!(output_main.matches("<w:rPr>").count(), 2, "{output_main}");
    assert!(
        output_main.contains("<w:rPr><w:b/></w:rPr><w:t>bold</w:t>"),
        "{output_main}"
    );
    assert!(
        output_main
            .contains(r#"<w:rPr><w:i/><w:color w:val="C00000"/></w:rPr><w:t>italic red追加</w:t>"#),
        "{output_main}"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(paragraph_texts(reopened.document()), ["bolditalic red追加"]);
}

#[test]
fn capabilities_of_the_deterministic_office_sample_match_its_structures() {
    // The sample is generated byte-identically on every run (tests/support/
    // office_samples.rs); no desktop Word or WPS installation is needed. Real
    // Office acceptance remains an external, manual step.
    let first = office_samples::rich_docx();
    assert_eq!(first, office_samples::rich_docx());
    let imported = import_docx(Cursor::new(first)).unwrap();

    assert_eq!(
        capability_of(&imported, CapabilityId::Tables).state(),
        CapabilityState::Editable
    );
    for unsupported in [
        CapabilityId::Drawings,
        CapabilityId::Fields,
        CapabilityId::TrackedRevisions,
    ] {
        assert_eq!(
            capability_of(&imported, unsupported).state(),
            CapabilityState::Unsupported,
            "{unsupported}"
        );
    }
    for absent in [
        CapabilityId::Hyperlinks,
        CapabilityId::Bookmarks,
        CapabilityId::SimpleLists,
        CapabilityId::HeaderFooterText,
        CapabilityId::FootnotesEndnotes,
        CapabilityId::Comments,
        CapabilityId::Equations,
    ] {
        assert!(imported.capability(absent).is_none(), "{absent} reported");
    }
    assert_eq!(
        capability_ids(&imported),
        [
            CapabilityId::PlainBodyParagraphs,
            CapabilityId::CharacterStyles,
            CapabilityId::ParagraphStyles,
            CapabilityId::Tables,
            CapabilityId::TrackedRevisions,
            CapabilityId::Fields,
            CapabilityId::Drawings,
        ]
    );
    assert_eq!(imported.warnings().len(), 3);
}

// --- Workflow G, tranche 3: table cell text ---

/// A 2x2 table with table properties, a column grid, row properties, cell
/// widths and cell shading. Only the cell paragraphs may be edited.
fn two_by_two_table() -> &'static str {
    concat!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/>"#,
        r#"<w:tblBorders><w:top w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="8" w:space="0" w:color="auto"/></w:tblBorders>"#,
        r#"<w:tblCellMar><w:left w:w="108" w:type="dxa"/></w:tblCellMar>"#,
        r#"<w:tblLook w:val="04A0" w:firstRow="1"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680"/><w:gridCol w:w="4680"/></w:tblGrid>"#,
        r#"<w:tr><w:trPr><w:cantSplit/><w:trHeight w:val="454"/></w:trPr>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="DEEBF7"/></w:tcPr>"#,
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>left upper</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>right upper</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>left lower</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>right lower</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    )
}

/// Returns every table structural fragment of the fixtures above so a test can
/// prove they survived byte-for-byte.
const TABLE_STRUCTURE: [&str; 11] = [
    r#"<w:tblStyle w:val="TableGrid"/>"#,
    r#"<w:tblW w:w="0" w:type="auto"/>"#,
    r#"<w:tblBorders><w:top w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="8" w:space="0" w:color="auto"/></w:tblBorders>"#,
    r#"<w:tblGrid><w:gridCol w:w="4680"/><w:gridCol w:w="4680"/></w:tblGrid>"#,
    r#"<w:trPr><w:cantSplit/><w:trHeight w:val="454"/></w:trPr>"#,
    r#"<w:tcPr><w:tcW w:w="4680" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="DEEBF7"/></w:tcPr>"#,
    r#"<w:jc w:val="center"/>"#,
    r#"<w:rPr><w:b/></w:rPr><w:t>left upper</w:t>"#,
    r#"<w:tblCellMar><w:left w:w="108" w:type="dxa"/></w:tblCellMar>"#,
    r#"<w:tblLook w:val="04A0" w:firstRow="1"/>"#,
    r#"<w:tcW w:w="4680" w:type="dxa"/>"#,
];

fn warnings_text(imported: &ImportedDocx) -> String {
    imported
        .warnings()
        .iter()
        .map(tiangong_docx::FidelityWarning::message)
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_table_structure_present(main: &str) {
    for fragment in TABLE_STRUCTURE {
        assert!(
            main.contains(fragment),
            "table structure {fragment} was lost: {main}"
        );
    }
    assert_eq!(main.matches("<w:tcPr>").count(), 4, "{main}");
    assert_eq!(main.matches("<w:gridCol").count(), 2, "{main}");
}

#[test]
fn table_cell_text_is_editable_and_only_the_edited_cell_text_node_changes() {
    let source_package = build_package(two_by_two_table());
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();

    assert_eq!(
        paragraph_texts(imported.document()),
        ["left upper", "right upper", "left lower", "right lower"],
        "every cell paragraph is one model paragraph, in document order"
    );
    assert!(
        imported.warnings().is_empty(),
        "{}",
        warnings_text(&imported)
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(2, 0), TextPosition::new(2, 10)),
            "LEFT LOWER",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>left lower</w:t>", "<w:t>LEFT LOWER</w:t>")],
    );

    // The edited cell keeps its own pPr and rPr, and every table, row and cell
    // property byte is untouched.
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert_table_structure_present(&output_main);
    assert_eq!(
        output_main
            .matches(r#"<w:pPr><w:jc w:val="center"/></w:pPr>"#)
            .count(),
        1,
        "{output_main}"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["left upper", "right upper", "LEFT LOWER", "right lower"]
    );
    assert_eq!(
        capability_of(&reopened, CapabilityId::Tables).state(),
        CapabilityState::Editable
    );
}

#[test]
fn table_between_body_paragraphs_keeps_document_order_and_the_middle_cell_edit() {
    let body = concat!(
        r#"<w:p><w:r><w:t>body before</w:t></w:r></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell one</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>cell two</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        r#"<w:p><w:r><w:t>body after</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body before", "cell one", "cell two", "body after"],
        "paragraph indices follow document order across the table"
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 11)),
            "BODY BEFORE",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(2, 0), TextPosition::new(2, 8)),
            "CELL TWO",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(3, 0), TextPosition::new(3, 10)),
            "BODY AFTER",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>body before</w:t>", "<w:t>BODY BEFORE</w:t>"),
            ("<w:t>cell two</w:t>", "<w:t>CELL TWO</w:t>"),
            ("<w:t>body after</w:t>", "<w:t>BODY AFTER</w:t>"),
        ],
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["BODY BEFORE", "cell one", "CELL TWO", "BODY AFTER"]
    );
}

#[test]
fn merged_cell_text_edits_keep_grid_span_and_vertical_merge_bytes() {
    let body = concat!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="4680"/><w:gridCol w:w="4680"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:tcW w:w="9360" w:type="dxa"/></w:tcPr>"#,
        r#"<w:p><w:r><w:t>merged header</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/><w:tcW w:w="4680" w:type="dxa"/></w:tcPr>"#,
        r#"<w:p><w:r><w:t>merge anchor</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:vMerge/><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr>"#,
        r#"</w:tbl>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["merged header", "merge anchor", ""],
        "the continuation cell contributes its own empty paragraph"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::Tables).state(),
        CapabilityState::Editable
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 13)),
            "MERGED HEADER",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 12)),
            "MERGE ANCHOR",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[
            ("<w:t>merged header</w:t>", "<w:t>MERGED HEADER</w:t>"),
            ("<w:t>merge anchor</w:t>", "<w:t>MERGE ANCHOR</w:t>"),
        ],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for preserved in [
        r#"<w:gridSpan w:val="2"/>"#,
        r#"<w:vMerge w:val="restart"/>"#,
        r#"<w:vMerge/>"#,
        r#"<w:tcW w:w="9360" w:type="dxa"/>"#,
    ] {
        assert_eq!(
            output_main.matches(preserved).count(),
            1,
            "merge markup {preserved} changed: {output_main}"
        );
    }
    // The empty continuation paragraph stays an empty self-closing element.
    assert!(
        output_main.contains("</w:tcPr><w:p/></w:tc>"),
        "{output_main}"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["MERGED HEADER", "MERGE ANCHOR", ""]
    );
}

#[test]
fn nested_table_cell_text_is_editable_recursively() {
    let body = concat!(
        r#"<w:tbl><w:tr><w:tc><w:tcPr><w:tcW w:w="9360" w:type="dxa"/></w:tcPr>"#,
        r#"<w:p><w:r><w:t>outer before</w:t></w:r></w:p>"#,
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr><w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>inner cell</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"</w:tbl><w:p><w:r><w:t>outer after</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["outer before", "inner cell", "outer after"],
        "a nested table is traversed like its enclosing table"
    );
    assert!(
        imported.warnings().is_empty(),
        "{}",
        warnings_text(&imported)
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 10)),
            "INNER CELL",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>inner cell</w:t>", "<w:t>INNER CELL</w:t>")],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert_eq!(output_main.matches("<w:tbl>").count(), 2, "{output_main}");
    assert_eq!(output_main.matches("<w:tr>").count(), 2, "{output_main}");
    assert_eq!(output_main.matches("<w:tc>").count(), 2, "{output_main}");

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["outer before", "INNER CELL", "outer after"]
    );
}

#[test]
fn a_cell_paragraph_with_a_field_stays_read_only_while_a_sibling_cell_is_editable() {
    let body = concat!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="4680"/><w:gridCol w:w="4680"/></w:tblGrid><w:tr>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Page </w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>plain cell</w:t></w:r></w:p></w:tc>"#,
        r#"</w:tr><w:tr>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:ins w:id="1" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>reviewed cell</w:t></w:r></w:ins></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>second plain cell</w:t></w:r></w:p></w:tc>"#,
        r#"</w:tr></w:tbl>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["plain cell", "second plain cell"],
        "the field and revision cell paragraphs stay out of the model"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("table cell paragraph 1 contains a field (<w:fldChar>)"),
        "{warnings}"
    );
    assert!(
        warnings.contains("table cell paragraph 3 contains a tracked revision (<w:ins>)"),
        "{warnings}"
    );
    assert!(
        warnings.contains("is preserved unchanged and is not editable"),
        "{warnings}"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::Fields).state(),
        CapabilityState::Unsupported
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::TrackedRevisions).state(),
        CapabilityState::Unsupported
    );

    imported.document_mut().paragraphs_mut()[0].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>plain cell</w:t>", "<w:t>plain cell edited</w:t>")],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for preserved in [
        r#"<w:t>Page </w:t>"#,
        r#"<w:fldChar w:fldCharType="begin"/>"#,
        r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#,
        r#"<w:fldChar w:fldCharType="end"/>"#,
        r#"<w:ins w:id="1" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>reviewed cell</w:t></w:r></w:ins>"#,
    ] {
        assert_eq!(
            output_main.matches(preserved).count(),
            1,
            "preserved cell markup {preserved} changed: {output_main}"
        );
    }

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["plain cell edited", "second plain cell"]
    );
    // The sibling cell edit did not change the warnings of the read-only cells.
    assert!(warnings_text(&reopened).contains("contains a field"));
    assert!(warnings_text(&reopened).contains("contains a tracked revision"));
}

#[test]
fn a_table_level_content_control_keeps_the_whole_table_preserved() {
    let body = concat!(
        r#"<w:p><w:r><w:t>before table</w:t></w:r></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>lost cell</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:sdt><w:sdtPr><w:id w:val="7"/></w:sdtPr><w:sdtContent><w:tr><w:tc><w:p><w:r><w:t>controlled cell</w:t></w:r></w:p></w:tc></w:tr></w:sdtContent></w:sdt>"#,
        r#"</w:tbl><w:p><w:r><w:t>after table</w:t></w:r></w:p>"#,
    );
    let source_package = build_package(body);
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["before table", "after table"],
        "table-level unsupported markup keeps the whole table out of the model"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains(
            "table 1 contains a content control (<w:sdt>); the whole table is preserved unchanged and is not editable"
        ),
        "{warnings}"
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 12)),
            "BEFORE TABLE",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>before table</w:t>", "<w:t>BEFORE TABLE</w:t>")],
    );

    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for preserved in [
        r#"<w:t>lost cell</w:t>"#,
        r#"<w:sdt><w:sdtPr><w:id w:val="7"/></w:sdtPr><w:sdtContent><w:tr><w:tc><w:p><w:r><w:t>controlled cell</w:t></w:r></w:p></w:tc></w:tr></w:sdtContent></w:sdt>"#,
        r#"<w:t>after table</w:t>"#,
    ] {
        assert_eq!(
            output_main.matches(preserved).count(),
            1,
            "preserved table content {preserved} changed: {output_main}"
        );
    }
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["BEFORE TABLE", "after table"]
    );
}

#[test]
fn adding_a_cell_paragraph_is_rejected_and_writes_no_output() {
    let directory = tempfile::tempdir().unwrap();
    let output_path = directory.path().join("rejected-table.docx");
    let mut imported = import_docx(Cursor::new(build_package(two_by_two_table()))).unwrap();
    assert_eq!(imported.document().paragraphs().len(), 4);

    // Inserting one more paragraph would need an original cell paragraph that
    // does not exist: adding rows, columns or cell paragraphs is unsupported.
    imported.document_mut().push_empty_paragraph();
    let error = imported.write_fidelity_copy_file(&output_path).unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
    assert!(!output_path.exists());

    // Reordering cell paragraphs is rejected by the identity check.
    let mut imported = import_docx(Cursor::new(build_package(two_by_two_table()))).unwrap();
    imported.document_mut().paragraphs_mut().swap(0, 1);
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
}

#[test]
fn tables_capability_is_editable_and_an_unchanged_table_save_is_byte_identical() {
    let source_package = build_package(two_by_two_table());
    assert_unchanged_save_keeps_every_part(&source_package);

    let imported = import_docx(Cursor::new(source_package)).unwrap();
    let tables = capability_of(&imported, CapabilityId::Tables);
    assert_eq!(tables.state(), CapabilityState::Editable);
    assert!(tables.state().is_editable());
    assert!(
        tables
            .message()
            .contains("table cell paragraph text is editable"),
        "{}",
        tables.message()
    );
    for fragment in [
        "merges",
        "widths",
        "shadows",
        "preserved byte-for-byte",
        "not supported",
    ] {
        assert!(
            tables.message().contains(fragment),
            "{fragment} missing from {}",
            tables.message()
        );
    }
}

#[test]
fn undo_and_redo_inside_a_table_paragraph_save_the_correct_text() {
    let source_package = build_package(two_by_two_table());
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();

    let mut editor = Editor::new(imported.document().clone());
    let outcome = editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 11)),
            "RIGHT UPPER",
        )
        .unwrap();
    assert!(outcome.changed());
    let undo = editor.undo().expect("the table edit is undoable");
    assert_eq!(
        paragraph_texts(editor.document())[1],
        "right upper",
        "undo restores the original cell text"
    );
    assert!(undo.changed());
    let redo = editor.redo().expect("the table edit is redoable");
    assert!(redo.changed());
    assert_eq!(
        paragraph_texts(editor.document())[1],
        "RIGHT UPPER",
        "redo restores the edited cell text"
    );
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_only_expected_text_changed(
        &source_package,
        &output_package,
        &[("<w:t>right upper</w:t>", "<w:t>RIGHT UPPER</w:t>")],
    );
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert_table_structure_present(&output_main);

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["left upper", "RIGHT UPPER", "left lower", "right lower"]
    );
}

// --- Workflow G, tranche 4: header and footer text ---

const HEADER_RELATIONSHIP_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const FOOTER_RELATIONSHIP_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";

/// A main document whose only section carries `sect_pr` and whose body is
/// `body`.
fn header_footer_main_document(body: &str, sect_pr: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}"><w:body>{body}<w:sectPr>{sect_pr}</w:sectPr></w:body></w:document>"#
    )
}

fn header_xml(paragraphs: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W_NS}" xmlns:r="{R_NS}">{paragraphs}</w:hdr>"#
    )
}

fn footer_xml(paragraphs: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr xmlns:w="{W_NS}" xmlns:r="{R_NS}">{paragraphs}</w:ftr>"#
    )
}

fn simple_paragraph(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"#)
}

/// Returns the relationship part name that belongs to `main_part`.
fn part_relationships_path(main_part: &str) -> String {
    match main_part.rsplit_once('/') {
        Some((directory, file)) => format!("{directory}/_rels/{file}.rels"),
        None => format!("_rels/{main_part}.rels"),
    }
}

/// Builds a package whose main part relationships declare `relationships`
/// (`(id, kind, target)`, where `kind` is `"header"`, `"footer"`, `"footnotes"`,
/// `"endnotes"` or `"comments"`) and whose content types and archive contain
/// `parts` (`(part name, content type, contents)`).
fn build_header_footer_package(
    main_part: &str,
    main_document: &str,
    relationships: &[(&str, &str, &str)],
    parts: &[(&str, &str, &[u8])],
) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let mut part_overrides = String::new();
    for (name, content_type, _) in parts {
        part_overrides.push_str(&format!(
            r#"<Override PartName="/{name}" ContentType="{content_type}"/>"#
        ));
    }
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{main_part}" ContentType="{MAIN_CONTENT_TYPE}"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>{part_overrides}</Types>"#
    );
    let root_relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{main_part}"/></Relationships>"#
    );
    let mut main_relationships = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
    );
    for (id, kind, target) in relationships {
        let relationship_type = match *kind {
            "header" => HEADER_RELATIONSHIP_TYPE,
            "footer" => FOOTER_RELATIONSHIP_TYPE,
            "footnotes" => FOOTNOTES_RELATIONSHIP_TYPE,
            "endnotes" => ENDNOTES_RELATIONSHIP_TYPE,
            "comments" => COMMENTS_RELATIONSHIP_TYPE,
            other => panic!("unknown relationship kind {other}"),
        };
        main_relationships.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{relationship_type}" Target="{target}"/>"#
        ));
    }
    main_relationships.push_str("</Relationships>");
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:styles xmlns:w="{W_NS}"><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style></w:styles>"#
    );

    zip_part(
        &mut archive,
        "[Content_Types].xml",
        content_types.as_bytes(),
    );
    zip_part(&mut archive, "_rels/.rels", root_relationships.as_bytes());
    zip_part(&mut archive, main_part, main_document.as_bytes());
    zip_part(
        &mut archive,
        &part_relationships_path(main_part),
        main_relationships.as_bytes(),
    );
    zip_part(&mut archive, "word/styles.xml", styles.as_bytes());
    for (name, _, contents) in parts {
        zip_part(&mut archive, name, contents);
    }
    archive.finish().unwrap().into_inner()
}

/// Asserts that every part equals the source part after applying exactly the
/// given text-node replacements, and that parts without a change are
/// byte-identical. `changes` is `(part name, replacements)`.
fn assert_expected_part_changes(
    source_package: &[u8],
    output_package: &[u8],
    changes: &[(&str, &[(&str, &str)])],
) {
    let source_entries = read_entries(source_package);
    let output_entries = read_entries(output_package);
    assert_eq!(
        entry_names(&output_entries),
        entry_names(&source_entries),
        "the fidelity copy added or removed package parts"
    );
    for (name, contents) in &source_entries {
        let expected = match changes.iter().find(|(part, _)| part == name) {
            Some((_, replacements)) => {
                let mut text = String::from_utf8(contents.clone())
                    .unwrap_or_else(|_| panic!("part {name} is not UTF-8"));
                for (old, new) in *replacements {
                    assert!(
                        text.contains(old),
                        "fixture text {old:?} is missing from {name}"
                    );
                    text = text.replacen(old, new, 1);
                }
                text.into_bytes()
            }
            None => contents.clone(),
        };
        assert_eq!(
            entry(&output_entries, name),
            expected.as_slice(),
            "part {name} changed outside the expected text nodes"
        );
    }
}

fn paragraph_location_fragments(imported: &ImportedDocx) -> Vec<String> {
    imported
        .paragraph_locations()
        .iter()
        .map(|location| match location {
            ParagraphLocation::Body => "body".to_owned(),
            ParagraphLocation::Header { part, kind } => format!("header {part} {kind:?}"),
            ParagraphLocation::Footer { part, kind } => format!("footer {part} {kind:?}"),
            ParagraphLocation::Footnote { part, id } => format!("footnote {part} {id}"),
            ParagraphLocation::Endnote { part, id } => format!("endnote {part} {id}"),
            ParagraphLocation::Comment { part, id } => format!("comment {part} {id}"),
            _ => "unknown".to_owned(),
        })
        .collect()
}

#[test]
fn header_text_is_editable_and_only_the_header_part_changes() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/>"#,
    );
    let header = header_xml(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>header text</w:t></w:r></w:p>"#,
    );
    let footer = footer_xml(&simple_paragraph("footer text"));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footer", "footer1.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            ("word/footer1.xml", FOOTER_CONTENT_TYPE, footer.as_bytes()),
        ],
    );
    let source_entries = read_entries(&source_package);

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "header text", "footer text"],
        "header and footer paragraphs follow the body in part order"
    );
    assert!(
        imported.warnings().is_empty(),
        "{}",
        warnings_text(&imported)
    );
    let capability = capability_of(&imported, CapabilityId::HeaderFooterText);
    assert_eq!(capability.state(), CapabilityState::Editable);
    assert!(
        capability
            .message()
            .contains("header and footer paragraph text is editable"),
        "{}",
        capability.message()
    );
    for fragment in ["not supported", "preserved byte-for-byte"] {
        assert!(
            capability.message().contains(fragment),
            "{fragment} missing from {}",
            capability.message()
        );
    }

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 11)),
            "HEADER TEXT",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/header1.xml",
            &[("<w:t>header text</w:t>", "<w:t>HEADER TEXT</w:t>")],
        )],
    );

    // The main body, the footer, the relationship part and the content types
    // keep their exact bytes.
    let output_entries = read_entries(&output_package);
    for name in [
        "word/document.xml",
        "word/footer1.xml",
        "word/_rels/document.xml.rels",
        "[Content_Types].xml",
    ] {
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(entry(&source_entries, name)),
            "part {name} changed during a header-only edit"
        );
    }
    let output_header = String::from_utf8(entry(&output_entries, "word/header1.xml").to_vec())
        .expect("the header part is UTF-8");
    assert!(
        output_header.contains(r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>HEADER TEXT</w:t>"#),
        "the header paragraph lost its pPr or rPr: {output_header}"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "HEADER TEXT", "footer text"]
    );
    assert_eq!(
        capability_of(&reopened, CapabilityId::HeaderFooterText).state(),
        CapabilityState::Editable
    );
}

#[test]
fn footer_text_is_editable_and_only_the_footer_part_changes() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    let footer = footer_xml(
        r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>footer text</w:t></w:r></w:p>"#,
    );
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footer", "footer1.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            ("word/footer1.xml", FOOTER_CONTENT_TYPE, footer.as_bytes()),
        ],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "header text", "footer text"]
    );
    imported.document_mut().paragraphs_mut()[2].push_text(" edited");

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/footer1.xml",
            &[("<w:t>footer text</w:t>", "<w:t>footer text edited</w:t>")],
        )],
    );

    let output_footer =
        String::from_utf8(entry(&read_entries(&output_package), "word/footer1.xml").to_vec())
            .unwrap();
    assert!(
        output_footer.contains(r#"<w:jc w:val="center"/>"#),
        "the footer paragraph lost its pPr: {output_footer}"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "header text", "footer text edited"]
    );
}

#[test]
fn first_page_and_even_page_headers_are_imported_in_reference_order() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        concat!(
            r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
            r#"<w:headerReference w:type="first" r:id="rId4"/>"#,
            r#"<w:headerReference w:type="even" r:id="rId5"/>"#,
        ),
    );
    let default_header = header_xml(&simple_paragraph("default header"));
    let first_header = header_xml(&simple_paragraph("first page header"));
    let even_header = header_xml(&simple_paragraph("even page header"));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "header", "header2.xml"),
            ("rId5", "header", "header3.xml"),
        ],
        &[
            (
                "word/header1.xml",
                HEADER_CONTENT_TYPE,
                default_header.as_bytes(),
            ),
            (
                "word/header2.xml",
                HEADER_CONTENT_TYPE,
                first_header.as_bytes(),
            ),
            (
                "word/header3.xml",
                HEADER_CONTENT_TYPE,
                even_header.as_bytes(),
            ),
        ],
    );

    let imported = import_docx(Cursor::new(source_package)).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            "body text",
            "default header",
            "first page header",
            "even page header"
        ]
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        [
            "body",
            "header word/header1.xml Default",
            "header word/header2.xml First",
            "header word/header3.xml Even",
        ]
    );
}

#[test]
fn a_header_part_referenced_by_two_sections_is_imported_and_written_once() {
    // A linked header: both the paragraph-level section break and the final body
    // section reference the same part through the same relationship.
    let main = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}"><w:body><w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rId3"/></w:sectPr></w:pPr><w:r><w:t>first section</w:t></w:r></w:p><w:p><w:r><w:t>second section</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rId3"/></w:sectPr></w:body></w:document>"#
    );
    let header = header_xml(&simple_paragraph("shared header"));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes())],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["first section", "second section", "shared header"],
        "a linked header is imported once"
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        ["body", "body", "header word/header1.xml Default"]
    );

    imported.document_mut().paragraphs_mut()[2].push_text(" linked");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/header1.xml",
            &[(
                "<w:t>shared header</w:t>",
                "<w:t>shared header linked</w:t>",
            )],
        )],
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["first section", "second section", "shared header linked"],
        "the linked header was written once"
    );
}

#[test]
fn body_and_header_edits_in_one_save_change_only_the_expected_text_nodes() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes())],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 9)),
            "BODY TEXT",
        )
        .unwrap();
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 11)),
            "HEADER TEXT",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[
            (
                "word/document.xml",
                &[("<w:t>body text</w:t>", "<w:t>BODY TEXT</w:t>")],
            ),
            (
                "word/header1.xml",
                &[("<w:t>header text</w:t>", "<w:t>HEADER TEXT</w:t>")],
            ),
        ],
    );
}

#[test]
fn an_unchanged_save_of_a_header_footer_package_is_byte_identical() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    let footer = footer_xml(&simple_paragraph("footer text"));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footer", "footer1.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            ("word/footer1.xml", FOOTER_CONTENT_TYPE, footer.as_bytes()),
        ],
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn a_header_paragraph_with_a_field_stays_read_only_and_its_sibling_stays_editable() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(concat!(
        r#"<w:p><w:r><w:t>Page </w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>sibling header text</w:t></w:r></w:p>"#,
    ));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes())],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "sibling header text"],
        "the field paragraph stays out of the model, its sibling does not"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("header paragraph 1 contains a field (<w:fldChar>)"),
        "{warnings}"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::HeaderFooterText).state(),
        CapabilityState::Editable,
        "the rest of the header part stays editable"
    );

    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/header1.xml",
            &[(
                "<w:t>sibling header text</w:t>",
                "<w:t>sibling header text edited</w:t>",
            )],
        )],
    );
    let output_header =
        String::from_utf8(entry(&read_entries(&output_package), "word/header1.xml").to_vec())
            .unwrap();
    assert!(
        output_header.contains(r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#),
        "the field instruction was rewritten: {output_header}"
    );
}

#[test]
fn an_unresolvable_header_reference_keeps_the_capability_read_only() {
    // The section references rId3, but the relationship part has no such entry.
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let source_package = build_header_footer_package("word/document.xml", &main, &[], &[]);

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text"],
        "an unresolvable header does not add paragraphs"
    );
    let capability = capability_of(&imported, CapabilityId::HeaderFooterText);
    assert_eq!(capability.state(), CapabilityState::PreservedReadOnly);
    assert!(
        capability.message().contains("not editable"),
        "{}",
        capability.message()
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("the header reference rId3 has no relationship"),
        "{warnings}"
    );

    // The body still imports and saves normally.
    imported.document_mut().paragraphs_mut()[0].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[(
            "word/document.xml",
            &[("<w:t>body text</w:t>", "<w:t>body text edited</w:t>")],
        )],
    );
}

#[test]
fn a_header_part_with_a_foreign_root_stays_read_only_with_a_warning() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    // A w:altChunk root is not a header, footer or document, so the part cannot
    // be traversed and stays verbatim.
    let foreign = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:altChunk xmlns:w="{W_NS}" xmlns:r="{R_NS}" r:id="rId9"/>"#
    );
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[("word/header1.xml", HEADER_CONTENT_TYPE, foreign.as_bytes())],
    );

    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(paragraph_texts(imported.document()), ["body text"]);
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("header part /word/header1.xml could not be imported"),
        "{warnings}"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::HeaderFooterText).state(),
        CapabilityState::PreservedReadOnly
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn paragraph_locations_align_with_the_model_and_label_every_paragraph() {
    let main = header_footer_main_document(
        concat!(
            r#"<w:p><w:r><w:t>body one</w:t></w:r></w:p>"#,
            r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell text</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        ),
        r#"<w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="even" r:id="rId4"/>"#,
    );
    let header = header_xml(&format!(
        "{}{}",
        simple_paragraph("header one"),
        simple_paragraph("header two")
    ));
    let footer = footer_xml(&simple_paragraph("footer text"));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footer", "footer1.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            ("word/footer1.xml", FOOTER_CONTENT_TYPE, footer.as_bytes()),
        ],
    );

    let imported = import_docx(Cursor::new(source_package)).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            "body one",
            "cell text",
            "header one",
            "header two",
            "footer text"
        ]
    );
    assert_eq!(
        imported.paragraph_locations().len(),
        imported.document().paragraphs().len(),
        "paragraph locations are aligned with the model"
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        [
            "body",
            "body",
            "header word/header1.xml Default",
            "header word/header1.xml Default",
            "footer word/footer1.xml Even",
        ]
    );
    assert!(matches!(
        imported.paragraph_locations()[0],
        ParagraphLocation::Body
    ));
    assert!(matches!(
        &imported.paragraph_locations()[4],
        ParagraphLocation::Footer {
            kind: HeaderFooterKind::Even,
            ..
        }
    ));
}

#[test]
fn undo_and_redo_inside_a_header_paragraph_save_the_correct_text() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(&format!(
        "{}{}",
        simple_paragraph("header first"),
        simple_paragraph("header second")
    ));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes())],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(2, 0), TextPosition::new(2, 13)),
            "HEADER SECOND",
        )
        .unwrap();
    editor.undo().expect("the header edit is undoable");
    assert_eq!(
        paragraph_texts(editor.document())[2],
        "header second",
        "undo restores the original header text"
    );
    editor.redo().expect("the header edit is redoable");
    assert_eq!(paragraph_texts(editor.document())[2], "HEADER SECOND");
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/header1.xml",
            &[("<w:t>header second</w:t>", "<w:t>HEADER SECOND</w:t>")],
        )],
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "header first", "HEADER SECOND"]
    );
}

#[test]
fn a_custom_main_part_name_resolves_headers_through_its_own_relationship_part() {
    let main_part = "word/custom/main-document.xml";
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(&simple_paragraph("custom header"));
    // The target is relative to word/custom/, so it resolves to
    // word/custom/header1.xml and not to word/header1.xml.
    let source_package = build_header_footer_package(
        main_part,
        &main,
        &[("rId3", "header", "header1.xml")],
        &[(
            "word/custom/header1.xml",
            HEADER_CONTENT_TYPE,
            header.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "custom header"]
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        ["body", "header word/custom/header1.xml Default"]
    );

    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/custom/header1.xml",
            &[(
                "<w:t>custom header</w:t>",
                "<w:t>custom header edited</w:t>",
            )],
        )],
    );
    let output_entries = read_entries(&output_package);
    assert!(
        output_entries
            .iter()
            .all(|(name, _)| name != "word/document.xml"),
        "a default main document part was invented"
    );
}

#[test]
fn table_text_inside_a_header_is_editable_and_keeps_the_table_bytes() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(concat!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr>"#,
        r#"<w:p><w:r><w:t>header cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    ));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes())],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "header cell"],
        "a header cell paragraph is one model paragraph"
    );

    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/header1.xml",
            &[("<w:t>header cell</w:t>", "<w:t>header cell edited</w:t>")],
        )],
    );
    let output_header =
        String::from_utf8(entry(&read_entries(&output_package), "word/header1.xml").to_vec())
            .unwrap();
    for fragment in [
        r#"<w:tblStyle w:val="TableGrid"/>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>"#,
        r#"<w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr>"#,
    ] {
        assert!(
            output_header.contains(fragment),
            "header table structure {fragment} was lost: {output_header}"
        );
    }
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "header cell edited"]
    );
}

#[test]
fn utf8_bom_in_a_header_part_is_preserved_and_editable() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let mut header = vec![0xEF, 0xBB, 0xBF];
    header.extend_from_slice(header_xml(&simple_paragraph("bom header")).as_bytes());
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[("word/header1.xml", HEADER_CONTENT_TYPE, header.as_slice())],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "bom header"]
    );
    imported.document_mut().paragraphs_mut()[1].push_text(" edited");

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/header1.xml",
            &[("<w:t>bom header</w:t>", "<w:t>bom header edited</w:t>")],
        )],
    );
    let output_header = entry(&read_entries(&output_package), "word/header1.xml").to_vec();
    assert_eq!(
        &output_header[..3],
        &[0xEF, 0xBB, 0xBF],
        "the rewritten header part lost its UTF-8 BOM"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "bom header edited"]
    );
}

#[test]
fn an_empty_header_part_is_imported_without_paragraphs_or_errors() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="first" r:id="rId3"/>"#,
    );
    let empty_header = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W_NS}" xmlns:r="{R_NS}"/>"#
    );
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[("rId3", "header", "header1.xml")],
        &[(
            "word/header1.xml",
            HEADER_CONTENT_TYPE,
            empty_header.as_bytes(),
        )],
    );

    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text"],
        "an empty header part contributes no paragraph"
    );
    assert!(
        !warnings_text(&imported).contains("could not be imported"),
        "{}",
        warnings_text(&imported)
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::HeaderFooterText).state(),
        CapabilityState::Editable
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn writing_a_header_footer_import_as_new_docx_keeps_only_body_paragraphs() {
    let main = header_footer_main_document(
        &simple_paragraph("body text"),
        r#"<w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    let footer = footer_xml(&simple_paragraph("footer text"));
    let source_package = build_header_footer_package(
        "word/document.xml",
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footer", "footer1.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            ("word/footer1.xml", FOOTER_CONTENT_TYPE, footer.as_bytes()),
        ],
    );

    let imported = import_docx(Cursor::new(source_package)).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "header text", "footer text"]
    );

    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("new.docx");
    imported.write_as_new_docx(&target).unwrap();

    let reopened = import_docx_file(&target).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text"],
        "header and footer paragraphs must not leak into the new body"
    );
    assert!(
        reopened
            .paragraph_locations()
            .iter()
            .all(|location| matches!(location, ParagraphLocation::Body))
    );
}

// --- Workflow G, tranche 5: footnote and endnote text ---

const FOOTNOTES_RELATIONSHIP_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes";
const ENDNOTES_RELATIONSHIP_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes";

/// A main document with a body and no header or footer references.
fn notes_main_document(body: &str) -> String {
    header_footer_main_document(body, "")
}

fn footnotes_xml(notes: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes xmlns:w="{W_NS}" xmlns:r="{R_NS}">{notes}</w:footnotes>"#
    )
}

fn endnotes_xml(notes: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:endnotes xmlns:w="{W_NS}" xmlns:r="{R_NS}">{notes}</w:endnotes>"#
    )
}

/// Builds a package whose main part relationships and content types cover
/// header, footer, footnote and endnote parts.
fn build_notes_package(
    main_document: &str,
    relationships: &[(&str, &str, &str)],
    parts: &[(&str, &str, &[u8])],
) -> Vec<u8> {
    build_header_footer_package("word/document.xml", main_document, relationships, parts)
}

/// The separator and continuation-separator notes Word writes into every notes
/// part. `element` is `footnote` or `endnote`.
fn standard_special_notes(element: &str) -> String {
    format!(
        concat!(
            r#"<w:{element} w:type="separator" w:id="-1"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:separator/></w:r></w:p></w:{element}>"#,
            r#"<w:{element} w:type="continuationSeparator" w:id="0"><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:{element}>"#,
        ),
        element = element
    )
}

/// One normal note with the reference mark, a paragraph style and one run.
fn note_element(element: &str, id: &str, text: &str) -> String {
    let mark = if element == "footnote" {
        "footnoteRef"
    } else {
        "endnoteRef"
    };
    format!(
        r#"<w:{element} w:id="{id}"><w:p><w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:{mark}/></w:r><w:r><w:t>{text}</w:t></w:r></w:p></w:{element}>"#,
        element = element,
        id = id,
        mark = mark,
        text = text
    )
}

/// A body paragraph whose last run carries a note reference.
fn body_with_note_reference(text: &str, reference: &str, id: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t>{text}</w:t></w:r><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:{reference} w:id="{id}"/></w:r></w:p>"#
    )
}

#[test]
fn footnote_text_is_editable_and_only_the_footnotes_part_changes() {
    let main = header_footer_main_document(
        &body_with_note_reference("body text", "footnoteReference", "1"),
        concat!(
            r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
            r#"<w:footerReference w:type="default" r:id="rId5"/>"#,
        ),
    );
    let header = header_xml(&simple_paragraph("header text"));
    let footer = footer_xml(&simple_paragraph("footer text"));
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "first note")
    ));
    let source_package = build_notes_package(
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footnotes", "footnotes.xml"),
            ("rId5", "footer", "footer1.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            (
                "word/footnotes.xml",
                FOOTNOTES_CONTENT_TYPE,
                footnotes.as_bytes(),
            ),
            ("word/footer1.xml", FOOTER_CONTENT_TYPE, footer.as_bytes()),
        ],
    );
    let source_entries = read_entries(&source_package);

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "header text", "footer text", "first note"],
        "the note paragraph follows the body, header and footer paragraphs"
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        [
            "body",
            "header word/header1.xml Default",
            "footer word/footer1.xml Default",
            "footnote word/footnotes.xml 1"
        ]
    );
    assert!(
        imported.warnings().is_empty(),
        "{}",
        warnings_text(&imported)
    );
    let capability = capability_of(&imported, CapabilityId::FootnotesEndnotes);
    assert_eq!(capability.state(), CapabilityState::Editable);
    assert!(
        capability
            .message()
            .contains("footnote and endnote paragraph text is editable"),
        "{}",
        capability.message()
    );
    for fragment in [
        "preserved byte-for-byte",
        "separator notes",
        "not supported",
        "adding or removing notes",
    ] {
        assert!(
            capability.message().contains(fragment),
            "{fragment} missing from {}",
            capability.message()
        );
    }

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(3, 0), TextPosition::new(3, 10)),
            "FIRST NOTE",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/footnotes.xml",
            &[("<w:t>first note</w:t>", "<w:t>FIRST NOTE</w:t>")],
        )],
    );

    let output_entries = read_entries(&output_package);
    for name in [
        "word/document.xml",
        "word/header1.xml",
        "word/footer1.xml",
        "word/_rels/document.xml.rels",
        "[Content_Types].xml",
    ] {
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(entry(&source_entries, name)),
            "part {name} changed during a footnote-only edit"
        );
    }
    let output_footnotes = String::from_utf8(entry(&output_entries, "word/footnotes.xml").to_vec())
        .expect("the footnotes part is UTF-8");
    assert!(
        output_footnotes.contains(&standard_special_notes("footnote")),
        "the separator notes were rewritten: {output_footnotes}"
    );
    assert!(
        output_footnotes.contains(
            r#"<w:pPr><w:pStyle w:val="FootnoteText"/></w:pPr><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t>FIRST NOTE</w:t>"#
        ),
        "the note paragraph lost its pPr, rPr or reference mark: {output_footnotes}"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "header text", "footer text", "FIRST NOTE"]
    );
    assert_eq!(
        capability_of(&reopened, CapabilityId::FootnotesEndnotes).state(),
        CapabilityState::Editable
    );
}

#[test]
fn endnote_text_is_editable_and_only_the_endnotes_part_changes() {
    let main = notes_main_document(&body_with_note_reference(
        "endnote body",
        "endnoteReference",
        "1",
    ));
    let endnotes = endnotes_xml(&format!(
        "{}{}",
        standard_special_notes("endnote"),
        note_element("endnote", "1", "endnote text")
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId5", "endnotes", "endnotes.xml")],
        &[(
            "word/endnotes.xml",
            ENDNOTES_CONTENT_TYPE,
            endnotes.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["endnote body", "endnote text"]
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        ["body", "endnote word/endnotes.xml 1"]
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::FootnotesEndnotes).state(),
        CapabilityState::Editable
    );

    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/endnotes.xml",
            &[("<w:t>endnote text</w:t>", "<w:t>endnote text edited</w:t>")],
        )],
    );
    assert!(
        String::from_utf8(entry(&read_entries(&output_package), "word/endnotes.xml").to_vec())
            .unwrap()
            .contains(r#"<w:endnoteRef/>"#),
        "the endnote reference mark was rewritten"
    );

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["endnote body", "endnote text edited"]
    );
}

#[test]
fn two_notes_in_one_part_can_be_edited_in_one_save() {
    let body = format!(
        "{}{}",
        body_with_note_reference("first body", "footnoteReference", "1"),
        body_with_note_reference("second body", "footnoteReference", "2")
    );
    let main = notes_main_document(&body);
    let footnotes = footnotes_xml(&format!(
        "{}{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "one"),
        note_element("footnote", "2", "two")
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["first body", "second body", "one", "two"],
        "both notes contribute their paragraphs in note order"
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        [
            "body",
            "body",
            "footnote word/footnotes.xml 1",
            "footnote word/footnotes.xml 2"
        ]
    );

    imported.document_mut().paragraphs_mut()[2].push_text(" edited");
    imported.document_mut().paragraphs_mut()[3].push_text(" edited too");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[(
            "word/footnotes.xml",
            &[
                ("<w:t>one</w:t>", "<w:t>one edited</w:t>"),
                ("<w:t>two</w:t>", "<w:t>two edited too</w:t>"),
            ],
        )],
    );
}

#[test]
fn separator_notes_stay_out_of_the_model_and_keep_their_bytes() {
    let main = notes_main_document(&body_with_note_reference(
        "body text",
        "footnoteReference",
        "1",
    ));
    // Pretty-printed like a Word part, with whitespace between the notes.
    let footnotes = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:footnotes xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\">\n  {}\n  {}\n</w:footnotes>",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "note text")
    );
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "note text"],
        "the separator notes are numbering furniture, not model paragraphs"
    );
    assert!(
        imported.warnings().is_empty(),
        "separator notes are expected and need no warning: {}",
        warnings_text(&imported)
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn a_body_note_reference_stays_editable_and_keeps_the_reference_bytes() {
    let reference = concat!(
        r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/><w:vertAlign w:val="superscript"/></w:rPr>"#,
        r#"<w:footnoteReference w:customMarkFollows="1" w:id="1"/></w:r>"#,
    );
    let main = notes_main_document(&format!(
        r#"<w:p><w:r><w:t>body text</w:t></w:r>{reference}</w:p>"#
    ));
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "note text")
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "note text"],
        "a note reference no longer keeps its paragraph out of the model"
    );
    assert!(
        !warnings_text(&imported).contains("note reference"),
        "{}",
        warnings_text(&imported)
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 9)),
            "BODY TEXT",
        )
        .unwrap();
    imported.replace_document(editor.into_document());
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/document.xml",
            &[("<w:t>body text</w:t>", "<w:t>BODY TEXT</w:t>")],
        )],
    );
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    assert!(
        output_main.contains(reference),
        "the note reference bytes changed: {output_main}"
    );
}

#[test]
fn a_note_paragraph_with_a_field_stays_read_only_next_to_an_editable_sibling() {
    let main = notes_main_document(&body_with_note_reference(
        "body text",
        "footnoteReference",
        "1",
    ));
    let field_note = concat!(
        r#"<w:footnote w:id="1"><w:p><w:r><w:t>Page </w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>sibling note text</w:t></w:r></w:p></w:footnote>"#,
    );
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        field_note
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "sibling note text"],
        "the field paragraph stays out of the model, its sibling does not"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("footnote paragraph 1 contains a field (<w:fldChar>)"),
        "{warnings}"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::FootnotesEndnotes).state(),
        CapabilityState::Editable,
        "the rest of the footnotes part stays editable"
    );

    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/footnotes.xml",
            &[(
                "<w:t>sibling note text</w:t>",
                "<w:t>sibling note text edited</w:t>",
            )],
        )],
    );
    let output_footnotes =
        String::from_utf8(entry(&read_entries(&output_package), "word/footnotes.xml").to_vec())
            .unwrap();
    assert!(
        output_footnotes.contains(r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#),
        "the field instruction was rewritten: {output_footnotes}"
    );
}

#[test]
fn a_note_with_a_content_control_is_preserved_whole_and_warned() {
    let main = notes_main_document(&format!(
        "{}{}",
        body_with_note_reference("first body", "footnoteReference", "1"),
        body_with_note_reference("second body", "footnoteReference", "2")
    ));
    let control_note = concat!(
        r#"<w:footnote w:id="1"><w:sdt><w:sdtContent>"#,
        r#"<w:p><w:r><w:t>wrapped note text</w:t></w:r></w:p>"#,
        r#"</w:sdtContent></w:sdt></w:footnote>"#,
    );
    let footnotes = footnotes_xml(&format!(
        "{}{}{}",
        standard_special_notes("footnote"),
        control_note,
        note_element("footnote", "2", "second note")
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["first body", "second body", "second note"],
        "a note that cannot be traversed is preserved whole"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("footnote 1 contains a content control (<w:sdt>)")
            && warnings.contains("the whole footnote is preserved"),
        "{warnings}"
    );

    imported.document_mut().paragraphs_mut()[2].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[(
            "word/footnotes.xml",
            &[("<w:t>second note</w:t>", "<w:t>second note edited</w:t>")],
        )],
    );
}

#[test]
fn a_missing_notes_part_keeps_note_references_unsupported() {
    let main = notes_main_document(&format!(
        "{}{}",
        simple_paragraph("plain body"),
        body_with_note_reference("note body", "footnoteReference", "1")
    ));
    // The relationship is declared, but the archive has no footnotes part.
    let source_package = build_notes_package(&main, &[("rId4", "footnotes", "footnotes.xml")], &[]);

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["plain body"],
        "without the notes part a reference keeps its paragraph read-only"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("footnote part /word/footnotes.xml is not usable"),
        "{warnings}"
    );
    assert!(
        warnings.contains("contains a note reference (<w:footnoteReference>)"),
        "{warnings}"
    );
    let capability = capability_of(&imported, CapabilityId::FootnotesEndnotes);
    assert_eq!(capability.state(), CapabilityState::Unsupported);
    assert!(
        capability.message().contains("not editable"),
        "{}",
        capability.message()
    );

    imported.document_mut().paragraphs_mut()[0].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[(
            "word/document.xml",
            &[("<w:t>plain body</w:t>", "<w:t>plain body edited</w:t>")],
        )],
    );
}

#[test]
fn a_note_reference_without_a_relationship_keeps_the_model_read_only() {
    let main = notes_main_document(&body_with_note_reference(
        "note body",
        "footnoteReference",
        "1",
    ));
    // The notes part is declared and present, but no relationship points at it.
    let footnotes = footnotes_xml(&note_element("footnote", "1", "note text"));
    let source_package = build_notes_package(
        &main,
        &[],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        Vec::<String>::new(),
        "without a resolvable notes part the reference paragraph stays read-only"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("has no footnotes relationship"),
        "{warnings}"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::FootnotesEndnotes).state(),
        CapabilityState::Unsupported
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn paragraph_locations_label_footnote_and_endnote_paragraphs() {
    let main = header_footer_main_document(
        &format!(
            "{}{}{}",
            simple_paragraph("body one"),
            body_with_note_reference("body two", "footnoteReference", "1"),
            body_with_note_reference("body three", "endnoteReference", "7")
        ),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    let footnotes = footnotes_xml(&format!(
        "{}{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "first note"),
        note_element("footnote", "2", "second note")
    ));
    let endnotes = endnotes_xml(&format!(
        "{}{}",
        standard_special_notes("endnote"),
        note_element("endnote", "7", "an endnote")
    ));
    let source_package = build_notes_package(
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footnotes", "footnotes.xml"),
            ("rId5", "endnotes", "endnotes.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            (
                "word/footnotes.xml",
                FOOTNOTES_CONTENT_TYPE,
                footnotes.as_bytes(),
            ),
            (
                "word/endnotes.xml",
                ENDNOTES_CONTENT_TYPE,
                endnotes.as_bytes(),
            ),
        ],
    );

    let imported = import_docx(Cursor::new(source_package)).unwrap();
    assert_eq!(
        imported.paragraph_locations().len(),
        imported.document().paragraphs().len(),
        "paragraph locations are aligned with the model"
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        [
            "body",
            "body",
            "body",
            "header word/header1.xml Default",
            "footnote word/footnotes.xml 1",
            "footnote word/footnotes.xml 2",
            "endnote word/endnotes.xml 7",
        ]
    );
    assert!(matches!(
        &imported.paragraph_locations()[4],
        ParagraphLocation::Footnote { part, id } if part == "word/footnotes.xml" && id == "1"
    ));
    assert!(matches!(
        &imported.paragraph_locations()[6],
        ParagraphLocation::Endnote { part, id } if part == "word/endnotes.xml" && id == "7"
    ));
}

#[test]
fn undo_and_redo_inside_a_footnote_paragraph_save_the_correct_text() {
    let main = notes_main_document(&body_with_note_reference(
        "body text",
        "footnoteReference",
        "1",
    ));
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "note first")
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 10)),
            "NOTE FIRST",
        )
        .unwrap();
    editor.undo().expect("the footnote edit is undoable");
    assert_eq!(
        paragraph_texts(editor.document())[1],
        "note first",
        "undo restores the original note text"
    );
    editor.redo().expect("the footnote edit is redoable");
    assert_eq!(paragraph_texts(editor.document())[1], "NOTE FIRST");
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/footnotes.xml",
            &[("<w:t>note first</w:t>", "<w:t>NOTE FIRST</w:t>")],
        )],
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "NOTE FIRST"]
    );
}

#[test]
fn adding_a_footnote_paragraph_is_rejected_with_unsupported_fidelity_edit() {
    let directory = tempfile::tempdir().unwrap();
    let output_path = directory.path().join("rejected-footnote.docx");
    let main = notes_main_document(&body_with_note_reference(
        "body text",
        "footnoteReference",
        "1",
    ));
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "note text")
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(imported.document().paragraphs().len(), 2);

    imported.document_mut().push_empty_paragraph();
    let error = imported.write_fidelity_copy_file(&output_path).unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
    assert!(!output_path.exists());

    // Removing a note paragraph is rejected by the same paragraph-count check.
    let mut imported = import_docx(Cursor::new(source_package)).unwrap();
    imported.document_mut().paragraphs_mut().pop();
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
}

#[test]
fn a_table_inside_a_footnote_is_editable_and_keeps_the_table_bytes() {
    let main = notes_main_document(&body_with_note_reference(
        "body text",
        "footnoteReference",
        "1",
    ));
    let table_note = concat!(
        r#"<w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>note text</w:t></w:r></w:p>"#,
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>note cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:footnote>"#,
    );
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        table_note
    ));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "note text", "note cell"],
        "a table inside a note follows the shared table rules"
    );

    imported.document_mut().paragraphs_mut()[2].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/footnotes.xml",
            &[("<w:t>note cell</w:t>", "<w:t>note cell edited</w:t>")],
        )],
    );
    let output_footnotes =
        String::from_utf8(entry(&read_entries(&output_package), "word/footnotes.xml").to_vec())
            .unwrap();
    for fragment in [
        r#"<w:tblStyle w:val="TableGrid"/>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>"#,
    ] {
        assert!(
            output_footnotes.contains(fragment),
            "note table structure {fragment} was lost: {output_footnotes}"
        );
    }
}

#[test]
fn an_unchanged_save_of_a_notes_package_is_byte_identical() {
    let main = header_footer_main_document(
        &format!(
            "{}{}",
            simple_paragraph("body text"),
            body_with_note_reference("note body", "footnoteReference", "1")
        ),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "note text")
    ));
    let endnotes = endnotes_xml(&format!(
        "{}{}",
        standard_special_notes("endnote"),
        note_element("endnote", "3", "endnote text")
    ));
    let source_package = build_notes_package(
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footnotes", "footnotes.xml"),
            ("rId5", "endnotes", "endnotes.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            (
                "word/footnotes.xml",
                FOOTNOTES_CONTENT_TYPE,
                footnotes.as_bytes(),
            ),
            (
                "word/endnotes.xml",
                ENDNOTES_CONTENT_TYPE,
                endnotes.as_bytes(),
            ),
        ],
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn a_declared_but_unreferenced_notes_part_does_not_add_paragraphs() {
    let main = notes_main_document(&simple_paragraph("body text"));
    let footnotes = footnotes_xml(&note_element("footnote", "1", "unused note text"));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );

    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text"],
        "an unreferenced notes part does not inflate the model"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::FootnotesEndnotes).state(),
        CapabilityState::Unsupported,
        "the capability is still detected, but stays as read-only as before"
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn writing_a_notes_import_as_new_docx_keeps_only_body_paragraphs() {
    let main = notes_main_document(&format!(
        "{}{}",
        simple_paragraph("body text"),
        body_with_note_reference("note body", "footnoteReference", "1")
    ));
    let footnotes = footnotes_xml(&note_element("footnote", "1", "note text"));
    let source_package = build_notes_package(
        &main,
        &[("rId4", "footnotes", "footnotes.xml")],
        &[(
            "word/footnotes.xml",
            FOOTNOTES_CONTENT_TYPE,
            footnotes.as_bytes(),
        )],
    );
    let imported = import_docx(Cursor::new(source_package)).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "note body", "note text"]
    );

    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("new.docx");
    imported.write_as_new_docx(&target).unwrap();

    let reopened = import_docx_file(&target).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "note body"],
        "note paragraphs must not leak into the new body"
    );
    assert!(
        reopened
            .paragraph_locations()
            .iter()
            .all(|location| matches!(location, ParagraphLocation::Body))
    );
}

// --- Workflow G, tranche 6: comment text ---

const COMMENTS_RELATIONSHIP_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";

fn comments_xml(comments: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="{W_NS}" xmlns:r="{R_NS}">{comments}</w:comments>"#
    )
}

/// One `w:comment` with stable metadata around `body`.
fn comment_element(id: &str, body: &str) -> String {
    format!(
        r#"<w:comment w:id="{id}" w:author="Alice" w:date="2026-01-02T03:04:05Z" w:initials="A">{body}</w:comment>"#
    )
}

/// The standard metadata attributes of [`comment_element`].
fn comment_open_tag(id: &str) -> String {
    format!(
        r#"<w:comment w:id="{id}" w:author="Alice" w:date="2026-01-02T03:04:05Z" w:initials="A">"#
    )
}

/// A body paragraph whose text is surrounded by comment anchors and ends with a
/// comment reference run.
fn body_with_comment(text: &str, id: &str) -> String {
    format!(
        r#"<w:p><w:commentRangeStart w:id="{id}"/><w:r><w:t>{text}</w:t></w:r><w:commentRangeEnd w:id="{id}"/><w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:commentReference w:id="{id}"/></w:r></w:p>"#
    )
}

/// Builds a package whose main part relationships may declare a comments part.
fn build_comments_package(
    main_document: &str,
    relationships: &[(&str, &str, &str)],
    parts: &[(&str, &str, &[u8])],
) -> Vec<u8> {
    build_notes_package(main_document, relationships, parts)
}

#[test]
fn comment_text_is_editable_and_only_the_comments_part_changes() {
    let main = header_footer_main_document(
        &format!(
            "{}{}{}",
            simple_paragraph("body text"),
            body_with_comment("commented body", "0"),
            body_with_note_reference("note body", "footnoteReference", "1")
        ),
        concat!(
            r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
            r#"<w:footerReference w:type="default" r:id="rId4"/>"#,
        ),
    );
    let header = header_xml(&simple_paragraph("header text"));
    let footer = footer_xml(&simple_paragraph("footer text"));
    let footnotes = footnotes_xml(&format!(
        "{}{}",
        standard_special_notes("footnote"),
        note_element("footnote", "1", "note text")
    ));
    let comments = comments_xml(&comment_element("0", &simple_paragraph("comment text")));
    let source_package = build_comments_package(
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId4", "footer", "footer1.xml"),
            ("rId5", "footnotes", "footnotes.xml"),
            ("rId6", "comments", "comments.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            ("word/footer1.xml", FOOTER_CONTENT_TYPE, footer.as_bytes()),
            (
                "word/footnotes.xml",
                FOOTNOTES_CONTENT_TYPE,
                footnotes.as_bytes(),
            ),
            (
                "word/comments.xml",
                COMMENTS_CONTENT_TYPE,
                comments.as_bytes(),
            ),
        ],
    );
    let source_entries = read_entries(&source_package);

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            "body text",
            "commented body",
            "note body",
            "header text",
            "footer text",
            "note text",
            "comment text"
        ],
        "comment paragraphs follow body, header, footer and note paragraphs"
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        [
            "body",
            "body",
            "body",
            "header word/header1.xml Default",
            "footer word/footer1.xml Default",
            "footnote word/footnotes.xml 1",
            "comment word/comments.xml 0"
        ]
    );
    assert!(
        imported.warnings().is_empty(),
        "{}",
        warnings_text(&imported)
    );
    let capability = capability_of(&imported, CapabilityId::Comments);
    assert_eq!(capability.state(), CapabilityState::Editable);
    for fragment in [
        "comment paragraph text is editable",
        "authors, dates and initials",
        "preserved byte-for-byte",
        "editing comment metadata are not supported",
    ] {
        assert!(
            capability.message().contains(fragment),
            "{fragment} missing from {}",
            capability.message()
        );
    }

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(6, 0), TextPosition::new(6, 12)),
            "COMMENT TEXT",
        )
        .unwrap();
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/comments.xml",
            &[("<w:t>comment text</w:t>", "<w:t>COMMENT TEXT</w:t>")],
        )],
    );

    let output_entries = read_entries(&output_package);
    for name in [
        "word/document.xml",
        "word/header1.xml",
        "word/footer1.xml",
        "word/footnotes.xml",
        "word/_rels/document.xml.rels",
        "[Content_Types].xml",
    ] {
        assert_eq!(
            sha256_hex(entry(&output_entries, name)),
            sha256_hex(entry(&source_entries, name)),
            "part {name} changed during a comment-only edit"
        );
    }
    let output_comments = String::from_utf8(entry(&output_entries, "word/comments.xml").to_vec())
        .expect("the comments part is UTF-8");
    assert!(
        output_comments.contains(&comment_open_tag("0")),
        "the comment id or metadata changed: {output_comments}"
    );
    let output_main =
        String::from_utf8(entry(&output_entries, "word/document.xml").to_vec()).unwrap();
    for preserved in [
        r#"<w:commentRangeStart w:id="0"/>"#,
        r#"<w:commentRangeEnd w:id="0"/>"#,
        r#"<w:commentReference w:id="0"/>"#,
    ] {
        assert!(
            output_main.contains(preserved),
            "comment anchor or reference lost: {preserved}\n{output_main}"
        );
    }

    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        [
            "body text",
            "commented body",
            "note body",
            "header text",
            "footer text",
            "note text",
            "COMMENT TEXT"
        ]
    );
    assert_eq!(
        capability_of(&reopened, CapabilityId::Comments).state(),
        CapabilityState::Editable
    );
}

#[test]
fn two_comments_can_be_edited_in_one_save() {
    let main = notes_main_document(&format!(
        "{}{}",
        body_with_comment("first body", "0"),
        body_with_comment("second body", "1")
    ));
    let comments = comments_xml(&format!(
        "{}{}",
        comment_element("0", &simple_paragraph("first comment")),
        comment_element("1", &simple_paragraph("second comment"))
    ));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            "first body",
            "second body",
            "first comment",
            "second comment"
        ],
        "both comments contribute their paragraphs in comment order"
    );

    imported.document_mut().paragraphs_mut()[2].push_text(" edited");
    imported.document_mut().paragraphs_mut()[3].push_text(" edited too");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[(
            "word/comments.xml",
            &[
                (
                    "<w:t>first comment</w:t>",
                    "<w:t>first comment edited</w:t>",
                ),
                (
                    "<w:t>second comment</w:t>",
                    "<w:t>second comment edited too</w:t>",
                ),
            ],
        )],
    );
}

#[test]
fn a_body_comment_reference_stays_editable_and_keeps_its_bytes() {
    let reference = concat!(
        r#"<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr>"#,
        r#"<w:commentReference w:id="2"/></w:r>"#,
    );
    let main = notes_main_document(&format!(
        r#"<w:p><w:commentRangeStart w:id="2"/><w:r><w:t>body text</w:t></w:r><w:commentRangeEnd w:id="2"/>{reference}</w:p>"#
    ));
    let comments = comments_xml(&comment_element("2", &simple_paragraph("comment text")));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "comment text"],
        "a comment reference no longer keeps its paragraph out of the model"
    );
    assert!(
        !warnings_text(&imported).contains("comment reference"),
        "{}",
        warnings_text(&imported)
    );

    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 9)),
            "BODY TEXT",
        )
        .unwrap();
    imported.replace_document(editor.into_document());
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/document.xml",
            &[("<w:t>body text</w:t>", "<w:t>BODY TEXT</w:t>")],
        )],
    );
    let output_entries = read_entries(&output_package);
    let output_main =
        String::from_utf8(entry(&output_entries, "word/document.xml").to_vec()).unwrap();
    assert!(
        output_main.contains(reference),
        "the comment reference bytes changed: {output_main}"
    );
    let output_comments = String::from_utf8(entry(&output_entries, "word/comments.xml").to_vec())
        .expect("the comments part is UTF-8");
    assert!(
        output_comments.contains(&comment_open_tag("2")),
        "the comment author, date or initials changed: {output_comments}"
    );
}

#[test]
fn comment_anchors_spanning_paragraphs_stay_editable_and_keep_their_bytes() {
    let main = notes_main_document(concat!(
        r#"<w:p><w:commentRangeStart w:id="5"/><w:r><w:t>first </w:t></w:r><w:r><w:t>part</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>second part</w:t></w:r><w:commentRangeEnd w:id="5"/>"#,
        r#"<w:r><w:commentReference w:id="5"/></w:r></w:p>"#,
    ));
    let comments = comments_xml(&comment_element("5", &simple_paragraph("comment text")));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["first part", "second part", "comment text"],
        "anchors spanning runs and paragraphs keep both paragraphs editable"
    );

    imported.document_mut().paragraphs_mut()[0].push_text(" edited");
    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/document.xml",
            &[
                ("<w:t>part</w:t>", "<w:t>part edited</w:t>"),
                ("<w:t>second part</w:t>", "<w:t>second part edited</w:t>"),
            ],
        )],
    );
    let output_main =
        String::from_utf8(entry(&read_entries(&output_package), "word/document.xml").to_vec())
            .unwrap();
    for preserved in [
        r#"<w:commentRangeStart w:id="5"/>"#,
        r#"<w:commentRangeEnd w:id="5"/>"#,
        r#"<w:commentReference w:id="5"/>"#,
    ] {
        assert!(
            output_main.contains(preserved),
            "cross-paragraph comment anchor lost: {preserved}\n{output_main}"
        );
    }
}

#[test]
fn a_declared_but_unreferenced_comments_part_does_not_add_paragraphs() {
    let main = notes_main_document(&simple_paragraph("body text"));
    let comments = comments_xml(&comment_element("0", &simple_paragraph("unused comment")));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text"],
        "a comments part the body never references does not inflate the model"
    );
    let capability = capability_of(&imported, CapabilityId::Comments);
    assert_eq!(
        capability.state(),
        CapabilityState::PreservedReadOnly,
        "the comments part is still detected, but stays read-only"
    );
    assert!(
        capability.message().contains("preserved verbatim"),
        "{}",
        capability.message()
    );
    assert!(
        warnings_text(&imported).contains("comment text is preserved unchanged"),
        "{}",
        warnings_text(&imported)
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn a_missing_comments_part_keeps_reference_paragraphs_read_only() {
    let main = notes_main_document(&format!(
        "{}{}",
        simple_paragraph("plain body"),
        body_with_comment("commented body", "0")
    ));
    // The relationship is declared, but the archive has no comments part.
    let source_package =
        build_comments_package(&main, &[("rId6", "comments", "comments.xml")], &[]);

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["plain body"],
        "without the comments part a reference keeps its paragraph read-only"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("comments part /word/comments.xml is not usable"),
        "{warnings}"
    );
    assert!(
        warnings.contains("contains a comment reference (<w:commentReference>)"),
        "{warnings}"
    );
    let capability = capability_of(&imported, CapabilityId::Comments);
    assert_eq!(capability.state(), CapabilityState::PreservedReadOnly);
    assert!(!capability.state().is_editable());

    imported.document_mut().paragraphs_mut()[0].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[(
            "word/document.xml",
            &[("<w:t>plain body</w:t>", "<w:t>plain body edited</w:t>")],
        )],
    );
}

#[test]
fn a_comment_reference_without_a_relationship_keeps_the_model_read_only() {
    let main = notes_main_document(&body_with_comment("commented body", "0"));
    // The part is declared and present, but no relationship points at it.
    let comments = comments_xml(&comment_element("0", &simple_paragraph("comment text")));
    let source_package = build_comments_package(
        &main,
        &[],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        Vec::<String>::new(),
        "without a resolvable comments part the reference paragraph stays read-only"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("has no comments relationship"),
        "{warnings}"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::Comments).state(),
        CapabilityState::PreservedReadOnly
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn a_comment_paragraph_with_a_field_stays_read_only_next_to_an_editable_sibling() {
    let main = notes_main_document(&body_with_comment("commented body", "1"));
    let field_comment = comment_element(
        "1",
        concat!(
            r#"<w:p><w:r><w:t>Page </w:t></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>sibling comment text</w:t></w:r></w:p>"#,
        ),
    );
    let comments = comments_xml(&field_comment);
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["commented body", "sibling comment text"],
        "the field paragraph stays out of the model, its sibling does not"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("comment paragraph 1 contains a field (<w:fldChar>)"),
        "{warnings}"
    );
    assert_eq!(
        capability_of(&imported, CapabilityId::Comments).state(),
        CapabilityState::Editable,
        "the rest of the comments part stays editable"
    );

    imported.document_mut().paragraphs_mut()[1].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/comments.xml",
            &[(
                "<w:t>sibling comment text</w:t>",
                "<w:t>sibling comment text edited</w:t>",
            )],
        )],
    );
    let output_comments =
        String::from_utf8(entry(&read_entries(&output_package), "word/comments.xml").to_vec())
            .unwrap();
    assert!(
        output_comments.contains(r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#),
        "the field instruction was rewritten: {output_comments}"
    );
}

#[test]
fn a_comment_with_a_table_is_editable_and_keeps_the_table_bytes() {
    let main = notes_main_document(&body_with_comment("commented body", "0"));
    let table_comment = comment_element(
        "0",
        concat!(
            r#"<w:p><w:r><w:t>comment text</w:t></w:r></w:p>"#,
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>"#,
            r#"<w:tr><w:tc><w:p><w:r><w:t>comment cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        ),
    );
    let comments = comments_xml(&table_comment);
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["commented body", "comment text", "comment cell"],
        "a table inside a comment follows the shared table rules"
    );

    imported.document_mut().paragraphs_mut()[2].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/comments.xml",
            &[("<w:t>comment cell</w:t>", "<w:t>comment cell edited</w:t>")],
        )],
    );
    let output_comments =
        String::from_utf8(entry(&read_entries(&output_package), "word/comments.xml").to_vec())
            .unwrap();
    for fragment in [
        r#"<w:tblStyle w:val="TableGrid"/>"#,
        r#"<w:tblGrid><w:gridCol w:w="4680"/></w:tblGrid>"#,
    ] {
        assert!(
            output_comments.contains(fragment),
            "comment table structure {fragment} was lost: {output_comments}"
        );
    }
}

#[test]
fn a_comment_with_a_content_control_is_preserved_whole_and_warned() {
    let main = notes_main_document(&format!(
        "{}{}",
        body_with_comment("first body", "0"),
        body_with_comment("second body", "1")
    ));
    let control_comment = comment_element(
        "0",
        concat!(
            r#"<w:sdt><w:sdtContent>"#,
            r#"<w:p><w:r><w:t>wrapped comment</w:t></w:r></w:p>"#,
            r#"</w:sdtContent></w:sdt>"#,
        ),
    );
    let comments = comments_xml(&format!(
        "{}{}",
        control_comment,
        comment_element("1", &simple_paragraph("second comment"))
    ));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["first body", "second body", "second comment"],
        "a comment that cannot be traversed is preserved whole"
    );
    let warnings = warnings_text(&imported);
    assert!(
        warnings.contains("comment 0 contains a content control (<w:sdt>)")
            && warnings.contains("the whole comment is preserved"),
        "{warnings}"
    );

    imported.document_mut().paragraphs_mut()[2].push_text(" edited");
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    assert_expected_part_changes(
        &source_package,
        &output.into_inner(),
        &[(
            "word/comments.xml",
            &[(
                "<w:t>second comment</w:t>",
                "<w:t>second comment edited</w:t>",
            )],
        )],
    );
}

#[test]
fn paragraph_locations_label_comment_paragraphs() {
    let main = header_footer_main_document(
        &format!(
            "{}{}",
            simple_paragraph("body one"),
            body_with_comment("body two", "3")
        ),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    let comments = comments_xml(&format!(
        "{}{}",
        comment_element("3", &simple_paragraph("first comment paragraph")),
        comment_element("4", &simple_paragraph("second comment"))
    ));
    let source_package = build_comments_package(
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId6", "comments", "comments.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            (
                "word/comments.xml",
                COMMENTS_CONTENT_TYPE,
                comments.as_bytes(),
            ),
        ],
    );

    let imported = import_docx(Cursor::new(source_package)).unwrap();
    assert_eq!(
        imported.paragraph_locations().len(),
        imported.document().paragraphs().len(),
        "paragraph locations are aligned with the model"
    );
    assert_eq!(
        paragraph_location_fragments(&imported),
        [
            "body",
            "body",
            "header word/header1.xml Default",
            "comment word/comments.xml 3",
            "comment word/comments.xml 4",
        ]
    );
    assert!(matches!(
        &imported.paragraph_locations()[3],
        ParagraphLocation::Comment { part, id } if part == "word/comments.xml" && id == "3"
    ));
    assert_eq!(
        paragraph_texts(imported.document()),
        [
            "body one",
            "body two",
            "header text",
            "first comment paragraph",
            "second comment"
        ]
    );
}

#[test]
fn undo_and_redo_inside_a_comment_paragraph_save_the_correct_text() {
    let main = notes_main_document(&body_with_comment("body text", "0"));
    let comments = comments_xml(&comment_element("0", &simple_paragraph("comment first")));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );

    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    let mut editor = Editor::new(imported.document().clone());
    editor
        .replace(
            TextRange::new(TextPosition::new(1, 0), TextPosition::new(1, 13)),
            "COMMENT FIRST",
        )
        .unwrap();
    editor.undo().expect("the comment edit is undoable");
    assert_eq!(
        paragraph_texts(editor.document())[1],
        "comment first",
        "undo restores the original comment text"
    );
    editor.redo().expect("the comment edit is redoable");
    assert_eq!(paragraph_texts(editor.document())[1], "COMMENT FIRST");
    imported.replace_document(editor.into_document());

    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let output_package = output.into_inner();
    assert_expected_part_changes(
        &source_package,
        &output_package,
        &[(
            "word/comments.xml",
            &[("<w:t>comment first</w:t>", "<w:t>COMMENT FIRST</w:t>")],
        )],
    );
    let reopened = import_docx(Cursor::new(output_package)).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "COMMENT FIRST"]
    );
}

#[test]
fn adding_a_comment_paragraph_is_rejected_with_unsupported_fidelity_edit() {
    let directory = tempfile::tempdir().unwrap();
    let output_path = directory.path().join("rejected-comment.docx");
    let main = notes_main_document(&body_with_comment("body text", "0"));
    let comments = comments_xml(&comment_element("0", &simple_paragraph("comment text")));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );
    let mut imported = import_docx(Cursor::new(source_package.clone())).unwrap();
    assert_eq!(imported.document().paragraphs().len(), 2);

    imported.document_mut().push_empty_paragraph();
    let error = imported.write_fidelity_copy_file(&output_path).unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
    assert!(!output_path.exists());

    // Removing a comment paragraph is rejected by the same paragraph-count check.
    let mut imported = import_docx(Cursor::new(source_package)).unwrap();
    imported.document_mut().paragraphs_mut().pop();
    let error = imported
        .write_fidelity_copy(&mut Cursor::new(Vec::new()))
        .unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedFidelityEdit(_)),
        "{error:?}"
    );
}

#[test]
fn an_unchanged_save_of_a_comments_package_is_byte_identical() {
    let main = header_footer_main_document(
        &format!(
            "{}{}",
            simple_paragraph("body text"),
            body_with_comment("commented body", "0")
        ),
        r#"<w:headerReference w:type="default" r:id="rId3"/>"#,
    );
    let header = header_xml(&simple_paragraph("header text"));
    // Pretty-printed like a Word part, with whitespace between the comments.
    let comments = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:comments xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\">\n  {}\n  {}\n</w:comments>",
        comment_element("0", &simple_paragraph("comment text")),
        comment_element("1", &simple_paragraph("second comment"))
    );
    let source_package = build_comments_package(
        &main,
        &[
            ("rId3", "header", "header1.xml"),
            ("rId6", "comments", "comments.xml"),
        ],
        &[
            ("word/header1.xml", HEADER_CONTENT_TYPE, header.as_bytes()),
            (
                "word/comments.xml",
                COMMENTS_CONTENT_TYPE,
                comments.as_bytes(),
            ),
        ],
    );
    assert_unchanged_save_keeps_every_part(&source_package);
}

#[test]
fn writing_a_comments_import_as_new_docx_keeps_only_body_paragraphs() {
    let main = notes_main_document(&format!(
        "{}{}",
        simple_paragraph("body text"),
        body_with_comment("commented body", "0")
    ));
    let comments = comments_xml(&comment_element("0", &simple_paragraph("comment text")));
    let source_package = build_comments_package(
        &main,
        &[("rId6", "comments", "comments.xml")],
        &[(
            "word/comments.xml",
            COMMENTS_CONTENT_TYPE,
            comments.as_bytes(),
        )],
    );
    let imported = import_docx(Cursor::new(source_package)).unwrap();
    assert_eq!(
        paragraph_texts(imported.document()),
        ["body text", "commented body", "comment text"]
    );

    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("new.docx");
    imported.write_as_new_docx(&target).unwrap();

    let reopened = import_docx_file(&target).unwrap();
    assert_eq!(
        paragraph_texts(reopened.document()),
        ["body text", "commented body"],
        "comment paragraphs must not leak into the new body"
    );
    assert!(
        reopened
            .paragraph_locations()
            .iter()
            .all(|location| matches!(location, ParagraphLocation::Body))
    );
}
