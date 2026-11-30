// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! DOCX package import and new-document export.

use quick_xml::events::{BytesDecl, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::document::{Document, Paragraph, TextRun};

const CONTENT_TYPES_PART: &str = "[Content_Types].xml";
const ROOT_RELATIONSHIPS_PART: &str = "_rels/.rels";
const MAIN_DOCUMENT_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const TRANSITIONAL_OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const STRICT_OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
const TRANSITIONAL_WORD_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT_WORD_NAMESPACE: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const CONTENT_TYPES_MAX_BYTES: u64 = 1024 * 1024;
const RELATIONSHIPS_MAX_BYTES: u64 = 1024 * 1024;
const MAIN_DOCUMENT_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// An imported DOCX and the optional path it came from.
///
/// The document is a plain-text import. The only file-writing operation is
/// [`ImportedDocx::write_as_new_docx`], which always creates a new file.
#[derive(Debug, Clone)]
pub struct ImportedDocx {
    document: Document,
    source_path: Option<PathBuf>,
}

impl ImportedDocx {
    /// Borrows the imported editable model.
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Borrows the imported editable model mutably.
    #[must_use]
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// Returns the source path when this value came from [`import_docx_file`].
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    /// Consumes the import and returns its model.
    #[must_use]
    pub fn into_document(self) -> Document {
        self.document
    }

    /// Writes the current model as a newly created plain-text DOCX.
    ///
    /// An existing destination, including the import's source file, is never
    /// overwritten.
    pub fn write_as_new_docx(&self, destination: impl AsRef<Path>) -> Result<(), DocxError> {
        write_new_docx_file(&self.document, destination)
    }
}

/// Errors returned while importing or creating a DOCX package.
#[derive(Debug)]
pub enum DocxError {
    /// A filesystem or in-memory I/O operation failed.
    Io(io::Error),
    /// The input is not a readable ZIP archive.
    InvalidZip(String),
    /// A required package relationship or XML part is malformed.
    InvalidPackage { part: String, reason: String },
    /// An OOXML XML part is malformed.
    InvalidXml { part: String, reason: String },
    /// The package does not declare an internal main-document relationship.
    MissingMainDocumentRelationship,
    /// The main document has a content type outside this crate's scope.
    UnsupportedContentType(String),
    /// Flattening this WordprocessingML element would lose content or meaning.
    UnsupportedStructure(String),
    /// Text cannot be represented safely in a WordprocessingML text run.
    InvalidText {
        paragraph: usize,
        run: usize,
        reason: String,
    },
    /// A new-file operation refused to replace an existing path.
    TargetExists(PathBuf),
    /// A destination has no usable file name.
    InvalidDestination(PathBuf),
}

impl fmt::Display for DocxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "I/O error: {error}"),
            Self::InvalidZip(reason) => write!(formatter, "invalid DOCX ZIP package: {reason}"),
            Self::InvalidPackage { part, reason } => {
                write!(formatter, "invalid OOXML package part {part}: {reason}")
            }
            Self::InvalidXml { part, reason } => {
                write!(formatter, "malformed XML in {part}: {reason}")
            }
            Self::MissingMainDocumentRelationship => write!(
                formatter,
                "the package has no internal officeDocument relationship in {ROOT_RELATIONSHIPS_PART}"
            ),
            Self::UnsupportedContentType(content_type) => write!(
                formatter,
                "the main document content type is unsupported: {content_type}"
            ),
            Self::UnsupportedStructure(element) => write!(
                formatter,
                "element <{element}> cannot be converted to the plain-text model without losing content"
            ),
            Self::InvalidText {
                paragraph,
                run,
                reason,
            } => write!(
                formatter,
                "text in paragraph {paragraph}, run {run} cannot be stored safely: {reason}"
            ),
            Self::TargetExists(path) => write!(
                formatter,
                "refusing to overwrite existing file {}; use a new path",
                path.display()
            ),
            Self::InvalidDestination(path) => {
                write!(
                    formatter,
                    "destination has no file name: {}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for DocxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for DocxError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Imports a plain-text DOCX from any seekable reader.
///
/// Only the content-types declaration, root relationships, and main document
/// XML are opened. Media and other package parts remain compressed and are not
/// read into memory.
pub fn import_docx<R: Read + Seek>(reader: R) -> Result<ImportedDocx, DocxError> {
    Ok(ImportedDocx {
        document: read_package(reader)?,
        source_path: None,
    })
}

/// Imports a plain-text DOCX from a file without opening it for writing.
pub fn import_docx_file(path: impl AsRef<Path>) -> Result<ImportedDocx, DocxError> {
    let path = path.as_ref();
    let file = File::open(path)?;
    Ok(ImportedDocx {
        document: read_package(file)?,
        source_path: Some(path.to_path_buf()),
    })
}

/// Writes a new plain-text DOCX to a seekable writer.
///
/// This serializer creates a new minimal package from the model. It is not a
/// round-trip editor for an existing package, preserving neither formatting nor
/// package-level parts. Unsupported imported structures are rejected during
/// import before this function is reached.
pub fn write_new_docx<W: Write + Seek>(document: &Document, writer: W) -> Result<(), DocxError> {
    validate_text(document)?;
    let content_types = serialize_content_types()?;
    let relationships = serialize_root_relationships()?;
    let main_document = serialize_main_document(document)?;

    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let mut archive = ZipWriter::new(writer);
    write_zip_part(&mut archive, CONTENT_TYPES_PART, &content_types, options)?;
    write_zip_part(
        &mut archive,
        ROOT_RELATIONSHIPS_PART,
        &relationships,
        options,
    )?;
    write_zip_part(&mut archive, "word/document.xml", &main_document, options)?;
    archive
        .finish()
        .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
    Ok(())
}

/// Atomically writes a new plain-text DOCX without replacing an existing file.
///
/// A temporary file is written in the destination directory and linked to the
/// destination with create-new semantics. The source file of an import can
/// therefore never be overwritten by this API.
pub fn write_new_docx_file(
    document: &Document,
    destination: impl AsRef<Path>,
) -> Result<(), DocxError> {
    let destination = destination.as_ref();
    destination
        .file_name()
        .ok_or_else(|| DocxError::InvalidDestination(destination.to_path_buf()))?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    // NamedTempFile creates and owns a unique file. Its drop implementation
    // removes only that file, so a failed create cannot trigger an unrelated
    // path cleanup race.
    let mut temporary = NamedTempFile::new_in(parent)?;
    write_new_docx(document, temporary.as_file_mut())?;
    temporary.as_file_mut().sync_all()?;
    temporary.persist_noclobber(destination).map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            DocxError::TargetExists(destination.to_path_buf())
        } else {
            DocxError::Io(error.error)
        }
    })?;
    Ok(())
}

