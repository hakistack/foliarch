//! Semantic model of a word-processing document.
//!
//! Formatting is stored the way documents author it: every property is
//! optional and styles stay separate from direct formatting. [`Styles`]
//! resolves the cascade when a consumer such as layout needs final values.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, LazyLock};

use crate::Twips;
use crate::drawing::{Drawing, Fill, Placement};
use crate::math::Equation;

pub use crate::number_format::NumberFormat;

/// Applies properties of a higher-priority layer over a lower one.
trait Overlay {
    fn overlay(&mut self, upper: &Self);
}

impl<T: Clone> Overlay for Option<T> {
    fn overlay(&mut self, upper: &Self) {
        if upper.is_some() {
            self.clone_from(upper);
        }
    }
}

macro_rules! properties {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $ty:ty,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct $name { $($(#[$field_meta])* pub $field: $ty,)* }

        impl $name {
            /// Replaces the properties that `upper` sets.
            pub fn overlay(&mut self, upper: &Self) {
                $(Overlay::overlay(&mut self.$field, &upper.$field);)*
            }
        }

        impl Overlay for $name {
            fn overlay(&mut self, upper: &Self) {
                $name::overlay(self, upper);
            }
        }

        impl Properties for $name {
            fn none() -> &'static Self {
                static NONE: LazyLock<$name> = LazyLock::new($name::default);
                &NONE
            }
        }
    };
}

/// A set of optional properties.
pub trait Properties: Clone + PartialEq + 'static {
    /// The one that sets nothing.
    fn none() -> &'static Self;
}

/// Properties that thousands of pieces of a document can share. They take no room if they set
/// nothing. A piece whose properties change gets its own copy.
#[derive(Clone, Debug)]
pub struct Shared<T>(Option<Arc<T>>);

impl<T: Properties> Shared<T> {
    /// The properties on their own.
    pub fn into_inner(self) -> T {
        self.0
            .map_or_else(|| T::none().clone(), Arc::unwrap_or_clone)
    }
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Properties> From<T> for Shared<T> {
    fn from(own: T) -> Self {
        Self((own != *T::none()).then(|| Arc::new(own)))
    }
}

impl<T: Properties> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0.as_deref().unwrap_or_else(|| T::none())
    }
}

impl<T: Properties> DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        let own = self.0.get_or_insert_with(|| Arc::new(T::none().clone()));
        Arc::make_mut(own)
    }
}

impl<T: Properties> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        let is_same = match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        is_same || **self == **other
    }
}

/// An sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Mixes two colours, with `amount` of this one.
    #[must_use]
    pub fn mix(self, Self(x, y, z): Self, amount: f32) -> Self {
        let Self(r, g, b) = self;
        let part = |a: u8, b: u8| (f32::from(a) * amount + f32::from(b) * (1.0 - amount)).round();
        Self(part(r, x) as u8, part(g, y) as u8, part(b, z) as u8)
    }

    /// Changes hue, saturation and lightness, each from 0 to 1.
    #[must_use]
    pub fn map_hsl(self, change: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        let Self(r, g, b) = self;
        let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let (light, range) = ((max + min) / 2.0, max - min);
        let saturation = match range > 0.0 {
            true => range / (1.0 - (2.0 * light - 1.0).abs()),
            false => 0.0,
        };
        let hue = match max {
            _ if range == 0.0 => 0.0,
            max if max == r => (g - b) / range,
            max if max == g => (b - r) / range + 2.0,
            _ => (r - g) / range + 4.0,
        };
        let [hue, saturation, light] = change([hue / 6.0, saturation, light]);
        let (hue, light) = (hue.rem_euclid(1.0) * 6.0, light.clamp(0.0, 1.0));
        let chroma = (1.0 - (2.0 * light - 1.0).abs()) * saturation.clamp(0.0, 1.0);
        let part = |offset: f32| {
            let distance = ((hue + offset) % 6.0 - 3.0).abs();
            let value = light + chroma * ((distance - 1.0).clamp(0.0, 1.0) - 0.5);
            (value * 255.0).round() as u8
        };
        Self(part(0.0), part(4.0), part(2.0))
    }
}

/// Text colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    /// Black or white, whichever contrasts with the background.
    Auto,
    /// A fixed colour.
    Rgb(Rgb),
}

/// A line below text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Underline {
    /// How it is drawn.
    pub pattern: UnderlinePattern,
    /// Twice as thick.
    pub heavy: bool,
    /// Leave out the space between words.
    pub words: bool,
    /// Colour; by default that of the text.
    pub color: Option<Rgb>,
}

/// How an underline is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UnderlinePattern {
    /// One line.
    #[default]
    Single,
    /// Two lines.
    Double,
    /// Dots.
    Dotted,
    /// Dashes.
    Dashed,
    /// Long dashes.
    LongDashed,
    /// Dashes with one dot between them.
    DotDash,
    /// Dashes with two dots between them.
    DotDotDash,
    /// A wavy line.
    Wave,
    /// Two wavy lines.
    DoubleWave,
}

/// Text that seems to stand out of the page or to be pressed into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Relief {
    /// Flat.
    None,
    /// Raised.
    Embossed,
    /// Sunken.
    Engraved,
}

/// Marks above or below each character.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Emphasis {
    /// No marks.
    None,
    /// Dots above.
    Dot,
    /// Strokes in the shape of a drop above.
    Comma,
    /// Circles above.
    Circle,
    /// Dots below.
    DotBelow,
}

/// Superscript and subscript.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VerticalAlign {
    /// On the baseline.
    Baseline,
    /// Raised and reduced.
    Superscript,
    /// Lowered and reduced.
    Subscript,
}

/// The font for signs that several scripts share, such as quotation marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontHint {
    /// The one of the text before them.
    None,
    /// The East Asian one.
    EastAsian,
    /// The one for complex scripts.
    Complex,
}

properties! {
    /// Character formatting.
    RunProps {
        /// Character style identifier.
        style: Option<String>,
        /// Font family for Latin text.
        font: Option<String>,
        /// Font family for East Asian text.
        font_east_asia: Option<String>,
        /// Font family for complex scripts.
        font_complex: Option<String>,
        /// Which of these fonts signs without a script of their own use,
        /// instead of the one of the text before them.
        font_hint: Option<FontHint>,
        /// Language of East Asian text, such as `ja-JP`.
        language_east_asia: Option<String>,
        /// Language of Latin text, such as `es-PR`.
        language: Option<String>,
        /// Font size.
        size: Option<Twips>,
        /// Font size for complex scripts.
        size_complex: Option<Twips>,
        /// Bold.
        bold: Option<bool>,
        /// Bold for complex scripts.
        bold_complex: Option<bool>,
        /// Italic.
        italic: Option<bool>,
        /// Italic for complex scripts.
        italic_complex: Option<bool>,
        /// Underline; the inner `None` clears an inherited one.
        underline: Option<Option<Underline>>,
        /// Strikethrough.
        strike: Option<bool>,
        /// Strikethrough with two lines.
        double_strike: Option<bool>,
        /// Draw only the outlines of letters.
        outline: Option<bool>,
        /// Draw a shadow behind the letters.
        shadow: Option<bool>,
        /// Raised or sunken letters.
        relief: Option<Relief>,
        /// Emphasis marks.
        emphasis: Option<Emphasis>,
        /// Text colour.
        color: Option<Color>,
        /// Background; the inner `None` clears an inherited one.
        background: Option<Option<Rgb>>,
        /// Superscript or subscript.
        vertical_align: Option<VerticalAlign>,
        /// Distance above the baseline; negative below it.
        raise: Option<Twips>,
        /// Draw lowercase letters as capitals.
        caps: Option<bool>,
        /// Draw lowercase letters as small capitals.
        small_caps: Option<bool>,
        /// Hidden text.
        hidden: Option<bool>,
        /// Extra space after each character.
        spacing: Option<Twips>,
        /// Width of the characters in percent of their natural width.
        scale: Option<u16>,
        /// Transparency in percent.
        transparency: Option<u8>,
        /// Box around the text.
        border: Option<Border>,
        /// Apply the font's kerning pairs.
        kerning: Option<bool>,
    }
}

