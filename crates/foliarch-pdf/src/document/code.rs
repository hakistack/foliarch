//! QR codes and barcodes.

use foliarch_core::drawing::{Canvas, CanvasItem, Label, LabelAlign, PathCommand};
use foliarch_core::word::{Alignment, Rgb, RunProps};
use foliarch_core::{Error, Result};
use qrcode::types::QrError;
use qrcode::{EcLevel, QrCode};

/// Narrowest bar or square in points, 0.14 mm. Readers miss smaller ones.
const LEAST_MODULE: f32 = 0.4;
/// Width of a bar in points without a size, 0.33 mm.
const MODULE: f32 = 0.936;
/// Width and height of a QR code without a size, and height of bars.
const QR_SIDE: f32 = 72.0;
const HEIGHT: f32 = 50.0;
/// Empty squares around a QR code.
const QR_EDGE: usize = 4;
/// Height of digits as a share of the size of the letters.
const DIGIT: f32 = 0.73;
/// Room below the line of the text for letters such as `g`.
const BELOW: f32 = 0.23;

/// How much of a QR code can be dirty or covered while it is still read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Correction {
    /// About 7 percent.
    Low,
    /// About 15 percent.
    #[default]
    Medium,
    /// About 25 percent.
    Quartile,
    /// About 30 percent, which leaves room for a logo.
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Qr(Correction),
    Code128,
    Ean13,
    Ean8,
    UpcA,
}

/// A QR code or barcode, drawn as sharp lines at any size.
///
/// Its size includes the empty edge that readers need. On a dark background put
/// it into a white [`Panel`](super::Panel).
///
/// ```
/// use foliarch_pdf::document::Code;
///
/// let link = Code::qr("https://example.com/invoice/42").width(80.0);
/// let parcel = Code::code_128("PKG-2026-0042").height(40.0).center();
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    kind: Kind,
    pub(crate) content: String,
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
    color: Rgb,
    has_text: bool,
    pub(crate) alignment: Option<Alignment>,
}

impl Code {
    fn new(kind: Kind, content: impl Into<String>) -> Self {
        Self {
            kind,
            content: content.into(),
            width: None,
            height: None,
            color: Rgb(0, 0, 0),
            has_text: true,
            alignment: None,
        }
    }

    /// A QR code with any text or address, 72 points wide.
    pub fn qr(content: impl Into<String>) -> Self {
        Self::new(Kind::Qr(Correction::default()), content)
    }

    /// Code 128, for numbers of parcels, documents and stock. It takes letters
    /// without accents, digits and signs.
    pub fn code_128(content: impl Into<String>) -> Self {
        Self::new(Kind::Code128, content)
    }

    /// EAN-13, for goods in shops: 12 digits, or 13 with the check digit.
    pub fn ean_13(digits: impl Into<String>) -> Self {
        Self::new(Kind::Ean13, digits)
    }

    /// EAN-8, for small goods: 7 digits, or 8 with the check digit.
    pub fn ean_8(digits: impl Into<String>) -> Self {
        Self::new(Kind::Ean8, digits)
    }

    /// UPC-A, for goods in North America: 11 digits, or 12 with the check digit.
    pub fn upc_a(digits: impl Into<String>) -> Self {
        Self::new(Kind::UpcA, digits)
    }

    /// How much damage a QR code survives. More makes the squares smaller; it
    /// is higher anyway if that costs no room.
    #[must_use]
    pub fn correction(mut self, correction: Correction) -> Self {
        if let Kind::Qr(own) = &mut self.kind {
            *own = correction;
        }
        self
    }

    /// Width in points. It gets narrower if there is less room.
    #[must_use]
    pub fn width(mut self, points: f32) -> Self {
        self.width = Some(points);
        self
    }

    /// Height in points, 50 by default for bars and the text below them. QR
    /// codes are square.
    #[must_use]
    pub fn height(mut self, points: f32) -> Self {
        self.height = Some(points);
        self
    }

    /// Colour of the bars or squares. Readers need a dark one.
    #[must_use]
    pub fn color(mut self, color: Rgb) -> Self {
        self.color = color;
        self
    }

    /// Leaves out the text below bars.
    #[must_use]
    pub fn without_text(mut self) -> Self {
        self.has_text = false;
        self
    }

