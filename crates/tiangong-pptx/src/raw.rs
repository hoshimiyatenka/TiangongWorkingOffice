// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Byte-range XML access for fidelity editing.
//!
//! The importer builds a decoded [`Node`](crate::xml::Node) tree and throws the
//! byte layout away. A fidelity editor needs the opposite: it must know exactly
//! where each element, attribute value and text node lives in the original part
//! so it can replace that range and copy every other byte unchanged.
//!
//! [`RawDocument`] therefore parses a part into a tree of [`RawElement`]s that
//! carry byte ranges only. Element names, attribute values and text are decoded
//! for matching, but nothing is ever re-serialized from the tree: a write is a
//! list of [`Patch`]es (byte range plus replacement bytes) applied to the
//! original part. Elements the editor does not touch keep their exact bytes,
//! including namespace prefixes, attribute order, whitespace and entity
//! spelling.
//!
//! The parser enforces the same budgets as the importer: at most
//! [`limits::MAX_XML_DEPTH`] nested elements, at most
//! [`limits::MAX_XML_ELEMENTS`] elements and at most
//! [`limits::MAX_XML_ATTRIBUTES`] attributes per element. DOCTYPE declarations
//! and processing instructions are rejected, so entity expansion and external
//! references stay impossible.

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::edit_error::PptxEditError;
use crate::limits;

/// One attribute of an element, with the byte range of its raw value.
#[derive(Debug, Clone)]
pub(crate) struct RawAttribute {
    qualified: String,
    local: String,
    prefix: String,
    value: String,
    value_start: usize,
    value_end: usize,
}

impl RawAttribute {
    /// The attribute name as written, for example `r:embed`.
    pub(crate) fn qualified(&self) -> &str {
        &self.qualified
    }

    /// The attribute name without its prefix, for example `embed`.
    pub(crate) fn local(&self) -> &str {
        &self.local
    }

    /// The namespace prefix, empty for an unprefixed attribute.
    pub(crate) fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The decoded attribute value.
    pub(crate) fn value(&self) -> &str {
        &self.value
    }

    /// The byte range of the raw value between its quotes.
    pub(crate) fn value_range(&self) -> (usize, usize) {
        (self.value_start, self.value_end)
    }
}

/// One element with its byte ranges.
///
/// `start` is the offset of `<`, `open_end` the offset after the start tag's
/// `>`, `content_start`/`content_end` the content span, and `end` the offset
/// after the closing tag. A self-closing element has `content_start ==
/// content_end == open_end == end` modulo the trailing `/>`.
#[derive(Debug, Clone)]
pub(crate) struct RawElement {
    qualified: String,
    local: String,
    start: usize,
    open_end: usize,
    content_start: usize,
    content_end: usize,
    end: usize,
    self_closing: bool,
    attributes: Vec<RawAttribute>,
    children: Vec<RawElement>,
    text: String,
}

impl RawElement {
    /// The element name without its prefix, for example `sp`.
    pub(crate) fn local(&self) -> &str {
        &self.local
    }

    /// The element name as written, for example `p:sp`.
    pub(crate) fn qualified(&self) -> &str {
        &self.qualified
    }

    /// The offset of the element's `<`.
    pub(crate) fn start(&self) -> usize {
        self.start
    }

    /// The offset after the element's start tag.
    pub(crate) fn open_end(&self) -> usize {
        self.open_end
    }

    /// The offset of the first content byte.
    pub(crate) fn content_start(&self) -> usize {
        self.content_start
    }

    /// The offset of the element's closing tag (or of `/>`).
    pub(crate) fn content_end(&self) -> usize {
        self.content_end
    }

    /// The offset after the element's closing tag.
    pub(crate) fn end(&self) -> usize {
        self.end
    }

    /// Whether the element was written as `<name/>`.
    pub(crate) fn is_self_closing(&self) -> bool {
        self.self_closing
    }