/// Paragraph alignment. Start and end follow the paragraph direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Alignment {
    /// Start edge.
    #[default]
    Start,
    /// Centred.
    Center,
    /// End edge.
    End,
    /// Justified, except the last line.
    Justify,
    /// Justified, including the last line.
    Distribute,
}

/// How pieces of different height line up in a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineAlign {
    /// On a common baseline.
    Baseline,
    /// At the top of the line.
    Top,
    /// In the middle of the line.
    Center,
    /// At the bottom of the line.
    Bottom,
}

/// Distance between baselines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineSpacing {
    /// Multiple of the natural line height, in 240ths.
    Multiple(i32),
    /// Natural height, but at least this.
    AtLeast(Twips),
    /// Exactly this, clipping taller text.
    Exact(Twips),
    /// Natural height, with this between lines.
    Leading(Twips),
}

/// What the height of a line means.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineRule {
    /// 240ths of the natural height.
    Multiple,
    /// Least height.
    AtLeast,
    /// Fixed height.
    Exact,
    /// Space between lines.
    Leading,
}

properties! {
    /// Line height as documents write it. A style can set the rule for the
    /// height that a paragraph sets.
    LineHeight {
        /// Height; its unit depends on the rule.
        height: Option<Twips>,
        /// Rule.
        rule: Option<LineRule>,
    }
}

impl From<LineSpacing> for LineHeight {
    fn from(spacing: LineSpacing) -> Self {
        let (height, rule) = match spacing {
            LineSpacing::Multiple(multiple) => (Twips(multiple), LineRule::Multiple),
            LineSpacing::AtLeast(least) => (least, LineRule::AtLeast),
            LineSpacing::Exact(exact) => (exact, LineRule::Exact),
            LineSpacing::Leading(space) => (space, LineRule::Leading),
        };
        Self {
            height: Some(height),
            rule: Some(rule),
        }
    }
}

impl LineHeight {
    /// Final line spacing. A negative height is exact whatever the rule says.
    pub fn spacing(&self) -> LineSpacing {
        let height = self.height.unwrap_or(Twips(240));
        let size = Twips(height.0.saturating_abs());
        match self.rule {
            Some(LineRule::Exact) => LineSpacing::Exact(size),
            _ if height < Twips::ZERO => LineSpacing::Exact(size),
            Some(LineRule::AtLeast) => LineSpacing::AtLeast(size),
            Some(LineRule::Leading) => LineSpacing::Leading(size),
            Some(LineRule::Multiple) | None => LineSpacing::Multiple(height.0),
        }
    }
}

/// How text lines up with a tab stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabAlign {
    /// Text starts at the stop.
    Start,
    /// Text is centred on the stop.
    Center,
    /// Text ends at the stop.
    End,
    /// The decimal separator is at the stop.
    Decimal,
    /// Removes an inherited stop at this position.
    Clear,
}

/// A custom tab stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabStop {
    /// Distance from the text margin.
    pub position: Twips,
    /// Alignment.
    pub align: TabAlign,
    /// Character repeated to fill the gap.
    pub leader: Option<char>,
}

/// Custom tab stops, ordered by position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabStops(Vec<TabStop>);

impl TabStops {
    /// Adds a stop, replacing one at the same position. Word allows 64 in a paragraph;
    /// after four times as many, new ones are ignored.
    pub fn set(&mut self, stop: TabStop) {
        const MAX: usize = 256;
        match self.0.binary_search_by_key(&stop.position, |s| s.position) {
            Ok(i) => self.0[i] = stop,
            Err(i) if self.0.len() < MAX => self.0.insert(i, stop),
            Err(_) => {}
        }
    }

    /// Stops in effect, without the `Clear` entries.
    pub fn active(&self) -> impl Iterator<Item = &TabStop> {
        self.0.iter().filter(|s| s.align != TabAlign::Clear)
    }
}

impl Overlay for TabStops {
    fn overlay(&mut self, upper: &Self) {
        upper.0.iter().for_each(|stop| self.set(*stop));
    }
}

/// Space above or below a paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParagraphSpace {
    /// Fixed.
    Fixed(Twips),
    /// As in HTML: one blank line, but nothing at the edges of a table cell,
    /// at the start of the document or between items of one list.
    Auto,
}

/// How a border is drawn. In uneven pairs the first line is at the top or left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BorderStyle {
    /// One solid line.
    #[default]
    Single,
    /// Two equal lines with a gap of the same width.
    Double,
    /// Three equal lines with gaps of the same width.
    Triple,
    /// Dots.
    Dotted,
    /// Dashes.
    Dashed,
    /// Short dashes.
    FineDashed,
    /// Dashes with one dot between them.
    DotDash,
    /// Dashes with two dots between them.
    DotDotDash,
    /// A thick line and a thin one.
    ThickThin(BorderGap),
    /// A thin line and a thick one.
    ThinThick(BorderGap),
    /// A thick line between two thin ones.
    ThinThickThin(BorderGap),
    /// A raised edge, lit from the top left.
    Embossed,
    /// A sunken edge.
    Engraved,
    /// Edge of a raised area.
    Outset,
    /// Edge of a sunken area.
    Inset,
    /// A wavy line.
    Wave,
    /// Two wavy lines.
    DoubleWave,
}

impl BorderStyle {
    /// The style with a number in Word's binary format, whose order is that of
    /// the names in WordprocessingML, and its total width in twips for lines of
    /// `size` eighths of a point.
    ///
    /// The widths are those of `ConvertBorderWidthFromWord` in LibreOffice's
    /// `editeng/source/items/borderline.cxx` (MPL-2.0), which has no triple and
    /// wavy lines.
    pub fn of_word(number: u8, size: i32) -> Option<(Self, Twips)> {
        use BorderGap::{Large, Medium, Small};
        // Total width per eighth of a point plus a constant.
        let (style, factor, extra) = match number {
            1 | 5 => (Self::Single, 1, 0),
            2 => (Self::Single, 2, 0),
            3 => (Self::Double, 3, 0),
            6 => (Self::Dotted, 1, 0),
            7 => (Self::Dashed, 1, 0),
            8 => (Self::DotDash, 1, 0),
            9 => (Self::DotDotDash, 1, 0),
            10 => (Self::Triple, 5, 0),
            // The names list the lines from the bottom or right.
            11 => (Self::ThickThin(Small), 1, 30),
            12 => (Self::ThinThick(Small), 1, 30),
            13 => (Self::ThinThickThin(Small), 1, 60),
            14 => (Self::ThickThin(Medium), 2, 0),
            15 => (Self::ThinThick(Medium), 2, 0),
            16 => (Self::ThinThickThin(Medium), 3, 0),
            17 => (Self::ThickThin(Large), 1, 45),
            18 => (Self::ThinThick(Large), 1, 45),
            19 => (Self::ThinThickThin(Large), 2, 60),
            20 => (Self::Wave, 3, 0),
            21 => (Self::DoubleWave, 6, 0),
            22 => (Self::FineDashed, 1, 0),
            23 => (Self::DotDash, 3, 0),
            24 => (Self::Embossed, 2, 0),
            25 => (Self::Engraved, 2, 0),
            26 => (Self::Outset, 2, 15),
            27 => (Self::Inset, 2, 15),
            _ => return None,
        };
        let size = if size <= 0 { 6 } else { size.min(255) };
        let least = if style == Self::FineDashed { 20 } else { 1 };
        let width = ((size * factor * 5 + 1) / 2 + extra).max(least);
        Some((style, Twips(width)))
    }
}

