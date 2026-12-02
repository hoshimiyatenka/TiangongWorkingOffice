// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! DOCX package import and new-document export.

use quick_xml::events::{BytesDecl, BytesRef, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::capability::{Capability, CapabilityId, CapabilityState, normalize};
use crate::document::{Document, Paragraph, next_import_id};
use crate::fidelity::{
    FaithfulSource, FidelityWarning, HeaderFooterReference, InlineCoexistence, NoteCoexistence,
    NoteKind, NoteReferences, ParagraphTemplate, RenderedPart, SourcePart, parse_faithful_comments,
    parse_faithful_document, parse_faithful_header_footer, parse_faithful_notes,
    scan_comment_references, scan_note_references,
};

const CONTENT_TYPES_PART: &str = "[Content_Types].xml";
const ROOT_RELATIONSHIPS_PART: &str = "_rels/.rels";
const MAIN_DOCUMENT_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const HEADER_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
const FOOTER_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml";
const FOOTNOTES_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml";
const ENDNOTES_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml";
const COMMENTS_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
const TRANSITIONAL_OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const STRICT_OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
const TRANSITIONAL_HEADER_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const STRICT_HEADER_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/header";
const TRANSITIONAL_FOOTER_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";
const STRICT_FOOTER_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/footer";
const TRANSITIONAL_FOOTNOTES_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes";
const STRICT_FOOTNOTES_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/footnotes";
const TRANSITIONAL_ENDNOTES_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes";
const STRICT_ENDNOTES_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/endnotes";
const TRANSITIONAL_COMMENTS_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
const STRICT_COMMENTS_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/comments";
pub(crate) const TRANSITIONAL_WORD_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub(crate) const STRICT_WORD_NAMESPACE: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
pub(crate) const TRANSITIONAL_RELATIONSHIPS_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const STRICT_RELATIONSHIPS_NAMESPACE: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships";
const CONTENT_TYPES_MAX_BYTES: u64 = 1024 * 1024;
const RELATIONSHIPS_MAX_BYTES: u64 = 1024 * 1024;
const MAIN_DOCUMENT_MAX_BYTES: u64 = 64 * 1024 * 1024;
const HEADER_FOOTER_MAX_BYTES: u64 = 16 * 1024 * 1024;
const NOTES_MAX_BYTES: u64 = 16 * 1024 * 1024;
const COMMENTS_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum number of ZIP entries a package may contain.
///
/// An ordinary Word package has a few dozen parts. 4096 leaves room for large
/// documents with many media and header/footer/note parts while keeping the
/// per-entry work of an import bounded.
const MAX_ZIP_ENTRIES: usize = 4096;
/// Maximum sum of the uncompressed sizes the ZIP central directory declares.
///
/// A DOCX package is mostly XML plus already-compressed media, so 512 MiB of
/// declared payload is far above any real document that the importer could
/// handle in memory, and low enough that a "many parts, each plausible" archive
/// cannot force out-of-memory before the per-part caps would apply. The cap
/// covers the whole package, not only the parts this crate reads, because the
/// complete package is retained as the fidelity snapshot.
const MAX_DECLARED_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum declared-to-compressed size ratio of one ZIP entry.
///
/// XML text compresses at roughly 5:1 to 350:1, and a single-character payload
/// reaches the DEFLATE maximum of about 1032:1. A ratio above 1000:1 therefore
/// only describes a bomb. Entries at or below
/// [`COMPRESSION_RATIO_MIN_BYTES`] are exempt, because a small part may
/// legitimately compress very well.
const MAX_ENTRY_COMPRESSION_RATIO: u64 = 1000;
/// Declared entry size below which the compression-ratio check does not apply.
const COMPRESSION_RATIO_MIN_BYTES: u64 = 1024 * 1024;
/// Maximum size of the package bytes handed to the importer.
///
/// The whole package is buffered and retained, so the same 512 MiB budget as
/// [`MAX_DECLARED_PACKAGE_BYTES`] bounds the compressed file as well.
const MAX_PACKAGE_BYTES: u64 = 512 * 1024 * 1024;
/// Maximum number of attributes accepted on one XML element.
///
/// `quick-xml` checks a start tag for duplicate attribute names with a linear
/// scan per attribute, so an element with N attributes costs O(N^2) comparisons
/// (RUSTSEC-2026-0194). A real WordprocessingML element carries fewer than 20
/// attributes, and 1024 keeps the worst case at about half a million byte
/// comparisons, so a crafted part cannot pin a CPU core.
pub(crate) const MAX_XML_ATTRIBUTES: usize = 1024;
/// How often a unique temporary file name is tried before giving up.
const TEMPORARY_FILE_ATTEMPTS: u32 = 64;

/// Distinguishes temporary files created by this process. It is combined with
/// the process id and wall-clock nanoseconds, and every file is created with
/// create-new semantics, so neither a second process nor a leftover file can
/// share a name.
static TEMPORARY_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Serializes the replace step inside one process. The step is only a few
/// renames long; it is locked so two writers in the same process cannot
/// interleave the backup dance over the same destination. Writers in different
/// processes are not coordinated, and the last one to finish wins.
static REPLACE_LOCK: Mutex<()> = Mutex::new(());

/// Which of the three headers or footers of a section a part provides.
///
/// A section names its parts through `w:sectPr/w:headerReference` and
/// `w:sectPr/w:footerReference`; the `w:type` attribute is what distinguishes
/// the default, first-page and odd/even part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HeaderFooterKind {
    /// The header or footer of pages without a special setting
    /// (`w:type="default"`).
    Default,
    /// The first-page header or footer (`w:type="first"`).
    First,
    /// The odd/even header or footer (`w:type="even"`).
    Even,
}

impl HeaderFooterKind {
    /// Maps a `w:type` attribute value to its kind. An absent or unrecognized
    /// value is treated as [`HeaderFooterKind::Default`].
    pub(crate) fn from_reference_type(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("first") {
            Self::First
        } else if raw.eq_ignore_ascii_case("even") {
            Self::Even
        } else {
            Self::Default
        }
    }
}

/// Where one model paragraph lives in the imported package.
///
/// The values line up with [`ImportedDocx::document`] paragraph order: body
/// paragraphs come first, then the paragraphs of every imported header part in
/// reference order, then the paragraphs of every imported footer part, then the
/// paragraphs of the imported footnotes part, then those of the imported
/// endnotes part and finally those of the imported comments part. `part` is the
/// package part name exactly as it is stored in the ZIP archive, for example
/// `word/header1.xml`, `word/footnotes.xml` or `word/comments.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParagraphLocation {
    /// A paragraph of the main document body.
    Body,
    /// A paragraph of a header part.
    Header {
        /// Package part name, for example `word/header1.xml`.
        part: String,
        /// Which header of the section the part provides.
        kind: HeaderFooterKind,
    },
    /// A paragraph of a footer part.
    Footer {
        /// Package part name, for example `word/footer1.xml`.
        part: String,
        /// Which footer of the section the part provides.
        kind: HeaderFooterKind,
    },
    /// A paragraph of a normal footnote.
    Footnote {
        /// Package part name, for example `word/footnotes.xml`.
        part: String,
        /// The `w:id` of the `w:footnote` element the paragraph belongs to,
        /// exactly as it is stored in the part, for example `1`.
        id: String,
    },
    /// A paragraph of a normal endnote.
    Endnote {
        /// Package part name, for example `word/endnotes.xml`.
        part: String,
        /// The `w:id` of the `w:endnote` element the paragraph belongs to,
        /// exactly as it is stored in the part, for example `2`.
        id: String,
    },
    /// A paragraph of a comment.
    Comment {
        /// Package part name, for example `word/comments.xml`.
        part: String,
        /// The `w:id` of the `w:comment` element the paragraph belongs to,
        /// exactly as it is stored in the part, for example `0`.
        id: String,
    },
}

/// The role one parsed XML part plays in the editable model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartRole {
    /// The main document part (body paragraphs).
    Main,
    /// A header part with the given kind.
    Header(HeaderFooterKind),
    /// A footer part with the given kind.
    Footer(HeaderFooterKind),
    /// A `w:footnotes` part (footnote paragraphs).
    Footnote,
    /// A `w:endnotes` part (endnote paragraphs).
    Endnote,
    /// A `w:comments` part (comment paragraphs).
    Comment,
}

/// An imported DOCX and the original package it came from.
///
/// The editable model contains ordinary body paragraphs and, since workflow G
/// tranche 3, the paragraphs inside table cells (one model paragraph per cell
/// paragraph, in document order). Since tranche 4 it also contains the
/// paragraphs of every header and footer part that `w:sectPr` references and
/// that resolves to a part of the package, appended after the body in part
/// order. Since tranche 5 it contains the note paragraphs of the referenced
/// footnotes and endnotes parts as well, appended after the header and footer
/// paragraphs; [`ImportedDocx::paragraph_locations`] tells callers which
/// paragraphs those are. Since tranche 6 it contains the paragraphs of the
/// referenced comments part, appended after the note paragraphs. The original
/// package bytes and the mapping from each editable paragraph back to the XML
/// part it came from are retained so [`ImportedDocx::write_fidelity_copy`] can
/// rewrite only changed text and copy everything else, including all table,
/// header, footer, note and comment markup, verbatim.
///
/// The package is a snapshot held in memory, so a fidelity copy can be written
/// over the path the document was imported from without reading the file again.
/// See [`ImportedDocx::write_fidelity_copy_file`] for the file strategy.
#[derive(Debug, Clone)]
pub struct ImportedDocx {
    document: Document,
    source_path: Option<PathBuf>,
    faithful: FaithfulSource,
    locations: Vec<ParagraphLocation>,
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

