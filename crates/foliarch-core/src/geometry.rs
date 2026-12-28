//! Outlines of the preset shapes of DrawingML, and the formulas of all shapes, in
//! fractions of the shape's size.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::drawing::{Fill, LineEnd, PathCommand, ShapeOutline, Stroke};

use PathCommand::{Close, Curve, Line, Move};

/// Every preset shape in one line, written by `tools/presets.py`.
const PRESETS: &str = include_str!("presets.txt");

/// Angles are in this fraction of a degree.
const DEGREE: f64 = 60_000.0;

/// What a shape looks like.
#[derive(Clone, Debug)]
pub struct Geometry {
    /// Its parts, the lowest first.
    pub paths: Vec<GeometryPath>,
    /// Area for text: left, top, right and bottom.
    pub text: [f32; 4],
}

/// Width and height of a box that is turned around the middle of an area and as large
/// as the area is along its lines.
pub fn turned_inside([across, down]: [f32; 2], degrees: f32) -> [f32; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (sin, cos) = (sin.abs().max(1e-6), cos.abs().max(1e-6));
    [
        (across / cos).min(down / sin),
        (across / sin).min(down / cos),
    ]
}

/// A part of a [`Geometry`].
#[derive(Clone, Debug)]
pub struct GeometryPath {
    /// Its outline.
    pub steps: Vec<PathCommand>,
    /// Change of the fill's brightness, from -1 for black to 1 for white;
    /// `None` leaves the path empty.
    pub fill: Option<f32>,
    /// Whether it has a line around it.
    pub stroked: bool,
}

impl Geometry {
    /// The parts of a shape with this fill, line and line ends that are visible.
    pub fn outlines(
        self,
        fill: Option<&Fill>,
        (stroke, ends): (Option<Stroke>, [Option<LineEnd>; 2]),
    ) -> Vec<ShapeOutline> {
        let paths = self.paths.into_iter().map(|path| ShapeOutline {
            fill: fill
                .zip(path.fill)
                .map(|(fill, change)| fill.shaded(change)),
            stroke: stroke.filter(|_| path.stroked),
            // Closed paths have no ends.
            ends: match path.steps.last() {
                Some(PathCommand::Close) => [None; 2],
                _ => ends,
            },
            path: path.steps,
        });
        let visible = |path: &ShapeOutline| path.fill.is_some() || path.stroke.is_some();
        paths.filter(visible).collect()
    }
}

