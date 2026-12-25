//! Formatting of characters and paragraphs.

use folio_core::word::{
    Alignment, Border, BorderStyle, Color, Emphasis, FontHint, LineAlign, LineHeight, LineRule,
    ParagraphProps, ParagraphSpace, Relief, Rgb, RunProps, TabAlign, TabStop, TextDirection,
    Underline, UnderlinePattern, VerticalAlign,
};
use folio_core::{DiagnosticKind, Diagnostics, Twips};

use crate::bytes::{i16_at, u8_at, u16_at};
use crate::sprm::{CHANGE_TABS, Sprm, Target, sprms};

/// What every reader of formatting needs.
#[derive(Default)]
pub(crate) struct Context {
    /// Names of the fonts that modifiers refer to by number.
    pub fonts: Vec<String>,
    pub diagnostics: Diagnostics,
}

/// What the formatting of characters says about them besides their looks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RunMarks {
    /// Whether control characters stand for something else, such as a picture.
    pub is_special: bool,
    /// Where the data stream has the picture that a character stands for.
    pub picture: Option<u32>,
    /// Whether that is not a picture, but data of a field.
    pub is_data: bool,
    /// Whether the character stands for an embedded object.
    pub is_object: bool,
    /// Font and code of the sign that a character stands for.
    pub symbol: Option<(u16, u16)>,
    /// Whether a hidden paragraph mark joins two paragraphs into one line.
    pub joins: bool,
    /// Tracked changes, each with the number of its author.
    pub inserted: Option<u16>,
    pub deleted: Option<u16>,
    pub formatted: Option<u16>,
}

/// What the formatting of a paragraph says about its place.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ParagraphMarks {
    /// Paragraph style, if the formatting changes it.
    pub style: Option<u16>,
    pub in_table: bool,
    /// Whether the mark ends a row instead of a paragraph.
    pub ends_row: bool,
    /// Number of tables around the paragraph, if the document says so.
    pub depth: Option<u32>,
    /// The same for tables inside of others, where a paragraph mark also ends
    /// cells.
    pub ends_inner_cell: bool,
    pub ends_inner_row: bool,
    pub frame: FrameProps,
    /// Whether the alignment and the indents name the left and the right side,
    /// not the start and the end of the line.
    pub sided_alignment: bool,
    pub sided_indents: bool,
    /// Author of a tracked change of the formatting.
    pub formatted: Option<u16>,
}

/// Position and size of a paragraph outside of the text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FrameProps {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<i32>,
    /// Height, whose highest bit marks a least height.
    pub height: Option<u16>,
    /// Horizontal and vertical space to the text.
    pub space: [Option<i32>; 2],
    /// What the position counts from.
    pub anchors: Option<u8>,
    pub wrap: Option<u8>,
    pub drop_cap: Option<u16>,
    pub direction: Option<TextDirection>,
}

impl FrameProps {
    /// Completes the properties with those of the paragraph's style.
    pub fn or(self, style: Self) -> Self {
        Self {
            x: self.x.or(style.x),
            y: self.y.or(style.y),
            width: self.width.or(style.width),
            height: self.height.or(style.height),
            space: [0, 1].map(|i| self.space[i].or(style.space[i])),
            anchors: self.anchors.or(style.anchors),
            wrap: self.wrap.or(style.wrap),
            drop_cap: self.drop_cap.or(style.drop_cap),
            direction: self.direction.or(style.direction),
        }
    }
}