    /// Returns the location of every model paragraph, in model order.
    ///
    /// The slice is aligned with [`ImportedDocx::document`] paragraphs, so
    /// `paragraph_locations()[i]` describes `document().paragraphs()[i]`. Body
    /// paragraphs are [`ParagraphLocation::Body`]; every imported header or
    /// footer paragraph names its part and header/footer kind, and every
    /// imported note or comment paragraph names its part and the `w:id` of the
    /// note or comment it belongs to. A header or footer part that is referenced
    /// by several sections appears once, at the position of its first reference.
    #[must_use]
    pub fn paragraph_locations(&self) -> &[ParagraphLocation] {
        &self.locations
    }

    /// Returns the source path when this value came from [`import_docx_file`].
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    /// Replaces the editable model, for example with the result of [`Editor`].
    ///
    /// The model must keep the imported paragraph identities and order, which
    /// [`ImportedDocx::write_fidelity_copy`] validates before writing. A
    /// document rebuilt from scratch cannot be written back faithfully.
    ///
    /// [`Editor`]: crate::Editor
    pub fn replace_document(&mut self, document: Document) {
        self.document = document;
    }

    /// Returns regions that are preserved verbatim but cannot be edited.
    ///
    /// Tables and drawings are expected to be preserved; fields, tracked
    /// revisions, equations and other inline structures are listed here so the
    /// caller can tell the user why those paragraphs are read-only. Note and
    /// comment references are listed only when their part could not be imported;
    /// otherwise they are preserved markers inside editable paragraphs.
    #[must_use]
    pub fn warnings(&self) -> &[FidelityWarning] {
        self.faithful.warnings()
    }

    /// Returns the effective editable-scope capabilities of this import.
    ///
    /// The three base structures (plain body paragraphs, character styles and
    /// paragraph styles) are always present as [`CapabilityState::Editable`].
    /// Every optional structure that the package contains — hyperlinks,
    /// bookmarks, simple lists, tables, header or footer text, footnotes or
    /// endnotes, comments, tracked revisions, fields, drawings and equations —
    /// is reported once with its state and edit rule. Hyperlink text,
    /// bookmark-adjacent text, simple list text, table cell paragraph text,
    /// header/footer paragraph text, note paragraph text and comment paragraph
    /// text are `Editable`; the remaining optional structures are preserved
    /// read-only or unsupported.
    /// Header and footer text is only `Editable` when at least one referenced
    /// part was imported; a package that merely contains header/footer parts, or
    /// whose references do not resolve, reports `PreservedReadOnly` and explains
    /// why in a warning. Footnotes and endnotes follow the same rule: they are
    /// `Editable` only when at least one referenced notes part was imported, and
    /// otherwise stay `Unsupported`, which keeps their references out of the
    /// editable model as before. Comments are `Editable` only when the comments
    /// part the main document references was imported; otherwise they stay
    /// `PreservedReadOnly`, a warning explains why and a paragraph with a
    /// comment reference stays out of the editable model.
    /// The list is ordered by [`CapabilityId`], so the same package always
    /// produces the same sequence.
    ///
    /// Capabilities are an additive structured view; [`ImportedDocx::warnings`]
    /// keeps reporting the same paragraphs that are preserved unchanged.
    ///
    /// [`CapabilityState::Editable`]: crate::CapabilityState::Editable
    /// [`CapabilityId`]: crate::CapabilityId
    #[must_use]
    pub fn capabilities(&self) -> &[Capability] {
        self.faithful.capabilities()
    }

    /// Returns the capability entry for one structure, if the package contains
    /// it.
    ///
    /// The three base structures are always reported; optional structures
    /// return `None` when they are absent from the package.
    #[must_use]
    pub fn capability(&self, id: CapabilityId) -> Option<&Capability> {
        self.faithful
            .capabilities()
            .iter()
            .find(|capability| capability.id() == id)
    }

    /// Consumes the import and returns its model.
    #[must_use]
    pub fn into_document(self) -> Document {
        self.document
    }

    /// Writes the current model as a newly created plain-text DOCX.
    ///
    /// This ignores the original package entirely. Use
    /// [`ImportedDocx::write_fidelity_copy`] to keep the original layout.
    /// Only body paragraphs are written: paragraphs imported from header, footer,
    /// note and comment parts are not part of the new minimal package's body,
    /// because the minimal writer creates none of those parts. The destination
    /// is replaced atomically, so passing the import's source file replaces it
    /// with the plain-text package.
    pub fn write_as_new_docx(&self, destination: impl AsRef<Path>) -> Result<(), DocxError> {
        write_new_docx_file(&self.body_document(), destination)
    }

    /// Returns the model paragraphs that belong to the main document body.
    ///
    /// Paragraphs appended after import have no location metadata yet; they are
    /// body paragraphs, so they are kept. Imported header, footer, note and
    /// comment paragraphs are skipped.
    fn body_document(&self) -> Document {
        let mut document = Document::new();
        for (index, paragraph) in self.document.paragraphs().iter().enumerate() {
            let is_body = self
                .locations
                .get(index)
                .is_none_or(|location| matches!(location, ParagraphLocation::Body));
            if is_body {
                document.push_paragraph(paragraph.clone());
            }
        }
        document
    }

    /// Writes a fidelity copy to a seekable writer.
    ///
    /// The original package's parts are copied verbatim except for text nodes
    /// that changed in the editable model. Each paragraph must still be the
    /// paragraph imported at that position. Changed text is split into
    /// independent ranges, so untouched text between two edits keeps its run
    /// formatting. Structural edits are rejected.
    ///
    /// The main document and every imported header, footer, notes and comments
    /// part are rewritten independently: a part whose paragraphs did not change
    /// is raw-copied and stays byte-identical, including its UTF-8 BOM. Content
    /// types and relationship parts are never rewritten.
    ///
    /// This is also where [`ImportedDocx::capabilities`] gates the write: a
    /// structure reported as preserved read-only or unsupported never reaches
    /// the model, so it is copied byte-for-byte, and any edit that would need it
    /// fails with [`DocxError::UnsupportedFidelityEdit`] instead of rewriting
    /// the original XML.
    pub fn write_fidelity_copy<W: Write + Seek>(&self, writer: W) -> Result<(), DocxError> {
        let rendered = self.faithful.render_parts(&self.document)?;
        write_faithful_package(&self.faithful, &rendered, writer)
    }

