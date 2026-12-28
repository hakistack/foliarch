//! SVG images, which become pages of small PDF files, so that they stay sharp. Files that follow
//! a standard cannot contain those of others, so that the images are drawn on their pages.
//!
//! `usvg` reads them and turns their text into outlines. How clip paths that PDF does
//! not have become masks follows `krilla-svg` 0.8.1 (MIT or Apache-2.0).

mod cost;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use foliarch_core::{DiagnosticKind, Diagnostics};
use foliarch_layout::{FontId, FontLibrary, FontSet};
use krilla::blend::BlendMode;
use krilla::color::rgb;
use krilla::geom::{Path, PathBuilder, Size, Transform};
use krilla::mask::{Mask, MaskType};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{
    Fill, FillRule, LineCap, LineJoin, LinearGradient, Paint, Pattern, RadialGradient,
    SpreadMethod, Stop, Stroke, StrokeDash,
};
use krilla::surface::Surface;
use krilla::{Document, SerializeSettings};
use usvg::tiny_skia_path::PathSegment;
use usvg::{
    FontData, FontFamily, FontKey, FontResolver, FontStyle, ImageHrefResolver, ImageKind, Node,
    Options, Resolvers, Tree, WriteOptions,
};

/// How deep elements can be inside of others. Real images have less than 50, and drawing
/// takes stack for each.
const MAX_DEPTH: u32 = 200;

/// Longest side of an image, in points.
const MAX_SIDE: f32 = 14_400.0;

/// An SVG image that is ready to be drawn.
#[derive(Clone, Debug)]
pub struct Page {
    /// A PDF file with one page, or an SVG file whose text is outlines.
    pub file: Arc<[u8]>,
    /// Width and height in pixels.
    pub size: [f32; 2],
    /// Whether the image says its size, and not only its coordinates in `viewBox`.
    pub is_sized: bool,
}

/// Whether data is an SVG file.
pub fn is_svg(data: &[u8]) -> bool {
    let start = data.get(..4096).unwrap_or(data);
    let start = String::from_utf8_lossy(start);
    start
        .trim_start_matches(['\u{FEFF}', ' ', '\t', '\r', '\n'])
        .starts_with('<')
        && data.windows(4).any(|tag| tag == b"<svg" || tag == b":svg")
}

/// Reads an SVG image. It never opens other files or addresses. The error says in words
/// why the image cannot be read. `keeps_svg` is for PDF files that follow a standard.
///
/// # Errors
///
/// Fails with an explanation if the image is damaged or asks for too much work.
pub fn read(
    data: &[u8],
    fonts: &FontLibrary,
    max_pixels: u64,
    keeps_svg: bool,
    diagnostics: &mut Diagnostics,
) -> Result<Page, String> {
    let font = Fonts(Mutex::new(Chosen {
        set: FontSet::new(fonts, HashMap::new()),
        ids: Vec::new(),
        diagnostics: Diagnostics::default(),
    }));
    let spent = AtomicU64::new(0);
    // Whether there is still room for an image.
    let spend = |data: &[u8]| {
        let text = std::str::from_utf8(data).map_err(|error| error.to_string())?;
        let own = cost::cost(text)?;
        match spent.fetch_add(own, Ordering::Relaxed).saturating_add(own) {
            0..=cost::MAX_COST => Ok(()),
            _ => Err("it asks for too many shapes".to_owned()),
        }
    };
    spend(data)?;
    let usual = ImageHrefResolver::default_data_resolver();
    let resolvers = Resolvers {
        image_href: ImageHrefResolver {
            // Images inside of it can be SVG images again.
            resolve_data: Box::new(|kind, data, options, resolvers| {
                if is_svg(&data) {
                    spend(&data).ok()?;
                }
                usual(kind, data, options, resolvers)
            }),
            resolve_string: Box::new(|_, _, _| None),
        },
        font: &font,
    };
    let options = Options {
        font_family: "Arial".into(),
        max_depth: MAX_DEPTH,
        ..Options::default()
    };
    let tree = Tree::from_data(data, &options, &resolvers).map_err(|error| error.to_string())?;
    drop(resolvers);
    if spent.into_inner() > cost::MAX_COST {
        return Err("the images inside of it ask for too many shapes".into());
    }
    diagnostics.extend(font.chosen().diagnostics.clone());
    let size = [tree.size().width(), tree.size().height()];
    let is_sized = cost::is_sized(data);
    if keeps_svg {
        let file = tree.to_string(&WriteOptions::default());
        let file = file.into_bytes().into();
        return Ok(Page {
            file,
            size,
            is_sized,
        });
    }
    // A file can claim any size. The page is as large as its shape allows.
    let scale = (MAX_SIDE / size[0].max(size[1])).min(1.0);
    let [width, height] = size.map(|side| (side * scale).max(0.01));
    let settings = PageSettings::from_wh(width, height).ok_or("it has no size")?;
    let mut painter = Painter {
        max_pixels,
        diagnostics,
    };
    // The PDF that it goes into compresses it.
    let mut document = Document::new_with(SerializeSettings {
        compress_content_streams: false,
        ..SerializeSettings::default()
    });
    let mut page = document.start_page_with(settings);
    let mut surface = page.surface();
    surface.push_transform(&Transform::from_scale(scale, scale));
    painter.group(tree.root(), &mut surface);
    surface.pop();
    surface.finish();
    page.finish();
    let file = document.finish().map_err(|error| error.to_string())?;
    Ok(Page {
        file: file.into(),
        size,
        is_sized,
    })
}

