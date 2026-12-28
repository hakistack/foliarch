//! Reader for the codes in headers and footers.
//!
//! It follows `HeaderFooterParser` in LibreOffice's
//! `sc/source/filter/oox/pagesettings.cxx` (MPL-2.0).

use crate::calendar::date;
use crate::sheet::{MarginText, Surroundings};
use crate::word::{
    Color, FieldKind, Inline, NumberFormat, Paragraph, Rgb, Run, RunProps, Underline,
    UnderlinePattern, VerticalAlign,
};

use super::{THEME_COLORS, tinted};
use crate::{DiagnosticKind, Diagnostics, Twips};

/// Distance of headers and footers from the sides of the paper unless they are
/// as wide as the cells: 0.75 inches, as in all versions before Excel 2007.
pub const HEADER_SIDES: Twips = Twips(1080);

/// What the text of a header or footer refers to.
pub struct HeaderFacts<'a> {
    /// Name of the sheet.
    pub sheet: &'a str,
    /// Font of text without a format.
    pub font: &'a RunProps,
    /// The file and the time of printing.
    pub around: &'a Surroundings<'a>,
    /// Finds a colour of the theme by its name in DrawingML.
    pub theme: &'a dyn Fn(&str) -> Option<Rgb>,
}

impl std::fmt::Debug for HeaderFacts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeaderFacts")
            .field("sheet", &self.sheet)
            .field("font", &self.font)
            .field("around", &self.around)
            .finish_non_exhaustive()
    }
}

/// One of the three parts of a header while it is read.
#[derive(Default)]
struct Part {
    lines: Vec<Vec<Run>>,
    /// Height of finished lines and of the current one.
    total: i32,
    current: i32,
}

struct Parser<'a> {
    sheet: &'a str,
    default: &'a RunProps,
    font: RunProps,
    text: String,
    parts: [Part; 3],
    part: usize,
}

impl Parser<'_> {
    fn part(&mut self) -> &mut Part {
        &mut self.parts[self.part]
    }

    fn push(&mut self, item: Inline) {
        let run = Run {
            props: self.font.clone().into(),
            content: vec![item],
            ..Default::default()
        };
        let size = self.font.size.unwrap_or_default().0;
        let part = self.part();
        part.current = part.current.max(size);
        match part.lines.last_mut() {
            Some(line) => line.push(run),
            None => part.lines.push(vec![run]),
        }
    }

    /// Adds the text that was collected in the current format.
    fn flush(&mut self) {
        if !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.push(Inline::Text(text));
        }
    }

    fn line_height(&self, part: usize) -> i32 {
        match self.parts[part].current {
            0 => self.font.size.unwrap_or_default().0,
            height => height,
        }
    }

    fn end_line(&mut self) {
        self.flush();
        let height = self.line_height(self.part);
        let part = self.part();
        part.total += height;
        part.current = 0;
        if part.lines.is_empty() {
            part.lines.push(Vec::new());
        }
        part.lines.push(Vec::new());
    }

    fn start(&mut self, part: usize) {
        self.flush();
        if part != self.part {
            self.part = part;
            self.font = self.default.clone();
        }
    }

    /// Changes the format of the text that follows.
    fn change(&mut self, change: impl FnOnce(&mut RunProps)) {
        self.flush();
        change(&mut self.font);
        let font = &mut self.font;
        font.bold_complex = font.bold;
        font.italic_complex = font.italic;
        font.size_complex = font.size;
    }

    fn underline(&mut self, pattern: UnderlinePattern) {
        self.change(|font| {
            let line = Underline {
                pattern,
                ..Default::default()
            };
            let old = font.underline.flatten();
            font.underline = Some((old != Some(line)).then_some(line));
        });
    }

    fn raise(&mut self, align: VerticalAlign) {
        self.change(|font| {
            font.vertical_align = Some(match font.vertical_align == Some(align) {
                true => VerticalAlign::Baseline,
                false => align,
            });
        });
    }

    /// Reads the name of a font and its style, separated by a comma.
    fn font(&mut self, name: &str) {
        let (name, style) = name.split_once(',').unwrap_or((name, ""));
        let name = match name {
            "-" => self.default.font.clone(),
            "" => None,
            name => Some(name.to_owned()),
        };
        let style = style.to_lowercase();
        let has = |names: &[&str]| style.split(' ').any(|word| names.contains(&word));
        let bold = has(&["bold", "fett", "demibold", "halbfett", "black", "heavy"]);
        let italic = has(&["italic", "kursiv", "oblique", "schräg"]);
        let is_styled = !style.is_empty();
        self.change(|font| {
            if let Some(name) = name {
                font.font = Some(name.clone());
                font.font_east_asia = Some(name.clone());
                font.font_complex = Some(name);
            }
            if is_styled {
                (font.bold, font.italic) = (Some(bold), Some(italic));
            }
        });
    }
}

