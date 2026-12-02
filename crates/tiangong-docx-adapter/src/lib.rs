// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! UI-independent DOCX view model and edit-command adapter.
//!
//! A window layer has three jobs this crate does not do: shaping text, drawing
//! glyphs and owning the window. Everything between a keystroke and the word
//! editor is here, so it can be tested without a window: where the caret sits,
//! what a selection covers, which edit a key binding produces, and — most
//! importantly — which edits the fidelity writer will still accept when the
//! document is saved.
//!
//! # The supported edit set is the saveable edit set
//!
//! [`tiangong_docx::ImportedDocx`] writes a package back only when the
//! paragraph count and the paragraph identities are unchanged
//! (`render_parts` rejects everything else with `UnsupportedFidelityEdit`).
//! The editor can still split and merge paragraphs in memory, so a frontend
//! that forwarded every keystroke would let the user type for ten minutes and
//! only discover at save time that nothing can be written.
//!
//! This adapter therefore refuses those edits up front with a typed
//! [`Refusal`]: inserting a line break, backspacing at a paragraph start,
//! deleting at a paragraph end, or replacing a selection that spans paragraphs.
//! Every request it *does* accept keeps the paragraph count and order intact,
//! which is the invariant the round-trip tests assert by saving and reopening
//! the package.
//!
//! # Formatting is preserved, not editable
//!
//! [`tiangong_docx::TextRun`] stores text and nothing else. Character
//! properties (`w:rPr` — bold, italic, underline, size) are copied
//! byte-for-byte around edited text, so they survive a save, but the model has
//! nowhere to put a new value. [`EditRequest::Format`] is answered with
//! [`Refusal::CharacterFormat`] instead of a silent `Ok`, so a toolbar can grey
//! the control out for the right reason.
//!
//! # Ownership
//!
//! The adapter owns the only live copy of the document while a tab is edited.
//! A shell commits it back with [`DocxAdapter::editor_snapshot`] and
//! `Session::commit_word_editor`; cloning once per save keeps the undo history
//! inside the adapter instead of resetting it at every keystroke. The snapshot
//! is taken only when the integration decides to commit, not per command.
//!
//! This crate does not depend on `tiangong-session`: it knows nothing about
//! files, dirty flags or save policy. The round-trip tests use the session crate
//! as a dev-dependency, which is where that contract belongs.

#![forbid(unsafe_code)]

use std::fmt;

use tiangong_docx::{Document, EditError, Editor, TextPosition, TextRange};
use unicode_segmentation::UnicodeSegmentation;

/// Where a caret motion ends up.
///
/// Up and down are deliberately absent: they need line breaking, which belongs
/// to the layer that shapes text. A pointer, a vertical motion or a shaped line
/// reports its own position through [`EditRequest::SetSelection`] and
/// [`EditRequest::ExtendTo`] instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// One grapheme cluster to the left, crossing into the previous paragraph.
    Left,
    /// One grapheme cluster to the right, crossing into the next paragraph.
    Right,
    /// The start of the caret's paragraph.
    ParagraphStart,
    /// The end of the caret's paragraph.
    ParagraphEnd,
    /// The start of the document.
    DocumentStart,
    /// The end of the document.
    DocumentEnd,
}

/// A character-formatting request a toolbar or shortcut can produce.
///
/// None of these can be applied: [`tiangong_docx::TextRun`] has no run
/// properties, so the model cannot express the change. They are separate
/// variants rather than one opaque request so the refusal names what the user
/// asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatRequest {
    /// Bold.
    Bold,
    /// Italic.
    Italic,
    /// Underline.
    Underline,
    /// A font size in points.
    FontSize(u16),
}

