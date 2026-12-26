//! Outlines of shapes: preset ones by their number, and those that the document
//! describes.

use foliarch_core::Twips;
use foliarch_core::drawing::PathCommand;
use foliarch_core::geometry::{self, Geometry, Guides, Pen, VmlPen};

use crate::bytes::u16_at;
use crate::records::{Properties, Shape};

/// Sides of the box that the numbers of preset shapes refer to.
const BOX: f64 = 21600.0;
/// Points of an outline that are read.
const MAX_POINTS: usize = 100_000;

const VERTICES: u16 = 0x145;
const SEGMENTS: u16 = 0x146;
const FIRST_ADJUSTMENT: u16 = 0x147;
const FORMULAS: u16 = 0x156;

/// The geometry of a shape of this size. `None` means that it is not known.
pub(crate) fn read(shape: &Shape, size: [Twips; 2]) -> Option<Geometry> {
    let properties = &shape.properties;
    match shape.kind {
        // Files repeat the outlines of some preset shapes. 100 is a circular
        // arrow, but Word writes it for outlines of their own.
        0 | 100 if properties.data(VERTICES).is_some() => custom(properties),
        0 | 1 | 24..=31 | 75 | 201 | 202 => Some(geometry::rectangle()),
        8 => Some(trapezoid(adjustment(properties, 0, 5400))),
        19 => Some(arc(properties)),
        kind => {
            let name = geometry::numbered(kind)?;
            let values = adjustments(kind, properties, size);
            let values: Vec<_> = values
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            geometry::preset(name, size.map(|side| side.0), values)
        }
    }
}

/// The outlines that a shape bends its text to. `None` means that they are not
/// known.
pub(crate) fn text_guides(shape: &Shape, size: [Twips; 2]) -> Option<Vec<Vec<PathCommand>>> {
    let name = geometry::numbered_warp(shape.kind)?;
    if name == "textPlain" {
        return Some(straight());
    }
    let geometry = geometry::preset(name, size.map(|side| side.0), Vec::new())?;
    Some(geometry::contours(geometry)).filter(|guides| !guides.is_empty())
}

/// The top and bottom of a box.
pub(crate) fn straight() -> Vec<Vec<PathCommand>> {
    let line = |y| vec![PathCommand::Move([0.0, y]), PathCommand::Line([1.0, y])];
    [0.0, 1.0].map(line).into()
}

fn adjustment(properties: &Properties, index: u16, usual: i32) -> f64 {
    let own = properties.signed(FIRST_ADJUSTMENT + index);
    own.unwrap_or(usual).into()
}

/// The values of a shape for the guides of its preset, which are in other units.
fn adjustments(
    kind: u16,
    properties: &Properties,
    size: [Twips; 2],
) -> Vec<(&'static str, String)> {
    let has_own = (0..8).any(|i| properties.get(FIRST_ADJUSTMENT + i).is_some());
    if !has_own {
        return Vec::new();
    }
    let [width, height] = size.map(|side| f64::from(side.0.max(1)));
    let short = width.min(height);
    let own = |index, usual| adjustment(properties, index, usual) / BOX;
    let value = |share: f64| format!("val {}", (share * 100_000.0).round());
    let one = |share: f64| vec![("adj", value(share))];
    // Distances along a side that the preset measures with the shorter one.
    let (across, down) = (width / short, height / short);
    let two = |a: f64, b: f64| vec![("adj1", value(a)), ("adj2", value(b))];
    let thickness = |edge: f64| 1.0 - 2.0 * edge;
    match kind {
        2 => one(own(0, 3600)),
        5 => one(own(0, 10800)),
        7 => one(own(0, 5400) * across),
        9 => one(own(0, 5400) * across),
        10 => one(own(0, 6326)),
        11 | 16 | 23 => one(own(0, 5400)),
        13 | 93 | 94 => two(thickness(own(1, 5400)), (1.0 - own(0, 16200)) * across),
        66 => two(thickness(own(1, 5400)), own(0, 5400) * across),
        67 => two(thickness(own(1, 5400)), (1.0 - own(0, 16200)) * down),
        68 => two(thickness(own(1, 5400)), own(0, 5400) * down),
        69 => two(thickness(own(1, 5400)), own(0, 4320) * across),
        70 => two(thickness(own(0, 5400)), own(1, 4320) * down),
        15 | 55 => one((1.0 - own(0, 16200)) * across),
        21 | 185 => one(own(0, 3600)),
        22 => one(own(0, 5400) * down),
        34 | 38 => vec![("adj1", value(own(0, 10800)))],
        57 | 84 | 97 | 98 => one(own(0, 2700)),
        58 => one(0.5 - own(0, 2538)),
        59 | 60 | 92 => one(0.5 - own(0, 2700)),
        61..=63 | 106 => two(own(0, 1350) - 0.5, own(1, 25920) - 0.5),
        64 | 188 => {
            let usual = if kind == 64 { 2809 } else { 1404 };
            two(own(0, usual), own(1, 10800) - 0.5)
        }
        65 => one(1.0 - own(0, 18900)),
        85 | 86 => one(own(0, 1800) * down),
        87 | 88 => two(own(0, 1800) * down, own(1, 10800)),
        96 => one(own(0, 17520) - 16515.0 / BOX),
        183 => one(own(0, 5400)),
        184 => one(own(0, 10800)),
        186 => one(own(0, 1800)),
        187 => one(0.5 - own(0, 8100)),
        _ => Vec::new(),
    }
}

