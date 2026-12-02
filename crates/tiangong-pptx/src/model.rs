// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! The read-only presentation model.
//!
//! The model describes what was read, not how it should be rendered. Geometry
//! is kept in EMU (English Metric Units, 914400 per inch), colors and fonts are
//! kept as references into the theme or as literal values, and every object
//! this tranche does not model is either preserved verbatim in the package
//! snapshot or represented by a marker with its identity and location.

use std::fmt;

use crate::text::join_paragraphs;

/// A length in EMU, the unit DrawingML uses for coordinates and sizes.
///
/// One EMU is 1/914400 inch, so a 16:9 slide is `12192000` by `6858000` EMU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Emu(i64);

impl Emu {
    /// Creates a length from a raw EMU value.
    #[must_use]
    pub const fn new(value: i64) -> Self {
        Self(value)
    }

    /// Returns the raw EMU value.
    #[must_use]
    pub const fn value(self) -> i64 {
        self.0
    }
}

impl fmt::Display for Emu {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} EMU", self.0)
    }
}

/// An offset from the top-left corner of the slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    x: Emu,
    y: Emu,
}

impl Point {
    /// Creates a point from its coordinates.
    #[must_use]
    pub const fn new(x: Emu, y: Emu) -> Self {
        Self { x, y }
    }

    /// Returns the horizontal offset.
    #[must_use]
    pub const fn x(self) -> Emu {
        self.x
    }

    /// Returns the vertical offset.
    #[must_use]
    pub const fn y(self) -> Emu {
        self.y
    }
}

/// A width and height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    width: Emu,
    height: Emu,
}

impl Size {
    /// Creates a size from its extents.
    #[must_use]
    pub const fn new(width: Emu, height: Emu) -> Self {
        Self { width, height }
    }

    /// Returns the width.
    #[must_use]
    pub const fn width(self) -> Emu {
        self.width
    }

    /// Returns the height.
    #[must_use]
    pub const fn height(self) -> Emu {
        self.height
    }
}

/// A shape transform: offset, extent and rotation.
///
/// Every field is optional because placeholders legitimately inherit their
/// geometry from the layout or master. `rotation` is stored exactly as
/// DrawingML writes it, in 1/60000 of a degree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transform {
    offset: Option<Point>,
    extent: Option<Size>,
    rotation: Option<i32>,
}

impl Transform {
    /// Creates a transform from its parts.
    #[must_use]
    pub const fn new(offset: Option<Point>, extent: Option<Size>, rotation: Option<i32>) -> Self {
        Self {
            offset,
            extent,
            rotation,
        }
    }

    /// Returns the offset declared by `a:off`, when both coordinates were read.
    #[must_use]
    pub const fn offset(&self) -> Option<Point> {
        self.offset
    }

    /// Returns the extent declared by `a:ext`, when both extents were read.
    #[must_use]
    pub const fn extent(&self) -> Option<Size> {
        self.extent
    }

    /// Returns the rotation in 1/60000 of a degree, when declared.
    #[must_use]
    pub const fn rotation(&self) -> Option<i32> {
        self.rotation
    }

    /// Returns the horizontal offset, when known.
    #[must_use]
    pub fn x(&self) -> Option<Emu> {
        self.offset.map(|offset| offset.x)
    }

    /// Returns the vertical offset, when known.
    #[must_use]
    pub fn y(&self) -> Option<Emu> {
        self.offset.map(|offset| offset.y)
    }

    /// Returns the width, when known.
    #[must_use]
    pub fn width(&self) -> Option<Emu> {
        self.extent.map(|extent| extent.width)
    }

    /// Returns the height, when known.
    #[must_use]
    pub fn height(&self) -> Option<Emu> {
        self.extent.map(|extent| extent.height)
    }
}

/// The slide size declared by `p:sldSz`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideSize {
    width: Emu,
    height: Emu,
    kind: Option<String>,
}

impl SlideSize {
    pub(crate) fn new(width: Emu, height: Emu, kind: Option<String>) -> Self {
        Self {
            width,
            height,
            kind,
        }
    }

    /// Returns the slide width (`p:sldSz/@cx`).
    #[must_use]
    pub fn width(&self) -> Emu {
        self.width
    }

    /// Returns the slide height (`p:sldSz/@cy`).
    #[must_use]
    pub fn height(&self) -> Emu {
        self.height
    }

    /// Returns the declared preset name (`p:sldSz/@type`), if any.
    ///
    /// Producers often omit it even for the standard 4:3 and 16:9 sizes, so
    /// `None` does not imply a non-standard slide size.
    #[must_use]
    pub fn kind(&self) -> Option<&str> {
        self.kind.as_deref()
    }
}

