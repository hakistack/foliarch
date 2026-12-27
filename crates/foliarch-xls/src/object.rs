//! Shapes, pictures and form controls on a sheet.
//!
//! Every shape has a record that says what kind of object it is, and maybe one
//! with its text. Both follow the place in the drawing where the shape mentions
//! them. The rules are those of `sc/source/filter/excel/xiescher.cxx` in
//! LibreOffice (MPL-2.0).

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_art::bytes::{u8_at, u16_at};
use foliarch_art::{Host, PICTURE, Painter, Properties, Shape, Store, object, text_box, upright};
use foliarch_core::drawing::{Drawing, DrawingContent, Shape as Outlines, TextBox};
use foliarch_core::excel::{Control, ControlKind, Point, Source, usual_size};
use foliarch_core::sheet::{Anchored, CellPoint, CellShare, ObjectPlace, Sheet};
use foliarch_core::word::{
    Alignment, Block, CellAlign, Inline, Paragraph, ParagraphProps, Rgb, Run, TextDirection,
};
use foliarch_core::{DiagnosticKind, Twips};

use crate::chart::{ChartReader, Node};
use crate::formula::{Form, Links, Tokens};
use crate::record::{Record, RichText};
use crate::sheet::Rest;
use crate::style::Styles;

/// Numbers of properties.
const TEXT_SWITCHES: u16 = 0xBF;
const SHAPE_SWITCHES: u16 = 0x3BF;

/// Kinds of objects.
const CHART: u16 = 5;
const PICTURE_OBJECT: u16 = 8;
const NOTE: u16 = 25;

/// Space around text that Excel chooses (`EXC_OBJ_TEXT_MARGIN`).
const MARGIN: Twips = Twips(31);

/// An object on a sheet, apart from its place and look.
pub(crate) struct Object<'a> {
    pub data: &'a [u8],
    /// Where the records of a chart start.
    pub chart: Option<usize>,
}

impl<'a> Object<'a> {
    /// The content of one of its parts (MS-XLS 2.4.181).
    fn part(&self, number: u16) -> Option<&'a [u8]> {
        let mut rest = self.data;
        while let (Some(id), Some(len)) = (u16_at(rest, 0), u16_at(rest, 2)) {
            let content = &rest[4..];
            // The length of the last part is not always right.
            let (content, after) = content.split_at(content.len().min(len.into()));
            if id == number {
                return Some(content);
            }
            rest = after;
        }
        None
    }

    fn word(&self, part: u16, at: usize) -> u16 {
        let word = self.part(part).and_then(|part| u16_at(part, at));
        word.unwrap_or(0)
    }

    pub fn kind(&self) -> u16 {
        self.word(0x15, 0)
    }

    fn is_printed(&self) -> bool {
        self.word(0x15, 4) & 0x10 != 0
    }
}

/// The text of an object with what the record says about it (MS-XLS 2.4.329).
struct Text {
    text: RichText,
    alignment: Alignment,
    align: CellAlign,
    direction: TextDirection,
}

impl Text {
    fn read(record: &Record) -> Self {
        let word = |at| u16_at(record.data, at).unwrap_or(0);
        let (across, down) = (word(0) >> 1 & 7, word(0) >> 4 & 7);
        let direction = match word(2) {
            1 => TextDirection::Upright,
            2 => TextDirection::Up,
            3 => TextDirection::Down,
            _ => TextDirection::Horizontal,
        };
        // Lines that run up or down start at another side of the box.
        let (line, block) = match direction {
            TextDirection::Horizontal => (across, down),
            TextDirection::Up => ([down, 3, 2, 1, 4][usize::from(down.min(4))], across),
            _ => (down, [across, 3, 2, 1, 4][usize::from(across.min(4))]),
        };
        Self {
            text: record.shape_text().0,
            alignment: match line {
                2 => Alignment::Center,
                3 => Alignment::End,
                4 => Alignment::Justify,
                _ => Alignment::Start,
            },
            align: match block {
                2 => CellAlign::Center,
                3 => CellAlign::Bottom,
                _ => CellAlign::Top,
            },
            direction,
        }
    }

