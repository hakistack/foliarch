//! Formatting of paragraphs and characters, and the styles that it is based on.

use foliarch_art::Record;
use foliarch_art::bytes::{u16_at, u32_at};
use foliarch_core::word::Rgb;

use crate::file::{additions, kind};

/// Levels of lists.
pub(crate) const LEVELS: usize = 5;
/// Kinds of text.
const KINDS: usize = 9;

/// Kinds of text (MS-PPT 2.13.33).
pub(crate) const TITLE: usize = 0;
const BODY: usize = 1;
const NOTES: usize = 2;
pub(crate) const OTHER: usize = 4;
const CENTER_TITLE: usize = 6;

/// Reads numbers one after the other.
pub(crate) struct Cursor<'a>(pub &'a [u8]);

impl Cursor<'_> {
    pub fn is_at_end(&self) -> bool {
        self.0.is_empty()
    }

    pub fn word(&mut self) -> Option<u16> {
        let value = u16_at(self.0, 0)?;
        self.0 = &self.0[2..];
        Some(value)
    }

    pub fn double(&mut self) -> Option<u32> {
        let value = u32_at(self.0, 0)?;
        self.0 = &self.0[4..];
        Some(value)
    }
}

/// A colour of text: one of its own, or the number of one of the slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TextColor {
    Own(Rgb),
    Scheme(u8),
}

impl TextColor {
    fn read(cursor: &mut Cursor) -> Option<Option<Self>> {
        let [red, green, blue, kind] = cursor.double()?.to_le_bytes();
        Some(match kind {
            0xFE => Some(Self::Own(Rgb(red, green, blue))),
            0..=7 => Some(Self::Scheme(kind)),
            _ => None,
        })
    }

    pub fn resolve(self, scheme: &[Rgb]) -> Rgb {
        match self {
            Self::Own(color) => color,
            Self::Scheme(number) => {
                let found = scheme.get(usize::from(number));
                found.copied().unwrap_or(Rgb(0, 0, 0))
            }
        }
    }
}

/// Declares formatting whose parts can be left open.
macro_rules! formatting {
    ($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $type:ty,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq)]
        pub(crate) struct $name {
            $($(#[$field_doc])* pub $field: Option<$type>,)*
        }

        impl $name {
            /// Replaces what `above` sets.
            pub fn apply(&mut self, above: &Self) {
                $(if above.$field.is_some() {
                    self.$field.clone_from(&above.$field);
                })*
            }
        }
    };
}

formatting! {
    /// Formatting of paragraphs. Distances are in units of 1/576 inch.
    Lines {
        has_bullet: bool,
        /// Whether the font, colour and size of the bullet count.
        has_font: bool,
        has_color: bool,
        has_size: bool,
        bullet: u16,
        font: u16,
        color: TextColor,
        /// Percent of the text, or points if negative.
        size: i16,
        align: u16,
        /// Percent of a line, or a distance if negative.
        line: i16,
        before: i16,
        after: i16,
        /// Where the text and the bullet start.
        text_start: i16,
        bullet_start: i16,
        tab_size: u16,
        /// Position and kind of each tab stop.
        tabs: Vec<[u16; 2]>,
        is_rtl: bool,
        /// Number of a picture that replaces the bullet.
        picture: u16,
        is_numbered: bool,
        /// Kind of the numbers and the first one.
        numbers: [u16; 2],
    }
}

formatting! {
    /// Formatting of characters.
    Letters {
        bold: bool,
        italic: bool,
        underline: bool,
        shadow: bool,
        embossed: bool,
        /// Which of the formats of PowerPoint 2000 the paragraph has.
        addition: u16,
        font: u16,
        east_asian_font: u16,
        complex_font: u16,
        symbol_font: u16,
        /// In points.
        size: u16,
        color: TextColor,
        /// Percent of the size, below the line if negative.
        raise: i16,
    }
}

