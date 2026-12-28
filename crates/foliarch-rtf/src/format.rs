//! Formatting of characters and paragraphs.

use foliarch_core::Twips;
use foliarch_core::flow::FrameProps;
use foliarch_core::word::{
    self, Alignment, Border, BorderStyle, Color, Emphasis, LineAlign, LineHeight, LineRule,
    ParagraphProps, ParagraphSpace, Relief, Rgb, RunProps, TabAlign, TabStop, TextDirection,
    Underline, UnderlinePattern, VerticalAlign,
};

use crate::font::{Coding, Tables};
use crate::list::OldList;

/// Longest length: that of a side of the largest page in Word.
const MAX_LENGTH: i32 = 31_680;
/// Most tab stops of a paragraph, as in Word.
const MAX_TABS: usize = 64;

pub(crate) fn length(value: i32) -> Twips {
    Twips(value.clamp(-MAX_LENGTH, MAX_LENGTH))
}

/// Background with a pattern of two colours.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Shade {
    /// Share of the first colour in hundredths of a percent.
    share: Option<i32>,
    front: i32,
    back: Option<i32>,
}

impl Shade {
    /// Reads the word for a part, after what it belongs to: `shdng`, `cfpat` or
    /// `cbpat`.
    pub fn word(&mut self, part: &str, value: i32) -> bool {
        match part {
            "shdng" => self.share = Some(value),
            "cfpat" => self.front = value,
            "cbpat" => self.back = Some(value),
            // Patterns of lines are as dark as these shares.
            _ if part.starts_with("bgdk") => self.share = Some(5000),
            _ if part.starts_with("bg") => self.share = Some(2500),
            _ => return false,
        }
        true
    }

    pub fn color(&self, tables: &Tables) -> Option<Rgb> {
        let back = self.back.and_then(|back| tables.color(back));
        match self.share.unwrap_or(0).clamp(0, 10_000) {
            0 => back,
            share => {
                let front = tables.color(self.front).unwrap_or(Rgb(0, 0, 0));
                let back = back.unwrap_or(Rgb(255, 255, 255));
                Some(front.mix(back, share as f32 / 10_000.0))
            }
        }
    }
}

/// A line around something.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Line {
    /// Number of its style in the binary format, which is zero for no line.
    kind: Option<u8>,
    width: i32,
    color: i32,
    space: i32,
}

impl Line {
    pub fn word(&mut self, name: &str, value: Option<i32>) -> bool {
        let number = value.unwrap_or(0);
        let kind = match name {
            "brdrw" => {
                self.width = number;
                return true;
            }
            "brdrcf" => {
                self.color = number;
                return true;
            }
            "brsp" => {
                self.space = number;
                return true;
            }
            "brdrnone" | "brdrnil" => 0,
            "brdrs" => 1,
            "brdrth" => 2,
            "brdrdb" => 3,
            "brdrhair" => 5,
            "brdrdot" => 6,
            "brdrdash" => 7,
            "brdrdashd" => 8,
            "brdrdashdd" => 9,
            "brdrtriple" => 10,
            "brdrtnthsg" => 11,
            "brdrthtnsg" => 12,
            "brdrtnthtnsg" => 13,
            "brdrtnthmg" => 14,
            "brdrthtnmg" => 15,
            "brdrtnthtnmg" => 16,
            "brdrtnthlg" => 17,
            "brdrthtnlg" => 18,
            "brdrtnthtnlg" => 19,
            "brdrwavy" => 20,
            "brdrwavydb" => 21,
            "brdrdashsm" => 22,
            "brdrdashdotstr" => 23,
            "brdremboss" => 24,
            "brdrengrave" => 25,
            "brdroutset" => 26,
            "brdrinset" => 27,
            _ => return false,
        };
        self.kind = Some(kind);
        true
    }

    /// The border, or `None` if nothing is said about one.
    pub fn border(&self, tables: &Tables) -> Option<Border> {
        let (style, width) = match self.kind? {
            0 => (BorderStyle::Single, Twips::ZERO),
            // Eighths of a point.
            kind => BorderStyle::of_word(kind, self.width.clamp(0, 640) * 2 / 5)?,
        };
        Some(Border {
            style,
            width,
            color: tables.color(self.color).unwrap_or(Rgb(0, 0, 0)),
            space: Twips(self.space.clamp(0, 620)),
        })
    }
}