impl Context {
    pub fn unsupported(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Unsupported, code, message);
    }

    pub fn approximated(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Approximated, code, message);
    }

    pub fn font(&self, number: u16) -> Option<String> {
        let font = self.fonts.get(usize::from(number))?;
        (!font.is_empty()).then(|| font.clone())
    }

    /// Applies the modifiers of characters in a list. `inherited` tells what
    /// the styles give, which some modifiers invert.
    pub fn run(
        &mut self,
        list: &[u8],
        inherited: &dyn Fn(&RunProps) -> RunProps,
        out: &mut RunProps,
        marks: &mut RunMarks,
    ) {
        let mut inserted_by = marks.inserted.unwrap_or(0);
        let mut deleted_by = marks.deleted.unwrap_or(0);
        let mut shade = None;
        for sprm in sprms(list).filter(|sprm| sprm.target() == Some(Target::Character)) {
            let toggled = |own: Option<bool>, field: fn(&RunProps) -> Option<bool>| {
                let style = || field(&inherited(out)).unwrap_or(false);
                match sprm.byte() {
                    0 => Some(false),
                    0x80 => own.and(Some(style())),
                    0x81 => Some(!style()),
                    _ => Some(true),
                }
            };
            match sprm.code {
                0x0835 => out.bold = toggled(out.bold, |p| p.bold),
                0x0836 => out.italic = toggled(out.italic, |p| p.italic),
                0x0837 => out.strike = toggled(out.strike, |p| p.strike),
                0x0838 => out.outline = toggled(out.outline, |p| p.outline),
                0x0839 => out.shadow = toggled(out.shadow, |p| p.shadow),
                0x083A => out.small_caps = toggled(out.small_caps, |p| p.small_caps),
                0x083B => out.caps = toggled(out.caps, |p| p.caps),
                0x083C => out.hidden = toggled(out.hidden, |p| p.hidden),
                0x085C => out.bold_complex = toggled(out.bold_complex, |p| p.bold_complex),
                0x085D => out.italic_complex = toggled(out.italic_complex, |p| p.italic_complex),
                0x0854 | 0x0858 => {
                    out.relief = Some(match sprm.is_on() {
                        false => out.relief.unwrap_or(Relief::None),
                        true if sprm.code == 0x0858 => Relief::Embossed,
                        true => Relief::Engraved,
                    });
                }
                0x2A53 => out.double_strike = Some(sprm.is_on()),
                0x2A3E => {
                    let color = out.underline.flatten().and_then(|line| line.color);
                    out.underline = Some(underline(sprm.byte(), color));
                }
                0x6877 => {
                    if let Some(Some(line)) = &mut out.underline {
                        line.color = color(sprm.operand);
                    }
                }
                0x2A34 => {
                    out.emphasis = Some(match sprm.byte() {
                        1 => Emphasis::Dot,
                        2 => Emphasis::Comma,
                        3 => Emphasis::Circle,
                        4 => Emphasis::DotBelow,
                        _ => Emphasis::None,
                    });
                }
                0x2A42 => {
                    out.color = Some(palette(sprm.byte()).map_or(Color::Auto, Color::Rgb));
                }
                0x6870 => {
                    out.color = Some(color(sprm.operand).map_or(Color::Auto, Color::Rgb));
                }
                0x2A0C => out.background = Some(palette(sprm.byte())),
                0x4866 => shade = Some(old_shading(sprm.word())),
                0xCA71 => shade = Some(shading(sprm.operand)),
                0x4A43 if sprm.word() > 0 => out.size = Some(half_points(sprm.word())),
                0x4A61 if sprm.word() > 0 => out.size_complex = Some(half_points(sprm.word())),
                0x4845 => out.raise = Some(Twips(sprm.short().clamp(-3276, 3276) * 10)),
                0x2A48 => {
                    out.vertical_align = Some(match sprm.byte() {
                        1 => VerticalAlign::Superscript,
                        2 => VerticalAlign::Subscript,
                        _ => VerticalAlign::Baseline,
                    });
                }
                0x8840 => out.spacing = Some(Twips(sprm.short())),
                0x484B => out.kerning = Some(sprm.word() != 0),
                // Word ignores a scale that is out of range.
                0x4852 => {
                    let legal = (1..=600).contains(&sprm.word());
                    out.scale = Some(if legal { sprm.word() } else { 100 });
                }
                0x4A4F => out.font = self.font(sprm.word()).or(out.font.take()),
                0x4A50 => {
                    out.font_east_asia = self.font(sprm.word()).or(out.font_east_asia.take());
                }
                0x4A51 if out.font.is_none() => out.font = self.font(sprm.word()),
                0x4A5E => out.font_complex = self.font(sprm.word()).or(out.font_complex.take()),
                0x286F => {
                    out.font_hint = Some(match sprm.byte() {
                        1 => FontHint::EastAsian,
                        2 => FontHint::Complex,
                        _ => FontHint::None,
                    });
                }
                0x486D | 0x4873 => out.language = language(sprm.word()).map(Into::into),
                0x486E | 0x4874 => {
                    out.language_east_asia = language(sprm.word()).map(Into::into);
                }
                0x6865 => out.border = old_border(sprm.operand),
                0xCA72 => out.border = border(sprm.operand),
                0x4A30 => marks_style(out, sprm.word()),
                // Back to the formatting of the styles.
                0x2A33 => {
                    *out = RunProps {
                        style: out.style.take(),
                        ..Default::default()
                    };
                }
                0xCA76 => self.approximated(
                    "doc.property",
                    "text that is fitted into a width keeps its natural one",
                ),
                0xCA78 if u16_at(sprm.operand, 0).is_some_and(|kind| kind & 3 != 0) => self
                    .approximated(
                        "doc.property",
                        "characters that stand side by side in vertical lines or above each other \
                         are in one line",
                    ),

                0x0800 => marks.deleted = sprm.is_on().then_some(deleted_by),
                0x0801 => marks.inserted = sprm.is_on().then_some(inserted_by),
                0x4804 => {
                    inserted_by = sprm.word();
                    marks.inserted = marks.inserted.map(|_| inserted_by);
                }
                0x4863 => {
                    deleted_by = sprm.word();
                    marks.deleted = marks.deleted.map(|_| deleted_by);
                }
                0xCA57 | 0xCA89 => marks.formatted = author_of_change(&sprm),
                0x0855 => marks.is_special = sprm.is_on(),
                0x6A03 => {
                    marks.picture = Some(sprm.long());
                    marks.is_special = true;
                }
                0x6A09 => {
                    let code = u16_at(sprm.operand, 2).unwrap_or(0);
                    marks.symbol = Some((sprm.word(), code));
                    marks.is_special = true;
                }
                0x0806 => marks.is_data = sprm.is_on(),
                0x080A | 0x0856 => marks.is_object = sprm.is_on(),
                0x0818 => marks.joins = sprm.is_on(),
                _ => {}
            }
        }
        // A highlight wins over shading in either order.
        if !matches!(out.background, Some(Some(_))) {
            out.background = shade.or(out.background);
        }
    }

    /// Applies the modifiers of paragraphs in a list.
    pub fn paragraph(&mut self, list: &[u8], out: &mut ParagraphProps, marks: &mut ParagraphMarks) {
        let mut auto = [false; 2];
        for sprm in sprms(list).filter(|sprm| sprm.target() == Some(Target::Paragraph)) {
            let length = || Some(Twips(sprm.short()));
            let on = Some(sprm.is_on());
            match sprm.code {
                0x4600 => marks.style = Some(sprm.word()),
                0x2403 | 0x2461 => {
                    marks.sided_alignment = sprm.code == 0x2403;
                    out.alignment = Some(match sprm.byte() {
                        1 => Alignment::Center,
                        2 => Alignment::End,
                        3 | 5 | 7 | 8 => Alignment::Justify,
                        4 | 9 => Alignment::Distribute,
                        _ => Alignment::Start,
                    });
                }
                0x840F | 0x845E => {
                    marks.sided_indents = sprm.code == 0x840F;
                    out.indent_start = length();
                }
                0x840E | 0x845D => {
                    marks.sided_indents = sprm.code == 0x840E;
                    out.indent_end = length();
                }
                0x8411 | 0x8460 => out.first_line = length(),
                // Indents in characters. The same ones in twips follow, unless
                // they are none, which hides those of the style.
                0x4455 if sprm.word() == 0 => out.indent_end = Some(Twips::ZERO),
                0x4456 if sprm.word() == 0 => out.indent_start = Some(Twips::ZERO),
                0x4457 if sprm.word() == 0 => out.first_line = Some(Twips::ZERO),
                0xA413 => out.space_before = Some(space(&sprm)),
                0xA414 => out.space_after = Some(space(&sprm)),
                0x245B => auto[0] = sprm.is_on(),
                0x245C => auto[1] = sprm.is_on(),
                0x6412 => {
                    let height = sprm.short();
                    let rule = match u16_at(sprm.operand, 2) {
                        Some(1) => LineRule::Multiple,
                        _ if height < 0 => LineRule::Exact,
                        _ => LineRule::AtLeast,
                    };
                    out.line_height = LineHeight {
                        height: Some(Twips(height.abs())),
                        rule: Some(rule),
                    };
                }
                0x4439 => {
                    out.line_align = Some(match sprm.word() {
                        0 => LineAlign::Top,
                        1 => LineAlign::Center,
                        3 => LineAlign::Bottom,
                        _ => LineAlign::Baseline,
                    });
                }
                0x246D => out.contextual_spacing = on,
                0x2405 => out.keep_lines = on,
                0x2406 => out.keep_next = on,
                0x2407 => out.page_break_before = on,
                0x2431 => out.widow_control = on,
                0x2447 => out.snap_to_grid = on,
                0x2434 => out.break_words = Some(!sprm.is_on()),
                0x2435 => out.hang_punctuation = on,
                0x2437 => out.space_letters = on,
                0x2438 => out.space_digits = on,
                0x242A => out.no_hyphens = on,
                0x240C => out.no_line_numbers = on,
                0x2441 => out.rtl = on,
                0x2640 => out.outline_level = Some(sprm.byte()),
                // Numbers above mark lists that are switched off, or are of
                // another format.
                0x460B => {
                    let number = u32::from(sprm.word());
                    out.numbering.num_id = Some(if number < 0x7FF { number } else { 0 });
                }
                0x260A => out.numbering.level = Some(sprm.byte()).filter(|level| *level <= 8),
                0xC60D | CHANGE_TABS => change_tabs(&sprm, out),
                0x442D => out.background = Some(old_shading(sprm.word())),
                0xC64D => out.background = Some(shading(sprm.operand)),
                0x6424..=0x6428 => {
                    let line = old_border(sprm.operand);
                    set_border(out, sprm.code - 0x6424, line);
                }
                0xC64E..=0xC652 => set_border(out, sprm.code - 0xC64E, border(sprm.operand)),
                0x6629 | 0xC653 => {
                    let line = match sprm.code {
                        0x6629 => old_border(sprm.operand),
                        _ => border(sprm.operand),
                    };
                    if line.is_some_and(|line| line.width > Twips::ZERO) {
                        self.approximated("doc.border", "lines beside paragraphs are left out");
                    }
                }
                0x2470 if sprm.is_on() => {
                    self.approximated("doc.property", "indents are not mirrored on even pages");
                }

                0x2416 => marks.in_table = sprm.is_on(),
                0x2417 => marks.ends_row = sprm.is_on(),
                0x244B => marks.ends_inner_cell = sprm.is_on(),
                0x244C => marks.ends_inner_row = sprm.is_on(),
                0x6649 => marks.depth = u32::try_from(sprm.long().cast_signed()).ok(),
                0x664A => {
                    let depth = marks.depth.unwrap_or(0);
                    marks.depth = Some(depth.saturating_add_signed(sprm.long().cast_signed()));
                }
                0x8418 => marks.frame.x = Some(sprm.short()),
                0x8419 => marks.frame.y = Some(sprm.short()),
                0x841A => marks.frame.width = Some(sprm.short()),
                0x442B => marks.frame.height = Some(sprm.word()),
                0x842F => marks.frame.space[0] = Some(sprm.short()),
                0x842E => marks.frame.space[1] = Some(sprm.short()),
                0x261B => marks.frame.anchors = Some(sprm.byte()),
                0x2423 => marks.frame.wrap = Some(sprm.byte()),
                0x442C => marks.frame.drop_cap = Some(sprm.word()),
                0x443A => marks.frame.direction = Some(direction(sprm.word())),
                0xC63F | 0xC66F => marks.formatted = author_of_change(&sprm),
                _ => {}
            }
        }
        for (space, auto) in [&mut out.space_before, &mut out.space_after]
            .into_iter()
            .zip(auto)
        {
            if auto {
                *space = Some(ParagraphSpace::Auto);
            }
        }
    }
}

