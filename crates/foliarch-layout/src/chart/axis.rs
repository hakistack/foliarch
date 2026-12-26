//! Axes with their ticks, labels and grid lines.
//!
//! The arrangement of labels follows `VCartesianAxis.cxx` of LibreOffice.

use foliarch_core::Result;
use foliarch_core::calendar::{EPOCH_1904, date, first_of_month};
use foliarch_core::chart::{
    Axis, AxisKind, Categories, Category, Crossing, DateUnit, LabelFit, LabelPlace,
};
use foliarch_core::drawing::Stroke;

use super::MM;
use super::scale::Scale;
use super::scene::Scene;
use super::text::{Block, Painter, Place};
use crate::display::Area;
use foliarch_calc::value_format::format_number;

/// Most ticks of an axis of categories or dates.
const MAX_TICKS: usize = 500;

/// Length of ticks, and their distance from labels.
const MAJOR_TICK: f32 = 150.0 * MM;
const MINOR_TICK: f32 = 100.0 * MM;
const LABEL_GAP: f32 = 100.0 * MM;

/// Widest name on two lines, as a share of the width of its category. In
/// Microsoft's picture one of 1.08 is whole, and another letter that would make
/// 1.17 is left out.
const STAGGERED: f32 = 1.15;

/// Narrowest categories with names on two lines, as a share of the size of the
/// text. Shorter ones would leave little more than dots.
const LEAST_STAGGERED: f32 = 4.0;

/// Positions along the axis of categories.
#[derive(Clone, Debug)]
pub(super) enum Positions {
    Names {
        count: usize,
        between: bool,
        reversed: bool,
    },
    Dates {
        /// First and last date in the base unit.
        first: i64,
        last: i64,
        unit: DateUnit,
        between: bool,
        reversed: bool,
        /// Dates of the points.
        dates: Vec<Option<i64>>,
    },
    Values(Scale),
}

impl Positions {
    pub fn new(axis: &Axis, categories: &Categories, count: usize, date_1904: bool) -> Self {
        let names = |between| Self::Names {
            count: count.max(1),
            between,
            reversed: axis.reversed,
        };
        match axis.kind {
            AxisKind::Value => Self::Values(Scale::default()),
            AxisKind::Category { between } => names(between),
            AxisKind::Date { between } => {
                dates(axis, categories, between, date_1904).unwrap_or_else(|| names(between))
            }
        }
    }

    pub fn is_reversed(&self) -> bool {
        match self {
            Self::Names { reversed, .. } | Self::Dates { reversed, .. } => *reversed,
            Self::Values(scale) => scale.position(scale.limits().0) == Some(1.0),
        }
    }

    /// Number of categories, and the free space before the first one.
    fn extent(&self) -> (f64, f64) {
        let (count, between) = match self {
            Self::Names { count, between, .. } => (*count as f64, *between),
            Self::Dates {
                first,
                last,
                between,
                ..
            } => (last.saturating_sub(*first) as f64 + 1.0, *between),
            Self::Values(_) => (1.0, true),
        };
        match between {
            true => (count, 0.5),
            false => ((count - 1.0).max(1.0), 0.0),
        }
    }

    fn at(&self, distance: f64) -> f64 {
        let part = distance / self.extent().0;
        if self.is_reversed() { 1.0 - part } else { part }
    }

    /// Position of the point with this index.
    pub fn point(&self, index: usize) -> Option<f64> {
        let before = self.extent().1;
        match self {
            Self::Names { count, .. } => (index < *count).then(|| self.at(index as f64 + before)),
            Self::Dates {
                first, last, dates, ..
            } => {
                let date = dates.get(index).copied().flatten()?;
                (*first..=*last)
                    .contains(&date)
                    .then(|| self.at((date - first) as f64 + before))
            }
            Self::Values(scale) => scale.position(index as f64 + 1.0),
        }
    }

    /// Number that stands for a point in calculations. Categories count from
    /// 1.
    pub fn number(&self, index: usize) -> Option<f64> {
        match self {
            Self::Dates { first, dates, .. } => {
                let date = dates.get(index).copied().flatten()?;
                Some((date - first) as f64 + 1.0)
            }
            _ => Some(index as f64 + 1.0),
        }
    }

    /// Position of such a number.
    pub fn of_number(&self, number: f64) -> Option<f64> {
        match self {
            Self::Values(scale) => scale.position(number),
            _ => Some(
                self.at(number - 1.0 + self.extent().1)
                    .clamp(-1000.0, 1000.0),
            ),
        }
    }

