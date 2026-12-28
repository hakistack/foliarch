//! Images in the form the document model has for them.

use std::sync::Arc;

use foliarch_core::drawing::{Canvas, CanvasItem, DrawingContent, Picture};
use foliarch_core::{Diagnostics, Limits};

use crate::{Image, read};

/// An image of a document.
#[derive(Clone, Debug)]
pub enum StoredImage {
    /// Raster image.
    File(Arc<[u8]>),
    /// Vector drawing and the number of its items.
    Canvas(Arc<Canvas>, usize),
}

impl StoredImage {
    /// Converts formats that backends do not know. Fails with an explanation
    /// if the image is damaged.
    ///
    /// # Errors
    ///
    /// Fails with an explanation if the image is damaged or larger than the limits.
    pub fn new(
        data: Vec<u8>,
        limits: &Limits,
        diagnostics: &mut Diagnostics,
    ) -> Result<Self, String> {
        Ok(match read(&data, limits, diagnostics)? {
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
            Self::Canvas(canvas, _) => DrawingContent::Canvas(canvas.cropped(crop, mirror).into()),
        }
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
