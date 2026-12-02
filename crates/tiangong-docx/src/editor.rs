// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Stateful plain-text editing and incremental undo/redo.
//!
//! [`TextPosition`] counts Unicode extended grapheme clusters within one
//! paragraph. A range is half-open: `[start, end)`. Paragraph indices address
//! entries returned by [`Document::paragraphs`]. An entirely empty document
//! accepts the insertion point `(0, 0)`, which creates its first paragraph when
//! text or a paragraph split is inserted.
//!
//! Line breaks accepted by the editor are normalized to paragraph boundaries.
//! LF, CRLF, and CR therefore all become one paragraph separator between two
//! input lines. The resulting document never places LF or CR inside a
//! [`TextRun`]. XML 1.0-invalid control characters are rejected before any
//! document or history mutation.
//!
//! History stores reversible structural commands plus only the text removed or
//! inserted by an edit. It does not clone the document or unaffected
//! paragraphs. [`HistoryStats::logical_bytes`] is the sum of UTF-8 payload
//! bytes in text held by undo and redo commands. It excludes Rust allocation,
//! `String`/`Vec` capacities, command metadata, and allocator overhead, so it is
//! not a process-memory measurement. When a successful edit would exceed the
//! budget, the oldest undo transaction is discarded. The newest transaction is
//! retained even when it alone exceeds the budget, so a successful edit remains
//! undoable.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt;

use unicode_segmentation::UnicodeSegmentation;

use crate::document::ParagraphId;
use crate::{Document, Paragraph, TextRun};

/// Default maximum logical UTF-8 payload bytes retained for undo and redo.
pub const DEFAULT_HISTORY_BUDGET_BYTES: usize = 8 * 1024 * 1024;

/// Default maximum retained undo/redo transactions.
///
/// This independent limit bounds history made from structure-only commands whose
/// logical UTF-8 payload can be zero.
pub const DEFAULT_MAX_HISTORY_TRANSACTIONS: usize = 4096;

/// A caret position in UTF-8 document text.
///
/// `grapheme_offset` is zero-based and counts extended Unicode grapheme
/// clusters from the beginning of the addressed paragraph. Graphemes may span
/// adjacent [`TextRun`] values because the paragraph is segmented as a whole.
/// The offset is not a byte, code point, or run-local index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPosition {
    paragraph: usize,
    grapheme_offset: usize,
}

impl TextPosition {
    /// Creates a position at a paragraph and grapheme offset.
    #[must_use]
    pub const fn new(paragraph: usize, grapheme_offset: usize) -> Self {
        Self {
            paragraph,
            grapheme_offset,
        }
    }

    /// Returns the paragraph index.
    #[must_use]
    pub const fn paragraph(self) -> usize {
        self.paragraph
    }

    /// Returns the extended grapheme-cluster offset within the paragraph.
    #[must_use]
    pub const fn grapheme_offset(self) -> usize {
        self.grapheme_offset
    }
}

/// A half-open text range `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextRange {
    start: TextPosition,
    end: TextPosition,
}

impl TextRange {
    /// Creates a range. Use [`TextRange::caret`] for an empty range.
    #[must_use]
    pub const fn new(start: TextPosition, end: TextPosition) -> Self {
        Self { start, end }
    }

    /// Creates an empty range at `position`.
    #[must_use]
    pub const fn caret(position: TextPosition) -> Self {
        Self {
            start: position,
            end: position,
        }
    }

    /// Returns the inclusive start.
    #[must_use]
    pub const fn start(self) -> TextPosition {
        self.start
    }

    /// Returns the exclusive end.
    #[must_use]
    pub const fn end(self) -> TextPosition {
        self.end
    }

    /// Returns whether the range has zero length.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.start.paragraph == self.end.paragraph
            && self.start.grapheme_offset == self.end.grapheme_offset
    }
}

/// Whether a requested edit changed the document and the selection to use next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditOutcome {
    changed: bool,
    selection: TextRange,
}

impl EditOutcome {
    /// Returns `true` when one undo transaction was recorded.
    #[must_use]
    pub const fn changed(self) -> bool {
        self.changed
    }

    /// Returns the collapsed caret or unchanged range selected by the editor.
    #[must_use]
    pub const fn selection(self) -> TextRange {
        self.selection
    }

    const fn changed_with_selection(selection: TextRange) -> Self {
        Self {
            changed: true,
            selection,
        }
    }

    const fn unchanged(selection: TextRange) -> Self {
        Self {
            changed: false,
            selection,
        }
    }
}

/// One text-editing command that can be applied as data.
///
/// Commands are the stable interface a frontend or batch driver uses instead of
/// calling individual methods, so operations can be recorded, replayed in tests
/// and grouped into transactions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditCommand {
    /// Inserts text at a caret.
    Insert {
        /// Caret position.
        at: TextPosition,
        /// Text to insert. Line breaks become paragraph boundaries.
        text: String,
    },
    /// Deletes a non-empty range.
    Delete {
        /// Half-open range to delete.
        range: TextRange,
    },
    /// Replaces a range with text.
    Replace {
        /// Half-open range to replace.
        range: TextRange,
        /// Replacement text. Line breaks become paragraph boundaries.
        text: String,
    },
    /// Inserts one paragraph boundary at a caret.
    SplitParagraph {
        /// Caret position.
        at: TextPosition,
    },
    /// Merges a paragraph with the following one.
    MergeParagraph {
        /// Paragraph to merge with its successor.
        paragraph: usize,
    },
}

/// The result of applying a command batch.
///
/// A successful batch records one undo transaction covering every effective
/// command, so a single [`Editor::undo`] reverts the whole batch. A failed batch
/// leaves the document and both history stacks unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchOutcome {
    changed: bool,
    selection: Option<TextRange>,
    outcomes: Vec<EditOutcome>,
}

impl BatchOutcome {
    /// Returns `true` when at least one command changed the document.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Returns the selection after the last command, or `None` for an empty batch.
    #[must_use]
    pub fn selection(&self) -> Option<TextRange> {
        self.selection
    }

    /// Returns the per-command outcomes in application order.
    #[must_use]
    pub fn outcomes(&self) -> &[EditOutcome] {
        &self.outcomes
    }

    fn empty() -> Self {
        Self {
            changed: false,
            selection: None,
            outcomes: Vec::new(),
        }
    }
}

/// A rejected edit. Recoverable errors never mutate the document or history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    /// A paragraph does not exist, or an offset is past the paragraph's final
    /// grapheme boundary.
    InvalidPosition(TextPosition),
    /// The range start sorts after its end.
    RangeOutOfOrder {
        /// Inclusive start supplied by the caller.
        start: TextPosition,
        /// Exclusive end supplied by the caller.
        end: TextPosition,
    },
    /// A merge needs a following paragraph.
    CannotMergeLastParagraph {
        /// Paragraph requested for merging.
        paragraph: usize,
    },
    /// Inserted text contains a character that XML 1.0 cannot represent.
    InvalidTextCharacter(char),
}

impl fmt::Display for EditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPosition(position) => write!(
                formatter,
                "invalid text position: paragraph {}, grapheme offset {}",
                position.paragraph, position.grapheme_offset
            ),
            Self::RangeOutOfOrder { start, end } => write!(
                formatter,
                "range start ({}, {}) sorts after end ({}, {})",
                start.paragraph, start.grapheme_offset, end.paragraph, end.grapheme_offset
            ),
            Self::CannotMergeLastParagraph { paragraph } => write!(
                formatter,
                "paragraph {paragraph} has no following paragraph to merge"
            ),
            Self::InvalidTextCharacter(character) => write!(
                formatter,
                "text contains U+{:04X}, which XML 1.0 cannot represent",
                u32::from(*character)
            ),
        }
    }
}