    /// Width of a category.
    pub fn slot(&self) -> f64 {
        1.0 / self.extent().0
    }

    /// Ends of categories, or their middles if they are on ticks.
    fn ticks(&self, axis: &Axis) -> Vec<f64> {
        match self {
            Self::Values(scale) => positions(scale, &scale.ticks()),
            Self::Names { count, between, .. } => {
                let last = count - usize::from(!between);
                let step = last.div_ceil(MAX_TICKS).max(1);
                (0..=last)
                    .step_by(step)
                    .map(|i| self.at(i as f64))
                    .collect()
            }
            Self::Dates { first, between, .. } => {
                let dates = self.date_steps(axis, axis.major, axis.units.major);
                let mut ticks: Vec<f64> = dates
                    .iter()
                    .map(|date| self.at((date - first) as f64))
                    .collect();
                if *between {
                    ticks.push(self.at(self.extent().0));
                }
                ticks
            }
        }
    }

    /// Dates at equal distances, in the base unit.
    fn date_steps(&self, axis: &Axis, step: Option<f64>, step_unit: DateUnit) -> Vec<i64> {
        let Self::Dates {
            first, last, unit, ..
        } = self
        else {
            return Vec::new();
        };
        let step = match step {
            Some(step) if step_unit >= *unit => step.clamp(1.0, 1e6) as i64,
            _ => 1,
        };
        let span = last.saturating_sub(*first);
        let days = match step_unit {
            _ if axis.major.is_none() => 1,
            DateUnit::Day => 1,
            DateUnit::Month if *unit == DateUnit::Day => 28,
            DateUnit::Year if *unit == DateUnit::Day => 365,
            DateUnit::Year if *unit == DateUnit::Month => 12,
            _ => 1,
        };
        let least = span / (MAX_TICKS as i64 * days) + 1;
        let step = step.max(least);
        let months = match (unit, step_unit) {
            (DateUnit::Day, DateUnit::Month) => step,
            (DateUnit::Day, DateUnit::Year) => step * 12,
            _ => 0,
        };
        if months > 0 && axis.major.is_some() {
            let (year, month, day) = date(*first);
            let start = year * 12 + i64::from(month) - 1;
            return (0..MAX_TICKS as i64)
                .map(|i| {
                    let month = start + i * months;
                    let first =
                        first_of_month(month.div_euclid(12), month.rem_euclid(12) as u32 + 1);
                    first + i64::from(day.min(28)) - 1
                })
                .take_while(|date| date <= last)
                .collect();
        }
        let step = match (unit, step_unit) {
            (DateUnit::Month, DateUnit::Year) if axis.major.is_some() => step * 12,
            _ => step,
        };
        (0..=(span / step).min(MAX_TICKS as i64))
            .map(|i| first + i * step)
            .collect()
    }
}

/// Positions of dates, if all names of categories are dates.
fn dates(axis: &Axis, names: &Categories, between: bool, date_1904: bool) -> Option<Positions> {
    let shift = if date_1904 { EPOCH_1904 } else { 0 };
    // Points without a date have no place, but any other text makes names of
    // all dates.
    let days: Option<Vec<Option<i64>>> = names
        .names
        .iter()
        .map(|name| match name {
            Category::Number(v) if (0.0..2_958_466.0).contains(v) => Some(Some(*v as i64 + shift)),
            Category::Text(text) if text.is_empty() => Some(None),
            _ => None,
        })
        .collect();
    let days = days?;
    let known: Vec<i64> = days.iter().flatten().copied().collect();
    if known.is_empty() {
        return None;
    }
    let unit = axis.units.base.unwrap_or_else(|| resolution(&known));
    let number = |days: i64| {
        let (year, month, _) = date(days);
        match unit {
            DateUnit::Day => days,
            DateUnit::Month => year * 12 + i64::from(month) - 1,
            DateUnit::Year => year,
        }
    };
    let limit = |value: Option<f64>| {
        let value = value.filter(|v| (0.0..2_958_466.0).contains(v))?;
        Some(number(value as i64 + shift))
    };
    let dates: Vec<_> = days.into_iter().map(|days| days.map(number)).collect();
    let first = limit(axis.min).or(dates.iter().flatten().min().copied())?;
    let last = limit(axis.max).or(dates.iter().flatten().max().copied())?;
    Some(Positions::Dates {
        first,
        last: last.max(first),
        unit,
        between,
        reversed: axis.reversed,
        dates,
    })
}