fn read_package<R: Read + Seek>(reader: R) -> Result<Document, DocxError> {
    let mut archive =
        ZipArchive::new(reader).map_err(|error| DocxError::InvalidZip(error.to_string()))?;
    let content_types_xml =
        read_zip_part(&mut archive, CONTENT_TYPES_PART, CONTENT_TYPES_MAX_BYTES)?;
    let relationships_xml = read_zip_part(
        &mut archive,
        ROOT_RELATIONSHIPS_PART,
        RELATIONSHIPS_MAX_BYTES,
    )?;

    let content_types = parse_content_types(&content_types_xml)?;
    let main_part_name = find_main_document_part(&relationships_xml)?;
    let content_type = content_types
        .content_type_for(&main_part_name)
        .ok_or_else(|| DocxError::InvalidPackage {
            part: CONTENT_TYPES_PART.to_owned(),
            reason: format!("no content type is declared for {main_part_name}"),
        })?;
    if content_type != MAIN_DOCUMENT_CONTENT_TYPE {
        return Err(DocxError::UnsupportedContentType(content_type.to_owned()));
    }

    let archive_name = main_part_name.strip_prefix('/').unwrap_or(&main_part_name);
    let main_document_xml = read_zip_part(&mut archive, archive_name, MAIN_DOCUMENT_MAX_BYTES)?;
    parse_main_document(&main_document_xml)
}

