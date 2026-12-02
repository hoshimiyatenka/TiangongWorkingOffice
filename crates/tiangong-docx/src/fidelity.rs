// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Mapping between the editable plain-text model and the original main
//! document XML.
//!
//! Only paragraphs whose inline content is plain text are exposed for editing:
//! ordinary body paragraphs and, since workflow G tranche 3, the paragraphs
//! inside table cells. Their byte spans and text-node positions are recorded
//! so a save can rewrite just the changed text nodes and copy every other byte
//! of the original package.
//!
//! Drawings, fields, tracked revisions, equations, note references and other
//! structures are preserved verbatim but are not editable. Each such paragraph
//! produces a [`FidelityWarning`]. Bookmarks and comment anchors are tolerated
//! inside an editable paragraph: their markup is copied verbatim while the
//! surrounding plain-text runs stay editable.
//!
//! A `w:hyperlink` is a transparent container. Its open and close tags and all
//! of its attributes (`r:id`, `w:anchor`, `w:history`) stay outside every text
//! slot, while the runs inside it become ordinary editable text slots. The link
//! text is therefore part of the paragraph text and editable, and the link
//! markup is copied byte-for-byte. Elements inside the hyperlink that are not
//! supported (a drawing, a field, a smart tag, a nested paragraph) still keep
//! the whole paragraph out of the model.
//!
//! Table structure containers are transparent in the same way. `w:tbl`,
//! `w:tr` and `w:tc` only carry markup; every `w:p` inside a `w:tc` becomes an
//! ordinary paragraph with its own template, so cell text is one model
//! paragraph per document paragraph and is addressed by document order. The
//! table open and close tags, `w:tblPr`, `w:tblGrid`, `w:trPr` and `w:tcPr`
//! (widths, merges, borders, shading, table styles) stay outside every text
//! slot and are copied byte-for-byte; a template therefore lies strictly inside
//! the enclosing table bytes and the save copies the gaps verbatim. Nested
//! tables are traversed recursively. Markup that cannot be traversed safely
//! (`w:sdt`, `w:customXml`, `w:altChunk`, non-Word elements) keeps the whole
//! enclosing table out of the model, drops the cell paragraphs it already
//! collected and produces a warning.
//!
//! Since workflow G tranche 4 the same parser also handles the standalone
//! header and footer parts (`word/header1.xml`, `word/footer1.xml`, ...). A
//! `w:hdr`/`w:ftr` root is a block container exactly like `w:body`, so every
//! paragraph, table and hyperlink rule above applies unchanged. Each part keeps
//! its own byte mapping: a template range refers to the XML of the part it came
//! from, and the save rewrites the text nodes of every part independently.
//!
//! Since workflow G tranche 5 it handles the footnotes and endnotes parts
//! (`word/footnotes.xml`, `word/endnotes.xml`, ...) as well. A `w:footnotes` /
//! `w:endnotes` root is a block container whose children are `w:footnote` /
//! `w:endnote` elements; every such note is itself a transparent block container
//! exactly like a table frame, so each `w:p` inside it becomes an ordinary
//! paragraph with its own template. The separator, continuation-separator and
//! continuation-notice notes (`w:type="separator"`, `"continuationSeparator"`,
//! `"continuationNotice"`, and the reserved ids -1 and 0) are not note text:
//! they stay byte-preserved in the gap between templates and never enter the
//! model. The reference mark inside a note (`w:footnoteRef`/`w:endnoteRef`) is a
//! coexisting inline marker, so the text next to it stays editable.
//!
//! A `w:footnoteReference`/`w:endnoteReference` inside a body paragraph is
//! normally a reason to exclude the paragraph. Once the matching notes part is
//! imported for editing (see [`NoteCoexistence`]) the reference behaves like a
//! bookmark marker instead: it is preserved byte-for-byte, contributes no text
//! and keeps its paragraph editable.
//!
//! Since workflow G tranche 6 it handles the comments part (`word/comments.xml`
//! or a custom part name) as well. A `w:comments` root is a block container like
//! `w:footnotes`, and every `w:comment` is a transparent block container exactly
//! like a note: its `w:p` children become ordinary model paragraphs and its
//! `w:tbl` children follow the shared table rules. A `w:comment` is never
//! numbering furniture, so its `w:id`, `w:author`, `w:date` and `w:initials`
//! attributes stay in the byte gap around the templates and are copied verbatim.
//!
//! A `w:commentReference` inside a run is a coexisting inline marker only when
//! the comments part was imported for editing (see [`InlineCoexistence`]): then
//! it is preserved byte-for-byte, contributes no text and keeps its paragraph
//! editable. When the part could not be imported the reference keeps its host
//! paragraph out of the model with a warning, exactly like a note reference.
//! `w:commentRangeStart`/`w:commentRangeEnd` always coexist as opaque paragraph
//! markers, because they carry no text of their own.
//!
//! The same scan records which optional structures are present so
//! [`crate::ImportedDocx::capabilities`] can report them as structured
//! [`Capability`] values. It also records the `w:sectPr` header and footer
//! references so the package layer can resolve them to parts.

use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, BytesText, Event};
use similar::{DiffTag, TextDiff};
use std::collections::BTreeSet;
use std::fmt;
use std::ops::Range;

use crate::capability::{Capability, CapabilityId};
use crate::document::ParagraphId;
use crate::docx::{
    DocxError, HeaderFooterKind, MAX_XML_ATTRIBUTES, PartRole, STRICT_RELATIONSHIPS_NAMESPACE,
    STRICT_WORD_NAMESPACE, TRANSITIONAL_RELATIONSHIPS_NAMESPACE, TRANSITIONAL_WORD_NAMESPACE,
};
use crate::{Document, Paragraph, TextRun};

const PART: &str = "word/document.xml";

/// Maximum XML element nesting accepted in one WordprocessingML part.
///
/// An ordinary document nests about 10 to 25 elements deep (body, table, row,
/// cell, paragraph, run, text). 256 is far above any real part and far below the
/// depth at which the parser's element stack or a caller walking the preserved
/// markup could become the limiting factor, so a deliberately deep part is
/// rejected instead of being accepted as "well-formed".
pub(crate) const MAX_XML_DEPTH: usize = 256;

/// A preserved but non-editable region, or another import limitation, reported
/// to the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FidelityWarning {
    message: String,
}

impl FidelityWarning {
    /// Returns a human-readable description of the preserved region or
    /// limitation.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// One XML part that contributes editable paragraphs.
///
/// `parts[0]` is always the main document part; the remaining entries are the
/// imported header and footer parts in import order. `xml` is stored without a
/// UTF-8 BOM, which `bom` remembers so a rewritten part is written back exactly
/// as it was read.
#[derive(Clone)]
pub(crate) struct SourcePart {
    pub(crate) name: String,
    pub(crate) xml: Vec<u8>,
    pub(crate) bom: bool,
    pub(crate) role: PartRole,
}

/// One part as it must be written, plus its BOM flag.
pub(crate) struct RenderedPart {
    pub(crate) name: String,
    pub(crate) xml: Vec<u8>,
    pub(crate) bom: bool,
}

/// The original package and the mapping needed for fidelity save-as.
#[derive(Clone)]
pub(crate) struct FaithfulSource {
    pub(crate) package: Vec<u8>,
    pub(crate) parts: Vec<SourcePart>,
    pub(crate) paragraphs: Vec<ParagraphTemplate>,
    pub(crate) warnings: Vec<FidelityWarning>,
    pub(crate) capabilities: Vec<Capability>,
}

impl fmt::Debug for FaithfulSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FaithfulSource")
            .field(
                "main_part_name",
                &self.parts.first().map(|part| part.name.as_str()),
            )
            .field(
                "part_names",
                &self.parts.iter().map(|part| &part.name).collect::<Vec<_>>(),
            )
            .field("package_bytes", &self.package.len())
            .field("paragraphs", &self.paragraphs)
            .field("warnings", &self.warnings)
            .field("capabilities", &self.capabilities)
            .finish()
    }
}

impl FaithfulSource {
    pub(crate) fn warnings(&self) -> &[FidelityWarning] {
        &self.warnings
    }

    pub(crate) fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }

    /// Returns where each model paragraph lives, aligned with the model order.
    pub(crate) fn paragraph_locations(&self) -> Vec<crate::docx::ParagraphLocation> {
        use crate::docx::ParagraphLocation;
        self.paragraphs
            .iter()
            .map(|template| {
                let Some(part) = self.parts.get(template.part) else {
                    return ParagraphLocation::Body;
                };
                match part.role {
                    PartRole::Main => ParagraphLocation::Body,
                    PartRole::Header(kind) => ParagraphLocation::Header {
                        part: part.name.clone(),
                        kind,
                    },
                    PartRole::Footer(kind) => ParagraphLocation::Footer {
                        part: part.name.clone(),
                        kind,
                    },
                    PartRole::Footnote => ParagraphLocation::Footnote {
                        part: part.name.clone(),
                        id: template.container_id.clone().unwrap_or_default(),
                    },
                    PartRole::Endnote => ParagraphLocation::Endnote {
                        part: part.name.clone(),
                        id: template.container_id.clone().unwrap_or_default(),
                    },
                    PartRole::Comment => ParagraphLocation::Comment {
                        part: part.name.clone(),
                        id: template.container_id.clone().unwrap_or_default(),
                    },
                }
            })
            .collect()
    }

    /// Writes the current model back into every part that contributed
    /// paragraphs.
    ///
    /// Every paragraph must still exist. Only text-node content of changed
    /// paragraphs is replaced; all other bytes are copied from the source. One
    /// rendered part is returned per entry of [`FaithfulSource::parts`], in the
    /// same order, so the package writer can compare each result with the
    /// original bytes and raw-copy the parts that did not change.
    pub(crate) fn render_parts(&self, document: &Document) -> Result<Vec<RenderedPart>, DocxError> {
        crate::docx::validate_text(document)?;
        if document.paragraphs().len() != self.paragraphs.len() {
            return Err(DocxError::UnsupportedFidelityEdit(format!(
                "the document has {} paragraphs but the source has {}; fidelity save-as only rewrites text inside existing paragraphs",
                document.paragraphs().len(),
                self.paragraphs.len()
            )));
        }

        let mut outputs = self
            .parts
            .iter()
            .map(|part| Vec::with_capacity(part.xml.len()))
            .collect::<Vec<_>>();
        let mut cursors = vec![0_usize; self.parts.len()];
        for (index, (paragraph, template)) in document
            .paragraphs()
            .iter()
            .zip(&self.paragraphs)
            .enumerate()
        {
            if paragraph.id() != Some(template.id) {
                return Err(DocxError::UnsupportedFidelityEdit(format!(
                    "paragraph {index} is not the paragraph imported at that position; reordering or replacing paragraphs is not supported by fidelity save-as"
                )));
            }
            let Some(source) = self.parts.get(template.part) else {
                return Err(invalid_package("paragraph mapping names an unknown part"));
            };
            let Some(cursor) = cursors.get_mut(template.part) else {
                return Err(invalid_package("paragraph mapping names an unknown part"));
            };
            if template.start < *cursor
                || template.start > template.end
                || template.end > source.xml.len()
            {
                return Err(invalid_package("paragraph mapping is not ordered"));
            }
            outputs[template.part].extend_from_slice(&source.xml[*cursor..template.start]);
            render_paragraph(
                &mut outputs[template.part],
                &source.xml,
                template,
                paragraph,
            )?;
            *cursor = template.end;
        }
        for (index, source) in self.parts.iter().enumerate() {
            outputs[index].extend_from_slice(&source.xml[cursors[index]..]);
        }
        Ok(self
            .parts
            .iter()
            .zip(outputs)
            .map(|(part, xml)| RenderedPart {
                name: part.name.clone(),
                xml,
                bom: part.bom,
            })
            .collect())
    }
}

