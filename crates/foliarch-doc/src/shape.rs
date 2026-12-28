//! Pictures, shapes and text boxes, in the text or beside it.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use foliarch_art::{
    FILL_COLOR, Host, MAX_SIDE, PICTURE, PICTURE_FRAME, Painter, Properties, Shape, Store, insets,
    is_across, length, object, stored_picture, text_box, text_direction, turned, upright,
};
use foliarch_core::Twips;
use foliarch_core::drawing::{
    Drawing, DrawingContent, Fill, HorizontalAnchor, Offset, Placement, Shape as Outlines, TextBox,
    VerticalAnchor, Wrap, WrapSide,
};
use foliarch_core::geometry;
use foliarch_core::word::{Block, Rgb, TextDirection};

use crate::body::Reader;
use crate::bytes::{Plc, i16_at, i32_at, u8_at, u16_at, u32_at};
use crate::file::{DocFile, Part};

/// Boxes that share a text.
const MAX_BOXES: usize = 100;
/// Text boxes inside of each other.
const MAX_DEPTH: usize = 16;

/// Numbers of properties.
const TEXT_ID: u16 = 0x80;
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
    pub painter: Painter<'a>,
    /// Shapes of the body and of the headers by their number, with their order
    /// from the lowest.
    shapes: [HashMap<u32, (usize, Shape<'a>)>; 2],
    /// Whether the shape that is read is in a header or footer.
    is_header: bool,
    /// Floating objects by the position that has them.
    anchors: HashMap<u32, Anchor>,
    /// Texts of the boxes in the body and in headers.
    texts: [Vec<Range<u32>>; 2],
    /// Texts that have been read.
    read_texts: HashMap<TextKey, Arc<[Block]>>,
    /// The boxes that share each text, with their place in the chain.
    chains: HashMap<TextKey, Vec<(u16, [Twips; 2])>>,
    /// Number of text boxes around the text that is read.
    depth: usize,
}

impl<'a> Drawings<'a> {
    pub fn new(file: &'a DocFile) -> Self {
        let (mut store, mut rest) = Store::read(file.part(Part::Drawings), &[]);
        let mut shapes: [HashMap<_, _>; 2] = Default::default();
        // Each drawing follows a byte that tells where it belongs
        // (`OfficeArtContent` in MS-DOC 2.9.172).
        while let Some((story, next)) = rest.split_first()
            && let Some((page, next)) = store.page(next)
        {
            rest = next;
            let own = &mut shapes[usize::from(*story != 0)];
            for shape in page.shapes {
                let order = own.len();
                own.entry(shape.id).or_insert((order, shape));
            }
        }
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
                let Some((_, shape)) = shapes[usize::from(is_header)].get(&anchor.shape) else {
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
            painter: Painter::new(store.pictures, &file.word, &file.limits),
            shapes,
            is_header: false,
            anchors,
            texts: [
                texts(Part::Boxes, &stories.boxes),
                texts(Part::HeaderBoxes, &stories.header_boxes),
            ],
            read_texts: HashMap::new(),
            chains,
            depth: 0,
        }
    }
}

impl<'a> Reader<'a> {
    /// The floating object that the character at a position stands for.
    /// `in_line` puts it into the line of text.
    pub fn floating(&mut self, position: u32, in_line: bool) -> Option<Drawing> {
        let anchor = *self.drawings.anchors.get(&position)?;
        if self.drawings.painter.is_exhausted() {
            return None;
        }
        let shapes = &self.drawings.shapes[usize::from(anchor.is_header)];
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
        let before = std::mem::replace(&mut self.drawings.is_header, anchor.is_header);
        let mut out = object(self, &shape, [width, height]);
        self.drawings.is_header = before;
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
        if self.drawings.painter.is_exhausted() {
            return None;
        }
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
            let painter = &mut self.drawings.painter;
            let image = painter.image(body, |bytes, _| Ok(bytes.to_vec()))?;
            let fraction = |edge: usize| crop[edge] as f32 / full[edge % 2].max(1) as f32;
            let content = image.content([0, 1, 2, 3].map(|i| fraction(i).clamp(0.0, 0.99)));
            return Some(Drawing::new(content, size[0], size[1]));
        }
        let (shape, entries) = foliarch_art::inline(body)?;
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
            let record = record.or(properties.data(PICTURE));
            let content = self.drawings.painter.picture_content(&shape, record, size);
            turned(content, &shape, size)
        } else {
            let before = std::mem::take(&mut self.drawings.is_header);
            let out = object(self, &shape, size);
            self.drawings.is_header = before;
            out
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
        let painter = &mut self.drawings.painter;
        let image = painter.image(metafile.get(HEADER..)?, |bytes, _| Ok(bytes.to_vec()))?;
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
}

impl<'a> Host<'a> for Reader<'a> {
    fn painter(&mut self) -> &mut Painter<'a> {
        &mut self.drawings.painter
    }

    fn text(&mut self, shape: &Shape<'a>, area: [f32; 4]) -> Option<TextBox> {
        let is_header = self.drawings.is_header;
        let (index, place) = text_place(&shape.properties)?;
        let key = (is_header, index);
        let story = self.drawings.texts[usize::from(is_header)]
            .get(index)
            .cloned()?;
        let blocks = match self.drawings.read_texts.get(&key) {
            Some(blocks) => blocks.clone(),
            None if self.drawings.depth == MAX_DEPTH => {
                let message = "text boxes inside of too many others are empty";
                self.ctx.unsupported("doc.shape", message);
                return None;
            }
            None => {
                // A box inside of its own text stays empty.
                self.drawings.read_texts.insert(key, Arc::new([]));
                // The last mark only ends the text of the box.
                let end = story.end.saturating_sub(1).max(story.start);
                self.drawings.depth += 1;
                let blocks: Arc<[Block]> = self.separate(story.start..end).into();
                self.drawings.depth -= 1;
                self.drawings.read_texts.insert(key, blocks.clone());
                blocks
            }
        };
        let chain = self.drawings.chains.get(&key).map(Vec::as_slice);
        let chain = chain.unwrap_or_default();
        let at = chain.partition_point(|(other, _)| *other < place);
        Some(TextBox {
            before: chain[..at].iter().map(|(_, room)| *room).collect(),
            continues: at + 1 < chain.len(),
            ..text_box(&shape.properties, area, blocks)
        })
    }
}

/// The text of a box by its number, and the place of the box among those that
/// share it.
fn text_place(properties: &Properties) -> Option<(usize, u16)> {
    let id = properties.get(TEXT_ID)?;
    let text = (id >> 16).checked_sub(1)?;
    Some((text as usize, id as u16))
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
