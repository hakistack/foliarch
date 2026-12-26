//! Fonts, code pages and lines of text.

use std::iter;

use encoding_rs::Encoding;
use foliarch_core::drawing::{CanvasItem, Label, LabelAlign};
use foliarch_core::word::{Color, Rgb, RunProps, Underline};

use super::geometry::{Matrix, Point, limited};
use super::scene::{Clip, Scene};

/// `SYMBOL_CHARSET`: bytes are positions in a font of pictures.
const SYMBOL: u8 = 2;

/// Invisible character that runs from right to left.
const RIGHT_TO_LEFT: char = '\u{200F}';

const ARIAL: [f64; 3] = [0.905, 0.212, 0.441];

/// Sizes of fonts as fractions of the font size: name, ascent, descent and
/// average width. Metafiles place text by its top and give the height of a
/// line instead of the font size.
const METRICS: &[(&str, [f64; 3])] = &[
    ("arial", ARIAL),
    ("calibri", [0.952, 0.269, 0.488]),
    ("cambria", [0.950, 0.222, 0.488]),
    ("comic sans ms", [1.102, 0.291, 0.531]),
    ("consolas", [0.743, 0.257, 0.550]),
    ("courier", [0.833, 0.300, 0.600]),
    ("courier new", [0.833, 0.300, 0.600]),
    ("georgia", [0.917, 0.219, 0.438]),
    ("lucida console", [0.789, 0.211, 0.602]),
    ("segoe ui", [1.079, 0.251, 0.516]),
    ("symbol", [1.005, 0.220, 0.600]),
    ("tahoma", [1.000, 0.207, 0.445]),
    ("times", [0.891, 0.216, 0.401]),
    ("times new roman", [0.891, 0.216, 0.401]),
    ("verdana", [1.005, 0.210, 0.508]),
];

/// Families whose characters all have the average width.
const FIXED_WIDTH: &[&str] = &["consolas", "courier", "courier new", "lucida console"];

/// Bitmap fonts of Windows and the names of its interface fonts, which no
/// other system has. They look like Arial.
const INTERFACE_FONTS: &[&str] = &[
    "",
    "helv",
    "microsoft sans serif",
    "ms sans serif",
    "ms shell dlg",
    "ms shell dlg 2",
    "system",
];

/// Widths of the characters from the space to the tilde in Helvetica, in
/// thousandths of the font size.
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// Characters of the font Symbol from the space on. An underscore stands for
/// those without a counterpart.
const SYMBOLS: &str = concat!(
    " !∀#∃%&∋()∗+,−./0123456789:;<=>?",
    "≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_",
    "\u{203E}αβχδεφγηιϕκλμνοπθρστυϖωξψζ{|}∼_",
    "________________________________",
    "€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…⏐⎯↵",
    "ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓",
    "◊〈®©™∑⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪_〉∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭_",
);

/// Characters of the font MT Extra from the zero on, from `aMTExtraTab` in
/// LibreOffice's `fontcvt.cxx`.
const MT_EXTRA: &str = concat!(
    "__________∼≃⊲≪⊳≫",
    "≜≙≐∐ƛ____∩℧…⋯⋮⋰⋱",
    "∥∵∡∢_∪△□▭▱↗↙_↘↖_",
    "‵↦↕⇕○⊙≻_ℏ___ℓ∓_∘",
);

/// A font of a metafile.
#[derive(Clone, Debug)]
pub struct Font {
    pub family: String,
    /// Font size, or the height of a line if it is positive, in logical units.
    /// 0 is 12 points.
    pub height: f64,
    /// Average width of a character, 0 for the natural one.
    pub width: f64,
    /// Direction of the text in degrees, counterclockwise.
    pub angle: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub charset: u8,
}

impl Default for Font {
    fn default() -> Self {
        Self {
            family: "Arial".into(),
            height: 0.0,
            width: 0.0,
            angle: 0.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            charset: 0,
        }
    }
}

