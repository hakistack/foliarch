//! Pixels and sizes of PNG, JPEG and GIF files.

use std::io::Cursor;
use std::num::NonZeroU64;

use png::{BitDepth, ColorType, Transformations, Unit};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::raster::Raster;

/// Twips per pixel of an image that does not say how big it is.
const PIXEL: f32 = 15.0;

enum Format {
    Png,
    Jpeg,
    Gif,
}

fn format(data: &[u8]) -> Option<Format> {
    match data {
        [0x89, b'P', b'N', b'G', ..] => Some(Format::Png),
        [0xFF, 0xD8, ..] => Some(Format::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(Format::Gif),
        _ => None,
    }
}

/// Reads the pixels of a PNG, JPEG or GIF file; of an animation, those of the
/// first picture.
///
/// # Errors
///
/// Fails with an explanation when the image cannot be read or has too many
/// pixels.
pub fn pixels(data: &[u8], max_pixels: u64) -> Result<Raster, String> {
    match format(data) {
        Some(Format::Png) => png(data, max_pixels),
        Some(Format::Jpeg) => jpeg(data, max_pixels),
        Some(Format::Gif) => gif(data, max_pixels),
        None => Err("its format is unknown".into()),
    }
}

fn png(data: &[u8], max_pixels: u64) -> Result<Raster, String> {
    let text = |error: png::DecodingError| error.to_string();
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(text)?;
    let (width, height) = reader.info().size();
    let mut out = Raster::new(width, height, [0; 4], max_pixels)?;
    let size = reader.output_buffer_size().ok_or("it is too big")?;
    let mut buffer = vec![0; size];
    let frame = reader.next_frame(&mut buffer).map_err(text)?;
    if frame.bit_depth != BitDepth::Eight {
        return Err("its colour depth is unknown".into());
    }
    let to_pixel: fn(&[u8]) -> [u8; 4] = match frame.color_type {
        ColorType::Grayscale => |p| [p[0], p[0], p[0], 255],
        ColorType::GrayscaleAlpha => |p| [p[0], p[0], p[0], p[1]],
        ColorType::Rgb => |p| [p[0], p[1], p[2], 255],
        ColorType::Rgba => |p| [p[0], p[1], p[2], p[3]],
        ColorType::Indexed => return Err("its colours are unknown".into()),
    };
    let samples = frame.color_type.samples();
    for (pixel, bytes) in out.pixels.iter_mut().zip(buffer.chunks_exact(samples)) {
        *pixel = to_pixel(bytes);
    }
    Ok(out)
}

fn jpeg(data: &[u8], max_pixels: u64) -> Result<Raster, String> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(Cursor::new(data), options);
    decoder
        .decode_headers()
        .map_err(|error| error.to_string())?;
    let info = decoder.info().ok_or("it has no size")?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let mut out = Raster::new(width, height, [0, 0, 0, 255], max_pixels)?;
    let bytes = decoder.decode().map_err(|error| error.to_string())?;
    if bytes.len() < out.pixels.len() * 3 {
        return Err("its colours are unknown".into());
    }
    for (pixel, bytes) in out.pixels.iter_mut().zip(bytes.as_chunks::<3>().0) {
        pixel[..3].copy_from_slice(bytes);
    }
    Ok(out)
}

fn gif(data: &[u8], max_pixels: u64) -> Result<Raster, String> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    if let Some(bytes) = NonZeroU64::new(max_pixels.saturating_mul(4)) {
        options.set_memory_limit(gif::MemoryLimit::Bytes(bytes));
    }
    let mut decoder = options
        .read_info(Cursor::new(data))
        .map_err(|error| error.to_string())?;
    let (width, height) = (u32::from(decoder.width()), u32::from(decoder.height()));
    let mut out = Raster::new(width, height, [0; 4], max_pixels)?;
    let frame = decoder
        .read_next_frame()
        .map_err(|error| error.to_string())?
        .ok_or("it is empty")?;
    let rows = frame
        .buffer
        .chunks_exact(usize::from(frame.width).max(1) * 4);
    for (y, row) in (u32::from(frame.top)..height).zip(rows) {
        let pixels = out.row_mut(y).iter_mut().skip(usize::from(frame.left));
        for (pixel, bytes) in pixels.zip(row.as_chunks::<4>().0) {
            pixel.copy_from_slice(bytes);
        }
    }
    Ok(out)
}

/// Width and height of an image in twips, as its file gives them, or for 96
/// pixels per inch.
pub fn natural_size(data: &[u8]) -> Option<[f32; 2]> {
    let (size, twips) = match format(data)? {
        Format::Png => {
            let reader = png::Decoder::new(Cursor::new(data)).read_info().ok()?;
            let info = reader.info();
            let density = info.pixel_dims.filter(|d| d.unit == Unit::Meter);
            let twips = density.map(|d| [d.xppu, d.yppu].map(|v| 1440.0 / (v as f32 * 0.0254)));
            (info.size(), twips)
        }
        Format::Jpeg => {
            let mut decoder = JpegDecoder::new(Cursor::new(data));
            decoder.decode_headers().ok()?;
            let info = decoder.info()?;
            ((info.width.into(), info.height.into()), jfif_pixel(data))
        }
        Format::Gif => {
            let [_, _, _, _, _, _, a, b, c, d, ..] = *data else {
                return None;
            };
            let size = [[a, b], [c, d]].map(|v| u32::from(u16::from_le_bytes(v)));
            (size.into(), None)
        }
    };
    let sensible = |twips: &[f32; 2]| twips.iter().all(|v| (0.1..=1440.0).contains(v));
    let [x, y] = twips.filter(sensible).unwrap_or([PIXEL; 2]);
    let size = [size.0 as f32 * x, size.1 as f32 * y];
    size.iter().all(|v| *v > 0.0).then_some(size)
}

/// Width and height of a pixel in twips, from the header of a JFIF file.
fn jfif_pixel(data: &[u8]) -> Option<[f32; 2]> {
    let mut rest = data.get(2..)?;
    // The header comes before the other kinds of segments.
    while let [0xFF, 0xE0..=0xEF | 0xFE, high, low, ..] = *rest {
        let segment = rest.get(4..)?;
        if let [b'J', b'F', b'I', b'F', 0, _, _, unit, a, b, c, d, ..] = *segment {
            let per_inch = match unit {
                1 => 1.0,
                2 => 2.54,
                _ => return None,
            };
            let density = [[a, b], [c, d]].map(|v| f32::from(u16::from_be_bytes(v)));
            return Some(density.map(|v| 1440.0 / (v * per_inch)));
        }
        let length = usize::from(u16::from_be_bytes([high, low]));
        rest = rest.get(2 + length.max(2)..)?;
    }
    None
}

/// The bright pixels of an image of 8 by 8 pixels, in rows from the top with
/// the left pixel in the highest bit.
pub fn squares(data: &[u8]) -> Option<[u8; 8]> {
    let image = pixels(data, 64).ok()?;
    if (image.width, image.height) != (8, 8) {
        return None;
    }
    let mut rows = [0; 8];
    for (row, pixels) in rows.iter_mut().zip(image.pixels.chunks(8)) {
        *row = pixels.iter().fold(0, |row, pixel| {
            row << 1 | u8::from(crate::recolor::luminance(*pixel) > 127)
        });
    }
    Some(rows)
}
