//! The streams of a document, its text and where the formatting of the text is.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::ops::Range;

use foliarch_core::{Error, Limits, Result};

use crate::bytes::{Plc, u8_at, u16_at, u32_at};
use crate::sprm::{short_code, sprms};

/// First bytes of a document of Word 97 or later.
const WORD_97: u16 = 0xA5EC;
/// Flags in the header of the main stream.
const IS_ENCRYPTED: u16 = 0x0100;
const USES_TABLE_1: u16 = 0x0200;
/// Size of the pages with formatting.
const PAGE: usize = 512;
/// Paragraph formatting that is in the data stream because it is too long.
const HUGE_PARAGRAPH: [u16; 2] = [0x6645, 0x6646];

/// Structures of the table stream, by their place in the header of the main
/// stream (`FibRgFcLcb97` in MS-DOC 2.5.6).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Part {
    Styles = 1,
    FootnoteReferences = 2,
    FootnoteTexts = 3,
    Sections = 6,
    Headers = 11,
    CharacterPages = 12,
    ParagraphPages = 13,
    Fonts = 15,
    BodyFields = 16,
    HeaderFields = 17,
    FootnoteFields = 18,
    BookmarkNames = 21,
    BookmarkStarts = 22,
    Settings = 31,
    Pieces = 33,
    Shapes = 40,
    HeaderShapes = 41,
    EndnoteReferences = 46,
    EndnoteTexts = 47,
    EndnoteFields = 48,
    Drawings = 50,
    ChangeAuthors = 51,
    Boxes = 56,
    BoxFields = 57,
    HeaderBoxes = 58,
    HeaderBoxFields = 59,
    Lists = 73,
    ListInstances = 74,
}

/// Positions of each kind of text. They follow each other.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stories {
    pub body: Range<u32>,
    pub footnotes: Range<u32>,
    pub headers: Range<u32>,
    pub endnotes: Range<u32>,
    pub boxes: Range<u32>,
    pub header_boxes: Range<u32>,
}

/// Text that is stored in one place.
struct Piece {
    start: u32,
    end: u32,
    /// Where it is in the main stream.
    offset: u32,
    /// Bytes of each character.
    width: u32,
    /// Formatting that applies on top of what the text has.
    extra: Extra,
}

/// Formatting of a whole piece.
#[derive(Clone, Copy)]
enum Extra {
    None,
    /// A modifier with an operand of one byte.
    Short([u8; 3]),
    /// An entry of `DocFile::extras`.
    List(usize),
}

/// Formatting of the bytes from `start` to `end` of the main stream.
struct Span {
    start: u32,
    end: u32,
    /// Paragraph style.
    style: u16,
    /// Where its modifiers are in the main stream.
    list: Range<usize>,
}

/// Finds the style and the modifiers of a span in a page, given the number of
/// spans and that of this one.
type ReadSpan = fn(&[u8], usize, usize) -> (u16, Range<usize>);

/// Text with the same formatting.
#[derive(Clone, Copy)]
pub(crate) struct Stretch<'a> {
    /// First position after it.
    pub end: u32,
    /// Its modifiers, then those of the piece it is in.
    pub lists: [&'a [u8]; 2],
}

/// An open document.
pub(crate) struct DocFile {
    pub word: Vec<u8>,
    pub table: Vec<u8>,
    pub data: Vec<u8>,
    /// Metafiles that show embedded objects, after the description of their
    /// size, by the number of the object. Later versions put them into `data`.
    pub objects: HashMap<u32, [Vec<u8>; 2]>,
    /// Title, author and the like.
    pub summary: Vec<u8>,
    pub limits: Limits,
    pub stories: Stories,
    /// All text, one unit of UTF-16 for each position.
    pub text: Vec<u16>,
    parts: Vec<Range<usize>>,
    pieces: Vec<Piece>,
    extras: Vec<Range<usize>>,
    characters: Vec<Span>,
    paragraphs: Vec<Span>,
}

fn damaged(what: &str) -> Error {
    Error::invalid("WordDocument", what)
}

