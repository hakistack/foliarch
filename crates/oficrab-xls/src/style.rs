//! Fonts, colours, number formats and the formats of cells.

use std::collections::HashMap;

use oficrab_art::bytes::{i16_at, u8_at, u16_at, u32_at};
use oficrab_core::Twips;
use oficrab_core::excel::{
    THEME_COLORS, built_in, indexed_color, line_of, mixed, pattern_share, tinted,
};
use oficrab_core::sheet::{CellFormat, CellValue, HorizontalAlign, Indent, VerticalPlace};
use oficrab_core::word::{
    Border, Color, FontClass, FontInfo, Rgb, RunProps, Underline, UnderlinePattern, VerticalAlign,
};

use crate::record::{Record, RichText};

/// Fonts and formats that are read. Excel has fewer.
const MAX_FORMATS: usize = 65_536;

const BLACK: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(255, 255, 255);

/// Names of lines in XLSX files, from number 1 on.
const LINES: [&str; 13] = [
    "thin",
    "medium",
    "dashed",
    "dotted",
    "thick",
    "double",
    "hair",
    "mediumDashed",
    "dashDot",
    "mediumDashDot",
    "dashDotDot",
    "mediumDashDotDot",
    "slantDashDot",
];

/// Names of fill patterns in XLSX files, from number 1 on.
const PATTERNS: [&str; 18] = [
    "solid",
    "mediumGray",
    "darkGray",
    "lightGray",
    "darkHorizontal",
    "darkVertical",
    "darkDown",
    "darkUp",
    "darkGrid",
    "darkTrellis",
    "lightHorizontal",
    "lightVertical",
    "lightDown",
    "lightUp",
    "lightGrid",
    "lightTrellis",
    "gray125",
    "gray0625",
];

/// The theme of Office 2007 to 2010, which newer formats refer to, in the order
/// of their numbers.
const THEME: [Rgb; 12] = [
    WHITE,
    BLACK,
    Rgb(0xEE, 0xEC, 0xE1),
    Rgb(0x1F, 0x49, 0x7D),
    Rgb(0x4F, 0x81, 0xBD),
    Rgb(0xC0, 0x50, 0x4D),
    Rgb(0x9B, 0xBB, 0x59),
    Rgb(0x80, 0x64, 0xA2),
    Rgb(0x4B, 0xAC, 0xC6),
    Rgb(0xF7, 0x96, 0x46),
    Rgb(0x00, 0x00, 0xFF),
    Rgb(0x80, 0x00, 0x80),
];

/// A colour of the theme by its name.
pub(crate) fn theme(name: &str) -> Option<Rgb> {
    let index = THEME_COLORS.iter().position(|own| *own == name)?;
    THEME.get(index).copied()
}

/// The colours that the document refers to by number.
#[derive(Default)]
pub(crate) struct Palette(Vec<Rgb>);

impl Palette {
    /// A colour, or `None` for the automatic one.
    pub fn color(&self, index: u32) -> Option<Rgb> {
        let index = index as usize;
        let own = index.checked_sub(8).and_then(|index| self.0.get(index));
        own.copied().or_else(|| indexed_color(index))
    }

    /// All colours from the first number on.
    pub fn all(&self) -> Vec<Rgb> {
        (0..66).map(|i| self.color(i).unwrap_or(BLACK)).collect()
    }
}

/// A line around a cell, which has the number 0 if there is none.
pub(crate) fn line(kind: u32, color: Option<Rgb>) -> Option<Border> {
    let name = LINES.get((kind as usize).checked_sub(1)?)?;
    line_of(name, color.unwrap_or(BLACK))
}

/// The background of cells with a pattern.
pub(crate) fn fill(pattern: u32, front: Option<Rgb>, back: Option<Rgb>) -> Option<Rgb> {
    let name = PATTERNS.get((pattern as usize).checked_sub(1)?)?;
    let (front, back) = (front.unwrap_or(BLACK), back.unwrap_or(WHITE));
    Some(mixed(front, back, pattern_share(name)))
}

pub(crate) fn underline(kind: u8) -> Option<Underline> {
    let pattern = match kind {
        0 => return None,
        2 | 0x22 => UnderlinePattern::Double,
        _ => UnderlinePattern::Single,
    };
    Some(Underline {
        pattern,
        ..Default::default()
    })
}

fn plain(units: &[u16]) -> String {
    let text = String::from_utf16_lossy(units);
    // Only line feeds divide lines.
    text.replace("\r\n", "\n").replace('\r', "")
}

/// What newer versions of Excel add to a format, by the number of the property.
type Extension = Vec<(u16, Option<Rgb>)>;

/// Everything about the look of cells in a workbook.
#[derive(Default)]
pub(crate) struct Styles {
    pub palette: Palette,
    /// Codes by number.
    pub codes: HashMap<u16, String>,
    /// What the document says about its fonts.
    pub infos: HashMap<String, FontInfo>,
    /// Fonts and the numbers of their colours.
    fonts: Vec<(RunProps, u32)>,
    formats: Vec<[u8; 20]>,
    extensions: HashMap<u16, Extension>,
    /// Format of the style "Normal".
    normal: usize,
}

