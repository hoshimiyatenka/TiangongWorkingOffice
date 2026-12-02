//! The window: a tab strip, a toolbar, the text pane and a status line.
//!
//! Everything decision-shaped lives in [`tiangong_app::App`]. This file is the
//! part that cannot be tested without a compositor: it turns a frame of that
//! model's state into elements, forwards key presses, and implements the
//! platform's text-input contract.
//!
//! # The input contract, in one paragraph
//!
//! During paint the editor element calls
//! [`Window::handle_input`](gpui::Window::handle_input) with this entity, which
//! makes every character message, IME composition update and clipboard paste
//! arrive at the [`EntityInputHandler`] implementation below. Those methods only
//! translate UTF-16 ranges into calls on the model; the model decides what is
//! accepted, and a refusal shows up in the status line instead of being swallowed.

use std::ops::Range;
use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, ElementId, EntityInputHandler, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, Pixels, Point, Render, UTF16Selection, Window, div, rgb,
};
use tiangong_app::{App as Model, Command, Effect, Notice, PaneView, ParagraphView};

use crate::dialog;
use crate::editor::{EditorElement, EditorLayout};
use crate::keys;

const BACKGROUND: u32 = 0xfcfcfd;
const CHROME: u32 = 0xeef0f3;
const BORDER: u32 = 0xd5dae0;
const TEXT: u32 = 0x1f2328;
const MUTED: u32 = 0x6e7781;
const PROBLEM: u32 = 0xb5442b;
const ACCENT: u32 = 0x2f6fed;

/// The application window.
pub struct Desktop {
    model: Model,
    focus_handle: FocusHandle,
    /// Glyph geometry from the last paint, used to place the caret from a click
    /// and to position the input method's candidate window.
    layout: Option<EditorLayout>,
    /// Whether a press-drag selection is in progress.
    dragging: bool,
}

impl Desktop {
    /// Creates the window state and opens `path`, when the command line had one.
    pub fn new(path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut model = Model::new();
        if let Some(path) = path {
            let _ = model.open(path);
        }
        Self {
            model,
            focus_handle: cx.focus_handle(),
            layout: None,
            dragging: false,
        }
    }

    /// Returns the focus handle the editor element hands to the platform.
    #[must_use]
    pub const fn focus(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// Stores the geometry the last paint produced.
    pub fn set_editor_layout(&mut self, layout: EditorLayout) {
        self.layout = Some(layout);
    }

    /// Returns the rendered lines of the active tab, or none when it has no editor.
    #[must_use]
    pub fn editor_paragraphs(&self) -> Vec<ParagraphView> {
        match self.model.view().pane {
            PaneView::Editor(editor) => editor.paragraphs,
            PaneView::Empty | PaneView::Placeholder { .. } => Vec::new(),
        }
    }

    /// Returns the UTF-16 offset under a window position.
    fn offset_at(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let (paragraph, byte) = layout.hit(position)?;
        self.model.utf16_offset_of_byte(paragraph, byte)
    }

    /// Runs one command and then whatever the model asked the window to do.
    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let effect = self.model.command(command);
        self.follow(effect, window, cx);
        cx.notify();
    }

    /// Answers an [`Effect`]: dialogs and confirmations are the window's job.
    fn follow(&mut self, effect: Effect, _window: &mut Window, cx: &mut Context<Self>) {
        match effect {
            Effect::None | Effect::Repaint => {}
            Effect::PickOpen => {
                if let Some(path) = dialog::pick_open() {
                    let _ = self.model.open(path);
                    cx.notify();
                }
            }
            Effect::PickSaveAs => {
                let Some(id) = self.model.active() else {
                    return;
                };
                let (name, format) = match self.model.shell().tab(id) {
                    Some(tab) => (tab.title(), tab.format()),
                    None => return,
                };
                if let Some(path) = dialog::pick_save(&name, format) {
                    let _ = self.model.save_as(id, path);
                    cx.notify();
                }
            }
            Effect::DecideClose => {
                let title = self.model.notice().text().unwrap_or("当前文档").to_owned();
                let decision = dialog::confirm_close(&title);
                self.model.resolve_close(decision);
                cx.notify();
            }
        }
    }

