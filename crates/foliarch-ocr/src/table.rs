//! Finds the rows, columns and cells of a table.
//!
//! Columns are parted by the fewest cuts that go through gaps between the phrases of every
//! row and through as few phrases as possible. Drawn lines enclose cells. What no line
//! parts is parted by the lines of text.

mod columns;
mod text;

use std::collections::BTreeMap;
use std::ops::Range;

use crate::frame::{Frame, X, Y};
use crate::rules::{Ink, Rule};
use columns::{Columns, cuts};
pub use text::is_number;
use text::{ends_open, is_empty_mark, starts_low};

/// Gap between two words from which they are not one phrase, in sizes of a letter.
const PHRASE_GAP: f32 = 0.62;

/// A word of a line of the page.
#[derive(Clone, Debug)]
pub struct Word {
    pub from: f32,
    pub to: f32,
    pub text: String,
    /// Which line of the page, and which of its words.
    pub source: (usize, usize),
}

/// A line of text in the picture of the table.
#[derive(Clone, Debug)]
pub struct Strip {
    pub middle: f32,
    pub height: f32,
    pub words: Vec<Word>,
}

/// Lines of text beside each other.
#[derive(Debug)]
struct Row {
    middle: f32,
    height: f32,
    words: Vec<Word>,
    /// Words with small gaps and no drawn line between them.
    phrases: Vec<Range<usize>>,
    /// What is in the columns, by the first one of each cell.
    cells: BTreeMap<usize, Piece>,
}

/// Words of a row that are in one cell.
#[derive(Clone, Debug)]
struct Piece {
    /// Last column of the cell.
    last: usize,
    words: Vec<usize>,
}

/// A drawn line across the table, or several at the same height.
#[derive(Debug)]
struct Border {
    /// Whether it goes along each column.
    covers: Vec<bool>,
    rules: Vec<Rule>,
}

/// The cells of a table. Words are in the order of reading.
#[derive(Debug)]
pub struct Table {
    pub rows: usize,
    pub columns: usize,
    pub cells: Vec<Cell>,
}

/// A cell with text.
#[derive(Debug)]
pub struct Cell {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
    /// Lines of text with their words, which say where they are on the page.
    pub lines: Vec<Vec<(usize, usize)>>,
}

/// A cell that is still growing: how many rows it has, its last column, and its lines as
/// rows of text with words.
#[derive(Debug)]
struct Draft {
    rows: usize,
    last: usize,
    lines: Vec<(usize, Vec<usize>)>,
}

/// Moves the edges of words to the gaps in their ink. The network that reads only knows
/// about where they are.
pub fn tighten(strips: &mut [Strip], ink: &Ink) {
    for strip in strips {
        let height = strip.height;
        let (Some(first), Some(last)) = (strip.words.first(), strip.words.last()) else {
            continue;
        };
        let low = (first.from - 0.3 * height).max(0.0).floor();
        let marks = ink.columns(&Frame {
            low: [low, strip.middle - 0.38 * height],
            high: [last.to + 0.3 * height, strip.middle + 0.38 * height],
        });
        // The widest gap between two places.
        let gap = |from: f32, to: f32| {
            let from = (from - low).max(0.0) as usize;
            let to = ((to - low).max(0.0) as usize).min(marks.len());
            let mut best = 0..0;
            let mut start = from;
            for (at, is_ink) in marks[..to].iter().chain([&true]).enumerate().skip(from) {
                if *is_ink {
                    if at - start > best.len() {
                        best = start..at;
                    }
                    start = at + 1;
                }
            }
            (best.len() >= 2).then_some([low + best.start as f32, low + best.end as f32])
        };
        for index in 1..strip.words.len() {
            let [before, after] = [&strip.words[index - 1], &strip.words[index]];
            let is_short = |word: &Word| word.text.chars().nth(1).is_none();
            let middle = |word: &Word| (word.from + word.to) / 2.0;
            let from = if is_short(before) {
                before.from
            } else {
                middle(before)
            };
            let to = if is_short(after) {
                after.to
            } else {
                middle(after)
            };
            if let Some([start, end]) = gap(from, to)
                && start >= before.from
                && end <= after.to
            {
                strip.words[index - 1].to = start;
                strip.words[index].from = end;
            }
        }
        let place = |v: f32| ((v - low).max(0.0) as usize).min(marks.len());
        if let Some(first) = strip.words.first_mut() {
            let start = place(first.from - 0.3 * height);
            if let Some(at) = marks[start..].iter().position(|mark| *mark) {
                first.from = (low + (start + at) as f32).min(first.to - 1.0);
            }
        }
        if let Some(last) = strip.words.last_mut() {
            let end = place(last.to + 0.3 * height);
            if let Some(at) = marks[..end].iter().rposition(|mark| *mark) {
                last.to = (low + at as f32 + 1.0).max(last.from + 1.0);
            }
        }
    }
}

