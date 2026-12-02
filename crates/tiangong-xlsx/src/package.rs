// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Reading the OPC container: content types, relationships and package parts.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::io::{Read, Seek};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::error::XlsxError;
use crate::limits;
use crate::model::TargetMode;
use crate::xml::{
    check_depth, invalid_package, invalid_xml, local_name, optional_attribute, required_attribute,
    xml_error,
};

/// Package part holding default and per-part content types.
pub(crate) const CONTENT_TYPES_PART: &str = "[Content_Types].xml";
/// Package part holding the root relationships.
pub(crate) const ROOT_RELATIONSHIPS_PART: &str = "_rels/.rels";

/// Opens the package as a ZIP archive.
pub(crate) fn open_archive(package: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, XlsxError> {
    ZipArchive::new(Cursor::new(package)).map_err(|error| XlsxError::InvalidZip(error.to_string()))
}

/// Rejects a container that could not be an ordinary XLSX package.
///
/// The check runs on the ZIP central directory only, before any part is
/// decompressed, so a bomb cannot spend memory or CPU first. It enforces the
/// caps documented on [`crate::limits`]:
///
/// - at most [`limits::MAX_ZIP_ENTRIES`] entries;
/// - non-empty entry names (duplicate names are already collapsed by the `zip`
///   crate, so an import is deterministic);
/// - no entry declaring more than [`limits::MAX_ENTRY_COMPRESSION_RATIO`] times
///   its compressed size (above
///   [`limits::ENTRY_COMPRESSION_RATIO_MIN_BYTES`]);
/// - at most [`limits::MAX_DECLARED_PACKAGE_BYTES`] declared bytes in total.
///
/// Nothing is decompressed here, so this cannot itself be turned into a resource
/// attack; the per-part caps in [`read_part_optional`] still reject a part whose
/// real decompressed size contradicts its declaration.
pub(crate) fn validate_archive_budget<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<(), XlsxError> {
    if archive.len() > limits::MAX_ZIP_ENTRIES {
        return Err(XlsxError::InvalidZip(format!(
            "the package has {} entries, above the {}-entry limit",
            archive.len(),
            limits::MAX_ZIP_ENTRIES
        )));
    }
    let mut declared_total = 0_u64;
    for index in 0..archive.len() {
        let file = archive
            .by_index_raw(index)
            .map_err(|error| XlsxError::InvalidZip(error.to_string()))?;
        let name = file
            .name()
            .map_err(|error| XlsxError::InvalidZip(error.to_string()))?
            .into_owned();
        if name.is_empty() {
            return Err(XlsxError::InvalidZip(
                "the package has an entry with an empty name".to_owned(),
            ));
        }
        let declared = file.size();
        let compressed = file.compressed_size();
        if declared > limits::ENTRY_COMPRESSION_RATIO_MIN_BYTES
            && declared > compressed.saturating_mul(limits::MAX_ENTRY_COMPRESSION_RATIO)
        {
            return Err(XlsxError::InvalidPackage {
                part: name,
                reason: format!(
                    "the entry declares {declared} uncompressed bytes for {compressed} compressed bytes, above the {}:1 compression-ratio limit",
                    limits::MAX_ENTRY_COMPRESSION_RATIO
                ),
            });
        }
        declared_total = declared_total.saturating_add(declared);
        if declared_total > limits::MAX_DECLARED_PACKAGE_BYTES {
            return Err(XlsxError::InvalidZip(format!(
                "the package declares more than {} uncompressed bytes in total, above the package limit",
                limits::MAX_DECLARED_PACKAGE_BYTES
            )));
        }
    }
    Ok(())
}

/// Reads one part, returning `None` when the archive has no such entry.
///
/// `maximum_bytes` caps both the declared uncompressed size and the number of
/// bytes actually decompressed; the read stops one byte past the cap, so a
/// lying central directory or a compression bomb cannot consume unbounded
/// memory. A leading UTF-8 byte order mark is stripped, because it is not part
/// of the XML document.
pub(crate) fn read_part_optional<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    maximum_bytes: u64,
) -> Result<Option<Vec<u8>>, XlsxError> {
    let mut entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(XlsxError::InvalidZip(error.to_string())),
    };
    if entry.size() > maximum_bytes {
        return Err(XlsxError::InvalidPackage {
            part: name.to_owned(),
            reason: format!(
                "uncompressed size {} exceeds the {maximum_bytes}-byte limit",
                entry.size()
            ),
        });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
    entry
        .by_ref()
        .take(maximum_bytes + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > maximum_bytes {
        return Err(XlsxError::InvalidPackage {
            part: name.to_owned(),
            reason: format!("decompressed data exceeds the {maximum_bytes}-byte limit"),
        });
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(..3);
    }
    Ok(Some(bytes))
}

/// Reads a part that must exist, returning [`XlsxError::MissingPart`] otherwise.
pub(crate) fn read_part_required<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    maximum_bytes: u64,
) -> Result<Vec<u8>, XlsxError> {
    read_part_optional(archive, name, maximum_bytes)?.ok_or_else(|| XlsxError::MissingPart {
        part: name.to_owned(),
    })
}

