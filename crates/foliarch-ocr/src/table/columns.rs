//! Finds where the columns of a table are.

use super::Row;
use crate::frame::{Frame, X, Y};
use crate::rules::Rule;

/// What a cut costs. A cut through a phrase costs about 1 for each row.
const CUT: f32 = 0.8;
/// Pixels between two places that are examined.
const STEP: f32 = 2.0;
/// Most places that a cut can have.
const MAX_ROOMS: usize = 150;

/// The room in which columns can be parted.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    pub from: f32,
    pub to: f32,
    /// Whether a line is drawn there.
    pub is_drawn: bool,
}

impl Cut {
    pub fn middle(&self) -> f32 {
        (self.from + self.to) / 2.0
    }
}

/// Columns between cuts.
#[derive(Debug)]
pub struct Columns {
    cuts: Vec<Cut>,
    low: f32,
    high: f32,
}

impl Columns {
    pub fn new(cuts: Vec<Cut>, low: f32, high: f32) -> Self {
        Self { cuts, low, high }
    }

    pub fn cuts(&self) -> &[Cut] {
        &self.cuts
    }

    pub fn count(&self) -> usize {
        self.cuts.len() + 1
    }

    /// The column at a place.
    pub fn at(&self, x: f32) -> usize {
        self.cuts.partition_point(|cut| cut.middle() <= x)
    }

    /// The left edge of a column.
    pub fn low(&self, column: usize) -> f32 {
        let cut = column.checked_sub(1).and_then(|index| self.cuts.get(index));
        cut.map_or(self.low, Cut::middle)
    }

    pub fn high(&self, column: usize) -> f32 {
        self.cuts.get(column).map_or(self.high, Cut::middle)
    }

    /// Whether the left edge of a column is a drawn line. Those of the table count as such.
    pub fn is_drawn(&self, column: usize) -> bool {
        let cut = column.checked_sub(1).and_then(|index| self.cuts.get(index));
        cut.is_none_or(|cut| cut.is_drawn)
    }
}

/// A gap between two phrases of a row, and what it costs when no cut goes through it.
struct Gap {
    from: f32,
    to: f32,
    weight: f32,
}

impl Gap {
    fn has(&self, x: f32) -> bool {
        (self.from..=self.to).contains(&x)
    }
}

/// A place for a cut and what it costs there.
#[derive(Clone, Copy)]
struct Room {
    from: f32,
    to: f32,
    cost: f32,
}

