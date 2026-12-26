//! Objects of EMF+ files: brushes, pens, paths, regions, images and fonts.

use std::sync::Arc;

use foliarch_core::drawing::PathCommand;
use foliarch_core::word::Rgb;

use super::emf::{matrix, wide_text};
use super::geometry::{Matrix, Point, Rect, flatten, point, polygon, transform};
use super::gradient::Radial;
use super::image::Bitmap;
use super::pen::{Cap, DASH, DASH_DOT, DASH_DOT_DOT, DOT, MAX_DASHES};
use super::scene::{Clip, Combine, Scene};
use super::text::Font;
use crate::bytes::Bytes;
use crate::raster::Raster;
use crate::{Image, read_image_file};

/// Deepest nesting of combined regions.
const MAX_REGION_DEPTH: usize = 32;

/// A colour and its opacity.
#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub color: Rgb,
    pub opacity: f64,
}

impl Ink {
    /// From a number with the opacity in the highest byte.
    pub fn new(argb: u32) -> Self {
        let [b, g, r, a] = argb.to_le_bytes();
        Self {
            color: Rgb(r, g, b),
            opacity: f64::from(a) / 255.0,
        }
    }

    fn read(bytes: &mut Bytes) -> Option<Self> {
        bytes.u32().map(Self::new)
    }

    /// Red, green, blue and opacity.
    pub fn pixel(self) -> [u8; 4] {
        let Rgb(r, g, b) = self.color;
        [r, g, b, (self.opacity * 255.0).round() as u8]
    }

    /// The colour at a fraction of the way to another one.
    pub fn mix(self, other: Self, share: f64) -> Self {
        let share = share.clamp(0.0, 1.0);
        let mix = |a: f64, b: f64| a + (b - a) * share;
        let channel = |a: u8, b: u8| mix(f64::from(a), f64::from(b)).round() as u8;
        let (Rgb(r, g, b), Rgb(r2, g2, b2)) = (self.color, other.color);
        Self {
            color: Rgb(channel(r, r2), channel(g, g2), channel(b, b2)),
            opacity: mix(self.opacity, other.opacity),
        }
    }
}

/// Colours at positions from 0 to 1.
pub type Stops = Vec<(f64, Ink)>;

#[derive(Clone)]
pub enum Brush {
    Solid(Ink),
    /// Pattern of Windows with the colours of its lines and of the rest.
    Hatch(u32, Ink, Ink),
    Texture(Texture),
    Linear(Linear),
}

/// An image, possibly repeated.
#[derive(Clone)]
pub struct Texture {
    pub picture: Picture,
    /// Maps pixels.
    pub matrix: Matrix,
    pub repeat: Repeat,
    /// Colour that stands in for it.
    pub plain: Ink,
}

/// Colours along the width of a rectangle.
#[derive(Clone)]
pub struct Linear {
    pub rect: Rect,
    /// Colour that stands in for all others.
    pub start: Ink,
    pub stops: Stops,
    pub matrix: Matrix,
    pub repeat: Repeat,
}

/// What a gradient or an image does outside of its rectangle.
#[derive(Clone, Copy, PartialEq)]
pub enum Repeat {
    None,
    Same,
    /// Every second one is mirrored horizontally, vertically or both.
    Mirrored([bool; 2]),
}

#[derive(Clone)]
pub struct Pen {
    pub brush: Brush,
    pub width: f64,
    pub unit: u32,
    pub dash: &'static [f32],
    /// Other dashes and gaps in multiples of the width.
    pub dashes: Vec<f64>,
    pub caps: [Cap; 2],
}

#[derive(Clone)]
pub enum Region {
    All,
    Nothing,
    Path(Vec<PathCommand>, bool),
    Combined(Combine, Box<[Region; 2]>),
}

#[derive(Clone)]
pub enum Picture {
    /// Image file with its width and height.
    File(Arc<[u8]>, [u32; 2]),
    Metafile(Arc<[u8]>),
}

