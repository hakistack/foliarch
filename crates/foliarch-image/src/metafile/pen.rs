//! Dashes, line ends and hatches.

use foliarch_core::drawing::{PathCommand, Stroke};
use foliarch_core::word::Rgb;

use super::geometry::{Matrix, Point, Rect, flatten, limited, point, transform};
use super::scene::{Clip, Combine, Scene};

/// Lengths of dashes and gaps in multiples of the width, as in
/// `EMFPPen::GetStrokeAttribute` of LibreOffice's `emfppen.cxx` and
/// `MtfTools::CreateObjectIndexed`.
pub const DASH: &[f32] = &[3.0, 1.0];
pub const DOT: &[f32] = &[1.0, 1.0];
pub const DASH_DOT: &[f32] = &[3.0, 1.0, 1.0, 1.0];
pub const DASH_DOT_DOT: &[f32] = &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0];

/// Most lengths in a pattern of dashes, as in `ExtCreatePen`.
pub const MAX_DASHES: usize = 16;

/// The dashes of a path, whose lengths and gaps are in canvas units.
pub fn dashed(path: &[PathCommand], dashes: &[f64], scene: &mut Scene) -> Vec<PathCommand> {
    /// More dashes than this look like a line.
    const MAX_COUNT: f64 = 20_000.0;
    let dashes: Vec<f64> = dashes.iter().map(|length| length.max(0.0)).collect();
    // An odd number of lengths swaps dashes and gaps every time.
    let period = dashes.iter().sum::<f64>() / dashes.len().max(1) as f64;
    let lines = flatten(path);
    let sides = |line: &[Point]| -> Vec<(Point, Point, f64)> {
        let sides = line.iter().zip(line.iter().skip(1));
        let sides = sides.map(|(a, b)| (*a, *b, (b[0] - a[0]).hypot(b[1] - a[1])));
        sides.filter(|(_, _, length)| *length > 0.0).collect()
    };
    let total: f64 = lines
        .iter()
        .flat_map(|line| sides(line))
        .map(|(_, _, l)| l)
        .sum();
    let count = total / period;
    if count.is_nan() || count > MAX_COUNT || !scene.charge(count as usize) {
        return path.to_vec();
    }
    let mut out = Vec::new();
    for line in lines {
        let mut lengths = dashes.iter().copied().cycle();
        let mut rest = lengths.next().unwrap_or(0.0);
        let mut is_drawn = true;
        out.extend(line.first().map(|start| PathCommand::Move(point(*start))));
        for (from, to, length) in sides(&line) {
            let at = |distance: f64| {
                let share = distance / length;
                point([0, 1].map(|axis| from[axis] + (to[axis] - from[axis]) * share))
            };
            let mut done = 0.0;
            while done + rest < length {
                done += rest;
                out.push(match is_drawn {
                    true => PathCommand::Line(at(done)),
                    false => PathCommand::Move(at(done)),
                });
                is_drawn = !is_drawn;
                rest = lengths.next().unwrap_or(length);
            }
            rest -= length - done;
            if is_drawn {
                out.push(PathCommand::Line(point(to)));
            }
        }
    }
    out
}

/// The end of a line.
#[derive(Clone, Debug)]
pub enum Cap {
    Flat,
    Square,
    Round,
    /// Outline in multiples of the width. It points down, and its origin is at
    /// the end of the line.
    Shape(Vec<PathCommand>),
}

/// The outlines of the start and end caps of the open contours of a path.
/// Strokes of a canvas have flat ends.
pub fn caps(path: &[PathCommand], caps: [&Cap; 2], width: f64) -> Vec<PathCommand> {
    /// Round and square ends of thinner lines do not show, in canvas units.
    const MIN_WIDTH: f64 = 25.0;
    let mut out = Vec::new();
    for contour in path.chunk_by(|_, next| !matches!(next, PathCommand::Move(_))) {
        if contour.len() < 2 || matches!(contour.last(), Some(PathCommand::Close)) {
            continue;
        }
        let points: Vec<Point> = contour
            .iter()
            .flat_map(|step| match *step {
                PathCommand::Move(p) | PathCommand::Line(p) => vec![p],
                PathCommand::Curve(a, b, p) => vec![a, b, p],
                PathCommand::Close => vec![],
            })
            .map(|p| p.map(f64::from))
            .collect();
        let start = end(points.iter());
        let end = end(points.iter().rev());
        for (cap, place) in caps.into_iter().zip([start, end]) {
            let Some((at, [x, y])) = place else {
                continue;
            };
            let shape = match cap {
                Cap::Flat => continue,
                Cap::Round | Cap::Square if width < MIN_WIDTH => continue,
                Cap::Round => Rect::new(-0.5, -0.5, 0.5, 0.5).ellipse(),
                Cap::Square => Rect::new(-0.5, -0.5, 0.5, 0.5).path(),
                Cap::Shape(shape) => shape.clone(),
            };
            // The vertical axis of the shape follows the line.
            let turn = Matrix([y * width, -x * width, x * width, y * width, at[0], at[1]]);
            out.extend(transform(&shape, &turn));
        }
    }
    out
}

/// The first point and the direction in which the line arrives there.
fn end<'p>(mut points: impl Iterator<Item = &'p Point>) -> Option<(Point, Point)> {
    let at = *points.next()?;
    points.find_map(|other| {
        let (x, y) = (at[0] - other[0], at[1] - other[1]);
        let length = x.hypot(y);
        (length > 0.0).then(|| (at, [x / length, y / length]))
    })
}

/// Fills a path with lines at the distance that `mapWindowsHatch` in
/// LibreOffice's `mtftools.cxx` uses.
pub fn hatch(
    clip: &Clip,
    path: &[PathCommand],
    even_odd: bool,
    style: u32,
    color: Rgb,
    scene: &mut Scene,
) {
    const DISTANCE: f64 = 50.0;
    const MAX_LINES: f64 = 1000.0;
    let Some(bounds) = Rect::of(path) else {
        return;
    };
    let (width, height) = (bounds.width(), bounds.height());
    let mut lines = Vec::new();
    // Lines cross the area from top to bottom and move by `slope` times its
    // height to the right; horizontal ones are separate.
    let mut slanted = |slope: f64| {
        let reach = width + height * slope.abs();
        let step = (DISTANCE * slope.hypot(1.0)).max(reach / MAX_LINES);
        let first = bounds.left - height * slope.max(0.0);
        for i in 0..=(reach / step) as u32 {
            let x = first + f64::from(i) * step;
            lines.push(PathCommand::Move(point([x, bounds.top])));
            lines.push(PathCommand::Line(point([
                x + height * slope,
                bounds.bottom,
            ])));
        }
    };
    match style {
        1 | 4 => slanted(0.0),
        2 => slanted(1.0),
        3 => slanted(-1.0),
        5 => {
            slanted(1.0);
            slanted(-1.0);
        }
        _ => {}
    }
    if matches!(style, 0 | 4) || style > 5 {
        let step = DISTANCE.max(height / MAX_LINES);
        for i in 0..=(height / step) as u32 {
            let y = bounds.top + f64::from(i) * step;
            lines.push(PathCommand::Move(point([bounds.left, y])));
            lines.push(PathCommand::Line(point([bounds.right, y])));
        }
    }
    let mut inside = clip.clone();
    if !inside.combine(Clip::new(path.to_vec(), even_odd), Combine::Intersect) {
        return;
    }
    scene.path(
        &inside,
        lines,
        None,
        Some(Stroke::solid(color, limited(0.0))),
    );
}
