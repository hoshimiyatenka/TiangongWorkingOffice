// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A compact, UI-independent document model.
//!
//! The model intentionally contains only the information that the current
//! plain-text DOCX scope can preserve: paragraphs and their ordered text runs.
//! Imported paragraph identities and per-slot text boundaries travel with the
//! model so fidelity save can write back the exact distribution of edited text.

use std::sync::atomic::{AtomicU64, Ordering};

/// A document containing ordered paragraphs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    paragraphs: Vec<Paragraph>,
}

impl Document {
    /// Creates an empty document. A new DOCX still contains a WordprocessingML
    /// body and section properties, but no user-visible paragraphs.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a document from complete paragraphs.
    #[must_use]
    pub fn from_paragraphs(paragraphs: impl Into<Vec<Paragraph>>) -> Self {
        Self {
            paragraphs: paragraphs.into(),
        }
    }

    /// Returns the paragraphs in document order.
    #[must_use]
    pub fn paragraphs(&self) -> &[Paragraph] {
        &self.paragraphs
    }

    /// Returns a mutable paragraph slice for editor transactions.
    #[must_use]
    pub fn paragraphs_mut(&mut self) -> &mut Vec<Paragraph> {
        &mut self.paragraphs
    }

    /// Adds one paragraph at the end of the document.
    pub fn push_paragraph(&mut self, paragraph: Paragraph) {
        self.paragraphs.push(paragraph);
    }

    /// Adds one empty paragraph. Consecutive calls preserve consecutive blank
    /// lines in the DOCX as consecutive empty `<w:p>` elements.
    pub fn push_empty_paragraph(&mut self) {
        self.paragraphs.push(Paragraph::new());
    }
}

/// A stable identity assigned to an imported paragraph.
///
/// The identity combines a per-import source token and the editable paragraph
/// index, so identities from different imports cannot collide. Identities are
/// preserved by editing operations, so a save can detect paragraph reordering
/// or replacement instead of writing text into the wrong original location.
/// They are metadata and are ignored by [`Paragraph`] equality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParagraphId(u64);

impl ParagraphId {
    /// Returns the packed numeric identity.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    pub(crate) fn from_import(import: u64, index: usize) -> Self {
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        Self((import << 32) | u64::from(index))
    }
}

pub(crate) fn next_import_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A paragraph containing zero or more text runs.
#[derive(Debug, Clone, Default)]
pub struct Paragraph {
    runs: Vec<TextRun>,
    id: Option<ParagraphId>,
    /// Byte boundaries that partition the current paragraph text into the
    /// original document's text nodes. Only imported paragraphs whose text is
    /// written back faithfully carry this; it is metadata ignored by equality.
    slot_bounds: Option<Vec<usize>>,
}

impl PartialEq for Paragraph {
    fn eq(&self, other: &Self) -> bool {
        self.runs == other.runs
    }
}

impl Eq for Paragraph {}

impl Paragraph {
    /// Creates an empty paragraph.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a paragraph from complete text runs.
    #[must_use]
    pub fn from_runs(runs: impl Into<Vec<TextRun>>) -> Self {
        Self {
            runs: runs.into(),
            id: None,
            slot_bounds: None,
        }
    }

    pub(crate) fn from_runs_with_id(runs: Vec<TextRun>, id: ParagraphId) -> Self {
        Self {
            runs,
            id: Some(id),
            slot_bounds: None,
        }
    }

    pub(crate) fn from_runs_with_id_and_bounds(
        runs: Vec<TextRun>,
        id: ParagraphId,
        slot_bounds: Vec<usize>,
    ) -> Self {
        Self {
            runs,
            id: Some(id),
            slot_bounds: Some(slot_bounds),
        }
    }

    pub(crate) fn from_runs_with_optional_id(runs: Vec<TextRun>, id: Option<ParagraphId>) -> Self {
        Self {
            runs,
            id,
            slot_bounds: None,
        }
    }

    /// Returns the imported paragraph identity, if this value came from a DOCX
    /// import.
    #[must_use]
    pub const fn id(&self) -> Option<ParagraphId> {
        self.id
    }

    /// Returns the original-text-node byte boundaries of the current text.
    pub(crate) fn slot_bounds(&self) -> Option<&[usize]> {
        self.slot_bounds.as_deref()
    }

    pub(crate) fn set_slot_bounds(&mut self, slot_bounds: Option<Vec<usize>>) {
        self.slot_bounds = slot_bounds;
    }

    /// Returns the runs in visual order.
    #[must_use]
    pub fn runs(&self) -> &[TextRun] {
        &self.runs
    }

    /// Returns a mutable run slice for editor transactions.
    #[must_use]
    pub fn runs_mut(&mut self) -> &mut Vec<TextRun> {
        &mut self.runs
    }

    /// Adds a text run at the end of the paragraph.
    pub fn push_run(&mut self, run: TextRun) {
        self.runs.push(run);
    }

    /// Adds a new run containing `text`.
    pub fn push_text(&mut self, text: impl Into<String>) {
        self.runs.push(TextRun::new(text));
    }
}

/// A run of text. Run boundaries are preserved across import and export.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextRun {
    text: String,
}

impl TextRun {
    /// Creates a text run.
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    /// Returns the exact run text, including whitespace.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns mutable run text for editor transactions.
    #[must_use]
    pub fn text_mut(&mut self) -> &mut String {
        &mut self.text
    }
}
