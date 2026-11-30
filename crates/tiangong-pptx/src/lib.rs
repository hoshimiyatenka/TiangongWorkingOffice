// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! UI-independent PPTX (PresentationML/OPC) import and fidelity editing for
//! Tiangong Office.
//!
//! [`import_pptx`] and [`import_pptx_file`] return an [`ImportedPptx`] that
//! holds an in-memory snapshot of the original package plus a structured
//! [`Presentation`]:
//!
//! - the slide size and the slides in `p:sldIdLst` order, each with its hidden
//!   flag, z-ordered shapes, notes and relationships;
//! - per shape, identity, placeholder reference, transform (offset, extent,
//!   rotation), text body or picture/group/graphic-frame details; a shape kind
//!   this tranche does not model is kept as [`Shape::Unsupported`] with its
//!   identity and location;
//! - per text body, paragraphs and runs with level, alignment, bold, italic,
//!   size, color and Latin typeface; `<a:br>` line breaks are runs whose text
//!   is `"\n"`;
//! - the slide → layout → master → theme chain, the presentation's masters and
//!   notes master, the notes master relationship, and the theme color scheme
//!   and major/minor Latin typefaces.
//!
//! # Part resolution
//!
//! The presentation part is resolved through `_rels/.rels` (`officeDocument`,
//! transitional and strict relationship types) and `[Content_Types].xml` must
//! declare a presentation main content type. Slides, layouts, masters, notes and
//! themes are resolved through relationships only, never by conventional part
//! names, so packages with custom part names import normally.
//!
//! # Scope
//!
//! Import is read-only: nothing is written and nothing is rendered. Pictures,
//! charts, SmartArt, OLE objects, audio/video media, ink, comments, VBA and
//! external links are recorded as [`PreservedPart`]s and reported through
//! [`ImportedPptx::warnings`]; their bytes stay in the snapshot.
//!
//! [`PptxEditor`] opens an import for fidelity editing. It replaces shape text,
//! moves, resizes and rotates top-level shapes, deletes, reorders and duplicates
//! slides, and replaces the bytes of a media part a picture references. Every
//! edit is a byte-range patch of the original part, and a save copies every part
//! the editor did not rewrite, so masters, layouts, themes, notes, charts,
//! animations and transitions are reproduced byte-for-byte. Structures outside
//! that scope stay read-only and an edit that targets them is refused with
//! [`PptxEditError::Unsupported`].
//!
//! # Limits, hostile packages and failures
//!
//! Importing is safe for untrusted input. Before any part is decompressed the
//! ZIP container must pass a budget check (at most 4096 entries, at most 1 GiB
//! of declared uncompressed bytes in total, no entry declaring more than 1000:1
//! its compressed size, and a package file of at most 1 GiB). Every parsed part
//! is then capped by its declared size and by the number of bytes actually
//! decompressed (see [`limits`]), and its XML tree is bounded by
//! [`limits::MAX_XML_DEPTH`] and [`limits::MAX_XML_ELEMENTS`]. A part that
//! contains a DOCTYPE declaration, a processing instruction or an undeclared
//! entity is rejected, so entity expansion and external references are
//! impossible. Relationship targets are resolved to package-internal part names:
//! `..`, absolute paths, backslashes, query strings and fragments are rejected,
//! and an external slide target fails the import instead of being fetched while
//! any other external target is recorded and never opened.
//!
//! Malformed input is reported as [`PptxError::InvalidPackage`] or
//! [`PptxError::InvalidXml`]; optional parts that are missing or malformed
//! (notes, layouts, masters, themes) and unsupported features are warnings and
//! never fail an import. Nothing panics. The threat model, the per-crate cap
//! table and the remaining risks are documented in
//! `docs/workflows/R-security.md`.
//!
//! # Preservation
//!
//! [`ImportedPptx::package`] is byte-identical to the input, and
//! [`PptxEditor::package`] copies every part the editor did not rewrite, which
//! is what "未支持对象原样保留" requires. Only the presentation part, its
//! relationship part, `[Content_Types].xml`, edited slides, duplicated slides,
//! media with replaced bytes and the parts that exist only for a deleted slide
//! are ever rewritten.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod atomic;
mod edit_error;
mod editor;
mod error;
mod import;
mod model;
mod package;
mod presentation;
mod raw;
mod shape;
mod text;
mod theme;
mod xml;

pub use edit_error::PptxEditError;
pub use editor::{PptxEditor, ShapeEditability, ShapeGeometryEdit};
pub use error::{PptxError, PptxWarning};
pub use import::{ImportedPptx, import_pptx, import_pptx_file};
pub use model::{
    AutoShape, Background, Color, Emu, GraphicFrame, GraphicFrameKind, GroupShape, LayoutRef,
    MasterRef, Notes, NotesMasterRef, Paragraph, Picture, Placeholder, Point, PptxRelationship,
    PptxRelationshipKind, Presentation, PreservedPart, PreservedPartKind, Run, RunKind,
    RunProperties, Shape, ShapeCommon, ShapeKind, Size, Slide, SlideSize, TargetMode,
    TextAlignment, TextBody, Theme, ThemeColor, ThemeColors, Transform, UnsupportedShape,
};

