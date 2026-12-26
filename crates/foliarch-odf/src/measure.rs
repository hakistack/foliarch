//! Dimension lines, which show the distance between two points.
//!
//! Everything here has the first point as its origin and the line along the x
//! axis, as `SdrMeasurePrimitive2D` in LibreOffice does.

use foliarch_core::Twips;
use foliarch_core::drawing::TextBox;
use foliarch_core::word::{Alignment, Block, CellAlign, Inline, Paragraph, TextDirection};

use crate::graphic::Look;
use crate::xml::points;

/// Room for the text on each side of its place.
const ROOM: f64 = 16_384.0;
/// Part of a line of text that is empty above digits, and also below them.
const EMPTY: f64 = 0.185;
/// Twips in a point.
const POINT: f64 = 20.0;

/// Where something is on an axis: before a place, around it or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Before,
    Around,
    After,
}

impl Side {
    fn opposite(self) -> Self {
        match self {
            Self::Before => Self::After,
            Self::Around => Self::Around,
            Self::After => Self::Before,
        }
    }
}

/// A line of the drawing, and whether it has the marks of the start and the end.
pub(crate) type Part = ([[f64; 2]; 2], [bool; 2]);

/// The parts of a dimension line.
pub(crate) struct Measure {
    pub parts: Vec<Part>,
    /// The point beside or around which the text is.
    at: [f64; 2],
    sides: [Side; 2],
    is_across: bool,
    is_turned: bool,
    /// Whether the place of the lines depends on the width of the text, which
    /// is only known about here.
    pub is_rough: bool,
}

/// Lays out a dimension line of this length and angle. `marks` has width and
/// length of the marks at the ends, and `text` the text with its padding.
pub(crate) fn measure(
    look: &Look,
    length: f64,
    angle: f64,
    line_width: f64,
    marks: [[f64; 2]; 2],
    text: Option<&TextBox>,
) -> Measure {
    let size = |name, usual: f64| look.get(name).and_then(points).unwrap_or(usual) * POINT;
    let distance = size("draw:line-distance", 22.7);
    let overhang = size("draw:guide-overhang", 5.7);
    let gap = size("draw:guide-distance", 2.8);
    let guides = ["draw:start-guide", "draw:end-guide"].map(|name| size(name, 0.0));
    let is_below = look.get("draw:placing") == Some("below");
    let is_across = look.get("draw:parallel") == Some("true");

    let mut turn = angle;
    if is_across {
        turn -= 90.0;
        if turn < -180.0 {
            turn += 360.0;
        }
    }
    // Text never stands on its head.
    let is_turned = !(-135.0..=45.0).contains(&turn);

    let [along, high] = text.map_or([0.0; 2], extent);
    let wide = if is_across { high } else { along };
    let [[start_width, start], [end_width, end]] = marks;
    let widths = start_width + end_width;
    let outside = (start + end + widths) / 2.0;
    let mut marks_outside = start + end + widths / 2.0 > length;
    let is_split = look.get("draw:measure-vertical-align") == Some("center");
    let across = match look.get("draw:measure-align") {
        Some("left-outside") => Side::Before,
        Some("right-outside") => Side::After,
        Some("inside") => Side::Around,
        _ => {
            let need = match is_split {
                true => start + end + widths / 2.0,
                false => start + end + widths / 8.0,
            };
            marks_outside |= wide + need > length;
            match wide > length {
                true => Side::Before,
                false => Side::Around,
            }
        }
    };
    marks_outside |= across != Side::Around;
    let mut down = match look.get("draw:measure-vertical-align") {
        Some("center") => Side::Around,
        Some("below") => Side::After,
        _ => Side::Before,
    };
    if is_below || is_turned && !is_across {
        down = down.opposite();
    }

    let sign = if is_below { 1.0 } else { -1.0 };
    let y = sign * distance;
    let mut parts: Vec<Part> = Vec::new();
    let mut line = |from: f64, to: f64, marks| parts.push(([[from, y], [to, y]], marks));
    if marks_outside {
        let side = |own: Side, mark: f64| match across == own && !is_split {
            true => mark + wide,
            false => outside,
        };
        line(-side(Side::Before, start), 0.0, [false, true]);
        line(length, length + side(Side::After, end), [true, false]);
        if !is_split || across != Side::Around {
            line(0.0, length, [false; 2]);
        }
    } else if is_split {
        let half = ((length - wide - (start + end) / 4.0) / 2.0).max(0.0);
        line(0.0, half, [true, false]);
        line(length - half, length, [false, true]);
    } else {
        line(0.0, length, [true; 2]);
    }
    for (x, guide) in [0.0, length].into_iter().zip(guides) {
        let ends = [[x, sign * (gap - guide)], [x, sign * (distance + overhang)]];
        parts.push((ends, [false; 2]));
    }

    let pads = text.map_or([0.0; 4], |text| text.insets.map(|side| f64::from(side.0)));
    let beside = |mark: f64| {
        let more = if is_split { outside - mark } else { 0.0 };
        mark + outside * 0.18 + line_width / 2.0 + more
    };
    let above = outside * 0.1 + line_width / 2.0;
    let x = match across {
        Side::Before => -beside(start) - pads[2],
        Side::Around => (length + pads[0] - pads[2]) / 2.0,
        Side::After => length + beside(end) + pads[0],
    };
    // What counts are the digits, not the room above and below them.
    let empty = if is_across { 0.0 } else { high * EMPTY };
    let y = match down {
        Side::Before => y - above - pads[3] + empty,
        Side::Around => y + (pads[1] - pads[3]) / 2.0,
        Side::After => y + above + pads[1] - empty,
    };
    Measure {
        parts,
        at: [x, y],
        sides: [across, down],
        is_across,
        is_turned,
        is_rough: text.is_some() && (marks_outside || is_split),
    }
}