/// A DrawingML color reference or literal value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Color {
    /// A literal sRGB value (`a:srgbClr/@val`), for example `FF0000`.
    Rgb(String),
    /// A theme color reference (`a:schemeClr/@val`), for example `accent1`.
    Scheme(String),
    /// A preset color name (`a:prstClr/@val`), for example `red`.
    Preset(String),
    /// A system color (`a:sysClr`).
    System {
        /// The platform color name (`@val`).
        value: Option<String>,
        /// The last computed RGB value (`@lastClr`).
        last_color: Option<String>,
    },
    /// A color form this model does not resolve, named by its element.
    ///
    /// `hslClr` and `scrgbClr` are recorded here; their components stay in the
    /// preserved package.
    Other(String),
}

/// Paragraph alignment (`a:pPr/@algn`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextAlignment {
    /// Left-aligned text.
    Left,
    /// Centered text.
    Center,
    /// Right-aligned text.
    Right,
    /// Fully justified text.
    Justified,
    /// Distributed text.
    Distributed,
    /// Thai distributed text.
    ThaiDistributed,
    /// Justified text with an Arabic-style last line.
    JustifiedLow,
    /// Any other alignment token, kept verbatim.
    Other(String),
}

impl TextAlignment {
    /// Maps an `a:pPr/@algn` token.
    pub(crate) fn from_token(token: &str) -> Self {
        match token {
            "l" => Self::Left,
            "ctr" => Self::Center,
            "r" => Self::Right,
            "just" => Self::Justified,
            "dist" => Self::Distributed,
            "thaiDist" => Self::ThaiDistributed,
            "justLow" => Self::JustifiedLow,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// Character properties of a run.
///
/// Only the basics are modelled; everything else (language, underline,
/// kerning, effects) stays in the package snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunProperties {
    bold: Option<bool>,
    italic: Option<bool>,
    size: Option<i32>,
    color: Option<Color>,
    font: Option<String>,
}

impl RunProperties {
    pub(crate) fn new(
        bold: Option<bool>,
        italic: Option<bool>,
        size: Option<i32>,
        color: Option<Color>,
        font: Option<String>,
    ) -> Self {
        Self {
            bold,
            italic,
            size,
            color,
            font,
        }
    }

    /// Returns the bold flag (`a:rPr/@b`), when declared.
    #[must_use]
    pub fn bold(&self) -> Option<bool> {
        self.bold
    }

    /// Returns the italic flag (`a:rPr/@i`), when declared.
    #[must_use]
    pub fn italic(&self) -> Option<bool> {
        self.italic
    }

    /// Returns the font size in hundredths of a point (`a:rPr/@sz`).
    ///
    /// `sz="1800"` is 18 points.
    #[must_use]
    pub fn size(&self) -> Option<i32> {
        self.size
    }

    /// Returns the run color from `a:solidFill`, when declared.
    #[must_use]
    pub fn color(&self) -> Option<&Color> {
        self.color.as_ref()
    }

    /// Returns the Latin typeface (`a:latin/@typeface`), when declared.
    #[must_use]
    pub fn font(&self) -> Option<&str> {
        self.font.as_deref()
    }
}

/// What a run contains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunKind {
    /// Ordinary text from `a:r`.
    Text,
    /// A line break from `a:br`; its text is `"\n"`.
    LineBreak,
    /// A slide-number, date or other field from `a:fld`.
    Field {
        /// The field type token (`a:fld/@type`), for example `slidenum`.
        field_type: Option<String>,
    },
}

/// One run of text with its character properties.
///
/// Concatenating the `text` of a paragraph's runs reproduces its visible text.
/// Line breaks are runs of [`RunKind::LineBreak`] whose text is a single `\n`,
/// so a caller can join run texts without special cases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    kind: RunKind,
    text: String,
    properties: RunProperties,
}

impl Run {
    pub(crate) fn new(kind: RunKind, text: String, properties: RunProperties) -> Self {
        Self {
            kind,
            text,
            properties,
        }
    }

    /// Returns what the run contains.
    #[must_use]
    pub fn kind(&self) -> &RunKind {
        &self.kind
    }

    /// Returns the decoded run text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the run's character properties.
    #[must_use]
    pub fn properties(&self) -> &RunProperties {
        &self.properties
    }
}

/// One paragraph of a text body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paragraph {
    level: u32,
    alignment: Option<TextAlignment>,
    runs: Vec<Run>,
}

impl Paragraph {
    pub(crate) fn new(level: u32, alignment: Option<TextAlignment>, runs: Vec<Run>) -> Self {
        Self {
            level,
            alignment,
            runs,
        }
    }

    /// Returns the outline level (`a:pPr/@lvl`), defaulting to `0`.
    #[must_use]
    pub fn level(&self) -> u32 {
        self.level
    }

    /// Returns the paragraph alignment (`a:pPr/@algn`), when declared.
    #[must_use]
    pub fn alignment(&self) -> Option<&TextAlignment> {
        self.alignment.as_ref()
    }

    /// Returns the runs in document order, including line breaks.
    #[must_use]
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// Returns the paragraph text with line breaks as `\n`.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = String::new();
        for run in &self.runs {
            text.push_str(&run.text);
        }
        text
    }
}

