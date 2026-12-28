//! Enhanced metafiles. The records follow `EmfReader` in LibreOffice's
//! `emfio/source/reader/emfreader.cxx`.

use foliarch_core::drawing::{Gradient, GradientShape, GradientStop, Paint, PathCommand};
use foliarch_core::word::Rgb;

use super::emfplus::Player;
use super::gdi::{Blit, Brush, Gdi, Object, Pen, TextOut};
use super::geometry::{Matrix, Point, Rect, curves, polygon, polyline};
use super::image::Bitmap;
use super::pen::MAX_DASHES;
use super::scene::{Combine, Scene};
use super::text::Font;
use crate::bytes::{Bytes, part};
use crate::dib::{Alpha, Source};

const HEADER: u32 = 1;
const END: u32 = 14;
const COMMENT: u32 = 70;
/// Signature of the header.
const SIGNATURE: &[u8] = b" EMF";
/// Identifiers of comments.
const EMF_PLUS: &[u8] = b"EMF+";
const PUBLIC: &[u8] = b"GDIC";
const MULTI_FORMATS: u32 = 0x4000_0004;
/// Set in the numbers of objects that Windows provides.
const STOCK: u32 = 0x8000_0000;

const ETO_GLYPH_INDEX: u32 = 0x0010;
const ETO_SMALL_CHARS: u32 = 0x0200;
const ETO_PDY: u32 = 0x2000;

/// Raster operation that copies the source.
const COPY: u32 = 0x00CC_0020;

/// Which records of a file that has both kinds are drawn.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// EMF+ where present, as LibreOffice does.
    Plus,
    Plain,
}

pub fn is_emf(data: &[u8]) -> bool {
    data.starts_with(&HEADER.to_le_bytes()) && part(data, 40, 4) == SIGNATURE
}

/// Whether a file can be drawn from its EMF records as well as from its EMF+
/// records.
pub fn is_dual(data: &[u8]) -> bool {
    let mut records = Records::new(data);
    let header = records.find_map(|(kind, record)| {
        let comment = plus_comment(kind, record)?;
        let mut bytes = Bytes::new(comment);
        (bytes.u16()? == 0x4001).then(|| bytes.u16())?
    });
    header.is_some_and(|flags| flags & 1 != 0)
}

/// The position and size of a drawing in pixels, like `EMFPImage::Read` in
/// LibreOffice's `emfpimage.cxx`.
pub fn frame_in_pixels(data: &[u8]) -> Option<Rect> {
    if !is_emf(data) {
        return None;
    }
    let mut bytes = Bytes::new(data);
    bytes.skip(24)?;
    let frame = rect(&mut bytes)?;
    bytes.skip(32)?;
    let (pixels, millimetres) = (point(&mut bytes)?, point(&mut bytes)?);
    let [x, y] = [0, 1].map(|axis| pixels[axis] / millimetres[axis] / 100.0);
    let out = Rect::new(
        frame.left * x,
        frame.top * y,
        frame.right * x,
        frame.bottom * y,
    );
    (out.width() > 0.0 && out.height() > 0.0 && out.right.is_finite() && out.bottom.is_finite())
        .then_some(out)
}

fn plus_comment(kind: u32, record: &[u8]) -> Option<&[u8]> {
    let mut bytes = Bytes::new(record);
    bytes.skip(8)?;
    let length = bytes.size()?;
    let comment = part(bytes.rest(), 0, length);
    match kind {
        COMMENT => comment.strip_prefix(EMF_PLUS),
        _ => None,
    }
}

/// The records after the header, each with its type and all of its bytes.
struct Records<'a> {
    rest: &'a [u8],
    is_complete: bool,
}

impl<'a> Records<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            rest: data,
            is_complete: false,
        }
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = (u32, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let mut bytes = Bytes::new(self.rest);
        let (kind, size) = (bytes.u32()?, bytes.size()?);
        if kind == END {
            self.is_complete = true;
            return None;
        }
        if size < 8 {
            return None;
        }
        let (record, rest) = self.rest.split_at_checked(size)?;
        self.rest = rest;
        Some((kind, record))
    }
}

/// Draws a file and returns its width and height.
pub fn read(data: &[u8], kind: Kind, depth: usize, scene: &mut Scene) -> Result<Point, String> {
    let mut reader = Reader {
        gdi: Gdi::new(),
        plus: None,
        has_device_context: false,
        is_dual: is_dual(data),
        kind,
        depth,
    };
    let size = reader.header(data).ok_or("its header is damaged")?;
    let mut records = Records::new(data);
    for (kind, record) in &mut records {
        if scene.is_full() {
            break;
        }
        reader.record(kind, record, scene);
    }
    reader.gdi.flush(scene);
    if !records.is_complete && !scene.is_full() {
        scene.malformed("a metafile is damaged or cut off; the rest was left out");
    }
    Ok(size)
}

