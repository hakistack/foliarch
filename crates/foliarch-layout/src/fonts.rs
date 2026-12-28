//! Font discovery, matching, substitution and metrics.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::display::Glyph;
use crate::math_font::MathFont;
use foliarch_core::word::{FontClass, FontInfo};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Result};
use fontdb::{Database, ID, Source};
use harfrust::{Buffer, Feature, Font, ShapeOptions, ShapePlan, ShapePlanKey, ShaperFont, Tag};
use read_fonts::TableProvider;
use read_fonts::tables::os2::SelectionFlags;
use read_fonts::types::NameId;
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};

type Blob = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Families that replace a missing one, best first.
///
/// The choices follow LibreOffice's `VCL.xcu` (MPL-2.0), reduced to fonts
/// that are freely available. See `THIRD-PARTY-NOTICES.md`.
const SUBSTITUTES: &[(&str, &[&str])] = &[
    (
        "arial",
        &["liberationsans", "arimo", "nimbussans", "helvetica"],
    ),
    (
        "helvetica",
        &["liberationsans", "arial", "arimo", "nimbussans"],
    ),
    ("arialnarrow", &["liberationsansnarrow"]),
    (
        "timesnewroman",
        &["liberationserif", "tinos", "nimbusroman", "times"],
    ),
    (
        "times",
        &["liberationserif", "timesnewroman", "tinos", "nimbusroman"],
    ),
    (
        "couriernew",
        &["cousine", "liberationmono", "dejavusansmono", "courier"],
    ),
    (
        "courier",
        &["couriernew", "cousine", "liberationmono", "dejavusansmono"],
    ),
    (
        "consolas",
        &["inconsolata", "dejavusansmono", "liberationmono"],
    ),
    ("calibri", &["carlito"]),
    // By the widths of text in 265 PDF files that Word wrote.
    ("aptos", &["liberationsans", "arial", "arimo"]),
    ("aptosdisplay", &["carlito", "calibri"]),
    ("cambria", &["caladea"]),
    (
        "verdana",
        &["dejavusans", "bitstreamverasans", "liberationsans"],
    ),
    ("tahoma", &["dejavusans", "liberationsans"]),
    ("segoeui", &["opensans", "dejavusans", "liberationsans"]),
    ("georgia", &["gelasio", "dejavuserif", "liberationserif"]),
    // The same font in older programs.
    ("starsymbol", &["opensymbol", "dejavusans"]),
    ("symbol", &["opensymbol", "dejavusans"]),
    ("wingdings", &["opensymbol", "dejavusans"]),
];

/// Fonts with a table for formulas, best first. Cambria Math comes from
/// Office, so the others stand in for it. Text in Cambria Math outside of
/// formulas gets a substitute of Cambria instead.
const MATH_FONTS: &[&str] = &[
    "cambriamath",
    "stixtwomath",
    "xitsmath",
    "libertinusmath",
    "texgyretermesmath",
    "texgyrepagellamath",
    "newcomputermodernmath",
    "newcmmath",
    "latinmodernmath",
    "texgyrescholamath",
    "texgyrebonummath",
    "asanamath",
    "stixmath",
    "notosansmath",
    "freeserif",
    "texgyredejavumath",
    "dejavumathtexgyre",
    "dejavuserif",
    "dejavusans",
];

/// Suffixes that name a weight or a special-purpose variant of a family.
const WEIGHTS: &[&str] = &[
    "light",
    "semilight",
    "medium",
    "semibold",
    "demi",
    "bold",
    "black",
    "math",
    "display",
];

/// Parts of the names of East Asian families without serifs, as normalized.
/// Documents often do not declare these fonts, or only as fixed pitch.
const SANS_NAMES: &[&str] = &[
    "gothic",
    "ゴシック",
    "고딕",
    "gulim",
    "굴림",
    "dotum",
    "돋움",
    "meiryo",
    "メイリオ",
    "hei",
    "黑",
    "黒",
    "dengxian",
    "等线",
];

fn class_fonts(class: Option<FontClass>) -> &'static [&'static str] {
    match class {
        Some(FontClass::Sans) => &["liberationsans", "arial", "dejavusans", "notosans"],
        Some(FontClass::Mono) => &["liberationmono", "couriernew", "dejavusansmono"],
        Some(FontClass::Serif) | None => &[],
    }
}