/// Finds the cheapest cuts: drawn lines, and between them as few as possible that go
/// through as many gaps and as few phrases as possible.
pub fn cuts(rows: &[Row], down: &[Rule], area: &Frame, unit: f32) -> Vec<Cut> {
    let (low, high) = (area.low[X], area.high[X]);
    let drawn = drawn(down, area, unit);
    let count = ((high - low) / STEP) as usize + 2;
    let place = |index: usize| low + STEP * index as f32;
    // What it costs to cut at each place.
    let mut costs = vec![0.0; count];
    let mut gaps = Vec::new();
    for row in rows {
        // Titles may go over all columns.
        let weight = if row.phrases.len() == 1 { 0.15 } else { 1.0 };
        for phrase in &row.phrases {
            let words = &row.words[phrase.clone()];
            let [Some(first), Some(last)] = [words.first(), words.last()] else {
                continue;
            };
            let inside = first.from + 0.2 * unit..last.to - 0.2 * unit;
            let is_gap = |x: f32| {
                words.windows(2).any(|pair| {
                    let [end, start] = [pair[0].to, pair[1].from];
                    start - end >= 0.35 * unit && (end - STEP..=start + STEP).contains(&x)
                })
            };
            let from = ((inside.start - low) / STEP).max(0.0) as usize;
            for (index, cost) in costs.iter_mut().enumerate().skip(from) {
                let x = place(index);
                if x >= inside.end {
                    break;
                }
                if x > inside.start {
                    *cost += if is_gap(x) { 0.4 * weight } else { weight };
                }
            }
        }
        gaps.extend(row.phrases.windows(2).map(|pair| {
            let (from, to) = (row.words[pair[0].end - 1].to, row.words[pair[1].start].from);
            let weight = (((to - from) / unit - 0.45) / 0.55).clamp(0.15, 1.0);
            Gap { from, to, weight }
        }));
    }
    let mut out: Vec<_> = drawn
        .iter()
        .map(|&at| Cut {
            from: at,
            to: at,
            is_drawn: true,
        })
        .collect();
    let mut ends = vec![low - unit];
    ends.extend(&drawn);
    ends.push(high + unit);
    let near = 0.3 * unit;
    gaps.retain(|gap| {
        !drawn
            .iter()
            .any(|x| (gap.from - near..=gap.to + near).contains(x))
    });
    for ends in ends.windows(2) {
        let is_here = |gap: &&Gap| gap.from >= ends[0] - near && gap.to <= ends[1] + near;
        let gaps: Vec<_> = gaps.iter().filter(is_here).collect();
        let rooms = rooms(&costs, place, &gaps, unit);
        out.extend(cheapest(&rooms, &gaps).into_iter().map(|room| Cut {
            from: room.from,
            to: room.to,
            is_drawn: false,
        }));
    }
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// Where long lines are drawn down the table.
fn drawn(down: &[Rule], area: &Frame, unit: f32) -> Vec<f32> {
    let mut down = down.to_vec();
    down.sort_by(|a, b| a.at.total_cmp(&b.at));
    let groups = down.chunk_by(|a, b| b.at - a.at <= 0.5 * unit);
    let inside = area.low[X] + 0.5 * unit..area.high[X] - 0.5 * unit;
    groups
        .filter_map(|group| {
            let at = group.iter().map(|rule| rule.at).sum::<f32>() / group.len() as f32;
            let length: f32 = group.iter().map(Rule::length).sum();
            let least = (0.3 * (area.high[Y] - area.low[Y])).min(8.0 * unit);
            (length >= least && inside.contains(&at)).then_some(at)
        })
        .collect()
}

/// Parts of gaps in which a cut costs the same.
fn rooms(costs: &[f32], place: impl Fn(usize) -> f32, gaps: &[&Gap], unit: f32) -> Vec<Room> {
    let is_inside = |index: &usize| gaps.iter().any(|gap| gap.has(place(*index)));
    let inside: Vec<_> = (0..costs.len()).filter(is_inside).collect();
    let runs = inside.chunk_by(|a, b| a + 1 == *b && (costs[*a] - costs[*b]).abs() < 1e-3);
    let rooms: Vec<_> = runs
        .filter_map(|run| {
            let (from, to) = (place(*run.first()?), place(*run.last()?));
            // Of two places that cost the same, the wider one is better.
            let cost = costs[run[0]] - 0.02 * ((to - from) / unit).min(5.0);
            Some(Room { from, to, cost })
        })
        .collect();
    // Only places that are better than those beside them matter.
    let is_best = |index: &usize| {
        let own = &rooms[*index];
        let beside = [index.checked_sub(1), Some(index + 1)];
        let mut beside = beside.into_iter().flatten().filter_map(|at| rooms.get(at));
        beside.all(|other| {
            let is_apart = other.to < own.from - 1.5 * STEP || other.from > own.to + 1.5 * STEP;
            is_apart || other.cost >= own.cost
        })
    };
    let mut best: Vec<_> = (0..rooms.len())
        .filter(is_best)
        .map(|at| rooms[at])
        .collect();
    if best.len() > MAX_ROOMS {
        best.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        best.truncate(MAX_ROOMS);
        best.sort_by(|a, b| a.from.total_cmp(&b.from));
    }
    best
}

/// The rooms with the least cost together with the gaps that no cut goes through.
fn cheapest(rooms: &[Room], gaps: &[&Gap]) -> Vec<Room> {
    // Before the first and after the last room nothing is cut.
    let middle = |index: usize| match index.checked_sub(1) {
        None => f32::MIN,
        Some(at) => rooms
            .get(at)
            .map_or(f32::MAX, |room| (room.from + room.to) / 2.0),
    };
    let missed = |from: f32, to: f32| -> f32 {
        let gaps = gaps.iter().filter(|gap| gap.from > from && gap.to < to);
        gaps.map(|gap| gap.weight).sum()
    };
    let mut best: Vec<(f32, usize)> = vec![(0.0, 0)];
    for index in 1..=rooms.len() + 1 {
        let own = rooms.get(index - 1).map_or(0.0, |room| room.cost + CUT);
        let costs = best.iter().enumerate().map(|(before, (cost, _))| {
            let cost = cost + own + missed(middle(before), middle(index));
            (cost, before)
        });
        best.extend(costs.min_by(|a, b| a.0.total_cmp(&b.0)));
    }
    let mut out = Vec::new();
    let mut at = best.last().map_or(0, |(_, before)| *before);
    while let Some(room) = at.checked_sub(1).and_then(|index| rooms.get(index)) {
        out.push(*room);
        at = best[at].1;
    }
    out
}
