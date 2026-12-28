//! Pixels and their way into a PNG file.

use foliarch_core::scan::Orientation;
use png::{BitDepth, ColorType, Compression, Encoder};

/// An image of 8 bits per channel, top row first.
#[derive(Clone, Debug)]
pub struct Raster {
    /// Pixels per row.
    pub width: u32,
    /// Number of rows.
    pub height: u32,
    /// Red, green, blue and opacity of each pixel.
    pub pixels: Vec<[u8; 4]>,
}

impl Raster {
    /// An image of one colour, unless it is empty or too big.
    ///
    /// # Errors
    ///
    /// Fails with an explanation if it has no pixels or more than `max_pixels`.
    pub fn new(width: u32, height: u32, color: [u8; 4], max_pixels: u64) -> Result<Self, String> {
        let count = u64::from(width) * u64::from(height);
        if count == 0 {
            return Err("it is empty".into());
        }
        if count > max_pixels {
            return Err(format!("it exceeds {max_pixels} pixels"));
        }
        let count = usize::try_from(count).map_err(|error| error.to_string())?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(count)
            .map_err(|error| error.to_string())?;
        pixels.resize(count, color);
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// One row of pixels.
    pub fn row_mut(&mut self, y: u32) -> &mut [[u8; 4]] {
        let width = self.width as usize;
        let start = y as usize * width;
        self.pixels
            .get_mut(start..start + width)
            .unwrap_or_default()
    }

    /// Changes every pixel.
    pub fn map(&mut self, change: impl Fn([u8; 4]) -> [u8; 4]) {
        for pixel in &mut self.pixels {
            *pixel = change(*pixel);
        }
    }

    /// The part with this left edge, top edge, width and height, if it is
    /// inside.
    pub fn part(&self, [x, y, width, height]: [u32; 4]) -> Option<Self> {
        let is_inside =
            x.checked_add(width)? <= self.width && y.checked_add(height)? <= self.height;
        if !is_inside || width == 0 || height == 0 {
            return None;
        }
        let rows = self.pixels.chunks(self.width as usize);
        let rows = rows.skip(y as usize).take(height as usize);
        let columns = x as usize..(x + width) as usize;
        let pixels = rows.filter_map(|row| row.get(columns.clone())).flatten();
        Some(Self {
            width,
            height,
            pixels: pixels.copied().collect(),
        })
    }

    /// The image as it is seen upright.
    #[must_use]
    pub fn turned(self, orientation: Orientation) -> Self {
        let Orientation {
            quarters,
            is_mirrored,
        } = orientation;
        if quarters % 4 == 0 && !is_mirrored {
            return self;
        }
        let (width, height) = (self.width as usize, self.height as usize);
        let is_steep = quarters % 2 == 1;
        let (columns, rows) = if is_steep {
            (height, width)
        } else {
            (width, height)
        };
        let places = (0..rows).flat_map(|y| (0..columns).map(move |x| (x, y)));
        let source = |(x, y): (usize, usize)| {
            let (x, y) = match quarters % 4 {
                0 => (x, y),
                1 => (y, height - 1 - x),
                2 => (width - 1 - x, height - 1 - y),
                _ => (width - 1 - y, x),
            };
            let x = if is_mirrored { width - 1 - x } else { x };
            self.pixels[y * width + x]
        };
        Self {
            width: columns as u32,
            height: rows as u32,
            pixels: places.map(source).collect(),
        }
    }

    /// The mean of all colours.
    pub fn average(&self) -> [u8; 3] {
        let mut sum = [0_u64; 3];
        for [r, g, b, _] in &self.pixels {
            for (sum, value) in sum.iter_mut().zip([r, g, b]) {
                *sum += u64::from(*value);
            }
        }
        sum.map(|sum| (sum / self.pixels.len().max(1) as u64) as u8)
    }

    /// Writes a PNG file.
    ///
    /// # Errors
    ///
    /// Fails with an explanation when the file cannot be written.
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let opaque = self.pixels.iter().all(|[_, _, _, a]| *a == 255);
        let gray = opaque && self.pixels.iter().all(|[r, g, b, _]| r == g && g == b);
        let mut out = Vec::new();
        let mut encoder = Encoder::new(&mut out, self.width, self.height);
        encoder.set_depth(BitDepth::Eight);
        encoder.set_compression(Compression::Fast);
        let data: Vec<u8> = match opaque {
            true if gray => {
                encoder.set_color(ColorType::Grayscale);
                self.pixels.iter().map(|[v, ..]| *v).collect()
            }
            true => {
                encoder.set_color(ColorType::Rgb);
                let colors = self.pixels.iter().map(|[r, g, b, _]| [*r, *g, *b]);
                colors.flatten().collect()
            }
            false => {
                encoder.set_color(ColorType::Rgba);
                self.pixels.iter().flatten().copied().collect()
            }
        };
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(&data)
            .map_err(|error| error.to_string())?;
        writer.finish().map_err(|error| error.to_string())?;
        Ok(out)
    }
}
