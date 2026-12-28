//! Turns shapes of the file into drawings.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::drawing::{
    Drawing, DrawingContent, Fill, Gradient, GradientShape, GradientStop, GroupItem, Halo, LineCap,
    LineEnd, Paint, Pattern, Shape as Outlines, Stroke, TextBox, TextFit, Tiling, Warp,
};
use foliarch_core::geometry;
use foliarch_core::word::{Alignment, Block, CellAlign, Rgb, RunProps, TextDirection};
use foliarch_core::{DiagnosticKind, Diagnostics, Limits, Twips};
use foliarch_image::{Recolor, StoredImage};

use crate::bytes::{i32_at, u32_at};
use crate::outline;
use crate::records::{
    FILL_BACK_COLOR, FILL_COLOR, FILL_SWITCHES, LINE_COLOR, LINE_SWITCHES, Properties,
    SHADOW_COLOR, Shape, picture_file, stored_picture,
};

/// Items of vector images that a document can have in all.
const MAX_IMAGE_ITEMS: usize = 10_000_000;
/// Room for the shapes of a document: each takes some, and so does each byte of its
/// points and texts. A small file can show the same shape many times.
const MAX_SHAPE_SPACE: usize = 40_000_000;
const SHAPE_SPACE: usize = 100;
/// Longest side of an object. Word allows 22 inches.
pub const MAX_SIDE: i32 = 20 * 1440 * 4;

/// Number of the geometry of pictures.
pub const PICTURE_FRAME: u16 = 75;
const LINE: u16 = 20;

/// Numbers of properties.
const ROTATION: u16 = 0x04;
const TEXT_SWITCHES: u16 = 0xBF;
const WORD_ART_SWITCHES: u16 = 0xFF;
/// Number of a picture among those of the document.
pub const PICTURE: u16 = 0x104;
const PICTURE_SWITCHES: u16 = 0x13F;
const SHADOW_SWITCHES: u16 = 0x23F;
const DEPTH_SWITCHES: u16 = 0x2BF;

/// A reader for documents with shapes.
pub trait Host<'a> {
    /// What draws the shapes.
    fn painter(&mut self) -> &mut Painter<'a>;

    /// Whether text turns with its shape.
    fn turns_text(&self) -> bool {
        false
    }

    /// The text of a shape. `area` is the part of its box that is for text.
    fn text(&mut self, shape: &Shape<'a>, area: [f32; 4]) -> Option<TextBox>;

    /// What a shape shows if the program does not draw it as a shape, such as a
    /// chart.
    fn content(&mut self, _shape: &Shape<'a>, _size: [Twips; 2]) -> Option<DrawingContent> {
        None
    }
}

/// Reads a shape, picture or group of this size with its flips and rotation.
pub fn object<'a, H: Host<'a>>(host: &mut H, shape: &Shape<'a>, size: [Twips; 2]) -> Drawing {
    let properties = &shape.properties;
    if !host.painter().take_space(properties) {
        let nothing = DrawingContent::Shape(Outlines::default());
        return Drawing::new(nothing, size[0], size[1]);
    }
    let content = if let Some(own) = host.content(shape, size) {
        own
    } else if shape.is_group() {
        group(host, shape, size)
    } else if properties.get(PICTURE).is_some() {
        let index = properties.get(PICTURE).unwrap_or(0) as usize;
        let painter = host.painter();
        let entry = painter.pictures.get(index.wrapping_sub(1));
        let record = entry.and_then(|entry| stored_picture(entry, painter.outside));
        painter.picture_content(shape, properties.data(PICTURE).or(record), size)
    } else {
        outlines(host, shape, size)
    };
    if host.turns_text() {
        let mut out = Drawing::new(content, size[0], size[1]);
        out.mirror(shape.mirror(), true);
        out.rotation = rotation(shape);
        return out;
    }
    turned(content, shape, size)
}