    /// Iterates the direct children with this local name.
    pub(crate) fn children_named<'a>(
        &'a self,
        local: &'a str,
    ) -> impl Iterator<Item = &'a RawElement> + 'a {
        self.children
            .iter()
            .filter(move |child| child.local == local)
    }

    /// Returns the first direct child with this local name.
    pub(crate) fn child(&self, local: &str) -> Option<&RawElement> {
        self.children.iter().find(|child| child.local == local)
    }

    /// Returns the first descendant (including `self`) with this local name.
    pub(crate) fn first_descendant(&self, local: &str) -> Option<&RawElement> {
        if self.local == local {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.first_descendant(local) {
                return Some(found);
            }
        }
        None
    }

    /// Returns the decoded direct text and CDATA content.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Returns an attribute by its qualified name, for example `r:embed`.
    pub(crate) fn attribute(&self, qualified: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.qualified == qualified)
            .map(RawAttribute::value)
    }

    /// Returns the first prefixed attribute with this local name.
    ///
    /// Relationship ids may be bound to any prefix, so `r:embed` and
    /// `rel:embed` are both found while an unprefixed `id` is not confused with
    /// `r:id`.
    pub(crate) fn prefixed_attribute_local(&self, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| !attribute.prefix.is_empty() && attribute.local == local)
            .map(RawAttribute::value)
    }

    /// Returns the raw value range of an attribute by qualified name.
    pub(crate) fn attribute_range(&self, qualified: &str) -> Option<(usize, usize)> {
        self.attributes
            .iter()
            .find(|attribute| attribute.qualified == qualified)
            .map(RawAttribute::value_range)
    }

    /// Returns the attributes in document order.
    pub(crate) fn attributes(&self) -> &[RawAttribute] {
        &self.attributes
    }

    /// Returns the namespace prefix of the element, empty when unprefixed.
    pub(crate) fn prefix(&self) -> &str {
        self.qualified
            .split_once(':')
            .map_or("", |(prefix, _)| prefix)
    }
}

/// One parsed part.
#[derive(Debug, Clone)]
pub(crate) struct RawDocument {
    root: RawElement,
}

impl RawDocument {
    /// Returns the root element.
    pub(crate) fn root(&self) -> &RawElement {
        &self.root
    }

    /// Returns the path from the root to the shape element with this
    /// `p:cNvPr/@id`, including both ends.
    ///
    /// Shape elements are `p:sp`, `p:pic`, `p:grpSp`, `p:graphicFrame` and
    /// `p:cxnSp`; the search descends into groups, so a child of a group is
    /// found and its path reveals the group ancestor.
    pub(crate) fn find_shape_path(&self, id: &str) -> Option<Vec<&RawElement>> {
        find_shape_path(&self.root, id)
    }

    /// Collects the id-bearing shape elements of the whole document.
    pub(crate) fn collect_shapes(&self) -> Vec<&RawElement> {
        let mut shapes = Vec::new();
        collect_shapes(&self.root, &mut shapes);
        shapes
    }

    /// Visits every element of the document in document order.
    pub(crate) fn walk(&self, visit: &mut impl FnMut(&RawElement)) {
        walk_element(&self.root, visit);
    }

    /// Collects every text element (`a:t`) of a shape that is editable text.
    ///
    /// Text inside a field (`a:fld`) is generated from the field type and is
    /// not part of the text body's literal text, so it is skipped.
    pub(crate) fn text_nodes(shape: &RawElement) -> Vec<&RawElement> {
        let mut nodes = Vec::new();
        collect_text_nodes(shape, false, &mut nodes);
        nodes
    }
}

/// Returns whether an element is a shape that can carry a `p:cNvPr/@id`.
fn is_shape_element(element: &RawElement) -> bool {
    matches!(
        element.local(),
        "sp" | "pic" | "grpSp" | "graphicFrame" | "cxnSp"
    )
}

fn find_shape_path<'a>(node: &'a RawElement, id: &str) -> Option<Vec<&'a RawElement>> {
    if is_shape_element(node) {
        let found = node
            .first_descendant("cNvPr")
            .and_then(|properties| properties.attribute("id"));
        if found == Some(id) {
            return Some(vec![node]);
        }
    }
    for child in &node.children {
        if let Some(mut path) = find_shape_path(child, id) {
            path.insert(0, node);
            return Some(path);
        }
    }
    None
}

fn collect_shapes<'a>(node: &'a RawElement, shapes: &mut Vec<&'a RawElement>) {
    if is_shape_element(node) {
        shapes.push(node);
    }
    for child in &node.children {
        collect_shapes(child, shapes);
    }
}

