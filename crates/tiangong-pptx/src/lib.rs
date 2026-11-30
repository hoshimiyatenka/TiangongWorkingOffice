// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! UI-independent, read-only PPTX (PresentationML/OPC) import for Tiangong
//! Office.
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
//! This is the read-only tranche of the presentation workflow. Nothing is
//! written and nothing is rendered. Pictures, charts, SmartArt, OLE objects,
//! audio/video media, ink, comments, VBA and external links are recorded as
//! [`PreservedPart`]s and reported through [`ImportedPptx::warnings`]; their
//! bytes stay in the snapshot.
//!
//! # Limits and failures
//!
//! Every parsed part is capped (see [`limits`]) and a part that exceeds its cap
//! fails with [`PptxError::InvalidPackage`]. Malformed input is reported as an
//! error; optional parts that are missing or malformed (notes, layouts,
//! masters, themes) and unsupported features are warnings and never fail an
//! import.
//!
//! # Preservation
//!
//! [`ImportedPptx::package`] is byte-identical to the input. A later fidelity
//! tranche can therefore copy every part the importer did not rewrite, which
//! is what "未支持对象原样保留" requires.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod error;
mod import;
mod model;
mod package;
mod presentation;
mod shape;
mod text;
mod theme;
mod xml;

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
}
