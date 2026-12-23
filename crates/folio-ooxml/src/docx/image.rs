//! Images in the form the document model has for them.

use std::sync::Arc;

use folio_core::drawing::{Canvas, CanvasItem, DrawingContent, PathCommand, Picture};
use folio_core::{Diagnostics, Limits};
use folio_image::Image;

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
