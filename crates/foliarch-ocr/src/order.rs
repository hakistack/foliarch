//! Finds the order in which lines are read.
//!
//! Lines below each other form blocks. Wide gaps divide the page into bands
//! and columns, which are read one after the other. What cannot be divided,
//! such as columns under a common headline, follows the two rules of T. M.
//! Breuel, "High Performance Document Layout Analysis" (2003): a block comes
//! before those below it, and before those to its right unless something wide
//! stands between them.

use std::f32::consts::FRAC_1_SQRT_2;
use std::ops::Range;

use foliarch_core::scan::{LineGap, ScanTable, TextLine};

use crate::frame::{Frame, Straight, X, Y};

/// Gap across the page that separates bands, in heights of a line.
const BAND_GAP: f32 = 1.5;
/// Gap between columns.
const COLUMN_GAP: f32 = 0.5;
/// Largest gap between the lines of a block.
const LINE_GAP: f32 = 0.9;
/// Largest gap between parts of one line.
const WORD_GAP: f32 = 0.6;
/// Smallest gap between columns within a line that was found as one.
const COLUMN_SPACE: f32 = 0.5;
/// Most words in a cell of a table, unless there is a number beside it.
const CELL_WORDS: usize = 2;
/// Largest gap between a column of short texts and any other one.
const CODE_GAP: f32 = 1.5;
/// Most lines of a page that are put in order. Text of a PDF file can have any number.
const MAX_LINES: usize = 10_000;
/// Most blocks that the rules order; more are read from top to bottom.
const MAX_RULED: usize = 500;
/// How often a page is divided into bands and columns.
const MAX_DIVISIONS: usize = 100;
/// How far above and below a cell its column is examined.
const COLUMN_REACH: f32 = 4.5;

/// Rows from top to bottom, each with its lines from left to right.
#[derive(Debug)]
struct Block {
    frame: Frame,
    rows: Vec<Row>,
}

#[derive(Clone, Debug)]
struct Row {
    frame: Frame,
    lines: Vec<usize>,
}

/// Lines of a table in the order of reading, and where it is on the straightened page.
#[derive(Debug)]
pub struct TableLines {
    pub frame: Frame,
    pub lines: Vec<TextLine>,
    /// The table. It counts its own lines.
    pub table: ScanTable,
}

/// Puts lines in the order of reading and says how they follow each other.
pub fn arrange(lines: &mut Vec<TextLine>) {
    let straight = Straight::new(lines);
    let source = std::mem::take(lines);
    arrange_around(source, Vec::new(), &straight, lines);
}

/// Adds lines and tables between them to those of a page, in the order of reading. The tables
/// that it gives count the lines of the page.
pub fn arrange_around(
    mut source: Vec<TextLine>,
    tables: Vec<TableLines>,
    straight: &Straight,
    lines: &mut Vec<TextLine>,
) -> Vec<ScanTable> {
    let mut found = Vec::new();
    if source.len() > MAX_LINES {
        lines.append(&mut source);
        for table in tables {
            found.push(add_table(lines, table));
        }
        return found;
    }
    split_at_columns(&mut source, straight);
    let frames = frames(&source, straight);
    let rows = rows(&frames, &cells(&frames, &source));
    let unit = median(rows.iter().map(|row| row.frame.height()).collect());
    let mut blocks = blocks(rows);
    let first_table = blocks.len();
    blocks.extend(tables.iter().map(|table| Block {
        frame: table.frame,
        rows: Vec::new(),
    }));
    let mut tables: Vec<_> = tables.into_iter().map(Some).collect();
    let mut order = Vec::new();
    let mut all: Vec<_> = (0..blocks.len()).collect();
    divide(&blocks, &mut all, unit, 0, &mut order);

    let mut source: Vec<_> = source.into_iter().map(Some).collect();
    for index in order {
        let table = index.checked_sub(first_table);
        if let Some(table) = table.and_then(|at| tables[at].take()) {
            found.push(add_table(lines, table));
        }
        for (at, row) in std::mem::take(&mut blocks[index].rows).iter().enumerate() {
            for (part, line) in row.lines.iter().enumerate() {
                let gap = match (at, part) {
                    (0, 0) => LineGap::Block,
                    (_, 0) => LineGap::Line,
                    _ => LineGap::Row,
                };
                let line = source.get_mut(*line).and_then(Option::take);
                lines.extend(line.map(|line| TextLine { gap, ..line }));
            }
        }
    }
    found
}