/// Degrees by which a shape is turned clockwise after its flips. The file has
/// them the other way round.
fn rotation(shape: &Shape) -> f32 {
    let angle = shape.properties.fixed(ROTATION).unwrap_or(0.0) % 360.0;
    let [horizontal, vertical] = shape.mirror();
    if horizontal == vertical {
        angle
    } else {
        -angle
    }
}

/// Fits a gradient to its shape. It keeps its direction on the page while the
/// shape turns, unless the shape says otherwise (`fUseShapeAnchor` in MS-ODRAW
/// 2.3.7.43).
fn fitted(mut fill: Fill, shape: &Shape) -> Fill {
    /// Number of an ellipse.
    const ELLIPSE: u16 = 3;
    let turns = shape.properties.switch(FILL_SWITCHES, 5) == Some(true);
    if let Paint::Gradient(gradient) = &mut fill.paint {
        match &mut gradient.shape {
            GradientShape::Linear(angle) if !turns => *angle -= rotation(shape),
            // The last colour is at the outline, and not at the corners of the
            // box around it.
            GradientShape::Radial(_) if shape.kind == ELLIPSE => {
                for stop in &mut gradient.stops {
                    stop.position *= std::f32::consts::FRAC_1_SQRT_2;
                }
            }
            _ => {}
        }
    }
    fill
}

fn group<'a, H: Host<'a>>(host: &mut H, shape: &Shape<'a>, size: [Twips; 2]) -> DrawingContent {
    let space = shape.space.or(shape.place).unwrap_or_default();
    let space = space.map(f64::from);
    let scale = [0, 1].map(|axis| {
        let own = space[axis + 2] - space[axis];
        match own > 0.0 {
            true => f64::from(size[axis].0) / own,
            false => 1.0,
        }
    });
    let mut items = Vec::new();
    for member in &shape.members {
        let Some(place) = member.place else {
            continue;
        };
        if host.painter().is_exhausted() {
            break;
        }
        let edge = |i: usize| {
            let axis = i % 2;
            let edge = (f64::from(place[i]) - space[axis]) * scale[axis];
            edge.clamp(-1e6, 1e6).round() as i32
        };
        let edges = [edge(0), edge(1), edge(2), edge(3)];
        let [x, y, width, height] = upright(edges, &member.properties);
        let drawing = object(host, member, [width, height]);
        items.push(GroupItem { x, y, drawing });
    }
    DrawingContent::Group(items)
}

/// A shape with its geometry and text.
fn outlines<'a, H: Host<'a>>(host: &mut H, shape: &Shape<'a>, size: [Twips; 2]) -> DrawingContent {
    let properties = &shape.properties;
    let painter = host.painter();
    if properties.switch(DEPTH_SWITCHES, 3) == Some(true) {
        painter.approximated("art.depth", "a shape with depth is drawn flat");
    }
    let halos: Vec<_> = shadow(properties).into_iter().collect();
    // Shapes without an area are not filled.
    let is_open = matches!(shape.kind, 19 | LINE | 32..=40 | 85..=88 | 185 | 186);
    let fill = match properties.switch(FILL_SWITCHES, 4) {
        Some(false) => None,
        None if is_open => None,
        _ if matches!(shape.kind, LINE | 32..=40) => None,
        _ => painter.fill(properties),
    };
    let fill = fill.map(|fill| fitted(fill, shape));
    let line = match properties.switch(LINE_SWITCHES, 3) {
        Some(false) => (None, [None; 2]),
        _ => painter.line(properties),
    };
    if let Some(text) = properties.text(0xC0) {
        return painter.word_art(shape, size, &text, fill, line.0, halos);
    }
    let geometry = outline::read(shape, size).unwrap_or_else(|| {
        painter.approximated(
            "art.geometry",
            "a shape of an unknown type is drawn as a rectangle",
        );
        geometry::rectangle()
    });
    let text = host.text(shape, geometry.text);
    DrawingContent::Shape(Outlines {
        outlines: geometry.outlines(fill.as_ref(), line),
        text,
        halos,
    })
}

