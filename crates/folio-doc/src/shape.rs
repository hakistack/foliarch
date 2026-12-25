//! Pictures, shapes and text boxes, in the text or beside it.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use folio_core::Twips;
use folio_core::drawing::{
    Drawing, DrawingContent, Fill, Gradient, GradientStop, GroupItem, Halo, HorizontalAnchor,
    LineCap, LineEnd, Offset, Paint, Pattern, Placement, Shape as Outlines, Stroke, TextBox,
    Tiling, VerticalAnchor, Warp, Wrap, WrapSide,
};
use folio_core::geometry;
use folio_core::word::{Alignment, Block, CellAlign, Rgb, RunProps, TextDirection};
use folio_image::{Recolor, StoredImage};

use crate::art::{
    Art, FILL_BACK_COLOR, FILL_COLOR, LINE_COLOR, LINE_SWITCHES, Properties, SHADOW_COLOR, Shape,
    picture_file, stored_picture,
};
use crate::body::Reader;
use crate::bytes::{Plc, i16_at, i32_at, u8_at, u16_at, u32_at};
use crate::file::{DocFile, Part};
use crate::outline;

/// Items of vector images that a document can have in all.
const MAX_IMAGE_ITEMS: usize = 10_000_000;
/// Boxes that share a text.
const MAX_BOXES: usize = 100;
/// Longest side of an object. Word allows 22 inches.
const MAX_SIDE: i32 = 20 * 1440 * 4;

const PICTURE_FRAME: u16 = 75;
const LINE: u16 = 20;

/// Numbers of properties.
const ROTATION: u16 = 0x04;
const TEXT_ID: u16 = 0x80;
const TEXT_SWITCHES: u16 = 0xBF;
const WORD_ART_SWITCHES: u16 = 0xFF;
const PICTURE: u16 = 0x104;
const PICTURE_SWITCHES: u16 = 0x13F;
const FILL_SWITCHES: u16 = 0x1BF;
const SHADOW_SWITCHES: u16 = 0x23F;
const DEPTH_SWITCHES: u16 = 0x2BF;
const SHAPE_SWITCHES: u16 = 0x3BF;

/// Where a floating object is attached to the text (`Spa` in MS-DOC 2.9.253).
#[derive(Clone, Copy)]
struct Anchor {
    shape: u32,
    /// Whether it is in a header or footer.
    is_header: bool,
    /// Left, top, right and bottom edge.
    edges: [i32; 4],
    flags: u16,
}

/// Whether the text of a box is one of headers, and its number there.
type TextKey = (bool, usize);

/// The objects of a document.
pub(crate) struct Drawings<'a> {
    art: Art<'a>,
    /// Floating objects by the position that has them.
    anchors: HashMap<u32, Anchor>,
    /// Images by the place of their record, `None` for damaged ones.
    images: HashMap<usize, Option<StoredImage>>,
    image_items: usize,
    image_bytes: u64,
    recolor_pixels: u64,
    /// Texts of the boxes in the body and in headers.
    texts: [Vec<Range<u32>>; 2],
    /// Texts that have been read.
    read_texts: HashMap<TextKey, Arc<[Block]>>,
    /// The boxes that share each text, with their place in the chain.
    chains: HashMap<TextKey, Vec<(u16, [Twips; 2])>>,
}

