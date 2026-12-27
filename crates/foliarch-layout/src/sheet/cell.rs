//! Places the text of cells.
//!
//! Alignment, overflow into empty cells, shortened numbers and shrinking
//! follow `ScOutputData::LayoutStringsImpl`, `GetOutputArea` and
//! `DrawRotated` in LibreOffice's `sc/source/ui/view/output2.cxx` (MPL-2.0).

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::drawing::PathCommand;
use foliarch_core::sheet::{
    Cell, CellFormat, CellValue, HorizontalAlign, Indent, VerticalPlace, Workbook,
};
use foliarch_core::word::{
    Alignment, BreakKind, Color, Inline, Run, RunProps, TabStops, TextDirection,
};
use foliarch_core::{Result, Twips};

use crate::display::{Area, Group, Item, is_tagged};
use crate::drawing::turned;
use crate::flow::Flow;
use crate::lines::{Line, LineFormat, break_lines};
use crate::shape::{FieldValues, Shaper, TextFlow};
use foliarch_calc::value_format::{
    Shown, is_general, is_text_format, show_number, show_text, show_truth,
};

use super::grid::{Grid, PIXEL};

/// Space between text and the edges of its cell in twips, if the cell has no
/// other.
pub(super) const MARGIN: i32 = 20;
/// Rotated text with line breaks makes rows at most this many times as high as
/// its font (`SC_ROT_BREAK_FACTOR`).
const MAX_TURNED: f32 = 6.0;
/// How often text that is still too wide shrinks again
/// (`SC_SHRINKAGAIN_MAX`).
const MAX_SHRINKS: usize = 7;
/// Length of the indent of a cell in spaces.
const INDENT: f32 = 3.0;
/// Hardly any letter is wider than this share of the size of its font.
const WIDEST: f32 = 1.2;
/// What numbers show that do not fit into their cell.
const TOO_WIDE: &str = "###";

/// The outline of a whole area.
pub(super) const SQUARE: [PathCommand; 5] = [
    PathCommand::Move([0.0, 0.0]),
    PathCommand::Line([1.0, 0.0]),
    PathCommand::Line([1.0, 1.0]),
    PathCommand::Line([0.0, 1.0]),
    PathCommand::Close,
];

/// Lines of text.
#[derive(Default)]
struct Text {
    lines: Vec<Line>,
    /// Width of the longest line, including spaces at its end.
    width: f32,
    height: f32,
}

impl Text {
    /// Everything to draw, from the top left corner of the text.
    fn items(self) -> Vec<Item> {
        let mut y = 0.0;
        let mut out = Vec::new();
        for line in self.lines {
            for mut item in line.items {
                item.translate(0.0, y);
                out.push(item);
            }
            y += line.height as f32;
        }
        out
    }
}

/// How text is laid out before it goes into its cell.
#[derive(Clone, Copy)]
struct Shape {
    /// Width at which lines end, if they do on their own.
    width: Option<f32>,
    align: Alignment,
    rtl: bool,
}

/// Lays out text for the cells of a workbook.
pub(super) struct Composer<'d, 'l> {
    pub flow: Flow<'d, 'l>,
    /// Widths of texts that cells share, by the address of the text and the
    /// format of the cell.
    pub widths: HashMap<(*const u8, usize), f32>,
    /// Name of the text in the structure, or zero.
    pub tag: u32,
}

impl<'d, 'l> Composer<'d, 'l> {
    pub fn new(flow: Flow<'d, 'l>) -> Self {
        Self {
            flow,
            widths: HashMap::new(),
            tag: 0,
        }
    }
}