/// A box in a shape for some text, with the place that the shape gives it.
pub fn text_box(properties: &Properties, area: [f32; 4], blocks: Arc<[Block]>) -> TextBox {
    let anchor = properties.get(0x87).unwrap_or(0);
    TextBox {
        blocks,
        before: Vec::new(),
        continues: false,
        area,
        insets: insets(properties),
        direction: text_direction(properties),
        stays_upright: false,
        rotation: 0.0,
        clips: false,
        align: match anchor {
            1 | 4 => CellAlign::Center,
            2 | 5 | 7 | 9 => CellAlign::Bottom,
            _ => CellAlign::Top,
        },
        place: matches!(anchor, 3..=5 | 8 | 9).then_some(Alignment::Center),
        columns: None,
        fit: TextFit::growing(properties.switch(TEXT_SWITCHES, 1) == Some(true)),
        color: None,
        warp: None,
    }
}

/// Draws what does not depend on the program.
#[derive(Debug)]
pub struct Painter<'a> {
    /// Entries for the pictures of the document.
    pub pictures: Vec<&'a [u8]>,
    /// The stream with the pictures that do not follow their entry.
    outside: &'a [u8],
    /// Background of what is drawn, if it is known.
    pub behind: Option<DrawingContent>,
    limits: &'a Limits,
    /// Images by the place of their record, `None` for damaged ones.
    images: HashMap<usize, Option<StoredImage>>,
    image_items: usize,
    image_bytes: u64,
    recolor_pixels: u64,
    shape_space: usize,
    /// What could not be drawn as the document says.
    pub diagnostics: Diagnostics,
}

impl<'a> Painter<'a> {
    /// A painter for the pictures of a document. Those that do not follow their
    /// entry are in the bytes `outside`.
    pub fn new(pictures: Vec<&'a [u8]>, outside: &'a [u8], limits: &'a Limits) -> Self {
        Self {
            pictures,
            outside,
            behind: None,
            limits,
            images: HashMap::new(),
            image_items: MAX_IMAGE_ITEMS,
            image_bytes: limits.max_expanded_bytes,
            recolor_pixels: limits.max_image_pixels.saturating_mul(4),
            shape_space: MAX_SHAPE_SPACE,
            diagnostics: Diagnostics::default(),
        }
    }

    fn unsupported(&mut self, code: &'static str, message: impl Into<String>) {
        let kind = DiagnosticKind::Unsupported;
        self.diagnostics.report(kind, code, message);
    }

    fn approximated(&mut self, code: &'static str, message: impl Into<String>) {
        let kind = DiagnosticKind::Approximated;
        self.diagnostics.report(kind, code, message);
    }

    /// Whether the document has more shapes than can be drawn.
    pub fn is_exhausted(&self) -> bool {
        self.shape_space == 0
    }

    /// Makes room for a shape. Returns `false` if there is none.
    fn take_space(&mut self, properties: &Properties) -> bool {
        /// Points, how they are joined, those for wrapping, and text along a shape.
        const LONG: [u16; 4] = [0x145, 0x146, 0x383, 0xC0];
        if self.is_exhausted() {
            return false;
        }
        let sizes = LONG.map(|number| properties.data(number).map_or(0, <[u8]>::len));
        let size = SHAPE_SPACE + sizes.iter().sum::<usize>();
        self.shape_space = self.shape_space.saturating_sub(size);
        if self.is_exhausted() {
            let message = "the shapes of a document are too complex; the rest was left out";
            self.unsupported("art.shape", message);
        }
        !self.is_exhausted()
    }

