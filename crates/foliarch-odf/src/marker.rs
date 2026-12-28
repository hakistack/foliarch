//! Arrowheads and other marks at the ends of lines, which documents draw
//! themselves.

use std::sync::Arc;

use foliarch_core::drawing::{Fill, PathCommand, ShapeOutline, Stroke};
use roxmltree::Node;

use PathCommand::{Close, Curve, Line, Move};

use crate::geometry::svg_path;
use crate::object::mapped;
use crate::xml::get;

/// Straight parts that stand for a curve where its length counts.
const PARTS: usize = 32;
/// Most steps in the outline of a mark, which many lines can repeat.
const MAX_STEPS: usize = 1000;
/// Outline of `Arrow`, which documents may name without defining it.
const ARROW: &str = "M0 20 10 0 20 20Z";

/// A mark at the end of a line, with sizes in twips.
#[derive(Clone)]
pub(crate) struct Marker {
    /// Outline, across the line from its middle and backwards from its end.
    path: Arc<[PathCommand]>,
    pub width: f64,
    pub length: f64,
    /// Length of the line that the mark takes the place of.
    covered: f64,
}

impl Marker {
    /// Reads a `draw:marker`. `None` stands for the usual arrow.
    pub fn read(n: Option<Node>, width: f64, is_centered: bool) -> Option<Self> {
        let path = n.map_or(Some(ARROW), |n| get(n, "svg:d"))?;
        let mut own = svg_path(path, |at| at.map(|v| v as f32));
        own.truncate(MAX_STEPS);
        let points: Vec<_> = contours(&own).flat_map(flat).collect();
        let edge = |axis: usize, end: fn(f32, f32) -> f32| {
            points.iter().map(|at| at[axis]).reduce(end).map(f64::from)
        };
        let [left, top] = [edge(0, f32::min)?, edge(1, f32::min)?];
        let own_size = [edge(0, f32::max)? - left, edge(1, f32::max)? - top];
        if !(own_size[0] > 0.0 && width > 0.0) {
            return None;
        }
        let scale = width / own_size[0];
        let length = own_size[1] * scale;
        let before = if is_centered { length / 2.0 } else { 0.0 };
        let place = |[x, y]: [f32; 2]| {
            [
                ((f64::from(x) - left) * scale - width / 2.0) as f32,
                ((f64::from(y) - top) * scale - before) as f32,
            ]
        };
        let path: Vec<_> = own.iter().map(|step| mapped(*step, place)).collect();
        let covered = notch(&path, length * 1e-6).unwrap_or(length - before);
        Some(Self {
            path: path.into(),
            width,
            length,
            covered: covered.min(length - before),
        })
    }
}

/// Where the middle of a line leaves the mark that it ends in, if that is
/// before the back of the mark, as with a notch.
fn notch(path: &[PathCommand], least: f64) -> Option<f64> {
    let mut crossings = Vec::new();
    for contour in contours(path) {
        let points = flat(contour);
        for (i, from) in points.iter().enumerate() {
            let to = points[(i + 1) % points.len()];
            if (from[0] < 0.0) != (to[0] < 0.0) {
                let share = from[0] / (from[0] - to[0]);
                crossings.push(f64::from(from[1] + share * (to[1] - from[1])));
            }
        }
    }
    crossings.sort_by(f64::total_cmp);
    let before = crossings.partition_point(|y| *y < least);
    crossings.get(before).copied().filter(|_| before % 2 == 1)
}

/// Most steps of all marks of a line, whose parts have copies of them.
const MAX_COPIED: usize = 100_000;