/// One edit or navigation request, as a key binding or menu item produces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditRequest {
    /// Replaces the selection with text.
    ///
    /// The text must not contain a paragraph break; see [`Refusal::LineBreak`].
    InsertText(String),
    /// Deletes the selection, or the grapheme before the caret.
    Backspace,
    /// Deletes the selection, or the grapheme after the caret.
    Delete,
    /// Replaces the selection with a range reported by the view layer.
    SetSelection(TextRange),
    /// Extends the selection to a position reported by the view layer.
    ///
    /// Unlike [`EditRequest::SetSelection`], which the window uses for a press,
    /// this keeps the fixed end of the selection — the anchor — where it is, so
    /// a pointer drag and a vertical motion both move only the caret's end. It
    /// exists because [`Motion`] has no up or down: the renderer knows where the
    /// next line puts the caret, and reports that position instead of a delta.
    ExtendTo(TextPosition),
    /// Selects the whole document.
    SelectAll,
    /// Selects the caret's paragraph.
    SelectParagraph,
    /// Moves the caret, optionally extending the selection.
    Move {
        /// Where to move.
        motion: Motion,
        /// Whether the existing anchor stays put.
        extend: bool,
    },
    /// Reverts the newest recorded transaction.
    Undo,
    /// Replays the newest undone transaction.
    Redo,
    /// Asks for character formatting, which this model cannot store.
    Format(FormatRequest),
}

/// Why a request was refused.
///
/// A refusal never changes the document or the selection: the caller can show
/// the reason and leave the tab as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The inserted text contains a paragraph break.
    ///
    /// A break adds a paragraph, and fidelity save requires the paragraph count
    /// and order to match the imported package. Until structural write-back
    /// exists, accepting this would only move the failure to save time.
    LineBreak,
    /// The edit would add or remove a paragraph boundary.
    ///
    /// Backspace at a paragraph start, Delete at a paragraph end, a replacement
    /// spanning two paragraphs and any edit of an empty document all merge or
    /// create paragraphs. They are refused for the same reason as
    /// [`Refusal::LineBreak`].
    ParagraphBoundary,
    /// The model cannot store the requested character formatting.
    CharacterFormat(FormatRequest),
    /// The requested range is outside the document.
    InvalidRange(TextRange),
    /// The editor rejected the edit; the document and history are unchanged.
    Editor(EditError),
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LineBreak => formatter.write_str(
                "a paragraph break cannot be saved yet: fidelity save requires the paragraph count to stay unchanged",
            ),
            Self::ParagraphBoundary => formatter.write_str(
                "this edit would add or remove a paragraph boundary, which fidelity save does not support",
            ),
            Self::CharacterFormat(request) => {
                write!(formatter, "{request} cannot be applied: the document model stores text only")
            }
            Self::InvalidRange(range) => write!(
                formatter,
                "the range ({}:{})..({}:{}) is outside the document",
                range.start().paragraph(),
                range.start().grapheme_offset(),
                range.end().paragraph(),
                range.end().grapheme_offset()
            ),
            Self::Editor(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for Refusal {}

impl fmt::Display for FormatRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bold => formatter.write_str("bold"),
            Self::Italic => formatter.write_str("italic"),
            Self::Underline => formatter.write_str("underline"),
            Self::FontSize(points) => write!(formatter, "a {points} pt font size"),
        }
    }
}

/// The result of an accepted request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    changed: bool,
    selection: TextRange,
}

impl Outcome {
    const fn new(changed: bool, selection: TextRange) -> Self {
        Self { changed, selection }
    }

    /// Returns whether the document changed.
    ///
    /// A request that is accepted but has nothing to do — Backspace at the
    /// document start, Undo with an empty history — reports `false`.
    #[must_use]
    pub const fn changed(self) -> bool {
        self.changed
    }

    /// Returns the selection to draw afterwards.
    #[must_use]
    pub const fn selection(self) -> TextRange {
        self.selection
    }
}

/// What this adapter can actually do to a DOCX document.
///
/// The two `false` fields are the honest boundary of the 0.1.0-alpha scope and
/// are pinned by tests: the fidelity writer rejects new or removed paragraphs,
/// and the model has no run properties to store a format in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditCapabilities {
    /// Text inside one paragraph can be inserted, replaced and deleted.
    pub text_edit: bool,
    /// Edits can be undone and redone.
    pub undo_redo: bool,
    /// Paragraphs can be split, merged or created by typing Enter.
    pub paragraph_breaks: bool,
    /// Character formatting can be applied and saved.
    pub character_format: bool,
}