/// Which text the next words for fonts and sizes are about. Word writes them
/// twice, for one direction after `\rtlch` and for the other after `\ltrch`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Direction {
    #[default]
    Any,
    LeftFirst,
    RightFirst,
    /// The second of a pair is that of the text itself.
    Left,
    Right,
}

/// Formatting of characters.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunState {
    props: RunProps,
    direction: Direction,
    /// Whether words for fonts are about East Asian text.
    is_east_asian: bool,
    shade: Shade,
    highlight: Option<i32>,
    border: Option<Line>,
    pub coding: Coding,
    /// Whether the text was inserted, deleted or formatted, and by whom.
    pub inserted: Option<i32>,
    pub deleted: Option<i32>,
    pub formatted: Option<i32>,
}

impl RunState {
    /// Formatting that says nothing.
    pub fn empty(tables: &Tables) -> Self {
        Self {
            props: RunProps::default(),
            direction: Direction::Any,
            is_east_asian: false,
            shade: Shade::default(),
            highlight: None,
            border: None,
            coding: tables.coding,
            inserted: None,
            deleted: None,
            formatted: None,
        }
    }

    /// Formatting of text that has none of its own.
    pub fn plain(tables: &Tables) -> Self {
        let font = tables.fonts.get(&tables.default_font);
        let name = font.map(|font| font.name.clone());
        let name = name.filter(|name| !name.is_empty());
        Self {
            props: RunProps {
                font: name.or_else(|| Some("Times New Roman".into())),
                size: Some(Twips(240)),
                ..Default::default()
            },
            coding: tables.coding_of(tables.default_font),
            ..Self::empty(tables)
        }
    }

    /// The properties with what follows from others.
    pub fn props(&self, tables: &Tables) -> RunProps {
        let mut out = self.props.clone();
        let font = &out.font;
        out.font_east_asia = out.font_east_asia.or_else(|| font.clone());
        out.font_complex = out.font_complex.or_else(|| font.clone());
        out.size_complex = out.size_complex.or(out.size);
        out.bold_complex = out.bold_complex.or(out.bold);
        out.italic_complex = out.italic_complex.or(out.italic);
        let highlight = self.highlight.and_then(|number| tables.color(number));
        let back = highlight.or_else(|| self.shade.color(tables));
        out.background = back.map(Some);
        out.border = self.border.and_then(|line| line.border(tables));
        out
    }

    /// Starts a line around the characters.
    pub fn start_border(&mut self) {
        self.border = Some(Line::default());
    }

    pub fn border_word(&mut self, name: &str, value: Option<i32>) -> bool {
        self.border.get_or_insert_default().word(name, value)
    }

