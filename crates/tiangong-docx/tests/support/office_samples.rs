// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Deterministic DOCX samples for internal and external acceptance checks.
//!
//! The rich sample contains every structure the fidelity save-as scope must
//! keep: a heading style, bold text, an inline PNG, a 2x2 table, a PAGE field
//! and a tracked insertion. The malformed sample is a readable OPC package
//! whose main document XML is incomplete.
//!
//! All timestamps, ZIP entry order and image pixels are fixed, so two calls
//! return byte-identical packages. Nothing is written to disk unless the test
//! explicitly asks for files in a temporary directory or in the caller-provided
//! `TIANGONG_OFFICE_SAMPLE_DIR`.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

pub const RICH_SOURCE_FILE: &str = "tiangong-office-rich-source.docx";
pub const RICH_EDITED_FILE: &str = "tiangong-office-rich-edited.docx";
pub const MALFORMED_FILE: &str = "tiangong-office-malformed.docx";
pub const MAIN_PART: &str = "word/document.xml";

pub const HEADING_TEXT: &str = "天工 Office 保真样本";
pub const ORIGINAL_PARAGRAPH: &str = "这里是需要修改的正文。";
pub const EDITED_PARAGRAPH: &str = "这里是已经修改后的正文。";
pub const ORIGINAL_FRAGMENT: &str = "需要修改";
pub const EDITED_FRAGMENT: &str = "已经修改后";
pub const FINAL_TEXT: &str = "最后一段保留。";
pub const REVISION_TEXT: &str = "修订新增：审阅者插入的文字";
pub const FIELD_INSTRUCTION: &str = " PAGE ";
pub const TABLE_TEXTS: [&str; 4] = ["左上单元格", "右上单元格", "左下单元格", "右下单元格"];

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WP_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const MAIN_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const STYLES_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const IMAGE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
const SETTINGS_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings";
const FONT_TABLE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable";
const CORE_PROPERTIES_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
const EXTENDED_PROPERTIES_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties";
const IMAGE_WIDTH: usize = 32;
const IMAGE_HEIGHT: usize = 32;

/// Builds the rich sample package.
#[must_use]
pub fn rich_docx() -> Vec<u8> {
    build_rich_package(&rich_main_document())
}

/// Builds a readable ZIP whose main document XML is incomplete.
#[must_use]
pub fn malformed_docx() -> Vec<u8> {
    build_minimal_package(MALFORMED_MAIN_DOCUMENT)
}

/// Returns the deterministic inline PNG embedded in the rich sample.
///
/// The image is a 32x32 checkerboard with a dark border, encoded with stored
/// (uncompressed) deflate blocks so generation needs no image crate.
#[must_use]
pub fn sample_png() -> Vec<u8> {
    let raw = checkerboard_scanlines();
    let mut zlib = Vec::with_capacity(raw.len() + 11);
    zlib.extend_from_slice(&[0x78, 0x01]);
    zlib.push(0x01);
    let length = u16::try_from(raw.len()).expect("sample PNG raw data fits one stored block");
    zlib.extend_from_slice(&length.to_le_bytes());
    zlib.extend_from_slice(&(!length).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 57);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(IMAGE_WIDTH as u32).to_be_bytes());
    header.extend_from_slice(&(IMAGE_HEIGHT as u32).to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_png_chunk(&mut png, b"IHDR", &header);
    push_png_chunk(&mut png, b"IDAT", &zlib);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn build_rich_package(main_document: &str) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/{MAIN_PART}" ContentType="{MAIN_CONTENT_TYPE}"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/><Override PartName="/word/fontTable.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#
    );
    let root_relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{MAIN_PART}"/><Relationship Id="rId2" Type="{CORE_PROPERTIES_RELATIONSHIP}" Target="docProps/core.xml"/><Relationship Id="rId3" Type="{EXTENDED_PROPERTIES_RELATIONSHIP}" Target="docProps/app.xml"/></Relationships>"#
    );
    let document_relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{STYLES_RELATIONSHIP}" Target="styles.xml"/><Relationship Id="rId2" Type="{IMAGE_RELATIONSHIP}" Target="media/image1.png"/><Relationship Id="rId3" Type="{SETTINGS_RELATIONSHIP}" Target="settings.xml"/><Relationship Id="rId4" Type="{FONT_TABLE_RELATIONSHIP}" Target="fontTable.xml"/></Relationships>"#
    );

    zip_part(
        &mut archive,
        "[Content_Types].xml",
        content_types.as_bytes(),
    );
    zip_part(&mut archive, "_rels/.rels", root_relationships.as_bytes());
    zip_part(&mut archive, MAIN_PART, main_document.as_bytes());
    zip_part(
        &mut archive,
        "word/_rels/document.xml.rels",
        document_relationships.as_bytes(),
    );
    zip_part(&mut archive, "word/styles.xml", styles_xml().as_bytes());
    zip_part(&mut archive, "word/settings.xml", settings_xml().as_bytes());
    zip_part(
        &mut archive,
        "word/fontTable.xml",
        font_table_xml().as_bytes(),
    );
    zip_part(&mut archive, "word/media/image1.png", &sample_png());
    zip_part(
        &mut archive,
        "docProps/core.xml",
        core_properties_xml().as_bytes(),
    );
    zip_part(
        &mut archive,
        "docProps/app.xml",
        app_properties_xml().as_bytes(),
    );
    archive
        .finish()
        .expect("in-memory ZIP must finish")
        .into_inner()
}

