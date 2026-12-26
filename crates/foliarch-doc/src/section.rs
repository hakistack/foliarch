//! Sections.

use std::ops::Range;

use foliarch_core::Twips;
use foliarch_core::word::{
    BorderPages, CellAlign, GridCells, LineNumberRestart, LineNumbers, PageGeometry, Section,
    SectionStart, TextColumn, TextDirection,
};

use crate::bytes::{Plc, u16_at, u32_at};
use crate::file::{DocFile, Part};
use crate::format::{Context, border, old_border};
use crate::list::number_format;
use crate::settings::{DocumentSettings, NoteRule, Restart};
use crate::sprm::sprms;

/// A section without its content.
pub(crate) struct SectionPlan {
    /// First position after it.
    pub end: u32,
    pub model: Section,
    pub notes: [NoteRule; 2],
}

/// Reads the sections (`PlcfSed` in MS-DOC 2.8.26).
pub(crate) fn sections(
    file: &DocFile,
    settings: &DocumentSettings,
    ctx: &mut Context,
) -> Vec<SectionPlan> {
    let table = Plc::new(file.part(Part::Sections), 12);
    let mut plan = |i| {
        // A place outside of the stream stands for a section with defaults.
        let at = table.data(i).and_then(|data| u32_at(data, 2))? as usize;
        let len = usize::from(u16_at(&file.word, at).unwrap_or(0));
        let list = file.word.get(at + 2..at + 2 + len).unwrap_or_default();
        let mut plan = section(list, settings, ctx);
        plan.end = table.position(i + 1)?;
        Some(plan)
    };
    (0..table.len()).map_while(&mut plan).collect()
}

