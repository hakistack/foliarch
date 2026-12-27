//! Fonts and glyphs for layouts with rules of their own for lines, such as that of HTML.

use std::ops::Range;
use std::sync::Arc;

use fontdb::ID;
use harfrust::{Buffer, Direction, Feature, Language, Tag};
use read_fonts::TableProvider;
use skrifa::MetadataProvider;
use skrifa::string::StringId;

use crate::display::Glyph;
use crate::fonts::{DocumentFont, Face, FontId, FontSet, normalize};

/// Measures of a font as fractions of its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    /// Height above the baseline.
    pub ascent: f32,
    /// Depth below the baseline, positive.
    pub descent: f32,
    /// Space that the font asks for between lines.
    pub gap: f32,
    /// Height of letters such as x.
    pub x_height: f32,
    /// Distance of the top of an underline below the baseline, and its width.
    pub underline: [f32; 2],
    /// The same for a line through text.
    pub strikeout: [f32; 2],
}

/// How text is shaped.
#[derive(Clone, Copy, Debug, Default)]
pub struct ShapeStyle<'a> {
    /// Whether it runs from right to left.
    pub rtl: bool,
    /// Tag of its language.
    pub language: Option<&'a str>,
    /// Features of the font with their values.
    pub features: &'a [([u8; 4], u32)],
}

/// How far a weight is from the wanted one, by the rules of CSS: what is lighter than
/// normal prefers lighter faces, and what is bolder prefers bolder ones.
fn weight_distance(wanted: u16, own: u16) -> (bool, u16) {
    let is_preferred = match wanted {
        400..=500 => own >= wanted && own <= 500,
        0..400 => own <= wanted,
        _ => own >= wanted,
    };
    // Between 400 and 500, lighter faces come before bolder ones.
    let distance = own.abs_diff(wanted);
    let distance = match wanted {
        400..=500 if own > 500 => distance + 1000,
        _ => distance,
    };
    (!is_preferred, distance)
}

