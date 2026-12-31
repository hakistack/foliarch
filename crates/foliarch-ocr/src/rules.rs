//! Finds drawn lines in the picture of a table, and the ink of its words.

use crate::frame::{Frame, Straight, X, Y};
use crate::view::View;

/// How much darker or lighter a line is than what is around it, of 255.
const CONTRAST: f32 = 14.0;
/// How much of a line can be missing.
const SOLID: f32 = 0.95;
/// Rows of pixels between two parts of one line.
const BREAK: usize = 3;
/// Most lines in one direction. Pictures and patterns have more.
const MAX_RULES: usize = 4000;

/// A straight line along an edge of the page: where it is across, and from where to where
/// it goes.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub at: f32,
    pub from: f32,
    pub to: f32,
}

impl Rule {
    pub fn length(&self) -> f32 {
        self.to - self.from
    }
}

/// Brightness of a part of the straightened page, row by row.
pub struct Ink {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

impl Ink {
    /// Takes one sample for each `step` pixels of the page.
    pub fn new(view: &View, straight: &Straight, area: &Frame, step: f32) -> Self {
        let size = [area.width(), area.height()].map(|size| (size / step).ceil().max(1.0) as usize);
        let pixels = view.sample(&straight.grid(area.low, [step, step], size));
        let values = pixels
            .iter()
            .map(|[r, g, b]| 0.299 * r + 0.587 * g + 0.114 * b);
        Self {
            width: size[X],
            height: size[Y],
            values: values.collect(),
        }
    }

    /// Exchanges rows and columns.
    fn turned(&self) -> Self {
        let column = |x| (0..self.height).map(move |y| self.values[y * self.width + x]);
        Self {
            width: self.height,
            height: self.width,
            values: (0..self.width).flat_map(column).collect(),
        }
    }

    fn row(&self, y: usize) -> &[f32] {
        &self.values[y * self.width..(y + 1) * self.width]
    }

    /// The brightness around every pixel: means of squares with a side, and what lies
    /// between their middles.
    fn paper(&self, side: usize) -> Vec<f32> {
        let count = |size: usize| (size / side).max(1);
        let (columns, rows) = (count(self.width), count(self.height));
        let mut means = vec![(0.0, 0.0_f32); columns * rows];
        for y in 0..self.height {
            let row = y * rows / self.height * columns;
            for (x, value) in self.row(y).iter().enumerate() {
                let (sum, count) = &mut means[row + x * columns / self.width];
                *sum += value;
                *count += 1.0;
            }
        }
        // The two squares next to a place, and how much the second one counts.
        let between = |at: usize, size: usize, count: usize| {
            let place = ((at as f32 + 0.5) * count as f32 / size as f32 - 0.5).max(0.0);
            let first = (place as usize).min(count - 1);
            (first, (first + 1).min(count - 1), place.fract())
        };
        let across: Vec<_> = (0..self.width)
            .map(|x| between(x, self.width, columns))
            .collect();
        let mut out = Vec::with_capacity(self.values.len());
        for y in 0..self.height {
            let (top, bottom, down) = between(y, self.height, rows);
            let mean = |row: usize, column: usize| {
                let (sum, count) = means[row * columns + column];
                sum / count.max(1.0)
            };
            out.extend(across.iter().map(|&(left, right, along)| {
                let part = |row| mean(row, left) * (1.0 - along) + mean(row, right) * along;
                part(top) * (1.0 - down) + part(bottom) * down
            }));
        }
        out
    }

    /// Drawn lines across and down, for letters of a size.
    pub fn rules(&self, unit: f32) -> [Vec<Rule>; 2] {
        let (across, down) = rayon::join(
            || self.level_rules(unit, (1.8 * unit).max(20.0) as usize),
            || self.turned().level_rules(unit, unit.max(14.0) as usize),
        );
        [across, down]
    }

