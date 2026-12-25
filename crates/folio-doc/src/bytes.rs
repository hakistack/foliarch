//! Numbers and tables in the streams. Nothing here trusts an offset.

use std::ops::Range;

pub(crate) fn u8_at(bytes: &[u8], at: usize) -> Option<u8> {
    bytes.get(at).copied()
}

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let value = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(value.try_into().ok()?))
}

pub(crate) fn i16_at(bytes: &[u8], at: usize) -> Option<i16> {
    u16_at(bytes, at).map(u16::cast_signed)
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let value = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(value.try_into().ok()?))
}

pub(crate) fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    u32_at(bytes, at).map(u32::cast_signed)
}

/// Text in UTF-16.
pub(crate) fn utf16(bytes: &[u8]) -> String {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes([b[0], b[1]]));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// A table that gives data to ranges of positions (`Plc` in MS-DOC 2.2.2):
/// one position more than there are entries, then the data of each entry.
#[derive(Clone, Copy, Default)]
pub(crate) struct Plc<'a> {
    bytes: &'a [u8],
    len: usize,
    size: usize,
}

impl<'a> Plc<'a> {
    /// A table whose entries have `size` bytes of data.
    pub fn new(bytes: &'a [u8], size: usize) -> Self {
        let len = bytes.len().saturating_sub(4) / (4 + size);
        Self { bytes, len, size }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Position `i`, of which there is one more than entries.
    pub fn position(&self, i: usize) -> Option<u32> {
        (i <= self.len).then(|| u32_at(self.bytes, i * 4))?
    }

    /// Data of entry `i`.
    pub fn data(&self, i: usize) -> Option<&'a [u8]> {
        let at = (self.len + 1) * 4 + i * self.size;
        self.bytes.get(at..at + self.size).filter(|_| i < self.len)
    }

    /// The range of every entry, empty where the table goes back. No position
    /// is in two ranges, so damaged tables cannot multiply the text.
    pub fn ranges(&self) -> Vec<Range<u32>> {
        let mut last = 0;
        let range = |i| {
            let start = self.position(i)?;
            let end = self.position(i + 1)?;
            if start < last || end < start {
                return Some(last..last);
            }
            last = end;
            Some(start..end)
        };
        (0..self.len).map_while(range).collect()
    }
}

/// Reads a table of strings (`STTB` in MS-DOC 2.2.4) as the bytes of each
/// string and whether they are UTF-16. The data that follows each string is
/// left out.
pub(crate) fn strings(bytes: &[u8]) -> Vec<(&[u8], bool)> {
    let is_wide = u16_at(bytes, 0) == Some(0xFFFF);
    let mut at = if is_wide { 2 } else { 0 };
    let count = u16_at(bytes, at).unwrap_or(0);
    let extra = usize::from(u16_at(bytes, at + 2).unwrap_or(0));
    at += 4;
    let mut out = Vec::new();
    for _ in 0..count {
        let (start, len) = match is_wide {
            true => (at + 2, u16_at(bytes, at).map(|len| usize::from(len) * 2)),
            false => (at + 1, u8_at(bytes, at).map(usize::from)),
        };
        let Some(text) = len.and_then(|len| bytes.get(start..start + len)) else {
            break;
        };
        out.push((text, is_wide));
        at = start + text.len() + extra;
    }
    out
}