fn walk_element(node: &RawElement, visit: &mut impl FnMut(&RawElement)) {
    visit(node);
    for child in &node.children {
        walk_element(child, visit);
    }
}

fn collect_text_nodes<'a>(
    node: &'a RawElement,
    inside_field: bool,
    nodes: &mut Vec<&'a RawElement>,
) {
    let inside_field = inside_field || node.local() == "fld";
    if node.local() == "t" && !inside_field {
        nodes.push(node);
    }
    for child in &node.children {
        collect_text_nodes(child, inside_field, nodes);
    }
}

/// Parses a part into a [`RawDocument`].
pub(crate) fn parse_document(part: &str, xml: &[u8]) -> Result<RawDocument, PptxEditError> {
    let mut reader = Reader::from_reader(xml);
    let mut stack: Vec<RawElement> = Vec::new();
    let mut root: Option<RawElement> = None;
    let mut elements = 0_usize;

    loop {
        let event_start = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        let event = reader
            .read_event()
            .map_err(|error| invalid_xml(part, error.to_string()))?;
        let event_end = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        match event {
            Event::Start(element) => {
                if stack.len() >= limits::MAX_XML_DEPTH {
                    return Err(invalid_package(
                        part,
                        format!(
                            "the document nests deeper than {} elements",
                            limits::MAX_XML_DEPTH
                        ),
                    ));
                }
                elements = checked_element_count(part, elements)?;
                stack.push(start_element(&element, xml, event_start, event_end, part)?);
            }
            Event::Empty(element) => {
                elements = checked_element_count(part, elements)?;
                let node = start_element(&element, xml, event_start, event_end, part)?;
                attach(node, &mut stack, &mut root, part)?;
            }
            Event::End(_) => {
                let mut node = stack.pop().ok_or_else(|| {
                    invalid_package(part, "an end element has no matching start element")
                })?;
                node.content_end = event_start;
                node.end = event_end;
                attach(node, &mut stack, &mut root, part)?;
            }
            Event::Text(text) => {
                let decoded = text
                    .decode()
                    .map_err(|error| invalid_xml(part, error.to_string()))?
                    .into_owned();
                push_text(part, &mut stack, &decoded)?;
            }
            Event::GeneralRef(reference) => {
                // Only the resolved character is stored; the original `&...;`
                // spelling stays untouched in the source bytes, so a fidelity
                // write can still copy it verbatim.
                let decoded = super::xml::decode_ref(&reference, part)?;
                push_text(part, &mut stack, &decoded)?;
            }
            Event::CData(cdata) => {
                let decoded = std::str::from_utf8(cdata.as_ref())
                    .map_err(|error| invalid_xml(part, error.to_string()))?
                    .to_owned();
                push_text(part, &mut stack, &decoded)?;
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
            Event::Decl(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
    }

    if !stack.is_empty() {
        return Err(invalid_xml(
            part,
            "the document ends before its root element closes",
        ));
    }
    let root = root.ok_or_else(|| invalid_xml(part, "the document has no root element"))?;
    Ok(RawDocument { root })
}

fn checked_element_count(part: &str, elements: usize) -> Result<usize, PptxEditError> {
    let elements = elements + 1;
    if elements > limits::MAX_XML_ELEMENTS {
        return Err(invalid_package(
            part,
            format!(
                "the document has more than {} elements",
                limits::MAX_XML_ELEMENTS
            ),
        ));
    }
    Ok(elements)
}

fn push_text(part: &str, stack: &mut [RawElement], text: &str) -> Result<(), PptxEditError> {
    if let Some(current) = stack.last_mut() {
        current.text.push_str(text);
        return Ok(());
    }
    if text.chars().all(char::is_whitespace) {
        return Ok(());
    }
    Err(invalid_package(
        part,
        "text content appears outside the root element",
    ))
}

fn attach(
    node: RawElement,
    stack: &mut [RawElement],
    root: &mut Option<RawElement>,
    part: &str,
) -> Result<(), PptxEditError> {
    match stack.last_mut() {
        Some(parent) => {
            parent.children.push(node);
            Ok(())
        }
        None => {
            if root.is_some() {
                return Err(invalid_package(
                    part,
                    "the document has more than one root element",
                ));
            }
            *root = Some(node);
            Ok(())
        }
    }
}

/// Builds one element from a start or empty tag.
fn start_element(
    element: &quick_xml::events::BytesStart<'_>,
    xml: &[u8],
    start: usize,
    open_end: usize,
    part: &str,
) -> Result<RawElement, PptxEditError> {
    if start >= open_end || open_end > xml.len() {
        return Err(invalid_package(
            part,
            "a start tag has an invalid byte range",
        ));
    }
    let qualified_name = std::str::from_utf8(element.name().as_ref())
        .map_err(|error| invalid_xml(part, error.to_string()))?
        .to_owned();
    let local = qualified_name
        .rsplit_once(':')
        .map_or(qualified_name.as_str(), |(_, local)| local)
        .to_owned();
    let ranges = scan_start_tag(xml, start, open_end, part)?;
    let mut attributes = Vec::with_capacity(ranges.len());
    let mut count = 0_usize;
    for (index, attribute) in element.attributes().with_checks(true).enumerate() {
        count += 1;
        if count > limits::MAX_XML_ATTRIBUTES {
            return Err(invalid_package(
                part,
                format!(
                    "an element declares more than {} attributes",
                    limits::MAX_XML_ATTRIBUTES
                ),
            ));
        }
        let attribute = attribute.map_err(|error| invalid_xml(part, error.to_string()))?;
        let (qualified, value_start, value_end) = ranges.get(index).ok_or_else(|| {
            invalid_package(part, "an attribute could not be located in its start tag")
        })?;
        let value = attribute
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|error| invalid_xml(part, error.to_string()))?
            .into_owned();
        let (prefix, local) = qualified
            .split_once(':')
            .map_or(("", qualified.as_str()), |(prefix, local)| (prefix, local));
        attributes.push(RawAttribute {
            qualified: qualified.clone(),
            local: local.to_owned(),
            prefix: prefix.to_owned(),
            value,
            value_start: *value_start,
            value_end: *value_end,
        });
    }
    if attributes.len() != ranges.len() {
        return Err(invalid_package(
            part,
            "a start tag has attributes this parser cannot locate",
        ));
    }
    let self_closing = is_self_closing_tag(&xml[start..open_end]);
    Ok(RawElement {
        qualified: qualified_name,
        local,
        start,
        open_end,
        content_start: open_end,
        content_end: open_end,
        end: open_end,
        self_closing,
        attributes,
        children: Vec::new(),
        text: String::new(),
    })
}

/// Returns whether the tag bytes end in `/>` (ignoring trailing whitespace).
fn is_self_closing_tag(tag: &[u8]) -> bool {
    let mut index = tag.len();
    while index > 0 && tag[index - 1].is_ascii_whitespace() {
        index -= 1;
    }
    index >= 2 && tag[index - 1] == b'>' && tag[index - 2] == b'/'
}

/// Scans a start tag and returns `(qualified name, value start, value end)`.
///
/// The scan walks names and quoted values, so `>` inside an attribute value
/// does not end the tag and a delimiter inside a value does not end a name.
/// Offsets are absolute positions in `xml`.
fn scan_start_tag(
    xml: &[u8],
    start: usize,
    open_end: usize,
    part: &str,
) -> Result<Vec<(String, usize, usize)>, PptxEditError> {
    let tag = &xml[start..open_end];
    let mut attributes = Vec::new();
    let mut index = 0_usize;
    if tag.get(index) != Some(&b'<') {
        return Err(invalid_package(part, "a start tag does not begin with '<'"));
    }
    index += 1;
    while index < tag.len() && !is_tag_delimiter(tag[index]) {
        index += 1;
    }
    loop {
        while index < tag.len() && tag[index].is_ascii_whitespace() {
            index += 1;
        }
        match tag.get(index) {
            None => break,
            Some(b'>') => break,
            Some(b'/') => {
                index += 1;
                continue;
            }
            Some(_) => {}
        }
        let name_start = index;
        while index < tag.len() && !is_tag_delimiter(tag[index]) {
            index += 1;
        }
        let name_end = index;
        while index < tag.len() && tag[index].is_ascii_whitespace() {
            index += 1;
        }
        if tag.get(index) != Some(&b'=') {
            return Err(invalid_package(
                part,
                "a start tag has an attribute without a value",
            ));
        }
        index += 1;
        while index < tag.len() && tag[index].is_ascii_whitespace() {
            index += 1;
        }
        let quote = *tag
            .get(index)
            .ok_or_else(|| invalid_package(part, "a start tag ends inside an attribute"))?;
        if quote != b'"' && quote != b'\'' {
            return Err(invalid_package(
                part,
                "a start tag has an unquoted attribute value",
            ));
        }
        index += 1;
        let value_start = index;
        while index < tag.len() && tag[index] != quote {
            index += 1;
        }
        if index >= tag.len() {
            return Err(invalid_package(
                part,
                "a start tag has an unterminated attribute value",
            ));
        }
        let value_end = index;
        index += 1;
        let name = std::str::from_utf8(&tag[name_start..name_end])
            .map_err(|error| invalid_xml(part, error.to_string()))?
            .to_owned();
        attributes.push((name, start + value_start, start + value_end));
    }
    Ok(attributes)
}

fn is_tag_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'=' | b'>' | b'/')
}