impl Composer<'_, '_> {
    /// Width of the widest digit in twips.
    pub fn digit_width(&mut self, font: &RunProps) -> Result<f64> {
        let mut widest = 0.0;
        for digit in ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
            widest = self.flow.text_line(digit, font)?.width.max(widest);
        }
        // As measured in Calc, a width just above the half, such as the 111.504
        // of Calibri at 11 points, rounds down.
        Ok(f64::from((widest - 0.025).round()).max(1.0))
    }

    fn text(&mut self, runs: &[(String, RunProps)], shape: Shape) -> Result<Text> {
        let content = |text: &str| {
            let mut out = Vec::new();
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    out.push(Inline::Break(BreakKind::Line));
                }
                for (i, part) in line.split('\t').enumerate() {
                    if i > 0 {
                        out.push(Inline::Tab);
                    }
                    if !part.is_empty() {
                        out.push(Inline::Text(part.to_owned()));
                    }
                }
            }
            out
        };
        let run = |(text, _): &(String, RunProps)| Run {
            content: content(text),
            ..Default::default()
        };
        let own: Vec<Run> = runs.iter().map(run).collect();
        let runs: Vec<_> = own
            .iter()
            .zip(runs)
            .map(|(run, (_, props))| (run, props.clone()))
            .collect();
        let flow = &mut self.flow;
        let mut shaper = Shaper::new(&mut flow.fonts, &mut flow.diagnostics, false, true);
        shaper.start_with(&runs);
        shaper.tag = self.tag;
        let mark = match runs.last() {
            Some((_, props)) => shaper.line_height(props)?,
            None => (0, 0),
        };
        for (run, props) in &runs {
            shaper.push(&run.content, props, None, FieldValues::default())?;
        }
        let tabs = TabStops::default();
        let shaped = shaper.finish(&TextFlow {
            rtl: shape.rtl,
            tabs: &tabs,
            break_words: false,
            hyphenation: None,
            upright: false,
            cells: None,
            hanging: false,
            spaced: [false; 2],
        })?;
        let mut format = LineFormat {
            rtl: shape.rtl,
            alignment: shape.align,
            ..LineFormat::single(&tabs, mark)
        };
        if let Some(width) = shape.width {
            format.column = width.max(1.0);
        } else {
            // Lines of different length align with each other.
            format.alignment = Alignment::Start;
            format.rtl = false;
        }
        let mut lines = break_lines(&shaped, &format, &[]);
        let mut width = match &lines[..] {
            [_] => shaped.atoms.iter().map(|atom| atom.width + atom.gap).sum(),
            lines => lines.iter().map(|line| line.extent).fold(0.0, f32::max),
        };
        if shape.width.is_none() && lines.len() > 1 && shape.align != Alignment::Start {
            width = width.ceil();
            format.column = width;
            format.alignment = shape.align;
            lines = break_lines(&shaped, &format, &[]);
        }
        let height = lines.iter().map(|line| line.height).sum::<i32>() as f32;
        Ok(Text {
            lines,
            width,
            height,
        })
    }

    /// Text without line breaks, for headings and measuring.
    pub fn simple(&mut self, text: &str, font: &RunProps) -> Result<(Vec<Item>, f32, f32)> {
        let shape = Shape {
            width: None,
            align: Alignment::Start,
            rtl: false,
        };
        let text = self.text(&[(text.to_owned(), font.clone())], shape)?;
        let (width, height) = (text.width, text.height);
        Ok((text.items(), width, height))
    }

    fn indent(&mut self, format: &CellFormat, book: &Workbook) -> Result<f32> {
        let steps = match format.indent {
            Indent::Length(length) => return Ok(length.0 as f32),
            Indent::Steps(0) => return Ok(0.0),
            Indent::Steps(steps) => steps,
        };
        let space = self.simple("\u{A0}", &book.default_font)?.1;
        Ok((steps as f32 * INDENT * space).round())
    }

    /// Height that a cell needs for its text, without margins.
    pub fn needed_height(
        &mut self,
        book: &Workbook,
        cell: &Cell,
        format: &CellFormat,
        width: i32,
        wraps: bool,
    ) -> Result<f32> {
        let indent = match format.horizontal {
            HorizontalAlign::Left => self.indent(format, book)?,
            _ => 0.0,
        };
        let is_upright = format.rotation.abs() == 90;
        let is_turned = format.rotation != 0 && format.horizontal != HorizontalAlign::Fill;
        let [left, _, right, _] = padding(format);
        let room = width as f32 - left - right - indent - 1.0;
        let (runs, _) = runs(book, cell, format);
        let runs = if format.stacked { stacked(&runs) } else { runs };
        let shape = Shape {
            width: (wraps && !is_turned && !format.stacked).then_some(room),
            align: Alignment::Start,
            rtl: false,
        };
        let text = self.text(&runs, shape)?;
        if !is_turned || format.stacked {
            // Calc uses fonts with a size of whole pixels, and lines of which
            // the parts above and below the baseline are whole pixels, too.
            let size = runs.first().and_then(|(_, props)| props.size);
            let size = size.unwrap_or_default().0.max(1) as f32 / 15.0;
            let share = size.round() / size;
            let pixels = |twips: i32| (twips as f32 / 15.0 * share).round();
            let lines = text.lines.iter();
            let lines = lines.map(|l| pixels(l.baseline) + pixels(l.height - l.baseline));
            return Ok(lines.sum::<f32>() * PIXEL);
        }
        if is_upright {
            // Lines that do not fit beside each other ask for nothing.
            let fits = !wraps || text.height <= room * 0.9;
            return Ok(if fits { text.width } else { 0.0 });
        }
        let (sin, cos) = (format.rotation as f32).to_radians().sin_cos();
        let height = text.height * cos.abs() + text.width * sin.abs();
        let size = format.font.size.unwrap_or_default().0 as f32;
        Ok(match wraps {
            true => height.min(size * MAX_TURNED),
            false => height,
        })
    }

    /// Characters in the longest line of a cell.
    pub fn length(book: &Workbook, cell: &Cell) -> usize {
        let text = plain_text(book, cell);
        let lines = text.split('\n').map(|line| line.chars().count());
        lines.max().unwrap_or(0)
    }

    /// The text in a cell if lines only end where the text says so.
    fn unbroken(&mut self, book: &Workbook, cell: &Cell) -> Result<Text> {
        let (runs, _) = runs(book, cell, &book.formats[cell.format]);
        let shape = Shape {
            width: None,
            align: Alignment::Start,
            rtl: false,
        };
        self.text(&runs, shape)
    }

    pub fn text_width(&mut self, book: &Workbook, cell: &Cell) -> Result<f32> {
        Ok(self.unbroken(book, cell)?.width)
    }

    /// Width of the longest line in pixels on a screen, where the size of fonts
    /// and the width of every letter are whole numbers.
    pub fn screen_width(&mut self, book: &Workbook, cell: &Cell) -> Result<f32> {
        let text = self.unbroken(book, cell)?;
        let glyphs = |item: &Item| match item {
            Item::Text(run) => {
                let size = (run.size / 15.0).round();
                let widths = run.glyphs.iter().map(|g| (g.advance * size).round());
                widths.sum()
            }
            _ => 0.0,
        };
        let lines = text.lines.iter();
        let widths = lines.map(|line| line.items.iter().map(glyphs).sum());
        Ok(widths.fold(0.0, f32::max))
    }

    /// Whether it is worth measuring if a text is wider than its room.
    pub fn may_exceed(&self, book: &Workbook, cell: &Cell, room: f32) -> bool {
        let size = book.formats[cell.format].font.size.unwrap_or_default().0;
        Self::length(book, cell) as f32 * size as f32 * WIDEST > room
    }

    /// How far text reaches to the right of its cell, for the used area.
    pub fn overflow(&mut self, grid: &Grid, row: u32, column: u32) -> Result<f32> {
        let Some(cell) = grid.cell(row, column).filter(|cell| cell.value.is_text()) else {
            return Ok(0.0);
        };
        let format = &grid.book.formats[cell.format];
        if format.wraps() || format.rotation != 0 || format.stacked {
            return Ok(0.0);
        }
        let share = match format.horizontal {
            HorizontalAlign::Center => 0.5,
            HorizontalAlign::Right if !grid.sheet.rtl => return Ok(0.0),
            HorizontalAlign::Left if grid.sheet.rtl => return Ok(0.0),
            HorizontalAlign::Fill | HorizontalAlign::CenterAcross => return Ok(0.0),
            _ => 1.0,
        };
        let room = grid.columns.size(column) as f32;
        let [left, _, right, _] = padding(format);
        let margins = left + right;
        let key = match &cell.value {
            CellValue::Text(text) => Some((text.as_ptr(), cell.format)),
            _ => None,
        };
        let width = match key.and_then(|key| self.widths.get(&key)) {
            Some(width) => *width,
            None => {
                let (runs, _) = runs(grid.book, cell, format);
                let size = |props: &RunProps| props.size.unwrap_or_default().0 as f32;
                let most: f32 = runs
                    .iter()
                    .map(|(text, props)| text.chars().count() as f32 * size(props) * WIDEST)
                    .sum();
                if most + margins <= room {
                    return Ok(0.0);
                }
                let shape = Shape {
                    width: None,
                    align: Alignment::Start,
                    rtl: false,
                };
                self.text(&runs, shape)?.width
            }
        };
        if let Some(key) = key {
            self.widths.insert(key, width);
        }
        let indent = self.indent(format, grid.book)?;
        Ok((width + indent + margins - room).max(0.0) * share)
    }

    /// Draws the text of a cell. `area` is the box of the cell, and nothing
    /// shows outside of `page`.
    pub fn draw(
        &mut self,
        grid: &Grid,
        [row, column]: [u32; 2],
        area: Area,
        page: Area,
    ) -> Result<Drawn> {
        let mut out = Drawn::default();
        let Some(cell) = grid.cell(row, column).filter(|cell| !cell.value.is_empty()) else {
            return Ok(out);
        };
        let book = grid.book;
        let shown = grid.format(row, column);
        let format: &CellFormat = &shown;
        if shown.look().is_some_and(|look| look.hides_value) {
            return Ok(out);
        }
        if grid.sheet.print.hides_zeros && cell.value == CellValue::Number(0.0) {
            return Ok(out);
        }
        let is_value = !cell.value.is_text();
        let is_repeated = format.horizontal == HorizontalAlign::Fill && !format.wrap;
        let wraps = format.wraps() && !is_value;
        let shrinks = format.shrink && !wraps && !is_repeated;
        let merge = grid.merge(row, column);
        let (mut runs, mut fill) = runs(book, cell, format);
        if let CellValue::Rich(_) = cell.value
            && let Some(font) = shown.look().and_then(|look| look.font.as_ref())
        {
            runs.iter_mut().for_each(|(_, props)| props.overlay(font));
        }
        let first = runs.iter().flat_map(|(text, _)| text.chars());
        let first = first.map(is_rtl_letter).next().unwrap_or(false);
        let mut shape = Shape {
            width: None,
            align: Alignment::Start,
            rtl: format.rtl.unwrap_or(first),
        };
        let horizontal = match format.horizontal {
            HorizontalAlign::General => match &cell.value {
                CellValue::Bool(_) | CellValue::Error(_) => HorizontalAlign::Center,
                CellValue::Number(_) if !is_text_format(&format.number) => HorizontalAlign::Right,
                _ if shape.rtl => HorizontalAlign::Right,
                _ => HorizontalAlign::Left,
            },
            HorizontalAlign::Fill | HorizontalAlign::Justify | HorizontalAlign::Distributed => {
                match shape.rtl {
                    true => HorizontalAlign::Right,
                    false => HorizontalAlign::Left,
                }
            }
            HorizontalAlign::CenterAcross => HorizontalAlign::Center,
            other => other,
        };
        shape.align = match (format.horizontal, horizontal) {
            (HorizontalAlign::Justify, _) if wraps => Alignment::Justify,
            (HorizontalAlign::Distributed, _) if wraps => Alignment::Distribute,
            (_, HorizontalAlign::Center) => Alignment::Center,
            // The start of text from right to left is at the right.
            (_, HorizontalAlign::Right) if !shape.rtl => Alignment::End,
            (_, HorizontalAlign::Left) if shape.rtl => Alignment::End,
            _ => Alignment::Start,
        };
        let indent = self.indent(format, book)?;
        let [mut left, above, mut right, below] = padding(format);
        match horizontal {
            HorizontalAlign::Left => left += indent,
            HorizontalAlign::Right => right += indent,
            _ => {}
        }

        // What the letters stand for if they are not those of the cell.
        let whole = |runs: &[(String, RunProps)]| {
            let texts = runs.iter().map(|(text, _)| text.as_str());
            Some(texts.collect::<String>())
        };
        if format.stacked && format.horizontal != HorizontalAlign::Fill {
            out.text = whole(&runs);
            let text = self.text(&stacked(&runs), shape)?;
            let x = area.x
                + match horizontal {
                    HorizontalAlign::Center => (area.width - text.width) / 2.0,
                    HorizontalAlign::Right => area.width - text.width - right,
                    _ => left,
                };
            let y = area.y + top(format, area.height, text.height);
            let is_cut = text.height + above + below > area.height && grid.is_fixed(row);
            let clip = if is_cut { meet(area, page) } else { page };
            out.add(text.items(), [x, y], is_cut.then_some(clip));
            return Ok(out);
        }
        if format.rotation != 0 && format.horizontal != HorizontalAlign::Fill {
            let item = self.turned(&runs, shape, format, horizontal, indent, wraps, area)?;
            out.items.push(clipped(vec![item], page));
            return Ok(out);
        }

        if wraps {
            shape.width = Some(area.width - left - right - 1.0);
        }
        let mut text = self.text(&runs, shape)?;
        let mut needed = text.width + left + right;
        let mut room = [area.x, area.x + area.width];
        let mut missing = needed - area.width;
        if shrinks && missing > 0.0 && text.width > 0.0 {
            let available = area.width - left - right;
            let mut scale = (available * 100.0 / text.width).floor() / 100.0;
            for _ in 0..=MAX_SHRINKS {
                if scale <= 0.0 {
                    break;
                }
                let smaller: Vec<_> = runs
                    .iter()
                    .map(|(text, props)| (text.clone(), scaled(props, scale)))
                    .collect();
                text = self.text(&smaller, shape)?;
                if text.width <= available {
                    break;
                }
                scale = (scale * 90.0).floor() / 100.0;
            }
            needed = text.width + left + right;
            missing = needed - area.width;
        }
        if is_value && missing > 0.0 && !shrinks {
            let available = area.width - left - right;
            let shorter = match &cell.value {
                CellValue::Number(value) if is_general(&format.number) => {
                    self.shortened(*value, &format.font, available)?
                }
                _ => None,
            };
            if shorter.is_none() {
                out.text = whole(&runs);
            }
            runs[0].0 = shorter.unwrap_or_else(|| TOO_WIDE.to_owned());
            fill = None;
            text = self.text(&runs, shape)?;
            missing = text.width + left + right - area.width;
        } else if missing > 0.0 && !(merge.is_some() || is_value || wraps || is_repeated || shrinks)
        {
            // Text goes on over empty cells.
            let missing = match horizontal {
                HorizontalAlign::Center => [(missing / 2.0).floor(), (missing / 2.0).ceil()],
                HorizontalAlign::Right => [missing, 0.0],
                _ => [0.0, missing],
            };
            for (side, mut missing) in missing.into_iter().enumerate() {
                // Whether the sheet goes on that way with higher numbers.
                let is_ahead = (side == 1) != grid.sheet.rtl;
                let mut next = column;
                while missing > 0.0 {
                    let neighbor = match is_ahead {
                        true => Some(next + 1).filter(|c| *c < foliarch_core::sheet::MAX_COLUMNS),
                        false => next.checked_sub(1),
                    };
                    let is_free = |c: &u32| grid.is_empty(row, *c) && grid.merge(row, *c).is_none();
                    let Some(free) = neighbor.filter(is_free) else {
                        break;
                    };
                    next = free;
                    let width = grid.columns.size(free) as f32;
                    missing -= width;
                    if side == 0 {
                        room[0] -= width;
                    } else {
                        room[1] += width;
                    }
                    if width > 0.0 {
                        out.covered.push(match is_ahead {
                            true => free - 1,
                            false => free,
                        });
                    }
                }
            }
        }
        if let Some((at, c)) = fill
            && missing < 0.0
        {
            // One character is repeated over the rest of the cell.
            let sample: String = std::iter::repeat_n(c, 20).collect();
            let width = self.simple(&sample, &runs[0].1)?.1 / 20.0;
            if width >= 1.0 && -missing > width {
                out.text = whole(&runs);
                let count = (-missing / width) as usize;
                let more: String = std::iter::repeat_n(c, count.min(1000)).collect();
                runs[0].0.insert_str(at, &more);
                text = self.text(&runs, shape)?;
            }
        }
        if is_repeated && missing < 0.0 && text.width > 0.0 {
            let count = ((area.width - left - right) / text.width) as usize;
            if count > 1 {
                out.text = whole(&runs);
                let once = runs.clone();
                for _ in 1..count.min(1000) {
                    runs.extend(once.iter().cloned());
                }
                text = self.text(&runs, shape)?;
            }
        }

        let x = match horizontal {
            _ if wraps => area.x + left,
            HorizontalAlign::Center => area.x + (area.width - text.width + left - right) / 2.0,
            HorizontalAlign::Right => area.x + area.width - text.width - right,
            _ => area.x + left,
        };
        let y = area.y + top(format, area.height, text.height);
        let mut clip = page;
        let mut is_cut = false;
        if !wraps && (x < room[0] || x + text.width > room[1]) {
            clip = meet(
                clip,
                Area {
                    x: room[0],
                    width: room[1] - room[0],
                    ..clip
                },
            );
            is_cut = true;
        }
        let is_high = text.height + above > area.height && grid.is_fixed(row);
        if is_high {
            clip = meet(
                clip,
                Area {
                    y: area.y,
                    height: area.height,
                    ..clip
                },
            );
            is_cut = true;
        }
        is_cut |= x < page.x
            || x + text.width.min(area.width) > page.x + page.width
            || y < page.y
            || y + text.height > page.y + page.height;
        is_cut |= x + text.width > page.x + page.width;
        out.add(text.items(), [x, y], is_cut.then_some(clip));
        Ok(out)
    }

    /// Text at an angle.
    #[expect(clippy::too_many_arguments, reason = "all describe one cell")]
    fn turned(
        &mut self,
        runs: &[(String, RunProps)],
        mut shape: Shape,
        format: &CellFormat,
        horizontal: HorizontalAlign,
        indent: f32,
        wraps: bool,
        area: Area,
    ) -> Result<Item> {
        let [mut left, above, right, below] = padding(format);
        if horizontal == HorizontalAlign::Left {
            left += indent;
        }
        let inner = Area {
            x: area.x + left,
            y: area.y + above,
            width: area.width - left - right,
            height: area.height - above - below,
        };
        if format.rotation.abs() == 90 {
            if wraps {
                shape.width = Some(inner.height - 1.0);
            }
            let text = self.text(runs, shape)?;
            let (width, height) = (text.height, text.width.min(1e6));
            let x = match horizontal {
                HorizontalAlign::Center => inner.x + (inner.width - width) / 2.0,
                HorizontalAlign::Right => inner.x + inner.width - width,
                _ => inner.x,
            };
            let height = if wraps { inner.height } else { height };
            let y = inner.y + share(format.vertical) * (inner.height - height);
            let direction = match format.rotation > 0 {
                true => TextDirection::Up,
                false => TextDirection::Down,
            };
            return Ok(turned(text.items(), direction, [x, y, width, height]));
        }

        let (sin, cos) = (format.rotation as f32).to_radians().sin_cos();
        let across = sin.abs();
        if wraps {
            shape.width = Some(inner.height / across);
        }
        let mut text = self.text(runs, shape)?;
        if wraps {
            // The ends of the lines need room for the height of the text.
            for _ in 0..5 {
                let height = inner.height - text.height * cos;
                let width = match height / across >= 60.0 {
                    true => height / across,
                    false => inner.height / 2.0 / across,
                };
                if shape.width.is_some_and(|old| width >= old) {
                    break;
                }
                shape.width = Some(width);
                text = self.text(runs, shape)?;
            }
        }
        let height = text.height * cos + text.width * across;
        // Text in a leaning cell keeps its lower end.
        let leans = format.leans;
        let width = match leans {
            true => text.height / across,
            false => text.width * cos + text.height * across,
        };
        let mut x = inner.x;
        if !wraps {
            x += match format.horizontal {
                HorizontalAlign::Right => inner.width - width,
                HorizontalAlign::Left => 0.0,
                _ => (inner.width - width) / 2.0,
            };
        }
        let up = share(format.vertical) * (inner.height - height);
        let mut y = inner.y + up;
        if leans {
            x += text.height * cos * cos / across;
            if sin < 0.0 {
                x -= area.height * cos / across;
            }
            let rest = match (format.vertical, sin > 0.0) {
                (VerticalPlace::Center, _) => (inner.height - height) / 2.0,
                (VerticalPlace::Top | VerticalPlace::Justify, true) => inner.height - height,
                (VerticalPlace::Bottom, false) => inner.height - height,
                _ => 0.0,
            };
            x += rest * cos / across;
        }
        if sin < 0.0 {
            x -= text.height * sin;
        } else {
            y += text.width * sin;
        }
        Ok(Item::Group(Group {
            transform: [cos, -sin, sin, cos, x, y],
            clip: None,
            opacity: 1.0,
            items: text.items(),
        }))
    }

    /// The number with as many decimals as fit. Large ones get an exponent if
    /// not even their integer part does.
    fn shortened(&mut self, value: f64, font: &RunProps, room: f32) -> Result<Option<String>> {
        let full = show_number("", value, false).text;
        let (mantissa, exponent) = match full.split_once('E') {
            Some((mantissa, exponent)) => (mantissa, Some(exponent)),
            None => (full.as_str(), None),
        };
        let decimals = mantissa.split_once('.').map_or(0, |(_, part)| part.len());
        for decimals in (0..decimals).rev() {
            let shown = match exponent {
                None => trimmed(&format!("{value:.decimals$}")),
                Some(exponent) => {
                    let Ok(number) = mantissa.parse::<f64>() else {
                        return Ok(None);
                    };
                    format!("{}E{exponent}", trimmed(&format!("{number:.decimals$}")))
                }
            };
            if self.simple(&shown, font)?.1 <= room {
                return Ok(Some(shown));
            }
        }
        if exponent.is_some() || value.abs() < 1e5 {
            return Ok(None);
        }
        for decimals in (0..10).rev() {
            let shown = format!("{value:.decimals$e}");
            let Some((mantissa, exponent)) = shown.split_once('e') else {
                break;
            };
            let shown = format!("{}E+{exponent:0>2}", trimmed(mantissa));
            if self.simple(&shown, font)?.1 <= room {
                return Ok(Some(shown));
            }
        }
        Ok(None)
    }
}