    /// The image whose record is given, with the line and fill of its shape.
    pub fn picture_content(
        &mut self,
        shape: &Shape<'a>,
        record: Option<&'a [u8]>,
        size: [Twips; 2],
    ) -> DrawingContent {
        let properties = &shape.properties;
        let image = match record {
            Some(record) => self.image(record, picture_file),
            None => {
                self.unsupported(
                    "art.missing-image",
                    "an image that is not in the document was dropped",
                );
                None
            }
        };
        let edge = |number| properties.fixed(number).unwrap_or(0.0).clamp(-1.0, 0.99);
        // Left, top, right and bottom.
        let crop = [edge(0x102), edge(0x100), edge(0x103), edge(0x101)];
        let image = image.map(|image| {
            let colors = recolors(properties);
            match colors.is_empty() {
                true => image,
                false => self.recolored(image, &colors),
            }
        });
        let mut content = image.map_or_else(
            || DrawingContent::Shape(Outlines::default()),
            |image| image.content(crop),
        );
        // Pictures only have the line and fill that they ask for.
        let fill = match properties.switch(FILL_SWITCHES, 4) {
            Some(true) => self.fill(properties),
            _ => None,
        };
        let line = match properties.switch(LINE_SWITCHES, 3) {
            Some(true) => self.line(properties),
            _ => (None, [None; 2]),
        };
        let mut layers = Vec::new();
        let [width, height] = size;
        let mut layer = |content| {
            layers.push(GroupItem {
                x: Twips::ZERO,
                y: Twips::ZERO,
                drawing: Drawing::new(content, width, height),
            });
        };
        let halos: Vec<_> = shadow(properties).into_iter().collect();
        if fill.is_none() && !halos.is_empty() {
            self.unsupported("art.shadow", "the shadow of a picture was left out");
        }
        if fill.is_none() && line.0.is_none() {
            return content;
        }
        let outline = |fill: Option<&Fill>, line, halos| {
            DrawingContent::Shape(Outlines {
                outlines: geometry::rectangle().outlines(fill, line),
                text: None,
                halos,
            })
        };
        if fill.is_some() {
            layer(outline(fill.as_ref(), (None, [None; 2]), halos));
        }
        layer(std::mem::replace(
            &mut content,
            DrawingContent::Group(Vec::new()),
        ));
        if line.0.is_some() {
            layer(outline(None, line, Vec::new()));
        }
        DrawingContent::Group(layers)
    }

    /// Converts the image in a record, once for all its uses.
    pub fn image(
        &mut self,
        record: &'a [u8],
        unpack: fn(&[u8], &mut u64) -> Result<Vec<u8>, String>,
    ) -> Option<StoredImage> {
        let key = record.as_ptr().addr();
        let known = self.images.get(&key).cloned();
        let image = known.unwrap_or_else(|| {
            let limits = self.limits;
            let data = unpack(record, &mut self.image_bytes);
            let image = data.and_then(|data| StoredImage::new(data, limits, &mut self.diagnostics));
            let image = match image {
                // No backend draws anything else.
                Ok(StoredImage::File(data)) if foliarch_image::natural_size(&data).is_none() => {
                    Err("its format is not known".to_owned())
                }
                other => other,
            };
            let image = image.map_err(|error| {
                let message = format!("an image was left out: {error}");
                self.unsupported("art.image", message);
            });
            let image = image.ok();
            self.images.insert(key, image.clone());
            image
        })?;
        let Some(left) = self.image_items.checked_sub(image.weight()) else {
            self.unsupported(
                "art.image",
                "the vector images of a document are too complex; some were left out",
            );
            return None;
        };
        self.image_items = left;
        Some(image)
    }

    fn recolored(&mut self, image: StoredImage, colors: &[Recolor]) -> StoredImage {
        let limits = self.limits;
        let changed = match &image {
            StoredImage::File(data) => {
                foliarch_image::recolor(data, colors, limits, &mut self.recolor_pixels)
            }
            StoredImage::Canvas(..) => Err("it is a vector image".into()),
        };
        match changed {
            Ok(data) => StoredImage::File(data.into()),
            Err(error) => {
                let message = format!("an image keeps its own colours: {error}");
                self.approximated("art.image-effect", message);
                image
            }
        }
    }