impl ParagraphMarks {
    /// Turns sides into the start and the end of lines that run from right to
    /// left.
    pub fn turn(&self, out: &mut ParagraphProps) {
        if self.sided_alignment {
            out.alignment = out.alignment.map(turned);
        }
        if self.sided_indents {
            std::mem::swap(&mut out.indent_start, &mut out.indent_end);
        }
    }
}

/// The alignment that takes the other side.
pub(crate) fn turned(alignment: Alignment) -> Alignment {
    match alignment {
        Alignment::Start => Alignment::End,
        Alignment::End => Alignment::Start,
        other => other,
    }
}

/// Character styles go by their number.
fn marks_style(out: &mut RunProps, number: u16) {
    out.style = Some(style_id(number));
}

/// Identifier of a style in the document model.
pub(crate) fn style_id(number: u16) -> String {
    number.to_string()
}

fn author_of_change(sprm: &Sprm) -> Option<u16> {
    sprm.is_on().then(|| u16_at(sprm.operand, 1))?
}

fn half_points(value: u16) -> Twips {
    Twips(i32::from(value.min(3276)) * 10)
}

fn space(sprm: &Sprm) -> ParagraphSpace {
    ParagraphSpace::Fixed(Twips(sprm.word().min(31680).into()))
}

fn set_border(out: &mut ParagraphProps, side: u16, line: Option<Border>) {
    let borders = &mut out.borders;
    let edge = match side {
        0 => &mut borders.top,
        1 => &mut borders.start,
        2 => &mut borders.bottom,
        3 => &mut borders.end,
        _ => &mut borders.inside_h,
    };
    *edge = line.or(*edge);
}