    /// Reads a word, and tells whether it is one for characters.
    pub fn word(&mut self, name: &str, value: Option<i32>, tables: &Tables) -> bool {
        let is_on = value != Some(0);
        let on = Some(is_on);
        let number = value.unwrap_or(0);
        let props = &mut self.props;
        // Words for the other direction start with this letter.
        let (own, is_other) = match name {
            "af" | "afs" | "ab" | "ai" => (&name[1..], true),
            _ => (name, false),
        };
        let is_complex = match self.direction {
            Direction::Any => is_other && !self.is_east_asian,
            Direction::LeftFirst | Direction::Left => false,
            Direction::RightFirst | Direction::Right => true,
        };
        match own {
            "ltrch" => {
                self.is_east_asian = false;
                self.direction = match self.direction {
                    Direction::RightFirst => Direction::Left,
                    _ => Direction::LeftFirst,
                };
            }
            "rtlch" => {
                self.is_east_asian = false;
                self.direction = match self.direction {
                    Direction::LeftFirst => Direction::Right,
                    _ => Direction::RightFirst,
                };
            }
            "loch" | "hich" => {
                self.is_east_asian = false;
                if self.direction == Direction::Any {
                    self.direction = Direction::Left;
                }
            }
            "dbch" => self.is_east_asian = true,
            "f" => {
                let font = tables.fonts.get(&number).map(|font| font.name.clone());
                if let Some(font) = font.filter(|font| !font.is_empty()) {
                    let place = match (self.is_east_asian, is_complex) {
                        (true, _) => &mut props.font_east_asia,
                        (_, true) => &mut props.font_complex,
                        _ => &mut props.font,
                    };
                    *place = Some(font);
                }
                if !is_other {
                    self.coding = tables.coding_of(number);
                }
            }
            "fs" if number > 0 => {
                let size = Some(Twips(number.min(3276) * 10));
                match is_complex {
                    true => props.size_complex = size,
                    false => props.size = size,
                }
            }
            "b" if is_complex => props.bold_complex = on,
            "b" => props.bold = on,
            "i" if is_complex => props.italic_complex = on,
            "i" => props.italic = on,
            "strike" => props.strike = on,
            "striked" => props.double_strike = on,
            "outl" => props.outline = on,
            "shad" => props.shadow = on,
            "scaps" => props.small_caps = on,
            "caps" => props.caps = on,
            "v" => props.hidden = on,
            "embo" => props.relief = Some(relief(is_on, Relief::Embossed)),
            "impr" => props.relief = Some(relief(is_on, Relief::Engraved)),
            "accnone" => props.emphasis = Some(Emphasis::None),
            "accdot" => props.emphasis = Some(Emphasis::Dot),
            "acccomma" => props.emphasis = Some(Emphasis::Comma),
            "acccircle" => props.emphasis = Some(Emphasis::Circle),
            "accunderdot" => props.emphasis = Some(Emphasis::DotBelow),
            "super" => props.vertical_align = Some(raised(is_on, VerticalAlign::Superscript)),
            "sub" => props.vertical_align = Some(raised(is_on, VerticalAlign::Subscript)),
            "nosupersub" => props.vertical_align = Some(VerticalAlign::Baseline),
            "up" => props.raise = Some(Twips(value.unwrap_or(6).clamp(-3276, 3276) * 10)),
            "dn" => props.raise = Some(Twips(value.unwrap_or(6).clamp(-3276, 3276) * -10)),
            // In quarters of a point. The same in twips follows.
            "expnd" => props.spacing = Some(length(number.saturating_mul(5))),
            "expndtw" => props.spacing = Some(length(number)),
            "kerning" => props.kerning = Some(number != 0),
            "charscalex" => {
                let is_legal = (1..=600).contains(&number);
                props.scale = Some(if is_legal { number as u16 } else { 100 });
            }
            "cf" => props.color = Some(tables.color(number).map_or(Color::Auto, Color::Rgb)),
            "highlight" => self.highlight = Some(number),
            // Word never read this one.
            "cb" => self.shade.back = Some(number),
            "ulc" => {
                if let Some(Some(line)) = &mut props.underline {
                    line.color = tables.color(number);
                }
            }
            "lang" | "langnp" => {
                let language = u16::try_from(number).ok().and_then(word::language);
                props.language = language.map(Into::into).or(props.language.take());
            }
            "langfe" | "langfenp" => {
                let language = u16::try_from(number).ok().and_then(word::language);
                let place = &mut props.language_east_asia;
                *place = language.map(Into::into).or(place.take());
            }
            "revised" => self.inserted = is_on.then_some(self.inserted.unwrap_or(0)),
            "deleted" => self.deleted = is_on.then_some(self.deleted.unwrap_or(0)),
            "revauth" => self.inserted = Some(number),
            "revauthdel" => self.deleted = Some(number),
            "crauth" => self.formatted = Some(number),
            _ => {
                if let Some(line) = underline(own, is_on) {
                    let color = props.underline.flatten().and_then(|line| line.color);
                    props.underline = Some(line.map(|line| Underline { color, ..line }));
                    return true;
                }
                return own
                    .strip_prefix("ch")
                    .is_some_and(|part| self.shade.word(part, number));
            }
        }
        true
    }
}

fn relief(is_on: bool, own: Relief) -> Relief {
    if is_on { own } else { Relief::None }
}

