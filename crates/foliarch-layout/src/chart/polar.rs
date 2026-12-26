//! Pie, doughnut and radar charts.

use foliarch_core::Result;
use foliarch_core::chart::{
    Axes, Chart, DataLabels, GroupKind, LabelPlace, LabelPosition, SecondPlot, SeriesGroup,
};
use foliarch_core::drawing::{PathCommand, Stroke};
use foliarch_core::word::Rgb;

use super::axis::union;
use super::label::{Spot, nearest};
use super::plot::{Layer, point_label, range};
use super::scale::{Request, Scale};
use super::scene::{Content, Face, Scene};
use super::text::{Block, Painter, Place};
use super::{MM, adjusted, arc, category_name, direction, disc, moved, reduced};
use crate::display::Area;
use foliarch_calc::value_format::format_number;

/// Distance of labels from the edge of a sector.
const LABEL_GAP: f32 = 150.0 * MM;

/// Most labels of sectors, and of parts of a bar.
const MAX_LABELS: usize = 1000;

/// Most labels that are moved apart.
const MAX_MOVED: usize = 100;

/// Fewest points of a pie with a second plot (`OfPieDataSrc::minPoints`).
const MIN_DIVIDED: usize = 4;

/// Sizes and places of a pie with a second plot, in multiples of the radius of
/// a normal one: both radii, the distance of both centres from the middle, and
/// the sides and half the height of a bar (`PieChart.hxx`).
const FIRST_RADIUS: f32 = 2.0 / 3.0;
const SECOND_RADIUS: f32 = 1.0 / 3.0;
const APART: f32 = 0.75;
const BAR_SIDES: [f32; 2] = [0.75, 1.25];
const BAR_HALF: f32 = 0.5;

/// Degrees between the corners that stand for the edge of a solid pie.
const CORNER: f64 = 4.0;

/// Most spokes of a radar chart.
const MAX_SPOKES: usize = 1000;

/// Part of a ring.
struct Sector {
    series: usize,
    index: usize,
    /// Centre of the chart, and the distance the sector was pulled out.
    center: [f32; 2],
    shift: f32,
    inner: f32,
    outer: f32,
    /// Angles in degrees, clockwise from the top.
    from: f64,
    to: f64,
    value: f64,
    total: f64,
}

impl Sector {
    fn middle(&self) -> f64 {
        (self.from + self.to) / 2.0
    }

    /// `ShapeFactory::createPieSegment2D`
    fn path(&self) -> Vec<PathCommand> {
        let center = moved(self.center, direction(self.middle()), self.shift);
        ring_part(center, [self.inner, self.outer], [self.from, self.to])
    }

    /// The point halfway between the sides at a distance from the edge.
    fn at(&self, radius: f32) -> [f32; 2] {
        moved(self.center, direction(self.middle()), radius + self.shift)
    }
}

/// A part of the bar next to a pie.
struct Cell {
    index: usize,
    area: Area,
    value: f64,
    total: f64,
}

/// All that a pie or doughnut consists of.
#[derive(Default)]
struct Plan {
    sectors: Vec<Sector>,
    cells: Vec<Cell>,
    /// Lines from a sector to the plot that divides it.
    links: Vec<[[f32; 2]; 2]>,
}

/// Where a pie lies: on the page, or on top of a disc that is seen from the
/// side. That one has a width of 1 before it is projected.
#[derive(Clone, Copy)]
struct Ground<'s>(Option<&'s Scene>);

impl Ground<'_> {
    /// The place on the page of a point at a height between 0 and 1.
    fn at(self, [x, y]: [f32; 2], height: f64) -> [f32; 2] {
        match self.0 {
            Some(scene) => scene.at(body_point([x, y], height)),
            None => [x, y],
        }
    }
}

fn body_point([x, y]: [f32; 2], height: f64) -> [f64; 3] {
    [f64::from(x), 1.0 - f64::from(y), height]
}

/// A label whose place can still change.
struct Placed<'c> {
    spot: Spot,
    labels: &'c DataLabels,
    block: Block,
    center: [f32; 2],
    /// Middle of the arc of the sector, and the direction to it.
    edge: [f32; 2],
    toward: [f32; 2],
    is_free: bool,
    is_moved: bool,
}

impl Placed<'_> {
    fn bounds(&self) -> Area {
        self.block.bounds(self.center, self.labels.rotation)
    }
}

