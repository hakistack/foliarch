//! Reader for form controls, which are drawn about as LibreOffice prints them.

use std::f64::consts::TAU;

use oficrab_core::Twips;
use oficrab_core::drawing::{PathCommand, Shape, ShapeOutline, Stroke, TextBox};
use oficrab_core::geometry::{WHOLE, arc, rectangle, scaled};
use oficrab_core::word::{
    Alignment, Block, CellAlign, Inline, Paragraph, Rgb, Run, RunProps, TextDirection,
};
use roxmltree::Node;

use crate::graphic::Look;
use crate::style::Styles;
use crate::text::alignment;
use crate::xml::{children, color, get, is, is_true, local};

const BLACK: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(255, 255, 255);
/// Surface of buttons without a colour of their own.
const FACE: Rgb = Rgb(0xC0, 0xC0, 0xC0);
/// Width of lines, size of a box or circle to choose, and the space around it
/// in twips.
const LINE: f32 = 15.0;
const MARK: f64 = 165.0;
const SPACE: f64 = 45.0;

/// The definition of a control: the element with this identifier in the forms
/// of the sheet that contains `n`.
pub(crate) fn definition<'d, 'x>(n: Node<'d, 'x>) -> Option<Node<'d, 'x>> {
    let id = get(n, "draw:control")?;
    let table = n.ancestors().find(|n| is(*n, "table:table"))?;
    let forms = table.children().find(|n| is(*n, "office:forms"))?;
    let mut all = forms.descendants();
    all.find(|n| get(*n, "form:id") == Some(id))
}

/// Draws the control that `n` places with a size in twips; `None` if its kind
/// is not known.
pub(crate) fn draw(
    n: Node,
    definition: Node,
    look: &Look,
    styles: &Styles,
    size: [f64; 2],
) -> Option<Shape> {
    let text = |name| get(definition, name).unwrap_or_default().to_owned();
    let own = look.get("fo:background-color").and_then(color);
    let has_border = look.get("fo:border") != Some("none");
    let whole = |fill: Option<Rgb>, line: Option<Rgb>| ShapeOutline {
        path: rectangle().paths.remove(0).steps,
        fill: fill.map(Into::into),
        stroke: line.map(|color| Stroke::solid(color, LINE)),
        ends: [None; 2],
    };
    let mut align = match look.get("draw:textarea-vertical-align") {
        Some("top") => CellAlign::Top,
        Some("bottom") => CellAlign::Bottom,
        _ => CellAlign::Center,
    };
    let mut usual = Alignment::Start;
    let mut left = SPACE;
    let (outlines, words) = match local(definition, "form") {
        "button" => {
            usual = Alignment::Center;
            (
                vec![whole(Some(own.unwrap_or(FACE)), None)],
                text("form:label"),
            )
        }
        kind @ ("checkbox" | "radio") => {
            let is_on = get(definition, "form:current-state").or(get(definition, "form:state"))
                == Some("checked")
                || is_true(
                    get(definition, "form:current-selected").or(get(definition, "form:selected")),
                );
            let top = match align {
                CellAlign::Top => SPACE,
                CellAlign::Center => (size[1] - MARK) / 2.0,
                CellAlign::Bottom => size[1] - MARK - SPACE,
            };
            left = MARK + 3.0 * SPACE;
            let mut outlines: Vec<_> = own
                .map(|fill| whole(Some(fill), None))
                .into_iter()
                .collect();
            outlines.extend(mark(kind == "radio", is_on, [SPACE, top], size));
            (outlines, text("form:label"))
        }
        "fixed-text" => {
            align = CellAlign::Top;
            let fill = own.map(|fill| whole(Some(fill), None));
            (fill.into_iter().collect(), text("form:label"))
        }
        kind @ ("text" | "textarea" | "password" | "formatted-text" | "number" | "date"
        | "time" | "combobox" | "listbox" | "file" | "image" | "image-frame") => {
            let mut value = get(definition, "form:current-value").or(get(definition, "form:value"));
            if kind == "listbox" {
                let mut items = children(Some(definition), "form:option");
                let item = items.find(|n| is_true(get(*n, "form:current-selected")));
                value = item.and_then(|n| get(n, "form:label"));
            }
            if kind == "textarea" {
                align = CellAlign::Top;
            }
            let value = value.unwrap_or_default();
            let value = match kind {
                "password" => "*".repeat(value.chars().count().min(100)),
                "image" | "image-frame" => String::new(),
                _ => value.to_owned(),
            };
            let line = has_border.then_some(BLACK);
            (vec![whole(Some(own.unwrap_or(WHITE)), line)], value)
        }
        _ => return None,
    };

    let chain = styles.chain("paragraph", get(n, "draw:text-style-name"));
    let mut props = RunProps {
        font: Some("DejaVu Sans".to_owned()),
        size: Some(Twips(160)),
        ..Default::default()
    };
    props.overlay(&styles.run_props(&chain.clone().without_default()));
    let own = chain.get("style:paragraph-properties", "fo:text-align");
    let mut paragraph = Paragraph::default();
    paragraph.props.alignment = own.and_then(alignment).or(Some(usual));
    paragraph.runs.push(Run {
        props,
        content: vec![Inline::Text(words.clone())],
        ..Default::default()
    });
    Some(Shape {
        outlines,
        text: (!words.trim().is_empty()).then(|| TextBox {
            blocks: vec![Block::Paragraph(paragraph)].into(),
            before: Vec::new(),
            continues: false,
            area: WHOLE,
            insets: [left, 0.0, SPACE, 0.0].map(|side| Twips(side as i32)),
            direction: TextDirection::Horizontal,
            stays_upright: false,
            rotation: 0.0,
            clips: true,
            align,
            centered: false,
            columns: None,
            fit_height: false,
            color: Some(BLACK),
            warp: None,
        }),
        halos: Vec::new(),
    })
}

/// The box or circle of a choice in an area of this size.
fn mark(is_round: bool, is_on: bool, [x, y]: [f64; 2], size: [f64; 2]) -> Vec<ShapeOutline> {
    let size = size.map(|side| side.max(1.0));
    let at = |across: f64, down: f64| scaled([x + MARK * across, y + MARK * down], size);
    let outline = |path, fill: Option<Rgb>, line: Option<f32>| ShapeOutline {
        path,
        fill: fill.map(Into::into),
        stroke: line.map(|width| Stroke::solid(BLACK, width)),
        ends: [None; 2],
    };
    let mut out = Vec::new();
    if is_round {
        let circle = |radius: f64| {
            let middle = [x + MARK / 2.0, y + MARK / 2.0];
            let mut path = vec![PathCommand::Move(scaled(
                [middle[0] + radius, middle[1]],
                size,
            ))];
            arc(middle, [radius; 2], 0.0, TAU, size, &mut path);
            path.push(PathCommand::Close);
            path
        };
        out.push(outline(circle(MARK / 2.0), Some(WHITE), Some(LINE)));
        if is_on {
            out.push(outline(circle(MARK / 4.0), Some(BLACK), None));
        }
        return out;
    }
    let corners = [at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)];
    let mut path: Vec<_> = corners.map(PathCommand::Line).into();
    path[0] = PathCommand::Move(corners[0]);
    path.push(PathCommand::Close);
    out.push(outline(path, Some(WHITE), Some(LINE)));
    if is_on {
        let tick = vec![
            PathCommand::Move(at(0.2, 0.5)),
            PathCommand::Line(at(0.42, 0.74)),
            PathCommand::Line(at(0.82, 0.26)),
        ];
        out.push(outline(tick, None, Some(1.5 * LINE)));
    }
    out
}