    /// In the middle.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.alignment = Some(Alignment::Center);
        self
    }

    /// At the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.alignment = Some(Alignment::End);
        self
    }

    /// Whether it is a QR code, whose sides are equal.
    pub fn is_square(&self) -> bool {
        matches!(self.kind, Kind::Qr(_))
    }

    /// The code as a drawing in points, no larger than the room. It fails if the content
    /// cannot be encoded or would be too small to read.
    ///
    /// # Errors
    ///
    /// Fails if the content cannot be encoded or would be too small to read.
    pub fn canvas(&self, room: [f32; 2]) -> Result<Canvas> {
        self.draw(room, &RunProps::default())
    }

    /// Draws it in points, no larger than the room.
    pub(crate) fn draw(&self, room: [f32; 2], run: &RunProps) -> Result<Canvas> {
        if let Kind::Qr(correction) = self.kind {
            return self.draw_qr_code(correction, room);
        }
        let Some(bars) = self.bars()? else {
            return wrong("this is no barcode");
        };
        let count = bars.edges[0] + bars.edges[1] + bars.widths.iter().sum::<usize>();
        let count = count as f32;
        let width = self.width.unwrap_or(count * MODULE).min(room[0]);
        let height = self.height.unwrap_or(HEIGHT).min(room[1]);
        let module = width / count;
        self.check(module, count)?;

        let is_retail = self.kind != Kind::Code128;
        // Nine tenths of the width of two digits in Code 128, so that the text is never wider
        // than the bars.
        let size = match is_retail {
            true => 9.0 * module,
            false => (9.0 * module).min(10.0),
        };
        let below = if is_retail { 0.0 } else { BELOW * size };
        let line = height - below;
        let end = match self.has_text {
            true => line - DIGIT * size - 1.5 * module,
            false => height,
        };
        if end < 2.0 * module {
            return wrong("a barcode is too low for its bars and text");
        }
        let guard = if self.has_text {
            end + 5.0 * module
        } else {
            end
        };
        let mut path = Vec::new();
        let mut at = bars.edges[0];
        for (index, own) in bars.widths.iter().enumerate() {
            if index % 2 == 0 {
                let bottom = if bars.is_guard(index) { guard } else { end };
                let [from, to] = [at, at + own].map(|at| at as f32 * module);
                rectangle(&mut path, [from, 0.0, to, bottom.min(height)]);
            }
            at += own;
        }
        let mut items = vec![self.filled(path)];
        if self.has_text {
            for text in &bars.texts {
                items.push(CanvasItem::Label(Label {
                    text: text.text.clone(),
                    position: [text.middle * module, line],
                    align: LabelAlign::Center,
                    size: size * text.scale,
                    props: RunProps {
                        color: Some(foliarch_core::word::Color::Rgb(self.color)),
                        ..run.clone()
                    },
                    width: None,
                }));
            }
        }
        Ok(Canvas {
            size: [width, height],
            items,
        })
    }

    /// Rows of squares, of which the dark ones are true, with the empty edge that readers need.
    /// Barcodes have a single row, without their text.
    ///
    /// # Errors
    ///
    /// Fails if the content cannot be encoded.
    pub fn squares(&self) -> Result<Vec<Vec<bool>>> {
        let bars = match self.bars()? {
            Some(bars) => bars,
            None => {
                let Kind::Qr(correction) = self.kind else {
                    return Ok(Vec::new());
                };
                let code = self.qr_code(correction)?;
                let side = code.width() + 2 * QR_EDGE;
                let mut rows = vec![vec![false; side]; side];
                for (index, color) in code.to_colors().into_iter().enumerate() {
                    let (x, y) = (index % code.width(), index / code.width());
                    rows[y + QR_EDGE][x + QR_EDGE] = color == qrcode::Color::Dark;
                }
                return Ok(rows);
            }
        };
        let mut row = vec![false; bars.edges[0]];
        for (index, width) in bars.widths.iter().enumerate() {
            row.extend(std::iter::repeat_n(index % 2 == 0, *width));
        }
        row.extend(std::iter::repeat_n(false, bars.edges[1]));
        Ok(vec![row])
    }

    /// The bars, unless it is a QR code.
    fn bars(&self) -> Result<Option<Bars>> {
        Ok(Some(match self.kind {
            Kind::Qr(_) => return Ok(None),
            Kind::Code128 => code_128(&self.content)?,
            Kind::Ean13 => ean_13(&checked(&self.content, 13)?),
            Kind::UpcA => upc_a(&checked(&self.content, 12)?),
            Kind::Ean8 => ean_8(&checked(&self.content, 8)?),
        }))
    }

    fn qr_code(&self, correction: Correction) -> Result<QrCode> {
        let level = match correction {
            Correction::Low => EcLevel::L,
            Correction::Medium => EcLevel::M,
            Correction::Quartile => EcLevel::Q,
            Correction::High => EcLevel::H,
        };
        let code = match QrCode::with_error_correction_level(&self.content, level) {
            Ok(code) => code,
            Err(QrError::DataTooLong) => return wrong("a QR code has too much text"),
            Err(error) => return wrong(format!("a QR code cannot be made: {error}")),
        };
        // More protection that fits in the same number of squares is free.
        let better = [EcLevel::H, EcLevel::Q, EcLevel::M]
            .into_iter()
            .take_while(|better| *better != level)
            .find_map(|level| QrCode::with_version(&self.content, code.version(), level).ok());
        Ok(better.unwrap_or(code))
    }

    fn draw_qr_code(&self, correction: Correction, room: [f32; 2]) -> Result<Canvas> {
        let code = self.qr_code(correction)?;
        let count = code.width() + 2 * QR_EDGE;
        let asked = match (self.width, self.height) {
            (Some(width), Some(height)) => width.min(height),
            (width, height) => width.or(height).unwrap_or(QR_SIDE),
        };
        let side = asked.min(room[0]).min(room[1]);
        let module = side / count as f32;
        self.check(module, count as f32)?;
        let mut path = Vec::new();
        for (y, row) in code.to_colors().chunks(code.width()).enumerate() {
            // Neighbours are one rectangle, so that no light line is between them.
            let mut x = 0;
            for run in row.chunk_by(|a, b| a == b) {
                let end = x + run.len();
                if run[0] == qrcode::Color::Dark {
                    let [left, right] = [x, end].map(|x| (x + QR_EDGE) as f32 * module);
                    let [top, bottom] = [y, y + 1].map(|y| (y + QR_EDGE) as f32 * module);
                    rectangle(&mut path, [left, top, right, bottom]);
                }
                x = end;
            }
        }
        Ok(Canvas {
            size: [side; 2],
            items: vec![self.filled(path)],
        })
    }

    fn check(&self, module: f32, count: f32) -> Result<()> {
        // Not a comparison the other way round, because of values that are no number.
        if module >= LEAST_MODULE {
            return Ok(());
        }
        wrong(format!(
            "a code needs a width of {:.0} points or more to be readable",
            (count * LEAST_MODULE).ceil()
        ))
    }

    fn filled(&self, path: Vec<PathCommand>) -> CanvasItem {
        CanvasItem::Path {
            path,
            fill: Some(self.color.into()),
            stroke: None,
        }
    }
}