fn add_table(lines: &mut Vec<TextLine>, table: TableLines) -> ScanTable {
    let start = lines.len();
    lines.extend(table.lines);
    let moved = |range: Range<usize>| range.start + start..range.end + start;
    let mut table = table.table;
    table.lines = moved(table.lines);
    for cell in &mut table.cells {
        cell.lines = moved(cell.lines.clone());
    }
    table
}

/// Takes the words from one on out of a line and makes a line of them.
pub fn split_off(line: &mut TextLine, at: usize) -> TextLine {
    let start = line.words.get(at).map_or(line.length, |word| word.span[0]);
    let (sin, cos) = line.angle.to_radians().sin_cos();
    let mut words = line.words.split_off(at);
    for word in &mut words {
        word.span = word.span.map(|v| v - start);
    }
    let rest = TextLine {
        start: [line.start[0] + cos * start, line.start[1] + sin * start],
        length: line.length - start,
        words,
        ..*line
    };
    line.length = line.words.last().map_or(0.0, |word| word.span[1]);
    rest
}

/// Divides lines that go on in the next column. A word starts a column if
/// three other lines start at the same place and three end just before it.
fn split_at_columns(lines: &mut Vec<TextLine>, straight: &Straight) {
    let frames = frames(lines, straight);
    let mut out = Vec::new();
    for (index, mut line) in std::mem::take(lines).into_iter().enumerate() {
        let own = frames[index];
        let near = |other: &&Frame| {
            let gap = (own.low[Y] - other.high[Y]).max(other.low[Y] - own.high[Y]);
            let ratio = other.height() / own.height();
            gap > -0.5 * line.height && gap < 8.0 * line.height && (0.67..1.5).contains(&ratio)
        };
        let near: Vec<_> = frames.iter().filter(near).collect();
        let count = |edge: fn(&Frame) -> f32, low: f32, high: f32| {
            let there = near.iter().map(|other| edge(other) - own.low[X]);
            there.filter(|x| (low..high).contains(x)).count()
        };
        let mut parts = Vec::new();
        let mut at = line.words.len();
        while at > 1 {
            at -= 1;
            let (end, start) = (line.words[at - 1].span[1], line.words[at].span[0]);
            let (thin, wide) = (0.4 * line.height, 1.5 * line.height);
            let starts = count(|other| other.low[X], end - thin, start + thin);
            let ends = count(|other| other.high[X], end - wide, start + thin);
            if starts < 3 || ends < 3 || start - end < COLUMN_SPACE * line.height {
                continue;
            }
            parts.push(split_off(&mut line, at));
        }
        out.push(line);
        out.extend(parts);
    }
    *lines = out;
}

/// Where the lines are on the straightened page.
pub fn frames(lines: &[TextLine], straight: &Straight) -> Vec<Frame> {
    let frame = |line: &TextLine| {
        let start = straight.place(line.start);
        let (sin, cos) = (line.angle - straight.angle).to_radians().sin_cos();
        let end = [start[0] + cos * line.length, start[1] + sin * line.length];
        // The slope of a long line must not make it higher.
        let is_level = cos.abs() > FRAC_1_SQRT_2;
        let half = line.height / 2.0;
        let extra = if is_level { [0.0, half] } else { [half, 0.0] };
        let middle = (start[1] + end[1]) / 2.0;
        let (start, end) = match is_level {
            true => ([start[0], middle], [end[0], middle]),
            false => (start, end),
        };
        Frame {
            low: std::array::from_fn(|i| start[i].min(end[i]) - extra[i]),
            high: std::array::from_fn(|i| start[i].max(end[i]) + extra[i]),
        }
    };
    lines.iter().map(frame).collect()
}

