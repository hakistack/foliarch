//! Reads the tables of a page.

use foliarch_core::Error;
use foliarch_core::scan::{LineGap, ScanCell, ScanTable, TextLine, TextWord};

use crate::Reader;
use crate::areas::Areas;
use crate::detect::Region;
use crate::frame::{Frame, Straight, X, Y};
use crate::order::{TableLines, frames, split_off};
use crate::rules::{Ink, Rule};
use crate::table::{self, Strip, Table, Word, tighten};
use crate::view::View;

/// Size of a letter in the picture in which drawn lines are looked for. Larger ones are
/// made smaller.
const LETTER: f32 = 24.0;
/// The network takes columns of prose for tables, but it was never surer than 0.75 then.
const SURE_TABLE: f32 = 0.8;
/// Below this, weaker signs of prose are enough.
const UNSURE_TABLE: f32 = 0.5;
/// Text in ink that no line has must be surer than this. Dirt is not.
const SURE: f32 = 0.8;

impl Reader {
    /// Finds the tables of a page and takes their lines out of the others.
    pub(crate) fn find_tables(
        &self,
        areas: &Areas,
        view: &View,
        straight: &Straight,
        lines: &mut Vec<TextLine>,
    ) -> Result<Vec<TableLines>, Error> {
        let mut found = Vec::new();
        for (sure, area) in areas.tables(view, straight)? {
            let before = lines.clone();
            let mut inside = take_lines(lines, &area, straight);
            // Every cut makes two lines of one. The edge of a table cuts hardly any.
            let cuts = lines.len() + inside.len() - before.len();
            let is_prose = cuts * 10 > inside.len()
                || sure < SURE_TABLE && fills_columns(&inside, straight)
                || sure < UNSURE_TABLE && is_magazine(&inside, straight);
            let table = if is_prose {
                None
            } else {
                self.read_table(view, straight, &area, &mut inside)?
            };
            match table {
                Some(table) => found.push(arranged(&inside, table, straight)),
                None => *lines = before,
            }
        }
        Ok(found)
    }

    /// Finds the cells of a table. Reads what the finder of lines passed over, and adds it to
    /// the lines.
    fn read_table(
        &self,
        view: &View,
        straight: &Straight,
        area: &Frame,
        lines: &mut Vec<TextLine>,
    ) -> Result<Option<Table>, Error> {
        let mut heights: Vec<_> = lines.iter().map(|line| line.height).collect();
        heights.sort_by(f32::total_cmp);
        let Some(height) = heights.get(heights.len() / 2) else {
            return Ok(None);
        };
        let letter = 0.75 * height;
        let step = (letter / LETTER).max(1.0);
        // Lines around the table belong to it.
        let margin = 2.0 * letter;
        let mut part = Frame {
            low: area.low.map(|v| v - margin),
            high: area.high.map(|v| v + margin),
        };
        for frame in frames(lines, straight) {
            part.join(&frame);
        }
        let ink = Ink::new(view, straight, &part, step);
        let place = |v: f32, axis: usize| (v - part.low[axis]) / step;
        let inner = Frame {
            low: [X, Y].map(|axis| place(area.low[axis], axis)),
            high: [X, Y].map(|axis| place(area.high[axis], axis)),
        };
        let rules = ink.rules(letter / step);
        let strips = |lines: &[TextLine]| {
            let places = frames(lines, straight);
            let strip = |(index, (line, frame)): (usize, (&TextLine, Frame))| Strip {
                middle: place((frame.low[Y] + frame.high[Y]) / 2.0, Y),
                height: frame.height() / step,
                words: words(line, index, |v| place(frame.low[X] + v, X)),
            };
            let strips = lines.iter().zip(places).enumerate().map(strip);
            let mut strips: Vec<_> = strips.collect();
            tighten(&mut strips, &ink);
            strips
        };
        let mut found = strips(lines);
        let regions = loose_ink(&found, &ink, &rules[1], &inner, letter / step);
        let regions = regions.into_iter().map(|blot| {
            let middle = [X, Y].map(|axis| {
                let middle = (blot.low[axis] + blot.high[axis]) / 2.0;
                part.low[axis] + middle * step
            });
            Region {
                center: straight.back(middle),
                width: blot.width() * step + 0.5 * letter,
                height: *height,
                angle: straight.angle.to_radians(),
                parts: Vec::new(),
            }
        });
        let regions: Vec<_> = regions.collect();
        let mut more = self.recognize(view, &regions)?;
        more.retain(|line| {
            let mut letters = line.words.iter().flat_map(|word| word.text.chars());
            line.confidence >= SURE && letters.any(char::is_alphanumeric)
        });
        if !more.is_empty() {
            lines.append(&mut more);
            found = strips(lines);
        }
        Ok(table::read(found, rules, &inner))
    }
}

