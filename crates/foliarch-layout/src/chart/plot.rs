//! Charts with a horizontal and a vertical axis.

use foliarch_core::Result;
use foliarch_core::chart::{
    Axis, AxisKind, Blanks, Chart, Equation, ErrorAmount, ErrorBars, GroupKind, LabelPosition,
    LineShape, Series, SeriesGroup, Stacking, Trend, TrendLine,
};
use foliarch_core::drawing::{PathCommand, Stroke};

use super::axis::{Grid, Pass, Positions, Source, View, union};
use super::curve::{DIGITS, Fit, moving_average, smooth};
use super::label::Spot;
use super::scale::{Request, Scale};
use super::solid::bar_scene;
use super::table::TableView;
use super::text::{Painter, Place};
use super::{MM, TITLE_PAD, adjusted, disc, reduced};
use crate::display::Area;
use foliarch_calc::value_format::{format_number, rounded};

/// Most points with labels; more could not be read.
const MAX_LABELS: usize = 5000;

/// Distance of labels from their points.
pub(super) const LABEL_GAP: f32 = 100.0 * MM;

/// Half the width of the end of an error bar.
const CAP: f32 = 100.0 * MM;

/// A value and the part of the value axis that it covers.
#[derive(Clone, Copy, Debug)]
pub(super) struct Point {
    pub from: f64,
    pub to: f64,
    pub value: f64,
    /// Sum of the values of its category.
    pub total: f64,
}

/// The way from one point to the next, except for curves
/// (`create_stepped_line` in `AreaChart.cxx`).
fn steps(shape: LineShape, from: [f32; 2], to: [f32; 2]) -> Vec<PathCommand> {
    let middle = [f32::midpoint(from[0], to[0]), f32::midpoint(from[1], to[1])];
    let points = match shape {
        LineShape::Straight | LineShape::Smooth => vec![to],
        LineShape::StepAcross => vec![[to[0], from[1]], to],
        LineShape::StepUp => vec![[from[0], to[1]], to],
        LineShape::StepMiddle => vec![[middle[0], from[1]], [middle[0], to[1]], to],
        LineShape::StepHalfway => vec![[from[0], middle[1]], [to[0], middle[1]], to],
    };
    points.into_iter().map(PathCommand::Line).collect()
}

/// A group whose series are combined.
pub(super) struct Layer<'c> {
    pub group: &'c SeriesGroup,
    /// Points of every series.
    pub points: Vec<Vec<Option<Point>>>,
}

/// How the series of a group are combined.
fn stacking(kind: &GroupKind) -> Stacking {
    match kind {
        GroupKind::Bar { stacking, .. }
        | GroupKind::Line { stacking, .. }
        | GroupKind::Area { stacking, .. } => *stacking,
        _ => Stacking::None,
    }
}

impl<'c> Layer<'c> {
    /// Index, series and points in the order of drawing.
    pub fn back_to_front(&self) -> Vec<(usize, &'c Series, &[Option<Point>])> {
        let all = self.group.series.iter().zip(&self.points).enumerate();
        let all = all.map(|(s, (series, points))| (s, series, &points[..]));
        match self.group.first_in_front {
            true => all.rev().collect(),
            false => all.collect(),
        }
    }

    pub fn new(group: &'c SeriesGroup, blanks: Blanks) -> Self {
        let stacking = stacking(&group.kind);
        let is_bar = matches!(group.kind, GroupKind::Bar { .. });
        let fills_blanks = match group.kind {
            GroupKind::Area { .. } => blanks != Blanks::Span || stacking != Stacking::None,
            GroupKind::Scatter | GroupKind::Bubble { .. } => false,
            _ => blanks == Blanks::Zero,
        };
        let longest = group.series.iter().map(|s| s.values.len()).max();
        let longest = longest.unwrap_or(0);
        let value = |series: &Series, index: usize| {
            let value = series.values.get(index).copied().flatten();
            // Sums of values within these limits are finite.
            let value = value
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(-1e300, 1e300));
            value.or(fills_blanks.then_some(0.0))
        };
        let mut points: Vec<Vec<Option<Point>>> = vec![Vec::new(); group.series.len()];
        for index in 0..longest {
            let values = group.series.iter().map(|series| value(series, index));
            let total: f64 = values.flatten().map(f64::abs).sum();
            // Ends of the values so far; bars have one for either direction.
            let mut ends = [0.0; 2];
            for (series, points) in group.series.iter().zip(&mut points) {
                if stacking == Stacking::None && index >= series.values.len() {
                    continue;
                }
                points.push(value(series, index).map(|value| {
                    let size = match stacking {
                        Stacking::Percent if total > 0.0 => value / total,
                        Stacking::Percent => 0.0,
                        _ => value,
                    };
                    let from = match stacking {
                        Stacking::None => series.starts.get(index).copied().unwrap_or(0.0),
                        _ => ends[usize::from(is_bar && size < 0.0)],
                    };
                    let to = from + size;
                    if stacking != Stacking::None {
                        ends[usize::from(is_bar && size < 0.0)] = to;
                    }
                    Point {
                        from,
                        to,
                        value,
                        total,
                    }
                }));
            }
        }
        Self { group, points }
    }

    /// Lowest and highest value of the points that have a place on the other axis.
    pub fn range(&self, is_placed: impl Fn(usize) -> bool) -> Option<(f64, f64)> {
        let series = || self.group.series.iter();
        if series().any(|series| !series.spreads.is_empty()) {
            let spreads = series().flat_map(|series| series.spreads.iter().flatten());
            return range(spreads.flat_map(|spread| {
                let points = spread.points.iter().copied();
                points.chain([spread.low, spread.high])
            }));
        }
        if series().any(|series| !series.starts.is_empty()) {
            let points = self.points.iter().flatten().flatten();
            return range(points.flat_map(|point| [point.from, point.to]));
        }
        let points = self
            .points
            .iter()
            .flat_map(|points| points.iter().enumerate());
        let placed = points.filter(|(index, _)| is_placed(*index));
        range(placed.filter_map(|(_, point)| Some(point.as_ref()?.to)))
    }

    fn is_pair(&self) -> bool {
        matches!(
            self.group.kind,
            GroupKind::Scatter | GroupKind::Bubble { .. }
        )
    }

    /// Number of the position of a point.
    fn number(&self, grid: &Grid, series: usize, index: usize) -> Option<f64> {
        let positions = &self.group.series.get(series)?.positions;
        if self.is_pair() && !positions.is_empty() {
            return positions
                .get(index)
                .copied()
                .flatten()
                .filter(|v| v.is_finite());
        }
        grid.x.number(index)
    }

    fn position(&self, grid: &Grid, series: usize, index: usize) -> Option<f64> {
        if self.is_pair() {
            return grid.x.of_number(self.number(grid, series, index)?);
        }
        grid.x.point(index)
    }

    fn point(&self, series: usize, index: usize) -> Option<Point> {
        self.points.get(series)?.get(index).copied().flatten()
    }

    /// Number of points of the longest series.
    fn count(&self) -> usize {
        self.points.iter().map(Vec::len).max().unwrap_or(0)
    }
}

