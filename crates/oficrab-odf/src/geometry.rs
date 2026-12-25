//! Outlines of shapes, which `draw:enhanced-path` describes with formulas.
//!
//! The steps are those of `EnhancedCustomShape2d::CreateSubPath` in LibreOffice's
//! `svx/source/customshapes/EnhancedCustomShape2d.cxx` (MPL-2.0).

use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use oficrab_core::drawing::PathCommand;
use oficrab_core::geometry::{Geometry, GeometryPath, WHOLE, arc, parameter, quadratic, scaled};
use roxmltree::Node;

use crate::xml::{children, get, is_true};

/// Deepest nesting of formulas and of references between them.
const MAX_DEPTH: usize = 64;
/// Most steps that a path is divided into.
const MAX_STEPS: usize = 100_000;

/// Reads `draw:enhanced-geometry` for a shape of this size in 1/100 mm.
pub(crate) fn read(n: Node, size: [f64; 2]) -> Geometry {
    let view = view_box(n).unwrap_or([0.0, 0.0, 21600.0, 21600.0]);
    let [left, top, mut width, mut height] = view;
    // Shapes of Office have the size of the shape itself as their units.
    if width <= 0.0 {
        width = size[0];
    }
    if height <= 0.0 {
        height = size[1];
    }
    let modifiers = get(n, "draw:modifiers").unwrap_or_default();
    let formulas = Formulas {
        size,
        view: [left, top, width, height],
        modifiers: modifiers.split_whitespace().map(number).collect(),
        texts: children(Some(n), "draw:equation")
            .filter_map(|n| Some((get(n, "draw:name")?, get(n, "draw:formula")?)))
            .collect(),
        known: RefCell::default(),
    };
    let mirror =
        ["draw:mirror-horizontal", "draw:mirror-vertical"].map(|name| is_true(get(n, name)));
    let path = get(n, "draw:enhanced-path").unwrap_or_default();
    let mut pen = Pen {
        origin: [left, top],
        size: [width, height],
        at: [left, top],
        start: [left, top],
        steps: Vec::new(),
        has_fill: true,
        has_line: true,
        shade: 0.0,
        paths: Vec::new(),
    };
    pen.path(&tokens(path), &formulas);
    pen.end();
    let mut out = Geometry {
        paths: pen.paths,
        text: WHOLE,
    };
    let area = get(n, "draw:text-areas").map(tokens).unwrap_or_default();
    if let [l, t, r, b, ..] = area[..] {
        let part =
            |token, i: usize| ((formulas.value(token) - view[i]) / [width, height][i]) as f32;
        let area = [part(l, 0), part(t, 1), part(r, 0), part(b, 1)];
        if area[2] > area[0] && area[3] > area[1] && area.iter().all(|v| v.abs() < 1e4) {
            out.text = area;
        }
    }
    mirrored(&mut out, mirror);
    out
}

/// Turns a shape over from left to right and from top to bottom.
fn mirrored(shape: &mut Geometry, mirror: [bool; 2]) {
    let turn = |[x, y]: [f32; 2]| {
        let part = |v: f32, is_turned| if is_turned { 1.0 - v } else { v };
        [part(x, mirror[0]), part(y, mirror[1])]
    };
    for step in shape.paths.iter_mut().flat_map(|path| &mut path.steps) {
        *step = match *step {
            PathCommand::Move(at) => PathCommand::Move(turn(at)),
            PathCommand::Line(at) => PathCommand::Line(turn(at)),
            PathCommand::Curve(a, b, at) => PathCommand::Curve(turn(a), turn(b), turn(at)),
            PathCommand::Close => PathCommand::Close,
        };
    }
    let [left, top, right, bottom] = shape.text;
    let ([a, b], [c, d]) = (turn([left, top]), turn([right, bottom]));
    shape.text = [a.min(c), b.min(d), a.max(c), b.max(d)];
}

/// Left, top, width and height of `svg:viewBox`.
pub(crate) fn view_box(n: Node) -> Option<[f64; 4]> {
    let mut parts = get(n, "svg:viewBox")?
        .split([' ', ','])
        .filter(|part| !part.is_empty())
        .map(number);
    Some([parts.next()?, parts.next()?, parts.next()?, parts.next()?])
}

fn number(text: &str) -> f64 {
    let number = text.trim().parse().ok();
    number.filter(|v: &f64| v.is_finite()).unwrap_or(0.0)
}

