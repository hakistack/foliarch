//! TIFF images.

use std::borrow::Cow;
use std::io::Cursor;

use tiff::ColorType;
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use crate::Image;
use crate::bytes::part;
use crate::raster::Raster;

/// Bytes per pixel of the largest format: four samples of 16 bits.
const MAX_PIXEL_BYTES: u64 = 8;

/// Twips per pixel unless the page says something else.
const PIXEL: f32 = 7.2;

/// Reads the first page.
pub fn read(data: &[u8], max_pixels: u64) -> Result<Image, String> {
    match read_page(data, 0, max_pixels)? {
        Some(page) => Ok(Image::File(page.pixels.to_png()?)),
        None => Err("it is empty".into()),
    }
}

/// A page of a file.
pub struct Page {
    pub pixels: Raster,
    /// Twips per pixel in both directions.
    pub pixel: [f32; 2],
    /// Number for the orientation, as in photos.
    pub orientation: u32,
}

/// Reads a page, or nothing after the last one.
pub fn read_page(data: &[u8], index: usize, max_pixels: u64) -> Result<Option<Page>, String> {
    let text = |error: tiff::TiffError| error.to_string();
    let mut limits = Limits::default();
    let max_bytes = max_pixels.saturating_mul(MAX_PIXEL_BYTES);
    limits.decoding_buffer_size = usize::try_from(max_bytes).unwrap_or(usize::MAX);
    let (data, has_palette) = palettes_as_gray(data, index);
    let decoder = Decoder::new(Cursor::new(&*data)).map_err(text)?;
    let mut decoder = decoder.with_limits(limits);
    for _ in 0..index {
        if !decoder.more_images() {
            return Ok(None);
        }
        decoder.next_image().map_err(text)?;
    }
    let orientation = decoder.get_tag_u32(Tag::Orientation).unwrap_or(1);
    // Two is inches, three is centimetres.
    let unit = match decoder.get_tag_u32(Tag::ResolutionUnit) {
        Ok(3) => 1440.0 / 2.54,
        _ => 1440.0,
    };
    let pixel = [Tag::XResolution, Tag::YResolution].map(|tag| {
        // A fraction.
        let twips = match decoder.get_tag_u32_vec(tag).as_deref() {
            Ok([dots, parts]) => unit * *parts as f32 / *dots as f32,
            _ => PIXEL,
        };
        // Less than 30 dots per inch are a mistake.
        if (0.1..=48.0).contains(&twips) {
            twips
        } else {
            PIXEL
        }
    });
    let done = |pixels| {
        Ok(Some(Page {
            pixels,
            pixel,
            orientation,
        }))
    };
    let (width, height) = decoder.dimensions().map_err(text)?;
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(format!("it exceeds {max_pixels} pixels"));
    }
    let color = decoder.colortype().map_err(text)?;
    let palette = match has_palette {
        true => Some(decoder.get_tag_u16_vec(Tag::ColorMap).map_err(text)?),
        false => None,
    };
    let single = |value: u8| match &palette {
        Some(palette) => entry(palette, usize::from(value)),
        None => [value, value, value, 255],
    };
    let samples = match decoder.read_image().map_err(text)? {
        DecodingResult::U8(samples) => samples,
        DecodingResult::U16(samples) => samples.iter().map(|v| (v >> 8) as u8).collect(),
        _ => return Err("TIFF with this kind of numbers is not supported".into()),
    };
    let mut raster = Raster::new(width, height, [255; 4], max_pixels)?;
    let depth = color.bit_depth();
    if depth < 8 {
        // Several samples share a byte, and rows start at whole bytes.
        let ColorType::Gray(_) = color else {
            return Err(format!(
                "TIFF with {depth} bits per sample is not supported"
            ));
        };
        let stride = (width as usize * usize::from(depth)).div_ceil(8);
        let max = (1_u16 << depth) - 1;
        for (y, row) in (0..height).zip(samples.chunks(stride.max(1))) {
            for (x, pixel) in raster.row_mut(y).iter_mut().enumerate() {
                let bit = x * usize::from(depth);
                let shift = (8 - usize::from(depth)).saturating_sub(bit % 8);
                let byte = row.get(bit / 8).copied().unwrap_or(0);
                let value = u16::from(byte) >> shift & max;
                *pixel = single(match has_palette {
                    true => value as u8,
                    false => (value * 255 / max) as u8,
                });
            }
        }
        return done(raster);
    }
    let count = usize::from(color.num_samples());
    if samples.len() < raster.pixels.len() * count {
        return Err("TIFF with a plane for each colour is not supported".into());
    }
    for (pixel, sample) in raster.pixels.iter_mut().zip(samples.chunks_exact(count)) {
        *pixel = match (color, sample) {
            // Channels after the first one have no known meaning.
            (ColorType::Gray(_) | ColorType::Multiband { .. }, [v, ..]) => single(*v),
            (ColorType::GrayA(_), [v, a, ..]) => [*v, *v, *v, *a],
            (ColorType::RGB(_), [r, g, b, ..]) => [*r, *g, *b, 255],
            (ColorType::RGBA(_), [r, g, b, a, ..]) => [*r, *g, *b, *a],
            (ColorType::CMYK(_) | ColorType::CMYKA(_), [c, m, y, k, ..]) => {
                let light = |ink: u8| {
                    let value = u16::from(255 - ink) * u16::from(255 - k) / 255;
                    value as u8
                };
                [light(*c), light(*m), light(*y), 255]
            }
            (ColorType::YCbCr(_), [y, cb, cr, ..]) => {
                let (y, cb, cr) = (
                    f32::from(*y),
                    f32::from(*cb) - 128.0,
                    f32::from(*cr) - 128.0,
                );
                let red = y + 1.402 * cr;
                let green = y - 0.344_14 * cb - 0.714_14 * cr;
                let blue = y + 1.772 * cb;
                [red as u8, green as u8, blue as u8, 255]
            }
            _ => return Err(format!("TIFF with colours {color:?} is not supported")),
        };
    }
    done(raster)
}

