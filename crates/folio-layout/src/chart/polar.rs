//! Pie, doughnut and radar charts.

use folio_core::Result;
use folio_core::chart::{
    Axes, Chart, DataLabels, GroupKind, LabelPlace, LabelPosition, SeriesGroup,
};
use folio_core::drawing::PathCommand;

use super::axis::union;
use super::format::format_number;
use super::label::{Spot, nearest};
use super::plot::{Layer, point_label, range};
use super::scale::{Request, Scale};
use super::text::{Block, Painter, Place};
use super::{MM, adjusted, arc, category_name, direction, disc, moved, reduced};
use crate::display::Area;

/// Distance of labels from the edge of a sector.
const LABEL_GAP: f32 = 150.0 * MM;

/// Most labels that are moved apart.
const MAX_MOVED: usize = 100;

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
        let at = |radius, degrees| moved(center, direction(degrees), radius);
        if self.to - self.from > 359.99 && self.inner > 0.0 {
            // The other direction leaves the hole empty.
            let mut path = disc(center, self.outer);
            path.push(PathCommand::Move(at(self.inner, 360.0)));
            path.extend(arc(center, self.inner, 360.0, 0.0));
            path.push(PathCommand::Close);
            return path;
        }
        let mut path = vec![PathCommand::Move(at(self.outer, self.from))];
        path.extend(arc(center, self.outer, self.from, self.to));
        path.push(PathCommand::Line(at(self.inner, self.to)));
        if self.inner > 0.0 {
            path.extend(arc(center, self.inner, self.to, self.from));
        }
        path.push(PathCommand::Close);
        path
    }

    /// The point halfway between the sides at a distance from the edge.
    fn at(&self, radius: f32) -> [f32; 2] {
        moved(self.center, direction(self.middle()), radius + self.shift)
    }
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

fn middle(area: Area) -> [f32; 2] {
    [area.x + area.width / 2.0, area.y + area.height / 2.0]
}

