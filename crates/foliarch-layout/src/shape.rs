//! Converts the runs of a paragraph into measured, breakable atoms.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::word::{
    Border, BreakKind, Color, EdgeTab, FieldKind, FontHint, Hyphenation, Inline, LinkTarget,
    NumberFormat, Relief, Rgb, Run, RunProps, TabStops, Underline, VerticalAlign,
};
use foliarch_core::{DiagnosticKind, Diagnostics, Result};
use harfrust::{Buffer, Direction, Feature, Tag};
use hypher::Lang;
use unicode_bidi::{BidiInfo, Level};
use unicode_linebreak::{BreakClass, break_property, linebreaks};

use crate::display::Glyph;
use crate::drawing::Object;
use crate::emphasis::Marks;
use crate::flow::visible;
use crate::fonts::{FontId, FontSet, TextLine};
use crate::math::{InlinePiece, Start};
use crate::symbols::{SymbolFont, lookalike};

/// Size of superscript and subscript text (`DFLT_ESC_PROP` in Writer).
const SCRIPT_SCALE: f32 = 0.58;
/// Size of the capitals that stand for lowercase letters in small capitals.
const SMALL_CAPS_SCALE: f32 = 0.8;
/// Marks a line break in paragraph text; bidi keeps it inside the paragraph.
const LINE_SEPARATOR: char = '\u{2028}';
const OBJECT: char = '\u{FFFC}';
/// Stands for a piece of an equation, which text joins like a word.
const EQUATION: char = 'x';
pub(crate) const SOFT_HYPHEN: char = '\u{AD}';
/// Letters of the shortest word that is divided, as in LibreOffice.
const MIN_WORD: usize = 5;

/// Formatting shared by a range of atoms.
#[derive(Clone, Debug)]
pub(crate) struct TextStyle {
    pub size: f32,
    pub color: Color,
    /// From 0, invisible, to 1.
    pub opacity: f32,
    pub background: Option<Rgb>,
    pub underline: Option<Underline>,
    /// Number of lines through the text.
    pub strikes: u8,
    /// Position of lines below and through text.
    pub lines: [TextLine; 2],
    pub outline: bool,
    pub shadow: bool,
    pub relief: Relief,
    pub emphasis: Option<Marks>,
    pub border: Option<Border>,
    /// Width of characters compared with their natural one.
    pub stretch: f32,
    /// Distance of the baseline above that of the line.
    pub raise: f32,
    pub link: Option<Arc<LinkTarget>>,
    /// Name of the text in the structure of the document, or zero.
    pub tag: u32,
    /// Whether the text has tracked changes.
    pub changed: bool,
    /// Height above the baseline and total height the text gives its line.
    pub ascent: i32,
    pub height: i32,
}

#[derive(Clone, Debug)]
pub(crate) enum AtomKind {
    /// A cluster of glyphs that cannot be divided.
    Glyphs(Range<usize>),
    /// A blank, which may hang past the end of a line.
    Space(Range<usize>),
    /// Invisible unless the line ends here; the glyphs draw the hyphen.
    SoftHyphen(Range<usize>, f32),
    /// The same where the text has no hyphen but its language allows one.
    AutoHyphen(Range<usize>, f32),
    /// A tab, to an edge of the column if set.
    Tab(Option<EdgeTab>),
    /// The start or end of a box around text.
    Edge {
        opens: bool,
    },
    /// Ends the line, and moves the next one below objects if set.
    Break(bool),
    Object(Rc<Object>),
    /// A part of an equation, or ruby.
    Piece(Rc<InlinePiece>),
}

/// The smallest piece of a line, in logical order.
#[derive(Clone, Debug)]
pub(crate) struct Atom {
    pub kind: AtomKind,
    pub text: Range<usize>,
    pub style: usize,
    pub font: FontId,
    pub level: Level,
    pub width: f32,
    /// Whether a line may start with this atom.
    pub break_before: bool,
    /// Whether it is a character that stands upright in a vertical line.
    pub upright: bool,
    /// Space between it and the next atom in the same line.
    pub gap: f32,
    /// Shares of the space that justification adds after it.
    pub shares: u8,
    /// Whether it may stand past the end of a line.
    pub hangs: bool,
}

/// A paragraph ready for line breaking.
pub(crate) struct ShapedText {
    pub text: Arc<str>,
    pub styles: Vec<TextStyle>,
    pub atoms: Vec<Atom>,
    pub glyphs: Vec<Glyph>,
    /// Width of the list label, without the separator after it.
    pub label_width: f32,
    /// Number of atoms in the list label and its separator.
    pub label_atoms: usize,
    /// Glyphs of tab leaders, by style and character, and blanks where text that is read has
    /// a tab or a line ends.
    pub leaders: HashMap<(usize, char), Glyph>,
    /// Notes with the end of the text they belong to.
    pub notes: Vec<(usize, usize)>,
}

impl ShapedText {
    /// Room for the end of a box around text that a line end adds next to an
    /// atom, because the box goes on in another line.
    pub fn cut_edge(&self, atom: usize) -> f32 {
        match self.atoms.get(atom) {
            Some(atom) if !matches!(atom.kind, AtomKind::Edge { .. }) => {
                let border = self.styles[atom.style].border;
                border.map_or(0, |border| border.width.0 + border.space.0) as f32
            }
            _ => 0.0,
        }
    }
}

/// Values of computed fields where a paragraph is placed.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FieldValues {
    pub page: u32,
    pub page_format: NumberFormat,
    pub page_count: u32,
}

/// Which of a run's three fonts a character uses.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Script {
    Latin,
    EastAsian,
    Complex,
}

/// Whether a text needs more than one of the three fonts of a run.
pub(crate) fn mixes_scripts(text: &str) -> bool {
    let mut scripts = text.chars().filter_map(Script::of);
    let first = scripts.next();
    scripts.any(|script| Some(script) != first)
}

