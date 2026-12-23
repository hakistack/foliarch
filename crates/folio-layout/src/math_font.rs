//! What a font says about setting formulas: the OpenType `MATH` table.
//!
//! All distances are fractions of the font size; vertical ones count upwards.

use std::sync::Arc;

use read_fonts::TableProvider;
use read_fonts::tables::math::{
    GlyphAssembly, Math, MathConstant, MathKernCorner, PartFlags, StretchAxis,
};
use read_fonts::types::{GlyphId, GlyphId16};

use crate::fonts::{Face, FontId};

/// Most copies of the parts that lengthen a sign.
const MAX_REPEATS: f32 = 200.0;

/// Constants for fonts without usable ones, in the order of [`MathConstant`].
/// They are those of Latin Modern Math, with the script sizes of Cambria Math.
const DEFAULTS: [f32; 56] = [
    0.73, 0.6, 1.3, 1.3, // Script sizes, smallest tall bracket and operator.
    0.154, 0.25, 0.45, 0.664, // Leading, axis, accents.
    0.247, 0.344, 0.2, 0.363, 0.289, 0.108, 0.25, 0.16, 0.344, 0.056, // Scripts.
    0.2, 0.111, 0.167, 0.6, // Limits.
    0.444, 0.677, 0.345, 0.686, 0.12, 0.28, // Stacks.
    0.111, 0.6, 0.2, 0.167, // Stacks with a stretched sign.
    0.394, 0.677, 0.345, 0.686, 0.04, 0.12, 0.04, 0.04, 0.12, 0.35, 0.096, // Fractions.
    0.12, 0.04, 0.04, 0.12, 0.04, 0.04, // Bars.
    0.05, 0.148, 0.04, 0.04, 0.278, -0.556, 0.6, // Radicals.
];

/// Brackets with their pieces from bottom to top, and which one is the corner.
const BRACKETS: [(char, [char; 2], usize); 4] = [
    ('\u{2308}', ['\u{23A2}', '\u{23A1}'], 1),
    ('\u{2309}', ['\u{23A5}', '\u{23A4}'], 1),
    ('\u{230A}', ['\u{23A3}', '\u{23A2}'], 0),
    ('\u{230B}', ['\u{23A6}', '\u{23A5}'], 0),
];

/// The visible part of a glyph, from its origin.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ink {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Ink {
    fn height(&self) -> f32 {
        self.top - self.bottom
    }

    fn width(&self) -> f32 {
        self.right - self.left
    }

    /// Size along the direction in which a sign grows.
    fn length(&self, axis: StretchAxis) -> f32 {
        match axis {
            StretchAxis::Vertical => self.height(),
            StretchAxis::Horizontal => self.width(),
        }
    }
}

/// A sign in the size that its content needs.
#[derive(Clone, Debug)]
pub(crate) struct Sign {
    /// Glyphs with their origins.
    pub parts: Vec<(u32, [f32; 2])>,
    pub ink: Ink,
    pub advance: f32,
    /// Enlargement for a font that has no better glyph; the other fields
    /// include it.
    pub scale: [f32; 2],
}

/// How a sign may grow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Growth {
    /// To the nearest size that the font has.
    Sizes,
    /// To any size.
    Any,
}

/// A piece of a sign that is put together from several glyphs.
struct Part {
    id: u32,
    start: f32,
    end: f32,
    length: f32,
    repeats: bool,
}

/// The font and constants of an equation.
#[derive(Clone)]
pub(crate) struct MathFont {
    pub id: FontId,
    pub face: Arc<Face>,
    /// Name to find other styles of the font.
    pub family: String,
    constants: [f32; 56],
}

impl MathFont {
    pub fn new(id: FontId, face: Arc<Face>, family: String) -> Self {
        let mut constants = face.math_constants().unwrap_or(DEFAULTS);
        // Some fonts put the axis elsewhere than their own signs do, which
        // would show at every fraction next to an equals sign.
        if let Some(minus) = face.glyph('\u{2212}') {
            let ink = face.ink(minus.id);
            let middle = (ink.top + ink.bottom) / 2.0;
            if (0.1..0.5).contains(&middle) {
                constants[MathConstant::AxisHeight as usize] = middle;
            }
        }
        Self {
            id,
            face,
            family,
            constants,
        }
    }

    pub fn constant(&self, constant: MathConstant) -> f32 {
        self.constants[constant as usize]
    }

    /// Smallest height of a large operator. Old versions of Cambria Math and
    /// other fonts exchange this with the smallest height of tall brackets.
    pub fn operator_height(&self) -> f32 {
        self.constant(MathConstant::DisplayOperatorMinHeight)
            .max(self.constant(MathConstant::DelimitedSubFormulaMinHeight))
    }
}

