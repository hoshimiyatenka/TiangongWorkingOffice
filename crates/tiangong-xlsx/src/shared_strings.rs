// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The workbook shared-string table.

use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::error::{XlsxError, XlsxWarning};
use crate::xml::{
    check_depth, decode_cdata, decode_ref, decode_text, invalid_package, invalid_xml, local_name,
    xml_error,
};

/// The resolved plain text of every `<si>` element, in index order.
#[derive(Debug, Default)]
pub(crate) struct SharedStringTable {
    strings: Vec<String>,
}

impl SharedStringTable {
    /// Returns the text at a shared-string index.
    pub(crate) fn get(&self, index: u32) -> Option<&str> {
        self.strings
            .get(usize::try_from(index).ok()?)
            .map(String::as_str)
    }
}

/// Parses `xl/sharedStrings.xml`.
///
/// Each `<si>` may hold a plain `<t>` or any number of rich-text runs
/// (`<r><t>...</t></r>`). Runs are concatenated in document order into plain
/// text; run formatting is not modelled. Phonetic runs (`<rPh>`) are skipped
/// because they duplicate pronunciation hints rather than cell text. A single
/// warning reports how many strings had rich-text runs.
pub(crate) fn parse_shared_strings(
    xml: &[u8],
    part: &str,
    warnings: &mut Vec<XlsxWarning>,
) -> Result<SharedStringTable, XlsxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut table = SharedStringTable::default();
    let mut root_seen = false;
    let mut depth = 0_usize;
    let mut in_item = false;
    let mut in_phonetic = false;
    let mut capture_text = false;
    let mut current = String::new();
    let mut current_has_run = false;
    let mut rich_strings = 0_usize;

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
                    if name != "sst" {
                        return Err(invalid_package(part, "the root element must be sst"));
                    }
                    root_seen = true;
                } else {
                    match name {
                        "si" => {
                            in_item = true;
                            current.clear();
                            current_has_run = false;
                        }
                        "r" if in_item => current_has_run = true,
                        "rPh" if in_item => in_phonetic = true,
                        "t" if in_item && !in_phonetic => capture_text = true,
                        _ => {}
                    }
                }
            }
            Event::Empty(element) => {
                let qualified_name = element.name();
                let name = local_name(qualified_name.as_ref(), part)?;
                if !root_seen {
                    if name != "sst" {
                        return Err(invalid_package(part, "the root element must be sst"));
                    }
                    root_seen = true;
                } else if name == "si" {
                    // `<si/>` is a valid empty string.
                    table.strings.push(String::new());
                }
            }
            Event::Text(text) => {
                if capture_text {
                    current.push_str(&decode_text(&text, part)?);
                }
            }
            Event::GeneralRef(reference) => {
                if capture_text {
                    current.push_str(&decode_ref(&reference, part)?);
                }
            }
            Event::CData(cdata) => {
                if capture_text {
                    current.push_str(&decode_cdata(&cdata, part)?);
                }
            }
            Event::End(element) => {
                depth = depth.saturating_sub(1);
                let qualified_name = element.name();
                let name = local_name(qualified_name.as_ref(), part)?;
                match name {
                    "t" => capture_text = false,
                    "rPh" => in_phonetic = false,
                    "si" if in_item => {
                        in_item = false;
                        if current_has_run {
                            rich_strings += 1;
                        }
                        let text = std::mem::take(&mut current);
                        table.strings.push(text);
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
            Event::Decl(_) | Event::Comment(_) => {}
        }
        buffer.clear();
    }

    if !root_seen {
        return Err(invalid_xml(
            part,
            "the shared-string part has no root element",
        ));
    }
    if depth != 0 {
        return Err(invalid_xml(
            part,
            "the shared-string part ends before its root element closes",
        ));
    }
    if rich_strings > 0 {
        warnings.push(XlsxWarning::new(format!(
            "{rich_strings} shared string(s) in {part} use rich-text runs; their run text was concatenated and the formatting was dropped"
        )));
    }
    Ok(table)
}