/// Leaves out strokes of letters and underlines, and what is outside of the table.
fn clean(
    [across, down]: [Vec<Rule>; 2],
    strips: &[Strip],
    area: &Frame,
    unit: f32,
) -> [Vec<Rule>; 2] {
    let pad = 0.8 * unit;
    let within = |rules: Vec<Rule>, axis: usize, least: f32| -> Vec<Rule> {
        let other = 1 - axis;
        let rules = rules.into_iter().map(|rule| Rule {
            from: rule.from.max(area.low[other]),
            to: rule.to.min(area.high[other]),
            ..rule
        });
        let is_inside = |rule: &Rule| {
            (area.low[axis] - pad..=area.high[axis] + pad).contains(&rule.at)
                && rule.length() > least
        };
        rules.filter(is_inside).collect()
    };
    let mut across = within(across, Y, 1.6 * unit);
    let mut down = within(down, X, 0.8 * unit);
    let words = || {
        strips
            .iter()
            .flat_map(|strip| strip.words.iter().map(move |word| (strip, word)))
    };
    // The strokes of letters often end close to a line, but not on it.
    let reach = (0.12 * unit).max(3.0);
    let touches = |rule: &Rule, end: f32| {
        across.iter().any(|other| {
            (other.at - end).abs() <= reach
                && (other.from - 0.4 * unit..=other.to + 0.4 * unit).contains(&rule.at)
                && other.length() > 2.5 * unit
        })
    };
    down.retain(|rule| {
        let is_in_word = |(strip, word): (&Strip, &Word)| {
            (word.from + 0.12 * unit..word.to - 0.12 * unit).contains(&rule.at)
                && (rule.from..rule.to).contains(&strip.middle)
        };
        let is_long = rule.length() >= 2.1 * unit;
        (rule.length() >= 3.0 * unit || !words().any(is_in_word))
            && (is_long || touches(rule, rule.from) && touches(rule, rule.to))
    });
    across.retain(|rule| {
        !words().any(|(strip, word)| {
            (rule.from - word.from).abs() < 0.4 * unit
                && (rule.to - word.to).abs() < 0.4 * unit
                && (rule.at - strip.middle).abs() < strip.height / 2.0
        })
    });
    [across, down]
}

/// Joins lines of text at the same height, and finds their phrases.
fn rows(mut strips: Vec<Strip>, down: &[Rule], unit: f32) -> Vec<Row> {
    strips.sort_by(|a, b| a.middle.total_cmp(&b.middle));
    let mut out: Vec<(Vec<f32>, Row)> = Vec::new();
    for strip in strips {
        let from = out.len().saturating_sub(3);
        let same = out[from..].iter_mut().find(|(_, row)| {
            (strip.middle - row.middle).abs() < 0.5 * strip.height.min(row.height)
        });
        match same {
            Some((middles, row)) => {
                middles.push(strip.middle);
                row.middle = middles.iter().sum::<f32>() / middles.len() as f32;
                row.words.extend(strip.words);
            }
            None => out.push((
                vec![strip.middle],
                Row {
                    middle: strip.middle,
                    height: strip.height,
                    words: strip.words,
                    phrases: Vec::new(),
                    cells: BTreeMap::new(),
                },
            )),
        }
    }
    let mut out: Vec<_> = out.into_iter().map(|(_, row)| row).collect();
    out.sort_by(|a, b| a.middle.total_cmp(&b.middle));
    for row in &mut out {
        row.words.sort_by(|a, b| a.from.total_cmp(&b.from));
        for (index, word) in row.words.iter().enumerate() {
            let is_same = |phrase: &&mut Range<usize>| {
                let end = row.words[phrase.end - 1].to;
                let is_between = |rule: &Rule| {
                    (end - 0.15 * unit..word.from + 0.15 * unit).contains(&rule.at)
                        && (rule.from - 0.3 * unit..=rule.to + 0.3 * unit).contains(&row.middle)
                };
                word.from - end < PHRASE_GAP * unit && !down.iter().any(is_between)
            };
            match row.phrases.last_mut().filter(is_same) {
                Some(phrase) => phrase.end = index + 1,
                None => row.phrases.push(index..index + 1),
            }
        }
    }
    out
}