/// Writes one paragraph, choosing the exact text-node distribution when the
/// editor tracked it and falling back to a text diff for direct model changes.
///
/// The fast path copies the original bytes when the text and its distribution
/// across the original text nodes are both unchanged. Net text that returns to
/// its original value still gets rewritten when the distribution changed, so a
/// deleted duplicate character is not silently restored.
fn render_paragraph(
    output: &mut Vec<u8>,
    xml: &[u8],
    template: &ParagraphTemplate,
    paragraph: &Paragraph,
) -> Result<(), DocxError> {
    let text = paragraph_text(paragraph);
    let bounds = consistent_bounds(paragraph, template, &text);
    if text == template.original_text
        && (template.slots.is_empty() || bounds == Some(template.original_bounds.as_slice()))
    {
        output.extend_from_slice(&xml[template.start..template.end]);
        return Ok(());
    }

    if template.self_closing {
        return render_expanded_self_closing(output, xml, template, &text);
    }
    if template.slots.is_empty() {
        return render_generated_run(output, xml, template, &text);
    }

    let slot_texts = match bounds {
        Some(bounds) => slot_texts_from_bounds(bounds, &text),
        // Direct mutations do not maintain bounds; fall back to a text diff.
        None => distribute_text(template, &text),
    };
    render_slots(output, xml, template, &slot_texts)
}

/// Returns the slot boundaries only when they describe `text` for this
/// template; a stale or externally mutated paragraph is treated as untracked.
fn consistent_bounds<'a>(
    paragraph: &'a Paragraph,
    template: &ParagraphTemplate,
    text: &str,
) -> Option<&'a [usize]> {
    let bounds = paragraph.slot_bounds()?;
    if bounds.len() != template.slots.len() + 1
        || bounds.first() != Some(&0)
        || bounds.last() != Some(&text.len())
        || bounds.windows(2).any(|pair| pair[0] > pair[1])
        || !bounds.iter().all(|bound| text.is_char_boundary(*bound))
    {
        return None;
    }
    Some(bounds)
}

fn slot_texts_from_bounds(bounds: &[usize], text: &str) -> Vec<String> {
    bounds
        .windows(2)
        .map(|pair| text[pair[0]..pair[1]].to_owned())
        .collect()
}

#[derive(Debug, Clone)]
pub(crate) struct ParagraphTemplate {
    id: ParagraphId,
    /// Index into [`FaithfulSource::parts`]; the byte offsets below refer to the
    /// XML of that part.
    part: usize,
    /// The `w:id` of the note or comment this paragraph belongs to, for
    /// paragraphs inside a `w:footnote`/`w:endnote`/`w:comment` container.
    /// `None` for body, header, footer and table paragraphs.
    container_id: Option<String>,
    start: usize,
    end: usize,
    self_closing: bool,
    qualified_name: String,
    original_text: String,
    original_bounds: Vec<usize>,
    slots: Vec<TextSlot>,
}

#[derive(Debug, Clone)]
struct TextSlot {
    open_tag_start: usize,
    open_tag_end: usize,
    content_end: usize,
    text_start: usize,
    text: String,
}

/// One `w:headerReference` or `w:footerReference` found in the main document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeaderFooterReference {
    pub(crate) id: String,
    pub(crate) is_header: bool,
    pub(crate) kind: HeaderFooterKind,
}

/// Which kind of note a notes part or a note paragraph belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NoteKind {
    /// A `w:footnotes` part with `w:footnote` notes.
    Footnote,
    /// A `w:endnotes` part with `w:endnote` notes.
    Endnote,
}

impl NoteKind {
    /// The singular name used in warnings and capability messages.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Footnote => "footnote",
            Self::Endnote => "endnote",
        }
    }

    /// The plural name used to describe the part and its relationship type.
    pub(crate) const fn plural(self) -> &'static str {
        match self {
            Self::Footnote => "footnotes",
            Self::Endnote => "endnotes",
        }
    }

    /// The root element of the notes part.
    pub(crate) const fn root(self) -> &'static str {
        match self {
            Self::Footnote => "footnotes",
            Self::Endnote => "endnotes",
        }
    }

    /// The element that wraps one note inside the notes part.
    pub(crate) const fn element(self) -> &'static str {
        match self {
            Self::Footnote => "footnote",
            Self::Endnote => "endnote",
        }
    }
}

/// The note ids the main document references, split by kind.
///
/// The ids are only used to decide whether a notes part is imported at all. An
/// id that is missing or not numeric is kept as [`UNREADABLE_NOTE_ID`], so a
/// malformed reference still makes its kind "referenced" without breaking the
/// scan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NoteReferences {
    footnotes: BTreeSet<i64>,
    endnotes: BTreeSet<i64>,
}

/// Placeholder id for a note reference without a numeric `w:id`.
const UNREADABLE_NOTE_ID: i64 = i64::MIN;

impl NoteReferences {
    /// Returns `true` when the main document references at least one note of
    /// this kind.
    pub(crate) fn referenced(&self, kind: NoteKind) -> bool {
        !self.ids(kind).is_empty()
    }

    /// Returns `true` when the main document references no note at all.
    pub(crate) fn is_empty(&self) -> bool {
        self.footnotes.is_empty() && self.endnotes.is_empty()
    }

    fn ids(&self, kind: NoteKind) -> &BTreeSet<i64> {
        match kind {
            NoteKind::Footnote => &self.footnotes,
            NoteKind::Endnote => &self.endnotes,
        }
    }
}

/// Which note references may coexist with editable body text in this import.
///
/// A reference is only tolerated inside an editable paragraph when the matching
/// notes part was resolved *and* could be parsed: the reference itself is always
/// byte-preserved, but its text is only meaningful if the note text is imported.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct NoteCoexistence {
    footnotes: bool,
    endnotes: bool,
}

impl NoteCoexistence {
    /// Builds the decision from the notes parts that will actually be imported.
    pub(crate) const fn new(footnotes: bool, endnotes: bool) -> Self {
        Self {
            footnotes,
            endnotes,
        }
    }

    /// Returns `true` when references of this kind may stay in the model.
    fn allows(self, kind: NoteKind) -> bool {
        match kind {
            NoteKind::Footnote => self.footnotes,
            NoteKind::Endnote => self.endnotes,
        }
    }
}

/// Which inline references may coexist with editable text in this import.
///
/// Note references are decided per kind because the footnotes and endnotes
/// parts are imported independently. A `w:commentReference` is decided once,
/// because a document has at most one comments part.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct InlineCoexistence {
    notes: NoteCoexistence,
    comments: bool,
}

impl InlineCoexistence {
    /// Builds the decision from the parts that will actually be imported.
    pub(crate) const fn new(notes: NoteCoexistence, comments: bool) -> Self {
        Self { notes, comments }
    }

    /// Returns `true` when a comment reference may stay in the model.
    pub(crate) const fn comments(self) -> bool {
        self.comments
    }

    /// Returns `true` when references of this note kind may stay in the model.
    fn notes_allows(self, kind: NoteKind) -> bool {
        self.notes.allows(kind)
    }
}

/// Scans a main document for `w:footnoteReference`/`w:endnoteReference` ids.
///
/// This is a cheap pre-pass: the authoritative edit decision is still made by
/// the parser below. Only element local names and the `id` attribute are looked
/// at, so any element spelling (`w:` prefix, default namespace, another prefix)
/// is found, and a malformed document simply stops the scan early and reports
/// what it saw so far.
pub(crate) fn scan_note_references(xml: &[u8]) -> NoteReferences {
    let mut references = NoteReferences::default();
    let mut reader = Reader::from_reader(xml);
    loop {
        let element = match reader.read_event() {
            Ok(Event::Start(element) | Event::Empty(element)) => element,
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => continue,
        };
        let name = element.name();
        let Ok(name) = std::str::from_utf8(name.as_ref()) else {
            continue;
        };
        let ids = match local_name(name) {
            "footnoteReference" => &mut references.footnotes,
            "endnoteReference" => &mut references.endnotes,
            _ => continue,
        };
        ids.insert(note_reference_id(&element));
    }
    references
}

/// Scans a main document for comment anchors and references.
///
/// The comments part is imported only when the main document actually refers to
/// a comment, so a declared but unreferenced `word/comments.xml` never inflates
/// the model. The scan is a cheap pre-pass like [`scan_note_references`]: only
/// element local names are looked at, so any prefix spelling is found, and a
/// malformed document stops the scan early with whatever it saw so far.
pub(crate) fn scan_comment_references(xml: &[u8]) -> bool {
    let mut reader = Reader::from_reader(xml);
    loop {
        let element = match reader.read_event() {
            Ok(Event::Start(element) | Event::Empty(element)) => element,
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => continue,
        };
        let name = element.name();
        let Ok(name) = std::str::from_utf8(name.as_ref()) else {
            continue;
        };
        if matches!(
            local_name(name),
            "commentRangeStart" | "commentRangeEnd" | "commentReference"
        ) {
            return true;
        }
    }
    false
}

/// Returns the local part of a possibly prefixed XML name.
fn local_name(qualified_name: &str) -> &str {
    qualified_name
        .split_once(':')
        .map_or(qualified_name, |(_, local)| local)
}

/// Reads the numeric `w:id` of a note reference, falling back to the empty local
/// name `id` of a namespace-less producer.
fn note_reference_id(element: &BytesStart<'_>) -> i64 {
    for attribute in element.attributes().with_checks(false) {
        let Ok(attribute) = attribute else {
            continue;
        };
        let Ok(key) = std::str::from_utf8(attribute.key.as_ref()) else {
            continue;
        };
        if local_name(key) != "id" {
            continue;
        }
        let Ok(value) = attribute.normalized_value(quick_xml::XmlVersion::Implicit1_0) else {
            continue;
        };
        return value.trim().parse::<i64>().unwrap_or(UNREADABLE_NOTE_ID);
    }
    UNREADABLE_NOTE_ID
}

pub(crate) struct FaithfulParse {
    pub(crate) document: Document,
    pub(crate) paragraphs: Vec<ParagraphTemplate>,
    pub(crate) warnings: Vec<FidelityWarning>,
    pub(crate) capabilities: Vec<Capability>,
    pub(crate) references: Vec<HeaderFooterReference>,
}

