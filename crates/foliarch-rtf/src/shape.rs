//! Pictures, shapes and text boxes.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_art::{
    FILL_COLOR, FILL_SWITCHES, Host, LINE_SWITCHES, MAX_SIDE, PICTURE, PICTURE_FRAME, Painter,
    Properties, Shape, length, object, text_box, turned, upright,
};
use foliarch_core::Twips;
use foliarch_core::drawing::{
    Drawing, DrawingContent, Fill, HorizontalAnchor, Offset, Placement, Shape as Outlines, TextBox,
    VerticalAnchor, Wrap, WrapSide,
};
use foliarch_core::geometry;
use foliarch_core::word::{Block, Rgb};

use crate::body::Reader;
use crate::font::Coding;
use crate::lex::{Arena, Node, Token, destination, groups};
use crate::property::{Property, VERTICES, WRAP_POLYGON, list, property};
use crate::text::plain;

/// Groups of shapes inside of others that are read.
const MAX_DEPTH: usize = 16;
/// Kinds of shapes.
const RECTANGLE: u16 = 1;
const ROUND_RECTANGLE: u16 = 2;
const ELLIPSE: u16 = 3;
const LINE: u16 = 20;
const TEXT_BOX: u16 = 202;
/// Property with the switches of shapes that depend on the program.
const SHAPE_SWITCHES: u16 = 0x3BF;

/// What the document says about a shape apart from its properties.
#[derive(Clone, Copy, Debug, Default)]
struct Anchor {
    /// Left, top, right and bottom edge.
    edges: [i32; 4],
    /// What the position counts from: the margin, the page or the text.
    base: [Option<u32>; 2],
    wrap: i32,
    side: i32,
    is_below: bool,
    order: i64,
    is_inline: bool,
}

/// A shape as the document describes it.
#[derive(Default)]
struct Source<'a> {
    properties: Properties<'a>,
    kind: Option<u16>,
    is_group: bool,
    mirror: [bool; 2],
    anchor: Anchor,
    /// The edges in the group around it.
    place: [Option<i32>; 4],
    /// The edges of a group in the units of its members.
    space: [Option<i32>; 4],
    text: Option<Arc<[Block]>>,
    members: Vec<Shape<'a>>,
}

/// What drawings need of the reader.
pub(crate) struct Drawings<'a> {
    pub painter: Painter<'a>,
    arena: &'a Arena,
    /// Texts of shapes by the number that they got here.
    texts: HashMap<u32, Arc<[Block]>>,
    count: u32,
}

impl<'a> Drawings<'a> {
    pub fn new(painter: Painter<'a>, arena: &'a Arena) -> Self {
        Self {
            painter,
            arena,
            texts: HashMap::new(),
            count: 0,
        }
    }