impl Styles {
    /// Reads a record if it is about styles.
    pub fn read(&mut self, record: &Record) {
        let data = record.data;
        match record.id {
            0x31 if self.fonts.len() < MAX_FORMATS => {
                let font = self.read_font(record).unwrap_or_default();
                self.fonts.push(font);
            }
            0x92 => {
                let count = usize::from(u16_at(data, 0).unwrap_or(0)).min(56);
                let colors = data.get(2..).unwrap_or_default().as_chunks::<4>().0;
                let colors = colors.iter().take(count);
                self.palette = Palette(colors.map(|c| Rgb(c[0], c[1], c[2])).collect());
            }
            0xE0 if self.formats.len() < MAX_FORMATS => {
                let mut format = [0; 20];
                let len = data.len().min(20);
                format[..len].copy_from_slice(&data[..len]);
                self.formats.push(format);
            }
            0x41E => {
                let mut reader = record.reader();
                if let (Some(number), Some(code)) = (reader.u16(), reader.text()) {
                    self.codes.insert(number, code);
                }
            }
            // The style "Normal", which is built in and has the number 0.
            0x293 if u8_at(data, 2) == Some(0) => {
                let format = u16_at(data, 0).unwrap_or(0);
                if format & 0x8000 != 0 {
                    self.normal = usize::from(format & 0xFFF);
                }
            }
            0x87D => _ = self.read_extension(data),
            _ => {}
        }
    }

    fn read_font(&mut self, record: &Record) -> Option<(RunProps, u32)> {
        let data = record.data;
        let mut reader = record.reader();
        reader.skip(14);
        let name = reader.short_text()?.replace('\0', "");
        let name = Some(name).filter(|name| !name.trim().is_empty());
        let class = match u8_at(data, 11)? {
            1 => Some(FontClass::Serif),
            2 => Some(FontClass::Sans),
            3 => Some(FontClass::Mono),
            _ => None,
        };
        if let (Some(name), Some(class)) = (&name, class) {
            self.infos.entry(name.clone()).or_default().class = Some(class);
        }
        let size = u16_at(data, 0).filter(|size| *size > 0);
        // Excel allows 1 to 409 points.
        let size = size.map(|size| Twips(i32::from(size).clamp(20, 8180)));
        let flags = u16_at(data, 2)?;
        let has = |bit: u16| Some(flags & bit != 0);
        let bold = Some(u16_at(data, 6)? >= 600);
        let props = RunProps {
            font: name.clone(),
            font_east_asia: name.clone(),
            font_complex: name,
            size,
            size_complex: size,
            bold,
            bold_complex: bold,
            italic: has(2),
            italic_complex: has(2),
            strike: has(8),
            outline: has(0x10),
            shadow: has(0x20),
            underline: Some(underline(u8_at(data, 10)?)),
            vertical_align: Some(match u16_at(data, 8)? {
                1 => VerticalAlign::Superscript,
                2 => VerticalAlign::Subscript,
                _ => VerticalAlign::Baseline,
            }),
            ..Default::default()
        };
        Some((props, u16_at(data, 4)?.into()))
    }

    /// Reads the colours that a format has in newer versions of Excel, which
    /// can have any value.
    fn read_extension(&mut self, data: &[u8]) -> Option<()> {
        let (format, count) = (u16_at(data, 14)?, u16_at(data, 18)?);
        let mut at = 20;
        let mut out = Extension::new();
        for _ in 0..count {
            let (kind, len) = (u16_at(data, at)?, usize::from(u16_at(data, at + 2)?));
            let content = data.get(at + 4..)?;
            if (4..=13).contains(&kind) {
                let value = u32_at(content, 4)?;
                let tint = f32::from(i16_at(content, 2)?) / 32767.0;
                let color = match u16_at(content, 0)? {
                    1 => self.palette.color(value),
                    2 => Some(Rgb(value as u8, (value >> 8) as u8, (value >> 16) as u8)),
                    3 => THEME.get(value as usize).copied(),
                    _ => None,
                };
                out.push((kind, color.map(|color| tinted(color, tint))));
            }
            at += len.max(4);
        }
        self.extensions.insert(format, out);
        Some(())
    }

    /// A font by the number that formats have for it. There is none with the
    /// number 4.
    pub fn font(&self, number: u16) -> RunProps {
        let index = usize::from(number) - usize::from(number > 4);
        let font = self.fonts.get(index).or(self.fonts.first());
        let mut out = RunProps {
            font: Some("Arial".into()),
            size: Some(Twips(200)),
            size_complex: Some(Twips(200)),
            ..Default::default()
        };
        if let Some((props, color)) = font {
            out.overlay(props);
            out.color = self.palette.color(*color).map(Color::Rgb);
        }
        out
    }

    /// The code of a number format.
    pub fn code(&self, number: u16) -> String {
        match self.codes.get(&number) {
            Some(code) => code.clone(),
            None => built_in(number.into()).to_owned(),
        }
    }