/// Families with serifs and without for a character of Chinese, Japanese or
/// Korean text. The language decides the shapes of the ideographs.
pub(crate) fn east_asian_fonts(c: char, language: Option<&str>) -> [&'static [&'static str]; 2] {
    let language = match u32::from(c) {
        0x3040..=0x30FF | 0x31F0..=0x31FF => "ja",
        0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => "ko",
        0x2E80..=0xA4CF
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFFEF
        | 0x20000..=0x3FFFF => language.unwrap_or("ja"),
        _ => return [&[], &[]],
    };
    match language {
        "zh-TW" | "zh-Hant" | "zh-MO" => [
            &["notoserifcjktc", "pmingliu", "mingliu"],
            &["notosanscjktc", "microsoftjhenghei"],
        ],
        "zh-HK" => [
            &["notoserifcjkhk", "pmingliu", "mingliu"],
            &["notosanscjkhk", "microsoftjhenghei"],
        ],
        other if other.starts_with("zh") => [
            &["notoserifcjksc", "simsun", "songtisc"],
            &["notosanscjksc", "microsoftyahei", "pingfangsc"],
        ],
        other if other.starts_with("ko") => [
            &["notoserifcjkkr", "batang", "applemyungjo"],
            &["notosanscjkkr", "malgungothic", "applesdgothicneo"],
        ],
        _ => [
            &[
                "notoserifcjkjp",
                "msmincho",
                "yumincho",
                "hiraginominchopron",
            ],
            &["notosanscjkjp", "msgothic", "yugothic", "hiraginosans"],
        ],
    }
}

/// Families tried when no substitute is installed, and for missing glyphs.
const FALLBACKS: &[&str] = &[
    "liberationserif",
    "timesnewroman",
    "dejavusans",
    "liberationsans",
    "arial",
    "notosans",
    "opensymbol",
];

/// Families with the letter widths of another one, as normalized, best first.
pub(crate) fn same_widths(name: &str) -> &'static [&'static str] {
    match name {
        "arial" | "helvetica" | "helveticaneue" => &["liberationsans", "arimo", "nimbussans"],
        "timesnewroman" | "times" => &["liberationserif", "tinos", "nimbusroman"],
        "couriernew" | "courier" => &["liberationmono", "cousine"],
        "calibri" => &["carlito"],
        "cambria" => &["caladea"],
        "georgia" => &["gelasio"],
        "arialnarrow" => &["liberationsansnarrow"],
        _ => &[],
    }
}