    /// Text that follows the outline of a shape.
    fn word_art(
        &mut self,
        shape: &Shape,
        size: [Twips; 2],
        text: &str,
        fill: Option<Fill>,
        line: Option<Stroke>,
        halos: Vec<Halo>,
    ) -> DrawingContent {
        let properties = &shape.properties;
        let guides = outline::text_guides(shape, size).unwrap_or_else(|| {
            self.approximated(
                "art.word-art",
                "text that follows a shape is drawn on straight lines",
            );
            outline::straight()
        });
        let is_on = |bit| properties.switch(WORD_ART_SWITCHES, bit) == Some(true);
        let font = properties.text(0xC5);
        let props = RunProps {
            font: font.clone(),
            font_east_asia: font.clone(),
            font_complex: font,
            bold: Some(is_on(5)),
            italic: Some(is_on(4)),
            ..Default::default()
        };
        let alignment = match properties.get(0xC2) {
            Some(2) => Alignment::Start,
            Some(3) => Alignment::End,
            _ => Alignment::Center,
        };
        let warp = Warp {
            guides,
            keeps_size: false,
            fill: Some(fill),
            stroke: line,
        };
        // Lines end with either character.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        DrawingContent::Shape(Outlines {
            outlines: Vec::new(),
            text: Some(TextBox::word_art(&text, &props, alignment, warp)),
            halos,
        })
    }

    /// The picture that fills a shape.
    fn fill_picture(&mut self, properties: &Properties<'a>) -> Option<DrawingContent> {
        let index = properties.get(0x186).unwrap_or(0) as usize;
        let entry = self.pictures.get(index.wrapping_sub(1));
        let record = entry.and_then(|entry| stored_picture(entry, self.outside));
        let record = properties.data(0x186).or(record)?;
        Some(self.image(record, picture_file)?.content([0.0; 4]))
    }

    /// The background of a slide, which has the properties of a shape.
    pub fn background(&mut self, properties: &Properties<'a>) -> Option<DrawingContent> {
        if properties.get(0x180) == Some(3)
            && let Some(canvas @ DrawingContent::Canvas(_)) = self.fill_picture(properties)
        {
            return Some(canvas);
        }
        self.fill(properties).map(Into::into)
    }

    /// The interior of a shape that shows the background and not what lies
    /// between.
    fn behind(&mut self) -> Option<Fill> {
        let DrawingContent::Shape(shape) = self.behind.as_ref()? else {
            return None;
        };
        let fill = shape.outlines.first()?.fill.clone()?;
        if matches!(fill.paint, Paint::Solid(_)) {
            return Some(fill);
        }
        let message = "a shape that shows the background is drawn without an interior";
        self.approximated("art.fill", message);
        None
    }

    /// The interior of a shape.
    pub fn fill(&mut self, properties: &Properties<'a>) -> Option<Fill> {
        let color = properties.color(FILL_COLOR).unwrap_or(Rgb(255, 255, 255));
        let back = properties.color(FILL_BACK_COLOR);
        let back = back.unwrap_or(Rgb(255, 255, 255));
        let share = |number| properties.fixed(number).unwrap_or(1.0).clamp(0.0, 1.0);
        let opacity = share(0x182);
        let solid = Fill {
            opacity,
            ..color.into()
        };
        match properties.get(0x180).unwrap_or(0) {
            0 => Some(solid),
            kind @ 1..=3 => {
                let content = self.fill_picture(properties);
                let Some(DrawingContent::Picture(picture)) = content else {
                    let message = "a picture that fills a shape is drawn in one colour";
                    self.approximated("art.fill", message);
                    return Some(solid);
                };
                let squares = (kind == 1)
                    .then(|| foliarch_image::squares(&picture.data))
                    .flatten();
                let paint = match squares {
                    Some(rows) => Paint::Pattern(Pattern {
                        rows,
                        front: color,
                        back,
                    }),
                    None => {
                        let natural = foliarch_image::natural_size(&picture.data);
                        let tiling = natural.filter(|_| kind != 3).map(Tiling::new);
                        Paint::Picture(picture, tiling)
                    }
                };
                Some(Fill {
                    paint,
                    opacity,
                    even_odd: false,
                })
            }
            9 => self.behind(),
            kind => {
                let stop = |position: f32, color, opacity| GradientStop {
                    position: position.clamp(0.0, 1.0),
                    color,
                    opacity,
                };
                let back_opacity = share(0x184);
                let mut stops = Vec::new();
                let more = properties
                    .list(0x197)
                    .into_iter()
                    .flat_map(|(list, _)| list);
                for entry in more.take(100) {
                    let position = i32_at(entry, 4).unwrap_or(0) as f32 / 65536.0;
                    let color = u32_at(entry, 0).and_then(|value| properties.resolve(value, 0));
                    if let Some(color) = color
                        && (0.0..=1.0).contains(&position)
                    {
                        let opacity = opacity + (back_opacity - opacity) * position;
                        stops.push(stop(position, color, opacity));
                    }
                }
                stops.sort_by(|a, b| a.position.total_cmp(&b.position));
                // The list knows the exact colours of the ends if it has them.
                if stops.first().is_none_or(|first| first.position > 0.0) {
                    stops.insert(0, stop(0.0, color, opacity));
                }
                if stops.last().is_none_or(|last| last.position < 1.0) {
                    stops.push(stop(1.0, back, back_opacity));
                }
                let angle = properties.fixed(0x18B).unwrap_or(0.0) % 360.0;
                let focus = properties.signed(0x18C).unwrap_or(0) as f32 / 100.0;
                // From the edges to a point, or to the middle.
                let center = match kind {
                    5 => Some([0x18D, 0x18E].map(|n| properties.fixed(n).unwrap_or(0.0))),
                    6 => Some([0.5; 2]),
                    _ => None,
                };
                let gradient = Gradient::of_shape(stops, angle, focus, center);
                Some(Fill {
                    paint: Paint::Gradient(gradient),
                    opacity: 1.0,
                    even_odd: false,
                })
            }
        }
    }

    /// The line of a shape and what is at its ends.
    pub fn line(&mut self, properties: &Properties) -> (Option<Stroke>, [Option<LineEnd>; 2]) {
        const DASHES: [&str; 11] = [
            "solid",
            "sysdash",
            "sysdot",
            "sysdashdot",
            "sysdashdotdot",
            "dot",
            "dash",
            "lgdash",
            "dashdot",
            "lgdashdot",
            "lgdashdotdot",
        ];
        if properties.get(0x1CD).is_some_and(|kind| kind != 0) {
            self.approximated(
                "art.line",
                "a line of several parallel ones is drawn as one",
            );
        }
        let color = properties.color(LINE_COLOR).unwrap_or(Rgb(0, 0, 0));
        let width = properties.signed(0x1CB).unwrap_or(9525).max(0);
        let width = (width as f32 / 635.0).min(31_680.0);
        let dash = properties.get(0x1CE).unwrap_or(0) as usize;
        let stroke = Stroke {
            opacity: properties.fixed(0x1C1).unwrap_or(1.0).clamp(0.0, 1.0),
            dash: Stroke::dashes(DASHES.get(dash).unwrap_or(&"solid")).into(),
            cap: match properties.get(0x1D7) {
                Some(0) => LineCap::Round,
                Some(1) => LineCap::Square,
                _ => LineCap::Flat,
            },
            ..Stroke::solid(color, width)
        };
        let has_ends = properties.switch(LINE_SWITCHES, 4) != Some(false);
        let end = |kind, width, length| {
            const KINDS: [&str; 6] = ["none", "triangle", "stealth", "diamond", "oval", "arrow"];
            const SIZES: [&str; 3] = ["sm", "med", "lg"];
            let kind = KINDS.get(properties.get(kind)? as usize)?;
            let size = |number| {
                let size = properties.get(number).unwrap_or(1) as usize;
                SIZES.get(size).copied()
            };
            LineEnd::named(kind, size(width), size(length)).filter(|_| has_ends)
        };
        let ends = [end(0x1D0, 0x1D2, 0x1D3), end(0x1D1, 0x1D4, 0x1D5)];
        (Some(stroke), ends)
    }
}

