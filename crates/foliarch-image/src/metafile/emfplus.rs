//! EMF+ records, which GDI+ stores in the comments of enhanced metafiles.
//! They follow `EmfPlusHelperData` in LibreOffice's
//! `drawinglayer/source/tools/emfphelperdata.cxx`.

use std::collections::HashMap;
use std::f64::consts::TAU;

use foliarch_core::drawing::{
    Fill, Gradient, GradientShape, GradientStop, LabelAlign, Paint, PathCommand,
    Picture as FillPicture, Stroke,
};
use foliarch_core::word::Rgb;

use super::emf::{self, matrix};
use super::geometry::{Matrix, Point, Rect, curves, limited, polygon, polyline, spline, transform};
use super::objects::{
    Brush, Format, Ink, Linear, Object, Pen, Picture, Repeat, Texture, color_at, four, points,
};
use super::scene::{Clip, Combine, Scene};
use super::text::{Anchor, Font, Line};
use super::{image, pen};
use crate::bytes::Bytes;

/// Set if a record holds a colour instead of the number of a brush.
const COLOR: u16 = 0x8000;
/// Set if an object continues in the next record.
const CONTINUES: u16 = 0x8000;
/// Set if coordinates have 16 bits.
const SHORT: u16 = 0x4000;
/// Set if a transformation comes after the current one, if a line returns to
/// its start, or if an area counts by the direction of its outline.
const OPTION: u16 = 0x2000;
/// Most saved states.
const MAX_SAVED: usize = 1000;

#[derive(Clone)]
struct State {
    world: Matrix,
    page: [f64; 2],
    clip: Clip,
}

/// Plays EMF+ records.
pub struct Player {
    state: State,
    /// Canvas units per pixel.
    pixel: Point,
    /// Position of the canvas on the device.
    origin: Point,
    dots_per_inch: f64,
    objects: HashMap<u16, Object>,
    /// States by number, and whether they belong to containers.
    saved: HashMap<(u32, bool), State>,
    /// Flags, total size and content of an object in several records.
    unfinished: Option<(u16, usize, Vec<u8>)>,
    depth: usize,
}

impl Player {
    pub fn new(pixel: Point, origin: Point, depth: usize) -> Self {
        Self {
            state: State {
                world: Matrix::IDENTITY,
                page: [1.0; 2],
                clip: Clip::default(),
            },
            pixel,
            origin,
            dots_per_inch: 2540.0 / pixel[0],
            objects: HashMap::new(),
            saved: HashMap::new(),
            unfinished: None,
            depth,
        }
    }

    /// Plays the records of a comment. Returns whether the last one leaves
    /// drawing to EMF records.
    pub fn play(&mut self, data: &[u8], scene: &mut Scene) -> bool {
        const GET_DC: u16 = 0x4004;
        let mut leaves = false;
        let mut rest = data;
        while !rest.is_empty() && !scene.is_full() {
            let mut bytes = Bytes::new(rest);
            let header = (|| {
                let (kind, flags) = (bytes.u16()?, bytes.u16()?);
                let (size, length) = (bytes.size()?, bytes.size()?);
                let content = bytes.take(length)?;
                Some((kind, flags, content, rest.get(size.max(12)..)?))
            })();
            let Some((kind, flags, content, next)) = header else {
                scene.malformed("a damaged record of a metafile was left out");
                break;
            };
            leaves = kind == GET_DC;
            if self.record(kind, flags, content, scene).is_none() {
                scene.malformed("a damaged record of a metafile was left out");
            }
            rest = next;
        }
        leaves
    }

    /// Maps world coordinates to the canvas, like
    /// `EmfPlusHelperData::mappingChanged`.
    fn matrix(&self) -> Matrix {
        let [x, y] = self.state.page;
        let page = Matrix::scale(x * self.pixel[0], y * self.pixel[1]);
        let origin = Matrix::shift(-self.origin[0], -self.origin[1]);
        self.state.world.then(&page).then(&origin)
    }

    /// Converts a length to pixels.
    fn pixels(&self, value: f64, unit: u32) -> f64 {
        value
            * match unit {
                3 => self.dots_per_inch / 72.0,
                4 => self.dots_per_inch,
                5 => self.dots_per_inch / 300.0,
                6 => self.dots_per_inch / 25.4,
                _ => 1.0,
            }
    }