impl<'a> Drawings<'a> {
    pub fn new(file: &'a DocFile) -> Self {
        let art = Art::read(file.part(Part::Drawings));
        let mut anchors = HashMap::new();
        let mut chains: HashMap<_, Vec<_>> = HashMap::new();
        let stories = &file.stories;
        for (part, story, is_header) in [
            (Part::Shapes, &stories.body, false),
            (Part::HeaderShapes, &stories.headers, true),
        ] {
            let table = Plc::new(file.part(part), 26);
            for i in 0..table.len() {
                let (Some(position), Some(data)) = (table.position(i), table.data(i)) else {
                    continue;
                };
                let anchor = Anchor {
                    shape: u32_at(data, 0).unwrap_or(0),
                    is_header,
                    edges: [4, 8, 12, 16].map(|at| i32_at(data, at).unwrap_or(0)),
                    flags: u16_at(data, 20).unwrap_or(0),
                };
                let position = story.start.saturating_add(position);
                if position >= story.end {
                    continue;
                }
                anchors.insert(position, anchor);
                let Some((_, shape)) = art.shapes[usize::from(is_header)].get(&anchor.shape) else {
                    continue;
                };
                if let Some((text, place)) = text_place(&shape.properties) {
                    let [_, _, width, height] = upright(anchor.edges, &shape.properties);
                    let room = room([width, height], &shape.properties);
                    chains
                        .entry((is_header, text))
                        .or_default()
                        .push((place, room));
                }
            }
        }
        for chain in chains.values_mut() {
            chain.sort_by_key(|(place, _)| *place);
            chain.dedup_by_key(|(place, _)| *place);
            chain.truncate(MAX_BOXES);
        }
        let texts = |part, story: &Range<u32>| {
            let table = Plc::new(file.part(part), 22);
            crate::body::shifted(table, story)
        };
        Self {
            art,
            anchors,
            images: HashMap::new(),
            image_items: MAX_IMAGE_ITEMS,
            image_bytes: file.limits.max_expanded_bytes,
            recolor_pixels: file.limits.max_image_pixels.saturating_mul(4),
            texts: [
                texts(Part::Boxes, &stories.boxes),
                texts(Part::HeaderBoxes, &stories.header_boxes),
            ],
            read_texts: HashMap::new(),
            chains,
        }
    }
}

impl<'a> Reader<'a> {
    /// The floating object that the character at a position stands for.
    /// `in_line` puts it into the line of text.
    pub fn floating(&mut self, position: u32, in_line: bool) -> Option<Drawing> {
        let anchor = *self.drawings.anchors.get(&position)?;
        let shapes = &self.drawings.art.shapes[usize::from(anchor.is_header)];
        let Some((order, shape)) = shapes.get(&anchor.shape).cloned() else {
            self.ctx
                .unsupported("doc.shape", "a shape that is not in the file was dropped");
            return None;
        };
        let properties = &shape.properties;
        if properties.switch(SHAPE_SWITCHES, 1) == Some(true) {
            return None;
        }
        let [x, y, width, height] = upright(anchor.edges, properties);
        let mut out = self.object(&shape, [width, height], anchor.is_header);
        out.description = properties.text(0x381);
        if in_line {
            return Some(out);
        }
        let placement = placement(&anchor, [x, y], properties, order);
        if anchor.flags >> 5 & 0xF == 4 || anchor.flags >> 5 & 0xF == 5 {
            out.wrap_outline = properties.points(0x383).and_then(|points| {
                let points = points.iter().map(|p| {
                    let point = p.map(f64::from);
                    geometry::scaled(point, [21600.0; 2])
                });
                let points: Arc<[_]> = points.collect();
                (3..=1000).contains(&points.len()).then_some(points)
            });
        }
        out.placement = Some(placement);
        Some(out)
    }

    /// The picture or shape in the text whose description is at `place` of the
    /// data stream (`PICFAndOfficeArtData` in MS-DOC 2.9.192).
    pub fn inline_picture(&mut self, place: u32) -> Option<Drawing> {
        /// Kinds of descriptions: a shape, and one after a file name.
        const SHAPE: u16 = 0x64;
        const NAMED_SHAPE: u16 = 0x66;
        let file = self.file;
        let data = file.data.get(place as usize..)?;
        let size = u32_at(data, 0)? as usize;
        let header = usize::from(u16_at(data, 4)?);
        let kind = u16_at(data, 6)?;
        let number = |at| i16_at(data, at).map_or(0, i32::from);
        let scale = |at| match u16_at(data, at) {
            None | Some(0) => 1000,
            Some(scale) => i32::from(scale),
        };
        let data = &data[..size.min(data.len())];
        let mut body = data.get(header..)?;
        // Cropping of older documents: left, top, right, bottom.
        let crop = [36, 38, 40, 42].map(number);
        let full = [number(28).max(0), number(30).max(0)];
        let size = [0, 1].map(|axis| {
            let visible = full[axis] - crop[axis] - crop[axis + 2];
            let scaled = i64::from(visible.max(1)) * i64::from(scale(32 + 2 * axis)) / 1000;
            Twips((scaled as i32).clamp(1, MAX_SIDE))
        });
        if kind == NAMED_SHAPE {
            let name = usize::from(u8_at(body, 0)?);
            body = body.get(1 + name..)?;
        }
        if !matches!(kind, SHAPE | NAMED_SHAPE) {
            // A plain file, of which only some kinds have a sure start.
            let image = self.image(body, |bytes, _| Ok(bytes.to_vec()))?;
            let fraction = |edge: usize| crop[edge] as f32 / full[edge % 2].max(1) as f32;
            let content = image.content([0, 1, 2, 3].map(|i| fraction(i).clamp(0.0, 0.99)));
            return Some(Drawing::new(content, size[0], size[1]));
        }
        let (shape, entries) = Art::inline(body)?;
        let properties = &shape.properties;
        let mut size = size;
        // The size of a turned picture is that of the box around it.
        if is_across(properties) {
            size.swap(0, 1);
        }
        if properties.switch(SHAPE_SWITCHES, 11) == Some(true) || properties.get(0x393).is_some() {
            return Some(self.rule(properties, size));
        }
        if properties.get(PICTURE).is_none() && shape.kind == PICTURE_FRAME {
            // Word stores these beside a shape that has the content.
            return None;
        }
        let mut out = if shape.kind == PICTURE_FRAME || properties.get(PICTURE).is_some() {
            let index = properties.get(PICTURE).unwrap_or(1) as usize;
            let entry = entries.get(index.wrapping_sub(1)).or(entries.first());
            let record = entry.and_then(|entry| stored_picture(entry, &file.data));
            let content = self.picture_content(&shape, record.or(properties.data(PICTURE)), size);
            turned(content, &shape, size)
        } else {
            self.object(&shape, size, false)
        };
        out.description = properties.text(0x381);
        Some(out)
    }