/// What the text of a cell adds to a page.
#[derive(Default)]
pub(super) struct Drawn {
    pub items: Vec<Item>,
    /// Columns whose right edge the text covers, so that no line shows there.
    pub covered: Vec<u32>,
    /// What is read instead of the letters.
    pub text: Option<String>,
}

impl Drawn {
    fn add(&mut self, mut items: Vec<Item>, [x, y]: [f32; 2], clip: Option<Area>) {
        for item in &mut items {
            item.translate(x, y);
        }
        let Some(clip) = clip else {
            self.items.append(&mut items);
            return;
        };
        if clip.width <= 0.0 || clip.height <= 0.0 {
            return;
        }
        if items.iter().any(is_tagged) {
            // It is read as a whole where a part of it shows.
            if items.iter().any(|item| shows(item, clip)) {
                self.items.push(clipped(items, clip));
            }
            return;
        }
        for item in &mut items {
            if let Item::Text(run) = item {
                shorten(run, clip);
            }
        }
        items.retain(|item| !matches!(item, Item::Text(run) if run.glyphs.is_empty()));
        if !items.is_empty() {
            self.items.push(clipped(items, clip));
        }
    }
}

/// Whether letters show between the left and right edge of an area.
fn shows(item: &Item, clip: Area) -> bool {
    match item {
        Item::Tagged(own) => own.items.iter().any(|item| shows(item, clip)),
        Item::Text(run) => {
            let width: f32 = run.glyphs.iter().map(|glyph| glyph.advance).sum();
            run.x < clip.x + clip.width && run.x + width * run.size > clip.x
        }
        _ => false,
    }
}