    /// Plays one record. Returns `None` if it is cut off.
    fn record(&mut self, kind: u16, flags: u16, content: &[u8], scene: &mut Scene) -> Option<()> {
        let mut data = Bytes::new(content);
        let bytes = &mut data;
        if kind == 0x4008 {
            return self.object(flags, content, scene);
        }
        match kind {
            // Header, end, comments, `GetDC`, other formats and settings for
            // the quality.
            0x4001 => {
                bytes.skip(8)?;
                let dots = bytes.u32()?;
                if (10..=10_000).contains(&dots) {
                    self.dots_per_inch = f64::from(dots);
                }
            }
            0x4002..=0x4007 | 0x401D..=0x4024 | 0x4039 => {}
            0x4009 => {
                // Clearing an area with white paper below changes nothing.
                let ink = Ink::new(bytes.u32()?);
                if ink.color != Rgb(255, 255, 255) && ink.opacity > 0.0 {
                    scene.dropped("filling the whole area with a colour was left out");
                }
            }
            0x400A | 0x400B => {
                let is_fill = kind == 0x400A;
                let brush = is_fill.then(|| bytes.u32()).flatten();
                let count = bytes.size()?;
                let size = if flags & SHORT != 0 { 8 } else { 16 };
                let rects = bytes.list(count, size, |bytes| rect(bytes, flags))?;
                for rect in rects {
                    self.shape(&rect.path(), flags, brush, false, scene);
                }
            }
            0x400C => {
                let brush = bytes.u32()?;
                let path = polygon(&counted_points(bytes, flags)?);
                self.shape(&path, flags, Some(brush), flags & OPTION != 0, scene);
            }
            0x400D => {
                let points = counted_points(bytes, flags)?;
                let path = match flags & OPTION {
                    0 => polyline(&points),
                    _ => polygon(&points),
                };
                self.shape(&path, flags, None, false, scene);
            }
            0x400E | 0x400F => {
                let brush = (kind == 0x400E).then(|| bytes.u32()).flatten();
                let path = rect(bytes, flags)?.ellipse();
                self.shape(&path, flags, brush, false, scene);
            }
            0x4010..=0x4012 => {
                let brush = (kind == 0x4010).then(|| bytes.u32()).flatten();
                let start = f64::from(bytes.f32()?).to_radians();
                let sweep = f64::from(bytes.f32()?).to_radians();
                let rect = rect(bytes, flags)?;
                let arc = rect.arc(start % TAU, sweep);
                let path = match kind {
                    0x4012 => curves(&arc),
                    _ => emf::sector(&arc, &rect, true),
                };
                self.shape(&path, flags, brush, false, scene);
            }
            0x4013 => {
                let brush = bytes.u32()?;
                if let Some(Object::Region(region)) = self.get(flags) {
                    let matrix = self.matrix();
                    let region = region.clone().clip(&matrix, scene);
                    let clip = self.state.clip.clone();
                    self.combine_clip(region, Combine::Intersect, scene);
                    // The region limits a rectangle around everything.
                    const FAR: f64 = 1e6;
                    let all = Rect::new(-FAR, -FAR, FAR, FAR).path();
                    self.fill(all, flags, brush, true, scene);
                    self.state.clip = clip;
                }
            }
            0x4014 | 0x4015 => {
                let number = bytes.u32()?;
                if let Some(Object::Path(path, winding)) = self.get(flags) {
                    let (path, winding) = (path.clone(), *winding);
                    match kind {
                        0x4014 => self.shape(&path, flags, Some(number), winding, scene),
                        _ => self.shape(&path, number as u16 & 0xFF, None, winding, scene),
                    }
                }
            }
            0x4016 | 0x4017 => {
                let brush = (kind == 0x4016).then(|| bytes.u32()).flatten();
                let tension = f64::from(bytes.f32()?);
                let path = spline(&counted_points(bytes, flags)?, tension, true);
                self.shape(&path, flags, brush, flags & OPTION != 0, scene);
            }
            0x4018 => {
                let tension = f64::from(bytes.f32()?);
                let (first, count) = (bytes.size()?, bytes.size()?);
                let points = counted_points(bytes, flags)?;
                let mut path = spline(&points, tension, false);
                // Only a part of the curves shows.
                path.truncate(first.saturating_add(count).saturating_add(1));
                if first > 0 {
                    path.drain(..first.min(path.len()));
                    if let (Some(step), Some(start)) = (path.first_mut(), points.get(first)) {
                        *step = PathCommand::Move(super::geometry::point(*start));
                    }
                }
                self.shape(&path, flags, None, false, scene);
            }
            0x4019 => {
                let path = curves(&counted_points(bytes, flags)?);
                self.shape(&path, flags, None, false, scene);
            }
            0x401A | 0x401B => {
                bytes.skip(4 + 4)?;
                let from = four(bytes)?;
                let place = match kind {
                    0x401A => {
                        let rect = rect(bytes, flags)?;
                        Matrix([rect.width(), 0.0, 0.0, rect.height(), rect.left, rect.top])
                    }
                    _ => {
                        let points = counted_points(bytes, flags)?;
                        let [a, b, c, ..] = *points.as_slice() else {
                            return None;
                        };
                        Matrix([
                            b[0] - a[0],
                            b[1] - a[1],
                            c[0] - a[0],
                            c[1] - a[1],
                            a[0],
                            a[1],
                        ])
                    }
                };
                self.image(flags, from, &place.then(&self.matrix()), scene);
            }
            0x401C => self.string(bytes, flags, scene)?,
            0x4036 => self.driver_string(bytes, flags, scene)?,

            0x4025 => self.save(bytes.u32()?, false),
            0x4026 => self.restore(bytes.u32()?, false),
            0x4027 => {
                let (to, from) = (four(bytes)?, four(bytes)?);
                self.save(bytes.u32()?, true);
                let unit = self.pixels(1.0, u32::from(flags & 0xFF));
                let [x, y] = [to[2] / from[2], to[3] / from[3]].map(|scale| scale * unit);
                let inner = Matrix::shift(-from[0], -from[1])
                    .then(&Matrix::scale(x, y))
                    .then(&Matrix::shift(to[0] * unit, to[1] * unit));
                self.set_world(inner.then(&self.state.world));
            }
            0x4028 => self.save(bytes.u32()?, true),
            0x4029 => self.restore(bytes.u32()?, true),

            0x402A => self.set_world(matrix(bytes)?),
            0x402B => self.state.world = Matrix::IDENTITY,
            0x402C => self.modify_world(matrix(bytes)?, flags),
            0x402D => {
                let shift = Matrix::shift(f64::from(bytes.f32()?), f64::from(bytes.f32()?));
                self.modify_world(shift, flags);
            }
            0x402E => {
                let scale = Matrix::scale(f64::from(bytes.f32()?), f64::from(bytes.f32()?));
                self.modify_world(scale, flags);
            }
            0x402F => {
                let (sin, cos) = f64::from(bytes.f32()?).to_radians().sin_cos();
                self.modify_world(Matrix([cos, sin, -sin, cos, 0.0, 0.0]), flags);
            }
            0x4030 => {
                // Some programs leave out the scale.
                let scale = f64::from(bytes.f32().unwrap_or(1.0));
                let scale = self.pixels(scale, u32::from(flags & 0xFF));
                if scale > 0.0 && scale < 1e9 {
                    self.state.page = [scale; 2];
                }
            }

            0x4031 => self.state.clip = Clip::default(),
            0x4032 => {
                let path = Rect::sized(four(bytes)?).path();
                let clip = Clip::new(transform(&path, &self.matrix()), false);
                self.combine_clip(clip, combine(flags), scene);
            }
            0x4033 => {
                if let Some(Object::Path(path, winding)) = self.get(flags)
                    && scene.charge(path.len())
                {
                    let clip = Clip::new(transform(path, &self.matrix()), !winding);
                    self.combine_clip(clip, combine(flags), scene);
                }
            }
            0x4034 => {
                if let Some(Object::Region(region)) = self.get(flags) {
                    let matrix = self.matrix();
                    let clip = region.clone().clip(&matrix, scene);
                    self.combine_clip(clip, combine(flags), scene);
                }
            }
            0x4035 => {
                let distance = [f64::from(bytes.f32()?), f64::from(bytes.f32()?)];
                let [x, y] = self.matrix().apply_distance(distance);
                self.state.clip.shift([x, y], scene);
            }
            0x403A => scene.approximated("a clip region for remote sessions is ignored"),
            0x4038 => scene.approximated("effects on the images of a metafile are ignored"),
            _ => scene.unknown("EMF+", kind.into()),
        }
        Some(())
    }