/// The part of a ring between two angles in degrees, clockwise from the top.
pub(super) fn ring_part(
    center: [f32; 2],
    [inner, outer]: [f32; 2],
    [from, to]: [f64; 2],
) -> Vec<PathCommand> {
    let at = |radius, degrees| moved(center, direction(degrees), radius);
    if to - from > 359.99 && inner > 0.0 {
        // The other direction leaves the hole empty.
        let mut path = disc(center, outer);
        path.push(PathCommand::Move(at(inner, 360.0)));
        path.extend(arc(center, inner, 360.0, 0.0));
        path.push(PathCommand::Close);
        return path;
    }
    let mut path = vec![PathCommand::Move(at(outer, from))];
    path.extend(arc(center, outer, from, to));
    path.push(PathCommand::Line(at(inner, to)));
    if inner > 0.0 {
        path.extend(arc(center, inner, to, from));
    }
    path.push(PathCommand::Close);
    path
}

/// The largest square in the middle of an area.
fn square(area: Area) -> Area {
    let side = area.width.min(area.height);
    Area {
        x: area.x + (area.width - side) / 2.0,
        y: area.y + (area.height - side) / 2.0,
        width: side,
        height: side,
    }
}

pub(super) fn middle(area: Area) -> [f32; 2] {
    [area.x + area.width / 2.0, area.y + area.height / 2.0]
}

/// Plots of all points (`PieChart::createShapes`).
fn plan(group: &SeriesGroup, area: Area) -> Plan {
    let (start, leftward, is_ring) = match group.kind {
        GroupKind::Pie {
            start, leftward, ..
        } => (f64::from(start), leftward, false),
        GroupKind::Doughnut { start, leftward } => (f64::from(start), leftward, true),
        _ => return Plan::default(),
    };
    let rings = if is_ring { group.series.len() } else { 1 };
    let shown = || group.series.iter().take(rings);
    let explosions = shown().flat_map(|series| {
        let points = series.points.values().map(|point| point.explosion);
        points.chain([series.style.explosion])
    });
    // Sectors that are pulled out stay in the area.
    let most = explosions.fold(0.0, f32::max);
    let hole = usize::from(is_ring);
    let ring = area.width / 2.0 / ((rings + hole) as f32 + most);
    if let GroupKind::Pie {
        second: Some(second),
        ..
    } = group.kind
        && let Some(plan) = divided(group, second, area, ring)
    {
        return plan;
    }
    let mut out = Plan::default();
    for (s, series) in shown().enumerate() {
        let place = match is_ring && group.first_in_front {
            true => rings - 1 - s,
            false => s,
        };
        let circle = Circle {
            series: s,
            center: middle(area),
            inner: ring * (place * hole + hole) as f32 * f32::from(is_ring),
            outer: ring * (place + 1 + hole) as f32,
            start,
            leftward,
        };
        let values: Vec<_> = series
            .values
            .iter()
            .copied()
            .map(size)
            .enumerate()
            .collect();
        let total = values.iter().filter_map(|(_, v)| *v).sum();
        out.sectors
            .extend(circle.sectors(group, &values, total, ring));
    }
    out
}

/// The size that a value has in a pie.
fn size(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite()).map(|v| v.abs().min(1e300))
}

/// A ring before it is divided into sectors.
struct Circle {
    series: usize,
    center: [f32; 2],
    inner: f32,
    outer: f32,
    /// Start in degrees, clockwise from the top.
    start: f64,
    /// Whether the sectors follow each other counterclockwise.
    leftward: bool,
}

impl Circle {
    /// Sectors for points with these indexes and values, whose labels show
    /// shares of `total`.
    fn sectors(
        &self,
        group: &SeriesGroup,
        values: &[(usize, Option<f64>)],
        total: f64,
        ring: f32,
    ) -> Vec<Sector> {
        let own: f64 = values.iter().filter_map(|(_, v)| *v).sum();
        if own <= 0.0 {
            return Vec::new();
        }
        let mut sum = 0.0;
        let sectors = values.iter().filter_map(|(index, v)| {
            let v = (*v)?;
            let part = |sum: f64| 360.0 * (sum / own).min(1.0);
            let (from, to) = match self.leftward {
                true => (self.start - part(sum + v), self.start - part(sum)),
                false => (self.start + part(sum), self.start + part(sum + v)),
            };
            sum += v;
            let explosion = group.series[self.series].point(*index).explosion;
            Some(Sector {
                series: self.series,
                index: *index,
                center: self.center,
                shift: ring * explosion,
                inner: self.inner,
                outer: self.outer,
                from,
                to,
                value: v,
                total,
            })
        });
        sectors.collect()
    }
}