/// Reads the text of a header or footer.
pub fn margin_text(text: &str, facts: &HeaderFacts, diagnostics: &mut Diagnostics) -> MarginText {
    let default = facts.font;
    let mut dropped = |code, message| {
        diagnostics.report(DiagnosticKind::Unsupported, code, message);
    };
    let mut parser = Parser {
        sheet: facts.sheet,
        default,
        font: default.clone(),
        text: String::new(),
        parts: Default::default(),
        part: 1,
    };
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            parser.end_line();
            continue;
        }
        if c != '&' {
            parser.text.push(c);
            continue;
        }
        let Some(code) = chars.next() else { break };
        match code.to_ascii_uppercase() {
            '&' => parser.text.push('&'),
            'L' => parser.start(0),
            'C' => parser.start(1),
            'R' => parser.start(2),
            'P' => {
                parser.flush();
                parser.push(Inline::Field(FieldKind::Page(None)));
            }
            'N' => {
                parser.flush();
                let count = FieldKind::PageCount(NumberFormat::Decimal);
                parser.push(Inline::Field(count));
            }
            'A' => {
                let name = parser.sheet.to_owned();
                parser.text.push_str(&name);
            }
            'F' => match facts.around.file_name {
                Some(name) => parser.text.push_str(name),
                None => dropped(
                    "excel.header-file-name",
                    "the name of the file in a header or footer was left out, because it is not known",
                ),
            },
            'Z' => match facts.around.folder {
                Some(folder) => parser.text.push_str(folder),
                None => dropped(
                    "excel.header-file-path",
                    "the folder of the file in a header or footer was left out, because it is not known",
                ),
            },
            // Both look as in Excel in the United States, like the dates in
            // cells. LibreOffice adds zeros and seconds.
            code @ ('D' | 'T') => match facts.around.now {
                Some(now) if code == 'D' => {
                    let (year, month, day) = date(now.days());
                    parser.text.push_str(&format!("{month}/{day}/{year}"));
                }
                Some(now) => {
                    let minutes = now.seconds() / 60;
                    let (hour, minute) = (minutes / 60, minutes % 60);
                    let half = if hour < 12 { "AM" } else { "PM" };
                    let hour = (hour + 11) % 12 + 1;
                    parser.text.push_str(&format!("{hour}:{minute:02} {half}"));
                }
                None => dropped(
                    "excel.header-date",
                    "the date or time of printing in a header or footer was left out, because it is not known",
                ),
            },
            'G' => dropped(
                "excel.header-picture",
                "a picture in a header or footer was dropped",
            ),
            'B' => parser.change(|font| font.bold = Some(font.bold != Some(true))),
            'I' => parser.change(|font| font.italic = Some(font.italic != Some(true))),
            'S' => parser.change(|font| font.strike = Some(font.strike != Some(true))),
            'O' => parser.change(|font| font.outline = Some(font.outline != Some(true))),
            'H' => parser.change(|font| font.shadow = Some(font.shadow != Some(true))),
            'U' => parser.underline(UnderlinePattern::Single),
            'E' => parser.underline(UnderlinePattern::Double),
            'X' => parser.raise(VerticalAlign::Superscript),
            'Y' => parser.raise(VerticalAlign::Subscript),
            'K' => {
                let digits: String = chars.by_ref().take(6).collect();
                match theme_color(&digits, facts).or_else(|| hex(&digits)) {
                    Some(color) => parser.change(|font| font.color = Some(Color::Rgb(color))),
                    None => continue,
                }
            }
            '"' => {
                let name: String = chars.by_ref().take_while(|c| *c != '"').collect();
                parser.font(&name);
            }
            digit @ '0'..='9' => {
                let mut size = u32::from(digit) - 48;
                while let Some(next) = chars.peek().and_then(|c| c.to_digit(10)) {
                    size = (size * 10 + next).min(10_000);
                    chars.next();
                }
                if (1..=1000).contains(&size) {
                    parser.change(|font| font.size = Some(Twips(size as i32 * 20)));
                }
            }
            _ => {}
        }
    }
    parser.flush();
    let height = (0..3)
        .map(|part| parser.parts[part].total + parser.line_height(part))
        .max();
    let mark = default.clone();
    MarginText {
        parts: parser.parts.map(|part| {
            let paragraph = |runs| Paragraph {
                runs,
                mark: mark.clone().into(),
                ..Default::default()
            };
            part.lines.into_iter().map(paragraph).collect()
        }),
        height: Twips(height.unwrap_or(0)),
        is_fixed: false,
    }
}

/// Reads a theme colour with its tint, such as `01+049`.
fn theme_color(code: &str, facts: &HeaderFacts) -> Option<Rgb> {
    let sign = code.chars().nth(2).filter(|c| matches!(c, '+' | '-'))?;
    let (index, amount) = code.split_once(sign)?;
    let name = THEME_COLORS.get(index.parse::<usize>().ok()?)?;
    let amount = amount.parse::<f32>().ok()? / 100.0;
    let tint = if sign == '-' { -amount } else { amount };
    Some(tinted((facts.theme)(name)?, tint))
}

fn hex(digits: &str) -> Option<Rgb> {
    let digits = Some(digits).filter(|digits| digits.len() == 6)?;
    let rgb = u32::from_str_radix(digits, 16).ok()?;
    Some(Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}
