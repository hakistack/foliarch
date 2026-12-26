//! Links of cells to places outside the workbook.

use std::sync::Arc;

use foliarch_art::bytes::{u16_at, u32_at, utf16};
use foliarch_core::sheet::CellRange;
use foliarch_core::word::LinkTarget;

use crate::condition::areas;

/// Identifiers of the ways to say where something is, as they are stored.
const URL: [u8; 4] = [0xE0, 0xC9, 0xEA, 0x79];
const FILE: [u8; 4] = [0x03, 0x03, 0x00, 0x00];

/// Reads numbers and texts one after the other.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(own)
    }

    fn count(&mut self) -> Option<usize> {
        usize::try_from(u32_at(self.take(4)?, 0)?).ok()
    }

    /// Text of UTF-16 that ends with a zero, after the number of its units.
    fn text(&mut self) -> Option<String> {
        let len = self.count()?.checked_mul(2)?;
        Some(until_zero(&utf16(self.take(len)?)))
    }
}

fn until_zero(text: &str) -> String {
    text.split('\0').next().unwrap_or_default().to_owned()
}

/// Reads a link and the cells that have it. Links inside the workbook have no
/// target in a PDF.
pub(crate) fn link(bytes: &[u8]) -> Option<(CellRange, Arc<LinkTarget>)> {
    let mut cursor = Cursor(bytes);
    let area = areas(cursor.take(8)?).next()?;
    // An identifier and a version.
    cursor.take(20)?;
    let flags = cursor.count()?;
    let has = |bit: usize| flags & bit != 0;
    if has(0x14) {
        cursor.text()?;
    }
    if has(0x80) {
        cursor.text()?;
    }
    let mut target = if has(0x100) {
        cursor.text()?
    } else if has(1) {
        let kind = cursor.take(16)?;
        if kind.starts_with(&URL) {
            let len = cursor.count()?;
            until_zero(&utf16(cursor.take(len)?))
        } else if kind.starts_with(&FILE) {
            file(&mut cursor)?
        } else {
            return None;
        }
    } else {
        return None;
    };
    if has(8)
        && let Some(place) = cursor.text()
    {
        target = format!("{target}#{place}");
    }
    let target = Some(target).filter(|target| !target.is_empty())?;
    Some((area, Arc::new(LinkTarget::Uri(target))))
}

/// The path of a file, whose long form follows a short one if it differs.
fn file(cursor: &mut Cursor) -> Option<String> {
    let levels = u16_at(cursor.take(2)?, 0)?;
    let len = cursor.count()?;
    let short = cursor.take(len)?;
    cursor.take(24)?;
    let long = match cursor.count()? {
        0 => None,
        _ => {
            let len = cursor.count()?;
            cursor.take(2)?;
            Some(utf16(cursor.take(len)?))
        }
    };
    let name = long.unwrap_or_else(|| short.iter().map(|byte| char::from(*byte)).collect());
    let name = until_zero(&name).replace('\\', "/");
    Some("../".repeat(usize::from(levels).min(64)) + &name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let mut out = (units.len() as u32).to_le_bytes().to_vec();
        out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        out
    }

    fn start(flags: u32) -> Vec<u8> {
        let mut out = vec![1, 0, 2, 0, 3, 0, 4, 0];
        out.extend([0; 16]);
        out.extend(2u32.to_le_bytes());
        out.extend(flags.to_le_bytes());
        out
    }

    #[test]
    fn links_lead_to_addresses_and_files() {
        let mut bytes = start(0x1F);
        bytes.extend(text("shown"));
        bytes.extend(URL);
        bytes.extend([0; 12]);
        let address = text("http://a.example/é");
        bytes.extend((address.len() as u32 - 4).to_le_bytes());
        bytes.extend(&address[4..]);
        bytes.extend(text("part"));
        let (area, target) = link(&bytes).unwrap();
        assert_eq!((area.top, area.bottom, area.left, area.right), (1, 2, 3, 4));
        assert_eq!(*target, LinkTarget::Uri("http://a.example/é#part".into()));

        let mut bytes = start(1);
        bytes.extend(FILE);
        bytes.extend([0; 12]);
        bytes.extend([2, 0, 7, 0, 0, 0]);
        bytes.extend(b"d\\b.xls"[..7].iter());
        bytes.extend([0; 24]);
        bytes.extend([0; 4]);
        let (_, target) = link(&bytes).unwrap();
        assert_eq!(*target, LinkTarget::Uri("../../d/b.xls".into()));
    }

    #[test]
    fn links_inside_the_workbook_and_damaged_ones_have_no_target() {
        let mut bytes = start(8);
        bytes.extend(text("Sheet2!A1"));
        assert_eq!(link(&bytes), None);
        for len in 0..bytes.len() {
            assert_eq!(link(&bytes[..len]), None);
        }
    }
}
