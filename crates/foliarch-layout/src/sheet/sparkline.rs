//! Small charts in cells.

use foliarch_core::drawing::{PathCommand, Stroke};
use foliarch_core::sheet::Sparkline;

use crate::display::{Area, Item};

use super::stroked;

/// Room around the chart. The file does not say how much there is.
const MARGIN: f32 = 45.0;
/// Part of its place that a bar fills, as in LibreOffice.
const BAR: f32 = 0.7;
/// Least height of a bar.
const LEAST: f32 = 10.0;
/// Width of the line at 0.
const AXIS: f32 = 5.0;
/// Size of marks as a multiple of the width of the line, and at least.
const MARK: (f32, f32) = (3.0, 50.0);

/// Draws a chart into the box of its cell.
pub(super) fn draw(chart: &Sparkline, cell: Area) -> Vec<Item> {
    let mut out = Vec::new();
    let area = Area {
        x: cell.x + MARGIN,
        y: cell.y + MARGIN,
        width: cell.width - 2.0 * MARGIN,
        height: cell.height - 2.0 * MARGIN,
    };
    if area.width <= 0.0 || area.height <= 0.0 || chart.places < 1.0 {
        return out;
    }
    let [low, high] = chart.range;
    // Equal values are in the middle of a line, and make bars as high as the
    // cell.
    let same = if chart.is_bars { 1.0 } else { 0.5 };
    let height = |value: f64| {
        let part = match high > low {
            // Halves, because the difference can be too large for a number.
            true => (value / 2.0 - low / 2.0) / (high / 2.0 - low / 2.0),
            false => same,
        };
        area.y + area.height * (1.0 - part.clamp(0.0, 1.0) as f32)
    };
    let bottom = area.y + area.height;
    let zero = match high > low {
        true => height(0.0),
        false if low < 0.0 => area.y,
        false => bottom,
    };
    if let Some(color) = chart.axis.filter(|_| low <= 0.0 && high >= 0.0) {
        let line = Area {
            y: zero,
            height: 0.0,
            ..area
        };
        let path = [PathCommand::Move([0.0; 2]), PathCommand::Line([1.0, 0.0])];
        out.push(stroked(line, &path, Stroke::solid(color, AXIS)));
    }

    if chart.is_bars {
        let slot = area.width / chart.places as f32;
        for point in chart.points.iter().flatten() {
            let Some(color) = point.color.filter(|_| point.value != 0.0) else {
                continue;
            };
            let end = match (high > low, low < 0.0) {
                (false, true) => bottom,
                _ => height(point.value),
            };
            // The lowest value would not show otherwise.
            let size = (zero - end).abs().max(LEAST);
            let is_up = point.value > 0.0;
            let own = Area {
                x: area.x + slot * (point.place as f32 + (1.0 - BAR) / 2.0),
                y: if is_up { zero - size } else { zero },
                width: slot * BAR,
                height: size,
            };
            out.push(Item::Rect(own, color));
        }
        return out;
    }

    let last = chart.places - 1.0;
    let place = |place: f64| {
        let part = if last > 0.0 { place / last } else { 0.5 };
        area.x + area.width * part as f32
    };
    let mut path = Vec::new();
    let mut marks = Vec::new();
    let mut open = false;
    let mark = (chart.width * MARK.0).max(MARK.1);
    for point in &chart.points {
        let Some(point) = point else {
            open = false;
            continue;
        };
        let at = [place(point.place), height(point.value)];
        path.push(match open {
            true => PathCommand::Line(at),
            false => PathCommand::Move(at),
        });
        open = true;
        marks.extend(point.color.map(|color| {
            let own = Area {
                x: at[0] - mark / 2.0,
                y: at[1] - mark / 2.0,
                width: mark,
                height: mark,
            };
            Item::Rect(own, color)
        }));
    }
    let whole = Area {
        x: 0.0,
        y: 0.0,
        width: 1.0,
        height: 1.0,
    };
    let stroke = Stroke::solid(chart.color, chart.width);
    if path.iter().any(|part| matches!(part, PathCommand::Line(_))) {
        out.push(stroked(whole, &path, stroke));
    }
    out.extend(marks);
    out
}
