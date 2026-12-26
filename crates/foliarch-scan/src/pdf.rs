//! PDF files.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::scan::{PagePicture, Scan, ScanPage, TextLine, TextWord};
use foliarch_core::word::Metadata;
use foliarch_core::{Error, Limits, Result, Twips};
use foliarch_image::Raster;
use foliarch_ocr::{Reader, arrange};
use hayro::hayro_interpret::font::Glyph;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache,
    InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt, interpret_page,
};
use hayro::hayro_syntax::object::Dict;
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::kurbo::{Affine, BezPath, Rect, Vec2};
use hayro::{RenderCache, RenderSettings, render};

use crate::{read_pages, too_many_pages};

/// Dots per point of a page that is read, for 150 to 300 dots per inch.
const DENSITY: std::ops::RangeInclusive<f32> = 150.0 / 72.0..=300.0 / 72.0;
/// The same without a picture on it.
const USUAL_DENSITY: f32 = 200.0 / 72.0;
/// Fewer letters than this on a picture as big as half a page are a stamp or a
/// number of the page. The text is in the picture.
const STAMP: usize = 200;
/// Fewer letters than this are never the text of a page with anything else.
const FEW: usize = 10;
/// So many paths on a page without letters may be drawn letters.
const DRAWN: usize = 50;
/// Units of a font in one em.
const EM: f64 = 1000.0;
/// Gap between letters that separates words, in font sizes.
const WORD_GAP: f64 = 0.17;
/// Gap that separates parts of a line, such as cells.
const CELL_GAP: f64 = 1.2;

/// Reads a PDF file. The text of a page comes from the file if it is there.
/// Otherwise the picture of the page is read.
pub fn import_pdf(bytes: &[u8], reader: Option<&Reader>, limits: &Limits) -> Result<Scan> {
    let file: Arc<[u8]> = bytes.into();
    let pdf = open(file.clone())?;
    let pages = pdf.pages();
    if pages.len() > limits.max_pages {
        return Err(too_many_pages(limits));
    }
    let settings = InterpreterSettings::default();
    let catalog: Dict = pdf.xref().get(pdf.xref().root_id()).unwrap_or_default();
    let is_protected = bytes.windows(8).any(|name| name == b"/Encrypt");
    let mut scan = Scan {
        metadata: metadata(&pdf),
        has_extras: is_protected
            || catalog.contains_key("Outlines")
            || catalog.contains_key("AcroForm"),
        ..Scan::default()
    };
    let mut densities = Vec::new();
    let mut waiting = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let content = content(page, &settings);
        let has_text = content.is_text(page);
        if !has_text {
            waiting.push(index);
        }
        densities.push(content.density);
        scan.has_extras |= page.raw().contains_key("Annots");
        let (width, height) = page.render_dimensions();
        scan.pages.push(ScanPage {
            size: [width, height].map(|v| Twips((v * 20.0).round() as i32)),
            picture: PagePicture::Pdf {
                file: file.clone(),
                index,
                has_text,
            },
            lines: content.lines(),
            is_unread: !has_text && reader.is_none(),
        });
    }
    if let Some(reader) = reader {
        let cache = RenderCache::new();
        read_pages(&mut scan, &waiting, reader, limits, |_, index| {
            let page = &pages[index];
            let density = densities[index];
            let density = density.map_or(USUAL_DENSITY, |density| {
                density.clamp(*DENSITY.start(), *DENSITY.end())
            });
            let picture = picture(page, density, &cache, &settings, limits)?;
            let twips = page.render_dimensions().0 * 20.0 / picture.width as f32;
            Ok((picture, twips))
        })?;
    }
    Ok(scan)
}

fn open(file: Arc<[u8]>) -> Result<Pdf> {
    Pdf::new(Arc::new(file)).map_err(|error| match error {
        LoadPdfError::Decryption(DecryptionError::PasswordProtected) => Error::Encrypted,
        LoadPdfError::Decryption(_) => Error::invalid("pdf", "its encryption is damaged"),
        LoadPdfError::Invalid => Error::invalid("pdf", "it is damaged"),
    })
}

/// Draws a page of a PDF file, counted from 0, and returns a PNG file. A page that
/// would have more pixels than the limit gets fewer dots per inch.
pub fn draw_page(
    bytes: &[u8],
    page: usize,
    dots_per_inch: f32,
    limits: &Limits,
) -> Result<Vec<u8>> {
    if !(dots_per_inch.is_finite() && dots_per_inch > 0.0) {
        return Err(Error::invalid(
            "pdf page",
            "it cannot have such a resolution",
        ));
    }
    let pdf = open(bytes.into())?;
    let pages = pdf.pages();
    let Some(page) = pages.get(page) else {
        let count = pages.len();
        return Err(Error::invalid(
            "pdf page",
            format!("there is no page {}, only {count}", page.saturating_add(1)),
        ));
    };
    let settings = InterpreterSettings::default();
    let cache = RenderCache::new();
    let picture = picture(page, dots_per_inch / 72.0, &cache, &settings, limits)?;
    picture
        .to_png()
        .map_err(|message| Error::invalid("pdf page", message))
}

