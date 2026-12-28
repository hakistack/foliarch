//! Formats that depend on the content of cells.

use std::sync::Arc;

use foliarch_art::bytes::{u8_at, u16_at, u32_at};
use foliarch_core::sheet::{CellRange, Comparison, Condition, FormatChange, Rule, Test};
use foliarch_core::word::{Color, RunProps};

use crate::formula::{Form, Links, Tokens};
use crate::record::{Reader, Record};
use crate::style::{Styles, fill, line, underline};

/// Size of the font in a format.
const FONT: usize = 118;

/// Reads areas that are stored as first and last row, then column.
pub(crate) fn areas(bytes: &[u8]) -> impl Iterator<Item = CellRange> {
    let areas = bytes.as_chunks::<8>().0.iter();
    areas.filter_map(|bytes| {
        let word = |at| u16_at(bytes, at).map(u32::from);
        let area = CellRange {
            top: word(0)?,
            bottom: word(2)?,
            left: word(4)?.min(255),
            right: word(6)?.min(255),
        };
        (area.top <= area.bottom && area.left <= area.right).then_some(area)
    })
}

/// The areas of the conditions that follow.
pub(crate) fn ranges(data: &[u8]) -> Option<Arc<[CellRange]>> {
    let count = usize::from(u16_at(data, 12)?);
    let ranges: Arc<[CellRange]> = areas(data.get(14..)?).take(count).collect();
    (!ranges.is_empty()).then_some(ranges)
}

/// Reads a condition.
pub(crate) fn condition(
    record: &Record,
    ranges: &Arc<[CellRange]>,
    styles: &Styles,
    links: &Links,
) -> Option<Condition> {
    let first = ranges.first()?;
    let origin = (first.top, first.left);
    let mut reader = record.reader();
    let (kind, comparison) = (reader.u8()?, reader.u8()?);
    let lengths = [reader.u16()?, reader.u16()?].map(usize::from);
    let change = change(&mut reader, styles)?;
    let formulas = reader.rest();
    let text = |start, len| {
        let tokens = Tokens::split(formulas.get(start..)?, len)?;
        links.text(tokens, origin, Form::Cell)
    };
    let one = text(0, lengths[0])?;
    let test = match (kind, comparison) {
        (1, 1 | 2) => {
            let other = text(lengths[0], lengths[1])?;
            Test::Between(comparison == 1, [one, other])
        }
        (1, _) => {
            let comparison = match comparison {
                3 => Comparison::Equal,
                4 => Comparison::NotEqual,
                5 => Comparison::Greater,
                6 => Comparison::Less,
                7 => Comparison::GreaterOrEqual,
                8 => Comparison::LessOrEqual,
                _ => return None,
            };
            Test::Compare(comparison, one)
        }
        (2, _) => Test::Formula(one),
        _ => return None,
    };
    Some(Condition {
        ranges: ranges.clone(),
        origin: Some([origin.0, origin.1]),
        // Only one condition of a cell counts.
        stops: true,
        rule: Rule::Format(test, change.into()),
    })
}

/// Reads what a condition changes. Everything has a flag that says if it stays
/// as it is.
fn change(reader: &mut Reader, styles: &Styles) -> Option<FormatChange> {
    let flags = reader.u32()?;
    let more = reader.u16()?;
    let has = |bit: u32| flags >> bit & 1 != 0;
    let mut take = |len: usize| -> Option<Vec<u8>> { (0..len).map(|_| reader.u8()).collect() };
    let mut out = FormatChange::default();
    if has(25) {
        out.number = Some(match more & 1 != 0 {
            true => {
                take(2)?;
                let count = u16_at(&take(2)?, 0)?;
                let width = 1 + usize::from(take(1)?[0] & 1);
                let bytes = take(usize::from(count) * width)?;
                match width {
                    1 => bytes
                        .iter()
                        .map(|byte| char::from(*byte))
                        .collect::<String>()
                        .into(),
                    _ => foliarch_art::bytes::utf16(&bytes).into(),
                }
            }
            false => styles.code(u16::from(take(2)?[1])),
        });
    }
    if has(26) {
        out.font = font(&take(FONT)?, styles)?;
    }
    if has(27) {
        // Alignment, which Excel does not let anybody choose.
        take(8)?;
    }
    if has(28) {
        let bytes = take(8)?;
        let (sides, rest) = (u32_at(&bytes, 0)?, u32_at(&bytes, 4)?);
        let side = |bit, kind: u32, color: u32| match has(bit) {
            true => None,
            false => line(kind & 15, styles.palette.color(color & 0x7F)),
        };
        out.borders = [
            side(10, sides, sides >> 16),
            side(12, sides >> 8, rest),
            side(11, sides >> 4, sides >> 23),
            side(13, sides >> 12, rest >> 7),
        ];
    }
    if has(29) {
        let bytes = take(4)?;
        let pattern = u32::from(u16_at(&bytes, 0)? >> 10);
        let colors = u32::from(u16_at(&bytes, 2)?);
        let color = |bit, color: u32| match has(bit) {
            true => None,
            false => styles.palette.color(color & 0x7F),
        };
        let (front, back) = (color(17, colors), color(18, colors >> 7));
        // The second colour is that of the whole cell, unless there is a
        // pattern.
        out.fill = match has(16) || pattern == 1 {
            true => back,
            false => fill(pattern, front, back),
        };
    }
    if has(30) {
        take(2)?;
    }
    Some(out)
}

fn font(bytes: &[u8], styles: &Styles) -> Option<RunProps> {
    let kept = u32_at(bytes, 88)?;
    let flags = u32_at(bytes, 68)?;
    let is_set = |bit: u32| (kept & bit == 0).then_some(flags & bit != 0);
    let changes = |at| u32_at(bytes, at) == Some(0);
    let bold = match changes(100) {
        true => Some(u16_at(bytes, 72)? >= 600),
        false => None,
    };
    let color = u32_at(bytes, 80).filter(|color| *color != u32::MAX);
    Some(RunProps {
        bold,
        bold_complex: bold,
        italic: is_set(2),
        italic_complex: is_set(2),
        strike: is_set(0x80),
        underline: match changes(96) {
            true => Some(underline(u8_at(bytes, 76)?)),
            false => None,
        },
        color: color
            .and_then(|color| styles.palette.color(color))
            .map(Color::Rgb),
        ..Default::default()
    })
}
