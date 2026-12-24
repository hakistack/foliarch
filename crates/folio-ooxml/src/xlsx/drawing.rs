//! Reader for the pictures, shapes and charts on a sheet.

use std::sync::Arc;

use folio_core::drawing::Drawing;
use folio_core::sheet::{
    Anchored, CellPoint, ColumnWidth, MAX_COLUMNS, MAX_ROWS, ObjectPlace, Sheet,
};
use folio_core::{Result, Twips};
use roxmltree::Node;

use crate::docx::body::BodyReader;
use crate::docx::damaged_part;
use crate::docx::drawing::{child, emu, turn};
use crate::docx::xml::{find, integer, is_on, limited};
use crate::package::parse_xml;

/// Reads the objects of a sheet from its drawing part. A damaged part is
/// reported and skipped.
pub(super) fn read(reader: &mut BodyReader, part: &str, sheet: &Sheet) -> Result<Vec<Anchored>> {
    let mut out = Vec::new();
    if let Err(error) = objects(reader, part, sheet, &mut out) {
        damaged_part(error, &mut reader.ctx)?;
    }
    Ok(out)
}

fn objects(
    reader: &mut BodyReader,
    part: &str,
    sheet: &Sheet,
    out: &mut Vec<Anchored>,
) -> Result<()> {
    let Some(xml) = reader.package.read_xml(part)? else {
        return Ok(());
    };
    let doc = parse_xml(part, &xml, reader.limits)?;
    reader.relationships = reader.package.relationships(part)?;
    // Objects of newer kinds come with a second form for older programs.
    let anchors = doc.root_element().children().flat_map(|n| {
        let choice = match n.tag_name().name() {
            "AlternateContent" => child(n, "Choice"),
            _ => None,
        };
        let inside = choice.into_iter().flat_map(|choice| choice.children());
        inside.chain(choice.is_none().then_some(n))
    });
    for anchor in anchors.filter(Node::is_element) {
        let printed = child(anchor, "clientData").and_then(|n| n.attribute("fPrintsWithSheet"));
        if !is_on(printed) {
            continue;
        }
        let Some((object, properties)) = object(anchor) else {
            continue;
        };
        let hidden = properties.and_then(|n| n.attribute("hidden"));
        if hidden.is_some_and(|v| is_on(Some(v))) {
            continue;
        }
        let Some((place, [width, height])) = place(anchor, object, sheet) else {
            continue;
        };
        if is_before_sheet(&place) {
            reader.ctx.unsupported(
                "xlsx.object-outside-sheet",
                "an object that starts before the first cell was left out",
            );
            continue;
        }
        let content = reader.graphic(content(object), width, height, 0)?;
        let mut drawing = Drawing::new(content, width, height);
        turn(&mut drawing, object);
        let description = properties.and_then(|n| n.attribute("descr"));
        drawing.description = description.filter(|d| !d.is_empty()).map(Into::into);
        out.push(Anchored {
            place,
            drawing: Arc::new(drawing),
            is_behind: false,
        });
    }
    Ok(())
}

/// The object in an anchor and its general properties.
fn object<'a, 'i>(anchor: Node<'a, 'i>) -> Option<(Node<'a, 'i>, Option<Node<'a, 'i>>)> {
    let is_object = |n: &Node| {
        let names = ["pic", "sp", "cxnSp", "grpSp", "graphicFrame"];
        names.contains(&n.tag_name().name())
    };
    // The first form is for programs that know the newest features.
    let nested = child(anchor, "AlternateContent").and_then(|n| child(n, "Choice"));
    let object = anchor.children().find(is_object);
    let object = object.or_else(|| nested?.children().find(is_object))?;
    let mut properties = object.children().filter_map(|n| child(n, "cNvPr"));
    Some((object, properties.next()))
}

/// What a frame around a chart contains, or the object itself.
fn content<'a, 'i>(object: Node<'a, 'i>) -> Node<'a, 'i> {
    if object.tag_name().name() != "graphicFrame" {
        return object;
    }
    let data = find(object, "graphicData");
    data.and_then(|n| n.first_element_child()).unwrap_or(object)
}