    /// Writes a fidelity copy to `destination`, replacing it atomically.
    ///
    /// `destination` may be the path this document was imported from: the copy
    /// is rendered from the in-memory package snapshot, written to a temporary
    /// file in the same directory, verified, and only then moved over the
    /// destination. Any failure removes the temporary file and keeps the
    /// previous destination bytes.
    ///
    /// The copy contains exactly the source package's parts, so content-type
    /// declarations, relationship parts and every part without an edited
    /// paragraph stay byte-identical. XML digital signatures are copied but not
    /// repaired: any rewrite invalidates them, which is reported by
    /// [`ImportedDocx::warnings`].
    pub fn write_fidelity_copy_file(&self, destination: impl AsRef<Path>) -> Result<(), DocxError> {
        // Rendering validates the edit before a temporary file is created, so a
        // rejected structural edit never touches the filesystem.
        let rendered = self.faithful.render_parts(&self.document)?;
        write_atomic(destination.as_ref(), |file| {
            write_faithful_package(&self.faithful, &rendered, file)
        })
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
    /// The edited model cannot be written back by fidelity save-as.
    UnsupportedFidelityEdit(String),
    /// Text cannot be represented safely in a WordprocessingML text run.
    InvalidText {
        paragraph: usize,
        run: usize,
        reason: String,
    },
    /// A new-file operation refused to replace an existing path.
    ///
    /// Kept for source compatibility with earlier releases. The writers in this
    /// crate now replace an existing destination atomically, so no current code
    /// path produces this variant.
    TargetExists(PathBuf),
    /// A destination has no usable file name, or names an existing directory.
    InvalidDestination(PathBuf),
    /// The destination's parent directory does not exist.
    MissingParentDirectory(PathBuf),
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
            Self::UnsupportedFidelityEdit(reason) => {
                write!(formatter, "fidelity save-as is not possible: {reason}")
            }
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
                    "destination is not a usable file path: {}",
                    path.display()
                )
            }
            Self::MissingParentDirectory(path) => {
                write!(
                    formatter,
                    "destination directory does not exist: {}",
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

impl DocxError {
    /// Re-attributes an XML or package error to `part`.
    ///
    /// The strict parsers in this crate report malformed XML against the part
    /// they were written for; a header/footer part is parsed by the same code,
    /// so its error is re-attributed before it becomes a warning.
    pub(crate) fn with_part(self, part: &str) -> Self {
        match self {
            Self::InvalidPackage { reason, .. } => Self::InvalidPackage {
                part: part.to_owned(),
                reason,
            },
            Self::InvalidXml { reason, .. } => Self::InvalidXml {
                part: part.to_owned(),
                reason,
            },
            other => other,
        }
    }
}

/// Imports a DOCX from any seekable reader.
///
/// The entire package is retained so it can be copied faithfully on save. Only
/// the content-types declaration, root relationships, main document XML, the
/// main part's relationship part and the referenced header, footer, footnotes,
/// endnotes and comments parts are parsed at import time; other parts stay
/// compressed.
pub fn import_docx<R: Read + Seek>(mut reader: R) -> Result<ImportedDocx, DocxError> {
    let length = reader.seek(SeekFrom::End(0))?;
    if length > MAX_PACKAGE_BYTES {
        return Err(DocxError::InvalidZip(format!(
            "the package is {length} bytes, above the {MAX_PACKAGE_BYTES}-byte package limit"
        )));
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut package = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
    reader.read_to_end(&mut package)?;
    let (document, faithful) = read_package(package)?;
    let locations = faithful.paragraph_locations();
    Ok(ImportedDocx {
        document,
        source_path: None,
        faithful,
        locations,
    })
}

/// Imports a DOCX from a file without opening it for writing.
pub fn import_docx_file(path: impl AsRef<Path>) -> Result<ImportedDocx, DocxError> {
    let path = path.as_ref();
    // Reject an oversized package from its metadata, before the bytes are read.
    let length = fs::metadata(path)?.len();
    if length > MAX_PACKAGE_BYTES {
        return Err(DocxError::InvalidZip(format!(
            "the package is {length} bytes, above the {MAX_PACKAGE_BYTES}-byte package limit"
        )));
    }
    let package = std::fs::read(path)?;
    let (document, faithful) = read_package(package)?;
    let locations = faithful.paragraph_locations();
    Ok(ImportedDocx {
        document,
        source_path: Some(path.to_path_buf()),
        faithful,
        locations,
    })
}

/// Writes a new plain-text DOCX to a seekable writer.
///
/// This serializer creates a new minimal package from the model. It is not a
/// round-trip editor for an existing package and preserves neither formatting
/// nor package-level parts. Use [`ImportedDocx::write_fidelity_copy`] when the
/// original layout must be kept.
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

/// Writes a new plain-text DOCX to `destination`, replacing it atomically.
///
/// The package is built from the model into a temporary file in the
/// destination's directory, verified, and moved into place. Any failure removes
/// the temporary file and leaves an existing destination untouched. This path
/// and [`ImportedDocx::write_fidelity_copy_file`] build different payloads but
/// share the same file strategy.
pub fn write_new_docx_file(
    document: &Document,
    destination: impl AsRef<Path>,
) -> Result<(), DocxError> {
    write_atomic(destination.as_ref(), |file| write_new_docx(document, file))
}

/// Runs the one hardened file-write strategy shared by both export paths.
///
/// The payload produced by `write` is never trusted blindly:
///
/// 1. The destination's directory is resolved and must exist. A missing
///    directory is reported before anything is created.
/// 2. A uniquely named temporary file is created there with create-new
///    semantics, using the process id, a monotonic counter and wall-clock
///    nanoseconds. Keeping it next to the destination means the final move
///    never crosses a volume.
/// 3. `write` serializes the package into it. A payload error, a write error or
///    a failed flush/sync removes the temporary file.
/// 4. The temporary file is re-opened and checked to be a structurally valid
///    DOCX package, which catches truncated or corrupt output.
/// 5. The verified file is moved over the destination, atomically where the
///    platform replaces an existing file (Unix `rename(2)`, Windows
///    `MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`), with a backup-based
///    fallback documented on [`replace_destination`].
///
/// Every failure path removes the temporary file and, when a backup was taken,
/// restores it, so a pre-existing destination keeps its bytes.
fn write_atomic<F>(destination: &Path, write: F) -> Result<(), DocxError>
where
    F: FnOnce(&mut File) -> Result<(), DocxError>,
{
    let directory = destination_directory(destination)?;
    let (temporary_path, mut file) = create_temporary_file(&directory)?;
    let mut temporary = TemporaryFileGuard::new(temporary_path);
    write(&mut file)?;
    file.flush()?;
    file.sync_all()?;
    drop(file);
    verify_package_file(temporary.path())?;
    replace_destination(temporary.path(), destination)?;
    temporary.disarm();
    Ok(())
}

/// Resolves and validates the directory a destination is written into.
fn destination_directory(destination: &Path) -> Result<PathBuf, DocxError> {
    if destination.file_name().is_none_or(|name| name.is_empty()) || destination.is_dir() {
        return Err(DocxError::InvalidDestination(destination.to_path_buf()));
    }
    let directory = parent_directory(destination);
    if !directory.is_dir() {
        return Err(DocxError::MissingParentDirectory(directory));
    }
    Ok(directory)
}

/// Returns the directory that holds `destination`, defaulting to the current
/// directory for a bare file name.
fn parent_directory(destination: &Path) -> PathBuf {
    destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Creates a new, uniquely named file in `directory`.
///
/// `create_new` maps to `O_EXCL` on Unix and `CREATE_NEW` on Windows, so an
/// existing name (from another process or a leftover file) is never reused.
fn create_temporary_file(directory: &Path) -> Result<(PathBuf, File), DocxError> {
    for _ in 0..TEMPORARY_FILE_ATTEMPTS {
        let path = directory.join(temporary_name("write"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(DocxError::Io(error)),
        }
    }
    Err(DocxError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create a unique temporary file next to the destination",
    )))
}

fn temporary_name(tag: &str) -> String {
    let counter = TEMPORARY_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!(
        ".tiangong-{tag}-{}-{counter}-{nanos}.tmp",
        std::process::id()
    )
}

/// Removes the temporary file on every path that does not reach the
/// destination. Removal is best effort: the original error is the one the
/// caller needs, and a leftover temporary file never shadows the destination.
struct TemporaryFileGuard {
    path: PathBuf,
    remove_on_drop: bool,
}

impl TemporaryFileGuard {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            remove_on_drop: true,
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Keeps the file, which by then has been moved over the destination.
    fn disarm(&mut self) {
        self.remove_on_drop = false;
    }
}

impl Drop for TemporaryFileGuard {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Re-opens `path` and checks that it is a structurally valid DOCX package.
///
/// Only the container and the package metadata are inspected, which keeps the
/// check independent of the importer and cheap:
///
/// - the ZIP central directory opens, the container passes
///   [`validate_archive_budget`] (entry count, non-empty names, compression
///   ratio, declared total) and every entry name is readable;
/// - `[Content_Types].xml` and `_rels/.rels` parse;
/// - the main document part they resolve to exists, declares the supported main
///   document content type and decompresses to non-empty bytes.
///
/// The main document XML is deliberately not parsed again. Re-importability is
/// proven by the integration tests, which run the public importer over the
/// files produced by both writers.
fn verify_package_file(path: &Path) -> Result<(), DocxError> {
    let mut archive = ZipArchive::new(File::open(path)?)
        .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
    // The same container budget an import applies: a payload this crate writes
    // must stay inside the caps it is willing to read back.
    validate_archive_budget(&mut archive)?;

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
    let main_document = read_zip_part(&mut archive, archive_name, MAIN_DOCUMENT_MAX_BYTES)?;
    if main_document.is_empty() {
        return Err(DocxError::InvalidPackage {
            part: main_part_name,
            reason: "the written main document part is empty".to_owned(),
        });
    }
    Ok(())
}

/// Moves a verified temporary file over `destination`.
///
/// `std::fs::rename` already replaces an existing file on Unix (`rename(2)`) and
/// on Windows (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`), and that path is
/// atomic. If the system still refuses the replacement (a read-only or locked
/// destination, a filesystem or Rust standard library that does not replace on
/// this platform), the existing destination is renamed to a unique backup
/// sibling, the temporary file is moved into place and the backup is deleted.
/// Between those two renames the destination does not exist: that is the only
/// non-atomic window in this module, and it cannot be removed with safe Rust
/// because `ReplaceFileW` requires `unsafe`.
fn replace_destination(temporary: &Path, destination: &Path) -> Result<(), DocxError> {
    let _serialized = REPLACE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match fs::rename(temporary, destination) {
        Ok(()) => Ok(()),
        Err(error) => {
            if destination.exists() {
                replace_with_backup(temporary, destination)
            } else {
                Err(DocxError::Io(error))
            }
        }
    }
}

fn replace_with_backup(temporary: &Path, destination: &Path) -> Result<(), DocxError> {
    let backup = parent_directory(destination).join(temporary_name("backup"));
    fs::rename(destination, &backup).map_err(|error| {
        DocxError::Io(io::Error::new(
            error.kind(),
            format!(
                "the existing destination {} could not be moved aside: {error}; it was left unchanged",
                destination.display()
            ),
        ))
    })?;

    match fs::rename(temporary, destination) {
        Ok(()) => {
            // Best effort: a backup that cannot be deleted leaves the
            // destination valid, so it is not reported as a failure.
            let _ = fs::remove_file(&backup);
            Ok(())
        }
        Err(move_error) => match fs::rename(&backup, destination) {
            Ok(()) => Err(DocxError::Io(io::Error::new(
                move_error.kind(),
                format!(
                    "moving the verified temporary file over {} failed: {move_error}; the original destination was restored",
                    destination.display()
                ),
            ))),
            Err(restore_error) => Err(DocxError::Io(io::Error::new(
                move_error.kind(),
                format!(
                    "moving the verified temporary file over {} failed: {move_error}; restoring the original also failed: {restore_error}; the original bytes are preserved at {}",
                    destination.display(),
                    backup.display()
                ),
            ))),
        },
    }
}

/// Copies the original package, replacing the parts whose rendered XML differs.
///
/// Every other entry, and every part whose rendered bytes equal the bytes that
/// were imported, is raw-copied, so an unchanged save is byte-identical at the
/// container level and a changed part keeps its compression method, timestamp
/// and permissions.
fn write_faithful_package<W: Write + Seek>(
    source: &FaithfulSource,
    rendered: &[RenderedPart],
    writer: W,
) -> Result<(), DocxError> {
    let mut rewrites: BTreeMap<&str, &RenderedPart> = BTreeMap::new();
    for (part, payload) in source.parts.iter().zip(rendered) {
        if payload.xml != part.xml {
            rewrites.insert(payload.name.as_str(), payload);
        }
    }
    let mut archive = ZipArchive::new(Cursor::new(source.package.as_slice()))
        .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
    // A raw_copied entry carries its own data, but the archive-level comment lives
    // in the central directory, so copy it explicitly to keep an unchanged save
    // byte-identical at the container level.
    let archive_comment = archive.comment().to_vec();
    let mut zip = ZipWriter::new(writer);
    zip.set_raw_comment(archive_comment.into_boxed_slice())
        .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
    for index in 0..archive.len() {
        let file = archive
            .by_index_raw(index)
            .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
        let name = file
            .name()
            .map_err(|error| DocxError::InvalidZip(error.to_string()))?
            .into_owned();
        let Some(payload) = rewrites.get(name.as_str()) else {
            zip.raw_copy_file(file)
                .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
            continue;
        };
        let method = file.compression();
        let modified = file.last_modified();
        let mode = file.unix_mode().unwrap_or(0o644);
        drop(file);
        let mut options = SimpleFileOptions::default()
            .compression_method(method)
            .unix_permissions(mode);
        if let Some(modified) = modified {
            options = options.last_modified_time(modified);
        }
        zip.start_file(name, options)
            .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
        if payload.bom {
            zip.write_all(&[0xEF, 0xBB, 0xBF])?;
        }
        zip.write_all(&payload.xml)?;
    }
    zip.finish()
        .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
    Ok(())
}

/// Rejects a container that could not be an ordinary DOCX package.
///
/// The check runs on the ZIP central directory only, before any part is
/// decompressed, so a bomb cannot spend memory or CPU first. Four properties are
/// enforced:
///
/// - the entry count is at most [`MAX_ZIP_ENTRIES`];
/// - no entry name is empty;
/// - no entry declares more than [`MAX_ENTRY_COMPRESSION_RATIO`] times as many
///   uncompressed bytes as it has compressed bytes (above
///   [`COMPRESSION_RATIO_MIN_BYTES`]);
/// - the declared uncompressed sizes sum to at most
///   [`MAX_DECLARED_PACKAGE_BYTES`];
/// - nothing here decompresses, so a lying declaration is still caught later by
///   the per-part caps in [`read_zip_part`].
///
/// Duplicate entry names are not listed because the `zip` crate already
/// collapses them into one entry keyed by name before this code runs: the
/// importer therefore never sees two parts with the same name, and an import is
/// deterministic. A package whose declaration lies about a size is handled by
/// the actual-byte caps, not by trusting the declaration.
fn validate_archive_budget<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Result<(), DocxError> {
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(DocxError::InvalidZip(format!(
            "the package has {} entries, above the {MAX_ZIP_ENTRIES}-entry limit",
            archive.len()
        )));
    }
    let mut declared_total = 0_u64;
    for index in 0..archive.len() {
        let file = archive
            .by_index_raw(index)
            .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
        let name = file
            .name()
            .map_err(|error| DocxError::InvalidZip(error.to_string()))?
            .into_owned();
        if name.is_empty() {
            return Err(DocxError::InvalidZip(
                "the package has an entry with an empty name".to_owned(),
            ));
        }
        let declared = file.size();
        let compressed = file.compressed_size();
        if declared > COMPRESSION_RATIO_MIN_BYTES
            && declared > compressed.saturating_mul(MAX_ENTRY_COMPRESSION_RATIO)
        {
            return Err(DocxError::InvalidPackage {
                part: name,
                reason: format!(
                    "the entry declares {declared} uncompressed bytes for {compressed} compressed bytes, above the {MAX_ENTRY_COMPRESSION_RATIO}:1 compression-ratio limit"
                ),
            });
        }
        declared_total = declared_total.saturating_add(declared);
        if declared_total > MAX_DECLARED_PACKAGE_BYTES {
            return Err(DocxError::InvalidZip(format!(
                "the package declares more than {MAX_DECLARED_PACKAGE_BYTES} uncompressed bytes in total, above the package limit"
            )));
        }
    }
    Ok(())
}

fn read_package(package: Vec<u8>) -> Result<(Document, FaithfulSource), DocxError> {
    let (document, parts, paragraphs, warnings, capabilities, signature_parts) = {
        let mut archive = ZipArchive::new(Cursor::new(package.as_slice()))
            .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
        validate_archive_budget(&mut archive)?;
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
        let mut main_document_xml =
            read_zip_part(&mut archive, archive_name, MAIN_DOCUMENT_MAX_BYTES)?;
        // quick-xml may skip a UTF-8 BOM without counting it in buffer positions,
        // so strip it here and restore it when the changed part is written.
        let main_bom = main_document_xml.starts_with(&[0xEF, 0xBB, 0xBF]);
        if main_bom {
            main_document_xml.drain(..3);
        }
        let import = next_import_id();

        // The main part's relationship part is read once and shared by header,
        // footer, footnote, endnote and comment resolution. Note and comment
        // references are scanned before the main part is parsed, because a
        // reference only stays inside an editable paragraph when its part will
        // actually be imported.
        let mut relationships = read_main_relationships(&mut archive, archive_name);
        let mut warnings = Vec::new();
        let note_references = scan_note_references(&main_document_xml);
        let note_plans = plan_note_parts(
            &mut archive,
            archive_name,
            &mut relationships,
            &note_references,
            import,
            &mut warnings,
        );
        let note_coexistence = NoteCoexistence::new(
            note_plans
                .iter()
                .any(|plan| plan.kind == NoteKind::Footnote),
            note_plans.iter().any(|plan| plan.kind == NoteKind::Endnote),
        );
        let comment_plan = plan_comment_part(
            &mut archive,
            archive_name,
            &mut relationships,
            scan_comment_references(&main_document_xml),
            import,
            &mut warnings,
        );
        let coexistence = InlineCoexistence::new(note_coexistence, comment_plan.is_some());

        let parse = parse_faithful_document(&main_document_xml, import, coexistence)?;
        let signature_parts = package_signature_parts(&archive)?;
        let package_capabilities = detect_package_capabilities(&content_types, &mut archive)?;

        let mut document = parse.document;
        let mut parts = vec![SourcePart {
            name: archive_name.to_owned(),
            xml: main_document_xml,
            bom: main_bom,
            role: PartRole::Main,
        }];
        let mut paragraphs = parse.paragraphs;
        warnings.extend(parse.warnings);
        let mut capabilities = parse.capabilities;
        capabilities.extend(package_capabilities.into_iter().map(Capability::from_id));

        let mut header_footer = import_header_footer_parts(
            &mut archive,
            &mut relationships,
            &parse.references,
            import,
            paragraphs.len(),
            &mut warnings,
            &mut capabilities,
        );
        let header_footer_parts = header_footer.parts.len();
        document
            .paragraphs_mut()
            .append(&mut header_footer.paragraphs);
        parts.append(&mut header_footer.parts);
        paragraphs.append(&mut header_footer.templates);

        let first_note_part = parts.len();
        let mut notes = import_note_parts(
            note_plans,
            import,
            paragraphs.len(),
            first_note_part,
            &mut warnings,
            &mut capabilities,
        );
        let note_parts = notes.parts.len();
        document.paragraphs_mut().append(&mut notes.paragraphs);
        parts.append(&mut notes.parts);
        paragraphs.append(&mut notes.templates);

        let first_comment_part = parts.len();
        let mut comments = import_comment_part(
            comment_plan,
            import,
            paragraphs.len(),
            first_comment_part,
            &mut warnings,
            &mut capabilities,
        );
        let comment_parts = comments.parts.len();
        document.paragraphs_mut().append(&mut comments.paragraphs);
        parts.append(&mut comments.parts);
        paragraphs.append(&mut comments.templates);

        let capability_present = capabilities
            .iter()
            .any(|capability| capability.id() == CapabilityId::HeaderFooterText);
        capabilities.retain(|capability| capability.id() != CapabilityId::HeaderFooterText);
        if header_footer_parts > 0 {
            capabilities.push(Capability::with_state(
                CapabilityId::HeaderFooterText,
                CapabilityState::Editable,
                HEADER_FOOTER_EDITABLE_MESSAGE,
            ));
        } else if capability_present {
            capabilities.push(Capability::with_state(
                CapabilityId::HeaderFooterText,
                CapabilityState::PreservedReadOnly,
                HEADER_FOOTER_READ_ONLY_MESSAGE,
            ));
            warnings.push(FidelityWarning::new(HEADER_FOOTER_READ_ONLY_WARNING));
        }

        // Notes follow the same rule as headers and footers: the structure is
        // only editable when at least one referenced part was imported. The
        // read-only state is the static `Unsupported` one, so note references
        // keep excluding their paragraph from the model in that case.
        let notes_present = capabilities
            .iter()
            .any(|capability| capability.id() == CapabilityId::FootnotesEndnotes);
        capabilities.retain(|capability| capability.id() != CapabilityId::FootnotesEndnotes);
        if note_parts > 0 {
            capabilities.push(Capability::with_state(
                CapabilityId::FootnotesEndnotes,
                CapabilityState::Editable,
                NOTES_EDITABLE_MESSAGE,
            ));
        } else if notes_present {
            capabilities.push(Capability::from_id(CapabilityId::FootnotesEndnotes));
        }

        // Comments follow the same per-import rule with a `PreservedReadOnly`
        // default: the comments part is only imported when the main document
        // references a comment, so a package without a usable part keeps its
        // reference paragraphs out of the model and explains why.
        let comments_present = capabilities
            .iter()
            .any(|capability| capability.id() == CapabilityId::Comments);
        capabilities.retain(|capability| capability.id() != CapabilityId::Comments);
        if comment_parts > 0 {
            capabilities.push(Capability::with_state(
                CapabilityId::Comments,
                CapabilityState::Editable,
                COMMENTS_EDITABLE_MESSAGE,
            ));
        } else if comments_present {
            capabilities.push(Capability::with_state(
                CapabilityId::Comments,
                CapabilityState::PreservedReadOnly,
                COMMENTS_READ_ONLY_MESSAGE,
            ));
            warnings.push(FidelityWarning::new(COMMENTS_READ_ONLY_WARNING));
        }

        (
            document,
            parts,
            paragraphs,
            warnings,
            normalize(capabilities),
            signature_parts,
        )
    };
    let mut warnings = warnings;
    if let Some(first) = signature_parts.first() {
        warnings.push(FidelityWarning::new(format!(
            "the package contains {} XML digital signature part(s), starting with {first}; a fidelity copy keeps the signature bytes but cannot keep the signature valid",
            signature_parts.len()
        )));
    }
    let faithful = FaithfulSource {
        package,
        parts,
        paragraphs,
        warnings,
        capabilities,
    };
    Ok((document, faithful))
}

/// The capability message used when at least one header or footer part became
/// editable.
const HEADER_FOOTER_EDITABLE_MESSAGE: &str = "header and footer paragraph text is editable, one model paragraph per header or footer paragraph; each referenced part is rewritten in place and its markup, the content types and the relationship parts are preserved byte-for-byte, and adding or removing headers or footers, changing which part a section references and switching \u{201c}different first page\u{201d} or odd/even settings are not supported";

/// The capability message used when header or footer parts exist but no part
/// could be imported for editing.
const HEADER_FOOTER_READ_ONLY_MESSAGE: &str = "header and footer parts are preserved verbatim; no w:sectPr header or footer reference resolved to an internal part that could be imported, so their text is not editable";

/// The warning that accompanies [`HEADER_FOOTER_READ_ONLY_MESSAGE`].
const HEADER_FOOTER_READ_ONLY_WARNING: &str = "the package declares or references header or footer parts, but none of them could be imported for editing; header and footer text is preserved unchanged and is not editable";

/// The capability message used when at least one referenced footnotes or
/// endnotes part became editable.
const NOTES_EDITABLE_MESSAGE: &str = "footnote and endnote paragraph text is editable, one model paragraph per note paragraph; note references, note ids, numbering settings and the special separator notes are preserved byte-for-byte, each referenced notes part is rewritten in place, and adding or removing notes, changing numbering or moving a reference is not supported";

/// The capability message used when the comments part became editable.
const COMMENTS_EDITABLE_MESSAGE: &str = "comment paragraph text is editable, one model paragraph per comment paragraph; comment anchors (w:commentRangeStart/w:commentRangeEnd), the comment ids, authors, dates and initials of every w:comment and the comment references are preserved byte-for-byte, the referenced comments part is rewritten in place, and adding, deleting or repointing comments and editing comment metadata are not supported";

/// The capability message used when comments exist but no comments part could be
/// imported for editing.
const COMMENTS_READ_ONLY_MESSAGE: &str = "comment anchors, comment references and the comments part are preserved verbatim; no comments part could be imported, so comment text is not editable and a paragraph with a comment reference is not editable";

/// The warning that accompanies [`COMMENTS_READ_ONLY_MESSAGE`].
const COMMENTS_READ_ONLY_WARNING: &str = "the package references comments but no referenced comments part could be imported for editing; comment text is preserved unchanged and is not editable, and paragraphs with a comment reference stay out of the editable model";

/// The main part's relationship part, read once per import.
///
/// Header, footer, footnote, endnote and comment resolution all use the same
/// relationships, and the "could not be read" warning is only emitted when a
/// reference actually needs them. An import that references none of those parts
/// therefore never mentions the relationship part.
struct MainRelationships {
    /// Package name of the main part, so a relationship that points at it can be
    /// rejected.
    main_part: String,
    /// Package name of the relationship part, for messages.
    part: String,
    /// Directory of the main part, used to resolve relative targets.
    base_directory: String,
    relationships: Option<Vec<Relationship>>,
    /// Why the relationship part could not be read: absent, unreadable or
    /// malformed. `None` means the part is simply missing from the package.
    reason: Option<String>,
    warned: bool,
}

impl MainRelationships {
    /// Returns the relationships, warning once if they are unavailable.
    fn require(&mut self, warnings: &mut Vec<FidelityWarning>) -> Option<&[Relationship]> {
        if self.relationships.is_some() {
            return self.relationships.as_deref();
        }
        if !self.warned {
            self.warned = true;
            let message = match &self.reason {
                Some(reason) => format!(
                    "{reason}; header, footer, footnote, endnote and comment text of this package is preserved unchanged and is not editable"
                ),
                None => format!(
                    "the main document references header, footer, footnote, endnote or comment parts but has no readable relationship part /{}; that text is preserved unchanged and is not editable",
                    self.part
                ),
            };
            warnings.push(FidelityWarning::new(message));
        }
        None
    }
}

/// Reads and strictly parses the main part's relationship part.
///
/// Nothing is reported here: a package without headers, footers, footnotes or
/// endnotes never needs the part, so the warning is deferred to
/// [`MainRelationships::require`].
fn read_main_relationships<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    main_part_name: &str,
) -> MainRelationships {
    let part = relationships_part_name(main_part_name);
    let base_directory = part_directory(main_part_name);
    let (relationships, reason) =
        match read_optional_zip_part(archive, &part, RELATIONSHIPS_MAX_BYTES) {
            Ok(Some(xml)) => match parse_relationships_part(&xml, &part) {
                Ok(relationships) => (Some(relationships), None),
                Err(error) => (
                    None,
                    Some(format!(
                        "the main document relationship part /{part} could not be read: {}",
                        error.with_part(&part)
                    )),
                ),
            },
            Ok(None) => (None, None),
            Err(error) => (
                None,
                Some(format!(
                    "the main document relationship part /{part} could not be read: {error}"
                )),
            ),
        };
    MainRelationships {
        main_part: main_part_name.to_owned(),
        part,
        base_directory,
        relationships,
        reason,
        warned: false,
    }
}

/// The editable paragraphs and parts of the referenced header and footer parts.
struct ImportedHeaderFooterParts {
    parts: Vec<SourcePart>,
    paragraphs: Vec<Paragraph>,
    templates: Vec<ParagraphTemplate>,
}

/// Imports every header and footer part the main document references.
///
/// References are processed header parts first, then footer parts, each group in
/// the order the references appear in the main document. A part referenced
/// several times (for example by several sections, which is how a linked header
/// is expressed) is imported and later written exactly once, at the position of
/// its first reference.
///
/// Resolution never fails the import: a reference without a relationship, an
/// external target, a target outside the package, a missing part and a part that
/// does not parse as a header or footer all produce a warning and leave that part
/// read-only, while the main document stays fully editable.
fn import_header_footer_parts<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    relationships: &mut MainRelationships,
    references: &[HeaderFooterReference],
    import: u64,
    first_index: usize,
    warnings: &mut Vec<FidelityWarning>,
    capabilities: &mut Vec<Capability>,
) -> ImportedHeaderFooterParts {
    let mut imported = ImportedHeaderFooterParts {
        parts: Vec::new(),
        paragraphs: Vec::new(),
        templates: Vec::new(),
    };
    if references.is_empty() {
        return imported;
    }

    let relationships_part = relationships.part.clone();
    let base_directory = relationships.base_directory.clone();
    let main_part_name = relationships.main_part.clone();
    let Some(resolved) = relationships.require(warnings) else {
        return imported;
    };

    let mut attempted = std::collections::BTreeSet::new();
    let mut next_index = first_index;
    for reference in references
        .iter()
        .filter(|reference| reference.is_header)
        .chain(references.iter().filter(|reference| !reference.is_header))
    {
        let label = if reference.is_header {
            "header"
        } else {
            "footer"
        };
        let Some(relationship) = resolved
            .iter()
            .find(|relationship| relationship.id == reference.id)
        else {
            warnings.push(FidelityWarning::new(format!(
                "the {label} reference {} has no relationship in /{relationships_part}; that {label} is preserved unchanged and is not editable",
                reference.id
            )));
            continue;
        };
        if !relationship.matches(reference.is_header) {
            warnings.push(FidelityWarning::new(format!(
                "the {label} reference {} resolves to relationship type {} in /{relationships_part}; that {label} is preserved unchanged and is not editable",
                reference.id, relationship.relationship_type
            )));
            continue;
        }
        if relationship.external {
            warnings.push(FidelityWarning::new(format!(
                "the {label} relationship {} points at the external target {:?}, which is not supported; that {label} is preserved unchanged and is not editable",
                reference.id, relationship.target
            )));
            continue;
        }
        let target = match resolve_relationship_target(
            &base_directory,
            &relationship.target,
            &relationships_part,
        ) {
            Ok(target) => target,
            Err(error) => {
                warnings.push(FidelityWarning::new(format!(
                    "the {label} relationship {} could not be resolved: {error}; that {label} is preserved unchanged and is not editable",
                    reference.id
                )));
                continue;
            }
        };
        if target == main_part_name {
            warnings.push(FidelityWarning::new(format!(
                "the {label} relationship {} points at the main document part /{target}; that {label} is preserved unchanged and is not editable",
                reference.id
            )));
            continue;
        }
        if !attempted.insert(target.clone()) {
            continue;
        }

        let mut xml = match read_zip_part(archive, &target, HEADER_FOOTER_MAX_BYTES) {
            Ok(xml) => xml,
            Err(error) => {
                warnings.push(FidelityWarning::new(format!(
                    "{label} part /{target} is not usable ({error}); it is preserved unchanged and is not editable"
                )));
                continue;
            }
        };
        let bom = xml.starts_with(&[0xEF, 0xBB, 0xBF]);
        if bom {
            xml.drain(..3);
        }
        let part = 1 + imported.parts.len();
        let role = if reference.is_header {
            PartRole::Header(reference.kind)
        } else {
            PartRole::Footer(reference.kind)
        };
        match parse_faithful_header_footer(&xml, import, next_index, part, role) {
            Ok(parse) => {
                next_index += parse.paragraphs.len();
                imported
                    .paragraphs
                    .extend(parse.document.paragraphs().iter().cloned());
                imported.templates.extend(parse.paragraphs);
                warnings.extend(parse.warnings);
                capabilities.extend(parse.capabilities);
                imported.parts.push(SourcePart {
                    name: target,
                    xml,
                    bom,
                    role,
                });
            }
            Err(error) => {
                warnings.push(FidelityWarning::new(format!(
                    "{label} part /{target} could not be imported: {}; it is preserved unchanged and is not editable",
                    error.with_part(&target)
                )));
            }
        }
    }
    imported
}

/// One notes part that will be imported for editing.
///
/// The part is resolved, read and validated before the main document is parsed,
/// because a `w:footnoteReference`/`w:endnoteReference` only stays inside an
/// editable paragraph when its notes part is imported.
struct PlannedNotePart {
    kind: NoteKind,
    /// Package part name, for example `word/footnotes.xml`.
    name: String,
    /// Part XML without a UTF-8 BOM.
    xml: Vec<u8>,
    bom: bool,
}

/// Resolves the footnotes and endnotes parts the main document references.
///
/// A part is only planned when the main document actually references at least
/// one note of that kind: a declared but unreferenced notes part never inflates
/// the model. Resolution follows the same rules as headers and footers (internal
/// target, package-internal path, parsed by the shared parser) and never fails
/// the import: every problem is a warning that leaves the notes part read-only,
/// so note references keep excluding their paragraphs exactly as before.
fn plan_note_parts<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    main_part_name: &str,
    relationships: &mut MainRelationships,
    references: &NoteReferences,
    import: u64,
    warnings: &mut Vec<FidelityWarning>,
) -> Vec<PlannedNotePart> {
    let mut plans = Vec::new();
    if references.is_empty() {
        return plans;
    }
    let relationships_part = relationships.part.clone();
    let base_directory = relationships.base_directory.clone();
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        if !references.referenced(kind) {
            continue;
        }
        let label = kind.label();
        let plural = kind.plural();
        let Some(resolved) = relationships.require(warnings) else {
            continue;
        };
        let Some(relationship) = resolved
            .iter()
            .find(|relationship| relationship.matches_note(kind))
        else {
            warnings.push(FidelityWarning::new(format!(
                "the main document references {plural} but /{relationships_part} has no {plural} relationship; {label} text is preserved unchanged and is not editable"
            )));
            continue;
        };
        if relationship.external {
            warnings.push(FidelityWarning::new(format!(
                "the {label} relationship {} points at the external target {:?}, which is not supported; {label} text is preserved unchanged and is not editable",
                relationship.id, relationship.target
            )));
            continue;
        }
        let target = match resolve_relationship_target(
            &base_directory,
            &relationship.target,
            &relationships_part,
        ) {
            Ok(target) => target,
            Err(error) => {
                warnings.push(FidelityWarning::new(format!(
                    "the {label} relationship {} could not be resolved: {error}; {label} text is preserved unchanged and is not editable",
                    relationship.id
                )));
                continue;
            }
        };
        if target == main_part_name {
            warnings.push(FidelityWarning::new(format!(
                "the {label} relationship {} points at the main document part /{target}; {label} text is preserved unchanged and is not editable",
                relationship.id
            )));
            continue;
        }
        let mut xml = match read_zip_part(archive, &target, NOTES_MAX_BYTES) {
            Ok(xml) => xml,
            Err(error) => {
                warnings.push(FidelityWarning::new(format!(
                    "{label} part /{target} is not usable ({error}); it is preserved unchanged and is not editable"
                )));
                continue;
            }
        };
        let bom = xml.starts_with(&[0xEF, 0xBB, 0xBF]);
        if bom {
            xml.drain(..3);
        }
        // Probe the part before the main document is parsed: a part that cannot
        // be imported must not keep its note references editable. The result is
        // discarded because the paragraph identities depend on the parts that
        // come before it; the part is parsed again at its final position.
        if let Err(error) = parse_faithful_notes(&xml, import, 0, 0, kind) {
            warnings.push(FidelityWarning::new(format!(
                "{label} part /{target} could not be imported: {}; it is preserved unchanged and is not editable",
                error.with_part(&target)
            )));
            continue;
        }
        plans.push(PlannedNotePart {
            kind,
            name: target,
            xml,
            bom,
        });
    }
    plans
}