impl Script {
    /// The script of a character, unless several share it.
    fn of(c: char) -> Option<Self> {
        match u32::from(c) {
            0x1100..=0x11FF
            | 0x2E80..=0xA4CF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7FF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x3FFFF => Some(Self::EastAsian),
            0x0590..=0x0FFF | 0x1780..=0x17FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC => {
                Some(Self::Complex)
            }
            0x2071 | 0x207F | 0x2090..=0x209C | 0x2126 | 0x212A | 0x212B => Some(Self::Latin),
            0x20 | 0xA0 | 0xB2 | 0xB3 | 0xB9 | 0x2C7 | 0x2CA | 0x2CB | 0x2D9 => None,
            0x2000..=0x2BFF | 0x2E00..=0x2E7F | 0xE000..=0xF8FF | 0x1F000..=0x1FAFF => None,
            _ if joins_previous(c) => None,
            _ => Some(Self::Latin),
        }
    }

    /// The script whose font a shared character gets because the file asks for
    /// it. Spaces are always as wide as the text around them has them.
    fn hinted(c: char, hint: Option<FontHint>) -> Option<Self> {
        match hint? {
            _ if matches!(c, ' ' | '\u{A0}') || joins_previous(c) => None,
            FontHint::None => None,
            FontHint::EastAsian => Some(Self::EastAsian),
            FontHint::Complex => Some(Self::Complex),
        }
    }

    /// The formatting for text of this script, in the fields for Latin text.
    fn props(self, props: &RunProps) -> RunProps {
        let mut out = props.clone();
        match self {
            Self::Latin => {}
            Self::EastAsian => {
                out.font = props.font_east_asia.clone().or(out.font);
            }
            Self::Complex => {
                out.font = props.font_complex.clone().or(out.font);
                out.size = props.size_complex.or(out.size);
                out.bold = props.bold_complex;
                out.italic = props.italic_complex;
            }
        }
        out
    }
}

/// A range of text with one style, before fonts are assigned.
struct Span {
    text: Range<usize>,
    style: usize,
    special: Option<AtomKind>,
}

struct SpanStyle {
    font: FontId,
    /// Whether it is the style of East Asian characters.
    is_east_asian: bool,
    writing: Option<EastAsian>,
    bold: bool,
    italic: bool,
    spacing: f32,
    kerning: bool,
    /// Whose rules divide words.
    language: Option<Lang>,
}

/// What decides how a paragraph's text is divided.
#[derive(Clone, Copy)]
pub(crate) struct TextFlow<'a> {
    pub rtl: bool,
    pub tabs: &'a TabStops,
    /// Whether lines can end inside words.
    pub break_words: bool,
    pub hyphenation: Option<&'a Hyphenation>,
    /// Whether East Asian characters stand upright in vertical lines.
    pub upright: bool,
    /// Room for East Asian characters.
    pub cells: Option<Cells>,
    /// Whether punctuation may stand past the end of a line.
    pub hanging: bool,
    /// Whether space separates East Asian characters from Latin letters and
    /// from digits.
    pub spaced: [bool; 2],
}

/// Languages with rules of their own for East Asian text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EastAsian {
    Chinese,
    Japanese,
    Korean,
}

impl EastAsian {
    fn of(tag: Option<&str>) -> Option<Self> {
        match tag?.split('-').next()? {
            "zh" => Some(Self::Chinese),
            "ja" => Some(Self::Japanese),
            "ko" => Some(Self::Korean),
            _ => None,
        }
    }
}

/// Whether a character may stand past the end of a line
/// (`LineBreakHangingCharacters` in LibreOffice's locale data).
fn may_hang(c: char, writing: Option<EastAsian>) -> bool {
    match c {
        '、' | '。' | '，' | '．' => true,
        '!' | ',' | '.' | ':' | ';' | '?' | '！' | '：' | '；' | '？' => {
            matches!(writing, Some(EastAsian::Chinese | EastAsian::Korean))
        }
        _ => false,
    }
}

/// Character positions of the document grid.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cells {
    /// Width of a cell.
    pub width: f32,
    /// The part of it that is beyond the size of ordinary text.
    pub space: f32,
    /// Whether characters stand in the middle of a cell instead of getting the
    /// space after them.
    pub snaps: bool,
}

impl Cells {
    /// Room for a character, and its distance from the start of that room
    /// (`SnapToGrid` in LibreOffice's `sw/source/core/txtnode/justify.cxx`).
    fn room(&self, c: Option<char>, width: f32) -> (f32, f32) {
        if !self.snaps {
            return (width + self.space, 0.0);
        }
        let room = (width / self.width - 0.01).ceil().max(1.0) * self.width;
        let free = room - width;
        let offset = match c {
            Some('、' | '。' | '〉' | '》' | '」' | '』' | '】' | '〕' | '〗' | '〙' | '〛') => {
                0.0
            }
            Some('〈' | '《' | '「' | '『' | '【' | '〔' | '〖' | '〘' | '〚') => free,
            _ => free / 2.0,
        };
        (room, offset)
    }
}

/// Whether a character of an East Asian font stands upright in vertical lines
/// (Unicode's property `Vertical_Orientation`), or does if the font has a form
/// of its own for them.
fn stands_upright(c: char) -> bool {
    match u32::from(c) {
        0xFF61..=0xFFDC | 0xFFE8..=0xFFEE => false,
        0xA7 | 0xA9 | 0xAE | 0xB1 | 0xBC..=0xBE | 0xD7 | 0xF7 => true,
        0x203B | 0x2100..=0x2101 | 0x2103..=0x2109 | 0x2113..=0x2117 | 0x2121 | 0x2122 => true,
        0x2150..=0x218B | 0x2460..=0x24FF | 0x25A0..=0x2767 | 0x2776..=0x2793 => true,
        _ => Script::of(c) == Some(Script::EastAsian),
    }
}