/// Position of text in its rectangle.
#[derive(Clone, Copy, Default)]
pub struct Format {
    /// 0 near the start, 1 in the centre, 2 at the end.
    pub align: u32,
    pub line_align: u32,
    /// Space before the text as a fraction of the font size.
    pub margin: f64,
}

#[derive(Clone)]
pub enum Object {
    Brush(Brush),
    Pen(Pen),
    /// Whether areas count by the direction of the path.
    Path(Vec<PathCommand>, bool),
    Region(Region),
    Picture(Picture),
    /// Font and the unit of its size.
    Font(Font, u32),
    Format(Format),
}

impl Object {
    /// Reads an object of a type. The outer `None` means that the record is
    /// cut off.
    pub fn read(kind: u16, bytes: &mut Bytes, scene: &mut Scene) -> Option<Option<Self>> {
        Some(match kind {
            1 => brush(bytes, scene)?.map(Self::Brush),
            2 => pen(bytes, scene)?.map(Self::Pen),
            3 => {
                let (path, winding) = path(bytes)?;
                Some(Self::Path(path, winding))
            }
            4 => {
                bytes.skip(8)?;
                Some(Self::Region(region(bytes, 0)?))
            }
            5 => picture(bytes, scene)?.map(Self::Picture),
            6 => Some(font(bytes)?),
            7 => {
                bytes.skip(4 + 4 + 4)?;
                let (align, line_align) = (bytes.u32()?, bytes.u32()?);
                bytes.skip(4 + 4 + 4 + 4)?;
                Some(Self::Format(Format {
                    align,
                    line_align,
                    margin: f64::from(bytes.f32()?),
                }))
            }
            // Attributes of images say how to repeat them.
            8 => None,
            _ => {
                scene.dropped("unknown EMF+ objects were left out");
                None
            }
        })
    }
}

fn brush(bytes: &mut Bytes, scene: &mut Scene) -> Option<Option<Brush>> {
    const PATH: u32 = 1;
    const TRANSFORM: u32 = 2;
    bytes.u32()?;
    let kind = bytes.u32()?;
    match kind {
        0 => return Some(Some(Brush::Solid(Ink::read(bytes)?))),
        1 => {
            let style = bytes.u32()?;
            let (lines, rest) = (Ink::read(bytes)?, Ink::read(bytes)?);
            return Some(Some(Brush::Hatch(style, lines, rest)));
        }
        2..=4 => {}
        _ => {
            scene.dropped("an unknown EMF+ brush was left out");
            return Some(None);
        }
    }
    let (flags, wrap) = (bytes.u32()?, bytes.u32()?);
    let repeat = match wrap {
        0 => Repeat::Same,
        1..=3 => Repeat::Mirrored([wrap & 1 != 0, wrap & 2 != 0]),
        _ => Repeat::None,
    };
    let read_matrix = |bytes: &mut Bytes| match flags & TRANSFORM {
        0 => Some(Matrix::IDENTITY),
        _ => matrix(bytes),
    };
    if kind == 2 {
        let matrix = read_matrix(bytes)?;
        let picture = picture(bytes, scene)?;
        let texture = |picture| Texture {
            picture,
            matrix,
            repeat,
            plain: Ink::new(0xFF00_0000),
        };
        return Some(picture.map(|picture| Brush::Texture(texture(picture))));
    }
    if kind == 4 {
        let rect = Rect::sized(four(bytes)?);
        let ends = [Ink::read(bytes)?, Ink::read(bytes)?];
        bytes.skip(8)?;
        let matrix = read_matrix(bytes)?;
        let (mut stops, shares) = stops(bytes, flags)?;
        let [start, end] = ends;
        stops.extend(
            shares
                .iter()
                .map(|(at, share)| (*at, start.mix(end, *share))),
        );
        if stops.is_empty() {
            stops = vec![(0.0, start), (1.0, end)];
        }
        return Some(Some(Brush::Linear(Linear {
            rect,
            start,
            stops,
            matrix,
            repeat,
        })));
    }
    let inner = Ink::read(bytes)?;
    let center = float_point(bytes)?;
    let count = bytes.size()?;
    let outer = bytes.list(count, 4, Ink::read)?;
    let outline = match flags & PATH {
        0 => {
            let count = bytes.size()?;
            polygon(&bytes.list(count, 8, float_point)?)
        }
        _ => {
            let length = bytes.size()?;
            path(&mut Bytes::new(bytes.take(length)?))?.0
        }
    };
    let matrix = read_matrix(bytes)?;
    let (stops, shares) = stops(bytes, flags)?;
    let gradient = Radial {
        outline: flatten(&outline).into_iter().next().unwrap_or_default(),
        center,
        inner,
        outer,
        stops,
        shares,
    };
    let bounds = Rect::around(gradient.outline.iter().copied());
    let raster = bounds.and_then(|bounds| Some((bounds, gradient.raster(&bounds, scene)?)));
    let Some((bounds, raster)) = raster else {
        return Some(Some(Brush::Solid(inner)));
    };
    let [x, y] = [
        bounds.width() / f64::from(raster.width),
        bounds.height() / f64::from(raster.height),
    ];
    let place = Matrix([x, 0.0, 0.0, y, bounds.left, bounds.top]);
    let texture = |(data, size)| Texture {
        picture: Picture::File(data, size),
        matrix: place.then(&matrix),
        repeat,
        plain: inner,
    };
    let file = Bitmap::Raster(raster).encode(scene);
    Some(file.map(|file| Brush::Texture(texture(file))))
}