/// The editable paragraphs and parts of the imported footnotes and endnotes
/// parts.
struct ImportedNoteParts {
    parts: Vec<SourcePart>,
    paragraphs: Vec<Paragraph>,
    templates: Vec<ParagraphTemplate>,
}

/// Imports the planned notes parts in footnotes-then-endnotes order.
///
/// The paragraphs are appended after every body, header and footer paragraph, so
/// model order stays deterministic: body, header/footer parts in reference
/// order, then the footnotes part, then the endnotes part. Each part keeps its
/// own byte mapping, so a save rewrites only the notes part that changed.
fn import_note_parts(
    plans: Vec<PlannedNotePart>,
    import: u64,
    first_index: usize,
    first_part: usize,
    warnings: &mut Vec<FidelityWarning>,
    capabilities: &mut Vec<Capability>,
) -> ImportedNoteParts {
    let mut imported = ImportedNoteParts {
        parts: Vec::new(),
        paragraphs: Vec::new(),
        templates: Vec::new(),
    };
    let mut next_index = first_index;
    for plan in plans {
        let part = first_part + imported.parts.len();
        let label = plan.kind.label();
        let role = match plan.kind {
            NoteKind::Footnote => PartRole::Footnote,
            NoteKind::Endnote => PartRole::Endnote,
        };
        match parse_faithful_notes(&plan.xml, import, next_index, part, plan.kind) {
            Ok(parse) => {
                next_index += parse.paragraphs.len();
                imported
                    .paragraphs
                    .extend(parse.document.paragraphs().iter().cloned());
                imported.templates.extend(parse.paragraphs);
                warnings.extend(parse.warnings);
                capabilities.extend(parse.capabilities);
                imported.parts.push(SourcePart {
                    name: plan.name,
                    xml: plan.xml,
                    bom: plan.bom,
                    role,
                });
            }
            Err(error) => {
                warnings.push(FidelityWarning::new(format!(
                    "{label} part /{} could not be imported: {}; it is preserved unchanged and is not editable",
                    plan.name,
                    error.with_part(&plan.name)
                )));
            }
        }
    }
    imported
}

