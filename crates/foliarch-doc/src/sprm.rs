//! Single property modifiers: lists of changes to formatting (MS-DOC 2.2.5).

use crate::bytes::{i16_at, u8_at, u16_at, u32_at};

/// Adds and removes tab stops.
pub(crate) const CHANGE_TABS: u16 = 0xC615;
/// Describes the cells of a row.
pub(crate) const DEFINE_TABLE: u16 = 0xD608;
/// The same in documents converted from Word 6.
const DEFINE_TABLE_10: u16 = 0xD606;

/// What a modifier changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Paragraph,
    Character,
    Picture,
    Section,
    Table,
}

/// One modifier.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sprm<'a> {
    pub code: u16,
    /// Operand, without the length that precedes one of variable size.
    pub operand: &'a [u8],
}

impl Sprm<'_> {
    pub fn target(&self) -> Option<Target> {
        Some(match self.code >> 10 & 7 {
            1 => Target::Paragraph,
            2 => Target::Character,
            3 => Target::Picture,
            4 => Target::Section,
            5 => Target::Table,
            _ => return None,
        })
    }

    pub fn byte(&self) -> u8 {
        u8_at(self.operand, 0).unwrap_or(0)
    }

    pub fn is_on(&self) -> bool {
        self.byte() != 0
    }

    pub fn word(&self) -> u16 {
        u16_at(self.operand, 0).unwrap_or(0)
    }

    pub fn short(&self) -> i32 {
        i16_at(self.operand, 0).unwrap_or(0).into()
    }

    pub fn long(&self) -> u32 {
        u32_at(self.operand, 0).unwrap_or(0)
    }
}

/// The modifiers of a list, up to the first damaged one.
pub(crate) fn sprms(mut list: &[u8]) -> impl Iterator<Item = Sprm<'_>> {
    std::iter::from_fn(move || {
        let code = u16_at(list, 0)?;
        let rest = &list[2..];
        // Where the operand starts, and its length.
        let (start, len) = match (code >> 13, code) {
            // The length includes one byte more than there is.
            (_, DEFINE_TABLE | DEFINE_TABLE_10) => {
                (2, usize::from(u16_at(rest, 0)?).checked_sub(1)?)
            }
            // Too long for one byte, so the counts of stops give the length.
            (_, CHANGE_TABS) if u8_at(rest, 0)? == 255 => {
                let removed = 4 * usize::from(u8_at(rest, 1)?);
                let added = 3 * usize::from(u8_at(rest, 2 + removed)?);
                (1, 2 + removed + added)
            }
            (0 | 1, _) => (0, 1),
            (2 | 4 | 5, _) => (0, 2),
            (3, _) => (0, 4),
            (7, _) => (0, 3),
            _ => (1, u8_at(rest, 0)?.into()),
        };
        let operand = rest.get(start..start + len)?;
        list = &rest[start + len..];
        Some(Sprm { code, operand })
    })
}

/// The modifier that a piece of text names by a short number (MS-DOC 2.9.215).
pub(crate) fn short_code(number: u8) -> Option<u16> {
    Some(match number {
        0x04 => 0x2602,
        0x05 => 0x2461,
        0x07 => 0x2405,
        0x08 => 0x2406,
        0x09 => 0x2407,
        0x0C => 0x260A,
        0x0E => 0x240C,
        0x18 => 0x2416,
        0x19 => 0x2417,
        0x1D => 0x261B,
        0x25 => 0x2423,
        0x2C => 0x242A,
        0x33 => 0x2431,
        0x35 => 0x2433,
        0x36 => 0x2434,
        0x37 => 0x2435,
        0x38 => 0x2436,
        0x39 => 0x2437,
        0x3A => 0x2438,
        0x41 => 0x0800,
        0x42 => 0x0801,
        0x43 => 0x0802,
        0x47 => 0x0806,
        0x4B => 0x080A,
        0x4D => 0x2A0C,
        0x4E => 0x0858,
        0x50 => 0x0811,
        0x51 => 0x0818,
        0x53 => 0x2A33,
        0x55 => 0x0835,
        0x56 => 0x0836,
        0x57 => 0x0837,
        0x58 => 0x0838,
        0x59 => 0x0839,
        0x5A => 0x083A,
        0x5B => 0x083B,
        0x5C => 0x083C,
        0x5E => 0x2A3E,
        0x62 => 0x2A42,
        0x68 => 0x2A48,
        0x73 => 0x2A53,
        0x74 => 0x0854,
        0x75 => 0x0855,
        0x76 => 0x0856,
        0x78 => 0x2640,
        _ => return None,
    })
}
