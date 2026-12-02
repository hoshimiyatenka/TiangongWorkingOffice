// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Byte-level scanning and patching of an OOXML part.
//!
//! The writer must not re-serialise a part it only had to touch in one place:
//! a re-serialisation would rewrite every element, drop unknown attributes and
//! change producer-specific formatting. This module therefore offers the
//! smallest primitive the writers need:
//!
//! - [`walk`] streams the elements of a part and reports exact byte spans, so a
//!   caller can copy the untouched bytes verbatim around a replacement;
//! - [`attributes`] and [`attribute`] read the attributes of one raw start tag;
//! - [`replace_attribute`] rewrites the value of one attribute inside a raw
//!   start tag and leaves every other byte alone;
//! - [`escape_text`] and [`escape_attribute`] make a value safe to emit.
//!
//! The scanner only accepts what the importer already accepted: the part was
//! parsed by `quick-xml` before it is ever patched, no DOCTYPE or processing
//! instruction is present, tags are balanced and nesting is bounded by
//! [`crate::limits::MAX_XML_DEPTH`]. Anything unexpected is reported as an
//! [`XlsxError`]; nothing here indexes out of bounds.

use crate::error::XlsxError;
use crate::xml::{check_depth, invalid_package, invalid_xml};

/// A byte range inside one part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// Offset of the first byte.
    pub(crate) start: usize,
    /// Offset one past the last byte.
    pub(crate) end: usize,
}

impl Span {
    /// Returns the bytes of the range, or an empty slice for an invalid range.
    pub(crate) fn bytes(self, xml: &[u8]) -> &[u8] {
        xml.get(self.start..self.end).unwrap_or_default()
    }
}

/// One element reported by [`walk`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Element<'a> {
    /// Qualified name as written (`c`, `x:c`).
    pub(crate) name: &'a str,
    /// Offset of the `<` that opens the element.
    pub(crate) start: usize,
    /// Offset one past the `>` of the start tag.
    pub(crate) start_tag_end: usize,
    /// Offset one past the whole element.
    ///
    /// During the start callback this equals `start_tag_end`, because the end
    /// is only known once the element closes.
    pub(crate) end: usize,
    /// Whether the element is written as `<name/>`.
    pub(crate) self_closing: bool,
    /// Nesting depth, with the root element at 1.
    pub(crate) depth: usize,
}

impl Element<'_> {
    /// Returns the local name without a namespace prefix.
    pub(crate) fn local_name(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(self.name)
    }

    /// Returns the namespace prefix including the colon, or an empty string.
    pub(crate) fn prefix(&self) -> &str {
        match self.name.find(':') {
            Some(index) => &self.name[..=index],
            None => "",
        }
    }
}

