//! Writes laid-out pages as a PDF file.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use folio_core::drawing::{PathCommand, Picture};
use folio_core::word::{LinkTarget, Metadata, Rgb};
use folio_core::{DiagnosticKind, Diagnostics, Error, Limits, Result};
use folio_layout::{Area, Destination, FontId, GlyphRun, Heading, Item, Layout, Outline as Shape};
use krilla::action::{Action, LinkAction};
use krilla::annotation::{LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::destination::XyzDestination;
use krilla::error::KrillaError;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::image::Image;
use krilla::outline::{Outline, OutlineNode};
use krilla::page::PageSettings;
use krilla::paint::{Fill, FillRule, Stroke, StrokeDash};
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph};
use krilla::{Data, Document};

/// Slope of upright text that stands in for italics, as in LibreOffice.
const ITALIC_SLOPE: f32 = 1.0 / 3.0;
/// Stroke that stands in for bold text, as a fraction of the font size.
const BOLD_STROKE: f32 = 1.0 / 25.0;

/// Writes a document's pages as PDF 1.7 with selectable text, links and
/// outline. The same input always gives the same bytes.
///
/// Images that cannot be decoded are left out and reported.
pub fn export_pdf(
    layout: &Layout,
    metadata: &Metadata,
    limits: &Limits,
    diagnostics: &mut Diagnostics,
) -> Result<Vec<u8>> {
    let mut exporter = Exporter {
        layout,
        limits,
        diagnostics,
        fonts: HashMap::new(),
        images: HashMap::new(),
        damaged: HashSet::new(),
    };
    match exporter.document(metadata) {
        Err(KrillaError::Image(..)) => {
            // Pixels are decoded only at the end, and the error names just
            // one image, so find every damaged one before trying again.
            exporter.find_damaged_images();
            exporter.document(metadata)
        }
        result => result,
    }
    .map_err(|error| Error::Export {
        format: "pdf",
        message: error.to_string(),
    })
}

struct Exporter<'a, 'l> {
    layout: &'a Layout<'l>,
    limits: &'a Limits,
    diagnostics: &'a mut Diagnostics,
    fonts: HashMap<FontId, Option<Font>>,
    /// Images by the address of their data, which pages share.
    images: HashMap<*const u8, Option<Image>>,
    damaged: HashSet<*const u8>,
}

impl Exporter<'_, '_> {
    fn document(&mut self, metadata: &Metadata) -> Result<Vec<u8>, KrillaError> {
        let mut document = Document::new();
        document.set_metadata(pdf_metadata(metadata));
        for page in &self.layout.pages {
            let (width, height) = (page.width.to_points(), page.height.to_points());
            let settings = PageSettings::from_wh(width.max(1.0), height.max(1.0));
            let mut target = document.start_page_with(settings.unwrap_or_default());
            let mut surface = target.surface();
            for item in &page.items {
                match item {
                    Item::Text(run) => self.text(run, &mut surface),
                    Item::Rect(area, color) => fill(*area, *color, &mut surface),
                    Item::Path(area, shape) => draw_shape(*area, shape, &mut surface),
                    Item::Image(area, picture) => self.image(*area, picture, &mut surface),
                    Item::Link(..) => {}
                }
            }
            surface.finish();
            for item in &page.items {
                if let Item::Link(area, link) = item
                    && let Some(rect) = rect(*area)
                    && let Some(link) = self.link(link)
                {
                    target.add_annotation(LinkAnnotation::new(rect, link).into());
                }
            }
            target.finish();
        }

        let mut headings = self.layout.headings.iter().peekable();
        let mut outline = Outline::new();
        while let Some(node) = outline_node(&mut headings) {
            outline.push_child(node);
        }
        document.set_outline(outline);
        document.finish()
    }