struct Reader {
    gdi: Gdi,
    plus: Option<Player>,
    /// Whether EMF+ records left drawing to the EMF records that follow.
    has_device_context: bool,
    is_dual: bool,
    kind: Kind,
    /// Number of metafiles around this one.
    depth: usize,
}

impl Reader {
    /// Reads the header and returns the size of the drawing in hundredths of a
    /// millimetre.
    fn header(&mut self, data: &[u8]) -> Option<Point> {
        let mut bytes = Bytes::new(data);
        bytes.skip(8)?;
        let bounds = rect(&mut bytes)?;
        let frame = rect(&mut bytes)?;
        bytes.skip(4 + 4 + 4 + 4 + 4 + 4 + 4 + 4)?;
        let pixels = point(&mut bytes)?;
        let millimetres = point(&mut bytes)?;
        for axis in 0..2 {
            let size = millimetres[axis] * 100.0 / pixels[axis];
            // 96 pixels per inch.
            let is_valid = size.is_finite() && size > 0.0;
            self.gdi.pixel[axis] = if is_valid { size } else { 2540.0 / 96.0 };
        }
        let is_empty = |rect: &Rect| rect.width() <= 0.0 || rect.height() <= 0.0;
        let [x, y] = self.gdi.pixel;
        let frame = match is_empty(&frame) {
            true => Rect {
                left: bounds.left * x,
                top: bounds.top * y,
                right: bounds.right * x,
                bottom: bounds.bottom * y,
            },
            false => frame,
        };
        self.gdi.origin = [frame.left, frame.top];
        (!is_empty(&frame)).then(|| [frame.width(), frame.height()])
    }

    fn record(&mut self, kind: u32, record: &[u8], scene: &mut Scene) {
        if self.kind == Kind::Plus
            && let Some(comment) = plus_comment(kind, record)
        {
            self.gdi.flush(scene);
            let depth = self.depth;
            let player = self
                .plus
                .get_or_insert_with(|| Player::new(self.gdi.pixel, self.gdi.origin, depth));
            self.has_device_context = player.play(comment, scene);
            return;
        }
        // LibreOffice's `EmfReader::ReadEnhWMF` ignores EMF records once there
        // are EMF+ records, except those that `GetDC` announces.
        if self.kind == Kind::Plus
            && (self.plus.is_some() || self.is_dual)
            && !self.has_device_context
        {
            return;
        }
        if !matches!(kind, 76..=81 | 114 | 116) {
            self.gdi.flush(scene);
        }
        let mut bytes = Bytes::new(record);
        bytes.skip(8);
        if self.play(kind, &mut bytes, scene).is_none() {
            scene.malformed("a damaged record of a metafile was left out");
        }
    }