/// A trapezoid that is wide at the top, unlike the preset one.
fn trapezoid(inset: f64) -> Geometry {
    let guides = Guides::new([1, 1]);
    let mut pen = Pen::new(&guides, "21600", "21600");
    let inset = inset.clamp(0.0, BOX / 2.0);
    pen.step("M", &[0.0, 0.0]);
    pen.step("L", &[inset, BOX]);
    pen.step("L", &[BOX - inset, BOX]);
    pen.step("L", &[BOX, 0.0]);
    pen.step("Z", &[]);
    Geometry {
        paths: vec![pen.finish("norm", true)],
        text: geometry::WHOLE,
    }
}

/// Part of an ellipse, by default a quarter that fills the box, whose fill
/// reaches to the centre.
fn arc(properties: &Properties) -> Geometry {
    /// Angles are in this fraction of a degree, those of a pen in another.
    const DEGREE: f64 = 65536.0;
    const PEN_DEGREE: f64 = 60000.0;
    let from = adjustment(properties, 0, -5_898_240) / DEGREE;
    let to = adjustment(properties, 1, 0) / DEGREE;
    let center = [
        adjustment(properties, 2, 0),
        adjustment(properties, 3, 21600),
    ];
    let sweep = (to - from).rem_euclid(360.0);
    let (sin, cos) = from.to_radians().sin_cos();
    let start = [center[0] + BOX * cos, center[1] + BOX * sin];
    let [left, top, width, height] = frame(properties);
    let start = [start[0] - left, start[1] - top];
    let center = [center[0] - left, center[1] - top];
    let guides = Guides::new([1, 1]);
    let pen = |closes: bool| {
        let mut pen = Pen::new(&guides, &width.to_string(), &height.to_string());
        pen.step("M", &start);
        pen.step("A", &[BOX, BOX, from * PEN_DEGREE, sweep * PEN_DEGREE]);
        if closes {
            pen.step("L", &center);
            pen.step("Z", &[]);
        }
        pen
    };
    Geometry {
        paths: vec![
            pen(true).finish("norm", false),
            pen(false).finish("none", true),
        ],
        text: geometry::WHOLE,
    }
}

/// Left and top edge, width and height of the box in the units of an outline.
fn frame(properties: &Properties) -> [f64; 4] {
    let edge = |number, usual| f64::from(properties.signed(number).unwrap_or(usual));
    let (left, top) = (edge(0x140, 0), edge(0x141, 0));
    let side = |length: f64| if length > 0.0 { length } else { BOX };
    let width = side(edge(0x142, 21600) - left);
    let height = side(edge(0x143, 21600) - top);
    [left, top, width, height]
}