/// A text body: the paragraphs of a shape, notes placeholder or cell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextBody {
    paragraphs: Vec<Paragraph>,
}

impl TextBody {
    pub(crate) fn new(paragraphs: Vec<Paragraph>) -> Self {
        Self { paragraphs }
    }

    /// Returns the paragraphs in document order.
    #[must_use]
    pub fn paragraphs(&self) -> &[Paragraph] {
        &self.paragraphs
    }

    /// Returns whether the body has no paragraphs at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.paragraphs.is_empty()
    }

    /// Returns the text of every paragraph, separated by `\n`.
    #[must_use]
    pub fn text(&self) -> String {
        join_paragraphs(&self.paragraphs)
    }
}

/// A placeholder reference (`p:ph`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placeholder {
    placeholder_type: Option<String>,
    index: Option<u32>,
}

impl Placeholder {
    pub(crate) fn new(placeholder_type: Option<String>, index: Option<u32>) -> Self {
        Self {
            placeholder_type,
            index,
        }
    }

    /// Returns the placeholder type token, for example `title`, `body` or
    /// `sldNum`.
    #[must_use]
    pub fn placeholder_type(&self) -> Option<&str> {
        self.placeholder_type.as_deref()
    }

    /// Returns the placeholder index (`p:ph/@idx`), when declared.
    #[must_use]
    pub fn index(&self) -> Option<u32> {
        self.index
    }
}

/// Properties shared by every shape kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShapeCommon {
    id: Option<String>,
    name: Option<String>,
    placeholder: Option<Placeholder>,
    transform: Transform,
}

impl ShapeCommon {
    pub(crate) fn new(
        id: Option<String>,
        name: Option<String>,
        placeholder: Option<Placeholder>,
        transform: Transform,
    ) -> Self {
        Self {
            id,
            name,
            placeholder,
            transform,
        }
    }

    /// Returns the shape id (`p:cNvPr/@id`) as text.
    ///
    /// It is kept as text because DrawingML does not require it to be numeric
    /// and the importer never uses it for arithmetic.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Returns the shape name (`p:cNvPr/@name`) as written by the producer.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the placeholder reference, when the shape is a placeholder.
    #[must_use]
    pub fn placeholder(&self) -> Option<&Placeholder> {
        self.placeholder.as_ref()
    }

    /// Returns the shape transform.
    #[must_use]
    pub fn transform(&self) -> &Transform {
        &self.transform
    }
}

/// The kind of a [`Shape`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShapeKind {
    /// A text box or autoshape (`p:sp`).
    AutoShape,
    /// A picture (`p:pic`).
    Picture,
    /// A group of shapes (`p:grpSp`).
    Group,
    /// A table, chart or other graphic frame (`p:graphicFrame`).
    GraphicFrame,
    /// Any other shape element, preserved unparsed.
    Unsupported,
}

/// One shape of a slide, in z-order.
///
/// Order is the order of the children of `p:spTree`: the first shape is drawn
/// first and the last shape is on top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    /// A text box or autoshape.
    AutoShape(AutoShape),
    /// A picture; the image bytes are preserved, never decoded.
    Picture(Picture),
    /// A group whose children are kept nested, not flattened.
    Group(GroupShape),
    /// A graphic frame with a chart, table or other graphic.
    GraphicFrame(GraphicFrame),
    /// A shape kind this tranche does not model.
    Unsupported(UnsupportedShape),
}

impl Shape {
    /// Returns the properties common to every shape kind.
    #[must_use]
    pub fn common(&self) -> &ShapeCommon {
        match self {
            Self::AutoShape(shape) => &shape.common,
            Self::Picture(shape) => &shape.common,
            Self::Group(shape) => &shape.common,
            Self::GraphicFrame(shape) => &shape.common,
            Self::Unsupported(shape) => &shape.common,
        }
    }

    /// Returns the shape id, when declared.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.common().id()
    }

    /// Returns the shape name, when declared.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.common().name()
    }

    /// Returns the shape transform.
    #[must_use]
    pub fn transform(&self) -> &Transform {
        self.common().transform()
    }

    /// Returns the placeholder reference, when the shape is a placeholder.
    #[must_use]
    pub fn placeholder(&self) -> Option<&Placeholder> {
        self.common().placeholder()
    }

    /// Returns the kind of shape.
    #[must_use]
    pub fn kind(&self) -> ShapeKind {
        match self {
            Self::AutoShape(_) => ShapeKind::AutoShape,
            Self::Picture(_) => ShapeKind::Picture,
            Self::Group(_) => ShapeKind::Group,
            Self::GraphicFrame(_) => ShapeKind::GraphicFrame,
            Self::Unsupported(_) => ShapeKind::Unsupported,
        }
    }

    /// Returns the text body of an autoshape, when it has one.
    #[must_use]
    pub fn text_body(&self) -> Option<&TextBody> {
        match self {
            Self::AutoShape(shape) => shape.text.as_ref(),
            _ => None,
        }
    }
}

