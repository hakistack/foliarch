//! Pages that are pictures, with the text that was read in them.

use std::sync::Arc;

use crate::Twips;
use crate::word::Metadata;

/// A document whose pages are finished.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    /// Pages in order.
    pub pages: Vec<ScanPage>,
    /// Title, author and so on.
    pub metadata: Metadata,
    /// Whether the file has links, comments, forms, bookmarks or protection,
    /// which pages do not have.
    pub has_extras: bool,
}

/// One page.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanPage {
    /// Width and height.
    pub size: [Twips; 2],
    /// What it looks like.
    pub picture: PagePicture,
    /// Text in reading order.
    pub lines: Vec<TextLine>,
    /// Whether its text is only in its picture and nobody read it.
    pub is_unread: bool,
}

/// Where the picture of a page is.
#[derive(Clone, Debug, PartialEq)]
pub enum PagePicture {
    /// PNG, JPEG or GIF file, and how it has to be turned.
    File(Arc<[u8]>, Orientation),
    /// Page of a PDF file, counted from zero.
    Pdf {
        /// The whole file.
        file: Arc<[u8]>,
        /// Which page.
        index: usize,
        /// Whether the lines of the page are text there, too.
        has_text: bool,
    },
}

/// How a picture has to be turned and mirrored to be upright.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Orientation {
    /// Quarters of a turn, clockwise.
    pub quarters: u8,
    /// Whether left and right are exchanged before.
    pub is_mirrored: bool,
}

/// Text on one straight line. Lengths are in twips on a page, and in pixels
/// in a picture of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    /// Middle of the left edge, seen in the direction of reading.
    pub start: [f32; 2],
    /// Length from the left to the right edge.
    pub length: f32,
    /// Height of the letters with their ascenders and descenders.
    pub height: f32,
    /// Clockwise angle of the direction of reading, in degrees.
    pub angle: f32,
    /// Words in the order of reading.
    pub words: Vec<TextWord>,
    /// How sure the reader is, from 0 to 1.
    pub confidence: f32,
    /// What separates the line from the one before.
    pub gap: LineGap,
}

/// A word on a line.
#[derive(Clone, Debug, PartialEq)]
pub struct TextWord {
    /// Letters.
    pub text: String,
    /// Distances of its left and right edge from the start of the line.
    pub span: [f32; 2],
}

/// How a line follows the one before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineGap {
    /// In the same row, to its right.
    Row,
    /// Below it.
    #[default]
    Line,
    /// In another paragraph or column.
    Block,
}