    // State.

    fn set_world(&mut self, world: Matrix) {
        if world.0.iter().all(|v| v.is_finite() && v.abs() < 1e12) {
            self.state.world = world;
        }
    }

    fn modify_world(&mut self, matrix: Matrix, flags: u16) {
        self.set_world(match flags & OPTION {
            0 => matrix.then(&self.state.world),
            _ => self.state.world.then(&matrix),
        });
    }

    fn save(&mut self, number: u32, is_container: bool) {
        if self.saved.len() < MAX_SAVED {
            self.saved
                .insert((number, is_container), self.state.clone());
        }
    }

    fn restore(&mut self, number: u32, is_container: bool) {
        if let Some(state) = self.saved.get(&(number, is_container)) {
            self.state = state.clone();
        }
    }

    fn combine_clip(&mut self, clip: Clip, mode: Combine, scene: &mut Scene) {
        self.state.clip.combine_in(scene, clip, mode);
    }

    // Objects.

    fn get(&self, flags: u16) -> Option<&Object> {
        self.objects.get(&(flags & 0xFF))
    }

    fn object(&mut self, flags: u16, content: &[u8], scene: &mut Scene) -> Option<()> {
        let identity = flags & !CONTINUES;
        let is_part = flags & CONTINUES != 0;
        let unfinished = self.unfinished.take();
        let mut unfinished = unfinished.filter(|(id, ..)| *id == identity);
        if !is_part && unfinished.is_none() {
            return self.store(identity, content, scene);
        }
        let mut bytes = Bytes::new(content);
        let total = bytes.size()?;
        let (_, _, data) = unfinished.get_or_insert((identity, total, Vec::new()));
        data.extend_from_slice(bytes.rest());
        match unfinished {
            Some((_, total, data)) if data.len() >= total || !is_part => {
                self.store(identity, &data, scene)
            }
            unfinished => {
                self.unfinished = unfinished;
                Some(())
            }
        }
    }