impl Face {
    fn math(&self) -> Option<Math<'_>> {
        self.font.tables().math().ok()
    }

    /// Whether the font is made for formulas.
    pub(crate) fn has_math(&self) -> bool {
        self.math().is_some_and(|math| math.math_variants().is_ok())
    }

    /// The constants of the font, unless they are obviously unfinished, as
    /// in DejaVu, where scripts would not be raised at all.
    fn math_constants(&self) -> Option<[f32; 56]> {
        let table = self.math()?.math_constants().ok()?;
        let mut out = DEFAULTS;
        for (value, constant) in out.iter_mut().zip(MathConstant::ALL) {
            let units = match constant {
                MathConstant::ScriptPercentScaleDown
                | MathConstant::ScriptScriptPercentScaleDown
                | MathConstant::RadicalDegreeBottomRaisePercent => 100.0,
                _ => self.units_per_em,
            };
            *value = (table.constant(*constant) as f32 / units).clamp(-4.0, 4.0);
        }
        let positive = [
            MathConstant::ScriptPercentScaleDown,
            MathConstant::ScriptScriptPercentScaleDown,
            MathConstant::SuperscriptShiftUp,
            MathConstant::SubscriptShiftDown,
            MathConstant::FractionNumeratorShiftUp,
            MathConstant::FractionRuleThickness,
            MathConstant::RadicalRuleThickness,
        ];
        let complete = positive.iter().all(|c| out[*c as usize] > 0.0);
        complete.then_some(out)
    }

    /// Bounds of a glyph.
    pub(crate) fn ink(&self, id: u32) -> Ink {
        let em = self.units_per_em;
        let extents = self.font.glyph_metrics().extents(GlyphId::new(id));
        extents.map_or_else(Ink::default, |e| Ink {
            left: e.x_bearing / em,
            right: (e.x_bearing + e.width) / em,
            top: e.y_bearing / em,
            bottom: (e.y_bearing - e.height) / em,
        })
    }

    pub(crate) fn advance(&self, id: u32) -> f32 {
        let tables = self.font.tables();
        let advance = tables.hmtx().ok().and_then(|t| t.advance(GlyphId::new(id)));
        f32::from(advance.unwrap_or_default()) / self.units_per_em
    }

    /// How far a slanted glyph leans out over what follows it.
    pub(crate) fn italics_correction(&self, id: u32) -> f32 {
        let info = self.math().and_then(|math| math.math_glyph_info().ok());
        let table = info.and_then(|info| info.math_italics_correction_info()?.ok());
        match table {
            Some(table) => {
                let units = table.correction(GlyphId::new(id)).unwrap_or(0);
                units as f32 / self.units_per_em
            }
            None => (self.ink(id).right - self.advance(id)).max(0.0),
        }
    }

    /// Where an accent and its base meet, from the origin of either.
    pub(crate) fn accent_position(&self, id: u32) -> f32 {
        let own = || {
            let info = self.math()?.math_glyph_info().ok()?;
            let table = info.math_top_accent_attachment()?.ok()?;
            table.attachment(GlyphId::new(id))
        };
        match own() {
            Some(value) => value as f32 / self.units_per_em,
            None => {
                let ink = self.ink(id);
                (ink.left + ink.right) / 2.0
            }
        }
    }

    /// Distance change between a script and a corner of a glyph at a height.
    pub(crate) fn math_kern(&self, id: u32, corner: MathKernCorner, height: f32) -> f32 {
        let own = || {
            let info = self.math()?.math_glyph_info().ok()?;
            let table = info.math_kern_info()?.ok()?;
            let height = (height * self.units_per_em) as i32;
            table.kern(GlyphId::new(id), corner)?.kerning(height)
        };
        own().map_or(0.0, |value| value as f32 / self.units_per_em)
    }

    /// The widest form of an accent that is not wider than `limit`.
    pub(crate) fn widest(&self, id: u32, limit: f32) -> u32 {
        let variants = self.math().and_then(|math| math.math_variants().ok());
        let glyph = GlyphId::new(id);
        let construction = variants
            .as_ref()
            .and_then(|v| v.glyph_construction(glyph, StretchAxis::Horizontal));
        let records = construction
            .iter()
            .flat_map(|c| c.math_glyph_variant_records());
        records
            .map(|variant| glyph_number(variant.variant_glyph()))
            .take_while(|id| self.ink(*id).width() <= limit)
            .last()
            .unwrap_or(id)
    }

    /// Finds or builds a form of a glyph that is at least `target` long.
    pub(crate) fn stretch(&self, id: u32, axis: StretchAxis, target: f32, growth: Growth) -> Sign {
        let single = |id: u32| Sign {
            parts: vec![(id, [0.0; 2])],
            ink: self.ink(id),
            advance: self.advance(id),
            scale: [1.0; 2],
        };
        let mut sign = single(id);
        if sign.ink.length(axis) >= target {
            return sign;
        }
        let variants = self.math().and_then(|math| math.math_variants().ok());
        let glyph = GlyphId::new(id);
        let construction = variants
            .as_ref()
            .and_then(|v| v.glyph_construction(glyph, axis));
        if construction.is_none()
            && (axis, growth) == (StretchAxis::Vertical, Growth::Any)
            && let Some(built) = self.bracket(id, target)
        {
            return built;
        }
        let mut has_sizes = false;
        // A form that is a little too short looks better than one that is
        // far too long.
        let overshoots = |next: &Sign, sign: &Sign| {
            next.ink.length(axis) > target * 1.4 && sign.ink.length(axis) > target * 0.8
        };
        if let (Some(variants), Some(construction)) = (&variants, construction) {
            for variant in construction.math_glyph_variant_records() {
                let next = single(glyph_number(variant.variant_glyph()));
                if overshoots(&next, &sign) {
                    return sign;
                }
                if next.ink.length(axis) > sign.ink.length(axis) {
                    has_sizes = true;
                    sign = next;
                }
                if sign.ink.length(axis) >= target {
                    return sign;
                }
            }
            if growth == Growth::Any
                && let Some(Ok(assembly)) = construction.glyph_assembly()
            {
                let overlap = f32::from(variants.min_connector_overlap().to_u16());
                let overlap = overlap / self.units_per_em;
                if let Some(built) = self.assemble(&assembly, axis, target, overlap)
                    && built.ink.length(axis) > sign.ink.length(axis)
                    && !overshoots(&built, &sign)
                {
                    sign = built;
                }
            }
        }
        let length = sign.ink.length(axis);
        // The sizes of a font do not always reach the exact target.
        let short = length < target * 0.9 && (growth == Growth::Any || !has_sizes);
        if short && length > 0.0 {
            let factor = (target / length).min(1000.0);
            sign.enlarge(match (growth, axis) {
                (Growth::Sizes, _) => [factor, factor],
                // Brackets keep the width of their strokes.
                (Growth::Any, StretchAxis::Vertical) => [1.0, factor],
                (Growth::Any, StretchAxis::Horizontal) => [factor, 1.0],
            });
        }
        sign
    }

    /// Builds a floor or ceiling bracket from the characters for its pieces.
    /// Some fonts, such as FreeSerif, have these but do not say how to use
    /// them. Enlarging the bracket would make its foot too thick.
    fn bracket(&self, id: u32, target: f32) -> Option<Sign> {
        let glyph = |c| self.glyph(c).map(|glyph| glyph.id);
        let (_, pieces, corner) = BRACKETS.iter().find(|(c, ..)| glyph(*c) == Some(id))?;
        let mut parts = Vec::new();
        for (i, c) in pieces.iter().enumerate() {
            let id = glyph(*c)?;
            let length = self.ink(id).length(StretchAxis::Vertical);
            if length <= 0.0 {
                return None;
            }
            parts.push(Part {
                id,
                start: length / 2.0,
                end: length / 2.0,
                length,
                repeats: i != *corner,
            });
        }
        self.place(&parts, StretchAxis::Vertical, target, 0.01)
    }

    fn assemble(
        &self,
        assembly: &GlyphAssembly,
        axis: StretchAxis,
        target: f32,
        overlap: f32,
    ) -> Option<Sign> {
        let units = |value: u16| f32::from(value) / self.units_per_em;
        let parts: Vec<_> = assembly
            .part_records()
            .iter()
            .map(|part| {
                let id = glyph_number(part.glyph_id());
                let length = units(part.full_advance().to_u16());
                Part {
                    id,
                    start: units(part.start_connector_length().to_u16()),
                    end: units(part.end_connector_length().to_u16()),
                    // Some fonts give more than what is drawn, which would
                    // leave gaps.
                    length: match self.ink(id).length(axis) {
                        drawn if drawn > 0.0 => drawn.min(length),
                        _ => length,
                    },
                    repeats: part.part_flags().contains(PartFlags::EXTENDER_FLAG),
                }
            })
            .collect();
        self.place(&parts, axis, target, overlap)
    }

    fn place(&self, parts: &[Part], axis: StretchAxis, target: f32, overlap: f32) -> Option<Sign> {
        let (placed, length) = join(parts, target, overlap)?;
        let mut ink = Ink {
            left: f32::MAX,
            right: f32::MIN,
            top: f32::MIN,
            bottom: f32::MAX,
        };
        let mut advance: f32 = 0.0;
        let mut out = Vec::new();
        for (id, at) in placed {
            let own = self.ink(id);
            let origin = match axis {
                StretchAxis::Vertical => [0.0, at - own.bottom],
                StretchAxis::Horizontal => [at - own.left, 0.0],
            };
            ink.left = ink.left.min(own.left + origin[0]);
            ink.right = ink.right.max(own.right + origin[0]);
            ink.top = ink.top.max(own.top + origin[1]);
            ink.bottom = ink.bottom.min(own.bottom + origin[1]);
            advance = advance.max(self.advance(id));
            out.push((id, origin));
        }
        Some(Sign {
            parts: out,
            ink,
            advance: match axis {
                StretchAxis::Vertical => advance,
                StretchAxis::Horizontal => length,
            },
            scale: [1.0; 2],
        })
    }
}

