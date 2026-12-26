//! Fonts and styles.

use std::collections::HashMap;

use foliarch_core::Twips;
use foliarch_core::flow::FrameProps;
use foliarch_core::word::{
    FontClass, FontInfo, ParagraphProps, RunProps, Style, StyleKind, Styles, TableFormat,
    TableProps, TableRegion,
};

use crate::bytes::{strings, u8_at, u16_at, utf16};
use crate::format::{Context, ParagraphMarks, RunMarks, style_id};
use crate::sprm::sprms;
use crate::table;

/// Number of a style that does not exist.
const NO_STYLE: u16 = 0xFFF;
/// Modifiers with the formatting of a part of a table.
const REGIONS: [u16; 3] = [0xC666, 0xCA85, 0xD66A];

/// Reads the font table (`SttbfFfn` in MS-DOC 2.9.286) into the names by
/// number and what is known about each font.
pub(crate) fn fonts(bytes: &[u8]) -> (Vec<String>, HashMap<String, FontInfo>) {
    /// Bytes of an entry before its names.
    const HEADER: usize = 39;
    let mut names = Vec::new();
    let mut fonts = HashMap::new();
    for (entry, _) in strings(bytes) {
        let text = utf16(entry.get(HEADER..).unwrap_or_default());
        let name = text.split('\0').next().unwrap_or_default().to_owned();
        names.push(name.clone());
        let kind = u8_at(entry, 0).unwrap_or(0);
        let start = usize::from(u8_at(entry, 4).unwrap_or(0));
        let other: String = text
            .chars()
            .skip(start)
            .take_while(|c| *c != '\0')
            .collect();
        let info = FontInfo {
            alternative: (start > 0 && !other.is_empty()).then_some(other),
            class: match (kind >> 4 & 7, kind & 3) {
                (3, _) | (_, 1) => Some(FontClass::Mono),
                (1, _) => Some(FontClass::Serif),
                (2, _) => Some(FontClass::Sans),
                _ => None,
            },
            embedded: Vec::new(),
        };
        if !name.is_empty() {
            fonts.insert(name, info);
        }
    }
    (names, fonts)
}

/// The styles of a document, with the parts that the model has no place for.
#[derive(Default)]
pub(crate) struct StyleSheet {
    pub styles: Styles,
    /// Frames of paragraph styles by their number.
    pub frames: HashMap<u16, FrameProps>,
}

impl StyleSheet {
    /// Whether paragraphs of a style run from right to left.
    pub fn is_rtl(&self, style: u16) -> bool {
        let id = style_id(style);
        let chain = self.styles.chain(Some(&id), StyleKind::Paragraph);
        let own = chain.iter().rev().find_map(|style| style.paragraph.rtl);
        own.unwrap_or(false)
    }
}

/// Reads the style sheet (`STSH` in MS-DOC 2.9.271).
pub(crate) fn styles(bytes: &[u8], ctx: &mut Context) -> StyleSheet {
    let header_size = usize::from(u16_at(bytes, 0).unwrap_or(0));
    let header = bytes.get(2..2 + header_size).unwrap_or_default();
    let font = |at, ctx: &Context| u16_at(header, at).and_then(|number| ctx.font(number));
    let mut out = StyleSheet {
        styles: Styles {
            default_paragraph: ParagraphProps {
                widow_control: Some(true),
                ..Default::default()
            },
            default_run: RunProps {
                font: font(12, ctx)
                    .or_else(|| ctx.font(0))
                    .or_else(|| Some("Times New Roman".into())),
                font_east_asia: font(14, ctx),
                font_complex: font(18, ctx),
                size: Some(Twips(200)),
                size_complex: Some(Twips(200)),
                ..Default::default()
            },
            default_paragraph_style: Some(style_id(0)),
            ..Default::default()
        },
        frames: HashMap::new(),
    };
    let count = u16_at(header, 0).unwrap_or(0).min(NO_STYLE);
    let base_size = usize::from(u16_at(header, 2).unwrap_or(10)).max(10);
    let mut rest = bytes.get(2 + header_size..).unwrap_or_default();
    let mut entries = Vec::new();
    for _ in 0..count {
        let size = usize::from(u16_at(rest, 0).unwrap_or(0));
        let Some(entry) = rest.get(2..2 + size) else {
            break;
        };
        rest = &rest[2 + size..];
        entries.push(Some(entry));
    }
    for number in 0..entries.len() {
        // A style can turn off what its parent has, so that comes first.
        let mut waiting = Vec::new();
        let mut next = number;
        while let Some(entry) = entries.get_mut(next).and_then(Option::take) {
            waiting.push((next as u16, entry));
            next = usize::from(u16_at(entry, 2).unwrap_or(0) >> 4);
        }
        for (number, entry) in waiting.into_iter().rev() {
            let Some(style) = style(entry, base_size, number, &mut out, ctx) else {
                continue;
            };
            if style.is_normal_table() {
                out.styles.default_table_style = Some(style_id(number));
            }
            out.styles.by_id.insert(style_id(number), style);
        }
    }
    out
}

