//! Projection of three-dimensional charts.
//!
//! Points are fractions of the box around the data: from the left to the
//! right, from the bottom to the top and from the back to the front. A chart
//! has few convex bodies, so that it is enough to draw them from the back to
//! the front.

use foliarch_core::chart::{Frame, View};
use foliarch_core::drawing::{Fill, Paint, PathCommand, Stroke};
use foliarch_core::word::Rgb;

use super::MM;
use super::text::Painter;
use crate::display::Area;

type Vector = [f64; 3];

/// Direction to the lamp (`View3DConverter::convertFromModel`). The part
/// towards the eye is longer than in the source, as measured on pages of
/// LibreOffice.
const LAMP: Vector = [0.183, 0.365, 0.96];

/// The longest edge of a box before it is made as large as it is on the page
/// (`FIXED_SIZE_FOR_3D_CHART_VOLUME`).
const FULL_SIZE: f64 = 10_000.0 * MM as f64;

/// Limits of the height of the box that follows from the area.
const SHORTEST: f64 = 0.2;
const LONGEST: f64 = 5.0;

/// What is drawn in a scene.
#[derive(Clone, Copy, Debug)]
pub(super) enum Content {
    /// Bars in a box of this depth, relative to the axis of the categories.
    Bars { depth: f64, horizontal: bool },
    /// A disc that lies on the ground. Its top is the front.
    Pie,
}

/// A box around the data, projected to the page.
#[derive(Clone, Debug)]
pub(super) struct Scene {
    /// The smallest area around the projected box.
    pub area: Area,
    /// Whether the wall at the side is at the right, the wall across at the
    /// front and the floor out of sight, because the box is seen from behind
    /// or below.
    pub is_right: bool,
    pub is_front: bool,
    pub is_below: bool,
    /// Position of the eye.
    pub eye: Vector,
    /// Rows that turn or shear the box.
    matrix: [Vector; 3],
    /// Edges of the box; the longest is 1.
    size: Vector,
    distance: Option<f64>,
    /// Light on every side, and from the lamp.
    light: [f64; 2],
    zoom: f64,
    /// Left and top edge before the scene is zoomed.
    corner: [f64; 2],
}

impl Scene {
    /// Fits a box into an area. Its height follows from the area, too
    /// (`VDiagram::adjustAspectRatio3d` and `adjustPosAndSize_3d`).
    pub fn new(view: &View, content: Content, room: Area) -> Self {
        let elevation = f64::from(view.elevation).to_radians();
        let turn = -f64::from(view.turn).to_radians();
        let (matrix, across, along) = match content {
            Content::Pie => {
                let tilt = elevation - std::f64::consts::FRAC_PI_2;
                (turned(tilt, 0.0), 0.0, 0.0)
            }
            Content::Bars { .. } if view.oblique => {
                // `ThreeDHelper::adaptRadAnglesForRightAngledAxes`
                let turn = turn.sin().atan2(turn.cos());
                let turn = turn.clamp(-45f64.to_radians(), 45f64.to_radians());
                let matrix = [[1.0, 0.0, turn], [0.0, 1.0, -elevation], [0.0, 0.0, 1.0]];
                (matrix, turn.sin().abs(), elevation.sin().abs())
            }
            Content::Bars { .. } => (turned(elevation, turn), 0.0, 0.0),
        };
        let (width, height) = (f64::from(room.width), f64::from(room.height));
        let size = match content {
            Content::Pie => [1.0, 1.0, 0.1],
            Content::Bars { depth, horizontal } => {
                let depth = depth.clamp(0.05, 10.0);
                // The categories have a length of 1. The page is as many
                // times as long the other way.
                let (page, own, other) = match horizontal {
                    false => (height / width, across, along),
                    true => (width / height, along, across),
                };
                let length = if view.oblique {
                    page * (own * depth + 1.0) - other * depth
                } else {
                    // Angle on the page between the axis of the categories
                    // and the horizon.
                    let [row, second, _] = matrix;
                    let lean = second[0].abs().atan2(row[0].abs());
                    let (sin, cos) = lean.sin_cos();
                    let divisor = page * sin - cos;
                    match divisor.abs() > 1e-9 {
                        true => (sin - page * cos) / divisor,
                        false => 1.0,
                    }
                };
                let length = match length.is_finite() {
                    true => length.clamp(SHORTEST, LONGEST),
                    false => 1.0,
                };
                let longest = depth.max(length).max(1.0);
                match horizontal {
                    false => [1.0, length, depth],
                    true => [length, 1.0, depth],
                }
                .map(|edge| edge / longest)
            }
        };
        let distance = view.distance.map(f64::from);
        // Without perspective, the eye is very far away.
        let far = distance.unwrap_or(1e6);
        let eye = match view.oblique {
            true => [-matrix[0][2] * far, -matrix[1][2] * far, far],
            false => matrix[2].map(|v| v * far),
        };
        let mut out = Self {
            area: room,
            is_right: match view.oblique {
                true => matrix[0][2] > 0.0,
                false => matrix[2][0] < 0.0,
            },
            is_front: matrix[2][2] < 0.0,
            is_below: match view.oblique {
                true => elevation < 0.0,
                false => matrix[2][1] < 0.0,
            },
            eye: std::array::from_fn(|i| eye[i] / size[i] + 0.5),
            matrix,
            size,
            distance,
            light: match content {
                Content::Bars { .. } => [0.8, 0.4],
                Content::Pie => [0.7, 0.3],
            },
            zoom: 1.0,
            corner: [0.0; 2],
        };
        let corners = (0..8).map(|i| {
            let edge = |bit: i32| f64::from((i >> bit) & 1);
            out.flat([edge(0), edge(1), edge(2)])
        });
        let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
        for corner in corners {
            for i in 0..2 {
                low[i] = low[i].min(corner[i]);
                high[i] = high[i].max(corner[i]);
            }
        }
        let extent = [high[0] - low[0], high[1] - low[1]].map(|v| v.max(1e-6));
        out.zoom = (width / extent[0]).min(height / extent[1]);
        out.corner = low;
        let used = extent.map(|v| (v * out.zoom) as f32);
        out.area = Area {
            x: room.x + (room.width - used[0]) / 2.0,
            y: room.y + (room.height - used[1]) / 2.0,
            width: used[0],
            height: used[1],
        };
        out
    }