/// Stops that are removed, then those that are added (MS-DOC 2.9.181).
fn change_tabs(sprm: &Sprm, out: &mut ParagraphProps) {
    let list = sprm.operand;
    let removed = usize::from(u8_at(list, 0).unwrap_or(0));
    let position = |at| i16_at(list, at).map(|v| Twips(v.into()));
    for i in 0..removed {
        if let Some(position) = position(1 + 2 * i) {
            out.tabs.set(TabStop {
                position,
                align: TabAlign::Clear,
                leader: None,
            });
        }
    }
    // One of the two modifiers also tells how close a removed stop must be.
    let size = if sprm.code == CHANGE_TABS { 4 } else { 2 };
    let at = 1 + size * removed;
    let added = usize::from(u8_at(list, at).unwrap_or(0));
    for i in 0..added {
        let kind = u8_at(list, at + 1 + 2 * added + i);
        let (Some(position), Some(kind)) = (position(at + 1 + 2 * i), kind) else {
            break;
        };
        out.tabs.set(TabStop {
            position,
            align: match kind & 7 {
                1 => TabAlign::Center,
                2 => TabAlign::End,
                3 => TabAlign::Decimal,
                _ => TabAlign::Start,
            },
            leader: match kind >> 3 & 7 {
                1 => Some('.'),
                2 => Some('-'),
                3 | 4 => Some('_'),
                5 => Some('\u{B7}'),
                _ => None,
            },
        });
    }
}