/// The cell of a table to the left of each line, if there is one. Of two level
/// cells, one is in a column of numbers or both are in columns of short texts, or
/// short texts are close to longer ones.
fn cells(frames: &[Frame], lines: &[TextLine]) -> Vec<Option<usize>> {
    let is_short = |index: usize| lines[index].words.len() <= CELL_WORDS;
    let is_number = |index: usize| {
        let mut text = lines[index].words.iter().flat_map(|word| word.text.chars());
        is_short(index) && text.all(|c| !c.is_alphabetic())
    };
    // Lines above and below that are close.
    let near = |index: usize| {
        let own = &frames[index];
        let is_near = |other: &usize| {
            let gap = (own.low[Y] - frames[*other].low[Y]).abs();
            *other != index
                && gap < COLUMN_REACH * own.height()
                && own.overlap(&frames[*other], X) > 0.3
        };
        (0..frames.len()).filter(is_near).collect::<Vec<_>>()
    };
    // The next line above or below a number is one, too.
    let is_in_numbers = |index: usize| {
        let near = near(index);
        let gap = |other: usize| (frames[index].low[Y] - frames[other].low[Y]).abs();
        let next = |is_above: bool| {
            let there = near.iter().copied();
            let there = there.filter(|i| frames[*i].is_above(&frames[index]) == is_above);
            there.min_by(|a, b| gap(*a).total_cmp(&gap(*b)))
        };
        is_number(index) && [true, false].into_iter().filter_map(next).any(is_number)
    };
    // Most lines above and below a short text are short, too.
    let is_in_shorts = |index: usize| {
        let near = near(index);
        let short = near.iter().filter(|other| is_short(**other)).count();
        is_short(index) && short > 0 && short * 10 >= near.len() * 6
    };
    let numbers: Vec<_> = (0..frames.len()).map(is_in_numbers).collect();
    let shorts: Vec<_> = (0..frames.len()).map(is_in_shorts).collect();

    // The nearest line on the left and how far it is.
    let left = |index: usize| {
        let own = &frames[index];
        let is_beside = |other: &usize| {
            let other = &frames[*other];
            other.high[X] < own.low[X] + 0.3 * own.height() && other.overlap(own, Y) > 0.6
        };
        let beside = (0..frames.len()).filter(is_beside);
        let left = beside.max_by(|a, b| frames[*a].high[X].total_cmp(&frames[*b].high[X]))?;
        Some((left, (own.low[X] - frames[left].high[X]).max(0.0)))
    };
    let lefts: Vec<_> = (0..frames.len()).map(left).collect();
    let mut rights = vec![f32::MAX; frames.len()];
    for (left, gap) in lefts.iter().flatten() {
        rights[*left] = gap.min(rights[*left]);
    }
    let cell = |(index, left): (usize, &Option<(usize, f32)>)| {
        let (left, gap) = (*left)?;
        // A number at the edge of a table is nearer to its other side than to
        // the text of the next column of the page.
        let is_edge = |number: usize, text: usize, other_gap: f32| {
            numbers[number] && !shorts[text] && other_gap < 0.5 * gap
        };
        let before = lefts[left].map_or(f32::MAX, |(_, gap)| gap);
        let is_apart = is_edge(index, left, rights[index]) || is_edge(left, index, before);
        // Codes stand just before what they stand for.
        let is_code = shorts[left] && gap < CODE_GAP * frames[index].height();
        let is_cell = numbers[index] || numbers[left] || shorts[index] && shorts[left] || is_code;
        (is_cell && !is_apart).then_some(left)
    };
    lefts.iter().enumerate().map(cell).collect()
}

/// Joins the cells of tables, and the parts of lines that have small gaps
/// unless a column starts there.
fn rows(frames: &[Frame], cells: &[Option<usize>]) -> Vec<Row> {
    let starts_column = |own: &Frame| {
        let height = own.height();
        let is_aligned = |other: &Frame| {
            let gap = (own.low[Y] - other.high[Y]).max(other.low[Y] - own.high[Y]);
            let shift = (own.low[X] - other.low[X]).abs();
            gap > -0.5 * height && gap < 2.0 * height && shift < 0.4 * height
        };
        frames.iter().any(is_aligned)
    };
    let mut order: Vec<_> = (0..frames.len()).collect();
    order.sort_by(|a, b| frames[*a].low[X].total_cmp(&frames[*b].low[X]));
    let mut out: Vec<Row> = Vec::new();
    for index in order {
        let frame = frames[index];
        let room = WORD_GAP * frame.height();
        let before = out.iter_mut().find(|row| {
            let gap = frame.low[X] - row.frame.high[X];
            let ratio = frame.height() / row.frame.height();
            if cells[index].is_some() {
                return row.lines.last() == cells[index].as_ref();
            }
            row.frame.overlap(&frame, Y) > 0.7
                && gap.abs() < room
                && (0.6..1.7).contains(&ratio)
                && !starts_column(&frame)
        });
        match before {
            Some(row) => {
                row.frame.join(&frame);
                row.lines.push(index);
            }
            None => out.push(Row {
                frame,
                lines: vec![index],
            }),
        }
    }
    out.sort_by(|a, b| a.frame.low[Y].total_cmp(&b.frame.low[Y]));
    out
}