/// Size of the gaps in a border with lines of different width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BorderGap {
    /// Fixed, like the thin line.
    Small,
    /// Half of the thick line.
    Medium,
    /// Grows instead of the lines.
    Large,
}

/// One border line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Border {
    /// How it is drawn.
    pub style: BorderStyle,
    /// Total width; zero means an explicitly absent border.
    pub width: Twips,
    /// Colour.
    pub color: Rgb,
    /// Gap between the line and the content.
    pub space: Twips,
}

properties! {
    /// Borders around a paragraph, table or cell.
    Borders {
        /// Top edge.
        top: Option<Border>,
        /// Start edge.
        start: Option<Border>,
        /// Bottom edge.
        bottom: Option<Border>,
        /// End edge.
        end: Option<Border>,
        /// Between rows, or between paragraphs with equal borders.
        inside_h: Option<Border>,
        /// Between columns.
        inside_v: Option<Border>,
    }
}

properties! {
    /// List membership. A style can change only the level.
    Numbering {
        /// List instance; zero removes inherited numbering.
        num_id: Option<u32>,
        /// Zero-based level.
        level: Option<u8>,
    }
}

impl Numbering {
    /// The list level, unless the paragraph is outside any list.
    pub fn item(&self) -> Option<NumberingRef> {
        Some(NumberingRef {
            num_id: self.num_id.filter(|id| *id != 0)?,
            level: self.level.unwrap_or(0),
        })
    }
}

/// A list level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NumberingRef {
    /// List instance.
    pub num_id: u32,
    /// Zero-based level.
    pub level: u8,
}

properties! {
    /// Paragraph formatting.
    ParagraphProps {
        /// Paragraph style identifier.
        style: Option<String>,
        /// Alignment.
        alignment: Option<Alignment>,
        /// Indent from the start margin.
        indent_start: Option<Twips>,
        /// Indent from the end margin.
        indent_end: Option<Twips>,
        /// First-line offset from `indent_start`; negative for a hanging indent.
        first_line: Option<Twips>,
        /// Space above.
        space_before: Option<ParagraphSpace>,
        /// Space below.
        space_after: Option<ParagraphSpace>,
        /// Line spacing.
        line_height: LineHeight,
        /// How text and pictures of different height line up.
        line_align: Option<LineAlign>,
        /// Drop the space between paragraphs of the same style.
        contextual_spacing: Option<bool>,
        /// Keep on the same page as the next paragraph.
        keep_next: Option<bool>,
        /// Do not split across pages.
        keep_lines: Option<bool>,
        /// Start on a new page.
        page_break_before: Option<bool>,
        /// Avoid single first or last lines on a page.
        widow_control: Option<bool>,
        /// Fit line heights to the document grid; on unless turned off.
        snap_to_grid: Option<bool>,
        /// Break lines inside words too.
        break_words: Option<bool>,
        /// Let punctuation stand past the end of a line; on unless turned off.
        hang_punctuation: Option<bool>,
        /// Space between East Asian characters and Latin letters; on unless
        /// turned off.
        space_letters: Option<bool>,
        /// Space between East Asian characters and digits; on unless turned
        /// off.
        space_digits: Option<bool>,
        /// Never divide words with hyphens.
        no_hyphens: Option<bool>,
        /// List membership.
        numbering: Numbering,
        /// Custom tab stops.
        tabs: TabStops,
        /// Distance between default tab stops, if not that of the document.
        default_tab: Option<Twips>,
        /// Zero-based heading level.
        outline_level: Option<u8>,
        /// Borders.
        borders: Borders,
        /// Background; the inner `None` clears an inherited one.
        background: Option<Option<Rgb>>,
        /// Right-to-left paragraph.
        rtl: Option<bool>,
        /// Leave the lines out of the numbering of lines.
        no_line_numbers: Option<bool>,
        /// Move the lines down to the next of [`Section::base_lines`].
        on_base_lines: Option<bool>,
        /// Whether lines are as high as in PowerPoint, where only the size of the
        /// text counts and not its font. Otherwise the document decides.
        fixed_lines: Option<bool>,
    }
}

/// A tab whose position depends on the column instead of on tab stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EdgeTab {
    /// The start of the column, its middle or its end, where the text that
    /// follows starts, is centred or ends.
    pub align: Alignment,
    /// Whether the edges are those of the paragraph.
    pub indented: bool,
    /// Least width of a tab to the start that never begins a line.
    pub gap: Option<Twips>,
    /// Character that fills the space.
    pub leader: Option<char>,
}

/// Where a break moves the following text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BreakKind {
    /// Next line.
    Line,
    /// Next line below the objects that text flows around.
    Clear,
    /// Next page.
    Page,
    /// Next column.
    Column,
}

/// A computed field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldKind {
    /// Current page number, in this format or in that of the section.
    Page(Option<NumberFormat>),
    /// Number of pages in the document.
    PageCount(NumberFormat),
    /// Number of a note that is counted from `first` on every page.
    Note {
        /// Index in [`WordDocument::notes`].
        note: usize,
        /// Number of the first note on a page.
        first: u32,
        /// Number where there are no pages.
        overall: u32,
        /// How it is written.
        format: NumberFormat,
    },
}

/// A piece of content inside a run.
#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    /// Text without tabs or breaks.
    Text(String),
    /// Tab character.
    Tab,
    /// Tab to an edge or the middle of the column.
    EdgeTab(EdgeTab),
    /// Forced break.
    Break(BreakKind),
    /// Computed value; layout replaces it.
    Field(FieldKind),
    /// Picture, shape or text box.
    Drawing(Arc<Drawing>),
    /// Mathematical equation.
    Equation(Arc<Equation>),
    /// Small text above other text.
    Ruby(Arc<Ruby>),
    /// Refers to an entry of [`WordDocument::notes`], whose number is part of
    /// the text around it.
    Note(usize),
}

/// How the narrower of ruby and its base is placed over the width of the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RubyAlign {
    /// At the start.
    Start,
    /// In the middle.
    Center,
    /// At the end.
    End,
    /// With equal space between its characters.
    DistributeLetters,
    /// The same, with half of that space at both ends.
    DistributeSpace,
}

/// Small text above other text, such as the reading of Japanese characters.
#[derive(Clone, Debug, PartialEq)]
pub struct Ruby {
    /// Text on the line, whose runs contain nothing but [`Inline::Text`].
    pub base: Vec<Run>,
    /// Text above it, which is alike.
    pub text: Vec<Run>,
    /// Position of the narrower one.
    pub align: RubyAlign,
}