/// Draws a page with this many dots per point.
fn picture<'a>(
    page: &'a Page<'a>,
    density: f32,
    cache: &RenderCache<'a>,
    settings: &InterpreterSettings,
    limits: &Limits,
) -> Result<Raster> {
    let (width, height) = page.render_dimensions();
    // A picture that fits exactly stays sharp.
    let most = (limits.max_image_pixels as f32 / (width * height).max(1.0)).sqrt();
    let longest = f32::from(u16::MAX) / width.max(height).max(1.0);
    let scale = density.min(most).min(longest);
    let size = [width, height].map(|v| (v * scale).round().clamp(1.0, 65535.0) as u16);
    let settings_of_page = RenderSettings {
        x_scale: f32::from(size[0]) / width,
        y_scale: f32::from(size[1]) / height,
        width: Some(size[0]),
        height: Some(size[1]),
        bg_color: WHITE,
    };
    let pixels = render(page, cache, settings, &settings_of_page);
    let [width, height] = size.map(u32::from);
    let mut out = Raster::new(width, height, [255; 4], limits.max_image_pixels)
        .map_err(|message| Error::invalid("pdf page", message))?;
    let colors = pixels.data_as_u8_slice().as_chunks::<4>().0;
    out.pixels.copy_from_slice(colors);
    Ok(out)
}

/// What is on a page.
#[derive(Default)]
struct Content {
    letters: Vec<Letter>,
    /// Letters whose meaning the file does not tell.
    unknown: usize,
    /// Whether some letters are there only to be found, as after a reader.
    is_hidden: bool,
    /// Area of all pictures in square points.
    pictures: f64,
    paths: usize,
    /// Pixels per point of the densest picture.
    density: Option<f32>,
}

/// A letter on a page, in points from the top left corner.
struct Letter {
    text: String,
    /// Start of the baseline.
    at: Vec2,
    /// Direction of reading.
    along: Vec2,
    size: f64,
    width: f64,
}

fn content(page: &Page, settings: &InterpreterSettings) -> Content {
    let (width, height) = page.render_dimensions();
    let area = Rect::new(0.0, 0.0, width.into(), height.into());
    let cache = InterpreterCache::new();
    let transform = page.initial_transform(true).to_kurbo();
    let mut context = Context::new(transform, area, &cache, page.xref(), settings.clone());
    let mut content = Content::default();
    interpret_page(page, &mut context, &mut content);
    content
}

impl Content {
    /// Whether the letters are the text of the page.
    fn is_text(&self, page: &Page) -> bool {
        let (width, height) = page.render_dimensions();
        let known = self.letters.iter().filter(|l| !l.text.trim().is_empty());
        let known = known.count();
        if known + self.unknown == 0 {
            return self.pictures == 0.0 && self.paths < DRAWN;
        }
        let is_covered = self.pictures > f64::from(width * height) / 2.0;
        let least = match (is_covered, self.is_hidden) {
            (true, false) => STAMP,
            _ if self.pictures == 0.0 => 1,
            _ => FEW,
        };
        known >= least && self.unknown * 4 <= known
    }

    /// Joins the letters to words and lines, in the order of reading.
    fn lines(self) -> Vec<TextLine> {
        let mut lines: Vec<Line> = Vec::new();
        let mut is_apart = false;
        for letter in self.letters {
            if letter.text.trim().is_empty() {
                is_apart = true;
                continue;
            }
            match lines.last_mut() {
                Some(line) if line.takes(&letter) => line.add(letter, is_apart),
                _ => lines.push(Line::new(letter)),
            }
            is_apart = false;
        }
        // Bold letters can be the same ones twice.
        let mut places: HashMap<String, Vec<Vec2>> = HashMap::new();
        lines.retain(|line| {
            let known = places.entry(line.text()).or_default();
            let near = |at: &Vec2| (*at - line.at).hypot() < 0.2 * line.size;
            let is_new = !known.iter().any(near);
            known.push(line.at);
            is_new
        });
        let mut lines: Vec<_> = lines.into_iter().map(Line::finish).collect();
        arrange(&mut lines);
        lines.iter_mut().for_each(turn_leftward);
        lines
    }
}

/// Puts the letters of Hebrew and Arabic lines, which a page lists from left to
/// right, in the order of reading.
fn turn_leftward(line: &mut TextLine) {
    let is_leftward = |c: char| matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}');
    let letters = line.words.iter().flat_map(|word| word.text.chars());
    let (leftward, others): (Vec<_>, Vec<_>) = letters
        .filter(|c| c.is_alphabetic())
        .partition(|c| is_leftward(*c));
    for word in &mut line.words {
        if word.text.contains(is_leftward) {
            word.text = word.text.chars().rev().collect();
        }
    }
    if leftward.len() > others.len() {
        line.words.reverse();
    }
}

/// Letters on one baseline, in points.
struct Line {
    at: Vec2,
    along: Vec2,
    size: f64,
    /// Words with their start and end on the line.
    words: Vec<(String, [f64; 2])>,
}