/// One comments part that will be imported for editing.
///
/// A document has at most one comments part. Like a notes part it is resolved,
/// read and validated before the main document is parsed, because a
/// `w:commentReference` only stays inside an editable paragraph when the part is
/// imported. A declared but unreferenced part is never planned: the main
/// document must refer to at least one comment id.
struct PlannedCommentPart {
    /// Package part name, for example `word/comments.xml`.
    name: String,
    /// Part XML without a UTF-8 BOM.
    xml: Vec<u8>,
    bom: bool,
}

/// Resolves the comments part the main document references.
///
/// Resolution follows the same rules as headers, footers and notes (internal
/// target, package-internal path, parsed by the shared parser) and never fails
/// the import: every problem is a warning that leaves the comments part
/// read-only, so comment references keep excluding their paragraphs.
fn plan_comment_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    main_part_name: &str,
    relationships: &mut MainRelationships,
    referenced: bool,
    import: u64,
    warnings: &mut Vec<FidelityWarning>,
) -> Option<PlannedCommentPart> {
    if !referenced {
        return None;
    }
    let relationships_part = relationships.part.clone();
    let base_directory = relationships.base_directory.clone();
    let resolved = relationships.require(warnings)?;
    let Some(relationship) = resolved
        .iter()
        .find(|relationship| relationship.matches_comment())
    else {
        warnings.push(FidelityWarning::new(format!(
            "the main document references comments but /{relationships_part} has no comments relationship; comment text is preserved unchanged and is not editable"
        )));
        return None;
    };
    if relationship.external {
        warnings.push(FidelityWarning::new(format!(
            "the comments relationship {} points at the external target {:?}, which is not supported; comment text is preserved unchanged and is not editable",
            relationship.id, relationship.target
        )));
        return None;
    }
    let target = match resolve_relationship_target(
        &base_directory,
        &relationship.target,
        &relationships_part,
    ) {
        Ok(target) => target,
        Err(error) => {
            warnings.push(FidelityWarning::new(format!(
                "the comments relationship {} could not be resolved: {error}; comment text is preserved unchanged and is not editable",
                relationship.id
            )));
            return None;
        }
    };
    if target == main_part_name {
        warnings.push(FidelityWarning::new(format!(
            "the comments relationship {} points at the main document part /{target}; comment text is preserved unchanged and is not editable",
            relationship.id
        )));
        return None;
    }
    let mut xml = match read_zip_part(archive, &target, COMMENTS_MAX_BYTES) {
        Ok(xml) => xml,
        Err(error) => {
            warnings.push(FidelityWarning::new(format!(
                "comments part /{target} is not usable ({error}); it is preserved unchanged and is not editable"
            )));
            return None;
        }
    };
    let bom = xml.starts_with(&[0xEF, 0xBB, 0xBF]);
    if bom {
        xml.drain(..3);
    }
    // Probe the part before the main document is parsed: a part that cannot be
    // imported must not keep its comment references editable. The result is
    // discarded because the paragraph identities depend on the parts that come
    // before it; the part is parsed again at its final position.
    if let Err(error) = parse_faithful_comments(&xml, import, 0, 0) {
        warnings.push(FidelityWarning::new(format!(
            "comments part /{target} could not be imported: {}; it is preserved unchanged and is not editable",
            error.with_part(&target)
        )));
        return None;
    }
    Some(PlannedCommentPart {
        name: target,
        xml,
        bom,
    })
}

