//! StarView metafiles, in which LibreOffice and OpenOffice store what embedded
//! objects look like. Follows `SvmReader` in LibreOffice's
//! `vcl/source/filter/svm/SvmReader.cxx`.

use std::io::Read;

use flate2::read::ZlibDecoder;
use foliarch_core::drawing::{
    Fill, Gradient, GradientShape, GradientStop, LabelAlign, Paint, PathCommand, Stroke,
};
use foliarch_core::word::Rgb;

use super::draw_nested;
use super::geometry::{Matrix, Point, Rect, curves, limited, point, polyline, transform};
use super::image::{self, Bitmap};
use super::pen::{self, Cap};
use super::scene::{Clip, Combine, Scene};
use super::text::{Anchor, Font, Line};
use crate::bytes::{Bytes, part};
use crate::dib::{Alpha, Source};

const SIGNATURE: &[u8] = b"VCLMTF";
/// Hundredths of a millimetre per inch and per pixel of a usual screen.
const INCH: f64 = 2540.0;
const PIXEL: f64 = INCH / 96.0;
/// Most saved states.
const MAX_SAVED: usize = 1000;

/// Types of records, from `MetaActionType`.
const PIXEL_AT: u16 = 100;
const POINT: u16 = 101;
const LINE: u16 = 102;
const RECT: u16 = 103;
const ROUND_RECT: u16 = 104;
const ELLIPSE: u16 = 105;
const ARC: u16 = 106;
const PIE: u16 = 107;
const CHORD: u16 = 108;
const POLYLINE: u16 = 109;
const POLYGON: u16 = 110;
const POLY_POLYGON: u16 = 111;
const TEXT: u16 = 112;
const TEXT_ARRAY: u16 = 113;
const STRETCH_TEXT: u16 = 114;
const BMP: u16 = 116;
const BMP_SCALE: u16 = 117;
const BMP_SCALE_PART: u16 = 118;
const BMP_EX: u16 = 119;
const BMP_EX_SCALE: u16 = 120;
const BMP_EX_SCALE_PART: u16 = 121;
const GRADIENT: u16 = 125;
const CLIP_REGION: u16 = 128;
const CLIP_TO_RECT: u16 = 129;
const CLIP_TO_REGION: u16 = 130;
const MOVE_CLIP: u16 = 131;
const LINE_COLOR: u16 = 132;
const FILL_COLOR: u16 = 133;
const TEXT_COLOR: u16 = 134;
const TEXT_FILL_COLOR: u16 = 135;
const TEXT_ALIGN: u16 = 136;
const MAP_MODE: u16 = 137;
const FONT: u16 = 138;
const PUSH: u16 = 139;
const POP: u16 = 140;
const RASTER_OPERATION: u16 = 141;
const TRANSPARENT: u16 = 142;
const EPS: u16 = 143;
const REFERENCE_POINT: u16 = 144;
const TEXT_LINE_COLOR: u16 = 145;
const FLOAT_TRANSPARENT: u16 = 147;
const GRADIENT_EX: u16 = 148;
const LAYOUT_MODE: u16 = 149;
const TEXT_LANGUAGE: u16 = 150;
const OVERLINE_COLOR: u16 = 151;
const COMMENT: u16 = 512;

pub fn is_svm(data: &[u8]) -> bool {
    data.starts_with(SIGNATURE)
}

/// What saved states restore, from `PushFlags`.
const SAVES_LINE_COLOR: u16 = 0x01;
const SAVES_FILL_COLOR: u16 = 0x02;
const SAVES_FONT: u16 = 0x04;
const SAVES_TEXT_COLOR: u16 = 0x08;
const SAVES_MAP_MODE: u16 = 0x10;
const SAVES_CLIP: u16 = 0x20;
const SAVES_TEXT_FILL_COLOR: u16 = 0x80;
const SAVES_TEXT_ALIGN: u16 = 0x100;
const SAVES_LAYOUT_MODE: u16 = 0x800;

#[derive(Clone)]
struct State {
    line: Option<Rgb>,
    fill: Option<Rgb>,
    font: Font,
    text_color: Rgb,
    text_fill: Option<Rgb>,
    anchor: Anchor,
    from_right: bool,
    align: LabelAlign,
    /// How logical coordinates become canvas units.
    map: Matrix,
    clip: Clip,
}

/// A line that is not the thinnest one.
#[derive(Default)]
struct Pen {
    width: f64,
    /// Lengths of dashes and gaps.
    dashes: Vec<f64>,
    cap: u16,
    is_hidden: bool,
}