impl Font {
    fn metrics(&self) -> [f64; 3] {
        let name = self.family.to_lowercase();
        let known = METRICS.iter().find(|(family, _)| *family == name);
        known.map_or(ARIAL, |(_, metrics)| *metrics)
    }

    /// The approximate width of a character as a fraction of the font size.
    pub fn natural_width(&self, c: char) -> f64 {
        let [_, _, average] = self.metrics();
        match FIXED_WIDTH.contains(&self.name().as_str()) {
            true => average,
            false => natural_width(c) * average / ARIAL[2],
        }
    }

    /// The font size, as computed by `WinMtfFontStyle` in LibreOffice's
    /// `mtftools.cxx`.
    pub fn size(&self) -> f64 {
        let [ascent, descent, _] = self.metrics();
        match self.height > 0.0 {
            true => self.height / (ascent + descent),
            false => -self.height,
        }
    }

    fn is_symbol(&self) -> bool {
        self.charset == SYMBOL || self.name() == "symbol" || self.name() == "mt extra"
    }

    fn name(&self) -> String {
        self.family.to_lowercase()
    }

    /// Decodes text, with the number of bytes of each character.
    pub fn decode(&self, bytes: &[u8]) -> Vec<(char, usize)> {
        if self.is_symbol() {
            let private = |byte: u8| char::from_u32(0xF000 + u32::from(byte)).unwrap_or(' ');
            return bytes.iter().map(|byte| (private(*byte), 1)).collect();
        }
        let encoding = encoding(self.charset);
        let mut out = Vec::new();
        let mut rest = bytes;
        while let Some(first) = rest.first() {
            let is_pair = !encoding.is_single_byte()
                && *first >= 0x81
                && rest.len() > 1
                // Katakana of half the width.
                && !(encoding == encoding_rs::SHIFT_JIS && (0xA0..0xE0).contains(first));
            let (character, tail) = rest.split_at(if is_pair { 2 } else { 1 });
            let (text, _) = encoding.decode_without_bom_handling(character);
            let c = text.chars().next().unwrap_or(' ');
            out.push((c, character.len()));
            rest = tail;
        }
        out
    }

    /// Replaces the codes of symbol fonts by the characters they show. Layout
    /// knows those of Wingdings.
    fn translate(&self, c: char) -> char {
        let code = match u32::from(c) {
            code @ 0xF020..=0xF0FF => code - 0xF000,
            code @ 0x20..=0xFF => code,
            _ => return c,
        };
        if code == 0x5F {
            return '_';
        }
        let (table, first) = match self.name().as_str() {
            "symbol" => (SYMBOLS, 0x20),
            "mt extra" => (MT_EXTRA, 0x30),
            _ => return c,
        };
        let found = code
            .checked_sub(first)
            .and_then(|index| table.chars().nth(index as usize));
        found.filter(|found| *found != '_').unwrap_or(c)
    }

    fn props(&self, color: Rgb, background: Option<Rgb>) -> RunProps {
        let name = self.name();
        let family = match name.as_str() {
            // Its codes have become other characters.
            "symbol" | "mt extra" => "OpenSymbol",
            name if INTERFACE_FONTS.contains(&name) => "Arial",
            _ => &self.family,
        };
        let family = Some(family.to_owned());
        RunProps {
            font: family.clone(),
            font_east_asia: family.clone(),
            font_complex: family,
            bold: Some(self.bold),
            bold_complex: Some(self.bold),
            italic: Some(self.italic),
            italic_complex: Some(self.italic),
            underline: self.underline.then_some(Some(Underline::default())),
            strike: Some(self.strike),
            color: Some(Color::Rgb(color)),
            background: background.map(Some),
            ..RunProps::default()
        }
    }
}