/// Whether few lines are only a number, as amounts are.
fn has_few_numbers(lines: &[TextLine]) -> bool {
    let is_number = |line: &&TextLine| {
        let words = line.words.iter().map(|word| &word.text[..]);
        table::is_number(&words.collect::<Vec<_>>().join(" "))
    };
    (lines.iter().filter(is_number).count() as f32) < 0.3 * lines.len() as f32
}

/// Whether lines are the columns of a book: nearly all text is in lines of several words, and
/// many of these go to the right edge of their column. Those of cells seldom do.
fn fills_columns(lines: &[TextLine], straight: &Straight) -> bool {
    let is_long = |line: &TextLine| line.words.len() >= 4;
    let letters = |line: &TextLine| line.words.iter().map(|word| word.text.len()).sum::<usize>();
    let all: usize = lines.iter().map(letters).sum();
    let long: usize = lines.iter().filter(|line| is_long(line)).map(letters).sum();
    if (long as f32) < 0.8 * all as f32 || !has_few_numbers(lines) {
        return false;
    }
    let mut heights: Vec<_> = lines.iter().map(|line| line.height).collect();
    heights.sort_by(f32::total_cmp);
    let Some(height) = heights.get(heights.len() / 2) else {
        return false;
    };
    let mut places: Vec<_> = lines.iter().zip(frames(lines, straight)).collect();
    places.sort_by(|(_, a), (_, b)| a.low[X].total_cmp(&b.low[X]));
    let mut full = 0;
    let mut rest = &places[..];
    while let Some((_, first)) = rest.first() {
        // Lines that begin at about the same place, also indented ones.
        let count = rest.partition_point(|(_, frame)| frame.low[X] - first.low[X] < 1.5 * height);
        let (column, others) = rest.split_at(count.max(1));
        rest = others;
        if column.len() < 4 {
            continue;
        }
        let mut ends: Vec<_> = column.iter().map(|(_, frame)| frame.high[X]).collect();
        ends.sort_by(f32::total_cmp);
        let edge = ends[ends.len() * 9 / 10] - 1.5 * height;
        let is_full = |(line, frame): &&(&TextLine, Frame)| is_long(line) && frame.high[X] > edge;
        full += column.iter().filter(is_full).count();
    }
    full * 4 > lines.len()
}

