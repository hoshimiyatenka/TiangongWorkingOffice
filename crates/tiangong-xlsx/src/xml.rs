// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Small shared helpers over `quick-xml` events.
//!
//! The importer matches local names, so transitional and strict OOXML
//! namespace prefixes work alike.

use quick_xml::events::{BytesCData, BytesRef, BytesStart, BytesText};

use crate::error::XlsxError;

/// Splits a qualified XML name into its optional prefix and local name.
pub(crate) fn split_qualified_name<'a>(
    qualified_name: &'a [u8],
    part: &str,
) -> Result<(&'a str, &'a str), XlsxError> {
    let qualified_name =
        std::str::from_utf8(qualified_name).map_err(|error| XlsxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })?;
    Ok(qualified_name
        .split_once(':')
        .map_or(("", qualified_name), |(prefix, local)| (prefix, local)))
}

/// Returns the local part of a qualified XML name.
pub(crate) fn local_name<'a>(qualified_name: &'a [u8], part: &str) -> Result<&'a str, XlsxError> {
    split_qualified_name(qualified_name, part).map(|(_, local)| local)
}

/// Returns a required attribute value, decoded from XML escapes.
pub(crate) fn required_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
) -> Result<String, XlsxError> {
    optional_attribute(element, name, part)?.ok_or_else(|| {
        invalid_package(
            part,
            format!(
                "missing required attribute {}",
                String::from_utf8_lossy(name)
            ),
        )
    })
}

/// Returns an optional attribute value, decoded from XML escapes.
pub(crate) fn optional_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
) -> Result<Option<String>, XlsxError> {
    let mut count = 0_usize;
    for attribute in element.attributes().with_checks(true) {
        count += 1;
        check_attribute_budget(part, count)?;
        let attribute = attribute.map_err(|error| XlsxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })?;
        if attribute.key.as_ref() == name {
            return attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|value| Some(value.into_owned()))
                .map_err(|error| XlsxError::InvalidXml {
                    part: part.to_owned(),
                    reason: error.to_string(),
                });
        }
    }
    Ok(None)
}

/// Returns the first attribute whose local name matches `local_name`.
///
/// This is how relationship ids are read: producers may bind the officeDocument
/// relationship namespace to `r`, `rel` or any other prefix. When
/// `require_prefix` is set, only prefixed attributes are considered, which keeps
/// the lookup from matching an unrelated unprefixed attribute of the same name.
pub(crate) fn attribute_by_local_name(
    element: &BytesStart<'_>,
    local_name: &str,
    require_prefix: bool,
    part: &str,
) -> Result<Option<String>, XlsxError> {
    let mut count = 0_usize;
    for attribute in element.attributes().with_checks(true) {
        count += 1;
        check_attribute_budget(part, count)?;
        let attribute = attribute.map_err(|error| XlsxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })?;
        let (prefix, local) = split_qualified_name(attribute.key.as_ref(), part)?;
        if local != local_name || (require_prefix && prefix.is_empty()) {
            continue;
        }
        return attribute
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map(|value| Some(value.into_owned()))
            .map_err(|error| XlsxError::InvalidXml {
                part: part.to_owned(),
                reason: error.to_string(),
            });
    }
    Ok(None)
}

/// Decodes the text of a `Text` event.
///
/// Since quick-xml 0.41 a `Text` event never contains `&`: every reference is
/// emitted as its own `Event::GeneralRef` and resolved by [`decode_ref`].
pub(crate) fn decode_text(text: &BytesText<'_>, part: &str) -> Result<String, XlsxError> {
    text.decode()
        .map(|decoded| decoded.into_owned())
        .map_err(|error| XlsxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })
}

/// Resolves one general reference event into the text it stands for.
///
/// Character references resolve to a single character; named references are
/// accepted only when predefined by XML. Anything else is an error, so an
/// undeclared entity never smuggles text into a cell.
pub(crate) fn decode_ref(reference: &BytesRef<'_>, part: &str) -> Result<String, XlsxError> {
    let invalid = |reason: String| XlsxError::InvalidXml {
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
pub(crate) fn decode_cdata(cdata: &BytesCData<'_>, part: &str) -> Result<String, XlsxError> {
    std::str::from_utf8(cdata.as_ref())
        .map(str::to_owned)
        .map_err(|error| XlsxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })
}

/// Interprets the lexical forms SpreadsheetML uses for booleans.
#[must_use]
pub(crate) fn parse_boolean(value: &str) -> Option<bool> {
    match value.trim() {
        "1" | "true" | "TRUE" | "True" => Some(true),
        "0" | "false" | "FALSE" | "False" => Some(false),
        _ => None,
    }
}

/// Converts a `quick-xml` error into an [`XlsxError::InvalidXml`].
pub(crate) fn xml_error(part: &str, error: quick_xml::Error) -> XlsxError {
    XlsxError::InvalidXml {
        part: part.to_owned(),
        reason: error.to_string(),
    }
}

/// Rejects an element that declares more attributes than
/// [`crate::limits::MAX_XML_ATTRIBUTES`].
///
/// The duplicate-name check `quick-xml` performs while iterating a start tag is
/// quadratic in the attribute count (RUSTSEC-2026-0194), so the iteration is
/// abandoned as soon as the budget is exceeded instead of scanning a crafted tag
/// to the end.
pub(crate) fn check_attribute_budget(part: &str, count: usize) -> Result<(), XlsxError> {
    if count > crate::limits::MAX_XML_ATTRIBUTES {
        return Err(invalid_package(
            part,
            format!(
                "an element declares more than {} attributes",
                crate::limits::MAX_XML_ATTRIBUTES
            ),
        ));
    }
    Ok(())
}

/// Rejects a part that nests deeper than [`crate::limits::MAX_XML_DEPTH`].
///
/// Every streaming parser in this crate calls this after it has counted an open
/// element, so a deliberately deep document fails with the same
/// [`XlsxError::InvalidPackage`] shape as any other structurally invalid part
/// instead of being parsed to the end.
pub(crate) fn check_depth(part: &str, depth: usize) -> Result<(), XlsxError> {
    if depth > crate::limits::MAX_XML_DEPTH {
        return Err(invalid_package(
            part,
            format!(
                "the part nests deeper than {} elements",
                crate::limits::MAX_XML_DEPTH
            ),
        ));
    }
    Ok(())
}

/// Builds an [`XlsxError::InvalidPackage`].
pub(crate) fn invalid_package(part: &str, reason: impl Into<String>) -> XlsxError {
    XlsxError::InvalidPackage {
        part: part.to_owned(),
        reason: reason.into(),
    }
}

/// Builds an [`XlsxError::InvalidXml`].
pub(crate) fn invalid_xml(part: &str, reason: impl Into<String>) -> XlsxError {
    XlsxError::InvalidXml {
        part: part.to_owned(),
        reason: reason.into(),
    }
}