/// Uncompressed size caps applied while importing a PPTX package.
///
/// A cap is enforced twice for every part the importer reads: against the size
/// declared in the ZIP central directory and against the number of bytes
/// actually decompressed. A part that exceeds its cap produces
/// [`PptxError::InvalidPackage`] with the part name. Preserved media is never
/// decompressed; its declared size is checked against `MEDIA_BYTES` and an
/// oversized part only produces a warning.
///
/// The container itself is bounded as well, before any part is decompressed: at
/// most [`limits::MAX_ZIP_ENTRIES`] entries, at most [`limits::MAX_DECLARED_PACKAGE_BYTES`]
/// declared uncompressed bytes in total, no entry above
/// [`limits::MAX_ENTRY_COMPRESSION_RATIO`]:1, unique entry names, and a package file of
/// at most [`limits::MAX_PACKAGE_BYTES`]. Each parsed XML part is additionally bounded
/// by [`limits::MAX_XML_DEPTH`] and [`limits::MAX_XML_ELEMENTS`]. See
/// `docs/workflows/R-security.md`.
pub mod limits {
    /// `[Content_Types].xml`.
    pub const CONTENT_TYPES_BYTES: u64 = 1024 * 1024;
    /// Any `.rels` part: root, presentation, slide, layout, master and notes.
    pub const RELATIONSHIPS_BYTES: u64 = 1024 * 1024;
    /// The presentation part (typically `ppt/presentation.xml`).
    pub const PRESENTATION_BYTES: u64 = 16 * 1024 * 1024;
    /// One slide part.
    pub const SLIDE_BYTES: u64 = 64 * 1024 * 1024;
    /// One slide layout part.
    pub const SLIDE_LAYOUT_BYTES: u64 = 64 * 1024 * 1024;
    /// One slide master part.
    pub const SLIDE_MASTER_BYTES: u64 = 64 * 1024 * 1024;
    /// One notes slide part.
    pub const NOTES_BYTES: u64 = 64 * 1024 * 1024;
    /// The notes master part.
    pub const NOTES_MASTER_BYTES: u64 = 64 * 1024 * 1024;
    /// One theme part.
    pub const THEME_BYTES: u64 = 16 * 1024 * 1024;
    /// Guidance for one preserved media part (`ppt/media/...`).
    pub const MEDIA_BYTES: u64 = 256 * 1024 * 1024;
    /// Maximum XML element nesting the importer accepts in one part.
    pub const MAX_XML_DEPTH: usize = 256;
    /// Maximum number of XML elements the importer accepts in one part.
    pub const MAX_XML_ELEMENTS: usize = 1_000_000;
    /// Maximum number of attributes accepted on one XML element.
    ///
    /// `quick-xml` checks a start tag for duplicate attribute names with a linear
    /// scan per attribute, so an element with N attributes costs O(N^2)
    /// comparisons (RUSTSEC-2026-0194). A real PresentationML element carries
    /// fewer than 20 attributes, and 1024 keeps the worst case at about half a
    /// million byte comparisons.
    pub const MAX_XML_ATTRIBUTES: usize = 1024;
    /// Maximum number of ZIP entries a package may contain.
    ///
    /// A deck has a handful of parts per slide; 4096 leaves room for large decks
    /// with media, layouts, masters and notes.
    pub const MAX_ZIP_ENTRIES: usize = 4096;
    /// Maximum sum of the uncompressed sizes the ZIP central directory declares.
    ///
    /// 1 GiB is chosen because a presentation legitimately embeds media (each
    /// part capped at [`MEDIA_BYTES`] for guidance) while the package is still
    /// bounded well below what a 64-bit process can buffer twice. The cap
    /// applies to the whole package because the complete package is retained as
    /// the snapshot.
    pub const MAX_DECLARED_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
    /// Maximum declared-to-compressed size ratio of one ZIP entry.
    ///
    /// XML text compresses at roughly 5:1 to 350:1 and DEFLATE cannot exceed
    /// about 1032:1, so a ratio above 1000:1 only describes a bomb. Entries at or
    /// below [`ENTRY_COMPRESSION_RATIO_MIN_BYTES`] are exempt, because a small
    /// part may legitimately compress very well.
    pub const MAX_ENTRY_COMPRESSION_RATIO: u64 = 1000;
    /// Declared entry size below which the compression-ratio check does not
    /// apply.
    pub const ENTRY_COMPRESSION_RATIO_MIN_BYTES: u64 = 1024 * 1024;
    /// Maximum size of the package bytes handed to the importer.
    pub const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
}
