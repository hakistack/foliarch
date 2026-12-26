//! Bitmaps inside metafiles.

use std::sync::Arc;

use foliarch_core::drawing::Picture;
use foliarch_core::word::Rgb;

use super::geometry::{Matrix, limited};
use super::scene::{Clip, Scene};
use crate::dib::{self, Dib, Source};
use crate::raster::Raster;

/// A bitmap.
#[derive(Clone)]
pub enum Bitmap {
    Raster(Raster),
    /// Image file with its width and height.
    File(Arc<[u8]>, [u32; 2]),
}

impl Bitmap {
    /// Decodes a bitmap and reports one that is damaged.
    pub fn read(source: &Source, scene: &mut Scene) -> Option<Self> {
        match dib::read(source, scene.pixels) {
            Ok(Dib::Raster(raster)) => {
                scene.spend(&raster);
                Some(Self::Raster(raster))
            }
            Ok(Dib::File(data, size)) => Some(Self::File(data.into(), size)),
            Err(error) => {
                scene.dropped(format!("a bitmap was left out: {error}"));
                None
            }
        }
    }

    /// The bitmap as an image file, with its width and height.
    pub fn encode(&self, scene: &mut Scene) -> Option<(Arc<[u8]>, [u32; 2])> {
        Some(match self {
            Self::Raster(raster) => (scene.encode(raster)?, [raster.width, raster.height]),
            Self::File(data, size) => (data.clone(), *size),
        })
    }
}

/// Draws the part `from` of an image, in pixels, over the unit square that is
/// mapped by `matrix`.
pub fn draw(
    clip: &Clip,
    matrix: &Matrix,
    from: Option<[f64; 4]>,
    size: [u32; 2],
    data: Arc<[u8]>,
    scene: &mut Scene,
) {
    let mut crop = [0.0; 4];
    let mut place = Matrix::IDENTITY;
    if let Some([x, y, width, height]) = from {
        for (axis, (start, length)) in [(x, width), (y, height)].into_iter().enumerate() {
            let whole = f64::from(size[axis]);
            if length == 0.0 || whole == 0.0 {
                continue;
            }
            let (first, last) = (start.min(start + length), start.max(start + length));
            let (low, high) = (first.max(0.0), last.min(whole));
            if low >= high {
                return;
            }
            crop[axis] = limited(low / whole);
            crop[axis + 2] = limited(1.0 - high / whole);
            // What is outside the image stays empty.
            let share = (high - low) / (last - first);
            let shift = (low - first) / (last - first);
            place.0[axis * 3] = share;
            place.0[4 + axis] = shift;
            if length < 0.0 {
                place.0[axis * 3] = -share;
                place.0[4 + axis] = 1.0 - shift;
            }
        }
    }
    let picture = Picture {
        data,
        crop,
        mirror: [false; 2],
    };
    scene.picture(clip, &place.then(matrix), picture);
}

/// Joins a mask, which is black where the image shows, with the image. If the
/// mask is drawn last, it is white there.
pub fn join(mask: &Raster, image: &Raster, is_inverted: bool) -> Option<Raster> {
    if (mask.width, mask.height) != (image.width, image.height) {
        return None;
    }
    let mut out = image.clone();
    for (pixel, [r, g, b, _]) in out.pixels.iter_mut().zip(&mask.pixels) {
        let light = (*r).max(*g).max(*b);
        pixel[3] = if is_inverted { light } else { 255 - light };
    }
    Some(out)
}

/// Replaces black and white by two colours, as Windows does with bitmaps that
/// have no colours of their own.
pub fn recolor(raster: &mut Raster, [dark, light]: [Rgb; 2]) {
    raster.map(|[value, _, _, a]| {
        let Rgb(r, g, b) = if value < 128 { dark } else { light };
        [r, g, b, a]
    });
}

/// Applies a ternary raster operation as far as transparency can express it:
/// exactly on white paper. Returns `false` if it was replaced by covering.
pub fn apply(raster: &mut Raster, code: u8, Rgb(r, g, b): Rgb) -> bool {
    match code {
        0xCC => {}
        // NOTSRCCOPY.
        0x33 => raster.map(|[r, g, b, a]| [255 - r, 255 - g, 255 - b, a]),
        // SRCAND: white leaves what is below.
        0x88 => raster.map(|[r, g, b, _]| {
            let opacity = 255 - r.min(g).min(b);
            let color = |v: u8| {
                let excess = i32::from(v) + i32::from(opacity) - 255;
                (excess.max(0) * 255 / i32::from(opacity.max(1))) as u8
            };
            [color(r), color(g), color(b), opacity]
        }),
        // SRCPAINT and SRCINVERT: black leaves what is below.
        0xEE | 0x66 => raster.map(|[r, g, b, _]| {
            let opacity = r.max(g).max(b);
            let color = |v: u8| (u32::from(v) * 255 / u32::from(opacity.max(1))) as u8;
            [color(r), color(g), color(b), opacity]
        }),
        // The brush paints where the source is black, or where it is white.
        0xB8 => raster.map(|[v, _, _, _]| [r, g, b, 255 - v]),
        0xE2 => raster.map(|[v, _, _, _]| [r, g, b, v]),
        _ => return false,
    }
    true
}