/// Whether a character lies on its side if the font has no vertical form.
fn needs_vertical_form(c: char) -> bool {
    matches!(
        u32::from(c),
        0x3008..=0x3011 | 0x3014..=0x301F | 0x3030 | 0x30A0 | 0x30FC | 0xFE59..=0xFE5E
            | 0xFF08 | 0xFF09 | 0xFF1A..=0xFF1E | 0xFF3B | 0xFF3D | 0xFF3F | 0xFF5B..=0xFF60
            | 0xFFE3
    )
}

/// Collects the content of one paragraph, then shapes it.
pub(crate) struct Shaper<'s, 'l> {
    pub fonts: &'s mut FontSet<'l>,
    pub diagnostics: &'s mut Diagnostics,
    /// Whether external leading adds to line heights.
    pub leading: bool,
    /// Whether the document grid decides line heights.
    pub grid: bool,
    /// Whether to follow the line breaks and heights measured in Word.
    pub word_lines: bool,
    /// Whether line heights depend on the size of the text alone.
    pub fixed_lines: bool,
    /// Whether the content added next has tracked changes.
    pub changed: bool,
    /// Name of the content added next in the structure of the document, or zero.
    pub tag: u32,
    text: String,
    spans: Vec<Span>,
    styles: Vec<TextStyle>,
    span_styles: Vec<SpanStyle>,
    /// Text before this offset is a list label and is never divided.
    label_end: usize,
    /// Objects in the line, in the order of their anchors.
    pub objects: VecDeque<Rc<Object>>,
    /// Pieces of each equation, in the order of the text.
    pub equations: VecDeque<Vec<InlinePiece>>,
    /// Ruby in the order of the text.
    pub rubies: VecDeque<InlinePiece>,
    notes: Vec<(usize, usize)>,
    script: Script,
}

/// Whether `at` is between two letters or digits.
fn is_in_word(text: &str, at: usize) -> bool {
    let joins = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    joins(text[..at].chars().next_back()) && joins(text[at..].chars().next())
}

/// Whether `at` is between two Korean letters. Unicode allows a break there,
/// but Word and LibreOffice (`BreakIterator_CJK::getLineBreak`) keep words whole.
fn is_in_korean_word(text: &str, at: usize) -> bool {
    let korean = |c: Option<char>| c.is_some_and(is_korean);
    korean(text[..at].chars().next_back()) && korean(text[at..].chars().next())
}

fn is_korean(c: char) -> bool {
    matches!(
        u32::from(c),
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF
    )
}

/// Whether Word breaks a line at `at`, if it differs from the rules of Unicode
/// (`docs/layout-parity.md` of WordCraft, measured in Word).
fn word_breaks(text: &str, at: usize) -> Option<bool> {
    let mut rest = text[at..].chars();
    let (before, after) = (text[..at].chars().next_back()?, rest.next()?);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    match (before, after) {
        // Whatever follows a space, such as a closing bracket.
        (' ', '\u{2060}' | '\u{FEFF}' | '\u{200B}') => None,
        (' ', _) => (!after.is_whitespace()).then_some(true),
        ('-', '0'..='9' | '-') => Some(true),
        ('-', '/') => rest.next().is_some_and(char::is_alphabetic).then_some(true),
        ('-', '«') => rest
            .next()
            .is_some_and(char::is_alphanumeric)
            .then_some(true),
        // "and/or" and web addresses stay whole, but not before Thai.
        ('/', '\u{E00}'..='\u{E7F}') => Some(true),
        ('/', _) => is_word(after).then_some(false),
        ('?', _) => (after.is_ascii() && is_word(after)).then_some(false),
        // A bracket stays with what stands before it, as in "[a][b]".
        ('!'..=',' | '.'..='~', '(' | '[' | '{') => Some(false),
        _ => None,
    }
}

/// Whether `at` is after a slash in a word that could start on a line of its
/// own, which LibreOffice does not divide there
/// (`BreakIterator_Unicode::getLineBreak`).
fn is_in_path(text: &str, at: usize) -> bool {
    /// Distance from the start of a word that is too long to stay whole.
    const LONG: usize = 66;
    let mut before = text[..at].chars().rev();
    before.next() == Some('/') && before.take(LONG - 1).any(char::is_whitespace)
}

/// Whether an opening bracket at `at` follows a quotation mark and spaces.
///
/// Older versions of Unicode's rule LB15 forbid a break there, because the
/// mark may open a quotation. Current ones do not, nor does LibreOffice.
fn is_quote_then_bracket(text: &str, at: usize) -> bool {
    let class = |c: Option<char>| c.map(|c| break_property(c.into()));
    let before = text[..at].trim_end_matches(' ');
    before.len() < at
        && class(text[at..].chars().next()) == Some(BreakClass::OpenPunctuation)
        && class(before.chars().next_back()) == Some(BreakClass::Quotation)
}

/// Styles of a run that differ from its main one, created when needed.
#[derive(Default)]
struct Variants(HashMap<(Script, bool), usize>);

impl<'s, 'l> Shaper<'s, 'l> {
    pub fn new(
        fonts: &'s mut FontSet<'l>,
        diagnostics: &'s mut Diagnostics,
        leading: bool,
        grid: bool,
    ) -> Self {
        Self {
            fonts,
            diagnostics,
            leading,
            grid,
            word_lines: false,
            fixed_lines: false,
            changed: false,
            tag: 0,
            text: String::new(),
            spans: Vec::new(),
            styles: Vec::new(),
            span_styles: Vec::new(),
            label_end: 0,
            objects: VecDeque::new(),
            equations: VecDeque::new(),
            rubies: VecDeque::new(),
            notes: Vec::new(),
            script: Script::Latin,
        }
    }