    /// Plays one record, whose content follows. Returns `None` if it is cut
    /// off.
    fn play(&mut self, kind: u32, bytes: &mut Bytes, scene: &mut Scene) -> Option<()> {
        let gdi = &mut self.gdi;
        match kind {
            HEADER => {}
            // Outlines, with 32 and with 16 bits per coordinate.
            2 | 85 => {
                let path = curves(&points(bytes, kind == 85)?);
                gdi.draw(&path, false, scene);
            }
            3 | 86 => {
                let path = polygon(&points(bytes, kind == 86)?);
                gdi.draw(&path, true, scene);
            }
            4 | 87 => {
                let path = polyline(&points(bytes, kind == 87)?);
                gdi.draw(&path, false, scene);
            }
            5 | 6 | 88 | 89 => {
                let mut all = vec![gdi.position()];
                all.extend(points(bytes, kind >= 88)?);
                let is_curve = matches!(kind, 5 | 88);
                let path = if is_curve {
                    curves(&all)
                } else {
                    polyline(&all)
                };
                let end = all.last().copied()?;
                gdi.continue_to(&path, end, scene);
            }
            7 | 8 | 90 | 91 => {
                let is_polygon = matches!(kind, 8 | 91);
                let mut path = Vec::new();
                for points in many_points(bytes, kind >= 90)? {
                    path.extend(match is_polygon {
                        true => polygon(&points),
                        false => polyline(&points),
                    });
                }
                gdi.draw(&path, is_polygon, scene);
            }
            56 | 92 => self.poly_draw(bytes, kind == 92, scene)?,
            54 => {
                let to = point(bytes)?;
                let path = polyline(&[gdi.position(), to]);
                gdi.continue_to(&path, to, scene);
            }
            27 => gdi.move_to(point(bytes)?),
            41 => {
                let [center, radius] = [point(bytes)?, [f64::from(bytes.u32()?); 2]];
                let (start, sweep) = (f64::from(bytes.f32()?), f64::from(bytes.f32()?));
                let circle = Rect::new(
                    center[0] - radius[0],
                    center[1] - radius[0],
                    center[0] + radius[0],
                    center[1] + radius[0],
                );
                // Angles count counterclockwise.
                let arc = circle.arc(-start.to_radians(), -sweep.to_radians());
                self.arc_to(&arc, scene)?;
            }
            42 => gdi.draw(&rect(bytes)?.ellipse(), true, scene),
            43 => gdi.draw(&rect(bytes)?.path(), true, scene),
            44 => {
                let rect = inner_rect(bytes)?;
                let size = point(bytes)?;
                let path = rect.rounded(size[0] / 2.0, size[1] / 2.0);
                gdi.draw(&path, true, scene);
            }
            45..=47 | 55 => {
                let rect = inner_rect(bytes)?;
                let (start, end) = (point(bytes)?, point(bytes)?);
                let [start, sweep] = rect.angles(start, end, gdi.is_clockwise());
                let arc = rect.arc(start, sweep);
                match kind {
                    45 => gdi.draw(&curves(&arc), false, scene),
                    55 => self.arc_to(&arc, scene)?,
                    _ => gdi.draw(&sector(&arc, &rect, kind == 47), true, scene),
                }
            }
            15 => {
                let at = point(bytes)?;
                let color = gdi.color(bytes.u32()?);
                gdi.pixel(at, color, scene);
            }

            // Coordinates.
            9 => gdi.set_window_size(point(bytes)?),
            10 => gdi.set_window_origin(point(bytes)?),
            11 => gdi.set_device_size(point(bytes)?),
            12 => gdi.mapping().device_origin = point(bytes)?,
            17 => gdi.set_mode(bytes.u32()?),
            31 | 32 => {
                let [x, x_divisor] = point(bytes)?;
                let [y, y_divisor] = point(bytes)?;
                let factor = [x / x_divisor, y / y_divisor];
                let map = gdi.mapping();
                match kind {
                    31 => Gdi::scale_size(&mut map.device_size, factor),
                    _ => Gdi::scale_size(&mut map.window_size, factor),
                }
            }
            35 => gdi.set_world(matrix(bytes)?),
            36 => {
                let matrix = matrix(bytes)?;
                gdi.modify_world(matrix, bytes.u32()?);
            }

            // State.
            18 => gdi.set_opaque(bytes.u32()? != 1),
            19 => gdi.set_winding(bytes.u32()? == 2),
            20 => gdi.set_raster_operation(bytes.u32()?),
            22 => gdi.set_align(bytes.u32()?),
            24 => {
                let color = gdi.color(bytes.u32()?);
                gdi.set_text_color(color);
            }
            25 => {
                let color = gdi.color(bytes.u32()?);
                gdi.set_background(color);
            }
            33 => gdi.save(),
            34 => {
                let index = bytes.i32()?;
                // LibreOffice takes the last state for positive numbers.
                gdi.restore(if index < 0 { index } else { -1 });
            }
            57 => gdi.set_clockwise(bytes.u32()? == 2),
            115 => {
                if bytes.u32()? != 0 {
                    scene.approximated("the layout from right to left of a metafile is ignored");
                }
            }

            // Objects.
            37 => match bytes.u32()? {
                index if index & STOCK != 0 => gdi.select_stock(index & 0xFF),
                index => gdi.select(index as usize),
            },
            40 => gdi.delete(bytes.size()?),
            38 | 95 => {
                let index = bytes.size()?;
                let pen = self.pen(bytes, kind == 95)?;
                self.gdi.create(Some(index), Object::Pen(pen));
            }
            39 => {
                let index = bytes.size()?;
                let (style, color) = (bytes.u32()?, gdi.color(bytes.u32()?));
                let brush = brush(style, color, bytes.u32()?, gdi.two_colors());
                gdi.create(Some(index), Object::Brush(brush));
            }
            82 => {
                let index = bytes.size()?;
                gdi.create(Some(index), Object::Font(font(bytes)?));
            }
            93 | 94 => {
                let index = bytes.size()?;
                let usage = bytes.u32()?;
                let bitmap = self.bitmap(bytes, usage, Alpha::Declared, scene)?;
                let brush = match bitmap {
                    Some(Bitmap::Raster(raster)) => Brush::Pattern(raster.into(), kind == 93),
                    _ => Brush::None,
                };
                self.gdi.create(Some(index), Object::Brush(brush));
            }
            48 => match bytes.u32()? {
                index if index & STOCK != 0 => {}
                index => gdi.select(index as usize),
            },
            49 => {
                let index = bytes.size()?;
                bytes.u16()?;
                let count = usize::from(bytes.u16()?);
                let colors = bytes.list(count, 4, |bytes| {
                    let [r, g, b, _] = bytes.u32()?.to_le_bytes();
                    Some([r, g, b])
                })?;
                gdi.create(Some(index), Object::Palette(colors.into()));
            }

            // Paths and clips.
            28 => gdi.limit_clip(),
            59 => gdi.begin_path(),
            60 => gdi.end_path(),
            61 => gdi.close_figure(),
            62 => gdi.paint_path(true, false, scene),
            63 => gdi.paint_path(true, true, scene),
            64 => gdi.paint_path(false, true, scene),
            67 => {
                let mode = combine(bytes.u32()?);
                gdi.clip_to_path(mode, scene);
            }
            68 => gdi.abort_path(),
            26 => gdi.move_clip(point(bytes)?, scene),
            29 => gdi.clip_rect(inner_rect(bytes)?, Combine::Exclude, scene),
            30 => {
                let rect = inner_rect(bytes)?;
                // LibreOffice ignores empty rectangles, which cause trouble.
                if rect.width() > 0.0 || rect.height() > 0.0 {
                    gdi.clip_rect(rect, Combine::Intersect, scene);
                }
            }
            75 => {
                let size = bytes.u32()?;
                let mode = combine(bytes.u32()?);
                match size {
                    0 => {
                        if mode == Combine::Replace {
                            gdi.reset_clip();
                        }
                    }
                    _ => gdi.clip_region(&region(bytes)?, mode, scene),
                }
            }
            71 | 74 => {
                bytes.skip(16 + 4)?;
                let brush = match kind {
                    71 => Some(bytes.size()?),
                    _ => None,
                };
                gdi.fill_path(&region(bytes)?, brush, scene);
            }

            // Text.
            83 | 84 | 96 | 97 => self.text(bytes, kind, scene)?,
            108 => self.small_text(bytes, scene)?,

            // Bitmaps.
            76 | 77 | 114 | 116 => self.stretch(bytes, kind, scene)?,
            79 => self.parallelogram(bytes, scene)?,
            80 | 81 => self.stretch_pixels(bytes, kind == 80, scene)?,
            118 => self.gradient(bytes, scene)?,

            COMMENT => {
                let length = bytes.size()?;
                let mut comment = Bytes::new(part(bytes.rest(), 0, length));
                if comment.take(4) == Some(PUBLIC) && comment.u32() == Some(MULTI_FORMATS) {
                    scene.dropped("the other formats inside a metafile are ignored");
                }
            }
            // Settings for devices, colour management, printing and OpenGL,
            // which do not change what shows, and `SetStretchBltMode`.
            13
            | 16
            | 21
            | 23
            | 50
            | 52
            | 58
            | 98..=101
            | 104..=107
            | 109..=113
            | 117
            | 119..=122 => {}
            65 | 66 => scene.approximated("the widening of a path was left out"),
            53 => scene.dropped("filling up to a border was left out"),
            72 | 73 => scene.dropped("the frame of a region or its inversion was left out"),
            78 => scene.dropped("a bitmap with a mask was left out"),
            51 => scene.approximated("changes to a palette are ignored"),
            102 | 103 | 69 => scene.dropped("OpenGL commands were left out"),
            _ => scene.unknown("EMF", kind),
        }
        Some(())
    }