    fn level_rules(&self, unit: f32, least: usize) -> Vec<Rule> {
        let paper = self.paper((unit as usize).max(6));
        let mut out = Vec::new();
        // Dark lines, then light ones.
        for sign in [1.0, -1.0] {
            let strokes = self.strokes(least, |index| {
                sign * (paper[index] - self.values[index]) > CONTRAST
            });
            let is_thin = |stroke: &Stroke| {
                let thickness = stroke.rows[1] - stroke.rows[0] + 1;
                thickness as f32 <= (0.35 * unit).max(4.0)
            };
            let strokes: Vec<_> = strokes.into_iter().filter(is_thin).collect();
            if strokes.len() >= MAX_RULES {
                continue;
            }
            let strokes = strokes
                .iter()
                .filter(|stroke| self.stands_out(stroke, sign, unit));
            out.extend(strokes.map(|stroke| Rule {
                at: (stroke.rows[0] + stroke.rows[1] + 1) as f32 / 2.0,
                from: stroke.columns[0] as f32,
                to: stroke.columns[1] as f32,
            }));
        }
        out
    }

    /// Long runs of pixels that are part of a line.
    fn strokes(&self, least: usize, is_line: impl Fn(usize) -> bool) -> Vec<Stroke> {
        let mut out: Vec<Stroke> = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        let enough = (SOLID * least as f32).ceil() as usize;
        for y in 0..self.height {
            open.retain(|index| y - out[*index].rows[1] <= BREAK);
            let mut run: Option<[usize; 2]> = None;
            let mut runs = Vec::new();
            let is_line = |x: usize| is_line(y * self.width + x);
            let mut sum = (0..least.min(self.width)).filter(|x| is_line(*x)).count();
            for x in 0..(self.width + 1).saturating_sub(least) {
                if x > 0 {
                    sum += usize::from(is_line(x + least - 1));
                    sum -= usize::from(is_line(x - 1));
                }
                match (&mut run, sum >= enough) {
                    (Some(run), true) => run[1] = x + least,
                    (None, true) => run = Some([x, x + least]),
                    (_, false) => runs.extend(run.take()),
                }
            }
            runs.extend(run);
            for run in runs {
                let is_same = |index: &&usize| {
                    let [from, to] = out[**index].columns;
                    run[0] <= to + 8 && from <= run[1] + 8
                };
                match open.iter().find(is_same) {
                    Some(&index) => {
                        let stroke = &mut out[index];
                        stroke.rows[1] = y;
                        stroke.columns[0] = stroke.columns[0].min(run[0]);
                        stroke.columns[1] = stroke.columns[1].max(run[1]);
                    }
                    None => {
                        open.push(out.len());
                        out.push(Stroke {
                            rows: [y, y],
                            columns: run,
                        });
                    }
                }
            }
        }
        out
    }

    /// Whether both sides of a line differ from it. The white between two lines of text
    /// and the edge of a dark area are no lines.
    fn stands_out(&self, stroke: &Stroke, sign: f32, unit: f32) -> bool {
        let [top, bottom] = stroke.rows;
        let [from, to] = stroke.columns;
        let reach = ((0.12 * unit) as usize).max(2);
        let sides = [
            top.saturating_sub(reach + 1)..top.saturating_sub(1),
            (bottom + 2).min(self.height)..(bottom + 2 + reach).min(self.height),
        ];
        let line = |x: usize| {
            let column = (top..=bottom).map(|y| sign * self.values[y * self.width + x]);
            column.fold(f32::MAX, f32::min)
        };
        let line: Vec<_> = (from..to).map(line).collect();
        sides
            .into_iter()
            .filter(|side| !side.is_empty())
            .all(|side| {
                let differs = |x: &usize| {
                    let sum: f32 = side.clone().map(|y| self.values[y * self.width + x]).sum();
                    sign * sum / side.len() as f32 - line[x - from] > 12.0
                };
                (from..to).filter(differs).count() * 10 >= (to - from) * 7
            })
    }