/// The flips and the rotation of an object. Its text stays upright.
pub fn turned(content: DrawingContent, shape: &Shape, [width, height]: [Twips; 2]) -> Drawing {
    let mut out = Drawing::new(content, width, height);
    out.mirror(shape.mirror(), false);
    out.turned_below_text(rotation(shape))
}

/// Whether a shape is turned so far that the file has the edges of a box with
/// the other sides (`SvxMSDffManager::ImportShape` in LibreOffice).
pub fn is_across(properties: &Properties) -> bool {
    let angle = properties.fixed(ROTATION).unwrap_or(0.0).rem_euclid(180.0);
    (45.0..135.0).contains(&angle)
}

/// Left and top edge, width and height of a shape before it is turned.
pub fn upright([left, top, right, bottom]: [i32; 4], properties: &Properties) -> [Twips; 4] {
    let limited = |v: i32| v.clamp(-MAX_SIDE, MAX_SIDE);
    let (left, top) = (limited(left), limited(top));
    let width = limited(right.saturating_sub(left)).max(0);
    let height = limited(bottom.saturating_sub(top)).max(0);
    let shift = (width - height) / 2;
    match is_across(properties) {
        true => [left + shift, top - shift, height, width],
        false => [left, top, width, height],
    }
    .map(Twips)
}