/// Finds the cells of a table from its lines of text and its drawn lines. Gives nothing if
/// it has no two rows and columns.
pub fn read(strips: Vec<Strip>, rules: [Vec<Rule>; 2], area: &Frame) -> Option<Table> {
    let words = || strips.iter().flat_map(|strip| &strip.words);
    if strips.len() < 3 {
        return None;
    }
    let unit = 0.75 * median(strips.iter().map(|strip| strip.height).collect());
    let mut area = *area;
    area.low[X] = words().map(|word| word.from).fold(area.low[X], f32::min);
    area.high[X] = words().map(|word| word.to).fold(area.high[X], f32::max);
    let [across, down] = clean(rules, &strips, &area, unit);
    let rows = rows(strips, &down, unit);
    let cuts = cuts(&rows, &down, &area, unit);
    if rows.len() < 2 || cuts.is_empty() {
        return None;
    }
    let columns = Columns::new(cuts, area.low[X], area.high[X]);
    let mut grid = Grid {
        rows,
        columns,
        down,
        unit,
        width: area.width(),
        borders: Vec::new(),
        bands: Vec::new(),
    };
    grid.fill();
    grid.find_borders(&across);
    grid.widen();
    let is_drawn = grid.columns.cuts().iter().any(|cut| cut.is_drawn);
    let table = grid.finish();
    // Most lines of a letterhead stand alone, even if something is beside one of them. Drawn
    // columns can be empty.
    let mut beside = vec![0; table.rows];
    for row in table.cells.iter().flat_map(|cell| cell.rows.clone()) {
        beside[row] += 1;
    }
    (is_drawn || beside.iter().filter(|cells| **cells > 1).count() > 1).then_some(table)
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(1.0)
}

struct Grid {
    rows: Vec<Row>,
    columns: Columns,
    down: Vec<Rule>,
    unit: f32,
    width: f32,
    borders: Vec<Border>,
    /// Rows of text between two borders; there is one band more than borders.
    bands: Vec<Range<usize>>,
}

impl Grid {
    fn text(&self, row: usize, column: usize) -> String {
        let row = &self.rows[row];
        let words = row.cells.get(&column).map_or(&[][..], |piece| &piece.words);
        join(row, words)
    }

    /// Gives each phrase to a column, or to several if it goes on over their edge.
    fn fill(&mut self) {
        let (unit, columns) = (self.unit, &self.columns);
        // Edges and middles of phrases that are in one column, and whether they are numbers.
        let mut alone: Vec<Vec<([f32; 3], bool)>> = vec![Vec::new(); columns.count()];
        let places = |row: &Row, phrase: &Range<usize>| {
            let (from, to) = (row.words[phrase.start].from, row.words[phrase.end - 1].to);
            [from, (from + to) / 2.0, to]
        };
        for row in &self.rows {
            for phrase in &row.phrases {
                let place = places(row, phrase);
                let [from, _, to] = place;
                let first = columns.at(from + 0.3 * unit);
                if first == columns.at((to - 0.3 * unit).max(from)) {
                    let words: Vec<_> = phrase.clone().collect();
                    alone[first].push((place, is_number(&join(row, &words))));
                }
            }
        }
        // Whether words stand like the others of a column.
        let fits = |row: &Row, phrase: Range<usize>, column: usize| {
            let others = &alone[column];
            if others.len() < 2 {
                return false;
            }
            let place = places(row, &phrase);
            let near = |edge: usize| {
                let is_near = |(other, _): &&([f32; 3], bool)| {
                    (other[edge] - place[edge]).abs() < 0.35 * unit
                };
                others.iter().filter(is_near).count()
            };
            let near = (0..3).map(near).max().unwrap_or(0);
            let numbers = others.iter().filter(|(_, is_number)| *is_number).count();
            let words: Vec<_> = phrase.collect();
            near >= 2 && near * 10 >= others.len() * 4
                || numbers * 10 >= others.len() * 6 && is_number(&join(row, &words))
        };
        let mut filled = Vec::new();
        for row in &self.rows {
            let mut cells: BTreeMap<usize, Piece> = BTreeMap::new();
            for phrase in &row.phrases {
                let mut parts = vec![phrase.clone()];
                for (index, cut) in columns.cuts().iter().enumerate() {
                    let column = index + 1;
                    let Some(part) = parts.last().cloned() else {
                        break;
                    };
                    let [first, last] = [&row.words[part.start], &row.words[part.end - 1]];
                    let is_crossed = (first.from + 0.2 * unit..last.to - 0.2 * unit)
                        .contains(&cut.middle())
                        || first.to <= cut.to && last.from >= cut.from;
                    if !is_crossed {
                        continue;
                    }
                    let gap = part.clone().skip(1).find(|at| {
                        let (end, start) = (row.words[at - 1].to, row.words[*at].from);
                        start.min(cut.to + 2.0) >= end.max(cut.from - 2.0)
                            || (cut.middle() - (end + start) / 2.0).abs() < 0.4 * unit
                    });
                    let Some(gap) = gap else { continue };
                    let is_wide = row.words[gap].from - row.words[gap - 1].to >= 0.5 * unit;
                    let before = fits(row, part.start..gap, column - 1);
                    let after = fits(row, gap..part.end, column);
                    let is_alone = row.phrases.len() == 1;
                    if is_wide || before && after || !is_alone && (before || after) {
                        parts.pop();
                        parts.extend([part.start..gap, gap..part.end]);
                    }
                }
                for part in parts {
                    let [from, middle, to] = places(row, &part);
                    let (mut first, mut last) =
                        (columns.at(from + 0.3 * unit), columns.at(to - 0.3 * unit));
                    if from + 0.3 * unit > to - 0.3 * unit {
                        (first, last) = (columns.at(middle), columns.at(middle));
                    }
                    let hits = |cells: &BTreeMap<usize, Piece>, first: usize, last: usize| {
                        let hits = cells.iter();
                        let hits = hits.filter(|(at, piece)| **at <= last && piece.last >= first);
                        hits.map(|(at, piece)| (*at, piece.last))
                            .collect::<Vec<_>>()
                    };
                    let mut hit = hits(&cells, first, last);
                    if !hit.is_empty() && (first != last || hit.iter().any(|(a, b)| a != b)) {
                        // There is little room; the middle decides.
                        (first, last) = (columns.at(middle), columns.at(middle));
                        hit = hits(&cells, first, last);
                    }
                    let mut words = Vec::new();
                    for (at, end) in hit {
                        (first, last) = (first.min(at), last.max(end));
                        words.extend(cells.remove(&at).into_iter().flat_map(|piece| piece.words));
                    }
                    words.extend(part);
                    cells.insert(first, Piece { last, words });
                }
            }
            filled.push(cells);
        }
        for (row, cells) in self.rows.iter_mut().zip(filled) {
            row.cells = cells;
        }
    }