    /// Forwards a key press to the model.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control && !keystroke.modifiers.alt {
            match keystroke.key.to_ascii_lowercase().as_str() {
                "v" => {
                    self.paste(cx);
                    return;
                }
                "c" => {
                    self.copy(cx);
                    return;
                }
                "x" => {
                    self.cut(cx);
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        let press = keys::press_from(keystroke);
        let Some(command) = tiangong_app::command_for(press) else {
            return;
        };
        self.run(command, window, cx);
    }

    /// Inserts the clipboard's text at the caret.
    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            // A pasted paragraph break cannot be stored, so the model refuses the
            // whole insertion and says why; truncating it silently would lose data
            // the user copied.
            self.model.replace_text(None, &text);
            cx.notify();
        }
    }

    /// Copies the selection, if there is one.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.selection_text() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Copies the selection and then deletes it.
    fn cut(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.selection_text() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        // Backspace deletes the selection when there is one, and is refused when
        // the selection crosses a paragraph boundary — the same rule a typed
        // replacement would hit.
        self.model.command(Command::Backspace);
    }

    /// Returns the selected text, when the selection is not empty.
    fn selection_text(&self) -> Option<String> {
        let (range, _) = self.model.selected_utf16_range()?;
        if range.is_empty() {
            return None;
        }
        Some(self.model.text_for_utf16_range(range))
    }

    /// Places the caret, or starts a drag selection.
    fn on_mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(offset) = self.offset_at(event.position) else {
            return;
        };
        self.model.set_selection_utf16(offset..offset);
        self.dragging = true;
        cx.notify();
    }

    /// Extends the selection while the button is held.
    fn on_mouse_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dragging || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(offset) = self.offset_at(event.position) {
            self.model.extend_to_utf16(offset);
            cx.notify();
        }
    }

    /// Ends a drag selection.
    fn on_mouse_up(
        &mut self,
        _event: &gpui::MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.dragging = false;
    }

    /// Builds the tab strip.
    fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut strip = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(rgb(CHROME))
            .border_b_1()
            .border_color(rgb(BORDER));
        let tabs = self.model.view().tabs;
        if tabs.is_empty() {
            strip = strip.child(
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .px_2()
                    .child("没有打开的文档 · Ctrl+O 打开"),
            );
        }
        for tab in tabs {
            let id = tab.id;
            strip = strip.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .id(ElementId::NamedInteger("tab".into(), id.get()))
                    .when(tab.active, |this| this.bg(rgb(BACKGROUND)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.model.activate(id);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(TEXT))
                            .child(tab.title.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(tab.format.clone()),
                    )
                    .when(tab.modified, |this| {
                        this.child(div().text_xs().text_color(rgb(ACCENT)).child("●"))
                    }),
            );
        }
        strip
    }

    /// Builds the toolbar, gated by the model's capability answers.
    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .bg(rgb(BACKGROUND))
            .border_b_1()
            .border_color(rgb(BORDER));
        for (index, item) in self.model.view().toolbar.into_iter().enumerate() {
            let command = item.command;
            let enabled = item.enabled;
            bar = bar.child(
                div()
                    .flex()
                    .items_center()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_sm()
                    .id(ElementId::NamedInteger("button".into(), index as u64))
                    .when(enabled, |this| {
                        this.cursor_pointer()
                            .text_color(rgb(TEXT))
                            .hover(|style| style.bg(rgb(CHROME)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.run(command, window, cx);
                            }))
                    })
                    .when(!enabled, |this| this.text_color(rgb(0xa8b0b8)))
                    .child(item.label),
            );
        }
        bar
    }

    /// Builds the editor area, or the reason there is none.
    fn editor_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.model.view().pane;
        let mut area = div()
            .flex()
            .flex_col()
            .flex_grow()
            .overflow_hidden()
            .bg(rgb(BACKGROUND))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up));
        match pane {
            PaneView::Editor(_) => {
                area = area.child(EditorElement::new(cx.entity()));
            }
            PaneView::Placeholder { format, message } => {
                area = area.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_6()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(MUTED))
                                .child(format!("{format} 视图")),
                        )
                        .child(div().text_sm().text_color(rgb(TEXT)).child(message)),
                );
            }
            PaneView::Empty => {
                area = area.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_6()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child("Ctrl+O 打开一个 .docx、.xlsx 或 .pptx 文件"),
                );
            }
        }
        area
    }

    /// Builds the status line.
    fn status(&self) -> impl IntoElement {
        let status = self.model.view().status;
        let notice_color = if status.notice.is_problem() {
            rgb(PROBLEM)
        } else {
            rgb(MUTED)
        };
        let notice = match &status.notice {
            Notice::None => String::new(),
            notice => notice.text().unwrap_or_default().to_owned(),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_1()
            .bg(rgb(CHROME))
            .border_t_1()
            .border_color(rgb(BORDER))
            .text_xs()
            .child(div().text_color(rgb(TEXT)).child(status.label))
            .child(div().text_color(rgb(MUTED)).child(status.detail))
            .child(div().text_color(notice_color).child(notice))
    }
}

impl Render for Desktop {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.tab_strip(cx))
            .child(self.toolbar(cx))
            .child(self.editor_area(cx))
            .child(self.status())
    }
}

impl Focusable for Desktop {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The platform's text-input contract, forwarded to the model.
///
/// Every method is a translation: UTF-16 ranges in, model calls out. Nothing is
/// decided here, which is why a refusal from the model reaches the status line
/// instead of being turned into a silent no-op.
impl EntityInputHandler for Desktop {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        *adjusted_range = Some(range_utf16.clone());
        Some(self.model.text_for_utf16_range(range_utf16))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let (range, reversed) = self.model.selected_utf16_range()?;
        Some(UTF16Selection { range, reversed })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.model.marked_utf16_range()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.model.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model.replace_text(range_utf16, text);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The selection inside the composition is not drawn yet: the pane shows
        // the composition as one underlined run with the caret at its end. That
        // is a simplification the model records.
        self.model.replace_and_mark_text(range_utf16, new_text);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let view = self.model.view();
        let PaneView::Editor(editor) = view.pane else {
            return None;
        };
        let (paragraph, byte) = editor
            .paragraphs
            .iter()
            .enumerate()
            .find_map(|(index, line)| line.caret.map(|byte| (index, byte)))?;
        layout.caret_bounds(paragraph, byte)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.offset_at(point)
    }
}