/// Shares of the second colour at positions from 0 to 1.
pub type Shares = Vec<(f64, f64)>;

/// Reads the optional colours, or shares of the second colour, between the
/// ends of a gradient.
fn stops(bytes: &mut Bytes, flags: u32) -> Option<(Stops, Shares)> {
    const COLORS: u32 = 4;
    const WEIGHTS: u32 = 8;
    if flags & (COLORS | WEIGHTS) == 0 {
        return Some((Vec::new(), Vec::new()));
    }
    let number = |bytes: &mut Bytes| bytes.f32().map(f64::from);
    let count = bytes.size()?;
    let positions = bytes.list(count, 4, number)?.into_iter();
    Some(match flags & COLORS {
        0 => {
            let shares = bytes.list(count, 4, number)?;
            (Vec::new(), sorted(positions.zip(shares)))
        }
        _ => {
            let colors = bytes.list(count, 4, Ink::read)?;
            (sorted(positions.zip(colors)), Vec::new())
        }
    })
}

fn sorted<T>(values: impl Iterator<Item = (f64, T)>) -> Vec<(f64, T)> {
    let mut values: Vec<_> = values.collect();
    values.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    values
}

/// The colour at a position.
pub fn color_at(stops: &[(f64, Ink)], at: f64) -> Ink {
    let after = stops.iter().position(|(position, _)| *position >= at);
    let index = after.unwrap_or(stops.len());
    let before = index.checked_sub(1).and_then(|index| stops.get(index));
    match (before, stops.get(index)) {
        (Some((a, first)), Some((b, second))) if b > a => first.mix(*second, (at - a) / (b - a)),
        (_, Some((_, ink))) | (Some((_, ink)), None) => *ink,
        (None, None) => Ink::new(0xFF00_0000),
    }
}