impl std::error::Error for EditError {}

/// Current history counters and the configured logical-byte budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryStats {
    /// Number of transactions available to undo.
    pub undo_transactions: usize,
    /// Number of undone transactions available to redo.
    pub redo_transactions: usize,
    /// Retained UTF-8 text payload in historical patches.
    pub logical_bytes: usize,
    /// Configured logical-byte budget.
    pub budget_bytes: usize,
    /// Configured maximum retained transactions.
    pub max_transactions: usize,
}

/// A stateful editor for a plain-text [`Document`].
///
/// Each successful document-changing method records exactly one undo
/// transaction. Failed operations and operations whose selected text already
/// equals the normalized replacement leave the document and both history stacks
/// unchanged. A new successful edit after undo discards the redo branch.
#[derive(Debug, Clone)]
pub struct Editor {
    document: Document,
    undo: VecDeque<HistoryTransaction>,
    redo: VecDeque<HistoryTransaction>,
    history_budget_bytes: usize,
    max_history_transactions: usize,
    history_logical_bytes: usize,
    defer_history_trim: bool,
}

impl Editor {
    /// Creates an editor with [`DEFAULT_HISTORY_BUDGET_BYTES`].
    #[must_use]
    pub fn new(document: Document) -> Self {
        Self::with_history_limits(
            document,
            DEFAULT_HISTORY_BUDGET_BYTES,
            DEFAULT_MAX_HISTORY_TRANSACTIONS,
        )
    }

    /// Creates an editor with a custom logical text-payload history budget.
    ///
    /// A zero budget keeps only the newest transaction, including a transaction
    /// whose structural commands contain no text. Otherwise the newest
    /// transaction may exceed the budget and is retained for undo. The default
    /// maximum transaction count also applies.
    #[must_use]
    pub fn with_history_budget(document: Document, history_budget_bytes: usize) -> Self {
        Self::with_history_limits(
            document,
            history_budget_bytes,
            DEFAULT_MAX_HISTORY_TRANSACTIONS,
        )
    }

    /// Creates an editor with independent logical-byte and transaction-count
    /// limits.
    ///
    /// A zero value for either limit still retains only the newest transaction.
    /// Structural commands whose text payload is zero are bounded by
    /// `max_history_transactions`.
    #[must_use]
    pub fn with_history_limits(
        document: Document,
        history_budget_bytes: usize,
        max_history_transactions: usize,
    ) -> Self {
        Self {
            document,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            history_budget_bytes,
            max_history_transactions,
            history_logical_bytes: 0,
            defer_history_trim: false,
        }
    }

    /// Borrows the current document.
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Consumes the editor and returns its document without history.
    #[must_use]
    pub fn into_document(self) -> Document {
        self.document
    }

    /// Returns current undo/redo counts and their logical payload size.
    #[must_use]
    pub fn history_stats(&self) -> HistoryStats {
        HistoryStats {
            undo_transactions: self.undo.len(),
            redo_transactions: self.redo.len(),
            logical_bytes: self.history_logical_bytes,
            budget_bytes: self.history_budget_bytes,
            max_transactions: self.max_history_transactions,
        }
    }

    /// Returns whether [`Editor::undo`] currently has a transaction.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Returns whether [`Editor::redo`] currently has a transaction.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Inserts normalized plain text at an empty range.
    pub fn insert(
        &mut self,
        position: TextPosition,
        text: impl AsRef<str>,
    ) -> Result<EditOutcome, EditError> {
        self.replace(TextRange::caret(position), text)
    }

    /// Deletes a non-empty range. An empty range is an unchanged no-op.
    pub fn delete(&mut self, range: TextRange) -> Result<EditOutcome, EditError> {
        self.replace(range, "")
    }

    /// Replaces a range with normalized plain text.
    ///
    /// CRLF, LF, and CR in `text` are normalized to paragraph separators. The
    /// returned selection is collapsed immediately after the inserted text.
    /// Replacing selected text with its exact current text is an unchanged
    /// no-op and does not normalize untouched runs.
    pub fn replace(
        &mut self,
        range: TextRange,
        text: impl AsRef<str>,
    ) -> Result<EditOutcome, EditError> {
        let (start_byte, end_byte) = self.validate_and_resolve_range(range)?;
        let normalized = normalize_text(text.as_ref())?;
        if self.range_text_equals(range, start_byte, end_byte, &normalized) {
            return Ok(EditOutcome::unchanged(range));
        }

        let single_paragraph = range.start.paragraph == range.end.paragraph
            && !self.document.paragraphs().is_empty()
            && !normalized.contains('\n');
        let slot_change = if single_paragraph {
            let index = range.start.paragraph;
            let before_len = paragraph_text(&self.document.paragraphs()[index]).len();
            let before = self.document.paragraphs()[index]
                .slot_bounds()
                .map(<[usize]>::to_vec);
            let after = before.as_ref().and_then(|bounds| {
                if bounds.last().copied() != Some(before_len) {
                    return None;
                }
                let mut updated = bounds.clone();
                apply_slot_bounds(
                    &mut updated,
                    start_byte,
                    end_byte - start_byte,
                    normalized.len(),
                )
                .then_some(updated)
            });
            self.document.paragraphs_mut()[index].set_slot_bounds(after.clone());
            SlotChange::Replace {
                paragraph: index,
                before,
                after,
            }
        } else {
            // Structural edits leave slot bounds untouched. A surviving paragraph
            // then holds temporarily stale bounds, which fidelity save rejects via
            // the paragraph count/identity check; undo restores its text and the
            // bounds become valid again. Capturing every paragraph's bounds here
            // would copy the whole document per structural edit.
            SlotChange::Structural
        };

        let mut commands = Vec::new();
        if self.document.paragraphs().is_empty() {
            self.document.push_empty_paragraph();
            commands.push(PatchCommand::InsertEmptyParagraph { paragraph: 0 });
        }
        let start_run = self.ensure_run_boundary(range.start.paragraph, start_byte, &mut commands);
        let end_run = self.ensure_run_boundary(range.end.paragraph, end_byte, &mut commands);

        let mut joined_end_run = end_run;
        for paragraph in range.start.paragraph..range.end.paragraph {
            joined_end_run += self.document.paragraphs()[paragraph].runs().len();
        }

        for _ in range.start.paragraph + 1..=range.end.paragraph {
            self.join_next(range.start.paragraph, &mut commands);
        }

        self.splice_runs(
            range.start.paragraph,
            start_run,
            start_run..joined_end_run,
            Vec::new(),
            &mut commands,
        );
        let caret = self.insert_lines(range.start.paragraph, start_run, &normalized, &mut commands);

        let selection = TextRange::caret(caret);
        let transaction = HistoryTransaction::new(range, selection, commands, slot_change);
        self.record_transaction(transaction);
        Ok(EditOutcome::changed_with_selection(selection))
    }

