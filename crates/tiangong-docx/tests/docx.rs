// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::sync::{Arc, Barrier};
use std::thread;

use tiangong_docx::{
    Document, DocxError, Paragraph, import_docx, import_docx_file, write_new_docx,
    write_new_docx_file,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const CONTENT_TYPES: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const WORD_NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn paragraph(text: &str) -> Paragraph {
    let mut paragraph = Paragraph::new();
    paragraph.push_text(text);
    paragraph
}

fn document_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{WORD_NAMESPACE}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    )
}

fn zip_part(archive: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, contents: &[u8]) {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    archive.start_file(name, options).unwrap();
    archive.write_all(contents).unwrap();
}

fn test_package(
    main_part: &str,
    office_document_target: Option<&str>,
    main_document_xml: &str,
) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{main_part}" ContentType="{CONTENT_TYPES}"/></Types>"#
    );
    let relationships = match office_document_target {
        Some(target) => format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{target}"/></Relationships>"#
        ),
        None => r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="word/styles.xml"/></Relationships>"#.to_owned(),
    };
    zip_part(
        &mut archive,
        "[Content_Types].xml",
        content_types.as_bytes(),
    );
    zip_part(&mut archive, "_rels/.rels", relationships.as_bytes());
    zip_part(&mut archive, main_part, main_document_xml.as_bytes());
    // A normal package can contain media. The importer opens only package
    // metadata and the selected main document.
    zip_part(&mut archive, "word/media/unused.bin", &[0_u8; 8192]);
    archive.finish().unwrap().into_inner()
}

fn read_part(package: &[u8], name: &str) -> String {
    let mut archive = ZipArchive::new(Cursor::new(package.to_vec())).unwrap();
    let mut part = archive.by_name(name).unwrap();
    let mut contents = String::new();
    part.read_to_string(&mut contents).unwrap();
    contents
}

#[test]
fn round_trips_mixed_text_blank_paragraphs_and_xml_escapes() {
    let mut document = Document::new();
    let mut mixed = Paragraph::new();
    mixed.push_text("Hello ");
    mixed.push_text("天工 Office");
    document.push_paragraph(mixed);
    document.push_empty_paragraph();
    document.push_empty_paragraph();
    document.push_paragraph(paragraph("XML <&> \"quoted\" 'apostrophe'"));
    document.push_paragraph(paragraph(" leading, middle  and trailing "));

    let mut output = Cursor::new(Vec::new());
    write_new_docx(&document, &mut output).unwrap();
    let package = output.into_inner();

    let main_xml = read_part(&package, "word/document.xml");
    assert!(main_xml.contains("&lt;"));
    assert!(main_xml.contains("&amp;"));
    assert!(main_xml.contains("&gt;"));
    assert!(main_xml.contains(r#"xml:space="preserve""#));
    assert_eq!(main_xml.matches("<w:p>").count(), 5);

    let imported = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(imported.document(), &document);
}

#[test]
fn import_resolves_internal_main_document_relationship_and_content_type() {
    let body = "<w:p><w:r><w:t>内部主文档</w:t></w:r></w:p>";
    let package = test_package(
        "word/custom-main.xml",
        Some("./word/custom-main.xml"),
        &document_xml(body),
    );

    let imported = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(imported.document().paragraphs(), &[paragraph("内部主文档")]);
}

#[test]
fn self_closing_formatting_and_bookmark_nodes_do_not_pollute_context() {
    let body = r#"<w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:bookmarkStart w:id="0" w:name="mark"/><w:r><w:rPr><w:rFonts w:ascii="Arial" w:eastAsia="宋体"/><w:lang w:eastAsia="zh-CN" w:val="en-US"/></w:rPr><w:t>天工 Office &amp; XML &lt;test&gt;</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p><w:p/><w:p><w:r><w:t>第二段 Mixed 文本</w:t></w:r></w:p>"#;
    let package = test_package(
        "word/document.xml",
        Some("word/document.xml"),
        &document_xml(body),
    );

    let imported = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(
        imported.document().paragraphs(),
        &[
            paragraph("天工 Office & XML <test>"),
            Paragraph::new(),
            paragraph("第二段 Mixed 文本"),
        ]
    );
}

#[test]
fn rejects_corrupt_zip() {
    let error = import_docx(Cursor::new(b"PK\x03\x04not a valid archive".to_vec())).unwrap_err();
    assert!(matches!(error, DocxError::InvalidZip(_)), "{error:?}");
}

#[test]
fn reports_missing_office_document_relationship() {
    let package = test_package(
        "word/document.xml",
        None,
        &document_xml("<w:p><w:r><w:t>text</w:t></w:r></w:p>"),
    );
    let error = import_docx(Cursor::new(package)).unwrap_err();
    assert!(
        matches!(error, DocxError::MissingMainDocumentRelationship),
        "{error:?}"
    );
}

#[test]
fn rejects_table_instead_of_flattening_it() {
    let body =
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>table cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let package = test_package(
        "word/document.xml",
        Some("word/document.xml"),
        &document_xml(body),
    );
    let error = import_docx(Cursor::new(package)).unwrap_err();
    assert!(
        matches!(error, DocxError::UnsupportedStructure(ref element) if element == "w:tbl"),
        "{error:?}"
    );
}

#[test]
fn new_file_api_never_overwrites_the_source_or_an_existing_target() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.docx");
    let document = Document::from_paragraphs([paragraph("original")]);
    write_new_docx_file(&document, &source).unwrap();
    let original_bytes = fs::read(&source).unwrap();

    let mut imported = import_docx_file(&source).unwrap();
    imported.document_mut().push_empty_paragraph();
    let error = imported.write_as_new_docx(&source).unwrap_err();
    assert!(matches!(error, DocxError::TargetExists(path) if path == source));
    assert_eq!(fs::read(&source).unwrap(), original_bytes);

    let existing = directory.path().join("existing.docx");
    fs::write(&existing, b"sentinel").unwrap();
    let error = write_new_docx_file(&document, &existing).unwrap_err();
    assert!(matches!(error, DocxError::TargetExists(path) if path == existing));
    assert_eq!(fs::read(&existing).unwrap(), b"sentinel");
}

#[test]
fn concurrent_new_file_writers_have_a_single_owner() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("shared.docx");
    let document = Arc::new(Document::from_paragraphs([paragraph("concurrent 天工")]));
    let barrier = Arc::new(Barrier::new(8));
    let mut workers = Vec::new();

    for _ in 0..8 {
        let document = Arc::clone(&document);
        let barrier = Arc::clone(&barrier);
        let target = target.clone();
        workers.push(thread::spawn(move || {
            barrier.wait();
            write_new_docx_file(&document, &target)
        }));
    }

    let results = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(
                |result| matches!(result, Err(DocxError::TargetExists(path)) if path == &target)
            )
            .count(),
        7
    );
    assert_eq!(
        import_docx_file(&target).unwrap().document().paragraphs(),
        &[paragraph("concurrent 天工")]
    );
    let names = fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<Vec<_>>();
    assert_eq!(names, [std::ffi::OsString::from("shared.docx")]);
}