/// Lowercase family name without spaces, the form LibreOffice compares.
pub(crate) fn normalize(family: &str) -> String {
    family
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Installed fonts, shared by every conversion of an engine.
pub struct FontLibrary {
    db: Database,
    families: HashMap<String, Vec<ID>>,
    /// Every face in a stable order, for glyph fallback.
    ordered: Vec<ID>,
    cache: Mutex<FaceCache>,
}

impl std::fmt::Debug for FontLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontLibrary")
            .field("faces", &self.ordered.len())
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct FaceCache {
    faces: HashMap<ID, Option<Arc<Face>>>,
    /// Font files by path; a collection holds several faces in one file.
    files: HashMap<PathBuf, Blob>,
    bytes: usize,
}

impl FaceCache {
    /// Loaded font data kept between conversions.
    const MAX_BYTES: usize = 256 << 20;
}

impl FontLibrary {
    /// Lists fonts without loading them: those the operating system knows if
    /// `system` is set, and those below `directories`.
    ///
    /// # Errors
    ///
    /// Fails if no font is found.
    pub fn new(system: bool, directories: &[impl AsRef<Path>]) -> Result<Self> {
        let mut db = Database::new();
        directories.iter().for_each(|dir| db.load_fonts_dir(dir));
        if system {
            db.load_system_fonts();
        }
        if db.is_empty() {
            return Err(Error::NoFont("no font file was found".into()));
        }

        let mut families: HashMap<String, Vec<ID>> = HashMap::new();
        let mut keys = Vec::new();
        for face in db.faces() {
            for (family, _) in &face.families {
                let ids = families.entry(normalize(family)).or_default();
                if !ids.contains(&face.id) {
                    ids.push(face.id);
                }
            }
            let family = face.families.first().map(|(f, _)| normalize(f));
            let family = family.unwrap_or_default();
            let rank = FALLBACKS.iter().position(|f| *f == family);
            // Directory order varies between machines; names do not.
            keys.push((
                rank.unwrap_or(usize::MAX),
                family,
                face.style != fontdb::Style::Normal,
                face.weight.0.abs_diff(400),
                face.post_script_name.clone(),
                face.id,
            ));
        }
        keys.sort_by(|a, b| (a.0, &a.1, a.2, a.3, &a.4).cmp(&(b.0, &b.1, b.2, b.3, &b.4)));
        Ok(Self {
            db,
            families,
            ordered: keys.into_iter().map(|key| key.5).collect(),
            cache: Mutex::default(),
        })
    }

    /// Faces of a family, whose name is normalized.
    pub(crate) fn family_ids(&self, name: &str) -> Option<&[ID]> {
        self.families.get(name).map(Vec::as_slice)
    }

    pub(crate) fn face_info(&self, id: ID) -> Option<&fontdb::FaceInfo> {
        self.db.face(id)
    }

    /// The face with a full name or PostScript name, which is normalized.
    pub(crate) fn face_named(&self, name: &str) -> Option<ID> {
        let by_script = |info: &&fontdb::FaceInfo| normalize(&info.post_script_name) == name;
        if let Some(info) = self.db.faces().find(by_script) {
            return Some(info.id);
        }
        // The full name starts with that of the family, so few files have to be read.
        let is_near = |info: &&fontdb::FaceInfo| {
            let mut families = info.families.iter();
            families.any(|(family, _)| name.starts_with(&normalize(family)))
        };
        let mut near = self.db.faces().filter(is_near);
        near.find(|info| {
            self.load(info.id)
                .is_some_and(|face| face.has_full_name(name))
        })
        .map(|info| info.id)
    }

    /// The face of a family closest to the requested style.
    fn find(&self, family: &str, bold: bool, italic: bool) -> Option<ID> {
        let weight = if bold { 700 } else { 400 };
        let distance = |id: &ID| {
            let face = self.db.face(*id)?;
            Some((
                face.stretch != fontdb::Stretch::Normal,
                (face.style != fontdb::Style::Normal) != italic,
                face.weight.0.abs_diff(weight),
            ))
        };
        let ids = self.families.get(family)?.iter();
        ids.filter_map(|id| Some((distance(id)?, *id)))
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, id)| id)
    }

    /// Loads a face, or returns `None` when its file is unreadable or damaged.
    fn load(&self, id: ID) -> Option<Arc<Face>> {
        let mut guard = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let cache = &mut *guard;
        if let Some(face) = cache.faces.get(&id) {
            return face.clone();
        }
        let info = self.db.face(id)?;
        let blob = match &info.source {
            Source::Binary(data) => Some(data.clone()),
            Source::File(path) => match cache.files.get(path) {
                Some(blob) => Some(blob.clone()),
                None => std::fs::read(path).ok().map(|data| {
                    if cache.bytes + data.len() > FaceCache::MAX_BYTES {
                        // Faces in use stay alive through their own handles.
                        *cache = FaceCache::default();
                    }
                    cache.bytes += data.len();
                    let blob: Blob = Arc::new(data);
                    cache.files.insert(path.clone(), blob.clone());
                    blob
                }),
            },
        };
        let face = blob
            .and_then(|blob| Face::new(blob, info.index))
            .map(Arc::new);
        cache.faces.insert(id, face.clone());
        face
    }
}

/// A loaded font face.
pub struct Face {
    pub(crate) font: Font,
    data: Blob,
    index: u32,
    /// Weight of a variable font that has another one than it is made for.
    weight: Option<f32>,
    /// Design units per em.
    pub units_per_em: f32,
    /// Height above the baseline as a fraction of the em.
    ascent: f32,
    /// Depth below the baseline, positive.
    descent: f32,
    /// External leading.
    leading: f32,
    /// Whether the font says that it covers an East Asian code page.
    east_asian: bool,
    /// Lines below and through text.
    pub(crate) underline: TextLine,
    pub(crate) strikeout: TextLine,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face")
            .field("index", &self.index)
            .field("weight", &self.weight)
            .field("units_per_em", &self.units_per_em)
            .finish_non_exhaustive()
    }
}

/// Position of a line that goes with text, as fractions of the em.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TextLine {
    /// Distance of its top below the baseline.
    pub top: f32,
    pub width: f32,
}

impl Face {
    /// Ascent, descent and external leading as fractions of the em.
    pub(crate) fn line(&self) -> (f32, f32, f32) {
        (self.ascent, self.descent, self.leading)
    }

    pub(crate) fn new(data: Blob, index: u32) -> Option<Self> {
        Self::from_font(Font::new(data.clone(), index)?, data, index, None)
    }

    /// The same font in the weight closest to this one, if it is a variable font.
    pub(crate) fn with_weight(&self, weight: f32) -> Option<Self> {
        let axis = self.font.axes().get_by_tag(Tag::new(b"wght"))?;
        // Damaged fonts can have a range without anything in it.
        let weight = weight.min(axis.max_value()).max(axis.min_value());
        let font = self.font.instance_builder();
        let font = font.variations([(axis.tag(), weight)]).build();
        Self::from_font(font, self.data.clone(), self.index, Some(weight))
    }