/// Returns the part name of the relationships part belonging to `part`.
///
/// `xl/worksheets/sheet1.xml` belongs with `xl/worksheets/_rels/sheet1.xml.rels`,
/// as required by OPC.
pub(crate) fn relationships_part_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((directory, file)) => format!("{directory}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// Resolves a relationship target against the part that owns the relationship.
///
/// Absolute targets (`/xl/workbook.xml`) are taken from the package root;
/// relative targets are joined to the owning part's directory. `.` segments are
/// dropped, `..` segments pop one directory, and a target that would escape the
/// package root is rejected. Query strings and fragments are not part of a part
/// name and are rejected. Percent-encoding is not decoded.
pub(crate) fn resolve_part_target(base_part: &str, target: &str) -> Result<String, XlsxError> {
    let target = target.trim();
    if target.is_empty() || target.contains('\\') || target.contains('?') || target.contains('#') {
        return Err(invalid_package(
            base_part,
            format!("invalid internal relationship target {target:?}"),
        ));
    }
    let joined = if target.starts_with('/') {
        target.trim_start_matches('/').to_owned()
    } else {
        match base_part.rsplit_once('/') {
            Some((directory, _)) => format!("{directory}/{target}"),
            None => target.to_owned(),
        }
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(invalid_package(
                        base_part,
                        format!("relationship target {target:?} escapes the package root"),
                    ));
                }
            }
            segment => segments.push(segment),
        }
    }
    if segments.is_empty() {
        return Err(invalid_package(
            base_part,
            format!("invalid internal relationship target {target:?}"),
        ));
    }
    Ok(segments.join("/"))
}

/// Content types declared by `[Content_Types].xml`.
#[derive(Debug, Default)]
pub(crate) struct ContentTypes {
    defaults: BTreeMap<String, String>,
    overrides: BTreeMap<String, String>,
}

impl ContentTypes {
    /// Returns the content type for a part name without a leading slash.
    pub(crate) fn content_type_for(&self, part: &str) -> Option<&str> {
        let part = part.strip_prefix('/').unwrap_or(part);
        if let Some(content_type) = self.overrides.get(&format!("/{part}")) {
            return Some(content_type);
        }
        let extension = part.rsplit_once('.').map(|(_, extension)| extension)?;
        self.defaults
            .get(&extension.to_ascii_lowercase())
            .map(String::as_str)
    }
}

/// Parses the content-types declaration of a package.
pub(crate) fn parse_content_types(xml: &[u8]) -> Result<ContentTypes, XlsxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut content_types = ContentTypes::default();
    let mut root_seen = false;
    let mut root_closed = false;
    let mut depth = 0_usize;

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(CONTENT_TYPES_PART, error))?
        {
            Event::Start(element) => {
                depth += 1;
                check_depth(CONTENT_TYPES_PART, depth)?;
                handle_content_type_element(
                    &element,
                    false,
                    &mut content_types,
                    &mut root_seen,
                    &mut root_closed,
                )?;
            }
            Event::Empty(element) => handle_content_type_element(
                &element,
                true,
                &mut content_types,
                &mut root_seen,
                &mut root_closed,
            )?,
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if root_seen && depth == 0 {
                    root_closed = true;
                }
            }
            Event::Text(text) => {
                let text = crate::xml::decode_text(&text, CONTENT_TYPES_PART)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(
                        CONTENT_TYPES_PART,
                        "unexpected text content",
                    ));
                }
            }
            Event::GeneralRef(reference) => {
                let text = crate::xml::decode_ref(&reference, CONTENT_TYPES_PART)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(
                        CONTENT_TYPES_PART,
                        "unexpected text content",
                    ));
                }
            }
            Event::CData(cdata) => {
                if !cdata
                    .as_ref()
                    .bytes()
                    .all(|byte| byte.is_ascii_whitespace())
                {
                    return Err(invalid_package(
                        CONTENT_TYPES_PART,
                        "unexpected text content",
                    ));
                }
            }
            Event::DocType(_) => {
                return Err(invalid_package(
                    CONTENT_TYPES_PART,
                    "DOCTYPE declarations are not allowed",
                ));
            }
            Event::PI(_) => {
                return Err(invalid_package(
                    CONTENT_TYPES_PART,
                    "processing instructions are not allowed",
                ));
            }
            Event::Decl(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
        buffer.clear();
        if root_closed {
            break;
        }
    }

    if !root_seen || !root_closed {
        return Err(invalid_package(
            CONTENT_TYPES_PART,
            "the Types root element is incomplete",
        ));
    }
    Ok(content_types)
}