pub(crate) fn section(list: &[u8], settings: &DocumentSettings, ctx: &mut Context) -> SectionPlan {
    let mut notes = settings.notes;
    let mut out = Section {
        page: PageGeometry {
            left: Twips(1800),
            right: Twips(1800),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut count = 1;
    let mut gap = Twips(720);
    let mut is_even = true;
    let mut own: Vec<TextColumn> = Vec::new();
    let (mut restarts, mut start) = (false, 0);
    let mut numbers = LineNumbers {
        every: 0,
        start: 1,
        distance: Twips::ZERO,
        restart: LineNumberRestart::Page,
    };
    let (mut grid, mut pitch, mut space) = (0, 0, 0);
    for sprm in sprms(list) {
        let length = Twips(sprm.short());
        // Word's own limits: 0.1 to 22 inches.
        let size = Twips(i32::from(sprm.word()).clamp(144, 31680));
        let positive = Twips(i32::from(sprm.word()).min(31680));
        match sprm.code {
            0x3009 => {
                out.start = match sprm.byte() {
                    0 => SectionStart::Continuous,
                    3 => SectionStart::EvenPage,
                    4 => SectionStart::OddPage,
                    _ => SectionStart::NextPage,
                }
            }
            0x300A => out.title_page = sprm.is_on(),
            0xB01F => out.page.width = size,
            0xB020 => out.page.height = size,
            0xB021 => out.page.left = positive,
            0xB022 => out.page.right = positive,
            0x9023 => out.page.top = length,
            0x9024 => out.page.bottom = length,
            0xB025 => out.page.gutter = positive,
            0xB017 => out.page.header = positive,
            0xB018 => out.page.footer = positive,
            // Word allows 45 columns.
            0x500B => count = i32::from(sprm.word().min(44)) + 1,
            0x900C => gap = length.max(Twips::ZERO),
            0x3005 => is_even = sprm.is_on(),
            0xF203 | 0xF204 => {
                let i = usize::from(sprm.byte()).min(44);
                let value = Twips(u16_at(sprm.operand, 1).unwrap_or(0).into());
                if own.len() <= i {
                    let empty = TextColumn {
                        width: Twips::ZERO,
                        gap: Twips::ZERO,
                    };
                    own.resize(i + 1, empty);
                }
                match sprm.code {
                    0xF203 => own[i].width = value,
                    _ => own[i].gap = value,
                }
            }
            0x3019 => out.column_line = sprm.is_on(),
            0x300E => out.page_number_format = number_format(sprm.byte().into(), ctx),
            0x3011 => restarts = sprm.is_on(),
            0x501C => start = sprm.word().into(),
            0x7044 => start = sprm.long(),
            0x5015 => numbers.every = sprm.word().into(),
            0x501B => numbers.start = u32::from(sprm.word()) + 1,
            0x9016 => numbers.distance = length,
            0x3013 => {
                numbers.restart = match sprm.byte() {
                    1 => LineNumberRestart::Section,
                    2 => LineNumberRestart::Never,
                    _ => LineNumberRestart::Page,
                }
            }
            0x301A => {
                out.align = match sprm.byte() {
                    1 => CellAlign::Center,
                    3 => CellAlign::Bottom,
                    2 => {
                        ctx.approximated(
                            "doc.property",
                            "text that is spread over the height of the page is at its top",
                        );
                        CellAlign::Top
                    }
                    _ => CellAlign::Top,
                }
            }
            0x322A if sprm.is_on() => {
                out.page.right += std::mem::take(&mut out.page.gutter);
            }
            0x702B => out.borders.edges.top = old_border(sprm.operand),
            0x702C => out.borders.edges.start = old_border(sprm.operand),
            0x702D => out.borders.edges.bottom = old_border(sprm.operand),
            0x702E => out.borders.edges.end = old_border(sprm.operand),
            0xD234 => out.borders.edges.top = border(sprm.operand),
            0xD235 => out.borders.edges.start = border(sprm.operand),
            0xD236 => out.borders.edges.bottom = border(sprm.operand),
            0xD237 => out.borders.edges.end = border(sprm.operand),
            0x522F => {
                out.borders.from_page = sprm.word() >> 5 & 7 == 1;
                out.borders.pages = match sprm.word() & 7 {
                    1 => BorderPages::First,
                    2 => BorderPages::NotFirst,
                    _ => BorderPages::All,
                };
            }
            0x5032 => grid = sprm.word(),
            0x9031 => pitch = sprm.short(),
            0x7030 => space = sprm.long().cast_signed(),
            0x5033 => {
                out.direction = match sprm.word() {
                    1 => TextDirection::Upright,
                    5 => {
                        ctx.approximated(
                            "doc.vertical-text",
                            "pages with vertical lines start at the right instead of the left",
                        );
                        TextDirection::Upright
                    }
                    3 => {
                        ctx.approximated(
                            "doc.vertical-text",
                            "pages with lines from bottom to top are horizontal",
                        );
                        TextDirection::Horizontal
                    }
                    _ => TextDirection::Horizontal,
                }
            }
            0x303C => notes[0].restart = Restart::new(sprm.byte()),
            0x303E => notes[1].restart = Restart::new(sprm.byte()),
            0x503F => notes[0].start = u32::from(sprm.word()).max(1),
            0x5041 => notes[1].start = u32::from(sprm.word()).max(1),
            0x5040 => notes[0].format = number_format(sprm.word(), ctx),
            0x5042 => notes[1].format = number_format(sprm.word(), ctx),
            _ => {}
        }
    }
    let page = &mut out.page;
    if settings.gutter_at_top {
        page.top += std::mem::take(&mut page.gutter);
    }
    let available = match out.direction {
        TextDirection::Horizontal => page.width.0 - page.left.0 - page.gutter.0 - page.right.0,
        _ => page.height.0 - page.top.0.abs() - page.bottom.0.abs(),
    };
    own.truncate(count as usize);
    let own = (!is_even).then_some(own);
    let own = own.and_then(|own| TextColumn::filling(&own, available));
    out.columns = own.unwrap_or_else(|| TextColumn::equal(count, gap, available));
    out.page_number_start = restarts.then_some(start);
    out.line_numbers = (numbers.every > 0).then(|| {
        if numbers.distance <= Twips::ZERO {
            // LibreOffice's distance for "automatic".
            numbers.distance = Twips(283);
        }
        numbers
    });
    if matches!(grid, 1..=3) {
        out.grid_pitch = Some(Twips(pitch)).filter(|pitch| (1..=31680).contains(&pitch.0));
        // In 1/4096 of a point.
        let space = space / 4096 * 20 + space % 4096 * 20 / 4096;
        out.grid_cells = (grid != 2 && space != 0).then_some(GridCells {
            space: Twips(space.clamp(-1000, 31680)),
            snaps: grid == 3,
        });
    }
    SectionPlan {
        end: 0,
        model: out,
        notes,
    }
}

/// Where the headers and footers are: six of every section, after six
/// separators of notes (MS-DOC 2.3.5).
pub(crate) fn header_stories(file: &DocFile) -> Vec<Range<u32>> {
    let all = &file.stories.headers;
    let shifted = |range: Range<u32>| {
        let shift = |v: u32| all.start.saturating_add(v).min(all.end);
        shift(range.start)..shift(range.end)
    };
    let table = Plc::new(file.part(Part::Headers), 0);
    table.ranges().into_iter().map(shifted).collect()
}