    /// What an embedded object looks like.
    pub fn object_picture(&mut self, number: u32) -> Option<Drawing> {
        /// Bytes of the metafile's own header.
        const HEADER: usize = 8;
        let [description, metafile] = self.file.objects.get(&number)?;
        let number = |at| i32_at(description, at).unwrap_or(0);
        // From left, top, right and bottom.
        let crop = [52, 56, 60, 64].map(number);
        let full = [number(20).max(1), number(24).max(1)];
        let size = [0, 1].map(|axis| {
            let sides = [crop[axis], crop[axis + 2]].map(i64::from);
            let visible = i64::from(full[axis]) - sides[0] - sides[1];
            let scale = i64::from(number(44 + 4 * axis)).clamp(10, 65_536);
            Twips((visible * scale / 1000).clamp(1, MAX_SIDE.into()) as i32)
        });
        let image = self.image(metafile.get(HEADER..)?, |bytes, _| Ok(bytes.to_vec()))?;
        let crop = [0, 1, 2, 3].map(|i| (crop[i] as f32 / full[i % 2] as f32).clamp(0.0, 0.99));
        Some(Drawing::new(image.content(crop), size[0], size[1]))
    }

    /// A horizontal line that divides the text.
    fn rule(&mut self, properties: &Properties, size: [Twips; 2]) -> Drawing {
        let color = properties.color(FILL_COLOR);
        let fill = Fill::from(color.unwrap_or(Rgb(160, 160, 160)));
        let content = DrawingContent::Shape(Outlines {
            outlines: geometry::rectangle().outlines(Some(&fill), (None, [None; 2])),
            ..Default::default()
        });
        // Its width is a part of that of the text, or all of it.
        let width = match properties.get(0x393) {
            Some(0) => size[0],
            _ => Twips::ZERO,
        };
        Drawing::new(content, width, size[1].max(Twips(15)))
    }

    /// Reads a shape, picture or group of this size with its flips and rotation.
    fn object(&mut self, shape: &Shape<'a>, size: [Twips; 2], is_header: bool) -> Drawing {
        let properties = &shape.properties;
        let content = if shape.is_group() {
            self.group(shape, size, is_header)
        } else if properties.get(PICTURE).is_some() {
            let index = properties.get(PICTURE).unwrap_or(0) as usize;
            let entry = self.drawings.art.store.get(index.wrapping_sub(1));
            let record = entry.and_then(|entry| stored_picture(entry, &self.file.word));
            self.picture_content(shape, properties.data(PICTURE).or(record), size)
        } else {
            self.outlines(shape, size, is_header)
        };
        turned(content, shape, size)
    }

