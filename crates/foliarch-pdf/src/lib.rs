//! Writes laid-out pages as a PDF file. The module [`document`] describes
//! documents in code.

pub mod document;
mod standard;
pub mod svg;
mod tags;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use foliarch_core::drawing::{
    Fill as Interior, Gradient, GradientForm, GradientShape, GradientStop, Hatch, LineCap, Paint,
    PathCommand, Pattern as Squares, Picture, Tiling,
};
use foliarch_core::word::{LinkTarget, Metadata, Rgb};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result};
use foliarch_layout::{
    Area, Destination, DocumentFont, FontId, FontSet, GlyphRun, Group, Heading, Item, Layout,
    Outline as Shape, Page, PageSink, Tagged, TextMode, structure::ContentId,
};
use krilla::action::{Action, LinkAction};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::color::rgb;
use krilla::configure::{ConfigurationBuilder, PdfVersion, ValidationError};
use krilla::destination::XyzDestination;
use krilla::error::KrillaError;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::image::Image;
use krilla::num::NormalizedF32;
use krilla::outline::{Outline, OutlineNode};
use krilla::page::PageSettings;
use krilla::paint::{
    Fill, FillRule, LinearGradient, Paint as Color, Pattern, RadialGradient, SpreadMethod, Stop,
    Stroke, StrokeDash,
};
use krilla::pdf::{Pdf, PdfDocument, PdfError};
use krilla::surface::Surface;
use krilla::tagging::{Artifact, ContentTag, SpanTag};
use krilla::text::{Font, GlyphId, KrillaGlyph, Tag};
use krilla::{Data, Document, SerializeSettings};

pub use standard::{Archive, ParseStandardsError, Standards};
use tags::{Piece, Tags};

/// Width of the outline of hollow letters, in points.
const HOLLOW_STROKE: f32 = 0.25;
/// Lines of this width, in points, or less are as thin as a device can draw.
const HAIRLINE: f32 = 0.05;
/// Most copies of an image that fill a shape, in each direction.
const MAX_TILES: f32 = 100.0;
/// Width of a square of a pattern, in points.
const SQUARE: f32 = 0.75;

/// Width and height in pixels of a PNG, JPEG, GIF or WebP image.
pub fn image_size(data: &[u8]) -> Option<[f32; 2]> {
    let size = imagesize::blob_size(data).ok()?;
    Some([size.width, size.height].map(|side| side.max(1) as f32))
}

/// Writes a document's pages as PDF 1.7 with selectable text, links and
/// outline, or as PDF 2.0 if they contain pages of such a file. The same input
/// always gives the same bytes.
///
/// Images that cannot be decoded are left out and reported. A document that cannot follow the
/// standards is an error.
///
/// # Errors
///
/// Fails if the document cannot follow the standards or cannot be written.
pub fn export_pdf(
    layout: &Layout,
    metadata: &Metadata,
    standards: Standards,
    limits: &Limits,
    diagnostics: &mut Diagnostics,
) -> Result<Vec<u8>> {
    let mut exporter = Exporter::new(limits, standards);
    let result = match exporter.finish(layout, metadata) {
        Err(KrillaError::Image(..)) => {
            // Pixels are decoded only at the end, and the error names just
            // one image, so find every damaged one before trying again.
            exporter.painter.find_damaged_images();
            exporter.finish(layout, metadata)
        }
        // Files that follow a standard contain no pages of others, whatever their version.
        Err(KrillaError::Pdf(_, PdfError::VersionMismatch(version), _)) if standards.is_empty() => {
            exporter.painter.version = version;
            exporter.document = new_document(version, standards);
            exporter.finish(layout, metadata)
        }
        result => result,
    };
    let result = exporter.checked(result, &layout.fonts);
    diagnostics.extend(exporter.painter.diagnostics);
    result
}

/// Lays out a document and writes its pages as PDF one after the other, as [`export_pdf`]
/// does. Those that nothing refers to are never in memory together.
///
/// `lay_out` gives finished pages to the sink, if there is one, and returns the rest.
///
/// # Errors
///
/// Fails as `lay_out` and [`export_pdf`] do.
pub fn write_pdf<'l>(
    standards: Standards,
    limits: &Limits,
    mut lay_out: impl FnMut(Option<&mut dyn PageSink>) -> Result<(Layout<'l>, Metadata, Diagnostics)>,
) -> Result<document::Pdf> {
    let mut exporter = Exporter::new(limits, standards);
    let (layout, metadata, mut diagnostics) = lay_out(Some(&mut exporter))?;
    let pages = exporter.pages + layout.pages.len();
    let result = match exporter.lacks_links {
        true => None,
        false => Some(exporter.finish(&layout, &metadata)),
    };
    let bytes = match result {
        None
        | Some(Err(
            KrillaError::Image(..) | KrillaError::Pdf(_, PdfError::VersionMismatch(_), _),
        )) => {
            // Targets of links, damaged images and other versions are only known at the end,
            // and need all pages again.
            drop(layout);
            let layout;
            (layout, _, diagnostics) = lay_out(None)?;
            export_pdf(&layout, &metadata, standards, limits, &mut diagnostics)?
        }
        Some(result) => {
            let bytes = exporter.checked(result, &layout.fonts)?;
            diagnostics.extend(exporter.painter.diagnostics);
            bytes
        }
    };
    Ok(document::Pdf {
        bytes,
        pages,
        diagnostics,
    })
}

fn new_document(version: PdfVersion, standards: Standards) -> Document {
    let configuration = standards.configure(ConfigurationBuilder::new().with_version(version));
    Document::new_with(SerializeSettings {
        // All standards allow PDF 1.7, and with one of them there is no other version.
        configuration: configuration.finish().unwrap_or_default(),
        ..SerializeSettings::default()
    })
}

struct Exporter<'a> {
    document: Document,
    /// Number of the pages that came one by one.
    pages: usize,
    /// Whether one of them has links whose targets are not known.
    lacks_links: bool,
    standards: Standards,
    /// Names of the images in the structure.
    figures: Vec<String>,
    /// Why the document cannot follow the standards, besides what the writer finds.
    problems: Vec<String>,
    painter: Painter<'a>,
}

