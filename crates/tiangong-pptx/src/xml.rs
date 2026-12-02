// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A minimal XML tree over `quick-xml` plus shared decoding helpers.
//!
//! Presentation parts are small documents whose interesting content is nested
//! (a slide contains a shape tree, a shape contains a text body, a text body
//! contains paragraphs of runs). The importer therefore builds a compact tree
//! once per part instead of threading a state machine through every nesting
//! level. `quick-xml` still does the tokenizing, so entity decoding, character
//! references and well-formedness are handled by a maintained parser.
//!
//! The tree is bounded: nesting deeper than [`crate::limits::MAX_XML_DEPTH`],
//! more than [`crate::limits::MAX_XML_ELEMENTS`] elements, a second root
//! element, a DOCTYPE or a processing instruction all fail with
//! [`PptxError::InvalidPackage`]. Names are matched by local name, so
//! transitional and strict OOXML namespace prefixes work alike, and a producer
//! may bind the officeDocument relationship namespace to any prefix.

use std::io::Cursor;

use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};

use crate::error::PptxError;
use crate::limits;
use crate::model::Color;

/// One XML attribute with its prefix split off.
#[derive(Debug, Clone)]
pub(crate) struct Attribute {
    prefix: String,
    local: String,
    value: String,
}

impl Attribute {
    fn value(&self) -> &str {
        &self.value
    }
}

/// One XML element with its attributes, direct text and children.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    qualified_name: String,
    name: String,
    attributes: Vec<Attribute>,
    children: Vec<Node>,
    text: String,
}

impl Node {
    /// Returns the local element name, for example `sp`.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Returns the element name as written, for example `p:sp`.
    pub(crate) fn qualified_name(&self) -> &str {
        &self.qualified_name
    }

    /// Returns an attribute by its qualified name, for example `r:id`.
    pub(crate) fn attribute(&self, qualified_name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| {
                if let Some((prefix, local)) = qualified_name.split_once(':') {
                    attribute.prefix == prefix && attribute.local == local
                } else {
                    attribute.prefix.is_empty() && attribute.local == qualified_name
                }
            })
            .map(Attribute::value)
    }

    /// Returns the first prefixed attribute with this local name.
    ///
    /// This is how relationship ids are read: producers may bind the
    /// officeDocument relationship namespace to `r`, `rel` or any other
    /// prefix. Requiring a prefix keeps `p:sldId id="256" r:id="rId2"` from
    /// resolving its numeric id as a relationship id.
    pub(crate) fn prefixed_attribute_local(&self, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| !attribute.prefix.is_empty() && attribute.local == local)
            .map(Attribute::value)
    }

    /// Returns the concatenated direct text and CDATA content.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Returns the direct child elements in document order.
    pub(crate) fn children(&self) -> &[Node] {
        &self.children
    }

    /// Returns the first direct child with this local name.
    pub(crate) fn child(&self, local: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == local)
    }

    /// Iterates the direct children with this local name.
    pub(crate) fn children_named<'a>(
        &'a self,
        local: &'a str,
    ) -> impl Iterator<Item = &'a Node> + 'a {
        self.children
            .iter()
            .filter(move |child| child.name == local)
    }

    /// Returns the first descendant, including `self`, with this local name.
    pub(crate) fn first_descendant(&self, local: &str) -> Option<&Node> {
        if self.name == local {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.first_descendant(local) {
                return Some(found);
            }
        }
        None
    }
}