fn wrong<T>(message: impl ToString) -> Result<T> {
    Err(Error::invalid("document", message))
}

fn rectangle(path: &mut Vec<PathCommand>, [left, top, right, bottom]: [f32; 4]) {
    path.extend([
        PathCommand::Move([left, top]),
        PathCommand::Line([right, top]),
        PathCommand::Line([right, bottom]),
        PathCommand::Line([left, bottom]),
        PathCommand::Close,
    ]);
}

/// Bars and the gaps between them.
struct Bars {
    /// Widths in turns, from the first bar on.
    widths: Vec<usize>,
    /// Empty widths before and after.
    edges: [usize; 2],
    texts: Vec<BarText>,
    /// Ranges of `widths` whose bars are longer.
    guards: Vec<[usize; 2]>,
}

impl Bars {
    fn is_guard(&self, index: usize) -> bool {
        self.guards
            .iter()
            .any(|[from, to]| (*from..*to).contains(&index))
    }
}

struct BarText {
    text: String,
    /// Its middle, counted from the left end of the edge.
    middle: f32,
    scale: f32,
}

/// Widths of the digits of EAN and UPC, from the gap at their left on.
const DIGITS: [[usize; 4]; 10] = [
    [3, 2, 1, 1],
    [2, 2, 2, 1],
    [2, 1, 2, 2],
    [1, 4, 1, 1],
    [1, 1, 3, 2],
    [1, 2, 3, 1],
    [1, 1, 1, 4],
    [1, 3, 1, 2],
    [1, 2, 1, 3],
    [3, 1, 1, 2],
];