impl DocFile {
    pub fn open(bytes: &[u8], limits: &Limits) -> Result<Self> {
        if bytes.len() as u64 > limits.max_input_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_input_bytes",
                max: limits.max_input_bytes,
            });
        }
        let mut container = cfb::CompoundFile::open(Cursor::new(bytes))
            .map_err(|e| Error::invalid("container", e))?;
        let objects: Vec<String> = match container.is_storage("/ObjectPool") {
            true => container
                .read_storage("/ObjectPool")
                .map_err(|e| Error::invalid("ObjectPool", e))?
                .map(|entry| entry.name().to_owned())
                .collect(),
            false => Vec::new(),
        };
        let mut left = limits.max_expanded_bytes;
        let mut stream = |name: &str| -> Result<Option<Vec<u8>>> {
            if !container.is_stream(name) {
                return Ok(None);
            }
            let stream = container
                .open_stream(name)
                .map_err(|e| Error::invalid(name, e))?;
            let len = stream.len();
            left = left.checked_sub(len).ok_or(Error::LimitExceeded {
                limit: "max_expanded_bytes",
                max: limits.max_expanded_bytes,
            })?;
            let mut out = Vec::new();
            stream
                .take(len)
                .read_to_end(&mut out)
                .map_err(|e| Error::invalid(name, e))?;
            Ok(Some(out))
        };
        let word = stream("/WordDocument")?.ok_or_else(|| damaged("the stream is missing"))?;
        let magic = u16_at(&word, 0).unwrap_or(0);
        if magic != WORD_97 {
            return Err(damaged(&format!(
                "a version that is not supported ({magic:#06x})"
            )));
        }
        let flags = u16_at(&word, 10).unwrap_or(0);
        if flags & IS_ENCRYPTED != 0 {
            return Err(Error::Encrypted);
        }
        let name = match flags & USES_TABLE_1 {
            0 => "/0Table",
            _ => "/1Table",
        };
        let table = stream(name)?.ok_or_else(|| Error::invalid(name, "the stream is missing"))?;
        let data = stream("/Data")?.unwrap_or_default();
        let summary = stream("/\u{5}SummaryInformation")?.unwrap_or_default();
        let mut pictures = HashMap::new();
        for name in objects {
            let number = name.strip_prefix('_').and_then(|n| n.parse().ok());
            let size = stream(&format!("/ObjectPool/{name}/\u{3}PIC"))?;
            let metafile = stream(&format!("/ObjectPool/{name}/\u{3}META"))?;
            if let (Some(number), Some(size), Some(metafile)) = (number, size, metafile) {
                pictures.insert(number, [size, metafile]);
            }
        }
        let mut out = Self::new(word, table, data, summary, limits.clone())?;
        out.objects = pictures;
        Ok(out)
    }

    fn new(
        word: Vec<u8>,
        table: Vec<u8>,
        data: Vec<u8>,
        summary: Vec<u8>,
        limits: Limits,
    ) -> Result<Self> {
        // Three lists follow the fixed header, each after its length.
        let count = |at| u16_at(&word, at).map(usize::from);
        let short = || damaged("the header is incomplete");
        let longs = 34 + 2 * count(32).ok_or_else(short)?;
        let pairs = longs + 2 + 4 * count(longs).ok_or_else(short)?;
        let lengths = longs + 2;
        let part = |i: usize| {
            let at = pairs + 2 + 8 * i;
            let start = u32_at(&word, at).unwrap_or(0) as usize;
            let len = u32_at(&word, at + 4).unwrap_or(0) as usize;
            let end = start.saturating_add(len).min(table.len());
            start.min(end)..end
        };
        let parts: Vec<_> = (0..count(pairs).ok_or_else(short)?).map(part).collect();

        let mut out = Self {
            stories: Stories::default(),
            text: Vec::new(),
            pieces: Vec::new(),
            extras: Vec::new(),
            characters: Vec::new(),
            paragraphs: Vec::new(),
            word,
            table,
            data,
            objects: HashMap::new(),
            summary,
            limits,
            parts,
        };
        out.read_pieces()?;

        let total = out.text.len() as u32;
        let mut next = 0u32;
        let mut story = |i: usize| {
            let len = u32_at(&out.word, lengths + 4 * i).unwrap_or(0);
            let start = next;
            // Lengths are signed; a negative one is damage.
            next = match i32::try_from(len) {
                Ok(_) => next.saturating_add(len).min(total),
                Err(_) => next,
            };
            start..next
        };
        let [
            body,
            footnotes,
            headers,
            _macros,
            _comments,
            endnotes,
            boxes,
            header_boxes,
        ] = [3, 4, 5, 6, 7, 8, 9, 10].map(&mut story);
        out.stories = Stories {
            body,
            footnotes,
            headers,
            endnotes,
            boxes,
            header_boxes,
        };
        out.characters = out.spans(Part::CharacterPages, character_span);
        out.paragraphs = out.spans(Part::ParagraphPages, paragraph_span);
        Ok(out)
    }

    /// A structure of the table stream; empty if the document has none.
    pub fn part(&self, part: Part) -> &[u8] {
        &self.table[self.offsets(part)]
    }

    /// Where a structure is in the table stream.
    pub fn offsets(&self, part: Part) -> Range<usize> {
        self.parts.get(part as usize).cloned().unwrap_or_default()
    }

    /// Reads the text and the list of its pieces (`Clx` in MS-DOC 2.9.38).
    fn read_pieces(&mut self) -> Result<()> {
        let range = self.offsets(Part::Pieces);
        let list = &self.table[range.clone()];
        let mut at = 0;
        // Formatting that pieces refer to comes first.
        while u8_at(list, at) == Some(1) {
            let len = usize::from(u16_at(list, at + 1).unwrap_or(0));
            let start = at + 3;
            let end = (start + len).min(list.len());
            self.extras
                .push(range.start + start.min(end)..range.start + end);
            at = start + len;
        }
        let pieces = match (u8_at(list, at), u32_at(list, at + 1)) {
            (Some(2), Some(len)) => {
                let rest = &list[at + 5..];
                Plc::new(&rest[..rest.len().min(len as usize)], 8)
            }
            _ => return Err(damaged("the list of text pieces is damaged")),
        };
        // Pieces do not share text, so there is no more of it than bytes.
        let max = self.word.len();
        for (i, range) in pieces.ranges().into_iter().enumerate() {
            let Some(entry) = pieces.data(i).filter(|_| !range.is_empty()) else {
                continue;
            };
            // Gaps between pieces have no text.
            if range.end as usize > max {
                return Err(damaged("the document has less text than it declares"));
            }
            self.text.resize(range.start as usize, 0);
            let place = u32_at(entry, 2).unwrap_or(0);
            let is_narrow = place & 0x4000_0000 != 0;
            let place = place & 0x3FFF_FFFF;
            let (offset, width) = match is_narrow {
                true => (place / 2, 1),
                false => (place, 2),
            };
            let start = offset as usize;
            let len = range.len() * width as usize;
            let bytes = self.word.get(start..).unwrap_or_default();
            let bytes = &bytes[..bytes.len().min(len)];
            match is_narrow {
                true => self.text.extend(bytes.iter().map(|b| narrow(*b))),
                false => {
                    let units = bytes.as_chunks::<2>().0.iter();
                    let units = units.map(|b| u16::from_le_bytes([b[0], b[1]]));
                    self.text.extend(units);
                }
            }
            self.text.resize(range.end as usize, 0);
            let extra = u16_at(entry, 6).unwrap_or(0);
            let extra = match extra & 1 {
                1 => Extra::List(usize::from(extra >> 1)),
                _ => {
                    let [number, operand] = extra.to_le_bytes();
                    short_code(number >> 1).map_or(Extra::None, |code| {
                        let [low, high] = code.to_le_bytes();
                        Extra::Short([low, high, operand])
                    })
                }
            };
            self.pieces.push(Piece {
                start: range.start,
                end: range.end,
                offset,
                width,
                extra,
            });
        }
        Ok(())
    }

    /// Reads all pages with formatting of one kind. The spans ascend and do not
    /// overlap, so that a damaged list of pages cannot repeat them.
    fn spans(&self, part: Part, read: ReadSpan) -> Vec<Span> {
        let pages = Plc::new(self.part(part), 4);
        let mut out: Vec<Span> = Vec::new();
        for i in 0..pages.len() {
            let number = pages.data(i).and_then(|data| u32_at(data, 0));
            let offset = (number.unwrap_or(0) & 0x3F_FFFF) as usize * PAGE;
            let Some(page) = self.word.get(offset..offset + PAGE) else {
                continue;
            };
            let count = usize::from(page[PAGE - 1]);
            for i in 0..count {
                let (Some(start), Some(end)) = (u32_at(page, i * 4), u32_at(page, i * 4 + 4))
                else {
                    break;
                };
                if start >= end || out.last().is_some_and(|last| start < last.end) {
                    continue;
                }
                let (style, list) = read(page, count, i);
                let list = match list.end < PAGE {
                    true => offset + list.start..offset + list.end,
                    false => 0..0,
                };
                out.push(Span {
                    start,
                    end,
                    style,
                    list,
                });
            }
        }
        out
    }

    fn piece(&self, position: u32) -> Option<&Piece> {
        let after = self.pieces.partition_point(|piece| piece.start <= position);
        let piece = self.pieces.get(after.checked_sub(1)?)?;
        (position < piece.end).then_some(piece)
    }

    fn extra<'a>(&'a self, piece: &'a Piece) -> &'a [u8] {
        match &piece.extra {
            Extra::None => &[],
            Extra::Short(list) => list,
            Extra::List(i) => self
                .extras
                .get(*i)
                .map_or(&[], |range| &self.table[range.clone()]),
        }
    }

    /// Character formatting from a position on.
    pub fn characters(&self, position: u32) -> Stretch<'_> {
        let Some(piece) = self.piece(position) else {
            let next = self.pieces.partition_point(|piece| piece.start <= position);
            let next = self.pieces.get(next);
            return Stretch {
                end: next.map_or(u32::MAX, |piece| piece.start),
                lists: [&[]; 2],
            };
        };
        let offset = piece.offset + (position - piece.start) * piece.width;
        let after = self.characters.partition_point(|span| span.end <= offset);
        let (list, until) = match self.characters.get(after) {
            Some(span) if span.start <= offset => (&self.word[span.list.clone()], span.end),
            Some(span) => (&[][..], span.start),
            None => (&[][..], u32::MAX),
        };
        let len = (until - offset).div_ceil(piece.width);
        Stretch {
            end: position.saturating_add(len).min(piece.end),
            lists: [list, self.extra(piece)],
        }
    }

    /// Style and formatting of the paragraph whose mark is at a position.
    pub fn paragraph(&self, mark: u32) -> (u16, [&[u8]; 2]) {
        let Some(piece) = self.piece(mark) else {
            return (0, [&[]; 2]);
        };
        let offset = piece.offset + (mark - piece.start) * piece.width;
        let after = self.paragraphs.partition_point(|span| span.end <= offset);
        let span = self.paragraphs.get(after);
        let Some(span) = span.filter(|span| span.start <= offset) else {
            return (0, [&[], self.extra(piece)]);
        };
        let own = &self.word[span.list.clone()];
        let distant = sprms(own).find(|sprm| HUGE_PARAGRAPH.contains(&sprm.code));
        let distant = distant.and_then(|sprm| {
            let at = sprm.long() as usize;
            let len = usize::from(u16_at(&self.data, at)?);
            self.data.get(at + 2..at + 2 + len)
        });
        (span.style, [distant.unwrap_or(own), self.extra(piece)])
    }
}