    /// The parts of a text with their fonts. `font` is the number of that at the
    /// start.
    pub fn runs(&self, text: &RichText, mut font: Option<u16>) -> Vec<(RunProps, String)> {
        let mut out = Vec::new();
        let mut start = 0;
        let end = [text.units.len() as u16, 0];
        for [next, number] in text.runs.iter().chain([&end]) {
            let next = usize::from(*next).clamp(start, text.units.len());
            if next > start {
                let props = font.map(|font| self.font(font)).unwrap_or_default();
                out.push((props, plain(&text.units[start..next])));
            }
            (start, font) = (next, Some(*number));
        }
        out
    }

    /// Text whose parts have fonts of their own.
    pub fn text(&self, text: &RichText) -> CellValue {
        let runs = self.runs(text, None);
        match runs.iter().all(|(props, _)| *props == RunProps::default()) {
            true => CellValue::Text(plain(&text.units).into()),
            false => CellValue::Rich(runs.into()),
        }
    }

    /// Font of the style "Normal".
    pub fn default_font(&self) -> RunProps {
        let format = self.formats.get(self.normal);
        self.font(format.and_then(|format| u16_at(format, 0)).unwrap_or(0))
    }

    /// The formats of cells by number, of which there is at least one.
    pub fn formats(&self) -> Vec<CellFormat> {
        let mut out: Vec<_> = self.formats.iter().map(|data| self.format(data)).collect();
        for (number, extension) in &self.extensions {
            if let Some(format) = out.get_mut(usize::from(*number)) {
                extend(format, extension, &self.formats[usize::from(*number)]);
            }
        }
        if out.is_empty() {
            out.push(CellFormat {
                font: self.default_font(),
                ..Default::default()
            });
        }
        out
    }

    fn format(&self, data: &[u8; 20]) -> CellFormat {
        let word = |at| u32::from(u16_at(data, at).unwrap_or(0));
        let long = |at| u32_at(data, at).unwrap_or(0);
        let color = |index: u32| self.palette.color(index & 0x7F);
        let (align, more) = (word(6), word(8));
        let (sides, rest, area) = (long(10), long(14), word(18));
        let diagonal = |bit: u32| match sides & bit != 0 {
            true => line(rest >> 21 & 15, color(rest >> 14)),
            false => None,
        };
        let vertical = align >> 4 & 7;
        let mut out = CellFormat {
            font: self.font(word(0) as u16),
            number: self.code(word(2) as u16),
            fill: fill(rest >> 26, color(area), color(area >> 7)),
            borders: [
                line(sides & 15, color(sides >> 16)),
                line(sides >> 8 & 15, color(rest)),
                line(sides >> 4 & 15, color(sides >> 23)),
                line(sides >> 12 & 15, color(rest >> 7)),
            ],
            diagonals: [diagonal(1 << 30), diagonal(1 << 31)],
            horizontal: match align & 7 {
                1 => HorizontalAlign::Left,
                2 => HorizontalAlign::Center,
                3 => HorizontalAlign::Right,
                4 => HorizontalAlign::Fill,
                5 => HorizontalAlign::Justify,
                6 => HorizontalAlign::CenterAcross,
                7 => HorizontalAlign::Distributed,
                _ => HorizontalAlign::General,
            },
            vertical: match vertical {
                0 => VerticalPlace::Top,
                1 => VerticalPlace::Center,
                3 | 4 => VerticalPlace::Justify,
                _ => VerticalPlace::Bottom,
            },
            wrap: align & 8 != 0 || matches!(vertical, 3 | 4),
            shrink: more & 0x10 != 0,
            indent: Indent::Steps(more & 15),
            rtl: match more >> 6 & 3 {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
            ..Default::default()
        };
        match (align >> 8) as i32 {
            angle @ 0..=90 => out.rotation = angle,
            angle @ 91..=180 => out.rotation = 90 - angle,
            255 => out.stacked = true,
            _ => {}
        }
        out.leans = out.has_edges();
        out
    }
}

/// Applies the colours of newer versions of Excel.
fn extend(format: &mut CellFormat, extension: &Extension, data: &[u8; 20]) {
    let find = |kind| extension.iter().find(|(own, _)| *own == kind);
    let color = |kind| find(kind).and_then(|(_, color)| *color);
    // The colours of a pattern belong together, so that one that is missing
    // keeps its value in the format itself.
    let pattern = u32_at(data, 14).unwrap_or(0) >> 26;
    if let Some(front) = color(4)
        && pattern == 1
    {
        format.fill = Some(front);
    } else if let (Some(front), Some(back)) = (color(4), color(5)) {
        format.fill = fill(pattern, Some(front), Some(back));
    }
    // Top, bottom, left and right.
    for (kind, side) in [(7, 1), (8, 3), (9, 0), (10, 2)] {
        if let (Some(line), Some(color)) = (&mut format.borders[side], color(kind)) {
            line.color = color;
        }
    }
    for line in format.diagonals.iter_mut().flatten() {
        line.color = color(11).unwrap_or(line.color);
    }
    if let Some(color) = color(13) {
        format.font.color = Some(Color::Rgb(color));
    }
}