/// Reads an image that [`read`] prepared.
pub(crate) fn prepared(file: &[u8]) -> Option<Tree> {
    let options = Options {
        max_depth: 2 * MAX_DEPTH,
        ..Options::default()
    };
    Tree::from_data(file, &options, &Resolvers::default()).ok()
}

/// Draws an image from [`prepared`] in a size.
pub(crate) fn draw(
    tree: &Tree,
    size: Size,
    max_pixels: u64,
    diagnostics: &mut Diagnostics,
    surface: &mut Surface,
) {
    let own = tree.size();
    let scale = [size.width() / own.width(), size.height() / own.height()];
    let mut painter = Painter {
        max_pixels,
        diagnostics,
    };
    let area = krilla::geom::Rect::from_xywh(0.0, 0.0, own.width(), own.height());
    let Some(area) = rectangle(area) else { return };
    surface.push_transform(&Transform::from_scale(scale[0], scale[1]));
    // As on a page of its own, nothing is outside of it.
    surface.push_clip_path(&area, &FillRule::NonZero);
    painter.group(tree.root(), surface);
    surface.pop();
    surface.pop();
}

/// Chooses the fonts of an image as for other text.
struct Fonts<'l>(Mutex<Chosen<'l>>);

struct Chosen<'l> {
    set: FontSet<'l>,
    /// By the number that the reader of the image knows them by.
    ids: Vec<FontId>,
    diagnostics: Diagnostics,
}

impl<'l> Fonts<'l> {
    fn chosen(&self) -> MutexGuard<'_, Chosen<'l>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Chosen<'_> {
    fn key(&mut self, id: FontId) -> FontKey {
        let known = self.ids.iter().position(|own| *own == id);
        let index = known.unwrap_or_else(|| {
            self.ids.push(id);
            self.ids.len() - 1
        });
        FontKey(index as u64)
    }
}

fn is_bold_and_italic(font: &usvg::Font) -> (bool, bool) {
    (font.weight() >= 600, font.style() != FontStyle::Normal)
}

impl FontResolver for Fonts<'_> {
    fn select_font(&self, font: &usvg::Font) -> Option<FontKey> {
        let names = font.families().iter().map(|family| match family {
            FontFamily::Serif => "Times New Roman",
            FontFamily::SansSerif => "Arial",
            FontFamily::Cursive => "Comic Sans MS",
            FontFamily::Fantasy => "Impact",
            FontFamily::Monospace => "Courier New",
            FontFamily::Named(name) => name.as_str(),
        });
        let names: Vec<_> = names.collect();
        let (bold, italic) = is_bold_and_italic(font);
        let chosen = &mut *self.chosen();
        let diagnostics = &mut chosen.diagnostics;
        let id = chosen
            .set
            .select(&names.join(";"), bold, italic, None, diagnostics);
        id.ok().map(|id| chosen.key(id))
    }

    fn select_fallback(&self, c: char, font: &usvg::Font, used: &[FontKey]) -> Option<FontKey> {
        let (bold, italic) = is_bold_and_italic(font);
        let mut chosen = self.chosen();
        let id = chosen.set.fallback(c, bold, italic)?;
        Some(chosen.key(id)).filter(|key| !used.contains(key))
    }

    fn load(&self, FontKey(index): FontKey) -> Option<FontData> {
        let chosen = self.chosen();
        let id = *chosen.ids.get(usize::try_from(index).ok()?)?;
        let face = &chosen.set.get(id).face;
        Some(FontData {
            data: face.data().clone(),
            index: face.index(),
        })
    }
}