struct Reader {
    state: State,
    saved: Vec<(u16, State)>,
    /// Whether the steps of a gradient follow the gradient itself.
    has_steps: bool,
    /// Whether all text has two bytes for each character.
    is_wide: bool,
    depth: usize,
}

/// The version of a structure and its bytes.
fn part_of<'a>(bytes: &mut Bytes<'a>) -> Option<(u16, Bytes<'a>)> {
    let (version, size) = (bytes.u16()?, bytes.size()?);
    Some((version, Bytes::new(bytes.take(size)?)))
}

/// Draws a file and returns its width and height.
pub fn read(data: &[u8], depth: usize, scene: &mut Scene) -> Result<Point, String> {
    let mut reader = Reader {
        state: State {
            line: Some(Rgb(0, 0, 0)),
            fill: Some(Rgb(255, 255, 255)),
            font: Font::default(),
            text_color: Rgb(0, 0, 0),
            text_fill: None,
            anchor: Anchor::Top,
            from_right: false,
            align: LabelAlign::Start,
            map: Matrix::IDENTITY,
            clip: Clip::default(),
        },
        saved: Vec::new(),
        has_steps: false,
        is_wide: false,
        depth,
    };
    let mut bytes = Bytes::new(data);
    let (size, count) = reader.header(&mut bytes).ok_or("its header is damaged")?;
    for _ in 0..count {
        if scene.is_full() {
            break;
        }
        let Some((kind, version, record)) = next(&mut bytes) else {
            scene.malformed("a metafile is damaged or cut off; the rest was left out");
            break;
        };
        if reader.record(kind, version, record, scene).is_none() {
            scene.malformed(format!("a metafile record of type {kind} is damaged"));
        }
    }
    Ok(size)
}

/// The next record with its type and version. The empty one has no content.
fn next<'a>(bytes: &mut Bytes<'a>) -> Option<(u16, u16, Bytes<'a>)> {
    match bytes.u16()? {
        0 => Some((0, 0, Bytes::new(&[]))),
        kind => {
            let (version, record) = part_of(bytes)?;
            Some((kind, version, record))
        }
    }
}

/// A metafile inside a record.
fn nested<'a>(bytes: &mut Bytes<'a>) -> Option<&'a [u8]> {
    let start = bytes.rest();
    if !is_svm(start) {
        return None;
    }
    bytes.skip(SIGNATURE.len())?;
    let (_, mut header) = part_of(bytes)?;
    header.skip(4)?;
    part_of(&mut header)?;
    header.skip(8)?;
    for _ in 0..header.u32()? {
        next(bytes)?;
    }
    start.get(..start.len() - bytes.rest().len())
}

impl Reader {
    /// Reads the size of the drawing and the number of records.
    fn header(&mut self, bytes: &mut Bytes) -> Option<(Point, u32)> {
        bytes.skip(SIGNATURE.len())?;
        let (_, mut header) = part_of(bytes)?;
        header.skip(4)?;
        self.state.map = self.map_mode(&mut header)?;
        let size = self.state.map.apply_distance(pair(&mut header)?);
        let is_usable = size.iter().all(|side| *side > 0.0 && side.is_finite());
        is_usable.then_some((size, header.u32()?))
    }

    /// Reads a mapping mode: the origin, the scale and the unit.
    fn map_mode(&self, bytes: &mut Bytes) -> Option<Matrix> {
        let (_, mut bytes) = part_of(bytes)?;
        let unit = bytes.i16()?;
        let origin = pair(&mut bytes)?;
        let mut scale = || {
            let [above, below] = pair(&mut bytes)?;
            Some(above / below)
        };
        let scale = [scale()?, scale()?];
        let is_plain = bytes.u8()? != 0;
        let base = match unit {
            0 => 1.0,
            1 => 10.0,
            2 => 100.0,
            3 => 1000.0,
            4 => INCH / 1000.0,
            5 => INCH / 100.0,
            6 => INCH / 10.0,
            7 => INCH,
            8 => INCH / 72.0,
            9 => INCH / 1440.0,
            _ => PIXEL,
        };
        let base = match unit {
            // Relative to the current mode.
            13 => self.state.map,
            _ => Matrix::scale(base, base),
        };
        if is_plain {
            return Some(base);
        }
        let is_usable = |scale: &f64| scale.is_finite() && *scale != 0.0 && scale.abs() < 1e5;
        let map = Matrix::shift(origin[0], origin[1]).then(&Matrix::scale(scale[0], scale[1]));
        scale.iter().all(is_usable).then(|| map.then(&base))
    }