fn read_zip_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    maximum_bytes: u64,
) -> Result<Vec<u8>, DocxError> {
    let mut entry = archive.by_name(name).map_err(|error| match error {
        zip::result::ZipError::FileNotFound => DocxError::InvalidPackage {
            part: name.to_owned(),
            reason: "required part is missing".to_owned(),
        },
        other => DocxError::InvalidZip(other.to_string()),
    })?;
    if entry.size() > maximum_bytes {
        return Err(DocxError::InvalidPackage {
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
        return Err(DocxError::InvalidPackage {
            part: name.to_owned(),
            reason: format!("decompressed data exceeds the {maximum_bytes}-byte limit"),
        });
    }
    Ok(bytes)
}

#[derive(Debug, Default)]
struct ContentTypes {
    defaults: BTreeMap<String, String>,
    overrides: BTreeMap<String, String>,
}

impl ContentTypes {
    fn content_type_for(&self, part_name: &str) -> Option<&str> {
        if let Some(content_type) = self.overrides.get(part_name) {
            return Some(content_type);
        }
        let extension = part_name.rsplit_once('.').map(|(_, extension)| extension)?;
        self.defaults
            .get(&extension.to_ascii_lowercase())
            .map(String::as_str)
    }
}

fn parse_content_types(xml: &[u8]) -> Result<ContentTypes, DocxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut content_types = ContentTypes::default();
    let mut root_seen = false;
    let mut root_closed = false;

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(CONTENT_TYPES_PART, error))?
        {
            Event::Start(element) => {
                let qualified_name = element.name();
                let local_name = local_name(qualified_name.as_ref())?;
                if !root_seen {
                    if local_name != "Types" {
                        return Err(invalid_package(
                            CONTENT_TYPES_PART,
                            "the root element must be Types",
                        ));
                    }
                    root_seen = true;
                } else {
                    match local_name {
                        "Default" => {
                            let extension =
                                required_attribute(&element, b"Extension", CONTENT_TYPES_PART)?;
                            let content_type =
                                required_attribute(&element, b"ContentType", CONTENT_TYPES_PART)?;
                            content_types
                                .defaults
                                .insert(extension.to_ascii_lowercase(), content_type);
                        }
                        "Override" => {
                            let part_name =
                                required_attribute(&element, b"PartName", CONTENT_TYPES_PART)?;
                            let content_type =
                                required_attribute(&element, b"ContentType", CONTENT_TYPES_PART)?;
                            let part_name = normalize_part_name(&part_name)?;
                            content_types.overrides.insert(part_name, content_type);
                        }
                        other => {
                            return Err(invalid_package(
                                CONTENT_TYPES_PART,
                                format!("unexpected element Types/{other}"),
                            ));
                        }
                    }
                }
            }
            Event::Empty(element) => {
                let qualified_name = element.name();
                let local_name = local_name(qualified_name.as_ref())?;
                if !root_seen {
                    return Err(invalid_package(
                        CONTENT_TYPES_PART,
                        "the root Types element must not be empty",
                    ));
                }
                match local_name {
                    "Default" => {
                        let extension =
                            required_attribute(&element, b"Extension", CONTENT_TYPES_PART)?;
                        let content_type =
                            required_attribute(&element, b"ContentType", CONTENT_TYPES_PART)?;
                        content_types
                            .defaults
                            .insert(extension.to_ascii_lowercase(), content_type);
                    }
                    "Override" => {
                        let part_name =
                            required_attribute(&element, b"PartName", CONTENT_TYPES_PART)?;
                        let content_type =
                            required_attribute(&element, b"ContentType", CONTENT_TYPES_PART)?;
                        let part_name = normalize_part_name(&part_name)?;
                        content_types.overrides.insert(part_name, content_type);
                    }
                    other => {
                        return Err(invalid_package(
                            CONTENT_TYPES_PART,
                            format!("unexpected element Types/{other}"),
                        ));
                    }
                }
            }
            Event::End(_) => {
                if root_seen {
                    root_closed = true;
                }
            }
            Event::Text(text) => {
                let text = decode_text(&text, CONTENT_TYPES_PART)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(
                        CONTENT_TYPES_PART,
                        "unexpected text content",
                    ));
                }
            }
            Event::CData(cdata) => {
                if !cdata.iter().all(u8::is_ascii_whitespace) {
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
            Event::Decl(_) | Event::Comment(_) | Event::Eof => {}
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

fn find_main_document_part(relationships_xml: &[u8]) -> Result<String, DocxError> {
    validate_relationships_xml(relationships_xml)?;

    let mut reader = Reader::from_reader(Cursor::new(relationships_xml));
    let mut buffer = Vec::new();
    let mut root_seen = false;
    let mut main_targets = Vec::new();

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(ROOT_RELATIONSHIPS_PART, error))?
        {
            Event::Start(element) | Event::Empty(element) => {
                let qualified_name = element.name();
                let local_name = local_name(qualified_name.as_ref())?;
                if !root_seen {
                    if local_name != "Relationships" {
                        return Err(invalid_package(
                            ROOT_RELATIONSHIPS_PART,
                            "the root element must be Relationships",
                        ));
                    }
                    root_seen = true;
                } else {
                    if local_name != "Relationship" {
                        return Err(invalid_package(
                            ROOT_RELATIONSHIPS_PART,
                            format!("unexpected element Relationships/{local_name}"),
                        ));
                    }
                    let relationship_type =
                        required_attribute(&element, b"Type", ROOT_RELATIONSHIPS_PART)?;
                    if relationship_type != TRANSITIONAL_OFFICE_DOCUMENT_RELATIONSHIP
                        && relationship_type != STRICT_OFFICE_DOCUMENT_RELATIONSHIP
                    {
                        continue;
                    }
                    let target = required_attribute(&element, b"Target", ROOT_RELATIONSHIPS_PART)?;
                    if let Some(target_mode) =
                        optional_attribute(&element, b"TargetMode", ROOT_RELATIONSHIPS_PART)?
                    {
                        if target_mode.eq_ignore_ascii_case("External") {
                            return Err(DocxError::MissingMainDocumentRelationship);
                        }
                        if !target_mode.eq_ignore_ascii_case("Internal") {
                            return Err(invalid_package(
                                ROOT_RELATIONSHIPS_PART,
                                format!("invalid TargetMode {target_mode:?}"),
                            ));
                        }
                    }
                    main_targets.push(normalize_relationship_target(&target)?);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }

    match main_targets.as_slice() {
        [] => Err(DocxError::MissingMainDocumentRelationship),
        [target] => Ok(target.clone()),
        _ => Err(invalid_package(
            ROOT_RELATIONSHIPS_PART,
            "multiple officeDocument relationships are not supported",
        )),
    }
}

fn validate_relationships_xml(xml: &[u8]) -> Result<(), DocxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(ROOT_RELATIONSHIPS_PART, error))?
        {
            Event::Text(text) => {
                let text = decode_text(&text, ROOT_RELATIONSHIPS_PART)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(
                        ROOT_RELATIONSHIPS_PART,
                        "unexpected text content",
                    ));
                }
            }
            Event::CData(cdata) => {
                if !cdata.iter().all(u8::is_ascii_whitespace) {
                    return Err(invalid_package(
                        ROOT_RELATIONSHIPS_PART,
                        "unexpected text content",
                    ));
                }
            }
            Event::DocType(_) => {
                return Err(invalid_package(
                    ROOT_RELATIONSHIPS_PART,
                    "DOCTYPE declarations are not allowed",
                ));
            }
            Event::PI(_) => {
                return Err(invalid_package(
                    ROOT_RELATIONSHIPS_PART,
                    "processing instructions are not allowed",
                ));
            }
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElementContext {
    Document,
    Body,
    Paragraph,
    ParagraphProperties,
    Run,
    RunProperties,
    Text,
    SectionProperties,
    Ignored,
}

#[derive(Debug)]
struct MainDocumentParser {
    contexts: Vec<ElementContext>,
    namespaces: Vec<Vec<(String, String)>>,
    paragraph_runs: Option<Vec<TextRun>>,
    run_text: Option<String>,
    text_buffer: Option<String>,
    body_count: usize,
    body_closed: bool,
    document_closed: bool,
}

impl MainDocumentParser {
    fn new() -> Self {
        Self {
            contexts: Vec::new(),
            namespaces: Vec::new(),
            paragraph_runs: None,
            run_text: None,
            text_buffer: None,
            body_count: 0,
            body_closed: false,
            document_closed: false,
        }
    }
}

fn parse_main_document(xml: &[u8]) -> Result<Document, DocxError> {
    let part = "word/document.xml";
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut parser = MainDocumentParser::new();
    let mut document = Document::new();
    let mut root_seen = false;

    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(part, error))?
        {
            Event::Start(element) => {
                let context = begin_element(&element, &mut parser, root_seen)?;
                parser.contexts.push(context);
                if matches!(context, ElementContext::Document) {
                    root_seen = true;
                }
            }
            Event::Empty(element) => {
                // An empty element never becomes the parent of a later event.
                // Keep only the namespace scope long enough to resolve it.
                let context = begin_element(&element, &mut parser, root_seen)?;
                if matches!(context, ElementContext::Document) {
                    root_seen = true;
                }
                finish_element(context, &mut parser, &mut document)?;
                pop_namespaces(&mut parser);
            }
            Event::End(_) => {
                let context = parser
                    .contexts
                    .pop()
                    .ok_or_else(|| invalid_package(part, "unexpected closing element"))?;
                finish_element(context, &mut parser, &mut document)?;
                pop_namespaces(&mut parser);
            }
            Event::Text(text) => {
                let decoded = decode_text(&text, part)?;
                match parser.contexts.last().copied() {
                    Some(ElementContext::Text) => {
                        parser
                            .text_buffer
                            .as_mut()
                            .ok_or_else(|| invalid_package(part, "text buffer is missing"))?
                            .push_str(&decoded);
                    }
                    _ if decoded.chars().all(char::is_whitespace) => {}
                    _ => {
                        return Err(invalid_package(
                            part,
                            "non-whitespace text appears outside a w:t element",
                        ));
                    }
                }
            }
            Event::CData(cdata) => {
                let decoded = cdata.decode().map_err(|error| DocxError::InvalidXml {
                    part: part.to_owned(),
                    reason: error.to_string(),
                })?;
                match parser.contexts.last().copied() {
                    Some(ElementContext::Text) => {
                        parser
                            .text_buffer
                            .as_mut()
                            .ok_or_else(|| invalid_package(part, "text buffer is missing"))?
                            .push_str(decoded.as_ref());
                    }
                    _ if decoded.chars().all(char::is_whitespace) => {}
                    _ => {
                        return Err(invalid_package(part, "CDATA appears outside a w:t element"));
                    }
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

    if !parser.contexts.is_empty() {
        return Err(invalid_package(part, "the document XML is incomplete"));
    }
    if !root_seen || !parser.document_closed {
        return Err(invalid_package(
            part,
            "the w:document root is missing or incomplete",
        ));
    }
    if parser.body_count != 1 || !parser.body_closed {
        return Err(invalid_package(
            part,
            "exactly one complete w:body is required",
        ));
    }
    Ok(document)
}

fn begin_element(
    element: &BytesStart<'_>,
    parser: &mut MainDocumentParser,
    root_seen: bool,
) -> Result<ElementContext, DocxError> {
    let part = "word/document.xml";
    let qualified_name = element.name();
    let (prefix, local_name) = split_qualified_name(qualified_name.as_ref())?;
    let declarations = namespace_declarations(element, part)?;
    parser.namespaces.push(declarations);
    let namespace = resolve_namespace(prefix, &parser.namespaces);
    let parent = parser.contexts.last().copied();

    let context = match parent {
        None => {
            if root_seen || local_name != "document" || !is_word_namespace(namespace) {
                return Err(invalid_package(
                    part,
                    "the root must be w:document in the WordprocessingML namespace",
                ));
            }
            ElementContext::Document
        }
        Some(ElementContext::Document) => {
            if local_name != "body" || !is_word_namespace(namespace) {
                return Err(invalid_package(part, "w:document must contain w:body"));
            }
            parser.body_count += 1;
            if parser.body_count != 1 {
                return Err(invalid_package(part, "w:body must appear exactly once"));
            }
            ElementContext::Body
        }
        Some(ElementContext::Body) => match local_name {
            "p" if is_word_namespace(namespace) => {
                if parser.paragraph_runs.is_some() {
                    return Err(invalid_package(part, "nested w:p elements are invalid"));
                }
                parser.paragraph_runs = Some(Vec::new());
                ElementContext::Paragraph
            }
            "sectPr" if is_word_namespace(namespace) => ElementContext::SectionProperties,
            "bookmarkStart" | "bookmarkEnd" | "proofErr" if is_word_namespace(namespace) => {
                ElementContext::Ignored
            }
            other => return Err(unsupported_word_element(other, namespace)),
        },
        Some(ElementContext::Paragraph) => match local_name {
            "pPr" if is_word_namespace(namespace) => ElementContext::ParagraphProperties,
            "r" if is_word_namespace(namespace) => {
                if parser.run_text.is_some() {
                    return Err(invalid_package(part, "nested w:r elements are invalid"));
                }
                parser.run_text = Some(String::new());
                ElementContext::Run
            }
            "bookmarkStart" | "bookmarkEnd" | "proofErr" if is_word_namespace(namespace) => {
                ElementContext::Ignored
            }
            other => return Err(unsupported_word_element(other, namespace)),
        },
        Some(ElementContext::ParagraphProperties)
        | Some(ElementContext::RunProperties)
        | Some(ElementContext::SectionProperties)
        | Some(ElementContext::Ignored) => ElementContext::Ignored,
        Some(ElementContext::Run) => match local_name {
            "rPr" if is_word_namespace(namespace) => ElementContext::RunProperties,
            "t" if is_word_namespace(namespace) => {
                if parser.text_buffer.is_some() {
                    return Err(invalid_package(part, "nested w:t elements are invalid"));
                }
                parser.text_buffer = Some(String::new());
                ElementContext::Text
            }
            "lastRenderedPageBreak" | "bookmarkStart" | "bookmarkEnd" | "proofErr"
                if is_word_namespace(namespace) =>
            {
                ElementContext::Ignored
            }
            other => return Err(unsupported_word_element(other, namespace)),
        },
        Some(ElementContext::Text) => {
            return Err(unsupported_word_element(local_name, namespace));
        }
    };
    Ok(context)
}

fn finish_element(
    context: ElementContext,
    parser: &mut MainDocumentParser,
    document: &mut Document,
) -> Result<(), DocxError> {
    let part = "word/document.xml";
    match context {
        ElementContext::Text => {
            let text = parser
                .text_buffer
                .take()
                .ok_or_else(|| invalid_package(part, "text buffer is missing"))?;
            parser
                .run_text
                .as_mut()
                .ok_or_else(|| invalid_package(part, "w:t appears outside w:r"))?
                .push_str(&text);
        }
        ElementContext::Run => {
            let run_text = parser
                .run_text
                .take()
                .ok_or_else(|| invalid_package(part, "run text buffer is missing"))?;
            parser
                .paragraph_runs
                .as_mut()
                .ok_or_else(|| invalid_package(part, "w:r appears outside w:p"))?
                .push(TextRun::new(run_text));
        }
        ElementContext::Paragraph => {
            if parser.run_text.is_some() {
                return Err(invalid_package(part, "w:p closed while w:r was open"));
            }
            let runs = parser
                .paragraph_runs
                .take()
                .ok_or_else(|| invalid_package(part, "paragraph state is missing"))?;
            document.push_paragraph(Paragraph::from_runs(runs));
        }
        ElementContext::Body => {
            parser.body_closed = true;
        }
        ElementContext::Document => {
            parser.document_closed = true;
        }
        ElementContext::ParagraphProperties
        | ElementContext::RunProperties
        | ElementContext::SectionProperties
        | ElementContext::Ignored => {}
    }
    Ok(())
}

fn pop_namespaces(parser: &mut MainDocumentParser) {
    parser.namespaces.pop();
}

fn namespace_declarations(
    element: &BytesStart<'_>,
    part: &str,
) -> Result<Vec<(String, String)>, DocxError> {
    let mut declarations = Vec::new();
    for attribute in element.attributes().with_checks(true) {
        let attribute = attribute.map_err(|error| DocxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })?;
        let key =
            std::str::from_utf8(attribute.key.as_ref()).map_err(|error| DocxError::InvalidXml {
                part: part.to_owned(),
                reason: error.to_string(),
            })?;
        let prefix = if key == "xmlns" {
            Some("")
        } else {
            key.strip_prefix("xmlns:")
        };
        if let Some(prefix) = prefix {
            let value = attribute
                .unescape_value()
                .map_err(|error| DocxError::InvalidXml {
                    part: part.to_owned(),
                    reason: error.to_string(),
                })?
                .into_owned();
            declarations.push((prefix.to_owned(), value));
        }
    }
    Ok(declarations)
}

fn resolve_namespace<'a>(prefix: &str, scopes: &'a [Vec<(String, String)>]) -> Option<&'a str> {
    for scope in scopes.iter().rev() {
        for (declared_prefix, namespace) in scope.iter().rev() {
            if declared_prefix == prefix {
                return Some(namespace.as_str());
            }
        }
    }
    None
}