struct Painter<'a> {
    max_pixels: u64,
    diagnostics: &'a mut Diagnostics,
}

impl Painter<'_> {
    fn report(&mut self, message: &str) {
        self.diagnostics
            .report(DiagnosticKind::Unsupported, "document.svg", message);
    }

    fn group(&mut self, group: &usvg::Group, surface: &mut Surface) {
        if !group.filters().is_empty() {
            self.report("an SVG image has a filter, such as a blur or shadow, which is left out");
        }
        if group.blend_mode() == usvg::BlendMode::PlusLighter {
            self.report("colours of an SVG image that add up are drawn as the mode `screen`");
        }
        surface.push_transform(&transform(group.transform()));
        let mut pushed = 1;
        if let Some(clip) = group.clip_path() {
            pushed += self.clip(clip, surface);
        }
        if let Some(mask) = group.mask() {
            self.mask(mask, surface);
            pushed += 1;
        }
        let has_blend = group.blend_mode() != usvg::BlendMode::Normal;
        if has_blend {
            surface.push_blend_mode(blend(group.blend_mode()));
            pushed += 1;
        }
        let has_opacity = group.opacity().get() < 1.0;
        if has_opacity {
            surface.push_opacity(share(group.opacity().get()));
            pushed += 1;
        }
        if group.isolate() || group.mask().is_some() || has_blend || has_opacity {
            surface.push_isolated();
            pushed += 1;
        }
        for node in group.children() {
            match node {
                Node::Group(own) => self.group(own, surface),
                Node::Path(path) => self.path(path, surface),
                Node::Image(image) => self.image(image, surface),
                Node::Text(text) => self.group(text.flattened(), surface),
            }
        }
        for _ in 0..pushed {
            surface.pop();
        }
    }

    fn path(&mut self, path: &usvg::Path, surface: &mut Surface) {
        if !path.is_visible() {
            return;
        }
        let mut outline = PathBuilder::new();
        add_steps(path, &Transform::identity(), &mut outline);
        let Some(outline) = outline.finish() else {
            return;
        };
        let fill = path.fill().map(|own| Fill {
            paint: self.paint(own.paint(), surface),
            opacity: share(own.opacity().get()),
            rule: rule(own.rule()),
        });
        let stroke = path.stroke().map(|own| Stroke {
            paint: self.paint(own.paint(), surface),
            width: own.width().get(),
            miter_limit: own.miterlimit().get(),
            line_cap: match own.linecap() {
                usvg::LineCap::Butt => LineCap::Butt,
                usvg::LineCap::Round => LineCap::Round,
                usvg::LineCap::Square => LineCap::Square,
            },
            line_join: match own.linejoin() {
                usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => LineJoin::Miter,
                usvg::LineJoin::Round => LineJoin::Round,
                usvg::LineJoin::Bevel => LineJoin::Bevel,
            },
            opacity: share(own.opacity().get()),
            dash: own.dasharray().map(|parts| StrokeDash {
                array: parts.to_vec(),
                offset: own.dashoffset(),
            }),
        });
        let mut draw = |fill: Option<Fill>, stroke: Option<Stroke>| {
            // A path without either would be drawn in black.
            if fill.is_some() || stroke.is_some() {
                surface.set_fill(fill);
                surface.set_stroke(stroke);
                surface.draw_path(&outline);
                // What is drawn after the image has no outline.
                surface.set_stroke(None);
            }
        };
        match path.paint_order() {
            usvg::PaintOrder::FillAndStroke => draw(fill, stroke),
            usvg::PaintOrder::StrokeAndFill => {
                draw(None, stroke);
                draw(fill, None);
            }
        }
    }

    fn paint(&mut self, paint: &usvg::Paint, surface: &mut Surface) -> Paint {
        match paint {
            usvg::Paint::Color(own) => rgb::Color::new(own.red, own.green, own.blue).into(),
            usvg::Paint::LinearGradient(own) => LinearGradient {
                x1: own.x1(),
                y1: own.y1(),
                x2: own.x2(),
                y2: own.y2(),
                transform: transform(own.transform()),
                spread_method: spread(own.spread_method()),
                stops: stops(own.stops()),
                anti_alias: false,
            }
            .into(),
            usvg::Paint::RadialGradient(own) => RadialGradient {
                fx: own.fx(),
                fy: own.fy(),
                fr: own.fr().get(),
                cx: own.cx(),
                cy: own.cy(),
                cr: own.r().get(),
                transform: transform(own.transform()),
                spread_method: spread(own.spread_method()),
                stops: stops(own.stops()),
                anti_alias: false,
            }
            .into(),
            usvg::Paint::Pattern(own) => {
                let mut stream = surface.stream_builder();
                let mut inner = stream.surface();
                self.group(own.root(), &mut inner);
                inner.finish();
                let area = own.rect();
                let place = usvg::Transform::from_translate(area.x(), area.y());
                Pattern {
                    stream: stream.finish(),
                    transform: transform(own.transform().pre_concat(place)),
                    width: area.width(),
                    height: area.height(),
                }
                .into()
            }
        }
    }

    fn image(&mut self, image: &usvg::Image, surface: &mut Surface) {
        if !image.is_visible() {
            return;
        }
        let data = match image.kind() {
            ImageKind::SVG(tree) => return self.group(tree.root(), surface),
            ImageKind::JPEG(data)
            | ImageKind::PNG(data)
            | ImageKind::GIF(data)
            | ImageKind::WEBP(data) => data,
        };
        let size = Size::from_wh(image.size().width(), image.size().height());
        let decoded = crate::decode(&data.as_slice().into(), self.max_pixels);
        match (decoded, size) {
            (Ok(decoded), Some(size)) => surface.draw_image(decoded, size),
            _ => self.report("an image inside of an SVG image is damaged and was left out"),
        }
    }

    /// Hides what a mask hides.
    fn mask(&mut self, mask: &usvg::Mask, surface: &mut Surface) {
        let mut stream = surface.stream_builder();
        let mut inner = stream.surface();
        let mut pushed = 1;
        if let Some(own) = mask.mask() {
            self.mask(own, &mut inner);
            pushed += 1;
        }
        let area = mask.rect();
        let area =
            krilla::geom::Rect::from_ltrb(area.left(), area.top(), area.right(), area.bottom());
        if let Some(area) = rectangle(area) {
            inner.push_clip_path(&area, &FillRule::NonZero);
        } else {
            pushed -= 1;
        }
        self.group(mask.root(), &mut inner);
        for _ in 0..pushed {
            inner.pop();
        }
        inner.finish();
        let kind = match mask.kind() {
            usvg::MaskType::Luminance => MaskType::Luminosity,
            usvg::MaskType::Alpha => MaskType::Alpha,
        };
        let stream = stream.finish();
        surface.push_mask(Mask::new(stream, kind));
    }

    /// Hides what is outside of a clip path, and returns how much that pushed.
    fn clip(&mut self, clip: &usvg::ClipPath, surface: &mut Surface) -> usize {
        let mut rules = Vec::new();
        if is_plain(clip.root(), &mut rules)
            && let [first, more @ ..] = &rules[..]
            // Outlines that overlap would cut holes into each other.
            && (more.is_empty() || !rules.contains(&FillRule::EvenOdd))
        {
            let outer = clip
                .clip_path()
                .map_or(0, |outer| self.clip(outer, surface));
            let mut outline = PathBuilder::new();
            add_outlines(clip.root(), clip.transform(), &mut outline);
            let Some(outline) = outline.finish().or_else(|| rectangle(None)) else {
                return outer;
            };
            surface.push_clip_path(&outline, first);
            return outer + 1;
        }
        let mut stream = surface.stream_builder();
        let mut inner = stream.surface();
        let outer = clip
            .clip_path()
            .map_or(0, |outer| self.clip(outer, &mut inner));
        inner.push_transform(&transform(clip.transform()));
        self.group(clip.root(), &mut inner);
        for _ in 0..=outer {
            inner.pop();
        }
        inner.finish();
        let stream = stream.finish();
        surface.push_mask(Mask::new(stream, MaskType::Alpha));
        1
    }
}

