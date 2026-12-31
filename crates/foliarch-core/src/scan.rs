//! Pages that are pictures, with the text that was read in them.

use std::ops::Range;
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

/// How well the text of pictures was read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    /// Number of words that were read.
    pub words: usize,
    /// How many of them are probably wrong, from how likely each is right. This was measured
    /// on print; of handwriting, more words are wrong.
    pub expected_errors: f32,
}

impl Scan {
    /// How well the text was read, if some of it is only in pictures.
    pub fn reading(&self) -> Option<Reading> {
        let words = self.pages.iter().flat_map(|page| &page.lines);
        let words = words.flat_map(|line| &line.words);
        let doubts = words.map(|word| 1.0 - word.confidence);
        let (words, expected_errors) = doubts
            .filter(|doubt| *doubt > 0.0)
            .fold((0, 0.0), |(words, sum), doubt| (words + 1, sum + doubt));
        (words > 0).then_some(Reading {
            words,
            expected_errors,
        })
    }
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
    /// Number of lines at the start that are the header of the page, where that is known.
    pub header: usize,
    /// Number of lines at the end that are its footer.
    pub footer: usize,
    /// Tables, whose cells say which lines are theirs.
    pub tables: Vec<ScanTable>,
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
    /// How likely it is right, from 0 to 1. Of the words of print with 0.98, about 98 of 100
    /// are. Text that nobody had to read has 1, and no other text has.
    pub confidence: f32,
}

/// Rows and columns that were found on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanTable {
    /// Lines of the page that are in it.
    pub lines: Range<usize>,
    /// Number of rows.
    pub rows: usize,
    /// Number of columns.
    pub columns: usize,
    /// Cells with text, row by row.
    pub cells: Vec<ScanCell>,
}

/// A cell of a table on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanCell {
    /// Rows that it covers.
    pub rows: Range<usize>,
    /// Columns that it covers.
    pub columns: Range<usize>,
    /// Lines of the page that are its text.
    pub lines: Range<usize>,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn page(confidences: &[f32]) -> ScanPage {
        let word = |confidence: &f32| TextWord {
            text: "word".into(),
            span: [0.0, 1.0],
            confidence: *confidence,
        };
        let line = TextLine {
            start: [0.0; 2],
            length: 1.0,
            height: 1.0,
            angle: 0.0,
            words: confidences.iter().map(word).collect(),
            confidence: 1.0,
            gap: LineGap::Line,
        };
        ScanPage {
            size: [Twips::default(); 2],
            picture: PagePicture::File(Arc::from([]), Orientation::default()),
            lines: vec![line],
            header: 0,
            footer: 0,
            tables: Vec::new(),
            is_unread: false,
        }
    }

    #[test]
    fn only_words_from_pictures_can_be_wrong() {
        let scan = |pages| Scan {
            pages,
            ..Scan::default()
        };
        assert_eq!(scan(vec![page(&[1.0, 1.0])]).reading(), None);
        let reading = scan(vec![page(&[1.0, 0.75]), page(&[0.5])]).reading();
        let expected = Reading {
            words: 2,
            expected_errors: 0.75,
        };
        assert_eq!(reading, Some(expected));
    }
}