/// Handles one content-type element and updates the root state.
fn handle_content_type_element(
    element: &BytesStart<'_>,
    empty: bool,
    content_types: &mut ContentTypes,
    root_seen: &mut bool,
    root_closed: &mut bool,
) -> Result<(), XlsxError> {
    let qualified_name = element.name();
    let name = local_name(qualified_name.as_ref(), CONTENT_TYPES_PART)?;
    if !*root_seen {
        if name != "Types" {
            return Err(invalid_package(
                CONTENT_TYPES_PART,
                "the root element must be Types",
            ));
        }
        *root_seen = true;
        if empty {
            *root_closed = true;
        }
        return Ok(());
    }
    match name {
        "Default" => {
            let extension = required_attribute(element, "Extension", CONTENT_TYPES_PART)?;
            let content_type = required_attribute(element, "ContentType", CONTENT_TYPES_PART)?;
            content_types
                .defaults
                .insert(extension.to_ascii_lowercase(), content_type);
            Ok(())
        }
        "Override" => {
            let part_name = required_attribute(element, "PartName", CONTENT_TYPES_PART)?;
            let content_type = required_attribute(element, "ContentType", CONTENT_TYPES_PART)?;
            let part_name = normalize_absolute_part_name(&part_name)?;
            content_types.overrides.insert(part_name, content_type);
            Ok(())
        }
        other => Err(invalid_package(
            CONTENT_TYPES_PART,
            format!("unexpected element Types/{other}"),
        )),
    }
}

/// One relationship from a `.rels` part.
#[derive(Debug, Clone)]
pub(crate) struct Relationship {
    pub(crate) id: String,
    pub(crate) relationship_type: String,
    pub(crate) target: String,
    pub(crate) target_mode: TargetMode,
}

/// Returns the last path segment of a relationship type URI.
///
/// `.../relationships/worksheet` becomes `worksheet`, which is the only part
/// this importer compares. The full URI is kept for diagnostics.
pub(crate) fn relationship_type_suffix(relationship_type: &str) -> &str {
    relationship_type
        .rsplit('/')
        .next()
        .unwrap_or(relationship_type)
}

/// Parses a relationships part.
///
/// The root element must be `Relationships`; every child must be a
/// `Relationship` with `Id`, `Type` and `Target`. Unknown children are ignored
/// so producer extensions do not block an import. DOCTYPE declarations and
/// processing instructions are rejected.
pub(crate) fn parse_relationships(xml: &[u8], part: &str) -> Result<Vec<Relationship>, XlsxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut relationships = Vec::new();
    let mut root_seen = false;
    let mut depth = 0_usize;

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(part, error))?
        {
            Event::Start(element) => {
                depth += 1;
                check_depth(part, depth)?;
                handle_relationship_element(&element, part, &mut relationships, &mut root_seen)?;
            }
            Event::Empty(element) => {
                handle_relationship_element(&element, part, &mut relationships, &mut root_seen)?;
            }
            Event::Text(text) => {
                let text = crate::xml::decode_text(&text, part)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(part, "unexpected text content"));
                }
            }
            Event::GeneralRef(reference) => {
                let text = crate::xml::decode_ref(&reference, part)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(part, "unexpected text content"));
                }
            }
            Event::CData(cdata) => {
                if !cdata
                    .as_ref()
                    .bytes()
                    .all(|byte| byte.is_ascii_whitespace())
                {
                    return Err(invalid_package(part, "unexpected text content"));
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
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Decl(_) | Event::Comment(_) => {}
            Event::Eof => break,
        }
        buffer.clear();
    }

    if !root_seen {
        return Err(invalid_package(
            part,
            "the Relationships root element is missing",
        ));
    }
    if depth != 0 {
        return Err(invalid_xml(
            part,
            "the Relationships part ends before its root element closes",
        ));
    }
    Ok(relationships)
}

/// Normalizes an absolute OPC part name such as `/xl/workbook.xml`.
fn normalize_absolute_part_name(raw: &str) -> Result<String, XlsxError> {
    let normalized = resolve_part_target("", raw)?;
    Ok(format!("/{normalized}"))
}

/// Handles one relationships element and updates the root state.
fn handle_relationship_element(
    element: &BytesStart<'_>,
    part: &str,
    relationships: &mut Vec<Relationship>,
    root_seen: &mut bool,
) -> Result<(), XlsxError> {
    let qualified_name = element.name();
    let name = local_name(qualified_name.as_ref(), part)?;
    if !*root_seen {
        if name != "Relationships" {
            return Err(invalid_package(
                part,
                "the root element must be Relationships",
            ));
        }
        *root_seen = true;
        return Ok(());
    }
    if name != "Relationship" {
        return Ok(());
    }
    let id = required_attribute(element, "Id", part)?;
    let relationship_type = required_attribute(element, "Type", part)?;
    let target = required_attribute(element, "Target", part)?;
    let target_mode = match optional_attribute(element, "TargetMode", part)? {
        None => TargetMode::Internal,
        Some(mode) if mode.eq_ignore_ascii_case("Internal") => TargetMode::Internal,
        Some(mode) if mode.eq_ignore_ascii_case("External") => TargetMode::External,
        Some(mode) => {
            return Err(invalid_package(
                part,
                format!("invalid TargetMode {mode:?}"),
            ));
        }
    };
    relationships.push(Relationship {
        id,
        relationship_type,
        target,
        target_mode,
    });
    Ok(())
}
