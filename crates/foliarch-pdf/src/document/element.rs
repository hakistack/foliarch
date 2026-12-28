//! What a document consists of besides text.

use std::sync::Arc;

use foliarch_core::word::{Alignment, CellAlign, Rgb};

use super::chart::Chart;
use super::code::Code;
use super::figure::{Figure, Wrap};
use super::insert::{Sheet, Slide};
use super::table::{Cell, Table};
use super::text::Text;

/// A piece of a document. Every type here becomes one by `into()`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Element {
    /// A paragraph or heading.
    Text(Text),
    /// Content in a box.
    Panel(Panel),
    /// Content side by side.
    Row(Row),
    /// A table.
    Table(Box<Table>),
    /// A list.
    List(List),
    /// An image.
    Image(Image),
    /// A chart.
    Chart(Box<Chart>),
    /// A QR code or barcode.
    Code(Code),
    /// A horizontal line.
    Line(Line),
    /// A table of contents.
    Contents(Contents),
    /// Content that is drawn as one piece.
    Figure(Box<Figure>),
    /// Cells of a workbook.
    Sheet(Box<Sheet>),
    /// A slide of a presentation.
    Slide(Slide),
    /// Boxes side by side in as many lines as they need.
    Wrap(Wrap),
    /// More space between what is above and below, in points. It disappears
    /// where a page ends.
    Space(f32),
    /// Goes on at the top of the next page. It is only allowed directly in the
    /// document, and in panels there that have no look of their own.
    PageBreak,
    /// The same, but only if less than this height in points is left on the page.
    PageBreakUnless(f32),
}

macro_rules! elements {
    ($($name:ident)*) => {$(
        impl From<$name> for Element {
            fn from(own: $name) -> Self {
                Self::$name(own.into())
            }
        }

        elements!(@panel $name);
    )*};
    (@panel Panel) => {
        impl From<Panel> for Cell {
            fn from(own: Panel) -> Self {
                Self::new(own)
            }
        }
    };
    (@panel $name:ty) => {
        impl From<$name> for Panel {
            fn from(own: $name) -> Self {
                Self::new().with(own)
            }
        }

        impl From<$name> for Cell {
            fn from(own: $name) -> Self {
                Self::new(own)
            }
        }
    };
}

elements!(Text Panel Row Table List Image Chart Code Line Contents Figure Wrap Sheet Slide);

macro_rules! texts {
    ($($name:ty)*) => {$(
        impl From<$name> for Element {
            fn from(text: $name) -> Self {
                Self::Text(text.into())
            }
        }

        elements!(@panel $name);
    )*};
}

texts!(&str String &String);

/// Content one below the other, in a box that can have a background, a border
/// and space inside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panel {
    pub(crate) content: Vec<Element>,
    pub(crate) padding: Option<[f32; 2]>,
    pub(crate) background: Option<Rgb>,
    pub(crate) border: Option<(f32, Rgb)>,
    pub(crate) radius: Option<f32>,
    pub(crate) height: Option<f32>,
    pub(crate) align: Option<CellAlign>,
    pub(crate) gap: Option<f32>,
    pub(crate) whole: bool,
    pub(crate) width: Option<f32>,
    pub(crate) place: Option<Alignment>,
    pub(crate) ratio: Option<f32>,
    pub(crate) shadow: Option<Shadow>,
    pub(crate) rtl: Option<bool>,
}

/// Shadow of a [`Panel`], which has to have a background to hide the middle of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub(crate) offset: [f32; 2],
    pub(crate) blur: f32,
    pub(crate) color: Rgb,
    pub(crate) opacity: f32,
}

impl Default for Shadow {
    fn default() -> Self {
        Self::new()
    }
}

impl Shadow {
    /// A soft black shadow, a bit below the box.
    pub fn new() -> Self {
        Self {
            offset: [0.0, 2.0],
            blur: 8.0,
            color: Rgb(0, 0, 0),
            opacity: 0.25,
        }
    }

    /// Distance to the right and down in points.
    #[must_use]
    pub fn offset(mut self, right: f32, down: f32) -> Self {
        self.offset = [right, down];
        self
    }

    /// Distance in points over which its edge fades away. With 0 it is sharp.
    #[must_use]
    pub fn blur(mut self, points: f32) -> Self {
        self.blur = points;
        self
    }

    /// Colour, and how dark it is, from 0 to 1.
    #[must_use]
    pub fn color(mut self, color: Rgb, opacity: f32) -> Self {
        (self.color, self.opacity) = (color, opacity);
        self
    }
}

impl Panel {
    /// An empty box, which takes no space.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds content at the end.
    #[must_use]
    pub fn with(mut self, element: impl Into<Element>) -> Self {
        if self.content.is_empty() {
            // Most boxes, such as the cells of tables, have nothing else.
            self.content.reserve_exact(1);
        }
        self.content.push(element.into());
        self
    }