    /// Finds the script for shared characters at the start of a paragraph,
    /// which is that of the first other one.
    pub fn start_with(&mut self, runs: &[(&Run, RunProps)]) {
        let content = runs.iter().flat_map(|(run, _)| &run.content);
        let text = content.filter_map(|item| match item {
            Inline::Text(text) => Some(text),
            _ => None,
        });
        let script = text.flat_map(|text| text.chars()).find_map(Script::of);
        self.script = script.unwrap_or(Script::Latin);
    }

    /// Ascent and height of an empty line with this formatting.
    pub fn line_height(&mut self, props: &RunProps) -> Result<(i32, i32)> {
        let (_, height) = self.font_and_height(props, None)?;
        Ok(match self.word_lines {
            true => self.raised(height, props.raise.unwrap_or_default().0),
            false => height,
        })
    }

    /// Ascent and height of raised text. Word moves its room with it, so a line
    /// gets higher only if it has other text or the text leaves its own room.
    fn raised(&self, (ascent, height): (i32, i32), raise: i32) -> (i32, i32) {
        if !self.word_lines {
            return (ascent + raise.max(0), height + raise.abs());
        }
        let above = (ascent + raise).max(0);
        (above, above + (height - ascent - raise).max(0))
    }

    /// The font for this formatting, which is able to draw `sample` if the
    /// requested one is not installed.
    fn font_and_height(
        &mut self,
        props: &RunProps,
        sample: Option<char>,
    ) -> Result<(FontId, (i32, i32))> {
        let family = props.font.as_deref().unwrap_or_default();
        let (bold, italic) = (props.bold == Some(true), props.italic == Some(true));
        let language = props.language_east_asia.as_deref();
        let sample = sample.map(|c| (c, language));
        let fonts = &mut *self.fonts;
        let font = fonts.select(family, bold, italic, sample, self.diagnostics)?;
        let size = props.size.unwrap_or_default().0 as f32;
        let face = &self.fonts.get(font).face;
        let height = match self.fixed_lines {
            // As in `ImpEditEngine::RecalcFormatterFontMetrics`.
            true => (size as i32, (size * 1.2) as i32),
            false => match self.fonts.symbol_line(family) {
                Some([ascent, descent]) if self.word_lines => {
                    let ascent = (ascent * size).round() as i32;
                    (ascent, ascent + (descent * size).round() as i32)
                }
                _ => face.line_height(size, self.leading, self.grid),
            },
        };
        Ok((font, height))
    }

    fn add_style(
        &mut self,
        props: &RunProps,
        link: Option<&Arc<LinkTarget>>,
        scale: f32,
        sample: Option<char>,
    ) -> Result<usize> {
        let (font, (ascent, height)) = self.font_and_height(props, sample)?;
        let full_size = props.size.unwrap_or_default().0 as f32;
        // Raised and lowered text keeps the top or bottom of full-size text.
        let (script_scale, raise) = match props.vertical_align {
            Some(VerticalAlign::Superscript) => (SCRIPT_SCALE, ascent as f32),
            Some(VerticalAlign::Subscript) => (SCRIPT_SCALE, (ascent - height) as f32),
            _ => (1.0, 0.0),
        };
        let own_raise = props.raise.unwrap_or_default().0;
        let (above, raised_height) = self.raised((ascent, height), own_raise);
        let emphasis = props.emphasis;
        let emphasis = emphasis.and_then(|kind| Marks::new(kind, ascent as f32, height as f32));
        let marks = emphasis.map_or(0, |marks| marks.height as i32);
        let is_above = emphasis.is_some_and(|marks| marks.is_above());
        let border = visible(props.border);
        let around = border.map_or(0, |border| border.width.0 + border.space.0);
        let face = &self.fonts.get(font).face;
        let size = full_size * script_scale * scale;
        let lines = [face.underline, face.strikeout].map(|line| TextLine {
            top: line.top * size,
            width: (line.width * size).max(1.0),
        });
        self.styles.push(TextStyle {
            size,
            color: props.color.unwrap_or(Color::Auto),
            opacity: 1.0 - f32::from(props.transparency.unwrap_or(0).min(100)) / 100.0,
            background: props.background.flatten(),
            underline: props.underline.flatten(),
            strikes: match (props.strike, props.double_strike) {
                (_, Some(true)) => 2,
                (Some(true), _) => 1,
                _ => 0,
            },
            lines,
            outline: props.outline == Some(true),
            shadow: props.shadow == Some(true),
            relief: props.relief.unwrap_or(Relief::None),
            emphasis,
            border,
            stretch: f32::from(props.scale.unwrap_or(100)) / 100.0,
            raise: raise * (1.0 - script_scale) + own_raise as f32,
            link: link.cloned(),
            tag: self.tag,
            changed: self.changed,
            ascent: above + around + if is_above { marks } else { 0 },
            height: raised_height + 2 * around + marks,
        });
        self.span_styles.push(SpanStyle {
            font,
            is_east_asian: false,
            writing: EastAsian::of(props.language_east_asia.as_deref()),
            bold: props.bold == Some(true),
            italic: props.italic == Some(true),
            spacing: props.spacing.unwrap_or_default().0 as f32,
            kerning: props.kerning == Some(true),
            language: language(props.language.as_deref().unwrap_or("en")),
        });
        Ok(self.styles.len() - 1)
    }

    /// Adds a list label and the separator after it.
    pub fn push_label(
        &mut self,
        label: Inline,
        separator: Option<Inline>,
        props: &RunProps,
    ) -> Result<()> {
        let content: Vec<_> = std::iter::once(label).chain(separator).collect();
        let values = FieldValues::default();
        self.push(&content, props, None, values)?;
        self.label_end = self.text.len();
        Ok(())
    }