fn raised(is_on: bool, own: VerticalAlign) -> VerticalAlign {
    if is_on { own } else { VerticalAlign::Baseline }
}

/// The line that a word stands for, or `None` if it is not one for lines.
fn underline(name: &str, is_on: bool) -> Option<Option<Underline>> {
    let (pattern, heavy) = match name {
        "ulnone" => return Some(None),
        "ul" | "ulw" => (UnderlinePattern::Single, false),
        "ulth" => (UnderlinePattern::Single, true),
        "uldb" => (UnderlinePattern::Double, false),
        "uld" => (UnderlinePattern::Dotted, false),
        "ulthd" => (UnderlinePattern::Dotted, true),
        "uldash" => (UnderlinePattern::Dashed, false),
        "ulthdash" => (UnderlinePattern::Dashed, true),
        "ulldash" => (UnderlinePattern::LongDashed, false),
        "ulthldash" => (UnderlinePattern::LongDashed, true),
        "uldashd" => (UnderlinePattern::DotDash, false),
        "ulthdashd" => (UnderlinePattern::DotDash, true),
        "uldashdd" => (UnderlinePattern::DotDotDash, false),
        "ulthdashdd" => (UnderlinePattern::DotDotDash, true),
        "ulwave" => (UnderlinePattern::Wave, false),
        "ulhwave" => (UnderlinePattern::Wave, true),
        "ululdbwave" => (UnderlinePattern::DoubleWave, false),
        _ => return None,
    };
    let line = Underline {
        pattern,
        heavy,
        words: name == "ulw",
        color: None,
    };
    Some(is_on.then_some(line))
}

/// Formatting of a paragraph.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ParagraphState {
    props: ParagraphProps,
    pub style: i32,
    /// Indents of the left and right side, and of the start and the end.
    sides: [i32; 2],
    ends: [Option<i32>; 2],
    /// Height of the lines, and whether it is a multiple.
    height: (i32, bool),
    shade: Shade,
    borders: [Option<Line>; 5],
    /// Alignment and leader of the next tab stop.
    tab: Option<TabAlign>,
    leader: Option<char>,
    in_table: bool,
    depth: Option<u32>,
    pub list: Option<i32>,
    level: u8,
    /// A list by the words of Word 95.
    pub old_list: Option<OldList>,
    pub frame: FrameProps,
    /// Whether single lines at the edges of pages are avoided.
    widows: Option<bool>,
    pub formatted: Option<i32>,
}

impl ParagraphState {
    /// Tables around the paragraph.
    pub fn depth(&self) -> u32 {
        match self.depth {
            Some(depth) => depth.max(self.in_table.into()),
            None => self.in_table.into(),
        }
    }

    /// The properties in full, since what a paragraph does not say has the
    /// default value and not that of its style. `has_list` tells whether its
    /// list exists.
    pub fn props(&self, tables: &Tables, widows: bool, has_list: bool) -> ParagraphProps {
        let mut out = self.props.clone();
        let is_rtl = out.rtl == Some(true);
        let mut sides = self.sides;
        // The alignment names a side, not the start or the end of the line.
        let alignment = out.alignment.unwrap_or(Alignment::Start);
        out.alignment = Some(match alignment {
            Alignment::Start if is_rtl && self.props.alignment.is_some() => Alignment::End,
            Alignment::End if is_rtl => Alignment::Start,
            other => other,
        });
        if is_rtl {
            sides.swap(0, 1);
        }
        out.indent_start = Some(length(self.ends[0].unwrap_or(sides[0])));
        out.indent_end = Some(length(self.ends[1].unwrap_or(sides[1])));
        out.first_line = out.first_line.or(Some(Twips::ZERO));
        let none = Some(ParagraphSpace::Fixed(Twips::ZERO));
        out.space_before = out.space_before.or(none);
        out.space_after = out.space_after.or(none);
        out.line_height = match self.height {
            (0, _) => LineHeight::default(),
            (height, true) => LineHeight {
                height: Some(length(height.saturating_abs())),
                rule: Some(LineRule::Multiple),
            },
            (height, false) => LineHeight {
                height: Some(length(height.saturating_abs())),
                rule: Some(match height < 0 {
                    true => LineRule::Exact,
                    false => LineRule::AtLeast,
                }),
            },
        };
        out.style = Some(self.style.to_string());
        out.widow_control = Some(self.widows.unwrap_or(widows));
        out.background = self.shade.color(tables).map(Some);
        let borders = self.borders.map(|line| line?.border(tables));
        let [left, right] = match is_rtl {
            true => [borders[3], borders[1]],
            false => [borders[1], borders[3]],
        };
        out.borders.top = borders[0];
        out.borders.start = left;
        out.borders.bottom = borders[2];
        out.borders.end = right;
        out.borders.inside_h = borders[4];
        if has_list && let Some(list) = self.list {
            out.numbering.num_id = u32::try_from(list).ok();
            out.numbering.level = Some(self.level);
        }
        out
    }