fn glyph_number(id: GlyphId16) -> u32 {
    u32::from(id.to_u16())
}

impl Sign {
    fn enlarge(&mut self, [x, y]: [f32; 2]) {
        self.ink.left *= x;
        self.ink.right *= x;
        self.ink.top *= y;
        self.ink.bottom *= y;
        self.advance *= x;
        self.scale = [x, y];
    }
}

/// Positions the parts of a sign so that it is at least `target` long, with
/// as few repetitions and as much overlap as possible. Returns the glyphs
/// with their starts and the length.
fn join(parts: &[Part], target: f32, overlap: f32) -> Option<(Vec<(u32, f32)>, f32)> {
    let total = |repeats: bool| {
        let own = parts.iter().filter(|part| part.repeats == repeats);
        own.fold((0.0, 0.0), |(length, count), part| {
            (length + part.length, count + 1.0)
        })
    };
    let ((fixed, fixed_count), (extra, extra_count)) = (total(false), total(true));
    let shortest = fixed - (fixed_count - 1.0) * overlap;
    let gain: f32 = extra - extra_count * overlap;
    let repeats = match gain > 0.0 {
        true => ((target - shortest) / gain).ceil().clamp(0.0, MAX_REPEATS),
        false => 0.0,
    };
    let sequence: Vec<&Part> = parts
        .iter()
        .flat_map(|part| {
            let count = if part.repeats { repeats as usize } else { 1 };
            std::iter::repeat_n(part, count)
        })
        .collect();
    // Room for more overlap than the smallest at each joint.
    let slack = |pair: &[&Part]| match pair {
        [a, b] => (a.end.min(b.start).min(a.length).min(b.length) - overlap).max(0.0),
        _ => 0.0,
    };
    let joints: Vec<f32> = sequence.windows(2).map(slack).collect();
    let longest = shortest + repeats * gain;
    let room: f32 = joints.iter().sum();
    let share = match room > 0.0 {
        true => ((longest - target) / room).clamp(0.0, 1.0),
        false => 0.0,
    };
    let mut at = 0.0;
    let mut end = 0.0;
    let mut out = Vec::with_capacity(sequence.len());
    let gaps = joints.iter().map(|slack| overlap + share * slack);
    for (part, overlap) in sequence.iter().zip(gaps.chain([0.0])) {
        out.push((part.id, at));
        end = at + part.length;
        at = end - overlap;
    }
    (!out.is_empty()).then_some((out, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: u32, repeats: bool) -> Part {
        Part {
            id,
            start: 0.4,
            end: 0.4,
            length: 1.0,
            repeats,
        }
    }

    #[test]
    fn signs_are_joined_without_gaps_at_the_requested_length() {
        let parts = [part(1, false), part(2, true), part(3, false)];
        for target in [0.5, 1.9, 2.5, 7.3, 40.0] {
            let (placed, length) = join(&parts, target, 0.1).unwrap();
            assert!(length >= target - 0.001, "{length} for {target}");
            // Without repetition the ends alone may already be longer.
            assert!(length <= target.max(1.9) + 0.001, "{length} for {target}");
            for pair in placed.windows(2) {
                let distance = pair[1].1 - pair[0].1;
                assert!((0.599..0.901).contains(&distance));
            }
        }
        assert!(join(&[], 1.0, 0.1).is_none());
        // A hostile font cannot ask for endless repetition.
        assert!(join(&parts, 1e9, 0.1).unwrap().0.len() < 300);
    }
}