/// Which of the six digits at the left are mirrored for the first digit of
/// EAN-13, from the highest bit on.
const MIRRORED: [u8; 10] = [
    0b00_0000, 0b00_1011, 0b00_1101, 0b00_1110, 0b01_0011, 0b01_1001, 0b01_1100, 0b01_0101,
    0b01_0110, 0b01_1010,
];

/// The digits of an EAN or UPC with their check digit.
fn checked(text: &str, count: usize) -> Result<Vec<usize>> {
    let digits: Option<Vec<usize>> = text
        .chars()
        .map(|c| c.to_digit(10).map(|digit| digit as usize))
        .collect();
    let digits = digits.filter(|digits| digits.len() == count || digits.len() == count - 1);
    let Some(mut digits) = digits else {
        return wrong(format!(
            "`{text}` is no barcode of {} digits, or {count} with the check digit",
            count - 1
        ));
    };
    let given = digits.get(count - 1).copied();
    digits.truncate(count - 1);
    // The weights are 3 and 1 in turns, from the right.
    let weighted = digits.iter().rev().enumerate();
    let sum: usize = weighted
        .map(|(i, digit)| if i % 2 == 0 { digit * 3 } else { *digit })
        .sum();
    let check = (10 - sum % 10) % 10;
    if given.is_some_and(|given| given != check) {
        return wrong(format!(
            "the last digit of the barcode `{text}` has to be {check}"
        ));
    }
    digits.push(check);
    Ok(digits)
}

/// Two halves of digits with a longer pair of bars before, between and after.
fn halves(left: &[usize], mirrored: u8, right: &[usize]) -> Vec<usize> {
    let mut widths = vec![1; 3];
    for (i, digit) in left.iter().enumerate() {
        let mut own = DIGITS[*digit];
        if mirrored >> (left.len() - 1 - i) & 1 == 1 {
            own.reverse();
        }
        widths.extend(own);
    }
    widths.extend([1; 5]);
    widths.extend(right.iter().flat_map(|digit| DIGITS[*digit]));
    widths.extend([1; 3]);
    widths
}

/// Texts with one digit in the middle of every seven widths.
fn below(digits: &[usize], start: f32) -> impl Iterator<Item = BarText> {
    digits.iter().enumerate().map(move |(i, digit)| BarText {
        text: digit.to_string(),
        middle: start + 7.0 * i as f32 + 3.5,
        scale: 1.0,
    })
}

fn ean_13(digits: &[usize]) -> Bars {
    let (left, right) = digits[1..].split_at(6);
    let first = BarText {
        text: digits[0].to_string(),
        middle: 5.0,
        scale: 1.0,
    };
    Bars {
        widths: halves(left, MIRRORED[digits[0]], right),
        edges: [11, 7],
        texts: [first]
            .into_iter()
            .chain(below(left, 14.0))
            .chain(below(right, 61.0))
            .collect(),
        guards: vec![[0, 3], [27, 32], [56, 59]],
    }
}

fn upc_a(digits: &[usize]) -> Bars {
    let (left, right) = digits.split_at(6);
    // The outer digits are smaller and beside the bars.
    let outer = |digit: usize, middle| BarText {
        text: digit.to_string(),
        middle,
        scale: 0.75,
    };
    Bars {
        widths: halves(left, 0, right),
        edges: [9, 9],
        texts: [outer(left[0], 5.0), outer(right[5], 108.0)]
            .into_iter()
            .chain(below(&left[1..], 19.0))
            .chain(below(&right[..5], 59.0))
            .collect(),
        guards: vec![[0, 7], [27, 32], [52, 59]],
    }
}

fn ean_8(digits: &[usize]) -> Bars {
    let (left, right) = digits.split_at(4);
    Bars {
        widths: halves(left, 0, right),
        edges: [7, 7],
        texts: below(left, 10.0).chain(below(right, 43.0)).collect(),
        guards: vec![[0, 3], [19, 24], [40, 43]],
    }
}

