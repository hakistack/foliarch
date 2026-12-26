//! Windows metafiles with 16 bits per coordinate. The records follow
//! `WmfReader` in LibreOffice's `emfio/source/reader/wmfreader.cxx`.

use foliarch_core::word::Rgb;

use super::emf::{self, Kind};
use super::gdi::{Blit, Brush, Gdi, MM_ANISOTROPIC, Object, Pen, TextOut};
use super::geometry::{Point, Rect, curves, polygon, polyline};
use super::image::Bitmap;
use super::scene::{Combine, Scene};
use super::text::Font;
use crate::bytes::Bytes;
use crate::dib::{Alpha, Source};
use crate::raster::Raster;

/// Signature of the header that gives the position on a page.
const PLACEABLE: &[u8] = &[0xD7, 0xCD, 0xC6, 0x9A];
const PLACEABLE_SIZE: usize = 22;
const HEADER_SIZE: usize = 18;

/// Text options.
const ETO_PDY: u32 = 0x2000;

pub fn is_wmf(data: &[u8]) -> bool {
    let data = match data.starts_with(PLACEABLE) {
        true => data.get(PLACEABLE_SIZE..).unwrap_or_default(),
        false => data,
    };
    // In memory or on disk, with a header of 9 words.
    matches!(data, [1 | 2, 0, 9, 0, _, 1 | 3, ..])
}

/// The records of a file, each with its function and content.
struct Records<'a> {
    rest: &'a [u8],
    is_complete: bool,
}

impl<'a> Records<'a> {
    fn new(data: &'a [u8]) -> Self {
        let start = match data.starts_with(PLACEABLE) {
            true => PLACEABLE_SIZE + HEADER_SIZE,
            false => HEADER_SIZE,
        };
        Self {
            rest: data.get(start..).unwrap_or_default(),
            is_complete: false,
        }
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = (u16, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let mut bytes = Bytes::new(self.rest);
        let size = bytes.size()?.checked_mul(2)?;
        let function = bytes.u16()?;
        if function == 0 {
            self.is_complete = true;
            return None;
        }
        let (record, rest) = self.rest.split_at_checked(size)?;
        self.rest = rest;
        Some((function, record.get(6..)?))
    }
}

/// Draws a file and returns its width and height.
pub fn read(data: &[u8], kind: Kind, depth: usize, scene: &mut Scene) -> Result<Point, String> {
    // A file can carry an enhanced metafile with the same drawing.
    if let Some(enhanced) = enhanced(data) {
        let (size, items) = scene.apart(|scene| emf::read(&enhanced, kind, depth, scene));
        if size.is_ok() && !items.is_empty() {
            for item in items {
                scene.add(&Default::default(), item);
            }
            return size;
        }
    }
    let (bounds, unit) = placement(data).ok_or("it has no size")?;
    let mut gdi = Gdi::new();
    let size = [bounds.width() * unit, bounds.height() * unit];
    gdi.set_mode(MM_ANISOTROPIC);
    gdi.set_window_origin([bounds.left, bounds.top]);
    gdi.set_window_size([bounds.width(), bounds.height()]);
    gdi.set_device_size(size);
    let mut records = Records::new(data);
    for (function, record) in &mut records {
        if scene.is_full() {
            break;
        }
        if !matches!(function, 0x0922 | 0x0940 | 0x0B23 | 0x0B41 | 0x0F43) {
            gdi.flush(scene);
        }
        let mut bytes = Bytes::new(record);
        if play(function, &mut bytes, &mut gdi, scene).is_none() {
            scene.malformed("a damaged record of a metafile was left out");
        }
    }
    gdi.flush(scene);
    if !records.is_complete && !scene.is_full() {
        scene.malformed("a metafile is damaged or cut off; the rest was left out");
    }
    Ok(size)
}

/// The bounds in logical units and the size of such a unit in hundredths of a
/// millimetre, like `WmfReader::ReadHeader`.
fn placement(data: &[u8]) -> Option<(Rect, f64)> {
    /// Width in pixels of a drawing that says nothing about its size.
    const DEFAULT_SIZE: f64 = 1024.0;
    let mut bytes = Bytes::new(data);
    let is_placeable = data.starts_with(PLACEABLE);
    let mut header = None;
    let mut units_per_inch = 96.0;
    if is_placeable {
        bytes.skip(6)?;
        let ([left, top], [right, bottom]) = (point(&mut bytes)?, point(&mut bytes)?);
        header = Some(Rect::new(left, top, right, bottom));
        units_per_inch = f64::from(bytes.u16()?);
    }
    let extent = Extent::of(data);
    let bounds = match (extent.window, extent.viewport, extent.content) {
        (Some(size), ..) => {
            let [width, height] = size.map(f64::abs);
            // Some programs write a resolution that is far too high.
            if is_placeable && units_per_inch > width && units_per_inch > height {
                units_per_inch = width.max(height);
            }
            Some(from_size(extent.window_origin, size))
        }
        (None, Some(size), _) => Some(from_size(extent.viewport_origin, size)),
        (None, None, content) => content,
    };
    let is_valid = |rect: &Rect| rect.width() > 0.0 && rect.height() > 0.0;
    let bounds = bounds
        .filter(is_valid)
        .or(header.filter(is_valid))
        .unwrap_or(Rect::new(0.0, 0.0, DEFAULT_SIZE, DEFAULT_SIZE));
    if !is_placeable {
        units_per_inch *= (bounds.width() / DEFAULT_SIZE).max(1.0);
    }
    Some((bounds, 2540.0 / units_per_inch.max(1.0)))
}

fn from_size([x, y]: Point, [width, height]: Point) -> Rect {
    Rect::sized([x, y, width, height])
}

/// What the records say about the size, like `WmfReader::GetPlaceableBound`.
#[derive(Default)]
struct Extent {
    window_origin: Point,
    window: Option<Point>,
    viewport_origin: Point,
    viewport: Option<Point>,
    content: Option<Rect>,
}

impl Extent {
    fn of(data: &[u8]) -> Self {
        let mut out = Self::default();
        for (function, record) in Records::new(data) {
            out.record(function, &mut Bytes::new(record));
        }
        out
    }