impl Line {
    fn new(letter: Letter) -> Self {
        Self {
            at: letter.at,
            along: letter.along,
            size: letter.size,
            words: vec![(letter.text, [0.0, letter.width])],
        }
    }

    fn end(&self) -> f64 {
        self.words.last().map_or(0.0, |(_, span)| span[1])
    }

    /// Whether a letter goes on on this line.
    fn takes(&self, letter: &Letter) -> bool {
        let from = letter.at - self.at;
        let size = self.size.max(letter.size);
        let gap = from.dot(self.along) - self.end();
        self.along.dot(letter.along) > 0.999
            && from.cross(self.along).abs() < 0.4 * size
            && (0.5..2.0).contains(&(self.size / letter.size))
            && gap > -0.5 * size
            && gap < CELL_GAP * size
    }

    fn add(&mut self, letter: Letter, is_apart: bool) {
        let start = (letter.at - self.at).dot(self.along);
        let end = self.end();
        let is_new = is_apart || start - end > WORD_GAP * letter.size;
        match self.words.last_mut() {
            Some((text, span)) if !is_new => {
                // The same letter in the same place only looks bold.
                if text.ends_with(&letter.text) && start < end - 0.5 * letter.width {
                    return;
                }
                text.push_str(&letter.text);
                span[1] = start + letter.width;
            }
            _ => self
                .words
                .push((letter.text, [start, start + letter.width])),
        }
    }

    fn text(&self) -> String {
        let words: Vec<_> = self.words.iter().map(|(text, _)| text.as_str()).collect();
        words.join(" ")
    }

    /// The line in twips.
    fn finish(self) -> TextLine {
        let down = Vec2::new(-self.along.y, self.along.x);
        // The middle of the letters is above the baseline.
        let start = self.at - down * (0.3 * self.size);
        let length = self.end();
        let words = self.words.into_iter().map(|(text, span)| TextWord {
            text,
            span: span.map(|v| v as f32 * 20.0),
        });
        TextLine {
            start: [start.x as f32 * 20.0, start.y as f32 * 20.0],
            length: length as f32 * 20.0,
            height: self.size as f32 * 24.0,
            angle: self.along.atan2().to_degrees() as f32,
            words: words.collect(),
            confidence: 1.0,
            gap: Default::default(),
        }
    }
}

impl<'a> Device<'a> for Content {
    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        _: &Paint<'a>,
        mode: &GlyphDrawMode,
    ) {
        let [a, b, c, d, x, y] = (transform * glyph_transform).as_coeffs();
        let (right, up) = (Vec2::new(a, b) * EM, Vec2::new(c, d) * EM);
        let size = up.hypot();
        let is_sound = size.is_finite() && size > 0.01 && right.hypot() > 0.01;
        if !is_sound || !right.is_finite() || !x.is_finite() || !y.is_finite() {
            return;
        }
        let text = match glyph.as_unicode() {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(text)) => text,
            None => String::new(),
        };
        let is_private = |c: char| c == '\u{FFFD}' || ('\u{E000}'..='\u{F8FF}').contains(&c);
        if text.is_empty() || text.contains(is_private) {
            self.unknown += 1;
            return;
        }
        self.is_hidden |= matches!(mode, GlyphDrawMode::Invisible);
        let width = match glyph {
            Glyph::Outline(glyph) => glyph.advance_width(),
            Glyph::Type3(_) => None,
        };
        let width = width.map_or(0.5, |width| f64::from(width) / EM);
        self.letters.push(Letter {
            text: text.replace(char::is_control, " "),
            at: Vec2::new(x, y),
            along: right / right.hypot(),
            size,
            width: width.clamp(0.0, 5.0) * right.hypot(),
        });
    }

    fn draw_image(&mut self, image: Image<'a, '_>, transform: Affine) {
        let [a, b, c, d, ..] = transform.as_coeffs();
        let size = f64::from(image.width()) * f64::from(image.height());
        self.pictures += (a * d - b * c).abs() * size;
        let density = (1.0 / a.hypot(b)) as f32;
        if density.is_finite() && size > 10_000.0 {
            self.density = Some(self.density.unwrap_or(0.0).max(density));
        }
    }

    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {
        self.paths += 1;
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn metadata(pdf: &Pdf) -> Metadata {
    let source = pdf.metadata();
    let text = |bytes: &Option<Vec<u8>>| {
        let text = text_string(bytes.as_deref()?);
        (!text.trim().is_empty()).then_some(text)
    };
    Metadata {
        title: text(&source.title),
        author: text(&source.author),
        subject: text(&source.subject),
        keywords: text(&source.keywords),
        ..Metadata::default()
    }
}

/// Decodes a string of a PDF file that is not on a page.
fn text_string(bytes: &[u8]) -> String {
    match bytes {
        [0xFE, 0xFF, rest @ ..] => {
            let units = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_be_bytes(*b));
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect()
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|byte| char::from(*byte)).collect(),
    }
}
