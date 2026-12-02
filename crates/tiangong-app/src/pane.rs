//! The editable text pane: a [`DocxAdapter`] plus the IME composition state.
//!
//! The adapter already answers "what may be edited". This module answers the
//! questions a window asks on top of that:
//!
//! - What text does the pane show *right now*? While an IME is composing, the
//!   composed characters are visible but are **not** in the document yet.
//! - Where is the caret, in the coordinates the platform is talking about?
//! - What does the input method see when it asks for the text around the caret?
//!
//! # Why composition is held outside the document
//!
//! A Chinese or Japanese input method reports a composition string many times
//! before it commits — `n`, `ni`, `nih`, `niha`, `nihao` — and the user may
//! cancel it. Writing each of those into the document would record one undo
//! transaction per keystroke of romanisation and would leave the document
//! holding text the user never accepted.
//!
//! So the pane keeps the composition string beside the document: the display
//! text is the document with the composition spliced in, and only
//! [`DocxPane::commit`] writes it. Until then the document bytes, the undo
//! stack and the dirty flag are untouched.
//!
//! # Coordinates
//!
//! Everything public on this type speaks UTF-16 code units over the flat text
//! (paragraphs joined by `\n`), because that is what a Windows text input
//! reports and what [`tiangong::app::text`] converts to and from. Grapheme
//! positions stay inside.

use std::ops::Range;

use tiangong_docx::{Editor, TextPosition, TextRange};
use tiangong_docx_adapter::{
    DocxAdapter, EditCapabilities, EditRequest, FormatRequest, Motion, Refusal,
};

use crate::text;

/// One in-progress input method composition.
#[derive(Debug, Clone)]
struct Composition {
    /// The document range the composition will replace when it commits.
    selection: TextRange,
    /// The characters the input method is currently showing.
    text: String,
}

/// The text a window should draw, plus where the caret and the composition are.
///
/// `paragraphs` is the *display* text: during a composition it differs from the
/// document, and the difference is exactly the marked range. A renderer draws
/// one line per paragraph; `caret` is a UTF-16 offset into `flat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayText {
    /// One string per rendered paragraph, always at least one entry.
    pub paragraphs: Vec<String>,
    /// `paragraphs` joined by `\n`, the coordinate space of `marked` and `caret`.
    pub flat: String,
    /// The composition range in `flat`, when an input method is composing.
    pub marked: Option<Range<usize>>,
    /// The caret in `flat`, always on a character boundary.
    pub caret: usize,
}

/// A DOCX document that can be typed into, with the composition state beside it.
#[derive(Debug, Clone)]
pub struct DocxPane {
    adapter: DocxAdapter,
    composition: Option<Composition>,
}

impl DocxPane {
    /// Wraps an adapter, with no composition in progress.
    #[must_use]
    pub fn new(adapter: DocxAdapter) -> Self {
        Self {
            adapter,
            composition: None,
        }
    }

    /// Wraps a fresh editor over `editor`, with the caret at the start.
    #[must_use]
    pub fn from_editor(editor: Editor) -> Self {
        Self::new(DocxAdapter::from_editor(editor))
    }

    /// Borrows the adapter, for capabilities and history questions.
    #[must_use]
    pub const fn adapter(&self) -> &DocxAdapter {
        &self.adapter
    }

    /// Returns a copy of the editor state, for committing into a session.
    #[must_use]
    pub fn editor_snapshot(&self) -> Editor {
        self.adapter.editor_snapshot()
    }

    /// Returns what the pane can do.
    #[must_use]
    pub const fn capabilities(&self) -> EditCapabilities {
        self.adapter.capabilities()
    }

    /// Returns whether an input method is composing.
    #[must_use]
    pub const fn is_composing(&self) -> bool {
        self.composition.is_some()
    }

    /// Returns the document's paragraphs, without the composition.
    #[must_use]
    pub fn paragraphs(&self) -> Vec<String> {
        (0..self.adapter.paragraph_count())
            .filter_map(|index| self.adapter.paragraph_text(index))
            .collect()
    }

    /// Returns the document's text, without the composition.
    #[must_use]
    pub fn document_text(&self) -> String {
        text::flatten(&self.paragraphs())
    }

    /// Returns the caret's document position, ignoring any composition.
    #[must_use]
    pub fn caret_position(&self) -> TextPosition {
        self.adapter.caret()
    }