/// Widths of bars and gaps for the values of Code 128, and of its end.
const CODE_128: [&[u8]; 107] = [
    b"212222", b"222122", b"222221", b"121223", b"121322", b"131222", b"122213", b"122312",
    b"132212", b"221213", b"221312", b"231212", b"112232", b"122132", b"122231", b"113222",
    b"123122", b"123221", b"223211", b"221132", b"221231", b"213212", b"223112", b"312131",
    b"311222", b"321122", b"321221", b"312212", b"322112", b"322211", b"212123", b"212321",
    b"232121", b"111323", b"131123", b"131321", b"112313", b"132113", b"132311", b"211313",
    b"231113", b"231311", b"112133", b"112331", b"132131", b"113123", b"113321", b"133121",
    b"313121", b"211331", b"231131", b"213113", b"213311", b"213131", b"311123", b"311321",
    b"331121", b"312113", b"312311", b"332111", b"314111", b"221411", b"431111", b"111224",
    b"111422", b"121124", b"121421", b"141122", b"141221", b"112214", b"112412", b"122114",
    b"122411", b"142112", b"142211", b"241211", b"221114", b"413111", b"241112", b"134111",
    b"111242", b"121142", b"121241", b"114212", b"124112", b"124211", b"411212", b"421112",
    b"421211", b"212141", b"214121", b"412121", b"111143", b"111341", b"131141", b"114113",
    b"114311", b"411113", b"411311", b"113141", b"114131", b"311141", b"411131", b"211412",
    b"211214", b"211232", b"2331112",
];

/// The three sets of Code 128: control characters, small letters, and pairs of
/// digits.
const SETS: [usize; 3] = [0, 1, 2];
/// Values that start with a set.
const STARTS: [usize; 3] = [103, 104, 105];
/// Values that go on with a set.
const SWITCHES: [usize; 3] = [101, 100, 99];

/// Value of the next characters in a set, and how many they are.
fn in_set(text: &[u8], set: usize) -> Option<(usize, usize)> {
    let first = usize::from(*text.first()?);
    match set {
        0 if first < 32 => Some((first + 64, 1)),
        0 if first < 96 => Some((first - 32, 1)),
        1 if first >= 32 => Some((first - 32, 1)),
        2 => match text {
            [a, b, ..] if a.is_ascii_digit() && b.is_ascii_digit() => {
                Some((usize::from(a - b'0') * 10 + usize::from(b - b'0'), 2))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The fewest values for a text, without the check value and the end.
fn values_128(text: &[u8]) -> Vec<usize> {
    const NEVER: usize = usize::MAX / 2;
    // From each character on and for each set, how many values the rest needs
    // if the next one is of that set.
    let mut rest = vec![[0; 3]; text.len() + 1];
    // The same if there can be a change of the set before.
    let change = |own: [usize; 3], set: usize| {
        let other = own.into_iter().min().unwrap_or(NEVER).saturating_add(1);
        own[set].min(other)
    };
    for at in (0..text.len()).rev() {
        rest[at] = SETS.map(|set| match in_set(&text[at..], set) {
            Some((_, count)) => 1 + change(rest[at + count], set),
            None => NEVER,
        });
    }
    // Small letters are the usual set if several are as good.
    let shortest = |own: [usize; 3]| {
        [1, 2, 0]
            .into_iter()
            .min_by_key(|set| own[*set])
            .unwrap_or(1)
    };
    let mut set = shortest(rest[0]);
    let mut values = vec![STARTS[set]];
    let mut at = 0;
    while at < text.len() {
        if change(rest[at], set) < rest[at][set] {
            set = shortest(rest[at]);
            values.push(SWITCHES[set]);
        }
        let Some((value, count)) = in_set(&text[at..], set) else {
            break;
        };
        values.push(value);
        at += count;
    }
    values
}

fn code_128(text: &str) -> Result<Bars> {
    if text.is_empty() || !text.is_ascii() {
        return wrong(format!(
            "`{text}` cannot be a barcode of the kind Code 128, which has only letters without \
             accents, digits and signs"
        ));
    }
    let mut values = values_128(text.as_bytes());
    let weighted = values.iter().enumerate();
    let sum: usize = weighted.map(|(i, value)| i.max(1) * value).sum();
    values.extend([sum % 103, 106]);
    let widths = values.iter().flat_map(|value| CODE_128[*value]);
    let widths: Vec<_> = widths.map(|width| usize::from(width - b'0')).collect();
    let middle = 10.0 + widths.iter().sum::<usize>() as f32 / 2.0;
    Ok(Bars {
        widths,
        edges: [10, 10],
        texts: vec![BarText {
            text: text.chars().filter(|c| !c.is_control()).collect(),
            middle,
            scale: 1.0,
        }],
        guards: Vec::new(),
    })
}