impl PageSink for Exporter<'_> {
    fn page(&mut self, page: Page, fonts: &FontSet, places: &HashMap<String, Destination>) {
        self.pages += 1;
        self.lacks_links |= lacks_places(&page.items, places);
        self.add_page(&page, fonts, places);
    }

    fn restart(&mut self) {
        *self = Self::new(self.painter.limits, self.standards);
    }
}

impl<'a> Exporter<'a> {
    fn new(limits: &'a Limits, standards: Standards) -> Self {
        let version = PdfVersion::Pdf17;
        Self {
            document: new_document(version, standards),
            pages: 0,
            lacks_links: false,
            standards,
            figures: Vec::new(),
            problems: Vec::new(),
            painter: Painter {
                limits,
                diagnostics: Diagnostics::default(),
                fonts: HashMap::new(),
                images: HashMap::new(),
                files: HashMap::new(),
                damaged: HashSet::new(),
                version,
                drawings: HashMap::new(),
                is_named: !standards.is_empty(),
                names: HashMap::new(),
                is_tagged: standards.needs_structure(),
                contents: Vec::new(),
                is_inside: false,
                has_outlines: false,
                is_hidden: false,
            },
        }
    }

    fn add_page(&mut self, page: &Page, fonts: &FontSet, bookmarks: &HashMap<String, Destination>) {
        let (width, height) = (page.width.to_points(), page.height.to_points());
        let settings = PageSettings::from_wh(width.max(1.0), height.max(1.0));
        let mut target = self.document.start_page_with(settings.unwrap_or_default());
        let mut surface = target.surface();
        self.painter.items(&page.items, fonts, &mut surface);
        surface.finish();
        let mut links = Vec::new();
        let place = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        add_links(&page.items, bookmarks, &place, None, &mut links);
        for (link, own) in links {
            match own {
                _ if !self.painter.is_tagged => target.add_annotation(link.into()),
                Some(own) => {
                    let description = own.description.as_deref().map(str::to_owned);
                    let link = Annotation::new_link(link, description);
                    let identifier = target.add_tagged_annotation(link);
                    self.painter.contents.push(Piece {
                        id: own.id,
                        at: own.at,
                        identifier,
                        is_link: true,
                    });
                }
                None => self.painter.diagnostics.report(
                    DiagnosticKind::Unsupported,
                    "pdf.link",
                    "links in parts of the pages that are not read out lead nowhere",
                ),
            }
        }
        target.finish();
    }

    /// Adds the pages of a layout after those that came one by one, and ends the file.
    fn finish(&mut self, layout: &Layout, metadata: &Metadata) -> Result<Vec<u8>, KrillaError> {
        for page in &layout.pages {
            self.add_page(page, &layout.fonts, &layout.bookmarks);
        }
        let next = new_document(self.painter.version, self.standards);
        let mut document = std::mem::replace(&mut self.document, next);
        document.set_metadata(pdf_metadata(metadata, self.standards));
        let mut headings = layout.headings.iter().peekable();
        let mut outline = Outline::new();
        while let Some(node) = outline_node(&mut headings) {
            outline.push_child(node);
        }
        document.set_outline(outline);
        if let Some(structure) = layout.structure.as_ref().filter(|_| self.painter.is_tagged) {
            let tags = Tags::new(structure, std::mem::take(&mut self.painter.contents));
            self.problems.clear();
            if self.standards.is_accessible {
                self.problems.extend(tags.skipped_levels());
                if metadata.language.is_none() {
                    self.problems.push(standard::NO_LANGUAGE.into());
                }
            }
            self.figures = tags.figures;
            document.set_tag_tree(tags.tree);
        }
        document.finish()
    }

    /// The file, if it follows the standards.
    fn checked(&self, result: Result<Vec<u8>, KrillaError>, fonts: &FontSet) -> Result<Vec<u8>> {
        match result {
            Ok(bytes) if self.problems.is_empty() => Ok(bytes),
            Ok(_) => Err(self.refusal(&[], fonts)),
            Err(error) => Err(self.failure(error, fonts)),
        }
    }

    /// Tells why the document cannot follow the standards.
    fn refusal(&self, errors: &[&ValidationError], fonts: &FontSet) -> Error {
        let name = |own: &Font| {
            let mut all = self.painter.fonts.iter();
            let known = all.find(|(_, font)| font.as_ref() == Some(own));
            known.map_or_else(|| "an unknown font".into(), |(id, _)| fonts.name(*id))
        };
        let mut problems = self.problems.clone();
        let errors = errors.iter();
        problems.extend(errors.map(|error| standard::problem(error, &self.figures, name)));
        Error::Export {
            format: "pdf",
            message: standard::explain(self.standards, problems),
        }
    }

    fn failure(&self, error: KrillaError, fonts: &FontSet) -> Error {
        match &error {
            KrillaError::Validation(errors) => {
                let errors: Vec<_> = errors.iter().map(|(error, _)| error).collect();
                self.refusal(&errors, fonts)
            }
            KrillaError::Pdf(_, PdfError::VersionMismatch(_), _) if !self.standards.is_empty() => {
                self.refusal(&[&ValidationError::EmbeddedPDF(None)], fonts)
            }
            other => Error::Export {
                format: "pdf",
                message: other.to_string(),
            },
        }
    }
}

/// Data of an SVG image and what it shows, unless it is damaged.
type Drawing = (Arc<[u8]>, Option<Arc<usvg::Tree>>);

/// Draws the items of pages.
struct Painter<'a> {
    limits: &'a Limits,
    diagnostics: Diagnostics,
    fonts: HashMap<FontId, Option<Font>>,
    /// Images by the address of their data, which pages share and which is kept so that the
    /// address stays its own.
    images: HashMap<*const u8, (Arc<[u8]>, Option<Image>)>,
    /// PDF files by the address of their data.
    files: HashMap<*const u8, (Arc<[u8]>, Option<PdfDocument>)>,
    damaged: HashSet<*const u8>,
    version: PdfVersion,
    /// SVG images by the address of their data.
    drawings: HashMap<*const u8, Drawing>,
    /// Whether every glyph has to stand for a character.
    is_named: bool,
    /// Characters of glyphs that stand for no text.
    names: HashMap<(FontId, u32), char>,
    /// Whether the file has a structure.
    is_tagged: bool,
    /// Content of the pages so far, for the structure.
    contents: Vec<Piece>,
    /// Whether what is drawn belongs to content or decoration that was started.
    is_inside: bool,
    /// Whether letters are shapes that nobody finds.
    has_outlines: bool,
    /// Whether only the letters of content are drawn, so that nobody sees them.
    is_hidden: bool,
}

