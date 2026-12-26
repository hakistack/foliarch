//! Bars and walls of three-dimensional charts.

use foliarch_core::chart::{Chart, GroupKind, LabelPosition, Solid, Stacking, View};
use foliarch_core::drawing::Stroke;

use super::MM;
use super::axis::Grid;
use super::label::Spot;
use super::plot::{Layer, Point, bar_label, bar_place};
use super::scene::{Content, Face, Scene};
use super::text::Painter;
use crate::display::Area;

/// Distance of labels from their bars.
const LABEL_GAP: f32 = 260.0 * MM;

/// Part of its room that a bar takes between the back and the front
/// (`BarChart::doXSlot`).
const THICKNESS: f64 = 0.5;

/// Sides that stand for a curved surface, and what is left of them if there
/// are more bars than this.
const SIDES: usize = 32;
const FEW_SIDES: usize = 8;
const MANY_BARS: usize = 1000;

/// A bar whose place is known.
struct Bar {
    series: usize,
    index: usize,
    point: Point,
    /// Middle and width along the axis of the categories.
    middle: f64,
    width: f64,
    /// Ends along the axis of the values.
    ends: [f64; 2],
    /// Middle and thickness between the back and the front.
    depth: f64,
    thickness: f64,
    /// Width at both ends relative to the full one.
    taper: [f64; 2],
    shape: Solid,
    /// Whether a part of it is within the scale.
    is_visible: bool,
}

/// The box around the bars of a chart in an area
/// (`BarChart::getPreferredDiagramAspectRatio`).
pub(super) fn bar_scene(view: &View, layer: &Layer, slots: f64, area: Area) -> Scene {
    let rows = Rows::new(layer);
    let depth = match rows.width(layer) {
        Some(width) => {
            let beside = if rows.is_deep { 1.0 } else { rows.count };
            rows.deep_count() / (slots * (1.0 + (beside - 1.0) * width))
        }
        None => 1.0,
    };
    let horizontal = super::is_horizontal(layer.group);
    Scene::new(view, Content::Bars { depth, horizontal }, area)
}

/// How bars share the room of a category.
struct Rows {
    /// Bars side by side or behind each other.
    count: f64,
    is_deep: bool,
    is_stacked: bool,
}

impl Rows {
    fn new(layer: &Layer) -> Self {
        let (is_deep, is_stacked) = match layer.group.kind {
            GroupKind::Bar { stacking, deep, .. } => (deep, stacking != Stacking::None),
            _ => (false, false),
        };
        Self {
            count: if is_stacked {
                1.0
            } else {
                layer.points.len().max(1) as f64
            },
            is_deep,
            is_stacked,
        }
    }

    fn deep_count(&self) -> f64 {
        if self.is_deep { self.count } else { 1.0 }
    }

    /// Width of a bar as a part of the category.
    fn width(&self, layer: &Layer) -> Option<f64> {
        let GroupKind::Bar { gap, overlap, .. } = layer.group.kind else {
            return None;
        };
        let beside = if self.is_deep { 1.0 } else { self.count };
        let step = 1.0 - f64::from(overlap);
        Some(1.0 / (1.0 + f64::from(gap) + step * (beside - 1.0)))
    }
}