    /// Splits a paragraph at `position`, inserting one paragraph boundary.
    ///
    /// On an entirely empty document, position `(0, 0)` creates two consecutive
    /// empty paragraphs. The returned caret is at the start of the second one.
    pub fn split_paragraph(&mut self, position: TextPosition) -> Result<EditOutcome, EditError> {
        self.replace(TextRange::caret(position), "\n")
    }

    /// Merges paragraph `paragraph` with the paragraph after it.
    ///
    /// The paragraph boundary is removed and the returned caret is placed at
    /// the join point.
    pub fn merge_paragraph(&mut self, paragraph: usize) -> Result<EditOutcome, EditError> {
        let paragraphs = self.document.paragraphs();
        if paragraph >= paragraphs.len() {
            return Err(EditError::InvalidPosition(TextPosition::new(paragraph, 0)));
        }
        if paragraph + 1 >= paragraphs.len() {
            return Err(EditError::CannotMergeLastParagraph { paragraph });
        }
        let left_len = grapheme_count(&paragraph_text(&paragraphs[paragraph]));
        let range = TextRange::new(
            TextPosition::new(paragraph, left_len),
            TextPosition::new(paragraph + 1, 0),
        );
        self.replace(range, "")
    }

    /// Applies one data command.
    pub fn apply(&mut self, command: EditCommand) -> Result<EditOutcome, EditError> {
        self.dispatch(command)
    }