/// Receives the elements of a part in document order.
pub(crate) trait Visitor {
    /// Called when an element opens.
    ///
    /// `tag` is the raw start tag, including `<` and `>`.
    fn start(&mut self, element: &Element<'_>, tag: &[u8]) -> Result<(), XlsxError>;

    /// Called when an element closes; `element.end` is then complete.
    fn end(&mut self, element: &Element<'_>) -> Result<(), XlsxError>;
}

/// Streams every element of `xml` to `visitor`.
///
/// Text, comments, CDATA sections and processing instructions are skipped
/// without being decoded: the writers only patch element bytes. A DOCTYPE
/// declaration is rejected, as it is during import.
pub(crate) fn walk<V: Visitor>(xml: &[u8], part: &str, visitor: &mut V) -> Result<(), XlsxError> {
    let mut stack: Vec<(String, usize, usize, bool)> = Vec::new();
    let mut position = 0_usize;
    while position < xml.len() {
        if xml.get(position) != Some(&b'<') {
            // Text content: skip to the next markup byte.
            position = find(xml, position, b'<').unwrap_or(xml.len());
            continue;
        }
        let rest = &xml[position..];
        if rest.starts_with(b"<!--") {
            position += skip_past(rest, b"-->", part)?;
            continue;
        }
        if rest.starts_with(b"<![CDATA[") {
            position += skip_past(rest, b"]]>", part)?;
            continue;
        }
        if rest.starts_with(b"<?") {
            position += skip_past(rest, b"?>", part)?;
            continue;
        }
        if rest.starts_with(b"<!") {
            return Err(invalid_package(
                part,
                "DOCTYPE declarations are not allowed",
            ));
        }
        if rest.starts_with(b"</") {
            let (name, after) = read_end_tag(xml, position, part)?;
            let Some((open_name, start, start_tag_end, self_closing)) = stack.pop() else {
                return Err(invalid_xml(
                    part,
                    format!("the closing tag </{name}> has no matching open element"),
                ));
            };
            if open_name != name {
                return Err(invalid_xml(
                    part,
                    format!(
                        "the element <{open_name}> is closed by </{name}>; the part is not well formed"
                    ),
                ));
            }
            let element = Element {
                name: &open_name,
                start,
                start_tag_end,
                end: after,
                self_closing,
                depth: stack.len() + 1,
            };
            visitor.end(&element)?;
            position = after;
            continue;
        }
        let (name, tag_end, self_closing) = read_start_tag(xml, position, part)?;
        let depth = stack.len() + 1;
        check_depth(part, depth)?;
        let element = Element {
            name,
            start: position,
            start_tag_end: tag_end,
            end: tag_end,
            self_closing,
            depth,
        };
        visitor.start(&element, &xml[position..tag_end])?;
        if self_closing {
            visitor.end(&element)?;
        } else {
            stack.push((name.to_owned(), position, tag_end, self_closing));
        }
        position = tag_end;
    }
    if let Some((name, _, _, _)) = stack.last() {
        return Err(invalid_xml(
            part,
            format!("the part ends before the element <{name}> closes"),
        ));
    }
    Ok(())
}

/// Returns the first offset at or after `from` holding `needle`.
fn find(haystack: &[u8], from: usize, needle: u8) -> Option<usize> {
    if from >= haystack.len() {
        return None;
    }
    haystack[from..]
        .iter()
        .position(|byte| *byte == needle)
        .map(|offset| from + offset)
}

/// Returns the offset just past `needle`, relative to `haystack`.
fn skip_past(haystack: &[u8], needle: &[u8], part: &str) -> Result<usize, XlsxError> {
    if haystack.len() >= needle.len() {
        for start in 0..=(haystack.len() - needle.len()) {
            if &haystack[start..start + needle.len()] == needle {
                return Ok(start + needle.len());
            }
        }
    }
    Err(invalid_xml(
        part,
        format!(
            "a {} block is not terminated",
            String::from_utf8_lossy(needle)
        ),
    ))
}

/// Returns whether a byte can appear inside an XML name.
fn is_name_byte(byte: u8) -> bool {
    !matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>' | b'=')
}

/// Reads a start tag and returns its name, its end offset and self-closing flag.
fn read_start_tag<'a>(
    xml: &'a [u8],
    position: usize,
    part: &str,
) -> Result<(&'a str, usize, bool), XlsxError> {
    let name_start = position + 1;
    let mut cursor = name_start;
    while cursor < xml.len() && is_name_byte(xml[cursor]) {
        cursor += 1;
    }
    if cursor == name_start {
        return Err(invalid_xml(part, "a start tag has no element name"));
    }
    let name = std::str::from_utf8(xml.get(name_start..cursor).unwrap_or_default())
        .map_err(|error| invalid_xml(part, format!("an element name is not UTF-8: {error}")))?;
    let mut self_closing = false;
    while cursor < xml.len() {
        match xml[cursor] {
            b'>' => {
                return Ok((name, cursor + 1, self_closing));
            }
            b'/' => {
                self_closing = true;
                cursor += 1;
            }
            quote @ (b'"' | b'\'') => {
                cursor += 1;
                while cursor < xml.len() && xml[cursor] != quote {
                    cursor += 1;
                }
                if cursor >= xml.len() {
                    return Err(invalid_xml(
                        part,
                        format!("the start tag of <{name}> has an unterminated attribute value"),
                    ));
                }
                cursor += 1;
            }
            b'<' => {
                return Err(invalid_xml(
                    part,
                    format!("the start tag of <{name}> contains an unescaped '<'"),
                ));
            }
            _ => cursor += 1,
        }
    }
    Err(invalid_xml(
        part,
        format!("the start tag of <{name}> is not terminated"),
    ))
}

/// Reads an end tag and returns its name and end offset.
fn read_end_tag<'a>(
    xml: &'a [u8],
    position: usize,
    part: &str,
) -> Result<(&'a str, usize), XlsxError> {
    let name_start = position + 2;
    let mut cursor = name_start;
    while cursor < xml.len() && is_name_byte(xml[cursor]) {
        cursor += 1;
    }
    if cursor == name_start {
        return Err(invalid_xml(part, "a closing tag has no element name"));
    }
    let name = std::str::from_utf8(xml.get(name_start..cursor).unwrap_or_default())
        .map_err(|error| invalid_xml(part, format!("an element name is not UTF-8: {error}")))?;
    match find(xml, cursor, b'>') {
        Some(end) => Ok((name, end + 1)),
        None => Err(invalid_xml(
            part,
            format!("the closing tag of <{name}> is not terminated"),
        )),
    }
}