impl Painter<'_> {
    fn items(&mut self, items: &[Item], fonts: &FontSet, surface: &mut Surface) {
        if !self.is_tagged || self.is_inside {
            for item in items {
                self.item(item, fonts, surface);
            }
            return;
        }
        // All decoration up to the next content is one part of the page.
        let mut is_open = false;
        for item in items {
            let is_content = contents(std::slice::from_ref(item)).next().is_some();
            if !is_content && (self.is_hidden || !is_drawn(item)) {
                continue;
            }
            if is_content == is_open {
                match is_content {
                    true => surface.end_tagged(),
                    false => {
                        surface.start_tagged(ContentTag::Artifact(Artifact::default()));
                    }
                }
                is_open = !is_content;
            }
            self.is_inside = is_open;
            self.item(item, fonts, surface);
            self.is_inside = false;
        }
        if is_open {
            surface.end_tagged();
        }
    }

    fn item(&mut self, item: &Item, fonts: &FontSet, surface: &mut Surface) {
        match item {
            Item::Group(group) => self.group(group, fonts, surface),
            Item::Tagged(own) if self.is_inside || !self.is_tagged => {
                self.items(&own.items, fonts, surface);
            }
            Item::Tagged(own) => {
                let text = own.text.as_deref();
                self.content((own.id, own.at), text, surface, |this, surface| {
                    this.items(&own.items, fonts, surface);
                });
            }
            Item::Text(run) => self.text(run, fonts, surface),
            _ if self.is_hidden => {}
            Item::Rect(area, color) => fill(*area, *color, surface),
            Item::Path(area, shape) => self.shape(*area, shape, surface),
            Item::Image(area, picture) => self.image(*area, picture, surface),
            Item::PdfPage(area, file, index) => self.pdf_page(*area, file, *index, surface),
            Item::Link(..) => {}
        }
    }

    /// Draws a piece of content, which can have a text that is read instead of its letters.
    fn content(
        &mut self,
        (id, at): (ContentId, u32),
        text: Option<&str>,
        surface: &mut Surface,
        draw: impl FnOnce(&mut Self, &mut Surface),
    ) {
        let identifier = surface.start_tagged(match text {
            Some(_) => ContentTag::Span(SpanTag::empty().with_actual_text(text)),
            None => ContentTag::Other,
        });
        self.contents.push(Piece {
            id,
            at,
            identifier,
            is_link: false,
        });
        self.is_inside = true;
        draw(self, surface);
        self.is_inside = false;
        surface.end_tagged();
    }

    fn group(&mut self, group: &Group, fonts: &FontSet, surface: &mut Surface) {
        let is_open = self.is_tagged && !self.is_inside && !self.is_hidden;
        if group.opacity < 1.0 && is_open {
            // It is drawn on its own, where content cannot start or end.
            let mut ids = contents(&group.items);
            if let Some(first) = ids.next() {
                if ids.all(|(id, _)| id == first.0) {
                    return self.content(first, None, surface, |this, surface| {
                        this.group(group, fonts, surface);
                    });
                }
                // Everybody sees shapes, and the letters are in front of them for those who read
                // and search.
                surface.start_tagged(ContentTag::Artifact(Artifact::default()));
                (self.is_inside, self.has_outlines) = (true, true);
                self.group(group, fonts, surface);
                (self.is_inside, self.has_outlines) = (false, false);
                surface.end_tagged();
                self.is_hidden = true;
                self.group(group, fonts, surface);
                self.is_hidden = false;
                return;
            }
        }
        let clip = match &group.clip {
            Some((area, path)) => match outline(*area, path) {
                Some(path) => Some(path),
                // Nothing shows through an empty outline.
                None => return,
            },
            None => None,
        };
        let is_opaque = group.opacity >= 1.0 || self.is_hidden;
        surface.push_transform(&matrix(group));
        if let Some(clip) = &clip {
            surface.push_clip_path(clip, &FillRule::NonZero);
        }
        if !is_opaque {
            surface.push_opacity(share(group.opacity));
        }
        self.items(&group.items, fonts, surface);
        if !is_opaque {
            surface.pop();
        }
        if clip.is_some() {
            surface.pop();
        }
        surface.pop();
    }

    fn text(&mut self, run: &GlyphRun, fonts: &FontSet, surface: &mut Surface) {
        let source = fonts.get(run.font);
        let font = self.fonts.entry(run.font).or_insert_with(|| {
            let data = Data::from(source.face.data().clone());
            let weight = source.face.weight().map(|own| (Tag::new(b"wght"), own));
            Font::new_variable(data, source.face.index(), weight.as_slice())
        });
        let Some(font) = font else {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "pdf.font",
                "a font cannot be embedded; its text is missing",
            );
            return;
        };
        let count = u32::from(source.face.glyph_count());
        let mut text = Cow::Borrowed(&*run.text);
        let glyphs: Vec<_> = run
            .glyphs
            .iter()
            .map(|glyph| KrillaGlyph {
                // One unknown glyph would make the whole export fail.
                glyph_id: GlyphId::new(if glyph.id < count { glyph.id } else { 0 }),
                text_range: match glyph.text.is_empty() && self.is_named {
                    true => {
                        let name = self.names.entry((run.font, glyph.id)).or_insert_with(|| {
                            match source.face.character(glyph.id) {
                                // Only the end of the line divides the word.
                                Some('-' | '\u{2010}') => '\u{ad}',
                                own => own.unwrap_or(' '),
                            }
                        });
                        let start = text.len();
                        text.to_mut().push(*name);
                        start..text.len()
                    }
                    false => glyph.text.clone(),
                },
                x_advance: glyph.advance / run.stretch,
                x_offset: glyph.x_offset / run.stretch,
                y_offset: glyph.y_offset,
                y_advance: 0.0,
                location: None,
            })
            .collect();
        let size = run.size / 20.0;
        let is_hollow = run.mode == TextMode::Hollow;
        let inside = if is_hollow {
            Rgb(255, 255, 255)
        } else {
            run.color
        };
        let is_hidden = run.mode == TextMode::Hidden || self.is_hidden;
        surface.set_fill(Some(Fill {
            opacity: share(if is_hidden { 0.0 } else { 1.0 }),
            ..solid(inside)
        }));
        let width = match is_hollow {
            true => Some(HOLLOW_STROKE),
            false => {
                (source.synthetic_bold && !is_hidden).then_some(size * DocumentFont::BOLD_STROKE)
            }
        };
        surface.set_stroke(width.map(|width| Stroke {
            paint: color(run.color).into(),
            width,
            ..Stroke::default()
        }));
        let (x, y) = (run.x / 20.0, run.y / 20.0);
        let mut start = Point::from_xy(x, y);
        let slope = if source.synthetic_italic {
            -DocumentFont::ITALIC_SLOPE
        } else {
            0.0
        };
        let is_transformed = slope != 0.0 || run.stretch != 1.0;
        if is_transformed {
            let transform = Transform::from_row(run.stretch, 0.0, slope, 1.0, x, y);
            surface.push_transform(&transform);
            start = Point::from_xy(0.0, 0.0);
        }
        // Decoration is drawn as shapes, so that nobody finds its text.
        let as_shapes = run.mode == TextMode::Decoration || self.has_outlines;
        if run.upright {
            let mut from = start.x;
            for glyph in &glyphs {
                let middle = from + (glyph.x_offset + 0.5) * size;
                let transform = Transform::from_row(
                    0.0,
                    -1.0,
                    1.0,
                    0.0,
                    middle,
                    start.y - DocumentFont::EM_MIDDLE * size,
                );
                surface.push_transform(&transform);
                let at = Point::from_xy(-0.5 * size, DocumentFont::EM_MIDDLE * size);
                let glyph_in_square = KrillaGlyph {
                    x_offset: 0.0,
                    ..glyph.clone()
                };
                surface.draw_glyphs(at, &[glyph_in_square], font.clone(), &text, size, as_shapes);
                surface.pop();
                from += glyph.x_advance * size;
            }
        } else {
            surface.draw_glyphs(start, &glyphs, font.clone(), &text, size, as_shapes);
        }
        if is_transformed {
            surface.pop();
        }
        surface.set_stroke(None);
    }

    fn drawing(&mut self, area: Area, file: &Arc<[u8]>, surface: &mut Surface) {
        let (_, tree) = self
            .drawings
            .entry(file.as_ptr())
            .or_insert_with(|| (file.clone(), svg::prepared(file).map(Arc::new)));
        let Some(size) = Size::from_wh(area.width / 20.0, area.height / 20.0) else {
            return;
        };
        let Some(tree) = tree else {
            let message = "an SVG image was left out, because it is damaged";
            self.diagnostics
                .report(DiagnosticKind::Unsupported, "pdf.svg", message);
            return;
        };
        let most = self.limits.max_image_pixels;
        surface.push_transform(&Transform::from_translate(area.x / 20.0, area.y / 20.0));
        svg::draw(tree, size, most, &mut self.diagnostics, surface);
        surface.pop();
    }

    fn pdf_page(&mut self, area: Area, file: &Arc<[u8]>, index: usize, surface: &mut Surface) {
        if !file.starts_with(b"%PDF") && svg::is_svg(file) {
            return self.drawing(area, file, surface);
        }
        let (_, document) = self.files.entry(file.as_ptr()).or_insert_with(|| {
            let pdf = Pdf::new(Arc::new(file.clone())).ok();
            let document = pdf.map(|pdf| PdfDocument::new(Arc::new(pdf)));
            (file.clone(), document)
        });
        let Some(document) = document else {
            let message = "the pages of a PDF file were left out, because it is damaged";
            self.diagnostics
                .report(DiagnosticKind::Unsupported, "pdf.page", message);
            return;
        };
        if let Some(size) = Size::from_wh(area.width / 20.0, area.height / 20.0) {
            surface.push_transform(&Transform::from_translate(area.x / 20.0, area.y / 20.0));
            surface.draw_pdf_page(document, size, index);
            surface.pop();
        }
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
            self.images.insert(key, (data.clone(), image));
        }
        let [left, top, right, bottom] = picture.crop;
        // The whole image, of which only the part inside `area` shows.
        let width = area.width / (1.0 - left - right).max(0.001);
        let height = area.height / (1.0 - top - bottom).max(0.001);
        let clip = (picture.crop != [0.0; 4])
            .then(|| rect_path(area))
            .flatten();
        if let Some((_, Some(image))) = self.images.get(&key)
            && !self.damaged.contains(&key)
            && let Some(size) = Size::from_wh(width / 20.0, height / 20.0)
        {
            if let Some(clip) = &clip {
                surface.push_clip_path(clip, &FillRule::NonZero);
            }
            let (x, y) = (area.x - left * width, area.y - top * height);
            let [mirror_x, mirror_y] = picture.mirror;
            // Mirrors the visible part in its place.
            let axis = |on: bool, from: f32, size: f32, start: f32| match on {
                true => (-1.0, 2.0 * from + size - start),
                false => (1.0, start),
            };
            let (scale_x, x) = axis(mirror_x, area.x, area.width, x);
            let (scale_y, y) = axis(mirror_y, area.y, area.height, y);
            surface.push_transform(&Transform::from_row(
                scale_x,
                0.0,
                0.0,
                scale_y,
                x / 20.0,
                y / 20.0,
            ));
            surface.draw_image(image.clone(), size);
            surface.pop();
            if clip.is_some() {
                surface.pop();
            }
        }
    }

    fn shape(&mut self, area: Area, shape: &Shape, surface: &mut Surface) {
        let Some(path) = outline(area, &shape.path) else {
            return;
        };
        if let Some(Interior {
            paint: Paint::Hatch(hatch),
            opacity,
            even_odd,
        }) = &shape.fill
        {
            surface.push_clip_path(&path, &rule(*even_odd));
            surface.push_opacity(share(*opacity));
            draw_hatch(hatch, bounds(area, &shape.path), surface);
            surface.pop();
            surface.pop();
        }
        if let Some(Interior {
            paint: Paint::Gradient(gradient),
            opacity,
            even_odd,
        }) = &shape.fill
            && let GradientShape::Around {
                center,
                form,
                angle,
            } = gradient.shape
            && is_in_steps(gradient)
        {
            surface.push_clip_path(&path, &rule(*even_odd));
            surface.push_opacity(share(*opacity));
            let around = Around::new(bounds(area, &shape.path), center, form, angle);
            match form {
                GradientForm::Ellipse => draw_ellipses(&gradient.stops, &around, surface),
                _ => draw_box_gradient(&gradient.stops, &around, surface),
            }
            surface.pop();
            surface.pop();
        }
        if let Some(Interior {
            paint: Paint::Picture(picture, tile),
            opacity,
            even_odd,
        }) = &shape.fill
        {
            let whole = bounds(area, &shape.path);
            surface.push_clip_path(&path, &rule(*even_odd));
            surface.push_opacity(share(*opacity));
            let tiling = tile.unwrap_or(Tiling::new([whole.width, whole.height]));
            let columns = tiles(&tiling, 0, whole.width);
            for (y, mirror_y) in tiles(&tiling, 1, whole.height) {
                for &(x, mirror_x) in &columns {
                    let area = Area {
                        x: whole.x + x,
                        y: whole.y + y,
                        width: tiling.size[0],
                        height: tiling.size[1],
                    };
                    let mut picture = picture.clone();
                    picture.mirror[0] ^= mirror_x;
                    picture.mirror[1] ^= mirror_y;
                    self.image(area, &picture, surface);
                }
            }
            surface.pop();
            surface.pop();
        }
        let fill = shape
            .fill
            .as_ref()
            .and_then(|fill| interior(fill, area, &shape.path, surface));
        // A path without either would be drawn in black.
        if fill.is_none() && shape.stroke.is_none() {
            return;
        }
        surface.set_fill(fill);
        surface.set_stroke(shape.stroke.map(|stroke| {
            let width = (stroke.width / 20.0).max(HAIRLINE);
            let unit = stroke.dash_unit.map_or(width, |unit| unit / 20.0);
            let width = if width > HAIRLINE { width } else { 0.0 };
            Stroke {
                paint: color(stroke.color).into(),
                width,
                opacity: share(stroke.opacity),
                dash: (!stroke.dash.is_empty()).then(|| StrokeDash {
                    array: stroke.drawn_dashes().map(|part| part * unit).collect(),
                    offset: 0.0,
                }),
                line_cap: match stroke.cap {
                    LineCap::Flat => krilla::paint::LineCap::Butt,
                    LineCap::Round => krilla::paint::LineCap::Round,
                    LineCap::Square => krilla::paint::LineCap::Square,
                },
                ..Stroke::default()
            }
        }));
        surface.draw_path(&path);
        surface.set_stroke(None);
    }

    fn report_image(&mut self, message: &str) {
        let message = format!("an image was left out: {message}");
        self.diagnostics
            .report(DiagnosticKind::Unsupported, "pdf.image", message);
    }

    /// Exports every image on its own to see which ones fail.
    fn find_damaged_images(&mut self) {
        for (key, (data, image)) in std::mem::take(&mut self.images) {
            if let Some(image) = &image
                && let Some(size) = Size::from_wh(1.0, 1.0)
            {
                let mut document = new_document(self.version, Standards::new());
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
            self.images.insert(key, (data, image));
        }
    }
}

