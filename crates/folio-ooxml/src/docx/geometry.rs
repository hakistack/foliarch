//! Outlines of DrawingML shapes, in fractions of the shape's size.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use folio_core::drawing::PathCommand;
use roxmltree::Node;

use PathCommand::{Close, Curve, Line, Move};

/// Every preset shape in one line, written by `tools/presets.py`.
const PRESETS: &str = include_str!("presets.txt");

/// Angles are in this fraction of a degree.
const DEGREE: f64 = 60_000.0;

/// What a shape looks like.
pub(super) struct Geometry {
    pub paths: Vec<GeometryPath>,
    /// Area for text: left, top, right and bottom.
    pub text: [f32; 4],
}

pub(super) struct GeometryPath {
    pub steps: Vec<PathCommand>,
    /// Change of the fill's brightness, from -1 for black to 1 for white;
    /// `None` leaves the path empty.
    pub fill: Option<f32>,
    pub stroked: bool,
}

/// The whole box of a shape as area for its text.
pub(super) const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A percentage in thousandths, or with a percent sign in Strict documents.
pub(super) fn fraction(value: &str) -> Option<f32> {
    match value.trim().strip_suffix('%') {
        Some(percent) => Some(percent.parse::<f32>().ok()? / 100.0),
        None => Some(value.trim().parse::<f32>().ok()? / 100_000.0),
    }
}

/// The geometry in `spPr` of a shape with this size in twips. `None` means
/// that it is not known.
pub(super) fn read(properties: Node, size: [i32; 2]) -> Option<Geometry> {
    let child = |name| {
        properties
            .children()
            .find(|n: &Node| n.tag_name().name() == name)
    };
    if let Some(custom) = child("custGeom") {
        return Some(read_custom(custom, size));
    }
    let Some(shape) = child("prstGeom") else {
        return Some(rectangle());
    };
    let adjustments = shape.descendants().filter_map(guide).collect();
    preset(shape.attribute("prst")?, size, adjustments)
}

/// Two numbers separated by a comma.
pub(super) fn vector<T: Copy>(source: &str, read: impl Fn(&str) -> T) -> [T; 2] {
    let (x, y) = source.split_once(',').unwrap_or((source, ""));
    [read(x.trim()), read(y.trim())]
}

pub(super) fn rectangle() -> Geometry {
    Geometry {
        paths: vec![GeometryPath {
            steps: vec![
                Move([0.0, 0.0]),
                Line([1.0, 0.0]),
                Line([1.0, 1.0]),
                Line([0.0, 1.0]),
                Close,
            ],
            fill: Some(0.0),
            stroked: true,
        }],
        text: WHOLE,
    }
}

/// Name and formula of a guide.
fn guide<'a>(node: Node<'a, '_>) -> Option<(&'a str, &'a str)> {
    (node.tag_name().name() == "gd")
        .then(|| Some((node.attribute("name")?, node.attribute("fmla")?)))
        .flatten()
}

/// The outlines that text is bent to, from `prstTxWarp`. `None` means that they
/// are not known.
pub(super) fn text_guides(node: Node, size: [i32; 2]) -> Option<Vec<Vec<PathCommand>>> {
    let adjustments = node.descendants().filter_map(guide).collect();
    let geometry = preset(node.attribute("prst")?, size, adjustments)?;
    Some(contours(geometry))
}

/// The contours of all paths of a shape.
pub(super) fn contours(geometry: Geometry) -> Vec<Vec<PathCommand>> {
    let mut out: Vec<Vec<PathCommand>> = Vec::new();
    for path in geometry.paths {
        for (i, step) in path.steps.into_iter().enumerate() {
            match out.last_mut() {
                Some(contour) if i > 0 && !matches!(step, Move(_)) => contour.push(step),
                _ => out.push(vec![step]),
            }
        }
    }
    out.retain(|contour| contour.len() > 1);
    out
}