/// A text box or autoshape (`p:sp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoShape {
    common: ShapeCommon,
    preset: Option<String>,
    text: Option<TextBody>,
}

impl AutoShape {
    pub(crate) fn new(common: ShapeCommon, preset: Option<String>, text: Option<TextBody>) -> Self {
        Self {
            common,
            preset,
            text,
        }
    }

    /// Returns the properties common to every shape kind.
    #[must_use]
    pub fn common(&self) -> &ShapeCommon {
        &self.common
    }

    /// Returns the preset geometry name (`a:prstGeom/@prst`), for example
    /// `rect` or `roundRect`.
    #[must_use]
    pub fn preset(&self) -> Option<&str> {
        self.preset.as_deref()
    }

    /// Returns the text body, when the shape has one.
    ///
    /// A text box may have an empty `<p:txBody>`; that is `Some` with no
    /// paragraphs.
    #[must_use]
    pub fn text(&self) -> Option<&TextBody> {
        self.text.as_ref()
    }
}

/// A picture (`p:pic`).
///
/// The referenced media part is recorded but never decoded or parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    common: ShapeCommon,
    blip_relationship_id: Option<String>,
    media_part: Option<String>,
}

impl Picture {
    pub(crate) fn new(
        common: ShapeCommon,
        blip_relationship_id: Option<String>,
        media_part: Option<String>,
    ) -> Self {
        Self {
            common,
            blip_relationship_id,
            media_part,
        }
    }

    /// Returns the properties common to every shape kind.
    #[must_use]
    pub fn common(&self) -> &ShapeCommon {
        &self.common
    }

    /// Returns the relationship id from `a:blip/@r:embed`.
    #[must_use]
    pub fn blip_relationship_id(&self) -> Option<&str> {
        self.blip_relationship_id.as_deref()
    }

    /// Returns the media package part the relationship resolves to, when the
    /// relationship is declared and internal.
    #[must_use]
    pub fn media_part(&self) -> Option<&str> {
        self.media_part.as_deref()
    }
}

/// A group of shapes (`p:grpSp`).
///
/// Children are kept nested rather than flattened: the group transform is a
/// separate coordinate space, and flattening would require converting child
/// coordinates, which the read-only model does not do. A caller that wants
/// document order can walk [`GroupShape::children`]; a caller that wants slide
/// coordinates reads [`GroupShape::child_offset`] and
/// [`GroupShape::child_extent`] and applies the mapping described on those
/// methods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupShape {
    common: ShapeCommon,
    children: Vec<Shape>,
    child_offset: Option<Point>,
    child_extent: Option<Size>,
}

impl GroupShape {
    pub(crate) fn new(common: ShapeCommon, children: Vec<Shape>) -> Self {
        Self {
            common,
            children,
            child_offset: None,
            child_extent: None,
        }
    }

    pub(crate) fn set_child_space(&mut self, offset: Option<Point>, extent: Option<Size>) {
        self.child_offset = offset;
        self.child_extent = extent;
    }

    /// Returns the properties common to every shape kind.
    #[must_use]
    pub fn common(&self) -> &ShapeCommon {
        &self.common
    }

    /// Returns the child coordinate space origin (`a:chOff`), when declared.
    ///
    /// A child's `a:off` is expressed in this space, not in slide coordinates.
    #[must_use]
    pub fn child_offset(&self) -> Option<Point> {
        self.child_offset
    }

    /// Returns the child coordinate space size (`a:chExt`), when declared.
    ///
    /// Together with the group's own extent it gives the scale a child needs
    /// to be placed on the slide; see [`GroupShape::child_to_parent`].
    #[must_use]
    pub fn child_extent(&self) -> Option<Size> {
        self.child_extent
    }

    /// Maps a point in the child space onto the parent coordinate space.
    ///
    /// DrawingML maps a group's child space onto the group's own transform by
    /// scaling, not merely by translating:
    ///
    /// ```text
    /// parent_x = group_x + (child_x - chOff_x) * (group_cx / chExt_cx)
    /// parent_y = group_y + (child_y - chOff_y) * (group_cy / chExt_cy)
    /// ```
    ///
    /// Returns `None` when either the group's own transform or the child space
    /// is missing, or when a child extent is zero: those are the cases where
    /// the mapping is not defined, and guessing one would place a shape
    /// somewhere the file never asked for.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)]
    pub fn child_to_parent(&self, point: Point) -> Option<Point> {
        let source = self.child_offset?;
        let (scale_x, scale_y) = self.child_to_parent_scale()?;
        let parent = self.common.transform().offset()?;
        let x = point.x().value() - source.x().value();
        let y = point.y().value() - source.y().value();
        // The product of two f64 values that are themselves EMU-sized stays
        // inside i64, and rounding is what DrawingML renderers do here.
        let mapped_x = parent.x().value() + (x as f64 * scale_x).round() as i64;
        let mapped_y = parent.y().value() + (y as f64 * scale_y).round() as i64;
        Some(Point::new(Emu::new(mapped_x), Emu::new(mapped_y)))
    }

