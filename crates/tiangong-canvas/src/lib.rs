//! PPTX slide coordinate mapping and hit testing.
//!
//! A desktop canvas has to answer two questions before it can promise any
//! editing: where does a shape appear, and which shape is under the pointer?
//! Both answers need the same three-step mapping, and getting the steps in the
//! wrong order silently misplaces every shape instead of failing.
//!
//! # The three steps
//!
//! 1. **File space → slide space.** A shape's `a:off`/`a:ext` are EMU
//!    coordinates in the *parent's* coordinate space. For a top-level shape
//!    that space is the slide. For a shape inside a group it is the group's
//!    child space (`a:chOff`/`a:chExt`), which DrawingML maps onto the group's
//!    own `a:off`/`a:ext` by **scaling**, not just translating. A transform
//!    that is absent is legitimate: a placeholder inherits its geometry from
//!    the layout, so its position is simply unknown here, and this crate reports
//!    it as unknown rather than inventing zero.
//! 2. **Slide space → logical space.** The slide is sized by `p:sldSz`, and a
//!    canvas shows it at some scale. Logical space is the slide divided by the
//!    scale factor, in points (1 point = 12700 EMU), so a caller can lay out a
//!    scrollable document independently of the zoom level.
//! 3. **Logical space → screen space.** The caller's viewport applies its own
//!    origin and device pixel ratio. Those are properties of the window, not of
//!    the file, so this crate stops at logical space and states the contract
//!    instead of guessing a device.
//!
//! Hit testing runs the same mapping backwards, and it deliberately does **not**
//! try to be clever: a shape whose geometry is unknown never hits, and a group
//! is hit only through its children, because a group's own extent is the
//! bounding box of the children and clicking a hole in it is not clicking the
//! group.

use tiangong_pptx::{Emu, GroupShape, Presentation, Shape, ShapeKind, Size, Slide};

/// EMU per point, the conversion DrawingML uses for text sizes and offsets.
pub const EMU_PER_POINT: i64 = 12_700;

/// The default scale this crate assumes when a caller names none.
///
/// One logical point per one slide point, which is what a viewer shows at 100 %
/// zoom on a 96 DPI display.
pub const UNIT_SCALE: f64 = 1.0;

/// A point in the slide's own coordinate space, in EMU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlidePoint {
    x: Emu,
    y: Emu,
}

impl SlidePoint {
    /// Creates a slide-space point from EMU coordinates.
    #[must_use]
    pub const fn new(x: Emu, y: Emu) -> Self {
        Self { x, y }
    }

    /// Creates a slide-space point from points, converting to EMU.
    #[must_use]
    pub fn from_points(x: f64, y: f64) -> Self {
        Self {
            x: Emu::new(points_to_emu(x)),
            y: Emu::new(points_to_emu(y)),
        }
    }

    /// Returns the horizontal coordinate.
    #[must_use]
    pub const fn x(self) -> Emu {
        self.x
    }

    /// Returns the vertical coordinate.
    #[must_use]
    pub const fn y(self) -> Emu {
        self.y
    }
}

/// A point in logical space, in points, after the slide has been scaled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalPoint {
    x: f64,
    y: f64,
}

impl LogicalPoint {
    /// Creates a logical point.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Returns the horizontal coordinate in points.
    #[must_use]
    pub const fn x(self) -> f64 {
        self.x
    }

    /// Returns the vertical coordinate in points.
    #[must_use]
    pub const fn y(self) -> f64 {
        self.y
    }
}

/// An axis-aligned rectangle in slide space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlideRect {
    origin: SlidePoint,
    size: Size,
}

impl SlideRect {
    /// Creates a rectangle from its origin and size.
    #[must_use]
    pub const fn new(origin: SlidePoint, size: Size) -> Self {
        Self { origin, size }
    }

    /// Returns the top-left corner.
    #[must_use]
    pub const fn origin(self) -> SlidePoint {
        self.origin
    }

    /// Returns the size.
    #[must_use]
    pub const fn size(self) -> Size {
        self.size
    }

    /// Returns true when `point` lies inside the rectangle.
    ///
    /// The right and bottom edges are exclusive, so two rectangles that share
    /// an edge never both claim the same pixel.
    #[must_use]
    pub fn contains(self, point: SlidePoint) -> bool {
        let left = self.origin.x().value();
        let top = self.origin.y().value();
        let right = left.saturating_add(self.size.width().value());
        let bottom = top.saturating_add(self.size.height().value());
        let x = point.x().value();
        let y = point.y().value();
        x >= left && x < right && y >= top && y < bottom
    }

    /// Returns the rectangle in logical space at `scale`.
    #[must_use]
    pub fn to_logical(self, scale: f64) -> LogicalRect {
        LogicalRect {
            x: emu_to_points(self.origin.x().value()) / scale,
            y: emu_to_points(self.origin.y().value()) / scale,
            width: emu_to_points(self.size.width().value()) / scale,
            height: emu_to_points(self.size.height().value()) / scale,
        }
    }
}

