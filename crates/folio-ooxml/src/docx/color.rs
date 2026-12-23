//! Colours of DrawingML and VML.

use folio_core::word::Rgb;
use roxmltree::Node;

use super::geometry::fraction;
use super::props::{Theme, hex};

/// Reads the colour element inside `node`, unless there is none or it is not
/// visible.
pub(super) fn read(node: Node, theme: &Theme) -> Option<Rgb> {
    let (color, opacity) = read_transparent(node, theme)?;
    (opacity > 0.0).then_some(color)
}

/// Reads the colour element inside `node` and its opacity from 0 to 1.
pub(super) fn read_transparent(node: Node, theme: &Theme) -> Option<(Rgb, f32)> {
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
            "scrgbClr" => {
                let part = |name| Some(byte(gamma(fraction(n.attribute(name)?)?, 1.0 / GAMMA)));
                Rgb(part("r")?, part("g")?, part("b")?)
            }
            _ => return None,
        };
        Some((base, n))
    })?;
    let mut color = base;
    let mut opacity = 1.0;
    for change in n.children().filter(Node::is_element) {
        let Some(amount) = change.attribute("val").and_then(fraction) else {
            continue;
        };
        color = match change.tag_name().name() {
            "hueMod" => hsl(color, |[h, s, l]| [h * amount, s, l]),
            // Degrees in 60000ths, of which `fraction` made 100000ths.
            "hueOff" => hsl(color, |[h, s, l]| {
                [h + amount * 100_000.0 / 21_600_000.0, s, l]
            }),
            "satMod" => hsl(color, |[h, s, l]| [h, s * amount, l]),
            "satOff" => hsl(color, |[h, s, l]| [h, s + amount, l]),
            "lumMod" => hsl(color, |[h, s, l]| [h, s, l * amount]),
            "lumOff" => hsl(color, |[h, s, l]| [h, s, l + amount]),
            "tint" => linear(color, |c| 1.0 - (1.0 - c) * amount),
            "shade" => linear(color, |c| c * amount),
            name => {
                match name {
                    "alpha" => opacity = amount,
                    "alphaMod" => opacity *= amount,
                    "alphaOff" => opacity += amount,
                    _ => {}
                }
                color
            }
        };
    }
    Some((color, opacity.clamp(0.0, 1.0)))
}

/// Keeps `amount` of the colour and fills up with a shade of grey.
pub(super) fn blend(Rgb(r, g, b): Rgb, grey: f32, amount: f32) -> Rgb {
    let part = |c: u8| (f32::from(c) * amount + grey * (1.0 - amount)).round() as u8;
    Rgb(part(r), part(g), part(b))
}

/// The gamma that Office uses for changes of linear colour values.
const GAMMA: f32 = 2.3;

fn gamma(value: f32, exponent: f32) -> f32 {
    value.clamp(0.0, 1.0).powf(exponent)
}

fn byte(value: f32) -> u8 {
    (value * 255.0).round() as u8
}

/// Changes the linear values of a colour.
fn linear(Rgb(r, g, b): Rgb, change: impl Fn(f32) -> f32) -> Rgb {
    let part = |c: u8| {
        let value = gamma(f32::from(c) / 255.0, GAMMA);
        byte(gamma(change(value), 1.0 / GAMMA))
    };
    Rgb(part(r), part(g), part(b))
}

/// Changes hue, saturation and lightness, each from 0 to 1.
fn hsl(Rgb(r, g, b): Rgb, change: impl Fn([f32; 3]) -> [f32; 3]) -> Rgb {
    let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (light, range) = ((max + min) / 2.0, max - min);
    let saturation = match range > 0.0 {
        true => range / (1.0 - (2.0 * light - 1.0).abs()),
        false => 0.0,
    };
    let hue = match max {
        _ if range == 0.0 => 0.0,
        max if max == r => (g - b) / range,
        max if max == g => (b - r) / range + 2.0,
        _ => (r - g) / range + 4.0,
    };
    let [hue, saturation, light] = change([hue / 6.0, saturation, light]);
    let (hue, light) = (hue.rem_euclid(1.0) * 6.0, light.clamp(0.0, 1.0));
    let chroma = (1.0 - (2.0 * light - 1.0).abs()) * saturation.clamp(0.0, 1.0);
    let part = |offset: f32| {
        let distance = ((hue + offset) % 6.0 - 3.0).abs();
        byte(light + chroma * ((distance - 1.0).clamp(0.0, 1.0) - 0.5))
    };
    Rgb(part(0.0), part(4.0), part(2.0))
}

/// Reads a VML colour that can depend on another one, as in `fill darken(118)`.
pub(super) fn vml_relative(value: &str, base: Rgb) -> Option<Rgb> {
    let Some(change) = value.trim().strip_prefix("fill") else {
        return vml(value);
    };
    let (name, amount) = change.trim().split_once('(').unwrap_or((change, ""));
    let amount: f32 = amount.split(')').next()?.trim().parse().unwrap_or(255.0);
    let grey = if name == "lighten" { 255.0 } else { 0.0 };
    Some(blend(base, grey, (amount / 255.0).clamp(0.0, 1.0)))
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
        let light = |change: fn(f32) -> f32| move |[h, s, l]: [f32; 3]| [h, s, change(l)];
        let lighter = hsl(hsl(base, light(|l| l * 0.2)), light(|l| l + 0.8));
        assert_eq!(lighter, Rgb(0xDA, 0xE3, 0xF3));
        assert_eq!(hsl(base, light(|l| l * 0.5)), Rgb(0x20, 0x38, 0x64));
        assert_eq!(hsl(Rgb(0, 0, 0), light(|l| l + 0.5)), Rgb(128, 128, 128));
    }

    #[test]
    fn shades_are_those_of_office() {
        // The outline of a shape in Office 2010: "Accent 1, shade 50%".
        // LibreOffice's gamma comes this close to it.
        let shade = linear(Rgb(0x4F, 0x81, 0xBD), |c| c * 0.5);
        let near = |a: u8, b: u8| a.abs_diff(b) <= 2;
        assert!(near(shade.0, 0x38) && near(shade.1, 0x5D) && near(shade.2, 0x8A));
        // A third of a turn makes red green.
        let turned = hsl(Rgb(200, 0, 0), |[h, s, l]| [h + 1.0 / 3.0, s, l]);
        assert_eq!(turned, Rgb(0, 200, 0));
    }

    #[test]
    fn vml_colours_accept_short_forms_and_indexes() {
        assert_eq!(vml("#f00"), Some(Rgb(255, 0, 0)));
        assert_eq!(vml("#4f81bd [3204]"), Some(Rgb(0x4F, 0x81, 0xBD)));
        assert_eq!(vml("none"), None);
    }
}