    /// Adds the content of a run.
    pub fn push(
        &mut self,
        content: &[Inline],
        props: &RunProps,
        link: Option<&Arc<LinkTarget>>,
        fields: FieldValues,
    ) -> Result<()> {
        let style = self.add_style(props, link, 1.0, None)?;
        let mut variants = Variants::default();
        for item in content {
            let special = |kind| Span {
                text: 0..0,
                style,
                special: Some(kind),
            };
            let (c, mut span) = match item {
                Inline::Text(text) => {
                    self.push_text(text, props, link, style, &mut variants)?;
                    continue;
                }
                Inline::Field(kind) => {
                    let value = match kind {
                        FieldKind::Page(format) => {
                            format.unwrap_or(fields.page_format).format(fields.page)
                        }
                        FieldKind::PageCount(format) => format.format(fields.page_count),
                        FieldKind::Note {
                            overall, format, ..
                        } => format.format(*overall),
                    };
                    self.push_text(&value, props, link, style, &mut variants)?;
                    continue;
                }
                Inline::Tab => ('\t', special(AtomKind::Tab(None))),
                Inline::EdgeTab(tab) => ('\t', special(AtomKind::Tab(Some(*tab)))),
                // Page breaks divide the paragraph before it gets here.
                Inline::Break(BreakKind::Page | BreakKind::Column) => continue,
                Inline::Break(kind) => {
                    let clear = *kind == BreakKind::Clear;
                    (LINE_SEPARATOR, special(AtomKind::Break(clear)))
                }
                Inline::Note(index) => {
                    self.notes.push((self.text.len(), *index));
                    continue;
                }
                Inline::Equation(_) => {
                    self.push_equation(style);
                    continue;
                }
                Inline::Ruby(ruby) => {
                    let Some(piece) = self.rubies.pop_front() else {
                        continue;
                    };
                    // Lines end beside ruby where they could beside its base.
                    let start = self.text.len();
                    let is_drawn =
                        |c: &char| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}');
                    self.text.extend(ruby.base_text().chars().filter(is_drawn));
                    if self.text.len() == start {
                        self.text.push(OBJECT);
                    }
                    let mut span = special(AtomKind::Piece(Rc::new(piece)));
                    span.text = start..self.text.len();
                    self.spans.push(span);
                    continue;
                }
                Inline::Drawing(drawing) if drawing.placement.is_some() => continue,
                Inline::Drawing(_) => match self.objects.pop_front() {
                    Some(object) => (OBJECT, special(AtomKind::Object(object))),
                    None => continue,
                },
            };
            let start = self.text.len();
            self.text.push(c);
            span.text = start..self.text.len();
            self.spans.push(span);
        }
        Ok(())
    }

    /// Adds the pieces of the next equation.
    fn push_equation(&mut self, style: usize) {
        for piece in self.equations.pop_front().unwrap_or_default() {
            let line_break =
                (piece.start == Start::Line).then_some((LINE_SEPARATOR, AtomKind::Break(false)));
            let piece = (EQUATION, AtomKind::Piece(Rc::new(piece)));
            for (c, kind) in line_break.into_iter().chain([piece]) {
                let start = self.text.len();
                self.text.push(c);
                self.spans.push(Span {
                    text: start..self.text.len(),
                    style,
                    special: Some(kind),
                });
            }
        }
    }

    fn push_text(
        &mut self,
        text: &str,
        props: &RunProps,
        link: Option<&Arc<LinkTarget>>,
        style: usize,
        variants: &mut Variants,
    ) -> Result<()> {
        let caps = props.caps == Some(true);
        let small_caps = props.small_caps == Some(true) && !caps;
        let symbol = props.font.as_deref().and_then(SymbolFont::of);
        for c in text.chars() {
            let c = symbol.as_ref().map_or(c, |font| self.symbol(font, c));
            // Controls would end the bidi paragraph; they have no glyph.
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                continue;
            }
            let start = self.text.len();
            if let Some(script) = Script::of(c).or(Script::hinted(c, props.font_hint)) {
                self.script = script;
            }
            let is_small = small_caps && c.is_lowercase();
            if (caps || small_caps) && c.is_lowercase() {
                self.text.extend(c.to_uppercase());
            } else {
                self.text.push(c);
            }
            let span_style = match (self.script, is_small) {
                (Script::Latin, false) => style,
                key => match variants.0.get(&key) {
                    Some(style) => *style,
                    None => {
                        let scale = if is_small { SMALL_CAPS_SCALE } else { 1.0 };
                        // A shared sign says nothing about the font.
                        let belongs = |c: &char| Script::of(*c) == Some(key.0);
                        let sample = text.chars().find(belongs);
                        let sample = sample.filter(|_| key.0 != Script::Latin);
                        let props = key.0.props(props);
                        let style = self.add_style(&props, link, scale, sample)?;
                        self.span_styles[style].is_east_asian = key.0 == Script::EastAsian;
                        variants.0.insert(key, style);
                        style
                    }
                },
            };
            match self.spans.last_mut() {
                Some(span) if span.special.is_none() && span.style == span_style => {
                    span.text.end = self.text.len();
                }
                _ => self.spans.push(Span {
                    text: start..self.text.len(),
                    style: span_style,
                    special: None,
                }),
            }
        }
        Ok(())
    }

    /// Maps a character of a symbol font to Unicode, because such fonts are
    /// rarely installed and others have no glyphs at their private codes.
    fn symbol(&mut self, font: &SymbolFont, c: char) -> char {
        let Some(code) = SymbolFont::code(c) else {
            return c;
        };
        let mut drawn = |c: &char| self.fonts.fallback(*c, false, false).is_some();
        let known = font.to_unicode(code);
        known
            .filter(&mut drawn)
            .or_else(|| known.and_then(lookalike).filter(&mut drawn))
            .unwrap_or_else(|| {
                self.diagnostics.report(
                    DiagnosticKind::Approximated,
                    "font.symbol",
                    format!("{} character {code:#04x} is drawn as a bullet", font.name()),
                );
                '\u{2022}'
            })
    }

    /// Shapes everything added so far.
    pub fn finish(mut self, flow: &TextFlow) -> Result<ShapedText> {
        let TextFlow { rtl, tabs, .. } = *flow;
        let base = if rtl { Level::rtl() } else { Level::ltr() };
        let levels = (rtl || !self.text.is_ascii())
            .then(|| BidiInfo::new(&self.text, Some(base)))
            .filter(|info| rtl || info.has_rtl())
            .map(|info| info.levels);
        let level_at = |offset: usize| levels.as_ref().map_or(base, |levels| levels[offset]);

        let mut atoms = Vec::new();
        let mut glyphs = Vec::new();
        let mut leaders = HashMap::new();
        let mut buffer = Buffer::new();
        for span in std::mem::take(&mut self.spans) {
            if let Some(kind) = span.special {
                let font = self.span_styles[span.style].font;
                if let AtomKind::Tab(edge) = &kind {
                    let own = edge.and_then(|tab| tab.leader);
                    let stops = tabs.active().filter_map(|stop| stop.leader);
                    for leader in stops.chain(own) {
                        let glyph = self.fonts.get(font).face.glyph(leader);
                        let stretch = self.styles[span.style].stretch;
                        leaders.extend(glyph.map(|mut glyph| {
                            glyph.advance *= stretch;
                            ((span.style, leader), glyph)
                        }));
                    }
                }
                let is_blank = matches!(kind, AtomKind::Tab(_) | AtomKind::Break(_));
                if is_blank && self.styles[span.style].tag != 0 {
                    let glyph = self.fonts.get(font).face.glyph(' ');
                    leaders.extend(glyph.map(|glyph| ((span.style, ' '), glyph)));
                }
                let width = match &kind {
                    AtomKind::Object(object) => object.width as f32,
                    AtomKind::Piece(piece) => piece.width,
                    _ => 0.0,
                };
                atoms.push(Atom {
                    kind,
                    level: level_at(span.text.start),
                    font,
                    text: span.text,
                    style: span.style,
                    width,
                    break_before: false,
                    upright: false,
                    gap: 0.0,
                    shares: 0,
                    hangs: false,
                });
                continue;
            }
            // Split where the font or direction changes.
            let mut start = span.text.start;
            let mut current: Option<(FontId, Level, bool)> = None;
            let has_upright = flow.upright && self.span_styles[span.style].is_east_asian;
            let chars: Vec<_> = self.text[span.text.clone()].char_indices().collect();
            for (offset, c) in chars {
                let offset = span.text.start + offset;
                let level = level_at(offset);
                let (font, upright) = match current {
                    Some((font, _, upright)) if joins_previous(c) => (font, upright),
                    _ => (
                        self.font_for(span.style, c),
                        has_upright && stands_upright(c),
                    ),
                };
                if let Some(previous) = current
                    && previous != (font, level, upright)
                {
                    let segment = (start..offset, span.style, previous);
                    self.shape(segment, flow.cells, &mut buffer, &mut atoms, &mut glyphs);
                    start = offset;
                }
                current = Some((font, level, upright));
            }
            if let Some(current) = current {
                let segment = (start..span.text.end, span.style, current);
                self.shape(segment, flow.cells, &mut buffer, &mut atoms, &mut glyphs);
            }
        }

        if self.styles.iter().any(|style| style.border.is_some()) {
            atoms = self.add_edges(atoms);
        }
        if let Some(rule) = flow.hyphenation {
            self.add_hyphens(rule, &mut atoms, &mut glyphs);
        }
        let text: Arc<str> = std::mem::take(&mut self.text).into();
        let mut opportunities = linebreaks(&text).map(|(at, _)| at);
        let mut next = opportunities.next();
        let mut after_hyphen = false;
        let mut after_opening = false;
        for atom in &mut atoms {
            while next.is_some_and(|at| at < atom.text.start) {
                next = opportunities.next();
            }
            let start = atom.text.start;
            let own = if self.word_lines {
                word_breaks(&text, start)
            } else {
                match is_in_path(&text, start) {
                    true => Some(false),
                    false => is_quote_then_bracket(&text, start).then_some(true),
                }
            };
            let allowed = own.unwrap_or(next == Some(start))
                && (flow.break_words || !is_in_korean_word(&text, start))
                || flow.break_words && is_in_word(&text, start)
                || matches!(&atom.kind, AtomKind::Piece(piece) if piece.start == Start::Operator);
            atom.break_before = (allowed || after_hyphen) && start > self.label_end;
            // A box starts and ends in the line of its text.
            let opens = matches!(atom.kind, AtomKind::Edge { opens: true });
            let closes = matches!(atom.kind, AtomKind::Edge { opens: false });
            atom.break_before &= !closes && !after_opening;
            after_opening = opens;
            after_hyphen = matches!(atom.kind, AtomKind::AutoHyphen(..));
        }
        self.space_east_asian(&text, flow, &mut atoms);
        let label_atoms = atoms.partition_point(|atom| atom.text.end <= self.label_end);
        let label = match &atoms[..label_atoms] {
            [label @ .., last] if matches!(last.kind, AtomKind::Space(_)) => label,
            label => label,
        };
        let label_width = label.iter().map(|atom| atom.width).sum();
        Ok(ShapedText {
            label_width,
            label_atoms,
            leaders,
            text: text.clone(),
            styles: self.styles,
            atoms,
            glyphs,
            notes: self.notes,
        })
    }

    /// Finds the space around East Asian characters and those that may hang.
    fn space_east_asian(&self, text: &str, flow: &TextFlow, atoms: &mut [Atom]) {
        let is_text = |atom: &Atom| matches!(atom.kind, AtomKind::Glyphs(_) | AtomKind::Space(_));
        let style = |atom: &Atom| &self.span_styles[atom.style];
        // Korean text stretches between words (`lcl_AddSpace`).
        let stretches = |atom: &Atom| {
            let style = style(atom);
            is_text(atom) && style.is_east_asian && style.writing != Some(EastAsian::Korean)
        };
        for i in 0..atoms.len() {
            let atom = &atoms[i];
            let own = &text[atom.text.clone()];
            let next = atoms.get(i + 1).filter(|next| is_text(next));
            let is_blank =
                matches!(atom.kind, AtomKind::Space(_)) || !self.word_lines && own == "\u{A0}";
            let before_east_asian = is_text(atom) && next.is_some_and(stretches);
            let shares = match stretches(atom) {
                true => 1,
                false => u8::from(is_blank) + u8::from(before_east_asian),
            };
            let hangs = flow.hanging
                && style(atom).is_east_asian
                && own.starts_with(|c| may_hang(c, style(atom).writing));
            let gap = match (own.chars().next_back(), next) {
                (Some(last), Some(next)) if is_text(atom) => {
                    let first = text[next.text.clone()].chars().next();
                    let scripts = [atom, next].map(|atom| style(atom).is_east_asian);
                    let other = match scripts {
                        [true, false] => first,
                        [false, true] => Some(last),
                        _ => None,
                    };
                    let has_space = |c: char| flow.spaced[usize::from(c.is_numeric())];
                    let joins = |c: char| c.is_alphanumeric() && !is_korean(c);
                    let separate = other.is_some_and(has_space)
                        && joins(last)
                        && first.is_some_and(joins)
                        && atom.text.end > self.label_end;
                    match separate {
                        // `SwTextFormatter::BuildPortions`.
                        true => (self.styles[atom.style].size / 5.0).floor(),
                        false => 0.0,
                    }
                }
                _ => 0.0,
            };
            let atom = &mut atoms[i];
            (atom.gap, atom.shares, atom.hangs) = (gap, shares, hangs);
        }
    }

    /// Adds the space that the ends of boxes around text need.
    fn add_edges(&self, atoms: Vec<Atom>) -> Vec<Atom> {
        let border = |atom: &Atom| self.styles[atom.style].border;
        let edge = |atom: &Atom, opens: bool, at: usize| {
            let width = border(atom).map_or(0, |border| border.width.0 + border.space.0);
            Atom {
                kind: AtomKind::Edge { opens },
                text: at..at,
                width: width as f32,
                ..atom.clone()
            }
        };
        let mut out: Vec<Atom> = Vec::with_capacity(atoms.len() + 2);
        for atom in atoms {
            let previous = out.last().filter(|last| border(last).is_some()).cloned();
            if previous.as_ref().and_then(border) != border(&atom) {
                out.extend(previous.map(|last| edge(&last, false, last.text.end)));
                if border(&atom).is_some() {
                    out.push(edge(&atom, true, atom.text.start));
                }
            }
            out.push(atom);
        }
        let last = out.last().filter(|last| border(last).is_some()).cloned();
        out.extend(last.map(|last| edge(&last, false, last.text.end)));
        out
    }

    /// Adds a place for a hyphen between the syllables of long words.
    fn add_hyphens(&self, rule: &Hyphenation, atoms: &mut Vec<Atom>, glyphs: &mut Vec<Glyph>) {
        let mut places = Vec::new();
        let mut spans = atoms.iter().peekable();
        for word in words(&self.text) {
            while spans.next_if(|atom| atom.text.end <= word.start).is_some() {}
            let Some(first) = spans.peek().filter(|_| word.start >= self.label_end) else {
                continue;
            };
            let language = self.span_styles[first.style].language;
            let Some(language) = language.filter(|_| !first.level.is_rtl()) else {
                continue;
            };
            let source = &self.text[word.clone()];
            if rule.skip_capitals && !source.contains(char::is_lowercase) {
                continue;
            }
            let mut at = word.start;
            let syllables = hypher::hyphenate(source, language);
            places.extend(syllables.map(|syllable| {
                at += syllable.len();
                at
            }));
        }

        let mut places = places.into_iter().peekable();
        let mut out: Vec<Atom> = Vec::with_capacity(atoms.len());
        for atom in atoms.drain(..) {
            let start = atom.text.start;
            while places.next_if(|at| *at < start).is_some() {}
            if places.next_if_eq(&start).is_some()
                && let Some(previous) = out.last()
                && matches!(
                    (&previous.kind, &atom.kind),
                    (AtomKind::Glyphs(_), AtomKind::Glyphs(_))
                )
                && let Some(glyph) = self.fonts.get(previous.font).face.glyph('-')
            {
                let style = &self.styles[previous.style];
                let advance = glyph.advance * style.stretch;
                let width = advance * style.size;
                let drawn = glyphs.len()..glyphs.len() + 1;
                glyphs.push(Glyph {
                    // The painter gives it a text of its own.
                    text: 0..SOFT_HYPHEN.len_utf8(),
                    advance,
                    ..glyph
                });
                out.push(Atom {
                    kind: AtomKind::AutoHyphen(drawn, width),
                    text: start..start,
                    width: 0.0,
                    ..previous.clone()
                });
            }
            out.push(atom);
        }
        *atoms = out;
    }

    fn font_for(&mut self, style: usize, c: char) -> FontId {
        let SpanStyle {
            font, bold, italic, ..
        } = self.span_styles[style];
        if c.is_whitespace() || is_invisible(c) || self.fonts.get(font).face.has_glyph(c) {
            return font;
        }
        self.fonts.fallback(c, bold, italic).unwrap_or_else(|| {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "font.missing-glyph",
                format!("no installed font has a glyph for U+{:04X}", u32::from(c)),
            );
            font
        })
    }

    fn shape(
        &self,
        (range, style, (font, level, upright)): (Range<usize>, usize, (FontId, Level, bool)),
        cells: Option<Cells>,
        buffer: &mut Buffer,
        atoms: &mut Vec<Atom>,
        glyphs: &mut Vec<Glyph>,
    ) {
        let face = &self.fonts.get(font).face;
        let size = self.styles[style].size.max(1.0);
        let stretch = self.styles[style].stretch;
        let spacing = self.span_styles[style].spacing;
        let cells = cells.filter(|_| self.span_styles[style].is_east_asian);
        let mut features = Vec::new();
        if !self.span_styles[style].kerning {
            features.push(Feature::new(Tag::new(b"kern"), 0, ..));
        }
        if spacing != 0.0 {
            // Letters that are joined would stay together.
            for tag in [b"liga", b"clig"] {
                features.push(Feature::new(Tag::new(tag), 0, ..));
            }
        }
        if upright {
            features.push(Feature::new(Tag::new(b"vert"), 1, ..));
        }
        let run = |text: &str, buffer: &mut Buffer| {
            buffer.reset();
            buffer.push_str(text);
            buffer.set_direction(match level.is_rtl() {
                true => Direction::RightToLeft,
                false => Direction::LeftToRight,
            });
            buffer.guess_segment_properties();
            self.fonts.shape(font, buffer, &features);
        };
        let em = face.units_per_em;

        let text = &self.text[range.clone()];
        run(text, buffer);
        let count = buffer.len();
        let infos = buffer.glyph_infos();
        let positions = buffer.glyph_positions();
        let first_atom = atoms.len();
        let mut i = 0;
        while i < count {
            let cluster = infos[i].cluster as usize;
            let group = i..(i..count)
                .find(|j| infos[*j].cluster as usize != cluster)
                .unwrap_or(count);
            i = group.end;
            // Clusters descend in right-to-left text, so the end of this one
            // is the start of the group shaped before it.
            let end = match level.is_rtl() {
                true if group.start == 0 => text.len(),
                true => infos[group.start - 1].cluster as usize,
                false if group.end == count => text.len(),
                false => infos[group.end].cluster as usize,
            };
            let source = &text[cluster..end];
            let span = range.start + cluster..range.start + end;
            let extra = spacing * source.chars().count() as f32 / size;
            let first_glyph = glyphs.len();
            let mut advance = 0.0;
            for j in group.clone() {
                let position = positions[j];
                let mut glyph = Glyph {
                    id: infos[j].glyph_id,
                    text: span.clone(),
                    advance: position.x_advance as f32 / em * stretch,
                    x_offset: position.x_offset as f32 / em * stretch,
                    y_offset: position.y_offset as f32 / em,
                };
                if j + 1 == group.end {
                    glyph.advance += extra;
                }
                advance += glyph.advance;
                glyphs.push(glyph);
            }
            let first = source.chars().next();
            if let Some(cells) = cells {
                let (room, offset) = cells.room(first, advance * size);
                let own = &mut glyphs[first_glyph..];
                own.iter_mut()
                    .for_each(|glyph| glyph.x_offset += offset / size);
                if let Some(last) = own.last_mut() {
                    last.advance += room / size - advance;
                }
                advance = room / size;
            }
            // Without a form for vertical lines, some signs lie on their side.
            let is_plain = |c| {
                let plain = face.glyph(c).map(|glyph| glyph.id);
                plain == glyphs.get(first_glyph).map(|glyph| glyph.id)
            };
            let lies = |c| needs_vertical_form(c) && is_plain(c);
            let upright = upright && !first.is_some_and(lies);
            let drawn = first_glyph..glyphs.len();
            atoms.push(Atom {
                kind: match source {
                    " " | "\u{3000}" => AtomKind::Space(drawn),
                    s if s.starts_with(SOFT_HYPHEN) => AtomKind::SoftHyphen(drawn, 0.0),
                    _ => AtomKind::Glyphs(drawn),
                },
                text: span,
                style,
                font,
                level,
                width: advance * size,
                break_before: false,
                upright,
                gap: 0.0,
                shares: 0,
                hangs: false,
            });
        }
        if level.is_rtl() {
            atoms[first_atom..].reverse();
        }

        // Replace the invisible glyphs of soft hyphens with a real hyphen.
        for atom in &mut atoms[first_atom..] {
            if let AtomKind::SoftHyphen(drawn, width) = &mut atom.kind {
                run("-", buffer);
                let first = glyphs.len();
                for (info, position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
                    let advance = position.x_advance as f32 / em * stretch;
                    *width += advance * size;
                    glyphs.push(Glyph {
                        id: info.glyph_id,
                        text: atom.text.clone(),
                        advance,
                        x_offset: 0.0,
                        y_offset: 0.0,
                    });
                }
                *drawn = first..glyphs.len();
                atom.width = 0.0;
            }
        }
    }
}