/// Parses a part into a [`Node`] tree.
pub(crate) fn parse_tree(part: &str, xml: &[u8]) -> Result<Node, PptxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    let mut elements = 0_usize;

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(part, error))?
        {
            Event::Start(element) => {
                elements += 1;
                check_element_budget(part, elements, stack.len())?;
                stack.push(Node::from_element(&element, part)?);
            }
            Event::Empty(element) => {
                elements += 1;
                check_element_budget(part, elements, stack.len())?;
                let node = Node::from_element(&element, part)?;
                attach(node, &mut stack, &mut root, part)?;
            }
            Event::End(_) => {
                let node = stack.pop().ok_or_else(|| {
                    invalid_package(part, "an end element has no matching start element")
                })?;
                attach(node, &mut stack, &mut root, part)?;
            }
            Event::Text(text) => {
                let text = decode_text(&text, part)?;
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(&text);
                } else if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(
                        part,
                        "text content appears outside the root element",
                    ));
                }
            }
            Event::GeneralRef(reference) => {
                let text = decode_ref(&reference, part)?;
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(&text);
                } else if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(
                        part,
                        "text content appears outside the root element",
                    ));
                }
            }
            Event::CData(cdata) => {
                let text = decode_cdata(&cdata, part)?;
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(&text);
                } else if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(
                        part,
                        "text content appears outside the root element",
                    ));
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
            Event::Decl(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
        buffer.clear();
    }

    if !stack.is_empty() {
        return Err(invalid_xml(
            part,
            "the document ends before its root element closes",
        ));
    }
    root.ok_or_else(|| invalid_xml(part, "the document has no root element"))
}

/// Attaches a finished element to its parent, or records it as the root.
fn attach(
    node: Node,
    stack: &mut [Node],
    root: &mut Option<Node>,
    part: &str,
) -> Result<(), PptxError> {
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

/// Enforces the element count and nesting caps.
fn check_element_budget(part: &str, elements: usize, depth: usize) -> Result<(), PptxError> {
    if elements > limits::MAX_XML_ELEMENTS {
        return Err(invalid_package(
            part,
            format!(
                "the document has more than {} elements",
                limits::MAX_XML_ELEMENTS
            ),
        ));
    }
    if depth >= limits::MAX_XML_DEPTH {
        return Err(invalid_package(
            part,
            format!(
                "the document nests deeper than {} elements",
                limits::MAX_XML_DEPTH
            ),
        ));
    }
    Ok(())
}

impl Node {
    /// Builds a node from a start or empty element.
    fn from_element(element: &BytesStart<'_>, part: &str) -> Result<Self, PptxError> {
        let qualified_name = element.name();
        let qualified_name = std::str::from_utf8(qualified_name.as_ref()).map_err(|error| {
            PptxError::InvalidXml {
                part: part.to_owned(),
                reason: error.to_string(),
            }
        })?;
        let name = qualified_name
            .rsplit_once(':')
            .map_or(qualified_name, |(_, local)| local);
        let mut attributes = Vec::new();
        let mut count = 0_usize;
        for attribute in element.attributes().with_checks(true) {
            // The duplicate-name check inside the iterator is quadratic in the
            // number of attributes (RUSTSEC-2026-0194), so a crafted element is
            // rejected instead of being scanned to the end.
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
            let attribute = attribute.map_err(|error| xml_error(part, error.into()))?;
            let key = std::str::from_utf8(attribute.key.as_ref()).map_err(|error| {
                PptxError::InvalidXml {
                    part: part.to_owned(),
                    reason: error.to_string(),
                }
            })?;
            let (prefix, local) = key
                .rsplit_once(':')
                .map_or(("", key), |(prefix, local)| (prefix, local));
            let value = attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|error| xml_error(part, error))?;
            attributes.push(Attribute {
                prefix: prefix.to_owned(),
                local: local.to_owned(),
                value: value.into_owned(),
            });
        }
        Ok(Self {
            qualified_name: qualified_name.to_owned(),
            name: name.to_owned(),
            attributes,
            children: Vec::new(),
            text: String::new(),
        })
    }
}

/// Decodes the text of a `Text` event.
///
/// Since quick-xml 0.41 a `Text` event never contains `&`: every reference is
/// emitted as its own `Event::GeneralRef` and resolved by [`decode_ref`].
pub(crate) fn decode_text(
    text: &quick_xml::events::BytesText<'_>,
    part: &str,
) -> Result<String, PptxError> {
    text.decode()
        .map(|decoded| decoded.into_owned())
        .map_err(|error| PptxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })
}