/// Whether an item is more than a link, which is not drawn.
fn is_drawn(item: &Item) -> bool {
    match item {
        Item::Link(..) => false,
        Item::Tagged(own) => own.items.iter().any(is_drawn),
        _ => true,
    }
}

/// Names of the content in items, with their places in it.
fn contents(items: &[Item]) -> impl Iterator<Item = (ContentId, u32)> {
    let mut open: Vec<_> = items.iter().rev().collect();
    std::iter::from_fn(move || {
        while let Some(item) = open.pop() {
            match item {
                Item::Tagged(own) if own.items.iter().any(is_drawn) => {
                    return Some((own.id, own.at));
                }
                Item::Group(group) => open.extend(group.items.iter().rev()),
                _ => {}
            }
        }
        None
    })
}

/// Collects links with the content that they are in.
fn add_links<'i>(
    items: &'i [Item],
    bookmarks: &HashMap<String, Destination>,
    transform: &[f32; 6],
    around: Option<&'i Tagged>,
    out: &mut Vec<(LinkAnnotation, Option<&'i Tagged>)>,
) {
    for item in items {
        match item {
            Item::Link(area, link) => {
                let rect = rect(turned_box(*area, transform));
                if let Some(rect) = rect
                    && let Some(target) = link_target(link, bookmarks)
                {
                    out.push((LinkAnnotation::new(rect, target), around));
                }
            }
            Item::Group(group) => {
                let transform = concat(transform, &group.transform);
                add_links(&group.items, bookmarks, &transform, around, out);
            }
            Item::Tagged(own) => add_links(&own.items, bookmarks, transform, Some(own), out),
            _ => {}
        }
    }
}

