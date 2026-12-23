//! Device-independent bitmaps, in BMP files and in metafiles.

use crate::Image;
use crate::bytes::{Bytes, part};
use crate::raster::Raster;

/// Size of the header of a BMP file.
const FILE_HEADER: usize = 14;
/// `BI_RLE8`, `BI_RLE4`, `BI_BITFIELDS`, `BI_JPEG`, `BI_PNG` and
/// `BI_ALPHABITFIELDS`.
const RLE8: u32 = 1;
const RLE4: u32 = 2;
const BIT_FIELDS: u32 = 3;
const JPEG: u32 = 4;
const PNG: u32 = 5;
const ALPHA_BIT_FIELDS: u32 = 6;

/// What the fourth channel of a bitmap with 32 bits means.
#[derive(Clone, Copy, PartialEq)]
pub enum Alpha {
    /// Opacity, only if the header has a mask for it.
    Declared,
    /// Opacity that the colours are already multiplied with.
    Premultiplied,
}

/// A decoded bitmap.
pub enum Dib {
    Raster(Raster),
    /// JPEG or PNG file with its declared width and height.
    File(Vec<u8>, [u32; 2]),
}

/// Where the parts of a bitmap are.
pub struct Source<'a> {
    /// Header and colour table.
    pub header: &'a [u8],
    /// Pixels; `None` if they follow the colour table.
    pub bits: Option<&'a [u8]>,
    /// Colours that the table refers to, if it holds indices.
    pub palette: Option<&'a [[u8; 3]]>,
    pub alpha: Alpha,
}

/// Reads a BMP file.
pub fn read_file(data: &[u8], max_pixels: u64) -> Result<Image, String> {
    let header = data.get(FILE_HEADER..).unwrap_or_default();
    let offset = Bytes::new(part(data, 10, 4)).size().unwrap_or(0);
    let bits = data
        .get(offset..)
        .filter(|bits| offset > FILE_HEADER && !bits.is_empty());
    let source = Source {
        header,
        bits,
        palette: None,
        alpha: Alpha::Declared,
    };
    Ok(Image::File(match read(&source, max_pixels)? {
        Dib::Raster(raster) => raster.to_png()?,
        Dib::File(data, _) => data,
    }))
}

struct Header {
    width: u32,
    height: u32,
    top_down: bool,
    depth: u16,
    compression: u32,
    /// Bits of red, green, blue and opacity.
    masks: [u32; 4],
    colors: Vec<[u8; 3]>,
}

pub fn read(source: &Source, max_pixels: u64) -> Result<Dib, String> {
    let mut bytes = Bytes::new(source.header);
    let header =
        Header::read(&mut bytes, source.palette, source.alpha).ok_or("its header is damaged")?;
    let bits = source.bits.unwrap_or(bytes.rest());
    match header.compression {
        JPEG | PNG if !bits.is_empty() => {
            return Ok(Dib::File(bits.to_vec(), [header.width, header.height]));
        }
        RLE8 | RLE4 => return header.run_lengths(bits, max_pixels).map(Dib::Raster),
        0 | BIT_FIELDS | ALPHA_BIT_FIELDS => {}
        other => return Err(format!("BMP compression {other} is not supported")),
    }
    let mut raster = header.rows(bits, max_pixels)?;
    let has_alpha = header.depth == 32
        && header.masks[3] != 0
        // Many programs leave the channel empty.
        && raster.pixels.iter().any(|[_, _, _, a]| *a != 0);
    if !has_alpha {
        raster.map(|[r, g, b, _]| [r, g, b, 255]);
    } else if source.alpha == Alpha::Premultiplied {
        raster.map(|[r, g, b, a]| {
            let whole = |v: u8| (u32::from(v) * 255 / u32::from(a.max(1))).min(255) as u8;
            [whole(r), whole(g), whole(b), a]
        });
    }
    Ok(Dib::Raster(raster))
}