/// Lowest and highest of some numbers.
pub(super) fn range(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values.filter(|v| v.is_finite()).fold(None, |range, v| {
        let (low, high) = range.unwrap_or((v, v));
        Some((low.min(v), high.max(v)))
    })
}

fn is_inside(at: f64) -> bool {
    (-1e-6..=1.0 + 1e-6).contains(&at)
}

struct Plot<'c> {
    chart: &'c Chart,
    layers: Vec<Layer<'c>>,
    /// Whether the secondary series use the primary horizontal axis.
    shares_x: bool,
}

impl<'c> Plot<'c> {
    fn new(chart: &'c Chart) -> Self {
        let groups = chart.groups.iter().filter(|g| g.axes < chart.axes.len());
        let is_value = |axis: &Axis| axis.kind == AxisKind::Value;
        Self {
            chart,
            layers: groups.map(|g| Layer::new(g, chart.blanks)).collect(),
            shares_x: match &chart.axes[..] {
                [first, second, ..] => second.x.hidden && is_value(&first.x) == is_value(&second.x),
                _ => false,
            },
        }
    }

    fn layers_of(&self, axes: usize) -> impl Iterator<Item = &Layer<'c>> {
        self.layers
            .iter()
            .filter(move |layer| layer.group.axes == axes)
    }

    /// Scales for an area, with the most intervals that every axis has room
    /// for.
    fn grids(&self, area: Area, intervals: &[[usize; 2]]) -> Vec<Grid> {
        let chart = self.chart;
        let mut grids: Vec<Grid> = Vec::new();
        for (index, set) in chart.axes.iter().enumerate() {
            let [x_intervals, y_intervals] = intervals.get(index).copied().unwrap_or([10; 2]);
            let x = match (grids.first(), set.x.kind) {
                (Some(first), _) if self.shares_x => first.x.clone(),
                (_, AxisKind::Value) => {
                    let layers = self
                        .layers
                        .iter()
                        .filter(|layer| layer.group.axes == index || self.shares_x);
                    let numbers = layers.flat_map(positions);
                    let range = range(numbers);
                    Positions::Values(Scale::new(&Request {
                        spacious: true,
                        ..request(&set.x, range, x_intervals)
                    }))
                }
                _ => {
                    let layers = self.layers.iter();
                    let own = layers.filter(|l| l.group.axes == index || self.shares_x);
                    let count = own.map(Layer::count).max().unwrap_or(0);
                    let count = count.max(set.categories.names.len());
                    Positions::new(&set.x, &set.categories, count, chart.date_1904)
                }
            };
            let percent = self
                .layers_of(index)
                .any(|layer| stacking(&layer.group.kind) == Stacking::Percent);
            let ranges = self
                .layers_of(index)
                .filter_map(|layer| layer.range(|i| x.number(i).is_some()));
            let y = Scale::new(&Request {
                percent,
                spacious: !percent && !chart.tight,
                to_zero: true,
                ..request(
                    &set.y,
                    range(ranges.flat_map(|(low, high)| [low, high])),
                    y_intervals,
                )
            });
            let mut grid = Grid {
                x,
                y,
                swapped: self
                    .layers_of(index)
                    .any(|layer| super::is_horizontal(layer.group)),
                area,
                scene: None,
            };
            self.fit(&mut grid, area);
            grids.push(grid);
        }
        grids
    }

    /// Moves a grid to another area, and a three-dimensional box into it.
    fn fit(&self, grid: &mut Grid, area: Area) {
        grid.area = area;
        if let (Some(view), Some(layer)) = (&self.chart.view, self.layers.first()) {
            let scene = bar_scene(view, layer, 1.0 / grid.x.slot(), area);
            grid.area = scene.area;
            grid.scene = Some(scene);
        }
    }

    fn is_percent(&self, axes: usize) -> bool {
        self.layers_of(axes)
            .any(|layer| stacking(&layer.group.kind) == Stacking::Percent)
    }
}