    /// Draws a line to the start of an arc and then the arc.
    fn arc_to(&mut self, arc: &[Point], scene: &mut Scene) -> Option<()> {
        let mut path = polyline(&[self.gdi.position(), *arc.first()?]);
        path.extend(curves(arc).into_iter().skip(1));
        self.gdi.continue_to(&path, *arc.last()?, scene);
        Some(())
    }

    /// Plays `EMR_POLYDRAW`, whose points have types.
    fn poly_draw(&mut self, bytes: &mut Bytes, is_short: bool, scene: &mut Scene) -> Option<()> {
        const CLOSE: u8 = 1;
        const LINE: u8 = 2;
        const CURVE: u8 = 4;
        const MOVE: u8 = 6;
        let points = points(bytes, is_short)?;
        let types = bytes.take(points.len())?;
        let mut path = Vec::new();
        let mut end = self.gdi.position();
        let mut controls = Vec::new();
        for (to, kind) in points.into_iter().zip(types) {
            if path.is_empty() || matches!(path.last(), Some(PathCommand::Close)) {
                path.extend(polyline(&[end]));
            }
            match kind & MOVE {
                MOVE => path.extend(polyline(&[to])),
                LINE => path.push(PathCommand::Line(super::geometry::point(to))),
                CURVE => {
                    controls.push(super::geometry::point(to));
                    if let [a, b, to] = *controls.as_slice() {
                        path.push(PathCommand::Curve(a, b, to));
                        controls.clear();
                    }
                }
                _ => {}
            }
            if kind & CLOSE != 0 {
                path.push(PathCommand::Close);
            }
            end = to;
        }
        self.gdi.draw(&path, false, scene);
        self.gdi.move_to(end);
        Some(())
    }