/// Whether items have links to places in the document that are not known.
fn lacks_places(items: &[Item], places: &HashMap<String, Destination>) -> bool {
    items.iter().any(|item| match item {
        Item::Link(_, link) => {
            matches!(&**link, LinkTarget::Bookmark(name) if !places.contains_key(name))
        }
        Item::Group(group) => lacks_places(&group.items, places),
        Item::Tagged(own) => lacks_places(&own.items, places),
        _ => false,
    })
}

fn link_target(link: &LinkTarget, bookmarks: &HashMap<String, Destination>) -> Option<Target> {
    Some(match link {
        LinkTarget::Uri(uri) => Target::Action(Action::Link(LinkAction::new(uri.clone()))),
        LinkTarget::Bookmark(name) => {
            Target::Destination(destination(*bookmarks.get(name)?).into())
        }
    })
}

fn pdf_metadata(source: &Metadata, standards: Standards) -> krilla::metadata::Metadata {
    let mut out = krilla::metadata::Metadata::new()
        .producer(concat!("Foliarch ", env!("CARGO_PKG_VERSION")).to_owned())
        .title(source.title.clone().unwrap_or_default())
        .description(source.subject.clone().unwrap_or_default())
        .keywords(source.keywords.clone().into_iter().collect())
        .authors(source.author.clone().into_iter().collect());
    if let Some(language) = &source.language {
        out = out.language(language.clone());
    }
    if let Some(date) = standards.date_time() {
        out = out.creation_date(date);
    }
    out
}

/// Most pixels of a GIF file that krilla unpacks: its decoder stops at 50 MB.
const MAX_GIF_PIXELS: usize = 12_500_000;