    /// Finds the drawn lines that part rows.
    fn find_borders(&mut self, across: &[Rule]) {
        let (unit, columns) = (self.unit, &self.columns);
        let mut across = across.to_vec();
        across.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut starts = vec![0];
        let (Some(first), Some(last)) = (self.rows.first(), self.rows.last()) else {
            return;
        };
        let text = first.middle - 0.2 * first.height..last.middle + 0.2 * last.height;
        for rules in across.chunk_by(|a, b| b.at - a.at <= 0.35 * unit) {
            let covers = |column: usize| {
                let (low, high) = (columns.low(column), columns.high(column));
                let mut parts: Vec<_> = rules
                    .iter()
                    .map(|rule| (rule.from.max(low), rule.to.min(high)))
                    .collect();
                parts.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (mut sum, mut end) = (0.0, low);
                for (from, to) in parts {
                    sum += (to - from.max(end)).max(0.0);
                    end = end.max(to);
                }
                sum >= 0.55 * (high - low)
            };
            let covers: Vec<_> = (0..columns.count()).map(covers).collect();
            let at = rules.iter().map(|rule| rule.at).sum::<f32>() / rules.len() as f32;
            if covers.contains(&true) && text.contains(&at) {
                self.borders.push(Border {
                    covers,
                    rules: rules.to_vec(),
                });
                starts.push(self.rows.partition_point(|row| row.middle <= at));
            }
        }
        starts.push(self.rows.len());
        self.bands = starts.windows(2).map(|ends| ends[0]..ends[1]).collect();
    }

    /// Whether a line is drawn on the left of a column at some height.
    fn has_line(&self, column: usize, at: f32) -> bool {
        let edge = self.columns.low(column);
        self.down.iter().any(|rule| {
            (rule.at - edge).abs() < 0.5 * self.unit
                && (rule.from - 0.4 * self.unit..=rule.to + 0.4 * self.unit).contains(&at)
        })
    }