    /// Starts lines around the paragraph: at the top, left, bottom, right or
    /// between paragraphs.
    pub fn start_borders(&mut self, edges: std::ops::Range<usize>) {
        self.borders[edges].fill(Some(Line::default()));
    }

    pub fn border_word(
        &mut self,
        edges: std::ops::Range<usize>,
        name: &str,
        value: Option<i32>,
    ) -> bool {
        let lines = self.borders[edges].iter_mut();
        let read = |line: &mut Option<Line>| line.get_or_insert_default().word(name, value);
        lines.map(read).fold(false, |all, own| all | own)
    }

    /// Reads a word, and tells whether it is one for paragraphs.
    pub fn word(&mut self, name: &str, value: Option<i32>) -> bool {
        let is_on = value != Some(0);
        let on = Some(is_on);
        let number = value.unwrap_or(0);
        let props = &mut self.props;
        let space = Some(ParagraphSpace::Fixed(length(number.max(0))));
        match name {
            "s" => self.style = number,
            "ql" => props.alignment = Some(Alignment::Start),
            "qc" => props.alignment = Some(Alignment::Center),
            "qr" => props.alignment = Some(Alignment::End),
            "qj" | "qk" => props.alignment = Some(Alignment::Justify),
            "qd" | "qt" => props.alignment = Some(Alignment::Distribute),
            "li" => self.sides[0] = number,
            "ri" => self.sides[1] = number,
            "lin" => self.ends[0] = value,
            "rin" => self.ends[1] = value,
            "fi" => props.first_line = Some(length(number)),
            "sb" if props.space_before != Some(ParagraphSpace::Auto) => props.space_before = space,
            "sa" if props.space_after != Some(ParagraphSpace::Auto) => props.space_after = space,
            "sbauto" if is_on => props.space_before = Some(ParagraphSpace::Auto),
            "saauto" if is_on => props.space_after = Some(ParagraphSpace::Auto),
            "sl" => self.height.0 = number,
            "slmult" => self.height.1 = number == 1,
            "contextualspace" => props.contextual_spacing = Some(true),
            "keep" => props.keep_lines = on,
            "keepn" => props.keep_next = on,
            "pagebb" => props.page_break_before = on,
            "widctlpar" => self.widows = on,
            "nowidctlpar" => self.widows = Some(false),
            "hyphpar" => props.no_hyphens = Some(!is_on),
            "noline" => props.no_line_numbers = on,
            "nosnaplinegrid" => props.snap_to_grid = Some(false),
            "nowwrap" => props.break_words = Some(true),
            "nooverflow" => props.hang_punctuation = Some(false),
            "aspalpha" => props.space_letters = on,
            "aspnum" => props.space_digits = on,
            "outlinelevel" => props.outline_level = u8::try_from(number).ok().filter(|v| *v < 9),
            "rtlpar" => props.rtl = Some(true),
            "ltrpar" => props.rtl = None,
            "faauto" | "fafixed" => props.line_align = None,
            "fahang" => props.line_align = Some(LineAlign::Top),
            "facenter" => props.line_align = Some(LineAlign::Center),
            "faroman" => props.line_align = Some(LineAlign::Baseline),
            "favar" => props.line_align = Some(LineAlign::Bottom),
            "ls" => self.list = value,
            "ilvl" => self.level = number.clamp(0, 8) as u8,
            "intbl" => self.in_table = is_on,
            "itap" => self.depth = u32::try_from(number).ok(),
            "tql" => self.tab = Some(TabAlign::Start),
            "tqr" => self.tab = Some(TabAlign::End),
            "tqc" => self.tab = Some(TabAlign::Center),
            "tqdec" => self.tab = Some(TabAlign::Decimal),
            "tldot" => self.leader = Some('.'),
            "tlmdot" => self.leader = Some('\u{B7}'),
            "tlhyph" => self.leader = Some('-'),
            "tlul" | "tlth" => self.leader = Some('_'),
            "tleq" => self.leader = Some('='),
            // A bar has no text at it.
            "tb" => (self.tab, self.leader) = (None, None),
            "tx" => {
                let stop = TabStop {
                    position: length(number),
                    align: self.tab.take().unwrap_or(TabAlign::Start),
                    leader: self.leader.take(),
                };
                if props.tabs.active().count() < MAX_TABS {
                    props.tabs.set(stop);
                }
            }
            "prauth" => self.formatted = Some(number),
            "shading" => self.shade.share = Some(number),
            _ => return self.shade.word(name, number) || self.frame_word(name, number),
        }
        true
    }