    fn from_font(font: Font, data: Blob, index: u32, weight: Option<f32>) -> Option<Self> {
        let units_per_em = f32::from(font.units_per_em().max(1));
        let (ascent, descent, leading) = line_metrics(&font);
        let [underline, strikeout] = text_lines(&font, [ascent, descent], units_per_em);
        Some(Self {
            data,
            index,
            weight,
            units_per_em,
            ascent: ascent / units_per_em,
            descent: descent / units_per_em,
            leading: leading / units_per_em,
            underline,
            strikeout,
            east_asian: font.tables().os2().is_ok_and(|os2| {
                let pages = os2.ul_code_page_range_1().unwrap_or_default();
                // Japanese, both Chinese ones and Korean Wansung.
                pages & (0b1111 << 17) != 0
            }),
            font,
        })
    }

    /// Whether every glyph can be copied into another file. Export formats
    /// need that, and would fail long after a substitute could be chosen.
    pub(crate) fn is_sound(&self) -> bool {
        // The range that the OpenType specification allows.
        let has_size = |font: &Font| {
            let head = font.tables().head();
            head.is_ok_and(|head| (16..=16384).contains(&head.units_per_em()))
        };
        let count = self.glyph_count();
        if count == 0 || !has_size(&self.font) || !self.has_short_name() {
            return false;
        }
        let glyphs: Vec<u16> = (0..count).collect();
        let glyphs = subsetter::GlyphRemapper::new_from_glyphs(&glyphs);
        let data = (*self.data).as_ref();
        let copy = subsetter::subset_with_variations(data, self.index, &[], &glyphs);
        // A copy of a font whose tables are out of order can lack some.
        copy.ok()
            .and_then(|copy| Font::new(copy, 0))
            .is_some_and(|copy| has_size(&copy))
    }

    /// Whether the PostScript names, which are in ASCII by the specification,
    /// can be cut off at any byte or need not be.
    fn has_short_name(&self) -> bool {
        const MAX_BYTES: usize = 100;
        let tables = self.font.tables();
        let Ok(name) = tables.name() else {
            return true;
        };
        let data = name.string_data();
        let records = name.name_record().iter();
        let mut names = records
            .filter(|record| record.name_id() == NameId::POSTSCRIPT_NAME)
            .filter_map(|record| record.string(data).ok())
            .map(|name| name.to_string());
        names.all(|name| name.is_ascii() || name.len() <= MAX_BYTES)
    }

    /// Number of glyphs. Damaged fonts can refer to others.
    pub fn glyph_count(&self) -> u16 {
        let maxp = self.font.tables().maxp();
        maxp.map_or(0, |maxp| maxp.num_glyphs())
    }

    /// The font file.
    pub fn data(&self) -> &Blob {
        &self.data
    }

    /// Position of the face in a font collection.
    pub fn index(&self) -> u32 {
        self.index
    }

    /// The weight that a variable font has to get, unless it is its usual one.
    pub fn weight(&self) -> Option<f32> {
        self.weight
    }

    pub(crate) fn has_glyph(&self, c: char) -> bool {
        self.font.charmap().map_unicode(c).is_some()
    }

    /// A character that has a glyph.
    pub fn character(&self, id: u32) -> Option<char> {
        let font = skrifa::FontRef::from_index((*self.data).as_ref(), self.index).ok()?;
        let mut all = font.charmap().mappings();
        let (code, _) = all.find(|(_, own)| own.to_u32() == id)?;
        char::from_u32(code)
    }

    /// The glyph of one character on its own.
    pub(crate) fn glyph(&self, c: char) -> Option<Glyph> {
        let id = self.font.charmap().map_unicode(c)?;
        let advance = self.font.tables().hmtx().ok()?.advance(id)?;
        Some(Glyph {
            id: id.into(),
            text: 0..c.len_utf8(),
            advance: f32::from(advance) / self.units_per_em,
            x_offset: 0.0,
            y_offset: 0.0,
        })
    }

    /// Draws the outline of a glyph in design units, with `y` upwards. Returns
    /// whether it has one.
    pub(crate) fn outline(&self, id: u32, pen: &mut impl OutlinePen) -> bool {
        let Ok(font) = skrifa::FontRef::from_index((*self.data).as_ref(), self.index) else {
            return false;
        };
        let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
        let glyph = font.outline_glyphs().get(skrifa::GlyphId::new(id));
        glyph.is_some_and(|glyph| glyph.draw(settings, pen).is_ok())
    }

