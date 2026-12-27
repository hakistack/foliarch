//! Divides text and what is in it into lines.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use foliarch_core::Result;
use foliarch_layout::{FontId, Glyph};
use taffy::{BlockContext, Clear, FloatDirection};
use unicode_bidi::{BidiInfo, Level};
use unicode_linebreak::{BreakOpportunity, linebreaks};

use crate::assets::Assets;
use crate::boxes::{BoxId, Inline, OBJECT, Piece};
use crate::css::sheet::FontFace;
use crate::css::style::{
    Hyphens, LineHeight, Style, TextAlign, VerticalAlign, WhiteSpace, WordBreak,
};
use crate::fonts::{Fonts, LineMetrics, Word};

/// Rounding of the widths of boxes that a line can be wider by.
const TOLERANCE: f32 = 0.02;

/// Smaller capitals as a share of the font size.
pub(crate) const SMALL: f32 = 0.7;

/// Text of a block that is ready for lines of any width.
pub(crate) struct Prepared {
    pub atoms: Vec<Atom>,
    /// Fonts of the spans, the first of which is for their lines.
    pub fonts: Vec<Rc<[FontId]>>,
    pub spans: Vec<SpanMetrics>,
    has_rtl: bool,
    is_rtl: bool,
}

/// Height of a span.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpanMetrics {
    pub font: LineMetrics,
    /// Room above and below the baseline, with the space between lines.
    above: f32,
    below: f32,
    /// How far its baseline is above that of the block.
    pub shift: f32,
    /// Whether it is at the top or bottom of the line instead.
    edge: Option<Edge>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    Top,
    Bottom,
}

#[derive(Clone)]
pub(crate) struct Atom {
    kind: AtomKind,
    /// Bytes of the text.
    range: Range<usize>,
    span: usize,
    width: f32,
    level: Level,
    /// Whether a line can start here.
    breaks: bool,
}

#[derive(Clone)]
enum AtomKind {
    Word(FontId, f32, Rc<Word>),
    /// Blanks; the last value tells whether they vanish at the end of a line.
    Blank(FontId, f32, Rc<Word>, bool),
    Tab,
    /// A text whose copies fill the rest of the line.
    Leader(FontId, f32, Rc<Word>),
    /// A place where a word can be divided.
    SoftHyphen,
    /// End of a line in the source.
    End,
    Open,
    Close,
    Box(BoxId),
    Float(BoxId),
    Absolute(BoxId),
}

/// Something in a line that has its place.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub x: f32,
    pub width: f32,
    pub span: usize,
    pub content: PlacedContent,
}

#[derive(Clone, Debug)]
pub(crate) enum PlacedContent {
    Glyphs {
        font: FontId,
        size: f32,
        parts: Vec<Part>,
    },
    Box(BoxId),
}

/// A word or blanks in a line. Many lines can have the same word, whose glyphs are only copied
/// when they are drawn.
#[derive(Clone, Debug)]
pub(crate) struct Part {
    word: Rc<Word>,
    /// Bytes of the text of the block.
    range: [u32; 2],
    /// More space after each letter.
    extra: f32,
    /// How often it follows itself.
    copies: u32,
}

impl Part {
    /// Its width in a size.
    pub fn width(&self, size: f32) -> f32 {
        self.glyphs(size).map(|glyph| glyph.advance * size).sum()
    }

    /// Bytes of the text of the block that it stands for.
    pub fn range(&self) -> Range<usize> {
        self.range[0] as usize..self.range[1] as usize
    }

    fn new(word: &Rc<Word>, range: &Range<usize>, extra: f32) -> Self {
        Self {
            word: word.clone(),
            // No document is larger than 4 GB.
            range: [range.start, range.end].map(|at| at as u32),
            extra,
            copies: 1,
        }
    }

    /// Its glyphs in a font size.
    fn glyphs(&self, size: f32) -> impl Iterator<Item = Glyph> {
        let [start, end] = self.range.map(|at| at as usize);
        let copies = 0..self.copies;
        copies.flat_map(move |copy| {
            self.word.glyphs.iter().map(move |glyph| Glyph {
                text: match copy {
                    0 => (glyph.text.start + start).min(end)..(glyph.text.end + start).min(end),
                    // Only the first copy is part of the text.
                    _ => end..end,
                },
                advance: match glyph.text.is_empty() {
                    true => glyph.advance,
                    false => glyph.advance + self.extra / size,
                },
                ..glyph.clone()
            })
        })
    }
}

/// The glyphs of several parts.
pub(crate) fn glyphs(parts: &[Part], size: f32) -> Vec<Glyph> {
    let count = |part: &Part| part.word.glyphs.len() * part.copies as usize;
    let mut out = Vec::with_capacity(parts.iter().map(count).sum());
    out.extend(parts.iter().flat_map(|part| part.glyphs(size)));
    out
}

/// The part of an element that is in one line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fragment {
    pub span: usize,
    pub x: [f32; 2],
    pub starts: bool,
    pub ends: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub top: f32,
    pub height: f32,
    /// Distance of the baseline from the top.
    pub baseline: f32,
    pub placed: Vec<Placed>,
    pub fragments: Vec<Fragment>,
}

/// Size and baseline of a box in a line.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BoxSize {
    /// With its margins.
    pub width: f32,
    pub height: f32,
    /// Distance of its baseline from the top.
    pub baseline: f32,
}