/// A pie whose last points are in a plot of their own, and together one sector
/// of the first. `None` if there are too few.
fn divided(group: &SeriesGroup, second: SecondPlot, area: Area, ring: f32) -> Option<Plan> {
    let leftward = matches!(group.kind, GroupKind::Pie { leftward: true, .. });
    let values: Vec<_> = group
        .series
        .first()?
        .values
        .iter()
        .copied()
        .map(size)
        .collect();
    let count = values.len();
    if count < MIN_DIVIDED {
        return None;
    }
    let total: f64 = values.iter().flatten().sum();
    let mut first: Vec<_> = values.into_iter().enumerate().collect();
    let last = first.split_off(count - second.points.clamp(1, count - 1));
    let sum: f64 = last.iter().filter_map(|(_, v)| *v).sum();
    if total <= 0.0 {
        return None;
    }
    let share = sum / total;
    // It has the formatting of a point after the last one, and is at the
    // right.
    first.push((count, Some(sum)));
    let half = area.width / 2.0;
    let [x, y] = middle(area);
    let left = Circle {
        series: 0,
        center: [x - APART * half, y],
        inner: 0.0,
        outer: ring * FIRST_RADIUS,
        start: match leftward {
            true => 90.0 - share * 180.0,
            false => 90.0 + share * 180.0,
        },
        leftward,
    };
    let mut out = Plan {
        sectors: left.sectors(group, &first, total, left.outer),
        ..Default::default()
    };

    // `PieChart::leftConnEndpoints`: lines start at the corners of the sector
    // or, if it is large, where they touch the circle.
    let touching = 1.0 / 3.0_f32;
    let (sin, cos) = (share as f32 * std::f32::consts::PI).sin_cos();
    let [dx, dy] = match share < f64::from(touching.acos()) / std::f64::consts::PI {
        true => [cos, sin],
        false => [touching, (1.0 - touching * touching).sqrt()],
    };
    let from = [left.center[0] + dx * left.outer, dy * left.outer];
    let to = if second.bar {
        let [left, right] = BAR_SIDES.map(|side| x + side * half);
        let mut bottom = y + BAR_HALF * half;
        for (index, value) in last {
            let Some(value) = value.filter(|v| *v > 0.0) else {
                continue;
            };
            let height = (value / sum) as f32 * 2.0 * BAR_HALF * half;
            bottom -= height;
            let area = Area {
                x: left,
                y: bottom,
                width: right - left,
                height,
            };
            out.cells.push(Cell {
                index,
                area,
                value,
                total,
            });
        }
        [left, BAR_HALF * half]
    } else {
        let right = Circle {
            series: 0,
            center: [x + APART * half, y],
            inner: 0.0,
            outer: ring * SECOND_RADIUS,
            start: 0.0,
            leftward,
        };
        out.sectors
            .extend(right.sectors(group, &last, total, right.outer));
        // Where the line touches the second circle.
        let (dx, dy, radius) = (from[0] - right.center[0], from[1], right.outer);
        let square = dx * dx + dy * dy;
        let beyond = (square - radius * radius).max(0.0).sqrt();
        let at = (radius * radius * dx + dy * radius * beyond) / square.max(1e-6);
        [
            right.center[0] + at,
            (radius * radius - at * at).max(0.0).sqrt(),
        ]
    };
    if sum > 0.0 {
        out.links = [-1.0, 1.0]
            .map(|side| [[from[0], y + side * from[1]], [to[0], y + side * to[1]]])
            .into();
    }
    Some(out)
}

/// Which side of a point a label is at, for an angle in degrees
/// anticlockwise from the right
/// (`getLabelScreenPositionAndAlignmentForUnitCircleValues`).
fn alignment(angle: f64) -> [f32; 2] {
    match angle.rem_euclid(360.0) {
        ..=5.0 | 355.0.. => [1.0, 0.0],
        ..85.0 => [1.0, -1.0],
        ..=95.0 => [0.0, -1.0],
        ..175.0 => [-1.0, -1.0],
        ..=185.0 => [-1.0, 0.0],
        ..265.0 => [-1.0, 1.0],
        ..=275.0 => [0.0, 1.0],
        _ => [1.0, 1.0],
    }
}

/// The middle of a label that has the given side at a point.
fn beside(block: &Block, degrees: f32, [x, y]: [f32; 2], side: [f32; 2]) -> [f32; 2] {
    let [width, height] = block.turned_size(degrees);
    [x + side[0] * width / 2.0, y + side[1] * height / 2.0]
}

