//! Images in the form the document model has for them.

use std::sync::Arc;

use folio_core::drawing::{Canvas, CanvasItem, DrawingContent, PathCommand, Picture};
use folio_core::{Diagnostics, Limits};
use folio_image::{Image, Recolor};
use roxmltree::Node;

use super::body::BodyReader;
use super::color;
use super::drawing::{child, vml_fraction};
use super::geometry::fraction;

/// An image of a document.
#[derive(Clone)]
pub enum StoredImage {
    /// Raster image.
    File(Arc<[u8]>),
    /// Vector drawing and the number of its items.
    Canvas(Arc<Canvas>, usize),
}

impl StoredImage {
    /// Converts formats that backends do not know. Fails with an explanation
    /// if the image is damaged.
    pub fn new(
        data: Vec<u8>,
        limits: &Limits,
        diagnostics: &mut Diagnostics,
    ) -> Result<Self, String> {
        Ok(match folio_image::read(&data, limits, diagnostics)? {
            Some(Image::Canvas(canvas)) => {
                let count = count(&canvas.items);
                Self::Canvas(canvas.into(), count)
            }
            Some(Image::File(data)) => Self::File(data.into()),
            None => Self::File(data.into()),
        })
    }

    /// The memory that every use of the image takes, in items.
    pub fn weight(&self) -> usize {
        match self {
            Self::File(_) => 0,
            Self::Canvas(_, count) => *count,
        }
    }

    /// The image without the fractions `crop` at its left, top, right and
    /// bottom.
    pub fn content(self, crop: [f32; 4]) -> DrawingContent {
        let mirror = [false; 2];
        match self {
            Self::File(data) => DrawingContent::Picture(Picture { data, crop, mirror }),
            Self::Canvas(canvas, _) if crop == [0.0; 4] => DrawingContent::Canvas(canvas),
            Self::Canvas(canvas, _) => {
                DrawingContent::Canvas(cropped(&canvas, crop, mirror).into())
            }
        }
    }
}

/// What `a:blip` changes about an image.
pub struct Effects {
    pub colors: Vec<Recolor>,
    pub opacity: f32,
}

/// Brightness and contrast from -100 to 100. As in LibreOffice's
/// `Bitmap::Adjust`, Office adds half of the brightness before it applies the
/// contrast.
fn levels(brightness: f32, contrast: f32) -> Option<Recolor> {
    let [brightness, contrast] = [brightness, contrast].map(|v| v.round().clamp(-100.0, 100.0));
    if brightness == 0.0 && contrast == 0.0 {
        return None;
    }
    let slope = match contrast < 0.0 {
        true => (128.0 + 1.27 * contrast) / 128.0,
        false => 128.0 / (128.0 - 1.27 * contrast),
    };
    let light = brightness * 2.55;
    let offset = (light / 2.0 - 128.0) * slope + 128.0 + light / 2.0;
    Some(Recolor::Levels { slope, offset })
}

/// Office's "washout" for watermarks, with the values of LibreOffice's
/// watermark mode.
const WASHOUT: Recolor = Recolor::Levels {
    slope: 0.305_468_75,
    offset: 216.4,
};

/// Reads the colour changes of `v:imagedata`.
pub fn vml_effects(image: Node) -> Vec<Recolor> {
    let number = |name| image.attribute(name).and_then(vml_fraction);
    let is_set = |name| matches!(image.attribute(name), Some("t" | "true"));
    let gain = number("gain").unwrap_or(1.0).max(0.0);
    let contrast = match gain <= 1.0 {
        true => gain - 1.0,
        false => 1.0 - 1.0 / gain,
    };
    let contrast = (contrast * 100.0).round();
    let brightness = (number("blacklevel").unwrap_or(0.0) * 200.0).round();
    let mut out = Vec::new();
    if is_set("bilevel") {
        out.push(Recolor::BlackWhite(0.5));
    } else if is_set("grayscale") {
        out.push(Recolor::Grey);
    }
    out.extend(match (brightness, contrast) {
        (70.0, -70.0) if out.is_empty() => Some(WASHOUT),
        _ => levels(brightness, contrast),
    });
    out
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
        let light = light.and_then(|light| match light {
            (70.0, -70.0) if grey.is_none() => Some(WASHOUT),
            (brightness, contrast) => levels(brightness, contrast),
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

/// Cuts off parts of a drawing and then mirrors it from left to right and from
/// top to bottom.
pub fn cropped(
    canvas: &Canvas,
    [left, top, right, bottom]: [f32; 4],
    [mirror_x, mirror_y]: [bool; 2],
) -> Canvas {
    let [width, height] = canvas.size;
    let (x, y) = (left * width, top * height);
    let size = [
        width * (1.0 - left - right).max(0.001),
        height * (1.0 - top - bottom).max(0.001),
    ];
    let axis = |mirror: bool, start: f32, size: f32| match mirror {
        true => (-1.0, start + size),
        false => (1.0, -start),
    };
    let (scale_x, shift_x) = axis(mirror_x, x, size[0]);
    let (scale_y, shift_y) = axis(mirror_y, y, size[1]);
    let clip = vec![
        PathCommand::Move([x, y]),
        PathCommand::Line([x + size[0], y]),
        PathCommand::Line([x + size[0], y + size[1]]),
        PathCommand::Line([x, y + size[1]]),
        PathCommand::Close,
    ];
    Canvas {
        size,
        items: vec![CanvasItem::Group {
            transform: [scale_x, 0.0, 0.0, scale_y, shift_x, shift_y],
            clip: Some(clip),
            items: canvas.items.clone(),
        }],
    }
}

/// Counts path steps, characters and pictures.
fn count(items: &[CanvasItem]) -> usize {
    let count = |item: &CanvasItem| match item {
        CanvasItem::Path { path, .. } => path.len(),
        CanvasItem::Label(label) => label.text.len(),
        CanvasItem::Picture(..) => 1,
        CanvasItem::Group { clip, items, .. } => {
            count(items) + clip.as_ref().map_or(0, |clip| clip.len())
        }
        CanvasItem::Halos { items, .. } => count(items),
    };
    items.iter().map(|item| 1 + count(item)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_is_cropped_and_then_mirrored() {
        let canvas = Canvas {
            size: [100.0, 50.0],
            items: Vec::new(),
        };
        let out = cropped(&canvas, [0.2, 0.0, 0.3, 0.0], [true, false]);
        assert!((out.size[0] - 50.0).abs() < 1e-3);
        let [CanvasItem::Group { transform, .. }] = out.items.as_slice() else {
            panic!("the drawing is one group");
        };
        // The left edge of the visible part is on the right.
        let [a, _, _, _, shift, _] = *transform;
        assert!((a * 20.0 + shift - 50.0).abs() < 1e-3);
        assert!((a * 70.0 + shift).abs() < 1e-3);
    }
}