/// What the layout of lines needs from that of the boxes in them.
pub(crate) trait Inner {
    /// Size of a box in a line that is this wide.
    fn measure(&mut self, id: BoxId, available: Available) -> BoxSize;
    /// Sets the place of a box, with its margins.
    fn put(&mut self, id: BoxId, x: f32, y: f32);
    /// Says where a box would be that has a place of its own.
    fn put_absolute(&mut self, id: BoxId, x: f32, y: f32);
    fn style(&self, id: BoxId) -> &Style;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Available {
    /// As narrow as words allow.
    Least,
    /// As wide as the text is without other ends of lines than its own.
    Most,
    Px(f32),
}

pub(crate) struct Lines {
    pub lines: Vec<Line>,
    pub width: f32,
    pub height: f32,
}

fn metrics_of(style: &Style, fonts: &mut Fonts, font: FontId) -> (LineMetrics, f32, f32) {
    let own = fonts.line(font, style.text.size);
    let height = match style.text.line_height {
        LineHeight::Normal => own.ascent + own.descent + own.gap,
        LineHeight::Number(number) => number * style.text.size,
        LineHeight::Px(px) => px,
    };
    let above = ((height - own.ascent - own.descent) / 2.0).floor() + own.ascent;
    (own, above, height - above)
}

/// Shapes the text of a block and finds out where its lines can end.
pub(crate) fn prepare(
    inline: &Inline,
    fonts: &mut Fonts,
    faces: &[FontFace],
    assets: &mut Assets,
) -> Result<Prepared> {
    let mut chosen = Vec::with_capacity(inline.spans.len());
    let mut spans: Vec<SpanMetrics> = Vec::with_capacity(inline.spans.len());
    for (index, span) in inline.spans.iter().enumerate() {
        let own = fonts.choose(&span.style.text, faces, assets)?;
        let (font, above, below) = metrics_of(&span.style, fonts, own[0]);
        let (mut shift, mut edge) = (0.0, None);
        if index > 0 {
            let parent = spans[span.parent];
            let outer = &inline.spans[span.parent].style;
            (shift, edge) = (parent.shift, parent.edge);
            if span.starts || span.element.is_some() {
                match span.style.vertical_align {
                    VerticalAlign::Top => edge = Some(Edge::Top),
                    VerticalAlign::Bottom => edge = Some(Edge::Bottom),
                    other => shift += shift_of(other, [above, below], &parent, outer, &span.style),
                }
            }
        }
        spans.push(SpanMetrics {
            font,
            above,
            below,
            shift,
            edge,
        });
        chosen.push(own);
    }
    let root = &inline.spans[0].style;
    let text = &inline.text;
    let is_rtl = root.text.rtl;
    let has_rtl = is_rtl || text.chars().any(is_rtl_letter);
    let base = if is_rtl { Level::rtl() } else { Level::ltr() };
    let levels = has_rtl.then(|| BidiInfo::new(text, Some(base)).levels);

    let mut prepared = Prepared {
        atoms: Vec::new(),
        fonts: chosen,
        spans,
        has_rtl,
        is_rtl,
    };
    // Places where a line can end, as positions in the text.
    let mut breaks: Vec<usize> = Vec::new();
    for (at, kind) in linebreaks(text) {
        if kind == BreakOpportunity::Allowed || at < text.len() {
            breaks.push(at);
        }
    }
    // Browsers also end lines after the hyphens of dates and numbers, such as `2026-12-31`,
    // but not after a minus sign.
    let bytes = text.as_bytes();
    let hyphens = bytes.windows(3).enumerate().filter(|(_, own)| {
        own[0].is_ascii_alphanumeric() && own[1] == b'-' && own[2].is_ascii_digit()
    });
    breaks.extend(hyphens.map(|(at, _)| at + 2));
    breaks.sort_unstable();
    breaks.dedup();
    let mut next_break = breaks.into_iter().peekable();
    let mut wraps_before = false;
    for (index, (start, piece)) in inline.pieces.iter().enumerate() {
        let start = *start;
        let end = inline
            .pieces
            .get(index + 1)
            .map_or(text.len(), |next| next.0);
        let level = |at: usize| {
            let levels = levels.as_ref();
            levels.and_then(|all| all.get(at)).copied().unwrap_or(base)
        };
        let mut can_break = |at: usize, wraps: bool| {
            while next_break.next_if(|own| *own < at).is_some() {}
            next_break.peek() == Some(&at) && wraps
        };
        let atom = |kind: AtomKind, span: usize, width: f32| Atom {
            kind,
            range: start..start,
            span,
            width,
            level: level(start.min(text.len().saturating_sub(1))),
            breaks: false,
        };
        match piece {
            Piece::Open(span) => prepared.atoms.push(atom(AtomKind::Open, *span, 0.0)),
            Piece::Close(span) => prepared.atoms.push(atom(AtomKind::Close, *span, 0.0)),
            Piece::Float(id) => prepared.atoms.push(atom(AtomKind::Float(*id), 0, 0.0)),
            Piece::Absolute(id) => prepared.atoms.push(atom(AtomKind::Absolute(*id), 0, 0.0)),
            Piece::Box(id, span) => {
                let wraps = inline.spans[*span].style.text.white_space.wraps();
                let own = Atom {
                    range: start..start + OBJECT.len_utf8(),
                    breaks: can_break(start, wraps || wraps_before),
                    ..atom(AtomKind::Box(*id), *span, 0.0)
                };
                prepared.atoms.push(own);
                wraps_before = wraps;
            }
            Piece::Leader(span) => {
                let style = &inline.spans[*span].style.text;
                let font = prepared.fonts[*span][0];
                let word = fonts.word(font, &text[start..end], style, false);
                let own = Atom {
                    range: start..end,
                    breaks: can_break(start, style.white_space.wraps() || wraps_before),
                    ..atom(AtomKind::Tab, *span, word.width * style.size)
                };
                prepared.atoms.push(Atom {
                    kind: AtomKind::Leader(font, style.size, word),
                    ..own
                });
                wraps_before = style.white_space.wraps();
            }
            Piece::Text(span, small, _) => {
                let style = inline.spans[*span].style.clone();
                let wraps = style.text.white_space.wraps();
                let part = TextPart {
                    text,
                    range: start..end,
                    span: *span,
                    style: &style,
                    size: style.text.size * if *small { SMALL } else { 1.0 },
                };
                let mut words = Vec::new();
                part.divide(
                    |at| can_break(at, wraps || at == start && wraps_before),
                    level,
                    &mut words,
                );
                for (range, breaks) in words {
                    part.shape(range, breaks, &level, fonts, &mut prepared);
                }
                wraps_before = wraps;
            }
        }
    }
    prepared.attach_edges();
    prepared.kern_blanks(inline, fonts);
    prepared.atoms.shrink_to_fit();
    Ok(prepared)
}

/// How far a box or span is above the baseline of the one around it.
fn shift_of(
    align: VerticalAlign,
    [above, below]: [f32; 2],
    parent: &SpanMetrics,
    outer: &Style,
    own: &Style,
) -> f32 {
    match align {
        VerticalAlign::Baseline | VerticalAlign::Top | VerticalAlign::Bottom => 0.0,
        VerticalAlign::Sub => -(outer.text.size / 5.0 + 1.0).floor(),
        VerticalAlign::Super => (outer.text.size / 3.0 + 1.0).floor(),
        VerticalAlign::TextTop => parent.font.ascent - above,
        VerticalAlign::TextBottom => below - parent.font.descent,
        VerticalAlign::Middle => (parent.font.x_height / 2.0).floor() + (below - above) / 2.0,
        VerticalAlign::Raised(length) => {
            let height = match own.text.line_height {
                LineHeight::Px(px) => px,
                LineHeight::Number(number) => number * own.text.size,
                LineHeight::Normal => above + below,
            };
            length.at(height)
        }
    }
}

fn is_rtl_letter(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{200f}' | '\u{202b}' | '\u{202e}' | '\u{2067}'
        | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' | '\u{10800}'..='\u{10fff}'
        | '\u{1e800}'..='\u{1efff}')
}