impl Painter<'_, '_, '_> {
    /// Draws a pie or doughnut.
    pub fn pie(
        &mut self,
        chart: &Chart,
        group: &SeriesGroup,
        room: Area,
        fixed: Option<Area>,
    ) -> Result<()> {
        let page = Area {
            x: 0.0,
            y: 0.0,
            width: self.size[0],
            height: self.size[1],
        };
        let around = if fixed.is_some() { page } else { room };
        let solid = |area| {
            let view = chart.view.as_ref()?;
            Some(Scene::new(view, Content::Pie, area))
        };
        // A solid pie is measured before it is projected.
        let unit = Area {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let mut area = fixed.unwrap_or(reduced(room));
        if fixed.is_none() {
            let scene = solid(area);
            let ground = Ground(scene.as_ref());
            area = scene.as_ref().map_or(square(area), |scene| scene.area);
            let plan = plan(group, scene.as_ref().map_or(area, |_| unit));
            let labels = self.sector_labels(chart, group, &plan, ground, around)?;
            let labels = labels.iter().map(Placed::bounds);
            let cells = plan.cells.iter().map(|cell| cell.area);
            let second = plan.links.iter().flatten().map(|[x, _]| Area {
                x: *x,
                y: area.y,
                width: 0.0,
                height: 0.0,
            });
            let first = plan.sectors.iter().filter(|_| !plan.links.is_empty());
            let first = first.map(|sector| Area {
                x: sector.center[0] - sector.outer,
                y: area.y,
                width: 2.0 * sector.outer,
                height: 0.0,
            });
            let covered = labels.chain(cells).chain(second).chain(first);
            area = adjusted(area, covered.fold(area, union), room);
        }
        let scene = solid(area);
        let plan = match scene {
            Some(_) => plan(group, unit),
            None => {
                area = square(area);
                self.frame(area, &chart.plot);
                plan(group, area)
            }
        };
        let ground = Ground(scene.as_ref());
        let start = self.items.len();
        match &scene {
            Some(scene) => self.solid_sectors(group, &plan.sectors, scene),
            None => {
                for sector in &plan.sectors {
                    let style = group.series[sector.series].point(sector.index);
                    self.shape(sector.path(), &style.frame);
                }
            }
        }
        for cell in &plan.cells {
            self.frame(cell.area, &group.series[0].point(cell.index).frame);
        }
        self.lower_halos(start, None);
        for [from, to] in &plan.links {
            self.line(*from, *to, Some(Stroke::solid(Rgb(0, 0, 0), 1.0)));
        }
        let mut labels = self.sector_labels(chart, group, &plan, ground, around)?;
        for label in &mut labels {
            keep_inside(label, page);
        }
        move_apart(&mut labels, page);
        for label in &labels {
            let shift = label.labels.offset;
            let is_custom = shift != [0.0; 2];
            if label.labels.leader && (label.is_moved || is_custom) {
                self.leader(label, page);
            }
            self.draw_label(group, &label.spot, label.labels, &label.block, label.center);
        }
        Ok(())
    }

    /// Places the labels of sectors (`PieChart::createTextLabelShape`).
    fn sector_labels<'c>(
        &mut self,
        chart: &Chart,
        group: &'c SeriesGroup,
        plan: &Plan,
        ground: Ground,
        around: Area,
    ) -> Result<Vec<Placed<'c>>> {
        let is_ring = matches!(group.kind, GroupKind::Doughnut { .. });
        let mut out = Vec::new();
        for sector in plan.sectors.iter().take(MAX_LABELS) {
            let Some(labels) = group.series[sector.series].label(sector.index) else {
                continue;
            };
            let spot = Spot {
                series: sector.series,
                index: sector.index,
                at: sector.center,
                place: Place::Center,
                gap: 0.0,
                value: sector.value,
                total: sector.total,
            };
            let center = ground.at(sector.center, 1.0);
            let edge = ground.at(sector.at(sector.outer), 1.0);
            let [x, y] = sector.center;
            let reach = sector.outer + sector.shift;
            let radius = ground.at([x + reach, y], 1.0)[0] - center[0];
            let toward = match ground.0 {
                Some(_) => unit_vector(center, edge),
                None => direction(sector.middle()),
            };
            let position = match labels.position {
                _ if is_ring => LabelPosition::Center,
                // Shifts count from the place outside.
                _ if labels.offset != [0.0; 2] => LabelPosition::OutsideEnd,
                None => LabelPosition::BestFit,
                Some(position) => position,
            };
            let side = alignment(90.0 - sector.middle());
            let gap = if ground.0.is_some() { 0.0 } else { LABEL_GAP };
            let turn = labels.rotation;
            let outside = |painter: &mut Self| -> Result<Option<(Block, [f32; 2])>> {
                let most = around.width / 5.0;
                let free = match toward[0] > 1e-6 {
                    true => (around.width - edge[0]).abs(),
                    false => edge[0],
                };
                let limit = match labels.offset != [0.0; 2] {
                    true => most,
                    false => (free * 0.8).min(most),
                };
                let block = painter.label_block(chart, group, &spot, labels, limit)?;
                let mut at = moved(edge, toward, gap);
                let mut side = side;
                if ground.0.is_some() {
                    // Next to the upper or the lower edge, whichever is
                    // farther out.
                    let middle = ground.at(sector.center, 0.5);
                    let lower = ground.at(sector.at(sector.outer), 0.0);
                    let away = |[x, y]: [f32; 2]| (x - middle[0]).hypot(y - middle[1]);
                    if away(lower) > away(edge) {
                        at = lower;
                    }
                    let [x, y] = unit_vector(middle, at).map(f64::from);
                    side = alignment((-y).atan2(x).to_degrees());
                }
                Ok(block.map(|block| {
                    let center = beside(&block, turn, at, side);
                    (block, center)
                }))
            };
            let placed = if position == LabelPosition::OutsideEnd {
                outside(self)?
            } else {
                let limit = radius * 0.8;
                let block = self.label_block(chart, group, &spot, labels, limit)?;
                let Some(block) = block else { continue };
                match position {
                    LabelPosition::InsideEnd => {
                        let at = moved(edge, toward, -gap);
                        let center = beside(&block, turn, at, side.map(|v| -v));
                        Some((block, center))
                    }
                    LabelPosition::BestFit => match best_fit(sector, center, edge, &block, turn) {
                        Some(center) => Some((block, center)),
                        None => outside(self)?,
                    },
                    _ => {
                        let radius = (sector.inner + sector.outer) / 2.0;
                        Some((block, ground.at(sector.at(radius), 1.0)))
                    }
                }
            };
            let Some((block, center)) = placed else {
                continue;
            };
            out.push(Placed {
                spot,
                labels,
                block,
                center,
                edge,
                toward,
                is_free: position == LabelPosition::BestFit,
                is_moved: false,
            });
        }
        // Labels are always in the middle of the parts of a bar
        // (`PieChart::createBarLabelShape`).
        for cell in plan.cells.iter().take(MAX_LABELS) {
            let Some(labels) = group.series[0].label(cell.index) else {
                continue;
            };
            let center = middle(cell.area);
            let spot = Spot {
                series: 0,
                index: cell.index,
                at: center,
                place: Place::Center,
                gap: 0.0,
                value: cell.value,
                total: cell.total,
            };
            let limit = cell.area.width * 0.8;
            if let Some(block) = self.label_block(chart, group, &spot, labels, limit)? {
                out.push(Placed {
                    spot,
                    labels,
                    block,
                    center,
                    edge: center,
                    toward: [0.0; 2],
                    is_free: false,
                    is_moved: false,
                });
            }
        }
        Ok(out)
    }

    /// Draws sectors with an edge below them
    /// (`ShapeFactory::createPieSegment`).
    fn solid_sectors(&mut self, group: &SeriesGroup, sectors: &[Sector], scene: &Scene) {
        let style = |sector: &Sector| &group.series[sector.series].point(sector.index).frame;
        let mut parts: Vec<(&Sector, [f64; 2])> = Vec::new();
        for sector in sectors.iter().filter(|sector| sector.to > sector.from) {
            let ends = [sector.from, sector.to];
            if sector.to - sector.from <= 180.0 {
                parts.push((sector, ends));
                continue;
            }
            // Only sectors up to a half are convex. The others are cut where
            // it shows the least, which is the back.
            let (low, high) = (sector.to - 180.0, sector.from + 180.0);
            let back = (low / 360.0).ceil() * 360.0;
            let height = |degrees: &f64| degrees.to_radians().cos();
            let cut = match back <= high {
                true => back,
                false if height(&low) > height(&high) => low,
                false => high,
            };
            parts.push((sector, [sector.from, cut]));
            parts.push((sector, [cut, sector.to]));
        }
        let distance = |(sector, [from, to]): &(&Sector, [f64; 2])| {
            let [_, y] = moved(sector.center, direction(sector.middle()), sector.shift);
            y + direction((from + to) / 2.0)[1] * sector.outer / 2.0
        };
        parts.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
        for (sector, ends) in parts {
            let center = moved(sector.center, direction(sector.middle()), sector.shift);
            let arc = corners(center, sector.outer, ends);
            let upright = |a: [f32; 2], b: [f32; 2], is_flat| Face {
                points: vec![
                    body_point(a, 0.0),
                    body_point(b, 0.0),
                    body_point(b, 1.0),
                    body_point(a, 1.0),
                ],
                is_flat,
            };
            let mut faces: Vec<Face> = arc
                .windows(2)
                .map(|pair| upright(pair[0], pair[1], false))
                .collect();
            if let [first, .., last] = arc[..] {
                faces.push(upright(center, first, true));
                faces.push(upright(center, last, true));
            }
            let inside = moved(
                center,
                direction((ends[0] + ends[1]) / 2.0),
                sector.outer / 2.0,
            );
            self.body(scene, &faces, body_point(inside, 0.5), style(sector));
        }
        // Nothing is above the upper sides.
        for sector in sectors {
            let center = moved(sector.center, direction(sector.middle()), sector.shift);
            let mut points = corners(center, sector.outer, [sector.from, sector.to]);
            if sector.to - sector.from < 359.99 {
                points.push(center);
            }
            let face = Face {
                points: points.into_iter().map(|at| body_point(at, 1.0)).collect(),
                is_flat: true,
            };
            self.body(scene, &[face], body_point(center, 0.5), style(sector));
        }
    }

    /// Joins a label with its sector unless they are close to each other.
    fn leader(&mut self, label: &Placed, page: Area) {
        let mut bounds = label.bounds();
        bounds.x += label.labels.offset[0] * page.width;
        bounds.y += label.labels.offset[1] * page.height;
        let [x, y] = label.edge;
        let end = nearest(bounds, label.edge);
        let is_outside = (end[0] - x) * label.toward[0] + (end[1] - y) * label.toward[1] > 0.0;
        if is_outside {
            let color = match label.labels.props.color {
                Some(foliarch_core::word::Color::Rgb(color)) => color,
                _ => foliarch_core::word::Rgb(0, 0, 0),
            };
            self.leader_line(label.edge, end, color);
        }
    }

    /// Draws a radar chart (`NetChart.cxx`, `VPolarGrid.cxx`).
    pub fn radar(&mut self, chart: &Chart, room: Area, fixed: Option<Area>) -> Result<()> {
        let radars = chart.groups.iter().enumerate().filter(|(_, group)| {
            matches!(group.kind, GroupKind::Radar { .. }) && group.axes < chart.axes.len()
        });
        let layers: Vec<Layer> = radars
            .map(|(_, group)| Layer::new(group, chart.blanks))
            .collect();
        let Some(axes) = layers.first().and_then(|l| chart.axes.get(l.group.axes)) else {
            return Ok(());
        };
        let points = layers.iter().flat_map(|layer| &layer.points);
        let longest = points.map(Vec::len).max().unwrap_or(0);
        let count = longest
            .max(axes.categories.names.len())
            .clamp(1, MAX_SPOKES);
        let values = layers.iter().filter_map(|layer| layer.range(|_| true));
        let request = Request {
            range: range(values.flat_map(|(low, high)| [low, high])),
            min: axes.y.min,
            max: axes.y.max,
            major: axes.y.major,
            minor: axes.y.minor,
            minor_parts: axes.y.minor_parts,
            log: axes.y.log,
            reversed: axes.y.reversed,
            to_zero: true,
            intervals: 10,
            ..Default::default()
        };
        let (leftward, rings) = match layers[0].group.kind {
            GroupKind::Radar {
                leftward, rings, ..
            } => (leftward, rings),
            _ => (false, None),
        };
        let mut net = Net {
            axes,
            scale: Scale::new(&request),
            count,
            leftward,
            area: square(fixed.unwrap_or(reduced(room))),
        };
        let names = self.radar_names(chart, &net, layers[0].group.axes)?;
        let covered = |net: &Net| {
            let labels = names.iter().enumerate();
            labels.fold(net.area, |sum, (index, block)| {
                let center = net.name_center(index, block, room.height);
                union(sum, block.bounds(center, 0.0))
            })
        };
        if fixed.is_none() {
            net.area = square(adjusted(net.area, covered(&net), room));
        }
        let line = axes.y.text.size.map_or(200.0, |size| size.0 as f32) * 1.2;
        let most = (net.area.height / 2.0 / line) as usize;
        net.scale = Scale::new(&Request {
            intervals: rings.unwrap_or(most).clamp(2, 10),
            ..request
        });

        let ticks = net.scale.ticks();
        for value in &ticks {
            self.path(net.ring(*value), None, axes.y.major_grid);
        }
        if !axes.y.hidden {
            for spoke in 0..count {
                let stroke = axes.y.stroke;
                self.line(middle(net.area), net.at(spoke, 1.0), stroke);
            }
        }
        for layer in &layers {
            self.net(chart, &net, layer)?;
        }
        if !axes.x.hidden && axes.x.labels != LabelPlace::None {
            for (index, block) in names.iter().enumerate() {
                self.text(block, net.name_center(index, block, room.height), 0.0);
            }
        }
        if !axes.y.hidden && axes.y.labels != LabelPlace::None {
            for value in ticks {
                let text = format_number(&axes.y.format, value, chart.date_1904);
                let block = self.plain(&text, &axes.y.text, None)?;
                let at = net.at(0, net.scale.inside(value) as f32);
                // Next to the first ray, on the side away from the second.
                let (shift, side) = match leftward {
                    true => (250.0, Place::Right),
                    false => (-250.0, Place::Left),
                };
                let at = [at[0] + shift * MM, at[1]];
                self.text(&block, block.center(at, side, 0.0), 0.0);
            }
        }
        Ok(())
    }

    fn radar_names(&mut self, chart: &Chart, net: &Net, axes: usize) -> Result<Vec<Block>> {
        (0..net.count)
            .map(|index| {
                let name = category_name(chart, axes, index);
                self.plain(&name, &net.axes.x.text, Some(self.size[0] / 5.0))
            })
            .collect()
    }

    fn net(&mut self, chart: &Chart, net: &Net, layer: &Layer) -> Result<()> {
        let is_filled = matches!(layer.group.kind, GroupKind::Radar { filled: true, .. });
        let start = self.items.len();
        let mut spots = Vec::new();
        for (s, series, points) in layer.back_to_front() {
            let mut run = Vec::new();
            let mut runs = Vec::new();
            for (index, point) in points.iter().enumerate().take(net.count) {
                let Some(point) = point else {
                    runs.push(std::mem::take(&mut run));
                    continue;
                };
                let at = net.at(index, net.scale.inside(point.to) as f32);
                run.push((index, at));
                let marker = series.point(index).marker.as_ref();
                if let Some(labels) = series.label(index) {
                    let place = match labels.position {
                        None => match alignment(90.0 - net.angle(index)) {
                            [_, -1.0] => Place::Above,
                            [_, 1.0] => Place::Below,
                            [1.0, _] => Place::Right,
                            _ => Place::Left,
                        },
                        position => point_label(position),
                    };
                    spots.push(Spot {
                        series: s,
                        index,
                        at,
                        place,
                        gap: 100.0 * MM + marker.map_or(0.0, |marker| marker.size / 2.0),
                        value: point.value,
                        total: point.total,
                    });
                }
            }
            // The line returns to the first category.
            let is_closed = runs.is_empty() && points.len() >= net.count;
            if is_closed {
                run.extend(run.first().copied());
            }
            runs.push(run);
            for run in &runs {
                if is_filled {
                    let mut path: Vec<PathCommand> = Vec::new();
                    for (_, at) in run {
                        path.push(match path.is_empty() {
                            true => PathCommand::Move(*at),
                            false => PathCommand::Line(*at),
                        });
                    }
                    if path.len() > 1 {
                        path.push(PathCommand::Close);
                        self.shape(path, &series.style.frame);
                    }
                    continue;
                }
                self.runs(series, std::slice::from_ref(run));
                let count = run.len() - usize::from(is_closed && !run.is_empty());
                for (index, at) in run.iter().take(count) {
                    if let Some(marker) = &series.point(*index).marker {
                        self.marker(marker, *at);
                    }
                }
            }
        }
        self.lower_halos(start, None);
        self.labels(chart, layer.group, &spots)
    }
}

