//! Content that is drawn as one piece, and pieces side by side.

use foliarch_core::word::{Alignment, LineAlign};

use super::element::{Layer, Panel};

/// Content that is drawn as one piece. It can be turned, scaled, mirrored and moved,
/// and other content can be on top of it. A page never ends inside of it.
///
/// ```
/// use foliarch_pdf::document::{Figure, Image, Panel, Rgb, Text};
///
/// let paid = Text::new("PAID").size(40.0).bold().color(Rgb(200, 0, 0)).center();
/// let total = Figure::new(Panel::new().padding(20.0, 20.0).with("Total: $120.00"))
///     .in_front(foliarch_pdf::document::Layer::new(Panel::new().middle().with(paid)).turn(-15.0));
/// let side = Figure::new("Orders").turn(-90.0);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub(crate) content: Panel,
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
    pub(crate) turn: f32,
    pub(crate) scale: f32,
    pub(crate) is_mirrored: bool,
    pub(crate) shift: [f32; 2],
    pub(crate) fits: bool,
    /// Whether it is behind the content.
    pub(crate) layers: Vec<(bool, Layer)>,
    pub(crate) alignment: Option<Alignment>,
}

impl Figure {
    /// A figure with this content. It is as wide as the place where it stands, or as its
    /// text if it is turned.
    pub fn new(content: impl Into<Panel>) -> Self {
        Self {
            content: content.into(),
            width: None,
            height: None,
            turn: 0.0,
            scale: 1.0,
            is_mirrored: false,
            shift: [0.0; 2],
            fits: false,
            layers: Vec::new(),
            alignment: None,
        }
    }

    /// Width of the content in points, before it is turned and scaled.
    #[must_use]
    pub fn width(mut self, points: f32) -> Self {
        self.width = Some(points);
        self
    }

    /// Height of the content in points, before it is turned and scaled. What needs more
    /// is cut off, unless [`Figure::fit`] makes it smaller.
    #[must_use]
    pub fn height(mut self, points: f32) -> Self {
        self.height = Some(points);
        self
    }

    /// Turns it clockwise by an angle in degrees. What is around it makes room for it.
    #[must_use]
    pub fn turn(mut self, degrees: f32) -> Self {
        self.turn = degrees;
        self
    }

    /// Draws it larger or smaller: with 0.5 it is half as large.
    #[must_use]
    pub fn scale(mut self, factor: f32) -> Self {
        self.scale = factor;
        self
    }

    /// Exchanges its left and right side.
    #[must_use]
    pub fn mirror(mut self) -> Self {
        self.is_mirrored = true;
        self
    }

    /// Draws it this far to the right and down in points. Nothing makes room for it
    /// there.
    #[must_use]
    pub fn shift(mut self, right: f32, down: f32) -> Self {
        self.shift = [right, down];
        self
    }

    /// Makes it as much smaller as it needs to be for its place and [`Figure::height`].
    /// It never gets larger.
    #[must_use]
    pub fn fit(mut self) -> Self {
        self.fits = true;
        self
    }

    /// Adds content behind it, as large as the figure.
    #[must_use]
    pub fn behind(mut self, layer: impl Into<Layer>) -> Self {
        self.layers.push((true, layer.into()));
        self
    }

    /// Adds content in front of it, as large as the figure.
    #[must_use]
    pub fn in_front(mut self, layer: impl Into<Layer>) -> Self {
        self.layers.push((false, layer.into()));
        self
    }

    /// In the middle.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.alignment = Some(Alignment::Center);
        self
    }

    /// At the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.alignment = Some(Alignment::End);
        self
    }
}

/// Boxes side by side that go on in another line where one is full, such as tags. Each
/// is as wide as its text, or as its [`Panel::width`]. One with a row or table takes the
/// whole width unless it has one.
///
/// ```
/// use foliarch_pdf::document::{Panel, Rgb, Wrap};
///
/// let tag = |text: &str| Panel::new().padding(2.0, 6.0).background(Rgb(230, 240, 255)).with(text);
/// let tags = Wrap::new().gap(6.0, 6.0).items(["Paper", "Ink", "Pens"].map(tag));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Wrap {
    pub(crate) items: Vec<Panel>,
    /// Between the boxes of a line, and between the lines.
    pub(crate) gap: [f32; 2],
    pub(crate) alignment: Option<Alignment>,
    pub(crate) align: LineAlign,
}

impl Default for Wrap {
    fn default() -> Self {
        Self::new()
    }
}

impl Wrap {
    /// Without boxes.
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            gap: [6.0; 2],
            alignment: None,
            align: LineAlign::Top,
        }
    }

    /// Adds a box.
    #[must_use]
    pub fn item(mut self, content: impl Into<Panel>) -> Self {
        self.items.push(content.into());
        self
    }

    /// Adds boxes.
    #[must_use]
    pub fn items<T: Into<Panel>>(mut self, items: impl IntoIterator<Item = T>) -> Self {
        self.items.extend(items.into_iter().map(Into::into));
        self
    }

    /// Space in points between the boxes of a line and between the lines, 6 by default.
    #[must_use]
    pub fn gap(mut self, across: f32, down: f32) -> Self {
        self.gap = [across, down];
        self
    }

    /// Puts lower boxes in the middle of their line.
    #[must_use]
    pub fn middle(mut self) -> Self {
        self.align = LineAlign::Center;
        self
    }

    /// Puts lower boxes at the lower end of their line.
    #[must_use]
    pub fn bottom(mut self) -> Self {
        self.align = LineAlign::Bottom;
        self
    }

    /// Puts the lines in the middle.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.alignment = Some(Alignment::Center);
        self
    }

    /// Puts the lines at the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.alignment = Some(Alignment::End);
        self
    }
}