    fn store(&mut self, flags: u16, content: &[u8], scene: &mut Scene) -> Option<()> {
        let object = Object::read(flags >> 8, &mut Bytes::new(content), scene);
        match object.clone().flatten() {
            Some(object) => self.objects.insert(flags & 0xFF, object),
            None => self.objects.remove(&(flags & 0xFF)),
        };
        object.map(|_| ())
    }

    // Outlines.

    /// Fills a path in world coordinates with a brush, or strokes it with the
    /// pen that the flags name.
    fn shape(
        &mut self,
        path: &[PathCommand],
        flags: u16,
        brush: Option<u32>,
        winding: bool,
        scene: &mut Scene,
    ) {
        if !scene.charge(path.len()) {
            return;
        }
        let on_canvas = transform(path, &self.matrix());
        match brush {
            Some(brush) => self.fill(on_canvas, flags, brush, winding, scene),
            None => {
                if let Some(Object::Pen(pen)) = self.get(flags) {
                    self.stroke(on_canvas, pen, scene);
                }
            }
        }
    }

    fn stroke(&self, path: Vec<PathCommand>, pen: &Pen, scene: &mut Scene) {
        let ink = match &pen.brush {
            Brush::Solid(ink) => *ink,
            brush => {
                scene.approximated("a line with several colours is drawn in one");
                plain_ink(brush)
            }
        };
        if ink.opacity <= 0.0 {
            return;
        }
        let [_, scale] = self.matrix().scales();
        // The unit of a page needs no conversion: the matrix has its scale.
        let width = self.pixels(pen.width.abs(), pen.unit) * scale;
        let stroke = Stroke {
            opacity: limited(ink.opacity),
            dash: pen.dash.into(),
            ..Stroke::solid(ink.color, limited(width))
        };
        let [start, end] = &pen.caps;
        let caps = pen::caps(&path, [start, end], width);
        let fill = Fill {
            opacity: limited(ink.opacity),
            ..Fill::from(ink.color)
        };
        let path = match pen.dashes.as_slice() {
            [] => path,
            dashes => {
                let dashes: Vec<f64> = dashes.iter().map(|length| length * width).collect();
                pen::dashed(&path, &dashes, scene)
            }
        };
        scene.path(&self.state.clip, path, None, Some(stroke));
        scene.path(&self.state.clip, caps, Some(fill), None);
    }

