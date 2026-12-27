//! Small pictures that show how the value of a cell compares with others.
//!
//! Which picture stands for what is part of the file format. How they look is
//! not, so that these are only alike in form and colour to those of other
//! programs.

use foliarch_core::drawing::{PathCommand, Stroke};
use foliarch_core::sheet::{Icon, Tone};
use foliarch_core::word::Rgb;

use crate::chart::{arc, disc};
use crate::display::{Area, Item, Outline};

const WHITE: Rgb = Rgb(255, 255, 255);
const DARK: Rgb = Rgb(0x3A, 0x3A, 0x38);
const BLUE: [Rgb; 2] = [Rgb(0xC1, 0xDE, 0xF5), Rgb(0x00, 0x63, 0xB1)];
/// Width of outlines as a share of the picture.
const LINE: f32 = 1.0 / 16.0;

/// Colour of the interior and of the outline.
fn colors(tone: Tone) -> [Rgb; 2] {
    match tone {
        Tone::Green => [Rgb(0xA1, 0xDD, 0xAA), Rgb(0x30, 0x90, 0x48)],
        Tone::Yellow => [Rgb(0xF8, 0xDB, 0x8F), Rgb(0xED, 0x87, 0x33)],
        Tone::Red => [Rgb(0xED, 0x3D, 0x3B), Rgb(0xD4, 0x23, 0x14)],
        Tone::Pink => [Rgb(0xFF, 0x91, 0x98), Rgb(0xD4, 0x23, 0x14)],
        Tone::LightGray => [Rgb(0xC8, 0xC6, 0xC4), Rgb(0x79, 0x77, 0x74)],
        Tone::Gray => [Rgb(0x79, 0x77, 0x74), DARK],
        Tone::Black => [DARK, Rgb(0, 0, 0)],
    }
}

fn polygon(points: &[[f32; 2]]) -> Vec<PathCommand> {
    let mut points = points.iter();
    let start = points.next().map(|point| PathCommand::Move(*point));
    let mut out: Vec<_> = start.into_iter().collect();
    out.extend(points.map(|point| PathCommand::Line(*point)));
    out.push(PathCommand::Close);
    out
}

fn square([x, y]: [f32; 2], [width, height]: [f32; 2]) -> Vec<PathCommand> {
    let (right, bottom) = (x + width, y + height);
    polygon(&[[x, y], [right, y], [right, bottom], [x, bottom]])
}