    /// Ascent and total height in twips of text at `size` twips, as Writer
    /// computes them: external leading goes above the ascent. Like Word, it
    /// makes lines of East Asian fonts higher unless they follow a grid
    /// (`SwTextFormatter::CalcAscent`).
    pub(crate) fn line_height(&self, size: f32, leading: bool, grid: bool) -> (i32, i32) {
        let extra = match leading {
            true => (self.leading * size).round() as i32,
            false => 0,
        };
        let ascent = (self.ascent * size).round() as i32 + extra;
        let height = ((self.ascent + self.descent) * size).round() as i32 + extra;
        let extra = match self.east_asian && !grid {
            true => height * 127 / 100 - height,
            false => 0,
        };
        (ascent + extra, height + extra)
    }
}

/// Lines below and through text (`FontMetricData::ImplInitTextLineSize`).
fn text_lines(font: &Font, [ascent, descent]: [f32; 2], em: f32) -> [TextLine; 2] {
    let tables = font.tables();
    let post = tables.post();
    let post = post.map(|t| (t.underline_position(), t.underline_thickness()));
    let os2 = tables.os2();
    let os2 = os2.map(|t| (t.y_strikeout_position(), t.y_strikeout_size()));
    if let (Ok((under, under_width)), Ok((through, through_width))) = (post, os2)
        && under_width.to_i16() > 0
        && through_width > 0
    {
        let line = |top: i16, width: i16| TextLine {
            top: -f32::from(top) / em,
            width: f32::from(width) / em,
        };
        return [
            line(under.to_i16(), under_width.to_i16()),
            line(through, through_width),
        ];
    }
    let descent = descent.min(ascent / 3.0) / em;
    let width = descent / 4.0;
    let line = |middle: f32| TextLine {
        top: middle - width / 2.0,
        width,
    };
    [line(descent / 2.0), line(-ascent / em / 3.0)]
}

/// Chooses ascent, descent and line gap in font units.
///
/// Port of `FontMetricData::ImplCalcLineSpacing` in LibreOffice's
/// `vcl/source/font/fontmetric.cxx` (MPL-2.0): `hhea` first, `OS/2` Windows
/// metrics when `hhea` is empty, and `OS/2` typographic metrics when the font
/// asks for them.
fn line_metrics(font: &Font) -> (f32, f32, f32) {
    let tables = font.tables();
    let mut metrics = (0.0, 0.0, 0.0);
    if let Ok(hhea) = tables.hhea() {
        let (ascent, descent) = (hhea.ascender().to_i16(), hhea.descender().to_i16());
        if ascent >= 0 && descent <= 0 {
            let gap = hhea.line_gap().to_i16();
            metrics = (f32::from(ascent), -f32::from(descent), f32::from(gap));
        }
    }
    if let Ok(os2) = tables.os2() {
        if metrics.0 == 0.0 && metrics.1 == 0.0 {
            let ascent = f32::from(os2.us_win_ascent());
            metrics = (ascent, f32::from(os2.us_win_descent()), 0.0);
        }
        let (ascent, descent) = (os2.s_typo_ascender(), os2.s_typo_descender());
        let use_typo = os2
            .fs_selection()
            .contains(SelectionFlags::USE_TYPO_METRICS);
        if use_typo && ascent >= 0 && descent <= 0 {
            let gap = f32::from(os2.s_typo_line_gap());
            metrics = (f32::from(ascent), -f32::from(descent), gap);
        }
    }
    (metrics.0, metrics.1, metrics.2.max(0.0))
}

/// Handle to a font of a [`FontSet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontId(usize);

/// A face as one document uses it.
#[derive(Clone, Debug)]
pub struct DocumentFont {
    /// The face.
    pub face: Arc<Face>,
    /// Thicken the outlines, because the family has no bold face.
    pub synthetic_bold: bool,
    /// Slant the outlines, because the family has no italic face.
    pub synthetic_italic: bool,
}

impl DocumentFont {
    /// Slope of upright text that stands in for italics, as in LibreOffice.
    pub const ITALIC_SLOPE: f32 = 1.0 / 3.0;
    /// Stroke that stands in for bold text, as a fraction of the font size.
    pub const BOLD_STROKE: f32 = 1.0 / 25.0;

    /// Height of the middle of an East Asian character above the baseline, as a
    /// fraction of the font size.
    pub const EM_MIDDLE: f32 = 0.38;
}

/// A family, whether it is bold and italic, and what its substitute must be
/// able to draw.
type Request = (String, bool, bool, Option<(char, Option<String>)>);

