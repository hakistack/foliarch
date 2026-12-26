//! Changes that documents make to the colours of images.

use foliarch_image::Recolor;
use roxmltree::Node;

use super::body::BodyReader;
use super::color;
use super::drawing::{child, vml_fraction};
use super::geometry::fraction;

/// What `a:blip` changes about an image.
pub struct Effects {
    pub colors: Vec<Recolor>,
    pub opacity: f32,
}

/// Reads the colour changes of `v:imagedata`.
pub fn vml_effects(image: Node) -> Vec<Recolor> {
    let number = |name| image.attribute(name).and_then(vml_fraction);
    let is_set = |name| matches!(image.attribute(name), Some("t" | "true"));
    let grey = match (is_set("bilevel"), is_set("grayscale")) {
        (true, _) => Some(Recolor::BlackWhite(0.5)),
        (_, true) => Some(Recolor::Grey),
        _ => None,
    };
    let gain = number("gain").unwrap_or(1.0);
    Recolor::of_shape(gain, number("blacklevel").unwrap_or(0.0), grey)
}

impl BodyReader<'_, '_, '_> {
    /// Reads the effects inside `a:blip`. They apply in LibreOffice's order
    /// (`GraphicProperties::pushToPropMap`), whatever their order in the file.
    pub fn effects(&mut self, blip: Node) -> Effects {
        let theme = &self.ctx.theme;
        let color = |n: Node| color::read_transparent(n, theme);
        let [mut replace, mut duotone, mut grey] = [None; 3];
        let mut light = None;
        let mut opacity = 1.0;
        let mut ignored = None;
        for n in blip.children().filter(Node::is_element) {
            let number = |name| n.attribute(name).and_then(fraction);
            match n.tag_name().name() {
                "extLst" => {}
                "alphaModFix" => opacity = number("amt").unwrap_or(1.0).clamp(0.0, 1.0),
                "clrChange" => {
                    let part = |name| color(child(n, name)?);
                    if let (Some((from, _)), Some((to, alpha))) = (part("clrFrom"), part("clrTo")) {
                        let alpha = (alpha * 255.0).round() as u8;
                        let to = [to.0, to.1, to.2, alpha];
                        replace = Some(Recolor::Replace([from.0, from.1, from.2], to));
                    }
                }
                "duotone" => {
                    let mut colors = n.children().filter_map(|n| color::element(n, theme));
                    if let (Some((first, _)), Some((second, _))) = (colors.next(), colors.next()) {
                        let colors = [first, second].map(|c| [c.0, c.1, c.2]);
                        duotone = Some(Recolor::Duotone(colors));
                    }
                }
                "grayscl" => grey = Some(Recolor::Grey),
                "biLevel" => grey = Some(Recolor::BlackWhite(number("thresh").unwrap_or(0.5))),
                "lum" => {
                    let value = |name| (number(name).unwrap_or(0.0) * 100.0).round();
                    light = Some((value("bright"), value("contrast")));
                }
                name => ignored = Some(name.to_owned()),
            }
        }
        let light = light.and_then(|(brightness, contrast)| {
            Recolor::light(brightness, contrast, grey.is_none())
        });
        if let Some(name) = ignored {
            let message = format!("the image effect {name} is ignored");
            self.ctx.approximated("docx.image-effect", message);
        }
        Effects {
            colors: [replace, duotone, grey, light]
                .into_iter()
                .flatten()
                .collect(),
            opacity,
        }
    }
}
