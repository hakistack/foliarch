//! Accessors for WordprocessingML elements and attribute values.

use foliarch_core::Twips;
use roxmltree::Node;

const WORD_NS: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];

pub(super) fn is_word(node: &Node) -> bool {
    let ns = node.tag_name().namespace();
    node.is_element() && ns.is_some_and(|ns| WORD_NS.contains(&ns))
}

/// WordprocessingML child elements.
pub(super) fn children<'a, 'i>(node: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(is_word)
}

/// First WordprocessingML child with this name.
pub(super) fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    children(node).find(|n| n.tag_name().name() == name)
}

/// First descendant with this local name in any namespace.
pub(crate) fn find<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.descendants().find(|n| n.tag_name().name() == name)
}

/// Attribute in the WordprocessingML namespace.
pub(super) fn attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name && a.namespace().is_some_and(|ns| WORD_NS.contains(&ns)))
        .map(|a| a.value())
}

/// Attribute with this local name in any namespace other than none, such as `r:id`.
pub(crate) fn qualified_attr<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name && a.namespace().is_some())
        .map(|a| a.value())
}

/// Copies an element of Word's own extension of DrawingML without namespaces, so
/// that it reads like DrawingML. The extension counts transparency instead of
/// opacity.
pub(super) fn unqualified(node: Node) -> String {
    /// Such elements are no deeper than this.
    const MAX_DEPTH: usize = 12;
    fn write(node: Node, depth: usize, out: &mut String) {
        let name = node.tag_name().name();
        out.push('<');
        out.push_str(name);
        for attribute in node.attributes() {
            let value = attribute.value();
            if value.contains(['<', '&', '"']) {
                continue;
            }
            let opacity = match (name, value.trim_end_matches('%').parse::<f64>()) {
                ("alpha", Ok(value)) => Some((100_000.0 - value).to_string()),
                _ => None,
            };
            let value = opacity.as_deref().unwrap_or(value);
            out.push_str(&format!(" {}=\"{value}\"", attribute.name()));
        }
        out.push('>');
        for n in node.children().filter(|n| n.is_element() && depth > 0) {
            write(n, depth - 1, out);
        }
        out.push_str(&format!("</{name}>"));
    }
    let mut out = String::new();
    write(node, MAX_DEPTH, &mut out);
    out
}

/// The `w:val` attribute.
pub(super) fn val<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    attr(node, "val")
}

/// Value of an on/off element, which is on when `w:val` is absent.
pub(super) fn flag(node: Node) -> bool {
    is_on(val(node))
}

pub(crate) fn is_on(value: Option<&str>) -> bool {
    !matches!(value, Some("0" | "false" | "off"))
}

/// An integer attribute value. Some producers write a fraction.
pub(crate) fn integer(value: &str) -> Option<i32> {
    let value = value.trim();
    value.parse().ok().or_else(|| {
        let number: f64 = value.parse().ok()?;
        number.is_finite().then_some(number.round() as i32)
    })
}

/// Keeps a length within 91 inches, which is far more than any page has room
/// for, so that sums of lengths from a hostile document do not overflow.
pub(crate) fn limited(length: Twips) -> Twips {
    length.clamp(Twips(-0x20000), Twips(0x20000))
}

/// A length in twips, or with a unit suffix as in Strict documents.
pub(crate) fn measure(value: &str) -> Option<Twips> {
    const UNITS: [(&str, f64); 6] = [
        ("pt", 20.0),
        ("in", 1440.0),
        ("cm", 1440.0 / 2.54),
        ("mm", 144.0 / 2.54),
        ("pc", 240.0),
        ("pi", 240.0),
    ];
    let value = value.trim();
    for (unit, twips) in UNITS {
        if let Some(number) = value.strip_suffix(unit) {
            let number: f64 = number.trim().parse().ok()?;
            return number
                .is_finite()
                .then_some(limited(Twips((number * twips).round() as i32)));
        }
    }
    integer(value).map(|value| limited(Twips(value)))
}

/// A number of half points, or a length with a unit suffix.
pub(super) fn half_points(value: &str) -> Option<i32> {
    integer(value).or_else(|| measure(value).map(|length| length.0 / 10))
}

/// A length attribute.
pub(super) fn length(node: Node, name: &str) -> Option<Twips> {
    attr(node, name).and_then(measure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_accept_units_and_fractions() {
        assert_eq!(measure("-720"), Some(Twips(-720)));
        assert_eq!(measure("12.6"), Some(Twips(13)));
        assert_eq!(measure("1.5pt"), Some(Twips(30)));
        assert_eq!(measure("25.4mm"), Some(Twips(1440)));
        assert_eq!(measure("nan"), None);
        assert_eq!(measure("-99999999999"), Some(Twips(-0x20000)));
        assert_eq!(measure(""), None);
    }
}
