//! Draws borders of paragraphs, tables, pages and text, and lines below text.
//!
//! Widths, shades and dashes are those of `SvxBorderLine` in LibreOffice's
//! `editeng/source/items/borderline.cxx` and of `GetDashing` in
//! `svtools/source/control/ctrlbox.cxx`; lines below text follow
//! `PDFWriterImpl::drawStraightTextLine` in
//! `vcl/source/pdf/pdfwriter_impl.cxx` (MPL-2.0).

use foliarch_core::drawing::{PathCommand, Stroke};
use foliarch_core::word::{Border, BorderGap, BorderStyle, Rgb, Underline, UnderlinePattern};

use crate::display::{Area, Item, Outline};
use crate::flow::visible;
use crate::fonts::TextLine;

/// Width in twips of the thin lines and small gaps that do not grow with the
/// border.
const THIN: f32 = 15.0;
/// The same for the thicker line around a large gap.
const MEDIUM: f32 = 30.0;
/// Length of the unit of dashes.
const DASH: f32 = 10.0;

/// Colour of a line compared with that of its border.
#[derive(Clone, Copy)]
enum Shade {
    Plain,
    /// Lightness after adding one of three amounts, for light, medium and dark
    /// colours.
    Shifted([f32; 3]),
    Half,
}

const LIGHT: Shade = Shade::Shifted([3.0, 40.0, 83.0]);
const MIDDLE: Shade = Shade::Shifted([-42.0, 0.0, 42.0]);
const DARK: Shade = Shade::Shifted([-85.0, -43.0, -1.0]);

impl Shade {
    fn of(self, color: Rgb) -> Rgb {
        color.map_hsl(|[hue, saturation, light]| {
            let light = match self {
                Self::Plain => light,
                Self::Half => light / 2.0,
                Self::Shifted([bright, medium, dark]) => {
                    let shift = match light {
                        0.5.. => bright,
                        0.25.. => medium,
                        _ => dark,
                    };
                    light + shift / 255.0
                }
            };
            [hue, saturation, light]
        })
    }
}

/// The lines of a border from the top or left, each with the gap before it.
fn lines(style: BorderStyle, width: f32) -> Vec<(f32, f32, Shade)> {
    use BorderGap::*;
    let plain = |parts: &[(f32, f32)]| {
        let line = |(gap, line): &(f32, f32)| (*gap, line.max(1.0), Shade::Plain);
        parts.iter().map(line).collect()
    };
    let (third, quarter, fifth, sixth) = (width / 3.0, width / 4.0, width / 5.0, width / 6.0);
    // Thick line, gap, thin line.
    let pair = |gap| match gap {
        Small => (width - 2.0 * THIN, THIN, THIN),
        Medium => (width / 2.0, quarter, quarter),
        Large => (MEDIUM, width - MEDIUM - THIN, THIN),
    };
    match style {
        BorderStyle::Double => plain(&[(0.0, third), (third, third)]),
        BorderStyle::Triple => plain(&[(0.0, fifth), (fifth, fifth), (fifth, fifth)]),
        BorderStyle::ThickThin(gap) => {
            let (thick, gap, thin) = pair(gap);
            plain(&[(0.0, thick), (gap, thin)])
        }
        BorderStyle::ThinThick(gap) => {
            let (thick, gap, thin) = pair(gap);
            plain(&[(0.0, thin), (gap, thick)])
        }
        BorderStyle::ThinThickThin(gap) => {
            let (thin, gap, thick) = match gap {
                Small => (THIN, THIN, width - 4.0 * THIN),
                Medium => (sixth, sixth, third),
                Large => (THIN, (width - 2.0 * THIN - MEDIUM) / 2.0, MEDIUM),
            };
            plain(&[(0.0, thin), (gap, thick), (gap, thin)])
        }
        BorderStyle::Embossed | BorderStyle::Engraved => {
            let (first, last) = match style {
                BorderStyle::Embossed => (LIGHT, DARK),
                _ => (DARK, LIGHT),
            };
            vec![
                (0.0, quarter, first),
                (0.0, width / 2.0, MIDDLE),
                (0.0, quarter, last),
            ]
        }
        BorderStyle::Outset | BorderStyle::Inset => {
            let line = (width - THIN) / 2.0;
            match style {
                BorderStyle::Outset => {
                    vec![(0.0, THIN, Shade::Half), (line, line, Shade::Plain)]
                }
                _ => vec![(0.0, line, Shade::Plain), (line, THIN, Shade::Half)],
            }
        }
        _ => plain(&[(0.0, width)]),
    }
}