    fn pen(&self, bytes: &mut Bytes, is_extended: bool) -> Option<Pen> {
        let colors = self.gdi.two_colors();
        if !is_extended {
            let style = bytes.u32()?;
            let [width, _] = point(bytes)?;
            return Some(Pen {
                color: self.gdi.color(bytes.u32()?),
                width,
                style,
                hatch: None,
                dashes: Vec::new(),
            });
        }
        bytes.skip(16)?;
        let (style, width) = (bytes.u32()?, f64::from(bytes.u32()?));
        let (brush_style, color) = (bytes.u32()?, self.gdi.color(bytes.u32()?));
        let brush = brush(brush_style, color, bytes.u32()?, colors);
        let (color, hatch) = match brush {
            Brush::None => (color, None),
            Brush::Hatch(hatch, color) => (color, Some(hatch)),
            Brush::Solid(color) => (color, None),
            Brush::Pattern(..) => (color, None),
        };
        let count = bytes.size().unwrap_or(0);
        let dashes = bytes.list(count, 4, Bytes::u32).unwrap_or_default();
        Some(Pen {
            color,
            width,
            style: match brush {
                Brush::None => 5,
                _ => style,
            },
            hatch,
            dashes: dashes.into_iter().take(MAX_DASHES).map(f64::from).collect(),
        })
    }

    /// Reads where header and pixels of a bitmap are, and then the bitmap. The
    /// outer `None` means that the record is cut off.
    fn bitmap(
        &self,
        bytes: &mut Bytes,
        usage: u32,
        alpha: Alpha,
        scene: &mut Scene,
    ) -> Option<Option<Bitmap>> {
        let [header, header_size] = [bytes.size()?, bytes.size()?];
        let [bits, bits_size] = [bytes.size()?, bytes.size()?];
        if header_size == 0 {
            return Some(None);
        }
        let source = Source {
            header: part(bytes.whole(), header, header_size),
            bits: Some(part(bytes.whole(), bits, bits_size)),
            palette: (usage == 1).then(|| self.gdi.palette()),
            alpha,
        };
        Some(Bitmap::read(&source, scene))
    }

    /// Plays `EMR_BITBLT`, `EMR_STRETCHBLT`, `EMR_ALPHABLEND` and
    /// `EMR_TRANSPARENTBLT`.
    fn stretch(&mut self, bytes: &mut Bytes, kind: u32, scene: &mut Scene) -> Option<()> {
        const ALPHA_BLEND: u32 = 114;
        const TRANSPARENT: u32 = 116;
        bytes.skip(16)?;
        let to = sized(bytes)?;
        let operation = bytes.u32()?;
        let start = point(bytes)?;
        bytes.skip(24 + 4)?;
        let usage = bytes.u32()?;
        let [_, constant, format] = [8, 16, 24].map(|shift| (operation >> shift) as u8);
        let alpha = match (kind, format) {
            (ALPHA_BLEND, 1) => Alpha::Premultiplied,
            _ => Alpha::Declared,
        };
        let bitmap = self.bitmap(bytes, usage, alpha, scene)?;
        let from = match kind {
            // `BitBlt` does not scale.
            76 => [start[0], start[1], to[2], to[3]],
            _ => {
                let [width, height] = point(bytes)?;
                [start[0], start[1], width, height]
            }
        };
        let is_scaled = matches!(kind, ALPHA_BLEND | TRANSPARENT);
        if !is_scaled {
            self.gdi.blit(
                Blit {
                    to,
                    from: Some(from),
                    bitmap,
                    operation,
                },
                scene,
            );
            return Some(());
        }
        let Some(mut bitmap) = bitmap else {
            return Some(());
        };
        if let Bitmap::Raster(raster) = &mut bitmap {
            match kind {
                ALPHA_BLEND => raster.map(|[r, g, b, a]| {
                    let a = u16::from(a) * u16::from(constant) / 255;
                    [r, g, b, a as u8]
                }),
                _ => {
                    let Rgb(r, g, b) = self.gdi.color(operation);
                    raster.map(|pixel| match pixel == [r, g, b, 255] {
                        true => [r, g, b, 0],
                        false => pixel,
                    });
                }
            }
        }
        self.gdi.bitmap(to, Some(from), &bitmap, scene);
        Some(())
    }