impl FontSet<'_> {
    /// The face of an installed family that is closest to a weight. A free family with the
    /// same widths stands in for one that is not installed; the second value says so.
    pub fn family(&mut self, name: &str, weight: u16, italic: bool) -> Option<(FontId, bool)> {
        let library = self.library();
        let name = normalize(name);
        let known = library.family_ids(&name);
        let (ids, is_own) = match known {
            Some(ids) => (ids, true),
            None => {
                let mut others = crate::fonts::same_widths(&name).iter();
                (others.find_map(|name| library.family_ids(name))?, false)
            }
        };
        let distance = |id: &ID| {
            let face = library.face_info(*id)?;
            Some((
                face.stretch != fontdb::Stretch::Normal,
                (face.style != fontdb::Style::Normal) != italic,
                weight_distance(weight, face.weight.0),
            ))
        };
        let nearest = ids.iter().filter_map(|id| Some((distance(id)?, *id)));
        let (_, id) = nearest.min_by_key(|(distance, _)| *distance)?;
        let id = self.add(id, weight >= 600, italic)?;
        Some((self.weighted(id, weight), is_own))
    }

    /// The font in another weight if it is a variable one, and otherwise as it is.
    pub fn weighted(&mut self, id: FontId, weight: u16) -> FontId {
        if let Some(known) = self.weights.get(&(id, weight)) {
            return *known;
        }
        let own = self.get(id).clone();
        let other = own.face.with_weight(weight.into()).map(|face| {
            self.push(DocumentFont {
                face: Arc::new(face),
                synthetic_bold: false,
                ..own
            })
        });
        let other = other.unwrap_or(id);
        self.weights.insert((id, weight), other);
        other
    }

    /// An installed face with this full name or PostScript name.
    pub fn face_named(&mut self, name: &str) -> Option<FontId> {
        let id = self.library().face_named(&normalize(name))?;
        self.add(id, false, false)
    }

    /// Adds a font file that a document brings, or returns none if it is damaged.
    pub fn add_file(&mut self, data: Vec<u8>) -> Option<FontId> {
        let face = Face::new(Arc::new(data), 0).filter(Face::is_sound)?;
        Some(self.push(DocumentFont {
            face: Arc::new(face),
            synthetic_bold: false,
            synthetic_italic: false,
        }))
    }

    /// The same face, thickened or slanted.
    pub fn synthesized(&mut self, id: FontId, bold: bool, italic: bool) -> FontId {
        let font = self.get(id).clone();
        if font.synthetic_bold == bold && font.synthetic_italic == italic {
            return id;
        }
        self.push(DocumentFont {
            synthetic_bold: bold,
            synthetic_italic: italic,
            ..font
        })
    }

    /// Name of the family of a font.
    pub fn name(&self, id: FontId) -> String {
        let name = self.get(id).face.string(StringId::FAMILY_NAME).next();
        name.unwrap_or_else(|| "an unnamed font".to_owned())
    }

    /// An installed font for a character of Chinese, Japanese or Korean text.
    pub fn east_asian(
        &mut self,
        c: char,
        language: Option<&str>,
        has_serifs: bool,
        weight: u16,
        italic: bool,
    ) -> Option<FontId> {
        let [with, without] = crate::fonts::east_asian_fonts(c, language);
        let names = if has_serifs { with } else { without };
        let found = names
            .iter()
            .find_map(|name| self.family(name, weight, italic));
        found.map(|(id, _)| id).filter(|id| self.covers(*id, c))
    }

    /// Whether a font has a glyph for a character.
    pub fn covers(&self, id: FontId, c: char) -> bool {
        self.get(id).face.has_glyph(c)
    }

    /// Measures of a font.
    pub fn metrics(&self, id: FontId) -> FontMetrics {
        self.get(id).face.metrics()
    }

    /// Shapes a part of a text that has one font, one direction and one script. The glyphs
    /// are in visual order, and their texts are ranges of the whole text.
    pub fn shape_part(
        &self,
        id: FontId,
        text: &str,
        range: Range<usize>,
        style: &ShapeStyle,
    ) -> Vec<Glyph> {
        let part = &text[range.clone()];
        let mut buffer = Buffer::new();
        buffer.push_str(part);
        buffer.set_direction(match style.rtl {
            true => Direction::RightToLeft,
            false => Direction::LeftToRight,
        });
        buffer.set_language(style.language.and_then(Language::new));
        buffer.guess_segment_properties();
        let features = style.features.iter();
        let features: Vec<_> = features
            .map(|(tag, value)| Feature::new(Tag::new(tag), *value, ..))
            .collect();
        self.shape(id, &mut buffer, &features);

        let em = self.get(id).face.units_per_em;
        let infos = buffer.glyph_infos();
        let positions = buffer.glyph_positions();
        let count = infos.len();
        let mut glyphs = Vec::with_capacity(count);
        // Where the text of the next cluster in reading order starts.
        let mut ends = vec![part.len(); count];
        let order: Box<dyn Iterator<Item = usize>> = match style.rtl {
            true => Box::new(0..count),
            false => Box::new((0..count).rev()),
        };
        let (mut cluster, mut end) = (None, part.len());
        for index in order {
            let own = infos[index].cluster as usize;
            if let Some(before) = cluster
                && before != own
            {
                end = before;
            }
            cluster = Some(own);
            ends[index] = end;
        }
        for ((info, position), end) in infos.iter().zip(positions).zip(ends) {
            glyphs.push(Glyph {
                id: info.glyph_id,
                text: range.start + info.cluster as usize..range.start + end,
                advance: position.x_advance as f32 / em,
                x_offset: position.x_offset as f32 / em,
                y_offset: position.y_offset as f32 / em,
            });
        }
        glyphs
    }
}

impl Face {
    fn metrics(&self) -> FontMetrics {
        let (ascent, descent, gap) = self.line();
        let os2 = self.font.tables().os2();
        let x_height = os2.ok().and_then(|table| table.sx_height());
        let x_height = x_height.map(|height| f32::from(height) / self.units_per_em);
        let line = |line: crate::fonts::TextLine| [line.top, line.width];
        FontMetrics {
            ascent,
            descent,
            gap,
            // As browsers do if the font does not say it.
            x_height: x_height.filter(|height| *height > 0.0).unwrap_or(0.5),
            underline: line(self.underline),
            strikeout: line(self.strikeout),
        }
    }

    /// Whether the full name is this one, as normalized.
    pub(crate) fn has_full_name(&self, name: &str) -> bool {
        self.string(StringId::FULL_NAME)
            .any(|own| normalize(&own) == name)
    }

    /// A text that the font says about itself, in all languages.
    fn string(&self, id: StringId) -> impl Iterator<Item = String> {
        let font = skrifa::FontRef::from_index((**self.data()).as_ref(), self.index()).ok();
        let all = font.map(|font| font.localized_strings(id).map(|own| own.to_string()));
        all.into_iter().flatten()
    }
}