/// The largest unit in which all dates differ
/// (`calculateTimeResolutionOnXAxis`).
fn resolution(days: &[i64]) -> DateUnit {
    let mut sorted = days.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let least = sorted.windows(2).map(|pair| pair[1] - pair[0]).min();
    match least {
        Some(365..) => DateUnit::Year,
        Some(28..) => DateUnit::Month,
        _ => DateUnit::Day,
    }
}

fn positions(scale: &Scale, values: &[f64]) -> Vec<f64> {
    values.iter().filter_map(|v| scale.position(*v)).collect()
}

/// The two scales of a pair of axes, and the area they span.
#[derive(Clone, Debug)]
pub(super) struct Grid {
    pub x: Positions,
    pub y: Scale,
    /// Whether categories run upwards instead of to the right.
    pub swapped: bool,
    pub area: Area,
    /// Projection of a three-dimensional chart, which `area` surrounds.
    pub scene: Option<Scene>,
}

impl Grid {
    /// The place of a position along each axis.
    pub fn at(&self, x: f64, y: f64) -> [f32; 2] {
        self.at_depth(x, y, 1.0)
    }

    /// A position in the box of a three-dimensional chart.
    pub fn unit(&self, x: f64, y: f64, depth: f64) -> [f64; 3] {
        match self.swapped {
            true => [y, x, depth],
            false => [x, y, depth],
        }
    }

    /// The place of a position between the back, 0, and the front, 1.
    pub fn at_depth(&self, x: f64, y: f64, depth: f64) -> [f32; 2] {
        let [right, up, _] = self.unit(x, y, depth);
        if let Some(scene) = &self.scene {
            return scene.at([right, up, depth]);
        }
        [
            self.area.x + right as f32 * self.area.width,
            self.area.y + (1.0 - up as f32) * self.area.height,
        ]
    }

    pub fn is_y_reversed(&self) -> bool {
        self.y.position(self.y.limits().0) == Some(1.0)
    }
}

/// A name or number at an axis.
struct Label {
    /// Position along the axis.
    at: f64,
    block: Block,
    /// Distance from the line of labels next to the axis.
    away: f32,
}

/// An axis whose labels are arranged.
pub(super) struct View<'c> {
    pub axis: &'c Axis,
    is_x: bool,
    pub is_horizontal: bool,
    /// Positions of the line and of the labels along the other axis.
    line: f64,
    label_line: f64,
    /// Position of the labels between the back and the front.
    depth: f64,
    /// Whether labels are towards the end of the other axis.
    high: bool,
    pub ticks: Vec<f64>,
    pub minor_ticks: Vec<f64>,
    labels: Vec<Label>,
    degrees: f32,
    /// Outer levels of categories: ends of the groups, and labels.
    levels: Vec<(Vec<f64>, Vec<Label>)>,
}

/// How labels are arranged.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    /// On one line each, to estimate the room they need.
    Estimate,
    Final,
}

impl<'c> View<'c> {
    fn place(&self) -> Place {
        match (self.is_horizontal, self.high) {
            (true, false) => Place::Below,
            (true, true) => Place::Above,
            (false, false) => Place::Left,
            (false, true) => Place::Right,
        }
    }

    /// Moves labels to the edge of a three-dimensional chart that is free
    /// (`VCartesianAxis::get2DAxisMainLine`).
    fn stand(&mut self, scene: &Scene) {
        let is_far = match self.is_horizontal {
            true => scene.is_below == (self.label_line < 0.5),
            false => scene.is_right == (self.label_line < 0.5),
        };
        // Far from the wall that it belongs to, it is at the other one.
        self.depth = if is_far == scene.is_front { 1.0 } else { 0.0 };
        if !self.is_horizontal && scene.is_front {
            self.high = !self.high;
        }
    }

    fn outside(&self) -> f32 {
        if self.label_line != self.line || self.axis.major_ticks.outside {
            MAJOR_TICK
        } else if self.axis.minor_ticks.outside {
            MINOR_TICK
        } else {
            0.0
        }
    }

    /// A point at a position along the axis, at a distance from its line to
    /// the outside.
    fn point(&self, grid: &Grid, at: f64, line: f64, distance: f32) -> [f32; 2] {
        let [x, y] = match self.is_x {
            true => grid.at_depth(at, line, self.depth),
            false => grid.at_depth(line, at, self.depth),
        };
        let distance = if self.high { -distance } else { distance };
        match self.is_horizontal {
            true => [x, y + distance],
            false => [x - distance, y],
        }
    }