fn point(anchor: Node, name: &str) -> Option<CellPoint> {
    let node = child(anchor, name)?;
    let text = |name| child(node, name).and_then(|n| n.text());
    let index = |name, count: u32| {
        let index = text(name).and_then(integer).unwrap_or(0).max(0) as u32;
        index.min(count - 1)
    };
    let offset = |name| {
        let emu = text(name).and_then(|v| v.trim().parse().ok());
        limited(Twips::from_emu(emu.unwrap_or(0)))
    };
    Some(CellPoint {
        row: index("row", MAX_ROWS),
        column: index("col", MAX_COLUMNS),
        x: offset("colOff"),
        y: offset("rowOff"),
    })
}

/// Whether an object starts to the left of or above the first cell. Calc leaves
/// those out, too.
pub(super) fn is_before_sheet(place: &ObjectPlace) -> bool {
    match place {
        ObjectPlace::Between(from, _) | ObjectPlace::At(from, _) => {
            from.column == 0 && from.x < Twips::ZERO || from.row == 0 && from.y < Twips::ZERO
        }
        ObjectPlace::Fixed(x, y) => *x < Twips::ZERO || *y < Twips::ZERO,
    }
}

/// Where an object is and how large.
fn place(anchor: Node, object: Node, sheet: &Sheet) -> Option<(ObjectPlace, [Twips; 2])> {
    let extent = |node: Option<Node>| {
        let size = |name| node.and_then(|n| emu(n, name)).unwrap_or_default();
        [size("cx"), size("cy")].map(|v| v.max(Twips::ZERO))
    };
    let properties = child(object, "spPr").or_else(|| child(object, "grpSpPr"));
    let transform = properties.and_then(|n| child(n, "xfrm"));
    let turn = transform.and_then(|n| n.attribute("rot").and_then(integer));
    let is_on_side = (2_700_000..8_100_000).contains(&turn.unwrap_or(0).rem_euclid(10_800_000));
    Some(match anchor.tag_name().name() {
        "twoCellAnchor" => {
            let (from, to) = (point(anchor, "from")?, point(anchor, "to")?);
            let size = transform.map(|n| extent(child(n, "ext")));
            let size = size.filter(|size| *size != [Twips::ZERO; 2]);
            // Objects that do not grow with the cells keep their own size.
            let is_fixed = matches!(anchor.attribute("editAs"), Some("oneCell" | "absolute"));
            let fixed = size.filter(|[x, y]| is_fixed && *x > Twips::ZERO && *y > Twips::ZERO);
            let place = match fixed {
                Some([width, height]) if is_on_side => ObjectPlace::At(from, [height, width]),
                Some(size) => ObjectPlace::At(from, size),
                None => ObjectPlace::Between(from, to),
            };
            (place, size.unwrap_or_else(|| usual_size(sheet, from, to)))
        }
        "oneCellAnchor" => {
            let from = point(anchor, "from")?;
            let size = extent(child(anchor, "ext"));
            (ObjectPlace::At(from, size), size)
        }
        "absoluteAnchor" => {
            let position = child(anchor, "pos")?;
            let side = |name| emu(position, name).unwrap_or_default();
            let place = ObjectPlace::Fixed(side("x"), side("y"));
            (place, extent(child(anchor, "ext")))
        }
        _ => return None,
    })
}

/// About how large the area between two positions is. Only the layout knows
/// the size exactly, because it depends on fonts, but shapes on top of a chart
/// need one now.
pub(super) fn usual_size(sheet: &Sheet, from: CellPoint, to: CellPoint) -> [Twips; 2] {
    // A digit of Calibri with 11 points is seven pixels wide.
    let width = |column| {
        let span = sheet
            .columns
            .iter()
            .find(|c| (c.first..=c.last).contains(&column));
        if span.is_some_and(|span| span.hidden) {
            return 0;
        }
        match span
            .and_then(|span| span.width)
            .unwrap_or(sheet.default_width)
        {
            ColumnWidth::Digits(digits) => (digits * 105.0) as i32,
            ColumnWidth::Content(digits) => (digits * 105.0) as i32 + 75,
            ColumnWidth::Length(length) => length.0,
            ColumnWidth::Fitted => 0,
        }
    };
    let height = |row| {
        let row = sheet.rows.get(&row).unwrap_or(&sheet.default_row);
        if row.hidden {
            0
        } else {
            row.height.unwrap_or(Twips(300)).0
        }
    };
    // No object is larger than this many cells.
    let across = (from.column..to.column).take(1000).map(width).sum::<i32>();
    let down = (from.row..to.row).take(5000).map(height).sum::<i32>();
    [
        limited(Twips(across) - from.x + to.x).max(Twips(1)),
        limited(Twips(down) - from.y + to.y).max(Twips(1)),
    ]
}