    /// Widens cells over columns that nothing parts from them there, and headings as far as
    /// the line under them goes.
    fn widen(&mut self) {
        let (count, unit) = (self.columns.count(), self.unit);
        let usual = |column: usize| {
            let rows = self.rows.iter();
            let drawn = rows.filter(|row| self.has_line(column, row.middle)).count();
            self.columns.is_drawn(column) && 2 * drawn >= self.rows.len()
        };
        let usual: Vec<_> = (0..count).map(usual).collect();
        let mut widened = Vec::new();
        for (band, range) in self.bands.iter().enumerate() {
            for index in range.clone() {
                let row = &self.rows[index];
                let mut cells = row.cells.clone();
                let is_free = |cells: &BTreeMap<usize, Piece>, column: usize| {
                    let mut before = cells.range(..=column);
                    before
                        .next_back()
                        .is_none_or(|(_, piece)| piece.last < column)
                };
                let is_open = |column: usize| usual[column] && !self.has_line(column, row.middle);
                for old in row.cells.keys().copied() {
                    let Some(mut piece) = cells.remove(&old) else {
                        continue;
                    };
                    let mut first = old;
                    while piece.last + 1 < count
                        && is_open(piece.last + 1)
                        && !cells.contains_key(&(piece.last + 1))
                    {
                        piece.last += 1;
                    }
                    while first > 0 && is_open(first) && is_free(&cells, first - 1) {
                        first -= 1;
                    }
                    let below = self
                        .borders
                        .get(band)
                        .map_or(&[][..], |border| &border.rules);
                    let is_heading = index * 10 < self.rows.len() * 6;
                    let ends = [piece.words.first(), piece.words.last()];
                    let [Some(start), Some(end)] = ends.map(|at| at.map(|at| &row.words[*at]))
                    else {
                        continue;
                    };
                    let (from, to) = (start.from, end.to);
                    for rule in below.iter().filter(|rule| {
                        is_heading
                            && rule.length() < 0.85 * self.width
                            && rule.from - 0.5 * unit <= from
                            && rule.to + 0.5 * unit >= to
                    }) {
                        let under = (0..count).filter(|column| {
                            let (low, high) =
                                (self.columns.low(*column), self.columns.high(*column));
                            rule.to.min(high) - rule.from.max(low) > 0.55 * (high - low)
                        });
                        let under: Vec<_> = under.collect();
                        if let (Some(&low), Some(&high)) = (under.first(), under.last()) {
                            while first > low && is_free(&cells, first - 1) {
                                first -= 1;
                            }
                            while piece.last < high && !cells.contains_key(&(piece.last + 1)) {
                                piece.last += 1;
                            }
                        }
                    }
                    cells.insert(first, piece);
                }
                widened.push(cells);
            }
        }
        for (row, cells) in self.rows.iter_mut().zip(widened) {
            row.cells = cells;
        }
    }

    /// Bands in which each line of text is a row of its own.
    fn dense_bands(&self) -> (Vec<bool>, usize) {
        let count = self.columns.count();
        let mut sizes: Vec<_> = self.bands.iter().map(ExactSizeIterator::len).collect();
        let biggest = (0..sizes.len())
            .rev()
            .max_by_key(|band| sizes[*band])
            .unwrap_or(0);
        sizes.retain(|size| *size > 0);
        sizes.sort_unstable();
        let most = sizes.last().copied().unwrap_or(0);
        let middle = sizes[(sizes.len() - 1) / 2] + sizes[sizes.len() / 2];
        let is_ruled = sizes.len() >= 4 && middle <= 6
            || sizes.len() >= 3 && most <= 2
            || sizes.len() >= 2 && most <= 1;
        let is_dense = |(band, rows): (usize, &Range<usize>)| {
            let size = rows.len();
            if size < 2 {
                return false;
            }
            let texts = |column: usize| {
                let there = rows.clone();
                let there = there.filter(|row| self.rows[*row].cells.contains_key(&column));
                there.collect::<Vec<_>>()
            };
            let numbers = |column: usize| {
                let text = |row: &usize| {
                    let text = self.text(*row, column);
                    is_number(&text) || is_empty_mark(&text)
                };
                texts(column).iter().filter(|row| text(row)).count()
            };
            // Whether the lines of a column look like one long text.
            let is_wrapped = |column: &usize| {
                let rows = texts(*column);
                let width = |row: &usize| {
                    let row = &self.rows[*row];
                    let words = &row.cells[column].words;
                    match (words.first(), words.last()) {
                        (Some(a), Some(b)) => row.words[*b].to - row.words[*a].from,
                        _ => 0.0,
                    }
                };
                let widest = rows.iter().map(width).fold(0.0, f32::max);
                let before = &rows[..rows.len().saturating_sub(1)];
                let long = before
                    .iter()
                    .filter(|row| width(row) > 0.7 * widest)
                    .count();
                let room = self.columns.high(*column) - self.columns.low(*column);
                widest > 0.6 * room
                    && long * 10 >= before.len() * 6
                    && numbers(*column) * 2 < rows.len()
            };
            let full: Vec<_> = (0..count)
                .filter(|column| texts(*column).len() >= 2.max((7 * size).div_ceil(10)))
                .collect();
            let of_numbers = full
                .iter()
                .filter(|column| numbers(**column) * 4 >= size * 3);
            let has_rows = size >= 3 && full.len() >= 2 && !full.iter().any(is_wrapped)
                || of_numbers.count() * 5 >= (2 * count).max(5);
            let is_heading = band < biggest && size <= 5 && !is_ruled;
            !is_heading && (has_rows || !is_ruled)
        };
        let dense = self.bands.iter().enumerate().map(is_dense).collect();
        (dense, biggest)
    }