    /// Length of the axis on the page.
    pub fn length(&self, grid: &Grid) -> f32 {
        let [from, to] = [0.0, 1.0].map(|at| self.point(grid, at, self.label_line, 0.0));
        let across = usize::from(!self.is_horizontal);
        (to[across] - from[across]).abs()
    }

    /// The middle of a label.
    fn label_center(&self, grid: &Grid, label: &Label) -> [f32; 2] {
        let distance = self.outside() + LABEL_GAP + label.away;
        let point = self.point(grid, label.at, self.label_line, distance);
        label.block.center(point, self.place(), self.degrees)
    }

    /// Extent of the labels away from the axis.
    fn depth(&self, labels: &[Label], degrees: f32) -> f32 {
        let across = usize::from(self.is_horizontal);
        let sizes = labels.iter().map(|l| l.block.turned_size(degrees)[across]);
        sizes.fold(0.0, f32::max)
    }

    /// Everything the axis covers.
    pub fn bounds(&self, grid: &Grid) -> Area {
        let mut out = grid.area;
        if self.axis.hidden {
            return out;
        }
        if self.axis.stroke.is_some() && grid.scene.is_none() {
            for at in [0.0, 1.0] {
                let point = self.point(grid, at, self.line, self.outside_ticks());
                out = union(out, point_area(point));
            }
        }
        if let Some(labels) = self.label_bounds(grid) {
            out = union(out, labels);
        }
        if !self.levels.is_empty() {
            let depth = self.level_depth(self.levels.len());
            out = union(
                out,
                point_area(self.point(grid, 0.5, self.label_line, depth)),
            );
        }
        out
    }

    /// What the labels at the axis cover.
    pub fn label_bounds(&self, grid: &Grid) -> Option<Area> {
        let areas = self.labels.iter().map(|label| {
            let center = self.label_center(grid, label);
            label.block.bounds(center, self.degrees)
        });
        areas.reduce(union)
    }

    fn outside_ticks(&self) -> f32 {
        match (self.axis.major_ticks.outside, self.axis.minor_ticks.outside) {
            (true, _) => MAJOR_TICK,
            (false, true) => MINOR_TICK,
            _ => 0.0,
        }
    }

    /// Distance from the axis to the far end of a level of categories.
    fn level_depth(&self, count: usize) -> f32 {
        let inner = self.outside() + LABEL_GAP + self.depth(&self.labels, self.degrees);
        let turn = self.level_turn();
        let levels = self.levels.iter().take(count);
        levels.fold(inner, |depth, (_, labels)| {
            depth + LABEL_GAP + self.depth(labels, turn)
        })
    }

    fn level_turn(&self) -> f32 {
        if self.is_horizontal { 0.0 } else { -90.0 }
    }

    pub fn format(&self) -> &str {
        &self.axis.format
    }

    /// Largest width and height of a label.
    pub fn label_size(&self) -> [f32; 2] {
        let sizes = self
            .labels
            .iter()
            .map(|l| l.block.turned_size(self.degrees));
        sizes.fold([0.0; 2], |[w, h], [a, b]| [w.max(a), h.max(b)])
    }

    /// Intervals there is room for, and that have different labels
    /// (`VCartesianAxis::estimateMaximumAutoMainIncrementCount`).
    pub fn intervals(&self, grid: &Grid, scale: &Scale, format: &str, date_1904: bool) -> usize {
        let [width, height] = self.label_size();
        let length = self.length(grid);
        let size = if self.is_horizontal { width } else { height };
        if size <= 0.0 {
            return 10;
        }
        let ticks = scale.ticks();
        let texts: Vec<String> = ticks
            .iter()
            .map(|v| format_number(format, *v, date_1904))
            .collect();
        let (mut most, mut run) = (0, 0);
        for pair in texts.windows(2) {
            run = if pair[0] == pair[1] { run + 1 } else { 0 };
            most = most.max(run);
        }
        let room = (length / size) as usize;
        match most {
            0 => room,
            _ => room.min(ticks.len() / (most + 1)),
        }
        .max(2)
    }
}

/// What the labels of an axis need to know.
struct Room {
    /// Width of a category on the page.
    slot: f32,
    /// Space from the axis to the edge of the chart.
    depth: f32,
    /// Whether the plot area cannot change to make room.
    fixed: bool,
    pass: Pass,
    is_category: bool,
}