/// Letters of steps, and their values: numbers, `?name` and `$0`.
fn tokens(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = path;
    while let Some(c) = rest.chars().next() {
        let is_name = matches!(c, '?' | '$');
        let mut before = c;
        let end = match c {
            ' ' | ',' | '\n' | '\r' | '\t' => {
                rest = &rest[1..];
                continue;
            }
            _ if is_name => rest[1..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .map(|end| end + 1),
            '-' | '+' | '.' | '0'..='9' => rest[1..]
                .find(|c: char| {
                    let is_exponent = matches!(before, 'e' | 'E');
                    let is_part = c.is_ascii_digit()
                        || matches!(c, '.' | 'e' | 'E')
                        || matches!(c, '-' | '+') && is_exponent;
                    before = c;
                    !is_part
                })
                .map(|end| end + 1),
            // Words such as `left`, but steps can follow each other closely.
            'a'..='z' => rest.find(|c: char| !c.is_ascii_lowercase()),
            _ => Some(c.len_utf8()),
        };
        let (token, after) = rest.split_at(end.unwrap_or(rest.len()));
        out.push(token);
        rest = after;
    }
    out
}

struct Formulas<'x> {
    /// Size of the shape in 1/100 mm.
    size: [f64; 2],
    view: [f64; 4],
    modifiers: Vec<f64>,
    texts: HashMap<&'x str, &'x str>,
    /// Results so far. A formula that is being calculated counts as 0, as they
    /// can refer to each other in a circle.
    known: RefCell<HashMap<&'x str, f64>>,
}

impl<'x> Formulas<'x> {
    /// The value of a number, a formula, a modifier or a name.
    fn value(&self, token: &'x str) -> f64 {
        self.nested_value(token, 0)
    }

    fn nested_value(&self, token: &'x str, depth: usize) -> f64 {
        let [left, top, width, height] = self.view;
        if let Some(name) = token.strip_prefix('?') {
            if let Some(value) = self.known.borrow().get(name) {
                return *value;
            }
            let Some(text) = self.texts.get(name).filter(|_| depth < MAX_DEPTH) else {
                return 0.0;
            };
            self.known.borrow_mut().insert(name, 0.0);
            let mut terms = Terms {
                formulas: self,
                rest: text,
                depth,
            };
            let value = terms.sum();
            let value = if value.is_finite() { value } else { 0.0 };
            self.known.borrow_mut().insert(name, value);
            return value;
        }
        if let Some(index) = token.strip_prefix('$') {
            let index: Option<usize> = index.parse().ok();
            let value = index.and_then(|index| self.modifiers.get(index));
            return value.copied().unwrap_or(0.0);
        }
        match token {
            "left" => left,
            "top" => top,
            "right" => left + width,
            "bottom" => top + height,
            "width" => width,
            "height" => height,
            "logwidth" => self.size[0],
            "logheight" => self.size[1],
            "pi" => PI,
            "xstretch" | "ystretch" => 0.0,
            "hasstroke" | "hasfill" => 1.0,
            _ => number(token),
        }
    }
}

/// Calculates a formula such as `?f0 *2/3`.
struct Terms<'f, 'x> {
    formulas: &'f Formulas<'x>,
    rest: &'x str,
    depth: usize,
}