    fn turned(&self, [x, y, z]: Vector) -> Vector {
        self.matrix.map(|[a, b, c]| a * x + b * y + c * z)
    }

    /// A point as the eye sees it, to the right and down.
    fn flat(&self, point: Vector) -> [f64; 2] {
        let centered = std::array::from_fn(|i| (point[i] - 0.5) * self.size[i]);
        let [x, y, z] = self.turned(centered);
        // Something close to the eye must not become infinitely large.
        let near = match self.distance {
            Some(distance) => (distance - z).max(0.05),
            None => 1.0,
        };
        [x / near, -y / near]
    }

    /// The place of a point on the page.
    pub fn at(&self, point: Vector) -> [f32; 2] {
        let [x, y] = self.flat(point);
        [
            self.area.x + ((x - self.corner[0]) * self.zoom) as f32,
            self.area.y + ((y - self.corner[1]) * self.zoom) as f32,
        ]
    }

    /// A line in the scene. It becomes larger and smaller with the box
    /// (`create3DPolyPolygonLinePrimitives` in `sdrdecompositiontools3d.cxx`).
    pub fn stroke(&self, stroke: Option<Stroke>) -> Option<Stroke> {
        let size = self.zoom / self.distance.unwrap_or(1.0) / FULL_SIZE;
        stroke.map(|stroke| Stroke {
            width: stroke.width * size as f32,
            ..stroke
        })
    }

    /// How bright a polygon is, and whether the eye sees its outer side, which
    /// is away from the point `inside`.
    fn lit(&self, polygon: &[Vector], inside: Vector) -> (f64, bool) {
        let scaled = |point: Vector| -> Vector { std::array::from_fn(|i| point[i] * self.size[i]) };
        let mut normal = [0.0; 3];
        let mut middle = [0.0; 3];
        let mut turns = 0.0;
        for (i, point) in polygon.iter().enumerate() {
            let next = polygon[(i + 1) % polygon.len()];
            let (a, b) = (scaled(*point), scaled(next));
            for i in 0..3 {
                let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                normal[i] += (a[j] - b[j]) * (a[k] + b[k]);
                middle[i] += a[i] / polygon.len() as f64;
            }
            let ([x, y], [next_x, next_y]) = (self.flat(*point), self.flat(next));
            turns += (next_x - x) * (y + next_y);
        }
        let inside = scaled(inside);
        let outward: f64 = (0..3).map(|i| normal[i] * (middle[i] - inside[i])).sum();
        if outward < 0.0 {
            normal = normal.map(|v| -v);
            turns = -turns;
        }
        // Sheared like a point, although that is not how light works.
        let [x, y, z] = self.turned(normal);
        let length = (x * x + y * y + z * z).sqrt().max(f64::MIN_POSITIVE);
        let toward = (x * LAMP[0] + y * LAMP[1] + z * LAMP[2]) / length;
        let [ambient, lamp] = self.light;
        (ambient + lamp * toward.max(0.0), turns > 1e-9)
    }
}

