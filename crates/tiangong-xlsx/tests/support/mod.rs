// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Small in-memory XLSX package builder for the import and edit tests.
//!
//! Every test binary that says `mod support;` compiles this module on its own,
//! so a case that exercises only part of the builder would otherwise report the
//! rest as dead code. This module is deliberately separate from the DOCX test
//! helpers: an XLSX package has different parts (workbook, worksheets, shared
//! strings, styles) and the tests need to vary content types and omit
//! relationships, so a generic ordered part list is more useful than a fixed
//! skeleton.

#![allow(dead_code)]

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// SpreadsheetML main namespace.
pub const SPREADSHEET_NAMESPACE: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
/// Office document relationship namespace used by `r:id`.
pub const RELATIONSHIP_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// OPC package relationship namespace.
pub const PACKAGE_RELATIONSHIPS_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
/// OPC content-types namespace.
pub const CONTENT_TYPES_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/package/2006/content-types";

pub const WORKBOOK_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
pub const MACRO_WORKBOOK_CONTENT_TYPE: &str =
    "application/vnd.ms-excel.sheet.macroEnabled.main+xml";
pub const WORKSHEET_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
pub const CHARTSHEET_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.chartsheet+xml";
pub const SHARED_STRINGS_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml";
pub const STYLES_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";

pub const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
pub const WORKSHEET_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
pub const CHARTSHEET_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chartsheet";
pub const SHARED_STRINGS_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings";
pub const STYLES_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
pub const DRAWING_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing";
pub const CHART_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart";
pub const IMAGE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

/// Zips the given parts in order.
pub fn zip_parts(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, contents) in parts {
        archive.start_file(*name, options).unwrap();
        archive.write_all(contents).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

/// Builds `[Content_Types].xml` with the `rels`/`xml` defaults and the given
/// part overrides.
pub fn content_types(overrides: &[(&str, &str)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES_NAMESPACE}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#
    );
    for (part, content_type) in overrides {
        xml.push_str(&format!(
            r#"<Override PartName="/{part}" ContentType="{content_type}"/>"#
        ));
    }
    xml.push_str("</Types>");
    xml
}

/// Builds the root `_rels/.rels` pointing at the workbook part.
pub fn root_relationships(workbook_part: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NAMESPACE}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{workbook_part}"/></Relationships>"#
    )
}

/// Builds a relationships part from `(id, type, target)` triples.
pub fn relationships(items: &[(&str, &str, &str)]) -> String {
    let items: Vec<(&str, &str, &str, Option<&str>)> = items
        .iter()
        .map(|(id, relationship_type, target)| (*id, *relationship_type, *target, None))
        .collect();
    relationships_with_modes(&items)
}

/// Builds a relationships part with optional `TargetMode` attributes.
pub fn relationships_with_modes(items: &[(&str, &str, &str, Option<&str>)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NAMESPACE}">"#
    );
    for (id, relationship_type, target, target_mode) in items {
        let mode = target_mode
            .map(|mode| format!(r#" TargetMode="{mode}""#))
            .unwrap_or_default();
        xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{relationship_type}" Target="{target}"{mode}/>"#
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

/// One `<sheet>` entry for [`workbook`].
pub struct SheetSpec<'a> {
    pub name: &'a str,
    pub id: u32,
    pub state: Option<&'a str>,
    pub relationship_id: &'a str,
}

impl<'a> SheetSpec<'a> {
    pub fn new(name: &'a str, id: u32, relationship_id: &'a str) -> Self {
        Self {
            name,
            id,
            state: None,
            relationship_id,
        }
    }
}

/// Builds a minimal `xl/workbook.xml`.
pub fn workbook(sheets: &[SheetSpec<'_>]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{SPREADSHEET_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}"><sheets>"#
    );
    for sheet in sheets {
        let state = sheet
            .state
            .map(|state| format!(r#" state="{state}""#))
            .unwrap_or_default();
        xml.push_str(&format!(
            r#"<sheet name="{}" sheetId="{}"{state} r:id="{}"/>"#,
            sheet.name, sheet.id, sheet.relationship_id
        ));
    }
    xml.push_str("</sheets></workbook>");
    xml
}

/// Wraps worksheet body XML in the standard root element.
pub fn worksheet(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{SPREADSHEET_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}">{body}</worksheet>"#
    )
}

/// Returns the relationships part name belonging to a part.
pub fn relationships_part_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((directory, file)) => format!("{directory}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// An ordered package description.
pub struct Book {
    main_part: String,
    main_content_type: String,
    workbook_xml: String,
    workbook_rels: Option<String>,
    typed_parts: Vec<(String, String, Vec<u8>)>,
    raw_parts: Vec<(String, Vec<u8>)>,
}

impl Book {
    /// Starts a package with a workbook part and its relationships part.
    pub fn new(workbook_xml: &str, workbook_rels: &str) -> Self {
        Self {
            main_part: "xl/workbook.xml".to_owned(),
            main_content_type: WORKBOOK_CONTENT_TYPE.to_owned(),
            workbook_xml: workbook_xml.to_owned(),
            workbook_rels: Some(workbook_rels.to_owned()),
            typed_parts: Vec::new(),
            raw_parts: Vec::new(),
        }
    }

    /// Overrides the workbook part name.
    pub fn main_part(mut self, part: &str) -> Self {
        self.main_part = part.to_owned();
        self
    }

    /// Overrides the workbook main content type.
    pub fn main_content_type(mut self, content_type: &str) -> Self {
        self.main_content_type = content_type.to_owned();
        self
    }

    /// Omits the workbook relationships part entirely.
    pub fn without_workbook_relationships(mut self) -> Self {
        self.workbook_rels = None;
        self
    }

    /// Adds a part that also gets a content-type override.
    pub fn part(mut self, name: &str, content_type: &str, contents: &str) -> Self {
        self.typed_parts.push((
            name.to_owned(),
            content_type.to_owned(),
            contents.as_bytes().to_vec(),
        ));
        self
    }

    /// Adds a part without a content-type override.
    pub fn raw_part(mut self, name: &str, contents: &[u8]) -> Self {
        self.raw_parts.push((name.to_owned(), contents.to_vec()));
        self
    }

    /// Zips the package.
    pub fn build(&self) -> Vec<u8> {
        let mut overrides = vec![(self.main_part.as_str(), self.main_content_type.as_str())];
        for (name, content_type, _) in &self.typed_parts {
            overrides.push((name.as_str(), content_type.as_str()));
        }
        let content_types = content_types(&overrides);
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".to_owned(), content_types.into_bytes()),
            (
                "_rels/.rels".to_owned(),
                root_relationships(&self.main_part).into_bytes(),
            ),
            (
                self.main_part.clone(),
                self.workbook_xml.clone().into_bytes(),
            ),
        ];
        if let Some(rels) = &self.workbook_rels {
            entries.push((
                relationships_part_name(&self.main_part),
                rels.clone().into_bytes(),
            ));
        }
        for (name, _, contents) in &self.typed_parts {
            entries.push((name.clone(), contents.clone()));
        }
        for (name, contents) in &self.raw_parts {
            entries.push((name.clone(), contents.clone()));
        }
        let borrowed: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(name, contents)| (name.as_str(), contents.as_slice()))
            .collect();
        zip_parts(&borrowed)
    }
}