/// Evaluates a preset shape.
pub(super) fn preset(
    name: &str,
    size: [i32; 2],
    adjustments: Vec<(&str, &str)>,
) -> Option<Geometry> {
    let mut fields = PRESETS.lines().find_map(|line| {
        let (key, rest) = line.split_once('|')?;
        (key == name).then(|| rest.split('|'))
    })?;
    let mut field = || fields.next().unwrap_or_default();
    let list = |field: &'static str| field.split(';').filter_map(|guide| guide.split_once('='));

    let mut guides = Guides::new(size);
    guides.extend(list(field()));
    guides.extend(adjustments);
    guides.extend(list(field()));
    let text = guides.area(field().split(' '));
    let paths = field().split(';').map(|path| {
        let mut words = path.split(' ').peekable();
        let mut word = || words.next().unwrap_or_default();
        let (width, height) = (word(), word());
        let (fill, stroke) = (word(), word());
        let mut pen = Pen::new(&guides, width, height);
        while let Some(step) = words.next() {
            let mut values = Vec::new();
            // Guides never have a name of one capital letter.
            while let Some(value) =
                words.next_if(|w| !matches!(*w, "M" | "L" | "C" | "Q" | "A" | "Z"))
            {
                values.push(guides.get(value));
            }
            pen.step(step, &values);
        }
        pen.finish(fill, stroke != "0")
    });
    Some(Geometry {
        paths: paths.collect(),
        text,
    })
}

/// Evaluates an outline that the document defines.
fn read_custom(node: Node, size: [i32; 2]) -> Geometry {
    let child = |name| node.children().find(|n| n.tag_name().name() == name);
    let mut guides = Guides::new(size);
    for name in ["avLst", "gdLst"] {
        let list = child(name).into_iter().flat_map(|n| n.children());
        guides.extend(list.filter_map(guide));
    }
    let area = child("rect").map(|n| ["l", "t", "r", "b"].map(|side| n.attribute(side)));
    let text = area.map_or(WHOLE, |sides| {
        guides.area(sides.into_iter().map(Option::unwrap_or_default))
    });
    let paths = child("pathLst").into_iter().flat_map(|n| n.children());
    let paths = paths.filter(|n| n.tag_name().name() == "path").map(|path| {
        let attribute = |name| path.attribute(name).unwrap_or("0");
        let mut pen = Pen::new(&guides, attribute("w"), attribute("h"));
        for step in path.children().filter(Node::is_element) {
            let value = |n: Node, name| guides.get(n.attribute(name).unwrap_or_default());
            let kind = match step.tag_name().name() {
                "moveTo" => "M",
                "lnTo" => "L",
                "cubicBezTo" => "C",
                "quadBezTo" => "Q",
                "arcTo" => "A",
                _ => "Z",
            };
            let values: Vec<_> = match kind {
                "A" => ["wR", "hR", "stAng", "swAng"]
                    .map(|name| value(step, name))
                    .into(),
                _ => step
                    .children()
                    .filter(Node::is_element)
                    .flat_map(|point| [value(point, "x"), value(point, "y")])
                    .collect(),
            };
            pen.step(kind, &values);
        }
        let stroked = !matches!(path.attribute("stroke"), Some("0" | "false"));
        pen.finish(path.attribute("fill").unwrap_or("norm"), stroked)
    });
    Geometry {
        paths: paths.collect(),
        text,
    }
}

/// Named values that formulas compute from the size of a shape.
struct Guides<'a> {
    size: [f64; 2],
    values: HashMap<&'a str, f64>,
}

impl<'a> Guides<'a> {
    fn new(size: [i32; 2]) -> Self {
        Self {
            // Constants in formulas are in English Metric Units. A line can
            // have no height, but must not divide by it.
            size: size.map(|side| (f64::from(side) * 635.0).max(1.0)),
            values: HashMap::new(),
        }
    }

    fn extend(&mut self, guides: impl IntoIterator<Item = (&'a str, &'a str)>) {
        for (name, formula) in guides {
            let value = self.evaluate(formula);
            self.values.insert(name, value);
        }
    }

    /// The value of a number, a guide or a built-in name.
    fn get(&self, word: &str) -> f64 {
        if let Some(value) = self.values.get(word) {
            return *value;
        }
        let [width, height] = self.size;
        let short = width.min(height);
        match word {
            "l" | "t" => 0.0,
            "r" | "w" => width,
            "b" | "h" => height,
            "hc" => width / 2.0,
            "vc" => height / 2.0,
            "ss" => short,
            "ls" => width.max(height),
            "cd2" => 180.0 * DEGREE,
            "cd4" => 90.0 * DEGREE,
            "cd8" => 45.0 * DEGREE,
            "3cd4" => 270.0 * DEGREE,
            "3cd8" => 135.0 * DEGREE,
            "5cd8" => 225.0 * DEGREE,
            "7cd8" => 315.0 * DEGREE,
            _ => {
                // A part of a side, such as `wd2` for half the width.
                let part = |prefix, side: f64| {
                    let divisor: u32 = word.strip_prefix(prefix)?.parse().ok()?;
                    Some(side / f64::from(divisor.max(1)))
                };
                let number = || word.parse().ok().filter(|v: &f64| v.is_finite());
                part("ssd", short)
                    .or_else(|| part("wd", width))
                    .or_else(|| part("hd", height))
                    .or_else(number)
                    .unwrap_or(0.0)
            }
        }
    }

