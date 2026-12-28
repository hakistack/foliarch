//! Lays out equations.
//!
//! The rules are those of appendix G of the TeXbook with the constants of the
//! OpenType `MATH` table, which is also what Word follows. Inside a box, the
//! origin is the left end of the baseline and vertical positions count
//! downwards, while `ascent` and shifts count upwards.

use std::collections::VecDeque;

use foliarch_core::drawing::{Drawing, PathCommand, Stroke};
use foliarch_core::math::{
    ColumnAlign, Equation, FractionStyle, MathAnchor, MathGap, MathJustification, MathKind,
    MathNode, MathStyle, MathSymbols, is_primes,
};
use foliarch_core::word::{Alignment, BreakKind, Inline, Rgb, Run, RunProps};
use foliarch_core::{DiagnosticKind, Result, Twips};
use read_fonts::tables::math::{MathConstant, MathKernCorner, StretchAxis};

use crate::display::{Area, Glyph, GlyphRun, Group, Item, Outline, TextMode};
use crate::flow::{Column, Flow};
use crate::fonts::FontId;
use crate::lines::contrast;
use crate::math_font::{Growth, MathFont, Sign};
use crate::math_symbols::{Class, combining, space_width, spacing, styled, typeset};

/// Deepest nesting that is laid out. Importers stop at 64, and a background
/// counts as a level.
const MAX_DEPTH: usize = 130;
/// Largest extent of a piece above or below the baseline.
const MAX_EXTENT: f32 = 131_072.0;
/// Part of its content that an ordinary bracket has to cover, so that it does
/// not grow (`\delimiterfactor` in plain TeX).
const BRACKET_ENOUGH: f32 = 0.901;
/// Part of its content that a larger bracket covers, and the most that it
/// leaves out as a fraction of the font size. Word covers more than plain TeX.
const BRACKET_COVER: f32 = 0.95;
const BRACKET_SHORTFALL: f32 = 0.2;
/// Height of an ordinary line of a stack above and below its baseline, and
/// the space between two, as fractions of the font size.
const LINE_ASCENT: f32 = 0.7;
const LINE_DESCENT: f32 = 0.3;
const LINE_GAP: f32 = 0.2;
/// Space beside a fraction (`\nulldelimiterspace` in plain TeX) or a matrix.
const SIDE: f32 = 0.12;
/// Smallest distance of limits from their operator.
const LIMIT_GAP: f32 = 0.1;

/// How a piece of an equation relates to the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// Belongs to the same row.
    Joined,
    /// Starts with an operator, before which a line may end.
    Operator,
    /// Starts at an alignment point.
    Mark,
    /// Starts on a new line.
    Line,
}

/// A part of an equation that a line cannot divide, or ruby. Item positions count
/// from the left end of the baseline.
#[derive(Clone, Debug)]
pub(crate) struct InlinePiece {
    pub width: f32,
    pub ascent: i32,
    pub descent: i32,
    pub items: Vec<Item>,
    pub start: Start,
    /// Whether proportional line spacing grows with its height.
    pub spaced: bool,
    /// Alignment of its line, for an equation on lines of its own.
    pub alignment: Option<Alignment>,
}

/// Size and position of the parts of a formula (chapter 17 of the TeXbook).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    /// On lines of its own.
    Display,
    /// In a line of text.
    Text,
    Script,
    ScriptScript,
}

#[derive(Clone, Copy, Debug)]
struct Style {
    level: Level,
    /// Whether superscripts are raised less, as below a line.
    cramped: bool,
}

impl Style {
    fn cramped(self) -> Self {
        Self {
            cramped: true,
            ..self
        }
    }

    fn script(self) -> Self {
        Self {
            level: match self.level {
                Level::Display | Level::Text => Level::Script,
                Level::Script | Level::ScriptScript => Level::ScriptScript,
            },
            ..self
        }
    }

    /// Style of the parts of a fraction.
    fn part(self) -> Self {
        match self.level {
            Level::Display => self.text(),
            _ => self.script(),
        }
    }

    /// Style without the generous spacing of an equation on its own lines.
    fn text(self) -> Self {
        Self {
            level: self.level.max(Level::Text),
            ..self
        }
    }

    fn is_display(self) -> bool {
        self.level == Level::Display
    }
}

/// Character formatting of an item.
struct Look {
    /// Font size before the reduction of scripts.
    size: f32,
    color: Rgb,
    background: Option<Rgb>,
    props: RunProps,
}

/// A character with its glyph.
#[derive(Clone, Debug)]
struct Symbol {
    font: FontId,
    id: u32,
    c: char,
    size: f32,
    color: Rgb,
    advance: f32,
    /// How far it leans out to the right.
    italic: f32,
    ascent: f32,
    descent: f32,
}

/// Laid out content.
#[derive(Clone, Debug, Default)]
struct MathBox {
    width: f32,
    ascent: f32,
    descent: f32,
    /// How far the last glyph leans out over the width.
    italic: f32,
    /// Roles towards the content before and after.
    left: Class,
    right: Class,
    /// The glyph of a box that consists of only one.
    symbol: Option<Symbol>,
    /// Whether scripts are placed as beside a character of any height.
    plain: bool,
    items: Vec<Item>,
}

impl MathBox {
    fn full_width(&self) -> f32 {
        self.width + self.italic
    }

    /// Adds the content of another box, moved to the right and down.
    fn place(&mut self, other: Self, x: f32, y: f32) {
        self.ascent = self.ascent.max(other.ascent - y);
        self.descent = self.descent.max(other.descent + y);
        self.width = self.width.max(x + other.full_width());
        self.items.extend(other.items.into_iter().map(|mut item| {
            item.translate(x, y);
            item
        }));
    }

    fn rule(&mut self, area: Area, color: Rgb) {
        self.items.push(Item::Rect(area, color));
    }
}

/// An element of a row before spacing.
enum Content {
    Symbol(Symbol),
    Box(MathBox),
    Space(f32),
    Mark,
}

struct Atom {
    left: Class,
    right: Class,
    content: Content,
}

/// Joins atoms, and glyphs of the same kind into runs.
#[derive(Default)]
struct Builder {
    out: MathBox,
    count: usize,
    symbols: usize,
    text: String,
    glyphs: Vec<Glyph>,
    /// Formatting and start of the collected glyphs.
    open: Option<(FontId, f32, Rgb, f32)>,
}

impl Builder {
    fn skip(&mut self, width: f32) {
        if width != 0.0 {
            self.flush();
            self.out.width += width;
        }
    }

    fn upright(&mut self) {
        let italic = std::mem::take(&mut self.out.italic);
        self.skip(italic);
    }

    fn symbol(&mut self, symbol: Symbol) {
        if symbol.italic <= 0.0 {
            self.upright();
        }
        let key = (symbol.font, symbol.size, symbol.color);
        if self.open.is_none_or(|(a, b, c, _)| (a, b, c) != key) {
            self.flush();
            self.open = Some((key.0, key.1, key.2, self.out.width));
        }
        let start = self.text.len();
        self.text.push(symbol.c);
        self.glyphs.push(Glyph {
            id: symbol.id,
            text: start..self.text.len(),
            advance: symbol.advance / symbol.size,
            x_offset: 0.0,
            y_offset: 0.0,
        });
        let out = &mut self.out;
        out.width += symbol.advance;
        out.italic = symbol.italic;
        out.ascent = out.ascent.max(symbol.ascent);
        out.descent = out.descent.max(symbol.descent);
        self.count += 1;
        self.symbols += 1;
        out.symbol = (self.count == 1).then_some(symbol);
    }

    fn boxed(&mut self, content: MathBox) {
        self.upright();
        self.flush();
        self.count += 1;
        let (x, italic) = (self.out.width, content.italic);
        if self.count == 1 {
            // A box on its own keeps what is known about it.
            let items = std::mem::take(&mut self.out.items);
            self.out = content;
            self.out.items.splice(0..0, items);
            self.symbols = usize::from(self.out.plain);
            if x != 0.0 {
                let content = std::mem::take(&mut self.out);
                self.out.place(content, x, 0.0);
                self.out.width -= italic;
                self.out.italic = italic;
            }
            return;
        }
        self.out.symbol = None;
        self.out.place(content, x, 0.0);
        self.out.width -= italic;
        self.out.italic = italic;
    }

    fn flush(&mut self) {
        if let Some((font, size, color, x)) = self.open.take() {
            self.out.items.push(Item::Text(GlyphRun {
                font,
                size,
                color,
                x,
                y: 0.0,
                text: std::mem::take(&mut self.text).into(),
                glyphs: std::mem::take(&mut self.glyphs),
                upright: false,
                stretch: 1.0,
                mode: TextMode::Filled,
            }));
        }
    }

