// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! A compact, UI-independent document model.
//!
//! The model intentionally contains only the information that the current
//! plain-text DOCX scope can preserve: paragraphs and their ordered text runs.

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

/// A paragraph containing zero or more text runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paragraph {
    runs: Vec<TextRun>,
}

impl Paragraph {
    /// Creates an empty paragraph.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a paragraph from complete text runs.
    #[must_use]
    pub fn from_runs(runs: impl Into<Vec<TextRun>>) -> Self {
        Self { runs: runs.into() }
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