/// The editable paragraphs and parts of the imported comments part.
struct ImportedCommentPart {
    parts: Vec<SourcePart>,
    paragraphs: Vec<Paragraph>,
    templates: Vec<ParagraphTemplate>,
}

/// Imports the planned comments part.
///
/// The paragraphs are appended after every body, header, footer and note
/// paragraph, so model order stays deterministic: body, header/footer parts in
/// reference order, footnotes, endnotes and finally the comments part in
/// document order. The part keeps its own byte mapping, so a save rewrites only
/// the comments part when a comment paragraph changed.
fn import_comment_part(
    plan: Option<PlannedCommentPart>,
    import: u64,
    first_index: usize,
    first_part: usize,
    warnings: &mut Vec<FidelityWarning>,
    capabilities: &mut Vec<Capability>,
) -> ImportedCommentPart {
    let mut imported = ImportedCommentPart {
        parts: Vec::new(),
        paragraphs: Vec::new(),
        templates: Vec::new(),
    };
    let Some(plan) = plan else {
        return imported;
    };
    match parse_faithful_comments(&plan.xml, import, first_index, first_part) {
        Ok(parse) => {
            imported
                .paragraphs
                .extend(parse.document.paragraphs().iter().cloned());
            imported.templates.extend(parse.paragraphs);
            warnings.extend(parse.warnings);
            capabilities.extend(parse.capabilities);
            imported.parts.push(SourcePart {
                name: plan.name,
                xml: plan.xml,
                bom: plan.bom,
                role: PartRole::Comment,
            });
        }
        Err(error) => {
            warnings.push(FidelityWarning::new(format!(
                "comments part /{} could not be imported: {}; it is preserved unchanged and is not editable",
                plan.name,
                error.with_part(&plan.name)
            )));
        }
    }
    imported
}