impl Ruby {
    /// Characters of the text on the line.
    pub fn base_text(&self) -> String {
        plain(&self.base)
    }

    /// Characters of the text above.
    pub fn ruby_text(&self) -> String {
        plain(&self.text)
    }
}

fn plain(runs: &[Run]) -> String {
    let content = runs.iter().flat_map(|run| &run.content);
    let text = content.filter_map(|item| match item {
        Inline::Text(text) => Some(text.as_str()),
        _ => None,
    });
    text.collect()
}

/// Destination of a hyperlink.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// External address.
    Uri(String),
    /// Bookmark in this document.
    Bookmark(String),
}

/// How a tracked change affects the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// New.
    Inserted,
    /// Removed, but still in the document until the change is accepted.
    Deleted,
    /// New here because it was moved from another place.
    MovedHere,
    /// Removed here because it was moved to another place.
    MovedAway,
    /// Formatted differently.
    Formatted,
}

impl ChangeKind {
    /// Whether the content disappears when the change is accepted.
    pub fn removes(self) -> bool {
        matches!(self, Self::Deleted | Self::MovedAway)
    }

    /// Whether the content disappears when the change is rejected.
    pub fn adds(self) -> bool {
        matches!(self, Self::Inserted | Self::MovedHere)
    }
}

/// A tracked change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Change {
    /// What changed.
    pub kind: ChangeKind,
    /// Who changed it, as an index into [`WordDocument::change_authors`].
    pub author: usize,
}

/// Content that shares character formatting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    /// Direct formatting.
    pub props: Shared<RunProps>,
    /// Tracked changes, oldest first.
    pub changes: Vec<Change>,
    /// Paragraph style that applies instead of the paragraph's own. Word
    /// joins paragraphs with different styles into one line this way.
    pub paragraph_style: Option<String>,
    /// Hyperlink around the run.
    pub link: Option<Arc<LinkTarget>>,
    /// Content.
    pub content: Vec<Inline>,
    /// Name of its text in the structure that the file gets, or zero.
    pub tag: u32,
}

/// A paragraph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paragraph {
    /// Direct formatting.
    pub props: Shared<ParagraphProps>,
    /// Formatting of the paragraph mark, which sizes empty paragraphs.
    pub mark: Shared<RunProps>,
    /// Tracked change of the paragraph mark.
    pub mark_change: Option<Change>,
    /// Tracked change of the paragraph mark above, which makes this paragraph
    /// start inside the change.
    pub start_change: Option<ChangeKind>,
    /// Bookmarks that start in the paragraph.
    pub bookmarks: Vec<String>,
    /// Height that has to be left on the page. Otherwise it starts on the next one.
    pub room: Twips,
    /// Name of its list label in the structure that the file gets, or zero.
    pub tag: u32,
    /// Level of the list whose sign or number is the first run, if there is one.
    pub label: Option<u8>,
    /// Content.
    pub runs: Vec<Run>,
}

impl Paragraph {
    /// The same with a share of the size of its letters and of the space between
    /// its lines, in percent. Letters get sizes in whole points.
    #[must_use]
    pub fn scaled(&self, letters: f32, space: f32) -> Self {
        const POINT: f32 = 20.0;
        let part = |length: Twips| Twips((length.0 as f32 * space / 100.0).round() as i32);
        let letter = |size: Twips| {
            let points = (size.0 as f32 / POINT).round() * letters / 100.0;
            Twips((points.round().max(1.0) * POINT) as i32)
        };
        let scale = |props: &mut RunProps| {
            props.size = props.size.map(letter);
            props.size_complex = props.size_complex.map(letter);
            let raise = |raise: Twips| Twips((raise.0 as f32 * letters / 100.0).round() as i32);
            props.raise = props.raise.map(raise);
        };
        let mut out = self.clone();
        let props = &mut *out.props;
        for gap in [&mut props.space_before, &mut props.space_after] {
            if let Some(ParagraphSpace::Fixed(length)) = gap {
                *length = part(*length);
            }
        }
        let line = &mut out.props.line_height;
        *line = LineHeight {
            height: Some(part(line.height.unwrap_or(Twips(240)))),
            rule: line.rule.or(Some(LineRule::Multiple)),
        };
        scale(&mut out.mark);
        out.runs.iter_mut().for_each(|run| scale(&mut run.props));
        out
    }
}

/// A table or cell width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Width {
    /// Sized by content.
    Auto,
    /// Fixed.
    Fixed(Twips),
    /// Fiftieths of a percent of the available width.
    Percent50(i32),
}

properties! {
    /// Space between a cell's edges and its content.
    CellMargins {
        /// Top.
        top: Option<Twips>,
        /// Start.
        start: Option<Twips>,
        /// Bottom.
        bottom: Option<Twips>,
        /// End.
        end: Option<Twips>,
    }
}

properties! {
    /// Table formatting.
    TableProps {
        /// Table style identifier.
        style: Option<String>,
        /// Preferred width.
        width: Option<Width>,
        /// Offset from the start margin.
        indent: Option<Twips>,
        /// Position between the margins.
        alignment: Option<Alignment>,
        /// Borders.
        borders: Borders,
        /// Default cell margins.
        cell_margins: CellMargins,
        /// Which regions of the style apply.
        look: Option<TableLook>,
        /// Rows in each group of [`TableRegion::OddRows`].
        row_band: Option<usize>,
        /// Columns in each group of [`TableRegion::OddColumns`].
        column_band: Option<usize>,
        /// Whether the first column is at the right.
        rtl: Option<bool>,
    }
}

/// Minimum or exact row height.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowHeight {
    /// At least this.
    AtLeast(Twips),
    /// Exactly this.
    Exact(Twips),
}

/// Position of a cell in a vertical merge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VerticalMerge {
    /// Not merged.
    #[default]
    None,
    /// First cell, which owns the content.
    Start,
    /// Covered by the cell above.
    Continue,
}

/// Direction of the lines of text in a section, cell or text box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextDirection {
    /// From left to right.
    #[default]
    Horizontal,
    /// Turned clockwise: from top to bottom, with the first line at the right.
    Down,
    /// The same, but East Asian letters and objects stand upright.
    Upright,
    /// The same with the first line at the left, as in Mongolian.
    UprightFromLeft,
    /// Turned counterclockwise: from bottom to top, with the first line at the
    /// left.
    Up,
}

impl TextDirection {
    /// Whether East Asian letters stand upright in vertical lines.
    pub fn is_upright(self) -> bool {
        matches!(self, Self::Upright | Self::UprightFromLeft)
    }
}

/// Vertical position of content in a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CellAlign {
    /// Top.
    #[default]
    Top,
    /// Middle.
    Center,
    /// Bottom.
    Bottom,
}

properties! {
    /// Table cell formatting.
    CellProps {
        /// Borders that override the table's.
        borders: Borders,
        /// Margins that override the table's.
        margins: CellMargins,
        /// Background; the inner `None` clears an inherited one.
        background: Option<Option<Rgb>>,
        /// Vertical alignment.
        align: Option<CellAlign>,
        /// Direction of the text.
        direction: Option<TextDirection>,
        /// Line from the top left to the bottom right corner.
        falling: Option<Border>,
        /// Line from the bottom left to the top right corner.
        rising: Option<Border>,
        /// Round corners, for documents whose cells are boxes.
        round: Option<RoundBox>,
    }
}