    fn finish(mut self) -> MathBox {
        self.flush();
        self.out.plain = self.count > 0 && self.symbols == self.count;
        self.out
    }
}

/// A row, or the part of one between two places where it can be divided.
struct Piece {
    content: MathBox,
    start: Start,
}

impl Flow<'_, '_> {
    /// Lays out the equations of a paragraph.
    pub(crate) fn equations(
        &mut self,
        runs: &[(&Run, RunProps)],
        base: &RunProps,
        background: Option<Rgb>,
        width: i32,
        column: &Column,
    ) -> Result<VecDeque<Vec<InlinePiece>>> {
        let mut out = VecDeque::new();
        let content = runs
            .iter()
            .flat_map(|(run, _)| run.content.iter().map(|item| (item, &run.props.font)));
        let content: Vec<_> = content.collect();
        for (i, (item, font)) in content.iter().enumerate() {
            let Inline::Equation(equation) = item else {
                continue;
            };
            // Word shows an equation with text beside it like one inside
            // the text, whatever the file says.
            let mut before = content[..i].iter().rev().map(|(item, _)| *item);
            let after = content[i + 1..].iter().map(|(item, _)| *item);
            let before = before.find(|item| !is_blank(item));
            let alone = ends_line(before) && ends_line(after.into_iter().find(|i| !is_blank(i)));
            let family = font.as_deref().unwrap_or("Cambria Math");
            let font = self.fonts.math(family, &mut self.diagnostics)?;
            let mut setter = Setter {
                flow: self,
                column,
                base,
                contrast: contrast(background),
                font,
                family: family.to_owned(),
                depth: 0,
            };
            let mut pieces = setter.equation(equation, alone, width as f32)?;
            if let (Some(Inline::Equation(_)), Some(first)) = (before, pieces.first_mut())
                && alone
                && equation.display.is_some()
            {
                first.start = Start::Line;
            }
            out.push_back(pieces);
        }
        Ok(out)
    }
}

/// Whether an item leaves the line to an equation beside it.
fn is_blank(item: &Inline) -> bool {
    match item {
        Inline::Text(text) => text.trim().is_empty(),
        Inline::Drawing(drawing) => drawing.placement.is_some(),
        _ => false,
    }
}

fn ends_line(item: Option<&Inline>) -> bool {
    match item {
        None | Some(Inline::Break(BreakKind::Line | BreakKind::Clear)) => true,
        Some(Inline::Equation(equation)) => equation.display.is_some(),
        _ => false,
    }
}

/// Lays out one equation.
struct Setter<'s, 'd, 'l> {
    flow: &'s mut Flow<'d, 'l>,
    column: &'s Column,
    /// Character formatting of the paragraph.
    base: &'s RunProps,
    /// Colour of text that names none.
    contrast: Rgb,
    font: MathFont,
    /// The font that the document asks for.
    family: String,
    depth: usize,
}