    /// Returns the horizontal and vertical scale factors of the child space.
    ///
    /// `None` when the group transform or the child space is incomplete, or a
    /// child extent is zero.
    #[must_use]
    pub fn child_to_parent_scale(&self) -> Option<(f64, f64)> {
        let extent = self.common.transform().extent()?;
        let source = self.child_extent?;
        let width = source.width().value();
        let height = source.height().value();
        if width == 0 || height == 0 {
            return None;
        }
        Some((
            extent.width().value() as f64 / width as f64,
            extent.height().value() as f64 / height as f64,
        ))
    }

    /// Returns the child shapes in z-order.
    #[must_use]
    pub fn children(&self) -> &[Shape] {
        &self.children
    }
}

/// What a graphic frame holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphicFrameKind {
    /// A chart; its part is preserved unparsed.
    Chart,
    /// A table; its cells are not imported and the frame is preserved.
    Table,
    /// SmartArt; its diagram parts are preserved unparsed.
    SmartArt,
    /// An embedded OLE object; its part is preserved unparsed.
    OleObject,
    /// Any other graphic, named by its `a:graphicData` URI or element.
    Other(String),
}

/// A graphic frame (`p:graphicFrame`): table, chart, SmartArt or OLE object.
///
/// The frame is kept with its identity, geometry and relationship id so a
/// caller can report it and a future editing tranche can find it again; the
/// graphic content itself is never parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicFrame {
    common: ShapeCommon,
    kind: GraphicFrameKind,
    uri: Option<String>,
    relationship_id: Option<String>,
    target_part: Option<String>,
}

impl GraphicFrame {
    pub(crate) fn new(
        common: ShapeCommon,
        kind: GraphicFrameKind,
        uri: Option<String>,
        relationship_id: Option<String>,
        target_part: Option<String>,
    ) -> Self {
        Self {
            common,
            kind,
            uri,
            relationship_id,
            target_part,
        }
    }

    /// Returns the properties common to every shape kind.
    #[must_use]
    pub fn common(&self) -> &ShapeCommon {
        &self.common
    }

    /// Returns what the frame holds.
    #[must_use]
    pub fn kind(&self) -> &GraphicFrameKind {
        &self.kind
    }

    /// Returns the `a:graphicData/@uri`, when declared.
    #[must_use]
    pub fn uri(&self) -> Option<&str> {
        self.uri.as_deref()
    }

    /// Returns the chart, OLE object or SmartArt-data relationship id, when
    /// the frame is backed by a relationship.
    #[must_use]
    pub fn relationship_id(&self) -> Option<&str> {
        self.relationship_id.as_deref()
    }

    /// Returns the package part the relationship resolves to, when known.
    #[must_use]
    pub fn target_part(&self) -> Option<&str> {
        self.target_part.as_deref()
    }
}

/// A shape element this tranche does not model.
///
/// The original bytes are still in the package snapshot, and the shape keeps
/// its identity and transform so it can be reported and located. The importer
/// does not keep an XML byte range for the element: parsing is tree based, and
/// a range would be an approximation for namespaced content. A future editing
/// tranche can re-read the element from the snapshot by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedShape {
    common: ShapeCommon,
    element: String,
}

impl UnsupportedShape {
    pub(crate) fn new(common: ShapeCommon, element: String) -> Self {
        Self { common, element }
    }

    /// Returns the properties common to every shape kind.
    #[must_use]
    pub fn common(&self) -> &ShapeCommon {
        &self.common
    }

    /// Returns the element name as written, for example `p:cxnSp`.
    #[must_use]
    pub fn element(&self) -> &str {
        &self.element
    }
}

/// Whether a relationship target is inside or outside the package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetMode {
    /// The target names a part inside the package.
    Internal,
    /// The target is a URI outside the package, for example a web page.
    External,
}

/// The role of a relationship from a presentation or slide part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PptxRelationshipKind {
    /// A slide layout.
    SlideLayout,
    /// A slide master.
    SlideMaster,
    /// The notes slide of a slide.
    NotesSlide,
    /// The notes master.
    NotesMaster,
    /// A theme.
    Theme,
    /// An image.
    Image,
    /// A chart.
    Chart,
    /// Audio, video or other media.
    Media,
    /// An embedded OLE object.
    OleObject,
    /// A SmartArt diagram part.
    Diagram,
    /// A hyperlink, usually external.
    Hyperlink,
    /// A comment or comment-author part.
    Comment,
    /// Any other relationship type, kept by its full URI.
    Other(String),
}

/// One relationship of a presentation or slide part.
///
/// Internal targets are resolved to package part names; external targets are
/// kept verbatim. Both the id and the relationship type are exposed so a
/// caller can trace a shape back to its part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PptxRelationship {
    id: String,
    relationship_type: String,
    target: String,
    target_mode: TargetMode,
    kind: PptxRelationshipKind,
}