/// Removes glyphs that are outside of an area.
fn shorten(run: &mut crate::display::GlyphRun, clip: Area) {
    let (left, right) = (clip.x, clip.x + clip.width);
    let mut x = run.x;
    let mut start = None;
    let mut kept = Vec::new();
    for glyph in std::mem::take(&mut run.glyphs) {
        let end = x + glyph.advance * run.size;
        // Marks have no width but belong to the glyph beside them.
        if end >= left && x <= right {
            start.get_or_insert(x);
            kept.push(glyph);
        }
        x = end;
    }
    run.x = start.unwrap_or(run.x);
    run.glyphs = kept;
}

/// Items of which only the part inside an area shows.
pub(crate) fn clipped(items: Vec<Item>, area: Area) -> Item {
    let path: Arc<[PathCommand]> = SQUARE.into();
    Item::Group(Group {
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        clip: Some((area, path)),
        opacity: 1.0,
        items,
    })
}

/// What two areas have in common.
pub(super) fn meet(a: Area, b: Area) -> Area {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Area {
        x,
        y,
        width: (a.x + a.width).min(b.x + b.width) - x,
        height: (a.y + a.height).min(b.y + b.height) - y,
    }
}

/// Part of the free space that is above the text.
fn share(vertical: VerticalPlace) -> f32 {
    match vertical {
        VerticalPlace::Top | VerticalPlace::Justify => 0.0,
        VerticalPlace::Center => 0.5,
        VerticalPlace::Bottom => 1.0,
    }
}