impl Setter<'_, '_, '_> {
    fn equation(
        &mut self,
        equation: &Equation,
        alone: bool,
        width: f32,
    ) -> Result<Vec<InlinePiece>> {
        let display = equation.display.filter(|_| alone);
        let style = Style {
            level: match display {
                Some(_) => Level::Display,
                None => Level::Text,
            },
            cramped: false,
        };
        let leading = self.font.constant(MathConstant::MathLeading).max(0.0);
        let leading = leading * self.size(&self.look(&RunProps::default()), style);
        let mut lines = Vec::new();
        for line in &equation.lines {
            lines.push((
                line.below_operator,
                self.pieces(&line.content, style, true)?,
            ));
        }
        let Some(display) = display else {
            let pieces = lines.into_iter().enumerate().flat_map(|(i, (_, pieces))| {
                pieces.into_iter().enumerate().map(move |(j, piece)| {
                    let start = if i > 0 && j == 0 {
                        Start::Line
                    } else {
                        piece.start
                    };
                    finished(piece.content, start, None, leading)
                })
            });
            return Ok(pieces.collect());
        };

        // Positions of the operators of the first line.
        let mut operators = Vec::new();
        let mut x = 0.0;
        for piece in lines.first().map_or(&[][..], |(_, pieces)| pieces) {
            if piece.start == Start::Operator {
                operators.push(x);
            }
            x += piece.content.full_width();
        }
        let mark = |pieces: &[Piece]| {
            let at = pieces.iter().position(|p| p.start == Start::Mark)?;
            Some(pieces[..at].iter().map(|p| p.content.full_width()).sum())
        };
        let marks: Vec<Option<f32>> = lines.iter().map(|(_, pieces)| mark(pieces)).collect();
        let furthest = marks.iter().flatten().copied().fold(0.0, f32::max);
        let indent = (display.wrap_indent.0 as f32).clamp(0.0, (width / 2.0).max(0.0));
        let mut rows = Vec::new();
        let mut grouped = display.justification == MathJustification::CenterGroup;
        for ((below, pieces), mark) in lines.into_iter().zip(marks) {
            let below = below.and_then(|n| operators.get(usize::from(n).checked_sub(1)?));
            let offset = match (below, mark) {
                (Some(below), _) => *below,
                (None, Some(mark)) => furthest - mark,
                (None, None) => 0.0,
            };
            grouped |= offset > 0.0 || mark.is_some();
            let mut row = Builder::default();
            row.skip(offset);
            for piece in pieces {
                let full = row.out.full_width() + piece.content.full_width() > width;
                if full && row.count > 0 && piece.start == Start::Operator {
                    rows.push(std::mem::take(&mut row).finish());
                    row.skip(offset + indent);
                    grouped = true;
                }
                row.boxed(piece.content);
            }
            rows.push(row.finish());
        }
        let widest = rows.iter().map(MathBox::full_width).fold(0.0, f32::max);
        let alignment = match display.justification {
            MathJustification::CenterGroup | MathJustification::Center => Alignment::Center,
            MathJustification::Left => Alignment::Start,
            MathJustification::Right => Alignment::End,
        };
        let rows = rows.into_iter().enumerate().map(|(i, mut row)| {
            if grouped {
                row.width = widest - row.italic;
            }
            let start = if i > 0 { Start::Line } else { Start::Joined };
            finished(row, start, Some(alignment), leading)
        });
        Ok(rows.collect())
    }

    fn look(&self, props: &RunProps) -> Look {
        let props = self.flow.doc.styles.resolve_run(self.base, props);
        Look {
            size: props.size.unwrap_or_default().0.clamp(1, 32_760) as f32,
            color: props
                .color
                .and_then(|color| match color {
                    foliarch_core::word::Color::Rgb(color) => Some(color),
                    foliarch_core::word::Color::Auto => None,
                })
                .unwrap_or(self.contrast),
            background: props.background.flatten(),
            props,
        }
    }

    /// Font size at a level.
    fn size(&self, look: &Look, style: Style) -> f32 {
        look.size
            * match style.level {
                Level::Display | Level::Text => 1.0,
                Level::Script => self.font.constant(MathConstant::ScriptPercentScaleDown),
                Level::ScriptScript => self
                    .font
                    .constant(MathConstant::ScriptScriptPercentScaleDown),
            }
    }

    /// Lays out a row as a whole.
    fn row(&mut self, nodes: &[MathNode], style: Style) -> Result<MathBox> {
        let pieces = self.pieces(nodes, style, false)?;
        Ok(joined(pieces))
    }

    /// Lays out a row in pieces that start at alignment points and, if
    /// `divide` is set, at operators.
    fn pieces(&mut self, nodes: &[MathNode], style: Style, divide: bool) -> Result<Vec<Piece>> {
        let mut atoms = Vec::new();
        if self.depth < MAX_DEPTH {
            self.depth += 1;
            for node in nodes {
                self.atoms(node, style, &mut atoms)?;
            }
            self.depth -= 1;
        } else if !nodes.is_empty() {
            self.flow.diagnostics.report(
                DiagnosticKind::Unsupported,
                "equation.depth",
                "a part of an equation was left out: it is nested too deeply",
            );
        }
        settle_binary(&mut atoms);

        let mu = self.size(&self.look(&RunProps::default()), style) / 18.0;
        let script = style.level >= Level::Script;
        let left = atoms.iter().find(|a| !a.is_blank()).map(|a| a.left);
        let mut out = Vec::new();
        let mut builder = Builder::default();
        let mut start = Start::Joined;
        let mut previous = None;
        let mut marks = 0;
        let mut open_brackets = 0_i32;
        let mut cut = |builder: &mut Builder, next: Start, right: Option<Class>| {
            let mut content = std::mem::take(builder).finish();
            content.width += std::mem::take(&mut content.italic);
            content.right = right.unwrap_or_default();
            out.push(Piece {
                content,
                start: std::mem::replace(&mut start, next),
            });
        };
        for atom in atoms {
            if let Content::Mark = atom.content {
                marks += 1;
                continue;
            }
            let blank = atom.is_blank();
            if let Some(previous) = previous.filter(|_| !blank) {
                builder.skip(mu * Class::space(previous, atom.left, script));
            }
            let marked = marks > 0;
            for _ in 0..std::mem::take(&mut marks) {
                cut(&mut builder, Start::Mark, previous);
            }
            let operator = matches!(atom.left, Class::Relation | Class::Binary)
                && !matches!(previous, None | Some(Class::Relation | Class::Binary));
            if divide && operator && !marked && open_brackets <= 0 {
                cut(&mut builder, Start::Operator, previous);
            }
            if !blank {
                previous = Some(atom.right);
            }
            match atom.content {
                Content::Symbol(symbol) => {
                    open_brackets += match atom.left {
                        Class::Opening => 1,
                        Class::Closing => -1,
                        _ => 0,
                    };
                    builder.symbol(symbol);
                }
                Content::Box(content) => builder.boxed(content),
                Content::Space(width) => {
                    builder.upright();
                    builder.skip(width);
                }
                Content::Mark => {}
            }
        }
        for _ in 0..marks {
            cut(&mut builder, Start::Mark, previous);
        }
        let mut last = builder.finish();
        last.right = previous.unwrap_or_default();
        out.push(Piece {
            content: last,
            start,
        });
        if let Some(first) = out.first_mut() {
            first.content.left = left.unwrap_or_default();
        }
        Ok(out)
    }

    fn atoms(&mut self, node: &MathNode, style: Style, out: &mut Vec<Atom>) -> Result<()> {
        let look = self.look(&node.props);
        if look.props.hidden == Some(true) {
            return Ok(());
        }
        match &node.kind {
            _ if look.background.is_some() => {
                let mut content = self.highlighted(node, &look, style)?;
                if let MathKind::Symbols(symbols) = &node.kind
                    && !symbols.literal
                {
                    // Its neighbours decide on the space around an operator.
                    let class = |c: Option<char>| c.map(|c| Class::of(typeset(c)));
                    let mut chars = symbols.text.chars();
                    content.left = class(chars.next()).unwrap_or_default();
                    content.right = class(chars.next_back()).unwrap_or(content.left);
                }
                out.push(content.into());
            }
            MathKind::Symbols(symbols) => self.symbols(symbols, &look, style, out)?,
            MathKind::AlignmentPoint => out.push(Atom {
                left: Class::default(),
                right: Class::default(),
                content: Content::Mark,
            }),
            kind => {
                let content = self.structure(kind, &look, style)?;
                out.push(content.into());
            }
        }
        Ok(())
    }

    /// Puts an item in front of its background.
    fn highlighted(&mut self, node: &MathNode, look: &Look, style: Style) -> Result<MathBox> {
        let mut plain = node.clone();
        plain.props = RunProps {
            background: Some(None),
            ..look.props.clone()
        };
        let mut out = self.row(&[plain], style)?;
        let em = self.size(look, style);
        let (ascent, descent) = (
            out.ascent.max(em * LINE_ASCENT),
            out.descent.max(em * LINE_DESCENT),
        );
        if let Some(color) = look.background {
            let area = Area {
                x: 0.0,
                y: -ascent,
                width: out.full_width(),
                height: ascent + descent,
            };
            out.items.insert(0, Item::Rect(area, color));
        }
        Ok(out)
    }

    fn symbols(
        &mut self,
        symbols: &MathSymbols,
        look: &Look,
        style: Style,
        out: &mut Vec<Atom>,
    ) -> Result<()> {
        let size = self.size(look, style);
        let mut before = None;
        let mut chars = symbols.text.chars().peekable();
        while let Some(c) = chars.next() {
            let after_digit = before.replace(c).is_some_and(|c: char| c.is_ascii_digit());
            if let Some(width) = space_width(c) {
                out.push(Atom {
                    left: Class::default(),
                    right: Class::default(),
                    content: Content::Space(width * size),
                });
                continue;
            }
            // The comma in 1,234 is part of the number.
            let in_number = matches!(c, ',' | '.')
                && after_digit
                && chars.peek().is_some_and(char::is_ascii_digit);
            let class = match symbols.literal || in_number {
                true => Class::Ordinary,
                false => Class::of(typeset(c)),
            };
            let symbol = self.symbol(c, symbols.style, look.color, size)?;
            out.push(Atom {
                left: class,
                right: class,
                content: Content::Symbol(symbol),
            });
        }
        Ok(())
    }

    /// Finds the glyph for a character: in the font for formulas, else in
    /// another style of it, else in any font.
    fn symbol(&mut self, c: char, style: MathStyle, color: Rgb, size: f32) -> Result<Symbol> {
        let c = typeset(c);
        let style = MathStyle {
            italic: style.italic && c.is_alphabetic(),
            ..style
        };
        let own = styled(c, style);
        let plain = MathStyle::default();
        let in_formulas = own
            .or((style == plain).then_some(c))
            .and_then(|c| self.font.face.glyph(c));
        let (font, glyph) = match in_formulas {
            Some(glyph) => (self.font.id, glyph),
            None => self.text_glyph(c, own.unwrap_or(c), style)?,
        };
        let face = &self.flow.fonts.get(font).face;
        let ink = face.ink(glyph.id);
        Ok(Symbol {
            font,
            id: glyph.id,
            c,
            size,
            color,
            advance: glyph.advance * size,
            italic: match style.italic || self.font.id == font {
                true => face.italics_correction(glyph.id) * size,
                false => 0.0,
            },
            ascent: ink.top * size,
            descent: -ink.bottom * size,
        })
    }

    fn text_glyph(&mut self, c: char, own: char, style: MathStyle) -> Result<(FontId, Glyph)> {
        let (bold, italic) = (style.bold, style.italic);
        let fonts = &mut self.flow.fonts;
        // Blackboard bold and the like look nothing like ordinary letters.
        if style.alphabet != Default::default()
            && own != c
            && let Some(font) = fonts.fallback(own, false, false)
            && let Some(glyph) = fonts.get(font).face.glyph(own)
        {
            return Ok((font, glyph));
        }
        let family = &self.font.family;
        let diagnostics = &mut self.flow.diagnostics;
        let font = fonts.select(family, bold, italic, Some((c, None)), diagnostics)?;
        if let Some(glyph) = fonts.get(font).face.glyph(c) {
            return Ok((font, glyph));
        }
        if let Some(font) = fonts.fallback(c, bold, italic)
            && let Some(glyph) = fonts.get(font).face.glyph(c)
        {
            return Ok((font, glyph));
        }
        diagnostics.report(
            DiagnosticKind::Unsupported,
            "font.missing-glyph",
            format!("no installed font has a glyph for U+{:04X}", u32::from(c)),
        );
        let missing = Glyph {
            id: 0,
            text: 0..c.len_utf8(),
            advance: self.font.face.advance(0),
            x_offset: 0.0,
            y_offset: 0.0,
        };
        Ok((self.font.id, missing))
    }

    /// A sign that the structure draws, in upright type.
    fn sign(&mut self, c: char, look: &Look, style: Style) -> Result<Symbol> {
        let size = self.size(look, style);
        self.symbol(c, MathStyle::default(), look.color, size)
    }

    fn structure(&mut self, kind: &MathKind, look: &Look, style: Style) -> Result<MathBox> {
        let em = self.size(look, style);
        match kind {
            MathKind::Symbols(_) | MathKind::AlignmentPoint => Ok(MathBox::default()),
            MathKind::Text(text) => self.text(text, look, em),
            MathKind::Drawing(drawing) => self.drawing(drawing),
            MathKind::Fraction {
                style: kind,
                numerator,
                denominator,
            } => {
                let parts = match kind {
                    FractionStyle::Linear => style,
                    _ => style.part(),
                };
                let numerator = self.row(numerator, parts)?;
                let denominator = self.row(denominator, parts.cramped())?;
                match kind {
                    FractionStyle::Bar | FractionStyle::NoBar => {
                        let bar = *kind == FractionStyle::Bar;
                        Ok(self.fraction([numerator, denominator], bar, look, style))
                    }
                    _ => {
                        let skewed = *kind == FractionStyle::Skewed;
                        self.slashed([numerator, denominator], skewed, look, style)
                    }
                }
            }
            MathKind::Scripts {
                base,
                sub,
                sup,
                before,
            } => {
                let base = self.row(base, style)?;
                let primes = sup.as_deref().is_some_and(is_primes);
                let sub = self.optional(sub.as_deref(), style.script().cramped())?;
                // Fonts draw a prime raised and in its final size.
                let sup_style = if primes { style } else { style.script() };
                let sup = self.optional(sup.as_deref(), sup_style)?;
                let lean = base.italic;
                Ok(match before {
                    true => self.prescripts(base, [sub, sup], em, style),
                    false => self.scripts(base, [sub, sup], [0.0, lean], primes, em, style),
                })
            }
            MathKind::Radical { degree, radicand } => {
                let degree_style = Style {
                    level: Level::ScriptScript,
                    cramped: true,
                };
                let degree = self.optional(degree.as_deref(), degree_style)?;
                let radicand = self.row(radicand, style.cramped())?;
                self.radical(degree, radicand, look, style)
            }
            MathKind::Nary {
                operator,
                grow,
                limits_over,
                sub,
                sup,
                body,
            } => {
                let sub = self.optional(sub.as_deref(), style.script().cramped())?;
                let sup = self.optional(sup.as_deref(), style.script())?;
                let body = self.row(body, style)?;
                let height = if *grow {
                    body.ascent + body.descent
                } else {
                    0.0
                };
                let (sign, lean) = self.operator(*operator, height, look, style)?;
                let mut out = match *limits_over && style.is_display() {
                    true => self.limits(sign, [sub, sup], lean, em),
                    false => self.scripts(sign, [sub, sup], [-lean, 0.0], false, em, style),
                };
                out.left = Class::Operator;
                out.right = Class::Operator;
                // A bracket after the sign needs space too.
                if body.left == Class::Opening {
                    out.width += em / 6.0;
                }
                Ok(self.followed(out, body, em, style))
            }
            MathKind::Delimiters {
                open,
                close,
                separator,
                grow,
                centered,
                parts,
            } => {
                let signs = [*open, *separator, *close];
                let mut contents = Vec::with_capacity(parts.len());
                for part in parts {
                    contents.push(self.row(part, style)?);
                }
                self.delimited(signs, contents, (*grow, *centered), look, style)
            }
            MathKind::Accent { accent, base } => self.accent(*accent, base, look, style),
            MathKind::Bar { above, base } => {
                let base = self.row(base, style.cramped())?;
                Ok(self.bar(base, *above, look, em))
            }
            MathKind::GroupSign {
                sign,
                above,
                sign_on_baseline,
                base,
            } => {
                let base = self.row(base, style)?;
                self.group_sign(*sign, [*above, *sign_on_baseline], base, look, style)
            }
            MathKind::Limit { above, base, limit } => {
                let base = self.row(base, style)?;
                let limit = self.row(limit, style.script().cramped())?;
                let limits = match above {
                    true => [None, Some(limit)],
                    false => [Some(limit), None],
                };
                Ok(self.limits(base, limits, 0.0, em))
            }
            MathKind::Function { name, argument } => {
                let mut name = self.row(name, style)?;
                let argument = self.row(argument, style)?;
                (name.left, name.right) = (Class::Operator, Class::Operator);
                Ok(self.followed(name, argument, em, style))
            }
            MathKind::Matrix {
                columns,
                anchor,
                row_gap,
                column_gap,
                rows,
            } => {
                let mut cells = Vec::with_capacity(rows.len());
                for row in rows {
                    let mut line = Vec::with_capacity(row.len());
                    for cell in row {
                        line.push(self.row(cell, style.text())?);
                    }
                    cells.push(line);
                }
                let align = |column: usize| columns.get(column).copied().unwrap_or_default();
                Ok(self.stack(cells, align, *column_gap, *row_gap, *anchor, em))
            }
            MathKind::EquationArray {
                anchor,
                row_gap,
                rows,
            } => {
                let mut lines = Vec::with_capacity(rows.len());
                for row in rows {
                    let pieces = self.pieces(row, style, false)?;
                    lines.push(pieces.into_iter().map(|p| p.content).collect::<Vec<_>>());
                }
                // Odd marks align and even ones begin the next group.
                let marked = lines.iter().any(|line| line.len() > 1);
                let align = |column: usize| match (marked, column % 2) {
                    (false, _) => ColumnAlign::Center,
                    (true, 0) => ColumnAlign::Right,
                    (true, _) => ColumnAlign::Left,
                };
                Ok(self.stack(lines, align, MathGap::Ems(0.0), *row_gap, *anchor, em))
            }
            MathKind::Group {
                operator,
                differential,
                body,
            } => {
                let mut out = self.row(body, style)?;
                if *operator {
                    (out.left, out.right) = (Class::Binary, Class::Binary);
                } else if *differential {
                    out.left = Class::Operator;
                }
                Ok(out)
            }
            MathKind::Framed {
                edges,
                strikes,
                body,
            } => {
                let body = self.row(body, style)?;
                Ok(self.framed(body, *edges, *strikes, look, em))
            }
            MathKind::Phantom {
                visible,
                zero,
                body,
            } => {
                let mut out = self.row(body, style)?;
                if !visible {
                    out.items.clear();
                }
                let [width, ascent, descent] = *zero;
                if width {
                    (out.width, out.italic) = (0.0, 0.0);
                }
                if ascent {
                    out.ascent = 0.0;
                }
                if descent {
                    out.descent = 0.0;
                }
                // Scripts must not be placed as beside the hidden glyph.
                (out.plain, out.symbol) = (false, None);
                Ok(out)
            }
        }
    }

    fn optional(&mut self, nodes: Option<&[MathNode]>, style: Style) -> Result<Option<MathBox>> {
        match nodes.filter(|nodes| !nodes.is_empty()) {
            Some(nodes) => self.row(nodes, style).map(Some),
            None => Ok(None),
        }
    }

    /// Puts content behind an operator or a function name.
    fn followed(&self, first: MathBox, body: MathBox, em: f32, style: Style) -> MathBox {
        let mut out = first;
        let mut x = out.full_width();
        let right = match body.items.is_empty() {
            true => out.right,
            false => {
                x += em / 18.0 * out.right.space(body.left, style.level >= Level::Script);
                body.right
            }
        };
        let italic = body.italic;
        out.place(body, x, 0.0);
        out.width -= italic;
        MathBox {
            italic,
            right,
            symbol: None,
            plain: false,
            ..out
        }
    }

    fn text(&mut self, text: &str, look: &Look, em: f32) -> Result<MathBox> {
        let mut props = look.props.clone();
        let size = Twips((em.round() as i32).max(1));
        (props.size, props.size_complex) = (Some(size), Some(size));
        props.color = Some(foliarch_core::word::Color::Rgb(look.color));
        props.background = None;
        // The words match the formula around them.
        if props.font.as_ref().is_none_or(|font| *font == self.family) {
            props.font = Some(self.font.family.clone());
        }
        let line = self.flow.text_line(text, &props)?;
        let trailing = text.chars().rev().map_while(space_width).sum::<f32>();
        let mut out = MathBox {
            width: line.width + trailing * em,
            items: line.items,
            plain: true,
            ..Default::default()
        };
        for item in &out.items {
            let Item::Text(run) = item else { continue };
            let face = &self.flow.fonts.get(run.font).face;
            for glyph in &run.glyphs {
                let ink = face.ink(glyph.id);
                let raise = glyph.y_offset * run.size - run.y;
                out.ascent = out.ascent.max(ink.top * run.size + raise);
                out.descent = out.descent.max(-ink.bottom * run.size - raise);
            }
        }
        Ok(out)
    }

    fn drawing(&mut self, drawing: &Drawing) -> Result<MathBox> {
        let object = self.flow.draw(drawing, self.column)?;
        let height = object.height as f32;
        let mut items = object.items;
        for item in &mut items {
            item.translate(0.0, -height);
        }
        Ok(MathBox {
            width: object.width as f32,
            ascent: height,
            items,
            ..Default::default()
        })
    }

    /// Draws a sign so that its origin is `raise` above the baseline.
    fn draw(&self, sign: &Sign, symbol: &Symbol, raise: f32) -> MathBox {
        let size = symbol.size;
        let [x_scale, y_scale] = sign.scale;
        let uniform = x_scale == y_scale;
        let text: std::sync::Arc<str> = symbol.c.to_string().into();
        let last = sign.parts.len().saturating_sub(1);
        let scaled = sign.advance / x_scale;
        let glyphs = sign
            .parts
            .iter()
            .enumerate()
            .map(|(i, (id, [x, y]))| Glyph {
                id: *id,
                text: 0..text.len(),
                advance: if i == last { scaled } else { 0.0 },
                x_offset: *x,
                y_offset: *y,
            });
        let run = Item::Text(GlyphRun {
            font: symbol.font,
            size: if uniform { size * x_scale } else { size },
            color: symbol.color,
            x: 0.0,
            y: if uniform { -raise } else { 0.0 },
            glyphs: glyphs.collect(),
            text,
            upright: false,
            stretch: 1.0,
            mode: TextMode::Filled,
        });
        let item = match uniform {
            true => run,
            false => Item::Group(Group {
                transform: [x_scale, 0.0, 0.0, y_scale, 0.0, -raise],
                clip: None,
                opacity: 1.0,
                items: vec![run],
            }),
        };
        MathBox {
            width: sign.advance * size,
            ascent: sign.ink.top * size + raise,
            descent: -sign.ink.bottom * size - raise,
            items: vec![item],
            ..Default::default()
        }
    }

    /// Rules 15b to 15e: one part above the other.
    fn fraction(
        &self,
        [numerator, denominator]: [MathBox; 2],
        bar: bool,
        look: &Look,
        style: Style,
    ) -> MathBox {
        use MathConstant as C;
        let em = self.size(look, style);
        let k = |text, display| {
            let constant = if style.is_display() { display } else { text };
            self.font.constant(constant) * em
        };
        let axis = self.font.constant(C::AxisHeight) * em;
        let thickness = self.font.constant(C::FractionRuleThickness) * em;
        let (up, down) = if bar {
            let up = k(
                C::FractionNumeratorShiftUp,
                C::FractionNumeratorDisplayStyleShiftUp,
            );
            let down = k(
                C::FractionDenominatorShiftDown,
                C::FractionDenominatorDisplayStyleShiftDown,
            );
            let above = k(C::FractionNumeratorGapMin, C::FractionNumDisplayStyleGapMin);
            let below = k(
                C::FractionDenominatorGapMin,
                C::FractionDenomDisplayStyleGapMin,
            );
            (
                up.max(axis + thickness / 2.0 + above + numerator.descent),
                down.max(denominator.ascent + below + thickness / 2.0 - axis),
            )
        } else {
            let up = k(C::StackTopShiftUp, C::StackTopDisplayStyleShiftUp);
            let down = k(C::StackBottomShiftDown, C::StackBottomDisplayStyleShiftDown);
            let gap = k(C::StackGapMin, C::StackDisplayStyleGapMin);
            let missing = gap - ((up - numerator.descent) - (denominator.ascent - down));
            let extra = (missing / 2.0).max(0.0);
            (up + extra, down + extra)
        };
        let width = numerator.full_width().max(denominator.full_width());
        let side = SIDE * em;
        let mut out = MathBox::default();
        let x = |part: &MathBox| side + (width - part.full_width()) / 2.0;
        let (first, second) = (x(&numerator), x(&denominator));
        out.place(numerator, first, -up);
        if bar {
            let area = Area {
                x: side,
                y: -axis - thickness / 2.0,
                width,
                height: thickness,
            };
            out.rule(area, look.color);
        }
        out.place(denominator, second, down);
        out.width = width + 2.0 * side;
        // The bar has space of its own, so that no more is needed.
        (out.left, out.right) = (Class::Ordinary, Class::Ordinary);
        out
    }

    /// Parts beside each other with a slash between them.
    fn slashed(
        &mut self,
        [numerator, denominator]: [MathBox; 2],
        skewed: bool,
        look: &Look,
        style: Style,
    ) -> Result<MathBox> {
        let em = self.size(look, style);
        let constant = |c| self.font.constant(c) * em;
        let axis = constant(MathConstant::AxisHeight);
        // The slash is between the parts, so that a wide gap only makes the
        // fraction higher.
        let gap = constant(MathConstant::SkewedFractionVerticalGap).min(em * 0.1);
        let side = constant(MathConstant::SkewedFractionHorizontalGap);
        let height = |part: &MathBox| part.ascent + part.descent;
        let mut out = MathBox::default();
        if !skewed {
            let (ascent, descent) = (
                numerator.ascent.max(denominator.ascent),
                numerator.descent.max(denominator.descent),
            );
            let slash = self.bracket('/', [ascent, descent], (true, true), look, style)?;
            for part in [numerator, slash, denominator] {
                let x = out.width;
                out.place(part, x, 0.0);
            }
            return Ok(out);
        }
        let symbol = self.sign('/', look, style)?;
        let target = (height(&numerator) + gap + height(&denominator)) / em;
        let sign = self.stretch(&symbol, StretchAxis::Vertical, target, Growth::Any);
        let middle = (sign.ink.top + sign.ink.bottom) / 2.0 * em;
        let slash = self.draw(&sign, &symbol, axis - middle);
        let up = axis + gap / 2.0 + numerator.descent;
        let down = denominator.ascent + gap / 2.0 - axis;
        let center = numerator.full_width() + side / 2.0;
        let own = (sign.ink.left + sign.ink.right) / 2.0 * em;
        let end = center + side / 2.0;
        out.place(numerator, 0.0, -up);
        out.place(slash, center - own, 0.0);
        out.place(denominator, end, down);
        Ok(out)
    }

    /// Distances of superscript and subscript from the baseline of their base
    /// (rules 18a to 18f).
    fn script_shifts(
        &self,
        base: &MathBox,
        [sub, sup]: [Option<&MathBox>; 2],
        em: f32,
        style: Style,
    ) -> [f32; 2] {
        use MathConstant as C;
        let k = |c| self.font.constant(c) * em;
        let (mut up, mut down) = match base.plain {
            true => (0.0, 0.0),
            false => (
                base.ascent - k(C::SuperscriptBaselineDropMax),
                base.descent + k(C::SubscriptBaselineDropMin),
            ),
        };
        if let Some(sup) = sup {
            let shift = match style.cramped {
                true => C::SuperscriptShiftUpCramped,
                false => C::SuperscriptShiftUp,
            };
            up = up
                .max(k(shift))
                .max(sup.descent + k(C::SuperscriptBottomMin));
        }
        if let Some(sub) = sub {
            down = down.max(k(C::SubscriptShiftDown));
            if sup.is_none() {
                down = down.max(sub.ascent - k(C::SubscriptTopMax));
            }
        }
        if let (Some(sub), Some(sup)) = (sub, sup) {
            let gap = (up - sup.descent) + (down - sub.ascent);
            down += (k(C::SubSuperscriptGapMin) - gap).max(0.0);
            let low = k(C::SuperscriptBottomMaxWithSubscript) - (up - sup.descent);
            let raise = low.clamp(0.0, (k(C::SubSuperscriptGapMin) - gap).max(0.0));
            up += raise;
            down -= raise;
        }
        [down, up]
    }

    /// Adds scripts after a base; `lean` moves each of them to the right.
    fn scripts(
        &self,
        base: MathBox,
        [sub, sup]: [Option<MathBox>; 2],
        lean: [f32; 2],
        primes: bool,
        em: f32,
        style: Style,
    ) -> MathBox {
        if sub.is_none() && sup.is_none() {
            return base;
        }
        let own_sup = sup.as_ref().filter(|_| !primes);
        let [down, up] = self.script_shifts(&base, [sub.as_ref(), own_sup], em, style);
        let up = match (&sup, primes) {
            (Some(sup), true) => (base.ascent - sup.ascent).max(0.0),
            _ => up,
        };
        let kern = |script: &Option<MathBox>, shift: f32, above: bool| {
            let script = script.as_ref()?.symbol.as_ref()?;
            Some(self.corner_kern(&base, script, shift, above))
        };
        let kerns = [
            kern(&sub, down, false).unwrap_or(0.0),
            kern(&sup, up, true).unwrap_or(0.0),
        ];
        let mut out = MathBox {
            left: base.left,
            right: base.right,
            ..Default::default()
        };
        let x = base.width;
        out.place(base, 0.0, 0.0);
        let mut end = x;
        for (script, i, y) in [(sub, 0, down), (sup, 1, -up)] {
            if let Some(script) = script {
                let x = x + lean[i] + kerns[i];
                end = end.max(x + script.full_width());
                out.place(script, x, y);
            }
        }
        out.width = end + self.font.constant(MathConstant::SpaceAfterScript) * em;
        out
    }

    /// Kerning between the corner of a glyph and a script beside it, at the
    /// heights where they come closest.
    fn corner_kern(&self, base: &MathBox, script: &Symbol, shift: f32, above: bool) -> f32 {
        let Some(own) = &base.symbol else {
            return 0.0;
        };
        let (near, far) = match above {
            true => (MathKernCorner::TopRight, MathKernCorner::BottomLeft),
            false => (MathKernCorner::BottomRight, MathKernCorner::TopLeft),
        };
        let heights = match above {
            true => [shift - script.descent, own.ascent],
            false => [script.ascent - shift, -own.descent],
        };
        let shift = if above { shift } else { -shift };
        let kern = |symbol: &Symbol, corner, height: f32| {
            let face = &self.flow.fonts.get(symbol.font).face;
            face.math_kern(symbol.id, corner, height / symbol.size) * symbol.size
        };
        heights
            .map(|height| kern(own, near, height) + kern(script, far, height - shift))
            .into_iter()
            .fold(f32::MIN, f32::max)
    }

    fn prescripts(
        &self,
        base: MathBox,
        [sub, sup]: [Option<MathBox>; 2],
        em: f32,
        style: Style,
    ) -> MathBox {
        let [down, up] = self.script_shifts(&base, [sub.as_ref(), sup.as_ref()], em, style);
        let width = |script: &Option<MathBox>| script.as_ref().map_or(0.0, MathBox::full_width);
        let widest = width(&sub).max(width(&sup));
        let mut out = MathBox {
            left: base.left,
            right: base.right,
            ..Default::default()
        };
        for (script, y) in [(sub, down), (sup, -up)] {
            if let Some(script) = script {
                let x = widest - script.full_width();
                out.place(script, x, y);
            }
        }
        let space = self.font.constant(MathConstant::SpaceAfterScript) * em;
        let (italic, plain) = (base.italic, base.plain);
        out.place(base, widest + space, 0.0);
        out.width -= italic;
        MathBox {
            italic,
            plain,
            ..out
        }
    }

    /// Rule 13a: content centred below and above.
    fn limits(
        &self,
        base: MathBox,
        [below, above]: [Option<MathBox>; 2],
        lean: f32,
        em: f32,
    ) -> MathBox {
        use MathConstant as C;
        let k = |c| self.font.constant(c) * em;
        let least = LIMIT_GAP * em;
        let own = base.full_width();
        let width = |part: &Option<MathBox>| part.as_ref().map_or(0.0, MathBox::full_width);
        let widest = own.max(width(&below)).max(width(&above));
        let mut out = MathBox {
            left: base.left,
            right: base.right,
            ..Default::default()
        };
        let (ascent, descent) = (base.ascent, base.descent);
        out.place(base, (widest - own) / 2.0, 0.0);
        if let Some(limit) = above {
            let rise = k(C::UpperLimitBaselineRiseMin)
                .max(k(C::UpperLimitGapMin).max(least) + limit.descent);
            let x = (widest - limit.full_width()) / 2.0 + lean / 2.0;
            out.place(limit, x, -(ascent + rise));
        }
        if let Some(limit) = below {
            let drop = k(C::LowerLimitBaselineDropMin)
                .max(k(C::LowerLimitGapMin).max(least) + limit.ascent);
            let x = (widest - limit.full_width()) / 2.0 - lean / 2.0;
            out.place(limit, x.max(0.0), descent + drop);
        }
        out
    }

    fn stretch(&self, symbol: &Symbol, axis: StretchAxis, target: f32, growth: Growth) -> Sign {
        let face = &self.flow.fonts.get(symbol.font).face;
        face.stretch(symbol.id, axis, target, growth)
    }

    /// A large operator, centred on the axis, and how far its lower end is
    /// left of the upper one.
    fn operator(
        &mut self,
        c: char,
        height: f32,
        look: &Look,
        style: Style,
    ) -> Result<(MathBox, f32)> {
        let symbol = self.sign(c, look, style)?;
        let mut target = height / symbol.size;
        if style.is_display() {
            target = target.max(self.font.operator_height());
        }
        // Only integrals have forms of any height.
        let integral = matches!(u32::from(c), 0x222B..=0x2233 | 0x2A0B..=0x2A1C);
        let sizes = match integral && height > 0.0 {
            true => Growth::Any,
            false => Growth::Sizes,
        };
        let sign = self.stretch(&symbol, StretchAxis::Vertical, target, sizes);
        let axis = self.font.constant(MathConstant::AxisHeight) * symbol.size;
        let middle = (sign.ink.top + sign.ink.bottom) / 2.0 * symbol.size;
        let face = &self.flow.fonts.get(symbol.font).face;
        let lean = match sign.parts[..] {
            [(id, _)] => face.italics_correction(id),
            _ => 0.0,
        };
        let lean = match lean > 0.0 || !integral {
            true => lean,
            // The usual slope, for fonts that do not tell. The middle of a
            // very high sign is upright.
            false => (sign.ink.top - sign.ink.bottom).min(1.0) * 0.2,
        };
        let mut out = self.draw(&sign, &symbol, axis - middle);
        out.width = out.width.max(sign.ink.right * symbol.size);
        Ok((out, lean * symbol.size))
    }

    /// Rule 19: a bracket for content of the given ascent and descent.
    fn bracket(
        &mut self,
        c: char,
        [ascent, descent]: [f32; 2],
        (grow, centered): (bool, bool),
        look: &Look,
        style: Style,
    ) -> Result<MathBox> {
        let symbol = self.sign(c, look, style)?;
        let em = symbol.size;
        let axis = self.font.constant(MathConstant::AxisHeight) * em;
        let height = match centered {
            true => 2.0 * (ascent - axis).max(descent + axis),
            false => ascent + descent,
        };
        let own = symbol.ascent + symbol.descent;
        let target = match grow && own < height * BRACKET_ENOUGH {
            true => (height * BRACKET_COVER).max(height - BRACKET_SHORTFALL * em) / em,
            false => 0.0,
        };
        let sign = self.stretch(&symbol, StretchAxis::Vertical, target, Growth::Any);
        let is_original = sign.scale == [1.0; 2] && sign.parts == [(symbol.id, [0.0; 2])];
        let middle = (sign.ink.top + sign.ink.bottom) / 2.0 * em;
        let raise = match (is_original, centered) {
            (true, _) => 0.0,
            (false, true) => axis - middle,
            (false, false) => (ascent - descent) / 2.0 - middle,
        };
        Ok(self.draw(&sign, &symbol, raise))
    }

    fn delimited(
        &mut self,
        [open, separator, close]: [Option<char>; 3],
        parts: Vec<MathBox>,
        shape: (bool, bool),
        look: &Look,
        style: Style,
    ) -> Result<MathBox> {
        let em = self.size(look, style);
        let extent = |f: fn(&MathBox) -> f32| parts.iter().map(f).fold(0.0, f32::max);
        let extents = [extent(|p| p.ascent), extent(|p| p.descent)];
        let mut out = MathBox::default();
        let mut add = |part: MathBox, space: f32| {
            let x = out.width + space;
            out.place(part, x, 0.0);
        };
        if let Some(c) = open {
            add(self.bracket(c, extents, shape, look, style)?, 0.0);
        }
        let mut separated = None;
        if let Some(c) = separator.filter(|_| parts.len() > 1) {
            let class = Class::of(c);
            let shape = (shape.0 && class != Class::Punctuation, shape.1);
            separated = Some((self.bracket(c, extents, shape, look, style)?, class));
        }
        for (i, part) in parts.into_iter().enumerate() {
            let mut space = 0.0;
            if let Some((sign, class)) = separated.as_ref().filter(|_| i > 0) {
                space = em / 6.0;
                let tight = *class == Class::Punctuation;
                add(sign.clone(), if tight { 0.0 } else { space });
            }
            add(part, space);
        }
        if let Some(c) = close {
            add(self.bracket(c, extents, shape, look, style)?, 0.0);
        }
        out.left = open.map_or(Class::Ordinary, |_| Class::Opening);
        out.right = close.map_or(Class::Ordinary, |_| Class::Closing);
        Ok(out)
    }

    /// Rule 11.
    fn radical(
        &mut self,
        degree: Option<MathBox>,
        radicand: MathBox,
        look: &Look,
        style: Style,
    ) -> Result<MathBox> {
        use MathConstant as C;
        let symbol = self.sign('√', look, style)?;
        let em = symbol.size;
        let k = |c| self.font.constant(c) * em;
        let thickness = k(C::RadicalRuleThickness);
        let mut gap = match style.is_display() {
            true => k(C::RadicalDisplayStyleVerticalGap),
            false => k(C::RadicalVerticalGap),
        };
        let content = radicand.ascent + radicand.descent;
        let needed = content + gap + thickness;
        let sign = self.stretch(&symbol, StretchAxis::Vertical, needed / em, Growth::Any);
        let height = (sign.ink.top - sign.ink.bottom) * em;
        gap += ((height - needed) / 2.0).max(0.0);
        let top = radicand.ascent + gap + thickness;
        let sign_box = self.draw(&sign, &symbol, top - sign.ink.top * em);
        let mut out = MathBox::default();
        let mut x = 0.0;
        if let Some(degree) = degree {
            let bottom = top - height;
            let raise = k(C::RadicalDegreeBottomRaisePercent) / em * height;
            let before = k(C::RadicalKernBeforeDegree);
            // A long degree must not start left of the formula.
            let after = k(C::RadicalKernAfterDegree).max(-degree.full_width() - before);
            x = before + degree.full_width() + after;
            let up = bottom + raise + degree.descent;
            out.place(degree, before, -up);
        }
        // The line begins inside the end of the sign, which leaves no gap.
        let start = x + sign.ink.right * em;
        out.place(sign_box, x, 0.0);
        let width = radicand.full_width();
        let overlap = (thickness / 2.0).min(sign.ink.right * em);
        let area = Area {
            x: start - overlap,
            y: -top,
            width: width + overlap,
            height: thickness,
        };
        out.rule(area, look.color);
        out.place(radicand, start, 0.0);
        out.width = start + width + thickness;
        out.ascent = out.ascent.max(top + k(C::RadicalExtraAscender));
        Ok(out)
    }

    /// Rules 9 and 10: a line above or below.
    fn bar(&self, base: MathBox, above: bool, look: &Look, em: f32) -> MathBox {
        use MathConstant as C;
        let k = |c| self.font.constant(c) * em;
        let (gap, thickness, extra) = match above {
            true => (
                C::OverbarVerticalGap,
                C::OverbarRuleThickness,
                C::OverbarExtraAscender,
            ),
            false => (
                C::UnderbarVerticalGap,
                C::UnderbarRuleThickness,
                C::UnderbarExtraDescender,
            ),
        };
        let (gap, thickness, extra) = (k(gap), k(thickness), k(extra));
        let mut out = MathBox {
            left: base.left,
            right: base.right,
            ..Default::default()
        };
        let area = Area {
            x: 0.0,
            y: match above {
                true => -(base.ascent + gap + thickness),
                false => base.descent + gap,
            },
            width: base.full_width(),
            height: thickness,
        };
        out.place(base, 0.0, 0.0);
        out.rule(area, look.color);
        match above {
            true => out.ascent += gap + thickness + extra,
            false => out.descent += gap + thickness + extra,
        }
        out
    }

    /// Rule 12.
    fn accent(
        &mut self,
        accent: char,
        base: &[MathNode],
        look: &Look,
        style: Style,
    ) -> Result<MathBox> {
        let accent = combining(accent);
        if matches!(accent, '\u{305}' | '\u{332}') {
            let base = self.row(base, style.cramped())?;
            let em = self.size(look, style);
            return Ok(self.bar(base, accent == '\u{305}', look, em));
        }
        let below = matches!(accent, '\u{316}'..='\u{333}' | '\u{20EC}'..='\u{20EF}');
        let base = match dotless(base).filter(|_| !below) {
            Some(node) => self.row(&[node], style.cramped())?,
            None => self.row(base, style.cramped())?,
        };
        let drawn = match self.font.face.has_glyph(accent) {
            true => accent,
            false => spacing(accent)
                .filter(|c| self.font.face.has_glyph(*c))
                .unwrap_or(accent),
        };
        let mut symbol = self.sign(drawn, look, style)?;
        let em = symbol.size;
        let face = &self.flow.fonts.get(symbol.font).face;
        let mut middle = base.full_width() / 2.0;
        let mut own = face.accent_position(symbol.id) * em;
        if let Some(only) = &base.symbol {
            let font = &self.flow.fonts.get(only.font).face;
            middle = font.accent_position(only.id) * only.size;
        } else {
            let wide = face.widest(symbol.id, base.full_width() / em);
            if wide != symbol.id {
                let ink = face.ink(wide);
                own = (ink.left + ink.right) / 2.0 * em;
                symbol.id = wide;
            }
        }
        let ink = face.ink(symbol.id);
        let raise = match below {
            true => -base.descent.max(0.0),
            false => {
                let height = self.font.constant(MathConstant::AccentBaseHeight) * em;
                // Accents that are characters of their own may be lower.
                let touching = base.ascent + em * 0.04 - ink.bottom * em;
                (base.ascent - height).max(touching).max(0.0)
            }
        };
        let sign = Sign {
            parts: vec![(symbol.id, [0.0; 2])],
            ink,
            advance: 0.0,
            scale: [1.0; 2],
        };
        let mark = self.draw(&sign, &symbol, raise);
        let mut out = base;
        let (width, italic) = (out.width, out.italic);
        // The accent comes after its letter, as in text.
        out.place(mark, middle - own, 0.0);
        (out.width, out.italic) = (width, italic);
        out.symbol = None;
        Ok(out)
    }

    /// A brace or an arrow over the whole width.
    fn group_sign(
        &mut self,
        c: char,
        [above, on_baseline]: [bool; 2],
        base: MathBox,
        look: &Look,
        style: Style,
    ) -> Result<MathBox> {
        if matches!(c, '\u{23DE}' | '\u{23DF}')
            && !self.font.face.has_glyph(c)
            && self.flow.fonts.fallback(c, false, false).is_none()
        {
            let em = self.size(look, style);
            return Ok(self.brace(base, above, look, em));
        }
        let symbol = self.sign(c, look, style)?;
        let em = symbol.size;
        // An arrow is longer than the text on it.
        let margin = if on_baseline { em / 2.0 } else { 0.0 };
        let target = (base.full_width() + margin) / em;
        let sign = self.stretch(&symbol, StretchAxis::Horizontal, target, Growth::Any);
        let ink = sign.ink;
        let own_width = (ink.right - ink.left) * em;
        let width = base.full_width().max(own_width);
        let gap = self
            .font
            .constant(MathConstant::StretchStackGapAboveMin)
            .clamp(0.05, 0.12)
            * em;
        let base_x = (width - base.full_width()) / 2.0;
        let sign_x = (width - own_width) / 2.0 - ink.left * em;
        let (raise, shift) = match (on_baseline, above) {
            (false, true) => (base.ascent + gap - ink.bottom * em, 0.0),
            (false, false) => (-(base.descent + gap + ink.top * em), 0.0),
            (true, true) => (0.0, gap + base.ascent - ink.bottom * em),
            (true, false) => (0.0, -(gap + base.descent + ink.top * em)),
        };
        let mut out = MathBox {
            left: base.left,
            right: base.right,
            ..Default::default()
        };
        if on_baseline {
            (out.left, out.right) = (Class::Relation, Class::Relation);
        }
        let mut mark = self.draw(&sign, &symbol, raise);
        mark.width = 0.0;
        out.place(base, base_x, shift);
        out.place(mark, sign_x, 0.0);
        out.width = width;
        Ok(out)
    }

    /// Draws a horizontal brace, which few text fonts have.
    fn brace(&self, base: MathBox, above: bool, look: &Look, em: f32) -> MathBox {
        let width = base.full_width();
        let (height, gap) = (em * 0.25, em * 0.1);
        let bend = (height / width.max(1.0)).min(0.25);
        // From the ends at 1 to the tip at 0, upside down below the content.
        let y = |y: f32| if above { y } else { 1.0 - y };
        let path = [
            PathCommand::Move([0.0, y(1.0)]),
            PathCommand::Curve([0.0, y(0.5)], [0.0, y(0.5)], [bend, y(0.5)]),
            PathCommand::Line([0.5 - bend, y(0.5)]),
            PathCommand::Curve([0.5, y(0.5)], [0.5, y(0.5)], [0.5, y(0.0)]),
            PathCommand::Curve([0.5, y(0.5)], [0.5, y(0.5)], [0.5 + bend, y(0.5)]),
            PathCommand::Line([1.0 - bend, y(0.5)]),
            PathCommand::Curve([1.0, y(0.5)], [1.0, y(0.5)], [1.0, y(1.0)]),
        ];
        let area = Area {
            x: 0.0,
            y: match above {
                true => -(base.ascent + gap + height),
                false => base.descent + gap,
            },
            width,
            height,
        };
        let outline = Outline {
            path: path.as_slice().into(),
            fill: None,
            stroke: Some(Stroke::solid(look.color, em * 0.05)),
        };
        let mut out = MathBox {
            left: base.left,
            right: base.right,
            ..Default::default()
        };
        out.place(base, 0.0, 0.0);
        out.items.push(Item::Path(area, Box::new(outline)));
        match above {
            true => out.ascent += gap + height,
            false => out.descent += gap + height,
        }
        out
    }

    /// Rows and columns, level with the axis or with one of the rows.
    fn stack(
        &self,
        rows: Vec<Vec<MathBox>>,
        align: impl Fn(usize) -> ColumnAlign,
        column_gap: MathGap,
        row_gap: MathGap,
        anchor: MathAnchor,
        em: f32,
    ) -> MathBox {
        let length = |gap: MathGap| match gap {
            MathGap::Ems(count) => count.clamp(0.0, 100.0) * em,
            MathGap::Fixed(length) => length.0.max(0) as f32,
        };
        let (column_gap, row_gap) = (length(column_gap), length(row_gap) + LINE_GAP * em);
        let mut widths: Vec<f32> = Vec::new();
        for row in &rows {
            widths.resize(widths.len().max(row.len()), 0.0);
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = width.max(cell.full_width());
            }
        }
        // Baselines, counted from that of the first row.
        let mut baselines: Vec<f32> = Vec::new();
        let mut y = 0.0;
        let mut below: Option<f32> = None;
        let mut first_ascent = 0.0;
        for row in &rows {
            let extent =
                |least: f32, f: fn(&MathBox) -> f32| row.iter().map(f).fold(least * em, f32::max);
            let ascent = extent(LINE_ASCENT, |cell| cell.ascent);
            match below {
                Some(descent) => y += descent + row_gap + ascent,
                None => first_ascent = ascent,
            }
            below = Some(extent(LINE_DESCENT, |cell| cell.descent));
            baselines.push(y);
        }
        let last_descent = below.unwrap_or_default();
        let axis = self.font.constant(MathConstant::AxisHeight) * em;
        let shift = match anchor {
            MathAnchor::Top => 0.0,
            MathAnchor::Bottom => -y,
            MathAnchor::Center => (first_ascent - y - last_descent) / 2.0 - axis,
        };
        let mut out = MathBox::default();
        for (row, y) in rows.into_iter().zip(baselines) {
            let mut left = SIDE * em;
            for (i, (cell, width)) in row.into_iter().zip(&widths).enumerate() {
                let free = width - cell.full_width();
                let x = left
                    + match align(i) {
                        ColumnAlign::Left => 0.0,
                        ColumnAlign::Center => free / 2.0,
                        ColumnAlign::Right => free,
                    };
                out.place(cell, x, y + shift);
                left += width + column_gap;
            }
        }
        let gaps = widths.len().saturating_sub(1) as f32;
        out.width = widths.iter().sum::<f32>() + gaps * column_gap + 2.0 * SIDE * em;
        out
    }

    fn framed(
        &self,
        body: MathBox,
        edges: [bool; 4],
        strikes: [bool; 4],
        look: &Look,
        em: f32,
    ) -> MathBox {
        let thickness = self.font.constant(MathConstant::OverbarRuleThickness) * em;
        let pad = |edge: bool| if edge { em * 0.15 + thickness } else { 0.0 };
        let [top, left, bottom, right] = edges.map(pad);
        let area = Area {
            x: 0.0,
            y: -(body.ascent + top),
            width: left + body.full_width() + right,
            height: body.ascent + top + body.descent + bottom,
        };
        let mut out = MathBox {
            left: body.left,
            right: body.right,
            ..Default::default()
        };
        let axis = match body.plain {
            // The middle of small letters, as for text that is struck out.
            true => self.font.constant(MathConstant::AccentBaseHeight) * em / 2.0,
            false => (body.ascent - body.descent) / 2.0,
        };
        out.place(body, left, 0.0);
        let horizontal = |y: f32| Area {
            y,
            height: thickness,
            ..area
        };
        let vertical = |x: f32| Area {
            x,
            width: thickness,
            ..area
        };
        let [strike_h, strike_v, rising, falling] = strikes;
        for (drawn, line) in [
            (edges[0], horizontal(area.y)),
            (edges[1], vertical(0.0)),
            (edges[2], horizontal(area.y + area.height - thickness)),
            (edges[3], vertical(area.width - thickness)),
            (strike_h, horizontal(-axis - thickness / 2.0)),
            (strike_v, vertical((area.width - thickness) / 2.0)),
        ] {
            if drawn {
                out.rule(line, look.color);
            }
        }
        for (drawn, from, to) in [(rising, 1.0, 0.0), (falling, 0.0, 1.0)] {
            if drawn {
                let path = [PathCommand::Move([0.0, from]), PathCommand::Line([1.0, to])];
                let outline = Outline {
                    path: path.as_slice().into(),
                    fill: None,
                    stroke: Some(Stroke::solid(look.color, thickness)),
                };
                out.items.push(Item::Path(area, Box::new(outline)));
            }
        }
        out.width = area.width;
        out.ascent = out.ascent.max(-area.y);
        out.descent = out.descent.max(area.y + area.height);
        out
    }
}