    /// Which columns of a band have ink, from `area.low` on.
    pub fn columns(&self, area: &Frame) -> Vec<bool> {
        let clamp = |v: f32, size: usize| (v.max(0.0) as usize).min(size);
        let [from, to] = [area.low[X], area.high[X]].map(|x| clamp(x, self.width));
        let [top, bottom] = [area.low[Y], area.high[Y]].map(|y| clamp(y, self.height));
        if to < from + 4 || bottom < top + 4 {
            return Vec::new();
        }
        let band = || (top..bottom).flat_map(|y| &self.row(y)[from..to]);
        // How many pixels have each brightness.
        let mut shades = [0_usize; 256];
        for value in band() {
            shades[usize::from(*value as u8)] += 1;
        }
        let count = (to - from) * (bottom - top);
        let share = |share: f32| {
            let mut left = ((count - 1) as f32 * share) as usize;
            let is_there = |of_shade: &usize| {
                let is_there = left < *of_shade;
                left = left.saturating_sub(*of_shade);
                is_there
            };
            shades.iter().position(is_there).unwrap_or(255) as f32
        };
        let (dark, paper, light) = (share(0.03), share(0.5), share(0.97));
        let least = (0.35 * (paper - dark).max(light - paper)).max(18.0);
        let mut counts = vec![0; to - from];
        for (index, value) in band().enumerate() {
            counts[index % (to - from)] += usize::from((value - paper).abs() > least);
        }
        let enough = ((0.05 * (bottom - top) as f32).ceil() as usize).max(1);
        counts.iter().map(|count| *count >= enough).collect()
    }

    /// Ink in a line of text that is in none of its words, nor in lines drawn down.
    pub fn loose(&self, line: &Frame, words: &[[f32; 2]], down: &[Rule], unit: f32) -> Vec<Frame> {
        let low = line.low[X].max(0.0).floor();
        let mut marks = self.columns(line);
        let mut clear = |from: f32, to: f32| {
            let place = |v: f32| ((v - low).max(0.0) as usize).min(marks.len());
            let range = place(from)..place(to).max(place(from));
            marks[range].fill(false);
        };
        for [from, to] in words {
            clear(from - 0.25 * unit, to + 0.25 * unit);
        }
        let middle = (line.low[Y] + line.high[Y]) / 2.0;
        for rule in down
            .iter()
            .filter(|rule| (rule.from..rule.to).contains(&middle))
        {
            clear(rule.at - 0.2 * unit, rule.at + 0.2 * unit);
        }
        let marks: Vec<_> = (0..marks.len()).filter(|at| marks[*at]).collect();
        let runs = marks.chunk_by(|a, b| (b - a) as f32 <= 0.6 * unit);
        let blots = runs.filter_map(|run| {
            let (from, to) = (*run.first()?, run.last()? + 1);
            let area = Frame {
                low: [low + from as f32, line.low[Y]],
                high: [low + to as f32, line.high[Y]],
            };
            let turned = self.turned_part(&area);
            let whole = Frame {
                low: [0.0; 2],
                high: [turned.width as f32, turned.height as f32],
            };
            let marks = turned.columns(&whole);
            let top = marks.iter().position(|mark| *mark)?;
            let bottom = marks.iter().rposition(|mark| *mark)? + 1;
            let start = line.low[Y].max(0.0).floor();
            Some(Frame {
                low: [area.low[X], start + top as f32],
                high: [area.high[X], start + bottom as f32],
            })
        });
        blots.collect()
    }

    fn turned_part(&self, area: &Frame) -> Self {
        let clamp = |v: f32, size: usize| (v.max(0.0) as usize).min(size);
        let [from, to] = [area.low[X], area.high[X]].map(|x| clamp(x, self.width));
        let [top, bottom] = [area.low[Y], area.high[Y]].map(|y| clamp(y, self.height));
        let rows = top..bottom.max(top);
        let values = rows.clone().flat_map(|y| &self.row(y)[from..to.max(from)]);
        Self {
            width: to.saturating_sub(from),
            height: rows.len(),
            values: values.copied().collect(),
        }
        .turned()
    }
}

/// A run of pixels over some rows; the last column is not part of it.
#[derive(Debug)]
struct Stroke {
    rows: [usize; 2],
    columns: [usize; 2],
}