impl PptxRelationship {
    pub(crate) fn new(
        id: String,
        relationship_type: String,
        target: String,
        target_mode: TargetMode,
        kind: PptxRelationshipKind,
    ) -> Self {
        Self {
            id,
            relationship_type,
            target,
            target_mode,
            kind,
        }
    }

    /// Returns the relationship id, for example `rId2`.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the full relationship type URI.
    #[must_use]
    pub fn relationship_type(&self) -> &str {
        &self.relationship_type
    }

    /// Returns the resolved part name for internal relationships, or the
    /// verbatim URI for external ones.
    #[must_use]
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Returns whether the target is inside or outside the package.
    #[must_use]
    pub fn target_mode(&self) -> TargetMode {
        self.target_mode
    }

    /// Returns the role of the relationship.
    #[must_use]
    pub fn kind(&self) -> &PptxRelationshipKind {
        &self.kind
    }
}

/// The speaker notes of a slide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notes {
    part_name: String,
    paragraphs: Vec<Paragraph>,
    has_slide_number: bool,
    relationships: Vec<PptxRelationship>,
}

impl Notes {
    pub(crate) fn new(
        part_name: String,
        paragraphs: Vec<Paragraph>,
        has_slide_number: bool,
        relationships: Vec<PptxRelationship>,
    ) -> Self {
        Self {
            part_name,
            paragraphs,
            has_slide_number,
            relationships,
        }
    }

    /// Returns the notes package part, for example `ppt/notesSlides/notesSlide1.xml`.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the speaker-note paragraphs from the notes body placeholder.
    #[must_use]
    pub fn paragraphs(&self) -> &[Paragraph] {
        &self.paragraphs
    }

    /// Returns the speaker-note text, paragraphs separated by `\n`.
    #[must_use]
    pub fn text(&self) -> String {
        join_paragraphs(&self.paragraphs)
    }

    /// Returns whether the notes contain a slide-number placeholder.
    ///
    /// Such placeholders are not speaker text; they are flagged here and
    /// reported as a warning instead of being imported.
    #[must_use]
    pub fn has_slide_number(&self) -> bool {
        self.has_slide_number
    }

    /// Returns the notes part's relationships.
    #[must_use]
    pub fn relationships(&self) -> &[PptxRelationship] {
        &self.relationships
    }
}

/// A master or layout background (`p:bg`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Background {
    /// A solid fill with a color.
    Solid(Color),
    /// A theme fill reference (`p:bgRef`), with its style-matrix index.
    StyleReference {
        /// The `p:bgRef/@idx` style-matrix index, when declared.
        index: Option<u32>,
        /// The referenced scheme color, when declared.
        color: Option<Color>,
    },
    /// Any other fill form (gradient, picture, pattern), named by its element.
    Other(String),
}

/// A slide layout reference taken from a slide's relationships.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutRef {
    part_name: String,
    name: Option<String>,
    master_part: Option<String>,
    theme_part: Option<String>,
}

impl LayoutRef {
    pub(crate) fn new(
        part_name: String,
        name: Option<String>,
        master_part: Option<String>,
        theme_part: Option<String>,
    ) -> Self {
        Self {
            part_name,
            name,
            master_part,
            theme_part,
        }
    }

    /// Returns the layout package part, for example `ppt/slideLayouts/slideLayout1.xml`.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the layout name (`p:cSld/@name`), when the part was readable.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the slide master package part the layout belongs to.
    #[must_use]
    pub fn master_part(&self) -> Option<&str> {
        self.master_part.as_deref()
    }

    /// Returns the theme package part reachable through the layout's master.
    #[must_use]
    pub fn theme_part(&self) -> Option<&str> {
        self.theme_part.as_deref()
    }
}

/// A slide master listed by the presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterRef {
    part_name: String,
    name: Option<String>,
    theme_part: Option<String>,
    layout_parts: Vec<String>,
    background: Option<Background>,
}

impl MasterRef {
    pub(crate) fn new(
        part_name: String,
        name: Option<String>,
        theme_part: Option<String>,
        layout_parts: Vec<String>,
        background: Option<Background>,
    ) -> Self {
        Self {
            part_name,
            name,
            theme_part,
            layout_parts,
            background,
        }
    }

    /// Returns the master package part, for example `ppt/slideMasters/slideMaster1.xml`.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the master name (`p:cSld/@name`), when the part was readable.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the theme package part related to the master.
    #[must_use]
    pub fn theme_part(&self) -> Option<&str> {
        self.theme_part.as_deref()
    }

    /// Returns the layout package parts related to the master.
    #[must_use]
    pub fn layout_parts(&self) -> &[String] {
        &self.layout_parts
    }

    /// Returns the master background, when it declares one.
    #[must_use]
    pub fn background(&self) -> Option<&Background> {
        self.background.as_ref()
    }
}