fn is_word_namespace(namespace: Option<&str>) -> bool {
    matches!(
        namespace,
        Some(TRANSITIONAL_WORD_NAMESPACE | STRICT_WORD_NAMESPACE)
    )
}

fn unsupported_word_element(local_name: &str, namespace: Option<&str>) -> DocxError {
    if is_word_namespace(namespace) {
        DocxError::UnsupportedStructure(format!("w:{local_name}"))
    } else {
        DocxError::UnsupportedStructure(format!(
            "{{{}}} {local_name}",
            namespace.unwrap_or("(no namespace)")
        ))
    }
}

fn serialize_content_types() -> Result<Vec<u8>, DocxError> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    write_declaration(&mut writer)?;
    let mut root = BytesStart::new("Types");
    root.push_attribute((
        "xmlns",
        "http://schemas.openxmlformats.org/package/2006/content-types",
    ));
    writer
        .write_event(Event::Start(root))
        .map_err(DocxError::Io)?;
    let mut relationships_default = BytesStart::new("Default");
    relationships_default.push_attribute(("Extension", "rels"));
    relationships_default.push_attribute((
        "ContentType",
        "application/vnd.openxmlformats-package.relationships+xml",
    ));
    writer
        .write_event(Event::Empty(relationships_default))
        .map_err(DocxError::Io)?;
    let mut xml_default = BytesStart::new("Default");
    xml_default.push_attribute(("Extension", "xml"));
    xml_default.push_attribute(("ContentType", "application/xml"));
    writer
        .write_event(Event::Empty(xml_default))
        .map_err(DocxError::Io)?;
    let mut document_override = BytesStart::new("Override");
    document_override.push_attribute(("PartName", "/word/document.xml"));
    document_override.push_attribute(("ContentType", MAIN_DOCUMENT_CONTENT_TYPE));
    writer
        .write_event(Event::Empty(document_override))
        .map_err(DocxError::Io)?;
    writer
        .write_event(Event::End(BytesStart::new("Types").to_end()))
        .map_err(DocxError::Io)?;
    into_xml_bytes(writer)
}