    /// Draws a record. Returns `None` if it is damaged.
    fn record(
        &mut self,
        kind: u16,
        version: u16,
        mut bytes: Bytes,
        scene: &mut Scene,
    ) -> Option<()> {
        let bytes = &mut bytes;
        match kind {
            // The language of text and what other programs than viewers need.
            0 | TEXT_LANGUAGE | REFERENCE_POINT | TEXT_LINE_COLOR | OVERLINE_COLOR => {}
            COMMENT => {
                let length = usize::from(bytes.u16()?);
                match bytes.take(length)? {
                    b"XGRAD_SEQ_BEGIN" => self.has_steps = true,
                    b"XGRAD_SEQ_END" => self.has_steps = false,
                    _ => {}
                }
            }

            LINE_COLOR => self.state.line = switched_color(bytes)?,
            FILL_COLOR => self.state.fill = switched_color(bytes)?,
            TEXT_COLOR => self.state.text_color = color(bytes)?.unwrap_or(Rgb(0, 0, 0)),
            TEXT_FILL_COLOR => self.state.text_fill = switched_color(bytes)?,
            TEXT_ALIGN => {
                self.state.anchor = match bytes.u16()? {
                    0 => Anchor::Top,
                    1 => Anchor::Baseline,
                    _ => Anchor::Bottom,
                };
            }
            LAYOUT_MODE => {
                let mode = bytes.u32()?;
                self.state.from_right = mode & 1 != 0;
                self.state.align = match mode & 1 != 0 && mode & 4 == 0 || mode & 8 != 0 {
                    true => LabelAlign::End,
                    false => LabelAlign::Start,
                };
            }
            MAP_MODE => self.state.map = self.map_mode(bytes)?,
            FONT => (self.state.font, self.is_wide) = font(bytes)?,
            PUSH => {
                if self.saved.len() < MAX_SAVED {
                    self.saved.push((bytes.u16()?, self.state.clone()));
                }
            }
            POP => {
                if let Some((flags, saved)) = self.saved.pop() {
                    self.restore(flags, saved);
                }
            }
            RASTER_OPERATION => {
                if bytes.u16()? != 0 {
                    scene
                        .approximated("a drawing mode that mixes colours was replaced by covering");
                }
            }

            PIXEL_AT => {
                let at = pair(bytes)?;
                self.dot(at, color(bytes)?, scene);
            }
            POINT => self.dot(pair(bytes)?, self.state.line, scene),
            LINE => {
                let path = polyline(&[pair(bytes)?, pair(bytes)?]);
                let pen = match version {
                    ..2 => Pen::default(),
                    _ => pen(bytes)?,
                };
                self.path(&path, None, Some(&pen), scene);
            }
            RECT => self.outline(&rect(bytes)?.path(), scene),
            ROUND_RECT => {
                let rect = rect(bytes)?;
                let radii = [f64::from(bytes.u32()?), f64::from(bytes.u32()?)];
                self.outline(&rect.rounded(radii[0], radii[1]), scene);
            }
            ELLIPSE => self.outline(&rect(bytes)?.ellipse(), scene),
            ARC | PIE | CHORD => {
                let rect = rect(bytes)?;
                let [start, sweep] = rect.angles(pair(bytes)?, pair(bytes)?, false);
                let mut path = curves(&rect.arc(start, sweep));
                if kind == PIE {
                    let [x, y] = [rect.left + rect.right, rect.top + rect.bottom];
                    path.push(PathCommand::Line(point([x / 2.0, y / 2.0])));
                }
                if kind == ARC {
                    self.path(&path, None, Some(&Pen::default()), scene);
                } else {
                    path.push(PathCommand::Close);
                    self.outline(&path, scene);
                }
            }
            POLYLINE => {
                let mut points = points(bytes)?;
                let pen = match version {
                    ..2 => Pen::default(),
                    _ => pen(bytes)?,
                };
                let mut flags = Vec::new();
                if version >= 3 && bytes.u8()? != 0 {
                    (points, flags) = flagged_points(bytes)?;
                }
                self.path(&contour(&points, &flags, false), None, Some(&pen), scene);
            }
            POLYGON => {
                let mut points = points(bytes)?;
                let mut flags = Vec::new();
                if version >= 2 && bytes.u8()? != 0 {
                    (points, flags) = flagged_points(bytes)?;
                }
                self.outline(&contour(&points, &flags, true), scene);
            }
            POLY_POLYGON => {
                let count = usize::from(bytes.u16()?);
                let mut contours = bytes.list(count, 2, |bytes| {
                    points(bytes).map(|points| (points, Vec::new()))
                })?;
                let changes = if version < 2 { 0 } else { bytes.u16()? };
                for _ in 0..changes {
                    let index = usize::from(bytes.u16()?);
                    let new = flagged_points(bytes)?;
                    if let Some(old) = contours.get_mut(index) {
                        *old = new;
                    }
                }
                let contours = contours.iter();
                let path = contours.flat_map(|(points, flags)| contour(points, flags, true));
                self.outline(&path.collect::<Vec<_>>(), scene);
            }
            TRANSPARENT => {
                let path = poly_polygon(bytes)?;
                let opacity = 1.0 - f32::from(bytes.u16()?.min(100)) / 100.0;
                let fill = self.state.fill.map(|color| Fill {
                    opacity,
                    even_odd: true,
                    ..Fill::from(color)
                });
                self.path(&path, fill, Some(&Pen::default()), scene);
            }
            GRADIENT | GRADIENT_EX => {
                let path = match kind {
                    GRADIENT => rect(bytes)?.path(),
                    _ => poly_polygon(bytes)?,
                };
                let gradient = gradient(bytes, scene)?;
                if !self.has_steps || kind == GRADIENT {
                    let fill = Fill {
                        paint: Paint::Gradient(gradient),
                        opacity: 1.0,
                        even_odd: true,
                    };
                    self.path(&path, Some(fill), None, scene);
                }
            }

            CLIP_REGION => {
                let region = self.region(bytes)?;
                self.state.clip = Clip::default();
                if let Some(region) = region.filter(|_| bytes.u8().is_some_and(|on| on != 0)) {
                    self.clip(region, scene);
                }
            }
            CLIP_TO_RECT => {
                let path = transform(&rect(bytes)?.path(), &self.state.map);
                self.clip(Clip::new(path, false), scene);
            }
            CLIP_TO_REGION => {
                if let Some(region) = self.region(bytes)? {
                    self.clip(region, scene);
                }
            }
            MOVE_CLIP => {
                let distance = self.state.map.apply_distance(pair(bytes)?);
                self.state.clip.shift(distance, scene);
            }

            TEXT | TEXT_ARRAY | STRETCH_TEXT => self.text(kind, version, bytes, scene)?,
            BMP | BMP_SCALE | BMP_SCALE_PART | BMP_EX | BMP_EX_SCALE | BMP_EX_SCALE_PART => {
                self.bitmap(kind, bytes, scene)?;
            }
            FLOAT_TRANSPARENT => {
                let drawing = nested(bytes)?;
                let place = self.place(pair(bytes)?, pair(bytes)?);
                scene.approximated("a drawing that fades out is opaque");
                draw_nested(drawing, self.depth, &self.state.clip, &place, scene);
            }
            EPS => {
                // The PostScript file, which has a drawing as its substitute.
                let (_, mut link) = part_of(bytes)?;
                link.skip(2)?;
                bytes.skip(link.size()?)?;
                let place = self.place(pair(bytes)?, pair(bytes)?);
                draw_nested(nested(bytes)?, self.depth, &self.state.clip, &place, scene);
            }
            kind => scene.unknown("StarView metafile", kind.into()),
        }
        Some(())
    }

