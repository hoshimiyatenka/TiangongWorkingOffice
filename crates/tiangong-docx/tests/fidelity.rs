// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

use std::fs;
use std::io::{Cursor, Read, Write};

use sha2::{Digest, Sha256};
use tiangong_docx::{DocxError, Editor, TextPosition, TextRange, import_docx, import_docx_file};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const MAIN_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";

const PNG: [u8; 70] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 218, 99, 252, 207, 192, 80, 15, 0, 4,
    133, 1, 128, 132, 169, 140, 33, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn document_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}" xmlns:wp="{WP_NS}" xmlns:a="{A_NS}" xmlns:pic="{PIC_NS}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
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
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="{MAIN_CONTENT_TYPE}"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#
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
    archive.finish().unwrap().into_inner()
}

fn read_entries(package: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(package.to_vec())).unwrap();
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let name = file.name().to_owned();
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
        ["保真另存标题", "这里是需要修改的正文。", "最后一段保留。"]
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
        ["保真另存标题", "这里是已经修改后的正文。", "最后一段保留。"]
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