pub(crate) fn parse_faithful_document(
    xml: &[u8],
    import: u64,
    coexistence: InlineCoexistence,
) -> Result<FaithfulParse, DocxError> {
    parse_faithful_part(xml, import, 0, 0, PartRole::Main, coexistence)
}

/// Parses one additional part whose root may be `w:hdr`, `w:ftr` or
/// `w:document`.
///
/// `import` is the token of the surrounding import and `first_index` the number
/// of model paragraphs that already exist, so the paragraph identities stay
/// global and unique across parts.
pub(crate) fn parse_faithful_header_footer(
    xml: &[u8],
    import: u64,
    first_index: usize,
    part: usize,
    role: PartRole,
) -> Result<FaithfulParse, DocxError> {
    parse_faithful_part(
        xml,
        import,
        first_index,
        part,
        role,
        InlineCoexistence::default(),
    )
}

/// Parses one footnotes or endnotes part.
///
/// The root must be `w:footnotes` for [`NoteKind::Footnote`] and `w:endnotes`
/// for [`NoteKind::Endnote`]. Note references cannot occur inside a note, so no
/// note coexistence is granted here; a reference inside a note keeps that
/// paragraph out of the model.
pub(crate) fn parse_faithful_notes(
    xml: &[u8],
    import: u64,
    first_index: usize,
    part: usize,
    kind: NoteKind,
) -> Result<FaithfulParse, DocxError> {
    let role = match kind {
        NoteKind::Footnote => PartRole::Footnote,
        NoteKind::Endnote => PartRole::Endnote,
    };
    parse_faithful_part(
        xml,
        import,
        first_index,
        part,
        role,
        InlineCoexistence::default(),
    )
}

/// Parses one comments part (`word/comments.xml` or a custom part name).
///
/// The root must be `w:comments`; its `w:comment` children are transparent block
/// containers whose paragraphs become model paragraphs. A comment cannot nest
/// another comment or a note, so no coexistence is granted here: a note or
/// comment reference inside a comment keeps that paragraph out of the model.
pub(crate) fn parse_faithful_comments(
    xml: &[u8],
    import: u64,
    first_index: usize,
    part: usize,
) -> Result<FaithfulParse, DocxError> {
    parse_faithful_part(
        xml,
        import,
        first_index,
        part,
        PartRole::Comment,
        InlineCoexistence::default(),
    )
}

fn parse_faithful_part(
    xml: &[u8],
    import: u64,
    first_index: usize,
    part: usize,
    role: PartRole,
    coexistence: InlineCoexistence,
) -> Result<FaithfulParse, DocxError> {
    if xml.starts_with(&[0xFF, 0xFE]) || xml.starts_with(&[0xFE, 0xFF]) {
        return Err(invalid_package(
            "UTF-16 main document XML is not supported by fidelity save-as",
        ));
    }
    Parser::new(xml, import, first_index, part, role, coexistence).parse()
}

fn paragraph_text(paragraph: &Paragraph) -> String {
    let capacity = paragraph
        .runs()
        .iter()
        .map(|run| run.text().len())
        .sum::<usize>();
    let mut text = String::with_capacity(capacity);
    for run in paragraph.runs() {
        text.push_str(run.text());
    }
    text
}

/// Returns the byte boundaries that partition the original text into its text
/// nodes, or `None` when they would not describe the whole paragraph text.
fn paragraph_bounds(slots: &[TextSlot], text_len: usize) -> Option<Vec<usize>> {
    if slots.is_empty() {
        return None;
    }
    let mut bounds = Vec::with_capacity(slots.len() + 1);
    bounds.push(0);
    let mut offset = 0;
    for slot in slots {
        offset += slot.text.len();
        bounds.push(offset);
    }
    (offset == text_len).then_some(bounds)
}

fn render_slots(
    output: &mut Vec<u8>,
    xml: &[u8],
    template: &ParagraphTemplate,
    slot_texts: &[String],
) -> Result<(), DocxError> {
    let mut cursor = template.start;
    for (slot, new_slot_text) in template.slots.iter().zip(slot_texts) {
        if slot.open_tag_start < cursor
            || slot.open_tag_start > slot.open_tag_end
            || slot.content_end < slot.open_tag_end
            || slot.content_end > template.end
        {
            return Err(invalid_package("text-node mapping is not ordered"));
        }
        output.extend_from_slice(&xml[cursor..slot.open_tag_start]);
        if new_slot_text == &slot.text {
            output.extend_from_slice(&xml[slot.open_tag_start..slot.content_end]);
        } else {
            let open_tag = &xml[slot.open_tag_start..slot.open_tag_end];
            if needs_space_preservation(new_slot_text) {
                push_open_tag_with_preserve(output, open_tag);
            } else {
                output.extend_from_slice(open_tag);
            }
            push_escaped(output, new_slot_text);
        }
        cursor = slot.content_end;
    }
    output.extend_from_slice(&xml[cursor..template.end]);
    Ok(())
}

fn render_expanded_self_closing(
    output: &mut Vec<u8>,
    xml: &[u8],
    template: &ParagraphTemplate,
    new_text: &str,
) -> Result<(), DocxError> {
    let raw = &xml[template.start..template.end];
    let mut open = raw.to_vec();
    if open.pop() != Some(b'>') {
        return Err(invalid_package(
            "self-closing paragraph has no closing bracket",
        ));
    }
    while matches!(open.last(), Some(b'/' | b' ' | b'\t' | b'\r' | b'\n')) {
        open.pop();
    }
    open.push(b'>');
    output.extend_from_slice(&open);
    push_generated_run(output, &template.qualified_name, new_text);
    output.extend_from_slice(b"</");
    output.extend_from_slice(template.qualified_name.as_bytes());
    output.push(b'>');
    Ok(())
}

fn render_generated_run(
    output: &mut Vec<u8>,
    xml: &[u8],
    template: &ParagraphTemplate,
    new_text: &str,
) -> Result<(), DocxError> {
    let relative = xml[template.start..template.end]
        .iter()
        .rposition(|byte| *byte == b'<')
        .ok_or_else(|| invalid_package("paragraph has no closing element"))?;
    let end_tag_start = template.start + relative;
    output.extend_from_slice(&xml[template.start..end_tag_start]);
    push_generated_run(output, &template.qualified_name, new_text);
    output.extend_from_slice(&xml[end_tag_start..template.end]);
    Ok(())
}

fn push_generated_run(output: &mut Vec<u8>, paragraph_name: &str, text: &str) {
    let prefix = paragraph_name
        .split_once(':')
        .map_or("", |(prefix, _)| prefix);
    let qualified = |local: &str| {
        if prefix.is_empty() {
            local.to_owned()
        } else {
            format!("{prefix}:{local}")
        }
    };
    let run = qualified("r");
    let text_element = qualified("t");
    output.push(b'<');
    output.extend_from_slice(run.as_bytes());
    output.push(b'>');
    output.push(b'<');
    output.extend_from_slice(text_element.as_bytes());
    output.extend_from_slice(b" xml:space=\"preserve\">");
    push_escaped(output, text);
    output.extend_from_slice(b"</");
    output.extend_from_slice(text_element.as_bytes());
    output.push(b'>');
    output.extend_from_slice(b"</");
    output.extend_from_slice(run.as_bytes());
    output.push(b'>');
}

fn distribute_text(template: &ParagraphTemplate, new_text: &str) -> Vec<String> {
    let slots = &template.slots;
    let mut texts = slots
        .iter()
        .map(|slot| slot.text.clone())
        .collect::<Vec<_>>();
    // Apply each changed range independently, newest-to-oldest, so untouched
    // text between two edits keeps the run and formatting it came from.
    for hunk in changed_hunks(&template.original_text, new_text)
        .iter()
        .rev()
    {
        let (start_slot, start_offset) = locate_slot(slots, hunk.old.start);
        let (end_slot, end_offset) = locate_slot(slots, hunk.old.end);
        if start_slot == end_slot {
            let slot = &texts[start_slot];
            texts[start_slot] = format!(
                "{}{}{}",
                &slot[..start_offset],
                hunk.inserted,
                &slot[end_offset..]
            );
        } else {
            texts[start_slot] = format!("{}{}", &texts[start_slot][..start_offset], hunk.inserted);
            for text in &mut texts[start_slot + 1..end_slot] {
                text.clear();
            }
            texts[end_slot] = texts[end_slot][end_offset..].to_owned();
        }
    }
    texts
}

struct TextHunk<'a> {
    old: Range<usize>,
    inserted: &'a str,
}

fn changed_hunks<'a>(old_text: &str, new_text: &'a str) -> Vec<TextHunk<'a>> {
    let old_offsets = char_offsets(old_text);
    let new_offsets = char_offsets(new_text);
    TextDiff::from_chars(old_text, new_text)
        .ops()
        .iter()
        .filter_map(|operation| {
            if operation.tag() == DiffTag::Equal {
                return None;
            }
            let old_range = operation.old_range();
            let new_range = operation.new_range();
            Some(TextHunk {
                old: old_offsets[old_range.start]..old_offsets[old_range.end],
                inserted: &new_text[new_offsets[new_range.start]..new_offsets[new_range.end]],
            })
        })
        .collect()
}

fn char_offsets(text: &str) -> Vec<usize> {
    let mut offsets = text
        .char_indices()
        .map(|(offset, _)| offset)
        .collect::<Vec<_>>();
    offsets.push(text.len());
    offsets
}

fn locate_slot(slots: &[TextSlot], offset: usize) -> (usize, usize) {
    for (index, slot) in slots.iter().enumerate() {
        let start = slot.text_start;
        let end = start + slot.text.len();
        if offset < end {
            return (index, offset - start);
        }
        if offset == end && index + 1 == slots.len() {
            return (index, slot.text.len());
        }
    }
    let last = slots.len() - 1;
    (last, slots[last].text.len())
}

fn needs_space_preservation(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_whitespace)
        || text.chars().next_back().is_some_and(char::is_whitespace)
}

fn push_open_tag_with_preserve(output: &mut Vec<u8>, open_tag: &[u8]) {
    if let Some((value_start, value_end)) = attribute_value_range(open_tag, b"xml:space") {
        if &open_tag[value_start..value_end] == b"preserve" {
            output.extend_from_slice(open_tag);
        } else {
            output.extend_from_slice(&open_tag[..value_start]);
            output.extend_from_slice(b"preserve");
            output.extend_from_slice(&open_tag[value_end..]);
        }
        return;
    }
    let Some((&last, rest)) = open_tag.split_last() else {
        return;
    };
    output.extend_from_slice(rest);
    output.extend_from_slice(b" xml:space=\"preserve\"");
    output.push(last);
}

