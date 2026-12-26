//! The records that a workbook consists of, and the texts in them.

use foliarch_art::bytes::u16_at;

/// Number of records that hold the rest of the one before them.
const CONTINUE: u16 = 0x3C;

/// A record with those that continue it.
#[derive(Clone)]
pub(crate) struct Record<'a> {
    pub id: u16,
    pub data: &'a [u8],
    pub more: Vec<&'a [u8]>,
}

impl<'a> Record<'a> {
    pub fn reader(&self) -> Reader<'a, '_> {
        Reader {
            data: self.data,
            more: &self.more,
            at: 0,
        }
    }

    /// The text of a shape, and the parts after it, which continue the drawing
    /// (MS-XLS 2.4.329).
    pub fn shape_text(&self) -> (RichText, &[&'a [u8]]) {
        let word = |at| usize::from(u16_at(self.data, at).unwrap_or(0));
        let (count, size) = (word(10), word(12));
        let mut out = RichText::default();
        let mut parts = self.more.iter();
        while out.units.len() < count
            && let Some(part) = parts.next()
        {
            let is_wide = part.first().is_some_and(|flags| flags & 1 != 0);
            let bytes = part.get(1..).unwrap_or_default();
            let left = count - out.units.len();
            out.units.extend(match is_wide {
                true => {
                    let pairs = bytes.as_chunks().0.iter().take(left);
                    pairs.map(|pair| u16::from_le_bytes(*pair)).collect()
                }
                false => {
                    let single = bytes.iter().take(left);
                    single.map(|byte| u16::from(*byte)).collect::<Vec<_>>()
                }
            });
        }
        let mut fonts = Vec::new();
        while fonts.len() < size
            && let Some(part) = parts.next()
        {
            fonts.extend_from_slice(part);
        }
        for run in fonts.as_chunks::<8>().0.iter().take(size / 8) {
            let number = |at| u16::from_le_bytes([run[at], run[at + 1]]);
            out.runs.push([number(0), number(2)]);
        }
        (out, parts.as_slice())
    }

    /// The content with that of the records that continue it.
    pub fn joined(&self) -> Vec<u8> {
        let mut out = self.data.to_vec();
        self.more
            .iter()
            .for_each(|part| out.extend_from_slice(part));
        out
    }
}

/// The records of a stream from a position on. A record that is cut off ends
/// them.
#[derive(Clone)]
pub(crate) struct Records<'a> {
    stream: &'a [u8],
    at: usize,
}

impl<'a> Records<'a> {
    pub fn new(stream: &'a [u8], at: usize) -> Self {
        Self { stream, at }
    }

    /// Where the next record starts.
    pub fn position(&self) -> usize {
        self.at
    }

    /// Number of the next record.
    pub fn peek(&self) -> Option<u16> {
        u16_at(self.stream, self.at)
    }

    fn single(&mut self) -> Option<(u16, &'a [u8])> {
        let id = self.peek()?;
        let start = self.at.checked_add(4)?;
        let len = usize::from(u16_at(self.stream, self.at + 2)?);
        let data = self.stream.get(start..start + len)?;
        self.at = start + len;
        Some((id, data))
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = Record<'a>;

    fn next(&mut self) -> Option<Record<'a>> {
        let (id, data) = self.single()?;
        let mut more = Vec::new();
        while self.peek() == Some(CONTINUE)
            && let Some((_, part)) = self.single()
        {
            more.push(part);
        }
        Some(Record { id, data, more })
    }
}

/// Text with the fonts of its parts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RichText {
    pub units: Vec<u16>,
    /// Where a font starts, and its number.
    pub runs: Vec<[u16; 2]>,
}

/// Reads the content of a record across those that continue it.
pub(crate) struct Reader<'a, 'r> {
    data: &'a [u8],
    more: &'r [&'a [u8]],
    at: usize,
}