fn request(axis: &Axis, range: Option<(f64, f64)>, intervals: usize) -> Request {
    Request {
        range,
        min: axis.min,
        max: axis.max,
        major: axis.major,
        minor: axis.minor,
        minor_parts: axis.minor_parts,
        log: axis.log,
        reversed: axis.reversed,
        intervals,
        ..Default::default()
    }
}

/// Positions of the points of scatter and bubble charts, or numbers of
/// categories.
fn positions<'l>(layer: &'l Layer) -> impl Iterator<Item = f64> + 'l {
    let series = layer.group.series.iter().zip(&layer.points);
    series.flat_map(|(series, points)| {
        points.iter().enumerate().filter_map(|(index, point)| {
            point.as_ref()?;
            match series.positions.is_empty() {
                true => Some(index as f64 + 1.0),
                false => series.positions.get(index).copied().flatten(),
            }
        })
    })
}

/// Points that a line joins.
type Run = Vec<(usize, [f32; 2])>;

impl Painter<'_, '_, '_> {
    /// Draws axes and data, and returns the area they cover
    /// (`ChartView::impl_createDiagramAndContent`).
    pub fn cartesian(&mut self, chart: &Chart, room: Area, fixed: Option<Area>) -> Result<Area> {
        let plot = Plot::new(chart);
        let mut area = fixed.unwrap_or(reduced(room));
        let mut intervals = vec![[10; 2]; chart.axes.len()];
        let mut grids = plot.grids(area, &intervals);
        let mut views = self.views(&plot, &grids, Pass::Estimate, fixed.is_some())?;
        if fixed.is_none() {
            area = adjusted(used(area, &grids), covered(area, &views, &grids), room);
        }
        for ((grid, views), intervals) in grids.iter_mut().zip(&views).zip(&mut intervals) {
            plot.fit(grid, area);
            let count = |view: &View, scale: &Scale, format: &str| {
                view.intervals(grid, scale, format, chart.date_1904)
            };
            if let Positions::Values(scale) = &grid.x {
                intervals[0] = count(&views[0], scale, views[0].format());
            }
            intervals[1] = count(&views[1], &grid.y, views[1].format());
        }
        for _ in 0..2 {
            grids = plot.grids(area, &intervals);
            views = self.views(&plot, &grids, Pass::Final, fixed.is_some())?;
            if fixed.is_none() {
                let mut covered = covered(area, &views, &grids);
                if let Some(table) = self.first_table(chart, &grids, &views)? {
                    covered = union(covered, table.bounds());
                }
                area = adjusted(used(area, &grids), covered, room);
                for grid in &mut grids {
                    plot.fit(grid, area);
                }
            }
        }
        let table = self.first_table(chart, &grids, &views)?;

        match grids.first().and_then(|grid| grid.scene.as_ref()) {
            Some(scene) => self.walls(chart, scene),
            None => self.frame(area, &chart.plot),
        }
        for (views, grid) in views.iter().zip(&grids) {
            views.iter().for_each(|view| self.grid_lines(view, grid));
        }
        for (views, grid) in views.iter().zip(&grids) {
            views.iter().for_each(|view| self.axis_line(view, grid));
        }
        let largest = largest_bubble(&plot.layers);
        let mut spots = Vec::new();
        for layer in &plot.layers {
            let Some(grid) = grids.get(layer.group.axes) else {
                continue;
            };
            let mut own = Vec::new();
            let start = self.items.len();
            match layer.group.kind {
                GroupKind::Bar { .. } => match &grid.scene {
                    Some(scene) => self.solid_bars(grid, scene, layer, &mut own),
                    None => self.bars(grid, layer, &mut own)?,
                },
                GroupKind::Boxes { gap } => self.boxes(grid, layer, gap, &mut own),
                GroupKind::Area { .. } => self.areas(grid, layer, &mut own)?,
                GroupKind::Bubble { .. } => self.bubbles(grid, layer, largest, &mut own)?,
                _ => self.lines(chart, grid, layer, &mut own)?,
            }
            self.lower_halos(start, Some(grid.area));
            spots.push((layer.group, own));
        }
        if let Some(table) = &table {
            self.table(table);
        }
        for (views, grid) in views.iter().zip(&grids) {
            views.iter().for_each(|view| self.axis_labels(view, grid));
        }
        for (group, spots) in spots {
            self.labels(chart, group, &spots)?;
        }
        Ok(match fixed {
            Some(_) => {
                let covered = covered(area, &views, &grids);
                table.map_or(covered, |table| union(covered, table.bounds()))
            }
            None => room,
        })
    }

    /// The data table, which belongs to the primary axes.
    fn first_table<'c>(
        &mut self,
        chart: &'c Chart,
        grids: &[Grid],
        views: &[[View; 2]],
    ) -> Result<Option<TableView<'c>>> {
        match (grids.first(), views.first()) {
            (Some(grid), Some(views)) => self.table_view(chart, grid, views),
            _ => Ok(None),
        }
    }

    fn views<'c>(
        &mut self,
        plot: &Plot<'c>,
        grids: &[Grid],
        pass: Pass,
        fixed: bool,
    ) -> Result<Vec<[View<'c>; 2]>> {
        let mut out = Vec::new();
        for (index, (set, grid)) in plot.chart.axes.iter().zip(grids).enumerate() {
            let source = |axis, is_x| Source {
                axis,
                is_x,
                names: &set.categories,
                date_1904: plot.chart.date_1904,
                fixed,
                pass,
                percent: !is_x && plot.is_percent(index),
                in_table: is_x && !grid.swapped && plot.chart.table.is_some(),
            };
            out.push([
                self.axis_view(&source(&set.x, true), grid)?,
                self.axis_view(&source(&set.y, false), grid)?,
            ]);
        }
        Ok(out)
    }

    /// Draws labels of points, as many as anyone could read.
    pub fn labels(&mut self, chart: &Chart, group: &SeriesGroup, spots: &[Spot]) -> Result<()> {
        if spots.len() > MAX_LABELS {
            self.flow.diagnostics.report(
                foliarch_core::DiagnosticKind::Unsupported,
                "docx.chart-label",
                "a chart has too many labels, some were left out",
            );
        }
        for spot in spots.iter().take(MAX_LABELS) {
            self.label(chart, group, spot)?;
        }
        Ok(())
    }

    /// `BarChart::createShapes`
    fn bars(&mut self, grid: &Grid, layer: &Layer, spots: &mut Vec<Spot>) -> Result<()> {
        let GroupKind::Bar {
            stacking,
            gap,
            overlap,
            connectors,
            ..
        } = &layer.group.kind
        else {
            return Ok(());
        };
        let is_clustered = *stacking == Stacking::None;
        let count = if is_clustered { layer.points.len() } else { 1 };
        let (gap, step) = (f64::from(*gap), 1.0 - f64::from(*overlap));
        let slot = grid.x.slot();
        let width = slot / (1.0 + gap + step * (count as f64 - 1.0));
        let direction = if grid.x.is_reversed() { -1.0 } else { 1.0 };
        let middle = |series: usize, index: usize| {
            let place = if is_clustered { series } else { 0 };
            let offset = (gap / 2.0 + place as f64 * step + 0.5) * width - slot / 2.0;
            Some(grid.x.point(index)? + offset * direction)
        };
        let ends = |series: usize, point: &Point| {
            let has_starts = !layer.group.series[series].starts.is_empty();
            let start = match is_clustered && !has_starts {
                true => grid.y.origin(),
                false => point.from,
            };
            let is_visible = grid.y.reaches(start, point.to);
            is_visible.then(|| [start, point.to].map(|v| grid.y.inside(v)))
        };
        let is_beyond = (0..layer.count()).any(|index| {
            let edges = [middle(0, index), middle(count.saturating_sub(1), index)];
            edges
                .into_iter()
                .flatten()
                .any(|x| !is_inside(x - width / 2.0) || !is_inside(x + width / 2.0))
        });
        self.clipped(grid.area, is_beyond, |painter| {
            for (s, (series, points)) in layer.group.series.iter().zip(&layer.points).enumerate() {
                for (index, point) in points.iter().enumerate() {
                    let Some(point) = point else { continue };
                    let (Some(x), Some([from, to])) = (middle(s, index), ends(s, point)) else {
                        continue;
                    };
                    let a = grid.at(x - width / 2.0, from);
                    let b = grid.at(x + width / 2.0, to);
                    painter.frame(corners(a, b), &series.point(index).frame);
                    if let Some(labels) = series.label(index) {
                        let default = match is_clustered {
                            true => LabelPosition::OutsideEnd,
                            false => LabelPosition::Center,
                        };
                        let position = labels.position.unwrap_or(default);
                        let (at, is_up) = bar_label(position, from, to);
                        spots.push(Spot {
                            series: s,
                            index,
                            at: grid.at(x, at),
                            place: bar_place(is_up, grid.swapped),
                            gap: LABEL_GAP,
                            value: point.value,
                            total: point.total,
                        });
                    }
                }
                if let Some(stroke) = connectors.filter(|_| !is_clustered) {
                    let known: Vec<(usize, f64)> = points
                        .iter()
                        .enumerate()
                        .filter_map(|(index, point)| Some((index, ends(s, point.as_ref()?)?[1])))
                        .collect();
                    for pair in known.windows(2) {
                        let [(a, from), (b, to)] = [pair[0], pair[1]];
                        if let (Some(x), Some(next)) = (middle(s, a), middle(s, b)) {
                            let half = width / 2.0 * direction;
                            let line = [grid.at(x + half, from), grid.at(next - half, to)];
                            painter.line(line[0], line[1], Some(stroke));
                        }
                    }
                }
            }
            if let Some(stroke) = connectors.filter(|_| is_clustered) {
                let known = (0..layer.count()).filter_map(|index| {
                    let point = (0..layer.points.len()).find_map(|s| layer.point(s, index))?;
                    Some((middle(0, index)?, grid.y.inside(point.to)))
                });
                let known: Vec<(f64, f64)> = known.collect();
                for pair in known.windows(2) {
                    let half = width / 2.0 * direction;
                    let (from, to) = (pair[0].0 + half, pair[1].0 - half);
                    let end = pair[0].1;
                    painter.line(grid.at(from, end), grid.at(to, end), Some(stroke));
                }
            }
        });
        for s in 0..layer.points.len() {
            self.trend_lines(grid, layer, s)?;
            self.error_bars(grid, layer, s, &|index| middle(s, index));
        }
        Ok(())
    }

    /// `AreaChart::createShapes` for lines
    fn lines(
        &mut self,
        chart: &Chart,
        grid: &Grid,
        layer: &Layer,
        spots: &mut Vec<Spot>,
    ) -> Result<()> {
        if let GroupKind::Line {
            high_low,
            drop,
            up_down,
            ..
        } = &layer.group.kind
        {
            self.high_low_lines(grid, layer, *high_low, *drop);
            if let Some(bars) = up_down {
                self.up_down_bars(grid, layer, bars);
            }
        }
        for (s, series, points) in layer.back_to_front() {
            let mut runs: Vec<Run> = vec![Vec::new()];
            let mut marks: Run = Vec::new();
            let mut is_beyond = false;
            for index in in_order(grid, points.len()) {
                let place = layer.point(s, index).and_then(|point| {
                    let x = layer.position(grid, s, index)?;
                    Some([x, grid.y.position(point.to)?])
                });
                let Some([x, y]) = place else {
                    if chart.blanks != Blanks::Span {
                        runs.push(Vec::new());
                    }
                    continue;
                };
                let at = grid.at(x, y);
                if let Some(run) = runs.last_mut() {
                    run.push((index, at));
                }
                match is_inside(x) && is_inside(y) {
                    true => marks.push((index, at)),
                    false => is_beyond = true,
                }
            }
            self.clipped(grid.area, is_beyond, |painter| {
                painter.runs(series, &runs);
            });
            self.trend_lines(grid, layer, s)?;
            self.error_bars(grid, layer, s, &|index| layer.position(grid, s, index));
            for (index, at) in marks {
                let marker = series.point(index).marker.as_ref();
                if let Some(marker) = marker {
                    self.marker(marker, at);
                }
                let (Some(labels), Some(point)) = (series.label(index), layer.point(s, index))
                else {
                    continue;
                };
                let place = point_label(labels.position);
                spots.push(Spot {
                    series: s,
                    index,
                    at,
                    place,
                    gap: LABEL_GAP + marker.map_or(0.0, |marker| marker.size / 2.0),
                    value: point.value,
                    total: point.total,
                });
            }
        }
        Ok(())
    }

    /// Draws the lines through the points of a series.
    pub fn runs(&mut self, series: &Series, runs: &[Run]) {
        self.with_halos(&series.style.frame.halos, |painter| {
            runs.iter().for_each(|run| painter.run(series, run));
        });
    }

    /// Draws the line through some points, whose parts can have strokes of
    /// their own.
    fn run(&mut self, series: &Series, run: &[(usize, [f32; 2])]) {
        let steps: Vec<Vec<PathCommand>> = match series.line {
            LineShape::Smooth => {
                let points: Vec<_> = run.iter().map(|(_, at)| *at).collect();
                smooth(&points).into_iter().map(|step| vec![step]).collect()
            }
            shape => {
                let pairs = run.windows(2);
                pairs
                    .map(|pair| steps(shape, pair[0].1, pair[1].1))
                    .collect()
            }
        };
        let mut path: Vec<PathCommand> = Vec::new();
        let mut current: Option<Stroke> = None;
        for ((_, from), ((index, _), step)) in run.iter().zip(run.iter().skip(1).zip(steps)) {
            let stroke = series.point(*index).frame.stroke;
            if stroke != current || path.is_empty() {
                self.path(std::mem::take(&mut path), None, current.take());
                path.push(PathCommand::Move(*from));
                current = stroke;
            }
            path.extend(step);
        }
        self.path(path, None, current);
    }

    /// Lines between the extreme values of a category, and from there to the
    /// axis.
    fn high_low_lines(
        &mut self,
        grid: &Grid,
        layer: &Layer,
        high_low: Option<Stroke>,
        drop: Option<Stroke>,
    ) {
        if high_low.is_none() && drop.is_none() {
            return;
        }
        for index in 0..layer.count() {
            let values = (0..layer.points.len()).filter_map(|s| layer.point(s, index));
            let Some((low, high)) = range(values.map(|point| point.to)) else {
                continue;
            };
            let Some(x) = grid.x.point(index) else {
                continue;
            };
            let [low, high, base] =
                [low, high, grid.y.origin()].map(|v| grid.at(x, grid.y.inside(v)));
            self.line(low, high, high_low);
            self.line(high, base, drop);
        }
    }

    /// `CandleStickChart::createShapes`
    fn up_down_bars(
        &mut self,
        grid: &Grid,
        layer: &Layer,
        bars: &foliarch_core::chart::UpDownBars,
    ) {
        let half = grid.x.slot() / (1.0 + f64::from(bars.gap)) / 2.0;
        let last = layer.points.len().saturating_sub(1);
        for index in 0..layer.count() {
            let (Some(first), Some(last)) = (layer.point(0, index), layer.point(last, index))
            else {
                continue;
            };
            let Some(x) = grid.x.point(index) else {
                continue;
            };
            let a = grid.at(x - half, grid.y.inside(first.to));
            let b = grid.at(x + half, grid.y.inside(last.to));
            let frame = match last.to > first.to {
                true => &bars.up,
                false => &bars.down,
            };
            self.frame(corners(a, b), frame);
        }
    }

    /// `AreaChart::createShapes` for areas
    fn areas(&mut self, grid: &Grid, layer: &Layer, spots: &mut Vec<Spot>) -> Result<()> {
        let is_stacked = stacking(&layer.group.kind) != Stacking::None;
        for (s, series, points) in layer.back_to_front() {
            let mut top = Vec::new();
            let mut bottom = Vec::new();
            let mut is_beyond = false;
            for index in in_order(grid, points.len()) {
                let (Some(point), Some(x)) = (layer.point(s, index), grid.x.point(index)) else {
                    continue;
                };
                let base = match is_stacked {
                    true => grid.y.position(point.from).unwrap_or(0.0),
                    false => grid.y.inside(grid.y.origin()),
                };
                let y = grid.y.position(point.to).unwrap_or(0.0);
                is_beyond |= !(is_inside(x) && is_inside(y) && is_inside(base));
                top.push(grid.at(x, y));
                bottom.push(grid.at(x, base));
                if series.label(index).is_some() && is_inside(x) && is_inside(y) {
                    spots.push(Spot {
                        series: s,
                        index,
                        at: grid.at(x, (y + base) / 2.0),
                        place: Place::Center,
                        gap: 0.0,
                        value: point.value,
                        total: point.total,
                    });
                }
            }
            let mut outline = top.into_iter().chain(bottom.into_iter().rev());
            let Some(start) = outline.next() else {
                continue;
            };
            let mut path = vec![PathCommand::Move(start)];
            path.extend(outline.map(PathCommand::Line));
            path.push(PathCommand::Close);
            let frame = &series.style.frame;
            self.clipped(grid.area, is_beyond, |painter| {
                painter.shape(path, frame);
            });
            self.trend_lines(grid, layer, s)?;
            self.error_bars(grid, layer, s, &|index| layer.position(grid, s, index));
        }
        if let GroupKind::Area { drop, .. } = &layer.group.kind {
            self.high_low_lines(grid, layer, None, *drop);
        }
        Ok(())
    }

    /// `BubbleChart::createShapes`
    fn bubbles(
        &mut self,
        grid: &Grid,
        layer: &Layer,
        largest: f64,
        spots: &mut Vec<Spot>,
    ) -> Result<()> {
        let GroupKind::Bubble { scale, diameter } = layer.group.kind else {
            return Ok(());
        };
        let most = grid.area.width.min(grid.area.height) * 0.25 / 2.0 * scale;
        for (s, (series, points)) in layer.group.series.iter().zip(&layer.points).enumerate() {
            self.trend_lines(grid, layer, s)?;
            for index in 0..points.len() {
                let size = series.sizes.get(index).copied().flatten().unwrap_or(0.0);
                let part = (size / largest).clamp(0.0, 1.0);
                let (Some(point), true) = (layer.point(s, index), part > 0.0) else {
                    continue;
                };
                let (Some(x), Some(y)) =
                    (layer.position(grid, s, index), grid.y.position(point.to))
                else {
                    continue;
                };
                if !is_inside(x) || !is_inside(y) {
                    continue;
                }
                let part = if diameter { part } else { part.sqrt() };
                let radius = most * part as f32;
                let at = grid.at(x, y);
                let frame = &series.point(index).frame;
                self.shape(disc(at, radius), frame);
                if let Some(labels) = series.label(index) {
                    let place = point_label(labels.position);
                    spots.push(Spot {
                        series: s,
                        index,
                        at,
                        place,
                        gap: LABEL_GAP + radius,
                        value: point.value,
                        total: point.total,
                    });
                }
            }
            self.error_bars(grid, layer, s, &|index| layer.position(grid, s, index));
        }
        Ok(())
    }

    /// `VSeriesPlotter::createRegressionCurvesShapes`
    fn trend_lines(&mut self, grid: &Grid, layer: &Layer, s: usize) -> Result<()> {
        let Some(series) = layer.group.series.get(s) else {
            return Ok(());
        };
        if series.trend_lines.is_empty() {
            return Ok(());
        }
        let count = layer.points.get(s).map_or(0, Vec::len);
        let points = (0..count).filter_map(|index| {
            Some([layer.number(grid, s, index)?, layer.point(s, index)?.value])
        });
        let points: Vec<[f64; 2]> = points.collect();
        for trend in &series.trend_lines {
            let fit = Fit::new(trend.kind, trend.intercept, &points);
            let curve = trend_curve(trend, fit.as_ref(), &points);
            let places = curve.iter().map(|[x, y]| {
                let place = [grid.x.of_number(*x)?, grid.y.position(*y)?];
                Some((
                    place.iter().any(|at| !is_inside(*at)),
                    grid.at(place[0], place[1]),
                ))
            });
            let mut path: Vec<PathCommand> = Vec::new();
            let mut is_beyond = false;
            let mut is_open = false;
            // Left and top edge of the visible part.
            let mut corner = [f32::MAX; 2];
            for place in places {
                let Some((beyond, at)) = place else {
                    is_open = false;
                    continue;
                };
                is_beyond |= beyond;
                if !beyond {
                    corner = [corner[0].min(at[0]), corner[1].min(at[1])];
                }
                path.push(match is_open {
                    true => PathCommand::Line(at),
                    false => PathCommand::Move(at),
                });
                is_open = true;
            }
            self.clipped(grid.area, is_beyond, |painter| {
                painter.path(path, None, trend.stroke);
            });
            if let Some(equation) = &trend.equation {
                self.equation(equation, trend.kind, fit.as_ref(), corner)?;
            }
        }
        Ok(())
    }

    /// Draws the equation of a trend line with its left and top edge at a
    /// point, or as close to it as the chart has room
    /// (`VSeriesPlotter::createRegressionCurveEquationShapes`).
    fn equation(
        &mut self,
        equation: &Equation,
        kind: Trend,
        fit: Option<&Fit>,
        corner: [f32; 2],
    ) -> Result<()> {
        let number = |v: f64| match equation.format.as_str() {
            "" => rounded(v, DIGITS),
            code => format_number(code, v, false),
        };
        let formula = match (kind, fit) {
            (Trend::MovingAverage(period), _) => {
                format!("Moving average trend line with period = {period}")
            }
            (_, Some(fit)) => fit.formula(&number),
            (_, None) => return Ok(()),
        };
        let quality = fit.map(|fit| format!("R² = {}", number(fit.quality)));
        let lines = [
            equation.formula.then_some(formula),
            quality.filter(|_| equation.fit),
        ];
        let lines: Vec<String> = lines.into_iter().flatten().collect();
        if lines.is_empty() {
            return Ok(());
        }
        let [width, height] = self.size;
        let limit = width - 2.0 * TITLE_PAD[0];
        let mut block = self.plain(&lines.join("\n"), &equation.props, Some(limit))?;
        block.flush = true;
        block.pad(TITLE_PAD[0], TITLE_PAD[1]);
        let [x, y] = match equation.position {
            Some([x, y]) => [x * width, y * height],
            None => corner.map(|at| if at == f32::MAX { 0.0 } else { at }),
        };
        let center = [
            x.min(width - block.width).max(0.0) + block.width / 2.0,
            y.min(height - block.height).max(0.0) + block.height / 2.0,
        ];
        self.framed_text(&block, center, 0.0, &equation.frame);
        Ok(())
    }

    /// `VSeriesPlotter::createErrorBar`
    fn error_bars(
        &mut self,
        grid: &Grid,
        layer: &Layer,
        s: usize,
        position: &dyn Fn(usize) -> Option<f64>,
    ) {
        let Some(series) = layer.group.series.get(s) else {
            return;
        };
        for bars in &series.error_bars {
            let is_x = bars.horizontal && layer.is_pair();
            let count = layer.points.get(s).map_or(0, Vec::len);
            let own = |index: usize| match is_x {
                true => layer.number(grid, s, index),
                false => layer.point(s, index).map(|point| point.to),
            };
            let statistics = Statistics::new((0..count).filter_map(own));
            for index in 0..count {
                let (Some(point), Some(x)) = (layer.point(s, index), position(index)) else {
                    continue;
                };
                let (Some(y), Some(own)) = (grid.y.position(point.to), own(index)) else {
                    continue;
                };
                if !is_inside(x) || !is_inside(y) {
                    continue;
                }
                for up in [true, false] {
                    if !bars.directions[usize::from(!up)] {
                        continue;
                    }
                    let Some((from, to)) = error_range(bars, &statistics, own, index, up) else {
                        continue;
                    };
                    let place = |value: f64| match is_x {
                        true => grid.x.of_number(value),
                        false => grid.y.position(value),
                    };
                    let (Some(from), Some(to)) = (place(from), place(to)) else {
                        continue;
                    };
                    let at = |along: f64| match is_x {
                        true => grid.at(along.clamp(0.0, 1.0), y),
                        false => grid.at(x, along.clamp(0.0, 1.0)),
                    };
                    let (from, end) = (at(from), at(to));
                    self.line(from, end, bars.stroke);
                    if bars.caps && is_inside(to) {
                        let [dx, dy] = match is_x != grid.swapped {
                            true => [0.0, CAP],
                            false => [CAP, 0.0],
                        };
                        let [x, y] = end;
                        self.line([x - dx, y - dy], [x + dx, y + dy], bars.stroke);
                    }
                }
            }
        }
    }
}