    /// Reads a word about a place outside of the text.
    fn frame_word(&mut self, name: &str, value: i32) -> bool {
        let Twips(value) = length(value);
        let frame = &mut self.frame;
        let anchors = frame.anchors.unwrap_or(0);
        let horizontal = |anchor: u8| Some(anchors & 0x3F | anchor << 6);
        let vertical = |anchor: u8| Some(anchors & 0xCF | anchor << 4);
        match name {
            "phmrg" => frame.anchors = horizontal(1),
            "phpg" => frame.anchors = horizontal(2),
            "phcol" => frame.anchors = horizontal(0),
            "pvmrg" => frame.anchors = vertical(0),
            "pvpg" => frame.anchors = vertical(1),
            "pvpara" => frame.anchors = vertical(2),
            "posx" | "posnegx" => frame.x = Some(value),
            "posy" | "posnegy" => frame.y = Some(value),
            "posxl" => frame.x = Some(0),
            "posxc" => frame.x = Some(-4),
            "posxr" => frame.x = Some(-8),
            "posxi" => frame.x = Some(-12),
            "posxo" => frame.x = Some(-16),
            "posyil" => frame.y = Some(0),
            "posyt" => frame.y = Some(-4),
            "posyc" => frame.y = Some(-8),
            "posyb" => frame.y = Some(-12),
            "posyin" => frame.y = Some(-16),
            "posyout" => frame.y = Some(-20),
            "absw" => frame.width = Some(value),
            // A positive height is the least one.
            "absh" => {
                let height = value.unsigned_abs().min(0x7FFF) as u16;
                frame.height = Some(height | if value > 0 { 0x8000 } else { 0 });
            }
            "dxfrtext" => frame.space = [Some(value); 2],
            "dfrmtxtx" => frame.space[0] = Some(value),
            "dfrmtxty" => frame.space[1] = Some(value),
            "nowrap" => frame.wrap = Some(1),
            "wraparound" => frame.wrap = Some(2),
            "wraptight" => frame.wrap = Some(4),
            "wrapthrough" => frame.wrap = Some(5),
            "wrapdefault" => frame.wrap = Some(0),
            "dropcapli" => {
                let kind = frame.drop_cap.unwrap_or(0) & 7;
                frame.drop_cap = Some(kind | (value.clamp(0, 10) as u16) << 3);
            }
            "dropcapt" => {
                let lines = frame.drop_cap.unwrap_or(0) & !7;
                frame.drop_cap = Some(lines | value.clamp(0, 2) as u16);
            }
            "frmtxlrtb" => frame.direction = Some(TextDirection::Horizontal),
            "frmtxtbrl" => frame.direction = Some(TextDirection::Down),
            "frmtxbtlr" => frame.direction = Some(TextDirection::Up),
            "frmtxtbrlv" => frame.direction = Some(TextDirection::Upright),
            _ => return false,
        }
        frame.anchors = frame.anchors.or(Some(0));
        true
    }
}