    fn record(&mut self, function: u16, bytes: &mut Bytes) -> Option<()> {
        let mut found = Vec::new();
        match function {
            0x020B => self.window_origin = swapped(bytes)?,
            0x020C => self.window = Some(swapped(bytes)?),
            0x020D => self.viewport_origin = swapped(bytes)?,
            0x020E => self.viewport = Some(swapped(bytes)?),
            0x0213 | 0x0214 => found.push(swapped(bytes)?),
            0x0415 | 0x0416 | 0x0418 | 0x041B => found.extend(rect(bytes)?.corners()),
            0x061C => {
                bytes.skip(4)?;
                found.extend(rect(bytes)?.corners());
            }
            0x0817 | 0x081A | 0x0830 => {
                bytes.skip(8)?;
                found.extend(rect(bytes)?.corners());
            }
            0x0324 | 0x0325 => {
                let count = usize::from(bytes.u16()?);
                found = bytes.list(count, 4, point)?;
            }
            0x0538 => found = polygons(bytes)?.concat(),
            0x041F => {
                bytes.skip(4)?;
                found.push(swapped(bytes)?);
            }
            0x0521 => {
                let length = usize::from(bytes.u16()?);
                bytes.skip(length.next_multiple_of(2))?;
                found.push(swapped(bytes)?);
            }
            0x0A32 => found.push(swapped(bytes)?),
            0x0922 | 0x0940 | 0x0B23 | 0x0B41 | 0x0F43 | 0x061D => {
                let blit = destination(function, bytes)?;
                found.extend(Rect::sized(blit.to).corners());
            }
            _ => {}
        }
        let bounds = self.content.iter().flat_map(Rect::corners);
        self.content = Rect::around(found.into_iter().chain(bounds));
        Some(())
    }
}

/// Joins the parts of an enhanced metafile that are stored in comments.
fn enhanced(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for (function, record) in Records::new(data) {
        let mut bytes = Bytes::new(record);
        if function == 0x0626 && bytes.u16() == Some(15) {
            bytes.u16()?;
            if bytes.take(4) != Some(b"WMFC") {
                continue;
            }
            // Type, version, checksum, flags and number of parts.
            bytes.skip(4 + 4 + 2 + 4 + 4)?;
            let size = bytes.size()?;
            let remaining = bytes.size()?;
            bytes.skip(4)?;
            out.extend_from_slice(bytes.take(size)?);
            if remaining == 0 {
                return emf::is_emf(&out).then_some(out);
            }
        }
    }
    None
}

/// Plays one record. Returns `None` if it is cut off.
fn play(function: u16, bytes: &mut Bytes, gdi: &mut Gdi, scene: &mut Scene) -> Option<()> {
    match function {
        // Coordinates. The size of the viewport depends on the place of the
        // drawing, so LibreOffice ignores the one in the file.
        0x0103 => gdi.set_mode(u32::from(bytes.u16()?)),
        0x020B => gdi.set_window_origin(swapped(bytes)?),
        0x020C => gdi.set_window_size(swapped(bytes)?),
        0x020D | 0x020E => {}
        0x020F | 0x0211 => {
            let [x, y] = swapped(bytes)?;
            let map = gdi.mapping();
            let origin = match function {
                0x020F => &mut map.window_origin,
                _ => &mut map.device_origin,
            };
            origin[0] += x;
            origin[1] += y;
        }
        0x0410 | 0x0412 => {
            let ([y, y_divisor], [x, x_divisor]) = (swapped(bytes)?, swapped(bytes)?);
            let factor = [x / x_divisor, y / y_divisor];
            let map = gdi.mapping();
            match function {
                0x0410 => Gdi::scale_size(&mut map.window_size, factor),
                _ => Gdi::scale_size(&mut map.device_size, factor),
            }
        }

        // State.
        0x001E => gdi.save(),
        0x0127 => gdi.restore(i32::from(bytes.i16()?)),
        0x0102 => gdi.set_opaque(bytes.u16()? != 1),
        0x0104 => gdi.set_raster_operation(u32::from(bytes.u16()?)),
        0x0106 => gdi.set_winding(bytes.u16()? == 2),
        0x012E => gdi.set_align(u32::from(bytes.u16()?)),
        0x0201 => {
            let color = gdi.color(bytes.u32()?);
            gdi.set_background(color);
        }
        0x0209 => {
            let color = gdi.color(bytes.u32()?);
            gdi.set_text_color(color);
        }
        0x0108 | 0x020A => {
            let is_set = bytes.rest().iter().take(4).any(|byte| *byte != 0);
            if is_set && bytes.u16()? != 0 {
                scene.approximated("extra space between the characters of a metafile is ignored");
            }
        }

        // Outlines.
        0x0214 => gdi.move_to(swapped(bytes)?),
        0x0213 => {
            let to = swapped(bytes)?;
            gdi.continue_to(&polyline(&[gdi.position(), to]), to, scene);
        }
        0x0324 | 0x0325 => {
            let count = usize::from(bytes.u16()?);
            let points = bytes.list(count, 4, point)?;
            match function {
                0x0324 => gdi.draw(&polygon(&points), true, scene),
                _ => gdi.draw(&polyline(&points), false, scene),
            }
        }
        0x0538 => {
            let polygons = polygons(bytes)?;
            let path: Vec<_> = polygons.iter().flat_map(|points| polygon(points)).collect();
            gdi.draw(&path, true, scene);
        }
        0x041B => gdi.draw(&rect(bytes)?.path(), true, scene),
        0x0418 => gdi.draw(&rect(bytes)?.ellipse(), true, scene),
        0x061C => {
            let size = swapped(bytes)?;
            let path = rect(bytes)?.rounded(size[0] / 2.0, size[1] / 2.0);
            gdi.draw(&path, true, scene);
        }
        0x0817 | 0x081A | 0x0830 => {
            let (end, start) = (swapped(bytes)?, swapped(bytes)?);
            let rect = rect(bytes)?;
            let [start, sweep] = rect.angles(start, end, false);
            let arc = rect.arc(start, sweep);
            match function {
                0x0817 => gdi.draw(&curves(&arc), false, scene),
                _ => gdi.draw(&emf::sector(&arc, &rect, function == 0x081A), true, scene),
            }
        }
        0x041F => {
            let color = gdi.color(bytes.u32()?);
            gdi.pixel(swapped(bytes)?, color, scene);
        }

        // Clips.
        0x0415 => gdi.clip_rect(rect(bytes)?, Combine::Exclude, scene),
        0x0416 => gdi.clip_rect(rect(bytes)?, Combine::Intersect, scene),
        0x0220 => gdi.move_clip(swapped(bytes)?, scene),
        0x012C => {
            if bytes.u16()? == 0 {
                gdi.reset_clip();
            }
        }

        // Objects.
        0x012D | 0x0234 => gdi.select(usize::from(bytes.u16()?)),
        0x01F0 => gdi.delete(usize::from(bytes.u16()?)),
        0x02FA => {
            let style = u32::from(bytes.u16()?);
            let width = f64::from(bytes.u16()?);
            bytes.u16()?;
            let pen = Pen {
                color: gdi.color(bytes.u32()?),
                width,
                style,
                hatch: None,
                dashes: Vec::new(),
            };
            gdi.create(None, Object::Pen(pen));
        }
        0x02FC => {
            let style = u32::from(bytes.u16()?);
            let color = gdi.color(bytes.u32()?);
            let hatch = u32::from(bytes.u16().unwrap_or(0));
            let brush = emf::brush(style, color, hatch, gdi.two_colors());
            gdi.create(None, Object::Brush(brush));
        }
        0x02FB => {
            // A damaged font still has a number.
            let font = font(bytes).map_or(Object::Other, Object::Font);
            gdi.create(None, font);
        }
        0x00F7 => {
            bytes.u16()?;
            let count = usize::from(bytes.u16()?);
            let count = count.min(bytes.rest().len() / 4);
            let colors = bytes.list(count, 4, |bytes| {
                let [r, g, b, _] = bytes.u32()?.to_le_bytes();
                Some([r, g, b])
            })?;
            gdi.create(None, Object::Palette(colors.into()));
        }
        0x0142 | 0x01F9 => {
            let brush = pattern(function, bytes, gdi, scene);
            gdi.create(None, brush.map_or(Object::Other, Object::Brush));
        }
        0x00F8 => gdi.create(None, Object::Brush(Brush::Solid(Rgb(255, 255, 255)))),
        0x02FD | 0x06FE | 0x06FF => gdi.create(None, Object::Other),

        // Text.
        0x0521 => {
            let length = usize::from(bytes.u16()?);
            let stored = length.next_multiple_of(2);
            let text = bytes.take(stored.min(bytes.rest().len()))?;
            let text = text.get(..length).unwrap_or(text);
            let at = swapped(bytes).unwrap_or_default();
            let text = gdi.font().decode(text);
            let out = TextOut {
                at,
                text: text.into_iter().map(|(c, _)| (c, None)).collect(),
                options: 0,
                rect: Rect::default(),
                is_advanced: false,
                mirror: [false; 2],
            };
            gdi.text(out, scene);
        }
        0x0A32 => text(bytes, gdi, scene)?,

        // Bitmaps.
        0x061D | 0x0922 | 0x0940 | 0x0B23 | 0x0B41 | 0x0F43 | 0x0D33 => {
            let mut blit = destination(function, bytes)?;
            if function != 0x061D && !bytes.rest().is_empty() {
                blit.bitmap = match function {
                    0x0922 | 0x0B23 => {
                        let (raster, has_two_colors) = device_bitmap(bytes, 10, scene)?;
                        let mut raster = raster;
                        if has_two_colors {
                            super::image::recolor(&mut raster, gdi.two_colors());
                        }
                        Some(Bitmap::Raster(raster))
                    }
                    _ => {
                        let mut start = Bytes::new(bytes.whole());
                        let usage = match function {
                            0x0F43 => start.skip(4).and_then(|()| start.u16()),
                            0x0D33 => start.u16(),
                            _ => None,
                        };
                        packed_bitmap(bytes, usage, gdi, scene)
                    }
                };
                if blit.bitmap.is_none() {
                    return Some(());
                }
            }
            gdi.blit(blit, scene);
        }

        // Comments, printing, and settings without effect.
        0x0626 | 0x0105 | 0x0107 | 0x0149 | 0x0231 | 0x0035 | 0x014C | 0x014D | 0x0050 | 0x004F
        | 0x0052 | 0x005E => {}
        0x0436 | 0x0037 | 0x0139 => scene.approximated("changes to a palette are ignored"),
        0x0419 | 0x0548 => scene.dropped("filling up to a border was left out"),
        0x0228 | 0x0429 | 0x012A | 0x012B => {
            scene.dropped("the painting of a region was left out");
        }
        _ => scene.unknown("WMF", function.into()),
    }
    Some(())
}

fn text(bytes: &mut Bytes, gdi: &mut Gdi, scene: &mut Scene) -> Option<()> {
    let at = swapped(bytes)?;
    let length = usize::from(bytes.u16()?);
    let options = u32::from(bytes.u16()?);
    let rect = match options & (super::gdi::ETO_OPAQUE | super::gdi::ETO_CLIPPED) {
        0 => Rect::default(),
        _ => {
            let ([left, top], [right, bottom]) = (point(bytes)?, point(bytes)?);
            Rect::new(left, top, right, bottom)
        }
    };
    let stored = length.next_multiple_of(2).min(bytes.rest().len());
    let text = bytes.take(stored)?;
    let text = text.get(..length).unwrap_or(text);
    let has_rises = options & ETO_PDY != 0;
    let mut out: Vec<(char, Option<Point>)> = Vec::new();
    for (c, size) in gdi.font().decode(text) {
        let step = (0..size).try_fold([0.0; 2], |[x, y], _| {
            let dx = f64::from(bytes.i16()?);
            let dy = if has_rises {
                f64::from(bytes.i16()?)
            } else {
                0.0
            };
            Some([x + dx, y + dy])
        });
        out.push((c, step));
    }
    if out.iter().any(|(_, step)| step.is_none()) {
        for (_, step) in &mut out {
            *step = None;
        }
    }
    let out = TextOut {
        at,
        text: out,
        options,
        rect,
        is_advanced: false,
        mirror: [false; 2],
    };
    gdi.text(out, scene);
    Some(())
}

/// Reads the raster operation and the rectangles of a bitmap record.
fn destination(function: u16, bytes: &mut Bytes) -> Option<Blit> {
    // Records without a bitmap have two unused bytes instead.
    let is_empty = bytes.whole().len() == usize::from(function >> 8) * 2;
    let operation = bytes.u32()?;
    if function == 0x061D {
        let [width, height] = swapped(bytes)?;
        let [x, y] = swapped(bytes)?;
        return Some(Blit {
            to: [x, y, width, height],
            from: None,
            bitmap: None,
            operation,
        });
    }
    if matches!(function, 0x0F43 | 0x0D33) {
        bytes.u16()?;
    }
    if function == 0x0D33 {
        // `SetDIBitsToDevice` copies without a raster operation.
        let mut bytes_again = Bytes::new(bytes.whole());
        bytes_again.skip(6)?;
        let [x_from, y_from] = swapped(&mut bytes_again)?;
        let [width, height] = swapped(&mut bytes_again)?;
        let [x, y] = swapped(&mut bytes_again)?;
        *bytes = bytes_again;
        return Some(Blit {
            to: [x, y, width, height],
            from: Some([x_from, y_from, width, height]),
            bitmap: None,
            operation: 0x00CC_0020,
        });
    }
    let source_size = match function {
        0x0B23 | 0x0B41 | 0x0F43 => Some(swapped(bytes)?),
        _ => None,
    };
    let [x_from, y_from] = swapped(bytes)?;
    if is_empty {
        bytes.u16()?;
    }
    let [width, height] = swapped(bytes)?;
    let [x, y] = swapped(bytes)?;
    let [from_width, from_height] = source_size.unwrap_or([width, height]);
    if is_empty {
        *bytes = Bytes::new(&[]);
    }
    Some(Blit {
        to: [x, y, width, height],
        from: Some([x_from, y_from, from_width, from_height]),
        bitmap: None,
        operation,
    })
}

/// Reads a bitmap whose pixels follow its colours.
fn packed_bitmap(
    bytes: &Bytes,
    usage: Option<u16>,
    gdi: &Gdi,
    scene: &mut Scene,
) -> Option<Bitmap> {
    let source = Source {
        header: bytes.rest(),
        bits: None,
        palette: (usage == Some(1)).then(|| gdi.palette()),
        alpha: Alpha::Declared,
    };
    Bitmap::read(&source, scene)
}

/// Reads a bitmap in the format of an old display, and whether it has only
/// two colours. `size` is that of its header.
fn device_bitmap(bytes: &mut Bytes, size: usize, scene: &mut Scene) -> Option<(Raster, bool)> {
    let mut header = Bytes::new(bytes.take(size)?);
    header.u16()?;
    let (width, height) = (header.i16()?, header.i16()?);
    let stride = usize::from(header.u16()?);
    let (planes, depth) = (header.u8()?, header.u8()?);
    let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    let row_size = (width as usize * usize::from(depth)).div_ceil(8);
    if planes != 1 || !matches!(depth, 1 | 24 | 32) || stride < row_size {
        scene.dropped("a bitmap for an old display was left out");
        return None;
    }
    let bits = bytes.take(stride.checked_mul(height as usize)?)?;
    let raster = Raster::new(width, height, [0, 0, 0, 255], scene.pixels);
    let mut raster = match raster {
        Ok(raster) => raster,
        Err(error) => {
            scene.dropped(format!("a bitmap was left out: {error}"));
            return None;
        }
    };
    scene.spend(&raster);
    for (y, row) in (0..height).zip(bits.chunks(stride.max(1))) {
        for (x, pixel) in raster.row_mut(y).iter_mut().enumerate() {
            let size = usize::from(depth / 8);
            *pixel = match (depth, row.get(x * size..)) {
                (1, _) => {
                    let byte = row.get(x / 8).copied().unwrap_or(0);
                    let value = if byte >> (7 - x % 8) & 1 == 1 { 255 } else { 0 };
                    [value, value, value, 255]
                }
                (_, Some([b, g, r, ..])) => [*r, *g, *b, 255],
                _ => continue,
            };
        }
    }
    Some((raster, depth == 1))
}

/// Reads the brush of `META_DIBCREATEPATTERNBRUSH` or
/// `META_CREATEPATTERNBRUSH`.
fn pattern(function: u16, bytes: &mut Bytes, gdi: &Gdi, scene: &mut Scene) -> Option<Brush> {
    const BS_PATTERN: u16 = 3;
    let mut is_device = function == 0x01F9;
    let mut header_size = 32;
    let mut usage = None;
    if !is_device {
        let style = bytes.u16()?;
        usage = bytes.u16();
        // Such a brush can have either kind of bitmap.
        let mut start = *bytes;
        is_device = style == BS_PATTERN && !matches!(start.u32()?, 12 | 40 | 52 | 56 | 108 | 124);
        header_size = 10;
    }
    if is_device {
        let (raster, has_two_colors) = device_bitmap(bytes, header_size, scene)?;
        return Some(Brush::Pattern(raster.into(), has_two_colors));
    }
    match packed_bitmap(bytes, usage, gdi, scene)? {
        Bitmap::Raster(raster) => Some(Brush::Pattern(raster.into(), false)),
        Bitmap::File(..) => None,
    }
}

fn font(bytes: &mut Bytes) -> Option<Font> {
    let (height, width) = (bytes.i16()?, bytes.i16()?);
    let angle = bytes.i16()?;
    bytes.i16()?;
    let weight = bytes.i16()?;
    let [italic, underline, strike, charset] = bytes.u32()?.to_le_bytes();
    bytes.u32()?;
    let name = bytes.rest().iter().copied();
    let name: Vec<u8> = name.take(32).take_while(|byte| *byte != 0).collect();
    let font = Font {
        height: emf::default_height(i32::from(height)),
        width: f64::from(width),
        angle: f64::from(angle) / 10.0,
        bold: weight > 500,
        italic: italic != 0,
        underline: underline != 0,
        strike: strike != 0,
        // The name of a symbol font is ordinary text.
        charset: if charset == 2 { 0 } else { charset },
        family: String::new(),
    };
    let family = font.decode(&name).into_iter().map(|(c, _)| c).collect();
    Some(Font {
        family,
        charset,
        ..font
    })
}

fn point(bytes: &mut Bytes) -> Option<Point> {
    Some([f64::from(bytes.i16()?), f64::from(bytes.i16()?)])
}

/// A point or size whose vertical part comes first.
fn swapped(bytes: &mut Bytes) -> Option<Point> {
    let [y, x] = point(bytes)?;
    Some([x, y])
}

/// A rectangle whose edges come in the order bottom, right, top and left. The
/// first two do not belong to it.
fn rect(bytes: &mut Bytes) -> Option<Rect> {
    let ([right, bottom], [left, top]) = (swapped(bytes)?, swapped(bytes)?);
    Some(Rect::new(left, top, right - 1.0, bottom - 1.0))
}

fn polygons(bytes: &mut Bytes) -> Option<Vec<Vec<Point>>> {
    let count = usize::from(bytes.u16()?);
    let counts = bytes.list(count, 2, Bytes::u16)?;
    counts
        .into_iter()
        .map(|count| bytes.list(usize::from(count), 4, point))
        .collect()
}
