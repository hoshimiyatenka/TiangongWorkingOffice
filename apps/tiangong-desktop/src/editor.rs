//! The text pane as a GPUI element: shapes one line per paragraph, draws the
//! selection and the caret, and hands the platform's input handler the bounds it
//! needs.
//!
//! # Why a custom element
//!
//! `window.handle_input` has to be called **during paint**, with the bounds of the
//! element that owns the text. A `div` cannot do that, so this element does it and
//! then reports everything else through [`Desktop`]: the shaped lines and the
//! bounds are handed back after paint, because placing a caret from a click needs
//! the same glyph geometry the paint used.
//!
//! # What it does not do
//!
//! No wrapping, no scrolling, no font fallback decisions of its own: one paragraph
//! is one line, and its height is a constant. Wrapped lines would move vertical
//! motion and hit testing into the shaper, which is the next piece of work rather
//! than an oversight.

use gpui::{
    App, Bounds, Element, ElementId, ElementInputHandler, GlobalElementId, InspectorElementId,
    LayoutId, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style, TextRun, UnderlineStyle,
    Window, fill, point, px, relative, rgb, rgba, size,
};
use tiangong_app::ParagraphView;

use crate::desktop::Desktop;

/// The rendered font size, in logical pixels.
pub const FONT_SIZE: f32 = 15.0;
/// The distance between two paragraph baselines, in logical pixels.
///
/// Uniform on purpose: a click's paragraph is `y / LINE_HEIGHT`, and a vertical
/// motion needs no layout query.
pub const LINE_HEIGHT: f32 = 26.0;
/// Left inset of the text inside the editor area.
pub const PAD_X: f32 = 32.0;
/// Top inset of the text inside the editor area.
pub const PAD_Y: f32 = 20.0;

const TEXT_COLOR: u32 = 0x1f2328;
const SELECTION_COLOR: u32 = 0x2f6fed26;
const CARET_COLOR: u32 = 0x2f6fed;

/// Where the shaped lines ended up, kept for pointer hit testing.
///
/// The paint that produced this is the only reliable source of glyph positions:
/// asking the text system again would shape the same text a second time and could
/// disagree with what is on screen after a font or scale change.
#[derive(Clone)]
pub struct EditorLayout {
    /// The element's bounds in window coordinates.
    pub bounds: Bounds<Pixels>,
    /// One shaped line per paragraph, in drawing order.
    pub lines: Vec<ShapedLine>,
}

impl EditorLayout {
    /// Returns the paragraph and byte offset under a window position.
    ///
    /// A position above the first line clamps to the document start and one below
    /// the last line clamps to its end, which is what dragging past the edge of
    /// the text should do.
    #[must_use]
    pub fn hit(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        let first = self.lines.first()?;
        let local_y = position.y - self.bounds.top() - px(PAD_Y);
        let index = if local_y < px(0.0) {
            0
        } else {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let row = (local_y / px(LINE_HEIGHT)) as usize;
            row.min(self.lines.len() - 1)
        };
        let line = if index == 0 && local_y < px(0.0) {
            first
        } else {
            self.lines.get(index)?
        };
        let local_x = (position.x - self.bounds.left() - px(PAD_X)).max(px(0.0));
        Some((index, line.index_for_x(local_x).unwrap_or(0)))
    }

    /// Returns the caret's box, for placing the input method's candidate window.
    ///
    /// The candidate window follows the caret rather than the composition, which
    /// is a simplification: an input method that asks for the bounds of a specific
    /// range gets the caret's. It keeps the candidate window in the text instead
    /// of at the window's origin.
    #[must_use]
    pub fn caret_bounds(&self, paragraph: usize, byte: usize) -> Option<Bounds<Pixels>> {
        let line = self.lines.get(paragraph)?;
        let top = self.bounds.top() + px(PAD_Y) + px(paragraph as f32 * LINE_HEIGHT);
        let left = self.bounds.left() + px(PAD_X) + line.x_for_index(byte);
        Some(Bounds::new(
            point(left, top),
            size(px(2.0), px(LINE_HEIGHT)),
        ))
    }
}

