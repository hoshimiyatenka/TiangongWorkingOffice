//! What the window draws, as plain data.
//!
//! The application model never hands a renderer a borrow into its own state:
//! [`crate::App::view`] returns an owned snapshot. A window toolkit can then
//! paint from it while the model's borrow ends, and a test can assert on the
//! snapshot without a window at all.
//!
//! Offsets in this module are **UTF-8 byte offsets inside one paragraph string**,
//! because that is what a shaped line takes when it places a caret or a
//! selection rectangle. The model's own coordinates are graphemes and UTF-16 code
//! units; the conversion happens once, here, where the renderer needs it.

use std::ops::Range;

use tiangong_session::DocumentFormat;
use tiangong_shell::SessionId;

use crate::Command;
use crate::notice::Notice;

/// One entry in the tab strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabView {
    /// The tab identity, which every other command addresses.
    pub id: SessionId,
    /// The file name, without its directory.
    pub title: String,
    /// Whether the tab has unsaved edits.
    pub modified: bool,
    /// The format as shown in the strip: `DOCX`, `XLSX`, `PPTX`.
    pub format: String,
    /// Whether this tab is the one the editor shows.
    pub active: bool,
}

/// One toolbar button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolbarItem {
    /// The command the button issues.
    pub command: Command,
    /// The visible label.
    pub label: &'static str,
    /// Whether clicking it does anything.
    pub enabled: bool,
    /// Why it is disabled, for the tooltip and for the report.
    pub hint: &'static str,
}

/// One rendered line of the text pane.
///
/// The pane draws one paragraph per line, so a paragraph is also a visual line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParagraphView {
    /// The paragraph's text, exactly as the document holds it.
    pub text: String,
    /// The selected part of this paragraph, as a byte range inside `text`.
    pub selection: Option<Range<usize>>,
    /// The composing part of this paragraph, as a byte range inside `text`.
    ///
    /// A renderer underlines it: the characters are visible but not yet part of
    /// the document.
    pub marked: Option<Range<usize>>,
    /// Where the caret is drawn, when it is in this paragraph.
    pub caret: Option<usize>,
}

/// What the editor area shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneView {
    /// No tab is open.
    Empty,
    /// A document with an editor.
    Editor(EditorView),
    /// A tab whose format has no view in this build.
    Placeholder {
        /// The format label, matching the tab strip.
        format: String,
        /// What the user should understand instead of an empty area.
        message: String,
    },
}

/// The text pane's snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorView {
    /// One entry per rendered line.
    pub paragraphs: Vec<ParagraphView>,
    /// The input method's composition range, in UTF-16 units over the joined
    /// paragraph text. A renderer underlines this span.
    pub marked: Option<Range<usize>>,
    /// Whether the document accepts edits.
    pub read_only: bool,
}

/// The bottom line: what is open, where the caret is, and what just happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    /// File name, format and dirty marker.
    pub label: String,
    /// Caret position or a format-specific note.
    pub detail: String,
    /// The most recent notice, if one is worth showing.
    pub notice: Notice,
}

/// Everything a frame needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppView {
    /// The tab strip, in open order.
    pub tabs: Vec<TabView>,
    /// The toolbar, already gated by the active tab's capabilities.
    pub toolbar: Vec<ToolbarItem>,
    /// The editor area.
    pub pane: PaneView,
    /// The status line.
    pub status: StatusLine,
}

/// Returns the format label a tab strip shows.
#[must_use]
pub fn format_label(format: DocumentFormat) -> &'static str {
    match format {
        DocumentFormat::Word => "DOCX",
        DocumentFormat::Spreadsheet => "XLSX",
        DocumentFormat::Presentation => "PPTX",
        // `DocumentFormat` is non-exhaustive; a family this build does not know
        // is labelled as unknown rather than guessed.
        _ => "FILE",
    }
}

/// Returns what a tab of an unimplemented format shows instead of an editor.
#[must_use]
pub fn placeholder_message(format: DocumentFormat) -> String {
    match format {
        DocumentFormat::Spreadsheet => {
            "这个版本只实现了 DOCX 文本视图。工作簿已打开，保存与另存可用；网格编辑在后续版本提供。"
                .to_owned()
        }
        DocumentFormat::Presentation => {
            "这个版本只实现了 DOCX 文本视图。演示文稿已打开，保存与另存可用；画布在后续版本提供。"
                .to_owned()
        }
        _ => "这个格式没有可编辑视图。文件已打开，保存与另存可用。".to_owned(),
    }
}
