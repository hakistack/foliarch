//! Arrowheads and similar marks at the ends of lines.

use folio_core::drawing::{Fill, LineEnd, LineEndKind, PathCommand, ShapeOutline, Stroke};

use PathCommand::{Close, Curve, Line, Move};

use crate::canvas::UNIT;
use crate::display::{Area, Item, Outline};

/// Thinnest line, in twips, that marks are in proportion to, as in
/// LibreOffice.
const MIN_WIDTH: f32 = 40.0;

/// Control point distance that makes a cubic curve a quarter circle.
const QUARTER: f32 = 0.552_284_8;

/// Draws an outline whose line has marks at its ends.
pub(crate) fn with_ends(source: &ShapeOutline, area: Area) -> Vec<Item> {
    let place = |[x, y]: [f32; 2]| [area.x + x * area.width, area.y + y * area.height];
    let place = |step: &PathCommand| match *step {
        Move(p) => Move(place(p)),
        Line(p) => Line(place(p)),
        Curve(a, b, c) => Curve(place(a), place(b), place(c)),
        Close => Close,
    };
    let mut path: Vec<_> = source.path.iter().map(place).collect();
    let mut marks = Vec::new();
    if let Some(stroke) = &source.stroke {
        for (i, end) in source.ends.iter().enumerate() {
            if let Some(end) = end {
                marks.extend(mark(&mut path, i == 0, end, stroke));
            }
        }
    }
    let line = Outline {
        path: path.into(),
        fill: source.fill.clone(),
        stroke: source.stroke,
    };
    let outlines = [line].into_iter().chain(marks);
    outlines.map(|outline| Item::Path(UNIT, outline)).collect()
}

/// Draws one mark, and shortens the line so that it ends inside of it.
fn mark(
    path: &mut [PathCommand],
    at_start: bool,
    end: &LineEnd,
    stroke: &Stroke,
) -> Option<Outline> {
    let points = path.iter().flat_map(|step| match *step {
        Move(p) | Line(p) => vec![p],
        Curve(a, b, c) => vec![a, b, c],
        Close => Vec::new(),
    });
    let mut points: Vec<_> = points.collect();
    if !at_start {
        points.reverse();
    }
    // The line arrives from the next point that is somewhere else.
    let tip = *points.first()?;
    let away = |p: &[f32; 2]| (p[0] - tip[0]).hypot(p[1] - tip[1]);
    let before = points.iter().find(|p| away(p) > 0.1)?;
    let distance = away(before);
    let back = [0, 1].map(|i| (before[i] - tip[i]) / distance);

    let unit = stroke.width.max(MIN_WIDTH);
    let (width, length) = (end.width * unit, end.length * unit);
    // Across the line and backwards from the tip, in parts of the mark.
    let at = |x: f32, y: f32| {
        let (x, y) = (x * width, y * length);
        [
            tip[0] + back[0] * y - back[1] * x,
            tip[1] + back[1] * y + back[0] * x,
        ]
    };
    let polygon = |points: &[(f32, f32)]| {
        let steps = points.iter().enumerate().map(|(i, (x, y))| match i {
            0 => Move(at(*x, *y)),
            _ => Line(at(*x, *y)),
        });
        steps.collect::<Vec<_>>()
    };
    let shape = match end.kind {
        LineEndKind::Triangle => polygon(&[(0.0, 0.0), (0.5, 1.0), (-0.5, 1.0)]),
        LineEndKind::Stealth => polygon(&[(0.0, 0.0), (0.5, 1.0), (0.0, 0.6), (-0.5, 1.0)]),
        LineEndKind::Open => polygon(&[(0.5, 1.0), (0.0, 0.0), (-0.5, 1.0)]),
        LineEndKind::Diamond => polygon(&[(0.0, -0.5), (0.5, 0.0), (0.0, 0.5), (-0.5, 0.0)]),
        LineEndKind::Oval => {
            let (r, c) = (0.5, 0.5 * QUARTER);
            vec![
                Move(at(0.0, -r)),
                Curve(at(c, -r), at(r, -c), at(r, 0.0)),
                Curve(at(r, c), at(c, r), at(0.0, r)),
                Curve(at(-c, r), at(-r, c), at(-r, 0.0)),
                Curve(at(-r, -c), at(-c, -r), at(0.0, -r)),
            ]
        }
    };
    if matches!(end.kind, LineEndKind::Triangle | LineEndKind::Stealth) {
        let cut = (length / 2.0).min(distance);
        let end = [0, 1].map(|i| tip[i] + back[i] * cut);
        let last = path.len() - 1;
        let straight = match at_start {
            true => matches!(path.get(1), Some(Line(_))),
            false => matches!(path.last(), Some(Line(_))),
        };
        match path.get_mut(if at_start { 0 } else { last }) {
            Some(Move(p) | Line(p)) if straight => *p = end,
            _ => {}
        }
    }
    let filled = end.kind != LineEndKind::Open;
    let fill = Fill {
        opacity: stroke.opacity,
        ..stroke.color.into()
    };
    Some(Outline {
        path: match filled {
            true => shape.into_iter().chain([Close]).collect(),
            false => shape.into(),
        },
        fill: filled.then_some(fill),
        stroke: (!filled).then_some(Stroke {
            dash: &[],
            ..*stroke
        }),
    })
}