fn build_minimal_package(main_document: &str) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{MAIN_PART}" ContentType="{MAIN_CONTENT_TYPE}"/></Types>"#
    );
    let root_relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{MAIN_PART}"/></Relationships>"#
    );

    zip_part(
        &mut archive,
        "[Content_Types].xml",
        content_types.as_bytes(),
    );
    zip_part(&mut archive, "_rels/.rels", root_relationships.as_bytes());
    zip_part(&mut archive, MAIN_PART, main_document.as_bytes());
    archive
        .finish()
        .expect("in-memory ZIP must finish")
        .into_inner()
}

fn zip_part(archive: &mut ZipWriter<Cursor<Vec<u8>>>, name: &str, contents: &[u8]) {
    archive
        .start_file(name, fixed_options())
        .expect("in-memory ZIP entry must start");
    archive
        .write_all(contents)
        .expect("in-memory ZIP entry must accept bytes");
}

fn fixed_options() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(
            DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0)
                .expect("fixed sample timestamp is valid"),
        )
        .unix_permissions(0o644)
}

fn rich_main_document() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{R_NS}" xmlns:wp="{WP_NS}" xmlns:a="{A_NS}" xmlns:pic="{PIC_NS}"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Arial" w:eastAsia="宋体"/><w:b/><w:color w:val="1F4E79"/></w:rPr><w:t>{HEADING_TEXT}</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="left"/></w:pPr><w:r><w:t>这里是</w:t></w:r><w:r><w:rPr><w:b/><w:color w:val="C00000"/></w:rPr><w:t>{ORIGINAL_FRAGMENT}</w:t></w:r><w:r><w:t>的正文。</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="304800" cy="304800"/><wp:docPr id="1" name="Tiangong sample image" descr="Deterministic checkerboard"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="image1.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="304800" cy="304800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>{TABLE_XML}<w:p><w:r><w:t>当前页码：</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{FIELD_INSTRUCTION}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p><w:r><w:t>修订段落：</w:t></w:r><w:ins w:id="101" w:author="Tiangong Office" w:date="2026-01-01T00:00:00Z"><w:r><w:t>{REVISION_TEXT}</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>{FINAL_TEXT}</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:space="720"/><w:docGrid w:linePitch="312"/></w:sectPr></w:body></w:document>"#
    )
}

const TABLE_XML: &str = r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="8" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="8" w:space="0" w:color="auto"/></w:tblBorders><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="0"/></w:tblPr><w:tblGrid><w:gridCol w:w="4680"/><w:gridCol w:w="4680"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>左上单元格</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>右上单元格</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>左下单元格</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="4680" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>右下单元格</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;

fn styles_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W_NS}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:eastAsia="宋体" w:hAnsi="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:color w:val="1F4E79"/><w:sz w:val="32"/><w:szCs w:val="32"/></w:rPr></w:style><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style><w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:uiPriority w:val="59"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr></w:style></w:styles>"#
    )
}

fn settings_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="{W_NS}"><w:zoom w:percent="100"/><w:defaultTabStop w:val="420"/><w:characterSpacingControl w:val="doNotCompress"/><w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
    )
}

fn font_table_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:fonts xmlns:w="{W_NS}"><w:font w:name="Calibri"><w:panose1 w:val="020F0502020204030204"/><w:charset w:val="00"/><w:family w:val="swiss"/><w:pitch w:val="variable"/></w:font><w:font w:name="宋体"><w:altName w:val="SimSun"/><w:panose1 w:val="02010600030101010101"/><w:charset w:val="86"/><w:family w:val="auto"/><w:pitch w:val="variable"/></w:font></w:fonts>"#
    )
}

fn core_properties_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>Tiangong Office deterministic DOCX sample</dc:title><dc:creator>Tiangong Office</dc:creator><cp:lastModifiedBy>Tiangong Office</cp:lastModifiedBy><dcterms:created xsi:type="dcterms:W3CDTF">2026-01-01T00:00:00Z</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">2026-01-01T00:00:00Z</dcterms:modified></cp:coreProperties>"#
}

fn app_properties_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><Application>Tiangong Office</Application><DocSecurity>0</DocSecurity><ScaleCrop>false</ScaleCrop><Company>Tiangong Office</Company><AppVersion>1.0</AppVersion></Properties>"#
}

const MALFORMED_MAIN_DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Malformed sample: the document root is not closed.</w:t></w:r></w:p></w:body>"#;

fn checkerboard_scanlines() -> Vec<u8> {
    let mut raw = Vec::with_capacity(IMAGE_HEIGHT * (1 + IMAGE_WIDTH * 4));
    for y in 0..IMAGE_HEIGHT {
        raw.push(0);
        for x in 0..IMAGE_WIDTH {
            let border = x == 0 || y == 0 || x + 1 == IMAGE_WIDTH || y + 1 == IMAGE_HEIGHT;
            let dark = (x / 4 + y / 4) % 2 == 0;
            let (red, green, blue) = if border || dark {
                (31, 78, 121)
            } else {
                (222, 235, 247)
            };
            raw.extend_from_slice(&[red, green, blue, 255]);
        }
    }
    raw
}

fn push_png_chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_be_bytes());
    output.extend_from_slice(kind);
    output.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(kind.len() + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    output.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    const MODULUS: u32 = 65_521;
    let mut first = 1_u32;
    let mut second = 0_u32;
    for &byte in data {
        first = (first + u32::from(byte)) % MODULUS;
        second = (second + first) % MODULUS;
    }
    (second << 16) | first
}