/// Outline of a box with round corners, which are open where a page divides it.
/// Its background is that of the cell, and the borders of the cell do not
/// follow the corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundBox {
    /// Radius of the corners.
    pub radius: Twips,
    /// Width and colour of the line inside the edge.
    pub line: Option<(Twips, Rgb)>,
    /// Shadow behind it.
    pub shadow: Option<BoxShadow>,
}

/// Shadow of a [`RoundBox`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxShadow {
    /// Distance to the right and downwards.
    pub offset: [Twips; 2],
    /// Distance over which its edge fades away.
    pub blur: Twips,
    /// Colour.
    pub color: Rgb,
    /// In percent.
    pub opacity: u8,
}

properties! {
    /// Formatting a table style gives to a part of a table.
    TableFormat {
        /// Paragraph formatting.
        paragraph: ParagraphProps,
        /// Character formatting.
        run: RunProps,
        /// Cell formatting.
        cell: CellProps,
    }
}

/// A part of a table that a table style can format differently. Later
/// variants win over earlier ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TableRegion {
    /// Every cell.
    Whole,
    /// Even groups of rows.
    EvenRows,
    /// Odd groups of rows.
    OddRows,
    /// Even groups of columns.
    EvenColumns,
    /// Odd groups of columns.
    OddColumns,
    /// Last column.
    LastColumn,
    /// First column.
    FirstColumn,
    /// Last row.
    LastRow,
    /// First row.
    FirstRow,
    /// First cell of the last row.
    BottomStart,
    /// Last cell of the last row.
    BottomEnd,
    /// First cell of the first row.
    TopStart,
    /// Last cell of the first row.
    TopEnd,
}

/// Which regions of its style a table uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TableLook {
    /// First row.
    pub first_row: bool,
    /// Last row.
    pub last_row: bool,
    /// First column.
    pub first_column: bool,
    /// Last column.
    pub last_column: bool,
    /// Alternating rows.
    pub row_bands: bool,
    /// Alternating columns.
    pub column_bands: bool,
}

impl Default for TableLook {
    /// What Word gives to new tables.
    fn default() -> Self {
        Self {
            first_row: true,
            last_row: false,
            first_column: true,
            last_column: false,
            row_bands: true,
            column_bands: false,
        }
    }
}

/// A table cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableCell {
    /// Grid columns covered; never zero in an imported document.
    pub grid_span: usize,
    /// Vertical merge state.
    pub vertical_merge: VerticalMerge,
    /// Preferred width.
    pub width: Option<Width>,
    /// Formatting.
    pub props: Shared<CellProps>,
    /// Tracked change of the whole cell.
    pub change: Option<ChangeKind>,
    /// Content.
    pub blocks: Vec<Block>,
    /// The only content instead of `blocks`, in few bytes. See [`Self::content`].
    pub text: Option<CellText>,
}

/// A paragraph that differs from those of other cells only in its text, as in most cells of
/// large tables.
#[derive(Clone, Debug, PartialEq)]
pub struct CellText {
    /// The paragraph, with one run that has an empty text.
    pub like: Arc<Block>,
    /// The text.
    pub text: Box<str>,
    /// Name of the text in the structure that the file gets, or zero.
    pub tag: u32,
}

impl TableCell {
    /// What the cell holds, whichever way it is stored.
    pub fn content(&self) -> Cow<'_, [Block]> {
        let Some(own) = &self.text else {
            return Cow::Borrowed(&self.blocks);
        };
        let mut block = Block::clone(&own.like);
        if let Block::Paragraph(paragraph) = &mut block
            && let Some(run) = paragraph.runs.first_mut()
        {
            run.content = vec![Inline::Text((&*own.text).into())];
            run.tag = own.tag;
        }
        Cow::Owned(vec![block])
    }

    /// The first block. It can lack its text.
    pub fn first(&self) -> Option<&Block> {
        let like = self.text.as_ref().map(|own| &*own.like);
        like.or(self.blocks.first())
    }

    /// Takes the line of the last paragraph mark out of the cell, if it has
    /// nothing else in it. Returns the bookmarks of a paragraph that is gone.
    pub fn hide_mark(&mut self) -> Vec<String> {
        // A table keeps the line below it, and an empty cell its only one.
        if matches!(self.blocks.as_slice(), [.., Block::Table(_), _] | [_]) {
            return Vec::new();
        }
        let is_empty = |p: &Paragraph| p.runs.is_empty() && p.props.numbering == Default::default();
        if let Some(Block::Paragraph(paragraph)) = self
            .blocks
            .pop_if(|b| matches!(b, Block::Paragraph(p) if is_empty(p)))
        {
            return paragraph.bookmarks;
        }
        if let Some(Block::Paragraph(paragraph)) = self.blocks.last_mut()
            && let Some(run) = paragraph.runs.last_mut()
            && run
                .content
                .pop_if(|item| matches!(item, Inline::Break(BreakKind::Line)))
                .is_some()
        {
            paragraph.props.space_after = Some(ParagraphSpace::Fixed(Twips::ZERO));
        }
        Vec::new()
    }

    /// Adds the next cell of the row to this one, as if they had never been
    /// divided.
    pub fn absorb(&mut self, mut next: Self) {
        self.grid_span += next.grid_span;
        self.width = match (self.width, next.width) {
            (Some(Width::Fixed(a)), Some(Width::Fixed(b))) => Some(Width::Fixed(a + b)),
            _ => None,
        };
        let is_empty = |b: &Block| matches!(b, Block::Paragraph(p) if p.runs.is_empty());
        next.blocks.retain(|block| !is_empty(block));
        self.blocks.append(&mut next.blocks);
    }
}

/// A table row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableRow {
    /// Grid columns skipped before the first cell.
    pub grid_before: usize,
    /// Height rule.
    pub height: Option<RowHeight>,
    /// Do not split across pages.
    pub cant_split: bool,
    /// Repeat at the top of each page.
    pub header: bool,
    /// Row at the end that also ends each part of the table where a page divides it.
    pub footer: bool,
    /// Borders and cell margins that replace those of the table.
    pub overrides: TableProps,
    /// Tracked change of the whole row.
    pub change: Option<ChangeKind>,
    /// Cells.
    pub cells: Vec<TableCell>,
}

/// A table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// Direct formatting.
    pub props: TableProps,
    /// Width of each grid column.
    pub grid: Vec<Twips>,
    /// Rows.
    pub rows: Vec<TableRow>,
    /// Whether it only arranges content that is no table.
    pub is_layout: bool,
}

/// Block-level content.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Paragraph.
    Paragraph(Paragraph),
    /// Table.
    Table(Table),
    /// Content outside the text flow, anchored to the next paragraph.
    Frame(Frame),
}

impl Block {
    /// Whether the block contains objects outside the text flow.
    pub fn has_floats(&self) -> bool {
        match self {
            Self::Paragraph(paragraph) => {
                let mut content = paragraph.runs.iter().flat_map(|run| &run.content);
                content.any(|item| matches!(item, Inline::Drawing(d) if d.placement.is_some()))
            }
            Self::Table(_) => false,
            Self::Frame(_) => true,
        }
    }
}

/// Positioned blocks, such as a floating table or a drop cap.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Position.
    pub placement: Placement,
    /// Width; by default that of the content.
    pub width: Option<Twips>,
    /// Height; by default that of the content.
    pub height: Option<RowHeight>,
    /// Direction of the text.
    pub direction: TextDirection,
    /// Content.
    pub blocks: Vec<Block>,
}