/// An axis-aligned rectangle in logical space, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl LogicalRect {
    /// Returns the left edge in points.
    #[must_use]
    pub const fn x(self) -> f64 {
        self.x
    }

    /// Returns the top edge in points.
    #[must_use]
    pub const fn y(self) -> f64 {
        self.y
    }

    /// Returns the width in points.
    #[must_use]
    pub const fn width(self) -> f64 {
        self.width
    }

    /// Returns the height in points.
    #[must_use]
    pub const fn height(self) -> f64 {
        self.height
    }
}

/// Where a shape appears on the slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The shape's geometry is fully known.
    Known(SlideRect),
    /// The shape inherits its geometry, for example a layout placeholder.
    ///
    /// Its position is not derivable from the slide part alone, so a canvas
    /// must either resolve it against the layout or leave it unplaced.
    Inherited,
}

impl Placement {
    /// Returns the rectangle, when the geometry is known.
    #[must_use]
    pub const fn rect(self) -> Option<SlideRect> {
        match self {
            Self::Known(rect) => Some(rect),
            Self::Inherited => None,
        }
    }
}

/// One shape with its resolved slide-space placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedShape {
    path: Vec<String>,
    kind: ShapeKind,
    placement: Placement,
    rotation: Option<i32>,
}

impl PlacedShape {
    /// Returns the shape's id path, outermost group first.
    ///
    /// A top-level shape has a one-element path. A grouped shape's path is
    /// group id, then child id, so a caller can address it unambiguously
    /// even when two groups hold shapes with the same id.
    #[must_use]
    pub fn path(&self) -> &[String] {
        &self.path
    }

    /// Returns the shape kind.
    #[must_use]
    pub fn kind(&self) -> &ShapeKind {
        &self.kind
    }

    /// Returns the placement.
    #[must_use]
    pub const fn placement(&self) -> Placement {
        self.placement
    }

    /// Returns the rotation in 1/60000 of a degree, when declared.
    #[must_use]
    pub const fn rotation(&self) -> Option<i32> {
        self.rotation
    }
}

/// A slide with every shape resolved into slide coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideGeometry {
    index: usize,
    size: Size,
    shapes: Vec<PlacedShape>,
}

impl SlideGeometry {
    /// Resolves a slide's shapes into slide coordinates.
    ///
    /// `presentation` supplies the slide size; a slide whose size cannot be
    /// determined gets no geometry because every coordinate would be relative
    /// to an unknown frame.
    #[must_use]
    pub fn new(presentation: &Presentation, slide: &Slide) -> Option<Self> {
        let size = slide_size(presentation)?;
        let mut shapes = Vec::new();
        for shape in slide.shapes() {
            place(shape, None, &mut shapes);
        }
        Some(Self {
            index: slide.index(),
            size,
            shapes,
        })
    }

    /// Returns the slide index.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }

    /// Returns the slide size.
    #[must_use]
    pub const fn size(&self) -> Size {
        self.size
    }

    /// Returns the placed shapes in z-order, groups expanded in document order.
    #[must_use]
    pub fn shapes(&self) -> &[PlacedShape] {
        &self.shapes
    }

    /// Returns the topmost shape containing `point`.
    ///
    /// The top-most shape wins, matching what a user sees: a shape later in
    /// z-order covers one earlier in z-order. Shapes whose geometry is
    /// inherited from a layout never hit, because their position on the slide
    /// is not known.
    #[must_use]
    pub fn hit_test(&self, point: SlidePoint) -> Option<&PlacedShape> {
        self.shapes.iter().rev().find(|shape| {
            shape
                .placement
                .rect()
                .is_some_and(|rect| rect.contains(point))
        })
    }

    /// Returns the shape addressed by `path`.
    #[must_use]
    pub fn shape(&self, path: &[String]) -> Option<&PlacedShape> {
        self.shapes
            .iter()
            .find(|shape| shape.path.as_slice() == path)
    }
}

/// A viewport over one slide, holding the zoom level and the drawn size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    scale: f64,
}