    /// Goes back to a saved state as far as its flags say.
    fn restore(&mut self, flags: u16, saved: State) {
        let state = &mut self.state;
        let has = |flag: u16| flags & flag != 0;
        if has(SAVES_LINE_COLOR) {
            state.line = saved.line;
        }
        if has(SAVES_FILL_COLOR) {
            state.fill = saved.fill;
        }
        if has(SAVES_FONT) {
            state.font = saved.font;
        }
        if has(SAVES_TEXT_COLOR) {
            state.text_color = saved.text_color;
        }
        if has(SAVES_MAP_MODE) {
            state.map = saved.map;
        }
        if has(SAVES_CLIP) {
            state.clip = saved.clip;
        }
        if has(SAVES_TEXT_FILL_COLOR) {
            state.text_fill = saved.text_fill;
        }
        if has(SAVES_TEXT_ALIGN) {
            state.anchor = saved.anchor;
        }
        if has(SAVES_LAYOUT_MODE) {
            (state.from_right, state.align) = (saved.from_right, saved.align);
        }
    }

    /// Fills and strokes an outline with the current colours.
    fn outline(&self, path: &[PathCommand], scene: &mut Scene) {
        let fill = self.state.fill.map(|color| Fill {
            even_odd: true,
            ..Fill::from(color)
        });
        self.path(path, fill, Some(&Pen::default()), scene);
    }