impl Reader<'_, '_> {
    /// Goes to the next part with content if this one ends here.
    fn advance(&mut self) -> bool {
        let mut is_new = false;
        while self.at >= self.data.len()
            && let Some((first, rest)) = self.more.split_first()
        {
            (self.data, self.more, self.at) = (first, rest, 0);
            is_new = true;
        }
        is_new
    }

    pub fn is_at_end(&mut self) -> bool {
        self.advance();
        self.at >= self.data.len()
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.advance();
        let value = *self.data.get(self.at)?;
        self.at += 1;
        Some(value)
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }

    pub fn u32(&mut self) -> Option<u32> {
        let [low, high] = [self.u16()?, self.u16()?];
        Some(u32::from(high) << 16 | u32::from(low))
    }

    pub fn skip(&mut self, mut count: usize) {
        while !self.is_at_end() && count > 0 {
            let step = count.min(self.data.len() - self.at);
            self.at += step;
            count -= step;
        }
    }

    /// The rest of the content.
    pub fn rest(&mut self) -> Vec<u8> {
        let mut out = self.data.get(self.at..).unwrap_or_default().to_vec();
        self.more
            .iter()
            .for_each(|part| out.extend_from_slice(part));
        (self.at, self.more) = (self.data.len(), &[]);
        out
    }

    /// Characters with one or two bytes each, or fewer if the content ends.
    /// Every part that continues a text says again how wide they are.
    pub fn characters(&mut self, count: usize, mut is_wide: bool) -> Vec<u16> {
        let mut out = Vec::new();
        while out.len() < count {
            if self.advance() {
                is_wide = self.u8().unwrap_or(0) & 1 != 0;
            }
            let unit = match is_wide {
                true => self.u16(),
                false => self.u8().map(u16::from),
            };
            let Some(unit) = unit else { break };
            out.push(unit);
        }
        out
    }

    /// Characters after a byte that says how wide they are.
    pub fn flagged(&mut self, count: usize) -> Option<String> {
        let is_wide = self.u8()? & 1 != 0;
        Some(String::from_utf16_lossy(&self.characters(count, is_wide)))
    }

    /// Text with up to 255 characters.
    pub fn short_text(&mut self) -> Option<String> {
        let count = self.u8()?;
        self.flagged(count.into())
    }

    pub fn text(&mut self) -> Option<String> {
        let count = self.u16()?;
        self.flagged(count.into())
    }

    /// Text with fonts. Notes about its pronunciation are left out.
    pub fn rich_text(&mut self) -> Option<RichText> {
        let count = self.u16()?;
        let flags = self.u8()?;
        let run_count = if flags & 8 != 0 { self.u16()? } else { 0 };
        let extra = if flags & 4 != 0 { self.u32()? } else { 0 };
        let units = self.characters(count.into(), flags & 1 != 0);
        let mut runs = Vec::new();
        for _ in 0..run_count {
            let (Some(start), Some(font)) = (self.u16(), self.u16()) else {
                break;
            };
            runs.push([start, font]);
        }
        self.skip(extra as usize);
        Some(RichText { units, runs })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_continue_with_another_width() {
        // Four characters, two of them in a record that continues the first.
        let record = Record {
            id: 0xFC,
            data: &[4, 0, 8, 1, 0, b'a', b'b'],
            more: vec![&[], &[1, 0xE7, 0, b'd', 0, 2, 0], &[7, 0, 9]],
        };
        let mut reader = record.reader();
        let text = reader.rich_text().unwrap();
        assert_eq!(String::from_utf16_lossy(&text.units), "abçd");
        assert_eq!(text.runs, [[2, 7]]);
        assert_eq!(reader.u8(), Some(9));
        assert!(reader.is_at_end());
    }

    #[test]
    fn a_record_that_is_cut_off_ends_the_stream() {
        let stream = [5, 0, 1, 0, 9, 0x3C, 0, 1, 0, 8, 6, 0, 9, 0, 1];
        let records: Vec<_> = Records::new(&stream, 0).collect();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].joined(), [9, 8]);
    }
}
