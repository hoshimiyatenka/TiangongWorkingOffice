//! The application model: everything a desktop window needs to decide, with no
//! window, no toolkit and no GPU in the dependency graph.
//!
//! # Layers
//!
//! | Layer | Crate | Answers |
//! | --- | --- | --- |
//! | session | [`tiangong_session`] | one document: format, dirty flag, save result |
//! | shell | [`tiangong_shell`] | open tabs, close policy, capabilities |
//! | adapter | [`tiangong_docx_adapter`] | caret, selection, the persistable edit set |
//! | **app** | this crate | the tab strip, the text pane, keys, and the UTF-16 bridge |
//! | window | `apps/tiangong-desktop` | drawing and platform input only |
//!
//! The window crate is deliberately the thinnest layer, and deliberately not a
//! workspace member: GPUI brings ~700 packages and licences this project's
//! dependency policy has not reviewed, while every rule worth testing lives here
//! where `cargo test --workspace` runs it.
//!
//! # What the window is allowed to assume
//!
//! 1. Every command goes through [`App`]. The window never edits an
//!    [`tiangong_docx_adapter::DocxAdapter`] itself, so it cannot bypass the
//!    refusals that keep a saved file identical to the paragraph structure that
//!    was imported.
//! 2. Typed text arrives as committed UTF-16 ranges, not as key presses. The
//!    composition state lives in the model, so an IME candidate window updates
//!    the display without writing to the document.
//! 3. A paint reads [`App::view`] and nothing else. The snapshot owns its
//!    strings, so the model is not borrowed while the renderer draws.
//!
//! # The invariant inherited from the layers below
//!
//! *Accepted edits are exactly the saveable edits.* Typing Enter, pressing
//! Backspace at a paragraph start, replacing across two paragraphs and asking
//! for bold all reach [`tiangong_docx_adapter::Refusal`] values, which become a
//! [`Notice::Refused`] in the status line. The document does not change, the tab
//! does not become dirty, and no save can later fail for a reason the user was
//! not told about at the key press.

mod keymap;
mod notice;
mod pane;
pub mod text;
mod view;

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use tiangong_docx_adapter::{FormatRequest, Motion, Refusal};
use tiangong_session::DocumentFormat;
use tiangong_shell::{
    CloseDecision, CloseOutcome, OpenError, SessionId, Shell, ShellError, ShellEvent,
};

pub use keymap::{Key, KeyPress, command_for};
pub use notice::Notice;
pub use pane::{DisplayText, DocxPane};
pub use view::{
    AppView, EditorView, PaneView, ParagraphView, StatusLine, TabView, ToolbarItem, format_label,
    placeholder_message,
};