    fn evaluate(&self, formula: &str) -> f64 {
        let mut words = formula.split_whitespace();
        let operator = words.next().unwrap_or_default();
        let mut value = || words.next().map_or(0.0, |word| self.get(word));
        let (x, y, z) = (value(), value(), value());
        let angle = |v: f64| (v / DEGREE).to_radians();
        let result = match operator {
            "*/" => x * y / z,
            "+-" => x + y - z,
            "+/" => (x + y) / z,
            "?:" => match x > 0.0 {
                true => y,
                false => z,
            },
            "abs" => x.abs(),
            "at2" => y.atan2(x).to_degrees() * DEGREE,
            "cat2" => x * z.atan2(y).cos(),
            "sat2" => x * z.atan2(y).sin(),
            "cos" => x * angle(y).cos(),
            "sin" => x * angle(y).sin(),
            "tan" => x * angle(y).tan(),
            "max" => x.max(y),
            "min" => x.min(y),
            "mod" => (x * x + y * y + z * z).sqrt(),
            "pin" if y < x => x,
            "pin" => y.min(z),
            "sqrt" => x.sqrt(),
            // `val`
            _ => x,
        };
        match result.is_finite() {
            true => result,
            false => 0.0,
        }
    }

    /// The area between four guides, unless it is empty.
    fn area<'w>(&self, sides: impl Iterator<Item = &'w str>) -> [f32; 4] {
        let mut sides = sides.map(|word| self.get(word));
        let mut out = [0.0; 4];
        for (i, side) in out.iter_mut().enumerate() {
            *side = (sides.next().unwrap_or(0.0) / self.size[i % 2]) as f32;
        }
        match out[2] > out[0] && out[3] > out[1] {
            true => out,
            false => WHOLE,
        }
    }
}

/// Draws a path in units of its own.
struct Pen {
    size: [f64; 2],
    at: [f64; 2],
    steps: Vec<PathCommand>,
}

impl Pen {
    /// A path without a size has the units of the shape.
    fn new(guides: &Guides, width: &str, height: &str) -> Self {
        let mut size = [width, height].map(|side| guides.get(side));
        for (own, shape) in size.iter_mut().zip(guides.size) {
            if *own <= 0.0 {
                *own = shape;
            }
        }
        Self {
            size,
            at: [0.0; 2],
            steps: Vec::new(),
        }
    }

    fn step(&mut self, kind: &str, values: &[f64]) {
        let out = |[x, y]: [f64; 2]| scaled([x, y], self.size);
        let (points, _) = values.as_chunks::<2>();
        match (kind, points) {
            ("M", [p]) => self.steps.push(Move(out(*p))),
            ("L", [p]) => self.steps.push(Line(out(*p))),
            ("C", [a, b, c]) => self.steps.push(Curve(out(*a), out(*b), out(*c))),
            ("Q", [q, end]) => {
                let [a, b] = quadratic(self.at, *q, *end);
                self.steps.push(Curve(out(a), out(b), out(*end)));
            }
            ("A", [radius, [start, sweep]]) => {
                let angle = |v: f64| parameter((v / DEGREE).to_radians(), *radius);
                let whole = 360.0 * DEGREE;
                let sweep = sweep.clamp(-whole, whole);
                let from = angle(*start);
                let sweep = match sweep.abs() < whole {
                    true => angle(start + sweep) - from,
                    false => sweep.signum() * TAU,
                };
                let center = [
                    self.at[0] - radius[0] * from.cos(),
                    self.at[1] - radius[1] * from.sin(),
                ];
                self.at = arc(center, *radius, from, sweep, self.size, &mut self.steps);
                return;
            }
            ("Z", _) => self.steps.push(Close),
            _ => {}
        }
        if let Some(end) = points.last() {
            self.at = *end;
        }
    }

    fn finish(self, fill: &str, stroked: bool) -> GeometryPath {
        GeometryPath {
            steps: self.steps,
            fill: match fill {
                "none" => None,
                "lighten" => Some(0.4),
                "lightenLess" => Some(0.2),
                "darken" => Some(-0.4),
                "darkenLess" => Some(-0.2),
                _ => Some(0.0),
            },
            stroked,
        }
    }
}

/// A point as fractions of a size, kept near the shape.
pub(super) fn scaled([x, y]: [f64; 2], [width, height]: [f64; 2]) -> [f32; 2] {
    [x / width, y / height].map(|v| v.clamp(-1e4, 1e4) as f32)
}

