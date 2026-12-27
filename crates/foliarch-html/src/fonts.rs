//! Chooses fonts for style sheets and shapes words with them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use foliarch_core::{DiagnosticKind, Result};
use foliarch_layout::{FontId, FontLibrary, FontMetrics, FontSet, Glyph, ShapeStyle};

use crate::assets::Assets;
use crate::css::cascade::Measure;
use crate::css::sheet::{FontFace, FontSource};
use crate::css::style::{Family, Text};

/// What Windows uses for its own texts. Elsewhere, the usual font without serifs is close.
const SYSTEM_FONT: &str = "Segoe UI";

/// Families, weight, and whether it is italic.
type Wanted = (Rc<[Family]>, u16, bool);

/// Fonts of a document.
pub(crate) struct Fonts<'l> {
    pub set: FontSet<'l>,
    /// Fonts in the order of preference by families, weight and slope.
    chosen: HashMap<Wanted, Rc<[FontId]>>,
    /// Those that style sheets bring; none if one cannot be read.
    faces: HashMap<usize, Option<FontId>>,
    metrics: HashMap<FontId, FontMetrics>,
    words: HashMap<(FontId, usize), HashMap<Box<str>, Rc<Word>>>,
    /// Combinations of features, language and direction.
    settings: Vec<Settings>,
    /// The font with pictures in colour, once it was looked for.
    emoji: Option<Option<FontId>>,
}

#[derive(PartialEq)]
struct Settings {
    features: Rc<[([u8; 4], u32)]>,
    language: Option<Rc<str>>,
    rtl: bool,
}

/// Glyphs of a word; sizes are fractions of the font size.
#[derive(Debug)]
pub(crate) struct Word {
    pub glyphs: Vec<Glyph>,
    pub width: f32,
}

/// Height of a line of one font, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub gap: f32,
    pub x_height: f32,
}

impl<'l> Fonts<'l> {
    pub fn new(library: &'l FontLibrary) -> Self {
        Self {
            set: FontSet::new(library, HashMap::new()),
            chosen: HashMap::new(),
            faces: HashMap::new(),
            metrics: HashMap::new(),
            words: HashMap::new(),
            settings: Vec::new(),
            emoji: None,
        }
    }

    /// Loads the fonts that a style needs. The first one is for its lines.
    pub fn choose(
        &mut self,
        text: &Text,
        faces: &[FontFace],
        assets: &mut Assets,
    ) -> Result<Rc<[FontId]>> {
        let key = (text.families.clone(), text.weight, text.italic);
        if let Some(known) = self.chosen.get(&key) {
            return Ok(known.clone());
        }
        let mut all = Vec::new();
        let mut missing = None;
        // A list that names other fonts asks for them if the first one is not there.
        let mut has_own = false;
        for family in text.families.iter() {
            let found = match family {
                Family::Named(name) => {
                    let own = self.own_faces(name, text, faces, assets);
                    if !own.is_empty() {
                        all.extend(own);
                        has_own = true;
                        continue;
                    }
                    self.set.family(name, text.weight, text.italic)
                }
                Family::Serif => self.generic("Times New Roman", text),
                Family::Sans => self.generic("Arial", text),
                Family::System => self
                    .generic(SYSTEM_FONT, text)
                    .filter(|(_, is_own)| *is_own)
                    .or_else(|| self.generic("Arial", text)),
                Family::Mono => self.generic("Courier New", text),
            };
            let name = match family {
                Family::Named(name) => Some(name),
                _ => None,
            };
            match (found, name) {
                (Some((id, true)), _) | (Some((id, false)), None) => {
                    all.push(id);
                    has_own |= name.is_some();
                }
                // The same widths, but another design.
                (Some((id, false)), Some(name)) => {
                    all.push(id);
                    missing = missing.or(Some(name));
                }
                (None, Some(name)) if all.is_empty() && missing.is_none() => {
                    missing = Some(name);
                }
                (None, _) => {}
            }
        }
        if all.is_empty() {
            // Whatever is installed.
            let name = match &text.families[..] {
                [Family::Named(name), ..] => name.as_str(),
                _ => "Arial",
            };
            let bold = text.weight >= 600;
            let id = self
                .set
                .select(name, bold, text.italic, None, &mut assets.found)?;
            all.push(id);
        } else if let Some(name) = missing.filter(|_| !has_own) {
            let used = self.set.name(all[0]);
            assets.found.report(
                DiagnosticKind::FontSubstitution,
                "font.substitution",
                format!("{name} is not installed; {used} was used"),
            );
        }
        let all: Rc<[FontId]> = all.into();
        self.chosen.insert(key, all.clone());
        Ok(all)
    }