/// The code page of a Windows character set.
fn encoding(charset: u8) -> &'static Encoding {
    match charset {
        77 => encoding_rs::MACINTOSH,
        128 => encoding_rs::SHIFT_JIS,
        129 | 130 => encoding_rs::EUC_KR,
        134 => encoding_rs::GBK,
        136 => encoding_rs::BIG5,
        161 => encoding_rs::WINDOWS_1253,
        162 => encoding_rs::WINDOWS_1254,
        163 => encoding_rs::WINDOWS_1258,
        177 => encoding_rs::WINDOWS_1255,
        178 => encoding_rs::WINDOWS_1256,
        186 => encoding_rs::WINDOWS_1257,
        204 => encoding_rs::WINDOWS_1251,
        222 => encoding_rs::WINDOWS_874,
        238 => encoding_rs::WINDOWS_1250,
        _ => encoding_rs::WINDOWS_1252,
    }
}

/// The width of a character in Helvetica as a fraction of the font size.
fn natural_width(c: char) -> f64 {
    let index = u32::from(c).checked_sub(0x20);
    let known = index.and_then(|index| WIDTHS.get(index as usize));
    match (known, u32::from(c)) {
        (Some(width), _) => f64::from(*width) / 1000.0,
        (None, 0x1100..=0x11FF | 0x2E80..=0xD7FF | 0xF900..=0xFFFF) => 1.0,
        _ => 0.556,
    }
}

/// The part of a line of text that its position refers to vertically.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    Top,
    Baseline,
    Bottom,
}

/// A line of text.
pub struct Line<'a> {
    pub font: &'a Font,
    /// Characters with the distance from each to the next, if known.
    pub text: Vec<(char, Option<f64>)>,
    pub align: LabelAlign,
    pub anchor: Anchor,
    pub color: Rgb,
    /// Opacity is not supported for text.
    pub background: Option<Rgb>,
    /// Whether the text as a whole runs from right to left.
    pub from_right: bool,
    /// Position on the canvas.
    pub at: Point,
    /// Direction on the canvas in degrees, clockwise.
    pub angle: f64,
    /// Size of a logical unit on the canvas, along the text and across it.
    pub scale: [f64; 2],
}