/// One byte-range replacement.
#[derive(Debug, Clone)]
pub(crate) struct Patch {
    start: usize,
    end: usize,
    bytes: Vec<u8>,
}

impl Patch {
    /// Replaces `start..end` with `bytes`.
    pub(crate) fn replace(start: usize, end: usize, bytes: Vec<u8>) -> Self {
        Self { start, end, bytes }
    }

    /// Inserts `bytes` at `at`.
    pub(crate) fn insert(at: usize, bytes: Vec<u8>) -> Self {
        Self {
            start: at,
            end: at,
            bytes,
        }
    }
}

/// Applies non-overlapping patches to `xml`.
///
/// Patches are sorted by position. An out-of-order, overlapping or
/// out-of-bounds patch is a bug in the caller, so it is reported instead of
/// producing a corrupted part.
pub(crate) fn apply_patches(
    part: &str,
    xml: &[u8],
    mut patches: Vec<Patch>,
) -> Result<Vec<u8>, PptxEditError> {
    patches.sort_by(|left, right| {
        left.start
            .cmp(&right.start)
            .then_with(|| left.end.cmp(&right.end))
    });
    let mut output = Vec::with_capacity(xml.len());
    let mut cursor = 0_usize;
    for patch in &patches {
        if patch.start < cursor
            || patch.start > patch.end
            || patch.end > xml.len()
            || patch.start > xml.len()
        {
            return Err(invalid_package(
                part,
                "an edit patch is out of order or out of bounds",
            ));
        }
        output.extend_from_slice(&xml[cursor..patch.start]);
        output.extend_from_slice(&patch.bytes);
        cursor = patch.end;
    }
    output.extend_from_slice(&xml[cursor..]);
    Ok(output)
}