    /// Plays `EMR_SETDIBITSTODEVICE` and `EMR_STRETCHDIBITS`.
    fn stretch_pixels(
        &mut self,
        bytes: &mut Bytes,
        is_unscaled: bool,
        scene: &mut Scene,
    ) -> Option<()> {
        bytes.skip(16)?;
        let at = point(bytes)?;
        let from = sized(bytes)?;
        let mut offsets = *bytes;
        bytes.skip(16)?;
        let usage = bytes.u32()?;
        let bitmap = self.bitmap(&mut offsets, usage, Alpha::Declared, scene)?;
        let (operation, size) = match is_unscaled {
            true => (COPY, [from[2], from[3]]),
            false => (bytes.u32()?, point(bytes)?),
        };
        let blit = Blit {
            to: [at[0], at[1], size[0], size[1]],
            from: Some(from),
            bitmap,
            operation,
        };
        self.gdi.blit(blit, scene);
        Some(())
    }

    /// Plays `EMR_PLGBLT`, which draws a bitmap over a parallelogram.
    fn parallelogram(&mut self, bytes: &mut Bytes, scene: &mut Scene) -> Option<()> {
        bytes.skip(16)?;
        let [a, b, c] = [point(bytes)?, point(bytes)?, point(bytes)?];
        let from = sized(bytes)?;
        bytes.skip(24 + 4)?;
        let usage = bytes.u32()?;
        let bitmap = self.bitmap(bytes, usage, Alpha::Declared, scene)?;
        bytes.skip(8 + 4)?;
        if bytes.size()? != 0 {
            scene.approximated("the mask of a turned bitmap is ignored");
        }
        if let Some(bitmap) = bitmap {
            // The bitmap covers the unit square in this world.
            let world = Matrix([
                b[0] - a[0],
                b[1] - a[1],
                c[0] - a[0],
                c[1] - a[1],
                a[0],
                a[1],
            ]);
            self.gdi.save();
            self.gdi.modify_world(world, 2);
            self.gdi
                .bitmap([0.0, 0.0, 1.0, 1.0], Some(from), &bitmap, scene);
            self.gdi.restore(-1);
        }
        Some(())
    }

    fn gradient(&mut self, bytes: &mut Bytes, scene: &mut Scene) -> Option<()> {
        bytes.skip(16)?;
        let (corners, shapes) = (bytes.size()?, bytes.size()?);
        let mode = bytes.u32()?;
        let corners = bytes.list(corners, 16, |bytes| {
            let at = point(bytes)?;
            let [r, g, b, _] = [bytes.u16()?, bytes.u16()?, bytes.u16()?, bytes.u16()?];
            let [r, g, b] = [r, g, b].map(|v| (v >> 8) as u8);
            Some((at, Rgb(r, g, b)))
        })?;
        if mode > 1 {
            scene.dropped("a triangle with a colour gradient was left out");
            return Some(());
        }
        for (first, last) in bytes.list(shapes, 8, |bytes| Some((bytes.size()?, bytes.size()?)))? {
            let (Some((from, start)), Some((to, end))) = (corners.get(first), corners.get(last))
            else {
                continue;
            };
            let stop = |position, color| GradientStop {
                position,
                color,
                opacity: 1.0,
            };
            let paint = Paint::Gradient(Gradient {
                stops: vec![stop(0.0, *start), stop(1.0, *end)],
                shape: GradientShape::Linear(if mode == 0 { 0.0 } else { 90.0 }),
            });
            let rect = Rect::new(from[0], from[1], to[0], to[1]);
            self.gdi.fill_gradient(rect, paint, scene);
        }
        Some(())
    }