fn serialize_root_relationships() -> Result<Vec<u8>, DocxError> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    write_declaration(&mut writer)?;
    let mut root = BytesStart::new("Relationships");
    root.push_attribute((
        "xmlns",
        "http://schemas.openxmlformats.org/package/2006/relationships",
    ));
    writer
        .write_event(Event::Start(root))
        .map_err(DocxError::Io)?;
    let mut relationship = BytesStart::new("Relationship");
    relationship.push_attribute(("Id", "rId1"));
    relationship.push_attribute(("Type", TRANSITIONAL_OFFICE_DOCUMENT_RELATIONSHIP));
    relationship.push_attribute(("Target", "word/document.xml"));
    writer
        .write_event(Event::Empty(relationship))
        .map_err(DocxError::Io)?;
    writer
        .write_event(Event::End(BytesStart::new("Relationships").to_end()))
        .map_err(DocxError::Io)?;
    into_xml_bytes(writer)
}

fn serialize_main_document(document: &Document) -> Result<Vec<u8>, DocxError> {
    let mut writer = Writer::new(Cursor::new(Vec::new()));
    write_declaration(&mut writer)?;
    let mut root = BytesStart::new("w:document");
    root.push_attribute(("xmlns:w", TRANSITIONAL_WORD_NAMESPACE));
    writer
        .write_event(Event::Start(root))
        .map_err(DocxError::Io)?;
    let body = BytesStart::new("w:body");
    writer
        .write_event(Event::Start(body))
        .map_err(DocxError::Io)?;

    for paragraph in document.paragraphs() {
        let paragraph_start = BytesStart::new("w:p");
        writer
            .write_event(Event::Start(paragraph_start))
            .map_err(DocxError::Io)?;
        for run in paragraph.runs() {
            let run_start = BytesStart::new("w:r");
            writer
                .write_event(Event::Start(run_start))
                .map_err(DocxError::Io)?;
            let mut text_start = BytesStart::new("w:t");
            text_start.push_attribute(("xml:space", "preserve"));
            writer
                .write_event(Event::Start(text_start))
                .map_err(DocxError::Io)?;
            writer
                .write_event(Event::Text(BytesText::new(run.text())))
                .map_err(DocxError::Io)?;
            writer
                .write_event(Event::End(BytesStart::new("w:t").to_end()))
                .map_err(DocxError::Io)?;
            writer
                .write_event(Event::End(BytesStart::new("w:r").to_end()))
                .map_err(DocxError::Io)?;
        }
        writer
            .write_event(Event::End(BytesStart::new("w:p").to_end()))
            .map_err(DocxError::Io)?;
    }

    writer
        .write_event(Event::Empty(BytesStart::new("w:sectPr")))
        .map_err(DocxError::Io)?;
    writer
        .write_event(Event::End(BytesStart::new("w:body").to_end()))
        .map_err(DocxError::Io)?;
    writer
        .write_event(Event::End(BytesStart::new("w:document").to_end()))
        .map_err(DocxError::Io)?;
    into_xml_bytes(writer)
}