/// What a view is made from.
pub(super) struct Source<'c> {
    pub axis: &'c Axis,
    pub is_x: bool,
    pub names: &'c Categories,
    pub date_1904: bool,
    pub fixed: bool,
    pub pass: Pass,
    /// Whether values are shares of 1.
    pub percent: bool,
    /// Whether a data table has the names instead.
    pub in_table: bool,
}

impl Painter<'_, '_, '_> {
    pub fn axis_view<'c>(&mut self, source: &Source<'c>, grid: &Grid) -> Result<View<'c>> {
        let axis = source.axis;
        let is_horizontal = source.is_x != grid.swapped;
        let other_reversed = match source.is_x {
            true => grid.is_y_reversed(),
            false => grid.x.is_reversed(),
        };
        let edge = |high: bool| if high != other_reversed { 1.0 } else { 0.0 };
        let line = crossing(axis, source.is_x, grid);
        let (label_line, high) = match axis.labels {
            LabelPlace::Low => (edge(false), false),
            LabelPlace::High => (edge(true), true),
            _ => (line, axis.crossing == Crossing::Max),
        };
        let mut view = View {
            axis,
            is_x: source.is_x,
            is_horizontal,
            line,
            label_line,
            depth: 1.0,
            high: high != other_reversed,
            ticks: match source.is_x {
                true => grid.x.ticks(axis),
                false => positions(&grid.y, &grid.y.ticks()),
            },
            minor_ticks: Vec::new(),
            labels: Vec::new(),
            degrees: 0.0,
            levels: Vec::new(),
        };
        if let Some(scene) = &grid.scene {
            view.stand(scene);
        }
        let scale = match (&grid.x, source.is_x) {
            (Positions::Values(scale), true) => Some(scale),
            (_, true) => None,
            (_, false) => Some(&grid.y),
        };
        if axis.minor_ticks.inside || axis.minor_ticks.outside || axis.minor_grid.is_some() {
            view.minor_ticks = match scale {
                Some(scale) => positions(scale, &scale.minor_ticks()),
                None => match grid.x {
                    Positions::Dates { first, .. } if axis.minor.is_some() => {
                        let dates = grid.x.date_steps(axis, axis.minor, axis.units.minor);
                        let at = |date: &i64| grid.x.at((date - first) as f64);
                        dates.iter().map(at).collect()
                    }
                    _ => view.ticks.clone(),
                },
            };
            view.minor_ticks.truncate(5000);
        }
        if axis.hidden || axis.labels == LabelPlace::None || source.in_table {
            return Ok(view);
        }

        let texts = self.label_texts(source, grid, scale);
        let length = view.length(grid);
        let slot = match grid.x {
            _ if !source.is_x => 0.0,
            Positions::Names { .. } => grid.x.slot() as f32 * length,
            _ => 0.0,
        };
        let [x, y] = view.point(grid, 0.0, label_line, 0.0);
        let depth = match view.place() {
            Place::Below => self.size[1] - y,
            Place::Above => y,
            Place::Right => self.size[0] - x,
            _ => x,
        };
        let room = Room {
            slot,
            depth: depth.max(0.0),
            fixed: source.fixed,
            pass: source.pass,
            is_category: matches!(grid.x, Positions::Names { .. }) && source.is_x,
        };
        let names = &source.names;
        if source.is_x && room.is_category && !names.levels.is_empty() {
            self.level_labels(&mut view, names, texts, &room, grid)?;
        } else {
            self.arrange(&mut view, texts, &room, length)?;
        }
        Ok(view)
    }

    /// Texts of labels, with their positions.
    fn label_texts(
        &self,
        source: &Source,
        grid: &Grid,
        scale: Option<&Scale>,
    ) -> Vec<(f64, String)> {
        let axis = source.axis;
        if let Some(scale) = scale {
            let is_general = axis.format.is_empty() || axis.format.eq_ignore_ascii_case("general");
            let format = if source.percent && is_general {
                "0%"
            } else {
                &axis.format
            };
            let ticks = scale.ticks().into_iter().filter_map(|v| {
                let at = scale.position(v)?;
                Some((at, format_number(format, v, source.date_1904)))
            });
            return ticks.collect();
        }
        match &grid.x {
            Positions::Dates { first, unit, .. } => {
                let format = match axis.format.is_empty() {
                    true => &source.names.format,
                    false => &axis.format,
                };
                let shift = if source.date_1904 { EPOCH_1904 } else { 0 };
                let before = grid.x.extent().1;
                let dates = grid.x.date_steps(axis, axis.major, axis.units.major);
                let labels = dates.into_iter().map(|date| {
                    let day = match unit {
                        DateUnit::Day => date,
                        DateUnit::Month => {
                            first_of_month(date.div_euclid(12), date.rem_euclid(12) as u32 + 1)
                        }
                        DateUnit::Year => first_of_month(date, 1),
                    };
                    let text = format_number(format, (day - shift) as f64, source.date_1904);
                    (grid.x.at((date - first) as f64 + before), text)
                });
                labels.collect()
            }
            Positions::Names { count, .. } => (0..*count)
                .filter_map(|index| {
                    let name = super::name(source.names, index, &axis.format, source.date_1904);
                    Some((grid.x.point(index)?, name))
                })
                .collect(),
            Positions::Values(_) => Vec::new(),
        }
    }

    /// Divides, turns or leaves out labels until they do not overlap.
    fn arrange(
        &mut self,
        view: &mut View,
        texts: Vec<(f64, String)>,
        room: &Room,
        length: f32,
    ) -> Result<()> {
        if self.stagger(view, &texts, room, length)? {
            return Ok(());
        }
        let axis = view.axis;
        let estimate = room.pass == Pass::Estimate;
        let mut degrees = axis.rotation.unwrap_or(0.0);
        let may_overlap = (axis.rotation == Some(0.0) && room.is_category) || estimate;
        let mut breaks = room.is_category
            && !estimate
            && axis.fit == LabelFit::Wrap
            && (degrees == 0.0 || (degrees.abs() == 90.0 && !room.fixed));
        // No more labels can be next to each other than there is room for.
        let size = axis.text.size.map_or(200.0, |size| size.0 as f32);
        let most = (length / (size * 0.4)).clamp(1.0, 1000.0) as usize;
        let mut step = axis.label_step.max(texts.len().div_ceil(most)).max(1);
        let mut blocks: Vec<Option<Block>> = vec![None; texts.len()];
        // Labels on two lines in turns only have to fit beside the next but one.
        let mut staggered = false;
        'again: loop {
            let wraps = breaks && texts.len() <= 100;
            let limit = match (view.is_horizontal, degrees == 0.0) {
                _ if !wraps => None,
                (true, true) => Some(room.slot * 0.95 * step as f32),
                (true, false) => Some(room.depth),
                (false, true) => Some(room.depth),
                (false, false) => None,
            };
            let mut previous: [Option<usize>; 2] = [None; 2];
            for index in (0..texts.len()).step_by(step) {
                if blocks[index].is_none() {
                    let block = self.plain(&texts[index].1, &axis.text, limit)?;
                    if limit.is_some()
                        && block.broken
                        && degrees == 0.0
                        && index > 0
                        && !may_overlap
                    {
                        breaks = false;
                        blocks.fill(None);
                        continue 'again;
                    }
                    let crop = room.fixed && limit.is_none() && !estimate;
                    blocks[index] = Some(match crop {
                        true => self.cropped(view, &texts[index].1, block, degrees, room)?,
                        false => block,
                    });
                }
                if may_overlap {
                    continue;
                }
                if let Some(before) = previous[usize::from(staggered)]
                    && let (Some(a), Some(b)) = (&blocks[before], &blocks[index])
                {
                    let distance = (texts[index].0 - texts[before].0).abs() as f32 * length;
                    if overlap(a, b, distance, degrees, view.is_horizontal) {
                        let can_adjust = degrees == 0.0 && view.is_horizontal && !breaks;
                        if can_adjust && !staggered && axis.fit == LabelFit::Stagger {
                            staggered = true;
                        } else if can_adjust {
                            degrees = -45.0;
                            staggered = false;
                            step = axis.label_step.max(1);
                            blocks.fill(None);
                        } else {
                            step += 1;
                            if limit.is_some() && degrees == 0.0 && view.is_horizontal {
                                blocks.fill(None);
                            }
                        }
                        continue 'again;
                    }
                }
                previous = [Some(index), previous[0]];
            }
            break;
        }
        view.degrees = degrees;
        let row = blocks.iter().step_by(step).flatten();
        let row = row.map(|block| block.height).fold(0.0, f32::max);
        let labels = texts.iter().zip(blocks).step_by(step).enumerate();
        let labels = labels.filter_map(|(turn, ((at, _), block))| {
            Some(Label {
                at: *at,
                block: block?,
                away: if staggered && turn % 2 == 0 { row } else { 0.0 },
            })
        });
        view.labels = labels.collect();
        Ok(())
    }

    /// Shortens long names, and puts them on two lines in turns if they do not
    /// fit on one, with the first name on the outer line. This is how a
    /// waterfall in Microsoft's help has its names. Returns `false` for an axis
    /// whose labels are to be arranged in another way.
    fn stagger(
        &mut self,
        view: &mut View,
        texts: &[(f64, String)],
        room: &Room,
        length: f32,
    ) -> Result<bool> {
        let axis = view.axis;
        let size = axis.text.size.map_or(200.0, |size| size.0 as f32);
        if axis.fit != LabelFit::Shorten
            || !view.is_horizontal
            || !room.is_category
            || axis.rotation.is_some_and(|degrees| degrees != 0.0)
            || room.slot < size * LEAST_STAGGERED
        {
            return Ok(false);
        }
        let mut blocks = Vec::new();
        for (at, text) in texts {
            let limit = room.slot * STAGGERED;
            blocks.extend(
                self.shortened(text, &axis.text, limit)?
                    .map(|block| (*at, block)),
            );
        }
        let fits = blocks.windows(2).all(|pair| {
            let distance = (pair[1].0 - pair[0].0).abs() as f32 * length;
            !overlap(&pair[0].1, &pair[1].1, distance, 0.0, true)
        });
        let row = blocks.iter().map(|(_, block)| block.height);
        let row = if fits { 0.0 } else { row.fold(0.0, f32::max) };
        let labels = blocks.into_iter().enumerate().map(|(index, (at, block))| {
            let away = if index % 2 == 0 { row } else { 0.0 };
            Label { at, block, away }
        });
        view.labels = labels.collect();
        Ok(true)
    }

    /// Shortens a label that reaches beyond the edge of the chart
    /// (`lcl_ResizeTextShapeToFitAvailableSpace`).
    fn cropped(
        &mut self,
        view: &View,
        text: &str,
        block: Block,
        degrees: f32,
        room: &Room,
    ) -> Result<Block> {
        let is_deep = !view.is_horizontal || degrees != 0.0;
        let size = block.turned_size(degrees)[usize::from(view.is_horizontal)];
        let count = text.chars().count();
        let average = block.width / count.max(1) as f32;
        if !is_deep || count <= 3 || average <= 0.0 || size - room.depth <= -average {
            return Ok(block);
        }
        let removed = ((size - room.depth) / average) as usize + 1;
        let kept = count.saturating_sub(removed + 3).max(3);
        let mut short: String = text.chars().take(kept).collect();
        if kept > 3 {
            short += "...";
        }
        self.plain(&short, &view.axis.text, None)
    }

    /// Labels of categories in groups.
    fn level_labels(
        &mut self,
        view: &mut View,
        names: &Categories,
        texts: Vec<(f64, String)>,
        room: &Room,
        grid: &Grid,
    ) -> Result<()> {
        let count = texts.len();
        view.degrees = view.axis.rotation.unwrap_or(0.0);
        let most = 1000;
        let limit = |categories: usize| {
            let width = room.slot * categories as f32 * 0.95;
            (view.is_horizontal && view.degrees == 0.0).then_some(width)
        };
        for (at, text) in texts.into_iter().take(most) {
            let block = self.plain(&text, &view.axis.text, limit(1))?;
            view.labels.push(Label {
                at,
                block,
                away: 0.0,
            });
        }
        for level in &names.levels {
            let mut ends = Vec::new();
            let mut labels = Vec::new();
            for (index, (start, text)) in level.iter().enumerate().take(most) {
                let end = level.get(index + 1).map_or(count, |(next, _)| *next);
                if *start >= count || end <= *start {
                    continue;
                }
                let end = end.min(count);
                ends.push(grid.x.at(*start as f64));
                let width = room.slot * (end - start) as f32 * 0.95;
                let block = self.plain(text, &view.axis.text, Some(width))?;
                let at = grid.x.at((start + end) as f64 / 2.0);
                labels.push(Label {
                    at,
                    block,
                    away: 0.0,
                });
            }
            ends.push(grid.x.at(count as f64));
            view.levels.push((ends, labels));
        }
        Ok(())
    }

    /// Draws lines across the plot area.
    pub fn grid_lines(&mut self, view: &View, grid: &Grid) {
        let draw = |painter: &mut Self, ticks: &[f64], stroke: Option<Stroke>| {
            let Some(stroke) = stroke else { return };
            if let Some(scene) = &grid.scene {
                return painter.wall_lines(scene, view.is_horizontal, ticks, stroke);
            }
            for at in ticks {
                let (from, to) = match view.is_x {
                    true => (grid.at(*at, 0.0), grid.at(*at, 1.0)),
                    false => (grid.at(0.0, *at), grid.at(1.0, *at)),
                };
                painter.line(from, to, Some(stroke));
            }
        };
        draw(self, &view.minor_ticks, view.axis.minor_grid);
        draw(self, &view.ticks, view.axis.major_grid);
    }

    pub fn axis_line(&mut self, view: &View, grid: &Grid) {
        let Some(stroke) = view.axis.stroke.filter(|_| !view.axis.hidden) else {
            return;
        };
        let mut kinds = vec![
            (&view.minor_ticks, view.axis.minor_ticks, MINOR_TICK),
            (&view.ticks, view.axis.major_ticks, MAJOR_TICK),
        ];
        if grid.scene.is_some() {
            // The edges of the walls stand in for the axes.
            kinds.clear();
        } else {
            let from = view.point(grid, 0.0, view.line, 0.0);
            let to = view.point(grid, 1.0, view.line, 0.0);
            self.line(from, to, Some(stroke));
        }
        for (ticks, sides, length) in kinds {
            if !sides.inside && !sides.outside {
                continue;
            }
            let part = |is_on: bool| if is_on { length } else { 0.0 };
            for at in ticks {
                let from = view.point(grid, *at, view.line, -part(sides.inside));
                let to = view.point(grid, *at, view.line, part(sides.outside));
                self.line(from, to, Some(stroke));
            }
        }
        for (index, (ends, _)) in view.levels.iter().enumerate() {
            let depth = view.level_depth(index + 1);
            for at in ends {
                let from = view.point(grid, *at, view.line, 0.0);
                let to = view.point(grid, *at, view.line, depth);
                self.line(from, to, Some(stroke));
            }
        }
    }

    pub fn axis_labels(&mut self, view: &View, grid: &Grid) {
        for label in &view.labels {
            let center = view.label_center(grid, label);
            self.text(&label.block, center, view.degrees);
        }
        for (index, (_, labels)) in view.levels.iter().enumerate() {
            let depth = view.level_depth(index) + LABEL_GAP;
            let turn = view.level_turn();
            for label in labels {
                let point = view.point(grid, label.at, view.label_line, depth);
                let center = label.block.beside(point, view.place(), turn);
                self.text(&label.block, center, turn);
            }
        }
    }
}