    /// Applies commands as one atomic batch.
    ///
    /// On success the effective commands are coalesced into a single undo
    /// transaction, so one [`Editor::undo`] reverts the whole batch. If any
    /// command fails, every command already applied by this batch is reversed
    /// and the document, undo stack and redo stack are left exactly as they were
    /// before the call. The batch never clones the document.
    pub fn apply_batch<I>(&mut self, commands: I) -> Result<BatchOutcome, EditError>
    where
        I: IntoIterator<Item = EditCommand>,
    {
        let commands = commands.into_iter().collect::<Vec<_>>();
        if commands.is_empty() {
            return Ok(BatchOutcome::empty());
        }

        let undo_base = self.undo.len();
        let bytes_base = self.history_logical_bytes;
        let redo_base = std::mem::take(&mut self.redo);
        let redo_bytes = redo_base.iter().fold(0usize, |total, entry| {
            total.saturating_add(entry.logical_bytes)
        });
        self.history_logical_bytes = self.history_logical_bytes.saturating_sub(redo_bytes);
        self.defer_history_trim = true;

        let mut outcomes = Vec::with_capacity(commands.len());
        let mut failure = None;
        for command in commands {
            match self.dispatch(command) {
                Ok(outcome) => outcomes.push(outcome),
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        self.defer_history_trim = false;

        if let Some(error) = failure {
            while self.undo.len() > undo_base {
                self.revert_last_transaction();
            }
            self.redo = redo_base;
            self.history_logical_bytes = bytes_base;
            return Err(error);
        }

        if self.undo.len() == undo_base {
            // Every command was a no-op, so the redo branch must survive.
            self.redo = redo_base;
            self.history_logical_bytes = bytes_base;
            let selection = outcomes.last().map(|outcome| outcome.selection());
            return Ok(BatchOutcome {
                changed: false,
                selection,
                outcomes,
            });
        }

        let added = self.undo.drain(undo_base..).collect::<Vec<_>>();
        let mut merged_commands = Vec::new();
        let mut merged_slot_changes = Vec::new();
        let mut logical_bytes = 0usize;
        for transaction in &added {
            merged_commands.extend(transaction.commands.iter().cloned());
            merged_slot_changes.extend(transaction.slot_changes.iter().cloned());
            logical_bytes = logical_bytes.saturating_add(transaction.logical_bytes);
        }
        let composite = HistoryTransaction {
            before: added.first().expect("batch recorded at least one").before,
            after: added.last().expect("batch recorded at least one").after,
            commands: merged_commands,
            logical_bytes,
            slot_changes: merged_slot_changes,
        };
        // `history_logical_bytes` already counts the drained transactions, so
        // pushing the composite (same total payload) keeps it accurate.
        self.undo.push_back(composite);
        self.trim_history();

        let changed = outcomes.iter().any(|outcome| outcome.changed());
        let selection = outcomes.last().map(|outcome| outcome.selection());
        Ok(BatchOutcome {
            changed,
            selection,
            outcomes,
        })
    }

    fn dispatch(&mut self, command: EditCommand) -> Result<EditOutcome, EditError> {
        match command {
            EditCommand::Insert { at, text } => self.insert(at, text),
            EditCommand::Delete { range } => self.delete(range),
            EditCommand::Replace { range, text } => self.replace(range, text),
            EditCommand::SplitParagraph { at } => self.split_paragraph(at),
            EditCommand::MergeParagraph { paragraph } => self.merge_paragraph(paragraph),
        }
    }

    /// Undoes the newest transaction in exact reverse command order.
    pub fn undo(&mut self) -> Option<EditOutcome> {
        let transaction = self.undo.pop_back()?;
        self.apply_reverse(&transaction.commands);
        for change in transaction.slot_changes.iter().rev() {
            self.apply_slot_change_reverse(change);
        }
        let outcome = EditOutcome::changed_with_selection(transaction.before);
        self.redo.push_back(transaction);
        Some(outcome)
    }

    /// Redoes the next previously undone transaction using exact internal
    /// run/byte locations. User grapheme positions are never reapplied.
    pub fn redo(&mut self) -> Option<EditOutcome> {
        let transaction = self.redo.pop_back()?;
        self.apply_forward(&transaction.commands);
        for change in &transaction.slot_changes {
            self.apply_slot_change_forward(change);
        }
        let outcome = EditOutcome::changed_with_selection(transaction.after);
        self.undo.push_back(transaction);
        Some(outcome)
    }

    fn validate_and_resolve_range(&self, range: TextRange) -> Result<(usize, usize), EditError> {
        let start_byte = self.resolve_position(range.start)?;
        let end_byte = if range.start == range.end {
            start_byte
        } else {
            self.resolve_position(range.end)?
        };
        if range.start > range.end {
            return Err(EditError::RangeOutOfOrder {
                start: range.start,
                end: range.end,
            });
        }
        Ok((start_byte, end_byte))
    }

    fn resolve_position(&self, position: TextPosition) -> Result<usize, EditError> {
        let paragraphs = self.document.paragraphs();
        if paragraphs.is_empty() {
            return if position == TextPosition::new(0, 0) {
                Ok(0)
            } else {
                Err(EditError::InvalidPosition(position))
            };
        }
        let Some(paragraph) = paragraphs.get(position.paragraph) else {
            return Err(EditError::InvalidPosition(position));
        };
        let text = paragraph_text(paragraph);
        byte_offset_at_grapheme_bounded(&text, position.grapheme_offset)
            .ok_or(EditError::InvalidPosition(position))
    }

    fn range_text_equals(
        &self,
        range: TextRange,
        start_byte: usize,
        end_byte: usize,
        expected: &str,
    ) -> bool {
        if self.document.paragraphs().is_empty() {
            return expected.is_empty();
        }
        let mut remaining = expected;
        for paragraph_index in range.start.paragraph..=range.end.paragraph {
            let text = paragraph_text(&self.document.paragraphs()[paragraph_index]);
            let start = if paragraph_index == range.start.paragraph {
                start_byte
            } else {
                0
            };
            let end = if paragraph_index == range.end.paragraph {
                end_byte
            } else {
                text.len()
            };
            let segment = &text[start..end];
            if !remaining.starts_with(segment) {
                return false;
            }
            remaining = &remaining[segment.len()..];
            if paragraph_index != range.end.paragraph {
                if !remaining.starts_with('\n') {
                    return false;
                }
                remaining = &remaining[1..];
            }
        }
        remaining.is_empty()
    }

    fn ensure_run_boundary(
        &mut self,
        paragraph: usize,
        paragraph_byte_offset: usize,
        commands: &mut Vec<PatchCommand>,
    ) -> usize {
        let mut run_start = 0;
        for (run_index, run) in self.document.paragraphs()[paragraph]
            .runs()
            .iter()
            .enumerate()
        {
            let run_end = run_start + run.text().len();
            if paragraph_byte_offset == run_start {
                return run_index;
            }
            if paragraph_byte_offset < run_end {
                let local_offset = paragraph_byte_offset - run_start;
                let suffix = self.document.paragraphs_mut()[paragraph].runs_mut()[run_index]
                    .text_mut()
                    .split_off(local_offset);
                self.document.paragraphs_mut()[paragraph]
                    .runs_mut()
                    .insert(run_index + 1, TextRun::new(suffix));
                commands.push(PatchCommand::SplitRun {
                    paragraph,
                    run: run_index,
                    byte_offset: local_offset,
                });
                return run_index + 1;
            }
            if paragraph_byte_offset == run_end {
                return run_index + 1;
            }
            run_start = run_end;
        }
        debug_assert_eq!(
            paragraph_byte_offset,
            self.document.paragraphs()[paragraph]
                .runs()
                .iter()
                .map(|run| run.text().len())
                .sum::<usize>()
        );
        self.document.paragraphs()[paragraph].runs().len()
    }

    fn splice_runs(
        &mut self,
        paragraph: usize,
        index: usize,
        removed_range: std::ops::Range<usize>,
        inserted: Vec<TextRun>,
        commands: &mut Vec<PatchCommand>,
    ) {
        if removed_range.is_empty() && inserted.is_empty() {
            return;
        }
        let removed = self.document.paragraphs_mut()[paragraph]
            .runs_mut()
            .drain(removed_range)
            .collect::<Vec<_>>();
        self.document.paragraphs_mut()[paragraph]
            .runs_mut()
            .splice(index..index, inserted.iter().cloned());
        let mut removed = removed;
        let mut inserted = inserted;
        compact_runs(&mut removed);
        compact_runs(&mut inserted);
        commands.push(PatchCommand::RunSplice {
            paragraph,
            run: index,
            removed,
            inserted,
        });
    }

    fn insert_lines(
        &mut self,
        paragraph: usize,
        run: usize,
        normalized: &str,
        commands: &mut Vec<PatchCommand>,
    ) -> TextPosition {
        let lines = normalized.split('\n').collect::<Vec<_>>();
        let first = line_runs(lines[0]);
        let mut current_paragraph = paragraph;
        let mut current_run = run;
        let first_len = first.len();
        self.splice_runs(
            current_paragraph,
            current_run,
            current_run..current_run,
            first,
            commands,
        );
        current_run += first_len;

        for line in lines.into_iter().skip(1) {
            self.split_paragraph_internal(current_paragraph, current_run, commands);
            current_paragraph += 1;
            current_run = 0;
            let runs = line_runs(line);
            let count = runs.len();
            self.splice_runs(
                current_paragraph,
                current_run,
                current_run..current_run,
                runs,
                commands,
            );
            current_run += count;
        }

        let text = paragraph_text(&self.document.paragraphs()[current_paragraph]);
        let byte_boundary = self.document.paragraphs()[current_paragraph]
            .runs()
            .iter()
            .take(current_run)
            .map(|run| run.text().len())
            .sum::<usize>();
        debug_assert!(text.is_char_boundary(byte_boundary));
        TextPosition::new(
            current_paragraph,
            grapheme_offset_at_or_after(&text, byte_boundary),
        )
    }

    fn split_paragraph_internal(
        &mut self,
        paragraph: usize,
        run: usize,
        commands: &mut Vec<PatchCommand>,
    ) {
        let tail = self.document.paragraphs_mut()[paragraph]
            .runs_mut()
            .drain(run..)
            .collect::<Vec<_>>();
        self.document
            .paragraphs_mut()
            .insert(paragraph + 1, Paragraph::from_runs(tail));
        commands.push(PatchCommand::SplitParagraph { paragraph, run });
    }

    fn join_next(&mut self, paragraph: usize, commands: &mut Vec<PatchCommand>) {
        let split_at_run = self.document.paragraphs()[paragraph].runs().len();
        let right_id = self.document.paragraphs()[paragraph + 1].id();
        let right_bounds = self.document.paragraphs()[paragraph + 1]
            .slot_bounds()
            .map(<[usize]>::to_vec);
        let tail = std::mem::take(self.document.paragraphs_mut()[paragraph + 1].runs_mut());
        self.document.paragraphs_mut()[paragraph]
            .runs_mut()
            .extend(tail);
        self.document.paragraphs_mut().remove(paragraph + 1);
        commands.push(PatchCommand::JoinParagraphs {
            paragraph,
            split_at_run,
            right_id,
            right_bounds,
        });
    }

    fn record_transaction(&mut self, transaction: HistoryTransaction) {
        let discarded_redo_bytes = self.redo.iter().fold(0usize, |total, entry| {
            total.saturating_add(entry.logical_bytes)
        });
        self.history_logical_bytes = self
            .history_logical_bytes
            .saturating_sub(discarded_redo_bytes);
        self.redo.clear();
        self.history_logical_bytes = self
            .history_logical_bytes
            .saturating_add(transaction.logical_bytes);
        self.undo.push_back(transaction);
        if !self.defer_history_trim {
            self.trim_history();
        }
    }

    /// Evicts the oldest undo transactions until both limits are satisfied.
    ///
    /// Evicting an undo transaction only discards its ability to be undone.
    /// Paragraph slot bounds already reflect every applied edit, so the saved
    /// copy stays correct without retaining per-edit text.
    fn trim_history(&mut self) {
        while (self.history_budget_bytes == 0
            || self.history_logical_bytes > self.history_budget_bytes
            || self.undo.len() > self.max_history_transactions)
            && self.undo.len() > 1
        {
            let removed = self.undo.pop_front().expect("history length checked");
            self.history_logical_bytes = self
                .history_logical_bytes
                .saturating_sub(removed.logical_bytes);
        }
    }

    fn revert_last_transaction(&mut self) -> bool {
        let Some(transaction) = self.undo.pop_back() else {
            return false;
        };
        self.apply_reverse(&transaction.commands);
        for change in transaction.slot_changes.iter().rev() {
            self.apply_slot_change_reverse(change);
        }
        true
    }

    fn apply_forward(&mut self, commands: &[PatchCommand]) {
        for command in commands {
            self.apply_command(command);
        }
    }

    fn apply_reverse(&mut self, commands: &[PatchCommand]) {
        for command in commands.iter().rev() {
            self.revert_command(command);
        }
    }

    fn apply_slot_change_forward(&mut self, change: &SlotChange) {
        if let SlotChange::Replace {
            paragraph, after, ..
        } = change
        {
            if let Some(paragraph) = self.document.paragraphs_mut().get_mut(*paragraph) {
                paragraph.set_slot_bounds(after.clone());
            }
        }
    }

    fn apply_slot_change_reverse(&mut self, change: &SlotChange) {
        if let SlotChange::Replace {
            paragraph, before, ..
        } = change
        {
            if let Some(paragraph) = self.document.paragraphs_mut().get_mut(*paragraph) {
                paragraph.set_slot_bounds(before.clone());
            }
        }
    }

    fn apply_command(&mut self, command: &PatchCommand) {
        match command {
            PatchCommand::InsertEmptyParagraph { paragraph } => {
                self.document
                    .paragraphs_mut()
                    .insert(*paragraph, Paragraph::new());
            }
            PatchCommand::SplitRun {
                paragraph,
                run,
                byte_offset,
            } => {
                let suffix = self.document.paragraphs_mut()[*paragraph].runs_mut()[*run]
                    .text_mut()
                    .split_off(*byte_offset);
                self.document.paragraphs_mut()[*paragraph]
                    .runs_mut()
                    .insert(*run + 1, TextRun::new(suffix));
            }
            PatchCommand::RunSplice {
                paragraph,
                run,
                removed,
                inserted,
            } => {
                let actual = self.document.paragraphs_mut()[*paragraph]
                    .runs_mut()
                    .drain(*run..*run + removed.len())
                    .collect::<Vec<_>>();
                debug_assert_eq!(&actual, removed);
                self.document.paragraphs_mut()[*paragraph]
                    .runs_mut()
                    .splice(*run..*run, inserted.iter().cloned());
            }
            PatchCommand::SplitParagraph { paragraph, run } => {
                self.split_paragraph_internal(*paragraph, *run, &mut Vec::new());
            }
            PatchCommand::JoinParagraphs {
                paragraph,
                split_at_run: _,
                right_id: _,
                right_bounds: _,
            } => {
                self.join_next(*paragraph, &mut Vec::new());
            }
        }
    }

    fn revert_command(&mut self, command: &PatchCommand) {
        match command {
            PatchCommand::InsertEmptyParagraph { paragraph } => {
                self.document.paragraphs_mut().remove(*paragraph);
            }
            PatchCommand::SplitRun {
                paragraph,
                run,
                byte_offset: _,
            } => {
                let suffix = self.document.paragraphs_mut()[*paragraph]
                    .runs_mut()
                    .remove(*run + 1);
                self.document.paragraphs_mut()[*paragraph].runs_mut()[*run]
                    .text_mut()
                    .push_str(suffix.text());
            }
            PatchCommand::RunSplice {
                paragraph,
                run,
                removed,
                inserted,
            } => {
                let actual = self.document.paragraphs_mut()[*paragraph]
                    .runs_mut()
                    .drain(*run..*run + inserted.len())
                    .collect::<Vec<_>>();
                debug_assert_eq!(&actual, inserted);
                self.document.paragraphs_mut()[*paragraph]
                    .runs_mut()
                    .splice(*run..*run, removed.iter().cloned());
            }
            PatchCommand::SplitParagraph { paragraph, .. } => {
                self.join_next_untracked(*paragraph);
            }
            PatchCommand::JoinParagraphs {
                paragraph,
                split_at_run,
                right_id,
                right_bounds,
            } => {
                self.split_paragraph_untracked(
                    *paragraph,
                    *split_at_run,
                    *right_id,
                    right_bounds.clone(),
                );
            }
        }
    }

    fn split_paragraph_untracked(
        &mut self,
        paragraph: usize,
        run: usize,
        right_id: Option<ParagraphId>,
        right_bounds: Option<Vec<usize>>,
    ) {
        let tail = self.document.paragraphs_mut()[paragraph]
            .runs_mut()
            .drain(run..)
            .collect::<Vec<_>>();
        let mut restored = Paragraph::from_runs_with_optional_id(tail, right_id);
        restored.set_slot_bounds(right_bounds);
        self.document
            .paragraphs_mut()
            .insert(paragraph + 1, restored);
    }

    fn join_next_untracked(&mut self, paragraph: usize) {
        let tail = std::mem::take(self.document.paragraphs_mut()[paragraph + 1].runs_mut());
        self.document.paragraphs_mut()[paragraph]
            .runs_mut()
            .extend(tail);
        self.document.paragraphs_mut().remove(paragraph + 1);
    }
}

#[derive(Debug, Clone)]
struct HistoryTransaction {
    commands: Vec<PatchCommand>,
    before: TextRange,
    after: TextRange,
    logical_bytes: usize,
    slot_changes: Vec<SlotChange>,
}

impl HistoryTransaction {
    fn new(
        before: TextRange,
        after: TextRange,
        commands: Vec<PatchCommand>,
        slot_change: SlotChange,
    ) -> Self {
        let logical_bytes = commands.iter().fold(0usize, |total, command| {
            total.saturating_add(command.logical_bytes())
        });
        Self {
            commands,
            before,
            after,
            logical_bytes,
            slot_changes: vec![slot_change],
        }
    }
}

/// Per-paragraph slot-boundary state changes made by one edit.
///
/// Only single-paragraph replacements change the boundaries; undo restores the
/// `before` snapshot and redo restores the `after` snapshot. Each snapshot is
/// proportional to the number of original text nodes, not to the paragraph
/// length, so history stays small regardless of edit count. Structural edits
/// need no snapshot because they never rewrite these boundaries.
#[derive(Debug, Clone)]
enum SlotChange {
    Replace {
        paragraph: usize,
        before: Option<Vec<usize>>,
        after: Option<Vec<usize>>,
    },
    Structural,
}

#[derive(Debug, Clone)]
enum PatchCommand {
    InsertEmptyParagraph {
        paragraph: usize,
    },
    SplitRun {
        paragraph: usize,
        run: usize,
        byte_offset: usize,
    },
    RunSplice {
        paragraph: usize,
        run: usize,
        removed: Vec<TextRun>,
        inserted: Vec<TextRun>,
    },
    SplitParagraph {
        paragraph: usize,
        run: usize,
    },
    JoinParagraphs {
        paragraph: usize,
        split_at_run: usize,
        right_id: Option<ParagraphId>,
        right_bounds: Option<Vec<usize>>,
    },
}

impl PatchCommand {
    fn logical_bytes(&self) -> usize {
        match self {
            Self::RunSplice {
                removed, inserted, ..
            } => removed
                .iter()
                .chain(inserted)
                .fold(0usize, |total, run| total.saturating_add(run.text().len())),
            Self::InsertEmptyParagraph { .. }
            | Self::SplitRun { .. }
            | Self::SplitParagraph { .. }
            | Self::JoinParagraphs { .. } => 0,
        }
    }
}

fn paragraph_text(paragraph: &Paragraph) -> Cow<'_, str> {
    if let [run] = paragraph.runs() {
        return Cow::Borrowed(run.text());
    }
    let capacity = paragraph
        .runs()
        .iter()
        .map(|run| run.text().len())
        .sum::<usize>();
    let mut text = String::with_capacity(capacity);
    for run in paragraph.runs() {
        text.push_str(run.text());
    }
    Cow::Owned(text)
}

fn grapheme_count(text: &str) -> usize {
    text.graphemes(true).count()
}

fn byte_offset_at_grapheme_bounded(text: &str, offset: usize) -> Option<usize> {
    if offset == 0 {
        return Some(0);
    }
    let mut grapheme_index = 0;
    for (byte, _) in text.grapheme_indices(true) {
        if grapheme_index == offset {
            return Some(byte);
        }
        grapheme_index += 1;
    }
    if grapheme_index == offset {
        Some(text.len())
    } else {
        None
    }
}

fn normalize_text(input: &str) -> Result<String, EditError> {
    let mut normalized = String::with_capacity(input.len());
    let mut characters = input.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                normalized.push('\n');
            }
            _ if is_valid_xml_character(character) => normalized.push(character),
            _ => return Err(EditError::InvalidTextCharacter(character)),
        }
    }
    Ok(normalized)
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