impl From<MathBox> for Atom {
    fn from(content: MathBox) -> Self {
        Self {
            left: content.left,
            right: content.right,
            content: Content::Box(content),
        }
    }
}

impl Atom {
    /// Whether the atom has no role in the spacing of its neighbours.
    fn is_blank(&self) -> bool {
        matches!(self.content, Content::Space(_) | Content::Mark)
    }
}

/// Turns signs like the minus in `-x`, which have nothing to connect, into
/// ordinary ones (rules 5 and 6).
fn settle_binary(atoms: &mut [Atom]) {
    let mut previous: Option<usize> = None;
    for i in 0..atoms.len() {
        if atoms[i].is_blank() {
            continue;
        }
        let before = previous.map(|p| atoms[p].right);
        let unconnected = matches!(
            before,
            None | Some(
                Class::Binary
                    | Class::Operator
                    | Class::Relation
                    | Class::Opening
                    | Class::Punctuation
            )
        );
        let left = atoms[i].left;
        if left == Class::Binary && unconnected {
            (atoms[i].left, atoms[i].right) = (Class::Ordinary, Class::Ordinary);
        } else if before == Some(Class::Binary)
            && matches!(left, Class::Relation | Class::Closing | Class::Punctuation)
            && let Some(previous) = previous
        {
            (atoms[previous].left, atoms[previous].right) = (Class::Ordinary, Class::Ordinary);
        }
        previous = Some(i);
    }
    if let Some(last) = previous.filter(|last| atoms[*last].right == Class::Binary) {
        (atoms[last].left, atoms[last].right) = (Class::Ordinary, Class::Ordinary);
    }
}

