//! Pictures, shapes and text boxes.

use std::sync::Arc;

use crate::Twips;
use crate::word::{Block, CellAlign, Rgb};

/// An object in a document, either in a line of text or floating.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    /// What is drawn.
    pub content: DrawingContent,
    /// Width.
    pub width: Twips,
    /// Height.
    pub height: Twips,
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
}

/// A geometric shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// Outline, in fractions of the width and height.
    pub path: Vec<PathCommand>,
    /// Colour of the interior.
    pub fill: Option<Rgb>,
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
    /// Width.
    pub width: Twips,
    /// Whether the line is dashed.
    pub dashed: bool,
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