fn underline(kind: u8, color: Option<Rgb>) -> Option<Underline> {
    let (pattern, heavy) = match kind {
        0 => return None,
        3 => (UnderlinePattern::Double, false),
        4 => (UnderlinePattern::Dotted, false),
        6 => (UnderlinePattern::Single, true),
        7 => (UnderlinePattern::Dashed, false),
        9 => (UnderlinePattern::DotDash, false),
        10 => (UnderlinePattern::DotDotDash, false),
        11 => (UnderlinePattern::Wave, false),
        20 => (UnderlinePattern::Dotted, true),
        23 => (UnderlinePattern::Dashed, true),
        25 => (UnderlinePattern::DotDash, true),
        26 => (UnderlinePattern::DotDotDash, true),
        27 => (UnderlinePattern::Wave, true),
        39 => (UnderlinePattern::LongDashed, false),
        43 => (UnderlinePattern::DoubleWave, false),
        55 => (UnderlinePattern::LongDashed, true),
        _ => (UnderlinePattern::Single, false),
    };
    Some(Underline {
        pattern,
        heavy,
        words: kind == 2,
        color,
    })
}

/// Direction of lines (MS-DOC 2.9.323).
pub(crate) fn direction(flow: u16) -> TextDirection {
    match flow {
        1 => TextDirection::Upright,
        3 => TextDirection::Up,
        5 => TextDirection::Down,
        _ => TextDirection::Horizontal,
    }
}