/// One attribute of a raw start tag.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RawAttribute<'a> {
    /// Qualified attribute name as written.
    pub(crate) name: &'a str,
    /// Byte range of the value between the quotes.
    pub(crate) value: Span,
}

impl RawAttribute<'_> {
    /// Returns the local name without a namespace prefix.
    pub(crate) fn local_name(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or(self.name)
    }
}

/// Returns the attributes of a raw start tag, in document order.
///
/// Values are returned raw, with XML escapes still in place; use [`attribute`]
/// for a decoded value.
pub(crate) fn attributes<'a>(
    tag: &'a [u8],
    part: &str,
) -> Result<Vec<RawAttribute<'a>>, XlsxError> {
    let mut attributes = Vec::new();
    let mut cursor = 1_usize;
    while cursor < tag.len() && is_name_byte(tag[cursor]) {
        cursor += 1;
    }
    while cursor < tag.len() {
        match tag[cursor] {
            b'>' | b'/' => break,
            b' ' | b'\t' | b'\r' | b'\n' => cursor += 1,
            _ => {
                let name_start = cursor;
                while cursor < tag.len()
                    && tag[cursor] != b'='
                    && !tag[cursor].is_ascii_whitespace()
                {
                    cursor += 1;
                }
                let name = std::str::from_utf8(tag.get(name_start..cursor).unwrap_or_default())
                    .map_err(|error| {
                        invalid_xml(part, format!("an attribute name is not UTF-8: {error}"))
                    })?;
                while cursor < tag.len() && tag[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if tag.get(cursor) != Some(&b'=') {
                    return Err(invalid_xml(
                        part,
                        format!("the attribute {name} has no value"),
                    ));
                }
                cursor += 1;
                while cursor < tag.len() && tag[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                let quote = match tag.get(cursor) {
                    Some(quote @ (b'"' | b'\'')) => *quote,
                    _ => {
                        return Err(invalid_xml(
                            part,
                            format!("the attribute {name} has no quoted value"),
                        ));
                    }
                };
                cursor += 1;
                let value_start = cursor;
                while cursor < tag.len() && tag[cursor] != quote {
                    cursor += 1;
                }
                if cursor >= tag.len() {
                    return Err(invalid_xml(
                        part,
                        format!("the attribute {name} is not terminated"),
                    ));
                }
                attributes.push(RawAttribute {
                    name,
                    value: Span {
                        start: value_start,
                        end: cursor,
                    },
                });
                cursor += 1;
            }
        }
    }
    Ok(attributes)
}

/// Returns the decoded value of the first attribute with this local name.
pub(crate) fn attribute(tag: &[u8], local_name: &str) -> Result<Option<String>, XlsxError> {
    for raw in attributes(tag, "package part")? {
        if raw.local_name() == local_name {
            return unescape(raw.value.bytes(tag)).map(Some);
        }
    }
    Ok(None)
}

/// Rewrites one attribute value inside a raw start tag.
///
/// Every other byte of the tag is kept, including attribute order, quoting and
/// whitespace. When the attribute is absent it is appended before the closing
/// `>`; the caller decides whether that is desirable.
pub(crate) fn replace_attribute(
    tag: &[u8],
    local_name: &str,
    value: &str,
    part: &str,
) -> Result<Vec<u8>, XlsxError> {
    let attributes = attributes(tag, part)?;
    if let Some(raw) = attributes
        .iter()
        .find(|attribute| attribute.local_name() == local_name)
    {
        let mut output = Vec::with_capacity(tag.len() + value.len());
        output.extend_from_slice(tag.get(..raw.value.start).unwrap_or_default());
        escape_attribute_into(&mut output, value);
        output.extend_from_slice(tag.get(raw.value.end..).unwrap_or_default());
        return Ok(output);
    }
    let closing = tag
        .iter()
        .rposition(|byte| *byte == b'>')
        .ok_or_else(|| invalid_xml(part, "a start tag has no closing '>'"))?;
    let insert_at = if tag.get(closing.wrapping_sub(1)) == Some(&b'/') {
        closing - 1
    } else {
        closing
    };
    let mut output = Vec::with_capacity(tag.len() + value.len() + 12);
    output.extend_from_slice(tag.get(..insert_at).unwrap_or_default());
    output.push(b' ');
    output.extend_from_slice(local_name.as_bytes());
    output.extend_from_slice(b"=\"");
    escape_attribute_into(&mut output, value);
    output.push(b'"');
    output.extend_from_slice(tag.get(insert_at..).unwrap_or_default());
    Ok(output)
}

/// Decodes the XML character and entity references of an attribute value.
pub(crate) fn unescape(raw: &[u8]) -> Result<String, XlsxError> {
    let text = std::str::from_utf8(raw).map_err(|error| {
        invalid_xml(
            "package part",
            format!("an attribute is not UTF-8: {error}"),
        )
    })?;
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        output.push_str(&rest[..index]);
        let tail = &rest[index..];
        let Some(semicolon) = tail.find(';') else {
            return Err(invalid_xml(
                "package part",
                "an entity reference is not terminated",
            ));
        };
        let entity = &tail[1..semicolon];
        match entity {
            "amp" => output.push('&'),
            "lt" => output.push('<'),
            "gt" => output.push('>'),
            "quot" => output.push('"'),
            "apos" => output.push('\''),
            other => {
                let code = other.strip_prefix('#').ok_or_else(|| {
                    invalid_xml("package part", format!("unknown entity &{other};"))
                })?;
                let scalar = match code.strip_prefix('x').or_else(|| code.strip_prefix('X')) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => code.parse::<u32>().ok(),
                };
                let character = scalar.and_then(char::from_u32).ok_or_else(|| {
                    invalid_xml(
                        "package part",
                        format!("invalid character reference &{other};"),
                    )
                })?;
                output.push(character);
            }
        }
        rest = &tail[semicolon + 1..];
    }
    output.push_str(rest);
    Ok(output)
}