/// The plot area without its axes, which a three-dimensional box need not
/// fill.
fn used(area: Area, grids: &[Grid]) -> Area {
    grids.first().map_or(area, |grid| grid.area)
}

/// Everything that a plot area and its axes cover.
fn covered(area: Area, views: &[[View; 2]], grids: &[Grid]) -> Area {
    let mut out = used(area, grids);
    for (views, grid) in views.iter().zip(grids) {
        for view in views {
            out = union(out, view.bounds(grid));
        }
    }
    out
}

/// The rectangle between two corners.
pub(super) fn corners(a: [f32; 2], b: [f32; 2]) -> Area {
    Area {
        x: a[0].min(b[0]),
        y: a[1].min(b[1]),
        width: (a[0] - b[0]).abs(),
        height: (a[1] - b[1]).abs(),
    }
}

/// Indexes of points from the start of the axis to its end. Dates can be in
/// any order.
fn in_order(grid: &Grid, count: usize) -> Vec<usize> {
    let mut out: Vec<usize> = (0..count).collect();
    if matches!(grid.x, Positions::Dates { .. }) {
        let at = |index: &usize| grid.x.point(*index).unwrap_or(0.0);
        out.sort_by(|a, b| at(a).total_cmp(&at(b)));
    }
    out
}

/// Position of a label along a bar, and whether it is beyond that position
/// towards higher values
/// (`BarChart::getLabelScreenPositionAndAlignment`).
pub(super) fn bar_label(position: LabelPosition, from: f64, to: f64) -> (f64, Option<bool>) {
    let is_up = to >= from;
    match position {
        _ if from == to => (to, Some(true)),
        LabelPosition::OutsideEnd => (to, Some(is_up)),
        LabelPosition::InsideEnd => (to, Some(!is_up)),
        LabelPosition::InsideBase => (from, Some(is_up)),
        _ => ((from + to) / 2.0, None),
    }
}