fn pen(bytes: &mut Bytes, scene: &mut Scene) -> Option<Option<Pen>> {
    bytes.skip(8)?;
    let flags = bytes.u32()?;
    let unit = bytes.u32()?;
    let width = f64::from(bytes.f32()?);
    let has = |bit: u32| flags & 1 << bit != 0;
    if has(0) {
        // Changes the shape of the tip.
        bytes.skip(24)?;
    }
    let mut caps = [Cap::Flat, Cap::Flat];
    for (bit, cap) in [1, 2].into_iter().zip(&mut caps) {
        if has(bit) {
            *cap = standard_cap(bytes.u32()?);
        }
    }
    // Join and miter limit.
    for bit in [3, 4] {
        if has(bit) {
            bytes.u32()?;
        }
    }
    let mut dash: &'static [f32] = match has(5).then(|| bytes.u32()) {
        None => &[],
        Some(style) => match style? {
            1 => DASH,
            2 => DOT,
            3 => DASH_DOT,
            4 => DASH_DOT_DOT,
            _ => &[],
        },
    };
    // Ends of dashes and the start of the first one.
    for bit in [6, 7] {
        if has(bit) {
            bytes.u32()?;
        }
    }
    let mut dashes = Vec::new();
    if has(8) {
        let count = bytes.size()?;
        dashes = bytes.list(count, 4, |bytes| bytes.f32().map(f64::from))?;
        dashes.truncate(MAX_DASHES);
        dash = &[];
    }
    if has(9) {
        bytes.u32()?;
    }
    if has(10) {
        let count = bytes.size()?;
        bytes.list(count, 4, Bytes::f32)?;
        scene.approximated("a line of several parallel ones is drawn as one");
    }
    for (bit, cap) in [11, 12].into_iter().zip(&mut caps) {
        if has(bit) {
            let length = bytes.size()?;
            let mut custom = Bytes::new(bytes.take(length)?);
            match custom_cap(&mut custom) {
                Some(custom) => *cap = custom,
                None => scene.approximated("a line is drawn without its arrowheads"),
            }
        }
    }
    let brush = brush(bytes, scene)?;
    Some(brush.map(|brush| Pen {
        brush,
        width,
        unit,
        dash,
        dashes,
        caps,
    }))
}

/// Shapes of `EmfPlusHelperData::CreateLineEnd` in LibreOffice's
/// `emfphelperdata.cxx`, pointing down.
fn standard_cap(kind: u32) -> Cap {
    let shape = |scale: f64, points: &[Point]| {
        let points: Vec<_> = points.iter().map(|[x, y]| [x * scale, y * scale]).collect();
        Cap::Shape(polygon(&points))
    };
    match kind {
        1 => Cap::Square,
        2 => Cap::Round,
        3 => shape(0.5, &[[-1.0, 0.0], [0.0, 1.0], [1.0, 0.0]]),
        0x11 => Cap::Shape(Rect::new(-0.75, -0.75, 0.75, 0.75).path()),
        0x12 => Cap::Shape(Rect::new(-1.0, -1.0, 1.0, 1.0).ellipse()),
        0x13 => shape(1.0, &[[-1.0, 0.0], [0.0, 1.0], [1.0, 0.0], [0.0, -1.0]]),
        0x14 => shape(1.0, &[[-1.0, -1.0], [0.0, 1.0], [1.0, -1.0]]),
        _ => Cap::Flat,
    }
}

fn custom_cap(bytes: &mut Bytes) -> Option<Cap> {
    bytes.u32()?;
    if bytes.u32()? == 1 {
        // An arrow of adjustable size.
        let [width, height, inset] = [bytes.f32()?, bytes.f32()?, bytes.f32()?].map(f64::from);
        let points = [
            [0.0, 0.0],
            [width / 2.0, -height],
            [0.0, inset - height],
            [-width / 2.0, -height],
        ];
        return Some(Cap::Shape(polygon(&points)));
    }
    let flags = bytes.u32()?;
    bytes.skip(4 * 6)?;
    let scale = f64::from(bytes.f32()?);
    bytes.skip(4 * 4)?;
    if flags & 1 == 0 {
        // A cap that is only a line.
        return None;
    }
    let length = bytes.size()?;
    let (path, _) = path(&mut Bytes::new(bytes.take(length)?))?;
    Some(Cap::Shape(transform(&path, &Matrix::scale(scale, scale))))
}