impl<'x> Terms<'_, 'x> {
    fn takes(&mut self, sign: char) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(sign) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn sum(&mut self) -> f64 {
        let mut out = self.product();
        loop {
            if self.takes('+') {
                out += self.product();
            } else if self.takes('-') {
                out -= self.product();
            } else {
                return out;
            }
        }
    }

    fn product(&mut self) -> f64 {
        let mut out = self.factor();
        loop {
            if self.takes('*') {
                out *= self.factor();
            } else if self.takes('/') {
                out /= self.factor();
            } else {
                return out;
            }
        }
    }

    fn factor(&mut self) -> f64 {
        if self.depth >= MAX_DEPTH {
            self.rest = "";
            return 0.0;
        }
        self.depth += 1;
        let out = self.nested_factor();
        self.depth -= 1;
        out
    }

    fn nested_factor(&mut self) -> f64 {
        if self.takes('-') {
            return -self.factor();
        }
        if self.takes('+') {
            return self.factor();
        }
        if self.takes('(') {
            let out = self.sum();
            self.takes(')');
            return out;
        }
        let rest = self.rest;
        let is_name = rest.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '?' | '$'));
        let mut before = ' ';
        let end = rest.char_indices().find(|(at, c)| {
            let is_part = match is_name {
                true => *at == 0 || c.is_ascii_alphanumeric() || *c == '_',
                false => {
                    c.is_ascii_digit()
                        || matches!(c, '.' | 'e' | 'E')
                        || matches!(c, '-' | '+') && matches!(before, 'e' | 'E')
                }
            };
            before = *c;
            !is_part
        });
        let (word, after) = rest.split_at(end.map_or(rest.len(), |(at, _)| at));
        if word.is_empty() {
            // Nothing after this makes sense.
            self.rest = "";
            return 0.0;
        }
        self.rest = after;
        if !is_name || !self.takes('(') {
            return self.formulas.nested_value(word, self.depth);
        }
        let mut values = [0.0; 3];
        for (i, value) in values.iter_mut().enumerate() {
            if i > 0 && !self.takes(',') {
                break;
            }
            *value = self.sum();
        }
        self.takes(')');
        let [a, b, c] = values;
        match word {
            "abs" => a.abs(),
            "sqrt" => a.sqrt(),
            "sin" => a.sin(),
            "cos" => a.cos(),
            "tan" => a.tan(),
            "atan" => a.atan(),
            "atan2" => a.atan2(b),
            "min" => a.min(b),
            "max" => a.max(b),
            "if" if a > 0.0 => b,
            "if" => c,
            _ => 0.0,
        }
    }
}

struct Pen {
    origin: [f64; 2],
    size: [f64; 2],
    at: [f64; 2],
    /// Start of the contour.
    start: [f64; 2],
    steps: Vec<PathCommand>,
    has_fill: bool,
    has_line: bool,
    shade: f32,
    paths: Vec<GeometryPath>,
}

