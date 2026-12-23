//! Colours of DrawingML and VML.

use folio_core::word::Rgb;
use roxmltree::Node;

use super::geometry::fraction;
use super::props::{Theme, hex};

/// Reads the colour element inside `node`, if there is one.
pub(super) fn read(node: Node, theme: &Theme) -> Option<Rgb> {
    let (base, n) = node.children().find_map(|n| {
        let value = n.attribute("val");
        let base = match n.tag_name().name() {
            "srgbClr" => hex(value?)?,
            "schemeClr" => theme.color(value?)?,
            "sysClr" => n
                .attribute("lastClr")
                .and_then(hex)
                .unwrap_or(match value? {
                    "window" => Rgb(255, 255, 255),
                    _ => Rgb(0, 0, 0),
                }),
            "prstClr" => named(value?)?,
            _ => return None,
        };
        Some((base, n))
    })?;
    let mut color = base;
    for change in n.children().filter(Node::is_element) {
        let Some(amount) = change.attribute("val").and_then(fraction) else {
            continue;
        };
        color = match change.tag_name().name() {
            "lumMod" => luminance(color, |l| l * amount),
            "lumOff" => luminance(color, |l| l + amount),
            "tint" => mix(color, 255.0, amount),
            "shade" => mix(color, 0.0, amount),
            "alpha" if amount <= 0.0 => return None,
            _ => color,
        };
    }
    Some(color)
}

/// Keeps `amount` of the colour and fills up with a shade of grey.
fn mix(Rgb(r, g, b): Rgb, grey: f32, amount: f32) -> Rgb {
    let part = |c: u8| (f32::from(c) * amount + grey * (1.0 - amount)).round() as u8;
    Rgb(part(r), part(g), part(b))
}

/// Changes the lightness of a colour in the HSL model.
fn luminance(Rgb(r, g, b): Rgb, change: impl Fn(f32) -> f32) -> Rgb {
    let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (light, range) = ((max + min) / 2.0, max - min);
    let saturation = match range > 0.0 {
        true => range / (1.0 - (2.0 * light - 1.0).abs()),
        false => 0.0,
    };
    let light = change(light).clamp(0.0, 1.0);
    let chroma = (1.0 - (2.0 * light - 1.0).abs()) * saturation;
    // Every channel keeps its relative distance from the darkest one.
    let part = |c: f32| {
        let position = if range > 0.0 { (c - min) / range } else { 0.0 };
        ((light - chroma / 2.0 + position * chroma) * 255.0).round() as u8
    };
    Rgb(part(r), part(g), part(b))
}

/// Reads a VML colour: a hexadecimal number or a name, possibly followed by
/// an index in brackets.
pub(super) fn vml(value: &str) -> Option<Rgb> {
    let value = value.split_whitespace().next()?;
    if let Some(digits) = value.strip_prefix('#')
        && digits.len() == 3
    {
        let long: String = digits.chars().flat_map(|c| [c, c]).collect();
        return hex(&long);
    }
    hex(value).or_else(|| named(value))
}

fn named(name: &str) -> Option<Rgb> {
    Some(match name.to_ascii_lowercase().as_str() {
        "black" | "windowtext" => Rgb(0, 0, 0),
        "white" | "window" => Rgb(255, 255, 255),
        "red" => Rgb(255, 0, 0),
        "lime" => Rgb(0, 255, 0),
        "green" => Rgb(0, 128, 0),
        "blue" => Rgb(0, 0, 255),
        "yellow" => Rgb(255, 255, 0),
        "aqua" | "cyan" => Rgb(0, 255, 255),
        "fuchsia" | "magenta" => Rgb(255, 0, 255),
        "gray" | "grey" => Rgb(128, 128, 128),
        "silver" => Rgb(192, 192, 192),
        "maroon" => Rgb(128, 0, 0),
        "olive" => Rgb(128, 128, 0),
        "navy" => Rgb(0, 0, 128),
        "purple" => Rgb(128, 0, 128),
        "teal" => Rgb(0, 128, 128),
        "orange" => Rgb(255, 165, 0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightness_changes_keep_the_hue() {
        // Office's "Accent 1, Lighter 80%" and "Darker 50%" of 4472C4.
        let base = Rgb(0x44, 0x72, 0xC4);
        let lighter = luminance(luminance(base, |l| l * 0.2), |l| l + 0.8);
        assert_eq!(lighter, Rgb(0xDA, 0xE3, 0xF3));
        assert_eq!(luminance(base, |l| l * 0.5), Rgb(0x20, 0x38, 0x64));
        assert_eq!(luminance(Rgb(0, 0, 0), |l| l + 0.5), Rgb(128, 128, 128));
    }

    #[test]
    fn vml_colours_accept_short_forms_and_indexes() {
        assert_eq!(vml("#f00"), Some(Rgb(255, 0, 0)));
        assert_eq!(vml("#4f81bd [3204]"), Some(Rgb(0x4F, 0x81, 0xBD)));
        assert_eq!(vml("none"), None);
    }
}