/// The results of the formulas that an outline uses (`SG` in MS-ODRAW 2.2.58).
fn formulas(properties: &Properties) -> Vec<f64> {
    const OPERATORS: [&str; 17] = [
        "sum", "prod", "mid", "abs", "min", "max", "if", "mod", "atan2", "sin", "cos", "cosatan2",
        "sinatan2", "sqrt", "sumangle", "ellipse", "tan",
    ];
    let [left, top, width, height] = frame(properties);
    let list = properties.list(FORMULAS).map(|(list, _)| list);
    let list: Vec<_> = list.into_iter().flatten().take(128).collect();
    let mut out = vec![0.0; list.len()];
    // Each can refer to any other, so the first results can be of no use.
    for _ in 0..list.len() {
        let before = out.clone();
        for (i, entry) in list.iter().enumerate() {
            let word = |i: usize| u16_at(entry, 2 * i).unwrap_or(0);
            let kind = word(0);
            let values = [0, 1, 2].map(|i| match word(i + 1) {
                value if kind >> 13 >> i & 1 == 0 => f64::from(value.cast_signed()),
                0x140 => left,
                0x141 => top,
                0x142 => width,
                0x143 => height,
                value @ 0x147..0x151 => adjustment(properties, value - FIRST_ADJUSTMENT, 0),
                value @ 0x400..0x480 => {
                    let index = usize::from(value - 0x400);
                    out.get(index).copied().unwrap_or(0.0)
                }
                _ => 0.0,
            });
            let operator = OPERATORS.get(usize::from(kind & 0x1FFF)).unwrap_or(&"val");
            out[i] = geometry::vml_formula(operator, values);
        }
        if out == before {
            break;
        }
    }
    out
}

/// An outline from its points, and from the steps that use them
/// (`MSOPATHINFO` in MS-ODRAW 2.2.55).
fn custom(properties: &Properties) -> Option<Geometry> {
    let points = properties.points(VERTICES)?;
    if points.len() > MAX_POINTS {
        return None;
    }
    let [left, top, width, height] = frame(properties);
    let formulas = formulas(properties);
    // The smallest numbers refer to formulas.
    let value = |own: i32| match own.wrapping_sub(i32::MIN) {
        index @ 0..0x1_0000 => formulas.get(index as usize).copied().unwrap_or(0.0),
        _ => f64::from(own),
    };
    let mut points = points.into_iter().map(|point| point.map(value));
    let mut pen = VmlPen::new([width, height], [left, top]);
    let segments = properties.list(SEGMENTS).map(|(list, _)| list);
    let mut segments = segments
        .into_iter()
        .flatten()
        .filter_map(|entry| u16_at(entry, 0))
        .peekable();
    if segments.peek().is_none() {
        // Kinds of whole outlines: lines or curves, open or closed.
        let kind = properties.get(0x144).unwrap_or(1);
        let command = if matches!(kind, 2 | 3) { "c" } else { "l" };
        pen.command("m", &points.next()?);
        pen.command(command, &points.by_ref().flatten().collect::<Vec<_>>());
        if matches!(kind, 1 | 3) {
            pen.command("x", &[]);
        }
    }
    for segment in segments {
        let count = usize::from(segment & 0x1FFF).max(1);
        // The command, and the number of its points.
        let (command, count) = match (segment >> 13, segment >> 8 & 0x1F) {
            (0, _) => ("l", count),
            (1, _) => ("c", 3 * count),
            (2, _) => ("m", count),
            (3, _) => ("x", 0),
            (4, _) => ("e", 0),
            (5, kind @ 1..=11) => {
                const COMMANDS: [&str; 11] = [
                    "ae", "al", "at", "ar", "wa", "wr", "qx", "qy", "qb", "nf", "ns",
                ];
                let command = COMMANDS[usize::from(kind) - 1];
                (command, usize::from(segment & 0xFF))
            }
            // How a program edits the points.
            _ => continue,
        };
        let values: Vec<f64> = points.by_ref().take(count).flatten().collect();
        pen.command(command, &values);
    }
    let paths = pen.finish();
    (!paths.is_empty()).then_some(Geometry {
        paths,
        text: geometry::WHOLE,
    })
}