impl Line<'_> {
    /// The distance to where the next text continues, along this one.
    pub fn advance(&self) -> f64 {
        let size = self.size();
        let known: Option<Vec<f64>> = self.text.iter().map(|(_, width)| *width).collect();
        match known {
            Some(widths) if !widths.is_empty() => widths.iter().sum::<f64>() * self.scale[0],
            _ => {
                let widths = self.text.iter().map(|(c, _)| self.font.natural_width(*c));
                widths.sum::<f64>() * size * self.stretch()
            }
        }
    }

    /// The font size on the canvas.
    fn size(&self) -> f64 {
        const TWELVE_POINTS: f64 = 423.0;
        match self.font.size() {
            0.0 => TWELVE_POINTS,
            size => size * self.scale[1],
        }
    }

    /// How much wider the characters are than those of the font.
    fn stretch(&self) -> f64 {
        let [x, y] = self.scale;
        let [_, _, average] = self.font.metrics();
        let ratio = match self.font.width.abs() {
            width if width > 0.0 => width * y / (average * self.size()),
            _ => 1.0,
        };
        let stretch = ratio * x / y;
        match (0.05..20.0).contains(&stretch) {
            true => stretch,
            false => 1.0,
        }
    }

    pub fn draw(&self, clip: &Clip, scene: &mut Scene) {
        let size = self.size();
        if !(size > 0.0 && size < 1e6) {
            return;
        }
        let [ascent, descent, _] = self.font.metrics();
        let shift = match self.anchor {
            Anchor::Top => ascent * size,
            Anchor::Baseline => 0.0,
            Anchor::Bottom => -descent * size,
        };
        let label = |text: &[(char, Option<f64>)]| Label {
            text: {
                let text = text.iter().map(|(c, _)| self.font.translate(*c));
                let text = text.filter(|c| !c.is_control());
                match self.from_right {
                    // A mark on each side, so that signs at the ends follow.
                    true => iter::once(RIGHT_TO_LEFT)
                        .chain(text)
                        .chain(iter::once(RIGHT_TO_LEFT))
                        .collect(),
                    false => text.collect(),
                }
            },
            position: [0.0, limited(shift)],
            size: limited(size),
            props: self.font.props(self.color, self.background),
            ..Label::default()
        };
        let place = Matrix::shift(self.at[0], self.at[1]);
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let turn = Matrix([cos, sin, -sin, cos, 0.0, 0.0]).then(&place);

        let total = self.advance();
        let has_widths = self.text.iter().all(|(_, width)| width.is_some());
        if !has_widths || total <= 0.0 {
            let label = Label {
                align: self.align,
                ..label(&self.text)
            };
            let stretch = Matrix::scale(self.stretch(), 1.0);
            return add(scene, clip, label, &stretch.then(&turn));
        }
        let visible = self.visible_width(&self.text, size);
        let mut x = match self.align {
            LabelAlign::Start => 0.0,
            LabelAlign::Center => -visible / 2.0,
            LabelAlign::End => -visible,
        };
        let is_decorated = self.background.is_some() || self.font.underline || self.font.strike;
        for part in self.parts(size) {
            let end = part
                .iter()
                .rposition(|(c, _)| *c != ' ')
                .map_or(0, |i| i + 1);
            let visible = match is_decorated {
                true => part,
                false => part.get(..end).unwrap_or(part),
            };
            let mut label = label(visible);
            label.position[0] = limited(x);
            label.width = match visible.len() {
                0 | 1 => None,
                _ => Some(self.visible_width(visible, size)),
            }
            .filter(|width| *width > 0.0)
            .map(limited);
            add(scene, clip, label, &turn);
            x += self.width(part);
        }
    }

    /// The sum of the distances after characters.
    fn width(&self, text: &[(char, Option<f64>)]) -> f64 {
        text.iter().filter_map(|(_, width)| *width).sum::<f64>() * self.scale[0]
    }

    /// The width of characters without the space after the last one, whose
    /// distance is 0 or very large in some files.
    fn visible_width(&self, text: &[(char, Option<f64>)], size: f64) -> f64 {
        let Some((last, most)) = text.split_last() else {
            return 0.0;
        };
        let natural = |c: char| self.font.natural_width(c) * size;
        let is_narrow = self.width(&[*last]) < 0.5 * natural(last.0);
        if !is_narrow && !self.is_wide(last, size) {
            return self.width(text);
        }
        let start = self.width(most);
        let ratio = start / most.iter().map(|(c, _)| natural(*c)).sum::<f64>();
        let ratio = if (0.2..5.0).contains(&ratio) {
            ratio
        } else {
            1.0
        };
        start + natural(last.0) * ratio
    }

    /// Divides text where the distance between characters is much larger than
    /// their width, because stretching would distort it.
    fn parts(&self, size: f64) -> impl Iterator<Item = &[(char, Option<f64>)]> {
        self.text
            .chunk_by(move |c, _| !self.is_wide(c, size) && c.1.is_none_or(|width| width >= 0.0))
    }

    /// Whether a character has much space after it.
    fn is_wide(&self, (c, width): &(char, Option<f64>), size: f64) -> bool {
        let limit = match *c {
            ' ' => 0.45,
            c => 1.6 * self.font.natural_width(c) + 0.15,
        };
        width.is_some_and(|width| width * self.scale[0] > limit * size)
    }
}

/// Adds a label, in a group only if it is turned or stretched.
fn add(scene: &mut Scene, clip: &Clip, mut label: Label, matrix: &Matrix) {
    if label.text.is_empty() {
        return;
    }
    let Matrix([a, b, c, d, e, f]) = *matrix;
    let is_plain = [a - 1.0, b, c, d - 1.0].iter().all(|v| v.abs() < 1e-6);
    if is_plain {
        let [x, y] = label.position;
        label.position = [limited(f64::from(x) + e), limited(f64::from(y) + f)];
        return scene.add(clip, CanvasItem::Label(label));
    }
    let steps = label.text.len();
    if scene.charge(steps) {
        scene.add(
            clip,
            CanvasItem::Group {
                transform: matrix.to_f32(),
                clip: None,
                items: vec![CanvasItem::Label(label)],
            },
        );
    }
}
