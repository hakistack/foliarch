//! Reader for form controls, and for the pictures of embedded objects.
//!
//! Excel describes them in VML. How they look is not part of the file, so that
//! they are drawn in a plain style.

use std::sync::Arc;

use folio_core::drawing::{Drawing, DrawingContent, PathCommand, Shape, ShapeOutline, Stroke};
use folio_core::drawing::{Fill, TextBox};
use folio_core::sheet::{Anchored, CellPoint, MAX_COLUMNS, MAX_ROWS, ObjectPlace, Sheet};
use folio_core::word::{
    Alignment, Block, BreakKind, CellAlign, Color, Inline, Paragraph, ParagraphProps, Rgb, Run,
    RunProps, TextDirection,
};
use folio_core::{Result, Twips};
use roxmltree::Node;

use super::drawing::{is_before_sheet, usual_size};
use crate::docx::body::BodyReader;
use crate::docx::chart::Point;
use crate::docx::damaged_part;
use crate::docx::drawing::child;
use crate::docx::props::hex;
use crate::docx::xml::{integer, qualified_attr};
use crate::package::parse_xml;

const PIXEL: f32 = 15.0;
/// Size of the box or circle before a text.
const MARK: f32 = 11.0 * PIXEL;
/// Space beside such marks, and between a frame and its text.
const SPACE: f32 = 3.0 * PIXEL;
/// Width of the buttons of lists.
const BUTTON: f32 = 16.0 * PIXEL;

const BLACK: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(255, 255, 255);
const FRAME: Rgb = Rgb(0x7A, 0x7A, 0x7A);
const FACE: Rgb = Rgb(0xF0, 0xF0, 0xF0);

/// Reads the controls of a sheet. A damaged part is reported and skipped.
pub(super) fn read(reader: &mut BodyReader, part: &str, sheet: &Sheet) -> Result<Vec<Anchored>> {
    let mut out = Vec::new();
    if let Err(error) = controls(reader, part, sheet, &mut out) {
        damaged_part(error, &mut reader.ctx)?;
    }
    Ok(out)
}

fn controls(
    reader: &mut BodyReader,
    part: &str,
    sheet: &Sheet,
    out: &mut Vec<Anchored>,
) -> Result<()> {
    let Some(xml) = reader.package.read_xml(part)? else {
        return Ok(());
    };
    // Excel writes line breaks as in HTML.
    let xml = xml.replace("<br>", "<br/>");
    let doc = parse_xml(part, &xml, reader.limits)?;
    reader.relationships = reader.package.relationships(part)?;
    for shape in doc.descendants().filter(|n| is_named(n, "shape")) {
        let Some(data) = child(shape, "ClientData") else {
            continue;
        };
        let kind = data.attribute("ObjectType").unwrap_or_default();
        // Comments are not printed with the cells.
        if kind == "Note" || !is_set(data, "PrintObject", true) || is_hidden(shape) {
            continue;
        }
        let Some((from, to)) = anchor(data) else {
            continue;
        };
        let place = ObjectPlace::Between(from, to);
        if is_before_sheet(&place) {
            continue;
        }
        let [width, height] = usual_size(sheet, from, to);
        let content = match child(shape, "imagedata") {
            Some(image) => {
                let id = qualified_attr(image, "relid").unwrap_or_default();
                match reader.related_image(id, &[])? {
                    Some(image) => image.content([0.0; 4]),
                    None => {
                        reader.ctx.unsupported(
                            "xlsx.object",
                            "an embedded object without a picture was dropped",
                        );
                        continue;
                    }
                }
            }
            None => {
                let control = Control {
                    data,
                    size: [width.0 as f32, height.0 as f32],
                    text: text(shape),
                };
                match control.draw(kind, reader, sheet) {
                    Some(shape) => DrawingContent::Shape(shape),
                    None => {
                        reader.ctx.unsupported(
                            "xlsx.control",
                            format!("a form control of the type {kind} was dropped"),
                        );
                        continue;
                    }
                }
            }
        };
        out.push(Anchored {
            place,
            drawing: Arc::new(Drawing::new(content, width, height)),
            is_behind: false,
        });
    }
    Ok(())
}