/// Reads one style (`STD` in MS-DOC 2.9.258).
fn style(
    entry: &[u8],
    base_size: usize,
    number: u16,
    sheet: &mut StyleSheet,
    ctx: &mut Context,
) -> Option<Style> {
    /// Number of Word's own style for tables, whatever its name.
    const NORMAL_TABLE: u16 = 105;
    let kind = u16_at(entry, 2)?;
    let parent = Some(kind >> 4).filter(|parent| *parent != NO_STYLE && *parent != number);
    let based_on = parent.map(style_id);
    let kind = match kind & 0xF {
        1 => StyleKind::Paragraph,
        2 => StyleKind::Character,
        3 => StyleKind::Table,
        // Lists.
        _ => return None,
    };
    let len = usize::from(u16_at(entry, base_size)?);
    let mut at = base_size + 2;
    let name = match u16_at(entry, 0)? & 0xFFF {
        NORMAL_TABLE => "Normal Table".into(),
        _ => utf16(entry.get(at..at + 2 * len)?),
    };
    at += 2 * len + 2;
    // Lists of modifiers, each after its length.
    let mut lists: [&[u8]; 3] = [&[]; 3];
    let count = usize::from(u16_at(entry, 4)? & 0xF);
    for list in lists.iter_mut().take(count) {
        let Some(size) = u16_at(entry, at).map(usize::from) else {
            break;
        };
        *list = entry.get(at + 2..at + 2 + size).unwrap_or_default();
        // The next one starts at an even place.
        at += 2 + size + size % 2;
    }
    // The number of the style comes before the formatting of paragraphs.
    let (table_list, paragraph_list, run_list) = match kind {
        StyleKind::Paragraph => (&[][..], lists[0], lists[1]),
        StyleKind::Character => (&[][..], &[][..], lists[0]),
        StyleKind::Table => (lists[0], lists[1], lists[2]),
    };
    let paragraph_list = paragraph_list.get(2..).unwrap_or_default();

    let mut out = Style {
        kind,
        name,
        based_on: based_on.clone(),
        paragraph: ParagraphProps::default(),
        run: RunProps::default(),
        table: TableProps::default(),
        regions: Vec::new(),
    };
    let mut marks = ParagraphMarks::default();
    ctx.paragraph(paragraph_list, &mut out.paragraph, &mut marks);
    let is_rtl = || parent.is_some_and(|parent| sheet.is_rtl(parent));
    if out.paragraph.rtl.unwrap_or_else(is_rtl) {
        marks.turn(&mut out.paragraph);
    }
    if marks.frame != FrameProps::default() {
        sheet.frames.insert(number, marks.frame);
    }
    let styles = &sheet.styles;
    let inherited = |_: &RunProps| {
        let mut all = RunProps::default();
        for style in styles.chain(based_on.as_deref(), kind) {
            all.overlay(&style.run);
        }
        all
    };
    ctx.run(run_list, &inherited, &mut out.run, &mut RunMarks::default());
    if kind == StyleKind::Table {
        let mut whole = TableFormat::default();
        table::style(table_list, &mut out.table, &mut whole.cell);
        if whole != TableFormat::default() {
            out.regions.push((TableRegion::Whole, whole));
        }
        regions([paragraph_list, run_list, table_list], &mut out, ctx);
    }
    Some(out)
}

/// Reads the formatting that a table style gives to parts of tables.
fn regions(lists: [&[u8]; 3], out: &mut Style, ctx: &mut Context) {
    let parts = lists
        .into_iter()
        .flat_map(sprms)
        .filter(|sprm| REGIONS.contains(&sprm.code));
    for sprm in parts {
        let Some(region) = u16_at(sprm.operand, 0).and_then(region) else {
            continue;
        };
        let list = sprm.operand.get(2..).unwrap_or_default();
        let at = match out.regions.iter().position(|(own, _)| *own == region) {
            Some(at) => at,
            None => {
                out.regions.push((region, TableFormat::default()));
                out.regions.len() - 1
            }
        };
        let format = &mut out.regions[at].1;
        ctx.paragraph(list, &mut format.paragraph, &mut ParagraphMarks::default());
        let inherited = |_: &RunProps| out.run.clone();
        ctx.run(list, &inherited, &mut format.run, &mut RunMarks::default());
        table::style(list, &mut TableProps::default(), &mut format.cell);
    }
}

/// A part of a table (`Cnfc` in MS-DOC 2.9.43).
fn region(bit: u16) -> Option<TableRegion> {
    Some(match bit {
        0x0001 => TableRegion::FirstRow,
        0x0002 => TableRegion::LastRow,
        0x0004 => TableRegion::FirstColumn,
        0x0008 => TableRegion::LastColumn,
        0x0010 => TableRegion::OddColumns,
        0x0020 => TableRegion::EvenColumns,
        0x0040 => TableRegion::OddRows,
        0x0080 => TableRegion::EvenRows,
        0x0100 => TableRegion::TopEnd,
        0x0200 => TableRegion::TopStart,
        0x0400 => TableRegion::BottomEnd,
        0x0800 => TableRegion::BottomStart,
        _ => return None,
    })
}