    fn fill(
        &self,
        path: Vec<PathCommand>,
        flags: u16,
        brush: u32,
        winding: bool,
        scene: &mut Scene,
    ) {
        let solid = |ink: Ink| Fill {
            paint: Paint::Solid(ink.color),
            opacity: limited(ink.opacity),
            even_odd: !winding,
        };
        let clip = &self.state.clip;
        let brush = match flags & COLOR {
            0 => match self.get(brush as u16) {
                Some(Object::Brush(brush)) => brush,
                _ => return,
            },
            _ => &Brush::Solid(Ink::new(brush)),
        };
        let fill = match brush {
            Brush::Solid(ink) if ink.opacity <= 0.0 => return,
            Brush::Solid(ink) => solid(*ink),
            Brush::Hatch(style, lines, rest) => match hatch_share(*style) {
                // Dots of different density look like a mixed colour.
                Some(share) => solid(rest.mix(*lines, share)),
                None => {
                    if rest.opacity > 0.0 {
                        scene.path(clip, path.clone(), Some(solid(*rest)), None);
                    }
                    if *style > 5 {
                        scene.approximated("a pattern of lines was replaced by a similar one");
                    }
                    let style = hatch_direction(*style);
                    pen::hatch(clip, &path, !winding, style, lines.color, scene);
                    return;
                }
            },
            Brush::Texture(texture) => return self.texture(texture, &path, !winding, scene),
            Brush::Linear(linear) if !scene.charge(linear.stops.len()) => return,
            Brush::Linear(linear) => match self.linear(linear, &path) {
                Some(gradient) => Fill {
                    paint: Paint::Gradient(gradient),
                    ..solid(Ink::new(u32::MAX))
                },
                None => solid(plain_ink(brush)),
            },
        };
        scene.path(clip, path, Some(fill), None);
    }

    /// Converts a gradient along a rectangle of its own into one along the
    /// bounds of a path.
    fn linear(&self, linear: &Linear, path: &[PathCommand]) -> Option<Gradient> {
        let bounds = Rect::of(path)?;
        let width = linear.rect.width();
        let inverse = linear.matrix.then(&self.matrix()).inverse()?;
        // The position between the colours changes evenly on the canvas:
        // `x * across + y * down + start`.
        let Matrix([a, _, c, _, e, _]) = inverse;
        let (across, down) = (a / width, c / width);
        let start = (e - linear.rect.left) / width;
        let center = [
            (bounds.left + bounds.right) / 2.0,
            (bounds.top + bounds.bottom) / 2.0,
        ];
        let middle = center[0] * across + center[1] * down + start;
        let reach = (bounds.width() * across.abs() + bounds.height() * down.abs()) / 2.0;
        if !middle.is_finite() || !reach.is_finite() || reach <= 0.0 {
            return None;
        }
        let stops = spread(&linear.stops, middle - reach, middle + reach, linear.repeat);
        Some(Gradient {
            stops,
            shape: GradientShape::Linear(limited(down.atan2(across).to_degrees())),
        })
    }