impl Measure {
    /// Moves a text to its place in a shape with this left and top edge and
    /// this size.
    pub fn place(&self, text: &mut TextBox, [left, top]: [f64; 2], size: [f64; 2]) {
        let span = |at: f64, side| match side {
            Side::Before => [at - 2.0 * ROOM, at],
            Side::Around => [at - ROOM, at + ROOM],
            Side::After => [at, at + 2.0 * ROOM],
        };
        let [across, down] = self.sides;
        let [x, y] = [span(self.at[0], across), span(self.at[1], down)];
        let share = |v: f64, start: f64, size: f64| ((v - start) / size) as f32;
        text.area = [
            share(x[0], left, size[0]),
            share(y[0], top, size[1]),
            share(x[1], left, size[0]),
            share(y[1], top, size[1]),
        ];
        text.insets = [Twips::ZERO; 4];
        text.place = None;
        // Along the lines of the text, and from one line to the next.
        let (along, next) = match (self.is_across, self.is_turned) {
            (false, false) => (across, down),
            (false, true) => (across.opposite(), down.opposite()),
            // Lines go up, and the next one is to the right.
            (true, false) => (down.opposite(), across),
            (true, true) => (down, across.opposite()),
        };
        text.direction = match (self.is_across, self.is_turned) {
            (false, _) => TextDirection::Horizontal,
            (true, false) => TextDirection::Up,
            (true, true) => TextDirection::Down,
        };
        let is_head_down = !self.is_across && self.is_turned;
        text.rotation = if is_head_down { 180.0 } else { 0.0 };
        text.align = match next {
            // The box ends where the text does.
            Side::Before => CellAlign::Bottom,
            Side::Around => CellAlign::Center,
            Side::After => CellAlign::Top,
        };
        let alignment = match along {
            Side::Before => Alignment::End,
            Side::Around => Alignment::Center,
            Side::After => Alignment::Start,
        };
        let mut blocks = text.blocks.to_vec();
        for block in &mut blocks {
            if let Block::Paragraph(own) = block {
                own.props.alignment = Some(alignment);
            }
        }
        text.blocks = blocks.into();
    }
}

/// About how wide and high a text is, going by the usual widths of letters.
fn extent(text: &TextBox) -> [f64; 2] {
    let line = |own: &Paragraph| {
        let widths = own.runs.iter().map(|run| {
            let size = f64::from(run.props.size.unwrap_or_default().0);
            let letters = run.content.iter().map(|part| match part {
                Inline::Text(text) => text.chars().map(letter).sum(),
                _ => 0.0,
            });
            size * letters.sum::<f64>()
        });
        let size = f64::from(own.mark.size.unwrap_or_default().0);
        [widths.sum(), size * 1.15]
    };
    text.blocks.iter().fold([0.0; 2], |[wide, high], block| {
        let Block::Paragraph(own) = block else {
            return [wide, high];
        };
        let [width, height] = line(own);
        [f64::max(wide, width), high + height]
    })
}

/// About how wide a letter is, in proportion to its size.
fn letter(c: char) -> f64 {
    match c {
        ' ' | '.' | ',' | ':' | ';' | '/' | '!' | '\'' | '|' | 'i' | 'j' | 'l' | 't' | 'f' => 0.28,
        '-' | '(' | ')' | '"' | 'r' => 0.35,
        'm' | 'w' | 'M' | 'W' | '%' => 0.85,
        _ if c.is_uppercase() => 0.68,
        _ => 0.556,
    }
}