impl Pen {
    fn path<'x>(&mut self, tokens: &[&'x str], formulas: &Formulas<'x>) {
        let is_step = |token: &str| {
            let mut chars = token.chars();
            chars.next().is_some_and(|c| c.is_ascii_uppercase()) && chars.next().is_none()
        };
        let mut rest = tokens;
        let mut count = 0;
        while let [step, after @ ..] = rest {
            let end = after.iter().position(|token| is_step(token));
            let (values, next) = after.split_at(end.unwrap_or(after.len()));
            let values = values.iter().map(|token| formulas.value(token));
            let values: Vec<f64> = values.collect();
            count += values.len() + 1;
            if count > MAX_STEPS {
                return;
            }
            self.step(step, &values);
            rest = next;
        }
    }

    fn out(&self, [x, y]: [f64; 2]) -> [f32; 2] {
        scaled([x - self.origin[0], y - self.origin[1]], self.size)
    }

    fn step(&mut self, kind: &str, values: &[f64]) {
        let (points, _) = values.as_chunks::<2>();
        match kind {
            "M" => {
                for (i, point) in points.iter().enumerate() {
                    if i == 0 {
                        self.go(*point)
                    } else {
                        self.line(*point)
                    }
                }
            }
            "L" => points.iter().for_each(|point| self.line(*point)),
            "C" => {
                for [a, b, to] in points.as_chunks::<3>().0 {
                    self.curve(*a, *b, *to);
                }
            }
            "Q" => {
                for [control, to] in points.as_chunks::<2>().0 {
                    let [a, b] = quadratic(self.at, *control, *to);
                    self.curve(a, b, *to);
                }
            }
            "Z" => {
                self.steps.push(PathCommand::Close);
                self.at = self.start;
            }
            "N" => self.end(),
            "F" => self.has_fill = false,
            "S" => self.has_line = false,
            "H" => self.shade = -0.4,
            "I" => self.shade = -0.2,
            "J" => self.shade = 0.4,
            "K" => self.shade = 0.2,
            // An ellipse around a point, between two angles.
            "T" | "U" => {
                for [center, radius, [from, to]] in points.as_chunks::<3>().0 {
                    let angle = |degrees: f64| parameter(degrees.to_radians(), *radius);
                    let from_degrees = from.clamp(-1e6, 1e6);
                    let sweep = (to - from).clamp(-360.0, 360.0);
                    let start = angle(from_degrees);
                    let sweep = match sweep.abs() < 360.0 {
                        true => angle(from_degrees + sweep) - start,
                        false => sweep.signum() * TAU,
                    };
                    self.arc(*center, *radius, start, sweep, kind == "U");
                }
            }
            // Parts of an ellipse in a box, between the directions of two points.
            "A" | "B" | "W" | "V" => {
                for [a, b, from, to] in points.as_chunks::<4>().0 {
                    let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    let radius = [(b[0] - a[0]).abs() / 2.0, (b[1] - a[1]).abs() / 2.0];
                    let angle = |[x, y]: [f64; 2]| {
                        let [x, y] = [x - middle[0], y - middle[1]];
                        (y * radius[0]).atan2(x * radius[1])
                    };
                    let (start, end) = (angle(*from), angle(*to));
                    let sweep = match matches!(kind, "W" | "V") {
                        true => (end - start).rem_euclid(TAU),
                        false => -(start - end).rem_euclid(TAU),
                    };
                    let sweep = match sweep == 0.0 {
                        true if matches!(kind, "W" | "V") => TAU,
                        true => -TAU,
                        false => sweep,
                    };
                    self.arc(middle, radius, start, sweep, matches!(kind, "B" | "V"));
                }
            }
            "G" => {
                for [radius, [from, sweep]] in points.as_chunks::<2>().0 {
                    let angle = |degrees: f64| parameter(degrees.to_radians(), *radius);
                    let from = from.clamp(-1e6, 1e6);
                    let sweep = sweep.clamp(-360.0, 360.0);
                    let start = angle(from);
                    let sweep = match sweep.abs() < 360.0 {
                        true => angle(from + sweep) - start,
                        false => sweep.signum() * TAU,
                    };
                    let center = [
                        self.at[0] - radius[0] * start.cos(),
                        self.at[1] - radius[1] * start.sin(),
                    ];
                    self.arc(center, *radius, start, sweep, false);
                }
            }
            // Quarters of ellipses that start along one of the axes, in turns.
            "X" | "Y" => {
                for (i, to) in points.iter().enumerate() {
                    let along_x = (kind == "X") == (i % 2 == 0);
                    let radius = [(to[0] - self.at[0]).abs(), (to[1] - self.at[1]).abs()];
                    let (center, start) = match along_x {
                        true => {
                            let is_down = to[1] > self.at[1];
                            let start = if is_down { -FRAC_PI_2 } else { FRAC_PI_2 };
                            ([self.at[0], to[1]], start)
                        }
                        false => {
                            let is_right = to[0] > self.at[0];
                            let start = if is_right { PI } else { 0.0 };
                            ([to[0], self.at[1]], start)
                        }
                    };
                    let end = [to[0] - center[0], to[1] - center[1]];
                    let end = end[1].atan2(end[0]);
                    let turn = (end - start + PI).rem_euclid(TAU) - PI;
                    let turn = if turn < 0.0 { -FRAC_PI_2 } else { FRAC_PI_2 };
                    self.arc(center, radius, start, turn, false);
                }
            }
            _ => {}
        }
    }

    fn go(&mut self, to: [f64; 2]) {
        self.steps.push(PathCommand::Move(self.out(to)));
        (self.at, self.start) = (to, to);
    }

    fn line(&mut self, to: [f64; 2]) {
        self.begin();
        self.steps.push(PathCommand::Line(self.out(to)));
        self.at = to;
    }

    fn curve(&mut self, a: [f64; 2], b: [f64; 2], to: [f64; 2]) {
        self.begin();
        let step = PathCommand::Curve(self.out(a), self.out(b), self.out(to));
        self.steps.push(step);
        self.at = to;
    }

    /// Paths need a start, also after the end of a contour.
    fn begin(&mut self) {
        if matches!(self.steps.last(), None | Some(PathCommand::Close)) {
            self.go(self.at);
        }
    }

    fn arc(&mut self, center: [f64; 2], radius: [f64; 2], start: f64, sweep: f64, is_new: bool) {
        let from = [
            center[0] + radius[0] * start.cos(),
            center[1] + radius[1] * start.sin(),
        ];
        let is_start = matches!(self.steps.last(), None | Some(PathCommand::Close));
        match is_new || is_start {
            true => self.go(from),
            false => {
                // Rounding alone does not make a line.
                let far = |i: usize| (from[i] - self.at[i]).abs() > 1e-6 * radius[i];
                if far(0) || far(1) {
                    self.line(from);
                }
            }
        }
        let origin = self.origin;
        let center = [center[0] - origin[0], center[1] - origin[1]];
        let [x, y] = arc(center, radius, start, sweep, self.size, &mut self.steps);
        self.at = [x + origin[0], y + origin[1]];
    }

    /// Ends a part of the shape.
    fn end(&mut self) {
        let steps = std::mem::take(&mut self.steps);
        if !steps.is_empty() {
            self.paths.push(GeometryPath {
                steps,
                fill: self.has_fill.then_some(self.shade),
                stroked: self.has_line,
            });
        }
        (self.has_fill, self.has_line, self.shade) = (true, true, 0.0);
    }
}