/// Returns the value range of a named attribute in a start tag.
///
/// The scan walks attribute names, so `xml:space` appearing only inside another
/// attribute's value (for example a namespace URI) is not mistaken for the
/// attribute itself.
fn attribute_value_range(open_tag: &[u8], name: &[u8]) -> Option<(usize, usize)> {
    let mut index = 0;
    if open_tag.get(index) != Some(&b'<') {
        return None;
    }
    index += 1;
    while index < open_tag.len() && !is_tag_delimiter(open_tag[index]) {
        index += 1;
    }
    loop {
        while index < open_tag.len() && open_tag[index].is_ascii_whitespace() {
            index += 1;
        }
        match *open_tag.get(index)? {
            b'>' => return None,
            b'/' => {
                index += 1;
                continue;
            }
            _ => {}
        }
        let name_start = index;
        while index < open_tag.len() && !is_tag_delimiter(open_tag[index]) {
            index += 1;
        }
        let name_end = index;
        while index < open_tag.len() && open_tag[index].is_ascii_whitespace() {
            index += 1;
        }
        if open_tag.get(index) != Some(&b'=') {
            return None;
        }
        index += 1;
        while index < open_tag.len() && open_tag[index].is_ascii_whitespace() {
            index += 1;
        }
        let quote = *open_tag.get(index)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        index += 1;
        let value_start = index;
        while index < open_tag.len() && open_tag[index] != quote {
            index += 1;
        }
        let value_end = index;
        open_tag.get(index)?;
        index += 1;
        if &open_tag[name_start..name_end] == name {
            return Some((value_start, value_end));
        }
    }
}

fn is_tag_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'=' | b'>' | b'/')
}

fn push_escaped(output: &mut Vec<u8>, text: &str) {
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Node {
    Document,
    Body,
    Paragraph(usize),
    ParagraphProps(usize),
    Run(usize),
    RunProps(usize),
    Text(usize),
    /// An inline container whose tags and attributes are preserved verbatim
    /// while its children are treated as ordinary paragraph children. Only
    /// `w:hyperlink` uses it today.
    Transparent(usize),
    /// A table structure container (`w:tbl`). It owns one [`TableFrame`] so a
    /// cell paragraph can be dropped again when the table turns out to contain
    /// markup that cannot be traversed safely.
    Table(usize),
    /// A table row or cell (`w:tr`, `w:tc`). It only carries markup; children
    /// are dispatched like table children of the frame it names.
    TableGroup(usize),
    /// A block container inside a notes or comments part (`w:footnote`,
    /// `w:endnote`, `w:comment`). It owns one [`ContainerFrame`] so a container
    /// that cannot be traversed safely can be preserved whole.
    Container(usize),
    Opaque(Option<usize>),
}

#[derive(Clone, Copy)]
enum Parent {
    Root,
    Document,
    Body,
    Paragraph(usize),
    ParagraphProps(usize),
    Run(usize),
    RunProps(usize),
    Text,
    Transparent(usize),
    Table(usize),
    TableGroup(usize),
    Container(usize),
    Opaque(Option<usize>),
}

fn parent_of(node: Option<Node>) -> Parent {
    match node {
        None => Parent::Root,
        Some(Node::Document) => Parent::Document,
        Some(Node::Body) => Parent::Body,
        Some(Node::Paragraph(capture)) => Parent::Paragraph(capture),
        Some(Node::ParagraphProps(capture)) => Parent::ParagraphProps(capture),
        Some(Node::Run(capture)) => Parent::Run(capture),
        Some(Node::RunProps(capture)) => Parent::RunProps(capture),
        Some(Node::Text(_)) => Parent::Text,
        Some(Node::Transparent(capture)) => Parent::Transparent(capture),
        Some(Node::Table(frame)) => Parent::Table(frame),
        Some(Node::TableGroup(frame)) => Parent::TableGroup(frame),
        Some(Node::Container(frame)) => Parent::Container(frame),
        Some(Node::Opaque(capture)) => Parent::Opaque(capture),
    }
}

fn current_capture(nodes: &[Node]) -> Option<usize> {
    match nodes.last()? {
        Node::Paragraph(capture)
        | Node::ParagraphProps(capture)
        | Node::Run(capture)
        | Node::RunProps(capture)
        | Node::Text(capture)
        | Node::Transparent(capture) => Some(*capture),
        Node::Opaque(Some(capture)) => Some(*capture),
        Node::Opaque(None)
        | Node::Document
        | Node::Body
        | Node::Table(_)
        | Node::TableGroup(_)
        | Node::Container(_) => None,
    }
}

/// One `w:tbl` being traversed.
///
/// The marks record how many model paragraphs and templates existed before the
/// table started, so table-level markup that cannot be traversed safely can
/// remove the cell paragraphs again and keep the whole table verbatim.
struct TableFrame {
    paragraph_mark: usize,
    template_mark: usize,
    poisoned: bool,
}

/// One `w:footnote`, `w:endnote` or `w:comment` being traversed.
///
/// It mirrors [`TableFrame`]: the marks allow a container whose markup cannot be
/// traversed safely to be preserved whole, and `id` labels its warning and the
/// [`crate::ParagraphLocation`] of each paragraph inside it.
struct ContainerFrame {
    id: String,
    paragraph_mark: usize,
    template_mark: usize,
    poisoned: bool,
}

#[derive(Debug, Clone)]
struct ParagraphCapture {
    start: usize,
    qualified_name: String,
    /// `true` when the paragraph lives inside a `w:tc`, so warnings can name it
    /// as a table cell paragraph instead of a body paragraph.
    in_table: bool,
    editable: bool,
    runs: Vec<TextRun>,
    run_text: Option<String>,
    slots: Vec<TextSlot>,
    text: String,
}

impl ParagraphCapture {
    fn new(start: usize, qualified_name: String, in_table: bool) -> Self {
        Self {
            start,
            qualified_name,
            in_table,
            editable: true,
            runs: Vec::new(),
            run_text: None,
            slots: Vec::new(),
            text: String::new(),
        }
    }
}

struct TextDraft {
    capture: usize,
    open_tag_start: usize,
    open_tag_end: usize,
    text_start: usize,
    text: String,
}

struct Parser<'a> {
    reader: Reader<&'a [u8]>,
    nodes: Vec<Node>,
    scopes: Vec<Vec<(String, String)>>,
    captures: Vec<Option<ParagraphCapture>>,
    tables: Vec<TableFrame>,
    containers: Vec<ContainerFrame>,
    draft: Option<TextDraft>,
    templates: Vec<ParagraphTemplate>,
    warnings: Vec<FidelityWarning>,
    capabilities: BTreeSet<CapabilityId>,
    references: Vec<HeaderFooterReference>,
    document: Document,
    import: u64,
    /// Index of the part being parsed, used as [`ParagraphTemplate::part`].
    part: usize,
    /// Number of model paragraphs that already exist before this part, so
    /// paragraph identities stay global.
    first_index: usize,
    /// Which kind of part this is, which decides the accepted root element and
    /// the block-level grammar.
    part_kind: PartKind,
    /// Inline references that may stay inside an editable paragraph.
    coexistence: InlineCoexistence,
    /// Root element label used in warnings: `body`, `header`, `footer`,
    /// `footnote`, `endnote` or `comment`.
    block_label: &'static str,
    /// Which root element kind the part used, once one was seen.
    root_kind: Option<RootKind>,
    body_count: usize,
    body_closed: bool,
    document_closed: bool,
}

/// Which of the XML grammars a parsed part follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartKind {
    /// The main document: one `w:document` root with one `w:body`.
    Main,
    /// A header or footer part: `w:hdr`/`w:ftr` (or `w:document`) root.
    HeaderFooter,
    /// A footnotes or endnotes part: a `w:footnotes`/`w:endnotes` root whose
    /// children are note containers.
    Notes(NoteKind),
    /// A comments part: a `w:comments` root whose children are comment
    /// containers.
    Comments,
}

impl PartKind {
    /// Returns the note kind when this is a notes part.
    fn notes(self) -> Option<NoteKind> {
        match self {
            Self::Notes(kind) => Some(kind),
            Self::Main | Self::HeaderFooter | Self::Comments => None,
        }
    }

    /// Returns the root element of a notes or comments part.
    fn container_root(self) -> Option<&'static str> {
        match self {
            Self::Notes(kind) => Some(kind.root()),
            Self::Comments => Some("comments"),
            Self::Main | Self::HeaderFooter => None,
        }
    }

    /// Returns the element that wraps one note or comment of this part.
    fn container_element(self) -> Option<&'static str> {
        match self {
            Self::Notes(kind) => Some(kind.element()),
            Self::Comments => Some("comment"),
            Self::Main | Self::HeaderFooter => None,
        }
    }

    /// The label used as the warning subject of this part's paragraphs.
    const fn block_label(self) -> &'static str {
        match self {
            Self::Notes(NoteKind::Footnote) => "footnote",
            Self::Notes(NoteKind::Endnote) => "endnote",
            Self::Comments => "comment",
            Self::Main | Self::HeaderFooter => "body",
        }
    }
}

/// The shape of the root element of one parsed part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootKind {
    /// `w:document`, which contains exactly one `w:body` block container.
    Document,
    /// `w:hdr` or `w:ftr`, which is itself the block container.
    HeaderFooter,
    /// `w:footnotes`/`w:endnotes`/`w:comments`, whose block container holds
    /// note or comment containers.
    Container,
}

impl<'a> Parser<'a> {
    fn new(
        xml: &'a [u8],
        import: u64,
        first_index: usize,
        part: usize,
        role: PartRole,
        coexistence: InlineCoexistence,
    ) -> Self {
        // The three structures implemented in the first tranche are always part
        // of the effective scope; optional structures are added when detected.
        let capabilities = [
            CapabilityId::PlainBodyParagraphs,
            CapabilityId::CharacterStyles,
            CapabilityId::ParagraphStyles,
        ]
        .into_iter()
        .collect::<BTreeSet<_>>();
        let part_kind = match role {
            PartRole::Main => PartKind::Main,
            PartRole::Header(_) | PartRole::Footer(_) => PartKind::HeaderFooter,
            PartRole::Footnote => PartKind::Notes(NoteKind::Footnote),
            PartRole::Endnote => PartKind::Notes(NoteKind::Endnote),
            PartRole::Comment => PartKind::Comments,
        };
        Self {
            reader: Reader::from_reader(xml),
            nodes: Vec::new(),
            scopes: Vec::new(),
            captures: Vec::new(),
            tables: Vec::new(),
            containers: Vec::new(),
            draft: None,
            templates: Vec::new(),
            warnings: Vec::new(),
            capabilities,
            references: Vec::new(),
            document: Document::new(),
            import,
            part,
            first_index,
            part_kind,
            coexistence,
            block_label: part_kind.block_label(),
            root_kind: None,
            body_count: 0,
            body_closed: false,
            document_closed: false,
        }
    }