/// One parsed `Relationship` element of a relationship part.
#[derive(Debug, Clone)]
struct Relationship {
    id: String,
    relationship_type: String,
    target: String,
    external: bool,
}

impl Relationship {
    /// Returns `true` when this relationship can provide a header or footer.
    fn matches(&self, is_header: bool) -> bool {
        let expected: &[&str] = if is_header {
            &HEADER_RELATIONSHIP_TYPES
        } else {
            &FOOTER_RELATIONSHIP_TYPES
        };
        expected.contains(&self.relationship_type.as_str())
    }

    /// Returns `true` when this relationship can provide a footnotes or
    /// endnotes part.
    fn matches_note(&self, kind: NoteKind) -> bool {
        let expected: &[&str] = match kind {
            NoteKind::Footnote => &FOOTNOTES_RELATIONSHIP_TYPES,
            NoteKind::Endnote => &ENDNOTES_RELATIONSHIP_TYPES,
        };
        expected.contains(&self.relationship_type.as_str())
    }

    /// Returns `true` when this relationship can provide a comments part.
    ///
    /// A document has at most one comments part, so the first matching
    /// relationship is used and later ones are ignored.
    fn matches_comment(&self) -> bool {
        COMMENTS_RELATIONSHIP_TYPES.contains(&self.relationship_type.as_str())
    }
}

const HEADER_RELATIONSHIP_TYPES: [&str; 2] =
    [TRANSITIONAL_HEADER_RELATIONSHIP, STRICT_HEADER_RELATIONSHIP];
const FOOTER_RELATIONSHIP_TYPES: [&str; 2] =
    [TRANSITIONAL_FOOTER_RELATIONSHIP, STRICT_FOOTER_RELATIONSHIP];
const FOOTNOTES_RELATIONSHIP_TYPES: [&str; 2] = [
    TRANSITIONAL_FOOTNOTES_RELATIONSHIP,
    STRICT_FOOTNOTES_RELATIONSHIP,
];
const ENDNOTES_RELATIONSHIP_TYPES: [&str; 2] = [
    TRANSITIONAL_ENDNOTES_RELATIONSHIP,
    STRICT_ENDNOTES_RELATIONSHIP,
];
const COMMENTS_RELATIONSHIP_TYPES: [&str; 2] = [
    TRANSITIONAL_COMMENTS_RELATIONSHIP,
    STRICT_COMMENTS_RELATIONSHIP,
];

/// Returns the relationship part name that belongs to `part_name`.
///
/// `word/document.xml` maps to `word/_rels/document.xml.rels`, `document.xml` to
/// `_rels/document.xml.rels`, and a custom main part keeps its own directory.
fn relationships_part_name(part_name: &str) -> String {
    match part_name.rsplit_once('/') {
        Some((directory, file)) => format!("{directory}/_rels/{file}.rels"),
        None => format!("_rels/{part_name}.rels"),
    }
}

/// Returns the package directory of `part_name`, without a trailing slash.
fn part_directory(part_name: &str) -> String {
    part_name
        .rsplit_once('/')
        .map_or(String::new(), |(directory, _)| directory.to_owned())
}

/// Resolves an internal relationship target against the directory of its source
/// part and returns the package part name.
///
/// An absolute target (`/word/header1.xml`) is taken as is, a relative target
/// (`header1.xml`, `../alt/header2.xml`) is joined with `base_directory`. A
/// target that leaves the package root, contains a query, a fragment or a
/// backslash is rejected.
fn resolve_relationship_target<'a>(
    base_directory: &'a str,
    raw: &'a str,
    part: &str,
) -> Result<String, DocxError> {
    if raw.contains('?') || raw.contains('#') || raw.contains('\\') {
        return Err(invalid_package(
            part,
            format!("invalid internal relationship Target {raw:?}"),
        ));
    }
    let mut segments: Vec<&str> = Vec::new();
    if !raw.starts_with('/') {
        segments.extend(
            base_directory
                .split('/')
                .filter(|segment| !segment.is_empty()),
        );
    }
    for segment in raw.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err(invalid_package(
                        part,
                        format!("relationship Target {raw:?} leaves the package root"),
                    ));
                }
            }
            segment => segments.push(segment),
        }
    }
    if segments.is_empty() {
        return Err(invalid_package(
            part,
            format!("invalid internal relationship Target {raw:?}"),
        ));
    }
    let resolved = segments.join("/");
    if resolved.starts_with('/') {
        return Err(invalid_package(
            part,
            format!("invalid internal relationship Target {raw:?}"),
        ));
    }
    Ok(resolved)
}