fn compact_runs(runs: &mut [TextRun]) {
    for run in runs {
        run.text_mut().shrink_to_fit();
    }
}

fn line_runs(line: &str) -> Vec<TextRun> {
    if line.is_empty() {
        Vec::new()
    } else {
        vec![TextRun::new(line)]
    }
}

fn grapheme_offset_at_or_after(text: &str, byte_boundary: usize) -> usize {
    let mut grapheme_index = 0;
    for (grapheme_start, _) in text.grapheme_indices(true) {
        if grapheme_start >= byte_boundary {
            return grapheme_index;
        }
        grapheme_index += 1;
    }
    grapheme_index
}

/// Updates original-text-node byte boundaries after replacing the paragraph
/// range `[start, start + removed_len)` with `inserted_len` bytes.
///
/// Every inserted byte is charged to the slot that contains `start`; slots that
/// the range covered are emptied and the final slot keeps its suffix, matching
/// how the faithful writer distributes text across the original text nodes.
/// Returns `false` without modifying `bounds` when the range is inconsistent.
fn apply_slot_bounds(
    bounds: &mut [usize],
    start: usize,
    removed_len: usize,
    inserted_len: usize,
) -> bool {
    if bounds.len() < 2 || bounds[0] != 0 || bounds.windows(2).any(|pair| pair[0] > pair[1]) {
        return false;
    }
    let total = bounds[bounds.len() - 1];
    let Some(end) = start.checked_add(removed_len) else {
        return false;
    };
    let Some(inserted_end) = start.checked_add(inserted_len) else {
        return false;
    };
    if start > end || end > total {
        return false;
    }

    let start_slot = slot_index_at(bounds, start);
    let end_slot = slot_index_at(bounds, end);
    let delta = inserted_len as isize - removed_len as isize;
    let mut updated = bounds.to_vec();
    if start_slot == end_slot {
        for index in (start_slot + 1)..updated.len() {
            let Some(value) = (bounds[index] as isize).checked_add(delta) else {
                return false;
            };
            if value < 0 {
                return false;
            }
            updated[index] = value as usize;
        }
    } else {
        for value in updated.iter_mut().take(end_slot + 1).skip(start_slot + 1) {
            *value = inserted_end;
        }
        for index in (end_slot + 1)..updated.len() {
            let Some(value) = (bounds[index] as isize).checked_add(delta) else {
                return false;
            };
            if value < 0 {
                return false;
            }
            updated[index] = value as usize;
        }
    }
    if updated.windows(2).any(|pair| pair[0] > pair[1]) {
        return false;
    }
    bounds.copy_from_slice(&updated);
    true
}