/// Puts marks at the ends of the open parts of a line, which get shorter. The
/// shape has this size in twips.
pub(crate) fn with_marks(
    outline: ShapeOutline,
    marks: &[Option<Marker>; 2],
    size: [f64; 2],
) -> Vec<ShapeOutline> {
    let Some(stroke) = outline.stroke else {
        return vec![outline];
    };
    if marks.iter().all(Option::is_none) {
        return vec![outline];
    }
    let size = size.map(|side| side.max(1.0) as f32);
    let large = |[x, y]: [f32; 2]| [x * size[0], y * size[1]];
    let small = |[x, y]: [f32; 2]| [x / size[0], y / size[1]];
    let mut line = Vec::new();
    let mut heads = Vec::new();
    let mut copied = 0;
    for contour in contours(&outline.path) {
        if contour.contains(&Close) {
            line.extend_from_slice(contour);
            continue;
        }
        let whole: Vec<_> = contour.iter().map(|step| mapped(*step, large)).collect();
        let mut rest = whole.clone();
        for (mark, is_start) in marks.iter().zip([true, false]) {
            let Some(mark) = mark else { continue };
            let Some(path) = placed(mark, &whole, is_start) else {
                continue;
            };
            copied += path.len();
            if copied > MAX_COPIED {
                continue;
            }
            heads.push(ShapeOutline {
                path: path.iter().map(|step| mapped(*step, small)).collect(),
                fill: Some(filled(&stroke)),
                stroke: None,
                ends: [None; 2],
            });
            // The line goes on a little inside of the mark.
            let cut = mark.covered - mark.width / 15.0;
            rest = match is_start {
                true => without(&rest, cut),
                false => reversed(&without(&reversed(&rest), cut)),
            };
        }
        line.extend(rest.iter().map(|step| mapped(*step, small)));
    }
    if heads.is_empty() {
        return vec![outline];
    }
    // The inside keeps its form.
    let inside = outline.fill.is_some().then(|| ShapeOutline {
        stroke: None,
        ..outline.clone()
    });
    let line = ShapeOutline {
        path: line,
        fill: None,
        ..outline
    };
    let line = Some(line).filter(|line| !line.path.is_empty());
    inside.into_iter().chain(line).chain(heads).collect()
}

fn filled(stroke: &Stroke) -> Fill {
    Fill {
        opacity: stroke.opacity,
        even_odd: true,
        ..stroke.color.into()
    }
}

/// The outline of a mark at an end of a line. It has the direction from where
/// the mark ends to the end of the line.
fn placed(mark: &Marker, line: &[PathCommand], is_start: bool) -> Option<Vec<PathCommand>> {
    let line = match is_start {
        true => line.to_vec(),
        false => reversed(line),
    };
    let tip = target(line.first()?)?;
    let back = match without(&line, mark.covered).first() {
        Some(step) => target(step)?,
        None => target(line.last()?)?,
    };
    let [x, y] = [0, 1].map(|axis| back[axis] - tip[axis]);
    let distance = x.hypot(y);
    if distance <= 0.0 {
        return None;
    }
    let [x, y] = [x / distance, y / distance];
    let place = |[across, along]: [f32; 2]| {
        [
            tip[0] + across * y + along * x,
            tip[1] - across * x + along * y,
        ]
    };
    let mut path: Vec<_> = mark.path.iter().map(|step| mapped(*step, place)).collect();
    if path.last() != Some(&Close) {
        path.push(Close);
    }
    Some(path)
}

/// The parts of a path that start with [`Move`].
fn contours(path: &[PathCommand]) -> impl Iterator<Item = &[PathCommand]> {
    path.chunk_by(|_, next| !matches!(next, Move(_)))
}

fn target(step: &PathCommand) -> Option<[f32; 2]> {
    match *step {
        Move(at) | Line(at) | Curve(_, _, at) => Some(at),
        Close => None,
    }
}

/// The corners of a contour, with curves as many short lines.
fn flat(contour: &[PathCommand]) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = Vec::new();
    for step in contour {
        match (*step, out.last().copied()) {
            (Curve(a, b, to), Some(from)) => {
                let share = |i: usize| i as f32 / PARTS as f32;
                out.extend((1..=PARTS).map(|i| divided([from, a, b, to], share(i))[2]));
            }
            (step, _) => out.extend(target(&step)),
        }
    }
    out
}

/// Divides a curve: the control points before, the point itself and those
/// after it.
fn divided([a, b, c, d]: [[f32; 2]; 4], share: f32) -> [[f32; 2]; 5] {
    let between = |a: [f32; 2], b: [f32; 2]| [0, 1].map(|i| a[i] + (b[i] - a[i]) * share);
    let (ab, bc, cd) = (between(a, b), between(b, c), between(c, d));
    let (abc, bcd) = (between(ab, bc), between(bc, cd));
    [ab, abc, between(abc, bcd), bcd, cd]
}