/// Whether a clip path consists of outlines alone, whose rules it collects.
fn is_plain(group: &usvg::Group, rules: &mut Vec<FillRule>) -> bool {
    group.children().iter().all(|node| match node {
        Node::Group(own) => own.clip_path().is_none() && is_plain(own, rules),
        Node::Path(path) => {
            let own = path
                .fill()
                .map_or(usvg::FillRule::NonZero, usvg::Fill::rule);
            rules.push(rule(own));
            true
        }
        Node::Text(text) => is_plain(text.flattened(), rules),
        Node::Image(_) => true,
    })
}

fn add_outlines(group: &usvg::Group, outer: usvg::Transform, out: &mut PathBuilder) {
    for node in group.children() {
        match node {
            Node::Group(own) => add_outlines(own, outer.pre_concat(own.transform()), out),
            Node::Path(path) if path.is_visible() => add_steps(path, &transform(outer), out),
            Node::Text(text) => add_outlines(text.flattened(), outer, out),
            Node::Path(_) | Node::Image(_) => {}
        }
    }
}

fn add_steps(path: &usvg::Path, own: &Transform, out: &mut PathBuilder) {
    let (sx, ky, kx, sy, tx, ty) = (own.sx(), own.ky(), own.kx(), own.sy(), own.tx(), own.ty());
    let map = |point: usvg::tiny_skia_path::Point| {
        let (x, y) = (point.x, point.y);
        (
            crate::coordinate(sx * x + kx * y + tx),
            crate::coordinate(ky * x + sy * y + ty),
        )
    };
    for step in path.data().segments() {
        match step {
            PathSegment::MoveTo(to) => {
                let (x, y) = map(to);
                out.move_to(x, y);
            }
            PathSegment::LineTo(to) => {
                let (x, y) = map(to);
                out.line_to(x, y);
            }
            PathSegment::QuadTo(control, to) => {
                let ((a, b), (x, y)) = (map(control), map(to));
                out.quad_to(a, b, x, y);
            }
            PathSegment::CubicTo(first, second, to) => {
                let ((a, b), (c, d), (x, y)) = (map(first), map(second), map(to));
                out.cubic_to(a, b, c, d, x, y);
            }
            PathSegment::Close => out.close(),
        }
    }
}