    /// Plays `EMR_EXTTEXTOUTA` and `EMR_EXTTEXTOUTW`, and their variants for
    /// several strings.
    fn text(&mut self, bytes: &mut Bytes, kind: u32, scene: &mut Scene) -> Option<()> {
        bytes.skip(16)?;
        let mode = bytes.u32()?;
        let scale = [bytes.f32()?, bytes.f32()?];
        let count = match kind {
            96 | 97 => bytes.u32()?,
            _ => 1,
        };
        for _ in 0..count {
            if scene.is_full() {
                break;
            }
            let at = point(bytes)?;
            let (length, offset) = (bytes.size()?, bytes.size()?);
            let options = bytes.u32()?;
            let rect = rect(bytes)?;
            let widths = bytes.size()?;
            let is_wide = matches!(kind, 84 | 97);
            let is_glyphs = is_wide && options & ETO_GLYPH_INDEX != 0;
            let text = match is_glyphs {
                true => {
                    scene.dropped("text stored as glyph numbers of a font was left out");
                    Vec::new()
                }
                false => {
                    let size = length.checked_mul(if is_wide { 2 } else { 1 })?;
                    let mut text = Bytes::new(bytes.whole());
                    text.skip(offset)?;
                    let text = Bytes::new(text.take(size)?);
                    // Many strings can be the same place of the file.
                    if kind >= 96 && !scene.charge(length) {
                        break;
                    }
                    let mut steps = Bytes::new(bytes.whole());
                    let steps = steps.skip(widths).filter(|()| widths != 0).map(|()| steps);
                    self.characters(text, is_wide, steps, options & ETO_PDY != 0)
                }
            };
            let out = TextOut {
                at,
                text,
                options,
                rect,
                is_advanced: mode == 2,
                mirror: scale.map(|scale| scale < 0.0),
            };
            self.gdi.text(out, scene);
        }
        Some(())
    }

    fn small_text(&mut self, bytes: &mut Bytes, scene: &mut Scene) -> Option<()> {
        let at = point(bytes)?;
        let length = bytes.size()?;
        let (options, mode) = (bytes.u32()?, bytes.u32()?);
        let scale = [bytes.f32()?, bytes.f32()?];
        let rect = match options & super::gdi::ETO_NO_RECT {
            0 => rect(bytes)?,
            _ => Rect::default(),
        };
        let is_wide = options & ETO_SMALL_CHARS == 0;
        let size = length.checked_mul(if is_wide { 2 } else { 1 })?;
        let text = Bytes::new(bytes.take(size)?);
        let out = TextOut {
            at,
            text: self.characters(text, is_wide, None, false),
            options,
            rect,
            is_advanced: mode == 2,
            mirror: scale.map(|scale| scale < 0.0),
        };
        self.gdi.text(out, scene);
        Some(())
    }

    /// Decodes text and joins it with the distances between its characters.
    fn characters(
        &self,
        text: Bytes,
        is_wide: bool,
        mut steps: Option<Bytes>,
        has_rises: bool,
    ) -> Vec<(char, Option<Point>)> {
        let characters = match is_wide {
            true => wide_text(text),
            false => self.gdi.font().decode(text.rest()),
        };
        let mut out = Vec::with_capacity(characters.len());
        for (c, units) in characters {
            let step = steps.as_mut().and_then(|steps| {
                (0..units).try_fold([0.0; 2], |[x, y], _| {
                    let dx = f64::from(steps.i32()?);
                    let dy = if has_rises {
                        f64::from(steps.i32()?)
                    } else {
                        0.0
                    };
                    Some([x + dx, y + dy])
                })
            });
            out.push((c, step));
        }
        // Distances for only a part of the text are damaged.
        if out.iter().any(|(_, step)| step.is_none()) {
            for (_, step) in &mut out {
                *step = None;
            }
        }
        out
    }
}

/// Decodes UTF-16, with the number of units of each character.
pub fn wide_text(mut text: Bytes) -> Vec<(char, usize)> {
    let units = std::iter::from_fn(|| text.u16());
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .map(|c| (c, c.len_utf16()))
        .collect()
}

/// A brush from the style, colour and hatch of `LOGBRUSH`.
pub fn brush(style: u32, color: Rgb, hatch: u32, [text, background]: [Rgb; 2]) -> Brush {
    match (style, hatch) {
        (1, _) => Brush::None,
        (2, 0..=5) => Brush::Hatch(hatch, color),
        (2, 8 | 9) => Brush::Solid(text),
        (2, 10 | 11) => Brush::Solid(background),
        _ => Brush::Solid(color),
    }
}

