//! Reader for form controls, and for the pictures of embedded objects.
//!
//! Excel describes them in VML.

use std::sync::Arc;

use foliarch_core::drawing::{Drawing, DrawingContent};
use foliarch_core::excel::{Control, ControlKind, Point, is_before_sheet, usual_size};
use foliarch_core::sheet::{Anchored, CellPoint, MAX_COLUMNS, MAX_ROWS, ObjectPlace, Sheet};
use foliarch_core::word::{
    Alignment, BreakKind, CellAlign, Color, Inline, Paragraph, ParagraphProps, Run, RunProps,
};
use foliarch_core::{Result, Twips};
use roxmltree::Node;

use crate::docx::body::BodyReader;
use crate::docx::damaged_part;
use crate::docx::drawing::child;
use crate::docx::props::hex;
use crate::docx::xml::{integer, qualified_attr};
use crate::package::parse_xml;

/// Pixels of the screen, which places are given in.
const PIXEL: i32 = 15;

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
                let own = control(data, kind, [width, height], text(shape), reader, sheet);
                match own {
                    Some(control) => DrawingContent::Shape(control.draw()),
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
        x: Twips(own[1].saturating_mul(PIXEL)),
        row: (own[2].max(0) as u32).min(MAX_ROWS - 1),
        y: Twips(own[3].saturating_mul(PIXEL)),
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
                    }
                    .into(),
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
                }
                .into(),
                runs,
                ..Default::default()
            }
        })
        .collect()
}

/// A control of a kind that Excel names; `None` for others.
fn control(
    data: Node,
    kind: &str,
    size: [Twips; 2],
    text: Vec<Paragraph>,
    reader: &BodyReader,
    sheet: &Sheet,
) -> Option<Control> {
    let kind = match kind {
        "Checkbox" => ControlKind::CheckBox,
        "Radio" => ControlKind::Radio,
        "Button" => ControlKind::Button,
        "GBox" => ControlKind::GroupBox,
        "Label" => ControlKind::Label,
        "Edit" => ControlKind::Edit,
        "Drop" => ControlKind::DropDown,
        "List" => ControlKind::List,
        "Spin" => ControlKind::Spinner,
        "Scroll" => ControlKind::ScrollBar,
        _ => return None,
    };
    let number = |name| {
        let number = value(data, name).and_then(integer).unwrap_or(0);
        number.max(0) as usize
    };
    Some(Control {
        kind,
        size,
        text,
        align: match value(data, "TextVAlign") {
            Some("Center") => CellAlign::Center,
            Some("Bottom") => CellAlign::Bottom,
            _ => CellAlign::Top,
        },
        state: number("Checked"),
        range: ["Val", "Min", "Max"].map(number),
        items: match kind {
            ControlKind::DropDown | ControlKind::List => items(data, reader, sheet),
            _ => Vec::new(),
        },
        chosen: number("Sel"),
    })
}

/// The texts of a list, which are in cells.
fn items(data: Node, reader: &BodyReader, sheet: &Sheet) -> Vec<String> {
    let formula = value(data, "FmlaRange").unwrap_or_default();
    let formula = match formula.contains('!') {
        true => formula.to_owned(),
        false => format!("'{}'!{formula}", sheet.name.replace('\'', "''")),
    };
    let cells = reader.charts.cells.as_deref();
    let cells = cells.and_then(|cells| cells(&formula, false));
    let points = cells.map(|cells| cells.points).unwrap_or_default();
    points.into_iter().map(Point::into_text).collect()
}
