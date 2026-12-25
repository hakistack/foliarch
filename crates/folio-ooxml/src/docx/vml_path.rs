//! Outlines of VML shapes, in fractions of the shape's size.

use folio_core::geometry::VmlPen;
use roxmltree::Node;

use super::drawing::child;
use super::geometry::{Geometry, WHOLE, scaled};

/// Angles in formulas are in this fraction of a degree.
const DEGREE: f64 = 65536.0;

/// Most points of an outline that are read.
const MAX_POINTS: usize = 100_000;

/// Evaluates the outline of a shape, which it can take from its type.
/// Returns `None` if neither has one.
pub(super) fn read(shape: Node, kind: Option<Node>) -> Option<Geometry> {
    let nodes = [Some(shape), kind];
    let attribute = |name: &str| nodes.iter().flatten().find_map(|n| n.attribute(name));
    let element = |name: &str| nodes.iter().flatten().find_map(|n| child(*n, name));
    let path = attribute("path").or_else(|| element("path")?.attribute("v"))?;

    let pair = |name, default| {
        let mut numbers = attribute(name).unwrap_or_default().split(',');
        [0, 1].map(|_| {
            let number = numbers.next().and_then(|v| v.trim().parse().ok());
            number.filter(|v: &f64| v.is_finite()).unwrap_or(default)
        })
    };
    let default = match attribute("coordsize") {
        // Damaged; all types that Office writes have this size.
        Some(size) if !size.starts_with(|c: char| c.is_ascii_digit()) => 21600.0,
        _ => 1000.0,
    };
    let size = pair("coordsize", default).map(|v| if v > 0.0 { v } else { default });
    let mut values = Values {
        size,
        adjustments: Vec::new(),
        formulas: Vec::new(),
    };
    // Adjustments that the shape leaves out are those of its type.
    for node in nodes.iter().rev().flatten() {
        let list = node.attribute("adj").unwrap_or_default().split(',');
        for (i, value) in list.enumerate() {
            if let Ok(value) = value.trim().parse() {
                values
                    .adjustments
                    .resize(values.adjustments.len().max(i + 1), 0.0);
                values.adjustments[i] = value;
            }
        }
    }
    for formula in element("formulas").into_iter().flat_map(|n| n.children()) {
        if let Some(equation) = formula.attribute("eqn") {
            let value = values.evaluate(equation);
            values.formulas.push(value);
        }
    }

    let area = nodes.iter().flatten().find_map(|n| {
        let path = child(*n, "path")?;
        path.attribute("textboxrect")
    });
    let area = area.and_then(|area| {
        let sides = parameters(area.split(';').next()?, &values);
        let sides: [f64; 4] = sides.try_into().ok()?;
        let [left, top, right, bottom] = sides;
        let [left, top] = scaled([left, top], size);
        let [right, bottom] = scaled([right, bottom], size);
        (left < right && top < bottom).then_some([left, top, right, bottom])
    });
    let mut pen = VmlPen::new(size, pair("coordorigin", 0.0));
    draw(&mut pen, path, &values);
    Some(Geometry {
        paths: pen.finish(),
        text: area.unwrap_or(WHOLE),
    })
}

struct Values {
    size: [f64; 2],
    adjustments: Vec<f64>,
    formulas: Vec<f64>,
}

impl Values {
    /// The value of a number, a name, `#` with the index of an adjustment or
    /// `@` with that of a formula.
    fn get(&self, word: &str) -> f64 {
        let indexed = |list: &[f64], index: &str| {
            let index: Option<usize> = index.parse().ok();
            index.and_then(|i| list.get(i).copied()).unwrap_or(0.0)
        };
        if let Some(index) = word.strip_prefix('#') {
            return indexed(&self.adjustments, index);
        }
        if let Some(index) = word.strip_prefix('@') {
            return indexed(&self.formulas, index);
        }
        let [width, height] = self.size;
        match word {
            "width" => width,
            "height" => height,
            "xcenter" => width / 2.0,
            "ycenter" => height / 2.0,
            "lineDrawn" | "pixelLineWidth" => 1.0,
            _ => {
                let number: Option<f64> = word.parse().ok();
                number.filter(|v| v.is_finite()).unwrap_or(0.0)
            }
        }
    }

    fn evaluate(&self, equation: &str) -> f64 {
        let mut words = equation.split_whitespace();
        let operator = words.next().unwrap_or_default();
        let mut value = || words.next().map_or(0.0, |word| self.get(word));
        let (a, b, c) = (value(), value(), value());
        let angle = |v: f64| (v / DEGREE).to_radians();
        let result = match operator {
            "sum" => a + b - c,
            "product" | "prod" => a * b / c,
            "mid" => (a + b) / 2.0,
            "abs" => a.abs(),
            "min" => a.min(b),
            "max" => a.max(b),
            "if" => match a > 0.0 {
                true => b,
                false => c,
            },
            "sqrt" => a.sqrt(),
            "mod" => (a * a + b * b + c * c).sqrt(),
            "sin" => a * angle(b).sin(),
            "cos" => a * angle(b).cos(),
            "tan" => a * angle(b).tan(),
            "atan2" => b.atan2(a).to_degrees() * DEGREE,
            "sinatan2" => a * c.atan2(b).sin(),
            "cosatan2" => a * c.atan2(b).cos(),
            "sumangle" => a + (b - c) * DEGREE,
            "ellipse" => c * (1.0 - (a / b).powi(2)).sqrt(),
            // `val`
            _ => a,
        };
        match result.is_finite() {
            true => result,
            false => 0.0,
        }
    }
}