    /// The rows of the table in each band, as rows of text.
    fn logical_rows(&self, dense: &[bool]) -> Vec<Vec<Vec<usize>>> {
        let steps = self.rows.windows(2);
        let pitch = median(steps.map(|pair| pair[1].middle - pair[0].middle).collect());
        let mut out = Vec::new();
        for (range, is_dense) in self.bands.iter().zip(dense) {
            let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
            for index in range.clone() {
                let Some(open) = rows.last_mut() else { break };
                let is_same = match open.last() {
                    None => true,
                    Some(_) if !is_dense => !self.divides(open, index),
                    Some(_) => self.goes_on(open, index, pitch),
                };
                match is_same {
                    true => open.push(index),
                    false => rows.push(vec![index]),
                }
            }
            out.push(rows);
        }
        out
    }

    /// Whether a row has several headings below a wide one.
    fn divides(&self, above: &[usize], row: usize) -> bool {
        let cells = &self.rows[row].cells;
        let mut wide = above.iter().flat_map(|row| &self.rows[*row].cells);
        wide.any(|(first, piece)| {
            let inside = cells.range(first..);
            piece.last > *first && inside.filter(|(_, part)| part.last <= piece.last).count() >= 2
        })
    }

    /// Whether the text of a row goes on with that of the one above.
    fn goes_on(&self, above: &[usize], row: usize, pitch: f32) -> bool {
        let Some(&last) = above.last() else {
            return true;
        };
        let (before, own) = (&self.rows[last], &self.rows[row]);
        let gap = own.middle - before.middle;
        let mut open: BTreeMap<usize, usize> = BTreeMap::new();
        for (first, piece) in above.iter().flat_map(|row| &self.rows[*row].cells) {
            let end = open.entry(*first).or_insert(piece.last);
            *end = piece.last.max(*end);
        }
        let is_below = |column: &usize| {
            let mut left = open.range(..=column);
            left.next_back().is_some_and(|(_, last)| last >= column)
        };
        let texts = || own.cells.keys().map(|column| self.text(row, *column));
        let is_open = |column: &usize| ends_open(&self.text(last, *column));
        gap < 1.5 * before.height.max(own.height)
            && own.cells.len() < open.len()
            && own.cells.len() * 2 <= self.columns.count().max(2)
            && own.cells.keys().all(is_below)
            && (gap < 0.8 * pitch
                || texts().all(|text| starts_low(&text))
                || own.cells.keys().any(is_open))
            && !texts().all(|text| is_number(&text))
    }

    /// Puts the rows of text into cells.
    fn finish(self) -> Table {
        let count = self.columns.count();
        let (dense, biggest) = self.dense_bands();
        let logical = self.logical_rows(&dense);
        let mut starts = vec![0];
        for rows in &logical {
            starts.push(starts[starts.len() - 1] + rows.len());
        }
        let mut cells: BTreeMap<(usize, usize), Draft> = BTreeMap::new();
        for (row, lines) in logical.iter().flatten().enumerate() {
            let mut open: Vec<(usize, Draft)> = Vec::new();
            for &line in lines {
                for (&first, piece) in &self.rows[line].cells {
                    let mut own = Draft {
                        rows: 1,
                        last: piece.last,
                        lines: Vec::new(),
                    };
                    let mut start = first;
                    let hits =
                        open.extract_if(.., |(at, cell)| *at <= piece.last && cell.last >= first);
                    for (at, cell) in hits {
                        start = start.min(at);
                        own.last = own.last.max(cell.last);
                        own.lines.extend(cell.lines);
                    }
                    own.lines.push((line, piece.words.clone()));
                    own.lines.sort_by_key(|(line, _)| *line);
                    open.push((start, own));
                }
            }
            cells.extend(open.into_iter().map(|(column, cell)| ((row, column), cell)));
        }
        for column in 0..count {
            let mut band = 0;
            while band < logical.len() {
                let mut end = band;
                while end < self.borders.len()
                    && !self.borders[end].covers[column]
                    && !dense[end]
                    && !dense[end + 1]
                {
                    end += 1;
                }
                let rows = starts[band]..starts[end + 1];
                let is_heading = end <= biggest;
                if end > band
                    && self.is_one(&cells, rows.clone(), column, end - band + 1, is_heading)
                    || end == band && logical[band].len() > 1 && !dense[band]
                {
                    join_down(&mut cells, rows, column);
                }
                band = end + 1;
            }
        }
        self.compact(cells, starts[starts.len() - 1])
    }