/// Distance of the text from the top of its cell.
fn top(format: &CellFormat, room: f32, height: f32) -> f32 {
    let [_, above, _, below] = padding(format);
    above + share(format.vertical) * (room - height - above - below)
}

/// Space between the text and the left, top, right and bottom edge.
pub(super) fn padding(format: &CellFormat) -> [f32; 4] {
    match format.padding {
        Some(padding) => padding.map(|side| side.0 as f32),
        None => [MARGIN as f32; 4],
    }
}

fn trimmed(number: &str) -> String {
    match number.contains('.') {
        true => number
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned(),
        false => number.to_owned(),
    }
}

fn scaled(props: &RunProps, scale: f32) -> RunProps {
    let size = |size: Option<Twips>| size.map(|size| Twips((size.0 as f32 * scale) as i32));
    RunProps {
        size: size(props.size),
        size_complex: size(props.size_complex),
        ..props.clone()
    }
}

/// Puts every letter on a line of its own.
fn stacked(runs: &[(String, RunProps)]) -> Vec<(String, RunProps)> {
    let mut is_first = true;
    let stack = |text: &str| {
        let mut out = String::new();
        for c in text.chars().filter(|c| *c != '\n') {
            if !std::mem::take(&mut is_first) {
                out.push('\n');
            }
            out.push(c);
        }
        out
    };
    let texts: Vec<_> = runs.iter().map(|(text, _)| text.as_str()).collect();
    let texts: Vec<_> = texts.into_iter().map(stack).collect();
    let props = runs.iter().map(|(_, props)| props.clone());
    texts.into_iter().zip(props).collect()
}