/// Text of one span.
struct TextPart<'a> {
    text: &'a str,
    range: Range<usize>,
    span: usize,
    style: &'a Style,
    size: f32,
}

impl TextPart<'_> {
    /// Divides it into words and blanks, and tells before which of them a line can end.
    fn divide(
        &self,
        mut can_break: impl FnMut(usize) -> bool,
        level: impl Fn(usize) -> Level,
        out: &mut Vec<(Range<usize>, bool)>,
    ) {
        #[derive(PartialEq, Clone, Copy)]
        enum Class {
            Word,
            Blank,
            Alone,
        }
        let class = |c: char| match c {
            ' '
            | '\u{1680}'
            | '\u{2000}'..='\u{2006}'
            | '\u{2008}'..='\u{200a}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{a0}' => Class::Blank,
            '\n' | '\t' | '\u{ad}' | '\u{200b}' => Class::Alone,
            _ => Class::Word,
        };
        let is_loose = self.style.text.word_break == WordBreak::Always;
        let mut start = self.range.start;
        let mut breaks = can_break(start);
        let mut before: Option<(Class, Level)> = None;
        let mut last_char = ' ';
        for (at, c) in self.text[self.range.clone()].char_indices() {
            let at = self.range.start + at;
            let own = (class(c), level(at));
            if let Some(last) = before {
                // A word is only divided at a soft hyphen if it does not fit.
                let mut here = can_break(at) && last_char != '\u{ad}';
                if is_loose && own.0 == Class::Word && !is_mark(c) {
                    here |= self.style.text.white_space.wraps();
                }
                if here || last != own || own.0 == Class::Alone {
                    out.push((start..at, breaks));
                    (start, breaks) = (at, here);
                }
            }
            before = Some(own);
            last_char = c;
        }
        if start < self.range.end {
            out.push((start..self.range.end, breaks));
        }
    }

    /// Shapes a word or blanks. Letters that a font does not have come from another one.
    fn shape(
        &self,
        range: Range<usize>,
        breaks: bool,
        level: &impl Fn(usize) -> Level,
        fonts: &mut Fonts,
        out: &mut Prepared,
    ) {
        let own = &self.text[range.clone()];
        let level = level(range.start);
        let style = &self.style.text;
        let chosen = out.fonts[self.span].clone();
        let mut push = |kind: AtomKind, range: Range<usize>, width: f32, breaks: bool| {
            out.atoms.push(Atom {
                kind,
                range,
                span: self.span,
                width,
                level,
                breaks,
            });
        };
        match own {
            "\n" => return push(AtomKind::End, range, 0.0, false),
            "\t" => return push(AtomKind::Tab, range, 0.0, breaks),
            "\u{ad}" => return push(AtomKind::SoftHyphen, range, 0.0, false),
            "\u{200b}" => return,
            _ => {}
        }
        let is_blank = own.starts_with(char::is_whitespace);
        let mut start = range.start;
        let mut font = None;
        let mut breaks = breaks;
        let mut end_part = |fonts: &mut Fonts, font: FontId, range: Range<usize>| {
            let own = &self.text[range.clone()];
            let word = fonts.word(font, own, style, level.is_rtl());
            let count = own.chars().filter(|c| !is_mark(*c)).count() as f32;
            let mut width = word.width * self.size + count * style.letter_spacing;
            let kind = if is_blank {
                width += count * style.word_spacing;
                let hangs =
                    !own.contains('\u{a0}') && !matches!(style.white_space, WhiteSpace::Pre);
                AtomKind::Blank(font, self.size, word, hangs)
            } else {
                AtomKind::Word(font, self.size, word)
            };
            push(kind, range, width, breaks);
            breaks = false;
        };
        for (at, c) in own.char_indices() {
            let at = range.start + at;
            let next = match font {
                // Signs that change the letter before them stay with it.
                Some(font) if is_mark(c) => font,
                _ => {
                    // A sign after a character can ask for its picture or for its letter.
                    let is_picture = match own[at - range.start + c.len_utf8()..].chars().next() {
                        Some('\u{fe0f}') => true,
                        Some('\u{fe0e}') => false,
                        _ => crate::fonts::is_emoji(c),
                    };
                    let picture = is_picture.then(|| fonts.for_emoji(c)).flatten();
                    picture.unwrap_or_else(|| fonts.for_char(c, &chosen, style))
                }
            };
            if let Some(last) = font
                && last != next
            {
                end_part(fonts, last, start..at);
                start = at;
            }
            font = Some(next);
        }
        if let Some(font) = font {
            end_part(fonts, font, start..range.end);
        }
    }
}