/// Where a page has the character formatting of its span `i` (MS-DOC 2.9.33).
fn character_span(page: &[u8], count: usize, i: usize) -> (u16, Range<usize>) {
    let at = usize::from(u8_at(page, (count + 1) * 4 + i).unwrap_or(0)) * 2;
    let len = usize::from(u8_at(page, at).unwrap_or(0));
    match at {
        0 => (0, 0..0),
        _ => (0, at + 1..at + 1 + len),
    }
}

/// Style of span `i` and where a page has its formatting (MS-DOC 2.9.175).
fn paragraph_span(page: &[u8], count: usize, i: usize) -> (u16, Range<usize>) {
    let at = usize::from(u8_at(page, (count + 1) * 4 + i * 13).unwrap_or(0)) * 2;
    if at == 0 {
        return (0, 0..0);
    }
    // The length counts pairs of bytes; zero means that the next byte has it.
    let (start, len) = match u8_at(page, at).unwrap_or(0) {
        0 => (at + 2, 2 * usize::from(u8_at(page, at + 1).unwrap_or(0))),
        len => (at + 1, 2 * usize::from(len) - 1),
    };
    let style = u16_at(page, start).unwrap_or(0);
    (style, start + 2..start + len.max(2))
}

/// A character that is stored in one byte (MS-DOC 2.9.73).
fn narrow(byte: u8) -> u16 {
    const SPECIAL: [u16; 32] = [
        0x80, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
        0x0152, 0x8D, 0x8E, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
        0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x9E, 0x0178,
    ];
    match byte {
        0x80..=0x9F => SPECIAL[usize::from(byte - 0x80)],
        _ => byte.into(),
    }
}