/// Parses a relationship part strictly and returns its relationships.
///
/// Only a `Relationships` root with empty `Relationship` children is accepted.
/// `Id`, `Type` and `Target` are required and `TargetMode` must be `External` or
/// `Internal` when present.
fn parse_relationships_part(xml: &[u8], part: &str) -> Result<Vec<Relationship>, DocxError> {
    validate_relationships_xml(xml, part)?;

    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    let mut root_seen = false;
    let mut root_closed = false;
    let mut relationships = Vec::new();

    loop {
        let event = reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(part, error))?;
        if root_closed {
            match event {
                Event::Eof => break,
                Event::Decl(_) | Event::Comment(_) | Event::Text(_) | Event::CData(_) => {}
                _ => {
                    return Err(invalid_package(
                        part,
                        "markup after the Relationships root is not allowed",
                    ));
                }
            }
            buffer.clear();
            continue;
        }
        match event {
            Event::Start(element) => {
                let name = element.name();
                let local = local_name_in(name.as_ref(), part)?;
                if !root_seen {
                    if local != "Relationships" {
                        return Err(invalid_package(
                            part,
                            "the root element must be Relationships",
                        ));
                    }
                    root_seen = true;
                } else {
                    return Err(invalid_package(
                        part,
                        format!("unexpected element Relationships/{local}"),
                    ));
                }
            }
            Event::Empty(element) => {
                if !root_seen {
                    return Err(invalid_package(
                        part,
                        "the root Relationships element must not be empty",
                    ));
                }
                let name = element.name();
                let local = local_name_in(name.as_ref(), part)?;
                if local != "Relationship" {
                    return Err(invalid_package(
                        part,
                        format!("unexpected element Relationships/{local}"),
                    ));
                }
                relationships.push(parse_relationship(&element, part)?);
            }
            Event::End(_) => {
                if !root_seen {
                    return Err(invalid_package(part, "unexpected closing element"));
                }
                root_closed = true;
            }
            Event::Eof => break,
            // Text, CDATA, comments, declarations, DOCTYPEs and processing
            // instructions were already checked by the discipline pass above.
            Event::Text(_)
            | Event::CData(_)
            | Event::Decl(_)
            | Event::Comment(_)
            | Event::DocType(_)
            | Event::PI(_) => {}
            Event::GeneralRef(reference) => {
                let text = decode_ref(&reference, part)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(part, "unexpected text content"));
                }
            }
        }
        buffer.clear();
    }

    if !root_seen || !root_closed {
        return Err(invalid_package(
            part,
            "the Relationships root element is incomplete",
        ));
    }
    Ok(relationships)
}

fn parse_relationship(element: &BytesStart<'_>, part: &str) -> Result<Relationship, DocxError> {
    let id = required_attribute(element, b"Id", part)?;
    let relationship_type = required_attribute(element, b"Type", part)?;
    let target = required_attribute(element, b"Target", part)?;
    let external = match optional_attribute(element, b"TargetMode", part)? {
        None => false,
        Some(mode) if mode.eq_ignore_ascii_case("External") => true,
        Some(mode) if mode.eq_ignore_ascii_case("Internal") => false,
        Some(mode) => {
            return Err(invalid_package(
                part,
                format!("invalid TargetMode {mode:?}"),
            ));
        }
    };
    Ok(Relationship {
        id,
        relationship_type,
        target,
        external,
    })
}

/// Returns the XML digital signature parts of a package, if any.
///
/// Only central-directory names are read, so the scan needs no decompression.
/// Digital signatures cover the package bytes: they are copied verbatim by a
/// fidelity save, but any rewrite invalidates them. Repairing or re-signing is
/// out of scope, which is why this is reported as a [`FidelityWarning`].
fn package_signature_parts<R: Read + Seek>(
    archive: &ZipArchive<R>,
) -> Result<Vec<String>, DocxError> {
    let mut parts = Vec::new();
    for name in archive.file_names() {
        let name = name.map_err(|error| DocxError::InvalidZip(error.to_string()))?;
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("_xmlsignatures/") || lower.ends_with(".sigs") {
            parts.push(name.into_owned());
        }
    }
    Ok(parts)
}

/// Detects header, footer, footnote, endnote and comment parts.
///
/// A part counts only when the content types declare its WordprocessingML
/// content type and the archive really contains it; a stale `Override` for a
/// missing part is not a capability of the package.
fn detect_package_capabilities<R: Read + Seek>(
    content_types: &ContentTypes,
    archive: &mut ZipArchive<R>,
) -> Result<Vec<CapabilityId>, DocxError> {
    let mut names = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let file = archive
            .by_index_raw(index)
            .map_err(|error| DocxError::InvalidZip(error.to_string()))?;
        names.push(
            file.name()
                .map_err(|error| DocxError::InvalidZip(error.to_string()))?
                .into_owned(),
        );
    }
    let mut ids = std::collections::BTreeSet::new();
    for (part_name, content_type) in &content_types.overrides {
        let Some(id) = package_capability(content_type) else {
            continue;
        };
        let archive_name = part_name.strip_prefix('/').unwrap_or(part_name);
        if names.iter().any(|name| name == archive_name) {
            ids.insert(id);
        }
    }
    Ok(ids.into_iter().collect())
}

fn package_capability(content_type: &str) -> Option<CapabilityId> {
    match content_type {
        HEADER_CONTENT_TYPE | FOOTER_CONTENT_TYPE => Some(CapabilityId::HeaderFooterText),
        FOOTNOTES_CONTENT_TYPE | ENDNOTES_CONTENT_TYPE => Some(CapabilityId::FootnotesEndnotes),
        COMMENTS_CONTENT_TYPE => Some(CapabilityId::Comments),
        _ => None,
    }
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

/// Reads a part that may legitimately be absent.
///
/// Only "entry not found" is treated as absence; any other archive error is
/// reported so a damaged package is not mistaken for a package without the
/// part.
fn read_optional_zip_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    maximum_bytes: u64,
) -> Result<Option<Vec<u8>>, DocxError> {
    match archive.by_name(name) {
        Ok(_) => {}
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(error) => return Err(DocxError::InvalidZip(error.to_string())),
    }
    read_zip_part(archive, name, maximum_bytes).map(Some)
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
            Event::GeneralRef(reference) => {
                let text = decode_ref(&reference, CONTENT_TYPES_PART)?;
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
    validate_relationships_xml(relationships_xml, ROOT_RELATIONSHIPS_PART)?;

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

/// Checks the content discipline every relationship part must follow.
///
/// Only whitespace may appear between elements, and neither a DOCTYPE nor a
/// processing instruction is accepted. Both the package relationships part and
/// the main part's relationships part are validated here before they are
/// interpreted.
fn validate_relationships_xml(xml: &[u8], part: &str) -> Result<(), DocxError> {
    let mut reader = Reader::from_reader(Cursor::new(xml));
    let mut buffer = Vec::new();
    loop {
        match reader
            .read_event_into(&mut buffer)
            .map_err(|error| xml_error(part, error))?
        {
            Event::Text(text) => {
                let text = decode_text(&text, part)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(part, "unexpected text content"));
                }
            }
            Event::GeneralRef(reference) => {
                let text = decode_ref(&reference, part)?;
                if !text.chars().all(char::is_whitespace) {
                    return Err(invalid_package(part, "unexpected text content"));
                }
            }
            Event::CData(cdata) => {
                if !cdata.iter().all(u8::is_ascii_whitespace) {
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
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }
    Ok(())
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

pub(crate) fn validate_text(document: &Document) -> Result<(), DocxError> {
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
    let mut count = 0_usize;
    for attribute in element.attributes().with_checks(true) {
        count += 1;
        if count > MAX_XML_ATTRIBUTES {
            return Err(invalid_package(
                part,
                format!("an element declares more than {MAX_XML_ATTRIBUTES} attributes"),
            ));
        }
        let attribute = attribute.map_err(|error| DocxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })?;
        if attribute.key.as_ref() == name {
            return attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|value| Some(value.into_owned()))
                .map_err(|error| DocxError::InvalidXml {
                    part: part.to_owned(),
                    reason: error.to_string(),
                });
        }
    }
    Ok(None)
}

/// Returns the local part of a possibly prefixed XML name.
fn local_name_in<'a>(qualified_name: &'a [u8], part: &str) -> Result<&'a str, DocxError> {
    let qualified_name =
        std::str::from_utf8(qualified_name).map_err(|error| DocxError::InvalidXml {
            part: part.to_owned(),
            reason: error.to_string(),
        })?;
    Ok(qualified_name
        .split_once(':')
        .map_or(qualified_name, |(_, local)| local))
}

fn local_name(qualified_name: &[u8]) -> Result<&str, DocxError> {
    local_name_in(qualified_name, CONTENT_TYPES_PART)
        .map_err(|_| invalid_package(CONTENT_TYPES_PART, "XML name is not UTF-8"))
}

// A `Text` event never contains `&` since quick-xml 0.41: every reference is
// emitted as its own [`Event::GeneralRef`] and resolved by [`decode_ref`]. This
// therefore only decodes the bytes and leaves entity resolution to the caller.
fn decode_text(text: &BytesText<'_>, part: &str) -> Result<String, DocxError> {
    let decoded = text.decode().map_err(|error| DocxError::InvalidXml {
        part: part.to_owned(),
        reason: error.to_string(),
    })?;
    Ok(decoded.into_owned())
}

/// Resolves one general reference event into the text it stands for.
///
/// A character reference (`&#...;`, `&#x...;`) resolves to a single character;
/// a named reference is accepted only when it is one of the five predefined XML
/// entities. Anything else is an error, never silently dropped, so an undeclared
/// entity cannot smuggle text into a part.
fn decode_ref(reference: &BytesRef<'_>, part: &str) -> Result<String, DocxError> {
    let invalid = |error: &dyn std::fmt::Display| DocxError::InvalidXml {
        part: part.to_owned(),
        reason: error.to_string(),
    };
    if let Some(character) = reference
        .resolve_char_ref()
        .map_err(|error| invalid(&error))?
    {
        return Ok(character.to_string());
    }
    let name = reference.decode().map_err(|error| invalid(&error))?;
    match quick_xml::escape::resolve_xml_entity(&name) {
        Some(value) => Ok(value.to_owned()),
        None => Err(DocxError::InvalidXml {
            part: part.to_owned(),
            reason: format!("unrecognized entity `{name}`"),
        }),
    }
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