/// Reads `svg:d` or `draw:points` with positions as fractions of the shape.
pub(crate) fn plain(n: Node, is_closed: bool) -> Option<Geometry> {
    let [left, top, width, height] = view_box(n)?;
    let place = |[x, y]: [f64; 2]| {
        let part =
            |v: f64, start: f64, size: f64| if size > 0.0 { (v - start) / size } else { 0.0 };
        scaled([part(x, left, width), part(y, top, height)], [1.0; 2])
    };
    let steps = match (get(n, "draw:points"), get(n, "svg:d")) {
        (Some(points), _) => {
            let values = points.split([' ', ',']).filter(|part| !part.is_empty());
            let values: Vec<f64> = values.map(number).take(MAX_STEPS).collect();
            let points = values.as_chunks::<2>().0.iter().map(|point| place(*point));
            let mut steps: Vec<_> = points.map(PathCommand::Line).collect();
            if let Some(PathCommand::Line(at)) = steps.first().copied() {
                steps[0] = PathCommand::Move(at);
            }
            if is_closed && !steps.is_empty() {
                steps.push(PathCommand::Close);
            }
            steps
        }
        // LibreOffice writes no arcs.
        (None, Some(path)) if path.contains(['A', 'a']) => return None,
        (None, Some(path)) => svg_path(path, place),
        (None, None) => return None,
    };
    let is_closed = steps.contains(&PathCommand::Close);
    (!steps.is_empty()).then(|| Geometry {
        paths: vec![GeometryPath {
            steps,
            fill: is_closed.then_some(0.0),
            stroked: true,
        }],
        text: WHOLE,
    })
}

