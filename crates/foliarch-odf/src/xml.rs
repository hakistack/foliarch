//! Names and values in OpenDocument XML.

use foliarch_core::Twips;
use foliarch_core::word::Rgb;
use roxmltree::Node;

const OASIS: &str = "urn:oasis:names:tc:opendocument:xmlns:";

/// Whether a namespace is the one that a prefix usually stands for. Extensions
/// of LibreOffice share the prefix `loext` here.
fn is_namespace(uri: &str, prefix: &str) -> bool {
    if let Some(rest) = uri.strip_prefix(OASIS) {
        let name = rest.split(':').next().unwrap_or_default();
        let own = match prefix {
            "fo" => "xsl-fo-compatible",
            "svg" => "svg-compatible",
            "number" => "datastyle",
            "draw" => "drawing",
            other => other,
        };
        return name == own;
    }
    match prefix {
        // OpenOffice.org wrote these before the standard had its own.
        "fo" => uri == "http://www.w3.org/1999/XSL/Format",
        "svg" => uri == "http://www.w3.org/2000/svg",
        "xlink" => uri == "http://www.w3.org/1999/xlink",
        "dc" => uri == "http://purl.org/dc/elements/1.1/",
        // Form fields that come from Word.
        "field" => uri.starts_with("urn:openoffice:names:experimental:"),
        "loext" => {
            uri.starts_with("urn:org:documentfoundation:names:experimental:")
                || uri.starts_with("http://openoffice.org/20")
                || uri.starts_with("http://www.w3.org/TR/css3")
        }
        _ => false,
    }
}

/// The value of an attribute such as `fo:color`.
pub(crate) fn get<'x>(n: Node<'x, '_>, name: &str) -> Option<&'x str> {
    let (prefix, name) = name.split_once(':')?;
    let mut all = n.attributes().filter(|a| a.name() == name);
    let own = all.find(|a| a.namespace().is_some_and(|uri| is_namespace(uri, prefix)))?;
    Some(own.value())
}

/// Whether an element has a name such as `table:table`.
pub(crate) fn is(n: Node, name: &str) -> bool {
    let tag = n.tag_name();
    name.split_once(':').is_some_and(|(prefix, name)| {
        tag.name() == name && tag.namespace().is_some_and(|uri| is_namespace(uri, prefix))
    })
}

/// Name of an element with the usual prefix, for the prefixes in `known`.
pub(crate) fn local<'x>(n: Node<'x, '_>, prefix: &str) -> &'x str {
    let tag = n.tag_name();
    match tag.namespace().is_some_and(|uri| is_namespace(uri, prefix)) {
        true => tag.name(),
        false => "",
    }
}

pub(crate) fn child<'d, 'x>(n: Node<'d, 'x>, name: &str) -> Option<Node<'d, 'x>> {
    n.children().find(|n| is(*n, name))
}

pub(crate) fn children<'d, 'x: 'd>(
    n: Option<Node<'d, 'x>>,
    name: &'static str,
) -> impl Iterator<Item = Node<'d, 'x>> {
    let all = n.into_iter().flat_map(|n| n.children());
    all.filter(move |n| is(*n, name))
}

pub(crate) fn is_true(value: Option<&str>) -> bool {
    value == Some("true")
}

/// A length such as `2.5cm` in points, at most 35 metres, so that sums of many still fit in twips.
pub(crate) fn points(value: &str) -> Option<f64> {
    let value = value.trim();
    let end = value.find(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E');
    let (number, unit) = value.split_at(end.unwrap_or(value.len()));
    let number: f64 = number.trim().parse().ok()?;
    let scale = match unit {
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "in" | "inch" => 72.0,
        "pt" => 1.0,
        "pc" => 12.0,
        "px" => 0.75,
        "" if number == 0.0 => 1.0,
        _ => return None,
    };
    let points = number * scale;
    points.is_finite().then(|| points.clamp(-1e5, 1e5))
}

/// A length in twips. LibreOffice counts in hundredths of a millimetre first.
pub(crate) fn length(value: &str) -> Option<Twips> {
    let hundredths = (points(value)? * 2540.0 / 72.0).round();
    Some(Twips((hundredths * 1440.0 / 2540.0).round() as i32))
}

/// A share of a length, in the range that [`length`] has.
pub(crate) fn share_of(whole: Twips, share: f64) -> Twips {
    Twips((f64::from(whole.0) * share).clamp(-2e6, 2e6) as i32)
}

/// A share such as `80%`, as a number near 1 and at most 100.
pub(crate) fn percent(value: &str) -> Option<f64> {
    let number: f64 = value.trim().strip_suffix('%')?.trim().parse().ok()?;
    number
        .is_finite()
        .then(|| (number / 100.0).clamp(-100.0, 100.0))
}

/// A colour such as `#ff0000`; nothing for `transparent`.
pub(crate) fn color(value: &str) -> Option<Rgb> {
    let digits = value.trim().strip_prefix('#')?;
    let number = u32::from_str_radix(digits, 16).ok()?;
    let [_, r, g, b] = number.to_be_bytes();
    (digits.len() == 6).then_some(Rgb(r, g, b))
}

pub(crate) fn number<T: std::str::FromStr>(n: Node, name: &str) -> Option<T> {
    get(n, name)?.trim().parse().ok()
}

/// Name of a font without quotes. A list of names has the best one first.
pub(crate) fn font_name(value: &str) -> Option<String> {
    let value = value.trim();
    let name = match value.chars().next()? {
        quote @ ('\'' | '"') => value[1..].split(quote).next()?,
        _ => value.split([',', ';']).next()?,
    };
    // Features can follow the name.
    let name = name.split(':').next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_have_units() {
        let cases = [
            ("2.54cm", Some(72.0)),
            ("25.4mm", Some(72.0)),
            ("-1in", Some(-72.0)),
            ("6pt", Some(6.0)),
            ("0", Some(0.0)),
            ("-2147483648cm", Some(-1e5)),
            ("3", None),
            ("NaNcm", None),
            ("1furlong", None),
            ("", None),
        ];
        for (text, expected) in cases {
            let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
            let found = points(text);
            assert!(
                found
                    .zip(expected)
                    .map_or(found == expected, |(a, b)| close(a, b)),
                "{text}"
            );
        }
        assert_eq!(font_name("'Noto Sans';Arial").as_deref(), Some("Noto Sans"));
        assert_eq!(
            font_name("Linux Libertine G:smcp").as_deref(),
            Some("Linux Libertine G")
        );
    }
}