/// Where a section starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SectionStart {
    /// New page.
    #[default]
    NextPage,
    /// Same page.
    Continuous,
    /// Next even page.
    EvenPage,
    /// Next odd page.
    OddPage,
}

/// Page size and margins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageGeometry {
    /// Page width.
    pub width: Twips,
    /// Page height.
    pub height: Twips,
    /// Top margin; negative lets the header overlap the body.
    pub top: Twips,
    /// Bottom margin; negative lets the footer overlap the body.
    pub bottom: Twips,
    /// Left margin.
    pub left: Twips,
    /// Right margin.
    pub right: Twips,
    /// Page top to header.
    pub header: Twips,
    /// Footer to page bottom.
    pub footer: Twips,
    /// Binding margin.
    pub gutter: Twips,
}

impl Default for PageGeometry {
    /// US Letter with Word's default margins.
    fn default() -> Self {
        Self {
            width: Twips(12240),
            height: Twips(15840),
            top: Twips(1440),
            bottom: Twips(1440),
            left: Twips(1440),
            right: Twips(1440),
            header: Twips(720),
            footer: Twips(720),
            gutter: Twips::ZERO,
        }
    }
}

/// Header or footer content for each kind of page. `None` means no content.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeaderFooter {
    /// Pages without a more specific variant.
    pub default: Option<Arc<Vec<Block>>>,
    /// First page, when [`Section::title_page`] is set.
    pub first: Option<Arc<Vec<Block>>>,
    /// Even pages, when [`Settings::even_and_odd_headers`] is set.
    pub even: Option<Arc<Vec<Block>>>,
}

/// Borders around a page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageBorders {
    /// The four edges; their gaps count from the page edges or the text.
    pub edges: Borders,
    /// Whether gaps count from the edges of the page.
    pub from_page: bool,
    /// Pages that have them.
    pub pages: BorderPages,
}

/// Pages of a section with borders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BorderPages {
    /// Every page.
    #[default]
    All,
    /// The first page of the section.
    First,
    /// Every page but the first.
    NotFirst,
}

/// A text column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextColumn {
    /// Width.
    pub width: Twips,
    /// Gap to the next column.
    pub gap: Twips,
}

impl TextColumn {
    /// Columns of the same width; nothing for a single one or without room.
    pub fn equal(count: i32, gap: Twips, available: i32) -> Vec<Self> {
        let width = available.saturating_sub(gap.0.saturating_mul(count - 1)) / count.max(1);
        let column = Self {
            width: Twips(width),
            gap,
        };
        match count > 1 && width > 0 {
            true => vec![column; count as usize],
            false => Vec::new(),
        }
    }

    /// Columns of these proportions that fill the space between the margins, as
    /// Writer does.
    pub fn filling(own: &[Self], available: i32) -> Option<Vec<Self>> {
        let gaps: i64 = own.iter().rev().skip(1).map(|c| i64::from(c.gap.0)).sum();
        let widths: i64 = own.iter().map(|c| i64::from(c.width.0)).sum();
        let free = i64::from(available) - gaps;
        let scale = |column: &Self| Self {
            width: Twips((i64::from(column.width.0) * free / widths) as i32),
            gap: column.gap,
        };
        let is_divided = own.len() > 1 && free > 0 && widths > 0;
        is_divided.then(|| own.iter().map(scale).collect())
    }
}

/// Character positions of a document grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GridCells {
    /// Width of a cell beyond the font size of the default paragraph style.
    pub space: Twips,
    /// Whether every character stands in the middle of a cell instead of
    /// getting the space after it.
    pub snaps: bool,
}

/// Numbers beside the lines of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineNumbers {
    /// Show every number that is a multiple of this.
    pub every: u32,
    /// Number of the first line.
    pub start: u32,
    /// Distance from the text.
    pub distance: Twips,
    /// Where the numbers start again.
    pub restart: LineNumberRestart,
}

/// Where [`LineNumbers`] start again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineNumberRestart {
    /// On every page.
    #[default]
    Page,
    /// At the start of the section.
    Section,
    /// Nowhere; the previous section continues.
    Never,
}

/// Room for headers and footers in documents where it is part of the page
/// format. By default they only take what their content needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MarginRoom {
    /// Space between a header that needs more than the top margin and the text.
    pub header_gap: Twips,
    /// The same above a footer.
    pub footer_gap: Twips,
    /// Least height of footers, whose content starts at the top.
    pub footer_height: Twips,
}

/// A box around headers or footers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarginBox {
    /// Colours.
    pub fill: Option<Fill>,
    /// Borders: left, top, right and bottom.
    pub borders: [Option<Border>; 4],
    /// Space inside of them, in the same order.
    pub padding: [Twips; 4],
}

/// Content that shares page formatting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    /// Where it starts.
    pub start: SectionStart,
    /// Page size and margins.
    pub page: PageGeometry,
    /// Borders around the page.
    pub borders: PageBorders,
    /// Columns, or nothing for a single one between the margins.
    pub columns: Vec<TextColumn>,
    /// Whether a line separates the columns.
    pub column_line: bool,
    /// Distance between the lines of the document grid, if it has one.
    pub grid_pitch: Option<Twips>,
    /// Room that the document grid gives each East Asian character.
    pub grid_cells: Option<GridCells>,
    /// Direction of the lines of the body. Headers and footers stay
    /// horizontal.
    pub direction: TextDirection,
    /// First page number, when numbering restarts.
    pub page_number_start: Option<u32>,
    /// How page numbers are written.
    pub page_number_format: NumberFormat,
    /// Whether the first page has its own header and footer.
    pub title_page: bool,
    /// Numbers beside the lines.
    pub line_numbers: Option<LineNumbers>,
    /// Vertical position of the text on pages that it does not fill.
    pub align: CellAlign,
    /// Headers, with inheritance from the previous section applied.
    pub headers: HeaderFooter,
    /// Footers, with inheritance from the previous section applied.
    pub footers: HeaderFooter,
    /// Room for both.
    pub margin_room: MarginRoom,
    /// Boxes around the headers and the footers.
    pub margin_boxes: [MarginBox; 2],
    /// Whether its columns are filled one after the other, whatever the
    /// settings say.
    pub fills_columns: bool,
    /// The line above notes, if it is not as in Word.
    pub note_line: Option<NoteLine>,
    /// Text whose lines, from the top of the page, give the places for those
    /// of paragraphs that ask for it.
    pub base_lines: Option<BaseLines>,
    /// What its pages are painted with, instead of the background of the
    /// document.
    pub background: Option<PageFill>,
    /// Format of the pages after the first, if it is another one. It has no
    /// content.
    pub following: Option<Box<Section>>,
    /// Objects in front of the content of each of its pages.
    pub page_objects: Vec<Arc<Drawing>>,
    /// Content.
    pub blocks: Vec<Block>,
}

/// Text that gives places for the lines of others, so that they match in
/// columns and on both sides of a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseLines {
    /// Character formatting.
    pub run: RunProps,
    /// Line spacing.
    pub spacing: LineSpacing,
}

/// What pages are painted with.
#[derive(Clone, Debug, PartialEq)]
pub struct PageFill {
    /// Colours.
    pub fill: Fill,
    /// Space that stays free at the edges: top, right, bottom and left.
    pub insets: [Twips; 4],
}

/// An object with a place on a page of a certain number, or on every page.
#[derive(Clone, Debug, PartialEq)]
pub struct PageObject {
    /// Position of the page in the document, from 1; `None` for every page.
    pub page: Option<u32>,
    /// The object.
    pub drawing: Arc<Drawing>,
}