    /// Adds content at the end.
    #[must_use]
    pub fn with_all<T: Into<Element>>(mut self, elements: impl IntoIterator<Item = T>) -> Self {
        self.content.extend(elements.into_iter().map(Into::into));
        self
    }

    /// Space between the edges and the content in points: above and below, and
    /// at the sides.
    #[must_use]
    pub fn padding(mut self, vertical: f32, horizontal: f32) -> Self {
        self.padding = Some([vertical, horizontal]);
        self
    }

    /// Colour behind the content.
    #[must_use]
    pub fn background(mut self, color: Rgb) -> Self {
        self.background = Some(color);
        self
    }

    /// Line around it, with its width in points.
    #[must_use]
    pub fn border(mut self, width: f32, color: Rgb) -> Self {
        self.border = Some((width, color));
        self
    }

    /// Round corners with a radius in points.
    #[must_use]
    pub fn round(mut self, radius: f32) -> Self {
        self.radius = Some(radius);
        self
    }

    /// Least height in points. It gets higher with its content.
    #[must_use]
    pub fn height(mut self, points: f32) -> Self {
        self.height = Some(points);
        self
    }

    /// Width in points, instead of that of its place, which is also the most. In a cell
    /// or a part of a row, the box is inside of it.
    #[must_use]
    pub fn width(mut self, points: f32) -> Self {
        self.width = Some(points);
        self
    }

    /// Puts a box with a [`Panel::width`] in the middle of its place.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.place = Some(Alignment::Center);
        self
    }

    /// Puts a box with a [`Panel::width`] at the right of its place.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.place = Some(Alignment::End);
        self
    }

    /// Gives it a least height that follows from its width: with 1 it is a square, and
    /// with 2 it is half as high as wide.
    #[must_use]
    pub fn ratio(mut self, width_to_height: f32) -> Self {
        self.ratio = Some(width_to_height);
        self
    }

    /// Shadow behind it.
    #[must_use]
    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    /// Its text, rows, tables and lists start at the right, as in Arabic and Hebrew.
    #[must_use]
    pub fn right_to_left(mut self) -> Self {
        self.rtl = Some(true);
        self
    }

    /// They start at the left, in a document that is [`right_to_left`].
    ///
    /// [`right_to_left`]: super::Document::right_to_left
    #[must_use]
    pub fn left_to_right(mut self) -> Self {
        self.rtl = Some(false);
        self
    }

    /// Puts the content in the middle of the height that [`Panel::height`] or a
    /// higher neighbour in the same [`Row`] or row of a [`Table`] gives it.
    #[must_use]
    pub fn middle(mut self) -> Self {
        self.align = Some(CellAlign::Center);
        self
    }

    /// The same at the lower end.
    #[must_use]
    pub fn bottom(mut self) -> Self {
        self.align = Some(CellAlign::Bottom);
        self
    }

    /// Space between its elements in points, instead of that of the document.
    #[must_use]
    pub fn gap(mut self, points: f32) -> Self {
        self.gap = Some(points);
        self
    }

    /// Goes to the next page as a whole if it does not fit, unless it is
    /// higher than a page.
    #[must_use]
    pub fn keep_together(mut self) -> Self {
        self.whole = true;
        self
    }
}

/// Content behind or in front of that of every page, and as large as the page,
/// such as a watermark. What does not fit on the page is cut off.
///
/// ```
/// use foliarch_pdf::document::{Document, Layer, Panel, Rgb, Text};
///
/// let draft = Text::new("DRAFT").size(110.0).bold().color(Rgb(235, 235, 235));
/// let document = Document::new()
///     .behind(Layer::new(Panel::new().middle().with(draft.center())).turn(-50.0))
///     .with("The text of the page");
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub(crate) content: Panel,
    pub(crate) turn: f32,
}

impl Layer {
    /// A layer with this content. A [`Panel`] can put it in the middle or at the
    /// lower end of the page, and its background covers the whole page.
    pub fn new(content: impl Into<Panel>) -> Self {
        Self {
            content: content.into(),
            turn: 0.0,
        }
    }

    /// Turns it clockwise around the middle of the page, by an angle in degrees.
    #[must_use]
    pub fn turn(mut self, degrees: f32) -> Self {
        self.turn = degrees;
        self
    }
}

impl<T: Into<Panel>> From<T> for Layer {
    fn from(content: T) -> Self {
        Self::new(content)
    }
}

/// A width: a part of a [`Row`] or a column of a [`Table`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Track {
    /// In points.
    Fixed(f32),
    /// Share of what the fixed ones leave.
    Share(f32),
}

/// Content side by side.
///
/// ```
/// use foliarch_pdf::document::{Row, Text};
///
/// let row = Row::new().fill("Invoice 42").fixed(120.0, Text::new("Page 1").right());
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub(crate) parts: Vec<(Track, Panel)>,
    pub(crate) gap: f32,
    pub(crate) line: Option<(f32, Rgb)>,
    pub(crate) whole: bool,
}