/// Corners of a polygon that stands for an arc.
fn corners(center: [f32; 2], radius: f32, [from, to]: [f64; 2]) -> Vec<[f32; 2]> {
    let count = ((to - from) / CORNER).ceil().clamp(1.0, 360.0) as usize;
    (0..=count)
        .map(|i| from + (to - from) * i as f64 / count as f64)
        .map(|degrees| moved(center, direction(degrees), radius))
        .collect()
}

/// The direction from a point to another one.
fn unit_vector([x, y]: [f32; 2], to: [f32; 2]) -> [f32; 2] {
    let (dx, dy) = (to[0] - x, to[1] - y);
    let length = dx.hypot(dy);
    match length > 0.0 {
        true => [dx / length, dy / length],
        false => [0.0, -1.0],
    }
}

/// Scales of a radar chart.
struct Net<'c> {
    axes: &'c Axes,
    scale: Scale,
    /// Number of spokes.
    count: usize,
    /// Whether they follow each other counterclockwise.
    leftward: bool,
    area: Area,
}

impl Net<'_> {
    fn angle(&self, index: usize) -> f64 {
        let angle = index as f64 / self.count as f64 * 360.0;
        if self.leftward { -angle } else { angle }
    }

    /// A point on a spoke at a fraction of its length.
    fn at(&self, spoke: usize, part: f32) -> [f32; 2] {
        let radius = self.area.width / 2.0 * part;
        moved(middle(self.area), direction(self.angle(spoke)), radius)
    }

    /// The line through all spokes at a value.
    fn ring(&self, value: f64) -> Vec<PathCommand> {
        let part = self.scale.inside(value) as f32;
        let mut path = vec![PathCommand::Move(self.at(0, part))];
        path.extend((1..self.count).map(|spoke| PathCommand::Line(self.at(spoke, part))));
        path.push(PathCommand::Close);
        path
    }

    /// `VPolarAngleAxis::createTextShapes_ForAngleAxis`
    fn name_center(&self, index: usize, block: &Block, room: f32) -> [f32; 2] {
        let angle = self.angle(index);
        let at = moved(self.at(index, 1.0), direction(angle), room / 45.0);
        beside(block, 0.0, at, alignment(90.0 - angle))
    }
}

