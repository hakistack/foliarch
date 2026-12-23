//! Outlines of DrawingML shapes, in fractions of the shape's size.

use folio_core::drawing::PathCommand;
use roxmltree::Node;

use PathCommand::{Close, Curve, Line, Move};

/// Control point distance that makes a cubic curve a quarter circle.
const QUARTER: f32 = 0.552_284_8;

/// A percentage in thousandths, or with a percent sign in Strict documents.
pub(super) fn fraction(value: &str) -> Option<f32> {
    match value.trim().strip_suffix('%') {
        Some(percent) => Some(percent.parse::<f32>().ok()? / 100.0),
        None => Some(value.trim().parse::<f32>().ok()? / 100_000.0),
    }
}

/// The outline in `spPr`; `ratio` is height divided by width. `None` means
/// that the shape is not known.
pub(super) fn path(properties: Node, ratio: f32) -> Option<Vec<PathCommand>> {
    let child = |name| {
        properties
            .children()
            .find(|n: &Node| n.tag_name().name() == name)
    };
    if let Some(custom) = child("custGeom") {
        return custom_path(custom);
    }
    let Some(preset) = child("prstGeom") else {
        return Some(rectangle());
    };
    let adjust = |name: &str, default: f32| {
        let guide = preset
            .descendants()
            .find(|n| n.tag_name().name() == "gd" && n.attribute("name") == Some(name));
        let formula = guide.and_then(|n| n.attribute("fmla"));
        let value = formula.and_then(|f| fraction(f.strip_prefix("val ")?));
        value.unwrap_or(default).clamp(0.0, 1.0)
    };
    // Adjustments along the width count in units of the shorter side.
    let short = ratio.min(1.0);
    let short_y = (1.0 / ratio.max(f32::MIN_POSITIVE)).min(1.0);
    Some(match preset.attribute("prst")? {
        "rect" | "flowChartProcess" => rectangle(),
        "roundRect" => round_rectangle(ratio, adjust("adj", 0.16667)),
        "flowChartAlternateProcess" => round_rectangle(ratio, 1.0 / 6.0),
        "ellipse" | "flowChartConnector" => ellipse(),
        "line" | "straightConnector1" => line(),
        "triangle" | "flowChartExtract" => {
            polygon(&[[adjust("adj", 0.5), 0.0], [1.0, 1.0], [0.0, 1.0]])
        }
        "rtTriangle" => polygon(&[[0.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        "diamond" | "flowChartDecision" => {
            polygon(&[[0.5, 0.0], [1.0, 0.5], [0.5, 1.0], [0.0, 0.5]])
        }
        "parallelogram" => {
            let a = adjust("adj", 0.25) * short;
            polygon(&[[a, 0.0], [1.0, 0.0], [1.0 - a, 1.0], [0.0, 1.0]])
        }
        "flowChartInputOutput" => polygon(&[[0.2, 0.0], [1.0, 0.0], [0.8, 1.0], [0.0, 1.0]]),
        "trapezoid" => {
            let a = adjust("adj", 0.25) * short;
            polygon(&[[a, 0.0], [1.0 - a, 0.0], [1.0, 1.0], [0.0, 1.0]])
        }
        "homePlate" => {
            let a = 1.0 - adjust("adj", 0.5) * short;
            polygon(&[[0.0, 0.0], [a, 0.0], [1.0, 0.5], [a, 1.0], [0.0, 1.0]])
        }
        "chevron" => {
            let a = adjust("adj", 0.5) * short;
            polygon(&[
                [0.0, 0.0],
                [1.0 - a, 0.0],
                [1.0, 0.5],
                [1.0 - a, 1.0],
                [0.0, 1.0],
                [a, 0.5],
            ])
        }
        "hexagon" => {
            let a = adjust("adj", 0.25) * short;
            polygon(&[
                [0.0, 0.5],
                [a, 0.0],
                [1.0 - a, 0.0],
                [1.0, 0.5],
                [1.0 - a, 1.0],
                [a, 1.0],
            ])
        }
        name @ ("rightArrow" | "leftArrow") => {
            let shaft = (1.0 - adjust("adj1", 0.5)) / 2.0;
            let head = 1.0 - adjust("adj2", 0.5) * short;
            let mut path = polygon(&[
                [0.0, shaft],
                [head, shaft],
                [head, 0.0],
                [1.0, 0.5],
                [head, 1.0],
                [head, 1.0 - shaft],
                [0.0, 1.0 - shaft],
            ]);
            flip(&mut path, name == "leftArrow", false);
            path
        }
        name @ ("downArrow" | "upArrow") => {
            let shaft = (1.0 - adjust("adj1", 0.5)) / 2.0;
            let head = 1.0 - adjust("adj2", 0.5) * short_y;
            let mut path = polygon(&[
                [shaft, 0.0],
                [shaft, head],
                [0.0, head],
                [0.5, 1.0],
                [1.0, head],
                [1.0 - shaft, head],
                [1.0 - shaft, 0.0],
            ]);
            flip(&mut path, false, name == "upArrow");
            path
        }
        "plus" | "mathPlus" => {
            let (x, y) = (adjust("adj", 0.25) * short, adjust("adj", 0.25) * short_y);
            polygon(&[
                [x, 0.0],
                [1.0 - x, 0.0],
                [1.0 - x, y],
                [1.0, y],
                [1.0, 1.0 - y],
                [1.0 - x, 1.0 - y],
                [1.0 - x, 1.0],
                [x, 1.0],
                [x, 1.0 - y],
                [0.0, 1.0 - y],
                [0.0, y],
                [x, y],
            ])
        }
        _ => return None,
    })
}

fn polygon(points: &[[f32; 2]]) -> Vec<PathCommand> {
    let step = |(i, point): (usize, &[f32; 2])| match i {
        0 => Move(*point),
        _ => Line(*point),
    };
    let steps = points.iter().enumerate().map(step);
    steps.chain([Close]).collect()
}

pub(super) fn rectangle() -> Vec<PathCommand> {
    polygon(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]])
}

pub(super) fn line() -> Vec<PathCommand> {
    vec![Move([0.0, 0.0]), Line([1.0, 1.0])]
}

pub(super) fn ellipse() -> Vec<PathCommand> {
    rounded(0.5, 0.5)
}

/// `radius` is a fraction of the shorter side.
pub(super) fn round_rectangle(ratio: f32, radius: f32) -> Vec<PathCommand> {
    let radius = radius.min(0.5);
    match ratio < 1.0 {
        true => rounded(radius * ratio, radius),
        false => rounded(radius, radius / ratio),
    }
}

fn rounded(x: f32, y: f32) -> Vec<PathCommand> {
    let (cx, cy) = (x * (1.0 - QUARTER), y * (1.0 - QUARTER));
    vec![
        Move([x, 0.0]),
        Line([1.0 - x, 0.0]),
        Curve([1.0 - cx, 0.0], [1.0, cy], [1.0, y]),
        Line([1.0, 1.0 - y]),
        Curve([1.0, 1.0 - cy], [1.0 - cx, 1.0], [1.0 - x, 1.0]),
        Line([x, 1.0]),
        Curve([cx, 1.0], [0.0, 1.0 - cy], [0.0, 1.0 - y]),
        Line([0.0, y]),
        Curve([0.0, cy], [cx, 0.0], [x, 0.0]),
        Close,
    ]
}

/// Mirrors a path.
pub(super) fn flip(path: &mut [PathCommand], horizontal: bool, vertical: bool) {
    let mirror = |p: &mut [f32; 2]| {
        if horizontal {
            p[0] = 1.0 - p[0];
        }
        if vertical {
            p[1] = 1.0 - p[1];
        }
    };
    for command in path {
        match command {
            Move(p) | Line(p) => mirror(p),
            Curve(a, b, c) => [a, b, c].into_iter().for_each(mirror),
            Close => {}
        }
    }
}

/// Reads a custom outline whose points are plain numbers.
fn custom_path(node: Node) -> Option<Vec<PathCommand>> {
    let mut out = Vec::new();
    let paths = node.descendants().filter(|n| n.tag_name().name() == "path");
    for path in paths {
        let size = |name| {
            let value = path.attribute(name)?.parse::<f32>().ok()?;
            (value > 0.0).then_some(value)
        };
        let (width, height) = (size("w")?, size("h")?);
        let mut current = [0.0; 2];
        for step in path.children().filter(Node::is_element) {
            let mut points = Vec::new();
            for point in step.children().filter(Node::is_element) {
                let number = |name| point.attribute(name)?.parse::<f32>().ok();
                points.push([number("x")? / width, number("y")? / height]);
            }
            match (step.tag_name().name(), points.as_slice()) {
                ("moveTo", [p]) => out.push(Move(*p)),
                ("lnTo", [p]) => out.push(Line(*p)),
                ("cubicBezTo", [a, b, c]) => out.push(Curve(*a, *b, *c)),
                ("quadBezTo", [q, end]) => {
                    let third =
                        |from: [f32; 2]| [0, 1].map(|i| from[i] + (q[i] - from[i]) * 2.0 / 3.0);
                    out.push(Curve(third(current), third(*end), *end));
                }
                ("arcTo", []) => {
                    let number = |name| step.attribute(name)?.parse::<f32>().ok();
                    let radius = [number("wR")? / width, number("hR")? / height];
                    let angle = |name| Some((number(name)? / 60_000.0).to_radians());
                    current = arc(current, radius, angle("stAng")?, angle("swAng")?, &mut out);
                    continue;
                }
                ("close", _) => out.push(Close),
                _ => return None,
            }
            current = points.last().copied().unwrap_or(current);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Adds an elliptical arc and returns its end.
fn arc(
    from: [f32; 2],
    radius: [f32; 2],
    start: f32,
    sweep: f32,
    out: &mut Vec<PathCommand>,
) -> [f32; 2] {
    let sweep = sweep.clamp(-std::f32::consts::TAU, std::f32::consts::TAU);
    let parts = (sweep.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0);
    let step = sweep / parts;
    let handle = 4.0 / 3.0 * (step / 4.0).tan();
    let center = [
        from[0] - radius[0] * start.cos(),
        from[1] - radius[1] * start.sin(),
    ];
    let at = |angle: f32, along: f32| {
        let (sin, cos) = angle.sin_cos();
        [
            center[0] + radius[0] * (cos - along * sin),
            center[1] + radius[1] * (sin + along * cos),
        ]
    };
    let mut angle = start;
    for _ in 0..parts as usize {
        let next = angle + step;
        out.push(Curve(at(angle, handle), at(next, -handle), at(next, 0.0)));
        angle = next;
    }
    at(angle, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arcs_end_where_their_angles_say() {
        // A quarter turn from the top of a circle to its right edge.
        let mut out = Vec::new();
        let start = -std::f32::consts::FRAC_PI_2;
        let end = arc([0.5, 0.0], [0.5, 0.5], start, -start, &mut out);
        assert_eq!(out.len(), 1);
        assert!((end[0] - 1.0).abs() < 1e-5 && (end[1] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn corner_radius_follows_the_shorter_side() {
        // Twice as wide as high: a quarter of the height is an eighth of the
        // width.
        let path = round_rectangle(0.5, 0.25);
        assert_eq!(path[0], Move([0.125, 0.0]));
        assert_eq!(path[7], Line([0.0, 0.25]));
    }
}