    fn text(&mut self, run: &GlyphRun, surface: &mut Surface) {
        let source = self.layout.fonts.get(run.font);
        let font = self.fonts.entry(run.font).or_insert_with(|| {
            let data = Data::from(source.face.data().clone());
            Font::new(data, source.face.index())
        });
        let Some(font) = font else {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "pdf.font",
                "a font cannot be embedded; its text is missing",
            );
            return;
        };
        let glyphs: Vec<_> = run
            .glyphs
            .iter()
            .map(|glyph| KrillaGlyph {
                glyph_id: GlyphId::new(glyph.id),
                text_range: glyph.text.clone(),
                x_advance: glyph.advance,
                x_offset: glyph.x_offset,
                y_offset: glyph.y_offset,
                y_advance: 0.0,
                location: None,
            })
            .collect();
        let size = run.size / 20.0;
        surface.set_fill(Some(solid(run.color)));
        surface.set_stroke(source.synthetic_bold.then(|| Stroke {
            paint: color(run.color).into(),
            width: size * BOLD_STROKE,
            ..Stroke::default()
        }));
        let (x, y) = (run.x / 20.0, run.y / 20.0);
        let mut start = Point::from_xy(x, y);
        if source.synthetic_italic {
            let slant = Transform::from_row(1.0, 0.0, -ITALIC_SLOPE, 1.0, x, y);
            surface.push_transform(&slant);
            start = Point::from_xy(0.0, 0.0);
        }
        surface.draw_glyphs(start, &glyphs, font.clone(), &run.text, size, false);
        if source.synthetic_italic {
            surface.pop();
        }
        surface.set_stroke(None);
    }

    fn image(&mut self, area: Area, picture: &Picture, surface: &mut Surface) {
        let data = &picture.data;
        let key = data.as_ptr();
        if !self.images.contains_key(&key) {
            let image = match decode(data, self.limits.max_image_pixels) {
                Ok(image) => Some(image),
                Err(message) => {
                    self.report_image(&message);
                    None
                }
            };
            self.images.insert(key, image);
        }
        let [left, top, right, bottom] = picture.crop;
        // The whole image, of which only the part inside `area` shows.
        let width = area.width / (1.0 - left - right).max(0.001);
        let height = area.height / (1.0 - top - bottom).max(0.001);
        let clip = (picture.crop != [0.0; 4])
            .then(|| rect_path(area))
            .flatten();
        if let Some(Some(image)) = self.images.get(&key)
            && !self.damaged.contains(&key)
            && let Some(size) = Size::from_wh(width / 20.0, height / 20.0)
        {
            if let Some(clip) = &clip {
                surface.push_clip_path(clip, &FillRule::NonZero);
            }
            let (x, y) = (area.x - left * width, area.y - top * height);
            surface.push_transform(&Transform::from_translate(x / 20.0, y / 20.0));
            surface.draw_image(image.clone(), size);
            surface.pop();
            if clip.is_some() {
                surface.pop();
            }
        }
    }

    fn report_image(&mut self, message: &str) {
        let message = format!("an image was left out: {message}");
        self.diagnostics
            .report(DiagnosticKind::Unsupported, "pdf.image", message);
    }

    /// Exports every image on its own to see which ones fail.
    fn find_damaged_images(&mut self) {
        for (key, image) in std::mem::take(&mut self.images) {
            if let Some(image) = &image
                && let Some(size) = Size::from_wh(1.0, 1.0)
            {
                let mut document = Document::new();
                let mut page = document.start_page();
                let mut surface = page.surface();
                surface.draw_image(image.clone(), size);
                surface.finish();
                page.finish();
                if let Err(KrillaError::Image(_, _, message)) = document.finish() {
                    self.report_image(&message);
                    self.damaged.insert(key);
                }
            }
            self.images.insert(key, image);
        }
    }

    fn link(&self, link: &LinkTarget) -> Option<Target> {
        Some(match link {
            LinkTarget::Uri(uri) => Target::Action(Action::Link(LinkAction::new(uri.clone()))),
            LinkTarget::Bookmark(name) => {
                Target::Destination(destination(*self.layout.bookmarks.get(name)?).into())
            }
        })
    }
}

fn pdf_metadata(source: &Metadata) -> krilla::metadata::Metadata {
    let mut out = krilla::metadata::Metadata::new()
        .producer(concat!("Folio ", env!("CARGO_PKG_VERSION")).to_owned())
        .title(source.title.clone().unwrap_or_default())
        .description(source.subject.clone().unwrap_or_default())
        .keywords(source.keywords.clone().into_iter().collect())
        .authors(source.author.clone().into_iter().collect());
    if let Some(language) = &source.language {
        out = out.language(language.clone());
    }
    out
}