    fn parse(mut self) -> Result<FaithfulParse, DocxError> {
        loop {
            let event_start = position(&self.reader);
            let event = self.reader.read_event().map_err(xml_error)?;
            let event_end = position(&self.reader);
            match event {
                Event::Start(element) => self.on_start(&element, event_start, event_end)?,
                Event::Empty(element) => self.on_empty(&element, event_start, event_end)?,
                Event::End(_) => self.on_end(event_start, event_end)?,
                Event::Text(text) => self.on_text(&text)?,
                Event::GeneralRef(reference) => self.on_ref(&reference)?,
                Event::CData(cdata) => self.on_cdata(&cdata)?,
                Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
                Event::DocType(_) => {
                    return Err(invalid_package("DOCTYPE declarations are not allowed"));
                }
                Event::Eof => break,
            }
        }

        if !self.nodes.is_empty() {
            return Err(invalid_package("the part XML is incomplete"));
        }
        match self.root_kind {
            None => return Err(invalid_package(self.root_expectation())),
            Some(RootKind::Document) => {
                if self.body_count != 1 || !self.body_closed {
                    return Err(invalid_package("exactly one complete w:body is required"));
                }
                if !self.document_closed {
                    return Err(invalid_package(
                        "the w:document root is missing or incomplete",
                    ));
                }
            }
            Some(RootKind::HeaderFooter) => {
                if !self.body_closed {
                    return Err(invalid_package("the header or footer root is incomplete"));
                }
            }
            Some(RootKind::Container) => {
                if !self.body_closed {
                    return Err(invalid_package(
                        "the footnotes, endnotes or comments root is incomplete",
                    ));
                }
            }
        }
        if self.captures.iter().any(Option::is_some) {
            return Err(invalid_package("a part paragraph was not closed"));
        }
        Ok(FaithfulParse {
            document: self.document,
            paragraphs: self.templates,
            warnings: self.warnings,
            capabilities: self
                .capabilities
                .into_iter()
                .map(Capability::from_id)
                .collect(),
            references: self.references,
        })
    }