/// What a style applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StyleKind {
    /// Paragraphs.
    Paragraph,
    /// Runs.
    Character,
    /// Tables.
    Table,
}

/// A named style.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    /// What it applies to.
    pub kind: StyleKind,
    /// Name shown to users.
    pub name: String,
    /// Parent style.
    pub based_on: Option<String>,
    /// Paragraph formatting.
    pub paragraph: ParagraphProps,
    /// Character formatting.
    pub run: RunProps,
    /// Table formatting.
    pub table: TableProps,
    /// Formatting of parts of a table.
    pub regions: Vec<(TableRegion, TableFormat)>,
}

impl Style {
    /// Whether it is Word's own style for tables, which goes by its name.
    pub fn is_normal_table(&self) -> bool {
        let named = |name| self.name.eq_ignore_ascii_case(name);
        self.kind == StyleKind::Table && (named("Normal Table") || named("Table Normal"))
    }
}

/// Every style of a document and its defaults.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Styles {
    /// Paragraph formatting below every style.
    pub default_paragraph: ParagraphProps,
    /// Character formatting below every style.
    pub default_run: RunProps,
    /// Whether the document itself declares the size in `default_run`.
    pub declares_size: bool,
    /// Style of paragraphs that name none.
    pub default_paragraph_style: Option<String>,
    /// Style of tables that name none. It is not applied to them.
    pub default_table_style: Option<String>,
    /// Styles by identifier.
    pub by_id: HashMap<String, Style>,
}

/// Most styles that are based on each other in a row.
const MAX_STYLES: usize = 256;

impl Styles {
    /// The style and its ancestors, base first. Cycles and references to
    /// missing or different-kind styles end the chain, and so do 256 styles.
    pub fn chain(&self, id: Option<&str>, kind: StyleKind) -> Vec<&Style> {
        let mut chain: Vec<&Style> = Vec::new();
        let mut next = id;
        while let Some(id) = next.filter(|_| chain.len() < MAX_STYLES) {
            let Some(style) = self.by_id.get(id).filter(|s| s.kind == kind) else {
                break;
            };
            if chain.iter().any(|own| std::ptr::eq(*own, style)) {
                break;
            }
            chain.push(style);
            next = style.based_on.as_deref();
        }
        chain.reverse();
        chain
    }

    /// Whether a table is based on the style that Word calls Normal Table.
    pub fn is_normal_table(&self, id: Option<&str>) -> bool {
        let chain = self.chain(id.or(self.default_table_style.as_deref()), StyleKind::Table);
        chain.iter().any(|style| style.is_normal_table())
    }

    /// The identifier of the style a paragraph uses.
    pub fn paragraph_style_id<'a>(&'a self, props: &'a ParagraphProps) -> Option<&'a str> {
        props
            .style
            .as_deref()
            .filter(|id| self.by_id.contains_key(*id))
            .or(self.default_paragraph_style.as_deref())
    }

    /// Character formatting a paragraph's style gives its runs, over `base`.
    pub fn paragraph_run_props(&self, base: &RunProps, paragraph: &ParagraphProps) -> RunProps {
        let mut out = base.clone();
        let id = self.paragraph_style_id(paragraph);
        for style in self.chain(id, StyleKind::Paragraph) {
            out.overlay(&style.run);
        }
        out
    }

    /// Final formatting of a run, given the result of
    /// [`paragraph_run_props`](Self::paragraph_run_props) for its paragraph.
    pub fn resolve_run(&self, paragraph: &RunProps, direct: &RunProps) -> RunProps {
        let mut character = RunProps::default();
        for style in self.chain(direct.style.as_deref(), StyleKind::Character) {
            character.overlay(&style.run);
        }
        // ECMA-376 17.7.3: a toggle set by both styles cancels out.
        let toggle = |below: Option<bool>, own: &mut Option<bool>| {
            if *own == Some(true) && below == Some(true) {
                *own = Some(false);
            }
        };
        toggle(paragraph.bold, &mut character.bold);
        toggle(paragraph.italic, &mut character.italic);
        toggle(paragraph.strike, &mut character.strike);
        toggle(paragraph.outline, &mut character.outline);
        toggle(paragraph.shadow, &mut character.shadow);
        toggle(paragraph.caps, &mut character.caps);
        toggle(paragraph.small_caps, &mut character.small_caps);
        toggle(paragraph.hidden, &mut character.hidden);

        let mut out = paragraph.clone();
        out.overlay(&character);
        out.overlay(direct);
        out
    }
}

/// What separates a list label from the text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LabelSuffix {
    /// Tab.
    #[default]
    Tab,
    /// Space.
    Space,
    /// Room up to the indent of the text, at least this wide.
    Gap(Twips),
    /// Nothing.
    Nothing,
}

/// One level of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListLevel {
    /// First number.
    pub start: u32,
    /// Number format.
    pub format: NumberFormat,
    /// Label, where `%1` to `%9` stand for the numbers of levels 0 to 8.
    pub text: String,
    /// Separator after the label.
    pub suffix: LabelSuffix,
    /// Label position in the space before the text.
    pub alignment: Alignment,
    /// Write the numbers of all levels in the label as decimals.
    pub decimal: bool,
    /// The deepest level, counted from one, that restarts this one; zero for
    /// none. By default every higher level does.
    pub restart: Option<u8>,
    /// Paragraph formatting the level adds.
    pub paragraph: ParagraphProps,
    /// Label formatting.
    pub run: RunProps,
    /// Entry of [`WordDocument::bullets`] that replaces the label.
    pub picture: Option<u32>,
}

/// A list instance with level overrides already applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    /// Definition the instance uses. Instances that share it also share
    /// counters, except for levels in `restarts`.
    pub abstract_id: u32,
    /// Levels.
    pub levels: Vec<ListLevel>,
    /// Levels whose counter restarts in this instance.
    pub restarts: Vec<u8>,
}

/// Document-wide settings that affect layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Word version whose layout to follow: 15 for Word 2013 and later. A
    /// document that names none gets 12.
    pub compatibility_mode: u32,
    /// Distance between default tab stops.
    pub default_tab: Twips,
    /// Whether tab stops count from the start indent of the paragraph instead of
    /// the margin.
    pub tabs_from_indent: bool,
    /// Whether tab stops past the end of a line stand at its end.
    pub tabs_end_with_line: bool,
    /// Whether even pages have their own headers and footers.
    pub even_and_odd_headers: bool,
    /// Let the default paragraph style decide the font size in tables even
    /// when it is 11 or 12 points.
    pub default_style_wins_in_tables: bool,
    /// After a page break that ends a paragraph, continue the paragraph on
    /// the new page with an empty line.
    pub split_page_break_and_mark: bool,
    /// Ignore the external leading of fonts.
    pub no_leading: bool,
    /// Whether lines break and take their height as measured in Word, not as in
    /// spreadsheets and presentations.
    pub word_lines: bool,
    /// Whether lines are as high as in presentations, where only the size of the
    /// text counts and not its font.
    pub fixed_lines: bool,
    /// Fit line heights in tables to the document grid too.
    pub grid_in_tables: bool,
    /// Whether cells are boxes of their own. Each keeps its margins at the top
    /// and bottom, instead of the largest ones of its row, and a page does not
    /// end where a line of a merged cell goes on from one row to the next. A
    /// table in a cell repeats its header on every page.
    pub cells_are_boxes: bool,
    /// Draw a thin line around every cell, to see where boxes are.
    pub shows_boxes: bool,
    /// Add the space after a paragraph to the space before the next one,
    /// instead of using the larger of the two.
    pub add_paragraph_spacing: bool,
    /// Fill columns one after the other instead of making them equally high.
    pub no_column_balance: bool,
    /// Place endnotes after their section instead of after the document.
    pub endnotes_after_section: bool,
    /// Do not justify lines that end with a line break.
    pub no_justify_before_break: bool,
    /// Character that decimal tab stops align.
    pub decimal_symbol: char,
    /// Divide words at the end of lines.
    pub hyphenation: Option<Hyphenation>,
    /// Exchange the left and right margins on even pages.
    pub mirror_margins: bool,
    /// Keep every floating table on one page.
    pub keep_floating_tables: bool,
    /// Continue the text next to a floating table on the first of its pages
    /// instead of the last.
    pub text_beside_divided_tables: bool,
}