/// Appends text escaped for XML character data.
pub(crate) fn escape_text_into(output: &mut Vec<u8>, text: &str) {
    for byte in text.bytes() {
        match byte {
            b'&' => output.extend_from_slice(b"&amp;"),
            b'<' => output.extend_from_slice(b"&lt;"),
            b'>' => output.extend_from_slice(b"&gt;"),
            other => output.push(other),
        }
    }
}

/// Appends text escaped for a quoted attribute value.
pub(crate) fn escape_attribute_into(output: &mut Vec<u8>, text: &str) {
    for byte in text.bytes() {
        match byte {
            b'&' => output.extend_from_slice(b"&amp;"),
            b'<' => output.extend_from_slice(b"&lt;"),
            b'>' => output.extend_from_slice(b"&gt;"),
            b'"' => output.extend_from_slice(b"&quot;"),
            b'\'' => output.extend_from_slice(b"&apos;"),
            // A literal CR would be normalized to LF by an XML parser.
            b'\r' => output.extend_from_slice(b"&#13;"),
            other => output.push(other),
        }
    }
}

/// Rejects a string that cannot be written into XML 1.0 character data.
pub(crate) fn validate_text(text: &str, part: &str, label: &str) -> Result<(), XlsxError> {
    for character in text.chars() {
        let code = character as u32;
        let allowed = matches!(
            code,
            0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
        );
        if !allowed {
            return Err(invalid_package(
                part,
                format!("{label} contains the character U+{code:04X}, which XML cannot represent"),
            ));
        }
    }
    Ok(())
}