/// Resolves one general reference event into the text it stands for.
///
/// Character references resolve to a single character; named references are
/// accepted only when predefined by XML. Anything else is an error, never a
/// silently dropped reference.
pub(crate) fn decode_ref(reference: &BytesRef<'_>, part: &str) -> Result<String, PptxError> {
    let invalid = |reason: String| PptxError::InvalidXml {
        part: part.to_owned(),
        reason,
    };
    if let Some(character) = reference
        .resolve_char_ref()
        .map_err(|error| invalid(error.to_string()))?
    {
        return Ok(character.to_string());
    }
    let name = reference
        .decode()
        .map_err(|error| invalid(error.to_string()))?;
    match quick_xml::escape::resolve_xml_entity(&name) {
        Some(value) => Ok(value.to_owned()),
        None => Err(invalid(format!("unrecognized entity `{name}`"))),
    }
}

/// Decodes a `CData` event, which never needs entity resolution.
pub(crate) fn decode_cdata(
    cdata: &quick_xml::events::BytesCData<'_>,
    part: &str,
) -> Result<String, PptxError> {
    std::str::from_utf8(cdata.as_ref())
        .map(str::to_owned)
        .map_err(|error| PptxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })
}

/// Parses a signed integer attribute value.
#[must_use]
pub(crate) fn parse_i64(value: &str) -> Option<i64> {
    value.trim().parse().ok()
}

/// Parses a signed 32-bit integer attribute value.
#[must_use]
pub(crate) fn parse_i32(value: &str) -> Option<i32> {
    value.trim().parse().ok()
}

/// Parses an unsigned 32-bit integer attribute value.
#[must_use]
pub(crate) fn parse_u32(value: &str) -> Option<u32> {
    value.trim().parse().ok()
}

/// Interprets the lexical forms DrawingML uses for booleans.
#[must_use]
pub(crate) fn parse_boolean(value: &str) -> Option<bool> {
    match value.trim() {
        "1" | "true" | "TRUE" | "True" | "on" => Some(true),
        "0" | "false" | "FALSE" | "False" | "off" => Some(false),
        _ => None,
    }
}

/// Builds a [`PptxError::InvalidPackage`].
pub(crate) fn invalid_package(part: &str, reason: impl Into<String>) -> PptxError {
    PptxError::InvalidPackage {
        part: part.to_owned(),
        reason: reason.into(),
    }
}

/// Builds a [`PptxError::InvalidXml`].
pub(crate) fn invalid_xml(part: &str, reason: impl Into<String>) -> PptxError {
    PptxError::InvalidXml {
        part: part.to_owned(),
        reason: reason.into(),
    }
}

/// Converts a `quick-xml` error into a [`PptxError::InvalidXml`].
pub(crate) fn xml_error(part: &str, error: quick_xml::Error) -> PptxError {
    PptxError::InvalidXml {
        part: part.to_owned(),
        reason: error.to_string(),
    }
}

/// Interprets one DrawingML color element.
#[must_use]
pub(crate) fn color_from_element(element: &Node) -> Option<Color> {
    match element.name() {
        "srgbClr" => element
            .attribute("val")
            .map(|value| Color::Rgb(value.to_owned())),
        "schemeClr" => element
            .attribute("val")
            .map(|value| Color::Scheme(value.to_owned())),
        "prstClr" => element
            .attribute("val")
            .map(|value| Color::Preset(value.to_owned())),
        "sysClr" => Some(Color::System {
            value: element.attribute("val").map(str::to_owned),
            last_color: element.attribute("lastClr").map(str::to_owned),
        }),
        other => Some(Color::Other(other.to_owned())),
    }
}

/// Returns the color of a `solidFill` child, if the container has one.
#[must_use]
pub(crate) fn solid_fill_color(container: &Node) -> Option<Color> {
    let fill = container.child("solidFill")?;
    fill.children().first().and_then(color_from_element)
}