    fn paragraphs(&self, styles: &Styles) -> Vec<Paragraph> {
        let new = || Paragraph {
            props: ParagraphProps {
                alignment: Some(self.alignment),
                ..Default::default()
            }
            .into(),
            mark: styles.font(0).into(),
            ..Default::default()
        };
        let mut out = vec![new()];
        for (props, text) in styles.runs(&self.text, Some(0)) {
            for (index, line) in text.split('\n').enumerate() {
                if index > 0 {
                    out.push(new());
                }
                let Some(paragraph) = out.last_mut() else {
                    continue;
                };
                paragraph.mark = props.clone().into();
                if !line.is_empty() {
                    paragraph.runs.push(Run {
                        props: props.clone().into(),
                        content: vec![Inline::Text(line.to_owned())],
                        ..Default::default()
                    });
                }
            }
        }
        out
    }
}

/// Draws the objects of all sheets.
pub(crate) struct Artist<'a> {
    pub stream: &'a [u8],
    pub palette: &'a [Rgb],
    pub date_1904: bool,
    pub store: Store<'a>,
    pub painter: Painter<'a>,
    pub styles: &'a Styles,
    pub links: &'a Links,
    pub source: &'a Source,
}

/// Draws the objects of a sheet.
struct SheetArtist<'a, 'r> {
    all: &'r mut Artist<'a>,
    sheet: &'a Sheet,
    /// Address of the drawing in memory.
    start: usize,
    /// By the place in the drawing.
    objects: HashMap<usize, &'a Object<'a>>,
    texts: HashMap<usize, &'a Record<'a>>,
}

impl<'a> Artist<'a> {
    /// The objects of a sheet from the lowest to the highest.
    pub fn sheet(&mut self, rest: &'a Rest<'a>, sheet: &'a Sheet) -> Vec<Anchored> {
        if let Some(start) = rest.chart {
            let print = &sheet.print;
            let [left, top, right, bottom] = print.margins;
            let width = Twips((print.paper[0].0 - left.0 - right.0).max(1));
            let height = Twips((print.paper[1].0 - top.0 - bottom.0).max(1));
            let content = self.chart(start, [width, height]);
            let chart = content.map(|content| Anchored {
                place: ObjectPlace::Fixed(Twips::ZERO, Twips::ZERO),
                drawing: Arc::new(Drawing::new(content, width, height)),
                is_behind: false,
            });
            return chart.into_iter().collect();
        }
        let page = self.store.page(&rest.drawing);
        let mut artist = SheetArtist {
            all: self,
            sheet,
            start: rest.drawing.as_ptr().addr(),
            objects: rest.objects.iter().map(|(at, own)| (*at, own)).collect(),
            texts: rest.texts.iter().map(|(at, own)| (*at, own)).collect(),
        };
        let shapes = page.map(|(page, _)| page.shapes).unwrap_or_default();
        let shapes = shapes.into_iter().filter_map(|shape| artist.top(shape));
        shapes.collect()
    }

    /// The chart that starts at a position in the stream.
    fn chart(&mut self, start: usize, size: [Twips; 2]) -> Option<DrawingContent> {
        let root = Node::read(self.stream, start)?;
        let mut reader = ChartReader::new(
            self.styles,
            self.links,
            self.source,
            self.palette,
            &mut self.painter,
        );
        let chart = reader.chart(&root, size, self.date_1904)?;
        Some(DrawingContent::Chart(Arc::new(chart)))
    }
}

fn is_hidden(shape: &Shape) -> bool {
    shape.properties.switch(SHAPE_SWITCHES, 1) == Some(true)
}