/// The notes master listed by the presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesMasterRef {
    part_name: String,
    name: Option<String>,
    theme_part: Option<String>,
}

impl NotesMasterRef {
    pub(crate) fn new(part_name: String, name: Option<String>, theme_part: Option<String>) -> Self {
        Self {
            part_name,
            name,
            theme_part,
        }
    }

    /// Returns the notes-master package part.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the notes-master name (`p:cSld/@name`), when readable.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the theme package part related to the notes master.
    #[must_use]
    pub fn theme_part(&self) -> Option<&str> {
        self.theme_part.as_deref()
    }
}

/// One entry of a theme color scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeColor {
    name: String,
    value: String,
}

impl ThemeColor {
    pub(crate) fn new(name: String, value: String) -> Self {
        Self { name, value }
    }

    /// Returns the scheme slot, for example `dk1` or `accent3`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the color as text.
    ///
    /// A literal `srgbClr` contributes its `val`, a `sysClr` contributes its
    /// `lastClr` (falling back to `val`), and any other form contributes its
    /// `val` or its element name.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

/// The color scheme of a theme.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemeColors {
    entries: Vec<ThemeColor>,
}

impl ThemeColors {
    pub(crate) fn new(entries: Vec<ThemeColor>) -> Self {
        Self { entries }
    }

    /// Returns the scheme slots in theme order.
    #[must_use]
    pub fn entries(&self) -> &[ThemeColor] {
        &self.entries
    }

    /// Returns the value of one slot, for example `dk1`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.value.as_str())
    }
}

/// A PresentationML theme.
///
/// Only the color scheme and the major/minor Latin typefaces are decoded; the
/// format scheme, effects and script-specific fonts stay in the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    part_name: String,
    name: Option<String>,
    colors: ThemeColors,
    major_font_latin: Option<String>,
    minor_font_latin: Option<String>,
}

impl Theme {
    pub(crate) fn new(
        part_name: String,
        name: Option<String>,
        colors: ThemeColors,
        major_font_latin: Option<String>,
        minor_font_latin: Option<String>,
    ) -> Self {
        Self {
            part_name,
            name,
            colors,
            major_font_latin,
            minor_font_latin,
        }
    }

    /// Returns the theme package part, for example `ppt/theme/theme1.xml`.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the theme name (`a:theme/@name`), when declared.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns the color scheme.
    #[must_use]
    pub fn colors(&self) -> &ThemeColors {
        &self.colors
    }

    /// Returns the major Latin typeface (`a:majorFont/a:latin/@typeface`).
    ///
    /// An empty typeface attribute is reported as `None`, because theme fonts
    /// may leave the Latin face to the renderer.
    #[must_use]
    pub fn major_font_latin(&self) -> Option<&str> {
        self.major_font_latin.as_deref()
    }

    /// Returns the minor Latin typeface (`a:minorFont/a:latin/@typeface`).
    #[must_use]
    pub fn minor_font_latin(&self) -> Option<&str> {
        self.minor_font_latin.as_deref()
    }
}

/// One slide and everything read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slide {
    index: usize,
    part_name: String,
    name: Option<String>,
    hidden: bool,
    shapes: Vec<Shape>,
    notes: Option<Notes>,
    relationships: Vec<PptxRelationship>,
    layout: Option<LayoutRef>,
}

impl Slide {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        index: usize,
        part_name: String,
        name: Option<String>,
        hidden: bool,
        shapes: Vec<Shape>,
        notes: Option<Notes>,
        relationships: Vec<PptxRelationship>,
        layout: Option<LayoutRef>,
    ) -> Self {
        Self {
            index,
            part_name,
            name,
            hidden,
            shapes,
            notes,
            relationships,
            layout,
        }
    }

    /// Returns the zero-based position of the slide in the presentation.
    ///
    /// This is the display order from `p:sldIdLst`, not the part name or the
    /// numeric slide id. Warnings number slides from 1.
    #[must_use]
    pub fn index(&self) -> usize {
        self.index
    }

    /// Returns the slide package part, for example `ppt/slides/slide1.xml`.
    #[must_use]
    pub fn part_name(&self) -> &str {
        &self.part_name
    }

    /// Returns the slide name (`p:cSld/@name`), when declared.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Returns whether the slide is hidden (`p:sld/@show="0"`).
    ///
    /// Hidden slides are imported and preserved; they are only flagged.
    #[must_use]
    pub fn hidden(&self) -> bool {
        self.hidden
    }

    /// Returns the top-level shapes in z-order.
    #[must_use]
    pub fn shapes(&self) -> &[Shape] {
        &self.shapes
    }

    /// Returns the speaker notes, when the slide has a notes part.
    #[must_use]
    pub fn notes(&self) -> Option<&Notes> {
        self.notes.as_ref()
    }

    /// Returns the slide's relationships.
    #[must_use]
    pub fn relationships(&self) -> &[PptxRelationship] {
        &self.relationships
    }

    /// Returns the layout reference, when the slide declares one.
    #[must_use]
    pub fn layout(&self) -> Option<&LayoutRef> {
        self.layout.as_ref()
    }

    /// Returns the layout package part name.
    #[must_use]
    pub fn layout_part(&self) -> Option<&str> {
        self.layout.as_ref().map(LayoutRef::part_name)
    }

    /// Returns the master package part name reached through the layout.
    #[must_use]
    pub fn master_part(&self) -> Option<&str> {
        self.layout.as_ref().and_then(LayoutRef::master_part)
    }

    /// Returns the text of every text body on the slide, in z-order.
    ///
    /// Group children are included depth-first. Text bodies are separated by
    /// `\n`. Notes are not included.
    #[must_use]
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        collect_text(&self.shapes, &mut parts);
        parts.join("\n")
    }
}