    fn shape(&mut self, source: Source<'a>) -> Shape<'a> {
        self.count += 1;
        let has_picture = source.properties.get(PICTURE).is_some();
        let usual = if has_picture {
            PICTURE_FRAME
        } else {
            RECTANGLE
        };
        let kind = source.kind.unwrap_or(usual);
        let mut out = Shape::new(self.count, kind, source.properties, source.mirror);
        if let Some(text) = source.text {
            self.texts.insert(self.count, text);
        }
        let all = |edges: [Option<i32>; 4]| match edges {
            [Some(left), Some(top), Some(right), Some(bottom)] => Some([left, top, right, bottom]),
            _ => None,
        };
        out.place = all(source.place);
        if source.is_group || !source.members.is_empty() {
            out.space = all(source.space);
            out.set_members(source.members);
        }
        out
    }

    /// Keeps a picture with its description, as the binary format does.
    /// Returns nothing for formats that no reader knows.
    fn picture(&mut self, nodes: &[Node]) -> Option<(PictureSize, &'a [u8])> {
        /// Record of a picture without an identifier of its own.
        const RECORD: [u8; 4] = [0, 0x6E, 0x1E, 0xF0];
        /// The same for a bitmap that lacks the header of a file.
        const BITMAP: [u8; 4] = [0x80, 0x7A, 0x1F, 0xF0];
        /// Bytes between the header of a record and the picture.
        const IDENTIFIER: usize = 17;
        let mut size = PictureSize::default();
        let mut data = Vec::new();
        let mut half = None;
        let mut kind = RECORD;
        for node in nodes {
            match node {
                Node::Token(Token::Word(name, value)) => {
                    match *name {
                        "dibitmap" => kind = BITMAP,
                        "macpict" | "pmmetafile" | "wbitmap" => {
                            let message = format!("a picture in the format {name} was left out");
                            let found = &mut self.painter.diagnostics;
                            crate::unsupported(found, "rtf.image", message);
                            return None;
                        }
                        _ => {}
                    }
                    size.word(name, value.unwrap_or(0));
                }
                Node::Token(Token::Binary(bytes)) => data.extend_from_slice(bytes),
                Node::Token(Token::Text(text)) => {
                    data.reserve(text.len() / 2);
                    for byte in *text {
                        let Some(digit) = char::from(*byte).to_digit(16) else {
                            continue;
                        };
                        let digit = digit as u8;
                        match half.take() {
                            Some(high) => data.push(high << 4 | digit),
                            None => half = Some(digit),
                        }
                    }
                }
                _ => {}
            }
        }
        if data.is_empty() {
            return None;
        }
        let len = u32::try_from(data.len() + IDENTIFIER).ok()?.to_le_bytes();
        let head = [&kind[..], &len, &[0; IDENTIFIER]].concat();
        data.splice(0..0, head);
        Some((size, self.arena.keep(data)))
    }
}

/// Size of a picture in the text.
#[derive(Clone, Copy, Debug)]
struct PictureSize {
    /// Width and height in units of the picture and in twips.
    own: [i32; 2],
    goal: [i32; 2],
    /// Percentages.
    scale: [i32; 2],
    /// Left, top, right and bottom.
    crop: [i32; 4],
    is_metafile: bool,
}

impl Default for PictureSize {
    fn default() -> Self {
        Self {
            own: [0; 2],
            goal: [0; 2],
            scale: [100; 2],
            crop: [0; 4],
            is_metafile: false,
        }
    }
}

impl PictureSize {
    fn word(&mut self, name: &str, value: i32) {
        match name {
            "picw" => self.own[0] = value,
            "pich" => self.own[1] = value,
            "picwgoal" => self.goal[0] = value,
            "pichgoal" => self.goal[1] = value,
            "picscalex" => self.scale[0] = value,
            "picscaley" => self.scale[1] = value,
            "piccropl" => self.crop[0] = value,
            "piccropt" => self.crop[1] = value,
            "piccropr" => self.crop[2] = value,
            "piccropb" => self.crop[3] = value,
            "wmetafile" | "emfblip" => self.is_metafile = true,
            _ => {}
        }
    }

    /// The size on the page and the parts that are cut off at the sides.
    fn on_page(&self) -> ([Twips; 2], [f32; 4]) {
        let full = [0, 1].map(|axis| match self.goal[axis] {
            // Old programs only give the size in pixels or in hundredths of a
            // millimetre.
            goal if goal <= 0 => {
                let own = i64::from(self.own[axis].max(1));
                let twips = match self.is_metafile {
                    true => own * 1440 / 2540,
                    false => own * 15,
                };
                twips.clamp(1, MAX_SIDE.into()) as i32
            }
            goal => goal,
        });
        let size = [0, 1].map(|axis| {
            let cut = i64::from(self.crop[axis]) + i64::from(self.crop[axis + 2]);
            let visible = (i64::from(full[axis]) - cut).max(1);
            let scale = i64::from(match self.scale[axis] {
                scale if scale <= 0 => 100,
                scale => scale,
            });
            Twips((visible * scale / 100).clamp(1, MAX_SIDE.into()) as i32)
        });
        let crop = [0, 1, 2, 3].map(|side| self.crop[side] as f32 / full[side % 2] as f32);
        (size, crop)
    }
}

impl<'a> Reader<'a> {
    /// Reads a picture in the text, whose group has been entered.
    pub fn inline_picture(&mut self) -> Option<Drawing> {
        let nodes = self.lexer.group();
        self.picture(&nodes)
    }