fn font(bytes: &mut Bytes) -> Option<Font> {
    const NAME: usize = 32;
    let (height, width) = (bytes.i32()?, bytes.i32()?);
    let angle = bytes.i32()?;
    bytes.i32()?;
    let weight = bytes.i32()?;
    let [italic, underline, strike, charset] = bytes.u32()?.to_le_bytes();
    bytes.u32()?;
    let name = wide_text(Bytes::new(part(bytes.rest(), 0, 2 * NAME)));
    let name = name.iter().map(|(c, _)| *c).take_while(|c| *c != '\0');
    Some(Font {
        family: name.collect(),
        height: default_height(height),
        width: f64::from(width),
        angle: f64::from(angle % 3600) / 10.0,
        bold: weight > 500,
        italic: italic != 0,
        underline: underline != 0,
        strike: strike != 0,
        charset,
    })
}

/// A height of 0 means 12 points, as in `MtfTools::CreateObjectIndexed`.
pub fn default_height(height: i32) -> f64 {
    match height {
        0 => 423.0,
        height => f64::from(height),
    }
}

/// The outline of a chord, or of a pie with a corner in the centre.
pub fn sector(arc: &[Point], rect: &Rect, is_pie: bool) -> Vec<PathCommand> {
    let mut path = curves(arc);
    if is_pie {
        let center = [
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        ];
        path.push(PathCommand::Line(super::geometry::point(center)));
    }
    path.push(PathCommand::Close);
    path
}

fn combine(mode: u32) -> Combine {
    match mode {
        1 => Combine::Intersect,
        2 => Combine::Union,
        3 => Combine::Xor,
        4 => Combine::Exclude,
        _ => Combine::Replace,
    }
}

fn point(bytes: &mut Bytes) -> Option<Point> {
    Some([f64::from(bytes.i32()?), f64::from(bytes.i32()?)])
}

fn rect(bytes: &mut Bytes) -> Option<Rect> {
    let ([left, top], [right, bottom]) = (point(bytes)?, point(bytes)?);
    Some(Rect::new(left, top, right, bottom))
}

/// A rectangle whose right and bottom edges do not belong to it.
fn inner_rect(bytes: &mut Bytes) -> Option<Rect> {
    let ([left, top], [right, bottom]) = (point(bytes)?, point(bytes)?);
    Some(Rect::new(left, top, right - 1.0, bottom - 1.0))
}

/// Left edge, top edge, width and height.
fn sized(bytes: &mut Bytes) -> Option<[f64; 4]> {
    let ([x, y], [width, height]) = (point(bytes)?, point(bytes)?);
    Some([x, y, width, height])
}

pub fn matrix(bytes: &mut Bytes) -> Option<Matrix> {
    let mut out = Matrix::IDENTITY;
    for value in &mut out.0 {
        *value = f64::from(bytes.f32()?);
    }
    Some(out)
}

fn listed_points(bytes: &mut Bytes, count: usize, is_short: bool) -> Option<Vec<Point>> {
    match is_short {
        true => bytes.list(count, 4, |bytes| {
            Some([f64::from(bytes.i16()?), f64::from(bytes.i16()?)])
        }),
        false => bytes.list(count, 8, point),
    }
}

/// Points after the bounds and their number. LibreOffice reads as many as
/// there are.
fn points(bytes: &mut Bytes, is_short: bool) -> Option<Vec<Point>> {
    bytes.skip(16)?;
    let count = bytes.size()?;
    let size = if is_short { 4 } else { 8 };
    let count = count.min(bytes.rest().len() / size);
    listed_points(bytes, count, is_short)
}

/// Several lists of points after the bounds.
fn many_points(bytes: &mut Bytes, is_short: bool) -> Option<Vec<Vec<Point>>> {
    bytes.skip(16)?;
    let count = bytes.size()?;
    bytes.size()?;
    let counts = bytes.list(count, 4, Bytes::size)?;
    counts
        .into_iter()
        .map(|count| listed_points(bytes, count, is_short))
        .collect()
}

/// Reads the rectangles of a region, like `ImplReadRegion`.
fn region(bytes: &mut Bytes) -> Option<Vec<PathCommand>> {
    bytes.skip(8)?;
    let count = bytes.size()?;
    bytes.skip(4 + 16)?;
    let rects = bytes.list(count, 16, rect)?;
    Some(rects.iter().flat_map(Rect::path).collect())
}