fn joined(pieces: Vec<Piece>) -> MathBox {
    let left = pieces.first().map(|piece| piece.content.left);
    let right = pieces.last().map(|piece| piece.content.right);
    let mut builder = Builder::default();
    for piece in pieces {
        builder.boxed(piece.content);
    }
    let mut out = builder.finish();
    (out.left, out.right) = (left.unwrap_or_default(), right.unwrap_or_default());
    out
}

/// A lone i or j without its dot, which an accent replaces.
fn dotless(nodes: &[MathNode]) -> Option<MathNode> {
    let [node] = nodes else { return None };
    let MathKind::Symbols(symbols) = &node.kind else {
        return None;
    };
    let text = match symbols.text.as_str() {
        "i" => "ı",
        "j" => "ȷ",
        _ => return None,
    };
    let mut node = node.clone();
    node.kind = MathKind::Symbols(MathSymbols {
        text: text.into(),
        ..symbols.clone()
    });
    Some(node)
}

/// Turns a box into a piece, with `leading` between it and the line above.
fn finished(
    content: MathBox,
    start: Start,
    alignment: Option<Alignment>,
    leading: f32,
) -> InlinePiece {
    let extent = |value: f32| value.ceil().clamp(0.0, MAX_EXTENT) as i32;
    InlinePiece {
        spaced: false,
        width: content.full_width(),
        ascent: extent(content.ascent + leading),
        descent: extent(content.descent),
        items: content.items,
        start,
        alignment,
    }
}