/// Reads a path and whether areas count by its direction.
fn path(bytes: &mut Bytes) -> Option<(Vec<PathCommand>, bool)> {
    const WINDING: u32 = 0x2000;
    const RUN_LENGTHS: u32 = 0x1000;
    bytes.u32()?;
    let count = bytes.size()?;
    let flags = bytes.u32()?;
    let points = points(bytes, count, flags)?;
    let types = match flags & RUN_LENGTHS {
        0 => bytes.take(count)?.to_vec(),
        _ => {
            let mut types = Vec::with_capacity(count);
            while types.len() < count {
                let run = usize::from(bytes.u8()? & 0x3F).min(count - types.len());
                let kind = bytes.u8()?;
                types.extend(std::iter::repeat_n(kind, run.max(1)));
            }
            types
        }
    };
    let mut path = Vec::with_capacity(count);
    let mut controls = Vec::new();
    for (at, kind) in points.into_iter().zip(types) {
        const CLOSE: u8 = 0x80;
        let at = point(at);
        match kind & 7 {
            0 => {
                controls.clear();
                path.push(PathCommand::Move(at));
            }
            3 => {
                controls.push(at);
                if let [a, b, to] = *controls.as_slice() {
                    path.push(PathCommand::Curve(a, b, to));
                    controls.clear();
                }
            }
            _ => path.push(PathCommand::Line(at)),
        }
        if kind & CLOSE != 0 {
            path.push(PathCommand::Close);
        }
    }
    if !matches!(path.first(), Some(PathCommand::Move(_)) | None) {
        return None;
    }
    Some((path, flags & WINDING != 0))
}

/// Reads points in one of three sizes.
pub fn points(bytes: &mut Bytes, count: usize, flags: u32) -> Option<Vec<Point>> {
    const RELATIVE: u32 = 0x0800;
    const SHORT: u32 = 0x4000;
    if flags & RELATIVE != 0 {
        let mut last = [0.0; 2];
        return bytes.list(count, 2, |bytes| {
            let step = [short_integer(bytes)?, short_integer(bytes)?];
            last = [last[0] + step[0], last[1] + step[1]];
            Some(last)
        });
    }
    match flags & SHORT {
        0 => bytes.list(count, 8, float_point),
        _ => bytes.list(count, 4, |bytes| {
            Some([f64::from(bytes.i16()?), f64::from(bytes.i16()?)])
        }),
    }
}

/// A number of 7 bits, or of 15 if the highest bit is set.
fn short_integer(bytes: &mut Bytes) -> Option<f64> {
    let first = bytes.u8()?;
    Some(match first & 0x80 {
        0 => f64::from((first << 1).cast_signed() >> 1),
        _ => {
            let value = u16::from_be_bytes([first, bytes.u8()?]);
            f64::from((value << 1).cast_signed() >> 1)
        }
    })
}

fn float_point(bytes: &mut Bytes) -> Option<Point> {
    Some([f64::from(bytes.f32()?), f64::from(bytes.f32()?)])
}

/// Four numbers: left edge, top edge, width and height.
pub fn four(bytes: &mut Bytes) -> Option<[f64; 4]> {
    let ([x, y], [width, height]) = (float_point(bytes)?, float_point(bytes)?);
    Some([x, y, width, height])
}

fn region(bytes: &mut Bytes, depth: usize) -> Option<Region> {
    if depth > MAX_REGION_DEPTH {
        return None;
    }
    let mode = match bytes.u32()? {
        1 => Combine::Intersect,
        2 => Combine::Union,
        3 => Combine::Xor,
        4 => Combine::Exclude,
        5 => Combine::Complement,
        0x1000_0000 => return Some(Region::Path(Rect::sized(four(bytes)?).path(), true)),
        0x1000_0001 => {
            let length = bytes.size()?;
            let (path, winding) = path(&mut Bytes::new(bytes.take(length)?))?;
            return Some(Region::Path(path, winding));
        }
        0x1000_0002 => return Some(Region::Nothing),
        0x1000_0003 => return Some(Region::All),
        _ => return None,
    };
    let parts = [region(bytes, depth + 1)?, region(bytes, depth + 1)?];
    Some(Region::Combined(mode, Box::new(parts)))
}