    /// Draws the images of a texture over a path.
    fn texture(&self, texture: &Texture, path: &[PathCommand], even_odd: bool, scene: &mut Scene) {
        /// Images that are smaller than this fraction of the path become one
        /// colour.
        const MAX_TILES: f64 = 5000.0;
        let Picture::File(data, size) = &texture.picture else {
            return scene.dropped("an area filled with a metafile was left out");
        };
        let matrix = Matrix::scale(size[0].into(), size[1].into())
            .then(&texture.matrix)
            .then(&self.matrix());
        // The area in multiples of the image.
        let area = Rect::of(path).zip(matrix.inverse());
        let area = area.and_then(|(bounds, inverse)| {
            Rect::around(bounds.corners().map(|corner| inverse.apply(corner)))
        });
        let Some(area) = area else {
            return;
        };
        let (first, mut last) = match texture.repeat {
            Repeat::None => ([0.0; 2], [0.0; 2]),
            _ => (
                [area.left, area.top].map(|edge| (edge + 1e-3).floor()),
                [area.right, area.bottom].map(|edge| (edge - 1e-3).floor()),
            ),
        };
        for (last, first) in last.iter_mut().zip(first) {
            // A very thin area still has one image.
            *last = last.max(first);
        }
        let count = (last[0] - first[0] + 1.0) * (last[1] - first[1] + 1.0);
        if count.is_nan() || count > MAX_TILES {
            scene.approximated("a pattern of many small tiles became one colour");
            let ink = texture.plain;
            let fill = Fill {
                opacity: limited(ink.opacity),
                even_odd,
                ..Fill::from(ink.color)
            };
            return scene.path(&self.state.clip, path.to_vec(), Some(fill), None);
        }
        let mut inside = self.state.clip.clone();
        inside.combine_in(
            scene,
            Clip::new(path.to_vec(), even_odd),
            Combine::Intersect,
        );
        let picture = FillPicture {
            data: data.clone(),
            crop: [0.0; 4],
            mirror: [false; 2],
        };
        // Every second image is mirrored if `flips` says so.
        let axis = |index: f64, flips: bool| match flips && index.rem_euclid(2.0) == 1.0 {
            true => (-1.0, index + 1.0),
            false => (1.0, index),
        };
        let flips = match texture.repeat {
            Repeat::Mirrored(flips) => flips,
            _ => [false; 2],
        };
        for row in 0..=(last[1] - first[1]) as u32 {
            for column in 0..=(last[0] - first[0]) as u32 {
                let (x, left) = axis(first[0] + f64::from(column), flips[0]);
                let (y, top) = axis(first[1] + f64::from(row), flips[1]);
                let place = Matrix([x, 0.0, 0.0, y, left, top]).then(&matrix);
                scene.picture(&inside, &place, picture.clone());
            }
        }
    }

    // Images and text.

    fn image(&self, flags: u16, from: [f64; 4], place: &Matrix, scene: &mut Scene) {
        let clip = &self.state.clip;
        match self.get(flags) {
            Some(Object::Picture(Picture::File(data, size))) => {
                image::draw(clip, place, Some(from), *size, data.clone(), scene);
            }
            Some(Object::Picture(Picture::Metafile(data))) => {
                // The part of the drawing, whose size is in pixels.
                let [x, y, width, height] = from;
                let whole = emf::frame_in_pixels(data).filter(|_| width > 0.0 && height > 0.0);
                let inner = whole.map_or(Matrix::IDENTITY, |whole| {
                    Matrix([
                        whole.width() / width,
                        0.0,
                        0.0,
                        whole.height() / height,
                        (whole.left - x) / width,
                        (whole.top - y) / height,
                    ])
                });
                let data = data.clone();
                let mut inside = clip.clone();
                let square = transform(&Rect::new(0.0, 0.0, 1.0, 1.0).path(), place);
                inside.combine(Clip::new(square, false), Combine::Intersect);
                super::draw_nested(&data, self.depth, &inside, &inner.then(place), scene);
            }
            _ => {}
        }
    }

    /// The colour of text. Text cannot be transparent, so it becomes lighter.
    fn text_color(&self, flags: u16, brush: u32, scene: &mut Scene) -> Option<Rgb> {
        let ink = match flags & COLOR {
            0 => match self.get(brush as u16) {
                Some(Object::Brush(brush)) => plain_ink(brush),
                _ => return None,
            },
            _ => Ink::new(brush),
        };
        if ink.opacity <= 0.0 {
            return None;
        }
        if ink.opacity < 1.0 {
            scene.approximated("transparent text is drawn in a lighter colour");
        }
        let white = Ink::new(u32::MAX);
        Some(white.mix(ink, ink.opacity).color)
    }

    /// The font with its size in world units.
    fn font(&self, flags: u16) -> Option<Font> {
        match self.get(flags) {
            Some(Object::Font(font, unit)) => Some(Font {
                height: self.pixels(font.height, *unit),
                ..font.clone()
            }),
            _ => None,
        }
    }