/// Draws the borders inside the edges of a box: left, top, right and bottom.
/// The first line of an uneven pair is outside, and equal borders meet line by
/// line in the corners.
pub(crate) fn box_items(edges: [i32; 4], sides: [Option<Border>; 4]) -> Vec<Item> {
    let [left, top, right, bottom] = edges;
    let mut out = Vec::new();
    for (i, border) in sides.iter().enumerate() {
        let Some(border) = visible(*border) else {
            continue;
        };
        let width = border.width.0;
        let lines = lines(border.style, width as f32);
        if lines.len() == 1 {
            let (x, y, width, height) = match i {
                0 => (left, top, width, bottom - top),
                1 => (left, top, right - left, width),
                2 => (right - width, top, width, bottom - top),
                _ => (left, bottom - width, right - left, width),
            };
            out.extend(border_items(x, y, width, height, border));
            continue;
        }
        let mut at = 0.0;
        for (gap, thickness, shade) in lines {
            at += gap;
            let inset = |side: usize| match visible(sides[side]) {
                Some(other) if (other.style, other.width) == (border.style, border.width) => at,
                _ => 0.0,
            };
            // The line from its start to its end along the side.
            let across = i % 2;
            let from = edges[1 - across] as f32 + inset(1 - across);
            let to = edges[3 - across] as f32 - inset(3 - across);
            let near = match i {
                0 | 1 => edges[i] as f32 + at,
                _ => edges[i] as f32 - at - thickness,
            };
            let area = match across {
                0 => Area {
                    x: near,
                    y: from,
                    width: thickness,
                    height: to - from,
                },
                _ => Area {
                    x: from,
                    y: near,
                    width: to - from,
                    height: thickness,
                },
            };
            out.push(Item::Rect(area, shade.of(border.color)));
            at += thickness;
        }
    }
    out
}

/// Draws a border that fills the given area, with the first line at the top or
/// left.
pub(crate) fn border_items(x: i32, y: i32, width: i32, height: i32, border: Border) -> Vec<Item> {
    let is_vertical = width == border.width.0 && height > width;
    let area = |across: f32, thickness: f32| {
        let (x, y, width, height) = (x as f32, y as f32, width as f32, height as f32);
        match is_vertical {
            true => Area {
                x: x + across,
                y,
                width: thickness,
                height,
            },
            false => Area {
                x,
                y: y + across,
                width,
                height: thickness,
            },
        }
    };
    let across = if is_vertical { width } else { height } as f32;
    let dash: &'static [f32] = match border.style {
        BorderStyle::Dotted => &[1.0, 2.0],
        BorderStyle::Dashed => &[16.0, 5.0],
        BorderStyle::FineDashed => &[6.0, 2.0],
        BorderStyle::DotDash => &[16.0, 5.0, 5.0, 5.0],
        BorderStyle::DotDotDash => &[16.0, 5.0, 5.0, 5.0, 5.0, 5.0],
        BorderStyle::Wave => {
            let stroke = Stroke::solid(border.color, across / 3.0);
            return vec![wave(area(0.0, across), is_vertical, stroke)];
        }
        BorderStyle::DoubleWave => {
            let (half, stroke) = (across / 2.0, Stroke::solid(border.color, across / 6.0));
            let line = |at| wave(area(at, half), is_vertical, stroke);
            return vec![line(0.0), line(half)];
        }
        _ => {
            let mut at = 0.0;
            let lines = lines(border.style, across).into_iter();
            return lines
                .map(|(gap, thickness, shade)| {
                    let item = Item::Rect(area(at + gap, thickness), shade.of(border.color));
                    at += gap + thickness;
                    item
                })
                .collect();
        }
    };
    let path = match is_vertical {
        true => [PathCommand::Move([0.5, 0.0]), PathCommand::Line([0.5, 1.0])],
        false => [PathCommand::Move([0.0, 0.5]), PathCommand::Line([1.0, 0.5])],
    };
    let stroke = Stroke {
        dash: dash.into(),
        dash_unit: Some(DASH),
        ..Stroke::solid(border.color, across)
    };
    vec![stroked(area(0.0, across), &path, stroke)]
}

