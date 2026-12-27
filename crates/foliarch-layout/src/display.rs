//! The page description that output backends consume.
//!
//! Coordinates are in twips, with the origin at the top left of the page.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use foliarch_core::Twips;
use foliarch_core::drawing::{Fill, PathCommand, Picture, Stroke};
use foliarch_core::word::{LinkTarget, Rgb};

use crate::fonts::{FontId, FontSet};

/// A positioned glyph. Distances are fractions of the font size.
#[derive(Clone, Debug)]
pub struct Glyph {
    /// Glyph index in the font.
    pub id: u32,
    /// Bytes of [`GlyphRun::text`] that the glyph stands for.
    pub text: Range<usize>,
    /// Distance to the next glyph.
    pub advance: f32,
    /// Shift to the right.
    pub x_offset: f32,
    /// Shift upwards.
    pub y_offset: f32,
}

/// Glyphs on one baseline with the same font and colour, in visual order.
#[derive(Clone, Debug)]
pub struct GlyphRun {
    /// Font.
    pub font: FontId,
    /// Font size.
    pub size: f32,
    /// Colour.
    pub color: Rgb,
    /// Left edge.
    pub x: f32,
    /// Baseline.
    pub y: f32,
    /// Text of the paragraph that contains the run.
    pub text: Arc<str>,
    /// Glyphs.
    pub glyphs: Vec<Glyph>,
    /// Whether each glyph is turned counterclockwise by 90 degrees around the
    /// middle of a square of the font size, because the line is vertical.
    pub upright: bool,
    /// Width of the glyphs compared with their natural one. Distances in the
    /// glyphs already include it.
    pub stretch: f32,
    /// How the glyphs are drawn.
    pub mode: TextMode,
}

/// How glyphs are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextMode {
    /// Filled letters.
    #[default]
    Filled,
    /// White letters with a thin outline.
    Hollow,
    /// Decoration, such as a shadow, that does not count as text.
    Decoration,
    /// Letters that nobody sees, but that can be found and copied.
    Hidden,
}

/// Something drawn on a page.
#[derive(Clone, Debug)]
pub enum Item {
    /// Text.
    Text(GlyphRun),
    /// Filled rectangle, also used for lines.
    Rect(Area, Rgb),
    /// Outline scaled to an area.
    Path(Area, Box<Outline>),
    /// Image scaled to an area.
    Image(Area, Picture),
    /// Page of a PDF file, counted from zero, scaled to an area.
    PdfPage(Area, Arc<[u8]>, usize),
    /// Clickable area.
    Link(Area, Arc<LinkTarget>),
    /// Items that are turned, scaled or cut off together.
    Group(Group),
}

/// Items with coordinates of their own.
#[derive(Clone, Debug)]
pub struct Group {
    /// Maps a point: `x' = a x + c y + e` and `y' = b x + d y + f`.
    pub transform: [f32; 6],
    /// Outline, in the coordinates of the items, outside of which nothing
    /// shows.
    pub clip: Option<(Area, Arc<[PathCommand]>)>,
    /// From 0, invisible, to 1. Items that overlap do not show through each
    /// other.
    pub opacity: f32,
    /// Content in drawing order.
    pub items: Vec<Item>,
}

impl Group {
    /// Turns items clockwise by an angle in degrees around a point.
    pub(crate) fn turned(items: Vec<Item>, degrees: f32, [x, y]: [f32; 2]) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let transform = [
            cos,
            sin,
            -sin,
            cos,
            x - cos * x + sin * y,
            y - sin * x - cos * y,
        ];
        Self {
            transform,
            clip: None,
            opacity: 1.0,
            items,
        }
    }
}

/// A filled or stroked outline.
#[derive(Clone, Debug)]
pub struct Outline {
    /// Steps, in fractions of the area.
    pub path: Arc<[PathCommand]>,
    /// Interior.
    pub fill: Option<Fill>,
    /// Line around it.
    pub stroke: Option<Stroke>,
}

/// A rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl Item {
    pub(crate) fn translate(&mut self, dx: f32, dy: f32) {
        let (x, y) = match self {
            Item::Text(run) => (&mut run.x, &mut run.y),
            Item::Rect(area, _)
            | Item::Path(area, _)
            | Item::Image(area, _)
            | Item::PdfPage(area, ..)
            | Item::Link(area, _) => (&mut area.x, &mut area.y),
            Item::Group(Group { transform, .. }) => {
                let [_, _, _, _, x, y] = transform;
                (x, y)
            }
        };
        *x += dx;
        *y += dy;
    }
}

/// One page.
#[derive(Clone, Debug)]
pub struct Page {
    /// Width.
    pub width: Twips,
    /// Height.
    pub height: Twips,
    /// Number that the page shows, counted from one unless the document says so.
    pub number: u32,
    /// Content in drawing order.
    pub items: Vec<Item>,
}

/// A position in the document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Destination {
    /// Zero-based page.
    pub page: usize,
    /// Distance from the top of the page.
    pub y: f32,
}

/// A heading for navigation.
#[derive(Clone, Debug)]
pub struct Heading {
    /// Zero-based level.
    pub level: u8,
    /// Text.
    pub text: String,
    /// Position.
    pub target: Destination,
}

/// Takes the pages of a document one after the other, so that they are never in memory
/// together.
pub trait PageSink {
    /// Takes the next page with the fonts that it refers to and the places in the document that
    /// are known, which links can lead to.
    fn page(&mut self, page: Page, fonts: &FontSet, places: &HashMap<String, Destination>);
    /// Forgets all pages so far, because the document is laid out again.
    fn restart(&mut self);
}

/// A paginated document.
pub struct Layout<'l> {
    /// Pages in order, without those that a [`PageSink`] took.
    pub pages: Vec<Page>,
    /// Fonts the pages refer to.
    pub fonts: FontSet<'l>,
    /// Headings in order.
    pub headings: Vec<Heading>,
    /// Bookmark positions by name.
    pub bookmarks: HashMap<String, Destination>,
}