/// Space between a box and its text: left, top, right, bottom.
pub fn insets(properties: &Properties) -> [Twips; 4] {
    let usual = [Twips(144), Twips(72), Twips(144), Twips(72)];
    if properties.switch(TEXT_SWITCHES, 3) == Some(true) {
        return usual;
    }
    [0, 1, 2, 3].map(|side| {
        let own = properties.signed(0x81 + side as u16);
        own.map_or(usual[side], length)
    })
}

/// A distance in English Metric Units.
pub fn length(emu: i32) -> Twips {
    Twips((emu / 635).clamp(-MAX_SIDE, MAX_SIDE))
}

/// Direction of the lines of a text box.
pub fn text_direction(properties: &Properties) -> TextDirection {
    match properties.get(0x88) {
        Some(1) => TextDirection::Upright,
        Some(2) => TextDirection::Up,
        Some(3 | 5) => TextDirection::Down,
        _ => TextDirection::Horizontal,
    }
}

/// Changes of the colours of a picture.
fn recolors(properties: &Properties) -> Vec<Recolor> {
    let is_on = |bit| properties.switch(PICTURE_SWITCHES, bit) == Some(true);
    let grey = match (is_on(1), is_on(2)) {
        (true, _) => Some(Recolor::BlackWhite(0.5)),
        (_, true) => Some(Recolor::Grey),
        _ => None,
    };
    let clear = properties
        .color(0x107)
        .map(|Rgb(r, g, b)| Recolor::Replace([r, g, b], [r, g, b, 0]));
    let gain = properties.fixed(0x108).unwrap_or(1.0);
    let black_level = properties.fixed(0x109).unwrap_or(0.0);
    let light = Recolor::of_shape(gain, black_level, grey);
    clear.into_iter().chain(light).collect()
}

/// The shadow of a shape.
pub fn shadow(properties: &Properties) -> Option<Halo> {
    if properties.switch(SHADOW_SWITCHES, 1) != Some(true) {
        return None;
    }
    let number = |number, usual| properties.fixed(number).unwrap_or(usual);
    let offset = |number| properties.signed(number).map_or(Twips(40), length);
    let color = properties.color(SHADOW_COLOR);
    Some(Halo {
        color: color.unwrap_or(Rgb(128, 128, 128)),
        opacity: number(0x204, 1.0).clamp(0.0, 1.0),
        offset: [offset(0x205), offset(0x206)],
        scale: [number(0x209, 1.0), number(0x20C, 1.0)],
        skew: [number(0x20B, 0.0), number(0x20A, 0.0)],
        origin: [0x210, 0x211].map(|n| 0.5 + number(n, 0.0)),
        spread: Twips::ZERO,
        blur: Twips::ZERO,
    })
}