/// Side of a label's position where it goes.
pub(super) fn bar_place(is_up: Option<bool>, is_horizontal: bool) -> Place {
    match (is_up, is_horizontal) {
        (None, _) => Place::Center,
        (Some(true), false) => Place::Above,
        (Some(false), false) => Place::Below,
        (Some(true), true) => Place::Right,
        (Some(false), true) => Place::Left,
    }
}

/// Side of a point where its label goes.
pub(super) fn point_label(position: Option<LabelPosition>) -> Place {
    match position {
        Some(LabelPosition::Center) => Place::Center,
        Some(LabelPosition::Left) => Place::Left,
        Some(LabelPosition::Above) => Place::Above,
        Some(LabelPosition::Below) => Place::Below,
        _ => Place::Right,
    }
}

fn largest_bubble(layers: &[Layer]) -> f64 {
    let series = layers.iter().flat_map(|layer| &layer.group.series);
    let sizes = series.flat_map(|series| series.sizes.iter().flatten());
    sizes
        .copied()
        .filter(|v| v.is_finite())
        .fold(f64::MIN_POSITIVE, f64::max)
}

/// Points of a trend line.
fn trend_curve(trend: &TrendLine, fit: Option<&Fit>, points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if let Trend::MovingAverage(period) = trend.kind {
        return moving_average(period, points);
    }
    let Some((low, high)) = range(points.iter().map(|p| p[0])) else {
        return Vec::new();
    };
    let Some(fit) = fit else {
        return Vec::new();
    };
    let (low, high) = (low - trend.backward, high + trend.forward);
    let count = 100;
    (0..=count)
        .filter_map(|i| {
            let x = low + (high - low) * f64::from(i) / f64::from(count);
            Some([x, fit.at(x)?])
        })
        .collect()
}