impl Header {
    fn read(bytes: &mut Bytes, palette: Option<&[[u8; 3]]>, alpha: Alpha) -> Option<Self> {
        let size = bytes.size()?;
        let mut rest = Bytes::new(bytes.take(size.checked_sub(4)?)?);
        let is_core = size == 12;
        let (width, height) = match is_core {
            true => (i32::from(rest.u16()?), i32::from(rest.u16()?)),
            false => (rest.i32()?, rest.i32()?),
        };
        rest.u16()?;
        let depth = rest.u16()?;
        let compression = rest.u32().unwrap_or(0);
        rest.skip(12);
        let used = rest.size().unwrap_or(0);
        rest.u32();

        let mut masks = match depth {
            16 => [0x7C00, 0x03E0, 0x001F, 0],
            _ => [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0],
        };
        if size >= 52 && size != 64 {
            let mut stored = [0; 4];
            for mask in &mut stored {
                *mask = rest.u32().unwrap_or(0);
            }
            match compression {
                BIT_FIELDS | ALPHA_BIT_FIELDS => masks = stored,
                _ => masks[3] = stored[3],
            }
        } else if matches!(compression, BIT_FIELDS | ALPHA_BIT_FIELDS) {
            let count = if compression == BIT_FIELDS { 3 } else { 4 };
            for mask in masks.iter_mut().take(count) {
                *mask = bytes.u32()?;
            }
        }

        if alpha == Alpha::Premultiplied && depth == 32 && masks[3] == 0 {
            // The channel without a mask holds the opacity.
            masks[3] = !(masks[0] | masks[1] | masks[2]);
        }

        let count = match (depth, used) {
            (1..=8, 0) => 1 << depth,
            (1..=8, used) => used.min(1 << depth),
            _ => used,
        };
        let entry = match (palette, is_core) {
            (Some(_), _) => 2,
            (None, true) => 3,
            (None, false) => 4,
        };
        // A table that is cut off leaves the last colours black.
        let table = part(bytes.rest(), 0, count.saturating_mul(entry));
        let colors = table
            .chunks_exact(entry)
            .map(|entry| match (entry, palette) {
                ([low, high], Some(palette)) => {
                    let index = usize::from(u16::from_le_bytes([*low, *high]));
                    palette.get(index).copied().unwrap_or_default()
                }
                ([b, g, r, ..], _) => [*r, *g, *b],
                _ => [0; 3],
            });
        let colors = colors.take(256).collect();
        bytes.skip(table.len())?;
        Some(Self {
            width: width.unsigned_abs(),
            height: height.unsigned_abs(),
            top_down: height < 0,
            depth,
            compression,
            masks,
            colors,
        })
    }

    fn color(&self, index: usize) -> [u8; 4] {
        let [r, g, b] = self.colors.get(index).copied().unwrap_or_default();
        [r, g, b, 255]
    }

    /// Row of the image that is stored as number `y`.
    fn row(&self, y: u32) -> u32 {
        match self.top_down {
            true => y,
            false => self.height.saturating_sub(y + 1),
        }
    }