/// Draws a picture into a square area.
pub(super) fn draw(icon: Icon, area: Area) -> Vec<Item> {
    let mut out = Vec::new();
    let mut add = |path: Vec<PathCommand>, fill: Option<Rgb>, line: Option<Rgb>, width: f32| {
        let stroke = line.map(|color| Stroke::solid(color, area.width * width));
        let outline = Outline {
            path: path.into(),
            fill: fill.map(Into::into),
            stroke,
        };
        out.push(Item::Path(area, Box::new(outline)));
    };
    let mut plain = |path: Vec<PathCommand>, tone: Tone| {
        let [fill, line] = colors(tone);
        add(path, Some(fill), Some(line), LINE);
    };
    let middle = [0.5, 0.5];
    match icon {
        Icon::Arrow(turn, tone) => {
            let (sin, cos) = f32::from(turn).to_radians().sin_cos();
            let up = [
                [0.5, 0.06],
                [0.92, 0.5],
                [0.7, 0.5],
                [0.7, 0.92],
                [0.3, 0.92],
                [0.3, 0.5],
                [0.08, 0.5],
            ];
            let points = up.map(|[x, y]| {
                let (x, y) = (x - 0.5, y - 0.5);
                [0.5 + x * cos - y * sin, 0.5 + x * sin + y * cos]
            });
            plain(polygon(&points), tone);
        }
        Icon::Flag(tone) => {
            plain(square([0.2, 0.12], [0.7, 0.45]), tone);
            add(square([0.1, 0.06], [0.1, 0.9]), Some(DARK), None, LINE);
        }
        Icon::Disc(tone) => plain(disc(middle, 0.44), tone),
        Icon::TrafficLight(tone) => {
            add(square([0.0, 0.0], [1.0, 1.0]), Some(DARK), None, LINE);
            let color = match tone {
                Tone::Green => Rgb(0x18, 0xAB, 0x50),
                Tone::Yellow => Rgb(0xFB, 0x98, 0x3B),
                tone => colors(tone)[0],
            };
            add(disc(middle, 0.38), Some(color), Some(WHITE), LINE);
        }
        Icon::Triangle(tone) => plain(polygon(&[[0.5, 0.08], [0.94, 0.92], [0.06, 0.92]]), tone),
        Icon::Diamond(tone) => {
            let points = [[0.5, 0.05], [0.95, 0.5], [0.5, 0.95], [0.05, 0.5]];
            plain(
                polygon(&points),
                if tone == Tone::Red { Tone::Pink } else { tone },
            );
        }
        Icon::Increase => plain(
            polygon(&[[0.5, 0.25], [0.95, 0.7], [0.05, 0.7]]),
            Tone::Green,
        ),
        Icon::NoChange => plain(square([0.06, 0.4], [0.88, 0.2]), Tone::Yellow),
        Icon::Decrease => plain(
            polygon(&[[0.5, 0.75], [0.95, 0.3], [0.05, 0.3]]),
            Tone::Pink,
        ),
        Icon::Check | Icon::Cross | Icon::Exclamation => {
            let (tone, lines): (_, &[[[f32; 2]; 3]]) = match icon {
                Icon::Check => (Tone::Green, &[[[0.27, 0.52], [0.43, 0.68], [0.75, 0.33]]]),
                Icon::Cross => (
                    Tone::Pink,
                    &[
                        [[0.3, 0.3], [0.5, 0.5], [0.7, 0.7]],
                        [[0.7, 0.3], [0.5, 0.5], [0.3, 0.7]],
                    ],
                ),
                _ => (
                    Tone::Yellow,
                    &[
                        [[0.5, 0.2], [0.5, 0.4], [0.5, 0.6]],
                        [[0.5, 0.7], [0.5, 0.75], [0.5, 0.8]],
                    ],
                ),
            };
            plain(disc(middle, 0.44), tone);
            for [from, bend, to] in lines {
                let path = vec![
                    PathCommand::Move(*from),
                    PathCommand::Line(*bend),
                    PathCommand::Line(*to),
                ];
                add(path, None, Some(WHITE), 0.12);
            }
        }
        Icon::Star(quarters) => {
            let point = |i: usize| {
                let radius = if i.is_multiple_of(2) { 0.48 } else { 0.2 };
                let (sin, cos) = (i as f32 * 36.0).to_radians().sin_cos();
                [0.5 + radius * sin, 0.53 - radius * cos]
            };
            let whole: Vec<_> = (0..10).map(point).collect();
            let [filled, line] = colors(Tone::Yellow);
            let empty = colors(Tone::LightGray)[0];
            add(polygon(&whole), Some(empty), Some(DARK), LINE);
            if quarters >= 4 {
                add(polygon(&whole), Some(filled), Some(line), LINE);
            } else if quarters > 0 {
                // The left half, from the lower tip up.
                let half: Vec<_> = (5..=10).map(|i| point(i % 10)).collect();
                add(polygon(&half), Some(filled), None, LINE);
            }
        }
        Icon::Pie(quarters) => {
            let gray = colors(Tone::Gray)[0];
            add(disc(middle, 0.44), Some(WHITE), None, LINE);
            if quarters >= 4 {
                add(disc(middle, 0.44), Some(gray), None, LINE);
            } else if quarters > 0 {
                let mut path = vec![PathCommand::Move(middle), PathCommand::Line([0.5, 0.06])];
                path.extend(arc(middle, 0.44, 0.0, f64::from(quarters) * 90.0));
                path.push(PathCommand::Close);
                add(path, Some(gray), None, LINE);
            }
            add(disc(middle, 0.44), None, Some(DARK), LINE);
        }
        Icon::Bars(quarters) => {
            for i in 0..4 {
                let height = 0.25 + f32::from(i) * 0.21;
                let path = square([0.06 + f32::from(i) * 0.24, 0.94 - height], [0.16, height]);
                let [fill, line] = match i < quarters {
                    true => BLUE,
                    false => [WHITE, DARK],
                };
                add(path, Some(fill), Some(line), LINE);
            }
        }
        Icon::Boxes(quarters) => {
            // From the bottom left over the bottom right to the top.
            let places = [[0.08, 0.55], [0.55, 0.55], [0.08, 0.08], [0.55, 0.08]];
            for (i, place) in places.into_iter().enumerate() {
                let [fill, line] = match i < usize::from(quarters) {
                    true => BLUE,
                    false => [colors(Tone::LightGray)[0], DARK],
                };
                add(square(place, [0.37, 0.37]), Some(fill), Some(line), LINE);
            }
        }
    }
    out
}