/// Whether an element has this name in any namespace.
fn is_named(node: &Node, name: &str) -> bool {
    node.tag_name().name() == name
}

fn is_hidden(shape: Node) -> bool {
    let style = shape.attribute("style").unwrap_or_default();
    style.split(';').any(|part| {
        let (name, value) = part.split_once(':').unwrap_or_default();
        name.trim() == "visibility" && value.trim() == "hidden"
    })
}

fn value<'a>(data: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(data, name)
        .map(|n| n.text().unwrap_or_default())
        .map(str::trim)
}

fn is_set(data: Node, name: &str, absent: bool) -> bool {
    value(data, name).map_or(absent, |value| {
        !matches!(value, "False" | "false" | "f" | "0")
    })
}

/// The cells with the corners of a control, and the distances from their left
/// and top edges in pixels.
fn anchor(data: Node) -> Option<(CellPoint, CellPoint)> {
    let numbers: Option<Vec<i32>> = value(data, "Anchor")?.split(',').map(integer).collect();
    let numbers = numbers?;
    let point = |own: &[i32]| CellPoint {
        column: (own[0].max(0) as u32).min(MAX_COLUMNS - 1),
        x: Twips(own[1].saturating_mul(PIXEL as i32)),
        row: (own[2].max(0) as u32).min(MAX_ROWS - 1),
        y: Twips(own[3].saturating_mul(PIXEL as i32)),
    };
    Some((point(numbers.get(..4)?), point(numbers.get(4..8)?)))
}

/// The paragraphs of a control.
fn text(shape: Node) -> Vec<Paragraph> {
    let content = child(shape, "textbox").into_iter();
    let lines = content.flat_map(|n| n.children()).filter(Node::is_element);
    lines
        .map(|line| {
            let style = line.attribute("style").unwrap_or_default();
            let has = |value| style.contains(value);
            let mut runs = Vec::new();
            for node in line
                .descendants()
                .filter(|n| n.is_text() || is_named(n, "br"))
            {
                let text = node.text().unwrap_or_default();
                let mut words = text.split_whitespace().collect::<Vec<_>>().join(" ");
                if text.starts_with(char::is_whitespace) && !words.is_empty() {
                    words.insert(0, ' ');
                }
                if text.ends_with(char::is_whitespace) && !words.is_empty() {
                    words.push(' ');
                }
                let content = match node.is_text() {
                    true if words.is_empty() => continue,
                    true => Inline::Text(words),
                    false => Inline::Break(BreakKind::Line),
                };
                let parents = || node.ancestors().take_while(|n| *n != line);
                let font = parents().find(|n| is_named(n, "font"));
                let is = |name| parents().any(|n| is_named(&n, name));
                let attribute = |name| font.and_then(|n| n.attribute(name));
                let face = attribute("face").map(str::to_owned);
                runs.push(Run {
                    props: RunProps {
                        font: face.clone(),
                        font_east_asia: face.clone(),
                        font_complex: face,
                        size: attribute("size").and_then(integer).map(Twips),
                        color: attribute("color").and_then(hex).map(Color::Rgb),
                        bold: Some(is("b")),
                        italic: Some(is("i")),
                        ..Default::default()
                    },
                    content: vec![content],
                    ..Default::default()
                });
            }
            Paragraph {
                props: ParagraphProps {
                    alignment: Some(match () {
                        () if has("text-align:center") => Alignment::Center,
                        () if has("text-align:right") => Alignment::End,
                        () => Alignment::Start,
                    }),
                    ..Default::default()
                },
                runs,
                ..Default::default()
            }
        })
        .collect()
}

struct Control<'a, 'i> {
    data: Node<'a, 'i>,
    /// Width and height in twips.
    size: [f32; 2],
    text: Vec<Paragraph>,
}

