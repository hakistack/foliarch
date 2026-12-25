//! Lists.

use std::collections::HashMap;

use oficrab_core::word::{
    Alignment, LabelSuffix, List, ListLevel, NumberFormat, ParagraphProps, RunProps,
};

use crate::bytes::{i32_at, u8_at, u16_at, u32_at};
use crate::format::{Context, ParagraphMarks, RunMarks};

/// Reads the lists by the number that paragraphs refer to: definitions
/// (`PlfLst` in MS-DOC 2.9.193) from `definitions` on, and the instances of them
/// (`PlfLfo` in 2.9.192) in `instances`.
pub(crate) fn lists(definitions: &[u8], instances: &[u8], ctx: &mut Context) -> HashMap<u32, List> {
    const DEFINITION: usize = 28;
    const INSTANCE: usize = 16;
    let count = usize::from(u16_at(definitions, 0).unwrap_or(0));
    // The levels of all lists follow the list of definitions.
    let mut at = 2 + count * DEFINITION;
    let mut known: HashMap<i32, List> = HashMap::new();
    for i in 0..count {
        let start = 2 + i * DEFINITION;
        let (Some(id), Some(flags)) = (i32_at(definitions, start), u8_at(definitions, start + 26))
        else {
            break;
        };
        let is_simple = flags & 1 != 0;
        let mut list = List {
            abstract_id: i as u32,
            ..Default::default()
        };
        for _ in 0..if is_simple { 1 } else { 9 } {
            let Some((level, size)) = level(definitions, at, ctx) else {
                break;
            };
            list.levels.push(level);
            at += size;
        }
        known.insert(id, list);
    }

    let mut out = HashMap::new();
    let count = u32_at(instances, 0).unwrap_or(0) as usize;
    let mut at = count.saturating_mul(INSTANCE).saturating_add(4);
    for i in 0..count {
        let start = 4 + i * INSTANCE;
        let (Some(id), Some(changes)) = (i32_at(instances, start), u8_at(instances, start + 12))
        else {
            break;
        };
        let mut list = known.get(&id).cloned();
        // Changes of levels follow a number that does not matter.
        at = at.saturating_add(4);
        for _ in 0..changes {
            let (Some(first), Some(flags)) = (u32_at(instances, at), u32_at(instances, at + 4))
            else {
                break;
            };
            at += 8;
            let index = (flags & 0xF) as usize;
            let mut replacement = None;
            if flags & 0x20 != 0
                && let Some((level, size)) = level(instances, at, ctx)
            {
                replacement = Some(level);
                at += size;
            }
            let own = list.as_mut().and_then(|list| {
                let level = list.levels.get_mut(index)?;
                Some((level, &mut list.restarts))
            });
            let Some((level, restarts)) = own else {
                continue;
            };
            if let Some(replacement) = replacement {
                *level = replacement;
            } else if flags & 0x10 != 0 {
                level.start = first;
            }
            if flags & 0x10 != 0 {
                restarts.push(index as u8);
            }
        }
        if let Some(list) = list {
            out.insert(i as u32 + 1, list);
        }
    }
    out
}