    fn line<'f>(&self, font: &'f Font, color: Rgb, matrix: &Matrix, at: Point) -> Line<'f> {
        let Matrix([a, b, ..]) = *matrix;
        Line {
            font,
            text: Vec::new(),
            align: LabelAlign::Start,
            anchor: Anchor::Baseline,
            color,
            background: None,
            from_right: false,
            at: matrix.apply(at),
            angle: b.atan2(a).to_degrees(),
            scale: matrix.scales(),
        }
    }

    /// Plays `DrawString`, which places text in a rectangle.
    fn string(&mut self, bytes: &mut Bytes, flags: u16, scene: &mut Scene) -> Option<()> {
        /// Distance between lines as a multiple of the font size.
        const LINE_HEIGHT: f64 = 1.15;
        let (brush, format) = (bytes.u32()?, bytes.u32()?);
        let length = bytes.size()?.checked_mul(2)?;
        let [left, top, width, height] = four(bytes)?;
        let text = emf::wide_text(Bytes::new(bytes.take(length)?));
        let Some(font) = self.font(flags) else {
            return Some(());
        };
        let Some(color) = self.text_color(flags, brush, scene) else {
            return Some(());
        };
        let format = match self.get(format as u16) {
            Some(Object::Format(format)) => *format,
            _ => Format {
                margin: 1.0 / 6.0,
                ..Format::default()
            },
        };
        let size = font.size();
        let margin = format.margin * size;
        let (x, align) = match format.align {
            1 => (left + width / 2.0, LabelAlign::Center),
            2 => (left + width - margin, LabelAlign::End),
            _ => (left + margin, LabelAlign::Start),
        };
        let text: String = text.into_iter().map(|(c, _)| c).collect();
        let lines: Vec<&str> = text.lines().collect();
        let extra = lines.len().saturating_sub(1) as f64 * LINE_HEIGHT * size;
        // LibreOffice takes the font size for the height above the baseline.
        let y = match format.line_align {
            1 => top + (height + size - extra) / 2.0,
            2 => top + height - extra,
            _ => top + size,
        };
        let matrix = self.matrix();
        for (i, text) in lines.into_iter().enumerate() {
            let at = [x, y + i as f64 * LINE_HEIGHT * size];
            let mut line = self.line(&font, color, &matrix, at);
            line.align = align;
            line.text = text.chars().map(|c| (c, None)).collect();
            line.draw(&self.state.clip, scene);
        }
        Some(())
    }

    /// Plays `DrawDriverString`, which gives the position of every character.
    fn driver_string(&mut self, bytes: &mut Bytes, flags: u16, scene: &mut Scene) -> Option<()> {
        const IS_TEXT: u32 = 1;
        let brush = bytes.u32()?;
        let options = bytes.u32()?;
        let has_matrix = bytes.u32()? != 0;
        let count = bytes.size()?;
        let codes = Bytes::new(bytes.take(count.checked_mul(2)?)?);
        let positions = points(bytes, count, 0)?;
        let own = match has_matrix {
            true => matrix(bytes)?,
            false => Matrix::IDENTITY,
        };
        if options & IS_TEXT == 0 {
            scene.dropped("text stored as glyph numbers of a font was left out");
            return Some(());
        }
        let (Some(font), Some(color)) = (self.font(flags), self.text_color(flags, brush, scene))
        else {
            return Some(());
        };
        let matrix = own.then(&self.matrix());
        let mut positions = positions.into_iter();
        let text = emf::wide_text(codes).into_iter().filter_map(|(c, units)| {
            let at = positions.next()?;
            (1..units).for_each(|_| {
                positions.next();
            });
            Some((c, at))
        });
        let text: Vec<(char, Point)> = text.collect();
        for part in text.chunk_by(|(_, a), (_, b)| (a[1] - b[1]).abs() < 1e-4 && b[0] >= a[0]) {
            let Some((_, start)) = part.first() else {
                continue;
            };
            let mut line = self.line(&font, color, &matrix, *start);
            let next = part.iter().skip(1).map(|(_, at)| Some(at[0]));
            let next = next.chain(std::iter::once(None));
            for ((c, at), next) in part.iter().zip(next) {
                let width = match next {
                    Some(next) => next - at[0],
                    None => font.natural_width(*c) * font.size(),
                };
                line.text.push((*c, Some(width)));
            }
            line.draw(&self.state.clip, scene);
        }
        Some(())
    }
}