/// The editor area.
pub struct EditorElement {
    view: gpui::Entity<Desktop>,
}

impl EditorElement {
    /// Creates the element over the application view that owns the text.
    #[must_use]
    pub const fn new(view: gpui::Entity<Desktop>) -> Self {
        Self { view }
    }
}

/// What prepaint produced for paint to consume.
pub struct PrepaintState {
    quads: Vec<PaintQuad>,
    lines: Vec<ShapedLine>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let rows = self.view.read(cx).editor_paragraphs().len().max(1);
        #[allow(clippy::cast_precision_loss)]
        let height = px(PAD_Y * 2.0 + rows as f32 * LINE_HEIGHT);
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = height.into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let paragraphs = self.view.read(cx).editor_paragraphs();
        let font = window.text_style().font();
        let color = rgb(TEXT_COLOR).into();
        let mut quads = Vec::new();
        let mut lines = Vec::with_capacity(paragraphs.len());

        for (index, paragraph) in paragraphs.iter().enumerate() {
            let url = SharedString::from(paragraph.text.clone());
            let runs = runs_for(paragraph, font.clone(), color);
            let line = window
                .text_system()
                .shape_line(url, px(FONT_SIZE), &runs, None);
            #[allow(clippy::cast_precision_loss)]
            let top = bounds.top() + px(PAD_Y) + px(index as f32 * LINE_HEIGHT);

            if let Some(selection) = &paragraph.selection {
                let from = line.x_for_index(selection.start);
                let to = line.x_for_index(selection.end);
                if to > from {
                    quads.push(fill(
                        Bounds::new(
                            point(bounds.left() + px(PAD_X) + from, top),
                            size(to - from, px(LINE_HEIGHT)),
                        ),
                        rgba(SELECTION_COLOR),
                    ));
                }
            }
            if let Some(caret) = paragraph.caret {
                quads.push(fill(
                    Bounds::new(
                        point(bounds.left() + px(PAD_X) + line.x_for_index(caret), top),
                        size(px(2.0), px(LINE_HEIGHT)),
                    ),
                    rgb(CARET_COLOR),
                ));
            }
            lines.push(line);
        }

        PrepaintState { quads, lines }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.view.read(cx).focus().clone();
        // This is the call that makes character messages, the IME and the
        // candidate window reach the application model.
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );

        for quad in prepaint.quads.drain(..) {
            window.paint_quad(quad);
        }
        for (index, line) in prepaint.lines.iter_mut().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let origin = point(
                bounds.left() + px(PAD_X),
                bounds.top() + px(PAD_Y) + px(index as f32 * LINE_HEIGHT),
            );
            let _ = line.paint(origin, px(LINE_HEIGHT), window, cx);
        }

        // Report the glyph geometry so a click can place the caret where the
        // user pointed at.
        let layout = EditorLayout {
            bounds,
            lines: prepaint.lines.clone(),
        };
        self.view
            .update(cx, |desktop, _| desktop.set_editor_layout(layout));
    }
}

impl gpui::IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

/// Builds the text runs for one paragraph, underlining a composition.
fn runs_for(paragraph: &ParagraphView, font: gpui::Font, color: gpui::Hsla) -> Vec<TextRun> {
    let len = paragraph.text.len();
    let run = TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let Some(marked) = paragraph.marked.as_ref() else {
        return vec![run];
    };
    let from = marked.start.min(len);
    let to = marked.end.min(len);
    vec![
        TextRun {
            len: from,
            ..run.clone()
        },
        TextRun {
            len: to - from,
            underline: Some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.0),
                wavy: false,
            }),
            ..run.clone()
        },
        TextRun {
            len: len.saturating_sub(to),
            ..run
        },
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect()
}