/// Reads a value whose bit is in the mask; `None` ends the reader around it.
macro_rules! optional {
    ($mask:expr, $bit:expr, $read:expr) => {
        match $mask >> $bit & 1 {
            0 => None,
            _ => Some($read?),
        }
    };
}

impl Lines {
    /// Reads `TextPFException` (MS-PPT 2.9.20).
    pub fn read(cursor: &mut Cursor) -> Option<Self> {
        let mask = cursor.double()?;
        let mut out = Self::default();
        if mask & 0xF != 0 {
            let flags = cursor.word()?;
            let flag = |bit: u32| (mask >> bit & 1 != 0).then_some(flags >> bit & 1 != 0);
            out.has_bullet = flag(0);
            out.has_font = flag(1);
            out.has_color = flag(2);
            out.has_size = flag(3);
        }
        let signed = |cursor: &mut Cursor| cursor.word().map(u16::cast_signed);
        out.bullet = optional!(mask, 7, cursor.word());
        out.font = optional!(mask, 4, cursor.word());
        out.size = optional!(mask, 6, signed(cursor));
        out.color = optional!(mask, 5, TextColor::read(cursor)).flatten();
        out.align = optional!(mask, 11, cursor.word());
        out.line = optional!(mask, 12, signed(cursor));
        out.before = optional!(mask, 13, signed(cursor));
        out.after = optional!(mask, 14, signed(cursor));
        out.text_start = optional!(mask, 8, signed(cursor));
        out.bullet_start = optional!(mask, 10, signed(cursor));
        out.tab_size = optional!(mask, 15, cursor.word());
        out.tabs = optional!(mask, 20, tabs(cursor));
        if mask >> 16 & 1 != 0 {
            // How letters of different height line up.
            cursor.word()?;
        }
        if mask >> 17 & 7 != 0 {
            // Where East Asian lines end.
            cursor.word()?;
        }
        out.is_rtl = optional!(mask, 21, cursor.word()).map(|direction| direction == 1);
        Some(out)
    }

    /// Reads what PowerPoint 2000 added (`TextPFException9`, MS-PPT 2.9.21).
    fn read_addition(cursor: &mut Cursor) -> Option<Self> {
        let mask = cursor.double()?;
        let mut out = Self {
            picture: optional!(mask, 23, cursor.word()),
            ..Default::default()
        };
        out.is_numbered = optional!(mask, 25, cursor.word()).map(|on| on != 0);
        out.numbers = match mask >> 24 & 1 {
            0 => None,
            _ => Some([cursor.word()?, cursor.word()?]),
        };
        if mask >> 26 & 1 != 0 {
            cursor.double()?;
        }
        Some(out)
    }
}

/// Reads tab stops (MS-PPT 2.9.23).
fn tabs(cursor: &mut Cursor) -> Option<Vec<[u16; 2]>> {
    /// Most stops that a paragraph keeps.
    const MAX_TABS: usize = 64;
    let mut out = Vec::new();
    for _ in 0..cursor.word()? {
        let stop = [cursor.word()?, cursor.word()?];
        if out.len() < MAX_TABS {
            out.push(stop);
        }
    }
    Some(out)
}

impl Letters {
    /// Reads `TextCFException` (MS-PPT 2.9.13).
    pub fn read(cursor: &mut Cursor) -> Option<Self> {
        let mask = cursor.double()?;
        let mut out = Self::default();
        if mask & 0xFFFF != 0 {
            let flags = cursor.word()?;
            let flag = |bit: u32| (mask >> bit & 1 != 0).then_some(flags >> bit & 1 != 0);
            out.bold = flag(0);
            out.italic = flag(1);
            out.underline = flag(2);
            out.shadow = flag(4);
            out.embossed = flag(9);
            out.addition = (mask & 0x3C00 != 0).then_some(flags >> 10 & 0xF);
        }
        out.font = optional!(mask, 16, cursor.word());
        out.east_asian_font = optional!(mask, 21, cursor.word());
        optional!(mask, 22, cursor.word());
        out.symbol_font = optional!(mask, 23, cursor.word());
        out.size = optional!(mask, 17, cursor.word());
        out.color = optional!(mask, 18, TextColor::read(cursor)).flatten();
        out.raise = optional!(mask, 19, cursor.word()).map(u16::cast_signed);
        out.read_later(mask, cursor)?;
        Some(out)
    }