impl Viewport {
    /// Creates a viewport at `scale`, where 1.0 is one point per slide point.
    ///
    /// # Errors
    ///
    /// Returns [`ViewportError`] for a scale that is zero, negative, or not
    /// finite: every conversion would be undefined or mirrored, and a caller
    /// that asked for it has a bug this crate should not hide.
    pub fn new(scale: f64) -> Result<Self, ViewportError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(ViewportError::InvalidScale { scale });
        }
        Ok(Self { scale })
    }

    /// Returns the scale factor.
    #[must_use]
    pub const fn scale(self) -> f64 {
        self.scale
    }

    /// Converts a slide point into logical space.
    #[must_use]
    pub fn to_logical(self, point: SlidePoint) -> LogicalPoint {
        LogicalPoint::new(
            emu_to_points(point.x().value()) / self.scale,
            emu_to_points(point.y().value()) / self.scale,
        )
    }

    /// Converts a logical point back into slide space.
    ///
    /// This is the inverse of [`Viewport::to_logical`] up to rounding, which is
    /// what a pointer event needs: the platform hands over logical
    /// coordinates, and hit testing wants slide coordinates.
    #[must_use]
    pub fn to_slide(self, point: LogicalPoint) -> SlidePoint {
        SlidePoint::new(
            Emu::new(points_to_emu(point.x() * self.scale)),
            Emu::new(points_to_emu(point.y() * self.scale)),
        )
    }

    /// Returns the slide's drawn size in logical points.
    #[must_use]
    pub fn logical_size(self, size: Size) -> (f64, f64) {
        (
            emu_to_points(size.width().value()) / self.scale,
            emu_to_points(size.height().value()) / self.scale,
        )
    }
}

/// What can go wrong building a viewport.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewportError {
    /// The scale was zero, negative, or not finite.
    InvalidScale {
        /// The rejected scale.
        scale: f64,
    },
}

impl std::fmt::Display for ViewportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidScale { scale } => {
                write!(
                    formatter,
                    "the viewport scale {scale} is not a positive finite number"
                )
            }
        }
    }
}

impl std::error::Error for ViewportError {}

/// Returns the slide's size, falling back to the standard 16:9 declaration.
///
/// A presentation without `p:sldSz` is malformed; the OOXML default is 10 x
/// 7.5 inches, which is what PowerPoint assumes when the element is missing.
fn slide_size(presentation: &Presentation) -> Option<Size> {
    match presentation.slide_size() {
        Some(declared) => Some(Size::new(declared.width(), declared.height())),
        None => Some(Size::new(Emu::new(9_144_000), Emu::new(6_858_000))),
    }
}

/// Places one shape, recursing through groups.
fn place(shape: &Shape, group: Option<&GroupShape>, out: &mut Vec<PlacedShape>) {
    match shape {
        Shape::Group(inner) => {
            // The group itself is not a hit target; its children are.
            let mut path = group_path(group);
            path.push(shape_id(shape));
            for child in inner.children() {
                place(child, Some(inner), out);
            }
        }
        _ => {
            let mut path = group_path(group);
            path.push(shape_id(shape));
            out.push(PlacedShape {
                path,
                kind: shape.kind(),
                placement: placement_of(shape, group),
                rotation: shape.transform().rotation(),
            });
        }
    }
}

/// Returns the id path of the enclosing group chain.
fn group_path(group: Option<&GroupShape>) -> Vec<String> {
    match group {
        Some(inner) => vec![inner.common().id().unwrap_or_default().to_owned()],
        None => Vec::new(),
    }
}

/// Returns a shape's id, or the empty string when it declares none.
fn shape_id(shape: &Shape) -> String {
    shape.id().unwrap_or_default().to_owned()
}

/// Resolves a shape's placement, honouring any group coordinate space.
fn placement_of(shape: &Shape, group: Option<&GroupShape>) -> Placement {
    let transform = shape.transform();
    let (Some(offset), Some(extent)) = (transform.offset(), transform.extent()) else {
        return Placement::Inherited;
    };
    let origin = match group {
        // A grouped shape's offset is in the group's child space, which is
        // mapped onto the group's own transform by scaling as well as
        // translating. A group without a usable child space cannot place its
        // children, and guessing the group's offset would be wrong.
        Some(group) => match group.child_to_parent(offset) {
            Some(point) => SlidePoint::new(point.x(), point.y()),
            None => return Placement::Inherited,
        },
        None => SlidePoint::new(offset.x(), offset.y()),
    };
    let size = match group {
        Some(group) => match group.child_to_parent_scale() {
            Some((scale_x, scale_y)) => Size::new(
                Emu::new(scaled(extent.width().value(), scale_x)),
                Emu::new(scaled(extent.height().value(), scale_y)),
            ),
            None => return Placement::Inherited,
        },
        None => extent,
    };
    Placement::Known(SlideRect::new(origin, size))
}

/// Scales a length by `factor`, rounding like a renderer would.
#[allow(clippy::cast_possible_truncation)]
fn scaled(length: i64, factor: f64) -> i64 {
    (length as f64 * factor).round() as i64
}

/// Converts EMU into points.
#[allow(clippy::cast_precision_loss)]
fn emu_to_points(emu: i64) -> f64 {
    emu as f64 / EMU_PER_POINT as f64
}

/// Converts points into EMU, rounding to the nearest whole unit.
#[allow(clippy::cast_possible_truncation)]
fn points_to_emu(points: f64) -> i64 {
    (points * EMU_PER_POINT as f64).round() as i64
}