impl Control<'_, '_> {
    fn draw(self, kind: &str, reader: &BodyReader, sheet: &Sheet) -> Option<Shape> {
        let [width, height] = self.size;
        let all = [0.0, 0.0, width, height];
        let frame = |fill| self.path(&rectangle(all), Some(fill), Some(FRAME));
        let align = match value(self.data, "TextVAlign") {
            Some("Center") => CellAlign::Center,
            Some("Bottom") => CellAlign::Bottom,
            _ => CellAlign::Top,
        };
        let button = [width - BUTTON, 0.0, BUTTON.min(width), height];
        Some(match kind {
            "Checkbox" | "Radio" => {
                let top = match align {
                    CellAlign::Top => SPACE,
                    CellAlign::Center => (height - MARK) / 2.0,
                    CellAlign::Bottom => height - MARK - SPACE,
                };
                let mark = self.mark(kind == "Radio", [SPACE, top]);
                let left = MARK + 3.0 * SPACE;
                let text = self.text_box(self.text.clone(), [left, 0.0, 0.0, 0.0], align);
                shape(mark, text)
            }
            "Button" => {
                let text = self.text_box(self.text.clone(), [SPACE; 4], align);
                shape(vec![frame(FACE)], text)
            }
            "GBox" => {
                let title = self.text_box(
                    self.text.clone(),
                    [3.0 * SPACE, 0.0, SPACE, 0.0],
                    CellAlign::Top,
                );
                shape(vec![self.group_line()], title)
            }
            "Label" => shape(
                Vec::new(),
                self.text_box(self.text.clone(), [0.0; 4], align),
            ),
            "Edit" => {
                let text = self.text_box(self.text.clone(), [SPACE; 4], align);
                shape(vec![frame(WHITE)], text)
            }
            "Drop" => {
                let items = self.items(reader, sheet);
                let chosen = self.number("Sel").checked_sub(1);
                let chosen = chosen.and_then(|i| items.into_iter().nth(i));
                let lines = chosen.map(plain).into_iter().collect();
                let insets = [SPACE, 0.0, BUTTON, 0.0];
                let arrow = [button[0] + BUTTON / 4.0, height / 2.0, BUTTON / 2.0];
                shape(
                    vec![
                        frame(WHITE),
                        self.path(&rectangle(button), Some(FACE), Some(FRAME)),
                        self.path(&triangle(arrow, false), Some(BLACK), None),
                    ],
                    self.text_box(lines, insets, CellAlign::Center),
                )
            }
            "List" => {
                let first = self.number("Val");
                // About as many lines as there is room for.
                let room = (height / 240.0) as usize;
                let items = self.items(reader, sheet).into_iter().skip(first).take(room);
                let lines = items.map(plain).collect();
                let text = self.text_box(lines, [SPACE, SPACE / 3.0, 0.0, 0.0], CellAlign::Top);
                shape(vec![frame(WHITE)], text)
            }
            "Spin" | "Scroll" => shape(self.scroll_bar(kind == "Scroll"), None),
            _ => return None,
        })
    }

    /// A path in twips, scaled to the size of the control.
    fn path(&self, path: &[PathCommand], fill: Option<Rgb>, line: Option<Rgb>) -> ShapeOutline {
        let [width, height] = self.size;
        let scaled = |[x, y]: [f32; 2]| [x / width, y / height];
        let steps = path.iter().map(|step| match *step {
            PathCommand::Move(at) => PathCommand::Move(scaled(at)),
            PathCommand::Line(at) => PathCommand::Line(scaled(at)),
            PathCommand::Curve(a, b, at) => PathCommand::Curve(scaled(a), scaled(b), scaled(at)),
            PathCommand::Close => PathCommand::Close,
        });
        ShapeOutline {
            path: steps.collect(),
            fill: fill.map(Fill::from),
            stroke: line.map(|color| Stroke::solid(color, PIXEL)),
            ends: [None; 2],
        }
    }

    fn text_box(
        &self,
        paragraphs: Vec<Paragraph>,
        insets: [f32; 4],
        align: CellAlign,
    ) -> Option<TextBox> {
        let blocks: Vec<_> = paragraphs.into_iter().map(Block::Paragraph).collect();
        (!blocks.is_empty()).then(|| TextBox {
            blocks: blocks.into(),
            before: Vec::new(),
            continues: false,
            area: [0.0, 0.0, 1.0, 1.0],
            insets: insets.map(|inset| Twips(inset as i32)),
            direction: TextDirection::Horizontal,
            stays_upright: false,
            rotation: 0.0,
            clips: false,
            align,
            centered: false,
            columns: None,
            fit_height: false,
            color: Some(BLACK),
            warp: None,
        })
    }