/// What a document says about its fonts, and those that were found for it.
#[derive(Default)]
pub(crate) struct OwnFonts {
    declared: HashMap<String, FontInfo>,
    /// Fonts inside the document, by family, position there and whether they
    /// are made bold and italic.
    embedded: HashMap<(String, usize, bool, bool), FontId>,
    requests: HashMap<Request, FontId>,
    /// Fonts for formulas by the requested family.
    math: HashMap<String, MathFont>,
}

impl OwnFonts {
    pub fn new(declared: HashMap<String, FontInfo>) -> Self {
        Self {
            declared,
            ..Self::default()
        }
    }
}

/// The fonts one document uses.
pub struct FontSet<'l> {
    library: &'l FontLibrary,
    fonts: Vec<DocumentFont>,
    ids: HashMap<(ID, bool, bool), FontId>,
    /// Weights of variable fonts.
    pub(crate) weights: HashMap<(FontId, u16), FontId>,
    fallbacks: HashMap<(char, bool, bool), Option<FontId>>,
    /// What only holds for the document that is laid out.
    own: OwnFonts,
    /// What shaping prepares for a font, script, language and features, which
    /// takes longer than shaping a word.
    plans: RefCell<HashMap<FontId, Vec<ShapePlan>>>,
}

impl std::fmt::Debug for FontSet<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontSet")
            .field("fonts", &self.fonts)
            .finish_non_exhaustive()
    }
}

impl<'l> FontSet<'l> {
    /// No fonts yet, and what a document says about those that it names.
    pub fn new(library: &'l FontLibrary, declared: HashMap<String, FontInfo>) -> Self {
        Self {
            library,
            fonts: Vec::new(),
            ids: HashMap::new(),
            weights: HashMap::new(),
            fallbacks: HashMap::new(),
            own: OwnFonts::new(declared),
            plans: RefCell::default(),
        }
    }

    /// The same fonts under the same handles, for a document that says this about its own.
    pub(crate) fn shared_with(&self, declared: HashMap<String, FontInfo>) -> Self {
        Self {
            library: self.library,
            fonts: self.fonts.clone(),
            ids: self.ids.clone(),
            weights: self.weights.clone(),
            fallbacks: self.fallbacks.clone(),
            own: OwnFonts::new(declared),
            plans: RefCell::default(),
        }
    }

    /// Goes on with another document, and returns what held for the last one.
    pub(crate) fn exchange(&mut self, own: OwnFonts) -> OwnFonts {
        std::mem::replace(&mut self.own, own)
    }

    /// The font behind a handle.
    pub fn get(&self, id: FontId) -> &DocumentFont {
        &self.fonts[id.0]
    }

    /// Shapes text whose direction is set. The features apply to all of it.
    pub(crate) fn shape(&self, id: FontId, buffer: &mut Buffer, features: &[Feature]) {
        let font = &self.get(id).face.font;
        let (script, direction) = (buffer.script(), buffer.direction());
        let mut plans = self.plans.borrow_mut();
        let plans = plans.entry(id).or_default();
        let key = ShapePlanKey::new(font, script, direction)
            .language(buffer.language())
            .features(features);
        let index = plans.iter().position(|plan| key.matches(plan));
        let index = index.unwrap_or_else(|| {
            let language = buffer.language();
            plans.push(ShapePlan::new(font, direction, script, language, features));
            plans.len() - 1
        });
        let options = ShapeOptions::new().features(features);
        let options = options.plan(Some(&plans[index]));
        // Only an unset direction or a foreign plan can fail here.
        let shaped = harfrust::shape(&ShaperFont::new(font), buffer, options);
        debug_assert!(shaped.is_ok());
    }

    /// Fonts in the order of their first use.
    pub fn iter(&self) -> impl Iterator<Item = (FontId, &DocumentFont)> {
        let ids = (0..).map(FontId);
        ids.zip(&self.fonts)
    }