    /// Returns the text to draw and where the caret sits in it.
    #[must_use]
    pub fn display(&self) -> DisplayText {
        let document = self.paragraphs();
        let flat = text::flatten(&document);
        let Some(composition) = &self.composition else {
            let caret = text::offset_of(&document, self.adapter.caret());
            return DisplayText {
                paragraphs: document,
                caret,
                flat,
                marked: None,
            };
        };
        let start = text::offset_of(&document, composition.selection.start());
        let end = text::offset_of(&document, composition.selection.end());
        let mut spliced = text::utf16_slice(&flat, 0..start);
        spliced.push_str(&composition.text);
        spliced.push_str(&text::utf16_slice(&flat, end..text::utf16_len(&flat)));
        let marked = start..start + text::utf16_len(&composition.text);
        DisplayText {
            paragraphs: text::split_paragraphs(&spliced),
            caret: marked.end,
            flat: spliced,
            marked: Some(marked),
        }
    }

    /// Returns the selection in display coordinates and whether it is reversed.
    ///
    /// Reversed means the moving end — the caret — is at the range's start,
    /// which is what a shifted leftwards motion or a backwards drag produces.
    #[must_use]
    pub fn selection_utf16(&self) -> (Range<usize>, bool) {
        let display = self.display();
        if let Some(marked) = display.marked {
            return (marked, false);
        }
        let document = self.paragraphs();
        let start = text::offset_of(&document, self.adapter.selection().start());
        let end = text::offset_of(&document, self.adapter.selection().end());
        let reversed = start != end && self.adapter.caret() == self.adapter.selection().start();
        (start..end, reversed)
    }

    /// Returns the composition range in display coordinates.
    #[must_use]
    pub fn marked_utf16(&self) -> Option<Range<usize>> {
        self.display().marked
    }

    /// Returns the display text between two UTF-16 offsets.
    ///
    /// An input method uses this to read the paragraph it is composing into.
    #[must_use]
    pub fn text_for_utf16(&self, range: Range<usize>) -> String {
        text::utf16_slice(&self.display().flat, range)
    }

    /// Selects a range reported by the view layer.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::InvalidRange`] when either end is outside the document.
    pub fn select_utf16(&mut self, range: Range<usize>) -> Result<bool, Refusal> {
        let document = self.paragraphs();
        let start = text::locate(&document, range.start);
        let end = text::locate(&document, range.end.max(range.start));
        let outcome = self
            .adapter
            .execute(EditRequest::SetSelection(TextRange::new(start, end)))?;
        Ok(outcome.changed())
    }

    /// Extends the selection to a UTF-16 offset, keeping the fixed end.
    ///
    /// This is what a pointer drag and a vertical motion report: an absolute
    /// target, not a relative one.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::InvalidRange`] when the offset is outside the document.
    pub fn extend_to_utf16(&mut self, offset: usize) -> Result<bool, Refusal> {
        let position = text::locate(&self.paragraphs(), offset);
        let outcome = self.adapter.execute(EditRequest::ExtendTo(position))?;
        Ok(outcome.changed())
    }

    /// Replaces the composition string, starting one if none is in progress.
    ///
    /// This is the input method's `setMarkedText`. An empty string cancels the
    /// composition without writing anything, which is what a cancelled
    /// candidate window sends.
    pub fn compose(&mut self, text: &str) {
        if text.is_empty() {
            self.composition = None;
            return;
        }
        match &mut self.composition {
            Some(composition) => composition.text = text.to_owned(),
            None => {
                self.composition = Some(Composition {
                    selection: self.adapter.selection(),
                    text: text.to_owned(),
                });
            }
        }
    }

    /// Ends the composition, writing the composed text into the document.
    ///
    /// This is the input method's `unmarkText`: the characters stay, but they
    /// stop being a composition.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] when the composed text cannot be stored — a
    /// composition string is never expected to contain a paragraph break, but
    /// the document boundary is still enforced here rather than assumed.
    pub fn unmark(&mut self) -> Result<bool, Refusal> {
        let Some(composition) = self.composition.take() else {
            return Ok(false);
        };
        if composition.text.is_empty() {
            return Ok(false);
        }
        self.adapter
            .execute(EditRequest::SetSelection(composition.selection))?;
        let outcome = self
            .adapter
            .execute(EditRequest::InsertText(composition.text))?;
        Ok(outcome.changed())
    }

    /// Commits `text` in place of the composition, or in place of the selection.
    ///
    /// This is the input method's `insertText`: the composition is replaced by
    /// the text the user accepted. An empty `text` only cancels the composition,
    /// because the platform sends an empty commit to mean "nothing composing"
    /// and deleting the user's selection on that message would be a data loss.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] when the text cannot be stored, for example when it
    /// contains a paragraph break.
    pub fn commit(&mut self, text: &str) -> Result<bool, Refusal> {
        let Some(composition) = self.composition.take() else {
            if text.is_empty() {
                return Ok(false);
            }
            let outcome = self
                .adapter
                .execute(EditRequest::InsertText(text.to_owned()))?;
            return Ok(outcome.changed());
        };
        // The composed characters were never written, so the range the
        // composition started at is still empty of them.
        self.adapter
            .execute(EditRequest::SetSelection(composition.selection))?;
        if text.is_empty() {
            return Ok(false);
        }
        let outcome = self
            .adapter
            .execute(EditRequest::InsertText(text.to_owned()))?;
        Ok(outcome.changed())
    }