    /// The box or circle of a choice.
    fn mark(&self, is_radio: bool, [x, y]: [f32; 2]) -> Vec<ShapeOutline> {
        let own = [x, y, MARK, MARK];
        let state = self.number("Checked");
        let at = |across: f32, down: f32| [x + MARK * across, y + MARK * down];
        if is_radio {
            let mut out = vec![self.path(&ellipse(own), Some(WHITE), Some(BLACK))];
            if state > 0 {
                let dot = [x + MARK * 0.25, y + MARK * 0.25, MARK * 0.5, MARK * 0.5];
                out.push(self.path(&ellipse(dot), Some(BLACK), None));
            }
            return out;
        }
        // Neither on nor off.
        let fill = if state == 2 { FRAME } else { WHITE };
        let mut out = vec![self.path(&rectangle(own), Some(fill), Some(BLACK))];
        if state == 1 {
            let tick = [
                PathCommand::Move(at(0.2, 0.5)),
                PathCommand::Line(at(0.42, 0.74)),
                PathCommand::Line(at(0.82, 0.26)),
            ];
            let mut tick = self.path(&tick, None, Some(BLACK));
            tick.stroke = Some(Stroke::solid(BLACK, 1.5 * PIXEL));
            out.push(tick);
        }
        out
    }

    /// The line around a group, with a gap for its title.
    fn group_line(&self) -> ShapeOutline {
        let [width, height] = self.size;
        let runs = self.text.iter().take(1).flat_map(|line| &line.runs);
        let (mut size, mut title) = (160, 0.0);
        for run in runs {
            size = run.props.size.unwrap_or(Twips(size)).0;
            for part in &run.content {
                if let Inline::Text(text) = part {
                    // About the width of a letter.
                    title += text.chars().count() as f32 * size as f32 * 0.5;
                }
            }
        }
        let top = size as f32 * 0.6;
        let mut path = Vec::new();
        if title > 0.0 {
            let start = 2.5 * SPACE;
            let end = (start + title + SPACE).min(width);
            path.push(PathCommand::Move([end, top]));
            path.push(PathCommand::Line([width, top]));
            path.push(PathCommand::Line([width, height]));
            path.push(PathCommand::Line([0.0, height]));
            path.push(PathCommand::Line([0.0, top]));
            path.push(PathCommand::Line([start, top]));
        } else {
            path = rectangle([0.0, top, width, height - top]);
        }
        self.path(&path, None, Some(FRAME))
    }

    /// Two buttons with arrows, and between them the place of the value.
    fn scroll_bar(&self, has_track: bool) -> Vec<ShapeOutline> {
        let [width, height] = self.size;
        let across = has_track && width > height;
        let (length, depth) = if across {
            (width, height)
        } else {
            (height, width)
        };
        let end = match has_track {
            true => (18.0 * PIXEL).min(length / 2.0),
            false => length / 2.0,
        };
        // Along the bar and across it.
        let turned = |[x, y, width, height]: [f32; 4]| match across {
            true => [x, y, width, height],
            false => [y, x, height, width],
        };
        let mut out = Vec::new();
        if has_track {
            out.push(self.path(
                &rectangle([0.0, 0.0, width, height]),
                Some(FACE),
                Some(FRAME),
            ));
            let [low, high] = [self.number("Min"), self.number("Max")].map(|v| v as f32);
            let part = (self.number("Val") as f32 - low) / (high - low).max(1.0);
            let room = (length - 3.0 * end).max(0.0);
            let thumb = [end + room * part.clamp(0.0, 1.0), 0.0, end.min(room), depth];
            out.push(self.path(&rectangle(turned(thumb)), Some(WHITE), Some(FRAME)));
        }
        for (start, is_first) in [(0.0, true), (length - end, false)] {
            let own = turned([start, 0.0, end, depth]);
            out.push(self.path(&rectangle(own), Some(FACE), Some(FRAME)));
            let size = own[2].min(own[3]) / 2.0;
            let [x, y] = [own[0] + own[2] / 2.0, own[1] + own[3] / 2.0];
            let arrow = triangle([x - size / 2.0, y, size], is_first);
            // The arrow points up or down; those to the sides swap directions.
            let arrow: Vec<_> = arrow
                .into_iter()
                .map(|step| {
                    let turn = |at: [f32; 2]| match across {
                        true => [x + at[1] - y, y + at[0] - x],
                        false => at,
                    };
                    match step {
                        PathCommand::Move(at) => PathCommand::Move(turn(at)),
                        PathCommand::Line(at) => PathCommand::Line(turn(at)),
                        other => other,
                    }
                })
                .collect();
            out.push(self.path(&arrow, Some(BLACK), None));
        }
        out
    }