    fn generic(&mut self, name: &str, text: &Text) -> Option<(FontId, bool)> {
        self.set.family(name, text.weight, text.italic)
    }

    /// The closest font with a name that style sheets bring. It can be in several files, each
    /// for some characters.
    fn own_faces(
        &mut self,
        name: &str,
        text: &Text,
        faces: &[FontFace],
        assets: &mut Assets,
    ) -> Vec<FontId> {
        let own = faces.iter().enumerate();
        let mut own: Vec<_> = own
            .filter(|(_, face)| face.family.eq_ignore_ascii_case(name))
            .collect();
        let wanted = text.weight;
        let style = |face: &FontFace| {
            let [least, most] = face.weight;
            let distance = match wanted {
                _ if (least..=most).contains(&wanted) => 0,
                _ if wanted < least => least - wanted,
                _ => wanted - most,
            };
            // Of two that are as close, a bold text takes the bolder one.
            let is_worse = (wanted >= 500) != (least > wanted);
            (face.italic != text.italic, distance, is_worse)
        };
        // The file with the blank comes first, as it is for the lines, and the last one of
        // several with the same description counts.
        own.sort_by_key(|(index, face)| (style(face), !face.is_for(' '), usize::MAX - index));
        let mut found = Vec::new();
        let mut closest = None;
        for (index, face) in own {
            if closest.is_some_and(|closest| closest != style(face)) {
                break;
            }
            let known = self.faces.get(&index).copied();
            let base = known.unwrap_or_else(|| {
                let id = face.sources.iter().find_map(|source| match source {
                    FontSource::Local(name) => self.set.face_named(name),
                    FontSource::Address(address) => {
                        let data = assets.font(address)?;
                        let id = self.set.add_file(data);
                        if id.is_none() {
                            assets.found.report(
                                DiagnosticKind::FontSubstitution,
                                "html.font",
                                format!("the font `{}` cannot be read", short(address)),
                            );
                        }
                        id
                    }
                });
                self.faces.insert(index, id);
                id
            });
            if let Some(base) = base {
                let [least, most] = face.weight;
                let base = self.set.weighted(base, wanted.min(most).max(least));
                let bold = wanted >= 600 && most < 600;
                let italic = text.italic && !face.italic;
                found.push(match bold || italic {
                    true => self.set.synthesized(base, bold, italic),
                    false => base,
                });
                if face.ranges.is_empty() {
                    break;
                }
                closest = Some(style(face));
            }
        }
        found
    }

    /// The font for a character: the first of a list that has it, or any other one.
    pub fn for_char(&mut self, c: char, all: &[FontId], text: &Text) -> FontId {
        if self.set.covers(all[0], c) || !needs_glyph(c) {
            return all[0];
        }
        let mut others = all[1..].iter();
        let found = others.find(|id| self.set.covers(**id, c)).copied();
        let language = text.language.as_deref();
        let has_serifs = text
            .families
            .iter()
            .any(|family| matches!(family, Family::Serif));
        found
            .or_else(|| {
                self.set
                    .east_asian(c, language, has_serifs, text.weight, text.italic)
            })
            .or_else(|| self.set.fallback(c, text.weight >= 600, text.italic))
            .unwrap_or(all[0])
    }

    /// The installed font with pictures in colour, if it has this one.
    pub fn for_emoji(&mut self, c: char) -> Option<FontId> {
        let known = self.emoji.unwrap_or_else(|| {
            let mut names = EMOJI_FONTS.iter();
            names.find_map(|name| Some(self.set.family(name, 400, false)?.0))
        });
        self.emoji = Some(known);
        known.filter(|id| self.set.covers(*id, c))
    }

    /// Height of the lines of a font. Whole pixels, as in browsers, keep text on the same
    /// lines as on a screen.
    pub fn line(&mut self, id: FontId, size: f32) -> LineMetrics {
        let own = self.metrics(id);
        LineMetrics {
            ascent: (own.ascent * size).round(),
            descent: (own.descent * size).round(),
            gap: (own.gap * size).round(),
            x_height: own.x_height * size,
        }
    }

    pub fn metrics(&mut self, id: FontId) -> FontMetrics {
        let set = &self.set;
        *self.metrics.entry(id).or_insert_with(|| set.metrics(id))
    }

