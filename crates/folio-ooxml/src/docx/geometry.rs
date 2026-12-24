//! Outlines of DrawingML shapes, in fractions of the shape's size.

use folio_core::drawing::PathCommand;
pub(super) use folio_core::geometry::{
    Geometry, GeometryPath, Guides, Pen, WHOLE, arc, parameter, preset, quadratic, rectangle,
    scaled,
};
use roxmltree::Node;

use PathCommand::{Close, Curve, Line, Move};

/// A percentage in thousandths, or with a percent sign in Strict documents.
pub(super) fn fraction(value: &str) -> Option<f32> {
    let (number, whole) = match value.trim().strip_suffix('%') {
        Some(percent) => (percent, 100.0),
        None => (value.trim(), 100_000.0),
    };
    // "NaN" is a number for Rust.
    let number: f32 = number.parse().ok()?;
    number.is_finite().then_some(number / whole)
}

/// The geometry in `spPr` of a shape with this size in twips. `None` means
/// that it is not known.
pub(super) fn read(properties: Node, size: [i32; 2]) -> Option<Geometry> {
    let child = |name| {
        properties
            .children()
            .find(|n: &Node| n.tag_name().name() == name)
    };
    if let Some(custom) = child("custGeom") {
        return Some(read_custom(custom, size));
    }
    let Some(shape) = child("prstGeom") else {
        return Some(rectangle());
    };
    let adjustments = shape.descendants().filter_map(guide).collect();
    preset(shape.attribute("prst")?, size, adjustments)
}

/// Two numbers separated by a comma.
pub(super) fn vector<T: Copy>(source: &str, read: impl Fn(&str) -> T) -> [T; 2] {
    let (x, y) = source.split_once(',').unwrap_or((source, ""));
    [read(x.trim()), read(y.trim())]
}

/// Name and formula of a guide.
fn guide<'a>(node: Node<'a, '_>) -> Option<(&'a str, &'a str)> {
    (node.tag_name().name() == "gd")
        .then(|| Some((node.attribute("name")?, node.attribute("fmla")?)))
        .flatten()
}

/// The outlines that text is bent to, from `prstTxWarp`. `None` means that they
/// are not known.
pub(super) fn text_guides(node: Node, size: [i32; 2]) -> Option<Vec<Vec<PathCommand>>> {
    let adjustments = node.descendants().filter_map(guide).collect();
    let geometry = preset(node.attribute("prst")?, size, adjustments)?;
    Some(contours(geometry))
}

/// The contours of all paths of a shape.
pub(super) fn contours(geometry: Geometry) -> Vec<Vec<PathCommand>> {
    let mut out: Vec<Vec<PathCommand>> = Vec::new();
    for path in geometry.paths {
        for (i, step) in path.steps.into_iter().enumerate() {
            match out.last_mut() {
                Some(contour) if i > 0 && !matches!(step, Move(_)) => contour.push(step),
                _ => out.push(vec![step]),
            }
        }
    }
    out.retain(|contour| contour.len() > 1);
    out
}

/// Evaluates an outline that the document defines.
fn read_custom(node: Node, size: [i32; 2]) -> Geometry {
    let child = |name| node.children().find(|n| n.tag_name().name() == name);
    let mut guides = Guides::new(size);
    for name in ["avLst", "gdLst"] {
        let list = child(name).into_iter().flat_map(|n| n.children());
        guides.extend(list.filter_map(guide));
    }
    let area = child("rect").map(|n| ["l", "t", "r", "b"].map(|side| n.attribute(side)));
    let text = area.map_or(WHOLE, |sides| {
        guides.area(sides.into_iter().map(Option::unwrap_or_default))
    });
    let paths = child("pathLst").into_iter().flat_map(|n| n.children());
    let paths = paths.filter(|n| n.tag_name().name() == "path").map(|path| {
        let attribute = |name| path.attribute(name).unwrap_or("0");
        let mut pen = Pen::new(&guides, attribute("w"), attribute("h"));
        for step in path.children().filter(Node::is_element) {
            let value = |n: Node, name| guides.get(n.attribute(name).unwrap_or_default());
            let kind = match step.tag_name().name() {
                "moveTo" => "M",
                "lnTo" => "L",
                "cubicBezTo" => "C",
                "quadBezTo" => "Q",
                "arcTo" => "A",
                _ => "Z",
            };
            let values: Vec<_> = match kind {
                "A" => ["wR", "hR", "stAng", "swAng"]
                    .map(|name| value(step, name))
                    .into(),
                _ => step
                    .children()
                    .filter(Node::is_element)
                    .flat_map(|point| [value(point, "x"), value(point, "y")])
                    .collect(),
            };
            pen.step(kind, &values);
        }
        let stroked = !matches!(path.attribute("stroke"), Some("0" | "false"));
        pen.finish(path.attribute("fill").unwrap_or("norm"), stroked)
    });
    Geometry {
        paths: paths.collect(),
        text,
    }
}

/// Mirrors a path.
pub(super) fn flip(path: &mut [PathCommand], [horizontal, vertical]: [bool; 2]) {
    let mirror = |p: &mut [f32; 2]| {
        if horizontal {
            p[0] = 1.0 - p[0];
        }
        if vertical {
            p[1] = 1.0 - p[1];
        }
    };
    for command in path {
        match command {
            Move(p) | Line(p) => mirror(p),
            Curve(a, b, c) => [a, b, c].into_iter().for_each(mirror),
            Close => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_of_arcs_are_seen_from_the_centre_of_the_ellipse() {
        // From the right end by 45 degrees: where the diagonal of the plane,
        // not of the box, meets an ellipse of 2 by 1.
        let xml = r#"<g><pathLst><path w="4" h="2"><moveTo><pt x="4" y="1"/></moveTo><arcTo wR="2" hR="1" stAng="0" swAng="2700000"/></path></pathLst></g>"#;
        let document = roxmltree::Document::parse(xml).unwrap();
        let shape = read_custom(document.root_element(), [4000, 2000]);
        let distance = (4.0_f32 / 5.0).sqrt();
        let end = [(2.0 + distance) / 4.0, (1.0 + distance) / 2.0];
        let Some(Curve(_, _, found)) = shape.paths[0].steps.last() else {
            panic!("no arc");
        };
        assert!((found[0] - end[0]).abs() < 1e-4 && (found[1] - end[1]).abs() < 1e-4);
    }
}
