// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Workbook part parsing: the ordered `<sheet>` list and its metadata.

use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::error::XlsxError;
use crate::model::SheetVisibility;
use crate::xml::{
    attribute_by_local_name, check_depth, invalid_package, invalid_xml, local_name,
    optional_attribute, required_attribute, xml_error,
};

/// One `<sheet>` declaration of the workbook part.
#[derive(Debug, Clone)]
pub(crate) struct SheetDeclaration {
    pub(crate) name: String,
    pub(crate) sheet_id: u32,
    pub(crate) visibility: SheetVisibility,
    pub(crate) relationship_id: String,
}

/// Parses the workbook part and returns its sheets in document order.
///
/// Only `<sheets><sheet .../></sheets>` matters here. Every other workbook
/// element (defined names, external references, calculation settings) is
/// ignored; external references are reported by the package scan instead.
pub(crate) fn parse_workbook(xml: &[u8], part: &str) -> Result<Vec<SheetDeclaration>, XlsxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut root_seen = false;
    let mut depth = 0_usize;
    let mut sheets = Vec::new();

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(part, error))?
        {
            Event::Start(element) => {
                depth += 1;
                check_depth(part, depth)?;
                let qualified_name = element.name();
                let name = local_name(qualified_name.as_ref(), part)?;
                if !root_seen {
                    if name != "workbook" {
                        return Err(invalid_package(part, "the root element must be workbook"));
                    }
                    root_seen = true;
                } else if name == "sheet" {
                    sheets.push(sheet_declaration(&element, part)?);
                }
            }
            Event::Empty(element) => {
                let qualified_name = element.name();
                let name = local_name(qualified_name.as_ref(), part)?;
                if !root_seen {
                    if name != "workbook" {
                        return Err(invalid_package(part, "the root element must be workbook"));
                    }
                    root_seen = true;
                } else if name == "sheet" {
                    sheets.push(sheet_declaration(&element, part)?);
                }
            }
            Event::DocType(_) => {
                return Err(invalid_package(
                    part,
                    "DOCTYPE declarations are not allowed",
                ));
            }
            Event::PI(_) => {
                return Err(invalid_package(
                    part,
                    "processing instructions are not allowed",
                ));
            }
            Event::Eof => break,
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Decl(_)
            | Event::Comment(_)
            | Event::Text(_)
            | Event::GeneralRef(_)
            | Event::CData(_) => {}
        }
        buffer.clear();
    }

    if !root_seen {
        return Err(invalid_package(
            part,
            "the workbook part has no root element",
        ));
    }
    if depth != 0 {
        return Err(invalid_xml(
            part,
            "the workbook part ends before its root element closes",
        ));
    }
    Ok(sheets)
}

/// Parses one `<sheet>` element.
fn sheet_declaration(
    element: &quick_xml::events::BytesStart<'_>,
    part: &str,
) -> Result<SheetDeclaration, XlsxError> {
    let name = required_attribute(element, b"name", part)?;
    if name.is_empty() {
        return Err(invalid_package(part, "a sheet name is empty"));
    }
    let sheet_id = required_attribute(element, b"sheetId", part)?;
    let sheet_id = sheet_id
        .trim()
        .parse::<u32>()
        .map_err(|_| invalid_package(part, format!("sheet {name:?} has a non-numeric sheetId")))?;
    let visibility = match optional_attribute(element, b"state", part)?.as_deref() {
        None | Some("visible") => SheetVisibility::Visible,
        Some("hidden") => SheetVisibility::Hidden,
        Some("veryHidden") => SheetVisibility::VeryHidden,
        Some(other) => {
            return Err(invalid_package(
                part,
                format!("sheet {name:?} has an unknown state {other:?}"),
            ));
        }
    };
    let relationship_id = attribute_by_local_name(element, "id", true, part)?.ok_or_else(|| {
        invalid_package(
            part,
            format!("sheet {name:?} has no officeDocument relationship id"),
        )
    })?;
    Ok(SheetDeclaration {
        name,
        sheet_id,
        visibility,
        relationship_id,
    })
}