/// One request the window or a shortcut makes.
///
/// The variants are data, not closures: a command can be logged, compared in a
/// test and rendered as a disabled button before anything happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Ask for a file to open. The window owns the dialog; see [`Effect`].
    Open,
    /// Write the active tab to its own path.
    Save,
    /// Ask for a destination, then write the active tab there.
    SaveAs,
    /// Close the active tab, asking first when it has unsaved edits.
    CloseTab,
    /// Make the next tab active.
    NextTab,
    /// Reload the active tab from disk, discarding its edits.
    Revert,
    /// Revert the newest edit.
    Undo,
    /// Replay the newest undone edit.
    Redo,
    /// Select the whole document.
    SelectAll,
    /// Select the caret's paragraph.
    SelectParagraph,
    /// Move the caret one grapheme left.
    Left {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Move the caret one grapheme right.
    Right {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Move the caret one paragraph up.
    Up {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Move the caret one paragraph down.
    Down {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Move the caret to the paragraph start.
    ParagraphStart {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Move the caret to the paragraph end.
    ParagraphEnd {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Move the caret to the document start.
    DocumentStart {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Move the caret to the document end.
    DocumentEnd {
        /// Whether the selection's fixed end stays put.
        extend: bool,
    },
    /// Delete the selection or the grapheme before the caret.
    Backspace,
    /// Delete the selection or the grapheme after the caret.
    Delete,
    /// Insert a paragraph break, which this build refuses.
    Enter,
    /// Ask for bold, which this build refuses.
    Bold,
    /// Ask for italic, which this build refuses.
    Italic,
    /// Ask for underline, which this build refuses.
    Underline,
}

/// What the window has to do after a command, beyond repainting.
///
/// A file dialog and a close confirmation are the two decisions the model cannot
/// make: it has no dialog and no modal. It asks, and the window answers by
/// calling [`App::open`], [`App::save_as`] or [`App::resolve_close`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// The command changed nothing; a repaint is unnecessary.
    None,
    /// Something changed, or at least the status line did.
    Repaint,
    /// Ask the user for a file, then call [`App::open`].
    PickOpen,
    /// Ask the user for a destination, then call [`App::save_as`].
    PickSaveAs,
    /// Ask the user discard/save/cancel, then call [`App::resolve_close`].
    DecideClose,
}

/// What one edit did, which the status line and the dirty flag both depend on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditOutcome {
    /// The document changed, so the tab is now dirty.
    Changed,
    /// The request was accepted but had nothing to do.
    Unchanged,
    /// The request was refused; the document and the selection are untouched.
    Refused,
}

/// The toolbar, in the order it is drawn.
///
/// It is a constant table rather than a builder so that a command with no button
/// is a deliberate omission rather than an oversight: every [`Command`] that the
/// user is expected to find is listed here, and every entry is gated by
/// [`App::can`].
const TOOLBAR: [(Command, &str); 11] = [
    (Command::Open, "打开"),
    (Command::Save, "保存"),
    (Command::SaveAs, "另存为"),
    (Command::Undo, "撤销"),
    (Command::Redo, "重做"),
    (Command::Revert, "重新载入"),
    (Command::SelectAll, "全选"),
    (Command::Bold, "粗体"),
    (Command::Italic, "斜体"),
    (Command::Underline, "下划线"),
    (Command::CloseTab, "关闭"),
];

/// The application: open tabs, one editable pane per tab, and the last notice.
#[derive(Debug)]
pub struct App {
    shell: Shell,
    active: Option<SessionId>,
    /// The pane of every open word tab. A tab of another format has no entry,
    /// which is how the view knows to show a placeholder instead of an editor.
    panes: BTreeMap<SessionId, DocxPane>,
    /// The tab whose close is waiting for an answer.
    pending_close: Option<SessionId>,
    notice: Notice,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// Creates an application with no tabs open.
    #[must_use]
    pub fn new() -> Self {
        Self {
            shell: Shell::new(),
            active: None,
            panes: BTreeMap::new(),
            pending_close: None,
            notice: Notice::None,
        }
    }

    /// Borrows the shell, for the recent list and the tab count.
    #[must_use]
    pub const fn shell(&self) -> &Shell {
        &self.shell
    }

    /// Returns the active tab.
    #[must_use]
    pub const fn active(&self) -> Option<SessionId> {
        self.active
    }

    /// Returns the last notice.
    #[must_use]
    pub const fn notice(&self) -> &Notice {
        &self.notice
    }

    /// Returns the tab whose close is waiting for an answer.
    #[must_use]
    pub const fn pending_close(&self) -> Option<SessionId> {
        self.pending_close
    }

    /// Returns whether an input method is composing in the active pane.
    #[must_use]
    pub fn is_composing(&self) -> bool {
        self.active_pane().is_some_and(DocxPane::is_composing)
    }

    /// Returns the active tab's pane, when it has one.
    #[must_use]
    pub fn active_pane(&self) -> Option<&DocxPane> {
        self.active.and_then(|id| self.panes.get(&id))
    }

    /// Opens `path` in a new tab and makes it active.
    ///
    /// # Errors
    ///
    /// Returns the shell's [`OpenError`] unchanged. No tab is created and the
    /// active tab stays as it was, so a failed open cannot leave a half-valid
    /// tab behind.
    pub fn open(&mut self, path: impl AsRef<Path>) -> Result<SessionId, OpenError> {
        let path = path.as_ref();
        match self.shell.open(path) {
            Ok(id) => {
                self.build_pane(id);
                self.active = Some(id);
                self.pending_close = None;
                self.notice = Notice::Info(format!("已打开 {}", file_name(path)));
                Ok(id)
            }
            Err(error) => {
                self.notice =
                    Notice::Failed(format!("打不开 {}：{}", file_name(path), error.message()));
                Err(error)
            }
        }
    }

    /// Makes `id` the active tab.
    ///
    /// Returns `false` and leaves the selection alone when `id` names no open
    /// tab, so a stale click cannot blank the editor.
    pub fn activate(&mut self, id: SessionId) -> bool {
        if !self.shell.contains(id) {
            self.notice = Notice::Failed(format!("{id} 已经关闭"));
            return false;
        }
        if self.active != Some(id) {
            self.active = Some(id);
            self.pending_close = None;
            self.notice = Notice::None;
        }
        true
    }

    /// Makes the tab at `index` active, if there is one.
    pub fn activate_index(&mut self, index: usize) -> bool {
        let ids: Vec<SessionId> = self.shell.tabs().iter().map(|tab| tab.id()).collect();
        match ids.get(index) {
            Some(id) => self.activate(*id),
            None => false,
        }
    }

    /// Moves to the next tab, wrapping at the end.
    pub fn next_tab(&mut self) -> bool {
        self.cycle(1)
    }

    /// Moves to the previous tab, wrapping at the start.
    pub fn prev_tab(&mut self) -> bool {
        self.cycle(-1)
    }

    /// Requests closing `id`.
    ///
    /// A clean tab closes at once. A modified tab reports
    /// [`CloseOutcome::NeedsDecision`] and stays open until
    /// [`App::resolve_close`] is called.
    ///
    /// # Errors
    ///
    /// Returns [`ShellError::UnknownSession`] when `id` names no open tab.
    pub fn close(&mut self, id: SessionId) -> Result<CloseOutcome, ShellError> {
        self.commit_pane(id);
        let outcome = self.shell.close(id)?;
        match outcome {
            CloseOutcome::Closed => {
                self.forget(id);
                self.notice = Notice::Info("已关闭".to_owned());
            }
            CloseOutcome::NeedsDecision => {
                self.pending_close = Some(id);
                let title = self
                    .shell
                    .tab(id)
                    .map_or_else(|| id.to_string(), |tab| tab.title());
                self.notice =
                    Notice::Decision(format!("{title} 有未保存的修改：保存、放弃，还是取消？"));
            }
            CloseOutcome::SaveFailed | CloseOutcome::Cancelled => {
                self.notice = self.last_shell_problem();
            }
        }
        Ok(outcome)
    }

    /// Answers the pending close request.
    ///
    /// Returns `None` when nothing was pending, so a stray dialog answer cannot
    /// close a tab the user did not ask about.
    pub fn resolve_close(&mut self, decision: CloseDecision) -> Option<CloseOutcome> {
        let id = self.pending_close.take()?;
        self.commit_pane(id);
        let outcome = self.shell.resolve_close(id, decision).ok()?;
        match outcome {
            CloseOutcome::Closed => {
                self.forget(id);
                self.notice = Notice::Info("已关闭".to_owned());
            }
            CloseOutcome::SaveFailed => {
                // Keep asking: the tab still holds edits, and dropping the
                // decision would make the next close request look clean.
                self.pending_close = Some(id);
                self.notice = self.last_shell_problem();
            }
            CloseOutcome::Cancelled => {
                self.notice = Notice::Info("已取消关闭".to_owned());
            }
            CloseOutcome::NeedsDecision => {}
        }
        Some(outcome)
    }

    /// Saves `id` to its own path.
    ///
    /// # Errors
    ///
    /// Returns a [`ShellError`] when the tab is not open or the writer failed.
    /// A failed write keeps the edits and the dirty flag.
    pub fn save(&mut self, id: SessionId) -> Result<(), ShellError> {
        self.commit_pane(id);
        match self.shell.save(id) {
            Ok(()) => {
                self.notice = Notice::Info(self.saved_message(id));
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::Failed(error.to_string());
                Err(error)
            }
        }
    }

    /// Saves `id` to `path` and adopts it.
    ///
    /// # Errors
    ///
    /// Returns a [`ShellError`] when the tab is not open or the destination was
    /// rejected — a mismatched extension, for example.
    pub fn save_as(&mut self, id: SessionId, path: impl AsRef<Path>) -> Result<(), ShellError> {
        self.commit_pane(id);
        match self.shell.save_as(id, path) {
            Ok(()) => {
                self.notice = Notice::Info(self.saved_message(id));
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::Failed(error.to_string());
                Err(error)
            }
        }
    }

    /// Reloads `id` from disk, rebuilding its pane.
    ///
    /// # Errors
    ///
    /// Returns a [`ShellError`] when the tab is not open or the reload failed.
    /// A failed reload leaves the tab and its edits untouched.
    pub fn revert(&mut self, id: SessionId) -> Result<(), ShellError> {
        match self.shell.revert(id) {
            Ok(()) => {
                self.build_pane(id);
                self.notice = Notice::Info("已从磁盘重新载入".to_owned());
                Ok(())
            }
            Err(error) => {
                self.notice = Notice::Failed(error.to_string());
                Err(error)
            }
        }
    }

    /// Returns whether `command` would do something right now.
    ///
    /// This is what greys out a toolbar button. A disabled command still exists —
    /// [`App::command`] answers [`Effect::None`] and leaves the notice alone —
    /// so the window never has to guess.
    #[must_use]
    pub fn can(&self, command: Command) -> bool {
        let tab = self.active.and_then(|id| self.shell.tab(id));
        let pane = self.active_pane();
        match command {
            Command::Open => true,
            Command::Save => tab.is_some_and(|tab| tab.capabilities().save),
            Command::SaveAs => tab.is_some_and(|tab| tab.capabilities().save_as),
            Command::CloseTab | Command::Revert => tab.is_some(),
            Command::NextTab => self.shell.tabs().len() > 1,
            Command::Undo => pane.is_some_and(DocxPane::can_undo),
            Command::Redo => pane.is_some_and(DocxPane::can_redo),
            Command::SelectAll | Command::SelectParagraph => pane.is_some(),
            Command::Left { .. }
            | Command::Right { .. }
            | Command::Up { .. }
            | Command::Down { .. }
            | Command::ParagraphStart { .. }
            | Command::ParagraphEnd { .. }
            | Command::DocumentStart { .. }
            | Command::DocumentEnd { .. }
            | Command::Backspace
            | Command::Delete => pane.is_some(),
            // The model stores text and nothing else: a paragraph break would
            // change the paragraph count the fidelity writer requires, and a run
            // property has nowhere to live. These are refused, so they are shown
            // disabled rather than accepted and forgotten.
            Command::Enter | Command::Bold | Command::Italic | Command::Underline => false,
        }
    }

    /// Runs one command.
    ///
    /// Returns what the window must do next. A refused edit becomes a
    /// [`Notice::Refused`] and changes nothing.
    pub fn command(&mut self, command: Command) -> Effect {
        match command {
            Command::Open => Effect::PickOpen,
            Command::SaveAs => {
                if self.active.is_some() {
                    Effect::PickSaveAs
                } else {
                    Effect::None
                }
            }
            Command::Save => {
                let Some(id) = self.active else {
                    return Effect::None;
                };
                let _ = self.save(id);
                Effect::Repaint
            }
            Command::CloseTab => {
                let Some(id) = self.active else {
                    return Effect::None;
                };
                match self.close(id) {
                    Ok(CloseOutcome::NeedsDecision) => Effect::DecideClose,
                    Ok(_) => Effect::Repaint,
                    Err(_) => Effect::Repaint,
                }
            }
            Command::NextTab => {
                self.next_tab();
                Effect::Repaint
            }
            Command::Revert => {
                let Some(id) = self.active else {
                    return Effect::None;
                };
                let _ = self.revert(id);
                Effect::Repaint
            }
            Command::Undo => self.edit_effect(DocxPane::undo),
            Command::Redo => self.edit_effect(DocxPane::redo),
            Command::SelectAll => self.edit_effect(DocxPane::select_all),
            Command::SelectParagraph => self.edit_effect(DocxPane::select_paragraph),
            Command::Left { extend } => {
                self.edit_effect(|pane| pane.move_caret(Motion::Left, extend))
            }
            Command::Right { extend } => {
                self.edit_effect(|pane| pane.move_caret(Motion::Right, extend))
            }
            Command::Up { extend } => self.edit_effect(|pane| pane.move_vertically(-1, extend)),
            Command::Down { extend } => self.edit_effect(|pane| pane.move_vertically(1, extend)),
            Command::ParagraphStart { extend } => {
                self.edit_effect(|pane| pane.move_caret(Motion::ParagraphStart, extend))
            }
            Command::ParagraphEnd { extend } => {
                self.edit_effect(|pane| pane.move_caret(Motion::ParagraphEnd, extend))
            }
            Command::DocumentStart { extend } => {
                self.edit_effect(|pane| pane.move_caret(Motion::DocumentStart, extend))
            }
            Command::DocumentEnd { extend } => {
                self.edit_effect(|pane| pane.move_caret(Motion::DocumentEnd, extend))
            }
            Command::Backspace => self.edit_effect(DocxPane::backspace),
            Command::Delete => self.edit_effect(DocxPane::delete_forward),
            Command::Enter => self.edit_effect(|pane| pane.insert("\n")),
            Command::Bold => self.edit_effect(|pane| pane.format(FormatRequest::Bold)),
            Command::Italic => self.edit_effect(|pane| pane.format(FormatRequest::Italic)),
            Command::Underline => self.edit_effect(|pane| pane.format(FormatRequest::Underline)),
        }
    }

    /// Returns the text the pane shows between two UTF-16 offsets.
    ///
    /// An input method reads this to know what it is composing next to.
    #[must_use]
    pub fn text_for_utf16_range(&self, range: Range<usize>) -> String {
        self.active_pane()
            .map_or_else(String::new, |pane| pane.text_for_utf16(range))
    }

    /// Returns the selection the input method should see, in UTF-16 offsets.
    #[must_use]
    pub fn selected_utf16_range(&self) -> Option<(Range<usize>, bool)> {
        self.active_pane().map(DocxPane::selection_utf16)
    }

    /// Returns the composition range, in UTF-16 offsets.
    #[must_use]
    pub fn marked_utf16_range(&self) -> Option<Range<usize>> {
        self.active_pane().and_then(DocxPane::marked_utf16)
    }

    /// Converts a byte offset inside one rendered line into a flat UTF-16 offset.
    ///
    /// A shaped line reports positions as byte offsets inside its own string; the
    /// model addresses text in UTF-16 units over the joined paragraphs. A byte
    /// that lands inside a character rounds down to that character's start, so a
    /// click cannot produce a range the model would refuse.
    #[must_use]
    pub fn utf16_offset_of_byte(&self, paragraph: usize, byte: usize) -> Option<usize> {
        let display = self.active_pane()?.display();
        let line = display.paragraphs.get(paragraph)?;
        let mut byte = byte.min(line.len());
        while byte > 0 && !line.is_char_boundary(byte) {
            byte -= 1;
        }
        let graphemes = text::grapheme_count(&line[..byte]);
        Some(text::offset_of(
            &display.paragraphs,
            tiangong_docx::TextPosition::new(paragraph, graphemes),
        ))
    }

    /// Ends the composition, keeping its characters.
    ///
    /// Returns whether the request was accepted.
    pub fn unmark_text(&mut self) -> bool {
        !matches!(self.edit(DocxPane::unmark), EditOutcome::Refused)
    }

    /// Selects a UTF-16 range reported by the window.
    ///
    /// Returns whether the range was accepted. A rejected range is outside the
    /// document, and the selection stays where it was.
    pub fn set_selection_utf16(&mut self, range: Range<usize>) -> bool {
        !matches!(self.select_utf16(range), EditOutcome::Refused)
    }

    /// Extends the selection to a UTF-16 offset reported by the window.
    pub fn extend_to_utf16(&mut self, offset: usize) -> bool {
        !matches!(
            self.edit(|pane| pane.extend_to_utf16(offset)),
            EditOutcome::Refused
        )
    }

    /// Commits text at a UTF-16 range, or at the selection when `range` is `None`.
    ///
    /// This is the platform's `insertText`: the character messages, a paste, and
    /// the accepted result of a composition all arrive here.
    pub fn replace_text(&mut self, range: Option<Range<usize>>, text: &str) -> bool {
        if let Some(range) = range
            && self.select_utf16(range) == EditOutcome::Refused
        {
            // The range was refused, so committing at the old selection would
            // put the text somewhere the user did not point at.
            return false;
        }
        !matches!(self.edit(|pane| pane.commit(text)), EditOutcome::Refused)
    }

    /// Replaces the composition with `text`, which the input method may still change.
    ///
    /// Returns whether a pane accepted the composition. Nothing is written to the
    /// document here: the composed characters stay beside it until
    /// [`App::replace_text`] commits them.
    pub fn replace_and_mark_text(&mut self, range: Option<Range<usize>>, text: &str) -> bool {
        if let Some(range) = range {
            self.select_utf16(range);
        }
        let Some(id) = self.active else {
            return false;
        };
        let Some(pane) = self.panes.get_mut(&id) else {
            return false;
        };
        pane.compose(text);
        self.notice = Notice::None;
        true
    }

    /// Selects a UTF-16 range and reports what happened.
    fn select_utf16(&mut self, range: Range<usize>) -> EditOutcome {
        self.edit(|pane| pane.select_utf16(range))
    }

    /// Returns the frame to draw.
    #[must_use]
    pub fn view(&self) -> AppView {
        AppView {
            tabs: self.tab_views(),
            toolbar: self.toolbar_views(),
            pane: self.pane_view(),
            status: self.status_line(),
        }
    }

    /// Returns the tab strip snapshot.
    fn tab_views(&self) -> Vec<TabView> {
        self.shell
            .tabs()
            .iter()
            .map(|tab| TabView {
                id: tab.id(),
                title: tab.title(),
                modified: tab.is_modified(),
                format: format_label(tab.format()).to_owned(),
                active: self.active == Some(tab.id()),
            })
            .collect()
    }

    /// Returns the toolbar snapshot, with each button gated by [`App::can`].
    fn toolbar_views(&self) -> Vec<ToolbarItem> {
        TOOLBAR
            .iter()
            .map(|(command, label)| ToolbarItem {
                command: *command,
                label,
                enabled: self.can(*command),
                hint: hint_for(*command),
            })
            .collect()
    }

    /// Returns the editor area snapshot.
    fn pane_view(&self) -> PaneView {
        let Some(id) = self.active else {
            return PaneView::Empty;
        };
        let Some(tab) = self.shell.tab(id) else {
            return PaneView::Empty;
        };
        match self.panes.get(&id) {
            Some(pane) if tab.format() == DocumentFormat::Word => {
                PaneView::Editor(self.editor_view(pane))
            }
            _ => PaneView::Placeholder {
                format: format_label(tab.format()).to_owned(),
                message: placeholder_message(tab.format()),
            },
        }
    }

    /// Returns one rendered line per paragraph, with the caret and selection
    /// converted to byte offsets inside each line.
    fn editor_view(&self, pane: &DocxPane) -> EditorView {
        let display = pane.display();
        let composing = display.marked.is_some();
        let selection = if composing {
            None
        } else {
            Some(pane.adapter().selection())
        };
        let caret = if composing {
            Some(text::locate(&display.paragraphs, display.caret))
        } else {
            Some(pane.caret_position())
        };
        let marked = display.marked.clone().map(|range| {
            tiangong_docx::TextRange::new(
                text::locate(&display.paragraphs, range.start),
                text::locate(&display.paragraphs, range.end),
            )
        });
        let paragraphs = display
            .paragraphs
            .iter()
            .enumerate()
            .map(|(index, line)| ParagraphView {
                text: line.clone(),
                selection: selection.and_then(|range| paragraph_selection(line, index, range)),
                marked: marked.and_then(|range| paragraph_selection(line, index, range)),
                caret: caret
                    .filter(|position| position.paragraph() == index)
                    .map(|position| text::grapheme_prefix_byte(line, position.grapheme_offset())),
            })
            .collect();
        EditorView {
            paragraphs,
            marked: display.marked,
            read_only: !pane.capabilities().text_edit,
        }
    }

    /// Returns the status line snapshot.
    fn status_line(&self) -> StatusLine {
        let Some(id) = self.active else {
            return StatusLine {
                label: "没有打开的文档".to_owned(),
                detail: "Ctrl+O 打开文件".to_owned(),
                notice: self.notice.clone(),
            };
        };
        let Some(tab) = self.shell.tab(id) else {
            return StatusLine {
                label: "没有打开的文档".to_owned(),
                detail: String::new(),
                notice: self.notice.clone(),
            };
        };
        let mut label = format!("{} · {}", tab.title(), format_label(tab.format()));
        if tab.is_modified() {
            label.push_str(" · 未保存");
        }
        let detail = match self.panes.get(&id) {
            Some(pane) if pane.is_composing() => "输入法组合中".to_owned(),
            Some(pane) => {
                let caret = pane.caret_position();
                format!(
                    "第 {} 段 · 第 {} 字",
                    caret.paragraph() + 1,
                    caret.grapheme_offset() + 1
                )
            }
            None => "只读视图".to_owned(),
        };
        StatusLine {
            label,
            detail,
            notice: self.notice.clone(),
        }
    }

    /// Runs one pane edit and records its result.
    ///
    /// A changed document marks the tab modified; a refusal keeps the document
    /// and the dirty flag untouched and puts the reason in the status line.
    fn edit(&mut self, edit: impl FnOnce(&mut DocxPane) -> Result<bool, Refusal>) -> EditOutcome {
        let Some(id) = self.active else {
            self.notice = Notice::Failed("没有打开的文档".to_owned());
            return EditOutcome::Refused;
        };
        if !self.panes.contains_key(&id) {
            // A keystroke on a tab with no editor is dropped, so it is reported
            // as a refusal rather than as information: the window should have
            // shown the key as unavailable.
            self.notice = Notice::Refused("这个标签没有可编辑视图".to_owned());
            return EditOutcome::Refused;
        }
        let outcome = match self.panes.get_mut(&id) {
            Some(pane) => edit(pane),
            None => return EditOutcome::Refused,
        };
        match outcome {
            Ok(true) => {
                let _ = self.shell.mark_modified(id);
                if !self.notice.is_problem() {
                    self.notice = Notice::None;
                }
                EditOutcome::Changed
            }
            Ok(false) => EditOutcome::Unchanged,
            Err(refusal) => {
                self.notice = Notice::Refused(refusal.to_string());
                EditOutcome::Refused
            }
        }
    }

    /// Runs one pane edit and returns the repaint the window owes.
    ///
    /// Every outcome repaints: a refusal changes the status line, and an
    /// unchanged edit still moved the caret.
    fn edit_effect(&mut self, edit: impl FnOnce(&mut DocxPane) -> Result<bool, Refusal>) -> Effect {
        self.edit(edit);
        Effect::Repaint
    }

    /// Copies the pane's editor into the session, so a save writes the edits.
    ///
    /// The pane owns the undo history and the caret; the session owns the file.
    /// Committing is the one place they meet, and it happens before every write
    /// rather than on every keystroke: cloning the editor per key press would be
    /// work the user pays for and nothing reads.
    fn commit_pane(&mut self, id: SessionId) {
        let Some(pane) = self.panes.get(&id) else {
            return;
        };
        let editor = pane.editor_snapshot();
        if let Some(tab) = self.shell.tab_mut(id) {
            tab.session_mut().commit_word_editor(editor);
        }
    }

    /// Builds or rebuilds the pane of `id` from its session.
    ///
    /// A tab of a format without a view keeps no pane, which is what makes the
    /// placeholder honest instead of an empty editor that silently drops keys.
    fn build_pane(&mut self, id: SessionId) {
        let Some(tab) = self.shell.tab(id) else {
            return;
        };
        if tab.format() != DocumentFormat::Word {
            self.panes.remove(&id);
            return;
        }
        if let Some(editor) = tab.session().word_editor() {
            self.panes.insert(id, DocxPane::from_editor(editor));
        }
    }

    /// Drops everything that belonged to a closed tab and picks a neighbour.
    fn forget(&mut self, id: SessionId) {
        self.panes.remove(&id);
        if self.pending_close == Some(id) {
            self.pending_close = None;
        }
        if self.active == Some(id) {
            self.active = self.shell.tabs().last().map(|tab| tab.id());
        }
    }

    /// Moves the active tab by `delta`, wrapping around.
    fn cycle(&mut self, delta: isize) -> bool {
        let ids: Vec<SessionId> = self.shell.tabs().iter().map(|tab| tab.id()).collect();
        if ids.len() < 2 {
            return false;
        }
        let current = self
            .active
            .and_then(|id| ids.iter().position(|candidate| *candidate == id))
            .unwrap_or(0);
        let count = ids.len();
        let next = (current as isize + delta).rem_euclid(count as isize) as usize;
        self.activate(ids[next])
    }

    /// Returns the message for a successful save.
    fn saved_message(&self, id: SessionId) -> String {
        self.shell.tab(id).map_or_else(
            || "已保存".to_owned(),
            |tab| format!("已保存 {}", tab.title()),
        )
    }

    /// Returns the last failure the shell recorded, as a notice.
    fn last_shell_problem(&self) -> Notice {
        let message = self.shell.events().iter().find_map(|event| match event {
            ShellEvent::SaveFailed { message, .. } => Some(message.clone()),
            _ => None,
        });
        match message {
            Some(message) => Notice::Failed(message),
            None => Notice::None,
        }
    }
}

/// Returns the selection of one paragraph, as a byte range inside its text.
///
/// A selection that spans paragraphs is drawn as one rectangle per paragraph,
/// with the boundary characters themselves left out: the `\n` between two
/// paragraphs is not part of either string.
fn paragraph_selection(
    line: &str,
    index: usize,
    range: tiangong_docx::TextRange,
) -> Option<Range<usize>> {
    let start = range.start();
    let end = range.end();
    if index < start.paragraph() || index > end.paragraph() {
        return None;
    }
    let span = if start.paragraph() == end.paragraph() {
        let from = text::grapheme_prefix_byte(line, start.grapheme_offset());
        let to = text::grapheme_prefix_byte(line, end.grapheme_offset());
        from..to
    } else if index == start.paragraph() {
        text::grapheme_prefix_byte(line, start.grapheme_offset())..line.len()
    } else if index == end.paragraph() {
        0..text::grapheme_prefix_byte(line, end.grapheme_offset())
    } else {
        0..line.len()
    };
    (span.start < span.end).then_some(span)
}

/// Returns the tooltip explaining a command.
const fn hint_for(command: Command) -> &'static str {
    match command {
        Command::Open => "打开文件（Ctrl+O）",
        Command::Save => "保存到原路径（Ctrl+S）",
        Command::SaveAs => "另存为（Ctrl+Shift+S）",
        Command::Undo => "撤销（Ctrl+Z）",
        Command::Redo => "重做（Ctrl+Y）",
        Command::Revert => "放弃修改，从磁盘重新载入",
        Command::SelectAll => "全选（Ctrl+A）",
        Command::Bold => "模型只存文本，不能写回字符格式",
        Command::Italic => "模型只存文本，不能写回字符格式",
        Command::Underline => "模型只存文本，不能写回字符格式",
        Command::CloseTab => "关闭标签（Ctrl+W）",
        _ => "",
    }
}

/// Returns a path's file name, or the whole path when it has none.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}