    /// Reads what later versions added after the rest.
    fn read_later(&mut self, mask: u32, cursor: &mut Cursor) -> Option<()> {
        optional!(mask, 20, cursor.double());
        let font = optional!(mask, 24, cursor.word());
        self.east_asian_font = font.or(self.east_asian_font);
        self.complex_font = optional!(mask, 25, cursor.word());
        optional!(mask, 26, cursor.double());
        Some(())
    }
}

/// Reads the additions to the formats of a text (MS-PPT 2.9.33).
pub(crate) fn addition_list(bytes: &[u8]) -> Vec<Lines> {
    let mut cursor = Cursor(bytes);
    let mut out = Vec::new();
    // Characters refer to them by a number of four bits.
    while out.len() < 16 && !cursor.is_at_end() {
        let Some(lines) = Lines::read_addition(&mut cursor) else {
            break;
        };
        out.push(lines);
        let rest = cursor.double().and_then(|mask| {
            Letters::default().read_later(mask, &mut cursor)?;
            language(&mut cursor)
        });
        if rest.is_none() {
            break;
        }
    }
    out
}

/// Reads the language of some characters (`TextSIException`, MS-PPT 2.9.32).
pub(crate) fn language(cursor: &mut Cursor) -> Option<Option<u16>> {
    let mask = cursor.double()?;
    optional!(mask, 0, cursor.word());
    let language = optional!(mask, 1, cursor.word());
    optional!(mask, 2, cursor.word());
    optional!(mask, 6, cursor.word());
    optional!(mask, 5, cursor.double());
    if mask >> 9 & 1 != 0 {
        for _ in 0..cursor.double()? {
            cursor.double()?;
        }
    }
    Some(language)
}

/// Where the text and bullets of each level start, and tab stops
/// (MS-PPT 2.9.30).
#[derive(Clone, Debug, Default)]
pub(crate) struct Ruler {
    pub levels: [Lines; LEVELS],
}

impl Ruler {
    pub fn read(bytes: &[u8]) -> Self {
        let mut out = Self::default();
        // What comes before a cut is still of use.
        let _ = out.fill(&mut Cursor(bytes));
        out
    }

    fn fill(&mut self, cursor: &mut Cursor) -> Option<()> {
        let mask = cursor.double()?;
        // Number of levels.
        optional!(mask, 1, cursor.word());
        let tab_size = optional!(mask, 0, cursor.word());
        let tabs = optional!(mask, 2, tabs(cursor));
        for level in &mut self.levels {
            level.tab_size = tab_size;
            level.tabs.clone_from(&tabs);
        }
        for (i, level) in self.levels.iter_mut().enumerate() {
            level.text_start = optional!(mask, 3 + i, cursor.word()).map(u16::cast_signed);
            level.bullet_start = optional!(mask, 8 + i, cursor.word()).map(u16::cast_signed);
        }
        Some(())
    }

    /// Replaces what `above` sets.
    pub fn apply(&mut self, above: &Self) {
        for (level, above) in self.levels.iter_mut().zip(&above.levels) {
            level.apply(above);
        }
    }
}

/// Formatting of one level of a kind of text.
type Level = (Lines, Letters);

/// The formatting of every kind of text on the slides of a master.
#[derive(Clone, Default)]
pub(crate) struct StyleSheet {
    kinds: [[Level; LEVELS]; KINDS],
    /// Language of text that names none.
    pub language: Option<u16>,
}

