//! Emphasis marks above or below each character.
//!
//! Sizes and distances follow `EmphasisMark` and
//! `OutputDevice::ImplDrawEmphasisMarks` in LibreOffice's
//! `vcl/source/font/EmphasisMark.cxx` and `vcl/source/outdev/font.cxx`
//! (MPL-2.0).

use foliarch_core::drawing::PathCommand::{Close, Curve, Move};
use foliarch_core::drawing::Stroke;
use foliarch_core::word::{Emphasis, Rgb};

use crate::chart::disc;
use crate::display::{Area, GlyphRun, Item, Outline};

/// Least distance from the text: two pixels of LibreOffice's 600 per inch
/// and one more.
const GAP: f32 = 7.2;

/// Marks of one style of text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Marks {
    kind: Emphasis,
    /// Room for them in a line.
    pub height: f32,
    /// Top of the marks below the baseline.
    top: f32,
    /// Width and height of a mark.
    size: f32,
}

impl Marks {
    /// Marks for text of this ascent and height.
    pub fn new(kind: Emphasis, ascent: f32, height: f32) -> Option<Self> {
        let room = height / 4.0;
        let (size, center) = match kind {
            Emphasis::None => return None,
            Emphasis::Dot | Emphasis::DotBelow => (0.55 * room, room / 8.0),
            Emphasis::Comma | Emphasis::Circle => (0.8 * room, 0.0),
        };
        let gap = if room - size >= 2.0 * GAP { GAP } else { 0.0 };
        Some(Self {
            kind,
            height: room,
            top: match kind {
                Emphasis::DotBelow => height - ascent + center + gap,
                _ => -(ascent + center + gap + size),
            },
            size,
        })
    }

    /// Whether they are above the text.
    pub fn is_above(&self) -> bool {
        self.kind != Emphasis::DotBelow
    }

    /// Draws a mark for each visible character of a run.
    pub fn draw(&self, run: &GlyphRun, color: Rgb, out: &mut Vec<Item>) {
        let mut x = run.x;
        for glyph in &run.glyphs {
            let width = glyph.advance * run.size;
            let is_blank = run.text[glyph.text.clone()].trim().is_empty();
            // Accents that join a letter have no width.
            if !is_blank && width > 0.0 {
                let area = Area {
                    x: x + (width - self.size) / 2.0,
                    y: run.y + self.top,
                    width: self.size,
                    height: self.size,
                };
                out.push(Item::Path(area, Box::new(self.outline(color))));
            }
            x += width;
        }
    }

    fn outline(&self, color: Rgb) -> Outline {
        /// Line of a circle compared with its width.
        const RING: f32 = 0.15;
        let center = [0.5; 2];
        let (path, stroke) = match self.kind {
            Emphasis::Circle => {
                let line = Stroke::solid(color, RING * self.size);
                (disc(center, (1.0 - RING) / 2.0), Some(line))
            }
            Emphasis::Comma => {
                let drop = vec![
                    Move([0.0, 0.0]),
                    Curve([0.4, 0.08], [1.0, 0.5], [1.0, 0.8]),
                    Curve([1.0, 0.93], [0.93, 1.0], [0.82, 1.0]),
                    Curve([0.65, 1.0], [0.65, 0.6], [0.0, 0.0]),
                    Close,
                ];
                (drop, None)
            }
            _ => (disc(center, 0.5), None),
        };
        Outline {
            path: path.into(),
            fill: stroke.is_none().then(|| color.into()),
            stroke,
        }
    }
}
