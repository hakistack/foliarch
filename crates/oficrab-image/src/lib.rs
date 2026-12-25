//! Reads image formats that the output backends do not know: Windows
//! metafiles become vector drawings, BMP and TIFF images become PNG files.

mod bytes;
mod decode;
mod dib;
mod metafile;
mod page;
mod raster;
mod recolor;
mod stored;
mod tiff;

pub use decode::{natural_size, pixels, squares};
pub use oficrab_core::scan::Orientation;
pub use page::{PageImage, page};
pub use raster::Raster;
pub use recolor::{Recolor, recolor};
pub use stored::StoredImage;

use std::io::Read;

use oficrab_core::drawing::Canvas;
use oficrab_core::{Diagnostics, Limits};

/// An image that every backend can draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    /// Drawing of a metafile.
    Canvas(Canvas),
    /// PNG or JPEG file.
    File(Vec<u8>),
}

/// Reads an image in EMF, EMF+, WMF, BMP or TIFF format, also when it is
/// compressed with gzip, and returns `None` for any other format.
///
/// Parts of a metafile that cannot be drawn are reported.
///
/// # Errors
///
/// Fails with an explanation when the image is damaged beyond use or exceeds
/// a limit.
pub fn read(
    data: &[u8],
    limits: &Limits,
    diagnostics: &mut Diagnostics,
) -> Result<Option<Image>, String> {
    if data.starts_with(&[0x1F, 0x8B]) {
        let limit = limits.max_input_bytes.min(limits.max_expanded_bytes);
        let mut unpacked = Vec::new();
        let read = flate2::read::GzDecoder::new(data)
            .take(limit)
            .read_to_end(&mut unpacked);
        return match read {
            Ok(_) => read_plain(&unpacked, limits, diagnostics),
            Err(error) => Err(error.to_string()),
        };
    }
    read_plain(data, limits, diagnostics)
}

fn read_plain(
    data: &[u8],
    limits: &Limits,
    diagnostics: &mut Diagnostics,
) -> Result<Option<Image>, String> {
    let max_pixels = limits.max_image_pixels;
    match metafile::read(data, max_pixels, diagnostics) {
        Some(canvas) => canvas.map(|canvas| Some(Image::Canvas(canvas))),
        None => read_image_file(data, max_pixels),
    }
}

/// Reads a BMP or TIFF file.
fn read_image_file(data: &[u8], max_pixels: u64) -> Result<Option<Image>, String> {
    match data {
        [b'B', b'M', ..] => dib::read_file(data, max_pixels).map(Some),
        [b'I', b'I', 0x2A, 0, ..] | [b'M', b'M', 0, 0x2A, ..] => {
            tiff::read(data, max_pixels).map(Some)
        }
        _ => Ok(None),
    }
}