impl Region {
    /// The area on the canvas.
    pub fn clip(&self, matrix: &Matrix, scene: &mut Scene) -> Clip {
        if !scene.charge(1) {
            return Clip::nothing();
        }
        match self {
            Self::All => Clip::default(),
            Self::Nothing => Clip::nothing(),
            Self::Path(path, winding) => match scene.charge(path.len()) {
                true => Clip::new(transform(path, matrix), !winding),
                false => Clip::nothing(),
            },
            Self::Combined(mode, parts) => {
                let [first, second] = &**parts;
                let mut clip = first.clip(matrix, scene);
                let second = second.clip(matrix, scene);
                clip.combine_in(scene, second, *mode);
                clip
            }
        }
    }
}

fn picture(bytes: &mut Bytes, scene: &mut Scene) -> Option<Option<Picture>> {
    const BITMAP: u32 = 1;
    const METAFILE: u32 = 2;
    bytes.u32()?;
    match bytes.u32()? {
        BITMAP => {
            let (width, height) = (bytes.u32()?, bytes.u32()?);
            let stride = bytes.i32()?;
            let format = bytes.u32()?;
            let is_file = bytes.u32()? != 0;
            let result = match is_file {
                true => image_file(bytes.rest(), scene.pixels),
                false => pixels(bytes, [width, height], stride, format, scene),
            };
            Some(match result {
                Ok((data, size)) => Some(Picture::File(data, size)),
                Err(error) => {
                    scene.dropped(format!("a bitmap was left out: {error}"));
                    None
                }
            })
        }
        METAFILE => {
            bytes.skip(8)?;
            Some(Some(Picture::Metafile(bytes.rest().into())))
        }
        _ => {
            scene.dropped("an unknown EMF+ image was left out");
            Some(None)
        }
    }
}

type File = (Arc<[u8]>, [u32; 2]);

/// Makes sure that backends know the format of an image file.
fn image_file(data: &[u8], max_pixels: u64) -> Result<File, String> {
    let converted = match read_image_file(data, max_pixels)? {
        Some(Image::File(converted)) => Some(converted),
        _ => None,
    };
    let data = converted.as_deref().unwrap_or(data);
    let size = file_size(data).ok_or("its format is unknown")?;
    if u64::from(size[0]) * u64::from(size[1]) > max_pixels {
        return Err(format!("it exceeds {max_pixels} pixels"));
    }
    Ok((data.into(), size))
}

/// The width and height of a PNG, GIF or JPEG file.
fn file_size(data: &[u8]) -> Option<[u32; 2]> {
    let mut bytes = Bytes::new(data);
    if data.starts_with(b"\x89PNG") {
        bytes.skip(16)?;
        return Some([bytes.u32()?.swap_bytes(), bytes.u32()?.swap_bytes()]);
    }
    if data.starts_with(b"GIF8") {
        bytes.skip(6)?;
        return Some([bytes.u16()?.into(), bytes.u16()?.into()]);
    }
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    bytes.skip(2)?;
    loop {
        if bytes.u8()? != 0xFF {
            return None;
        }
        let marker = bytes.u8()?;
        let length = usize::from(bytes.u16()?.swap_bytes());
        // Start of a frame, but not of a table.
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            bytes.u8()?;
            let (height, width) = (bytes.u16()?.swap_bytes(), bytes.u16()?.swap_bytes());
            return Some([width.into(), height.into()]);
        }
        bytes.skip(length.checked_sub(2)?)?;
    }
}