/// Collects the text of every text body of these shapes into `parts`.
fn collect_text(shapes: &[Shape], parts: &mut Vec<String>) {
    for shape in shapes {
        match shape {
            Shape::AutoShape(auto) => {
                if let Some(text) = &auto.text {
                    parts.push(text.text());
                }
            }
            Shape::Group(group) => collect_text(&group.children, parts),
            Shape::Picture(_) | Shape::GraphicFrame(_) | Shape::Unsupported(_) => {}
        }
    }
}

/// An imported presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presentation {
    main_part: String,
    slide_size: Option<SlideSize>,
    slides: Vec<Slide>,
    masters: Vec<MasterRef>,
    notes_master: Option<NotesMasterRef>,
    theme: Option<Theme>,
    relationships: Vec<PptxRelationship>,
}

impl Presentation {
    pub(crate) fn new(
        main_part: String,
        slide_size: Option<SlideSize>,
        slides: Vec<Slide>,
        masters: Vec<MasterRef>,
        notes_master: Option<NotesMasterRef>,
        theme: Option<Theme>,
        relationships: Vec<PptxRelationship>,
    ) -> Self {
        Self {
            main_part,
            slide_size,
            slides,
            masters,
            notes_master,
            theme,
            relationships,
        }
    }

    /// Returns the package part the presentation was resolved from.
    ///
    /// This is usually `ppt/presentation.xml`, but a package may use any part
    /// name declared through the root `officeDocument` relationship.
    #[must_use]
    pub fn main_part(&self) -> &str {
        &self.main_part
    }

    /// Returns the slide size, when `p:sldSz` was readable.
    #[must_use]
    pub fn slide_size(&self) -> Option<&SlideSize> {
        self.slide_size.as_ref()
    }

    /// Returns the slides in presentation order.
    #[must_use]
    pub fn slides(&self) -> &[Slide] {
        &self.slides
    }

    /// Returns the slide at a zero-based presentation index.
    #[must_use]
    pub fn slide(&self, index: usize) -> Option<&Slide> {
        self.slides.get(index)
    }

    /// Returns the slide masters listed by the presentation.
    #[must_use]
    pub fn masters(&self) -> &[MasterRef] {
        &self.masters
    }

    /// Returns the notes master, when the presentation declares one.
    #[must_use]
    pub fn notes_master(&self) -> Option<&NotesMasterRef> {
        self.notes_master.as_ref()
    }

    /// Returns the presentation-level theme, when declared and readable.
    #[must_use]
    pub fn theme(&self) -> Option<&Theme> {
        self.theme.as_ref()
    }

    /// Returns the presentation part's relationships.
    #[must_use]
    pub fn relationships(&self) -> &[PptxRelationship] {
        &self.relationships
    }
}

/// What kind of content a preserved part holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreservedPartKind {
    /// An image (PNG, JPEG, SVG, ...).
    Image,
    /// Audio, video or other media.
    Media,
    /// A chart.
    Chart,
    /// A SmartArt diagram part.
    Diagram,
    /// An embedded OLE object or its preview.
    OleObject,
    /// Ink content.
    Ink,
    /// A comment or comment-author part.
    Comment,
    /// A VBA project.
    Macro,
    /// An external-link part.
    ExternalLink,
    /// Any other preserved part.
    Other,
}

/// A package part with content that was not parsed.
///
/// The original package bytes are kept by [`ImportedPptx`](crate::ImportedPptx),
/// so these parts survive any later fidelity write byte for byte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreservedPart {
    part: String,
    kind: PreservedPartKind,
    scope: Option<String>,
}

impl PreservedPart {
    pub(crate) fn new(part: String, kind: PreservedPartKind, scope: Option<String>) -> Self {
        Self { part, kind, scope }
    }

    /// Returns the package part name, for example `ppt/media/image1.png`.
    #[must_use]
    pub fn part(&self) -> &str {
        &self.part
    }

    /// Returns the kind of content.
    #[must_use]
    pub fn kind(&self) -> &PreservedPartKind {
        &self.kind
    }

    /// Returns the slide part that referenced the part, when known.
    #[must_use]
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }
}