/// Whether lines look like columns of a magazine: they go on from one to the next, or stand
/// at other heights than their neighbours and are not numbers.
fn is_magazine(lines: &[TextLine], straight: &Straight) -> bool {
    let share = |is: &dyn Fn(usize) -> bool| {
        (0..lines.len()).filter(|line| is(*line)).count() as f32 / lines.len().max(1) as f32
    };
    let goes_on = |line: usize| {
        let is_parted = |word: &TextWord| word.text.ends_with('-') && word.text.len() > 2;
        let starts_low = |word: &TextWord| word.text.starts_with(char::is_lowercase);
        let words = &lines[line].words;
        words.last().is_some_and(is_parted) || words.first().is_some_and(starts_low)
    };
    if share(&goes_on) > 0.5 {
        return true;
    }
    let places = frames(lines, straight);
    let middle = |frame: &Frame| (frame.low[Y] + frame.high[Y]) / 2.0;
    // How far the next line to the right is from the same height.
    let step = |line: usize| {
        let own = &places[line];
        let is_beside = |other: &&Frame| {
            other.low[X] > own.high[X] - own.height()
                && (middle(other) - middle(own)).abs() < 0.8 * own.height()
        };
        let next = places.iter().filter(is_beside);
        let next = next.min_by(|a, b| a.low[X].total_cmp(&b.low[X]))?;
        Some((middle(next) - middle(own)).abs() / own.height())
    };
    let steps: Vec<_> = (0..lines.len()).filter_map(step).collect();
    let uneven = steps.iter().filter(|step| **step > 0.2).count();
    has_few_numbers(lines) && uneven as f32 > 0.35 * steps.len() as f32
}

/// Ink beside the lines of text of a table that nobody read. The network that finds lines
/// often passes over single digits.
fn loose_ink(strips: &[Strip], ink: &Ink, down: &[Rule], area: &Frame, unit: f32) -> Vec<Frame> {
    let mut left: Vec<_> = strips.iter().collect();
    left.sort_by(|a, b| a.middle.total_cmp(&b.middle));
    let mut out = Vec::new();
    while let Some(first) = left.first().copied() {
        let is_beside = |strip: &&Strip| {
            (strip.middle - first.middle).abs() < 0.5 * strip.height.min(first.height)
        };
        let row: Vec<_> = left.extract_if(.., |strip| is_beside(strip)).collect();
        // Lines close above and below are not part of the row.
        let reach = 0.4 * first.height;
        let near = left
            .iter()
            .filter(|strip| (strip.middle - first.middle).abs() < 2.0 * reach);
        let words = row.iter().chain(near).flat_map(|strip| &strip.words);
        let words: Vec<_> = words.map(|word| [word.from, word.to]).collect();
        let line = Frame {
            low: [area.low[X], first.middle - reach],
            high: [area.high[X], first.middle + reach],
        };
        let blots = ink.loose(&line, &words, down, unit);
        out.extend(blots.into_iter().filter(|blot| {
            (0.4 * unit..1.6 * unit).contains(&blot.height())
                && (0.1 * unit..8.0 * unit).contains(&blot.width())
        }));
    }
    out
}

/// The words of a line, with the first and last place of each in the picture of the table.
fn words(line: &TextLine, index: usize, place: impl Fn(f32) -> f32) -> Vec<Word> {
    let words = line.words.iter().enumerate();
    let words = words.map(|(at, word)| Word {
        from: place(word.span[0]),
        to: place(word.span[1]),
        text: word.text.clone(),
        source: (index, at),
    });
    words.collect()
}

/// Takes the lines that are in an area out of the others, and words of lines that only
/// begin or end there.
fn take_lines(lines: &mut Vec<TextLine>, area: &Frame, straight: &Straight) -> Vec<TextLine> {
    let places = frames(lines, straight);
    let mut inside = Vec::new();
    for (mut line, frame) in std::mem::take(lines).into_iter().zip(places) {
        let height = frame.height();
        let middle = (frame.low[Y] + frame.high[Y]) / 2.0;
        let is_level = (line.angle - straight.angle).to_radians().cos() > 0.7;
        let reach = 0.2 * height;
        let is_beside = (area.low[Y] - reach..=area.high[Y] + reach).contains(&middle);
        let is_in = |span: [f32; 2]| {
            let middle = frame.low[X] + (span[0] + span[1]) / 2.0;
            (area.low[X] - reach..=area.high[X] + reach).contains(&middle)
        };
        let is_in: Vec<_> = line.words.iter().map(|word| is_in(word.span)).collect();
        let count = is_in.iter().filter(|is_in| **is_in).count();
        if !is_level || !is_beside || count * 2 < is_in.len() || count == 0 {
            lines.push(line);
            continue;
        }
        // A few words that stick out belong to the table, too.
        if count * 13 < is_in.len() * 10 {
            let first = is_in.iter().position(|is_in| *is_in).unwrap_or(0);
            let last = is_in.iter().rposition(|is_in| *is_in).unwrap_or(0) + 1;
            if last < line.words.len() {
                lines.push(split_off(&mut line, last));
            }
            if first > 0 {
                let rest = split_off(&mut line, first);
                lines.push(std::mem::replace(&mut line, rest));
            }
        }
        inside.push(line);
    }
    inside
}