/// The whole box of a shape as area for its text.
pub const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A rectangle as large as the shape.
pub fn rectangle() -> Geometry {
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

/// Name of the preset shape that has a number in VML and in the binary formats
/// (`MSOSPT` in MS-ODRAW 2.4.24). Shapes that bend their text have none.
pub fn numbered(number: u16) -> Option<&'static str> {
    Some(match number {
        1 | 75 | 201 | 202 => "rect",
        2 => "roundRect",
        3 => "ellipse",
        4 => "diamond",
        5 => "triangle",
        6 => "rtTriangle",
        7 => "parallelogram",
        9 => "hexagon",
        10 => "octagon",
        11 => "plus",
        12 => "star5",
        13 | 14 => "rightArrow",
        15 => "homePlate",
        16 => "cube",
        17 | 62 => "wedgeRoundRectCallout",
        18 | 59 => "star16",
        19 => "arc",
        20 => "line",
        21 => "plaque",
        22 => "can",
        23 => "donut",
        32 => "straightConnector1",
        33 => "bentConnector2",
        34 => "bentConnector3",
        35 => "bentConnector4",
        36 => "bentConnector5",
        37 => "curvedConnector2",
        38 => "curvedConnector3",
        39 => "curvedConnector4",
        40 => "curvedConnector5",
        41 | 178 => "callout1",
        42 => "callout2",
        43 => "callout3",
        44 | 179 => "accentCallout1",
        45 => "accentCallout2",
        46 => "accentCallout3",
        47 | 180 => "borderCallout1",
        48 => "borderCallout2",
        49 => "borderCallout3",
        50 | 181 => "accentBorderCallout1",
        51 => "accentBorderCallout2",
        52 => "accentBorderCallout3",
        53 => "ribbon",
        54 => "ribbon2",
        55 => "chevron",
        56 => "pentagon",
        57 => "noSmoking",
        58 => "star8",
        60 => "star32",
        61 => "wedgeRectCallout",
        63 => "wedgeEllipseCallout",
        64 => "wave",
        65 => "foldedCorner",
        66 => "leftArrow",
        67 => "downArrow",
        68 => "upArrow",
        69 => "leftRightArrow",
        70 => "upDownArrow",
        71 => "irregularSeal1",
        72 => "irregularSeal2",
        73 => "lightningBolt",
        74 => "heart",
        76 => "quadArrow",
        77 => "leftArrowCallout",
        78 => "rightArrowCallout",
        79 => "upArrowCallout",
        80 => "downArrowCallout",
        81 => "leftRightArrowCallout",
        82 => "upDownArrowCallout",
        83 => "quadArrowCallout",
        84 => "bevel",
        85 => "leftBracket",
        86 => "rightBracket",
        87 => "leftBrace",
        88 => "rightBrace",
        89 => "leftUpArrow",
        90 => "bentUpArrow",
        91 => "bentArrow",
        92 => "star24",
        93 => "stripedRightArrow",
        94 => "notchedRightArrow",
        95 => "blockArc",
        96 => "smileyFace",
        97 => "verticalScroll",
        98 => "horizontalScroll",
        99 | 100 => "circularArrow",
        101 => "uturnArrow",
        102 => "curvedRightArrow",
        103 => "curvedLeftArrow",
        104 => "curvedUpArrow",
        105 => "curvedDownArrow",
        106 => "cloudCallout",
        107 => "ellipseRibbon",
        108 => "ellipseRibbon2",
        109 => "flowChartProcess",
        110 => "flowChartDecision",
        111 => "flowChartInputOutput",
        112 => "flowChartPredefinedProcess",
        113 => "flowChartInternalStorage",
        114 => "flowChartDocument",
        115 => "flowChartMultidocument",
        116 => "flowChartTerminator",
        117 => "flowChartPreparation",
        118 => "flowChartManualInput",
        119 => "flowChartManualOperation",
        120 => "flowChartConnector",
        121 => "flowChartPunchedCard",
        122 => "flowChartPunchedTape",
        123 => "flowChartSummingJunction",
        124 => "flowChartOr",
        125 => "flowChartCollate",
        126 => "flowChartSort",
        127 => "flowChartExtract",
        128 => "flowChartMerge",
        129 => "flowChartOfflineStorage",
        130 => "flowChartOnlineStorage",
        131 => "flowChartMagneticTape",
        132 => "flowChartMagneticDisk",
        133 => "flowChartMagneticDrum",
        134 => "flowChartDisplay",
        135 => "flowChartDelay",
        176 => "flowChartAlternateProcess",
        177 => "flowChartOffpageConnector",
        182 => "leftRightUpArrow",
        183 => "sun",
        184 => "moon",
        185 => "bracketPair",
        186 => "bracePair",
        187 => "star4",
        188 => "doubleWave",
        189 => "actionButtonBlank",
        190 => "actionButtonHome",
        191 => "actionButtonHelp",
        192 => "actionButtonInformation",
        193 => "actionButtonForwardNext",
        194 => "actionButtonBackPrevious",
        195 => "actionButtonEnd",
        196 => "actionButtonBeginning",
        197 => "actionButtonReturn",
        198 => "actionButtonDocument",
        199 => "actionButtonSound",
        200 => "actionButtonMovie",
        _ => return None,
    })
}

/// Name of the preset outlines that a shape with this number bends its text to.
pub fn numbered_warp(number: u16) -> Option<&'static str> {
    const NAMES: [&str; 40] = [
        "textPlain",
        "textStop",
        "textTriangle",
        "textTriangleInverted",
        "textChevron",
        "textChevronInverted",
        "textRingInside",
        "textRingOutside",
        "textArchUp",
        "textArchDown",
        "textCircle",
        "textButton",
        "textArchUpPour",
        "textArchDownPour",
        "textCirclePour",
        "textButtonPour",
        "textCurveUp",
        "textCurveDown",
        "textCascadeUp",
        "textCascadeDown",
        "textWave1",
        "textWave2",
        "textDoubleWave1",
        "textWave4",
        "textInflate",
        "textDeflate",
        "textInflateBottom",
        "textDeflateBottom",
        "textInflateTop",
        "textDeflateTop",
        "textDeflateInflate",
        "textDeflateInflateDeflate",
        "textFadeRight",
        "textFadeLeft",
        "textFadeUp",
        "textFadeDown",
        "textSlantUp",
        "textSlantDown",
        "textCanUp",
        "textCanDown",
    ];
    let index = number.checked_sub(136)?;
    NAMES.get(usize::from(index)).copied()
}