/// An open contour without this length at its start; nothing if it is not
/// longer.
fn without(contour: &[PathCommand], length: f64) -> Vec<PathCommand> {
    let mut left = length;
    let Some(mut at) = contour.first().and_then(target).filter(|_| left > 0.0) else {
        return contour.to_vec();
    };
    for (i, step) in contour.iter().enumerate().skip(1) {
        let Some(to) = target(step) else { continue };
        let points = flat(&[Move(at), *step]);
        let lengths = points
            .windows(2)
            .map(|pair| f64::from((pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1])));
        let count = points.len() - 1;
        for (part, own) in lengths.enumerate() {
            if own <= left {
                left -= own;
                continue;
            }
            let share = ((part as f64 + left / own) / count as f64) as f32;
            let (start, rest) = match *step {
                Curve(a, b, to) => {
                    let [.., start, a, b] = divided([at, a, b, to], share);
                    (start, Curve(a, b, to))
                }
                _ => ([0, 1].map(|i| at[i] + (to[i] - at[i]) * share), *step),
            };
            let rest = [Move(start), rest].into_iter();
            return rest.chain(contour[i + 1..].iter().copied()).collect();
        }
        at = to;
    }
    Vec::new()
}

/// An open contour in the other direction.
fn reversed(contour: &[PathCommand]) -> Vec<PathCommand> {
    let mut out: Vec<_> = contour
        .last()
        .and_then(target)
        .map(Move)
        .into_iter()
        .collect();
    for pair in contour.windows(2).rev() {
        let Some(from) = target(&pair[0]) else {
            continue;
        };
        out.push(match pair[1] {
            Curve(a, b, _) => Curve(b, a, from),
            _ => Line(from),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line() -> ShapeOutline {
        ShapeOutline {
            path: vec![Move([0.0, 0.0]), Line([1.0, 0.0])],
            fill: None,
            stroke: Some(Stroke::solid(foliarch_core::word::Rgb(0, 0, 0), 10.0)),
            ends: [None; 2],
        }
    }

    fn marker(path: &str, is_centered: bool) -> Marker {
        let xml = format!(
            "<g xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
             svg:d=\"{path}\"/>"
        );
        let own = foliarch_package::parse_xml("test", &xml, &Default::default()).unwrap();
        Marker::read(Some(own.root_element()), 150.0, is_centered).unwrap()
    }

    #[test]
    fn lines_end_in_the_notch_of_their_mark() {
        let mark = marker("M10 0 20 30 10 20 0 30Z", false);
        assert_eq!((mark.length, mark.covered.round()), (225.0, 150.0));
        let found = with_marks(line(), &[None, Some(mark)], [1000.0, 0.0]);
        let [line, head] = &found[..] else { panic!() };
        // A fifteenth of the width stays below the mark.
        assert_eq!(line.path, [Move([0.0, 0.0]), Line([0.86, 0.0])]);
        // The outline turns and is not mirrored.
        assert_eq!(head.path[0], Move([1.0, 0.0]));
        assert_eq!(head.path[1], Line([0.775, 75.0]));
    }

    #[test]
    fn marks_around_the_end_cover_half_of_their_length() {
        let mark = marker("M0 0H10V10H0Z", true);
        assert_eq!(mark.covered, 75.0);
        let found = with_marks(line(), &[Some(mark), None], [1000.0, 0.0]);
        assert_eq!(found[0].path[0], Move([0.065, 0.0]));
    }

    #[test]
    fn a_line_shorter_than_its_mark_leaves_only_the_mark() {
        let mark = marker("M10 0 20 20 0 20Z", false);
        let found = with_marks(line(), &[None, Some(mark)], [50.0, 0.0]);
        assert_eq!(found.len(), 1);
        assert!(found[0].fill.is_some());
    }

    #[test]
    fn curves_are_divided_by_their_length() {
        let curve = [Move([0.0, 0.0]), Curve([0.0, 0.0], [0.0, 0.0], [80.0, 0.0])];
        let rest = without(&curve, 10.0);
        let Some(Move([x, _])) = rest.first() else {
            panic!()
        };
        assert!((x - 10.0).abs() < 0.1, "{x}");
        assert_eq!(reversed(&reversed(&curve)), curve);
    }
}