impl EditCapabilities {
    /// The capabilities of the DOCX adapter as this workspace implements it.
    #[must_use]
    pub const fn word() -> Self {
        Self {
            text_edit: true,
            undo_redo: true,
            paragraph_breaks: false,
            character_format: false,
        }
    }
}

/// A DOCX document plus the caret and selection a view draws.
///
/// The adapter owns a [`Editor`], so every edit records one undo transaction and
/// the document keeps its imported paragraph identities. It never writes a
/// package: saving stays with `tiangong_session::Session`.
#[derive(Debug, Clone)]
pub struct DocxAdapter {
    editor: Editor,
    selection: TextRange,
    /// The fixed end of an extended selection. `None` while the selection is a
    /// collapsed caret or was set as a whole range.
    anchor: Option<TextPosition>,
}

impl DocxAdapter {
    /// Creates an adapter over `document`, with the caret at the start.
    #[must_use]
    pub fn new(document: Document) -> Self {
        Self {
            editor: Editor::new(document),
            selection: TextRange::caret(TextPosition::new(0, 0)),
            anchor: None,
        }
    }

    /// Creates an adapter over an editor, keeping its undo history.
    ///
    /// This is the entry point a session uses: `Session::word_editor` already
    /// returns an editor over a copy of the document.
    #[must_use]
    pub fn from_editor(editor: Editor) -> Self {
        Self {
            editor,
            selection: TextRange::caret(TextPosition::new(0, 0)),
            anchor: None,
        }
    }

    /// Returns what this adapter can do.
    #[must_use]
    pub const fn capabilities(&self) -> EditCapabilities {
        EditCapabilities::word()
    }

    /// Borrows the live editor.
    #[must_use]
    pub const fn editor(&self) -> &Editor {
        &self.editor
    }

    /// Clones the editor for `Session::commit_word_editor`.
    ///
    /// The clone is what keeps the adapter's undo history alive across a save:
    /// committing the adapter's own editor by value would leave the tab with no
    /// editor to type into.
    #[must_use]
    pub fn editor_snapshot(&self) -> Editor {
        self.editor.clone()
    }

    /// Borrows the document.
    #[must_use]
    pub fn document(&self) -> &Document {
        self.editor.document()
    }

    /// Clones the document, for a caller that only needs its text.
    #[must_use]
    pub fn document_snapshot(&self) -> Document {
        self.editor.document().clone()
    }

    /// Returns the current selection, as a half-open grapheme range.
    #[must_use]
    pub const fn selection(&self) -> TextRange {
        self.selection
    }

    /// Returns the moving end of the selection: where the caret is drawn.
    ///
    /// For a backwards selection this is the start, not the end, because the
    /// caret follows the focus rather than the anchor.
    #[must_use]
    pub fn caret(&self) -> TextPosition {
        self.focus()
    }