/// Reads an image's header; the pixels are decoded when the PDF is written.
fn decode(data: &Arc<[u8]>, max_pixels: u64) -> Result<Image, String> {
    let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data.clone());
    let blob = Data::from(blob);
    let image = match &**data {
        [0x89, b'P', b'N', b'G', ..] => Image::from_png(blob, false),
        [0xFF, 0xD8, ..] => Image::from_jpeg(blob, false),
        [b'G', b'I', b'F', b'8', ..] => Image::from_gif(blob, false),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Image::from_webp(blob, false),
        [b'B', b'M', ..] => Err("BMP is not supported".into()),
        [b'I', b'I', 0x2A, 0, ..] | [b'M', b'M', 0, 0x2A, ..] => {
            Err("TIFF is not supported".into())
        }
        [0xD7, 0xCD, 0xC6, 0x9A, ..] => Err("WMF is not supported".into()),
        [1, 0, 0, 0, ..] if data.get(40..44) == Some(b" EMF") => Err("EMF is not supported".into()),
        _ => Err("unknown image format".into()),
    }?;
    let (width, height) = image.size();
    match u64::from(width) * u64::from(height) <= max_pixels {
        true => Ok(image),
        false => Err(format!("it exceeds {max_pixels} pixels")),
    }
}

/// Takes a heading and all deeper ones that follow it.
fn outline_node<'h>(
    headings: &mut std::iter::Peekable<impl Iterator<Item = &'h Heading>>,
) -> Option<OutlineNode> {
    let heading = headings.next()?;
    let mut node = OutlineNode::new(heading.text.clone(), destination(heading.target));
    while headings
        .peek()
        .is_some_and(|next| next.level > heading.level)
    {
        if let Some(child) = outline_node(headings) {
            node.push_child(child);
        }
    }
    Some(node)
}

fn destination(target: Destination) -> XyzDestination {
    XyzDestination::new(target.page, Point::from_xy(0.0, target.y / 20.0))
}

fn color(Rgb(r, g, b): Rgb) -> rgb::Color {
    rgb::Color::new(r, g, b)
}

fn solid(source: Rgb) -> Fill {
    Fill {
        paint: color(source).into(),
        ..Fill::default()
    }
}

fn rect(area: Area) -> Option<Rect> {
    let Area {
        x,
        y,
        width,
        height,
    } = area;
    Rect::from_xywh(x / 20.0, y / 20.0, width / 20.0, height / 20.0)
}

fn rect_path(area: Area) -> Option<krilla::geom::Path> {
    let mut path = PathBuilder::new();
    path.push_rect(rect(area)?);
    path.finish()
}

fn fill(area: Area, color: Rgb, surface: &mut Surface) {
    if let Some(path) = rect_path(area) {
        surface.set_fill(Some(solid(color)));
        surface.draw_path(&path);
    }
}

fn draw_shape(area: Area, shape: &Shape, surface: &mut Surface) {
    let at = |[x, y]: [f32; 2]| {
        let (x, y) = (area.x + x * area.width, area.y + y * area.height);
        (x / 20.0, y / 20.0)
    };
    let mut path = PathBuilder::new();
    for command in shape.path.iter() {
        match *command {
            PathCommand::Move(to) => {
                let (x, y) = at(to);
                path.move_to(x, y);
            }
            PathCommand::Line(to) => {
                let (x, y) = at(to);
                path.line_to(x, y);
            }
            PathCommand::Curve(a, b, to) => {
                let ((x1, y1), (x2, y2), (x, y)) = (at(a), at(b), at(to));
                path.cubic_to(x1, y1, x2, y2, x, y);
            }
            PathCommand::Close => path.close(),
        }
    }
    let Some(path) = path.finish() else { return };
    surface.set_fill(shape.fill.map(solid));
    surface.set_stroke(shape.stroke.map(|stroke| {
        let width = stroke.width.to_points().max(0.05);
        Stroke {
            paint: color(stroke.color).into(),
            width,
            dash: stroke.dashed.then(|| StrokeDash {
                array: vec![width * 4.0, width * 3.0],
                offset: 0.0,
            }),
            ..Stroke::default()
        }
    }));
    surface.draw_path(&path);
    surface.set_stroke(None);
}
