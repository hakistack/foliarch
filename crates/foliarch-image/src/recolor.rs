//! Changes of the colours of raster images.

use foliarch_core::Limits;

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

/// Office's "washout" for watermarks, with the values of LibreOffice's
/// watermark mode.
const WASHOUT: Recolor = Recolor::Levels {
    slope: 0.305_468_75,
    offset: 216.4,
};

impl Recolor {
    /// The changes of a shape's image: the slope of its colours, half of their
    /// shift, and a change to grey or to black and white.
    pub fn of_shape(gain: f32, black_level: f32, grey: Option<Self>) -> Vec<Self> {
        let gain = gain.max(0.0);
        let contrast = match gain <= 1.0 {
            true => gain - 1.0,
            false => 1.0 - 1.0 / gain,
        };
        let contrast = (contrast * 100.0).round();
        let brightness = (black_level * 200.0).round();
        let light = Self::light(brightness, contrast, grey.is_none());
        grey.into_iter().chain(light).collect()
    }

    /// Brightness and contrast from -100 to 100. As in LibreOffice's
    /// `Bitmap::Adjust`, Office adds half of the brightness before it applies the
    /// contrast. In coloured images, one pair of values is Office's "washout".
    pub fn light(brightness: f32, contrast: f32, is_colored: bool) -> Option<Self> {
        if is_colored && (brightness, contrast) == (70.0, -70.0) {
            return Some(WASHOUT);
        }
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
        Some(Self::Levels { slope, offset })
    }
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