/// The control points of a cubic curve that equals a quadratic one.
pub(super) fn quadratic(from: [f64; 2], control: [f64; 2], to: [f64; 2]) -> [[f64; 2]; 2] {
    [from, to].map(|end| [0, 1].map(|i| end[i] + (control[i] - end[i]) * 2.0 / 3.0))
}

/// The parameter of the point of an ellipse in the direction of an angle.
/// Both make the same number of full turns.
pub(super) fn parameter(angle: f64, [x, y]: [f64; 2]) -> f64 {
    let turns = (angle / TAU).round() * TAU;
    let (sin, cos) = (angle - turns).sin_cos();
    turns + (x.abs() * sin).atan2(y.abs() * cos)
}

/// Adds an elliptical arc and returns its end. Angles are parameters of the
/// ellipse.
pub(super) fn arc(
    center: [f64; 2],
    radius: [f64; 2],
    start: f64,
    sweep: f64,
    size: [f64; 2],
    out: &mut Vec<PathCommand>,
) -> [f64; 2] {
    let parts = (sweep.abs() / FRAC_PI_2 - 1e-9).ceil().max(1.0);
    let step = sweep / parts;
    let handle = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |angle: f64, along: f64| {
        let (sin, cos) = angle.sin_cos();
        [
            center[0] + radius[0] * (cos - along * sin),
            center[1] + radius[1] * (sin + along * cos),
        ]
    };
    let mut angle = start;
    for _ in 0..parts as usize {
        let next = angle + step;
        let points = [at(angle, handle), at(next, -handle), at(next, 0.0)];
        let [a, b, c] = points.map(|p| scaled(p, size));
        out.push(Curve(a, b, c));
        angle = next;
    }
    at(angle, 0.0)
}

/// Mirrors a path.
pub(super) fn flip(path: &mut [PathCommand], [horizontal, vertical]: [bool; 2]) {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ends(path: &GeometryPath) -> Vec<[f32; 2]> {
        let end = |step: &PathCommand| match step {
            Move(p) | Line(p) | Curve(_, _, p) => Some(*p),
            Close => None,
        };
        path.steps.iter().filter_map(end).collect()
    }

    fn assert_close(found: &[[f32; 2]], expected: &[[f32; 2]]) {
        let near = |(a, b): (&[f32; 2], &[f32; 2])| {
            (a[0] - b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4
        };
        assert!(
            found.len() == expected.len() && found.iter().zip(expected).all(near),
            "{found:?} is not {expected:?}"
        );
    }

    #[test]
    fn adjustments_replace_the_defaults_of_a_preset() {
        // Twice as wide as high. The head of the arrow is a quarter of the
        // height long and its shaft half as high as the arrow.
        let arrow = preset("rightArrow", [2000, 1000], vec![("adj2", "val 25000")]).unwrap();
        let head = 1.0 - 0.125;
        assert_close(
            &ends(&arrow.paths[0]),
            &[
                [0.0, 0.25],
                [head, 0.25],
                [head, 0.0],
                [1.0, 0.5],
                [head, 1.0],
                [head, 0.75],
                [0.0, 0.75],
            ],
        );
    }

    #[test]
    fn every_preset_stays_near_its_box() {
        for line in PRESETS.lines() {
            let name = line.split('|').next().unwrap();
            let shape = preset(name, [3000, 2000], Vec::new()).unwrap();
            assert!(!shape.paths.is_empty(), "{name}");
            for point in shape.paths.iter().flat_map(ends) {
                // Callouts point to a place outside.
                let near = point.iter().all(|v| (-1.0..=2.0).contains(v));
                assert!(near, "{name}: {point:?}");
            }
        }
    }

    #[test]
    fn angles_of_arcs_are_seen_from_the_centre_of_the_ellipse() {
        // From the right end by 45 degrees: where the diagonal of the plane,
        // not of the box, meets an ellipse of 2 by 1.
        let xml = r#"<g><pathLst><path w="4" h="2"><moveTo><pt x="4" y="1"/></moveTo><arcTo wR="2" hR="1" stAng="0" swAng="2700000"/></path></pathLst></g>"#;
        let document = roxmltree::Document::parse(xml).unwrap();
        let shape = read_custom(document.root_element(), [4000, 2000]);
        let distance = (4.0_f32 / 5.0).sqrt();
        let end = [(2.0 + distance) / 4.0, (1.0 + distance) / 2.0];
        assert_close(&ends(&shape.paths[0]), &[[1.0, 0.5], end]);
    }
}