    fn number(&self, name: &str) -> usize {
        let number = value(self.data, name).and_then(integer).unwrap_or(0);
        number.max(0) as usize
    }

    /// The texts of a list, which are in cells.
    fn items(&self, reader: &BodyReader, sheet: &Sheet) -> Vec<String> {
        let formula = value(self.data, "FmlaRange").unwrap_or_default();
        let formula = match formula.contains('!') {
            true => formula.to_owned(),
            false => format!("'{}'!{formula}", sheet.name.replace('\'', "''")),
        };
        let cells = reader.charts.cells.as_deref();
        let cells = cells.and_then(|cells| cells(&formula, false));
        let points = cells.map(|cells| cells.points).unwrap_or_default();
        points
            .into_iter()
            .map(|point| match point {
                Point::Empty => String::new(),
                Point::Number(value) => value.to_string(),
                Point::Text(text) => text,
            })
            .collect()
    }
}

fn shape(outlines: Vec<ShapeOutline>, text: Option<TextBox>) -> Shape {
    Shape {
        outlines,
        text,
        halos: Vec::new(),
    }
}

/// A line of a list, in the font that Windows uses there.
fn plain(text: String) -> Paragraph {
    let font = Some("Segoe UI".to_owned());
    Paragraph {
        runs: vec![Run {
            props: RunProps {
                font: font.clone(),
                font_east_asia: font.clone(),
                font_complex: font,
                size: Some(Twips(160)),
                ..Default::default()
            },
            content: vec![Inline::Text(text)],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn rectangle([x, y, width, height]: [f32; 4]) -> Vec<PathCommand> {
    vec![
        PathCommand::Move([x, y]),
        PathCommand::Line([x + width, y]),
        PathCommand::Line([x + width, y + height]),
        PathCommand::Line([x, y + height]),
        PathCommand::Close,
    ]
}

fn ellipse([x, y, width, height]: [f32; 4]) -> Vec<PathCommand> {
    // Distance of control points that comes closest to a circle.
    const HANDLE: f32 = 0.5523;
    let at = |across: f32, down: f32| {
        [
            x + width * (across + 1.0) / 2.0,
            y + height * (down + 1.0) / 2.0,
        ]
    };
    let curve = |[a, b]: [f32; 2], [c, d]: [f32; 2]| {
        PathCommand::Curve(
            at(a + c * HANDLE, b + d * HANDLE),
            at(c + a * HANDLE, d + b * HANDLE),
            at(c, d),
        )
    };
    let sides = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let mut out = vec![PathCommand::Move(at(1.0, 0.0))];
    out.extend((0..4).map(|i| curve(sides[i], sides[(i + 1) % 4])));
    out.push(PathCommand::Close);
    out
}

/// An arrow that points up or down, given its left end, middle and width.
fn triangle([x, y, size]: [f32; 3], up: bool) -> Vec<PathCommand> {
    let tip = if up { -size / 4.0 } else { size / 4.0 };
    vec![
        PathCommand::Move([x, y - tip]),
        PathCommand::Line([x + size, y - tip]),
        PathCommand::Line([x + size / 2.0, y + tip]),
        PathCommand::Close,
    ]
}