/// Reads the level at a place, and its size (`LVL` in MS-DOC 2.9.149).
fn level(bytes: &[u8], start: usize, ctx: &mut Context) -> Option<(ListLevel, usize)> {
    let mut at = start.checked_add(28)?;
    let header = bytes.get(start..at)?;
    let flags = header[5];
    let places = &header[6..15];
    let (run_size, paragraph_size) = (usize::from(header[24]), usize::from(header[25]));
    let paragraph_list = bytes.get(at..at + paragraph_size)?;
    at += paragraph_size;
    let run_list = bytes.get(at..at + run_size)?;
    at += run_size;
    let len = usize::from(u16_at(bytes, at)?);
    let units = bytes.get(at + 2..at + 2 + 2 * len)?;
    at += 2 + 2 * len;

    let mut text = Vec::new();
    for (i, unit) in units.as_chunks::<2>().0.iter().enumerate() {
        let unit = u16::from_le_bytes([unit[0], unit[1]]);
        // Places of numbers count from one.
        match unit {
            0..=8 if places.contains(&(i as u8).wrapping_add(1)) => {
                text.extend([u16::from(b'%'), u16::from(b'1') + unit]);
            }
            _ => text.push(unit),
        }
    }
    let mut out = ListLevel {
        start: u32_at(header, 0)?,
        format: number_format(header[4].into(), ctx),
        text: String::from_utf16_lossy(&text),
        suffix: match header[15] {
            1 => LabelSuffix::Space,
            2 => LabelSuffix::Nothing,
            _ => LabelSuffix::Tab,
        },
        alignment: match flags & 3 {
            1 => Alignment::Center,
            2 => Alignment::End,
            _ => Alignment::Start,
        },
        decimal: flags & 4 != 0,
        restart: (flags & 8 != 0).then(|| header[26].min(9)),
        paragraph: ParagraphProps::default(),
        run: RunProps::default(),
        picture: None,
    };
    let marks = &mut ParagraphMarks::default();
    ctx.paragraph(paragraph_list, &mut out.paragraph, marks);
    let inherited = |_: &RunProps| RunProps::default();
    ctx.run(run_list, &inherited, &mut out.run, &mut RunMarks::default());
    Some((out, at - start))
}

/// A format of numbers (`MSONFC` in MS-OSHARED 2.2.1.3).
pub(crate) fn number_format(number: u16, ctx: &mut Context) -> NumberFormat {
    match number {
        0 | 15 => NumberFormat::Decimal,
        1 => NumberFormat::UpperRoman,
        2 => NumberFormat::LowerRoman,
        3 => NumberFormat::UpperLetter,
        4 => NumberFormat::LowerLetter,
        5 => NumberFormat::Ordinal,
        6 => NumberFormat::CardinalText,
        7 => NumberFormat::OrdinalText,
        8 => NumberFormat::Hexadecimal,
        9 => NumberFormat::Chicago,
        10 | 17 | 36 | 44 => NumberFormat::IdeographDigit,
        11 => NumberFormat::JapaneseCounting,
        12 => NumberFormat::AiueoHalfWidth,
        13 => NumberFormat::IrohaHalfWidth,
        14 | 19 => NumberFormat::DecimalFullWidth,
        16 => NumberFormat::JapaneseLegal,
        18 | 28 => NumberFormat::DecimalInCircle,
        20 => NumberFormat::Aiueo,
        21 => NumberFormat::Iroha,
        22 => NumberFormat::DecimalZero,
        23 => NumberFormat::Bullet,
        24 => NumberFormat::KoreanSyllable,
        25 => NumberFormat::KoreanConsonant,
        26 => NumberFormat::DecimalWithStop,
        27 => NumberFormat::DecimalInParentheses,
        29 => NumberFormat::IdeographInCircle,
        30 => NumberFormat::Stem,
        31 => NumberFormat::Branch,
        32 => NumberFormat::StemAndBranch,
        33 | 35 | 37 | 39 => NumberFormat::ChineseCounting,
        34 => NumberFormat::TaiwaneseLegal,
        38 => NumberFormat::ChineseLegal,
        41 => NumberFormat::KoreanDigit,
        42 => NumberFormat::KoreanCounting,
        43 => NumberFormat::KoreanLegal,
        45 => NumberFormat::HebrewNumeral,
        46 => NumberFormat::ArabicLetter,
        47 => NumberFormat::HebrewLetter,
        48 => NumberFormat::ArabicAbjad,
        // The names in the standard are the wrong way round.
        49 => NumberFormat::HindiConsonant,
        50 => NumberFormat::HindiVowel,
        51 => NumberFormat::HindiDigit,
        53 => NumberFormat::ThaiLetter,
        54 => NumberFormat::ThaiDigit,
        57 => NumberFormat::DecimalInDash,
        58 => NumberFormat::LowerRussian,
        59 => NumberFormat::UpperRussian,
        255 => NumberFormat::None,
        _ => {
            let message = format!("number format {number} is written as decimal");
            ctx.approximated("doc.number-format", message);
            NumberFormat::Decimal
        }
    }
}