    pub fn picture(&mut self, nodes: &[Node]) -> Option<Drawing> {
        let (size, record) = self.drawings.picture(nodes)?;
        let ([mut width, mut height], crop) = size.on_page();
        let mut source = Source {
            kind: Some(PICTURE_FRAME),
            ..Default::default()
        };
        let coding = self.tables.coding;
        for group in groups(nodes) {
            for entry in groups(group).filter_map(|entry| Entry::read(entry, coding)) {
                self.apply(entry, &mut source);
            }
        }
        for (number, part) in [0x102, 0x100, 0x103, 0x101].into_iter().zip(crop) {
            if part != 0.0 {
                let part = (part.clamp(-1.0, 0.99) * 65536.0) as i32;
                source.properties.set(number, part.cast_unsigned());
            }
        }
        let properties = &source.properties;
        let description = properties.text(0x381);
        if properties.switch(SHAPE_SWITCHES, 11) == Some(true) {
            return Some(rule(properties, [width, height]));
        }
        // The size of a turned picture is that of the box around it.
        if foliarch_art::is_across(properties) {
            std::mem::swap(&mut width, &mut height);
        }
        let shape = Shape::new(0, PICTURE_FRAME, source.properties, source.mirror);
        let size = [width, height];
        let painter = &mut self.drawings.painter;
        let content = painter.picture_content(&shape, Some(record), size);
        let mut out = turned(content, &shape, size);
        out.description = description;
        Some(out)
    }

    /// Reads a floating object, whose group has been entered.
    pub fn floating(&mut self, is_group: bool) -> Option<Drawing> {
        let mut source = self.source(0);
        source.is_group |= is_group;
        let anchor = source.anchor;
        let shape = self.drawings.shape(source);
        let properties = &shape.properties;
        if properties.switch(SHAPE_SWITCHES, 1) == Some(true) {
            return None;
        }
        let [x, y, width, height] = upright(anchor.edges, properties);
        if properties.switch(SHAPE_SWITCHES, 11) == Some(true) {
            return Some(rule(properties, [width, height]));
        }
        let mut out = object(self, &shape, [width, height]);
        out.description = properties.text(0x381);
        if anchor.is_inline {
            return Some(out);
        }
        if matches!(anchor.wrap, 4 | 5) {
            out.wrap_outline = properties.points(WRAP_POLYGON).and_then(|points| {
                let points = points.iter().map(|p| {
                    let point = p.map(f64::from);
                    geometry::scaled(point, [21600.0; 2])
                });
                let points: Arc<[_]> = points.collect();
                (3..=1000).contains(&points.len()).then_some(points)
            });
        }
        out.placement = Some(placement(&anchor, [x, y], properties));
        Some(out)
    }

    /// The interior of the shape that describes the background of the pages.
    pub fn background(&mut self) -> Option<Fill> {
        let mut out = None;
        while let Some(token) = self.lexer.next() {
            match token {
                Token::Close => break,
                Token::Open if self.lexer.destination() == Some("shp") => {
                    let properties = self.source(0).properties;
                    if properties.switch(FILL_SWITCHES, 4) != Some(false) {
                        out = self.drawings.painter.fill(&properties);
                    }
                }
                Token::Open => self.lexer.skip_group(),
                _ => {}
            }
        }
        out
    }

    /// Reads the rest of the group of a shape.
    fn source(&mut self, depth: usize) -> Source<'a> {
        let mut out = Source::default();
        self.shape_parts(&mut out, depth);
        out
    }

