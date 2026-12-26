//! Transformations and outlines.

use std::f64::consts::{FRAC_PI_2, TAU};

use foliarch_core::drawing::PathCommand;

pub type Point = [f64; 2];

/// Maps a point: `x' = a x + c y + e` and `y' = b x + d y + f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn scale(x: f64, y: f64) -> Self {
        Self([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    pub fn shift(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn apply(&self, [x, y]: Point) -> Point {
        let [a, b, c, d, e, f] = self.0;
        [a * x + c * y + e, b * x + d * y + f]
    }

    /// Maps a distance, which the shift does not change.
    pub fn apply_distance(&self, [x, y]: Point) -> Point {
        let [a, b, c, d, _, _] = self.0;
        [a * x + c * y, b * x + d * y]
    }

    /// This transformation, and then another one.
    pub fn then(&self, next: &Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [x, y] = next.apply([e, f]);
        let [p, q] = next.apply_distance([a, b]);
        let [r, s] = next.apply_distance([c, d]);
        Self([p, q, r, s, x, y])
    }

    pub fn inverse(&self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let determinant = a * d - b * c;
        let inverse = Self([
            d / determinant,
            -b / determinant,
            -c / determinant,
            a / determinant,
            (c * f - d * e) / determinant,
            (b * e - a * f) / determinant,
        ]);
        inverse.0.iter().all(|v| v.is_finite()).then_some(inverse)
    }

    /// How much horizontal and vertical lines grow.
    pub fn scales(&self) -> [f64; 2] {
        let [a, b, c, d, _, _] = self.0;
        [a.hypot(b), c.hypot(d)]
    }

    pub fn to_f32(self) -> [f32; 6] {
        self.0.map(limited)
    }
}

/// Largest coordinate on a canvas. It keeps sums and products in the backend
/// finite and is far outside of what shows.
const MAX: f64 = 1e7;

pub fn limited(value: f64) -> f32 {
    match value.is_nan() {
        true => 0.0,
        false => value.clamp(-MAX, MAX) as f32,
    }
}

pub fn point([x, y]: Point) -> [f32; 2] {
    [limited(x), limited(y)]
}

/// Applies a transformation to every point.
pub fn transform(path: &[PathCommand], matrix: &Matrix) -> Vec<PathCommand> {
    let at = |p: [f32; 2]| point(matrix.apply(p.map(f64::from)));
    let steps = path.iter().map(|step| match *step {
        PathCommand::Move(p) => PathCommand::Move(at(p)),
        PathCommand::Line(p) => PathCommand::Line(at(p)),
        PathCommand::Curve(a, b, p) => PathCommand::Curve(at(a), at(b), at(p)),
        PathCommand::Close => PathCommand::Close,
    });
    steps.collect()
}

pub fn polyline(points: &[Point]) -> Vec<PathCommand> {
    let mut points = points.iter().copied().map(point);
    let start = points.next().map(PathCommand::Move);
    start
        .into_iter()
        .chain(points.map(PathCommand::Line))
        .collect()
}

pub fn polygon(points: &[Point]) -> Vec<PathCommand> {
    let mut path = polyline(points);
    if !path.is_empty() {
        path.push(PathCommand::Close);
    }
    path
}

/// Curves through every third point; the others are control points.
pub fn curves(points: &[Point]) -> Vec<PathCommand> {
    let Some((start, rest)) = points.split_first() else {
        return Vec::new();
    };
    let mut path = vec![PathCommand::Move(point(*start))];
    let curves = rest.as_chunks::<3>().0.iter();
    path.extend(curves.map(|curve| {
        let [a, b, c] = curve.map(point);
        PathCommand::Curve(a, b, c)
    }));
    path
}

/// Lines through points, rounded by `tension`, as in `DrawCurve` of GDI+.
pub fn spline(points: &[Point], tension: f64, closed: bool) -> Vec<PathCommand> {
    let count = points.len();
    let at = |i: isize| {
        let i = match closed {
            true => i.rem_euclid(count.max(1) as isize),
            false => i.clamp(0, count.saturating_sub(1) as isize),
        };
        points.get(i as usize).copied().unwrap_or_default()
    };
    let mut path = Vec::new();
    path.extend(points.first().map(|start| PathCommand::Move(point(*start))));
    let last = if closed {
        count
    } else {
        count.saturating_sub(1)
    };
    for i in 0..last as isize {
        let [before, from, to, after] = [at(i - 1), at(i), at(i + 1), at(i + 2)];
        let control = |base: Point, a: Point, b: Point| {
            let k = tension / 3.0;
            [base[0] + k * (b[0] - a[0]), base[1] + k * (b[1] - a[1])]
        };
        path.push(PathCommand::Curve(
            point(control(from, before, to)),
            point(control(to, after, from)),
            point(to),
        ));
    }
    if closed {
        path.push(PathCommand::Close);
    }
    path
}

/// A rectangle by its edges.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Rect {
    /// With the edges in order.
    pub fn new(left: f64, top: f64, right: f64, bottom: f64) -> Self {
        Self {
            left: left.min(right),
            top: top.min(bottom),
            right: left.max(right),
            bottom: top.max(bottom),
        }
    }

    /// From the left and top edge, the width and the height.
    pub fn sized([x, y, width, height]: [f64; 4]) -> Self {
        Self::new(x, y, x + width, y + height)
    }

    pub fn width(&self) -> f64 {
        self.right - self.left
    }

    pub fn height(&self) -> f64 {
        self.bottom - self.top
    }

    pub fn corners(&self) -> [Point; 4] {
        [
            [self.left, self.top],
            [self.right, self.top],
            [self.right, self.bottom],
            [self.left, self.bottom],
        ]
    }

    pub fn path(&self) -> Vec<PathCommand> {
        polygon(&self.corners())
    }

    pub fn around(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        points.into_iter().fold(None, |rect, [x, y]| {
            let Some(rect) = rect else {
                return Some(Self::new(x, y, x, y));
            };
            let Self {
                left,
                top,
                right,
                bottom,
            } = rect;
            Some(Self {
                left: left.min(x),
                top: top.min(y),
                right: right.max(x),
                bottom: bottom.max(y),
            })
        })
    }

    /// The rectangle around a path and its control points.
    pub fn of(path: &[PathCommand]) -> Option<Self> {
        let points = path.iter().flat_map(|step| match *step {
            PathCommand::Move(p) | PathCommand::Line(p) => [Some(p), None, None],
            PathCommand::Curve(a, b, p) => [Some(a), Some(b), Some(p)],
            PathCommand::Close => [None; 3],
        });
        Self::around(points.flatten().map(|p| p.map(f64::from)))
    }

    /// The points of an ellipse arc for [`curves`], from the angle `start` and
    /// over `sweep`, in radians, clockwise from the right.
    pub fn arc(&self, start: f64, sweep: f64) -> Vec<Point> {
        let (rx, ry) = (self.width() / 2.0, self.height() / 2.0);
        let (x, y) = (self.left + rx, self.top + ry);
        let sweep = sweep.clamp(-TAU, TAU);
        let count = (sweep.abs() / FRAC_PI_2 - 1e-6).ceil().max(1.0);
        let step = sweep / count;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let mut points = vec![[x + rx * start.cos(), y + ry * start.sin()]];
        for i in 0..count as u32 {
            let from = start + f64::from(i) * step;
            let to = from + step;
            let ((sin0, cos0), (sin1, cos1)) = (from.sin_cos(), to.sin_cos());
            points.extend([
                [x + rx * (cos0 - k * sin0), y + ry * (sin0 + k * cos0)],
                [x + rx * (cos1 + k * sin1), y + ry * (sin1 - k * cos1)],
                [x + rx * cos1, y + ry * sin1],
            ]);
        }
        points
    }

    pub fn ellipse(&self) -> Vec<PathCommand> {
        let mut path = curves(&self.arc(0.0, TAU));
        path.push(PathCommand::Close);
        path
    }

    /// The angle and the sweep of an arc between the directions of two points.
    pub fn angles(&self, start: Point, end: Point, clockwise: bool) -> [f64; 2] {
        let (rx, ry) = (self.width().max(1e-9), self.height().max(1e-9));
        let center = [
            (self.left + self.right) / 2.0,
            (self.top + self.bottom) / 2.0,
        ];
        let angle = |[x, y]: Point| ((y - center[1]) / ry).atan2((x - center[0]) / rx);
        let (start, end) = (angle(start), angle(end));
        let sweep = match clockwise {
            true => (end - start).rem_euclid(TAU),
            false => -(start - end).rem_euclid(TAU),
        };
        // Equal points mean the whole ellipse.
        [start, if sweep.abs() < 1e-9 { TAU } else { sweep }]
    }

    /// A rectangle whose corners are quarters of an ellipse with these radii.
    pub fn rounded(&self, rx: f64, ry: f64) -> Vec<PathCommand> {
        let rx = rx.abs().min(self.width() / 2.0);
        let ry = ry.abs().min(self.height() / 2.0);
        let corner = |x: f64, y: f64, start: f64| {
            Self::new(x - rx, y - ry, x + rx, y + ry).arc(start, FRAC_PI_2)
        };
        let (left, right) = (self.left + rx, self.right - rx);
        let (top, bottom) = (self.top + ry, self.bottom - ry);
        let mut path = curves(&corner(right, bottom, 0.0));
        for corner in [
            corner(left, bottom, FRAC_PI_2),
            corner(left, top, 2.0 * FRAC_PI_2),
            corner(right, top, 3.0 * FRAC_PI_2),
        ] {
            path.extend(corner.first().map(|p| PathCommand::Line(point(*p))));
            path.extend(curves(&corner).into_iter().skip(1));
        }
        path.push(PathCommand::Close);
        path
    }
}

/// The contours of a path with short lines in place of curves. Closed ones end
/// where they start.
pub fn flatten(path: &[PathCommand]) -> Vec<Vec<Point>> {
    const LINES: u32 = 16;
    let contours = path.chunk_by(|_, next| !matches!(next, PathCommand::Move(_)));
    let flat = contours.map(|contour| {
        let mut points: Vec<Point> = Vec::new();
        for step in contour {
            let start = points.last().copied();
            match *step {
                PathCommand::Move(p) | PathCommand::Line(p) => points.push(p.map(f64::from)),
                PathCommand::Curve(a, b, to) => {
                    let [a, b, to] = [a, b, to].map(|p| p.map(f64::from));
                    let start = start.unwrap_or(a);
                    points.extend((1..=LINES).map(|i| {
                        let t = f64::from(i) / f64::from(LINES);
                        let s = 1.0 - t;
                        [0, 1].map(|axis| {
                            s * s * s * start[axis]
                                + 3.0 * s * s * t * a[axis]
                                + 3.0 * s * t * t * b[axis]
                                + t * t * t * to[axis]
                        })
                    }));
                }
                PathCommand::Close => points.extend(points.first().copied()),
            }
        }
        points
    });
    flat.collect()
}

/// Gives contours directions such that the nonzero rule fills them as the
/// even-odd rule does. Contours that cross themselves or others do not work.
pub fn even_odd_to_nonzero(path: Vec<PathCommand>) -> Vec<PathCommand> {
    /// Checking every pair would take too long for more contours.
    const MAX_CONTOURS: usize = 200;
    let contours: Vec<&[PathCommand]> = path
        .chunk_by(|_, next| !matches!(next, PathCommand::Move(_)))
        .collect();
    if !(2..=MAX_CONTOURS).contains(&contours.len()) {
        return path;
    }
    let outlines: Vec<Vec<Point>> = contours.iter().map(|c| ends(c)).collect();
    let mut out = Vec::with_capacity(path.len());
    for (i, contour) in contours.iter().enumerate() {
        let Some(outline) = outlines.get(i) else {
            continue;
        };
        let inside = outline.first().map_or(0, |start| {
            let others = outlines.iter().enumerate().filter(|(j, _)| *j != i);
            others.filter(|(_, other)| contains(other, *start)).count()
        });
        match (inside % 2 == 0) == (area(outline) >= 0.0) {
            true => out.extend_from_slice(contour),
            false => out.extend(reversed(contour)),
        }
    }
    out
}

/// The points where the steps of a contour end.
pub fn ends(contour: &[PathCommand]) -> Vec<Point> {
    let points = contour.iter().filter_map(|step| match *step {
        PathCommand::Move(p) | PathCommand::Line(p) | PathCommand::Curve(_, _, p) => {
            Some(p.map(f64::from))
        }
        PathCommand::Close => None,
    });
    points.collect()
}

fn sides(outline: &[Point]) -> impl Iterator<Item = (Point, Point)> {
    let next = outline.iter().cycle().skip(1);
    outline.iter().copied().zip(next.copied())
}

/// The area of a polygon, positive if it runs clockwise.
pub fn area(outline: &[Point]) -> f64 {
    sides(outline)
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum::<f64>()
        / 2.0
}

fn contains(outline: &[Point], [x, y]: Point) -> bool {
    let crossings = sides(outline).filter(|(a, b)| {
        (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0]
    });
    crossings.count() % 2 == 1
}

/// A contour in the other direction, closed.
pub fn reversed(contour: &[PathCommand]) -> Vec<PathCommand> {
    let mut out = Vec::with_capacity(contour.len() + 1);
    let mut controls: Option<[[f32; 2]; 2]> = None;
    for step in contour.iter().rev() {
        let (end, own) = match *step {
            PathCommand::Move(p) | PathCommand::Line(p) => (p, None),
            PathCommand::Curve(a, b, p) => (p, Some([b, a])),
            PathCommand::Close => continue,
        };
        out.push(match (out.is_empty(), controls) {
            (true, _) => PathCommand::Move(end),
            (false, Some([a, b])) => PathCommand::Curve(a, b, end),
            (false, None) => PathCommand::Line(end),
        });
        controls = own;
    }
    if !out.is_empty() {
        out.push(PathCommand::Close);
    }
    out
}