fn write_declaration(writer: &mut Writer<Cursor<Vec<u8>>>) -> Result<(), DocxError> {
    writer
        .write_event(Event::Decl(BytesDecl::new(
            "1.0",
            Some("UTF-8"),
            Some("yes"),
        )))
        .map_err(DocxError::Io)
}

fn into_xml_bytes(writer: Writer<Cursor<Vec<u8>>>) -> Result<Vec<u8>, DocxError> {
    Ok(writer.into_inner().into_inner())
}

fn write_zip_part<W: Write + Seek>(
    archive: &mut ZipWriter<W>,
    name: &str,
    contents: &[u8],
    options: SimpleFileOptions,
) -> Result<(), DocxError> {
    archive
        .start_file(name, options)
        .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
    archive.write_all(contents)?;
    Ok(())
}

fn validate_text(document: &Document) -> Result<(), DocxError> {
    for (paragraph_index, paragraph) in document.paragraphs().iter().enumerate() {
        for (run_index, run) in paragraph.runs().iter().enumerate() {
            for character in run.text().chars() {
                let reason = if character == '\r' || character == '\n' {
                    Some("line breaks must be represented as paragraphs in the current model")
                } else if !is_valid_xml_character(character) {
                    Some("the text contains a character that XML 1.0 cannot represent")
                } else {
                    None
                };
                if let Some(reason) = reason {
                    return Err(DocxError::InvalidText {
                        paragraph: paragraph_index,
                        run: run_index,
                        reason: reason.to_owned(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn is_valid_xml_character(character: char) -> bool {
    matches!(
        character,
        '\u{9}'
            | '\u{A}'
            | '\u{D}'
            | '\u{20}'..='\u{D7FF}'
            | '\u{E000}'..='\u{FFFD}'
            | '\u{10000}'..='\u{10FFFF}'
    )
}

fn normalize_part_name(raw: &str) -> Result<String, DocxError> {
    let normalized = normalize_uri_path(raw, CONTENT_TYPES_PART)?;
    Ok(format!("/{normalized}"))
}

fn normalize_relationship_target(raw: &str) -> Result<String, DocxError> {
    if raw.contains('?') || raw.contains('#') {
        return Err(invalid_package(
            ROOT_RELATIONSHIPS_PART,
            format!("main document Target contains a query or fragment: {raw:?}"),
        ));
    }
    let normalized = normalize_uri_path(raw, ROOT_RELATIONSHIPS_PART)?;
    Ok(format!("/{normalized}"))
}

fn normalize_uri_path(raw: &str, part: &str) -> Result<String, DocxError> {
    let path = raw.trim_start_matches('/');
    if path.is_empty() || raw.contains('\\') {
        return Err(invalid_package(
            part,
            format!("invalid internal URI {raw:?}"),
        ));
    }
    let mut segments = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => continue,
            ".." => {
                return Err(invalid_package(
                    part,
                    format!("parent traversal is not allowed in {raw:?}"),
                ));
            }
            segment => segments.push(segment),
        }
    }
    if segments.is_empty() {
        return Err(invalid_package(
            part,
            format!("invalid internal URI {raw:?}"),
        ));
    }
    Ok(segments.join("/"))
}

fn required_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
) -> Result<String, DocxError> {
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

fn optional_attribute(
    element: &BytesStart<'_>,
    name: &[u8],
    part: &str,
) -> Result<Option<String>, DocxError> {
    for attribute in element.attributes().with_checks(true) {
        let attribute = attribute.map_err(|error| DocxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })?;
        if attribute.key.as_ref() == name {
            return attribute
                .unescape_value()
                .map(|value| Some(value.into_owned()))
                .map_err(|error| DocxError::InvalidXml {
                    part: part.to_owned(),
                    reason: error.to_string(),
                });
        }
    }
    Ok(None)
}

fn split_qualified_name(qualified_name: &[u8]) -> Result<(&str, &str), DocxError> {
    let qualified_name =
        std::str::from_utf8(qualified_name).map_err(|error| DocxError::InvalidXml {
            part: "word/document.xml".to_owned(),
            reason: error.to_string(),
        })?;
    Ok(qualified_name
        .split_once(':')
        .map_or(("", qualified_name), |(prefix, local)| (prefix, local)))
}

fn local_name(qualified_name: &[u8]) -> Result<&str, DocxError> {
    split_qualified_name(qualified_name)
        .map(|(_, local_name)| local_name)
        .map_err(|_| invalid_package(CONTENT_TYPES_PART, "XML name is not UTF-8"))
}

fn decode_text(text: &BytesText<'_>, part: &str) -> Result<String, DocxError> {
    let decoded = text.unescape().map_err(|error| DocxError::InvalidXml {
        part: part.to_owned(),
        reason: error.to_string(),
    })?;
    Ok(decoded.into_owned())
}

fn xml_error(part: &str, error: quick_xml::Error) -> DocxError {
    DocxError::InvalidXml {
        part: part.to_owned(),
        reason: error.to_string(),
    }
}

fn invalid_package(part: &str, reason: impl Into<String>) -> DocxError {
    DocxError::InvalidPackage {
        part: part.to_owned(),
        reason: reason.into(),
    }
}