/// Whether a character changes the one before it.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{591}'..='\u{5bd}'
        | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{900}'..='\u{903}'
        | '\u{93a}'..='\u{94f}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}'
        | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{200c}' | '\u{200d}'
        | '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{fe20}'..='\u{fe2f}'
        | '\u{1f3fb}'..='\u{1f3ff}')
}

impl Prepared {
    /// Fonts move some letters closer to the blanks beside them, such as `A` and `T`.
    fn kern_blanks(&mut self, inline: &Inline, fonts: &mut Fonts) {
        for index in 1..self.atoms.len().saturating_sub(1) {
            let [before, own, after] = &self.atoms[index - 1..=index + 1] else {
                continue;
            };
            let (
                AtomKind::Word(font, size, _),
                AtomKind::Blank(own_font, own_size, blank, _),
                AtomKind::Word(next_font, next_size, _),
            ) = (&before.kind, &own.kind, &after.kind)
            else {
                continue;
            };
            let is_same = [(own_font, own_size), (next_font, next_size)] == [(font, size); 2];
            let is_plain = [before, own, after].iter().all(|atom| !atom.level.is_rtl());
            if !is_same || !is_plain || &inline.text[own.range.clone()] != " " {
                continue;
            }
            let last = inline.text[before.range.clone()].chars().next_back();
            let first = inline.text[after.range.clone()].chars().next();
            let (Some(last), Some(first)) = (last, first) else {
                continue;
            };
            let style = &inline.spans[own.span].style.text;
            let mut width = |text: &str| fonts.word(*font, text, style, false).width;
            let own = width(&format!("{last} ")) - width(&last.to_string())
                + width(&format!(" {first}"))
                - width(&first.to_string())
                - 2.0 * blank.width;
            let own = own * size;
            self.atoms[index].width += own;
        }
    }

    /// Lines end before the edge of an element that starts and after one that ends.
    fn attach_edges(&mut self) {
        let mut index = 0;
        while index < self.atoms.len() {
            let is_open = |atom: &Atom| matches!(atom.kind, AtomKind::Open);
            if !is_open(&self.atoms[index]) {
                index += 1;
                continue;
            }
            let start = index;
            while self.atoms.get(index).is_some_and(is_open) {
                index += 1;
            }
            if let Some(next) = self.atoms.get_mut(index)
                && std::mem::take(&mut next.breaks)
            {
                self.atoms[start].breaks = true;
            }
        }
    }
}

/// Widths of the edges of an element: margin, and border with padding.
fn edge(style: &Style, side: usize, basis: f32) -> [f32; 2] {
    [
        style.margin[side].map_or(0.0, |own| own.at(basis)),
        style.border[side].used() + style.padding[side].at(basis),
    ]
}

/// A line while it is filled.
#[derive(Default)]
struct Filling {
    atoms: Vec<Atom>,
    /// Width with and without blanks at the end.
    width: f32,
    solid: f32,
    has_content: bool,
}

impl Filling {
    fn add(&mut self, atom: Atom) {
        self.width += atom.width;
        match atom.kind {
            AtomKind::Blank(.., true) => {}
            AtomKind::Open | AtomKind::Close | AtomKind::SoftHyphen => {
                if atom.width != 0.0 {
                    self.solid = self.width;
                }
            }
            _ => {
                self.solid = self.width;
                self.has_content = true;
            }
        }
        self.atoms.push(atom);
    }
}

pub(crate) struct LineLayout<'a, 'l> {
    pub inline: &'a Inline,
    pub prepared: &'a Prepared,
    pub fonts: &'a RefCell<Fonts<'l>>,
    pub inner: &'a mut dyn Inner,
    /// Width of the block that percentages refer to.
    pub basis: f32,
}