/// The outline of an area, or one without any.
fn rectangle(area: Option<krilla::geom::Rect>) -> Option<Path> {
    let area = area.or_else(|| krilla::geom::Rect::from_ltrb(0.0, 0.0, 1e-3, 1e-3));
    let mut outline = PathBuilder::new();
    if let Some(area) = area {
        outline.push_rect(area);
    }
    outline.finish()
}

fn transform(own: usvg::Transform) -> Transform {
    Transform::from_row(own.sx, own.ky, own.kx, own.sy, own.tx, own.ty)
}

fn share(part: f32) -> NormalizedF32 {
    NormalizedF32::new(part.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE)
}

fn rule(own: usvg::FillRule) -> FillRule {
    match own {
        usvg::FillRule::NonZero => FillRule::NonZero,
        usvg::FillRule::EvenOdd => FillRule::EvenOdd,
    }
}

fn spread(own: usvg::SpreadMethod) -> SpreadMethod {
    match own {
        usvg::SpreadMethod::Pad => SpreadMethod::Pad,
        usvg::SpreadMethod::Reflect => SpreadMethod::Reflect,
        usvg::SpreadMethod::Repeat => SpreadMethod::Repeat,
    }
}

fn stops(own: &[usvg::Stop]) -> Vec<Stop> {
    let stops = own.iter().map(|stop| {
        let color = stop.color();
        Stop {
            offset: share(stop.offset().get()),
            color: rgb::Color::new(color.red, color.green, color.blue).into(),
            opacity: share(stop.opacity().get()),
        }
    });
    stops.collect()
}

fn blend(own: usvg::BlendMode) -> BlendMode {
    match own {
        usvg::BlendMode::Normal => BlendMode::Normal,
        usvg::BlendMode::Multiply => BlendMode::Multiply,
        // PDF does not have the second one.
        usvg::BlendMode::Screen | usvg::BlendMode::PlusLighter => BlendMode::Screen,
        usvg::BlendMode::Overlay => BlendMode::Overlay,
        usvg::BlendMode::Darken => BlendMode::Darken,
        usvg::BlendMode::Lighten => BlendMode::Lighten,
        usvg::BlendMode::ColorDodge => BlendMode::ColorDodge,
        usvg::BlendMode::ColorBurn => BlendMode::ColorBurn,
        usvg::BlendMode::HardLight => BlendMode::HardLight,
        usvg::BlendMode::SoftLight => BlendMode::SoftLight,
        usvg::BlendMode::Difference => BlendMode::Difference,
        usvg::BlendMode::Exclusion => BlendMode::Exclusion,
        usvg::BlendMode::Hue => BlendMode::Hue,
        usvg::BlendMode::Saturation => BlendMode::Saturation,
        usvg::BlendMode::Color => BlendMode::Color,
        usvg::BlendMode::Luminosity => BlendMode::Luminosity,
    }
}