/// Mean and standard deviation (`StatisticsHelper.cxx`).
struct Statistics {
    mean: f64,
    deviation: f64,
    count: f64,
}

impl Statistics {
    fn new(values: impl Iterator<Item = f64>) -> Self {
        let values: Vec<f64> = values.collect();
        let count = values.len().max(1) as f64;
        let mean = values.iter().map(|v| v / count).sum::<f64>();
        let squares = values.iter().map(|v| (v - mean).powi(2) / count);
        Self {
            mean,
            deviation: squares.sum::<f64>().sqrt(),
            count,
        }
    }
}

/// Values at the start and end of an error bar.
fn error_range(
    bars: &ErrorBars,
    statistics: &Statistics,
    value: f64,
    index: usize,
    up: bool,
) -> Option<(f64, f64)> {
    let (from, size) = match &bars.amount {
        ErrorAmount::Fixed(size) => (value, *size),
        ErrorAmount::Fraction(part) => (value, value.abs() * part),
        ErrorAmount::Deviation(factor) => (statistics.mean, statistics.deviation * factor),
        ErrorAmount::StandardError => (value, statistics.deviation / statistics.count.sqrt()),
        ErrorAmount::Each(higher, lower) => {
            let sizes = if up { higher } else { lower };
            // A single size is valid for all points.
            let size = match &sizes[..] {
                [only] => *only,
                sizes => sizes.get(index).copied().flatten(),
            };
            (value, size?)
        }
    };
    let to = if up { from + size } else { from - size };
    (size != 0.0 && to.is_finite()).then_some((from, to))
}