/// Bars of a group from the farthest to the closest one.
fn bars(grid: &Grid, scene: &Scene, layer: &Layer) -> Vec<Bar> {
    let rows = Rows::new(layer);
    let (Some(width), GroupKind::Bar { gap, overlap, .. }) = (rows.width(layer), &layer.group.kind)
    else {
        return Vec::new();
    };
    let slot = grid.x.slot();
    let direction = if grid.x.is_reversed() { -1.0 } else { 1.0 };
    let mut out = Vec::new();
    for (s, points) in layer.points.iter().enumerate() {
        let place = if rows.is_stacked { 0.0 } else { s as f64 };
        let (beside, behind) = if rows.is_deep {
            (0.0, place)
        } else {
            (place, 0.0)
        };
        let offset = f64::from(*gap) / 2.0 + beside * (1.0 - f64::from(*overlap)) + 0.5;
        let offset = (offset * width - 0.5) * slot * direction;
        let shape = layer
            .group
            .series
            .get(s)
            .map_or(Solid::Block, |series| series.solid);
        for (index, point) in points.iter().enumerate() {
            let (Some(point), Some(middle)) = (point, grid.x.point(index)) else {
                continue;
            };
            let start = match rows.is_stacked {
                true => point.from,
                false => grid.y.origin(),
            };
            // A bar without height is a flat lid at the start of the axis,
            // but not on top of others.
            if rows.is_stacked && point.from == point.to && point.from != 0.0 {
                continue;
            }
            if !grid.y.reaches(start, point.to) {
                continue;
            }
            let ends = [start, point.to].map(|v| grid.y.inside(v));
            // Cones end in the top of the whole pile.
            let top = match rows.is_stacked {
                true => pile(layer, index, point.to < point.from),
                false => point.to,
            };
            let part = |value: f64| match top == 0.0 {
                true => 1.0,
                false => ((top - value) / top).clamp(0.0, 1.0),
            };
            let (low, high) = grid.y.limits();
            let taper = match shape {
                Solid::Cone | Solid::Pyramid => [start, point.to].map(|v| part(v.clamp(low, high))),
                _ => [1.0; 2],
            };
            let deep = 1.0 / rows.deep_count();
            out.push(Bar {
                series: s,
                index,
                point: *point,
                middle: middle + offset,
                width: width * slot,
                ends,
                depth: 1.0 - (behind + 0.5) * deep,
                thickness: THICKNESS * deep,
                taper,
                shape,
                is_visible: ends[0] != ends[1] || point.from == point.to,
            });
        }
    }
    let [right, up, near] = scene.eye;
    let (across, along) = if grid.swapped {
        (up, right)
    } else {
        (right, up)
    };
    let distances = |bar: &Bar| {
        let middle = (bar.ends[0] + bar.ends[1]) / 2.0;
        [near - bar.depth, across - bar.middle, along - middle].map(f64::abs)
    };
    out.sort_by(|a, b| {
        let pairs = distances(b).into_iter().zip(distances(a));
        pairs
            .map(|(b, a)| b.total_cmp(&a))
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// End of all bars of a category in one direction.
fn pile(layer: &Layer, index: usize, is_down: bool) -> f64 {
    let points = layer
        .points
        .iter()
        .filter_map(|points| points.get(index).copied().flatten());
    points
        .map(|point| point.to)
        .fold(0.0, |end, to| match is_down {
            true => f64::min(end, to),
            false => f64::max(end, to),
        })
}

impl Bar {
    /// The outline of a cross section at one of the ends.
    fn ring(&self, grid: &Grid, end: usize, sides: usize) -> Vec<[f64; 3]> {
        // Bars without height still have an upper and a lower side.
        let at = self.ends[end] + if end == 0 { 0.0 } else { 1e-7 };
        let half = [self.width, self.thickness].map(|size| size / 2.0 * self.taper[end]);
        let place =
            |x: f64, z: f64| grid.unit(self.middle + x * half[0], at, self.depth + z * half[1]);
        match self.shape {
            Solid::Block | Solid::Pyramid => [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]
                .map(|[x, z]| place(x, z))
                .into(),
            Solid::Cylinder | Solid::Cone => (0..sides)
                .map(|i| {
                    let (sin, cos) = (std::f64::consts::TAU * i as f64 / sides as f64).sin_cos();
                    place(cos, sin)
                })
                .collect(),
        }
    }

    fn faces(&self, grid: &Grid, sides: usize) -> Vec<Face> {
        let rings = [0, 1].map(|end| self.ring(grid, end, sides));
        let is_flat = matches!(self.shape, Solid::Block | Solid::Pyramid);
        let count = rings[0].len();
        let mut out: Vec<Face> = (0..count)
            .map(|i| {
                let next = (i + 1) % count;
                Face {
                    points: vec![rings[0][i], rings[0][next], rings[1][next], rings[1][i]],
                    is_flat,
                }
            })
            .collect();
        out.extend(rings.map(|points| Face {
            points,
            is_flat: true,
        }));
        out
    }
}

impl Painter<'_, '_, '_> {
    /// Draws the walls and the floor (`VDiagram::createShapes_3d`).
    pub fn walls(&mut self, chart: &Chart, scene: &Scene) {
        let side = if scene.is_right { 1.0 } else { 0.0 };
        let back = if scene.is_front { 1.0 } else { 0.0 };
        self.wall(
            scene,
            [
                [side, 0.0, 0.0],
                [side, 1.0, 0.0],
                [side, 1.0, 1.0],
                [side, 0.0, 1.0],
            ],
            &chart.plot,
        );
        self.wall(
            scene,
            [
                [0.0, 0.0, back],
                [1.0, 0.0, back],
                [1.0, 1.0, back],
                [0.0, 1.0, back],
            ],
            &chart.plot,
        );
        if let Some(view) = &chart.view
            && !scene.is_below
        {
            self.wall(
                scene,
                [
                    [0.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [1.0, 0.0, 1.0],
                    [0.0, 0.0, 1.0],
                ],
                &view.floor,
            );
        }
    }

    /// Draws lines at the ticks of an axis along the wall at the back, and
    /// along the floor or the wall at the side (`VCartesianGrid.cxx`).
    pub fn wall_lines(&mut self, scene: &Scene, horizontal: bool, ticks: &[f64], stroke: Stroke) {
        let side = if scene.is_right { 1.0 } else { 0.0 };
        let back = if scene.is_front { 1.0 } else { 0.0 };
        let stroke = scene.stroke(Some(stroke));
        for at in ticks {
            let (across, along) = match horizontal {
                true => (
                    [[*at, 0.0, back], [*at, 1.0, back]],
                    [[*at, 0.0, 0.0], [*at, 0.0, 1.0]],
                ),
                false => (
                    [[0.0, *at, back], [1.0, *at, back]],
                    [[side, *at, 0.0], [side, *at, 1.0]],
                ),
            };
            self.line(scene.at(across[0]), scene.at(across[1]), stroke);
            if !horizontal || !scene.is_below {
                self.line(scene.at(along[0]), scene.at(along[1]), stroke);
            }
        }
    }

    /// Draws bars as solid bodies (`BarChart::createShapes`).
    pub fn solid_bars(&mut self, grid: &Grid, scene: &Scene, layer: &Layer, spots: &mut Vec<Spot>) {
        let bars = bars(grid, scene, layer);
        let sides = if bars.len() > MANY_BARS {
            FEW_SIDES
        } else {
            SIDES
        };
        for bar in bars.iter().filter(|bar| bar.is_visible) {
            let series = &layer.group.series[bar.series];
            let middle = (bar.ends[0] + bar.ends[1]) / 2.0 + 0.5e-7;
            let inside = grid.unit(bar.middle, middle, bar.depth);
            self.body(
                scene,
                &bar.faces(grid, sides),
                inside,
                &series.point(bar.index).frame,
            );
        }
        for bar in &bars {
            let Some(labels) = layer.group.series[bar.series].label(bar.index) else {
                continue;
            };
            let default = match Rows::new(layer).is_stacked {
                true => LabelPosition::Center,
                false => LabelPosition::OutsideEnd,
            };
            let position = labels.position.unwrap_or(default);
            let (at, is_up) = bar_label(position, bar.ends[0], bar.ends[1]);
            // Labels are at the front of the bar, or on its axis if they are
            // in the middle (`getLabelScreenPositionAndAlignment`). There, the
            // upper end of a cone counts as thicker than the chart, unless it
            // is a tip.
            let [lower, upper] = match (bar.shape, bar.taper) {
                (Solid::Cone | Solid::Pyramid, [lower, upper]) if upper > 0.0 => {
                    [lower, f64::INFINITY]
                }
                (_, taper) => taper,
            };
            let half = match position {
                LabelPosition::OutsideEnd | LabelPosition::InsideEnd => upper,
                LabelPosition::InsideBase => lower,
                _ => (upper - lower).abs() / 2.0,
            };
            spots.push(Spot {
                series: bar.series,
                index: bar.index,
                at: grid.at_depth(
                    bar.middle,
                    at,
                    (bar.depth + half * bar.thickness / 2.0).min(1.0),
                ),
                place: bar_place(is_up, grid.swapped),
                gap: LABEL_GAP,
                value: bar.point.value,
                total: bar.point.total,
            });
        }
    }
}