    fn root_expectation(&self) -> &'static str {
        match self.part_kind {
            PartKind::Main => "the root must be w:document in the WordprocessingML namespace",
            PartKind::HeaderFooter => {
                "the header/footer part root must be w:hdr, w:ftr or w:document in the WordprocessingML namespace"
            }
            PartKind::Notes(NoteKind::Footnote) => {
                "the footnotes part root must be w:footnotes in the WordprocessingML namespace"
            }
            PartKind::Notes(NoteKind::Endnote) => {
                "the endnotes part root must be w:endnotes in the WordprocessingML namespace"
            }
            PartKind::Comments => {
                "the comments part root must be w:comments in the WordprocessingML namespace"
            }
        }
    }

    fn on_start(
        &mut self,
        element: &BytesStart<'_>,
        start: usize,
        end: usize,
    ) -> Result<(), DocxError> {
        // Depth is the number of elements already open. The cap is checked before
        // any state for the new element is recorded, so a too-deep part fails
        // with the same error shape as any other malformed part.
        if self.nodes.len() >= MAX_XML_DEPTH {
            return Err(invalid_package(format!(
                "the part nests deeper than {MAX_XML_DEPTH} elements"
            )));
        }
        let (qualified_name, local, namespace) = self.declare(element)?;
        self.observe(&local, namespace.as_deref());
        self.observe_reference(element, &local, namespace.as_deref());
        let parent = parent_of(self.nodes.last().copied());

        if let Some(capture) = current_capture(&self.nodes) {
            if is_tracked_revision(&local) {
                self.mark_not_editable(
                    capture,
                    &format!("contains a tracked revision (<{qualified_name}>)"),
                );
            }
        }

        let node = match parent {
            Parent::Root => {
                if self.root_kind.is_some() || !is_word_namespace(namespace.as_deref()) {
                    return Err(invalid_package(self.root_expectation()));
                }
                match local.as_str() {
                    "document"
                        if matches!(self.part_kind, PartKind::Main | PartKind::HeaderFooter) =>
                    {
                        self.root_kind = Some(RootKind::Document);
                        Node::Document
                    }
                    "hdr" | "ftr" if self.part_kind == PartKind::HeaderFooter => {
                        self.root_kind = Some(RootKind::HeaderFooter);
                        self.block_label = if local == "hdr" { "header" } else { "footer" };
                        self.body_count += 1;
                        // A header/footer root is itself the block container, so
                        // its children are dispatched exactly like w:body
                        // children.
                        Node::Body
                    }
                    root if matches!(self.part_kind, PartKind::Notes(kind) if kind.root() == root) =>
                    {
                        // A notes part root is also the block container; its
                        // children are w:footnote/w:endnote containers.
                        self.root_kind = Some(RootKind::Container);
                        self.body_count += 1;
                        Node::Body
                    }
                    "comments" if self.part_kind == PartKind::Comments => {
                        // A comments part root is a block container as well; its
                        // children are w:comment containers.
                        self.root_kind = Some(RootKind::Container);
                        self.body_count += 1;
                        Node::Body
                    }
                    _ => return Err(invalid_package(self.root_expectation())),
                }
            }
            Parent::Document => {
                if local == "body" && is_word_namespace(namespace.as_deref()) {
                    self.body_count += 1;
                    if self.body_count != 1 {
                        return Err(invalid_package("w:body must appear exactly once"));
                    }
                    Node::Body
                } else {
                    // For example w:background. It is preserved but irrelevant
                    // to the editable body.
                    Node::Opaque(None)
                }
            }
            Parent::Body => {
                if self.part_kind.container_element().is_some() {
                    self.start_container_element(
                        element,
                        &local,
                        &qualified_name,
                        namespace.as_deref(),
                    )?
                } else if is_word_namespace(namespace.as_deref()) && local == "p" {
                    Node::Paragraph(self.new_paragraph(start, qualified_name, false))
                } else if is_word_namespace(namespace.as_deref()) && local == "tbl" {
                    Node::Table(self.new_table())
                } else if is_word_namespace(namespace.as_deref()) && local == "sectPr" {
                    Node::Opaque(None)
                } else {
                    self.warn_preserved_block(&qualified_name);
                    Node::Opaque(None)
                }
            }
            Parent::ParagraphProps(capture) | Parent::RunProps(capture) => {
                Node::Opaque(Some(capture))
            }
            // Children of a transparent container are decided exactly like
            // paragraph children, so a hyperlink's runs become plain text slots
            // while unsupported children still disable its host paragraph.
            Parent::Paragraph(capture) | Parent::Transparent(capture) => {
                self.start_paragraph_child(&local, namespace.as_deref(), capture)?
            }
            Parent::Table(frame) | Parent::TableGroup(frame) => {
                self.start_table_child(&local, &qualified_name, namespace.as_deref(), frame, start)?
            }
            Parent::Container(frame) => self.start_container_child(
                &local,
                &qualified_name,
                namespace.as_deref(),
                frame,
                start,
            )?,
            Parent::Run(capture) => {
                self.start_run_child(&local, namespace.as_deref(), capture, start, end)?
            }
            Parent::Text => {
                return Err(invalid_package("w:t must not contain elements"));
            }
            Parent::Opaque(capture) => Node::Opaque(capture),
        };

        self.nodes.push(node);
        Ok(())
    }

    fn on_empty(
        &mut self,
        element: &BytesStart<'_>,
        start: usize,
        end: usize,
    ) -> Result<(), DocxError> {
        let (qualified_name, local, namespace) = self.declare(element)?;
        self.observe(&local, namespace.as_deref());
        self.observe_reference(element, &local, namespace.as_deref());
        let parent = parent_of(self.nodes.last().copied());

        if let Some(capture) = current_capture(&self.nodes) {
            if is_tracked_revision(&local) {
                self.mark_not_editable(
                    capture,
                    &format!("contains a tracked revision (<{qualified_name}>)"),
                );
            }
        }

        match parent {
            Parent::Root => {
                // An empty `w:hdr`/`w:ftr` root is a legal, paragraph-free part
                // (for example an empty first-page header), so it becomes an
                // empty block container instead of an error. A notes or comments
                // part root may be empty in the same way.
                let empty_root = if self.part_kind == PartKind::HeaderFooter
                    && matches!(local.as_str(), "hdr" | "ftr")
                {
                    Some(RootKind::HeaderFooter)
                } else if self.part_kind.container_root() == Some(local.as_str()) {
                    Some(RootKind::Container)
                } else {
                    None
                };
                let Some(root_kind) = empty_root else {
                    return Err(invalid_package(self.root_expectation()));
                };
                if !is_word_namespace(namespace.as_deref()) || self.root_kind.is_some() {
                    return Err(invalid_package(self.root_expectation()));
                }
                self.root_kind = Some(root_kind);
                if root_kind == RootKind::HeaderFooter {
                    self.block_label = if local == "hdr" { "header" } else { "footer" };
                }
                self.body_count += 1;
                self.body_closed = true;
                self.scopes.pop();
                return Ok(());
            }
            Parent::Document => {
                if local == "body" && is_word_namespace(namespace.as_deref()) {
                    return Err(invalid_package("w:body must not be empty"));
                }
            }
            Parent::Body => {
                if let Some(container_element) = self.part_kind.container_element() {
                    // An empty `w:footnote`/`w:endnote`/`w:comment` contains no
                    // text and is preserved verbatim; any other element gets the
                    // block warning, exactly like an unknown body block.
                    let empty_container =
                        is_word_namespace(namespace.as_deref()) && local == container_element;
                    if !empty_container {
                        self.warn_preserved_block(&qualified_name);
                    }
                } else if is_word_namespace(namespace.as_deref()) && local == "p" {
                    self.add_empty_paragraph(start, end, qualified_name, false);
                } else if !(is_word_namespace(namespace.as_deref())
                    && matches!(local.as_str(), "tbl" | "sectPr"))
                {
                    self.warn_preserved_block(&qualified_name);
                }
            }
            Parent::Table(frame) | Parent::TableGroup(frame) => {
                self.empty_table_child(
                    &local,
                    &qualified_name,
                    namespace.as_deref(),
                    frame,
                    start,
                    end,
                );
            }
            Parent::Container(frame) => {
                self.empty_container_child(
                    &local,
                    &qualified_name,
                    namespace.as_deref(),
                    frame,
                    start,
                    end,
                );
            }
            Parent::Paragraph(capture) | Parent::Transparent(capture) => {
                self.empty_paragraph_child(&local, namespace.as_deref(), capture);
            }
            Parent::ParagraphProps(_) | Parent::RunProps(_) => {}
            Parent::Run(capture) => {
                self.empty_run_child(&local, namespace.as_deref(), capture);
            }
            Parent::Text => {
                return Err(invalid_package("w:t must not contain elements"));
            }
            Parent::Opaque(_) => {}
        }
        self.scopes.pop();
        Ok(())
    }

    fn on_end(&mut self, start: usize, end: usize) -> Result<(), DocxError> {
        let node = self
            .nodes
            .pop()
            .ok_or_else(|| invalid_package("unexpected closing element"))?;
        self.scopes.pop();
        match node {
            Node::Text(capture) => self.finish_text(capture, start),
            Node::Run(capture) => self.finish_run(capture),
            Node::Paragraph(capture) => self.finish_paragraph(capture, end),
            // Closing a transparent container needs no state change: every
            // child already contributed its text slot or its warning.
            Node::Transparent(_) => Ok(()),
            // Table containers only group markup; their cell paragraphs were
            // completed (or dropped) as they closed.
            Node::Table(_) | Node::TableGroup(_) => Ok(()),
            // A note or comment container only groups its paragraphs, which were
            // completed (or dropped) as they closed.
            Node::Container(_) => Ok(()),
            Node::Body => {
                if self.body_closed {
                    return Err(invalid_package("w:body must appear exactly once"));
                }
                self.body_closed = true;
                Ok(())
            }
            Node::Document => {
                self.document_closed = true;
                Ok(())
            }
            Node::ParagraphProps(_) | Node::RunProps(_) | Node::Opaque(_) => Ok(()),
        }
    }

    // A `Text` event never contains `&` since quick-xml 0.41: a reference arrives
    // as [`Event::GeneralRef`] and is resolved by [`on_ref`].
    fn on_text(&mut self, text: &BytesText<'_>) -> Result<(), DocxError> {
        let decoded = text.decode().map_err(xml_error_str)?.into_owned();
        self.push_text(&decoded)
    }

    fn on_ref(&mut self, reference: &BytesRef<'_>) -> Result<(), DocxError> {
        let decoded = decode_ref(reference).map_err(xml_error_str)?;
        self.push_text(&decoded)
    }

    fn on_cdata(&mut self, cdata: &quick_xml::events::BytesCData<'_>) -> Result<(), DocxError> {
        let decoded = cdata.decode().map_err(xml_error_str)?;
        self.push_text(&decoded)
    }

    fn push_text(&mut self, text: &str) -> Result<(), DocxError> {
        match self.nodes.last().copied() {
            Some(Node::Text(capture)) => {
                let draft = self
                    .draft
                    .as_mut()
                    .filter(|draft| draft.capture == capture)
                    .ok_or_else(|| invalid_package("text buffer is missing"))?;
                draft.text.push_str(text);
                Ok(())
            }
            Some(Node::Opaque(_)) => Ok(()),
            _ if text.chars().all(char::is_whitespace) => Ok(()),
            _ => Err(invalid_package(
                "non-whitespace text appears outside a w:t element",
            )),
        }
    }

    fn new_paragraph(&mut self, start: usize, qualified_name: String, in_table: bool) -> usize {
        let index = self.captures.len();
        self.captures
            .push(Some(ParagraphCapture::new(start, qualified_name, in_table)));
        index
    }

    fn add_empty_paragraph(
        &mut self,
        start: usize,
        end: usize,
        qualified_name: String,
        in_table: bool,
    ) {
        let index = self.new_paragraph(start, qualified_name.clone(), in_table);
        self.captures[index].take().expect("just inserted");
        let id = self.next_paragraph_id();
        self.document
            .push_paragraph(Paragraph::from_runs_with_id(Vec::new(), id));
        self.templates.push(ParagraphTemplate {
            id,
            part: self.part,
            container_id: self.current_container_id(),
            start,
            end,
            self_closing: true,
            qualified_name,
            original_text: String::new(),
            original_bounds: Vec::new(),
            slots: Vec::new(),
        });
    }

    /// Returns the identity of the next model paragraph of this import.
    ///
    /// The index is global across parts, so identities stay unique and ordered
    /// even though each part is parsed on its own.
    fn next_paragraph_id(&self) -> ParagraphId {
        ParagraphId::from_import(self.import, self.first_index + self.templates.len())
    }

    /// Starts one `w:tbl` frame, remembering the current model size so the
    /// table can be preserved verbatim if its markup cannot be traversed.
    fn new_table(&mut self) -> usize {
        let frame = self.tables.len();
        self.tables.push(TableFrame {
            paragraph_mark: self.document.paragraphs().len(),
            template_mark: self.templates.len(),
            poisoned: false,
        });
        frame
    }

    /// Returns the `w:id` of the innermost note or comment that is still open.
    ///
    /// The node stack is the authority here: a paragraph inside a table inside a
    /// note is still a note paragraph, while a paragraph of the main body, a
    /// header or a footer has no container ancestor.
    fn current_container_id(&self) -> Option<String> {
        self.nodes.iter().rev().find_map(|node| match node {
            Node::Container(frame) => self.containers.get(*frame).map(|frame| frame.id.clone()),
            _ => None,
        })
    }

    /// Starts one `w:footnote`, `w:endnote` or `w:comment` container inside a
    /// notes or comments part.
    ///
    /// A normal note or comment becomes a transparent block container like a
    /// table frame. The separator, continuation-separator and continuation-notice
    /// notes are numbering furniture, not note text: they stay byte-preserved
    /// and never contribute a template. A `w:comment` is never special. Anything
    /// else at that position is an unknown block and gets the same warning as an
    /// unknown body block.
    fn start_container_element(
        &mut self,
        element: &BytesStart<'_>,
        local: &str,
        qualified_name: &str,
        namespace: Option<&str>,
    ) -> Result<Node, DocxError> {
        let Some(container_element) = self.part_kind.container_element() else {
            return Err(invalid_package(
                "note or comment element outside a notes or comments part",
            ));
        };
        if !is_word_namespace(namespace) || local != container_element {
            self.warn_preserved_block(qualified_name);
            return Ok(Node::Opaque(None));
        }
        let id = self
            .namespaced_attribute(
                element,
                "id",
                &[TRANSITIONAL_WORD_NAMESPACE, STRICT_WORD_NAMESPACE],
            )
            .or_else(|| raw_attribute(element, "id"))
            .unwrap_or_default();
        if self.part_kind.notes().is_some() {
            let note_type = self.namespaced_attribute(
                element,
                "type",
                &[TRANSITIONAL_WORD_NAMESPACE, STRICT_WORD_NAMESPACE],
            );
            if is_special_note(note_type.as_deref(), &id) {
                return Ok(Node::Opaque(None));
            }
        }
        Ok(Node::Container(self.new_container(id)))
    }

    /// Starts one note or comment frame, remembering the current model size so
    /// the container can be preserved verbatim if its markup cannot be
    /// traversed.
    fn new_container(&mut self, id: String) -> usize {
        let frame = self.containers.len();
        self.containers.push(ContainerFrame {
            id,
            paragraph_mark: self.document.paragraphs().len(),
            template_mark: self.templates.len(),
            poisoned: false,
        });
        frame
    }

    /// Dispatches a child of a note or comment container.
    ///
    /// `w:p` becomes an ordinary model paragraph and `w:tbl` an ordinary table,
    /// so all paragraph, table and hyperlink rules are shared with the body.
    /// Anything else (a content control, custom XML, an alternative-format
    /// chunk) keeps the whole container verbatim.
    fn start_container_child(
        &mut self,
        local: &str,
        qualified_name: &str,
        namespace: Option<&str>,
        frame: usize,
        start: usize,
    ) -> Result<Node, DocxError> {
        if self.containers[frame].poisoned {
            return Ok(Node::Opaque(None));
        }
        if !is_word_namespace(namespace) {
            self.preserve_whole_container(
                frame,
                &format!("contains non-Word markup (<{qualified_name}>)"),
            );
            return Ok(Node::Opaque(None));
        }
        match local {
            "p" => Ok(Node::Paragraph(self.new_paragraph(
                start,
                qualified_name.to_owned(),
                false,
            ))),
            "tbl" => Ok(Node::Table(self.new_table())),
            other => {
                self.preserve_whole_container(frame, &unsupported_container_message(other));
                Ok(Node::Opaque(None))
            }
        }
    }

    fn empty_container_child(
        &mut self,
        local: &str,
        qualified_name: &str,
        namespace: Option<&str>,
        frame: usize,
        start: usize,
        end: usize,
    ) {
        if self.containers[frame].poisoned {
            return;
        }
        if !is_word_namespace(namespace) {
            self.preserve_whole_container(
                frame,
                &format!("contains non-Word markup (<{qualified_name}>)"),
            );
            return;
        }
        match local {
            "p" => self.add_empty_paragraph(start, end, qualified_name.to_owned(), false),
            "tbl" => {}
            other => self.preserve_whole_container(frame, &unsupported_container_message(other)),
        }
    }

    /// Keeps one whole note or comment out of the model.
    ///
    /// The paragraphs that were already collected are removed again, so the
    /// container stays entirely inside the byte gap between two templates and the
    /// save copies it verbatim.
    fn preserve_whole_container(&mut self, frame: usize, detail: &str) {
        let (paragraph_mark, template_mark, subject) = {
            let state = &mut self.containers[frame];
            if state.poisoned {
                return;
            }
            state.poisoned = true;
            let label = self.block_label;
            let subject = if state.id.is_empty() {
                format!("{label} {}", frame + 1)
            } else {
                format!("{label} {}", state.id)
            };
            (state.paragraph_mark, state.template_mark, subject)
        };
        self.document.paragraphs_mut().truncate(paragraph_mark);
        self.templates.truncate(template_mark);
        let label = self.block_label;
        self.warnings.push(FidelityWarning::new(format!(
            "{subject} {detail}; the whole {label} is preserved unchanged and is not editable"
        )));
    }

    /// Warns that one block element of the current part stays verbatim.
    fn warn_preserved_block(&mut self, qualified_name: &str) {
        let label = self.block_label;
        self.warnings.push(FidelityWarning::new(format!(
            "{label} block <{qualified_name}> is preserved unchanged and is not editable"
        )));
    }

    /// Dispatches a child of a table structure container.
    ///
    /// `w:p` becomes an ordinary model paragraph, nested tables and rows/cells
    /// stay transparent, and the non-text table property groups stay opaque.
    /// Anything else keeps the whole enclosing table verbatim.
    fn start_table_child(
        &mut self,
        local: &str,
        qualified_name: &str,
        namespace: Option<&str>,
        frame: usize,
        start: usize,
    ) -> Result<Node, DocxError> {
        if self.tables[frame].poisoned {
            return Ok(Node::Opaque(None));
        }
        if !is_word_namespace(namespace) {
            self.preserve_whole_table(
                frame,
                &format!("contains non-Word markup (<{qualified_name}>)"),
            );
            return Ok(Node::Opaque(None));
        }
        match local {
            "p" => Ok(Node::Paragraph(self.new_paragraph(
                start,
                qualified_name.to_owned(),
                true,
            ))),
            "tbl" => Ok(Node::Table(self.new_table())),
            "tr" | "tc" => Ok(Node::TableGroup(frame)),
            other if table_markup(other) => Ok(Node::Opaque(None)),
            other => {
                self.preserve_whole_table(frame, &unsupported_table_message(other));
                Ok(Node::Opaque(None))
            }
        }
    }

    fn empty_table_child(
        &mut self,
        local: &str,
        qualified_name: &str,
        namespace: Option<&str>,
        frame: usize,
        start: usize,
        end: usize,
    ) {
        if self.tables[frame].poisoned {
            return;
        }
        if !is_word_namespace(namespace) {
            self.preserve_whole_table(
                frame,
                &format!("contains non-Word markup (<{qualified_name}>)"),
            );
            return;
        }
        match local {
            "p" => self.add_empty_paragraph(start, end, qualified_name.to_owned(), true),
            "tbl" | "tr" | "tc" => {}
            other if table_markup(other) => {}
            other => self.preserve_whole_table(frame, &unsupported_table_message(other)),
        }
    }

    /// Keeps one whole table out of the model.
    ///
    /// The cell paragraphs that were already collected are removed again, so
    /// the table stays entirely inside the byte gap between two templates and
    /// the save copies it verbatim.
    fn preserve_whole_table(&mut self, frame: usize, detail: &str) {
        let state = &mut self.tables[frame];
        if state.poisoned {
            return;
        }
        state.poisoned = true;
        let paragraph_mark = state.paragraph_mark;
        let template_mark = state.template_mark;
        self.document.paragraphs_mut().truncate(paragraph_mark);
        self.templates.truncate(template_mark);
        let ordinal = frame + 1;
        self.warnings.push(FidelityWarning::new(format!(
            "table {ordinal} {detail}; the whole table is preserved unchanged and is not editable"
        )));
    }

    fn start_paragraph_child(
        &mut self,
        local: &str,
        namespace: Option<&str>,
        capture: usize,
    ) -> Result<Node, DocxError> {
        let Some(state) = self.captures[capture].as_ref() else {
            return Err(invalid_package("paragraph state is missing"));
        };
        if !state.editable {
            return Ok(Node::Opaque(Some(capture)));
        }
        if !is_word_namespace(namespace) {
            self.mark_not_editable(capture, &format!("contains non-Word markup (<{local}>)"));
            return Ok(Node::Opaque(Some(capture)));
        }
        match local {
            "pPr" => Ok(Node::ParagraphProps(capture)),
            "r" => {
                let state = self.captures[capture].as_mut().expect("checked above");
                if state.run_text.is_some() {
                    return Err(invalid_package("nested w:r elements are invalid"));
                }
                state.run_text = Some(String::new());
                Ok(Node::Run(capture))
            }
            "proofErr" | "lastRenderedPageBreak" => Ok(Node::Opaque(Some(capture))),
            // A hyperlink is a transparent container: the element and its
            // attributes (`r:id`, `w:anchor`, `w:history`) are preserved
            // byte-for-byte outside every text slot, while its runs enter the
            // text model like ordinary runs. The link text is therefore
            // editable and part of the paragraph text.
            "hyperlink" if CapabilityId::Hyperlinks.allows_coexistence() => {
                Ok(Node::Transparent(capture))
            }
            // Bookmark and comment-anchor markup is preserved verbatim inside an
            // editable paragraph; only the surrounding runs enter the text
            // model. The capability table decides whether a structure may
            // coexist with editable text. A comment reference coexists only when
            // the comments part was imported, like a note reference.
            "commentReference" if self.coexistence.comments() => Ok(Node::Opaque(Some(capture))),
            other if coexisting_inline(other) => Ok(Node::Opaque(Some(capture))),
            other => {
                self.mark_not_editable(capture, &unsupported_message(other));
                Ok(Node::Opaque(Some(capture)))
            }
        }
    }

    fn empty_paragraph_child(&mut self, local: &str, namespace: Option<&str>, capture: usize) {
        let Some(state) = self.captures[capture].as_ref() else {
            return;
        };
        if !state.editable {
            return;
        }
        if !is_word_namespace(namespace) {
            self.mark_not_editable(capture, &format!("contains non-Word markup (<{local}>)"));
            return;
        }
        match local {
            "pPr" | "r" | "proofErr" | "lastRenderedPageBreak" => {}
            "commentReference" if self.coexistence.comments() => {}
            other if coexisting_inline(other) => {}
            other => self.mark_not_editable(capture, &unsupported_message(other)),
        }
    }

    fn start_run_child(
        &mut self,
        local: &str,
        namespace: Option<&str>,
        capture: usize,
        start: usize,
        end: usize,
    ) -> Result<Node, DocxError> {
        let Some(state) = self.captures[capture].as_ref() else {
            return Err(invalid_package("run state is missing"));
        };
        if !state.editable {
            return Ok(Node::Opaque(Some(capture)));
        }
        if !is_word_namespace(namespace) {
            self.mark_not_editable(capture, &format!("contains non-Word markup (<{local}>)"));
            return Ok(Node::Opaque(Some(capture)));
        }
        match local {
            "rPr" => Ok(Node::RunProps(capture)),
            "t" => {
                if self.draft.is_some() {
                    return Err(invalid_package("nested w:t elements are invalid"));
                }
                let text_start = self.captures[capture]
                    .as_ref()
                    .expect("checked above")
                    .text
                    .len();
                self.draft = Some(TextDraft {
                    capture,
                    open_tag_start: start,
                    open_tag_end: end,
                    text_start,
                    text: String::new(),
                });
                Ok(Node::Text(capture))
            }
            "lastRenderedPageBreak"
            | "bookmarkStart"
            | "bookmarkEnd"
            | "proofErr"
            | "annotationRef"
            // The reference mark of a note (`w:footnoteRef`/`w:endnoteRef`) and
            // the separator marks are numbering furniture: they carry no text
            // and are copied byte-for-byte, so the text next to them stays
            // editable.
            | "footnoteRef"
            | "endnoteRef"
            | "separator"
            | "continuationSeparator" => Ok(Node::Opaque(Some(capture))),
            "footnoteReference" | "endnoteReference" if self.note_reference_coexists(local) => {
                Ok(Node::Opaque(Some(capture)))
            }
            "commentReference" if self.coexistence.comments() => Ok(Node::Opaque(Some(capture))),
            other => {
                self.mark_not_editable(capture, &unsupported_message(other));
                Ok(Node::Opaque(Some(capture)))
            }
        }
    }

    fn empty_run_child(&mut self, local: &str, namespace: Option<&str>, capture: usize) {
        let Some(state) = self.captures[capture].as_ref() else {
            return;
        };
        if !state.editable {
            return;
        }
        if !is_word_namespace(namespace) {
            self.mark_not_editable(capture, &format!("contains non-Word markup (<{local}>)"));
            return;
        }
        match local {
            "rPr"
            | "t"
            | "lastRenderedPageBreak"
            | "bookmarkStart"
            | "bookmarkEnd"
            | "proofErr"
            | "annotationRef"
            | "footnoteRef"
            | "endnoteRef"
            | "separator"
            | "continuationSeparator" => {}
            "footnoteReference" | "endnoteReference" if self.note_reference_coexists(local) => {}
            "commentReference" if self.coexistence.comments() => {}
            other => self.mark_not_editable(capture, &unsupported_message(other)),
        }
    }

    /// Returns `true` when the note reference `local` may stay inside an
    /// editable paragraph.
    ///
    /// The reference is only a marker whose text lives in the notes part: once
    /// that part is imported for editing the marker is preserved byte-for-byte
    /// and the paragraph stays editable. When it is not imported the reference
    /// keeps its host paragraph out of the model, exactly as before.
    fn note_reference_coexists(&self, local: &str) -> bool {
        let kind = match local {
            "footnoteReference" => NoteKind::Footnote,
            "endnoteReference" => NoteKind::Endnote,
            _ => return false,
        };
        self.coexistence.notes_allows(kind)
    }

    fn finish_run(&mut self, capture: usize) -> Result<(), DocxError> {
        let Some(state) = self.captures[capture].as_mut() else {
            return Err(invalid_package("run state is missing"));
        };
        let Some(text) = state.run_text.take() else {
            return Err(invalid_package("run text buffer is missing"));
        };
        if state.editable && !text.is_empty() {
            state.runs.push(TextRun::new(text));
        }
        Ok(())
    }

    fn finish_text(&mut self, capture: usize, content_end: usize) -> Result<(), DocxError> {
        let draft = self
            .draft
            .take()
            .filter(|draft| draft.capture == capture)
            .ok_or_else(|| invalid_package("text buffer is missing"))?;
        let state = self
            .captures
            .get_mut(capture)
            .and_then(Option::as_mut)
            .ok_or_else(|| invalid_package("paragraph state is missing"))?;
        if !state.editable {
            return Ok(());
        }
        if content_end < draft.open_tag_end {
            return Err(invalid_package("text-node mapping is not ordered"));
        }
        state.text.push_str(&draft.text);
        if let Some(run_text) = state.run_text.as_mut() {
            run_text.push_str(&draft.text);
        }
        state.slots.push(TextSlot {
            open_tag_start: draft.open_tag_start,
            open_tag_end: draft.open_tag_end,
            content_end,
            text_start: draft.text_start,
            text: draft.text,
        });
        Ok(())
    }

    fn finish_paragraph(&mut self, capture: usize, end: usize) -> Result<(), DocxError> {
        let state = self.captures[capture]
            .take()
            .ok_or_else(|| invalid_package("paragraph state is missing"))?;
        if state.run_text.is_some() {
            return Err(invalid_package("w:p closed while w:r was open"));
        }
        if self.draft.is_some() {
            return Err(invalid_package("w:p closed while w:t was open"));
        }
        if !state.editable {
            return Ok(());
        }
        let id = self.next_paragraph_id();
        let bounds = paragraph_bounds(&state.slots, state.text.len());
        let paragraph = match &bounds {
            Some(bounds) => Paragraph::from_runs_with_id_and_bounds(state.runs, id, bounds.clone()),
            None => Paragraph::from_runs_with_id(state.runs, id),
        };
        self.document.push_paragraph(paragraph);
        self.templates.push(ParagraphTemplate {
            id,
            part: self.part,
            container_id: self.current_container_id(),
            start: state.start,
            end,
            self_closing: false,
            qualified_name: state.qualified_name,
            original_text: state.text,
            original_bounds: bounds.unwrap_or_default(),
            slots: state.slots,
        });
        Ok(())
    }

    /// Records which optional structure an element represents.
    ///
    /// Detection is independent of the edit decision: a structure can be
    /// detected and still leave its surrounding text editable (bookmarks,
    /// comment anchors) or keep the paragraph out of the model (fields,
    /// revisions, drawings, equations).
    fn observe(&mut self, local: &str, namespace: Option<&str>) {
        if let Some(id) = capability_of(local, namespace) {
            self.capabilities.insert(id);
        }
    }

    /// Records the `w:sectPr` header and footer references of the main
    /// document so the package layer can resolve them to parts.
    ///
    /// The reference id lives in the package relationships namespace and the
    /// kind in the WordprocessingML namespace; both are resolved through the
    /// namespace scopes, so any prefix spelling works.
    fn observe_reference(
        &mut self,
        element: &BytesStart<'_>,
        local: &str,
        namespace: Option<&str>,
    ) {
        let is_header = match local {
            "headerReference" => true,
            "footerReference" => false,
            _ => return,
        };
        if !is_word_namespace(namespace) {
            return;
        }
        let Some(id) = self.namespaced_attribute(
            element,
            "id",
            &[
                TRANSITIONAL_RELATIONSHIPS_NAMESPACE,
                STRICT_RELATIONSHIPS_NAMESPACE,
            ],
        ) else {
            let label = if is_header { "header" } else { "footer" };
            self.warnings.push(FidelityWarning::new(format!(
                "a {label} reference in the main document has no r:id attribute and cannot be resolved; that {label} is preserved unchanged and is not editable"
            )));
            return;
        };
        let kind = self
            .namespaced_attribute(
                element,
                "type",
                &[TRANSITIONAL_WORD_NAMESPACE, STRICT_WORD_NAMESPACE],
            )
            .as_deref()
            .map_or(
                HeaderFooterKind::Default,
                HeaderFooterKind::from_reference_type,
            );
        self.references.push(HeaderFooterReference {
            id,
            is_header,
            kind,
        });
    }

    /// Returns the value of an attribute by local name when its prefix resolves
    /// to one of `namespaces`.
    fn namespaced_attribute(
        &self,
        element: &BytesStart<'_>,
        local: &str,
        namespaces: &[&str],
    ) -> Option<String> {
        for attribute in element.attributes().with_checks(false) {
            let Ok(attribute) = attribute else {
                continue;
            };
            let Ok(key) = std::str::from_utf8(attribute.key.as_ref()) else {
                continue;
            };
            let (prefix, name) = key.split_once(':').unwrap_or(("", key));
            if name != local {
                continue;
            }
            let Some(namespace) = resolve_namespace(prefix, &self.scopes) else {
                continue;
            };
            if !namespaces.contains(&namespace) {
                continue;
            }
            return attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(std::borrow::Cow::into_owned);
        }
        None
    }

    fn mark_not_editable(&mut self, capture: usize, message: &str) {
        let Some(state) = self.captures.get_mut(capture).and_then(Option::as_mut) else {
            return;
        };
        if !state.editable {
            return;
        }
        state.editable = false;
        let label = self.block_label;
        let subject = if state.in_table {
            "table cell paragraph".to_owned()
        } else if label == "body" {
            "body paragraph".to_owned()
        } else {
            format!("{label} paragraph")
        };
        let ordinal = capture + 1;
        self.warnings.push(FidelityWarning::new(format!(
            "{subject} {ordinal} {message}; it is preserved unchanged and is not editable"
        )));
    }

    fn declare(
        &mut self,
        element: &BytesStart<'_>,
    ) -> Result<(String, String, Option<String>), DocxError> {
        let qualified_name = std::str::from_utf8(element.name().as_ref())
            .map_err(xml_error_str)?
            .to_owned();
        let declarations = namespace_declarations(element)?;
        self.scopes.push(declarations);
        let (prefix, local) = qualified_name
            .split_once(':')
            .map_or(("", qualified_name.as_str()), |(prefix, local)| {
                (prefix, local)
            });
        let namespace = resolve_namespace(prefix, &self.scopes).map(str::to_owned);
        let local = local.to_owned();
        Ok((qualified_name, local, namespace))
    }
}