    /// Whether the texts of some bands that no line parts in a column are one cell.
    fn is_one(
        &self,
        cells: &BTreeMap<(usize, usize), Draft>,
        rows: Range<usize>,
        column: usize,
        bands: usize,
        is_heading: bool,
    ) -> bool {
        let own: Vec<_> = rows
            .clone()
            .filter_map(|row| Some((row, cells.get(&(row, column))?)))
            .collect();
        if own.len() < 2 {
            return true;
        }
        let text = |cell: &Draft| {
            let texts = cell.lines.iter();
            let texts = texts.map(|(row, words)| join(&self.rows[*row], words));
            texts.collect::<Vec<_>>().join(" ")
        };
        let is_drawn = |column: usize| self.columns.is_drawn(column);
        let inner = 1..self.columns.count();
        let is_grid = is_drawn(column) && is_drawn(column + 1)
            || inner.len() > 1 && 2 * inner.clone().filter(|c| is_drawn(*c)).count() >= inner.len();
        if !is_heading
            && !(is_grid && own.len() <= 4 && !own.iter().all(|(_, cell)| is_number(&text(cell))))
        {
            return false;
        }
        // One text in each band beside others that a line parts: here it was too faint.
        let height = |cell: &Draft| cell.lines.first().map(|(row, _)| self.rows[*row].middle);
        let is_level = |(row, cell): &(usize, &Draft)| {
            let mut others = cells.range((*row, 0)..(*row + 1, 0));
            cell.lines.len() == 1
                && others.any(|((_, at), other)| {
                    let mut lines = other.lines.iter().map(|(row, _)| self.rows[*row].middle);
                    let own = height(cell).unwrap_or(0.0);
                    *at != column && lines.any(|line| (line - own).abs() < 0.25 * self.unit)
                })
        };
        is_heading
            || own.len() != bands
            || !own.iter().all(is_level)
            || own.iter().skip(1).any(|(_, cell)| starts_low(&text(cell)))
    }

    /// Leaves out rows and columns without any cell, such as one between two lines of a frame.
    fn compact(&self, cells: BTreeMap<(usize, usize), Draft>, rows: usize) -> Table {
        let mut is_taken = [rows, self.columns.count()].map(|count| vec![false; count]);
        for ((row, column), cell) in &cells {
            is_taken[0][*row..row + cell.rows].fill(true);
            is_taken[1][*column..cell.last + 1].fill(true);
        }
        // How many are taken before each, and at the end how many in all.
        let [places, across] = is_taken.map(|is_taken| {
            let mut count = 0;
            let mut places = vec![0];
            for is_taken in is_taken {
                count += usize::from(is_taken);
                places.push(count);
            }
            places
        });
        let cells = cells.into_iter().map(|((row, column), cell)| Cell {
            rows: places[row]..places[row + cell.rows],
            columns: across[column]..across[cell.last + 1],
            lines: cell
                .lines
                .into_iter()
                .map(|(row, words)| {
                    let words = words
                        .into_iter()
                        .map(|word| self.rows[row].words[word].source);
                    words.collect()
                })
                .collect(),
        });
        Table {
            rows: places[places.len() - 1],
            columns: across[across.len() - 1],
            cells: cells.collect(),
        }
    }
}

/// Makes one cell of those of a column in some rows, unless a wider one is in the way.
fn join_down(cells: &mut BTreeMap<(usize, usize), Draft>, rows: Range<usize>, column: usize) {
    let own: Vec<_> = rows
        .clone()
        .filter(|row| cells.contains_key(&(*row, column)))
        .collect();
    let Some(first) = own.first() else { return };
    let last = cells[&(*first, column)].last;
    let is_free = |row: usize| {
        let mut others = cells.range((row, 0)..(row + 1, 0));
        others.all(|((_, at), cell)| *at == column || cell.last < column || *at > last)
    };
    let is_even = own.iter().all(|row| cells[&(*row, column)].last == last);
    if !is_even || !rows.clone().all(is_free) {
        return;
    }
    let parts = own.iter().filter_map(|row| cells.remove(&(*row, column)));
    let mut lines: Vec<_> = parts.flat_map(|cell| cell.lines).collect();
    lines.sort_by_key(|(line, _)| *line);
    let cell = Draft {
        rows: rows.len(),
        last,
        lines,
    };
    cells.insert((rows.start, column), cell);
}

