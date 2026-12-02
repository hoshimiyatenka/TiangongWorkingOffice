// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Minimal `xl/styles.xml` parsing: cell formats and custom number formats.

use std::collections::BTreeMap;
use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::error::{XlsxError, XlsxWarning};
use crate::model::{CellAlignment, CellFormat, Styles};
use crate::xml::{
    check_depth, invalid_package, invalid_xml, local_name, optional_attribute, parse_boolean,
    xml_error,
};

/// Parses the styles part.
///
/// The importer models only what a read-only consumer needs:
///
/// - the `cellXfs` table, in index order, which cell `s` attributes index;
/// - custom number formats (`<numFmts><numFmt numFmtId="164" formatCode="…"/>`),
///   with the raw format code;
/// - the `alignment` basics of each cell format.
///
/// Font, fill and border tables are not parsed; their ids are copied from each
/// `xf`. A malformed numeric attribute falls back to `0` with a warning rather
/// than failing the import.
pub(crate) fn parse_styles(
    xml: &[u8],
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Styles, XlsxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut root_seen = false;
    let mut depth = 0_usize;
    let mut in_cell_xfs = false;
    let mut current: Option<CellFormat> = None;
    let mut custom_number_formats = BTreeMap::new();
    let mut cell_formats = Vec::new();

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
                    if name != "styleSheet" {
                        return Err(invalid_package(part, "the root element must be styleSheet"));
                    }
                    root_seen = true;
                } else {
                    match name {
                        "cellXfs" => in_cell_xfs = true,
                        "xf" if in_cell_xfs => {
                            current = Some(cell_format(&element, part, warnings)?);
                        }
                        "alignment" if in_cell_xfs => {
                            if let Some(format) = current.as_mut() {
                                format_alignment(format, &element, part, warnings)?;
                            }
                        }
                        "numFmt" => {
                            if let Some((id, code)) = number_format(&element, part, warnings)? {
                                custom_number_formats.insert(id, code);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::Empty(element) => {
                let qualified_name = element.name();
                let name = local_name(qualified_name.as_ref(), part)?;
                if !root_seen {
                    if name != "styleSheet" {
                        return Err(invalid_package(part, "the root element must be styleSheet"));
                    }
                    root_seen = true;
                } else {
                    match name {
                        "xf" if in_cell_xfs => {
                            cell_formats.push(cell_format(&element, part, warnings)?);
                        }
                        "numFmt" => {
                            if let Some((id, code)) = number_format(&element, part, warnings)? {
                                custom_number_formats.insert(id, code);
                            }
                        }
                        "alignment" if in_cell_xfs => {
                            if let Some(format) = current.as_mut() {
                                format_alignment(format, &element, part, warnings)?;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::End(element) => {
                depth = depth.saturating_sub(1);
                let qualified_name = element.name();
                let name = local_name(qualified_name.as_ref(), part)?;
                match name {
                    "cellXfs" => in_cell_xfs = false,
                    "xf" if in_cell_xfs => {
                        if let Some(format) = current.take() {
                            cell_formats.push(format);
                        }
                    }
                    _ => {}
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
            Event::Decl(_)
            | Event::Comment(_)
            | Event::Text(_)
            | Event::GeneralRef(_)
            | Event::CData(_) => {}
        }
        buffer.clear();
    }

    if !root_seen {
        return Err(invalid_package(part, "the styles part has no root element"));
    }
    if depth != 0 {
        return Err(invalid_xml(
            part,
            "the styles part ends before its root element closes",
        ));
    }
    Ok(Styles::new(custom_number_formats, cell_formats))
}

/// Parses one `<xf>` into a cell format with defaulted ids.
fn cell_format(
    element: &BytesStart<'_>,
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<CellFormat, XlsxError> {
    let num_fmt_id = u32_attribute(element, b"numFmtId", part, "xf", warnings)?;
    let font_id = u32_attribute(element, b"fontId", part, "xf", warnings)?;
    let fill_id = u32_attribute(element, b"fillId", part, "xf", warnings)?;
    let border_id = u32_attribute(element, b"borderId", part, "xf", warnings)?;
    Ok(CellFormat::new(
        num_fmt_id, font_id, fill_id, border_id, None,
    ))
}

/// Attaches `<alignment>` basics to the format currently being parsed.
fn format_alignment(
    format: &mut CellFormat,
    element: &BytesStart<'_>,
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<(), XlsxError> {
    let horizontal = optional_attribute(element, b"horizontal", part)?;
    let vertical = optional_attribute(element, b"vertical", part)?;
    let wrap_text = optional_attribute(element, b"wrapText", part)?.and_then(|raw| {
        let parsed = parse_boolean(&raw);
        if parsed.is_none() {
            warnings.push(XlsxWarning::new(format!(
                "{part}: alignment wrapText={raw:?} is not a boolean; it was ignored"
            )));
        }
        parsed
    });
    let text_rotation = optional_attribute(element, b"textRotation", part)?.and_then(|raw| {
        let parsed = raw.trim().parse::<u32>().ok();
        if parsed.is_none() {
            warnings.push(XlsxWarning::new(format!(
                "{part}: alignment textRotation={raw:?} is not a number; it was ignored"
            )));
        }
        parsed
    });
    let alignment = CellAlignment::new(horizontal, vertical, wrap_text, text_rotation);
    format.set_alignment(alignment);
    Ok(())
}

/// Parses one `<numFmt>`; returns `None` when the attributes are unusable.
fn number_format(
    element: &BytesStart<'_>,
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<Option<(u32, String)>, XlsxError> {
    let Some(id) = optional_attribute(element, b"numFmtId", part)? else {
        warnings.push(XlsxWarning::new(format!(
            "{part}: a numFmt without numFmtId was ignored"
        )));
        return Ok(None);
    };
    let Ok(id) = id.trim().parse::<u32>() else {
        warnings.push(XlsxWarning::new(format!(
            "{part}: numFmtId {id:?} is not a number; the format was ignored"
        )));
        return Ok(None);
    };
    let Some(code) = optional_attribute(element, b"formatCode", part)? else {
        warnings.push(XlsxWarning::new(format!(
            "{part}: numFmt {id} has no formatCode; it was ignored"
        )));
        return Ok(None);
    };
    Ok(Some((id, code)))
}

/// Reads an optional `u32` attribute, defaulting to `0` with a warning.
fn u32_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
    label: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<u32, XlsxError> {
    let Some(raw) = optional_attribute(element, name, part)? else {
        return Ok(0);
    };
    match raw.trim().parse::<u32>() {
        Ok(value) => Ok(value),
        Err(_) => {
            warnings.push(XlsxWarning::new(format!(
                "{part}: {label} attribute {}={raw:?} is not a number; 0 was used",
                String::from_utf8_lossy(name)
            )));
            Ok(0)
        }
    }
}