    /// Glyphs of a word that has one font and one direction.
    pub fn word(&mut self, id: FontId, word: &str, text: &Text, rtl: bool) -> Rc<Word> {
        let settings = Settings {
            features: text.features.clone(),
            language: text.language.clone(),
            rtl,
        };
        let known = self.settings.iter().position(|own| *own == settings);
        let settings = known.unwrap_or_else(|| {
            self.settings.push(settings);
            self.settings.len() - 1
        });
        let words = self.words.entry((id, settings)).or_default();
        if let Some(known) = words.get(word) {
            return known.clone();
        }
        let own = &self.settings[settings];
        let style = ShapeStyle {
            rtl,
            language: own.language.as_deref(),
            features: &own.features,
        };
        let glyphs = self.set.shape_part(id, word, 0..word.len(), &style);
        let width = glyphs.iter().map(|glyph| glyph.advance).sum();
        let shaped = Rc::new(Word { glyphs, width });
        // Long words are rarely the same.
        if word.len() <= 64 {
            words.insert(word.into(), shaped.clone());
        }
        shaped
    }
}

/// The fonts of a document, for units that depend on them.
pub(crate) struct FontUnits<'a, 'l> {
    pub fonts: &'a RefCell<Fonts<'l>>,
    pub faces: &'a [FontFace],
}

impl Measure for FontUnits<'_, '_> {
    fn zero_and_x(&self, text: &Text, assets: &mut Assets) -> [f32; 2] {
        let mut fonts = self.fonts.borrow_mut();
        // Without any font, the text itself fails later on.
        let Ok(all) = fonts.choose(text, self.faces, assets) else {
            return [0.5; 2];
        };
        let own = fonts.for_char('0', &all, text);
        let zero = fonts.word(own, "0", text, false).width;
        [zero, fonts.metrics(all[0]).x_height]
    }
}

/// Fonts with pictures in colour.
const EMOJI_FONTS: [&str; 4] = [
    "Noto Color Emoji",
    "Apple Color Emoji",
    "Segoe UI Emoji",
    "Twemoji Mozilla",
];

/// Whether a character is usually a picture in colour: the property `Emoji_Presentation` of
/// Unicode.
pub(crate) fn is_emoji(c: char) -> bool {
    matches!(u32::from(c),
        0x231a..=0x231b | 0x23e9..=0x23ec | 0x23f0 | 0x23f3 | 0x25fd..=0x25fe
        | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267f | 0x2693 | 0x26a1 | 0x26aa..=0x26ab
        | 0x26bd..=0x26be | 0x26c4..=0x26c5 | 0x26ce | 0x26d4 | 0x26ea | 0x26f2..=0x26f3
        | 0x26f5 | 0x26fa | 0x26fd | 0x2705 | 0x270a..=0x270b | 0x2728 | 0x274c | 0x274e
        | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27b0 | 0x27bf | 0x2b1b..=0x2b1c
        | 0x2b50 | 0x2b55 | 0x1f004 | 0x1f0cf | 0x1f18e | 0x1f191..=0x1f19a
        | 0x1f1e6..=0x1f1ff | 0x1f201 | 0x1f21a | 0x1f22f | 0x1f232..=0x1f236
        | 0x1f238..=0x1f23a | 0x1f250..=0x1f251 | 0x1f300..=0x1f320 | 0x1f32d..=0x1f335
        | 0x1f337..=0x1f37c | 0x1f37e..=0x1f393 | 0x1f3a0..=0x1f3ca | 0x1f3cf..=0x1f3d3
        | 0x1f3e0..=0x1f3f0 | 0x1f3f4 | 0x1f3f8..=0x1f43e | 0x1f440 | 0x1f442..=0x1f4fc
        | 0x1f4ff..=0x1f53d | 0x1f54b..=0x1f54e | 0x1f550..=0x1f567 | 0x1f57a
        | 0x1f595..=0x1f596 | 0x1f5a4 | 0x1f5fb..=0x1f64f | 0x1f680..=0x1f6c5 | 0x1f6cc
        | 0x1f6d0..=0x1f6d2 | 0x1f6d5..=0x1f6d7 | 0x1f6dc..=0x1f6df | 0x1f6eb..=0x1f6ec
        | 0x1f6f4..=0x1f6fc | 0x1f7e0..=0x1f7eb | 0x1f7f0 | 0x1f90c..=0x1f93a
        | 0x1f93c..=0x1f945 | 0x1f947..=0x1f9ff | 0x1fa70..=0x1faff)
}

/// Whether a character shows, so that a font has to have it.
fn needs_glyph(c: char) -> bool {
    !c.is_control()
        && !c.is_whitespace()
        && !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
}

/// The start of an address, for messages.
pub(crate) fn short(address: &str) -> String {
    match address.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", &address[..end]),
        None => address.to_owned(),
    }
}