fn join(row: &Row, words: &[usize]) -> String {
    let words = words.iter().map(|word| row.words[*word].text.as_str());
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of text 40 pixels apart, each with words that go from one place to another.
    fn strips(lines: &[&[(f32, f32, &str)]]) -> Vec<Strip> {
        let strip = |(index, words): (usize, &&[(f32, f32, &str)])| Strip {
            middle: 20.0 + 40.0 * index as f32,
            height: 26.0,
            words: words
                .iter()
                .enumerate()
                .map(|(at, &(from, to, text))| Word {
                    from,
                    to,
                    text: text.into(),
                    source: (index, at),
                })
                .collect(),
        };
        lines.iter().enumerate().map(strip).collect()
    }

    type Cell = (String, Range<usize>, Range<usize>);

    /// The size of the table, and the text, rows and columns of every cell.
    fn cells(lines: &[&[(f32, f32, &str)]], rules: [&[Rule]; 2]) -> ([usize; 2], Vec<Cell>) {
        let area = Frame {
            low: [0.0; 2],
            high: [400.0, 40.0 * lines.len() as f32],
        };
        let rules = rules.map(<[Rule]>::to_vec);
        let table = read(strips(lines), rules, &area).expect("this is a table");
        let cells = table.cells.into_iter().map(|cell| {
            let words = cell.lines.iter().flatten();
            let words = words.map(|(line, word)| lines[*line][*word].2);
            let text = words.collect::<Vec<_>>().join(" ");
            (text, cell.rows, cell.columns)
        });
        ([table.rows, table.columns], cells.collect())
    }

    fn rule(at: f32, from: f32, to: f32) -> Rule {
        Rule { at, from, to }
    }

    #[test]
    fn gaps_part_columns_and_a_heading_can_be_over_two() {
        let (size, cells) = cells(
            &[
                &[(0.0, 70.0, "Region"), (270.0, 330.0, "Sales")],
                &[(200.0, 250.0, "2025"), (350.0, 400.0, "2026")],
                &[
                    (0.0, 60.0, "North"),
                    (220.0, 250.0, "12"),
                    (370.0, 400.0, "15"),
                ],
                &[
                    (0.0, 65.0, "South"),
                    (73.0, 160.0, "America"),
                    (238.0, 250.0, "7"),
                    (388.0, 400.0, "9"),
                ],
                &[
                    (0.0, 45.0, "East"),
                    (220.0, 250.0, "31"),
                    (370.0, 400.0, "44"),
                ],
            ],
            [&[rule(40.0, 200.0, 400.0), rule(80.0, 0.0, 400.0)], &[]],
        );
        assert_eq!(size, [5, 3]);
        let has = |text: &str, rows, columns| {
            let cell = (text.to_owned(), rows, columns);
            assert!(cells.contains(&cell), "{cell:?} is not in {cells:?}");
        };
        has("Sales", 0..1, 1..3);
        has("2026", 1..2, 2..3);
        has("South America", 3..4, 0..1);
        has("9", 3..4, 2..3);
    }

    #[test]
    fn drawn_lines_keep_the_lines_of_a_cell_together() {
        let across = [0.0, 80.0, 160.0, 200.0, 240.0].map(|at| rule(at, 0.0, 400.0));
        let down = [0.0, 200.0, 400.0].map(|at| rule(at, 0.0, 240.0));
        let (size, cells) = cells(
            &[
                &[(10.0, 90.0, "Name"), (210.0, 290.0, "Address")],
                &[(10.0, 60.0, "and"), (68.0, 130.0, "age")],
                &[
                    (10.0, 60.0, "Ana,"),
                    (68.0, 95.0, "31"),
                    (210.0, 300.0, "Calle"),
                ],
                &[(210.0, 260.0, "Sol"), (268.0, 285.0, "4")],
                &[(10.0, 60.0, "Luis"), (210.0, 300.0, "Madrid")],
                &[(10.0, 60.0, "Eva"), (210.0, 300.0, "Lugo")],
            ],
            [&across, &down],
        );
        assert_eq!(size, [4, 2]);
        let expected = [
            ("Name and age", 0..1, 0..1),
            ("Address", 0..1, 1..2),
            ("Ana, 31", 1..2, 0..1),
            ("Calle Sol 4", 1..2, 1..2),
            ("Luis", 2..3, 0..1),
            ("Madrid", 2..3, 1..2),
            ("Eva", 3..4, 0..1),
            ("Lugo", 3..4, 1..2),
        ];
        let expected = expected.map(|(text, rows, columns)| (text.to_owned(), rows, columns));
        assert_eq!(cells, expected);
    }

    #[test]
    fn text_in_one_column_is_no_table() {
        let line: &[(f32, f32, &str)] = &[(0.0, 180.0, "Some"), (188.0, 400.0, "words")];
        let area = Frame {
            low: [0.0; 2],
            high: [400.0, 160.0],
        };
        assert!(read(strips(&[line; 4]), [Vec::new(), Vec::new()], &area).is_none());
        // Something beside one of the lines makes no column of it.
        let line: &[(f32, f32, &str)] = &[(0.0, 180.0, "Office")];
        let marked: &[(f32, f32, &str)] = &[(0.0, 180.0, "Office"), (380.0, 392.0, "A")];
        let lines = strips(&[line, marked, line, line]);
        assert!(read(lines, [Vec::new(), Vec::new()], &area).is_none());
    }
}