impl StyleSheet {
    /// Reads the styles of a master on top of those of the presentation.
    pub fn new(document: &Record, master: Option<&Record>) -> Self {
        let mut out = Self::default();
        let environment = document.part(kind::ENVIRONMENT);
        let usual = |kind| environment.and_then(|own| own.part(kind));
        let lines = usual(kind::USUAL_PARAGRAPHS)
            .and_then(|own| Lines::read(&mut Cursor(own.body.get(2..)?)));
        let letters =
            usual(kind::USUAL_CHARACTERS).and_then(|own| Letters::read(&mut Cursor(own.body)));
        let ruler = usual(kind::USUAL_RULER).map(|own| Ruler::read(own.body));
        let ruler = ruler.unwrap_or_default();
        for (number, levels) in out.kinds.iter_mut().enumerate() {
            for (level, ruler) in levels.iter_mut().zip(&ruler.levels) {
                level.0.tab_size = ruler.tab_size;
                level.0.apply(&lines.clone().unwrap_or_default());
                // Sizes of text that nothing describes.
                level.1.size = Some(match number {
                    TITLE | CENTER_TITLE => 44,
                    NOTES => 12,
                    OTHER => 24,
                    _ => 32,
                });
                level.1.apply(&letters.clone().unwrap_or_default());
            }
        }
        out.language = usual(kind::USUAL_LANGUAGES)
            .and_then(|own| language(&mut Cursor(own.body)))
            .flatten();
        let additions: Vec<_> = master
            .and_then(additions)
            .into_iter()
            .flatten()
            .filter(|part| part.kind == kind::STYLE_NUMBERS)
            .collect();
        // Those that others are based on come first.
        for number in [TITLE, BODY, NOTES, 3, OTHER, 5, CENTER_TITLE, 7, 8] {
            match number {
                CENTER_TITLE => out.kinds[number] = out.kinds[TITLE].clone(),
                5 | 7 | 8 => out.kinds[number] = out.kinds[BODY].clone(),
                _ => {}
            }
            // The presentation has the style of free text (`PPTStyleSheet` in
            // LibreOffice's `svdfppt.cxx`).
            let own = [master.copied(), environment];
            for container in own.iter().flatten() {
                let is_style = |part: &Record| {
                    part.kind == kind::TEXT_STYLE && usize::from(part.instance) == number
                };
                if let Some(style) = container.parts().find(is_style) {
                    out.read_kind(number, style.body);
                }
            }
            let mut found = additions.iter();
            if let Some(part) = found.find(|part| usize::from(part.instance) == number) {
                let mut cursor = Cursor(part.body);
                let count = cursor.word().unwrap_or(0);
                for level in out.kinds[number].iter_mut().take(count.into()) {
                    let Some(lines) = Lines::read_addition(&mut cursor) else {
                        break;
                    };
                    level.0.apply(&lines);
                    let rest = cursor
                        .double()
                        .and_then(|mask| Letters::default().read_later(mask, &mut cursor));
                    if rest.is_none() {
                        break;
                    }
                }
            }
        }
        out
    }

    /// Reads the levels of a kind (MS-PPT 2.9.35). Each goes on from the one
    /// before, except for what it is based on.
    fn read_kind(&mut self, number: usize, bytes: &[u8]) {
        let mut cursor = Cursor(bytes);
        let count = cursor.word().unwrap_or(0);
        let mut changes: Level = Default::default();
        for i in 0..usize::from(count).min(LEVELS) {
            let level = match number > OTHER {
                true => cursor.word().map(usize::from),
                false => Some(i),
            };
            let own = Lines::read(&mut cursor).zip(Letters::read(&mut cursor));
            let (Some(level), Some((lines, letters))) = (level, own) else {
                break;
            };
            changes.0.apply(&lines);
            changes.1.apply(&letters);
            if let Some(level) = self.kinds[number].get_mut(level) {
                level.0.apply(&changes.0);
                level.1.apply(&changes.1);
            }
        }
    }

    /// The formatting of a level of a kind of text.
    pub fn level(&self, number: usize, level: usize) -> &Level {
        let levels = self.kinds.get(number).unwrap_or(&self.kinds[OTHER]);
        &levels[level.min(LEVELS - 1)]
    }
}