/// The corners of a shape.
fn anchor(shape: &Shape) -> Option<[CellShare; 2]> {
    let bytes = shape.anchor?;
    let corner = |at| {
        let word = |i: usize| u16_at(bytes, at + 2 * i);
        Some(CellShare {
            column: u32::from(word(0)?.min(0xFF)),
            x: f32::from(word(1)?.min(1024)) / 1024.0,
            row: word(2)?.into(),
            y: f32::from(word(3)?.min(256)) / 256.0,
        })
    };
    Some([corner(2)?, corner(10)?])
}

/// About how large the area between two corners is.
fn size([from, to]: [CellShare; 2], sheet: &Sheet) -> [Twips; 2] {
    let start = |at: CellShare| CellPoint {
        row: at.row,
        column: at.column,
        ..Default::default()
    };
    let inside = |at: CellShare| {
        let next = CellPoint {
            row: at.row + 1,
            column: at.column + 1,
            ..Default::default()
        };
        let [width, height] = usual_size(sheet, start(at), next);
        [width.0 as f32 * at.x, height.0 as f32 * at.y]
    };
    let ([left, top], [right, bottom]) = (inside(from), inside(to));
    let [width, height] = usual_size(sheet, start(from), start(to));
    [
        Twips((width.0 as f32 - left + right).max(1.0) as i32),
        Twips((height.0 as f32 - top + bottom).max(1.0) as i32),
    ]
}

impl<'a> SheetArtist<'a, '_> {
    /// Where a part of a shape is in the drawing, which is also the place of
    /// the record that belongs to it.
    fn place(&self, part: Option<&[u8]>) -> Option<usize> {
        let part = part?;
        Some(part.as_ptr().addr().checked_sub(self.start)? + part.len())
    }

    fn object(&self, shape: &Shape) -> Option<&'a Object<'a>> {
        let place = self.place(shape.data)?;
        self.objects.get(&place).copied()
    }

    fn unsupported(&mut self, code: &'static str, message: impl Into<String>) {
        let diagnostics = &mut self.all.painter.diagnostics;
        diagnostics.report(DiagnosticKind::Unsupported, code, message);
    }

    /// Leaves out the members of a group that are not shown.
    fn shown(&self, mut shape: Shape<'a>) -> Option<Shape<'a>> {
        let object = self.object(&shape);
        let is_shown = object.is_none_or(|object| object.is_printed() && object.kind() != NOTE);
        if !is_shown || is_hidden(&shape) {
            return None;
        }
        let members = std::mem::take(&mut shape.members).into_iter();
        shape.members = members.filter_map(|member| self.shown(member)).collect();
        Some(shape)
    }

    fn top(&mut self, shape: Shape<'a>) -> Option<Anchored> {
        let shape = self.shown(shape)?;
        let corners = anchor(&shape)?;
        // What is left of objects in rows and columns that were removed.
        if corners[0] == corners[1] {
            return None;
        }
        let [width, height] = size(corners, self.sheet).map(|side| side.0);
        let [.., width, height] = upright([0, 0, width, height], &shape.properties);
        let mut drawing = object(self, &shape, [width, height]);
        drawing.description = shape.properties.text(0x381);
        Some(Anchored {
            place: ObjectPlace::Shares(corners[0], corners[1]),
            drawing: Arc::new(drawing),
            is_behind: false,
        })
    }

    fn own_text(&self, shape: &Shape) -> Option<Text> {
        let place = self.place(shape.text)?;
        Some(Text::read(self.texts.get(&place)?))
    }

    fn control(&self, own: &Object, kind: ControlKind, shape: &Shape, size: [Twips; 2]) -> Control {
        let text = self.own_text(shape);
        let mut out = Control {
            kind,
            size,
            align: text.as_ref().map_or(CellAlign::Top, |text| text.align),
            text: text.map_or_else(Vec::new, |text| text.paragraphs(self.all.styles)),
            state: own.word(0x0A, 0).into(),
            range: [4, 6, 8].map(|at| usize::from(own.word(0x0C, at))),
            items: Vec::new(),
            chosen: 0,
        };
        if let Some(list) = own.part(0x13) {
            let len = usize::from(u16_at(list, 0).unwrap_or(0));
            let after = list.get(2 + len..).unwrap_or_default();
            out.chosen = u16_at(after, 2).unwrap_or(0).into();
            let formula = list.get(2..2 + len).unwrap_or_default();
            out.items = self.items(formula).unwrap_or_default();
        }
        out
    }

    /// The entries of a list, which are in cells.
    fn items(&self, formula: &[u8]) -> Option<Vec<String>> {
        let len = usize::from(u16_at(formula, 0)? & 0x7FFF);
        let tokens = Tokens::split(formula.get(6..)?, len)?;
        let mut text = self.all.links.text(tokens, (0, 0), Form::Cell)?;
        if !text.contains('!') {
            text = format!("'{}'!{text}", self.sheet.name.replace('\'', "''"));
        }
        let cells = self.all.source.read(&text, false)?;
        Some(cells.points.into_iter().map(Point::into_text).collect())
    }
}