    /// Draws a path in logical units.
    fn path(&self, path: &[PathCommand], fill: Option<Fill>, pen: Option<&Pen>, scene: &mut Scene) {
        let clip = &self.state.clip;
        let path = transform(path, &self.state.map);
        let pen = pen.filter(|pen| !pen.is_hidden);
        let Some((pen, color)) = pen.zip(self.state.line) else {
            return scene.path(clip, path, fill, None);
        };
        let [scale, _] = self.state.map.scales();
        let width = Some(pen.width * scale).filter(|width| *width >= 0.5);
        let width = width.unwrap_or(0.0);
        let stroke = Some(Stroke::solid(color, limited(width)));
        let line = match pen.dashes.is_empty() {
            true => {
                scene.path(clip, path.clone(), fill, stroke);
                path
            }
            false => {
                let dashes: Vec<f64> = pen.dashes.iter().map(|length| length * scale).collect();
                let dashed = pen::dashed(&path, &dashes, scene);
                scene.path(clip, path, fill, None);
                scene.path(clip, dashed.clone(), None, stroke);
                dashed
            }
        };
        let cap = match pen.cap {
            1 => Cap::Round,
            2 => Cap::Square,
            _ => return,
        };
        let caps = pen::caps(&line, [&cap, &cap], width);
        scene.path(clip, caps, Some(color.into()), None);
    }

    fn dot(&self, at: Point, color: Option<Rgb>, scene: &mut Scene) {
        let [x, y] = self.state.map.apply(at);
        let dot = Rect::sized([x, y, PIXEL, PIXEL]);
        scene.path(&self.state.clip, dot.path(), color.map(Fill::from), None);
    }

    fn clip(&mut self, new: Clip, scene: &mut Scene) {
        self.state.clip.combine_in(scene, new, Combine::Intersect);
    }

    /// Reads a region; the inner `None` stands for everything.
    fn region(&self, bytes: &mut Bytes) -> Option<Option<Clip>> {
        let (version, mut bytes) = part_of(bytes)?;
        let bytes = &mut bytes;
        bytes.skip(2)?;
        match bytes.u16()? {
            0 => return Some(None),
            1 => return Some(Some(Clip::nothing())),
            _ => {}
        }
        let mut path = Vec::new();
        let mut rows = [0.0; 2];
        loop {
            match bytes.u16()? {
                0 => rows = pair(bytes)?,
                1 => {
                    let [left, right] = pair(bytes)?;
                    // The last row and column belong to the region.
                    let part = Rect::new(left, rows[0], right + 1.0, rows[1] + 1.0);
                    path.extend(part.path());
                }
                _ => break,
            }
        }
        let is_exact = version >= 2 && bytes.u8()? != 0;
        if is_exact {
            path = poly_polygon(bytes)?;
        }
        let path = transform(&path, &self.state.map);
        Some(Some(Clip::new(path, is_exact)))
    }