/// One of Word's 16 colours, or `None` for an automatic one.
pub(crate) fn palette(number: u8) -> Option<Rgb> {
    Some(match number {
        1 => Rgb(0, 0, 0),
        2 => Rgb(0, 0, 255),
        3 => Rgb(0, 255, 255),
        4 => Rgb(0, 255, 0),
        5 => Rgb(255, 0, 255),
        6 => Rgb(255, 0, 0),
        7 => Rgb(255, 255, 0),
        8 => Rgb(255, 255, 255),
        9 => Rgb(0, 0, 128),
        10 => Rgb(0, 128, 128),
        11 => Rgb(0, 128, 0),
        12 => Rgb(128, 0, 128),
        13 => Rgb(128, 0, 0),
        14 => Rgb(128, 128, 0),
        15 => Rgb(128, 128, 128),
        16 => Rgb(192, 192, 192),
        _ => return None,
    })
}

/// A colour in four bytes, or `None` for an automatic one.
pub(crate) fn color(bytes: &[u8]) -> Option<Rgb> {
    match bytes {
        [r, g, b, 0, ..] => Some(Rgb(*r, *g, *b)),
        _ => None,
    }
}

/// Background with a pattern, which becomes the mean of its colours.
fn pattern(number: u16, front: Option<Rgb>, back: Option<Rgb>) -> Option<Rgb> {
    // Percentages after the first patterns.
    const SHARES: [f32; 13] = [
        5.0, 10.0, 20.0, 25.0, 30.0, 40.0, 50.0, 60.0, 70.0, 75.0, 80.0, 90.0, 33.3,
    ];
    const MORE: [f32; 27] = [
        2.5, 7.5, 12.5, 15.0, 17.5, 22.5, 27.5, 32.5, 35.0, 37.5, 42.5, 45.0, 47.5, 52.5, 55.0,
        57.5, 62.5, 65.0, 67.5, 72.5, 77.5, 82.5, 85.0, 87.5, 92.5, 95.0, 97.5,
    ];
    let share = match number {
        0 => return back,
        1 => 100.0,
        2..=25 => SHARES[usize::from(number - 2).min(12)],
        35..=61 => MORE[usize::from(number - 35)],
        _ => return None,
    };
    let front = front.unwrap_or(Rgb(0, 0, 0));
    let back = back.unwrap_or(Rgb(255, 255, 255));
    Some(front.mix(back, share / 100.0))
}