/// Sectors of all rings (`PieChart::createShapes`).
fn sectors(group: &SeriesGroup, area: Area) -> Vec<Sector> {
    let (start, is_ring) = match group.kind {
        GroupKind::Pie { start } => (f64::from(start), false),
        GroupKind::Doughnut { start } => (f64::from(start), true),
        _ => return Vec::new(),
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
    let mut out = Vec::new();
    for (s, series) in shown().enumerate() {
        let value = |v: &Option<f64>| v.filter(|v| v.is_finite()).map(|v| v.abs().min(1e300));
        let total: f64 = series.values.iter().filter_map(value).sum();
        if total <= 0.0 {
            continue;
        }
        let mut sum = 0.0;
        for (index, v) in series.values.iter().enumerate() {
            let Some(v) = value(v) else { continue };
            let angle = |sum: f64| start + 360.0 * (sum / total).min(1.0);
            let (from, to) = (angle(sum), angle(sum + v));
            sum += v;
            let explosion = series.point(index).explosion;
            out.push(Sector {
                series: s,
                index,
                center: middle(area),
                shift: ring * explosion,
                inner: ring * (s * hole + hole) as f32 * f32::from(is_ring),
                outer: ring * (s + 1 + hole) as f32,
                from,
                to,
                value: v,
                total,
            });
        }
    }
    out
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
        let mut area = square(fixed.unwrap_or(reduced(room)));
        let page = Area {
            x: 0.0,
            y: 0.0,
            width: self.size[0],
            height: self.size[1],
        };
        let around = if fixed.is_some() { page } else { room };
        if fixed.is_none() {
            let labels = self.sector_labels(chart, group, &sectors(group, area), around)?;
            let covered = labels
                .iter()
                .fold(area, |sum, label| union(sum, label.bounds()));
            area = square(adjusted(area, covered, room));
        }
        self.frame(area, &chart.plot);
        let sectors = sectors(group, area);
        for sector in &sectors {
            let style = group.series[sector.series].point(sector.index);
            self.path(sector.path(), style.frame.fill.clone(), style.frame.stroke);
        }
        let mut labels = self.sector_labels(chart, group, &sectors, around)?;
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
        sectors: &[Sector],
        around: Area,
    ) -> Result<Vec<Placed<'c>>> {
        let is_ring = matches!(group.kind, GroupKind::Doughnut { .. });
        let mut out = Vec::new();
        for sector in sectors.iter().take(1000) {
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
            let angle = sector.middle();
            let toward = direction(angle);
            let edge = sector.at(sector.outer);
            let position = match labels.position {
                _ if is_ring => LabelPosition::Center,
                // Shifts count from the place outside.
                _ if labels.offset != [0.0; 2] => LabelPosition::OutsideEnd,
                None => LabelPosition::BestFit,
                Some(position) => position,
            };
            let side = alignment(90.0 - angle);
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
                let at = moved(edge, toward, LABEL_GAP);
                Ok(block.map(|block| {
                    let center = beside(&block, turn, at, side);
                    (block, center)
                }))
            };
            let placed = if position == LabelPosition::OutsideEnd {
                outside(self)?
            } else {
                let limit = (sector.outer + sector.shift) * 0.8;
                let block = self.label_block(chart, group, &spot, labels, limit)?;
                let Some(block) = block else { continue };
                match position {
                    LabelPosition::InsideEnd => {
                        let at = moved(edge, toward, -LABEL_GAP);
                        let center = beside(&block, turn, at, side.map(|v| -v));
                        Some((block, center))
                    }
                    LabelPosition::BestFit => match best_fit(sector, &block, turn) {
                        Some(center) => Some((block, center)),
                        None => outside(self)?,
                    },
                    _ => {
                        let radius = (sector.inner + sector.outer) / 2.0;
                        Some((block, sector.at(radius)))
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
        Ok(out)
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
                Some(folio_core::word::Color::Rgb(color)) => color,
                _ => folio_core::word::Rgb(0, 0, 0),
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
        let values = layers.iter().filter_map(Layer::range);
        let request = Request {
            range: range(values.flat_map(|(low, high)| [low, high])),
            min: axes.y.min,
            max: axes.y.max,
            major: axes.y.major,
            minor: axes.y.minor,
            log: axes.y.log,
            reversed: axes.y.reversed,
            to_zero: true,
            intervals: 10,
            ..Default::default()
        };
        let mut net = Net {
            axes,
            scale: Scale::new(&request),
            count,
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
            intervals: most.clamp(2, 10),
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
                let at = [at[0] - 250.0 * MM, at[1]];
                self.text(&block, block.center(at, Place::Left, 0.0), 0.0);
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
        let is_filled = layer.group.kind == GroupKind::Radar { filled: true };
        let mut spots = Vec::new();
        for (s, (series, points)) in layer.group.series.iter().zip(&layer.points).enumerate() {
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
                        let frame = &series.style.frame;
                        self.path(path, frame.fill.clone(), frame.stroke);
                    }
                    continue;
                }
                self.run(series, run);
                let count = run.len() - usize::from(is_closed && !run.is_empty());
                for (index, at) in run.iter().take(count) {
                    if let Some(marker) = &series.point(*index).marker {
                        self.marker(marker, *at);
                    }
                }
            }
        }
        self.labels(chart, layer.group, &spots)
    }
}

/// Scales of a radar chart.
struct Net<'c> {
    axes: &'c Axes,
    scale: Scale,
    /// Number of spokes.
    count: usize,
    area: Area,
}

impl Net<'_> {
    fn angle(&self, index: usize) -> f64 {
        index as f64 / self.count as f64 * 360.0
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
fn best_fit(sector: &Sector, block: &Block, turn: f32) -> Option<[f32; 2]> {
    // The ray through the middle of the sector meets the nearest edge of the
    // label in P, which divides it. The corner farthest from the centre
    // touches the circle.
    let radius = f64::from(sector.outer + sector.shift) * (1.0 - 0.025);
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
    Some([sector.center[0] + dx as f32, sector.center[1] + dy as f32])
}