/// Returns the text of an element with XML metacharacters escaped.
pub(crate) fn escape_text(text: &str) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.extend_from_slice(b"&amp;"),
            '<' => output.extend_from_slice(b"&lt;"),
            '>' => output.extend_from_slice(b"&gt;"),
            _ => {
                let mut buffer = [0_u8; 4];
                output.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    output
}

/// Returns an attribute value with XML metacharacters escaped.
pub(crate) fn escape_attribute(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
    output
}

/// Returns whether every character can appear in an XML 1.0 document.
pub(crate) fn is_xml_text(text: &str) -> bool {
    text.chars().all(|character| {
        matches!(character,
            '\u{9}' | '\u{A}' | '\u{D}'
            | '\u{20}'..='\u{D7FF}'
            | '\u{E000}'..='\u{FFFD}'
            | '\u{10000}'..='\u{10FFFF}')
    })
}

/// Builds an [`PptxEditError::InvalidPackage`].
pub(crate) fn invalid_package(part: &str, reason: impl Into<String>) -> PptxEditError {
    PptxEditError::InvalidPackage {
        part: part.to_owned(),
        reason: reason.into(),
    }
}

/// Builds an [`PptxEditError::InvalidXml`].
pub(crate) fn invalid_xml(part: &str, reason: impl Into<String>) -> PptxEditError {
    PptxEditError::InvalidXml {
        part: part.to_owned(),
        reason: reason.into(),
    }
}