/// Moves a label that crosses the edge of the chart.
fn keep_inside(label: &mut Placed, page: Area) {
    let bounds = label.bounds();
    let shift = |at: f32, size: f32, room: f32| {
        let over = (at + size - room).max(0.0);
        if at < 0.0 { -at } else { -over }
    };
    label.center[0] += shift(bounds.x, bounds.width, page.width);
    label.center[1] += shift(bounds.y, bounds.height, page.height);
}

/// Moves labels along the circle until they do not cover each other
/// (`PieChart::rearrangeLabelToAvoidOverlapIfRequested`, simplified: each
/// label only moves clockwise, away from those before it).
fn move_apart(labels: &mut [Placed], page: Area) {
    if labels.len() > MAX_MOVED {
        return;
    }
    for _ in 0..50 {
        let mut is_done = true;
        for index in 1..labels.len() {
            let (before, rest) = labels.split_at_mut(index);
            let Some(label) = rest.first_mut().filter(|label| label.is_free) else {
                continue;
            };
            for other in before {
                let (a, b) = (label.bounds(), other.bounds());
                let width = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
                let height = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
                if width <= 0.0 || height <= 0.0 {
                    continue;
                }
                let along = [-label.toward[1], label.toward[0]];
                let shift = match along[0].abs() > along[1].abs() {
                    true => width + page.width / 50.0,
                    false => height + page.height / 50.0,
                };
                let old = label.center;
                label.center = moved(old, along, shift);
                let new = label.bounds();
                let is_inside = new.x >= 0.0
                    && new.y >= 0.0
                    && new.x + new.width <= page.width
                    && new.y + new.height <= page.height;
                if is_inside {
                    label.is_moved = true;
                    is_done = false;
                } else {
                    label.center = old;
                }
            }
        }
        if is_done {
            break;
        }
    }
}