fn is_rtl_letter(c: char) -> bool {
    use unicode_bidi::BidiClass::{AL, R};
    matches!(unicode_bidi::bidi_class(c), AL | R)
}

const NO_BREAK_SPACE: char = '\u{A0}';

/// Texts with their formatting, and the place and the character that fills the
/// rest of a cell.
type Runs = (Vec<(String, RunProps)>, Option<(usize, char)>);

/// The text in a cell as it is shown, in which lines only end if the cell
/// divides text into lines.
fn runs(book: &Workbook, cell: &Cell, format: &CellFormat) -> Runs {
    let (mut runs, mut fill) = content(book, cell, format);
    if !format.wraps() && !format.stacked {
        if !format.keeps_lines {
            if let (Some((at, _)), [(text, _)]) = (&mut fill, &runs[..]) {
                *at -= text[..*at].matches('\n').count();
            }
            runs.iter_mut()
                .for_each(|(text, _)| text.retain(|c| c != '\n'));
        }
        // Spaces at the end are underlined and count for the alignment, unlike
        // those where a line of a paragraph ends.
        if let Some((text, _)) = runs.last_mut() {
            let end = text.trim_end_matches(' ').len();
            let spaces = text.len() - end;
            text.truncate(end);
            text.extend(std::iter::repeat_n(NO_BREAK_SPACE, spaces));
            if let Some((at, _)) = &mut fill {
                *at += at.saturating_sub(end) * (NO_BREAK_SPACE.len_utf8() - 1);
            }
        }
    }
    (runs, fill)
}

