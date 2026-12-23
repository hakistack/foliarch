//! Shadows and glows of DrawingML and VML shapes.

use folio_core::Twips;
use folio_core::drawing::Halo;
use folio_core::word::Rgb;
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
            None => (|| {
                let (n, index) = style_reference(style, "effectRef")?;
                let doc = Document::parse(&theme.effects).ok()?;
                let mut styles = child(doc.root_element(), "effectStyleLst")?.children();
                let style = styles
                    .by_ref()
                    .filter(Node::is_element)
                    .nth(index as usize - 1);
                let color = color::read(n, theme).unwrap_or(Rgb(0, 0, 0));
                let list = child(style?, "effectLst")?;
                Some(read(list, &theme.with_placeholder(color), &mut false))
            })()
            .unwrap_or_default(),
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

fn read(list: Node, theme: &Theme, ignored: &mut bool) -> Vec<Halo> {
    let mut halos = Vec::new();
    for n in list.children().filter(Node::is_element) {
        let length = |name| emu(n, name).unwrap_or_default();
        let scale = |name| n.attribute(name).and_then(fraction).unwrap_or(1.0);
        let Some((color, opacity)) = color::read_transparent(n, theme) else {
            *ignored = true;
            continue;
        };
        match n.tag_name().name() {
            "outerShdw" => {
                let angle = n.attribute("dir").and_then(integer).unwrap_or(0) as f32 / 60_000.0;
                let (sin, cos) = angle.to_radians().sin_cos();
                let distance = length("dist").0 as f32;
                let align = n.attribute("algn").unwrap_or("b");
                halos.push(Halo {
                    color,
                    opacity,
                    offset: [cos, sin].map(|part| Twips((part * distance).round() as i32)),
                    scale: [scale("sx"), scale("sy")],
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
    let scale = |index: usize| matrix.get(index).copied().flatten().unwrap_or(1.0);
    let color = n.attribute("color").and_then(color::vml);
    let opacity = n.attribute("opacity").and_then(vml_fraction);
    Some(Halo {
        color: color.unwrap_or(Rgb(128, 128, 128)),
        opacity: opacity.unwrap_or(1.0).clamp(0.0, 1.0),
        offset,
        scale: [scale(0), scale(3)],
        origin,
        spread: Twips::ZERO,
        blur: Twips::ZERO,
    })
}