    fn text(&self, kind: u16, version: u16, bytes: &mut Bytes, scene: &mut Scene) -> Option<()> {
        let at = pair(bytes)?;
        let old = match self.is_wide {
            true => {
                let length = bytes.size()?;
                bytes.list(length, 2, Bytes::u16)?
            }
            false => {
                let length = usize::from(bytes.u16()?);
                let text = bytes.take(length)?;
                let (text, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(text);
                text.encode_utf16().collect()
            }
        };
        let total = match kind {
            STRETCH_TEXT => Some(f64::from(bytes.u32()?)),
            _ => None,
        };
        let (start, count) = (usize::from(bytes.u16()?), usize::from(bytes.u16()?));
        // Distances of the ends of the characters from the start.
        let ends = match kind {
            TEXT_ARRAY => {
                let count = bytes.size()?;
                bytes.list(count, 4, Bytes::i32)?
            }
            _ => Vec::new(),
        };
        let units: Vec<u16> = match version {
            ..2 => old,
            _ => {
                let length = usize::from(bytes.u16()?);
                bytes.list(length, 2, Bytes::u16)?
            }
        };
        let units = units.get(start.min(units.len())..).unwrap_or_default();
        let units = units.get(..count).unwrap_or(units);

        let font = &self.state.font;
        let natural = |c: char| font.natural_width(c) * font.size();
        let has_ends = !ends.is_empty() && ends.len() >= units.len();
        let mut text = Vec::new();
        let (mut index, mut before) = (0, 0.0);
        for c in char::decode_utf16(units.iter().copied()) {
            let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
            index += c.len_utf16();
            let end = ends.get(index.saturating_sub(1)).copied().map(f64::from);
            let end = end.filter(|_| has_ends);
            text.push((c, end.map(|end| end - before)));
            before = end.unwrap_or(before);
        }
        if let Some(total) = total {
            let sum: f64 = text.iter().map(|(c, _)| natural(*c)).sum();
            for (c, width) in &mut text {
                *width = (sum > 0.0).then(|| natural(*c) / sum * total);
            }
        }
        let line = Line {
            font,
            text,
            align: self.state.align,
            anchor: self.state.anchor,
            color: self.state.text_color,
            background: self.state.text_fill,
            from_right: self.state.from_right,
            at: self.state.map.apply(at),
            angle: -font.angle,
            scale: self.state.map.scales(),
        };
        line.draw(&self.state.clip, scene);
        Some(())
    }

    /// The transformation of the unit square to a place in logical units.
    fn place(&self, [x, y]: Point, [width, height]: Point) -> Matrix {
        Matrix([width, 0.0, 0.0, height, x, y]).then(&self.state.map)
    }

    fn bitmap(&self, kind: u16, bytes: &mut Bytes, scene: &mut Scene) -> Option<()> {
        let bitmap = match kind {
            BMP | BMP_SCALE | BMP_SCALE_PART => dib(bytes, scene)?,
            _ => masked(bytes, scene)?,
        };
        let at = pair(bytes)?;
        let (data, size) = bitmap?.encode(scene)?;
        let (place, from) = match kind {
            BMP | BMP_EX => {
                let [x, y] = self.state.map.apply(at);
                let [width, height] = size.map(|side| f64::from(side) * PIXEL);
                (Matrix([width, 0.0, 0.0, height, x, y]), None)
            }
            BMP_SCALE | BMP_EX_SCALE => (self.place(at, pair(bytes)?), None),
            _ => {
                let place = self.place(at, pair(bytes)?);
                let ([x, y], [width, height]) = (pair(bytes)?, pair(bytes)?);
                (place, Some([x, y, width, height]))
            }
        };
        image::draw(&self.state.clip, &place, from, size, data, scene);
        Some(())
    }
}

/// A point or a size.
fn pair(bytes: &mut Bytes) -> Option<Point> {
    Some([f64::from(bytes.i32()?), f64::from(bytes.i32()?)])
}

/// A rectangle, which is empty if one of its last two edges has a certain
/// value.
fn rect(bytes: &mut Bytes) -> Option<Rect> {
    const EMPTY: f64 = -32767.0;
    let ([left, top], [right, bottom]) = (pair(bytes)?, pair(bytes)?);
    Some(match right == EMPTY || bottom == EMPTY {
        true => Rect::new(left, top, left, top),
        false => Rect::new(left, top, right, bottom),
    })
}

/// A colour, unless it is invisible.
fn color(bytes: &mut Bytes) -> Option<Option<Rgb>> {
    let [b, g, r, transparency] = bytes.u32()?.to_le_bytes();
    Some((transparency < 255).then_some(Rgb(r, g, b)))
}

/// A colour with a sign whether it is used.
fn switched_color(bytes: &mut Bytes) -> Option<Option<Rgb>> {
    let color = color(bytes)?;
    Some(color.filter(|_| bytes.u8().is_some_and(|on| on != 0)))
}

/// A colour with 16 bits per channel, or black for one that only has a name.
fn wide_color(bytes: &mut Bytes) -> Option<Rgb> {
    const HAS_CHANNELS: u16 = 0x8000;
    if bytes.u16()? & HAS_CHANNELS == 0 {
        return Some(Rgb(0, 0, 0));
    }
    let mut channel = || bytes.u16().map(|value| (value >> 8) as u8);
    Some(Rgb(channel()?, channel()?, channel()?))
}

fn points(bytes: &mut Bytes) -> Option<Vec<Point>> {
    let count = usize::from(bytes.u16()?);
    bytes.list(count, 8, pair)
}

/// Points of which some control curves, with the kind of each.
fn flagged_points(bytes: &mut Bytes) -> Option<(Vec<Point>, Vec<u8>)> {
    let (_, mut bytes) = part_of(bytes)?;
    let points = points(&mut bytes)?;
    let flags = match bytes.u8()? {
        0 => Vec::new(),
        _ => bytes.take(points.len())?.to_vec(),
    };
    Some((points, flags))
}

fn poly_polygon(bytes: &mut Bytes) -> Option<Vec<PathCommand>> {
    let count = usize::from(bytes.u16()?);
    let contours = bytes.list(count, 2, points)?;
    let contours = contours.iter();
    Some(
        contours
            .flat_map(|points| contour(points, &[], true))
            .collect(),
    )
}

/// The path through points. Two control points in a row belong to a curve.
fn contour(points: &[Point], flags: &[u8], is_closed: bool) -> Vec<PathCommand> {
    const CONTROL: u8 = 2;
    let Some(start) = points.first() else {
        return Vec::new();
    };
    let is_control = |index: usize| flags.get(index) == Some(&CONTROL);
    let mut path = vec![PathCommand::Move(point(*start))];
    let mut index = 1;
    while let Some(next) = points.get(index) {
        if is_control(index)
            && is_control(index + 1)
            && let Some(second) = points.get(index + 1)
        {
            let end = points.get(index + 2).unwrap_or(start);
            path.push(PathCommand::Curve(
                point(*next),
                point(*second),
                point(*end),
            ));
            index += 3;
        } else {
            path.push(PathCommand::Line(point(*next)));
            index += 1;
        }
    }
    if is_closed {
        path.push(PathCommand::Close);
    }
    path
}

fn pen(bytes: &mut Bytes) -> Option<Pen> {
    const NONE: u16 = 0;
    const DASHED: u16 = 2;
    let (version, mut bytes) = part_of(bytes)?;
    let length = |bytes: &mut Bytes| Some(f64::from(bytes.i32()?.max(0)));
    let style = bytes.u16()?;
    let mut pen = Pen {
        width: length(&mut bytes)?,
        is_hidden: style == NONE,
        ..Pen::default()
    };
    if version >= 2 {
        let dashes = [bytes.u16()?.into(), length(&mut bytes)?];
        let dots = [bytes.u16()?.into(), length(&mut bytes)?];
        let distance = length(&mut bytes)?;
        if style == DASHED {
            /// Most dashes or dots before they repeat.
            const MOST: f64 = 16.0;
            for [count, length] in [dashes, dots] {
                for _ in 0..count.min(MOST) as usize {
                    pen.dashes.extend([length, distance]);
                }
            }
        }
    }
    if version >= 4 {
        bytes.skip(2)?;
        pen.cap = bytes.u16()?;
    }
    Some(pen)
}

/// Reads a font, and whether its text has two bytes for each character.
fn font(bytes: &mut Bytes) -> Option<(Font, bool)> {
    const WIDE: u16 = 0xFFFF;
    const BOLDER_THAN_MEDIUM: u16 = 7;
    let (_, mut bytes) = part_of(bytes)?;
    let mut name = || {
        let length = usize::from(bytes.u16()?);
        let (name, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes.take(length)?);
        Some(name.into_owned())
    };
    let family = name()?;
    name()?;
    let [width, height] = pair(&mut bytes)?;
    let is_wide = bytes.u16()? == WIDE;
    // The family and the pitch.
    bytes.skip(4)?;
    let [weight, underline, strike, italic] =
        [bytes.u16()?, bytes.u16()?, bytes.u16()?, bytes.u16()?];
    // The language and the width.
    bytes.skip(4)?;
    let angle = f64::from(bytes.i16()?) / 10.0;
    // Lines that are not known count as none.
    let is_drawn = |line: u16, unknown: u16| line != 0 && line != unknown;
    let font = Font {
        // Others stand in for the first one.
        family: family.split(';').next().unwrap_or_default().to_owned(),
        // A negative height is the size of the font itself.
        height: -height.abs(),
        width,
        angle,
        bold: weight >= BOLDER_THAN_MEDIUM,
        italic: is_drawn(italic, 3),
        underline: is_drawn(underline, 4),
        strike: is_drawn(strike, 3),
        charset: 0,
    };
    Some((font, is_wide))
}

fn gradient(bytes: &mut Bytes, scene: &mut Scene) -> Option<Gradient> {
    let (_, mut bytes) = part_of(bytes)?;
    let style = bytes.u16()?;
    let colors = [wide_color(&mut bytes)?, wide_color(&mut bytes)?];
    let mut value = || bytes.u16().map(f32::from);
    let angle = value()? / 10.0;
    let mut share = || Some((value()? / 100.0).clamp(0.0, 1.0));
    let (border, center) = (share()?, [share()?, share()?]);
    let strengths = [share()?, share()?];
    let stop = |position: f32, index: usize| {
        let Rgb(r, g, b) = colors[index];
        let part = |v: u8| (f32::from(v) * strengths[index]).round() as u8;
        GradientStop {
            position,
            color: Rgb(part(r), part(g), part(b)),
            opacity: 1.0,
        }
    };
    let turned = GradientShape::Linear(90.0 - angle);
    let (stops, shape) = match style {
        0 => (vec![stop(0.0, 0), stop(border, 0), stop(1.0, 1)], turned),
        1 => {
            let half = border / 2.0;
            let stops = vec![
                stop(0.0, 0),
                stop(half, 0),
                stop(0.5, 1),
                stop(1.0 - half, 0),
                stop(1.0, 0),
            ];
            (stops, turned)
        }
        _ => {
            if style != 2 {
                scene.approximated("a gradient in the form of a box or an ellipse is round");
            }
            // From the middle outwards.
            let stops = vec![stop(0.0, 1), stop(1.0 - border, 0), stop(1.0, 0)];
            (stops, GradientShape::Radial(center))
        }
    };
    Some(Gradient { stops, shape })
}

/// Reads a bitmap with the header of a BMP file. The outer `None` means that
/// its end is not known, the inner one that it cannot be drawn.
fn dib(bytes: &mut Bytes, scene: &mut Scene) -> Option<Option<Bitmap>> {
    const FILE_HEADER: usize = 14;
    /// Compression with zlib, which only LibreOffice knows.
    const ZLIB: u32 = 0x0100_4453;
    let data = bytes.rest();
    if !data.starts_with(b"BM") {
        return None;
    }
    let number = |at: usize| Bytes::new(part(data, at, 4)).u32();
    let start = usize::try_from(number(10)?).ok()?;
    let header_size = usize::try_from(number(FILE_HEADER)?).ok()?;
    let compression = number(FILE_HEADER + 16)?;
    let header = data.get(FILE_HEADER..)?;
    let mut unpacked = Vec::new();
    let source = |header, bits| Source {
        header,
        bits,
        palette: None,
        alpha: Alpha::Declared,
    };
    if compression == ZLIB {
        bytes.skip(FILE_HEADER + header_size)?;
        let (packed_size, size, method) = (bytes.size()?, bytes.u32()?, bytes.u32()?);
        let packed = bytes.take(packed_size)?;
        // Colours and pixels, of which none takes more than four bytes.
        let limit = scene.pixels.saturating_mul(4).saturating_add(1024);
        unpacked.extend_from_slice(header.get(..header_size)?);
        unpacked
            .get_mut(16..20)?
            .copy_from_slice(&method.to_le_bytes());
        let reader = ZlibDecoder::new(packed);
        // What can be read of damaged data still shows.
        let _ = reader
            .take(limit.min(size.into()))
            .read_to_end(&mut unpacked);
        return Some(Bitmap::read(&source(&unpacked, None), scene));
    }
    let depth = u64::from(Bytes::new(part(data, FILE_HEADER + 14, 2)).u16()?);
    let (width, height) = (number(FILE_HEADER + 4)?, number(FILE_HEADER + 8)?);
    let length = match compression {
        1 | 2 => number(FILE_HEADER + 20)?.into(),
        _ => {
            let row = (u64::from(width) * depth).div_ceil(32) * 4;
            row.checked_mul(u64::from((height as i32).unsigned_abs()))?
        }
    };
    let end = start.checked_add(usize::try_from(length).ok()?)?;
    let bits = data.get(start..end)?;
    bytes.skip(end)?;
    Some(Bitmap::read(&source(header, Some(bits)), scene))
}

/// Reads a bitmap that a mask or a transparent colour can follow.
fn masked(bytes: &mut Bytes, scene: &mut Scene) -> Option<Option<Bitmap>> {
    const MAGIC: [u32; 2] = [0x2509_1962, 0xACB2_0201];
    let mut bitmap = dib(bytes, scene)?;
    let mut ahead = *bytes;
    if ahead.u32() != Some(MAGIC[0]) || ahead.u32() != Some(MAGIC[1]) {
        return Some(bitmap);
    }
    *bytes = ahead;
    match bytes.u8()? {
        1 => {
            let hidden = wide_color(bytes)?;
            if let Some(Bitmap::Raster(raster)) = &mut bitmap {
                raster.map(|[r, g, b, a]| [r, g, b, if Rgb(r, g, b) == hidden { 0 } else { a }]);
            }
        }
        2 => {
            let mask = dib(bytes, scene)?;
            if let (Some(Bitmap::Raster(image)), Some(Bitmap::Raster(mask))) = (&bitmap, &mask)
                && let Some(joined) = image::join(mask, image, false)
            {
                bitmap = Some(Bitmap::Raster(joined));
            }
        }
        _ => {}
    }
    Some(bitmap)
}