    /// Returns whether Undo currently has a transaction.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.editor.can_undo()
    }

    /// Returns whether Redo currently has a transaction.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.editor.can_redo()
    }

    /// Returns the number of paragraphs the view must draw.
    #[must_use]
    pub fn paragraph_count(&self) -> usize {
        self.editor.document().paragraphs().len()
    }

    /// Returns one paragraph's text, with its runs concatenated.
    ///
    /// Run boundaries carry no formatting in this model, so a view can draw the
    /// paragraph as one string. `None` means the index is past the last
    /// paragraph.
    #[must_use]
    pub fn paragraph_text(&self, index: usize) -> Option<String> {
        self.editor
            .document()
            .paragraphs()
            .get(index)
            .map(paragraph_text)
    }

    /// Returns one paragraph's length in grapheme clusters, the unit
    /// [`TextPosition`] counts in.
    #[must_use]
    pub fn paragraph_len(&self, index: usize) -> Option<usize> {
        self.paragraph_text(index)
            .map(|text| text.graphemes(true).count())
    }

    /// Returns the whole document text, paragraphs joined by `\n`.
    ///
    /// This is the text a test compares against after reopening a saved file;
    /// it is not what a view draws, because a view draws paragraphs separately.
    #[must_use]
    pub fn text(&self) -> String {
        let paragraphs = self.editor.document().paragraphs();
        let mut text = String::new();
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if index != 0 {
                text.push('\n');
            }
            text.push_str(&paragraph_text(paragraph));
        }
        text
    }

    /// Returns the text the selection covers.
    ///
    /// A collapsed selection yields an empty string; `None` means the selection
    /// is no longer inside the document, which the adapter prevents.
    #[must_use]
    pub fn selection_text(&self) -> Option<String> {
        let start = self.selection.start();
        let end = self.selection.end();
        if start.paragraph() == end.paragraph() {
            let text = self.paragraph_text(start.paragraph())?;
            let from = byte_offset(&text, start.grapheme_offset())?;
            let to = byte_offset(&text, end.grapheme_offset())?;
            return text.get(from..to).map(ToOwned::to_owned);
        }
        let mut selected = String::new();
        for paragraph in start.paragraph()..=end.paragraph() {
            let text = self.paragraph_text(paragraph)?;
            let (from, to) = if paragraph == start.paragraph() {
                (byte_offset(&text, start.grapheme_offset())?, text.len())
            } else if paragraph == end.paragraph() {
                (0, byte_offset(&text, end.grapheme_offset())?)
            } else {
                (0, text.len())
            };
            if paragraph != start.paragraph() {
                selected.push('\n');
            }
            selected.push_str(text.get(from..to)?);
        }
        Some(selected)
    }

    /// Applies one request, or refuses it without touching the document.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] when the edit cannot be represented, would change
    /// the paragraph structure, or names a position outside the document.
    pub fn execute(&mut self, request: EditRequest) -> Result<Outcome, Refusal> {
        match request {
            EditRequest::InsertText(text) => self.replace_selection(&text),
            EditRequest::Backspace => self.backspace(),
            EditRequest::Delete => self.delete_forward(),
            EditRequest::SetSelection(range) => self.set_selection(range),
            EditRequest::ExtendTo(position) => self.extend_to(position),
            EditRequest::SelectAll => Ok(self.select_all()),
            EditRequest::SelectParagraph => Ok(self.select_paragraph()),
            EditRequest::Move { motion, extend } => Ok(self.move_caret(motion, extend)),
            EditRequest::Undo => Ok(self.undo()),
            EditRequest::Redo => Ok(self.redo()),
            EditRequest::Format(request) => Err(Refusal::CharacterFormat(request)),
        }
    }

    /// Replaces the selection with `text`.
    fn replace_selection(&mut self, text: &str) -> Result<Outcome, Refusal> {
        if text.contains(['\n', '\r']) {
            return Err(Refusal::LineBreak);
        }
        if self.paragraph_count() == 0 {
            // The editor would create the first paragraph, which is a
            // structural change the fidelity writer cannot write back.
            return Err(Refusal::ParagraphBoundary);
        }
        let start = self.selection.start();
        let end = self.selection.end();
        if start.paragraph() != end.paragraph() {
            // Replacing across paragraphs deletes the boundary between them.
            return Err(Refusal::ParagraphBoundary);
        }
        let outcome = self
            .editor
            .replace(self.selection, text)
            .map_err(Refusal::Editor)?;
        self.selection = self.clamp(outcome.selection());
        self.anchor = None;
        Ok(Outcome::new(outcome.changed(), self.selection))
    }

    /// Deletes the selection, or one grapheme before the caret.
    fn backspace(&mut self) -> Result<Outcome, Refusal> {
        if !self.selection.is_empty() {
            return self.replace_selection("");
        }
        let caret = self.selection.end();
        if caret.grapheme_offset() == 0 {
            if caret.paragraph() == 0 {
                return Ok(Outcome::new(false, self.selection));
            }
            return Err(Refusal::ParagraphBoundary);
        }
        let start = TextPosition::new(caret.paragraph(), caret.grapheme_offset() - 1);
        self.delete_range(TextRange::new(start, caret))
    }

    /// Deletes the selection, or one grapheme after the caret.
    fn delete_forward(&mut self) -> Result<Outcome, Refusal> {
        if !self.selection.is_empty() {
            return self.replace_selection("");
        }
        let caret = self.selection.end();
        let Some(len) = self.paragraph_len(caret.paragraph()) else {
            return Ok(Outcome::new(false, self.selection));
        };
        if caret.grapheme_offset() >= len {
            if caret.paragraph() + 1 >= self.paragraph_count() {
                return Ok(Outcome::new(false, self.selection));
            }
            return Err(Refusal::ParagraphBoundary);
        }
        let end = TextPosition::new(caret.paragraph(), caret.grapheme_offset() + 1);
        self.delete_range(TextRange::new(caret, end))
    }

    /// Deletes a range inside one paragraph.
    fn delete_range(&mut self, range: TextRange) -> Result<Outcome, Refusal> {
        debug_assert_eq!(range.start().paragraph(), range.end().paragraph());
        let outcome = self.editor.delete(range).map_err(Refusal::Editor)?;
        self.selection = self.clamp(outcome.selection());
        self.anchor = None;
        Ok(Outcome::new(outcome.changed(), self.selection))
    }

    /// Replaces the selection with a range reported by the view layer.
    fn set_selection(&mut self, range: TextRange) -> Result<Outcome, Refusal> {
        if !self.range_is_valid(range) {
            return Err(Refusal::InvalidRange(range));
        }
        self.selection = range;
        self.anchor = None;
        Ok(Outcome::new(false, self.selection))
    }

    /// Extends the selection to a position reported by the view layer.
    fn extend_to(&mut self, position: TextPosition) -> Result<Outcome, Refusal> {
        let caret = TextRange::caret(position);
        if !self.range_is_valid(caret) {
            return Err(Refusal::InvalidRange(caret));
        }
        let anchor = self.anchor.unwrap_or_else(|| self.focus());
        self.anchor = Some(anchor);
        self.selection = span(anchor, position);
        Ok(Outcome::new(false, self.selection))
    }

    /// Selects the whole document.
    fn select_all(&mut self) -> Outcome {
        self.anchor = None;
        self.selection = self.whole_document();
        Outcome::new(false, self.selection)
    }

    /// Selects the caret's paragraph.
    fn select_paragraph(&mut self) -> Outcome {
        self.anchor = None;
        let paragraph = self.focus().paragraph();
        let Some(len) = self.paragraph_len(paragraph) else {
            return Outcome::new(false, self.selection);
        };
        self.selection = TextRange::new(
            TextPosition::new(paragraph, 0),
            TextPosition::new(paragraph, len),
        );
        Outcome::new(false, self.selection)
    }

    /// Moves the caret or extends the selection.
    fn move_caret(&mut self, motion: Motion, extend: bool) -> Outcome {
        // A non-extending Left/Right first collapses an existing selection,
        // which is what every text control does. Other motions move from the
        // selection's moving end.
        let collapsed = if extend || self.selection.is_empty() {
            None
        } else {
            match motion {
                Motion::Left => Some(self.selection.start()),
                Motion::Right => Some(self.selection.end()),
                Motion::ParagraphStart
                | Motion::ParagraphEnd
                | Motion::DocumentStart
                | Motion::DocumentEnd => None,
            }
        };
        let target = collapsed.unwrap_or_else(|| self.motion_target(motion));
        if extend {
            let anchor = self.anchor.unwrap_or_else(|| self.selection.start());
            self.anchor = Some(anchor);
            self.selection = span(anchor, target);
        } else {
            self.anchor = None;
            self.selection = TextRange::caret(target);
        }
        Outcome::new(false, self.selection)
    }

    /// Returns where one motion ends, without changing the selection.
    fn motion_target(&self, motion: Motion) -> TextPosition {
        let caret = self.focus();
        let Some(len) = self.paragraph_len(caret.paragraph()) else {
            return TextPosition::new(0, 0);
        };
        match motion {
            Motion::Left => {
                if caret.grapheme_offset() > 0 {
                    TextPosition::new(caret.paragraph(), caret.grapheme_offset() - 1)
                } else if caret.paragraph() > 0 {
                    let previous = caret.paragraph() - 1;
                    TextPosition::new(previous, self.paragraph_len(previous).unwrap_or(0))
                } else {
                    caret
                }
            }
            Motion::Right => {
                if caret.grapheme_offset() < len {
                    TextPosition::new(caret.paragraph(), caret.grapheme_offset() + 1)
                } else if caret.paragraph() + 1 < self.paragraph_count() {
                    TextPosition::new(caret.paragraph() + 1, 0)
                } else {
                    caret
                }
            }
            Motion::ParagraphStart => TextPosition::new(caret.paragraph(), 0),
            Motion::ParagraphEnd => TextPosition::new(caret.paragraph(), len),
            Motion::DocumentStart => TextPosition::new(0, 0),
            Motion::DocumentEnd => {
                let last = self.paragraph_count().saturating_sub(1);
                TextPosition::new(last, self.paragraph_len(last).unwrap_or(0))
            }
        }
    }

    /// Reverts the newest transaction.
    fn undo(&mut self) -> Outcome {
        self.anchor = None;
        match self.editor.undo() {
            Some(outcome) => {
                self.selection = self.clamp(outcome.selection());
                Outcome::new(true, self.selection)
            }
            None => Outcome::new(false, self.selection),
        }
    }

    /// Replays the newest undone transaction.
    fn redo(&mut self) -> Outcome {
        self.anchor = None;
        match self.editor.redo() {
            Some(outcome) => {
                self.selection = self.clamp(outcome.selection());
                Outcome::new(true, self.selection)
            }
            None => Outcome::new(false, self.selection),
        }
    }

    /// Returns the moving end of the selection.
    ///
    /// An extended selection stores its fixed end in `anchor`, so the moving end
    /// is the other one. Without an anchor the selection is either collapsed or
    /// was set as a whole range, and its end is where the next motion starts.
    fn focus(&self) -> TextPosition {
        match self.anchor {
            Some(anchor) if self.selection.end() == anchor => self.selection.start(),
            _ => self.selection.end(),
        }
    }

    /// Clamps a range reported by the editor onto the current document.
    fn clamp(&self, range: TextRange) -> TextRange {
        let start = self.clamp_position(range.start());
        let end = self.clamp_position(range.end());
        span(start, end)
    }

    /// Clamps one position onto the current document.
    fn clamp_position(&self, position: TextPosition) -> TextPosition {
        let count = self.paragraph_count();
        if count == 0 {
            return TextPosition::new(0, 0);
        }
        let paragraph = position.paragraph().min(count - 1);
        let len = self.paragraph_len(paragraph).unwrap_or(0);
        TextPosition::new(paragraph, position.grapheme_offset().min(len))
    }

    /// Returns whether every position of `range` is inside the document.
    fn range_is_valid(&self, range: TextRange) -> bool {
        range.start() <= range.end()
            && self.position_is_valid(range.start())
            && self.position_is_valid(range.end())
    }

    /// Returns whether `position` names a real caret position.
    fn position_is_valid(&self, position: TextPosition) -> bool {
        match self.paragraph_len(position.paragraph()) {
            Some(len) => position.grapheme_offset() <= len,
            None => self.paragraph_count() == 0 && position == TextPosition::new(0, 0),
        }
    }

    /// Returns the range covering the whole document.
    fn whole_document(&self) -> TextRange {
        let last = self.paragraph_count().saturating_sub(1);
        TextRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(last, self.paragraph_len(last).unwrap_or(0)),
        )
    }
}

/// Concatenates a paragraph's runs, which is all the text this model holds.
fn paragraph_text(paragraph: &tiangong_docx::Paragraph) -> String {
    let mut text = String::new();
    for run in paragraph.runs() {
        text.push_str(run.text());
    }
    text
}

/// Returns the byte offset of a grapheme index, or `None` past the end.
fn byte_offset(text: &str, grapheme: usize) -> Option<usize> {
    if grapheme == 0 {
        return Some(0);
    }
    let mut index = 0;
    for (byte, _) in text.grapheme_indices(true) {
        if index == grapheme {
            return Some(byte);
        }
        index += 1;
    }
    if index == grapheme {
        Some(text.len())
    } else {
        None
    }
}

/// Returns the range between two positions, sorted.
fn span(first: TextPosition, second: TextPosition) -> TextRange {
    if first <= second {
        TextRange::new(first, second)
    } else {
        TextRange::new(second, first)
    }
}