/// The form control that a kind of object is.
fn control(kind: u16) -> Option<ControlKind> {
    Some(match kind {
        7 => ControlKind::Button,
        11 => ControlKind::CheckBox,
        12 => ControlKind::Radio,
        13 => ControlKind::Edit,
        14 => ControlKind::Label,
        16 => ControlKind::Spinner,
        17 => ControlKind::ScrollBar,
        18 => ControlKind::List,
        19 => ControlKind::GroupBox,
        20 => ControlKind::DropDown,
        _ => return None,
    })
}

/// Space between a box and its text. Excel chooses it if the switches of the box
/// say so or if there are none, but not if they leave it open.
fn insets(properties: &Properties) -> [Twips; 4] {
    let has_switches = properties.get(TEXT_SWITCHES).is_some();
    match properties.switch(TEXT_SWITCHES, 3) == Some(true) || !has_switches {
        true => [MARGIN; 4],
        false => foliarch_art::insets(properties),
    }
}

impl<'a> Host<'a> for SheetArtist<'a, '_> {
    fn painter(&mut self) -> &mut Painter<'a> {
        &mut self.all.painter
    }

    fn text(&mut self, shape: &Shape<'a>, area: [f32; 4]) -> Option<TextBox> {
        let text = self.own_text(shape)?;
        if text.text.units.is_empty() {
            return None;
        }
        let blocks = text.paragraphs(self.all.styles).into_iter();
        let blocks = blocks.map(Block::Paragraph).collect();
        Some(TextBox {
            insets: insets(&shape.properties),
            direction: text.direction,
            align: text.align,
            ..text_box(&shape.properties, area, blocks)
        })
    }

    fn content(&mut self, shape: &Shape<'a>, size: [Twips; 2]) -> Option<DrawingContent> {
        let own = self.object(shape)?;
        let nothing = DrawingContent::Shape(Outlines::default());
        let kind = own.kind();
        if kind == CHART {
            let chart = own.chart.and_then(|start| self.all.chart(start, size));
            return Some(chart.unwrap_or(nothing));
        }
        if kind == PICTURE_OBJECT && shape.properties.get(PICTURE).is_none() {
            self.unsupported(
                "xls.object",
                "an embedded object without a picture was dropped",
            );
            return Some(nothing);
        }
        let kind = control(kind)?;
        if kind == ControlKind::DropDown && is_filter_button(own) {
            return Some(nothing);
        }
        let control = self.control(own, kind, shape, size);
        Some(DrawingContent::Shape(control.draw()))
    }
}

/// Whether a list is the button of a filter, which is not printed.
fn is_filter_button(own: &Object) -> bool {
    let list = own.part(0x13).unwrap_or_default();
    let len = usize::from(u16_at(list, 0).unwrap_or(0));
    u8_at(list, 2 + len + 8).is_some_and(|flags| flags & 3 == 2)
}
