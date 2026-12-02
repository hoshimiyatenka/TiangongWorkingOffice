// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Generates a small DOCX with a heading style, bold text, an inline image, a
//! table, a field and a tracked revision, then edits one ordinary paragraph and
//! writes it with fidelity save-as. The output files under `target/acceptance/`
//! are intended for reopening in WPS Office and Microsoft Word.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;

use sha2::{Digest, Sha256};
use tiangong_docx::import_docx_file;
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

const ORIGINAL_SENTENCE: &str = "这里是需要修改的正文。";
const EDITED_SENTENCE: &str = "这里是已经修改后的正文。";

fn document_xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}" xmlns:wp="{WP_NS}" xmlns:a="{A_NS}" xmlns:pic="{PIC_NS}"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    )
}

fn body() -> &'static str {
    r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>保真另存标题</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Arial" w:eastAsia="宋体"/></w:rPr><w:t>这里是需要修改的正文。</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>表格单元格</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>第二列</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>页脚字段：</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:ins w:id="1" w:author="Alice" w:date="2026-01-01T00:00:00Z"><w:r><w:t>修订新增文字</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>最后一段保留。</w:t></w:r></w:p>"#
}

fn zip_part(archive: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, contents: &[u8]) {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    archive.start_file(name, options).unwrap();
    archive.write_all(contents).unwrap();
}

fn build_package() -> Vec<u8> {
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
    zip_part(
        &mut archive,
        "word/document.xml",
        document_xml(body()).as_bytes(),
    );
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
        let name = file.name().unwrap().into_owned();
        let mut contents = Vec::new();
        file.read_to_end(&mut contents).unwrap();
        entries.push((name, contents));
    }
    entries
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = PathBuf::from("target/acceptance");
    fs::create_dir_all(&directory)?;
    let source_path = directory.join("fidelity-source.docx");
    let edited_path = directory.join("fidelity-edited.docx");
    for path in [&source_path, &edited_path] {
        if path.exists() {
            fs::remove_file(path)?;
        }
    }

    let source_package = build_package();
    fs::write(&source_path, &source_package)?;

    let mut imported = import_docx_file(&source_path)?;
    println!("editable paragraphs:");
    for (index, paragraph) in imported.document().paragraphs().iter().enumerate() {
        let text = paragraph
            .runs()
            .iter()
            .map(tiangong_docx::TextRun::text)
            .collect::<String>();
        println!("  [{index}] {text}");
    }
    println!("read-only regions:");
    for warning in imported.warnings() {
        println!("  - {}", warning.message());
    }

    let target = &mut imported.document_mut().paragraphs_mut()[1];
    *target.runs_mut()[0].text_mut() = EDITED_SENTENCE.to_owned();
    imported.write_fidelity_copy_file(&edited_path)?;

    let edited_package = fs::read(&edited_path)?;
    let source_entries = read_entries(&source_package);
    let edited_entries = read_entries(&edited_package);
    println!("part SHA-256:");
    for (name, contents) in &source_entries {
        let edited = edited_entries
            .iter()
            .find(|(entry_name, _)| entry_name == name)
            .map(|(_, contents)| contents.as_slice())
            .unwrap_or(&[]);
        let status = if hash(contents) == hash(edited) {
            "unchanged"
        } else if name == "word/document.xml" {
            "rewritten (text nodes only)"
        } else {
            "CHANGED"
        };
        println!("  {} {name} [{status}]", hash(contents));
    }

    let main = edited_entries
        .iter()
        .find(|(name, _)| name == "word/document.xml")
        .map(|(_, contents)| String::from_utf8_lossy(contents).into_owned())
        .unwrap_or_default();
    assert!(main.contains(EDITED_SENTENCE));
    assert!(!main.contains(ORIGINAL_SENTENCE));
    assert!(main.contains("<w:tbl>"));
    assert!(main.contains("<w:drawing>"));
    println!("source: {}", source_path.display());
    println!("edited: {}", edited_path.display());
    Ok(())
}
