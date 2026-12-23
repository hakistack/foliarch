//! Changes of the colours of raster images.

use folio_core::Limits;

use crate::decode::pixels;

/// A change of every pixel of an image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Recolor {
    /// Multiplies the values from 0 to 255 of red, green and blue by `slope`
    /// and adds `offset`.
    Levels {
        /// Factor.
        slope: f32,
        /// Summand.
        offset: f32,
    },
    /// Shades of grey.
    Grey,
    /// White from this luminance on, from 0 to 1, and black below.
    BlackWhite(f32),
    /// Colours between the first, for black, and the second, for white.
    Duotone([[u8; 3]; 2]),
    /// Gives pixels close to a colour another colour and opacity.
    Replace([u8; 3], [u8; 4]),
}

/// Brightness of a pixel as LibreOffice computes it
/// (`Color::GetLuminance`).
pub fn luminance([r, g, b, _]: [u8; 4]) -> u8 {
    ((u32::from(b) * 29 + u32::from(g) * 151 + u32::from(r) * 76) >> 8) as u8
}

impl Recolor {
    fn apply(self, pixel: [u8; 4], tolerance: u8) -> [u8; 4] {
        let [r, g, b, a] = pixel;
        match self {
            Self::Levels { slope, offset } => {
                let level = |v: u8| (f32::from(v) * slope + offset).round() as u8;
                [level(r), level(g), level(b), a]
            }
            Self::Grey => {
                let grey = luminance(pixel);
                [grey, grey, grey, a]
            }
            Self::BlackWhite(threshold) => {
                let value = match f32::from(luminance(pixel)) >= threshold * 255.0 {
                    true => 255,
                    false => 0,
                };
                [value, value, value, a]
            }
            Self::Duotone([dark, bright]) => {
                let share = u32::from(luminance(pixel));
                let part = |index: usize| {
                    let (dark, bright) = (u32::from(dark[index]), u32::from(bright[index]));
                    ((bright * share + dark * (255 - share)) / 255) as u8
                };
                [part(0), part(1), part(2), a]
            }
            Self::Replace(from, [x, y, z, opacity]) => {
                let is_close = |(a, b): (u8, u8)| a.abs_diff(b) <= tolerance;
                match [r, g, b].into_iter().zip(from).all(is_close) {
                    true => [x, y, z, (u16::from(a) * u16::from(opacity) / 255) as u8],
                    false => pixel,
                }
            }
        }
    }
}

/// Changes the colours of a PNG, JPEG or GIF file, one change after the
/// other, and returns a PNG file. The pixels of the image are taken from
/// `budget`.
///
/// # Errors
///
/// Fails with an explanation when the image cannot be read or has too many
/// pixels.
pub fn recolor(
    data: &[u8],
    changes: &[Recolor],
    limits: &Limits,
    budget: &mut u64,
) -> Result<Vec<u8>, String> {
    let mut image = pixels(data, limits.max_image_pixels.min(*budget))?;
    *budget -= image.pixels.len() as u64;
    // LibreOffice's guess for colours that a JPEG file does not keep exactly.
    let tolerance = if data.starts_with(&[0xFF, 0xD8]) {
        15
    } else {
        1
    };
    image.map(|pixel| {
        changes
            .iter()
            .fold(pixel, |pixel, change| change.apply(pixel, tolerance))
    });
    image.to_png()
}