impl LineLayout<'_, '_> {
    /// Divides the text into lines. Boxes only get their places if `is_final` is set.
    pub fn run(
        mut self,
        available: Available,
        mut context: Option<&mut BlockContext<'_>>,
        is_final: bool,
    ) -> Lines {
        let root = self.inline.spans[0].style.clone();
        let full = match available {
            Available::Least => 0.0,
            Available::Most => f32::INFINITY,
            Available::Px(px) => px,
        };
        let mut lines = Lines {
            lines: Vec::new(),
            width: 0.0,
            height: 0.0,
        };
        let mut sizes: Vec<Option<BoxSize>> = vec![None; self.prepared.atoms.len()];
        let mut rest: std::collections::VecDeque<(usize, Atom)> =
            self.prepared.atoms.iter().cloned().enumerate().collect();
        let indent = match self.inline.is_first {
            true => root.text.indent.at(self.basis),
            false => 0.0,
        };
        // Spans that go on from the line before.
        let mut open: Vec<usize> = Vec::new();
        let mut y = 0.0;
        while !rest.is_empty() {
            let is_first = lines.lines.is_empty();
            let own_indent = if is_first { indent } else { 0.0 };
            let least = self.prepared.spans[0].above + self.prepared.spans[0].below;
            let find = |context: &Option<&mut BlockContext<'_>>, after: Option<usize>, y: f32| {
                let Some(context) = context else {
                    return (0.0, y, full, None);
                };
                let slot = context.find_content_slot(y, least, Clear::None, after);
                match slot.segment_id {
                    None => (0.0, slot.y, full, None),
                    id => (slot.x, slot.y, slot.width, id),
                }
            };
            let (mut x, mut top, mut width, mut segment) = find(&context, None, y);
            let mut filling = Filling::default();
            let mut late = Vec::new();
            let mut is_forced = false;
            'fill: while let Some((_, first)) = rest.front() {
                match first.kind {
                    AtomKind::End => {
                        let (_, atom) = rest.pop_front().unwrap_or_else(|| unreachable!());
                        filling.atoms.push(atom);
                        is_forced = true;
                        break;
                    }
                    AtomKind::Float(id) => {
                        rest.pop_front();
                        let size = self.inner.measure(id, available);
                        let fits = filling.width + own_indent + size.width <= width + TOLERANCE;
                        let Some(own) = context.as_deref_mut() else {
                            filling.width += size.width;
                            filling.solid = filling.width;
                            filling.has_content = true;
                            continue;
                        };
                        if fits || !filling.has_content {
                            self.float(own, id, size, top, is_final);
                            (x, top, width, segment) = find(&context, None, y);
                        } else {
                            late.push((id, size));
                        }
                        continue;
                    }
                    AtomKind::Absolute(id) => {
                        rest.pop_front();
                        if is_final {
                            self.inner
                                .put_absolute(id, x + own_indent + filling.width, top);
                        }
                        continue;
                    }
                    _ => {}
                }
                // What stays together up to the next place where a line can end.
                let mut count = 0;
                let mut unit = [0.0, 0.0];
                for (index, atom) in rest.iter_mut() {
                    let is_end = matches!(
                        atom.kind,
                        AtomKind::End | AtomKind::Float(_) | AtomKind::Absolute(_)
                    );
                    if count > 0 && (atom.breaks || is_end) {
                        break;
                    }
                    let at = filling.width + own_indent + unit[0];
                    atom.width = self.width(*index, atom, available, at, &mut sizes);
                    unit[0] += atom.width;
                    // The edge of an element without any width does not make the blank
                    // before it count.
                    let is_nothing = match atom.kind {
                        AtomKind::Blank(.., true) => true,
                        AtomKind::Open | AtomKind::Close => atom.width == 0.0,
                        _ => false,
                    };
                    if !is_nothing {
                        unit[1] = unit[0];
                    }
                    count += 1;
                }
                let room = width - own_indent - filling.width;
                let fits = unit[1] <= room + TOLERANCE;
                if !fits {
                    // A soft hyphen or the rules of the language can divide the word.
                    if self.divide(&mut rest, count, room, filling.has_content, available) {
                        while let Some((_, atom)) = rest.pop_front() {
                            let ends = matches!(atom.kind, AtomKind::SoftHyphen);
                            filling.add(atom);
                            if ends || rest.front().is_some_and(|(_, next)| next.breaks) {
                                break;
                            }
                        }
                        break 'fill;
                    }
                    if filling.has_content {
                        break;
                    }
                    if segment.is_some() {
                        // Below the next float there can be more room.
                        let next = find(&context, segment, y);
                        if next.1 > top || next.2 > width {
                            (x, top, width, segment) = next;
                            continue;
                        }
                    }
                }
                for _ in 0..count {
                    if let Some((_, atom)) = rest.pop_front() {
                        filling.add(atom);
                    }
                }
            }
            if filling.atoms.is_empty() {
                // Only floats or boxes with a place of their own were left.
                y = self.put_late(late, &mut context, y, is_final).max(y);
                continue;
            }
            let is_last = rest.is_empty();
            let left = x + if root.text.rtl { 0.0 } else { own_indent };
            let mut line = Line {
                top,
                height: 0.0,
                baseline: 0.0,
                placed: Vec::new(),
                fragments: Vec::new(),
            };
            lines.width = lines.width.max(filling.solid + own_indent);
            if available != Available::Least {
                self.shorten(&mut filling, width - own_indent, &root);
            }
            let room = width - own_indent;
            let ends = is_last || is_forced;
            self.finish(&mut line, filling, &mut open, [left, room], ends, is_final);
            y = top + line.height;
            lines.lines.push(line);
            self.put_late(late, &mut context, y, is_final);
        }
        lines.height = y;
        lines
    }

    fn float(
        &mut self,
        context: &mut BlockContext<'_>,
        id: BoxId,
        size: BoxSize,
        y: f32,
        is_final: bool,
    ) {
        let style = self.inner.style(id);
        let side = style
            .float
            .float_direction()
            .unwrap_or(FloatDirection::Left);
        let size = taffy::Size {
            width: size.width,
            height: size.height,
        };
        let clear = style.clear;
        let at = context.place_floated_box(id as u64, size, y, side, clear, false);
        if is_final {
            self.inner.put(id, at.x, at.y);
        }
    }

    fn put_late(
        &mut self,
        late: Vec<(BoxId, BoxSize)>,
        context: &mut Option<&mut BlockContext<'_>>,
        y: f32,
        is_final: bool,
    ) -> f32 {
        for (id, size) in late {
            if let Some(context) = context.as_deref_mut() {
                self.float(context, id, size, y, is_final);
            }
        }
        y
    }

    /// Width of an atom that starts at a distance from the left of the line.
    fn width(
        &mut self,
        index: usize,
        atom: &Atom,
        available: Available,
        at: f32,
        sizes: &mut [Option<BoxSize>],
    ) -> f32 {
        let style = &self.inline.spans[atom.span].style;
        match atom.kind {
            AtomKind::Open | AtomKind::Close => {
                let span = &self.inline.spans[atom.span];
                let is_open = matches!(atom.kind, AtomKind::Open);
                if is_open && !span.starts || !is_open && !span.ends {
                    return 0.0;
                }
                let side = if is_open != style.text.rtl { 3 } else { 1 };
                edge(style, side, self.basis).iter().sum()
            }
            AtomKind::Box(id) => match sizes.get_mut(index) {
                Some(known) => {
                    known
                        .get_or_insert_with(|| self.inner.measure(id, available))
                        .width
                }
                None => self.inner.measure(id, available).width,
            },
            AtomKind::Tab => {
                let font = self.prepared.fonts[atom.span][0];
                let blank = self
                    .fonts
                    .borrow_mut()
                    .word(font, " ", &style.text, false)
                    .width;
                let step = blank * style.text.size + style.text.letter_spacing;
                let step = (step * style.text.tab_size).max(1.0);
                // At least half a blank, so that a tab always shows.
                let next = ((at + step / (2.0 * style.text.tab_size.max(1.0))) / step).ceil();
                next * step - at
            }
            _ => atom.width,
        }
    }

    /// Divides a word that does not fit, so that its first part ends the line.
    fn divide(
        &mut self,
        rest: &mut std::collections::VecDeque<(usize, Atom)>,
        count: usize,
        room: f32,
        has_content: bool,
        available: Available,
    ) -> bool {
        if available == Available::Most {
            return false;
        }
        // At soft hyphens, from the last one that fits.
        let mut at = 0.0;
        let mut found = None;
        let mut starts = Vec::with_capacity(count);
        for (position, (_, atom)) in rest.iter().take(count).enumerate() {
            starts.push(at);
            if matches!(atom.kind, AtomKind::SoftHyphen) {
                let style = &self.inline.spans[atom.span].style;
                let hyphen = self.hyphen(atom.span, style.text.size);
                let is_allowed = style.text.hyphens != Hyphens::None;
                let fits = at + hyphen.1 <= room + TOLERANCE;
                let is_forced = !has_content && found.is_none();
                if is_allowed && position > 0 && (fits || is_forced) {
                    found = Some((position, hyphen.1));
                }
            }
            at += atom.width;
        }
        if let Some((position, width)) = found {
            rest[position].1.width = width;
            if let Some((_, next)) = rest.get_mut(position + 1) {
                next.breaks = true;
            }
            return true;
        }
        let atoms: Vec<_> = rest
            .iter()
            .take(count)
            .map(|(_, atom)| atom.clone())
            .collect();
        for (position, atom) in atoms.iter().enumerate() {
            let AtomKind::Word(font, size, word) = &atom.kind else {
                continue;
            };
            let room = room - starts[position];
            if atom.width <= room + TOLERANCE {
                continue;
            }
            let own = self.inline.spans[atom.span].style.clone();
            let style = &own.text;
            if !style.white_space.wraps() {
                return false;
            }
            let text = &self.inline.text[atom.range.clone()];
            let mut cut = None;
            if style.hyphens == Hyphens::Auto && available != Available::Least {
                cut = self.syllables(text, atom, *font, *size, &own, room);
            }
            let is_loose = match style.word_break {
                WordBreak::Never | WordBreak::Always => false,
                WordBreak::IfNeeded => !has_content && available != Available::Least,
                WordBreak::Anywhere => !has_content || available == Available::Least,
            };
            if cut.is_none() && is_loose {
                // Between any two letters.
                let mut width = 0.0;
                let mut best = 0;
                let mut glyphs: Vec<_> = word.glyphs.iter().collect();
                glyphs.sort_by_key(|glyph| glyph.text.start);
                for glyph in glyphs {
                    if width > room + TOLERANCE && best > 0 {
                        break;
                    }
                    if glyph.text.start > 0 && (width <= room + TOLERANCE || best == 0) {
                        best = glyph.text.start;
                    }
                    width += glyph.advance * size + style.letter_spacing;
                }
                cut = (best > 0 && best < text.len()).then_some((best, false));
            }
            let Some((cut, with_hyphen)) = cut else {
                continue;
            };
            let middle = atom.range.start + cut;
            let mut parts = Vec::new();
            for (range, breaks) in [
                (atom.range.start..middle, atom.breaks),
                (middle..atom.range.end, true),
            ] {
                let own = &self.inline.text[range.clone()];
                let word = self
                    .fonts
                    .borrow_mut()
                    .word(*font, own, style, atom.level.is_rtl());
                let letters = own.chars().filter(|c| !is_mark(*c)).count() as f32;
                let part = Atom {
                    width: word.width * size + letters * style.letter_spacing,
                    kind: AtomKind::Word(*font, *size, word),
                    range,
                    breaks,
                    ..atom.clone()
                };
                parts.push(part);
            }
            if with_hyphen {
                let hyphen = Atom {
                    kind: AtomKind::SoftHyphen,
                    range: middle..middle,
                    width: self.hyphen(atom.span, *size).1,
                    breaks: false,
                    ..atom.clone()
                };
                parts.insert(1, hyphen);
            }
            rest.remove(position);
            for part in parts.into_iter().rev() {
                rest.insert(position, (usize::MAX, part));
            }
            return true;
        }
        false
    }

    /// Glyph and width of a hyphen in the font of a span.
    fn hyphen(&mut self, span: usize, size: f32) -> (Rc<Word>, f32, FontId) {
        let style = self.inline.spans[span].style.clone();
        let fonts = self.prepared.fonts[span].clone();
        let font = self.fonts.borrow_mut().for_char('-', &fonts, &style.text);
        let word = self.fonts.borrow_mut().word(font, "-", &style.text, false);
        let width = word.width * size + style.text.letter_spacing;
        (word, width, font)
    }

    /// The last place where the language divides a word that fits with a hyphen.
    fn syllables(
        &mut self,
        text: &str,
        atom: &Atom,
        font: FontId,
        size: f32,
        style: &Style,
        room: f32,
    ) -> Option<(usize, bool)> {
        let language = style.text.language.as_deref()?;
        let code: [u8; 2] = language
            .get(..2)?
            .to_ascii_lowercase()
            .as_bytes()
            .try_into()
            .ok()?;
        let language = hypher::Lang::from_iso(code)?;
        // Signs around the word do not belong to it.
        let start = text.find(char::is_alphabetic)?;
        let word = &text[start..];
        let end = word
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(word.len());
        let word = &word[..end];
        if word.chars().count() < 5 {
            return None;
        }
        let hyphen = self.hyphen(atom.span, size).1;
        let mut at = start;
        let mut best = None;
        for syllable in hypher::hyphenate(word, language) {
            at += syllable.len();
            if at >= start + word.len() {
                break;
            }
            let part =
                self.fonts
                    .borrow_mut()
                    .word(font, &text[..at], &style.text, atom.level.is_rtl());
            let letters = text[..at].chars().count() as f32;
            let width = part.width * size + letters * style.text.letter_spacing + hyphen;
            if width > room + TOLERANCE {
                break;
            }
            best = Some((at, true));
        }
        best
    }

    /// Cuts off what is beside a box and puts three dots there.
    fn shorten(&mut self, filling: &mut Filling, room: f32, root: &Style) {
        if !root.ellipsis || !root.clips[0] || filling.solid <= room + TOLERANCE {
            return;
        }
        let fonts = self.prepared.fonts[0].clone();
        let font = self.fonts.borrow_mut().for_char('…', &fonts, &root.text);
        let dots = self.fonts.borrow_mut().word(font, "…", &root.text, false);
        let width = dots.width * root.text.size;
        let mut kept = Filling::default();
        for atom in std::mem::take(&mut filling.atoms) {
            if kept.width + atom.width <= room - width {
                kept.add(atom);
                continue;
            }
            if let AtomKind::Word(font, size, word) = &atom.kind {
                let style = &self.inline.spans[atom.span].style.text;
                let text = &self.inline.text[atom.range.clone()];
                let mut at = kept.width;
                let mut end = 0;
                for glyph in &word.glyphs {
                    at += glyph.advance * size + style.letter_spacing;
                    if at > room - width {
                        break;
                    }
                    end = glyph.text.end;
                }
                if end > 0 && end < text.len() {
                    let part = self.fonts.borrow_mut().word(
                        *font,
                        &text[..end],
                        style,
                        atom.level.is_rtl(),
                    );
                    let letters = text[..end].chars().count() as f32;
                    kept.add(Atom {
                        width: part.width * size + letters * style.letter_spacing,
                        range: atom.range.start..atom.range.start + end,
                        kind: AtomKind::Word(*font, *size, part),
                        ..atom
                    });
                }
            }
            break;
        }
        let at = kept.atoms.last().map_or(0, |atom| atom.range.end);
        kept.add(Atom {
            kind: AtomKind::Word(font, root.text.size, dots),
            range: at..at,
            span: 0,
            width,
            level: if self.prepared.is_rtl {
                Level::rtl()
            } else {
                Level::ltr()
            },
            breaks: false,
        });
        *filling = kept;
    }

    /// Gives everything in a line its place.
    fn finish(
        &mut self,
        line: &mut Line,
        filling: Filling,
        open: &mut Vec<usize>,
        [left, room]: [f32; 2],
        is_last: bool,
        is_final: bool,
    ) {
        let root = self.inline.spans[0].style.clone();
        let spans = &self.prepared.spans;
        // The height comes from the block itself and from all that is in the line.
        let mut above = spans[0].above;
        let mut below = spans[0].below;
        let mut at_edges: Vec<(Edge, f32)> = Vec::new();
        let mut sizes = Vec::with_capacity(filling.atoms.len());
        let mut own_spans: Vec<usize> = open.clone();
        for atom in &filling.atoms {
            let mut size = BoxSize::default();
            if let AtomKind::Box(id) = atom.kind {
                size = self.inner.measure(id, Available::Px(self.basis));
                let parent = &spans[atom.span];
                let align = self.inner.style(id).vertical_align;
                let outer = &self.inline.spans[atom.span].style;
                match align {
                    VerticalAlign::Top => at_edges.push((Edge::Top, size.height)),
                    VerticalAlign::Bottom => at_edges.push((Edge::Bottom, size.height)),
                    align => {
                        let parts = [size.baseline, size.height - size.baseline];
                        let own = self.inner.style(id);
                        let shift = parent.shift + shift_of(align, parts, parent, outer, own);
                        above = above.max(parts[0] + shift);
                        below = below.max(parts[1] - shift);
                        // From here on this is the distance of its top from the baseline.
                        size.baseline = parts[0] + shift;
                    }
                }
            } else if !own_spans.contains(&atom.span) {
                own_spans.push(atom.span);
            }
            if let AtomKind::Word(font, ..) = &atom.kind
                && *font != self.prepared.fonts[atom.span][0]
            {
                // Letters that the font of the element does not have.
                let own = &spans[atom.span];
                let style = &self.inline.spans[atom.span].style;
                if own.edge.is_none() && matches!(style.text.line_height, LineHeight::Normal) {
                    let (_, up, down) = metrics_of(style, &mut self.fonts.borrow_mut(), *font);
                    above = above.max(up + own.shift);
                    below = below.max(down - own.shift);
                }
            }
            sizes.push(size);
        }
        for span in own_spans.iter().filter(|span| **span != 0) {
            let own = &spans[*span];
            match own.edge {
                Some(edge) => at_edges.push((edge, own.above + own.below)),
                None => {
                    above = above.max(own.above + own.shift);
                    below = below.max(own.below - own.shift);
                }
            }
        }
        for (edge, height) in &at_edges {
            let missing = (height - above - below).max(0.0);
            match edge {
                Edge::Top => below += missing,
                Edge::Bottom => above += missing,
            }
        }
        line.height = above + below;
        line.baseline = above;

        // Blanks at the end do not count for the alignment.
        let mut atoms = filling.atoms;
        let solid_end = atoms.iter().rposition(|atom| {
            !matches!(
                atom.kind,
                AtomKind::Blank(.., true) | AtomKind::End | AtomKind::SoftHyphen
            ) && !(matches!(atom.kind, AtomKind::Open | AtomKind::Close) && atom.width == 0.0)
                || matches!(atom.kind, AtomKind::SoftHyphen) && atom.width > 0.0
        });
        let solid_end = solid_end.map_or(0, |index| index + 1);
        for atom in &mut atoms[solid_end..] {
            atom.width = 0.0;
        }
        let used: f32 = atoms.iter().map(|atom| atom.width).sum();
        let mut spare = if room.is_finite() { room - used } else { 0.0 };
        let is_leader = |atom: &&mut Atom| matches!(atom.kind, AtomKind::Leader(..));
        let leaders = atoms.iter_mut().filter(is_leader).count();
        if leaders > 0 && spare > 0.0 {
            for atom in atoms.iter_mut().filter(is_leader) {
                atom.width += spare / leaders as f32;
            }
            spare = 0.0;
        }
        let align = match (is_last, root.text.align_last, root.text.align) {
            (true, Some(own), _) => own,
            (true, None, TextAlign::Justify) => TextAlign::Start,
            (_, _, own) => own,
        };
        let is_rtl = root.text.rtl;
        let mut x = left;
        let mut stretch = 0.0;
        match align {
            TextAlign::Justify if spare > 0.0 => {
                let is_blank = |atom: &&Atom| matches!(atom.kind, AtomKind::Blank(..));
                let blanks: usize = atoms[..solid_end]
                    .iter()
                    .filter(is_blank)
                    .map(|atom| self.inline.text[atom.range.clone()].chars().count())
                    .sum();
                if blanks > 0 {
                    stretch = spare / blanks as f32;
                } else if is_rtl {
                    x += spare;
                }
            }
            TextAlign::Center => x += (spare / 2.0).max(0.0),
            TextAlign::Right => x += spare.max(0.0),
            TextAlign::End if !is_rtl => x += spare.max(0.0),
            TextAlign::Start | TextAlign::Justify if is_rtl => x += spare,
            _ => {}
        }

        // From left to right as they are seen.
        let count = atoms.len();
        let mut order: Vec<usize> = (0..count).collect();
        if self.prepared.has_rtl {
            let levels: Vec<Level> = atoms.iter().map(|atom| atom.level).collect();
            order = BidiInfo::reorder_visual(&levels);
        }
        let mut areas: Vec<Option<[f32; 2]>> = vec![None; self.inline.spans.len()];
        let mut ends = vec![[false; 2]; self.inline.spans.len()];
        for span in open.iter() {
            areas[*span] = None;
        }
        for index in order {
            let atom = &atoms[index];
            let mut width = atom.width;
            if stretch > 0.0 && index < solid_end && matches!(atom.kind, AtomKind::Blank(..)) {
                width += stretch * self.inline.text[atom.range.clone()].chars().count() as f32;
            }
            let mut area = [x, x + width];
            let style = &self.inline.spans[atom.span].style;
            match &atom.kind {
                AtomKind::Open | AtomKind::Close => {
                    let is_open = matches!(atom.kind, AtomKind::Open);
                    let span = &self.inline.spans[atom.span];
                    let is_edge = if is_open { span.starts } else { span.ends };
                    ends[atom.span][usize::from(!is_open)] = is_edge;
                    if is_edge {
                        let side = if is_open != style.text.rtl { 3 } else { 1 };
                        let [margin, _] = edge(style, side, self.basis);
                        match side {
                            3 => area[0] += margin,
                            _ => area[1] -= margin,
                        }
                    }
                }
                AtomKind::Box(id) => {
                    let size = &sizes[index];
                    let align = self.inner.style(*id).vertical_align;
                    let y = match align {
                        VerticalAlign::Top => 0.0,
                        VerticalAlign::Bottom => line.height - size.height,
                        _ => above - size.baseline,
                    };
                    if is_final {
                        self.inner.put(*id, x, line.top + y);
                    }
                    line.placed.push(Placed {
                        x,
                        width,
                        span: atom.span,
                        content: PlacedContent::Box(*id),
                    });
                }
                AtomKind::Word(font, size, word) | AtomKind::Blank(font, size, word, _)
                    if is_final && index < solid_end =>
                {
                    let is_blank = matches!(atom.kind, AtomKind::Blank(..));
                    let extra = if is_blank {
                        stretch + style.text.word_spacing
                    } else {
                        0.0
                    };
                    let part = Part::new(word, &atom.range, extra + style.text.letter_spacing);
                    self.add_glyphs(line, *font, *size, part, [x, width], atom.span);
                }
                AtomKind::Leader(font, size, word) if is_final => {
                    // Those of all lines end at the same place.
                    let own = (word.width * size).max(0.1);
                    let count = (width / own + 0.01).floor().min(10_000.0);
                    let part = Part {
                        copies: count as u32,
                        ..Part::new(word, &atom.range, 0.0)
                    };
                    let used = own * count;
                    let start = if is_rtl { x } else { x + width - used };
                    self.add_glyphs(line, *font, *size, part, [start, used], atom.span);
                }
                AtomKind::SoftHyphen if is_final && atom.width > 0.0 => {
                    let size = style.text.size;
                    let (word, _, font) = self.hyphen(atom.span, size);
                    // It is no part of the text, so that the word can be found.
                    let at = atom.range.start;
                    let part = Part::new(&word, &(at..at), 0.0);
                    self.add_glyphs(line, font, size, part, [x, width], atom.span);
                }
                _ => {}
            }
            let is_seen = index < solid_end || width > 0.0;
            let mut span = atom.span;
            while is_final && is_seen && span != 0 {
                let own = areas[span].get_or_insert(area);
                *own = [own[0].min(area[0]), own[1].max(area[1])];
                span = self.inline.spans[span].parent;
            }
            x += width;
        }
        // Elements that go on in the next line.
        for atom in &atoms {
            match atom.kind {
                AtomKind::Open => open.push(atom.span),
                AtomKind::Close => open.retain(|own| *own != atom.span),
                _ => {}
            }
        }
        if is_final {
            for (span, area) in areas.iter().enumerate() {
                if let Some(x) = area {
                    line.fragments.push(Fragment {
                        span,
                        x: *x,
                        starts: ends[span][0],
                        ends: ends[span][1],
                    });
                }
            }
            for own in &mut line.placed {
                if let PlacedContent::Glyphs { parts, .. } = &mut own.content {
                    parts.shrink_to_fit();
                }
            }
            line.placed.shrink_to_fit();
            line.fragments.shrink_to_fit();
        }
    }

    /// Adds glyphs to those before them if nothing is between.
    fn add_glyphs(
        &self,
        line: &mut Line,
        font: FontId,
        size: f32,
        part: Part,
        [x, width]: [f32; 2],
        span: usize,
    ) {
        if let Some(Placed {
            x: start,
            width: before,
            span: other,
            content:
                PlacedContent::Glyphs {
                    font: own,
                    size: own_size,
                    parts,
                },
        }) = line.placed.last_mut()
            && (*own, *own_size, *other) == (font, size, span)
            && (*start + *before - x).abs() < 0.01
        {
            parts.push(part);
            *before += width;
            return;
        }
        line.placed.push(Placed {
            x,
            width,
            span,
            content: PlacedContent::Glyphs {
                font,
                size,
                parts: vec![part],
            },
        });
    }
}