/// The language of a tag such as `es-PR`.
fn language(tag: &str) -> Option<Lang> {
    let code = tag.split('-').next()?.to_ascii_lowercase();
    // Patterns exist for Bokmål and Nynorsk, not for Norwegian as such.
    let code = if code == "no" { "nb" } else { &code };
    Lang::from_iso(code.as_bytes().try_into().ok()?)
}

/// Words that are long enough to be divided. Addresses have none.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> {
    let start_of = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize;
    let is_address = |token: &&str| {
        token.contains("://") || token.contains(['@', '\\']) || token.starts_with("www.")
    };
    text.split(char::is_whitespace)
        .filter(move |token| !is_address(token))
        .flat_map(|token| token.split(|c: char| !c.is_alphabetic()))
        .filter(|word| word.chars().nth(MIN_WORD - 1).is_some())
        .map(move |word| start_of(word)..start_of(word) + word.len())
}

/// Characters that take the font of the text before them, which keeps words
/// and marks in one shaping run.
fn joins_previous(c: char) -> bool {
    c.is_whitespace() || is_invisible(c) || matches!(u32::from(c), 0x0300..=0x036F)
}

/// Characters without a visible glyph of their own.
fn is_invisible(c: char) -> bool {
    matches!(
        u32::from(c),
        0xAD | 0x034F | 0x061C | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F
            | 0xFE00..=0xFE0F | 0xFEFF | 0xE0000..=0xE0FFF
    )
}