    fn shape_parts(&mut self, out: &mut Source<'a>, depth: usize) {
        while let Some(token) = self.lexer.next() {
            match token {
                Token::Close => return,
                Token::Word(name, value) => shape_word(name, value.unwrap_or(0), out),
                Token::Open => match self.lexer.destination() {
                    Some("shpinst") if depth < 2 * MAX_DEPTH => self.shape_parts(out, depth + 1),
                    Some("shp" | "shpgrp") if depth < 2 * MAX_DEPTH => {
                        let member = self.source(depth + 1);
                        let member = self.drawings.shape(member);
                        out.members.push(member);
                    }
                    Some("sp") => {
                        let coding = self.tables.coding;
                        let nodes = self.lexer.group();
                        if let Some(entry) = Entry::read(&nodes, coding) {
                            self.apply(entry, out);
                        }
                    }
                    Some("shptxt") => {
                        let blocks = self.separate_story();
                        // Word leaves out the text of pictures.
                        if out.kind != Some(PICTURE_FRAME) {
                            out.text = Some(blocks.into());
                        }
                    }
                    _ => self.lexer.skip_group(),
                },
                _ => {}
            }
        }
    }

    /// Applies a property.
    fn apply(&mut self, entry: Entry, out: &mut Source<'a>) {
        let Entry { name, text, nodes } = entry;
        let number = text.trim().parse::<i64>().unwrap_or(0);
        // Colours and positions can use all 32 bits.
        let number = match i32::try_from(number) {
            Ok(number) => number,
            Err(_) => number as u32 as i32,
        };
        match name.as_str() {
            "shapeType" => out.kind = u16::try_from(number).ok(),
            "fFlipH" | "fRelFlipH" => out.mirror[0] = number != 0,
            "fFlipV" | "fRelFlipV" => out.mirror[1] = number != 0,
            "relLeft" => out.place[0] = Some(number),
            "relTop" => out.place[1] = Some(number),
            "relRight" => out.place[2] = Some(number),
            "relBottom" => out.place[3] = Some(number),
            "groupLeft" => out.space[0] = Some(number),
            "groupTop" => out.space[1] = Some(number),
            "groupRight" => out.space[2] = Some(number),
            "groupBottom" => out.space[3] = Some(number),
            "fPseudoInline" => out.anchor.is_inline = number != 0,
            // Later versions of Word order shapes by this.
            "dhgt" if out.anchor.order == 0 => out.anchor.order = number.into(),
            _ => {}
        }
        let properties = &mut out.properties;
        match property(&name) {
            Some(Property::Number(id)) => properties.set(id, number.cast_unsigned()),
            Some(Property::Switch(id, bit)) => properties.set_switch(id, bit, number != 0),
            Some(Property::Text(id)) => {
                let units = text.encode_utf16().chain([0]);
                let data = units.flat_map(u16::to_le_bytes).collect();
                properties.set_data(id, self.drawings.arena.keep(data));
            }
            Some(Property::List(id, width, size)) => {
                let data = list(&text, width, size);
                properties.set_data(id, self.drawings.arena.keep(data));
            }
            Some(Property::Picture(id)) => {
                let picture = groups(nodes)
                    .find(|group| destination(group) == Some("pict"))
                    .and_then(|group| self.drawings.picture(group));
                if let Some((_, record)) = picture {
                    properties.set_data(id, record);
                }
            }
            None => {}
        }
    }