pub(crate) fn stroked(area: Area, path: &[PathCommand], stroke: Stroke) -> Item {
    let outline = Outline {
        path: path.into(),
        fill: None,
        stroke: Some(stroke),
    };
    Item::Path(area, Box::new(outline))
}

/// Draws a wavy line that fills an area.
pub(crate) fn wave(area: Area, is_vertical: bool, stroke: Stroke) -> Item {
    /// Most half waves in one line.
    const MAX_WAVES: f32 = 5000.0;
    let (length, height) = match is_vertical {
        true => (area.height, area.width),
        false => (area.width, area.height),
    };
    let count = (length / height.max(1.0)).round().clamp(1.0, MAX_WAVES);
    let at = |along: f32, across: f32| match is_vertical {
        true => [across, along / count],
        false => [along / count, across],
    };
    let mut path = vec![PathCommand::Move(at(0.0, 0.5))];
    // The middle of a curve is at three quarters of its control points.
    let reach = (0.5 - stroke.width / height.max(1.0) / 2.0).max(0.0) / 0.75;
    for i in 0..count as usize {
        let (from, side) = (i as f32, if i % 2 == 0 { -reach } else { reach });
        path.push(PathCommand::Curve(
            at(from + 0.35, 0.5 + side),
            at(from + 0.65, 0.5 + side),
            at(from + 1.0, 0.5),
        ));
    }
    stroked(area, &path, stroke)
}

/// Draws a line below text that is `width` wide and has its baseline at `y`.
/// The font decides where a single line goes.
pub(crate) fn underline_items(
    underline: Underline,
    line: TextLine,
    [x, y]: [f32; 2],
    width: f32,
    color: Rgb,
) -> Vec<Item> {
    let single = line.width;
    let area = |top: f32, height: f32| Area {
        x,
        y: y + top,
        width,
        height,
    };
    let (thickness, top) = match underline.heavy {
        true => (2.0 * single, line.top - single / 2.0),
        false => (single, line.top),
    };
    let dash: &'static [f32] = match underline.pattern {
        UnderlinePattern::Single => return vec![Item::Rect(area(top, thickness), color)],
        UnderlinePattern::Double => {
            let thin = 2.0 * single / 3.0;
            let top = line.top - single / 2.0;
            return [top, top + 3.0 * thin]
                .map(|top| Item::Rect(area(top, thin), color))
                .into();
        }
        UnderlinePattern::Wave => {
            let height = 3.0 * thickness;
            let area = area(line.top + single - height / 2.0, height);
            return vec![wave(area, false, Stroke::solid(color, thickness / 2.0))];
        }
        UnderlinePattern::DoubleWave => {
            let height = 2.0 * single;
            let line = |top| wave(area(top, height), false, Stroke::solid(color, single / 2.0));
            return vec![line(top - height / 2.0), line(top + height / 2.0)];
        }
        UnderlinePattern::Dotted => &[1.0, 1.0],
        UnderlinePattern::Dashed => &[4.0, 2.0],
        UnderlinePattern::LongDashed => &[8.0, 2.0],
        UnderlinePattern::DotDash => &[4.0, 2.0, 1.0, 2.0],
        UnderlinePattern::DotDotDash => &[4.0, 2.0, 1.0, 2.0, 1.0, 2.0],
    };
    let stroke = Stroke {
        dash: dash.into(),
        ..Stroke::solid(color, thickness)
    };
    let path = [PathCommand::Move([0.0, 0.5]), PathCommand::Line([1.0, 0.5])];
    vec![stroked(area(top, thickness), &path, stroke)]
}