/// Reads a path of SVG.
fn svg_path(path: &str, place: impl Fn([f64; 2]) -> [f32; 2]) -> Vec<PathCommand> {
    let mut out = Vec::new();
    let (mut at, mut start) = ([0.0; 2], [0.0; 2]);
    // The last control point, which smooth curves go on from.
    let mut control: Option<(char, [f64; 2])> = None;
    let mut rest = path;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        if !letter.is_ascii_alphabetic() {
            continue;
        }
        let mut before = letter;
        let end = rest.find(|c: char| {
            let is_exponent = matches!(c, 'e' | 'E') && before.is_ascii_digit();
            before = c;
            c.is_ascii_alphabetic() && !is_exponent
        });
        let (values, next) = rest.split_at(end.unwrap_or(rest.len()));
        rest = next;
        let values: Vec<f64> = tokens(values).into_iter().map(number).collect();
        let kind = letter.to_ascii_uppercase();
        let count = match kind {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'S' | 'Q' => 4,
            'C' => 6,
            'Z' => {
                out.push(PathCommand::Close);
                (at, control) = (start, None);
                continue;
            }
            _ => continue,
        };
        for (i, own) in values.chunks_exact(count).enumerate() {
            if out.len() >= MAX_STEPS {
                return out;
            }
            let base = if letter.is_ascii_lowercase() {
                at
            } else {
                [0.0; 2]
            };
            let point = |i: usize| [own[i] + base[0], own[i + 1] + base[1]];
            let mirror = |kinds: &[char]| match control {
                Some((before, [x, y])) if kinds.contains(&before) => {
                    [2.0 * at[0] - x, 2.0 * at[1] - y]
                }
                _ => at,
            };
            if kind != 'M' && matches!(out.last(), None | Some(PathCommand::Close)) {
                out.push(PathCommand::Move(place(at)));
            }
            let mut next = None;
            let to = match kind {
                'M' if i == 0 => {
                    start = point(0);
                    at = start;
                    control = None;
                    out.push(PathCommand::Move(place(at)));
                    continue;
                }
                'H' => [own[0] + base[0], at[1]],
                'V' => [at[0], own[0] + base[1]],
                'C' | 'S' => {
                    let (a, b, to) = match kind {
                        'C' => (point(0), point(2), point(4)),
                        _ => (mirror(&['C', 'S']), point(0), point(2)),
                    };
                    next = Some(b);
                    out.push(PathCommand::Curve(place(a), place(b), place(to)));
                    to
                }
                'Q' | 'T' => {
                    let (middle, to) = match kind {
                        'Q' => (point(0), point(2)),
                        _ => (mirror(&['Q', 'T']), point(0)),
                    };
                    next = Some(middle);
                    let [a, b] = quadratic(at, middle, to);
                    out.push(PathCommand::Curve(place(a), place(b), place(to)));
                    to
                }
                _ => point(0),
            };
            if matches!(kind, 'M' | 'L' | 'H' | 'V') {
                out.push(PathCommand::Line(place(to)));
            }
            control = next.map(|point| (kind, point));
            at = to;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use oficrab_package::parse_xml;

    use super::*;

    fn shape(attributes: &str, formulas: &str) -> Geometry {
        let xml = format!(
            "<g xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
             xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
             {attributes}>{formulas}</g>"
        );
        let doc = parse_xml("test", &xml, &Default::default()).unwrap();
        read(doc.root_element(), [2000.0, 1000.0])
    }

    fn ends(path: &GeometryPath) -> Vec<[i32; 2]> {
        let end = |step: &PathCommand| match step {
            PathCommand::Move(p) | PathCommand::Line(p) | PathCommand::Curve(_, _, p) => Some(*p),
            PathCommand::Close => None,
        };
        let ends = path.steps.iter().filter_map(end);
        ends.map(|p| p.map(|v| (v * 100.0).round() as i32))
            .collect()
    }

    #[test]
    fn formulas_can_use_each_other_and_modifiers() {
        let own = shape(
            "svg:viewBox=\"0 0 100 200\" draw:modifiers=\"30 20\" \
             draw:enhanced-path=\"M ?b 0 L?c 200 F N M 0 0 L 100 ?d Z N\"",
            "<draw:equation draw:name=\"b\" draw:formula=\"?a *2-10/5\"/>\
             <draw:equation draw:name=\"a\" draw:formula=\"$1 \"/>\
             <draw:equation draw:name=\"c\" draw:formula=\"if(-$0 ,1,min(width,-(3-53)))\"/>\
             <draw:equation draw:name=\"d\" draw:formula=\"?d +logheight/10\"/>",
        );
        assert_eq!(ends(&own.paths[0]), [[38, 0], [50, 100]]);
        assert_eq!(own.paths[0].fill, None);
        assert_eq!(ends(&own.paths[1]), [[0, 0], [100, 50]]);
        assert_eq!(own.paths[1].fill, Some(0.0));
    }

    #[test]
    fn arcs_go_the_way_that_their_letter_says() {
        let path = |path: &str| {
            let own = shape(
                &format!("svg:viewBox=\"0 0 100 100\" draw:enhanced-path=\"{path}\""),
                "",
            );
            ends(&own.paths[0])
        };
        // A quarter clockwise, and the other three quarters.
        assert_eq!(path("V 0 0 100 100 50 0 100 50"), [[50, 0], [100, 50]]);
        assert_eq!(
            path("B 0 0 100 100 50 0 100 50"),
            [[50, 0], [0, 50], [50, 100], [100, 50]]
        );
        assert_eq!(path("U 50 50 50 50 90 180"), [[50, 100], [0, 50]]);
        // One corner after the other.
        assert_eq!(path("M 0 50 Y 50 0 100 50"), [[0, 50], [50, 0], [100, 50]]);
        assert_eq!(path("M 0 50 G 50 50 180 90"), [[0, 50], [50, 0]]);
    }

    #[test]
    fn hostile_formulas_end() {
        let deep = "(".repeat(100_000);
        let own = shape(
            "draw:enhanced-path=\"M ?a ?b\"",
            &format!(
                "<draw:equation draw:name=\"a\" draw:formula=\"{deep}\"/>\
                 <draw:equation draw:name=\"b\" draw:formula=\"1/0\"/>"
            ),
        );
        assert_eq!(ends(&own.paths[0]), [[0, 0]]);
    }
}