/// The file with pages up to `index` that say that their numbers are shades of gray
/// instead of places in a palette, which the decoder refuses. Tells whether the last of
/// these pages has a palette.
fn palettes_as_gray(data: &[u8], index: usize) -> (Cow<'_, [u8]>, bool) {
    const INTERPRETATION: usize = 262;
    const BLACK_IS_ZERO: u8 = 1;
    const PALETTE: usize = 3;
    const ENTRY: usize = 12;
    let is_big = data.starts_with(b"MM");
    let number = |offset: usize, size: usize| {
        let digits = part(data, offset, size);
        let join = |sum: usize, digit: &u8| sum << 8 | usize::from(*digit);
        match is_big {
            true => digits.iter().fold(0, join),
            false => digits.iter().rev().fold(0, join),
        }
    };
    let mut out = Cow::Borrowed(data);
    let mut has_palette = false;
    let mut start = number(4, 4);
    for _ in 0..=index {
        let count = number(start, 2);
        let value = (0..count)
            .map(|i| start.saturating_add(2 + i * ENTRY))
            .filter(|entry| number(*entry, 2) == INTERPRETATION)
            .map(|entry| entry.saturating_add(8))
            .find(|value| number(*value, 2) == PALETTE);
        has_palette = value.is_some();
        let last = value.map(|value| if is_big { value + 1 } else { value });
        if let Some(last) = last.filter(|last| *last < data.len()) {
            out.to_mut()[last] = BLACK_IS_ZERO;
        }
        start = number(start.saturating_add(2 + count * ENTRY), 4);
        if start == 0 {
            break;
        }
    }
    (out, has_palette)
}

/// A colour of a palette, which lists all red values first, then green, then
/// blue.
fn entry(palette: &[u16], index: usize) -> [u8; 4] {
    let count = palette.len() / 3;
    let channel = |i: usize| match index < count {
        true => palette
            .get(i * count + index)
            .map_or(0, |value| (value >> 8) as u8),
        false => 0,
    };
    [channel(0), channel(1), channel(2), 255]
}