fn namespace_declarations(element: &BytesStart<'_>) -> Result<Vec<(String, String)>, DocxError> {
    let mut declarations = Vec::new();
    let mut count = 0_usize;
    for attribute in element.attributes().with_checks(true) {
        // The duplicate-name check inside the iterator is quadratic in the number
        // of attributes (RUSTSEC-2026-0194), so a crafted element is rejected
        // instead of being scanned to the end.
        count += 1;
        if count > MAX_XML_ATTRIBUTES {
            return Err(invalid_package(format!(
                "an element declares more than {MAX_XML_ATTRIBUTES} attributes"
            )));
        }
        let attribute = attribute.map_err(xml_error_str)?;
        let key = std::str::from_utf8(attribute.key.as_ref()).map_err(xml_error_str)?;
        let prefix = if key == "xmlns" {
            Some("")
        } else {
            key.strip_prefix("xmlns:")
        };
        if let Some(prefix) = prefix {
            let value = attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(xml_error_str)?
                .into_owned();
            declarations.push((prefix.to_owned(), value));
        }
    }
    Ok(declarations)
}

fn resolve_namespace<'b>(prefix: &str, scopes: &'b [Vec<(String, String)>]) -> Option<&'b str> {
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

/// Maps an element to the optional structure it represents, if any.
///
/// Equations are namespaced in the OMML namespace, so their local name is
/// matched for every namespace; all other structures are WordprocessingML.
fn capability_of(local: &str, namespace: Option<&str>) -> Option<CapabilityId> {
    if !is_word_namespace(namespace) {
        return matches!(local, "oMath" | "oMathPara").then_some(CapabilityId::Equations);
    }
    match local {
        "hyperlink" => Some(CapabilityId::Hyperlinks),
        "bookmarkStart" | "bookmarkEnd" => Some(CapabilityId::Bookmarks),
        "numPr" => Some(CapabilityId::SimpleLists),
        "tbl" => Some(CapabilityId::Tables),
        "headerReference" | "footerReference" => Some(CapabilityId::HeaderFooterText),
        "footnoteReference" | "endnoteReference" => Some(CapabilityId::FootnotesEndnotes),
        "commentRangeStart" | "commentRangeEnd" | "commentReference" => {
            Some(CapabilityId::Comments)
        }
        "fldSimple" | "fldChar" | "instrText" => Some(CapabilityId::Fields),
        "drawing" | "pict" | "object" => Some(CapabilityId::Drawings),
        "oMath" | "oMathPara" => Some(CapabilityId::Equations),
        _ if is_tracked_revision(local) => Some(CapabilityId::TrackedRevisions),
        _ => None,
    }
}