/// Joins rows of about the same height that have only each other as
/// neighbours above and below.
fn blocks(rows: Vec<Row>) -> Vec<Block> {
    // The nearest row on one side, and whether it is the only one there.
    let neighbour = |index: usize, below: bool| {
        let own = &rows[index].frame;
        let mut found = Vec::new();
        for (other, row) in rows.iter().enumerate() {
            let other_frame = &row.frame;
            let is_there = other != index
                && own.is_above(other_frame) == below
                && own.overlap(other_frame, X) > 0.0
                && own.overlap(other_frame, Y) < 0.5;
            let gap = match below {
                true => other_frame.low[Y] - own.high[Y],
                false => own.low[Y] - other_frame.high[Y],
            };
            if is_there && gap < LINE_GAP * own.height().min(other_frame.height()) {
                found.push((gap, other));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (_, first) = *found.first()?;
        // Rows after the nearest one do not count.
        let is_beside =
            |(_, other): &(f32, usize)| rows[*other].frame.overlap(&rows[first].frame, Y) > 0.5;
        (!found.iter().skip(1).any(is_beside)).then_some(first)
    };
    let below: Vec<_> = (0..rows.len())
        .map(|index| neighbour(index, true))
        .collect();
    let above: Vec<_> = (0..rows.len())
        .map(|index| neighbour(index, false))
        .collect();
    let mut out: Vec<Block> = Vec::new();
    let mut places = vec![0; rows.len()];
    for (index, row) in rows.iter().enumerate() {
        let before = above[index].filter(|before| {
            let ratio = rows[*before].frame.height() / row.frame.height();
            below[*before] == Some(index) && (0.67..1.5).contains(&ratio) && *before < index
        });
        places[index] = before.map_or(out.len(), |before| places[before]);
        match out.get_mut(places[index]) {
            Some(block) => {
                block.frame.join(&row.frame);
                block.rows.push(row.clone());
            }
            None => out.push(Block {
                frame: row.frame,
                rows: vec![row.clone()],
            }),
        }
    }
    out
}

/// Divides blocks at gaps, first into bands, then into columns.
fn divide(blocks: &[Block], part: &mut [usize], unit: f32, depth: usize, out: &mut Vec<usize>) {
    if depth == MAX_DIVISIONS {
        return follow_rules(blocks, part, out);
    }
    for (axis, gap) in [(Y, BAND_GAP * unit), (X, COLUMN_GAP * unit)] {
        part.sort_by(|a, b| blocks[*a].frame.low[axis].total_cmp(&blocks[*b].frame.low[axis]));
        let mut end = f32::MAX;
        let mut starts = vec![0];
        for (at, index) in part.iter().enumerate() {
            let frame = &blocks[*index].frame;
            if at == 0 {
                end = frame.high[axis];
            }
            if frame.low[axis] - end > gap {
                starts.push(at);
            }
            end = end.max(frame.high[axis]);
        }
        if starts.len() > 1 {
            starts.push(part.len());
            for ends in starts.windows(2) {
                if let Some(part) = part.get_mut(ends[0]..ends[1]) {
                    divide(blocks, part, unit, depth + 1, out);
                }
            }
            return;
        }
    }
    follow_rules(blocks, part, out);
}

/// Orders blocks by the rules of Breuel.
fn follow_rules(blocks: &[Block], part: &mut [usize], out: &mut Vec<usize>) {
    if part.len() > MAX_RULED {
        part.sort_by(|a, b| blocks[*a].frame.low[Y].total_cmp(&blocks[*b].frame.low[Y]));
        return out.extend_from_slice(part);
    }
    let shares_column = |a: &Frame, b: &Frame| a.overlap(b, X) > 0.05;
    let comes_before = |a: usize, b: usize| {
        let (own, other) = (&blocks[a].frame, &blocks[b].frame);
        if shares_column(own, other) {
            return own.is_above(other);
        }
        let is_between = |index: &usize| {
            let wide = &blocks[*index].frame;
            *index != a
                && *index != b
                && shares_column(wide, own)
                && shares_column(wide, other)
                && own.is_above(wide) != other.is_above(wide)
        };
        own.low[X] < other.low[X] && !part.iter().any(is_between)
    };
    let mut before: Vec<Vec<usize>> = Vec::new();
    for b in part.iter() {
        let earlier = part.iter().filter(|a| *a != b && comes_before(**a, *b));
        before.push(earlier.copied().collect());
    }
    let mut left: Vec<_> = part.iter().copied().zip(before).collect();
    while !left.is_empty() {
        // The rules can contradict each other; then the fewest wins.
        let next = left.iter().enumerate().min_by(|(_, a), (_, b)| {
            let top = |index: usize| blocks[index].frame.low[Y];
            (a.1.len().cmp(&b.1.len())).then(top(a.0).total_cmp(&top(b.0)))
        });
        let Some((at, _)) = next else { break };
        let (index, _) = left.remove(at);
        for (_, before) in &mut left {
            before.retain(|other| *other != index);
        }
        out.push(index);
    }
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(1.0)
}

#[cfg(test)]
mod tests {
    use foliarch_core::scan::TextWord;

    use super::*;

    /// Lines of 20 units with letters of 10 units.
    fn page(lines: &[(f32, f32, &str)]) -> Vec<TextLine> {
        let line = |(x, y, text): &(f32, f32, &str)| {
            let mut end = 0.0;
            let words = text.split(' ').map(|word| {
                let start = end;
                end = start + 10.0 * word.len() as f32 + 5.0;
                TextWord {
                    text: word.into(),
                    span: [start, end - 5.0],
                    confidence: 1.0,
                }
            });
            TextLine {
                words: words.collect(),
                start: [*x, *y],
                length: end - 5.0,
                height: 20.0,
                angle: 0.0,
                confidence: 1.0,
                gap: LineGap::Line,
            }
        };
        lines.iter().map(line).collect()
    }

    /// The text with a space, `|`, `/` or `//` before each line.
    fn read(mut lines: Vec<TextLine>) -> String {
        arrange(&mut lines);
        let mut out = String::new();
        for line in lines {
            out += match line.gap {
                LineGap::Row => "|",
                LineGap::Line => "/",
                LineGap::Block => "//",
            };
            let words: Vec<_> = line.words.iter().map(|word| word.text.as_str()).collect();
            out += &words.join(" ");
        }
        out
    }

    const COLUMNS: [(f32, f32, &str); 7] = [
        (0.0, 0.0, "a headline over the whole page of the paper"),
        (250.0, 60.0, "third line of text"),
        (0.0, 62.0, "first line of text"),
        (250.0, 84.0, "fourth line of text"),
        (0.0, 86.0, "second line of the"),
        (0.0, 150.0, "caption under both of the columns of the page"),
        (0.0, 200.0, "7"),
    ];
    const READ: &str = "//a headline over the whole page of the paper//first line of text/second line of the//third line of text/fourth line of text//caption under both of the columns of the page//7";

    #[test]
    fn columns_are_read_one_after_the_other() {
        assert_eq!(read(page(&COLUMNS)), READ);
    }

    #[test]
    fn the_order_does_not_depend_on_how_the_page_lies() {
        let mut lines = page(&COLUMNS);
        for line in &mut lines {
            let [x, y] = line.start;
            line.start = [500.0 - y, x];
            line.angle = 90.0;
        }
        assert_eq!(read(lines), READ);
    }

    #[test]
    fn tables_are_read_row_by_row() {
        let table = page(&[
            (0.0, 0.0, "coffee with milk"),
            (0.0, 30.0, "tea"),
            (0.0, 60.0, "orange juice"),
            (400.0, 1.0, "2.50"),
            (400.0, 31.0, "1.80"),
            (400.0, 61.0, "3.20"),
        ]);
        assert_eq!(
            read(table),
            "//coffee with milk|2.50/tea|1.80/orange juice|3.20"
        );
    }
}