    /// Replaces the selection with `text`.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] when the text contains a line break or would change
    /// the paragraph structure.
    pub fn insert(&mut self, text: &str) -> Result<bool, Refusal> {
        self.unmark()?;
        let outcome = self
            .adapter
            .execute(EditRequest::InsertText(text.to_owned()))?;
        Ok(outcome.changed())
    }

    /// Deletes the selection or one grapheme before the caret.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::ParagraphBoundary`] at the start of a paragraph that
    /// is not the document's first.
    pub fn backspace(&mut self) -> Result<bool, Refusal> {
        self.unmark()?;
        Ok(self.adapter.execute(EditRequest::Backspace)?.changed())
    }

    /// Deletes the selection or one grapheme after the caret.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::ParagraphBoundary`] at the end of a paragraph that is
    /// not the document's last.
    pub fn delete_forward(&mut self) -> Result<bool, Refusal> {
        self.unmark()?;
        Ok(self.adapter.execute(EditRequest::Delete)?.changed())
    }

    /// Moves the caret, optionally extending the selection.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] only if the composed text could not be committed
    /// first.
    pub fn move_caret(&mut self, motion: Motion, extend: bool) -> Result<bool, Refusal> {
        self.unmark()?;
        let outcome = self.adapter.execute(EditRequest::Move { motion, extend })?;
        Ok(outcome.changed())
    }

    /// Moves the caret one paragraph up or down, keeping its column where it can.
    ///
    /// The window draws one line per paragraph, so vertical motion is paragraph
    /// motion. Wrapped lines would need shaped-line geometry and would move this
    /// calculation into the renderer.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] only if the composed text could not be committed
    /// first.
    pub fn move_vertically(&mut self, delta: isize, extend: bool) -> Result<bool, Refusal> {
        self.unmark()?;
        let count = self.adapter.paragraph_count();
        if count == 0 {
            return Ok(false);
        }
        let caret = self.adapter.caret();
        let target_index = caret
            .paragraph()
            .saturating_add_signed(delta)
            .min(count - 1);
        let width = self.adapter.paragraph_len(target_index).unwrap_or(0);
        let target = TextPosition::new(target_index, caret.grapheme_offset().min(width));
        let request = if extend {
            EditRequest::ExtendTo(target)
        } else {
            EditRequest::SetSelection(TextRange::caret(target))
        };
        let outcome = self.adapter.execute(request)?;
        Ok(outcome.changed())
    }

    /// Selects the whole document.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] only if the composed text could not be committed
    /// first.
    pub fn select_all(&mut self) -> Result<bool, Refusal> {
        self.unmark()?;
        Ok(self.adapter.execute(EditRequest::SelectAll)?.changed())
    }

    /// Selects the caret's paragraph.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] only if the composed text could not be committed
    /// first.
    pub fn select_paragraph(&mut self) -> Result<bool, Refusal> {
        self.unmark()?;
        Ok(self
            .adapter
            .execute(EditRequest::SelectParagraph)?
            .changed())
    }

    /// Reverts the newest recorded transaction.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] only if the composed text could not be committed
    /// first.
    pub fn undo(&mut self) -> Result<bool, Refusal> {
        self.unmark()?;
        Ok(self.adapter.execute(EditRequest::Undo)?.changed())
    }

    /// Replays the newest undone transaction.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] only if the composed text could not be committed
    /// first.
    pub fn redo(&mut self) -> Result<bool, Refusal> {
        self.unmark()?;
        Ok(self.adapter.execute(EditRequest::Redo)?.changed())
    }

    /// Asks for character formatting, which the document model cannot store.
    ///
    /// # Errors
    ///
    /// Always returns [`Refusal::CharacterFormat`]: `TextRun` carries text and
    /// nothing else, so a toolbar must show these as unavailable rather than
    /// accepting the click. The refusal is what the status line prints.
    pub fn format(&mut self, request: FormatRequest) -> Result<bool, Refusal> {
        self.unmark()?;
        self.adapter
            .execute(EditRequest::Format(request))
            .map(|outcome| outcome.changed())
    }

    /// Returns whether the pane can undo.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.adapter.can_undo()
    }

    /// Returns whether the pane can redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.adapter.can_redo()
    }
}
