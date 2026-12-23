//! Pictures, shapes and text boxes.

use std::sync::Arc;

use crate::Twips;
use crate::chart::Chart;
use crate::word::{Block, CellAlign, Rgb, RunProps};

/// An object in a document, either in a line of text or floating.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    /// What is drawn.
    pub content: DrawingContent,
    /// Width.
    pub width: Twips,
    /// Height.
    pub height: Twips,
    /// Turn around the centre in degrees, clockwise.
    pub rotation: f32,
    /// Alternative text.
    pub description: Option<String>,
    /// Position of a floating object; `None` places it in the line.
    pub placement: Option<Placement>,
}

/// What a [`Drawing`] shows.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawingContent {
    /// Raster image.
    Picture(Picture),
    /// Geometric shape, possibly with text.
    Shape(Shape),
    /// Several objects.
    Group(Vec<GroupItem>),
    /// Vector drawing, stretched to the size of the object.
    Canvas(Arc<Canvas>),
    /// Chart, laid out for the size of the object.
    Chart(Arc<Chart>),
}

/// An object inside a group.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupItem {
    /// Left edge, from that of the group.
    pub x: Twips,
    /// Top edge, from that of the group.
    pub y: Twips,
    /// The object, whose placement has no meaning.
    pub drawing: Drawing,
}

/// A raster image.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Encoded image file.
    pub data: Arc<[u8]>,
    /// Fractions of the image cut off at the left, top, right and bottom.
    pub crop: [f32; 4],
    /// Whether it is mirrored from left to right and from top to bottom.
    pub mirror: [bool; 2],
}

/// A vector drawing in units of its own, such as a metafile or a chart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Canvas {
    /// Width and height.
    pub size: [f32; 2],
    /// Content in drawing order.
    pub items: Vec<CanvasItem>,
}

/// Something on a [`Canvas`]. Positions count from the top left corner.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasItem {
    /// Filled or stroked outline.
    Path {
        /// Steps.
        path: Vec<PathCommand>,
        /// Interior.
        fill: Option<Fill>,
        /// Line around it, whose width is in units of the canvas.
        stroke: Option<Stroke>,
    },
    /// One line of text.
    Label(Label),
    /// Image, with its left edge, top edge, width and height.
    Picture([f32; 4], Picture),
    /// Items with coordinates of their own.
    Group {
        /// Maps a point: `x' = a x + c y + e` and `y' = b x + d y + f`.
        transform: [f32; 6],
        /// Outline, in the coordinates of the items, outside of which
        /// nothing shows.
        clip: Option<Vec<PathCommand>>,
        /// Content.
        items: Vec<CanvasItem>,
    },
}

/// One line of text on a [`Canvas`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Label {
    /// Text.
    pub text: String,
    /// Point on the baseline that `align` refers to.
    pub position: [f32; 2],
    /// Which part of the text is at the position.
    pub align: LabelAlign,
    /// Font size in units of the canvas.
    pub size: f32,
    /// Formatting; its font size is not used.
    pub props: RunProps,
    /// Width to stretch or squeeze the text to.
    pub width: Option<f32>,
}

/// Which part of a [`Label`] is at its position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LabelAlign {
    /// The left end.
    #[default]
    Start,
    /// The middle.
    Center,
    /// The right end.
    End,
}

/// How the interior of an outline is painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// Colours.
    pub paint: Paint,
    /// From 0, invisible, to 1.
    pub opacity: f32,
    /// Whether areas that the outline surrounds twice stay empty.
    pub even_odd: bool,
}

impl From<Rgb> for Fill {
    fn from(color: Rgb) -> Self {
        Self {
            paint: Paint::Solid(color),
            opacity: 1.0,
            even_odd: false,
        }
    }
}

impl Fill {
    /// One colour that stands for the fill, for text on top of it.
    pub fn color(&self) -> Option<Rgb> {
        match &self.paint {
            _ if self.opacity < 0.5 => None,
            Paint::Solid(color) => Some(*color),
            Paint::Gradient(gradient) => gradient.stops.first().map(|stop| stop.color),
            Paint::Picture(..) => None,
        }
    }
}

/// Colours of a [`Fill`].
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// One colour.
    Solid(Rgb),
    /// Several colours that run into each other.
    Gradient(Gradient),
    /// Image in tiles of this size, in units of the outline, or stretched
    /// over the outline.
    Picture(Picture, Option<[f32; 2]>),
}

