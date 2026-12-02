// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;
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

/// Returns the sorted entry names of a directory, so leftover temporary files
/// are visible in assertions.
fn directory_entries(directory: &Path) -> Vec<String> {
    let mut names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// Predefined entities and character references resolve to their characters.
///
/// quick-xml 0.41 emits every reference as its own `Event::GeneralRef` instead
/// of folding it into the surrounding `Text` bytes, so this pins that a split
/// reference still reassembles into one text slot, for both spellings
/// (`&amp;` and `&#65;`).
#[test]
fn predefined_and_character_references_resolve_to_text() {
    let body = r#"<w:p><w:r><w:t>a&amp;b&lt;c&gt;d&quot;e&apos;f</w:t></w:r></w:p><w:p/><w:p><w:r><w:t>&#65;&#x42;&#x43;</w:t></w:r></w:p>"#;
    let package = test_package(
        "word/document.xml",
        Some("word/document.xml"),
        &document_xml(body),
    );

    let imported = import_docx(Cursor::new(package)).unwrap();
    assert_eq!(
        imported.document().paragraphs(),
        &[
            paragraph(r#"a&b<c>d"e'f"#),
            Paragraph::new(),
            paragraph("ABC"),
        ]
    );
}

/// A reference that is not predefined is still an XML error after the split.
#[test]
fn an_unknown_reference_is_still_rejected_after_the_split() {
    let body = r#"<w:p><w:r><w:t>a&unknown;b</w:t></w:r></w:p>"#;
    let package = test_package(
        "word/document.xml",
        Some("word/document.xml"),
        &document_xml(body),
    );

    let error = import_docx(Cursor::new(package)).unwrap_err();
    assert!(matches!(error, DocxError::InvalidXml { .. }), "{error:?}");
    assert!(error.to_string().contains("unrecognized entity"), "{error}");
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
fn table_cell_paragraphs_enter_the_model_without_touching_the_table_markup() {
    let body =
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>table cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let package = test_package(
        "word/document.xml",
        Some("word/document.xml"),
        &document_xml(body),
    );
    let imported = import_docx(Cursor::new(package.clone())).unwrap();
    // Since workflow G tranche 3 a cell paragraph is an ordinary model
    // paragraph; the table structure around it is markup, not content, so it
    // never becomes a paragraph of its own and produces no warning.
    let paragraphs = imported.document().paragraphs();
    assert_eq!(paragraphs.len(), 1);
    assert_eq!(paragraphs[0].runs()[0].text(), "table cell");
    assert!(imported.warnings().is_empty());

    // An unchanged save keeps the whole table element byte-identical.
    let mut output = Cursor::new(Vec::new());
    imported.write_fidelity_copy(&mut output).unwrap();
    let saved = read_part(&output.into_inner(), "word/document.xml");
    assert!(saved.contains(body), "{saved}");
}

#[test]
fn new_docx_file_output_is_reimportable_and_contains_the_model_text() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("created.docx");
    let document = Document::from_paragraphs([
        paragraph("天工 Office 新建文档"),
        Paragraph::new(),
        paragraph("XML <&> \"quoted\""),
    ]);

    write_new_docx_file(&document, &destination).unwrap();

    let package = fs::read(&destination).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(package.clone())).unwrap();
    let names = (0..archive.len())
        .map(|index| {
            archive
                .by_index_raw(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        ["[Content_Types].xml", "_rels/.rels", "word/document.xml"]
    );
    let main = read_part(&package, "word/document.xml");
    assert!(main.contains("天工 Office 新建文档"), "{main}");
    assert!(main.contains("XML &lt;&amp;&gt;"), "{main}");

    let reopened = import_docx_file(&destination).unwrap();
    assert_eq!(reopened.document(), &document);

    // The shared file strategy leaves exactly the destination behind.
    assert_eq!(directory_entries(directory.path()), ["created.docx"]);
}

#[test]
fn file_writers_replace_an_existing_destination_without_leaving_temporaries() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source.docx");
    let document = Document::from_paragraphs([paragraph("original")]);
    write_new_docx_file(&document, &source).unwrap();

    // Saving a new plain-text package onto the import path replaces the file.
    let mut imported = import_docx_file(&source).unwrap();
    imported.document_mut().push_empty_paragraph();
    imported.write_as_new_docx(&source).unwrap();
    assert_eq!(
        import_docx_file(&source).unwrap().document(),
        imported.document()
    );
    assert_eq!(directory_entries(directory.path()), ["source.docx"]);

    // A destination that is not a DOCX at all is replaced by a valid package.
    let existing = directory.path().join("existing.docx");
    fs::write(&existing, b"sentinel").unwrap();
    write_new_docx_file(&document, &existing).unwrap();
    assert_eq!(
        import_docx_file(&existing).unwrap().document().paragraphs(),
        &[paragraph("original")]
    );
    assert_eq!(
        directory_entries(directory.path()),
        ["existing.docx", "source.docx"]
    );
}

#[test]
fn a_destination_in_a_missing_directory_is_rejected_and_creates_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let missing = directory.path().join("missing");
    let destination = missing.join("output.docx");
    let document = Document::from_paragraphs([paragraph("text")]);

    let error = write_new_docx_file(&document, &destination).unwrap_err();
    assert!(
        matches!(error, DocxError::MissingParentDirectory(ref path) if path == &missing),
        "{error:?}"
    );
    assert!(!missing.exists());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);

    // A directory is not a writable document path either.
    let error = write_new_docx_file(&document, directory.path()).unwrap_err();
    assert!(
        matches!(error, DocxError::InvalidDestination(ref path) if path == directory.path()),
        "{error:?}"
    );
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn failed_new_docx_write_keeps_the_existing_destination() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("target.docx");
    fs::write(&destination, b"previous bytes").unwrap();

    // Line breaks cannot be represented in the current model, so the payload
    // build fails after the temporary file was created.
    let document = Document::from_paragraphs([paragraph("line\rbreak")]);
    let error = write_new_docx_file(&document, &destination).unwrap_err();
    assert!(
        matches!(
            error,
            DocxError::InvalidText {
                paragraph: 0,
                run: 0,
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(fs::read(&destination).unwrap(), b"previous bytes");
    assert_eq!(directory_entries(directory.path()), ["target.docx"]);
}

#[test]
fn concurrent_new_file_writers_leave_one_valid_package() {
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
    assert!(
        results.iter().all(Result::is_ok),
        "a writer failed to replace the destination: {results:?}"
    );
    assert_eq!(
        import_docx_file(&target).unwrap().document().paragraphs(),
        &[paragraph("concurrent 天工")]
    );
    // Eight writers, one destination: every temporary file was cleaned up.
    assert_eq!(directory_entries(directory.path()), ["shared.docx"]);
}