fn rect(bytes: &mut Bytes, flags: u16) -> Option<Rect> {
    Some(Rect::sized(match flags & SHORT {
        0 => four(bytes)?,
        _ => {
            let mut next = || bytes.i16().map(f64::from);
            [next()?, next()?, next()?, next()?]
        }
    }))
}

/// Reads points after their number.
fn counted_points(bytes: &mut Bytes, flags: u16) -> Option<Vec<Point>> {
    let count = bytes.size()?;
    points(bytes, count, u32::from(flags))
}

fn combine(flags: u16) -> Combine {
    match flags >> 8 & 0xF {
        1 => Combine::Intersect,
        2 => Combine::Union,
        3 => Combine::Xor,
        4 => Combine::Exclude,
        5 => Combine::Complement,
        _ => Combine::Replace,
    }
}

/// One colour in place of all colours of a brush, as in
/// `EmfPlusHelperData::EMFPGetBrushColorOrARGBColor`.
fn plain_ink(brush: &Brush) -> Ink {
    match brush {
        Brush::Solid(ink) | Brush::Hatch(_, ink, _) => *ink,
        Brush::Texture(texture) => texture.plain,
        Brush::Linear(linear) => linear.start,
    }
}

/// The share of the lines in a pattern of dots, from
/// `EmfPlusHelperData::EMFPPlusFillPolygon`.
fn hatch_share(style: u32) -> Option<f64> {
    const SHARES: [f64; 12] = [
        0.05, 0.10, 0.20, 0.25, 0.30, 0.40, 0.50, 0.60, 0.70, 0.75, 0.80, 0.90,
    ];
    let index = style.checked_sub(6)?;
    SHARES.get(index as usize).copied()
}

/// The direction of the lines in GDI.
fn hatch_direction(style: u32) -> u32 {
    match style {
        0..=5 => style,
        // Diagonals, some of them wide or dashed.
        18 | 20 | 22 | 30 => 2,
        19 | 21 | 23 | 31 => 3,
        24 | 26 | 28 | 33 => 1,
        25 | 27 | 29 | 32 => 0,
        _ => 4,
    }
}

/// The colours between two positions, at most one of which is limited to
/// the range from 0 to 1.
fn spread(stops: &[(f64, Ink)], from: f64, to: f64, repeat: Repeat) -> Vec<GradientStop> {
    /// More repetitions than this look like one colour.
    const MAX_REPEATS: f64 = 50.0;
    let is_long = to - from > MAX_REPEATS;
    let repeat = if is_long { Repeat::None } else { repeat };
    let (first, last) = match repeat {
        Repeat::None => (0, 0),
        _ => (from.floor() as i64, to.floor() as i64),
    };
    let mut out = vec![(from, repeated_color_at(stops, from, first, repeat))];
    for period in first..=last {
        let is_mirrored = is_mirrored(repeat, period);
        let place = |(at, ink): &(f64, Ink)| {
            let at = at.clamp(0.0, 1.0);
            let at = if is_mirrored { 1.0 - at } else { at };
            (period as f64 + at, *ink)
        };
        let mut placed: Vec<_> = stops.iter().map(place).collect();
        if is_mirrored {
            placed.reverse();
        }
        let is_inside = |(at, _): &(f64, Ink)| *at > from && *at < to;
        out.extend(placed.into_iter().filter(is_inside));
    }
    out.push((to, repeated_color_at(stops, to, last, repeat)));
    let stops = out.into_iter().map(|(at, ink)| GradientStop {
        position: limited(((at - from) / (to - from)).clamp(0.0, 1.0)),
        color: ink.color,
        opacity: limited(ink.opacity),
    });
    stops.collect()
}

/// The colour at a position in one of the repetitions of a gradient.
fn repeated_color_at(stops: &[(f64, Ink)], at: f64, period: i64, repeat: Repeat) -> Ink {
    let at = at - period as f64;
    color_at(
        stops,
        if is_mirrored(repeat, period) {
            1.0 - at
        } else {
            at
        },
    )
}

fn is_mirrored(repeat: Repeat, period: i64) -> bool {
    matches!(repeat, Repeat::Mirrored([true, _])) && period.rem_euclid(2) == 1
}