fn content(book: &Workbook, cell: &Cell, format: &CellFormat) -> Runs {
    let one = |shown: Shown| {
        let mut props = format.font.clone();
        if let Some(color) = shown.color {
            props.color = Some(Color::Rgb(color));
        }
        (vec![(shown.text, props)], shown.fill)
    };
    let plain = |text: &str| Shown {
        text: text.to_owned(),
        ..Default::default()
    };
    match &cell.value {
        CellValue::Empty => (Vec::new(), None),
        CellValue::Number(value) => {
            let value = match book.decimals {
                Some(count) if is_general(&format.number) => to_decimals(*value, count),
                _ => *value,
            };
            one(show_number(&format.number, value, book.date_1904))
        }
        CellValue::Bool(value) => one(plain(&show_truth(&format.number, *value))),
        CellValue::Error(error) => one(plain(error)),
        CellValue::Text(text) => one(show_text(&format.number, text)),
        CellValue::Rich(runs) => {
            let run = |(own, text): &(RunProps, String)| {
                let mut props = format.font.clone();
                props.overlay(own);
                (text.clone(), props)
            };
            (runs.iter().map(run).collect(), None)
        }
    }
}

fn to_decimals(value: f64, count: u8) -> f64 {
    let scale = 10f64.powi(i32::from(count));
    let rounded = (value * scale).round() / scale;
    if rounded.is_finite() { rounded } else { value }
}

/// What a cell shows as plain text.
pub(super) fn plain_text(book: &Workbook, cell: &Cell) -> String {
    let (runs, _) = content(book, cell, &book.formats[cell.format]);
    runs.into_iter().map(|(text, _)| text).collect()
}