    pub(crate) fn library(&self) -> &'l FontLibrary {
        self.library
    }

    pub(crate) fn push(&mut self, font: DocumentFont) -> FontId {
        self.fonts.push(font);
        FontId(self.fonts.len() - 1)
    }

    pub(crate) fn add(&mut self, id: ID, bold: bool, italic: bool) -> Option<FontId> {
        let info = self.library.db.face(id)?;
        let synthetic_bold = bold && info.weight.0 < 600;
        let synthetic_italic = italic && info.style == fontdb::Style::Normal;
        let key = (id, synthetic_bold, synthetic_italic);
        if let Some(font) = self.ids.get(&key) {
            return Some(*font);
        }
        let font = FontId(self.fonts.len());
        self.fonts.push(DocumentFont {
            face: self.library.load(id)?,
            synthetic_bold,
            synthetic_italic,
        });
        self.ids.insert(key, font);
        Some(font)
    }

    /// The closest font of a family inside the document.
    fn embedded(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        diagnostics: &mut Diagnostics,
    ) -> Option<FontId> {
        let files = &self.own.declared.get(family)?.embedded;
        let mut order: Vec<_> = (0..files.len()).collect();
        order.sort_by_key(|i| (files[*i].italic != italic, files[*i].bold != bold));
        for index in order {
            let file = &files[index];
            let synthetic_bold = bold && !file.bold;
            let synthetic_italic = italic && !file.italic;
            let key = (family.to_owned(), index, synthetic_bold, synthetic_italic);
            if let Some(font) = self.own.embedded.get(&key) {
                return Some(*font);
            }
            let face = Face::new(Arc::new(file.data.clone()), 0);
            let Some(face) = face.filter(Face::is_sound) else {
                diagnostics.report(
                    DiagnosticKind::Malformed,
                    "font.embedded",
                    format!(
                        "a font file of {family} inside the document is damaged and was not used"
                    ),
                );
                continue;
            };
            let font = FontId(self.fonts.len());
            self.fonts.push(DocumentFont {
                face: Arc::new(face),
                synthetic_bold,
                synthetic_italic,
            });
            self.own.embedded.insert(key, font);
            return Some(font);
        }
        None
    }

    /// Ascent and descent of a line in one of Word's symbol fonts, as
    /// fractions of the em, if another font has to draw its characters. The
    /// fonts are not free, but their substitutes have other heights. The values
    /// are those in PDF files that Word wrote.
    pub(crate) fn symbol_line(&self, family: &str) -> Option<[f32; 2]> {
        let name = normalize(family);
        let line = match name.as_str() {
            "symbol" => [1.005, 0.216],
            "wingdings" => [0.899, 0.205],
            _ => return None,
        };
        (!self.library.families.contains_key(&name)).then_some(line)
    }

    /// Finds the font for a requested family, reporting a substitution. A
    /// substitute has a glyph for `sample`, a character with its language,
    /// when an installed font does. Several families are divided by semicolons.
    ///
    /// # Errors
    ///
    /// Fails if there is no font that can stand in for the family.
    pub fn select(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        sample: Option<(char, Option<&str>)>,
        diagnostics: &mut Diagnostics,
    ) -> Result<FontId> {
        let needed = sample.map(|(c, language)| (c, language.map(str::to_owned)));
        let key = (family.to_owned(), bold, italic, needed);
        if let Some(font) = self.own.requests.get(&key) {
            return Ok(*font);
        }
        if !self.library.families.contains_key(&normalize(family))
            && let Some(font) = self.embedded(family, bold, italic, diagnostics)
        {
            self.own.requests.insert(key, font);
            return Ok(font);
        }
        let library = self.library;
        let info = self.own.declared.get(family).cloned().unwrap_or_default();
        // Some producers write a list of families.
        let names = family.split(';').chain(info.alternative.as_deref());
        let names: Vec<_> = names.map(normalize).collect();
        let similar = |name: &str| {
            let row = SUBSTITUTES.iter().find(|(own, _)| *own == name);
            row.map_or(&[][..], |(_, names)| names).iter().copied()
        };
        // "Calibri Light" is closer to a substitute of Calibri than to any
        // other font.
        let base = |name: &String| {
            let suffixes = WEIGHTS.iter().filter_map(|w| name.strip_suffix(w));
            suffixes.map(str::to_owned).next()
        };
        let bases: Vec<_> = names.iter().filter_map(base).collect();
        let mut east_asian =
            sample.map_or_else(Default::default, |(c, lang)| east_asian_fonts(c, lang));
        let sans = |name: &String| SANS_NAMES.iter().any(|part| name.contains(part));
        let sans = names.iter().any(sans).then_some(FontClass::Sans);
        if sans.or(info.class) == Some(FontClass::Sans) {
            east_asian.reverse();
        }
        // LibreOffice takes Comic Sans MS for handwriting.
        let named_sans = |name: &String| {
            name.starts_with("arial") || name.contains("sans") && !name.starts_with("comicsans")
        };
        let named = names.iter().any(named_sans).then_some(FontClass::Sans);
        let named_mono = |name: &String| {
            name.contains("typewriter") || name.contains("console") || name.ends_with("mono")
        };
        let mono = names.iter().any(named_mono).then_some(FontClass::Mono);
        let find = |name: &str| library.find(name, bold, italic);
        let own = names.iter().filter_map(|name| find(name));
        let by_name = names
            .iter()
            .chain(&bases)
            .flat_map(|name| std::iter::once(name.as_str()).chain(similar(name)))
            .chain(east_asian.into_iter().flatten().copied())
            .chain(
                class_fonts(mono.or(info.class).or(sans).or(named))
                    .iter()
                    .copied(),
            )
            .chain(FALLBACKS.iter().copied())
            .filter_map(find);
        let all: Vec<_> = by_name.chain(library.ordered.iter().copied()).collect();
        let covers = |id: &ID| match sample {
            Some((c, _)) => library.load(*id).is_some_and(|face| face.has_glyph(c)),
            None => true,
        };
        let mut candidates = own
            .chain(all.iter().copied().filter(covers))
            .chain(all.iter().copied());
        let (id, font) = candidates
            .find_map(|id| Some((id, self.add(id, bold, italic)?)))
            .ok_or_else(|| Error::NoFont("no installed font can be read".into()))?;

        let info = library.db.face(id);
        let families = info.map_or(&[][..], |info| &info.families);
        if !families.iter().any(|(name, _)| names[0] == normalize(name)) {
            let used = families.first().map_or("an unnamed font", |(name, _)| name);
            diagnostics.report(
                DiagnosticKind::FontSubstitution,
                "font.substitution",
                format!("{family} is not installed; {used} was used"),
            );
        }
        self.own.requests.insert(key, font);
        Ok(font)
    }

    /// Finds a font for formulas, which is the requested one if it has the
    /// table for them. Without any, letters and signs come from the font that
    /// ordinary text would use.
    pub(crate) fn math(&mut self, family: &str, diagnostics: &mut Diagnostics) -> Result<MathFont> {
        if let Some(font) = self.own.math.get(family) {
            return Ok(font.clone());
        }
        let font = self.find_math(family, diagnostics)?;
        self.own.math.insert(family.to_owned(), font.clone());
        Ok(font)
    }

    fn find_math(&mut self, family: &str, diagnostics: &mut Diagnostics) -> Result<MathFont> {
        let library = self.library;
        let own = normalize(family);
        // Any other font for formulas says so in its name.
        let mut named: Vec<_> = library.families.keys().map(String::as_str).collect();
        named.retain(|name| name.contains("math"));
        named.sort_unstable();
        let names = std::iter::once(own.as_str())
            .chain(MATH_FONTS.iter().copied())
            .chain(named);
        let found = names
            .filter_map(|name| Some((name, library.find(name, false, false)?)))
            .find(|(_, id)| library.load(*id).is_some_and(|face| face.has_math()));
        if let Some((name, id)) = found
            && let Some(font) = self.add(id, false, false)
        {
            let families = library.db.face(id).map_or(&[][..], |info| &info.families);
            let used = families.first().map_or(name, |(name, _)| name);
            if name != own {
                diagnostics.report(
                    DiagnosticKind::FontSubstitution,
                    "font.substitution",
                    format!("{family} is not available for formulas; {used} was used"),
                );
            }
            return Ok(MathFont::new(
                font,
                self.get(font).face.clone(),
                used.into(),
            ));
        }
        diagnostics.report(
            DiagnosticKind::Approximated,
            "font.math",
            "no installed font is made for formulas; brackets, roots and large operators are enlarged characters of a text font",
        );
        let font = self.select(family, false, false, None, diagnostics)?;
        Ok(MathFont::new(
            font,
            self.get(font).face.clone(),
            family.into(),
        ))
    }

    /// Finds an installed font with a glyph for `c`.
    pub fn fallback(&mut self, c: char, bold: bool, italic: bool) -> Option<FontId> {
        if let Some(font) = self.fallbacks.get(&(c, bold, italic)) {
            return *font;
        }
        let library = self.library;
        let east_asian = east_asian_fonts(c, None).into_iter().flatten();
        let id = east_asian
            .filter_map(|name| library.find(name, bold, italic))
            .chain(library.ordered.iter().copied())
            .find(|id| library.load(*id).is_some_and(|face| face.has_glyph(c)));
        // Prefer the styled face of the same family when it has the glyph too.
        let styled = id
            .and_then(|id| library.db.face(id))
            .and_then(|info| info.families.first())
            .and_then(|(family, _)| library.find(&normalize(family), bold, italic))
            .filter(|id| library.load(*id).is_some_and(|face| face.has_glyph(c)));
        let font = styled.or(id).and_then(|id| self.add(id, bold, italic));
        self.fallbacks.insert((c, bold, italic), font);
        font
    }
}
