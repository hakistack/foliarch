//! Pictures of whole pages.

use foliarch_core::scan::Orientation;

use crate::{Image, decode, dib, tiff};

/// The picture of a page.
#[derive(Clone, Debug)]
pub struct PageImage {
    /// PNG, JPEG or GIF file.
    pub file: Vec<u8>,
    /// Width and height in twips when it is upright.
    pub size: [f32; 2],
    /// How it has to be turned.
    pub orientation: Orientation,
}

/// Reads a page of a PNG, JPEG, GIF, BMP or TIFF file, counted from zero, or
/// nothing after the last one. Only TIFF files have more than one.
///
/// # Errors
///
/// Fails with an explanation when the page cannot be read or has too many
/// pixels.
pub fn page(data: &[u8], index: usize, max_pixels: u64) -> Result<Option<PageImage>, String> {
    let is_tiff = matches!(data, [b'I', b'I', 0x2A, 0, ..] | [b'M', b'M', 0, 0x2A, ..]);
    if index > 0 && !is_tiff {
        return Ok(None);
    }
    let (file, size, code) = if is_tiff {
        let Some(page) = tiff::read_page(data, index, max_pixels)? else {
            return Ok(None);
        };
        let [x, y] = page.pixel;
        let size = [page.pixels.width as f32 * x, page.pixels.height as f32 * y];
        (page.pixels.to_png()?, size, page.orientation)
    } else {
        let file = match dib::read_file(data, max_pixels) {
            Ok(Image::File(file)) if data.starts_with(b"BM") => file,
            Err(error) if data.starts_with(b"BM") => return Err(error),
            _ => data.to_vec(),
        };
        let size = decode::natural_size(&file).ok_or("its size is unknown")?;
        (file, size, exif_orientation(data).unwrap_or(1))
    };
    let orientation = orientation(code);
    let [width, height] = size;
    Ok(Some(PageImage {
        file,
        size: match orientation.quarters % 2 {
            0 => size,
            _ => [height, width],
        },
        orientation,
    }))
}

/// What a number means with which Exif and TIFF say how a picture lies.
fn orientation(code: u32) -> Orientation {
    let (quarters, is_mirrored) = match code {
        2 => (0, true),
        3 => (2, false),
        4 => (2, true),
        5 => (3, true),
        6 => (1, false),
        7 => (1, true),
        8 => (3, false),
        _ => (0, false),
    };
    Orientation {
        quarters,
        is_mirrored,
    }
}

/// The number for the orientation in the Exif data of a JPEG file.
fn exif_orientation(data: &[u8]) -> Option<u32> {
    const ORIENTATION: u16 = 0x0112;
    let mut rest = data.strip_prefix(&[0xFF, 0xD8])?;
    let exif = loop {
        let [0xFF, 0xE0..=0xEF | 0xFE, high, low, ..] = *rest else {
            return None;
        };
        let segment = rest.get(4..)?;
        if rest[1] == 0xE1 && segment.starts_with(b"Exif\0\0") {
            break segment.get(6..)?;
        }
        let length = usize::from(u16::from_be_bytes([high, low]));
        rest = rest.get(2 + length.max(2)..)?;
    };
    let is_big = exif.starts_with(b"MM");
    let short = |at: usize| {
        let bytes = [*exif.get(at)?, *exif.get(at + 1)?];
        Some(match is_big {
            true => u16::from_be_bytes(bytes),
            false => u16::from_le_bytes(bytes),
        })
    };
    let (high, low) = if is_big { (4, 6) } else { (6, 4) };
    let start = usize::from(short(high)?) << 16 | usize::from(short(low)?);
    let entries = (0..usize::from(short(start)?)).map(|i| start + 2 + 12 * i);
    let entry = entries
        .into_iter()
        .find(|at| short(*at) == Some(ORIENTATION))?;
    short(entry + 8).map(u32::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Raster;

    /// Exif says for each number which side of the scene the first row and the
    /// first column of the file are.
    #[test]
    fn pictures_are_turned_as_exif_says() {
        let sides = [
            "top left",
            "top right",
            "bottom right",
            "bottom left",
            "left top",
            "right top",
            "right bottom",
            "left bottom",
        ];
        let stored = Raster {
            width: 3,
            height: 2,
            pixels: (0..6).map(|v| [v, v, v, 255]).collect(),
        };
        for (code, sides) in (1..).zip(sides) {
            let (row_side, column_side) = sides.split_once(' ').unwrap();
            let upright = stored.clone().turned(orientation(code));
            for (index, value) in stored.pixels.iter().enumerate() {
                let (row, column) = (index as u32 / 3, index as u32 % 3);
                let (mut x, mut y) = (0, 0);
                for (side, distance) in [(row_side, row), (column_side, column)] {
                    match side {
                        "top" => y = distance,
                        "bottom" => y = upright.height - 1 - distance,
                        "left" => x = distance,
                        _ => x = upright.width - 1 - distance,
                    }
                }
                let found = upright.pixels[(y * upright.width + x) as usize];
                assert_eq!(found, *value, "orientation {code}");
            }
        }
    }
}