fn slot_index_at(bounds: &[usize], offset: usize) -> usize {
    let slots = bounds.len() - 1;
    for index in 0..slots {
        let end = bounds[index + 1];
        if offset < end {
            return index;
        }
        if offset == end && index + 1 == slots {
            return index;
        }
    }
    slots - 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(runs: &[&str]) -> Paragraph {
        Paragraph::from_runs(runs.iter().copied().map(TextRun::new).collect::<Vec<_>>())
    }

    fn document(paragraphs: Vec<Paragraph>) -> Document {
        Document::from_paragraphs(paragraphs)
    }

    fn paragraph_texts(editor: &Editor) -> Vec<String> {
        editor
            .document()
            .paragraphs()
            .iter()
            .map(|paragraph| paragraph_text(paragraph).into_owned())
            .collect()
    }

    #[test]
    fn same_paragraph_replacement_uses_absolute_run_end() {
        let original = document(vec![paragraph(&["01", "23", "45", "67", "89"])]);
        let mut editor = Editor::new(original.clone());
        let outcome = editor
            .replace(
                TextRange::new(TextPosition::new(0, 1), TextPosition::new(0, 4)),
                "X",
            )
            .unwrap();

        assert!(outcome.changed());
        assert_eq!(paragraph_texts(&editor), ["0X456789"]);
        assert_eq!(outcome.selection().start(), TextPosition::new(0, 2));
        assert_eq!(
            editor.undo().unwrap().selection().start(),
            TextPosition::new(0, 1)
        );
        assert_eq!(editor.document(), &original);
        assert_eq!(
            editor.redo().unwrap().selection().start(),
            TextPosition::new(0, 2)
        );
        assert_eq!(paragraph_texts(&editor), ["0X456789"]);
    }

    #[test]
    fn cross_paragraph_replacement_uses_joined_absolute_run_indices() {
        let original = document(vec![
            paragraph(&["A0", "B1", "C2"]),
            paragraph(&["D3", "E4", "F5"]),
        ]);
        let mut editor = Editor::new(original.clone());
        editor
            .replace(
                TextRange::new(TextPosition::new(0, 2), TextPosition::new(1, 2)),
                "X",
            )
            .unwrap();

        assert_eq!(paragraph_texts(&editor), ["A0XE4F5"]);
        editor.undo().unwrap();
        assert_eq!(editor.document(), &original);
        editor.redo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["A0XE4F5"]);
    }

    #[test]
    fn cross_paragraph_replacement_crosses_consecutive_empty_paragraphs() {
        let original = document(vec![
            paragraph(&["a0", "b1", "c2"]),
            Paragraph::new(),
            Paragraph::new(),
            paragraph(&["D3", "E4", "F5"]),
        ]);
        let mut editor = Editor::new(original.clone());
        editor
            .replace(
                TextRange::new(TextPosition::new(0, 2), TextPosition::new(3, 2)),
                "X",
            )
            .unwrap();

        assert_eq!(paragraph_texts(&editor), ["a0XE4F5"]);
        editor.undo().unwrap();
        assert_eq!(editor.document(), &original);
        editor.redo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["a0XE4F5"]);
    }

    #[test]
    fn split_and_merge_restore_exact_runs() {
        let original = document(vec![paragraph(&["ab", "cd"]), Paragraph::new()]);
        let mut editor = Editor::new(original.clone());

        editor.split_paragraph(TextPosition::new(0, 2)).unwrap();
        assert_eq!(paragraph_texts(&editor), ["ab", "cd", ""]);
        editor.merge_paragraph(0).unwrap();
        assert_eq!(editor.document(), &original);
        editor.merge_paragraph(0).unwrap();
        assert_eq!(paragraph_texts(&editor), ["abcd"]);

        editor.undo().unwrap();
        assert_eq!(editor.document(), &original);
        editor.undo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["ab", "cd", ""]);
        editor.undo().unwrap();
        assert_eq!(editor.document(), &original);
    }

    #[test]
    fn cross_run_graphemes_and_emoji_zwj_round_trip_exactly() {
        let original = document(vec![Paragraph::from_runs([
            TextRun::new("a"),
            TextRun::new("e"),
            TextRun::new("\u{301}"),
            TextRun::new("👩"),
            TextRun::new("\u{200d}"),
            TextRun::new("💻"),
            TextRun::new("z"),
        ])]);
        let mut editor = Editor::new(original.clone());

        editor
            .replace(
                TextRange::new(TextPosition::new(0, 1), TextPosition::new(0, 3)),
                "中",
            )
            .unwrap();
        assert_eq!(paragraph_texts(&editor), ["a中z"]);
        editor.undo().unwrap();
        assert_eq!(editor.document(), &original);
        editor.redo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["a中z"]);
    }

    #[test]
    fn caret_uses_revised_document_and_snaps_forward_across_a_joined_cluster() {
        let original = document(vec![paragraph(&["\u{301}x"])]);
        let mut editor = Editor::new(original.clone());
        let outcome = editor.insert(TextPosition::new(0, 0), "e").unwrap();
        assert_eq!(paragraph_texts(&editor), ["e\u{301}x"]);
        assert_eq!(outcome.selection().start(), TextPosition::new(0, 1));

        editor.undo().unwrap();
        assert_eq!(editor.document(), &original);
        assert_eq!(
            editor.redo().unwrap().selection().start(),
            TextPosition::new(0, 1)
        );

        let joined = document(vec![paragraph(&["a"]), paragraph(&["\u{301}b"])]);
        let mut editor = Editor::new(joined.clone());
        let outcome = editor
            .delete(TextRange::new(
                TextPosition::new(0, 1),
                TextPosition::new(1, 0),
            ))
            .unwrap();
        assert_eq!(paragraph_texts(&editor), ["a\u{301}b"]);
        assert_eq!(outcome.selection().start(), TextPosition::new(0, 1));
        editor.undo().unwrap();
        assert_eq!(editor.document(), &joined);
        assert_eq!(
            editor.redo().unwrap().selection().start(),
            TextPosition::new(0, 1)
        );
    }

    #[test]
    fn exact_cross_paragraph_crlf_sample_returns_revised_caret() {
        let original = document(vec![
            Paragraph::new(),
            paragraph(&["旧段"]),
            paragraph(&["第三段"]),
        ]);
        let mut editor = Editor::new(original.clone());
        let outcome = editor
            .replace(
                TextRange::new(TextPosition::new(1, 0), TextPosition::new(2, 3)),
                "新增一段 😀\r\n第三段",
            )
            .unwrap();

        assert_eq!(paragraph_texts(&editor), ["", "新增一段 😀", "第三段"]);
        assert_eq!(outcome.selection().start(), TextPosition::new(2, 3));
        let undone = editor.undo().unwrap();
        assert_eq!(undone.selection().start(), TextPosition::new(1, 0));
        assert_eq!(editor.document(), &original);
        let redone = editor.redo().unwrap();
        assert_eq!(redone.selection().start(), TextPosition::new(2, 3));
    }

    #[test]
    fn crlf_blank_paragraphs_trailing_newline_and_empty_document_are_supported() {
        let mut zero = Editor::new(Document::new());
        let outcome = zero.insert(TextPosition::new(0, 0), "甲\r\n乙").unwrap();
        assert_eq!(paragraph_texts(&zero), ["甲", "乙"]);
        assert_eq!(outcome.selection().start(), TextPosition::new(1, 1));
        zero.undo().unwrap();
        assert!(zero.document().paragraphs().is_empty());

        let mut split_zero = Editor::new(Document::new());
        split_zero.split_paragraph(TextPosition::new(0, 0)).unwrap();
        assert_eq!(paragraph_texts(&split_zero), ["", ""]);

        let mut editor = Editor::new(document(vec![paragraph(&["a"])]));
        let outcome = editor.insert(TextPosition::new(0, 1), "\r\n").unwrap();
        assert_eq!(paragraph_texts(&editor), ["a", ""]);
        assert_eq!(outcome.selection().start(), TextPosition::new(1, 0));

        let mut blanks = Editor::new(document(vec![
            paragraph(&["a"]),
            Paragraph::new(),
            Paragraph::new(),
            paragraph(&["b"]),
        ]));
        blanks
            .replace(
                TextRange::new(TextPosition::new(0, 1), TextPosition::new(3, 0)),
                "\r\n\r\nX\r\n\r\n",
            )
            .unwrap();
        assert_eq!(paragraph_texts(&blanks), ["a", "", "X", "", "b"]);
    }

    #[test]
    fn errors_and_no_ops_preserve_history_and_redo_branch() {
        let mut editor = Editor::new(document(vec![paragraph(&["abc"])]));
        editor.insert(TextPosition::new(0, 1), "X").unwrap();
        editor.undo().unwrap();
        let document = editor.document().clone();
        let history = editor.history_stats();

        assert!(
            !editor
                .replace(
                    TextRange::new(TextPosition::new(0, 1), TextPosition::new(0, 1)),
                    "",
                )
                .unwrap()
                .changed()
        );
        assert!(matches!(
            editor.insert(TextPosition::new(9, 0), "x"),
            Err(EditError::InvalidPosition(_))
        ));
        assert!(matches!(
            editor.delete(TextRange::new(
                TextPosition::new(0, 2),
                TextPosition::new(0, 1),
            )),
            Err(EditError::RangeOutOfOrder { .. })
        ));
        assert!(matches!(
            editor.insert(TextPosition::new(0, 1), "\0"),
            Err(EditError::InvalidTextCharacter('\0'))
        ));
        assert_eq!(editor.document(), &document);
        assert_eq!(editor.history_stats(), history);
        assert!(editor.can_redo());

        editor.redo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["aXbc"]);
        editor.insert(TextPosition::new(0, 1), "Y").unwrap();
        assert!(!editor.can_redo());
        assert_eq!(paragraph_texts(&editor), ["aYXbc"]);
    }

    #[test]
    fn logical_byte_budget_evicts_oldest_and_latest_oversized_is_retained() {
        let mut editor = Editor::with_history_limits(document(vec![paragraph(&[""])]), 2, 100);
        editor.insert(TextPosition::new(0, 0), "a").unwrap();
        editor.insert(TextPosition::new(0, 1), "b").unwrap();
        editor.insert(TextPosition::new(0, 2), "c").unwrap();

        let stats = editor.history_stats();
        assert_eq!(stats.logical_bytes, 2);
        assert_eq!(stats.undo_transactions, 2);
        editor.undo().unwrap();
        editor.undo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["a"]);
        assert!(!editor.can_undo());

        let mut oversized = Editor::with_history_budget(document(vec![paragraph(&[""])]), 0);
        oversized.insert(TextPosition::new(0, 0), "long").unwrap();
        assert_eq!(oversized.history_stats().logical_bytes, 4);
        oversized.undo().unwrap();
        assert_eq!(paragraph_texts(&oversized), [""]);

        let mut structural = Editor::with_history_budget(document(vec![paragraph(&["abcdef"])]), 0);
        structural.split_paragraph(TextPosition::new(0, 3)).unwrap();
        structural.merge_paragraph(0).unwrap();
        assert_eq!(structural.history_stats().logical_bytes, 0);
        assert_eq!(structural.history_stats().undo_transactions, 1);
        assert!(structural.undo().is_some());
        assert!(!structural.can_undo());
    }

    #[test]
    fn replacing_a_redo_branch_accounts_only_retained_history() {
        let mut editor = Editor::new(document(vec![paragraph(&["abc"])]));
        editor.insert(TextPosition::new(0, 1), "X").unwrap();
        editor.undo().unwrap();
        editor.insert(TextPosition::new(0, 0), "Y").unwrap();

        assert!(!editor.can_redo());
        assert_eq!(paragraph_texts(&editor), ["Yabc"]);
        assert_eq!(editor.history_stats().logical_bytes, 1);
        assert_eq!(editor.history_stats().undo_transactions, 1);
    }

    #[test]
    fn transaction_limit_bounds_structure_only_history() {
        let original = document(vec![paragraph(&["abcdef"])]);
        let mut editor = Editor::with_history_limits(original, usize::MAX, 3);
        for _ in 0..8 {
            editor.split_paragraph(TextPosition::new(0, 0)).unwrap();
            editor.merge_paragraph(0).unwrap();
        }

        let stats = editor.history_stats();
        assert_eq!(stats.logical_bytes, 0);
        assert_eq!(stats.undo_transactions, 3);
        assert_eq!(stats.max_transactions, 3);
        assert_eq!(
            editor.document(),
            &Document::from_paragraphs([paragraph(&["abcdef"])])
        );
        assert!(editor.undo().is_some());
        assert!(editor.undo().is_some());
        assert!(editor.undo().is_some());
        assert!(editor.undo().is_none());
    }

    #[test]
    fn long_paragraph_history_contains_only_changed_text_payload() {
        let long = "天工Office-".repeat(20_000);
        let mut editor = Editor::new(document(vec![paragraph(&[long.as_str()])]));
        editor.insert(TextPosition::new(0, 100_000), "X").unwrap();

        assert_eq!(editor.history_stats().logical_bytes, 1);
        editor.undo().unwrap();
        assert_eq!(paragraph_texts(&editor), [long]);
    }

    #[test]
    fn apply_dispatches_every_command_variant() {
        let original = document(vec![paragraph(&["ab"]), paragraph(&["cd"])]);
        let mut editor = Editor::new(original.clone());

        editor
            .apply(EditCommand::Insert {
                at: TextPosition::new(0, 1),
                text: "X".to_owned(),
            })
            .unwrap();
        assert_eq!(paragraph_texts(&editor), ["aXb", "cd"]);

        editor
            .apply(EditCommand::Replace {
                range: TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 1)),
                text: "Y".to_owned(),
            })
            .unwrap();
        assert_eq!(paragraph_texts(&editor), ["YXb", "cd"]);

        editor
            .apply(EditCommand::Delete {
                range: TextRange::new(TextPosition::new(0, 1), TextPosition::new(0, 2)),
            })
            .unwrap();
        assert_eq!(paragraph_texts(&editor), ["Yb", "cd"]);

        editor
            .apply(EditCommand::SplitParagraph {
                at: TextPosition::new(1, 1),
            })
            .unwrap();
        assert_eq!(paragraph_texts(&editor), ["Yb", "c", "d"]);

        editor
            .apply(EditCommand::MergeParagraph { paragraph: 0 })
            .unwrap();
        assert_eq!(paragraph_texts(&editor), ["Ybc", "d"]);

        while editor.undo().is_some() {}
        assert_eq!(editor.document(), &original);
        while editor.redo().is_some() {}
        assert_eq!(paragraph_texts(&editor), ["Ybc", "d"]);
    }

    #[test]
    fn successful_batch_is_a_single_undo_transaction() {
        let original = document(vec![paragraph(&["abc"])]);
        let mut editor = Editor::new(original.clone());
        let before = editor.history_stats().undo_transactions;

        let outcome = editor
            .apply_batch([
                EditCommand::Insert {
                    at: TextPosition::new(0, 1),
                    text: "X".to_owned(),
                },
                EditCommand::Replace {
                    range: TextRange::new(TextPosition::new(0, 0), TextPosition::new(0, 1)),
                    text: "Y".to_owned(),
                },
                EditCommand::SplitParagraph {
                    at: TextPosition::new(0, 2),
                },
            ])
            .unwrap();

        assert!(outcome.changed());
        assert_eq!(outcome.outcomes().len(), 3);
        assert_eq!(paragraph_texts(&editor), ["YX", "bc"]);
        assert_eq!(editor.history_stats().undo_transactions, before + 1);

        editor.undo().unwrap();
        assert_eq!(editor.document(), &original);
        assert!(!editor.can_undo());

        editor.redo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["YX", "bc"]);
    }

    #[test]
    fn failed_batch_rolls_back_document_and_history() {
        let mut editor = Editor::new(document(vec![paragraph(&["abc"])]));
        editor.insert(TextPosition::new(0, 1), "X").unwrap();
        let stats = editor.history_stats();

        let error = editor
            .apply_batch([
                EditCommand::Insert {
                    at: TextPosition::new(0, 5),
                    text: "Z".to_owned(),
                },
                EditCommand::Insert {
                    at: TextPosition::new(9, 0),
                    text: "Q".to_owned(),
                },
            ])
            .unwrap_err();

        assert!(matches!(error, EditError::InvalidPosition(_)));
        assert_eq!(paragraph_texts(&editor), ["aXbc"]);
        assert_eq!(editor.history_stats(), stats);

        editor.undo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["abc"]);
        assert!(!editor.can_undo());
    }

    #[test]
    fn failed_batch_preserves_a_redo_branch() {
        let mut editor = Editor::new(document(vec![paragraph(&["abc"])]));
        editor.insert(TextPosition::new(0, 1), "X").unwrap();
        editor.undo().unwrap();
        assert!(editor.can_redo());
        let stats = editor.history_stats();

        let error = editor
            .apply_batch([
                EditCommand::Insert {
                    at: TextPosition::new(0, 0),
                    text: "Y".to_owned(),
                },
                EditCommand::MergeParagraph { paragraph: 0 },
            ])
            .unwrap_err();

        assert!(matches!(
            error,
            EditError::CannotMergeLastParagraph { paragraph: 0 }
        ));
        assert_eq!(paragraph_texts(&editor), ["abc"]);
        assert_eq!(editor.history_stats(), stats);
        assert!(editor.can_redo());

        editor.redo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["aXbc"]);
    }

    #[test]
    fn noop_batch_preserves_a_redo_branch() {
        let mut editor = Editor::new(document(vec![paragraph(&["abc"])]));
        editor.insert(TextPosition::new(0, 1), "X").unwrap();
        editor.undo().unwrap();
        let stats = editor.history_stats();

        let outcome = editor
            .apply_batch([
                EditCommand::Replace {
                    range: TextRange::caret(TextPosition::new(0, 0)),
                    text: String::new(),
                },
                EditCommand::Insert {
                    at: TextPosition::new(0, 0),
                    text: String::new(),
                },
            ])
            .unwrap();

        assert!(!outcome.changed());
        assert_eq!(
            outcome.selection(),
            Some(TextRange::caret(TextPosition::new(0, 0)))
        );
        assert_eq!(editor.history_stats(), stats);
        assert!(editor.can_redo());
        editor.redo().unwrap();
        assert_eq!(paragraph_texts(&editor), ["aXbc"]);
    }

    #[test]
    fn empty_batch_is_a_noop_without_selection() {
        let mut editor = Editor::new(document(vec![paragraph(&["abc"])]));
        let outcome = editor
            .apply_batch(std::iter::empty::<EditCommand>())
            .unwrap();
        assert!(!outcome.changed());
        assert_eq!(outcome.selection(), None);
        assert!(outcome.outcomes().is_empty());
        assert!(!editor.can_undo());
    }
}