/// Colours that run into each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// Colours in order of their positions.
    pub stops: Vec<GradientStop>,
    /// Direction.
    pub shape: GradientShape,
}

/// A colour of a [`Gradient`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// From 0 to 1.
    pub position: f32,
    /// Colour.
    pub color: Rgb,
    /// From 0, invisible, to 1.
    pub opacity: f32,
}

/// Direction of a [`Gradient`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientShape {
    /// Along a line at this angle in degrees, clockwise from left to right.
    Linear(f32),
    /// Outwards from a point, given in fractions of the outline's size.
    Radial([f32; 2]),
}

/// A geometric shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// Outline, in fractions of the width and height.
    pub path: Vec<PathCommand>,
    /// Interior.
    pub fill: Option<Fill>,
    /// Colour and line around it.
    pub stroke: Option<Stroke>,
    /// Text inside.
    pub text: Option<TextBox>,
}

/// One step of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    /// Starts a new contour.
    Move([f32; 2]),
    /// Straight line.
    Line([f32; 2]),
    /// Cubic Bézier curve with two control points and an end point.
    Curve([f32; 2], [f32; 2], [f32; 2]),
    /// Closes the contour.
    Close,
}

/// A line of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// Colour.
    pub color: Rgb,
    /// From 0, invisible, to 1.
    pub opacity: f32,
    /// Width in twips, or in units of the [`Canvas`] that holds the line.
    pub width: f32,
    /// Lengths of dashes and gaps in multiples of the width; none for a solid
    /// line.
    pub dash: &'static [f32],
}

impl Stroke {
    /// Short dashes.
    pub const DASHED: &'static [f32] = &[4.0, 3.0];

    /// A solid line.
    pub fn solid(color: Rgb, width: f32) -> Self {
        Self {
            color,
            opacity: 1.0,
            width,
            dash: &[],
        }
    }
}

/// Text inside a shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextBox {
    /// Content.
    pub blocks: Vec<Block>,
    /// Space between the edges and the text: left, top, right, bottom.
    pub insets: [Twips; 4],
    /// Vertical position of the text.
    pub align: CellAlign,
    /// Whether the shape gets as high as its text.
    pub fit_height: bool,
    /// Colour of text that sets none.
    pub color: Option<Rgb>,
}

/// Position of a floating object and its effect on the text around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Horizontal position.
    pub horizontal: (HorizontalAnchor, Offset),
    /// Vertical position.
    pub vertical: (VerticalAnchor, Offset),
    /// Width as a fraction of an anchor, which replaces the fixed one.
    pub relative_width: Option<(HorizontalAnchor, f32)>,
    /// Height as a fraction of an anchor, which replaces the fixed one.
    pub relative_height: Option<(VerticalAnchor, f32)>,
    /// How text flows around it.
    pub wrap: Wrap,
    /// Space between object and text: left, top, right, bottom.
    pub distance: [Twips; 4],
    /// Drawn behind the text instead of in front of it.
    pub behind_text: bool,
    /// Objects with higher values cover those with lower ones.
    pub order: i64,
}

/// What a horizontal position counts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HorizontalAnchor {
    /// The page.
    Page,
    /// The area between the page margins.
    Margin,
    /// The column that holds the anchor.
    Column,
    /// The left page margin.
    LeftMargin,
    /// The right page margin.
    RightMargin,
}

/// What a vertical position counts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VerticalAnchor {
    /// The page.
    Page,
    /// The area between the page margins.
    Margin,
    /// The paragraph that holds the anchor.
    Paragraph,
    /// The top page margin.
    TopMargin,
    /// The bottom page margin.
    BottomMargin,
}

/// Position relative to an anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Offset {
    /// Distance from the left or top edge.
    Fixed(Twips),
    /// At the left or top edge.
    Start,
    /// Centred.
    Center,
    /// At the right or bottom edge.
    End,
    /// Distance from the left or top edge as a fraction of the anchor.
    Fraction(f32),
}

/// How text flows around a floating object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// It does not; object and text overlap.
    #[default]
    None,
    /// Beside the object.
    Square,
    /// Above and below the object only.
    TopAndBottom,
}