/// Reads pixels that are stored without a file format.
fn pixels(
    bytes: &mut Bytes,
    [width, height]: [u32; 2],
    stride: i32,
    format: u32,
    scene: &mut Scene,
) -> Result<File, String> {
    const INDEXED: u32 = 0x0001_0000;
    const ALPHA: u32 = 0x0004_0000;
    const PREMULTIPLIED: u32 = 0x0008_0000;
    let depth = format >> 8 & 0xFF;
    let mut palette = Vec::new();
    if format & INDEXED != 0 {
        let colors = bytes.u32().and_then(|_| {
            let count = bytes.size()?;
            bytes.list(count, 4, Bytes::u32)
        });
        palette = colors.ok_or("its colours are cut off")?;
    }
    let data = bytes.rest();
    let row_size = (u64::from(width) * u64::from(depth)).div_ceil(8);
    let stride = usize::try_from(stride).map_err(|_| "its rows are upside down")?;
    if (stride as u64) < row_size || (data.len() as u64) < stride as u64 * u64::from(height) {
        return Err("its pixels are cut off".into());
    }
    let mut raster = Raster::new(width, height, [0, 0, 0, 255], scene.pixels)?;
    scene.spend(&raster);
    let color = |argb: u32| {
        let [b, g, r, a] = argb.to_le_bytes();
        [r, g, b, a]
    };
    for (y, row) in (0..height).zip(data.chunks(stride.max(1))) {
        for (x, pixel) in raster.row_mut(y).iter_mut().enumerate() {
            let at = |size: usize| row.get(x * size..).unwrap_or_default();
            *pixel = match (depth, at((depth / 8) as usize)) {
                (1 | 4 | 8, _) => {
                    let per_byte = (8 / depth) as usize;
                    let byte = row.get(x / per_byte).copied().unwrap_or(0);
                    let shift = 8 - depth as usize * (x % per_byte + 1);
                    let index = usize::from(byte) >> shift & ((1 << depth) - 1);
                    color(palette.get(index).copied().unwrap_or(0))
                }
                (16, [low, high, ..]) => {
                    let value = u16::from_le_bytes([*low, *high]);
                    // 5 bits per channel, or 6 for green.
                    let green_bits = if format & 0xFF == 6 { 6 } else { 5 };
                    let part = |shift: u32, bits: u32| {
                        let max = (1_u32 << bits) - 1;
                        ((u32::from(value) >> shift & max) * 255 / max) as u8
                    };
                    let red = part(5 + green_bits, 5);
                    [red, part(5, green_bits), part(0, 5), 255]
                }
                (24, [b, g, r, ..]) => [*r, *g, *b, 255],
                (32, [b, g, r, a, ..]) if format & PREMULTIPLIED != 0 => {
                    let whole = |v: u8| u32::from(v) * 255 / u32::from((*a).max(1));
                    let [r, g, b] = [*r, *g, *b].map(|v| whole(v).min(255) as u8);
                    [r, g, b, *a]
                }
                (32, [b, g, r, a, ..]) => {
                    let opacity = if format & ALPHA != 0 { *a } else { 255 };
                    [*r, *g, *b, opacity]
                }
                _ => return Err(format!("the pixel format {format:#x} is not supported")),
            };
        }
    }
    let file = Bitmap::Raster(raster).encode(scene);
    file.ok_or_else(|| "it cannot be stored".into())
}

fn font(bytes: &mut Bytes) -> Option<Object> {
    const MAX_NAME: usize = 64;
    bytes.u32()?;
    let size = f64::from(bytes.f32()?);
    let unit = bytes.u32()?;
    let style = bytes.u32()?;
    bytes.u32()?;
    let length = bytes.size()?.checked_mul(2)?;
    let name = wide_text(Bytes::new(bytes.take(length)?));
    let font = Font {
        family: name.into_iter().map(|(c, _)| c).take(MAX_NAME).collect(),
        height: -size.abs(),
        bold: style & 1 != 0,
        italic: style & 2 != 0,
        underline: style & 4 != 0,
        strike: style & 8 != 0,
        ..Font::default()
    };
    Some(Object::Font(font, unit))
}