/// Turns around the vertical axis and then around the one to the right, which
/// is what `ThreeDHelper::convertElevationRotationDegToXYZAngleRad` stands for.
fn turned(elevation: f64, turn: f64) -> [Vector; 3] {
    let (sin, cos) = elevation.sin_cos();
    let (turn_sin, turn_cos) = turn.sin_cos();
    [
        [turn_cos, 0.0, turn_sin],
        [sin * turn_sin, cos, -sin * turn_cos],
        [-cos * turn_sin, sin, cos * turn_cos],
    ]
}

/// A side of a body.
pub(super) struct Face {
    pub points: Vec<Vector>,
    /// Whether it has an outline of its own, not only as part of the body.
    pub is_flat: bool,
}

/// A fill in this light.
fn shaded(fill: &Fill, light: f64) -> Fill {
    let shade = |Rgb(r, g, b)| {
        let [r, g, b] = [r, g, b].map(|v| (f64::from(v) * light).round().min(255.0) as u8);
        Rgb(r, g, b)
    };
    let mut out = fill.clone();
    match &mut out.paint {
        Paint::Solid(color) => *color = shade(*color),
        Paint::Gradient(gradient) => {
            for stop in &mut gradient.stops {
                stop.color = shade(stop.color);
            }
        }
        Paint::Pattern(pattern) => {
            pattern.front = shade(pattern.front);
            pattern.back = shade(pattern.back);
        }
        Paint::Hatch(hatch) => {
            hatch.color = shade(hatch.color);
            hatch.back = hatch.back.map(shade);
        }
        Paint::Picture(..) => {}
    }
    out
}

fn polygon(points: impl IntoIterator<Item = [f32; 2]>) -> Vec<PathCommand> {
    let mut path: Vec<PathCommand> = Vec::new();
    for point in points {
        path.push(match path.is_empty() {
            true => PathCommand::Move(point),
            false => PathCommand::Line(point),
        });
    }
    path.push(PathCommand::Close);
    path
}

/// The smallest convex polygon around points.
fn hull(mut points: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let half = |points: &mut dyn Iterator<Item = [f32; 2]>| {
        let mut out: Vec<[f32; 2]> = Vec::new();
        for c in points {
            while let [.., a, b] = out[..]
                && (b[0] - a[0]) * (c[1] - a[1]) <= (b[1] - a[1]) * (c[0] - a[0])
            {
                out.pop();
            }
            out.push(c);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter().copied());
    out.extend(half(&mut points.iter().rev().copied()));
    out
}

impl Painter<'_, '_, '_> {
    /// Draws a wall whose visible side is towards the inside of the box.
    pub fn wall(&mut self, scene: &Scene, corners: [Vector; 4], frame: &Frame) {
        let outside = std::array::from_fn(|i| {
            let middle: f64 = corners.iter().map(|corner| corner[i] / 4.0).sum();
            2.0 * middle - 0.5
        });
        let (light, _) = scene.lit(&corners, outside);
        let fill = frame.fill.as_ref().map(|fill| shaded(fill, light));
        let path = polygon(corners.map(|corner| scene.at(corner)));
        self.path(path, fill, scene.stroke(frame.stroke));
    }

    /// Draws the visible faces of a convex body around the point `inside`.
    pub fn body(&mut self, scene: &Scene, faces: &[Face], inside: Vector, frame: &Frame) {
        let visible: Vec<(&Face, f64, Vec<[f32; 2]>)> = faces
            .iter()
            .filter_map(|face| {
                let (light, is_visible) = scene.lit(&face.points, inside);
                let points = || face.points.iter().map(|point| scene.at(*point)).collect();
                is_visible.then(|| (face, light, points()))
            })
            .collect();
        let round = visible.iter().any(|(face, ..)| !face.is_flat);
        let points = visible.iter().flat_map(|(_, _, points)| points);
        let outline = polygon(hull(points.copied().collect()));
        let fill = frame.fill.as_ref();
        let stroke = scene.stroke(frame.stroke);
        // Faces only share an edge. A fill below keeps the background from
        // shining through there.
        let below = visible.get(visible.len() / 2).zip(fill);
        let below = below.filter(|(_, fill)| fill.opacity == 1.0 && visible.len() > 1);
        let below = below.map(|((_, light, _), fill)| shaded(fill, *light));
        // The body hides the inner half of the line around it, so that the
        // tip of a cone stays visible.
        self.path(outline, below, stroke.filter(|_| round));
        if let Some(fill) = fill {
            for (_, light, points) in &visible {
                let path = polygon(points.iter().copied());
                self.path(path, Some(shaded(fill, *light)), None);
            }
        }
        if stroke.is_some() {
            for (_, _, points) in visible.iter().filter(|(face, ..)| face.is_flat) {
                self.path(polygon(points.iter().copied()), None, stroke);
            }
        }
    }
}