/// Returns `true` when an inline paragraph-level structure may stay inside an
/// editable paragraph.
///
/// The decision comes from the capability table: an `Unsupported` structure
/// always forces its host paragraph out of the model, while `Editable` and
/// `PreservedReadOnly` structures coexist with editable text.
fn coexisting_inline(local: &str) -> bool {
    let id = match local {
        "hyperlink" => CapabilityId::Hyperlinks,
        "bookmarkStart" | "bookmarkEnd" => CapabilityId::Bookmarks,
        "commentRangeStart" | "commentRangeEnd" => CapabilityId::Comments,
        _ => return false,
    };
    id.allows_coexistence()
}

fn is_tracked_revision(local: &str) -> bool {
    matches!(
        local,
        "ins"
            | "del"
            | "moveFrom"
            | "moveTo"
            | "delText"
            | "pPrChange"
            | "rPrChange"
            | "sectPrChange"
            | "tblPrChange"
            | "trPrChange"
            | "tcPrChange"
            | "numberingChange"
    )
}

/// Returns `true` for the table-level elements that carry markup only.
///
/// They are preserved byte-for-byte. `w:tblPr`, `w:tblGrid` (including
/// `w:gridCol`), `w:tblPrEx`, `w:trPr` and `w:tcPr` hold widths, merges,
/// borders, shading, shadows and table styles; the range markers are
/// paragraph-independent anchors that may legally sit between cell paragraphs.
fn table_markup(local: &str) -> bool {
    matches!(
        local,
        "tblPr"
            | "tblGrid"
            | "tblPrEx"
            | "trPr"
            | "tcPr"
            | "sectPr"
            | "bookmarkStart"
            | "bookmarkEnd"
            | "commentRangeStart"
            | "commentRangeEnd"
            | "permStart"
            | "permEnd"
            | "proofErr"
            | "lastRenderedPageBreak"
    )
}

/// Names the table-level structure that keeps a whole table out of the model.
fn unsupported_table_message(local: &str) -> String {
    let category = match local {
        "sdt" => "a content control",
        "customXml" => "custom XML markup",
        "sdtContent" => "a content control",
        "altChunk" => "an embedded alternative-format chunk",
        "hyperlink" => "a block-level hyperlink",
        _ => "unsupported markup",
    };
    format!("contains {category} (<w:{local}>)")
}

/// Names the note- or comment-level structure that keeps a whole container out
/// of the model.
fn unsupported_container_message(local: &str) -> String {
    let category = if is_tracked_revision(local) {
        "a tracked revision"
    } else {
        match local {
            "sdt" | "sdtContent" => "a content control",
            "customXml" => "custom XML markup",
            "altChunk" => "an embedded alternative-format chunk",
            "footnoteReference" | "endnoteReference" => "a note reference",
            "commentReference" | "commentRangeStart" | "commentRangeEnd" => "a comment reference",
            _ => "unsupported markup",
        }
    };
    format!("contains {category} (<w:{local}>)")
}

/// Returns `true` for the notes that carry numbering furniture instead of note
/// text.
///
/// Word marks the separator, continuation separator and continuation notice
/// with `w:type`, and reserves the ids -1 (separator) and 0 (continuation
/// separator) for them. Neither the type nor the id is ever a model paragraph:
/// the bytes stay where they are.
fn is_special_note(note_type: Option<&str>, id: &str) -> bool {
    if let Some(note_type) = note_type {
        let normalized = note_type.to_ascii_lowercase();
        if matches!(
            normalized.as_str(),
            "separator" | "continuationseparator" | "continuationnotice"
        ) {
            return true;
        }
    }
    matches!(id.trim().parse::<i64>(), Ok(-1 | 0))
}

/// Returns an attribute value by local name, ignoring its prefix and namespace.
///
/// This is only a fallback for producers that omit the `w:` prefix on note
/// attributes; namespaced attributes are read through the namespace scopes.
fn raw_attribute(element: &BytesStart<'_>, local: &str) -> Option<String> {
    for attribute in element.attributes().with_checks(false) {
        let Ok(attribute) = attribute else {
            continue;
        };
        let Ok(key) = std::str::from_utf8(attribute.key.as_ref()) else {
            continue;
        };
        if local_name(key) != local {
            continue;
        }
        return attribute
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .ok()
            .map(std::borrow::Cow::into_owned);
    }
    None
}

fn unsupported_message(local: &str) -> String {
    let category = match local {
        "fldChar" | "fldSimple" | "instrText" => "a field",
        "drawing" | "pict" | "object" => "a drawing or embedded object",
        "hyperlink" => "a hyperlink",
        "oMath" | "oMathPara" => "an equation",
        "sdt" | "smartTag" | "customXml" => "structured document content",
        "tab" | "br" | "cr" => "an inline tab or line break",
        "sym" => "a symbol",
        "footnoteReference" | "endnoteReference" => "a note reference",
        "commentReference" => "a comment reference",
        _ => "unsupported markup",
    };
    format!("contains {category} (<w:{local}>)")
}

fn position<R>(reader: &Reader<R>) -> usize {
    usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX)
}

fn xml_error(error: quick_xml::Error) -> DocxError {
    DocxError::InvalidXml {
        part: PART.to_owned(),
        reason: error.to_string(),
    }
}

/// Resolves one general reference event into the text it stands for.
///
/// Character references resolve to a single character; named references are
/// accepted only when predefined by XML. Anything else is an error, so an
/// undeclared entity never smuggles text into a paragraph.
fn decode_ref(reference: &BytesRef<'_>) -> Result<String, DocxError> {
    if let Some(character) = reference.resolve_char_ref().map_err(xml_error)? {
        return Ok(character.to_string());
    }
    let name = reference.decode().map_err(xml_error_str)?;
    match quick_xml::escape::resolve_xml_entity(&name) {
        Some(value) => Ok(value.to_owned()),
        None => Err(DocxError::InvalidXml {
            part: PART.to_owned(),
            reason: format!("unrecognized entity `{name}`"),
        }),
    }
}

fn xml_error_str(error: impl std::fmt::Display) -> DocxError {
    DocxError::InvalidXml {
        part: PART.to_owned(),
        reason: error.to_string(),
    }
}

fn invalid_package(reason: impl Into<String>) -> DocxError {
    DocxError::InvalidPackage {
        part: PART.to_owned(),
        reason: reason.into(),
    }
}