/// Shading with two colours and a pattern (`Shd` in MS-DOC 2.9.247).
pub(crate) fn shading(bytes: &[u8]) -> Option<Rgb> {
    let number = u16_at(bytes, 8)?;
    pattern(number, color(&bytes[..4]), color(&bytes[4..8]))
}

/// The same in Word 97, with colours of the palette.
pub(crate) fn old_shading(value: u16) -> Option<Rgb> {
    let part = |shift: u16| palette((value >> shift & 0x1F) as u8);
    pattern(value >> 10, part(0), part(5))
}

/// A line around something (`Brc` in MS-DOC 2.9.17). `None` means that nothing
/// is said about it, and no width that there is none.
pub(crate) fn border(bytes: &[u8]) -> Option<Border> {
    let [_, _, _, _, size, kind, space, _, ..] = *bytes else {
        return None;
    };
    line(kind, size, color(bytes), space)
}

/// The same in Word 97, with a colour of the palette (`Brc80`).
pub(crate) fn old_border(bytes: &[u8]) -> Option<Border> {
    let [size, kind, number, space, ..] = *bytes else {
        return None;
    };
    line(kind, size, palette(number), space)
}

fn line(kind: u8, size: u8, color: Option<Rgb>, space: u8) -> Option<Border> {
    let (style, width) = match kind {
        0 => (BorderStyle::Single, Twips::ZERO),
        0xFF => return None,
        // Borders of pictures around pages, whose size is in points.
        64.. => (
            BorderStyle::Single,
            Twips(i32::from(size.clamp(1, 31)) * 20),
        ),
        _ => BorderStyle::of_word(kind, size.into())?,
    };
    Some(Border {
        style,
        width,
        color: color.unwrap_or(Rgb(0, 0, 0)),
        space: Twips(i32::from(space & 0x1F) * 20),
    })
}

/// Tag of a Windows language. The layout needs its first part, and the region
/// only for Chinese.
pub(crate) fn language(number: u16) -> Option<&'static str> {
    Some(match (number & 0x3FF, number) {
        (_, 0x0404 | 0x0C04 | 0x1404) => "zh-TW",
        (0x04, _) => "zh-CN",
        (0x01, _) => "ar",
        (0x02, _) => "bg",
        (0x03, _) => "ca",
        (0x05, _) => "cs",
        (0x06, _) => "da",
        (0x07, _) => "de",
        (0x08, _) => "el",
        (0x09, 0x0809) => "en-GB",
        (0x09, _) => "en-US",
        (0x0A, _) => "es",
        (0x0B, _) => "fi",
        (0x0C, _) => "fr",
        (0x0D, _) => "he",
        (0x0E, _) => "hu",
        (0x0F, _) => "is",
        (0x10, _) => "it",
        (0x11, _) => "ja",
        (0x12, _) => "ko",
        (0x13, _) => "nl",
        (0x14, 0x0814) => "nn",
        (0x14, _) => "nb",
        (0x15, _) => "pl",
        (0x16, 0x0816) => "pt-PT",
        (0x16, _) => "pt-BR",
        (0x18, _) => "ro",
        (0x19, _) => "ru",
        (0x1A, 0x041A | 0x101A) => "hr",
        (0x1A, _) => "sr",
        (0x1B, _) => "sk",
        (0x1C, _) => "sq",
        (0x1D, _) => "sv",
        (0x1E, _) => "th",
        (0x1F, _) => "tr",
        (0x22, _) => "uk",
        (0x23, _) => "be",
        (0x24, _) => "sl",
        (0x25, _) => "et",
        (0x26, _) => "lv",
        (0x27, _) => "lt",
        (0x2A, _) => "vi",
        (0x2D, _) => "eu",
        (0x2F, _) => "mk",
        (0x36, _) => "af",
        (0x37, _) => "ka",
        (0x39, _) => "hi",
        (0x56, _) => "gl",
        _ => return None,
    })
}