/// Puts the lines of a table in the order of its cells. A line that goes on in the next
/// cell is divided.
fn arranged(source: &[TextLine], found: Table, straight: &Straight) -> TableLines {
    let mut lines: Vec<TextLine> = Vec::new();
    let mut cells = Vec::new();
    let mut row = None;
    for cell in found.cells {
        let start = lines.len();
        for (level, words) in cell.lines.iter().enumerate() {
            // Words that follow each other on one line of the page.
            let runs = words.chunk_by(|a, b| a.0 == b.0 && a.1 + 1 == b.1);
            for (part, run) in runs.enumerate() {
                let gap = match (level, part) {
                    (0, 0) if lines.is_empty() => LineGap::Block,
                    (0, 0) if row != Some(cell.rows.start) => LineGap::Line,
                    (0, _) | (_, 1..) => LineGap::Row,
                    _ => LineGap::Line,
                };
                if let Some(mut line) = run
                    .first()
                    .and_then(|(index, _)| source.get(*index))
                    .cloned()
                {
                    let (first, count) = (run[0].1, run.len());
                    if first > 0 {
                        line = split_off(&mut line, first);
                    }
                    if count < line.words.len() {
                        split_off(&mut line, count);
                    }
                    lines.push(TextLine { gap, ..line });
                }
            }
        }
        row = Some(cell.rows.start);
        cells.push(ScanCell {
            rows: cell.rows,
            columns: cell.columns,
            lines: start..lines.len(),
        });
    }
    let mut places = frames(&lines, straight).into_iter();
    let mut frame = places.next().unwrap_or(Frame {
        low: [0.0; 2],
        high: [0.0; 2],
    });
    places.for_each(|other| frame.join(&other));
    TableLines {
        frame,
        table: ScanTable {
            lines: 0..lines.len(),
            rows: found.rows,
            columns: found.columns,
            cells,
        },
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether two columns, the left one with these texts, are those of a book. Letters are 10
    /// units wide.
    fn is_book(left: [&str; 4], right: &str) -> bool {
        let line = |x: f32, row: usize, text: &str| {
            let words = text.split(' ').map(|word| TextWord {
                text: word.into(),
                span: [0.0; 2],
                confidence: 1.0,
            });
            TextLine {
                start: [x, 30.0 * row as f32],
                length: 10.0 * text.len() as f32,
                height: 20.0,
                angle: 0.0,
                words: words.collect(),
                confidence: 1.0,
                gap: LineGap::Line,
            }
        };
        let rows = left.iter().enumerate();
        let lines = rows.flat_map(|(row, text)| [line(0.0, row, text), line(500.0, row, right)]);
        let lines: Vec<_> = lines.collect();
        fills_columns(&lines, &Straight::new(&lines))
    }

    #[test]
    fn columns_of_a_book_are_not_a_table() {
        let prose = [
            "of England at Leuze in September.",
            "Again in the next campaign he was",
            "at the siege of Namur, and he won",
            "at Steenkirk (q.v.) in June.",
        ];
        assert!(is_book(prose, "king of Prussia. In 1830 when the"));
        // The same with names and amounts beside or instead of it.
        assert!(!is_book(prose, "1830"));
        assert!(!is_book(
            ["Leuze", "Namur", "Steenkirk", "Tournay"],
            "1,204.50"
        ));
    }
}