/// A line between the text of a page and its footnotes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoteLine {
    /// Space above.
    pub before: Twips,
    /// Space below.
    pub after: Twips,
    /// Thickness, which is zero for no line.
    pub width: Twips,
    /// Length in percent of the width of the text.
    pub length: u8,
    /// Position between the margins.
    pub align: Alignment,
    /// Colour.
    pub color: Rgb,
}

/// How words are divided at the end of lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hyphenation {
    /// Largest gap at the end of a line that is left as it is.
    pub zone: Twips,
    /// Most lines in a row that end with a hyphen, or 0 for any number.
    pub max_lines: u32,
    /// Whether words in capitals stay whole.
    pub skip_capitals: bool,
    /// What happens to a word that would be divided at the end of a page or
    /// column.
    pub at_page_end: PageEndHyphen,
}

/// What happens to a word that would be divided at the end of a page or column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageEndHyphen {
    /// It is divided.
    Allowed,
    /// It moves to the next page.
    MovesWord,
    /// It moves to the next page with the rest of its line.
    MovesLine,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            compatibility_mode: 12,
            default_tab: Twips(720),
            tabs_from_indent: false,
            tabs_end_with_line: false,
            even_and_odd_headers: false,
            default_style_wins_in_tables: false,
            split_page_break_and_mark: false,
            no_leading: false,
            word_lines: true,
            fixed_lines: false,
            grid_in_tables: false,
            cells_are_boxes: false,
            shows_boxes: false,
            add_paragraph_spacing: false,
            no_column_balance: false,
            endnotes_after_section: false,
            no_justify_before_break: false,
            decimal_symbol: '.',
            hyphenation: None,
            mirror_margins: false,
            keep_floating_tables: false,
            text_beside_divided_tables: false,
        }
    }
}

/// Design of a font, which guides the choice of a substitute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontClass {
    /// With serifs, such as Times New Roman.
    Serif,
    /// Without serifs, such as Arial.
    Sans,
    /// Fixed pitch, such as Courier New.
    Mono,
}

/// What a document says about a font it uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontInfo {
    /// Another name of the font.
    pub alternative: Option<String>,
    /// Design.
    pub class: Option<FontClass>,
    /// Faces that the document contains.
    pub embedded: Vec<EmbeddedFont>,
}

/// A face of a font inside a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedFont {
    /// Whether it is the face for bold text.
    pub bold: bool,
    /// Whether it is the face for italic text.
    pub italic: bool,
    /// Font file. It can lack the characters that the document does not use.
    pub data: Arc<[u8]>,
}

/// Where a note is printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NoteKind {
    /// At the bottom of the page.
    Footnote,
    /// After the text.
    Endnote,
}

/// A footnote or endnote.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// Where it is printed.
    pub kind: NoteKind,
    /// Whether it counts among the notes that every page numbers anew.
    pub by_page: bool,
    /// Content, including its number.
    pub blocks: Vec<Block>,
}

/// Tag of a Windows language. The layout needs its first part, and the region
/// only for Chinese.
pub fn language(number: u16) -> Option<&'static str> {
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

/// Descriptive metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    /// Title.
    pub title: Option<String>,
    /// Author.
    pub author: Option<String>,
    /// Subject.
    pub subject: Option<String>,
    /// Keywords.
    pub keywords: Option<String>,
    /// Language tag.
    pub language: Option<String>,
}

/// A word-processing document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WordDocument {
    /// Metadata.
    pub metadata: Metadata,
    /// Settings.
    pub settings: Settings,
    /// What every page is painted with, unless it is white paper.
    pub background: Option<Fill>,
    /// Styles.
    pub styles: Styles,
    /// Descriptions of fonts by name.
    pub fonts: HashMap<String, FontInfo>,
    /// List instances by identifier.
    pub lists: HashMap<u32, List>,
    /// Pictures that stand for list labels.
    pub bullets: HashMap<u32, Arc<Drawing>>,
    /// Footnotes and endnotes.
    pub notes: Vec<Note>,
    /// Authors of tracked changes, in the order of their first change.
    pub change_authors: Vec<String>,
    /// Objects that belong to a page instead of a paragraph.
    pub page_objects: Vec<PageObject>,
    /// Sections in order.
    pub sections: Vec<Section>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(kind: StyleKind, based_on: Option<&str>, run: RunProps) -> Style {
        Style {
            kind,
            name: String::new(),
            based_on: based_on.map(Into::into),
            paragraph: ParagraphProps::default(),
            run,
            table: TableProps::default(),
            regions: Vec::new(),
        }
    }

    fn bold(value: bool) -> RunProps {
        RunProps {
            bold: Some(value),
            ..Default::default()
        }
    }

    #[test]
    fn toggles_cancel_between_styles_but_not_with_direct_formatting() {
        let mut styles = Styles::default();
        styles.by_id.insert(
            "Strong".into(),
            style(StyleKind::Character, None, bold(true)),
        );
        let strong = RunProps {
            style: Some("Strong".into()),
            ..Default::default()
        };
        assert_eq!(styles.resolve_run(&bold(true), &strong).bold, Some(false));
        assert_eq!(styles.resolve_run(&bold(false), &strong).bold, Some(true));
        assert_eq!(
            styles.resolve_run(&bold(true), &bold(true)).bold,
            Some(true)
        );
    }

    #[test]
    fn style_cycles_terminate() {
        let mut styles = Styles::default();
        let kind = StyleKind::Paragraph;
        styles
            .by_id
            .insert("A".into(), style(kind, Some("B"), bold(true)));
        styles
            .by_id
            .insert("B".into(), style(kind, Some("A"), bold(false)));
        assert_eq!(styles.chain(Some("A"), kind).len(), 2);
    }

    #[test]
    fn cleared_tab_removes_the_inherited_stop_only() {
        let stop = |position, align| TabStop {
            position: Twips(position),
            align,
            leader: None,
        };
        let mut base = ParagraphProps::default();
        base.tabs.set(stop(720, TabAlign::Start));
        base.tabs.set(stop(1440, TabAlign::End));
        let mut upper = ParagraphProps::default();
        upper.tabs.set(stop(720, TabAlign::Clear));
        upper.tabs.set(stop(300, TabAlign::Center));
        base.overlay(&upper);
        let positions: Vec<_> = base.tabs.active().map(|s| s.position.0).collect();
        assert_eq!(positions, [300, 1440]);
    }
}