    /// Reads pixels without compression.
    fn rows(&self, bits: &[u8], max_pixels: u64) -> Result<Raster, String> {
        let depth = u64::from(self.depth);
        if !matches!(depth, 1 | 2 | 4 | 8 | 16 | 24 | 32) {
            return Err(format!("BMP with {depth} bits per pixel is not supported"));
        }
        let stride = (u64::from(self.width) * depth).div_ceil(32) * 4;
        // The last row often lacks its padding. More must not be missing,
        // because memory for all pixels is needed.
        if (bits.len() as u64) < stride * u64::from(self.height.saturating_sub(1)) {
            return Err("its pixels are cut off".into());
        }
        let mut raster = Raster::new(self.width, self.height, [255; 4], max_pixels)?;
        let stride = usize::try_from(stride).map_err(|error| error.to_string())?;
        let channels = self.masks.map(Channel::new);
        for (y, row) in (0..self.height).zip(bits.chunks(stride.max(1))) {
            let out = raster.row_mut(self.row(y));
            match self.depth {
                24 => {
                    for (pixel, bytes) in out.iter_mut().zip(row.as_chunks::<3>().0) {
                        let [b, g, r] = *bytes;
                        *pixel = [r, g, b, 255];
                    }
                }
                16 | 32 => {
                    let size = usize::from(self.depth / 8);
                    for (pixel, bytes) in out.iter_mut().zip(row.chunks_exact(size)) {
                        let value = bytes
                            .iter()
                            .rev()
                            .fold(0, |value, byte| value << 8 | u32::from(*byte));
                        *pixel = channels.map(|channel| channel.value(value));
                    }
                }
                depth => {
                    let per_byte = usize::from(8 / depth);
                    let mask = (1_u16 << depth) - 1;
                    for (x, pixel) in out.iter_mut().enumerate() {
                        let Some(byte) = row.get(x / per_byte) else {
                            break;
                        };
                        let shift = 8 - usize::from(depth) * (x % per_byte + 1);
                        *pixel = self.color(usize::from(u16::from(*byte) >> shift & mask));
                    }
                }
            }
        }
        Ok(raster)
    }

    /// Reads `BI_RLE8` and `BI_RLE4`.
    fn run_lengths(&self, bits: &[u8], max_pixels: u64) -> Result<Raster, String> {
        // Two bytes fill at most 255 pixels; more would be skipped ones only.
        let max_pixels = max_pixels.min(bits.len() as u64 * 256);
        let mut raster = Raster::new(self.width, self.height, self.color(0), max_pixels)?;
        let is_half = self.compression == RLE4;
        let mut bytes = Bytes::new(bits);
        let (mut x, mut y) = (0_usize, 0_u32);
        while let (Some(count), Some(value)) = (bytes.u8(), bytes.u8()) {
            if y >= self.height {
                break;
            }
            let row = raster.row_mut(self.row(y));
            let mut put = |x: usize, index: u8| {
                if let Some(pixel) = row.get_mut(x) {
                    *pixel = self.color(usize::from(index));
                }
            };
            match (count, value) {
                (0, 0) => (x, y) = (0, y + 1),
                (0, 1) => break,
                (0, 2) => {
                    let (Some(right), Some(down)) = (bytes.u8(), bytes.u8()) else {
                        break;
                    };
                    x = x.saturating_add(usize::from(right));
                    y = y.saturating_add(u32::from(down));
                }
                (0, count) => {
                    let count = usize::from(count);
                    let length = if is_half { count.div_ceil(2) } else { count };
                    // Literal pixels are padded to 16 bits.
                    let Some(literal) = bytes.take(length.next_multiple_of(2)) else {
                        break;
                    };
                    for i in 0..count {
                        let index = match is_half {
                            true => nibble(literal.get(i / 2).copied().unwrap_or(0), i),
                            false => literal.get(i).copied().unwrap_or(0),
                        };
                        put(x + i, index);
                    }
                    x += count;
                }
                (count, value) => {
                    let count = usize::from(count);
                    for i in 0..count {
                        put(x + i, if is_half { nibble(value, i) } else { value });
                    }
                    x += count;
                }
            }
        }
        Ok(raster)
    }
}

/// The left half of a byte for even positions, else the right one.
fn nibble(byte: u8, position: usize) -> u8 {
    match position % 2 {
        0 => byte >> 4,
        _ => byte & 15,
    }
}

/// Position of a colour channel in a pixel.
#[derive(Clone, Copy)]
struct Channel {
    shift: u32,
    max: u32,
}

impl Channel {
    fn new(mask: u32) -> Self {
        let shift = if mask == 0 { 0 } else { mask.trailing_zeros() };
        Self {
            shift,
            max: mask >> shift,
        }
    }

    fn value(self, pixel: u32) -> u8 {
        if self.max == 0 {
            return 0;
        }
        let value = u64::from(pixel >> self.shift & self.max);
        (value * 255 / u64::from(self.max)) as u8
    }
}