/// Reads an image's header; the pixels are decoded when the PDF is written.
fn decode(data: &Arc<[u8]>, max_pixels: u64) -> Result<Image, String> {
    let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data.clone());
    let blob = Data::from(blob);
    let check = |width: u64, height: u64| match width.saturating_mul(height) <= max_pixels {
        true => Ok(()),
        false => Err(format!("it exceeds {max_pixels} pixels")),
    };
    // krilla unpacks every image but a JPEG at once, and takes the memory for
    // the size that the file claims.
    let mut count = 0;
    if let Ok(size) = imagesize::blob_size(data) {
        check(size.width as u64, size.height as u64)?;
        count = size.width * size.height;
    }
    let image = match &**data {
        [b'G', b'I', b'F', b'8', ..] if count > MAX_GIF_PIXELS => {
            let image = foliarch_image::pixels(data, max_pixels)?;
            let pixels = image.pixels.into_flattened();
            Ok(Image::from_rgba8(pixels, image.width, image.height))
        }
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
    check(width.into(), height.into())?;
    Ok(image)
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

/// The transformation of a group, with its shift in points.
fn matrix(group: &Group) -> Transform {
    let [a, b, c, d, e, f] = group.transform;
    Transform::from_row(a, b, c, d, e / 20.0, f / 20.0)
}

fn share(value: f32) -> NormalizedF32 {
    NormalizedF32::new(value.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE)
}

fn rule(even_odd: bool) -> FillRule {
    match even_odd {
        true => FillRule::EvenOdd,
        false => FillRule::NonZero,
    }
}

/// Where the tiles of an image start along one axis of an outline, and
/// whether they are mirrored.
fn tiles(tiling: &Tiling, axis: usize, whole: f32) -> Vec<(f32, bool)> {
    let size = tiling.size[axis];
    if size.is_nan() || size <= 0.0 {
        return Vec::new();
    }
    let first = tiling.align[axis] * (whole - size) + tiling.offset[axis];
    let before = (first / size).ceil();
    let start = first - before * size;
    let count = ((whole - start) / size).ceil().clamp(0.0, MAX_TILES) as i32;
    (0..count)
        .map(|index| {
            let odd = (index as f32 - before).rem_euclid(2.0) == 1.0;
            (start + index as f32 * size, tiling.mirror[axis] && odd)
        })
        .collect()
}

/// The place and size of the last colour of a gradient around a point, in
/// points.
struct Around {
    center: [f32; 2],
    /// Half the width and height of the form before it is turned.
    reach: [f32; 2],
    sin: f32,
    cos: f32,
    /// A length that is beyond the shape, whatever the point.
    far: f32,
}

impl Around {
    /// The sizes are those of `basegfx/source/tools/gradienttools.cxx` in
    /// LibreOffice.
    fn new(area: Area, [x, y]: [f32; 2], form: GradientForm, angle: f32) -> Self {
        let [left, top, width, height] =
            [area.x, area.y, area.width, area.height].map(|v| v / 20.0);
        let (sin, cos) = angle.to_radians().sin_cos();
        // A turned box still has the whole shape inside.
        let turned = |[across, down]: [f32; 2]| {
            [
                across * cos.abs() + down * sin.abs(),
                down * cos.abs() + across * sin.abs(),
            ]
        };
        let reach = match form {
            GradientForm::Circle => [width.hypot(height); 2],
            GradientForm::Ellipse => [width, height].map(|side| side * std::f32::consts::SQRT_2),
            GradientForm::Square => turned([width.max(height); 2]),
            GradientForm::Rectangle => turned([width, height]),
        };
        Self {
            center: [left + x * width, top + y * height],
            reach: reach.map(|side| (side / 2.0).max(1e-3)),
            sin,
            cos,
            far: 4.0 * (width + height) + 1.0,
        }
    }

    /// Moves a form that reaches from -1 to 1 in both directions to its place.
    fn transform(&self) -> Transform {
        let ([x, y], [across, down]) = (self.center, self.reach);
        let (sin, cos) = (self.sin, self.cos);
        Transform::from_row(cos * across, sin * across, -sin * down, cos * down, x, y)
    }
}

/// Whether PDF has no gradient of this form, so that it takes several fills.
/// Ellipses that show what is behind them are only about right.
fn is_in_steps(gradient: &Gradient) -> bool {
    match gradient.shape {
        GradientShape::Around { form, .. } => match form {
            GradientForm::Circle => false,
            GradientForm::Ellipse => gradient.stops.iter().all(|stop| stop.opacity >= 1.0),
            GradientForm::Square | GradientForm::Rectangle => true,
        },
        GradientShape::Linear(_) | GradientShape::Radial(_) => false,
    }
}

/// Draws a gradient whose colours are in ellipses, the largest first. Both
/// halves of an ellipse get shorter by the same length towards the middle.
fn draw_ellipses(stops: &[GradientStop], around: &Around, surface: &mut Surface) {
    /// Control point distance that makes a cubic curve a quarter circle.
    const QUARTER: f32 = 0.552_284_8;
    /// Most ellipses, apart from one for each pair of colours.
    const MOST: usize = 512;
    let most = (MOST / stops.len().max(1)).max(1) as u16;
    let short = around.reach[0].min(around.reach[1]);
    let ([x, y], (sin, cos)) = (around.center, (around.sin, around.cos));
    surface.set_stroke(None);
    surface.push_transform(&Transform::from_row(cos, sin, -sin, cos, x, y));
    let mut draw = |own: Rgb, path: Option<krilla::geom::Path>| {
        surface.set_fill(Some(Fill {
            paint: color(own).into(),
            ..Fill::default()
        }));
        if let Some(path) = path {
            surface.draw_path(&path);
        }
    };
    if let Some(last) = stops.last() {
        let far = around.far;
        let mut path = PathBuilder::new();
        if let Some(all) = Rect::from_ltrb(-far, -far, far, far) {
            path.push_rect(all);
        }
        draw(last.color, path.finish());
    }
    for pair in stops.windows(2).rev() {
        let [start, end] = pair else { continue };
        let (Rgb(r, g, b), Rgb(r2, g2, b2)) = (start.color, end.color);
        let (from, to) = (start.position, end.position);
        let far = [r.abs_diff(r2), g.abs_diff(g2), b.abs_diff(b2)];
        let count = u16::from(far.into_iter().max().unwrap_or(0) / 2).clamp(1, most);
        for step in (0..count).rev() {
            let share = |part: f32| part / f32::from(count);
            let between = |a: u8, b: u8| {
                let share = share(f32::from(step) + 0.5);
                (f32::from(a) + (f32::from(b) - f32::from(a)) * share).round() as u8
            };
            let place = from + (to - from) * share(f32::from(step) + 1.0);
            let [w, h] = around.reach.map(|side| side - (1.0 - place) * short);
            if place <= from || w <= 0.0 || h <= 0.0 {
                continue;
            }
            let (across, down) = (w * QUARTER, h * QUARTER);
            let mut path = PathBuilder::new();
            path.move_to(w, 0.0);
            path.cubic_to(w, down, across, h, 0.0, h);
            path.cubic_to(-across, h, -w, down, -w, 0.0);
            path.cubic_to(-w, -down, -across, -h, 0.0, -h);
            path.cubic_to(across, -h, w, -down, w, 0.0);
            path.close();
            draw(
                Rgb(between(r, r2), between(g, g2), between(b, b2)),
                path.finish(),
            );
        }
    }
    surface.pop();
}

/// Draws a gradient whose colours are in boxes: one from the middle to the left
/// and right, and in front of it one upwards and downwards. All sides of a box
/// are as far from the next one, so that the middle of a wide box is a line.
fn draw_box_gradient(all: &[GradientStop], around: &Around, surface: &mut Surface) {
    let is_opaque = all.iter().all(|stop| stop.opacity >= 1.0);
    let short = around.reach[0].min(around.reach[1]);
    let ([x, y], (sin, cos)) = (around.center, (around.sin, around.cos));
    surface.set_stroke(None);
    surface.push_transform(&Transform::from_row(cos, sin, -sin, cos, x, y));
    for axis in [0, 1] {
        let at = |along: f32, across: f32| match axis {
            0 => (along, across),
            _ => (across, along),
        };
        let reach = around.reach[axis];
        // Half the length of the line in the middle.
        let [middle, beside] = [reach - short, around.reach[1 - axis] - short];
        // Both halves have the same colours, starting in the middle.
        let stop = |own: &GradientStop, side: f32| Stop {
            offset: share((1.0 + side * (middle + own.position * short) / reach) / 2.0),
            color: color(own.color).into(),
            opacity: share(own.opacity),
        };
        let first = all.iter().rev().map(|own| stop(own, -1.0));
        let stops = first.chain(all.iter().map(|own| stop(own, 1.0))).collect();
        let (from, to) = (at(-reach, 0.0), at(reach, 0.0));
        surface.set_fill(Some(Fill {
            paint: LinearGradient {
                x1: from.0,
                y1: from.1,
                x2: to.0,
                y2: to.1,
                transform: Transform::identity(),
                spread_method: SpreadMethod::Pad,
                stops,
                anti_alias: false,
            }
            .into(),
            ..Fill::default()
        }));
        let far = around.far;
        let mut path = PathBuilder::new();
        let mut add = |corners: [(f32, f32); 4]| {
            for (index, (x, y)) in corners.into_iter().enumerate() {
                match index {
                    0 => path.move_to(x, y),
                    _ => path.line_to(x, y),
                }
            }
            path.close();
        };
        // What is behind goes on under the other one, so that no gap shows.
        if axis == 0 && is_opaque {
            add([(-far, -far), (far, -far), (far, far), (-far, far)]);
        } else {
            for side in [-1.0, 1.0] {
                add([
                    at(side * middle, -beside),
                    at(side * (middle + far), -beside - far),
                    at(side * (middle + far), beside + far),
                    at(side * middle, beside),
                ]);
            }
        }
        if let Some(path) = path.finish() {
            surface.draw_path(&path);
        }
    }
    surface.pop();
}

/// Width of the lines of a hatch in points, that of LibreOffice. On screens,
/// the thinnest lines there are would look like a dark area.
const HATCH_LINE: f32 = 0.1;

/// Draws the lines of a hatch over an area, as `GeoTexSvxHatch` in LibreOffice.
fn draw_hatch(hatch: &Hatch, area: Area, surface: &mut Surface) -> Option<()> {
    let [left, top, width, height] = [area.x, area.y, area.width, area.height].map(|v| v / 20.0);
    if let Some(back) = hatch.back {
        let mut path = PathBuilder::new();
        path.push_rect(Rect::from_xywh(left, top, width, height)?);
        surface.set_stroke(None);
        surface.set_fill(Some(Fill {
            paint: color(back).into(),
            ..Fill::default()
        }));
        surface.draw_path(&path.finish()?);
    }
    let mut path = PathBuilder::new();
    for angle in &hatch.angles {
        let (sin, cos) = angle.to_radians().sin_cos();
        // The turned rectangle around the area.
        let long = width * cos.abs() + height * sin.abs();
        let high = height * cos.abs() + width * sin.abs();
        let distance = (hatch.distance / 20.0).max(high / MAX_TILES);
        let at = |x: f32, y: f32| {
            (
                left + width / 2.0 + x * cos - y * sin,
                top + height / 2.0 + x * sin + y * cos,
            )
        };
        let count = if distance > 0.0 { high / distance } else { 0.0 };
        for index in 1..=count as i32 {
            let y = index as f32 * distance - high / 2.0;
            let (from, to) = (at(-long / 2.0, y), at(long / 2.0, y));
            path.move_to(from.0, from.1);
            path.line_to(to.0, to.1);
        }
    }
    let path = path.finish()?;
    surface.set_fill(None);
    surface.set_stroke(Some(Stroke {
        paint: color(hatch.color).into(),
        width: HATCH_LINE,
        ..Stroke::default()
    }));
    surface.draw_path(&path);
    Some(())
}

/// Draws one repetition of a pattern.
fn pattern(squares: &Squares, transform: Transform, surface: &mut Surface) -> Option<Pattern> {
    let size = 8.0 * SQUARE;
    let mut builder = surface.stream_builder();
    let mut tile = builder.surface();
    let mut draw = |paint: Rgb, [x, y, width, height]: [f32; 4]| {
        let mut path = PathBuilder::new();
        path.push_rect(Rect::from_xywh(x, y, width, height)?);
        tile.set_fill(Some(Fill {
            paint: color(paint).into(),
            ..Fill::default()
        }));
        tile.draw_path(&path.finish()?);
        Some(())
    };
    draw(squares.back, [0.0, 0.0, size, size])?;
    for (y, row) in squares.rows.iter().enumerate() {
        let mut x = 0;
        while x < 8 {
            // Squares side by side are one rectangle, which has no seams.
            let rest = row << x;
            let width = rest.leading_ones();
            if width == 0 {
                x += rest.leading_zeros().max(1);
                continue;
            }
            let [left, top, width] = [x as f32, y as f32, width as f32].map(|v| v * SQUARE);
            draw(squares.front, [left, top, width, SQUARE])?;
            x += rest.leading_ones();
        }
    }
    tile.finish();
    Some(Pattern {
        stream: builder.finish(),
        transform,
        width: size,
        height: size,
    })
}

/// The fill of a path; pictures are drawn separately.
fn interior(
    fill: &Interior,
    area: Area,
    path: &[PathCommand],
    surface: &mut Surface,
) -> Option<Fill> {
    let paint: Color = match &fill.paint {
        Paint::Solid(solid) => color(*solid).into(),
        Paint::Picture(..) | Paint::Hatch(_) => return None,
        Paint::Pattern(squares) => {
            let bounds = bounds(area, path);
            let (x, y) = (bounds.x / 20.0, bounds.y / 20.0);
            pattern(squares, Transform::from_translate(x, y), surface)?.into()
        }
        Paint::Gradient(gradient) if is_in_steps(gradient) => return None,
        Paint::Gradient(gradient) => {
            let stops = gradient.stops.iter().map(|stop| Stop {
                offset: share(stop.position),
                color: color(stop.color).into(),
                opacity: share(stop.opacity),
            });
            let stops = stops.collect();
            let bounds = bounds(area, path);
            let (width, height) = (bounds.width / 20.0, bounds.height / 20.0);
            let (left, top) = (bounds.x / 20.0, bounds.y / 20.0);
            let at = |x: f32, y: f32| (left + x * width, top + y * height);
            match gradient.shape {
                GradientShape::Around {
                    center,
                    form,
                    angle,
                } => {
                    let around = Around::new(bounds, center, form, angle);
                    RadialGradient {
                        fx: 0.0,
                        fy: 0.0,
                        fr: 0.0,
                        cx: 0.0,
                        cy: 0.0,
                        cr: 1.0,
                        transform: around.transform(),
                        spread_method: SpreadMethod::Pad,
                        stops,
                        anti_alias: false,
                    }
                    .into()
                }
                GradientShape::Linear(degrees) => {
                    // The line is just long enough to reach the corners.
                    let (sin, cos) = degrees.to_radians().sin_cos();
                    let reach = (width * cos.abs() + height * sin.abs()) / 2.0;
                    let (x, y) = at(0.5, 0.5);
                    LinearGradient {
                        x1: x - cos * reach,
                        y1: y - sin * reach,
                        x2: x + cos * reach,
                        y2: y + sin * reach,
                        transform: Transform::identity(),
                        spread_method: SpreadMethod::Pad,
                        stops,
                        anti_alias: false,
                    }
                    .into()
                }
                GradientShape::Radial([x, y]) => {
                    let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
                    let reach = (x.max(1.0 - x) * width).hypot(y.max(1.0 - y) * height);
                    let (x, y) = at(x, y);
                    RadialGradient {
                        fx: x,
                        fy: y,
                        fr: 0.0,
                        cx: x,
                        cy: y,
                        cr: reach,
                        transform: Transform::identity(),
                        spread_method: SpreadMethod::Pad,
                        stops,
                        anti_alias: false,
                    }
                    .into()
                }
            }
        }
    };
    Some(Fill {
        paint,
        opacity: share(fill.opacity),
        rule: rule(fill.even_odd),
    })
}

/// Applies `inner` before `outer`.
fn concat(outer: &[f32; 6], inner: &[f32; 6]) -> [f32; 6] {
    let [a, b, c, d, e, f] = *outer;
    let [p, q, r, s, t, u] = *inner;
    [
        a * p + c * q,
        b * p + d * q,
        a * r + c * s,
        b * r + d * s,
        a * t + c * u + e,
        b * t + d * u + f,
    ]
}

/// The upright rectangle around an area after a transformation.
fn turned_box(area: Area, [a, b, c, d, e, f]: &[f32; 6]) -> Area {
    let (right, bottom) = (area.x + area.width, area.y + area.height);
    let corners = [
        [area.x, area.y],
        [right, area.y],
        [area.x, bottom],
        [right, bottom],
    ];
    around(corners.map(|[x, y]| [a * x + c * y + e, b * x + d * y + f]))
}

/// The rectangle around the points of a path.
fn bounds(area: Area, path: &[PathCommand]) -> Area {
    let points = path.iter().flat_map(|step| match *step {
        PathCommand::Move(p) | PathCommand::Line(p) => vec![p],
        PathCommand::Curve(a, b, c) => vec![a, b, c],
        PathCommand::Close => vec![],
    });
    around(points.map(|[x, y]| [area.x + x * area.width, area.y + y * area.height]))
}

fn around(points: impl IntoIterator<Item = [f32; 2]>) -> Area {
    let none = ([f32::MAX; 2], [f32::MIN; 2]);
    let (low, high) = points.into_iter().fold(none, |(low, high), p| {
        (
            [low[0].min(p[0]), low[1].min(p[1])],
            [high[0].max(p[0]), high[1].max(p[1])],
        )
    });
    Area {
        x: low[0],
        y: low[1],
        width: (high[0] - low[0]).max(0.0),
        height: (high[1] - low[1]).max(0.0),
    }
}

/// Keeps a coordinate in the range that `pdf-writer` counts with. It overflows at -2^31.
fn coordinate(value: f32) -> f32 {
    value.clamp(-1e9, 1e9)
}

fn outline(area: Area, steps: &[PathCommand]) -> Option<krilla::geom::Path> {
    let at = |[x, y]: [f32; 2]| {
        let (x, y) = (area.x + x * area.width, area.y + y * area.height);
        (coordinate(x / 20.0), coordinate(y / 20.0))
    };
    let mut path = PathBuilder::new();
    // Without a start, which damaged files can lack, the PDF would be invalid.
    if !matches!(steps.first(), Some(PathCommand::Move(_))) {
        let (x, y) = at([0.0; 2]);
        path.move_to(x, y);
    }
    for command in steps {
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
    path.finish()
}