impl Default for Row {
    fn default() -> Self {
        Self::new()
    }
}

impl Row {
    /// A row without parts.
    pub fn new() -> Self {
        Self {
            parts: Vec::new(),
            gap: 12.0,
            line: None,
            whole: false,
        }
    }

    /// Adds a part that takes the same share of the free width as others.
    #[must_use]
    pub fn fill(self, content: impl Into<Panel>) -> Self {
        self.share(1.0, content)
    }

    /// Adds a part that takes a share of the free width: with 2 it is twice as
    /// wide as one with 1.
    #[must_use]
    pub fn share(mut self, share: f32, content: impl Into<Panel>) -> Self {
        self.parts.push((Track::Share(share), content.into()));
        self
    }

    /// Adds a part of a width in points.
    #[must_use]
    pub fn fixed(mut self, points: f32, content: impl Into<Panel>) -> Self {
        self.parts.push((Track::Fixed(points), content.into()));
        self
    }

    /// Space between the parts in points, 12 by default.
    #[must_use]
    pub fn gap(mut self, points: f32) -> Self {
        self.gap = points;
        self
    }

    /// Vertical line in the middle of the space between the parts, with its width in
    /// points.
    #[must_use]
    pub fn line(mut self, width: f32, color: Rgb) -> Self {
        self.line = Some((width, color));
        self
    }

    /// Goes to the next page as a whole if it does not fit, unless it is
    /// higher than a page.
    #[must_use]
    pub fn keep_together(mut self) -> Self {
        self.whole = true;
        self
    }
}

/// A list. Items can contain anything, also other lists.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub(crate) items: Vec<Panel>,
    pub(crate) first: Option<u32>,
    pub(crate) gap: f32,
}

impl List {
    fn new(first: Option<u32>) -> Self {
        Self {
            items: Vec::new(),
            first,
            gap: 3.0,
        }
    }

    /// With a dot before each item.
    pub fn bullets() -> Self {
        Self::new(None)
    }

    /// With numbers from 1.
    pub fn numbers() -> Self {
        Self::numbers_from(1)
    }

    /// With numbers from another one.
    pub fn numbers_from(first: u32) -> Self {
        Self::new(Some(first))
    }

    /// Adds an item.
    #[must_use]
    pub fn item(mut self, content: impl Into<Panel>) -> Self {
        self.items.push(content.into());
        self
    }

    /// Adds items.
    #[must_use]
    pub fn items<T: Into<Panel>>(mut self, items: impl IntoIterator<Item = T>) -> Self {
        self.items.extend(items.into_iter().map(Into::into));
        self
    }

    /// Space between items in points, 3 by default.
    #[must_use]
    pub fn gap(mut self, points: f32) -> Self {
        self.gap = points;
        self
    }
}

/// An image: PNG, JPEG, GIF, WebP or SVG. It keeps its proportions and is never
/// larger than the place where it stands. Without a size it gets 96 pixels per
/// inch.
///
/// An SVG image stays sharp at every size. Its text becomes shapes, and it cannot open
/// other files.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub(crate) data: Arc<[u8]>,
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
    pub(crate) alignment: Option<Alignment>,
    pub(crate) description: Option<String>,
}

impl Image {
    /// The content of an image file. Clones share it, and so does the PDF.
    pub fn new(data: impl Into<Arc<[u8]>>) -> Self {
        Self {
            data: data.into(),
            width: None,
            height: None,
            alignment: None,
            description: None,
        }
    }

    /// What the image shows, for people who do not see it. [`Standards::accessible`] needs it.
    ///
    /// [`Standards::accessible`]: super::Standards::accessible
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Tells that the image is only decoration, which nobody misses who does not see it.
    #[must_use]
    pub fn decoration(self) -> Self {
        self.description("")
    }

    /// Width in points. With a height too, it is the largest one.
    #[must_use]
    pub fn width(mut self, points: f32) -> Self {
        self.width = Some(points);
        self
    }

    /// Height in points. With a width too, it is the largest one.
    #[must_use]
    pub fn height(mut self, points: f32) -> Self {
        self.height = Some(points);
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

/// A horizontal line across the place where it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub(crate) width: f32,
    pub(crate) color: Rgb,
}

impl Line {
    /// A line of a width in points.
    pub fn new(width: f32, color: Rgb) -> Self {
        Self { width, color }
    }
}

/// A table of contents: the headings of the document with their pages, which are
/// links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contents {
    pub(crate) levels: u8,
}

impl Default for Contents {
    fn default() -> Self {
        Self::new()
    }
}

impl Contents {
    /// Headings of the levels 1 to 3.
    pub fn new() -> Self {
        Self { levels: 3 }
    }

    /// Headings down to another level.
    #[must_use]
    pub fn levels(mut self, deepest: u8) -> Self {
        self.levels = deepest;
        self
    }
}