    fn group(&mut self, shape: &Shape<'a>, size: [Twips; 2], is_header: bool) -> DrawingContent {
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
            let edge = |i: usize| {
                let axis = i % 2;
                let edge = (f64::from(place[i]) - space[axis]) * scale[axis];
                edge.clamp(-1e6, 1e6).round() as i32
            };
            let edges = [edge(0), edge(1), edge(2), edge(3)];
            let [x, y, width, height] = upright(edges, &member.properties);
            let drawing = self.object(member, [width, height], is_header);
            items.push(GroupItem { x, y, drawing });
        }
        DrawingContent::Group(items)
    }

    /// The image whose record is given, with the line and fill of its shape.
    fn picture_content(
        &mut self,
        shape: &Shape<'a>,
        record: Option<&'a [u8]>,
        size: [Twips; 2],
    ) -> DrawingContent {
        let properties = &shape.properties;
        let image = match record {
            Some(record) => self.image(record, picture_file),
            None => {
                self.ctx.unsupported(
                    "doc.missing-image",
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
    fn image(
        &mut self,
        record: &'a [u8],
        unpack: fn(&[u8], &mut u64) -> Result<Vec<u8>, String>,
    ) -> Option<StoredImage> {
        let key = record.as_ptr().addr();
        let known = self.drawings.images.get(&key).cloned();
        let image = known.unwrap_or_else(|| {
            let limits = &self.file.limits;
            let data = unpack(record, &mut self.drawings.image_bytes);
            let image =
                data.and_then(|data| StoredImage::new(data, limits, &mut self.ctx.diagnostics));
            let image = match image {
                // No backend draws anything else.
                Ok(StoredImage::File(data)) if folio_image::natural_size(&data).is_none() => {
                    Err("its format is not known".to_owned())
                }
                other => other,
            };
            let image = image.map_err(|error| {
                let message = format!("an image was left out: {error}");
                self.ctx.unsupported("doc.image", message);
            });
            let image = image.ok();
            self.drawings.images.insert(key, image.clone());
            image
        })?;
        let Some(left) = self.drawings.image_items.checked_sub(image.weight()) else {
            self.ctx.unsupported(
                "doc.image",
                "the vector images of a document are too complex; some were left out",
            );
            return None;
        };
        self.drawings.image_items = left;
        Some(image)
    }

    fn recolored(&mut self, image: StoredImage, colors: &[Recolor]) -> StoredImage {
        let limits = &self.file.limits;
        let changed = match &image {
            StoredImage::File(data) => {
                folio_image::recolor(data, colors, limits, &mut self.drawings.recolor_pixels)
            }
            StoredImage::Canvas(..) => Err("it is a vector image".into()),
        };
        match changed {
            Ok(data) => StoredImage::File(data.into()),
            Err(error) => {
                let message = format!("an image keeps its own colours: {error}");
                self.ctx.approximated("doc.image-effect", message);
                image
            }
        }
    }

    /// A shape with its geometry and text.
    fn outlines(&mut self, shape: &Shape<'a>, size: [Twips; 2], is_header: bool) -> DrawingContent {
        let properties = &shape.properties;
        if properties.switch(DEPTH_SWITCHES, 3) == Some(true) {
            self.ctx
                .approximated("doc.shape-3d", "a shape with depth is drawn flat");
        }
        let halos: Vec<_> = shadow(properties).into_iter().collect();
        // Shapes without an area are not filled.
        let is_open = matches!(shape.kind, 19 | LINE | 32..=40 | 85..=88 | 185 | 186);
        let fill = match properties.switch(FILL_SWITCHES, 4) {
            Some(false) => None,
            None if is_open => None,
            _ if matches!(shape.kind, LINE | 32..=40) => None,
            _ => self.fill(properties),
        };
        let line = match properties.switch(LINE_SWITCHES, 3) {
            Some(false) => (None, [None; 2]),
            _ => self.line(properties),
        };
        if let Some(text) = properties.text(0xC0) {
            return self.word_art(shape, size, &text, fill, line.0, halos);
        }
        let geometry = outline::read(shape, size).unwrap_or_else(|| {
            self.ctx.approximated(
                "doc.shape-geometry",
                "a shape of an unknown type is drawn as a rectangle",
            );
            geometry::rectangle()
        });
        let area = geometry.text;
        let text = self.text_box(properties, area, is_header);
        DrawingContent::Shape(Outlines {
            outlines: geometry.outlines(fill.as_ref(), line),
            text,
            halos,
        })
    }

    fn text_box(
        &mut self,
        properties: &Properties,
        area: [f32; 4],
        is_header: bool,
    ) -> Option<TextBox> {
        let (index, place) = text_place(properties)?;
        let key = (is_header, index);
        let story = self.drawings.texts[usize::from(is_header)]
            .get(index)
            .cloned()?;
        let blocks = match self.drawings.read_texts.get(&key) {
            Some(blocks) => blocks.clone(),
            None => {
                // A box inside of its own text stays empty.
                self.drawings.read_texts.insert(key, Arc::new([]));
                // The last mark only ends the text of the box.
                let end = story.end.saturating_sub(1).max(story.start);
                let blocks: Arc<[Block]> = self.separate(story.start..end).into();
                self.drawings.read_texts.insert(key, blocks.clone());
                blocks
            }
        };
        let chain = self.drawings.chains.get(&key).map(Vec::as_slice);
        let chain = chain.unwrap_or_default();
        let at = chain.partition_point(|(other, _)| *other < place);
        let before = chain[..at].iter().map(|(_, room)| *room).collect();
        let anchor = properties.get(0x87).unwrap_or(0);
        Some(TextBox {
            blocks,
            before,
            continues: at + 1 < chain.len(),
            area,
            insets: insets(properties),
            direction: text_direction(properties),
            stays_upright: false,
            rotation: 0.0,
            clips: false,
            align: match anchor {
                1 | 4 => CellAlign::Center,
                2 | 5 => CellAlign::Bottom,
                _ => CellAlign::Top,
            },
            centered: matches!(anchor, 3..=5),
            columns: None,
            fit_height: properties.switch(TEXT_SWITCHES, 1) == Some(true),
            color: None,
            warp: None,
        })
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
            self.ctx.approximated(
                "doc.word-art",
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

    fn fill(&mut self, properties: &Properties<'a>) -> Option<Fill> {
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
                let index = properties.get(0x186).unwrap_or(0) as usize;
                let entry = self.drawings.art.store.get(index.wrapping_sub(1));
                let record = entry.and_then(|entry| stored_picture(entry, &self.file.word));
                let record = properties.data(0x186).or(record);
                let image = record.and_then(|record| self.image(record, picture_file));
                let Some(DrawingContent::Picture(picture)) = image.map(|i| i.content([0.0; 4]))
                else {
                    let message = "a picture that fills a shape is drawn in one colour";
                    self.ctx.approximated("doc.shape-fill", message);
                    return Some(solid);
                };
                let squares = (kind == 1)
                    .then(|| folio_image::squares(&picture.data))
                    .flatten();
                let paint = match squares {
                    Some(rows) => Paint::Pattern(Pattern {
                        rows,
                        front: color,
                        back,
                    }),
                    None => {
                        let natural = folio_image::natural_size(&picture.data);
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
            // The background of what is below.
            9 => None,
            kind => {
                let stop = |position: f32, color, opacity| GradientStop {
                    position: position.clamp(0.0, 1.0),
                    color,
                    opacity,
                };
                let mut stops = vec![stop(0.0, color, opacity)];
                let more = properties
                    .list(0x197)
                    .into_iter()
                    .flat_map(|(list, _)| list);
                for entry in more.take(100) {
                    let position = i32_at(entry, 4).unwrap_or(0) as f32 / 65536.0;
                    let color = u32_at(entry, 0).and_then(|value| properties.resolve(value, 0));
                    if let Some(color) = color
                        && position > 0.0
                        && position < 1.0
                    {
                        stops.push(stop(position, color, opacity));
                    }
                }
                stops.sort_by(|a, b| a.position.total_cmp(&b.position));
                stops.push(stop(1.0, back, share(0x184)));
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

    fn line(&mut self, properties: &Properties) -> (Option<Stroke>, [Option<LineEnd>; 2]) {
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
            self.ctx.approximated(
                "doc.shape-line",
                "a line of several parallel ones is drawn as one",
            );
        }
        let color = properties.color(LINE_COLOR).unwrap_or(Rgb(0, 0, 0));
        let width = properties.signed(0x1CB).unwrap_or(9525).max(0);
        let width = (width as f32 / 635.0).min(31_680.0);
        let dash = properties.get(0x1CE).unwrap_or(0) as usize;
        let stroke = Stroke {
            opacity: properties.fixed(0x1C1).unwrap_or(1.0).clamp(0.0, 1.0),
            dash: Stroke::dashes(DASHES.get(dash).unwrap_or(&"solid")),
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
fn turned(content: DrawingContent, shape: &Shape, [width, height]: [Twips; 2]) -> Drawing {
    let mut out = Drawing::new(content, width, height);
    out.mirror(shape.mirror(), false);
    out.turned_below_text(shape.properties.fixed(ROTATION).unwrap_or(0.0) % 360.0)
}

/// Whether a shape is turned so far that the file has the edges of a box with
/// the other sides (`SvxMSDffManager::ImportShape` in LibreOffice).
fn is_across(properties: &Properties) -> bool {
    let angle = properties.fixed(ROTATION).unwrap_or(0.0).rem_euclid(180.0);
    angle > 45.0 && angle <= 135.0
}

/// Left and top edge, width and height of a shape before it is turned.
fn upright([left, top, right, bottom]: [i32; 4], properties: &Properties) -> [Twips; 4] {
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

/// The text of a box by its number, and the place of the box among those that
/// share it.
fn text_place(properties: &Properties) -> Option<(usize, u16)> {
    let id = properties.get(TEXT_ID)?;
    let text = (id >> 16).checked_sub(1)?;
    Some((text as usize, id as u16))
}

fn insets(properties: &Properties) -> [Twips; 4] {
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
fn length(emu: i32) -> Twips {
    Twips((emu / 635).clamp(-MAX_SIDE, MAX_SIDE))
}

fn text_direction(properties: &Properties) -> TextDirection {
    match properties.get(0x88) {
        Some(1) => TextDirection::Upright,
        Some(2) => TextDirection::Up,
        Some(3 | 5) => TextDirection::Down,
        _ => TextDirection::Horizontal,
    }
}

/// Length of the lines of a box, and the room for them.
fn room([width, height]: [Twips; 2], properties: &Properties) -> [Twips; 2] {
    let [left, top, right, bottom] = insets(properties);
    let across = (width - left - right).max(Twips::ZERO);
    let down = (height - top - bottom).max(Twips::ZERO);
    match text_direction(properties) {
        TextDirection::Horizontal => [across, down],
        _ => [down, across],
    }
}

/// Position and wrapping. The properties of the shape count more than the
/// flags, which Word 97 wrote (`SwWW8ImplReader::ProcessEscherAlign`).
fn placement(
    anchor: &Anchor,
    [x, y]: [Twips; 2],
    properties: &Properties,
    order: usize,
) -> Placement {
    let flags = anchor.flags;
    let part = |shift: u16, mask: u16| u32::from(flags >> shift & mask);
    let simple = part(13, 1) != 0;
    let base = |number, shift| match simple {
        true => 1,
        false => properties.get(number).unwrap_or(part(shift, 3)),
    };
    let align = |number, distance| match properties.get(number) {
        Some(1 | 4) => Offset::Start,
        Some(2) => Offset::Center,
        Some(3 | 5) => Offset::End,
        _ => Offset::Fixed(distance),
    };
    let horizontal = (
        match base(0x390, 1) {
            0 => HorizontalAnchor::Margin,
            1 => HorizontalAnchor::Page,
            _ => HorizontalAnchor::Column,
        },
        align(0x38F, x),
    );
    let vertical = (
        match base(0x392, 3) {
            0 => VerticalAnchor::Margin,
            1 => VerticalAnchor::Page,
            _ => VerticalAnchor::Paragraph,
        },
        align(0x391, y),
    );
    let side = match part(9, 0xF) {
        1 => WrapSide::Left,
        2 => WrapSide::Right,
        3 => WrapSide::Largest,
        _ => WrapSide::Both,
    };
    let kind = part(5, 0xF);
    let distance = |number, usual| properties.signed(number).map_or(Twips(usual), length);
    Placement {
        horizontal,
        vertical,
        relative_width: None,
        relative_height: None,
        wrap: match kind {
            1 => Wrap::TopAndBottom,
            3 => Wrap::None,
            _ => Wrap::Square(side),
        },
        distance: [
            distance(0x384, 180),
            distance(0x385, 0),
            distance(0x386, 180),
            distance(0x387, 0),
        ],
        behind_text: kind == 3
            && (properties.switch(SHAPE_SWITCHES, 5)).unwrap_or(part(14, 1) != 0),
        order: order as i64,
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

fn shadow(properties: &Properties) -> Option<Halo> {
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