/// Reads parameters such as `,21600@0`, where nothing means zero.
fn parameters(source: &str, values: &Values) -> Vec<f64> {
    let mut out = Vec::new();
    // Whether the text so far ends where a value is due.
    let mut due = false;
    let mut rest = source.trim();
    while let Some(first) = rest.chars().next() {
        if first == ',' {
            if due || out.is_empty() {
                out.push(0.0);
            }
            due = true;
            rest = rest[1..].trim_start();
            continue;
        }
        let starts = |c: char| matches!(c, ',' | '@' | '#' | '-') || c.is_whitespace();
        let end = rest.char_indices().skip(1).find(|(_, c)| starts(*c));
        let (word, after) = rest.split_at(end.map_or(rest.len(), |(i, _)| i));
        out.push(values.get(word));
        due = false;
        rest = after.trim_start();
    }
    if due {
        out.push(0.0);
    }
    out
}

/// Executes the commands of a path.
fn draw(pen: &mut VmlPen, source: &str, values: &Values) {
    let mut rest = source;
    let mut points = 0;
    while let Some(start) = rest.find(|c: char| c.is_ascii_alphabetic()) {
        rest = &rest[start..];
        let long = rest.starts_with(['n', 'a', 'w', 'q', 'h']);
        let length = if long && rest.is_char_boundary(2) {
            2
        } else {
            1
        };
        let (command, after) = rest.split_at(length);
        let end = after.find(|c: char| c.is_ascii_alphabetic());
        let (list, after) = after.split_at(end.unwrap_or(after.len()));
        let list = parameters(list, values);
        points += list.len();
        if points > MAX_POINTS {
            break;
        }
        pen.command(command, &list);
        rest = after;
    }
}

#[cfg(test)]
mod tests {
    use folio_core::drawing::PathCommand::{Curve, Line, Move};
    use folio_core::geometry::GeometryPath;

    use super::*;

    fn outline(shape: &str) -> Vec<GeometryPath> {
        let document = roxmltree::Document::parse(shape).unwrap();
        read(document.root_element(), None).unwrap().paths
    }

    fn last(path: &GeometryPath) -> [f32; 2] {
        match path.steps.last() {
            Some(Move(p) | Line(p) | Curve(_, _, p)) => p.map(|v| (v * 1000.0).round() / 1000.0),
            _ => panic!("no point at the end"),
        }
    }

    #[test]
    fn missing_parameters_are_zero_and_formulas_can_touch() {
        // The usual rectangle, without its end.
        let paths = outline(r#"<s coordsize="21600,21600" path="m,l,21600r21600,l21600,"/>"#);
        assert_eq!(
            paths[0].steps,
            [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]].map(|p| match p {
                [0.0, 0.0] => Move(p),
                _ => Line(p),
            })
        );
        let shape = r##"<s coordsize="100,100" adj="30" path="m@0@1l#0,@1"><formulas><f eqn="sum width 0 #0"/><f eqn="product @0 1 2"/></formulas></s>"##;
        assert_eq!(
            outline(shape)[0].steps,
            [Move([0.7, 0.35]), Line([0.3, 0.35])]
        );
    }

    #[test]
    fn arcs_turn_as_their_command_says() {
        // From the right to the top of a circle, the short and the long way.
        let quarter = outline(r#"<s coordsize="100,100" path="ar,,100,100,100,50,50,"/>"#);
        assert_eq!((quarter[0].steps.len(), last(&quarter[0])), (2, [0.5, 0.0]));
        let rest = outline(r#"<s coordsize="100,100" path="wr,,100,100,100,50,50,"/>"#);
        assert_eq!((rest[0].steps.len(), last(&rest[0])), (4, [0.5, 0.0]));
        // A corner of a round rectangle: from its top edge to its right one.
        let corner = outline(r#"<s coordsize="100,100" path="m80,qx100,20"/>"#);
        let Curve(a, b, _) = corner[0].steps[1] else {
            panic!("no curve");
        };
        assert!((a[1], b[0]) == (0.0, 1.0) && last(&corner[0]) == [1.0, 0.2]);
    }

    #[test]
    fn parts_of_an_outline_have_their_own_fill_and_line() {
        let paths = outline(r#"<s path="m,l10,10nsem5,5l6,6nfe"/>"#);
        let kinds: Vec<_> = paths
            .iter()
            .map(|p| (p.fill.is_some(), p.stroked))
            .collect();
        assert_eq!(kinds, [(true, false), (false, true)]);
    }
}