    /// Reads the drawings of Word 95, whose group has been entered.
    pub fn old_drawings(&mut self) -> Vec<Drawing> {
        let mut base = Anchor {
            wrap: 3,
            ..Default::default()
        };
        // Left and top edge of the group around the shapes.
        let mut origin = [0; 2];
        let mut shapes: Vec<OldShape> = Vec::new();
        while let Some(token) = self.lexer.next() {
            let (name, value) = match token {
                Token::Close => break,
                Token::Open if self.lexer.destination() == Some("dptxbxtext") => {
                    let blocks = self.separate_story();
                    if let Some(shape) = shapes.last_mut() {
                        shape.text = Some(blocks.into());
                    }
                    continue;
                }
                Token::Open => {
                    self.lexer.skip_group();
                    continue;
                }
                Token::Word(name, value) => (name, value.unwrap_or(0)),
                _ => continue,
            };
            match name {
                "dobxmargin" => base.base[0] = Some(0),
                "dobxpage" => base.base[0] = Some(1),
                "dobxcolumn" => base.base[0] = Some(2),
                "dobymargin" => base.base[1] = Some(0),
                "dobypage" => base.base[1] = Some(1),
                "dobypara" => base.base[1] = Some(2),
                "dodhgt" => base.order = value.into(),
                "dpline" => shapes.push(OldShape::new(LINE)),
                "dprect" => shapes.push(OldShape::new(RECTANGLE)),
                "dpellipse" => shapes.push(OldShape::new(ELLIPSE)),
                "dptxbx" | "dpcallout" => shapes.push(OldShape::new(TEXT_BOX)),
                "dppolyline" => shapes.push(OldShape::new(0)),
                "dparc" => {
                    shapes.push(OldShape::new(LINE));
                    self.approximated("rtf.drawing", "an arc is drawn as a line");
                }
                "dpx" if shapes.is_empty() => origin[0] = value,
                "dpy" if shapes.is_empty() => origin[1] = value,
                _ => {
                    if let Some(shape) = shapes.last_mut() {
                        shape.word(name, value);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for shape in shapes {
            let [x, y] = [0, 1].map(|i| shape.place[i].saturating_add(origin[i]));
            let source = shape.source(self.drawings.arena);
            let shape = self.drawings.shape(source.0);
            let [width, height] = source.1.map(|side| Twips(side.clamp(0, MAX_SIDE)));
            let mut drawing = object(self, &shape, [width, height]);
            let place = [x, y].map(|v| Twips(v.clamp(-MAX_SIDE, MAX_SIDE)));
            drawing.placement = Some(placement(&base, place, &shape.properties));
            out.push(drawing);
        }
        out
    }
}

/// Name and value of a property.
struct Entry<'n, 'a> {
    name: String,
    text: String,
    nodes: &'n [Node<'a>],
}

impl<'n, 'a> Entry<'n, 'a> {
    fn read(nodes: &'n [Node<'a>], coding: Coding) -> Option<Self> {
        let name = nodes.iter().find_map(|node| node.part("sn"))?;
        let value = nodes.iter().find_map(|node| node.part("sv"));
        let nodes = value.unwrap_or_default();
        let has_picture = groups(nodes).next().is_some();
        Some(Self {
            name: plain(name, coding).trim().to_owned(),
            // The digits of a picture are not text.
            text: match has_picture {
                true => String::new(),
                false => plain(nodes, coding),
            },
            nodes,
        })
    }
}

fn shape_word(name: &str, value: i32, out: &mut Source) {
    let anchor = &mut out.anchor;
    match name {
        "shpgrp" => out.is_group = true,
        "shpleft" => anchor.edges[0] = value,
        "shptop" => anchor.edges[1] = value,
        "shpright" => anchor.edges[2] = value,
        "shpbottom" => anchor.edges[3] = value,
        "shpbxmargin" => anchor.base[0] = Some(0),
        "shpbxpage" => anchor.base[0] = Some(1),
        "shpbxcolumn" => anchor.base[0] = Some(2),
        "shpbymargin" => anchor.base[1] = Some(0),
        "shpbypage" => anchor.base[1] = Some(1),
        "shpbypara" => anchor.base[1] = Some(2),
        "shpwr" => anchor.wrap = value,
        "shpwrk" => anchor.side = value,
        "shpfblwtxt" => anchor.is_below = value != 0,
        "shpz" => anchor.order = value.into(),
        _ => {}
    }
}

/// Position and wrapping, as in the binary format.
fn placement(anchor: &Anchor, [x, y]: [Twips; 2], properties: &Properties) -> Placement {
    let base = |number, own: Option<u32>| properties.get(number).or(own).unwrap_or(2);
    let align = |number, distance| match properties.get(number) {
        Some(1 | 4) => Offset::Start,
        Some(2) => Offset::Center,
        Some(3 | 5) => Offset::End,
        _ => Offset::Fixed(distance),
    };
    let side = match anchor.side {
        1 => WrapSide::Left,
        2 => WrapSide::Right,
        3 => WrapSide::Largest,
        _ => WrapSide::Both,
    };
    let share = |number| {
        let share = properties.get(number).filter(|share| *share > 0)?;
        Some(share.min(10_000) as f32 / 1000.0)
    };
    let distance = |number, usual| properties.signed(number).map_or(Twips(usual), length);
    let is_below = properties.switch(SHAPE_SWITCHES, 5);
    Placement {
        horizontal: (
            match base(0x390, anchor.base[0]) {
                0 => HorizontalAnchor::Margin,
                1 => HorizontalAnchor::Page,
                _ => HorizontalAnchor::Column,
            },
            align(0x38F, x),
        ),
        vertical: (
            match base(0x392, anchor.base[1]) {
                0 => VerticalAnchor::Margin,
                1 => VerticalAnchor::Page,
                _ => VerticalAnchor::Paragraph,
            },
            align(0x391, y),
        ),
        relative_width: share(0x7C0).map(|share| {
            let anchor = match properties.get(0x7C4) {
                Some(0) => HorizontalAnchor::Margin,
                _ => HorizontalAnchor::Page,
            };
            (anchor, share)
        }),
        relative_height: share(0x7C1).map(|share| {
            let anchor = match properties.get(0x7C5) {
                Some(0) => VerticalAnchor::Margin,
                _ => VerticalAnchor::Page,
            };
            (anchor, share)
        }),
        wrap: match anchor.wrap {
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
        behind_text: anchor.wrap == 3 && is_below.unwrap_or(anchor.is_below),
        order: anchor.order,
    }
}

/// A horizontal line that divides the text.
fn rule(properties: &Properties, size: [Twips; 2]) -> Drawing {
    let color = properties.color(FILL_COLOR);
    let fill = Fill::from(color.unwrap_or(Rgb(160, 160, 160)));
    let content = DrawingContent::Shape(Outlines {
        outlines: geometry::rectangle().outlines(Some(&fill), (None, [None; 2])),
        ..Default::default()
    });
    let own = |number| properties.signed(number).filter(|v| *v > 0).map(Twips);
    // Without a width it is as long as the lines of the text.
    let width = own(0x396).unwrap_or(match properties.get(0x393) {
        Some(0) => size[0],
        _ => Twips::ZERO,
    });
    let height = own(0x395).unwrap_or(size[1]);
    Drawing::new(content, width, height.max(Twips(15)))
}

/// A shape of Word 95.
#[derive(Default)]
struct OldShape {
    kind: u16,
    /// Left and top edge, width and height.
    place: [i32; 4],
    points: Vec<[i32; 2]>,
    line_width: Option<i32>,
    dash: u32,
    line: [Option<i32>; 3],
    has_line: bool,
    fill: [Option<i32>; 3],
    pattern: Option<i32>,
    margin: Option<i32>,
    /// Kinds of arrow heads at the start and the end.
    heads: [bool; 2],
    text: Option<Arc<[Block]>>,
}

impl OldShape {
    fn new(kind: u16) -> Self {
        Self {
            kind,
            has_line: true,
            ..Default::default()
        }
    }

    fn word(&mut self, name: &str, value: i32) {
        match name {
            "dpx" => self.place[0] = value,
            "dpy" => self.place[1] = value,
            "dpxsize" => self.place[2] = value,
            "dpysize" => self.place[3] = value,
            "dpptx" => self.points.push([value, 0]),
            "dppty" => {
                if let Some(point) = self.points.last_mut() {
                    point[1] = value;
                }
            }
            "dproundr" => self.kind = ROUND_RECTANGLE,
            "dplinew" => self.line_width = Some(value),
            "dplinehollow" => self.has_line = false,
            "dplinedash" => self.dash = 1,
            "dplinedot" => self.dash = 2,
            "dplinedado" => self.dash = 3,
            "dplinedadodo" => self.dash = 4,
            "dplinecor" => self.line[0] = Some(value),
            "dplinecog" => self.line[1] = Some(value),
            "dplinecob" => self.line[2] = Some(value),
            "dpfillbgcr" => self.fill[0] = Some(value),
            "dpfillbgcg" => self.fill[1] = Some(value),
            "dpfillbgcb" => self.fill[2] = Some(value),
            "dpfillpat" => self.pattern = Some(value),
            "dptxbxmar" => self.margin = Some(value),
            "dpastarthol" | "dpastartsol" => self.heads[0] = true,
            "dpaendhol" | "dpaendsol" => self.heads[1] = true,
            _ => {}
        }
    }

    /// The same in the way of later versions, with its size.
    fn source(self, arena: &Arena) -> (Source<'_>, [i32; 2]) {
        const EMU: i32 = 635;
        let mut out = Source {
            kind: Some(self.kind),
            ..Default::default()
        };
        let properties = &mut out.properties;
        let color = |parts: [Option<i32>; 3]| {
            let [r, g, b] = parts.map(|part| part.unwrap_or(0).clamp(0, 255) as u32);
            r | g << 8 | b << 16
        };
        properties.set_switch(LINE_SWITCHES, 3, self.has_line);
        properties.set(448, color(self.line));
        if let Some(width) = self.line_width {
            properties.set(459, width.clamp(0, 31_680).unsigned_abs() * EMU as u32);
        }
        properties.set(462, self.dash);
        for (number, _) in [(464, 0), (465, 1)].iter().filter(|(_, i)| self.heads[*i]) {
            properties.set(*number, 1);
        }
        // The first pattern is none.
        let has_color = self.fill.iter().any(Option::is_some);
        let is_filled = self.pattern.map_or(has_color, |pattern| pattern != 0);
        properties.set_switch(FILL_SWITCHES, 4, is_filled);
        if has_color {
            properties.set(385, color(self.fill));
        }
        for number in 129..=132 {
            let margin = self.margin.unwrap_or(0).clamp(0, 31_680);
            properties.set(number, margin.unsigned_abs() * EMU as u32);
        }
        let [_, _, mut width, mut height] = self.place;
        match (self.kind, self.points.as_slice()) {
            (LINE, [[x, y], [x2, y2], ..]) => {
                out.mirror = [x > x2, y > y2];
                width = width.max(x.abs_diff(*x2) as i32);
                height = height.max(y.abs_diff(*y2) as i32);
            }
            (0, points) if points.len() > 1 => {
                let count = (points.len().min(0xFFFF) as u16).to_le_bytes();
                let mut data = [count, count, [8, 0]].concat();
                for value in points.iter().take(0xFFFF).flatten() {
                    data.extend(value.to_le_bytes());
                }
                properties.set_data(VERTICES, arena.keep(data));
                properties.set(322, width.max(1).cast_unsigned());
                properties.set(323, height.max(1).cast_unsigned());
                // Lines, not a closed shape, unless the ends meet.
                let is_closed = points.first() == points.last();
                properties.set(0x144, u32::from(is_closed));
                properties.set_switch(FILL_SWITCHES, 4, is_filled && is_closed);
            }
            _ => {}
        }
        out.text = self.text;
        (out, [width, height])
    }
}

impl<'a> Host<'a> for Reader<'a> {
    fn painter(&mut self) -> &mut Painter<'a> {
        &mut self.drawings.painter
    }

    fn text(&mut self, shape: &Shape<'a>, area: [f32; 4]) -> Option<TextBox> {
        let blocks = self.drawings.texts.remove(&shape.id)?;
        Some(text_box(&shape.properties, area, blocks))
    }
}
