//! What can be put in the index.

use foliarch_core::scan::{LineGap, ScanPage, TextLine};

/// A document to be found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document<'a> {
    /// Name that the caller chooses. A document with the same one is replaced.
    pub id: &'a str,
    /// Names of fields and their text, such as `("title", "Lease")`.
    pub fields: Vec<(&'a str, &'a str)>,
    /// Pages in order. Those without words count, too.
    pub pages: Vec<Page<'a>>,
    /// Names and values for a [`Filter`](crate::Filter), such as `("kind", "pdf")`. A
    /// name can come more than once, as with a folder and those around it. Queries do
    /// not look for them.
    pub labels: Vec<(&'a str, &'a str)>,
    /// When the document was written, for a filter. Any count that grows with time will
    /// do, such as the seconds since 1970.
    pub time: Option<i64>,
    /// For an index [with vectors](crate::Index::with_vectors), one for each of the
    /// [passages](Self::passages). Without any, only the words are found.
    pub vectors: Vec<Vec<f32>>,
}

/// Text of a page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page<'a> {
    /// Words in the order of reading.
    pub words: Vec<Word<'a>>,
}

/// A word on a page, with its punctuation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Word<'a> {
    /// Letters.
    pub text: &'a str,
    /// Left, top, right and bottom edge, in any unit. The index keeps them to
    /// 1/32,768 of the largest number on the page, and whole numbers exactly if
    /// none is above 65,535. What is left of the page or above it is cut off.
    pub area: Option<[f32; 4]>,
    /// Whether the word goes on in the next one, as at the end of a line. The
    /// hyphen is not part of the text then.
    pub is_divided: bool,
}

/// Text without places, divided at white space.
impl<'a> From<&'a str> for Page<'a> {
    fn from(text: &'a str) -> Self {
        let words = text.split_whitespace().map(|text| Word {
            text,
            ..Default::default()
        });
        Self {
            words: words.collect(),
        }
    }
}

/// Text that was read in a picture, in the units of the page. Words divided at
/// the end of a line are joined.
impl<'a> From<&'a ScanPage> for Page<'a> {
    fn from(page: &'a ScanPage) -> Self {
        let mut words = Vec::new();
        for (index, line) in page.lines.iter().enumerate() {
            words.extend(line.words.iter().map(|word| Word {
                text: &word.text,
                area: Some(area(line, word.span)),
                is_divided: false,
            }));
            let next = page.lines.get(index + 1);
            if let Some(last) = words.last_mut()
                && !line.words.is_empty()
                && let Some(start) = last.text.strip_suffix(['-', '\u{ad}', '¬'])
                && start.ends_with(char::is_alphabetic)
                && let Some(next) = next.filter(|next| next.gap != LineGap::Row)
                && let Some(word) = next.words.first()
                && word.text.starts_with(char::is_lowercase)
            {
                last.text = start;
                last.is_divided = true;
            }
        }
        Self { words }
    }
}

/// The upright rectangle around a part of a line.
fn area(line: &TextLine, span: [f32; 2]) -> [f32; 4] {
    let (sin, cos) = line.angle.to_radians().sin_cos();
    let [x, y] = line.start;
    let half = line.height / 2.0;
    let mut area = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for along in span {
        for down in [-half, half] {
            let x = x + cos * along - sin * down;
            let y = y + sin * along + cos * down;
            area = [
                area[0].min(x),
                area[1].min(y),
                area[2].max(x),
                area[3].max(y),
            ];
        }
    }
    area
}
