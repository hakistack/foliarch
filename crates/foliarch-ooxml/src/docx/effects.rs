//! Shadows and glows in DrawingML and VML.

use foliarch_core::Twips;
use foliarch_core::drawing::Halo;
use foliarch_core::word::Rgb;
use roxmltree::{Document, Node};

use super::body::BodyReader;
use super::color;
use super::drawing::{child, emu, vml_fraction, vml_length};
use super::geometry::fraction;
use super::paint::style_reference;
use super::props::Theme;
use super::xml::integer;

impl BodyReader<'_, '_, '_> {
    /// Reads the effects in shape properties or else those of the theme's
    /// style that `style` refers to.
    pub fn halos(&mut self, properties: Option<Node>, style: Option<Node>) -> Vec<Halo> {
        let theme = &self.ctx.theme;
        let mut ignored = false;
        let own = properties.and_then(|n| child(n, "effectLst"));
        let halos = match own {
            Some(list) => read(list, theme, &mut ignored),
            None => match style_reference(style, "effectRef") {
                Some((n, index)) => {
                    let color = color::read(n, theme).unwrap_or(Rgb(0, 0, 0));
                    let colors = theme.with_placeholder(color);
                    of_theme(&theme.effects, index as usize, &colors, &mut false)
                }
                None => Vec::new(),
            },
        };
        if ignored {
            self.ctx.approximated(
                "docx.shape-effect",
                "a reflection, inner shadow or soft edge is left out",
            );
        }
        halos
    }
}

/// Reads the effects of a theme with a number, which counts from 1.
pub(super) fn of_theme(
    effects: &str,
    number: usize,
    colors: &Theme,
    ignored: &mut bool,
) -> Vec<Halo> {
    let Ok(doc) = Document::parse(effects) else {
        return Vec::new();
    };
    let list = child(doc.root_element(), "effectStyleLst");
    let mut styles = list.into_iter().flat_map(|n| n.children());
    let style = styles
        .by_ref()
        .filter(Node::is_element)
        .nth(number.saturating_sub(1));
    *ignored |= style
        .and_then(|n| child(n, "sp3d"))
        .is_some_and(is_embossed);
    match style.and_then(|n| child(n, "effectLst")) {
        Some(list) => read(list, colors, ignored),
        None => Vec::new(),
    }
}

/// Whether the edges that `a:sp3d` gives a shape are visible from the front.
pub(super) fn is_embossed(n: Node) -> bool {
    let is_set = |name| emu(n, name).is_some_and(|v| v.0 > 0);
    child(n, "bevelT").or(child(n, "bevelB")).is_some()
        || is_set("contourW")
        || is_set("extrusionH")
}

/// Reads `a:effectLst`. `ignored` becomes true if something is left out.
pub(super) fn read(list: Node, theme: &Theme, ignored: &mut bool) -> Vec<Halo> {
    let mut halos = Vec::new();
    for n in list.children().filter(Node::is_element) {
        let length = |name| emu(n, name).unwrap_or_default();
        let scale = |name| n.attribute(name).and_then(fraction).unwrap_or(1.0);
        let degrees = |name| n.attribute(name).and_then(integer).unwrap_or(0) as f32 / 60_000.0;
        // Closer to a right angle, a shadow has no end.
        let skew = |name| degrees(name).clamp(-85.0, 85.0).to_radians().tan();
        let Some((color, opacity)) = color::read_transparent(n, theme) else {
            *ignored = true;
            continue;
        };
        match n.tag_name().name() {
            "outerShdw" => {
                let (sin, cos) = degrees("dir").to_radians().sin_cos();
                let distance = length("dist").0 as f32;
                let align = n.attribute("algn").unwrap_or("b");
                halos.push(Halo {
                    color,
                    opacity,
                    offset: [cos, sin].map(|part| Twips((part * distance).round() as i32)),
                    scale: [scale("sx"), scale("sy")],
                    skew: [skew("kx"), skew("ky")],
                    origin: origin(align),
                    spread: Twips::ZERO,
                    blur: length("blurRad"),
                });
            }
            // As in LibreOffice's `GlowPrimitive2D`.
            "glow" => {
                let half = Twips(length("rad").0 / 2);
                halos.push(Halo {
                    color,
                    opacity,
                    offset: [Twips::ZERO; 2],
                    scale: [1.0; 2],
                    skew: [0.0; 2],
                    origin: [0.5; 2],
                    spread: half,
                    blur: half,
                });
            }
            _ => *ignored = true,
        }
    }
    halos
}

/// The point that an alignment such as `tl` names, from 0 for left and top to
/// 1 for right and bottom.
pub(super) fn origin(align: &str) -> [f32; 2] {
    if align == "ctr" {
        return [0.5; 2];
    }
    let edge = |start, end| match (align.contains(start), align.contains(end)) {
        (true, _) => 0.0,
        (_, true) => 1.0,
        _ => 0.5,
    };
    [edge('l', 'r'), edge('t', 'b')]
}

/// Reads the shadow of a VML shape. `nodes` are the shape and its type.
pub(super) fn vml_shadow(nodes: &[Node]) -> Option<Halo> {
    let n = nodes.iter().find_map(|n| child(*n, "shadow"))?;
    if !matches!(n.attribute("on"), Some("t" | "true")) {
        return None;
    }
    let list = |name| n.attribute(name).unwrap_or_default().split(',');
    // 35 twips are the default of LibreOffice's `ShadowModel`.
    let mut offset = [Twips(35); 2];
    for (offset, value) in offset.iter_mut().zip(list("offset")) {
        *offset = vml_length(value).unwrap_or(*offset);
    }
    let mut origin = [0.5; 2];
    for (origin, value) in origin.iter_mut().zip(list("origin")) {
        *origin += vml_fraction(value).unwrap_or(0.0);
    }
    let matrix: Vec<_> = list("matrix").map(vml_fraction).collect();
    let part = |index: usize, usual| matrix.get(index).copied().flatten().unwrap_or(usual);
    let color = n.attribute("color").and_then(color::vml);
    let opacity = n.attribute("opacity").and_then(vml_fraction);
    Some(Halo {
        color: color.unwrap_or(Rgb(128, 128, 128)),
        opacity: opacity.unwrap_or(1.0).clamp(0.0, 1.0),
        offset,
        scale: [part(0, 1.0), part(3, 1.0)],
        skew: [part(1, 0.0), part(2, 0.0)],
        origin,
        spread: Twips::ZERO,
        blur: Twips::ZERO,
    })
}