/// Evaluates a preset shape of this size in twips with other values for some of
/// its guides. `None` means that there is none with this name.
pub fn preset(name: &str, size: [i32; 2], adjustments: Vec<(&str, &str)>) -> Option<Geometry> {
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

/// Named values that formulas compute from the size of a shape.
#[derive(Debug)]
pub struct Guides<'a> {
    size: [f64; 2],
    values: HashMap<&'a str, f64>,
}

impl<'a> Guides<'a> {
    /// The values that a shape of this size in twips always has.
    pub fn new(size: [i32; 2]) -> Self {
        Self {
            // Constants in formulas are in English Metric Units. A line can
            // have no height, but must not divide by it.
            size: size.map(|side| (f64::from(side) * 635.0).max(1.0)),
            values: HashMap::new(),
        }
    }

    /// Evaluates formulas in order, each with its name.
    pub fn extend(&mut self, guides: impl IntoIterator<Item = (&'a str, &'a str)>) {
        for (name, formula) in guides {
            let value = self.evaluate(formula);
            self.values.insert(name, value);
        }
    }

    /// The value of a number, a guide or a built-in name.
    pub fn get(&self, word: &str) -> f64 {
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
    pub fn area<'w>(&self, sides: impl Iterator<Item = &'w str>) -> [f32; 4] {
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
#[derive(Debug)]
pub struct Pen {
    size: [f64; 2],
    at: [f64; 2],
    steps: Vec<PathCommand>,
}

impl Pen {
    /// A path without a size has the units of the shape.
    pub fn new(guides: &Guides, width: &str, height: &str) -> Self {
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

    /// Adds a step: `M`, `L`, `C`, `Q`, `A` or `Z` with its values.
    pub fn step(&mut self, kind: &str, values: &[f64]) {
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
                // An ellipse is closed even if the shape does not say so.
                let is_ellipse = sweep.abs() >= TAU && matches!(self.steps.last(), Some(Move(_)));
                self.at = arc(center, *radius, from, sweep, self.size, &mut self.steps);
                if is_ellipse {
                    self.steps.push(Close);
                }
                return;
            }
            ("Z", _) if self.steps.last() == Some(&Close) => {}
            ("Z", _) => self.steps.push(Close),
            _ => {}
        }
        if let Some(end) = points.last() {
            self.at = *end;
        }
    }

    /// The path, with the names that files have for its fill.
    pub fn finish(self, fill: &str, stroked: bool) -> GeometryPath {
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

/// Draws an outline with the commands of VML, which the binary formats have too.
#[derive(Debug)]
pub struct VmlPen {
    size: [f64; 2],
    origin: [f64; 2],
    at: [f64; 2],
    path: GeometryPath,
    paths: Vec<GeometryPath>,
}

/// The result of a formula of VML or of the binary formats, zero if there is
/// none.
pub fn vml_formula(operator: &str, [a, b, c]: [f64; 3]) -> f64 {
    /// Angles are in this fraction of a degree.
    const DEGREE: f64 = 65536.0;
    let angle = |v: f64| (v / DEGREE).to_radians();
    let result = match operator {
        "sum" => a + b - c,
        "product" | "prod" => a * b / c,
        "mid" => (a + b) / 2.0,
        "abs" => a.abs(),
        "min" => a.min(b),
        "max" => a.max(b),
        "if" => match a > 0.0 {
            true => b,
            false => c,
        },
        "sqrt" => a.sqrt(),
        "mod" => (a * a + b * b + c * c).sqrt(),
        "sin" => a * angle(b).sin(),
        "cos" => a * angle(b).cos(),
        "tan" => a * angle(b).tan(),
        "atan2" => b.atan2(a).to_degrees() * DEGREE,
        "sinatan2" => a * c.atan2(b).sin(),
        "cosatan2" => a * c.atan2(b).cos(),
        "sumangle" => a + (b - c) * DEGREE,
        "ellipse" => c * (1.0 - (a / b).powi(2)).sqrt(),
        // `val`
        _ => a,
    };
    match result.is_finite() {
        true => result,
        false => 0.0,
    }
}

impl VmlPen {
    /// A path in a box of this size, whose top left corner is `origin`.
    pub fn new(size: [f64; 2], origin: [f64; 2]) -> Self {
        Self {
            size,
            origin,
            at: [0.0; 2],
            path: Self::empty(),
            paths: Vec::new(),
        }
    }

    fn empty() -> GeometryPath {
        GeometryPath {
            steps: Vec::new(),
            fill: Some(0.0),
            stroked: true,
        }
    }

    /// The parts of the outline, each with its own fill and line.
    pub fn finish(mut self) -> Vec<GeometryPath> {
        self.end();
        self.paths
    }

    /// Finishes a part of the outline that has its own fill and line.
    fn end(&mut self) {
        let path = std::mem::replace(&mut self.path, Self::empty());
        if !path.steps.is_empty() {
            self.paths.push(path);
        }
    }

    fn out(&self, p: [f64; 2]) -> [f32; 2] {
        scaled([p[0] - self.origin[0], p[1] - self.origin[1]], self.size)
    }

    fn move_to(&mut self, to: [f64; 2]) {
        self.path.steps.push(Move(self.out(to)));
        self.at = to;
    }

    fn line_to(&mut self, to: [f64; 2]) {
        self.path.steps.push(Line(self.out(to)));
        self.at = to;
    }

    fn curve_to(&mut self, [a, b, to]: [[f64; 2]; 3]) {
        let curve = Curve(self.out(a), self.out(b), self.out(to));
        self.path.steps.push(curve);
        self.at = to;
    }

    /// Executes a command with its values. Angles are in parts of a degree of
    /// 65536.
    pub fn command(&mut self, command: &str, list: &[f64]) {
        let points = list.as_chunks::<2>().0;
        let after = |from: [f64; 2], by: [f64; 2]| [from[0] + by[0], from[1] + by[1]];
        match command {
            "m" => self.move_to(points.first().copied().unwrap_or_default()),
            "t" => self.move_to(after(self.at, points.first().copied().unwrap_or_default())),
            "l" => points.iter().for_each(|to| self.line_to(*to)),
            "r" => points
                .iter()
                .for_each(|by| self.line_to(after(self.at, *by))),
            "c" => points
                .as_chunks::<3>()
                .0
                .iter()
                .for_each(|c| self.curve_to(*c)),
            "v" => {
                for by in points.as_chunks::<3>().0 {
                    let from = self.at;
                    self.curve_to(by.map(|by| after(from, by)));
                }
            }
            "x" => self.path.steps.push(Close),
            "e" => self.end(),
            "nf" => self.path.fill = None,
            "ns" => self.path.stroked = false,
            "ae" | "al" => {
                for [x, y, width, height, start, sweep] in list.as_chunks::<6>().0 {
                    // These angles are measured upwards.
                    let turn = |v: f64| -(v / 65536.0).to_radians();
                    let sweep = turn(*sweep).clamp(-TAU, TAU);
                    let radius = [*width, *height];
                    self.arc([*x, *y], radius, turn(*start), sweep, command == "al");
                }
            }
            "at" | "ar" | "wa" | "wr" => {
                for [left, top, right, bottom, x1, y1, x2, y2] in list.as_chunks::<8>().0 {
                    let center = [(left + right) / 2.0, (top + bottom) / 2.0];
                    let radius = [(right - left).abs() / 2.0, (bottom - top).abs() / 2.0];
                    let angle = |x: &f64, y: &f64| {
                        let angle = (y - center[1]).atan2(x - center[0]);
                        parameter(angle, radius)
                    };
                    let (start, end) = (angle(x1, y1), angle(x2, y2));
                    // The first two turn counterclockwise.
                    let sweep = match command {
                        "at" | "ar" => -(start - end).rem_euclid(TAU),
                        _ => (end - start).rem_euclid(TAU),
                    };
                    let sweep = match (sweep == 0.0, command) {
                        (true, "at" | "ar") => -TAU,
                        (true, _) => TAU,
                        _ => sweep,
                    };
                    self.arc(center, radius, start, sweep, matches!(command, "ar" | "wr"));
                }
            }
            "qx" | "qy" => {
                for (i, to) in points.iter().enumerate() {
                    // A quarter of an ellipse that starts along one axis and
                    // ends along the other.
                    let along_x = (command == "qx") == (i % 2 == 0);
                    let ([x, y], [to_x, to_y]) = (self.at, *to);
                    let (center, start) = match along_x {
                        true => ([x, to_y], FRAC_PI_2.copysign(y - to_y)),
                        false => ([to_x, y], if x < to_x { TAU / 2.0 } else { 0.0 }),
                    };
                    let end = match along_x {
                        true if to_x < x => TAU / 2.0,
                        true => 0.0,
                        false => FRAC_PI_2.copysign(to_y - y),
                    };
                    let mut sweep = end - start;
                    if sweep.abs() > FRAC_PI_2 + 0.1 {
                        sweep -= TAU.copysign(sweep);
                    }
                    let radius = [(to_x - x).abs(), (to_y - y).abs()];
                    self.arc(center, radius, start, sweep, false);
                    self.at = *to;
                }
            }
            "qb" => {
                // Between two control points, the curve passes half way.
                let Some((last, controls)) = points.split_last() else {
                    return;
                };
                for (i, control) in controls.iter().enumerate() {
                    let to = match controls.get(i + 1) {
                        Some(next) => [0, 1].map(|axis| (control[axis] + next[axis]) / 2.0),
                        None => *last,
                    };
                    let [a, b] = quadratic(self.at, *control, to);
                    self.curve_to([a, b, to]);
                }
            }
            _ => {}
        }
    }

    fn arc(&mut self, center: [f64; 2], radius: [f64; 2], start: f64, sweep: f64, moves: bool) {
        let from = [
            center[0] + radius[0] * start.cos(),
            center[1] + radius[1] * start.sin(),
        ];
        let apart = (from[0] - self.at[0]).hypot(from[1] - self.at[1]);
        if moves || self.path.steps.is_empty() {
            self.move_to(from);
        } else if apart > 1e-6 * self.size[0] {
            self.line_to(from);
        }
        let shifted = [center[0] - self.origin[0], center[1] - self.origin[1]];
        arc(
            shifted,
            radius,
            start,
            sweep,
            self.size,
            &mut self.path.steps,
        );
        self.at = [
            center[0] + radius[0] * (start + sweep).cos(),
            center[1] + radius[1] * (start + sweep).sin(),
        ];
    }
}

/// A point as fractions of a size, kept near the shape.
pub fn scaled([x, y]: [f64; 2], [width, height]: [f64; 2]) -> [f32; 2] {
    [x / width, y / height].map(|v| v.clamp(-1e4, 1e4) as f32)
}

/// The control points of a cubic curve that equals a quadratic one.
pub fn quadratic(from: [f64; 2], control: [f64; 2], to: [f64; 2]) -> [[f64; 2]; 2] {
    [from, to].map(|end| [0, 1].map(|i| end[i] + (control[i] - end[i]) * 2.0 / 3.0))
}

/// The parameter of the point of an ellipse in the direction of an angle.
/// Both make the same number of full turns.
pub fn parameter(angle: f64, [x, y]: [f64; 2]) -> f64 {
    let turns = (angle / TAU).round() * TAU;
    let (sin, cos) = (angle - turns).sin_cos();
    turns + (x.abs() * sin).atan2(y.abs() * cos)
}

/// Adds an elliptical arc and returns its end. Angles are parameters of the
/// ellipse.
pub fn arc(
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

/// The contours of all paths of a shape.
pub fn contours(geometry: Geometry) -> Vec<Vec<PathCommand>> {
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

/// Mirrors a path.
pub fn flip(path: &mut [PathCommand], [horizontal, vertical]: [bool; 2]) {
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
}