/// Where an axis meets the other one, along that one.
fn crossing(axis: &Axis, is_x: bool, grid: &Grid) -> f64 {
    let other_reversed = match is_x {
        true => grid.is_y_reversed(),
        false => grid.x.is_reversed(),
    };
    let (start, end) = if other_reversed {
        (1.0, 0.0)
    } else {
        (0.0, 1.0)
    };
    let scale = match (&grid.x, is_x) {
        (_, true) => &grid.y,
        (Positions::Values(scale), false) => scale,
        (positions, false) => {
            return match axis.crossing {
                Crossing::Zero | Crossing::Min => start,
                Crossing::Max => end,
                Crossing::At(value) => {
                    // Categories are counted from 1, and dates by days.
                    let distance = match positions {
                        Positions::Dates {
                            first,
                            unit: DateUnit::Day,
                            ..
                        } => value - *first as f64,
                        Positions::Dates { .. } => 0.0,
                        _ => value.round() - 1.0,
                    };
                    let at = positions.at(distance.clamp(0.0, positions.extent().0));
                    at.clamp(0.0, 1.0)
                }
            };
        }
    };
    match axis.crossing {
        // A logarithmic scale has no 0; its start is the closest.
        Crossing::Zero => scale.inside(0.0),
        Crossing::Min => start,
        Crossing::Max => end,
        Crossing::At(value) => scale.inside(value),
    }
}

/// Whether two labels cover each other (`doesOverlap`).
fn overlap(a: &Block, b: &Block, distance: f32, degrees: f32, is_horizontal: bool) -> bool {
    if a.width <= 0.0 || b.width <= 0.0 {
        return false;
    }
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    let height = (a.height + b.height) / 2.0;
    let width = match degrees == 0.0 {
        true => (a.width + b.width) / 2.0,
        // One end of the texts is at the ticks.
        false => a.width.max(b.width),
    };
    match is_horizontal {
        true => distance * sin < height && distance * cos < width,
        false => distance * cos < height && distance * sin < width,
    }
}

pub(super) fn union(a: Area, b: Area) -> Area {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Area {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    }
}

fn point_area([x, y]: [f32; 2]) -> Area {
    Area {
        x,
        y,
        width: 0.0,
        height: 0.0,
    }
}