/// The middle of a label inside a sector, as far out as possible, or `None`
/// if it does not fit (`PieChart::performLabelBestFitInnerPlacement`).
fn best_fit(
    sector: &Sector,
    center: [f32; 2],
    edge: [f32; 2],
    block: &Block,
    turn: f32,
) -> Option<[f32; 2]> {
    // The ray through the middle of the sector meets the nearest edge of the
    // label in P, which divides it. The corner farthest from the centre
    // touches the circle.
    let radius = f64::from((edge[0] - center[0]).hypot(edge[1] - center[1])) * (1.0 - 0.025);
    let [width, height] = block.turned_size(turn).map(f64::from);
    let half = (sector.to - sector.from) / 2.0;
    let ray = direction(sector.middle()).map(f64::from);
    let toward = [ray[0], ray[1]];
    let is_upright = toward[0].abs() >= toward[1].abs();
    // Along the nearest edge, and away from the centre.
    let (edge, depth) = if is_upright {
        (height, width)
    } else {
        (width, height)
    };
    let (across, away) = match is_upright {
        true => (toward[1], toward[0]),
        false => (toward[0], toward[1]),
    };
    // P is in the middle of the edge on an axis, and at its end on a
    // diagonal.
    let tilt = (across.abs().atan2(away.abs()).to_degrees() / 45.0).clamp(0.0, 1.0);
    let near = edge / 2.0 * (1.0 - tilt);
    let far = edge - near;
    if far.hypot(depth) > radius {
        return None;
    }
    // Distance d of P along the ray for which the farthest corner,
    // d * ray + (far, depth), is on the circle.
    let (u, v) = (across.abs(), away.abs());
    let dot = u * far + v * depth;
    let distance = -dot + (dot * dot + radius * radius - far * far - depth * depth).sqrt();
    if !(distance.is_finite() && distance >= 0.0) {
        return None;
    }
    let nearest = [distance * u - near, distance * v];
    let corners = [
        [nearest[0], nearest[1]],
        [nearest[0] + edge, nearest[1]],
        [nearest[0], nearest[1] + depth],
    ];
    let angle = u.atan2(v);
    let fits = |[x, y]: [f64; 2]| (x.atan2(y) - angle).abs().to_degrees() <= half;
    // An edge across an axis is the closest to the centre; otherwise the
    // corner beyond it matters.
    let second = if nearest[0] <= 0.0 {
        corners[0]
    } else {
        corners[2]
    };
    if !fits(corners[1]) || !fits(second) {
        return None;
    }
    let sign = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
    let along = (nearest[0] + edge / 2.0) * sign(across);
    let away = (nearest[1] + depth / 2.0) * sign(away);
    let [dx, dy] = if is_upright {
        [away, along]
    } else {
        [along, away]
    };
    Some([center[0] + dx as f32, center[1] + dy as f32])
}
