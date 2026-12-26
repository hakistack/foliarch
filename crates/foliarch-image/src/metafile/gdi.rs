//! The drawing state of Windows GDI, shared by EMF and WMF. It follows
//! `MtfTools` in LibreOffice's `emfio/source/reader/mtftools.cxx`.

use std::sync::Arc;

use foliarch_core::drawing::{Fill, LabelAlign, Paint, PathCommand, Picture, Stroke, Tiling};
use foliarch_core::word::Rgb;

use super::geometry::{Matrix, Point, Rect, limited, polyline, transform};
use super::image::{self, Bitmap};
use super::pen::{self, DASH, DASH_DOT, DASH_DOT_DOT, DOT};
use super::scene::{Clip, Combine, Scene};
use super::text::{Anchor, Font, Line};
use crate::raster::Raster;

/// Mapping modes `MM_TEXT` to `MM_ANISOTROPIC`.
pub const MM_TEXT: u32 = 1;
const MM_HIMETRIC: u32 = 3;
const MM_ISOTROPIC: u32 = 7;
pub const MM_ANISOTROPIC: u32 = 8;

/// Pen styles.
const PS_DASH: u32 = 1;
const PS_DOT: u32 = 2;
const PS_DASHDOT: u32 = 3;
const PS_DASHDOTDOT: u32 = 4;
const PS_NULL: u32 = 5;
const PS_USERSTYLE: u32 = 7;
const PS_STYLE: u32 = 0x0F;
/// The width and the dashes are in logical units, not in pixels.
const PS_GEOMETRIC: u32 = 0x0001_0000;
const PS_ENDCAP: u32 = 0x0F00;
const PS_ENDCAP_SQUARE: u32 = 0x0100;
const PS_ENDCAP_FLAT: u32 = 0x0200;

/// Text options.
pub const ETO_OPAQUE: u32 = 0x0002;
pub const ETO_CLIPPED: u32 = 0x0004;
pub const ETO_NO_RECT: u32 = 0x0100;

/// Text alignment.
const TA_UPDATECP: u32 = 1;
const TA_CENTER: u32 = 6;
const TA_RIGHT: u32 = 2;
const TA_BASELINE: u32 = 24;
const TA_BOTTOM: u32 = 8;
const TA_RTLREADING: u32 = 256;

/// Most objects and saved states.
const MAX_OBJECTS: usize = 1 << 16;
const MAX_SAVED: usize = 1000;

/// A pen.
#[derive(Clone, Debug)]
pub struct Pen {
    pub color: Rgb,
    /// Width in logical units; 0 is the thinnest line.
    pub width: f64,
    pub style: u32,
    /// Direction of the lines it consists of.
    pub hatch: Option<u32>,
    /// Lengths of dashes and gaps for `PS_USERSTYLE`.
    pub dashes: Vec<f64>,
}

impl Pen {
    fn new(color: Rgb, style: u32) -> Self {
        Self {
            color,
            width: 0.0,
            style,
            hatch: None,
            dashes: Vec::new(),
        }
    }
}

/// A brush.
#[derive(Clone, Debug)]
pub enum Brush {
    None,
    Solid(Rgb),
    /// Lines in one of the six directions of Windows.
    Hatch(u32, Rgb),
    /// Bitmap. If it has two colours, those of text and background replace
    /// them.
    Pattern(Arc<Raster>, bool),
}

#[derive(Clone, Debug)]
pub enum Object {
    Pen(Pen),
    Brush(Brush),
    Font(Font),
    Palette(Arc<[[u8; 3]]>),
    /// An object without effect here that has a number nevertheless.
    Other,
}

/// How logical coordinates become device units.
#[derive(Clone, Debug)]
pub struct Mapping {
    pub mode: u32,
    pub window_origin: Point,
    pub window_size: Point,
    pub device_origin: Point,
    pub device_size: Point,
}

#[derive(Clone)]
struct State {
    pen: Pen,
    /// `None` until one is selected; the background colour stands in for it.
    brush: Option<Brush>,
    font: Font,
    text_color: Rgb,
    background: Rgb,
    is_opaque: bool,
    align: u32,
    winding: bool,
    clockwise: bool,
    raster_operation: u32,
    mapping: Mapping,
    world: Matrix,
    position: Point,
    clip: Clip,
    /// The area that later clips cannot leave.
    limit: Clip,
}

pub struct Gdi {
    state: State,
    saved: Vec<State>,
    objects: Vec<Option<Object>>,
    /// No number below this one is free.
    first_free: usize,
    palette: Arc<[[u8; 3]]>,
    /// Canvas units per pixel of the reference device.
    pub pixel: Point,
    /// Position of the canvas on the reference device, in canvas units.
    pub origin: Point,
    has_device_size: bool,
    has_window: bool,
    /// The path between `BeginPath` and its use, in canvas units.
    path: Vec<PathCommand>,
    is_recording: bool,
    /// Bitmap that may be one half of a transparent one.
    waiting: Option<Blit>,
    tile: Option<Tile>,
}

/// The last pattern as an image file.
struct Tile {
    pattern: Arc<Raster>,
    /// Colours that replace black and white.
    colors: [Rgb; 2],
    data: Arc<[u8]>,
}

/// A bitmap on its way to the canvas.
pub struct Blit {
    /// Left edge, top edge, width and height in logical units.
    pub to: [f64; 4],
    /// The same for the part of the bitmap in pixels; `None` for all of it.
    pub from: Option<[f64; 4]>,
    pub bitmap: Option<Bitmap>,
    /// Ternary raster operation.
    pub operation: u32,
}

impl Blit {
    /// Removes pixels that do not show, so that they do not shine through at
    /// the edges.
    fn crop(&mut self) {
        if let (Some(Bitmap::Raster(raster)), Some(from)) = (&mut self.bitmap, self.from)
            && from
                .iter()
                .all(|value| *value >= 0.0 && value.fract() == 0.0)
            && let Some(part) = raster.part(from.map(|value| value as u32))
        {
            *raster = part;
            self.from = None;
        }
    }
}

/// Text at a position.
pub struct TextOut {
    pub at: Point,
    /// Characters with the distances to the next one.
    pub text: Vec<(char, Option<Point>)>,
    pub options: u32,
    pub rect: Rect,
    /// Whether the world transformation turns the text.
    pub is_advanced: bool,
    /// Whether the device mirrors horizontally and vertically.
    pub mirror: [bool; 2],
}

impl Gdi {
    pub fn new() -> Self {
        Self {
            state: State {
                pen: Pen::new(Rgb(0, 0, 0), 0),
                brush: None,
                font: Font::default(),
                text_color: Rgb(0, 0, 0),
                background: Rgb(255, 255, 255),
                is_opaque: true,
                align: 0,
                winding: false,
                clockwise: false,
                raster_operation: 13,
                mapping: Mapping {
                    mode: MM_TEXT,
                    window_origin: [0.0; 2],
                    window_size: [1.0; 2],
                    device_origin: [0.0; 2],
                    device_size: [1.0; 2],
                },
                world: Matrix::IDENTITY,
                position: [0.0; 2],
                clip: Clip::default(),
                limit: Clip::default(),
            },
            saved: Vec::new(),
            objects: Vec::new(),
            first_free: 0,
            palette: Vec::new().into(),
            pixel: [1.0; 2],
            origin: [0.0; 2],
            has_device_size: false,
            has_window: false,
            path: Vec::new(),
            is_recording: false,
            waiting: None,
            tile: None,
        }
    }

    // Coordinates.

    pub fn mapping(&mut self) -> &mut Mapping {
        &mut self.state.mapping
    }

    /// Maps logical coordinates to the canvas, like `MtfTools::ImplMap`.
    fn matrix(&self) -> Matrix {
        self.state.world.then(&self.page())
    }

    fn page(&self) -> Matrix {
        let map = &self.state.mapping;
        // Hundredths of a millimetre per unit.
        let metric = match map.mode {
            2 => Some(10.0),
            3 => Some(1.0),
            4 => Some(25.4),
            5 => Some(2.54),
            6 => Some(2540.0 / 1440.0),
            _ => None,
        };
        let [x, y] = match (metric, map.mode) {
            (Some(unit), _) => [unit, -unit],
            (None, MM_TEXT) => self.pixel,
            (None, _) => [0, 1].map(|i| map.device_size[i] / map.window_size[i] * self.pixel[i]),
        };
        let [left, top] = [0, 1].map(|i| map.device_origin[i] * self.pixel[i] - self.origin[i]);
        Matrix::shift(-map.window_origin[0], -map.window_origin[1])
            .then(&Matrix::scale(x, y))
            .then(&Matrix::shift(left, top))
    }

    pub fn set_window_origin(&mut self, origin: Point) {
        self.state.mapping.window_origin = origin;
        self.guess_device_size();
        self.has_window = true;
    }

    pub fn set_window_size(&mut self, [width, height]: Point) {
        let map = &mut self.state.mapping;
        if width != 0.0 && height != 0.0 && map.mode >= MM_ISOTROPIC {
            map.window_size = [width, height];
            self.guess_device_size();
            self.has_window = true;
        }
    }

    pub fn set_device_size(&mut self, [width, height]: Point) {
        if width == 0.0 || height == 0.0 {
            return;
        }
        if self.state.mapping.mode >= MM_ISOTROPIC {
            self.state.mapping.device_size = [width, height];
        }
        self.has_device_size = true;
    }

    /// Stands in for a missing viewport size, like `MtfTools::SetDevByWin`.
    fn guess_device_size(&mut self) {
        let map = &mut self.state.mapping;
        if self.has_device_size || map.mode != MM_ISOTROPIC {
            return;
        }
        let width = ((map.window_size[0] + map.window_origin[0]) / 16.0).floor();
        let height = -((map.window_size[1] - map.window_origin[1]) / 16.0).floor();
        if width != 0.0 && height != 0.0 {
            map.device_size = [width, height];
        }
    }

    pub fn set_mode(&mut self, mode: u32) {
        let map = &mut self.state.mapping;
        map.mode = mode;
        if mode == MM_TEXT && !self.has_window {
            map.window_size = map.device_size;
        } else if mode == MM_HIMETRIC {
            map.window_size = [1.0; 2];
        }
    }

    /// Multiplies the size of the window or of the viewport.
    pub fn scale_size(size: &mut Point, [x, y]: Point) {
        let new = [size[0] * x, size[1] * y];
        if new.iter().all(|v| v.is_finite() && *v != 0.0) {
            *size = new;
        }
    }

    pub fn set_world(&mut self, world: Matrix) {
        if world.0.iter().all(|v| v.is_finite() && v.abs() < 1e12) {
            self.state.world = world;
        }
    }

    pub fn modify_world(&mut self, matrix: Matrix, mode: u32) {
        let world = self.state.world;
        self.set_world(match mode {
            1 => Matrix::IDENTITY,
            2 => matrix.then(&world),
            3 => world.then(&matrix),
            _ => matrix,
        });
    }

    // State.

    pub fn save(&mut self) {
        if self.saved.len() < MAX_SAVED {
            self.saved.push(self.state.clone());
        }
    }

    /// Restores a state by its number from the start, or from the end if it is
    /// negative.
    pub fn restore(&mut self, index: i32) {
        let count = self.saved.len();
        let distance = usize::try_from(index.unsigned_abs()).unwrap_or(usize::MAX);
        let index = match index {
            ..0 => count.checked_sub(distance),
            // The first saved state has number 1.
            _ => distance.checked_sub(1),
        };
        if let Some(index) = index.filter(|index| *index < count) {
            self.saved.truncate(index + 1);
            self.state = self.saved.pop().unwrap_or_else(|| self.state.clone());
        }
    }

    pub fn set_text_color(&mut self, color: Rgb) {
        self.state.text_color = color;
    }

    pub fn set_background(&mut self, color: Rgb) {
        self.state.background = color;
    }

    pub fn set_opaque(&mut self, is_opaque: bool) {
        self.state.is_opaque = is_opaque;
    }

    pub fn set_align(&mut self, align: u32) {
        self.state.align = align;
    }

    pub fn set_winding(&mut self, winding: bool) {
        self.state.winding = winding;
    }

    pub fn set_clockwise(&mut self, clockwise: bool) {
        self.state.clockwise = clockwise;
    }

    pub fn is_clockwise(&self) -> bool {
        self.state.clockwise
    }

    pub fn set_raster_operation(&mut self, operation: u32) {
        self.state.raster_operation = operation;
    }

    pub fn font(&self) -> &Font {
        &self.state.font
    }

    pub fn palette(&self) -> &[[u8; 3]] {
        &self.palette
    }

    /// Reads a colour, which can be a position in the palette.
    pub fn color(&self, value: u32) -> Rgb {
        let [r, g, b, kind] = value.to_le_bytes();
        match kind {
            1 => {
                let index = usize::from(u16::from_le_bytes([r, g]));
                let [r, g, b] = self.palette.get(index).copied().unwrap_or_default();
                Rgb(r, g, b)
            }
            _ => Rgb(r, g, b),
        }
    }

    /// The colours of text and of its background, for bitmaps with two.
    pub fn two_colors(&self) -> [Rgb; 2] {
        [self.state.text_color, self.state.background]
    }

    // Objects.

    /// Stores an object under a number, or under the first free one.
    pub fn create(&mut self, index: Option<usize>, object: Object) {
        let index = index.unwrap_or_else(|| {
            let used = self.objects.iter().skip(self.first_free);
            let index = self.first_free + used.take_while(|slot| slot.is_some()).count();
            self.first_free = index;
            index
        });
        if index >= MAX_OBJECTS {
            return;
        }
        if index >= self.objects.len() {
            self.objects.resize(index + 1, None);
        }
        if let Some(slot) = self.objects.get_mut(index) {
            *slot = Some(object);
        }
    }

    pub fn delete(&mut self, index: usize) {
        if let Some(slot) = self.objects.get_mut(index) {
            *slot = None;
            self.first_free = self.first_free.min(index);
        }
    }

    pub fn select(&mut self, index: usize) {
        if let Some(object) = self.objects.get(index).cloned().flatten() {
            self.select_object(object);
        }
    }

    fn select_object(&mut self, object: Object) {
        match object {
            Object::Pen(pen) => self.state.pen = pen,
            Object::Brush(brush) => self.state.brush = Some(brush),
            Object::Font(font) => self.state.font = font,
            Object::Palette(palette) => self.palette = palette,
            Object::Other => {}
        }
    }

    /// Selects one of the objects that Windows provides.
    pub fn select_stock(&mut self, number: u32) {
        let gray = |v: u8| Object::Brush(Brush::Solid(Rgb(v, v, v)));
        self.select_object(match number {
            0 => gray(255),
            1 => gray(192),
            2 => gray(128),
            3 => gray(64),
            4 => gray(0),
            5 => Object::Brush(Brush::None),
            6 => Object::Pen(Pen::new(Rgb(255, 255, 255), 0)),
            7 => Object::Pen(Pen::new(Rgb(0, 0, 0), 0)),
            8 => Object::Pen(Pen::new(Rgb(0, 0, 0), PS_NULL)),
            10 | 11 | 16 => Object::Font(Font {
                family: "Courier New".into(),
                ..Font::default()
            }),
            12..=14 | 17 => Object::Font(Font::default()),
            _ => return,
        });
    }

    // Outlines.

    /// The current position in logical units.
    pub fn position(&self) -> Point {
        self.state.position
    }

    pub fn move_to(&mut self, to: Point) {
        self.state.position = to;
        if self.is_recording {
            let start = transform(&polyline(&[to]), &self.matrix());
            self.path.extend(start);
        }
    }

    /// Draws a line or curve that starts at the current position, which is the
    /// first point of `path`.
    pub fn continue_to(&mut self, path: &[PathCommand], end: Point, scene: &mut Scene) {
        self.state.position = end;
        if self.is_recording && !matches!(self.path.last(), None | Some(PathCommand::Close)) {
            let path = path.get(1..).unwrap_or_default();
            self.record(path, scene);
        } else {
            self.draw(path, false, scene);
        }
    }

    fn record(&mut self, path: &[PathCommand], scene: &mut Scene) {
        if scene.charge(path.len()) {
            self.path.extend(transform(path, &self.matrix()));
        }
    }

    /// Draws a path in logical units, or adds it to the recorded one.
    pub fn draw(&mut self, path: &[PathCommand], filled: bool, scene: &mut Scene) {
        if self.is_recording {
            return self.record(path, scene);
        }
        let path = transform(path, &self.matrix());
        self.paint(path, filled, true, scene);
    }

    pub fn begin_path(&mut self) {
        self.path.clear();
        self.is_recording = true;
    }

    pub fn end_path(&mut self) {
        self.is_recording = false;
    }

    pub fn abort_path(&mut self) {
        self.path.clear();
        self.is_recording = false;
    }

    pub fn close_figure(&mut self) {
        if !matches!(self.path.last(), None | Some(PathCommand::Close)) {
            self.path.push(PathCommand::Close);
        }
    }

    pub fn paint_path(&mut self, filled: bool, stroked: bool, scene: &mut Scene) {
        let path = std::mem::take(&mut self.path);
        self.paint(path, filled, stroked, scene);
    }

    /// Fills and strokes a path in canvas units.
    fn paint(&mut self, path: Vec<PathCommand>, filled: bool, stroked: bool, scene: &mut Scene) {
        let fill = match filled {
            true => self.fill(&path, scene),
            false => None,
        };
        let pen = self.state.pen.clone();
        let color = self.ink(pen.color, scene);
        let Some(color) = color.filter(|_| stroked && pen.style & PS_STYLE != PS_NULL) else {
            return scene.path(&self.state.clip, path, fill, None);
        };
        let [scale, _] = self.matrix().scales();
        // Thinner lines become the thinnest ones, as in LibreOffice.
        let width = Some(pen.width.abs() * scale).filter(|width| *width >= 0.5);
        let width = width.unwrap_or(0.0);
        if pen.hatch.is_some() {
            scene.approximated("a pen with a hatched brush draws solid lines");
        }
        let dash = match pen.style & PS_STYLE {
            PS_DASH => DASH,
            PS_DOT => DOT,
            PS_DASHDOT => DASH_DOT,
            PS_DASHDOTDOT => DASH_DOT_DOT,
            _ => &[],
        };
        let stroke = Stroke {
            dash: dash.into(),
            // Dashes are multiples of the width, which needs a size then.
            ..Stroke::solid(
                color,
                limited(match dash {
                    [] => width,
                    _ => width.max(scale),
                }),
            )
        };
        let cap = match pen.style & PS_ENDCAP {
            PS_ENDCAP_FLAT => pen::Cap::Flat,
            PS_ENDCAP_SQUARE => pen::Cap::Square,
            _ => pen::Cap::Round,
        };
        let caps = pen::caps(&path, [&cap, &cap], width);
        if pen.style & PS_STYLE == PS_USERSTYLE {
            let unit = match pen.style & PS_GEOMETRIC {
                0 => self.pixel[0],
                _ => scale,
            };
            let dashes: Vec<f64> = pen.dashes.iter().map(|length| length * unit).collect();
            let dashed = pen::dashed(&path, &dashes, scene);
            scene.path(&self.state.clip, path, fill, None);
            scene.path(&self.state.clip, dashed, None, Some(stroke));
        } else {
            scene.path(&self.state.clip, path, fill, Some(stroke));
        }
        scene.path(&self.state.clip, caps, Some(color.into()), None);
    }

    /// The colour that a binary raster operation leaves on white paper.
    fn ink(&self, color: Rgb, scene: &mut Scene) -> Option<Rgb> {
        match self.state.raster_operation {
            1 => Some(Rgb(0, 0, 0)),
            11 => None,
            13 => Some(color),
            16 => Some(Rgb(255, 255, 255)),
            operation => {
                scene.approximated("a drawing mode that mixes colours was replaced by covering");
                Some(match operation {
                    6 => Rgb(0, 0, 0),
                    _ => color,
                })
            }
        }
    }

    /// The fill of a path. Hatches and patterns are drawn at once.
    fn fill(&mut self, path: &[PathCommand], scene: &mut Scene) -> Option<Fill> {
        let State {
            background,
            is_opaque,
            winding,
            ..
        } = self.state;
        let solid = |color: Rgb| Fill {
            even_odd: !winding,
            ..Fill::from(color)
        };
        let brush = match &self.state.brush {
            Some(brush) => brush.clone(),
            None if is_opaque => Brush::Solid(background),
            None => Brush::None,
        };
        match brush {
            Brush::None => None,
            Brush::Solid(color) => self.ink(color, scene).map(solid),
            Brush::Hatch(style, color) => {
                let color = self.ink(color, scene)?;
                if is_opaque {
                    let clip = &self.state.clip;
                    scene.path(clip, path.to_vec(), Some(solid(background)), None);
                }
                pen::hatch(&self.state.clip, path, !winding, style, color, scene);
                None
            }
            Brush::Pattern(raster, has_two_colors) => {
                let data = self.tile(&raster, has_two_colors, scene)?;
                // A pixel has the size it has on the screen: 1/96 inch.
                let size = [raster.width, raster.height]
                    .map(|size| limited(f64::from(size) * 2540.0 / 96.0));
                let bounds = Rect::of(path)?;
                let tiles = (bounds.width() / f64::from(size[0])).min(100.0)
                    * (bounds.height() / f64::from(size[1])).min(100.0);
                if tiles > 2000.0 || !scene.charge(tiles as usize) {
                    scene.approximated("a pattern of many small tiles became one colour");
                    let [r, g, b] = raster.average();
                    return Some(solid(Rgb(r, g, b)));
                }
                let picture = Picture {
                    data,
                    crop: [0.0; 4],
                    mirror: [false; 2],
                };
                Some(Fill {
                    paint: Paint::Picture(picture, Some(Tiling::new(size))),
                    ..solid(background)
                })
            }
        }
    }

    /// A pattern as an image file.
    fn tile(
        &mut self,
        raster: &Arc<Raster>,
        has_two_colors: bool,
        scene: &mut Scene,
    ) -> Option<Arc<[u8]>> {
        let colors = match has_two_colors {
            true => self.two_colors(),
            false => [Rgb(0, 0, 0), Rgb(255, 255, 255)],
        };
        if let Some(tile) = &self.tile
            && Arc::ptr_eq(&tile.pattern, raster)
            && tile.colors == colors
        {
            return Some(tile.data.clone());
        }
        let count = u64::from(raster.width) * u64::from(raster.height);
        if count > scene.pixels {
            scene.dropped("the bitmaps of a metafile exceed the limit for pixels");
            return None;
        }
        scene.spend(raster);
        let data = match has_two_colors {
            true => {
                let mut colored = Raster::clone(raster);
                image::recolor(&mut colored, colors);
                scene.encode(&colored)?
            }
            false => scene.encode(raster)?,
        };
        self.tile = Some(Tile {
            pattern: raster.clone(),
            colors,
            data: data.clone(),
        });
        Some(data)
    }

    pub fn pixel(&mut self, at: Point, color: Rgb, scene: &mut Scene) {
        let [x, y] = self.matrix().apply(at);
        let [width, height] = self.pixel;
        let dot = Rect::sized([x, y, width, height]);
        scene.path(&self.state.clip, dot.path(), Some(color.into()), None);
    }

    /// Fills a rectangle with the brush, without a line around it.
    pub fn fill_rect(&mut self, rect: Rect, scene: &mut Scene) {
        let path = transform(&rect.path(), &self.matrix());
        self.paint(path, true, false, scene);
    }

    pub fn fill_path(&mut self, path: &[PathCommand], brush: Option<usize>, scene: &mut Scene) {
        let before = self.state.brush.clone();
        match brush {
            Some(index) if index & 0x8000_0000 != 0 => self.select_stock((index & 0xFF) as u32),
            Some(index) => self.select(index),
            None => {}
        }
        let path = transform(path, &self.matrix());
        self.paint(path, true, false, scene);
        self.state.brush = before;
    }

    /// Fills a path with two or more colours that run into each other.
    pub fn fill_gradient(&mut self, rect: Rect, paint: Paint, scene: &mut Scene) {
        let path = transform(&rect.path(), &self.matrix());
        let fill = Fill {
            paint,
            opacity: 1.0,
            even_odd: false,
        };
        scene.path(&self.state.clip, path, Some(fill), None);
    }

    // Clips.

    pub fn clip_rect(&mut self, rect: Rect, mode: Combine, scene: &mut Scene) {
        let path = transform(&rect.path(), &self.matrix());
        self.combine_clip(Clip::new(path, false), mode, scene);
    }

    /// Clips to rectangles in pixels of the device.
    pub fn clip_region(&mut self, region: &[PathCommand], mode: Combine, scene: &mut Scene) {
        let device = Matrix::scale(self.pixel[0], self.pixel[1])
            .then(&Matrix::shift(-self.origin[0], -self.origin[1]));
        self.combine_clip(Clip::new(transform(region, &device), false), mode, scene);
    }

    pub fn clip_to_path(&mut self, mode: Combine, scene: &mut Scene) {
        let path = std::mem::take(&mut self.path);
        self.combine_clip(Clip::new(path, !self.state.winding), mode, scene);
    }

    fn combine_clip(&mut self, clip: Clip, mode: Combine, scene: &mut Scene) {
        let mode = match mode {
            Combine::Replace => {
                self.reset_clip();
                Combine::Intersect
            }
            mode => mode,
        };
        self.state.clip.combine_in(scene, clip, mode);
    }

    pub fn reset_clip(&mut self) {
        self.state.clip = self.state.limit.clone();
    }

    /// Makes the current clip the limit of later ones, like `SetMetaRgn`.
    pub fn limit_clip(&mut self) {
        self.state.limit = self.state.clip.clone();
    }

    pub fn move_clip(&mut self, distance: Point, scene: &mut Scene) {
        let distance = self.matrix().apply_distance(distance);
        self.state.clip.shift(distance, scene);
    }

    // Text.

    pub fn text(&mut self, out: TextOut, scene: &mut Scene) {
        let clip = self.state.clip.clone();
        if out.options & ETO_NO_RECT == 0 && out.options & (ETO_OPAQUE | ETO_CLIPPED) != 0 {
            if out.options & ETO_OPAQUE != 0 {
                let path = transform(&out.rect.path(), &self.matrix());
                scene.path(&clip, path, Some(self.state.background.into()), None);
            }
            if out.options & ETO_CLIPPED != 0 && out.rect.width() > 0.0 && out.rect.height() > 0.0 {
                self.clip_rect(out.rect, Combine::Intersect, scene);
            }
        }
        if self.is_recording {
            scene.dropped("text that is part of a path was left out");
        } else if !out.text.is_empty() {
            self.line(&out, scene);
        }
        self.state.clip = clip;
    }

    fn line(&mut self, out: &TextOut, scene: &mut Scene) {
        let State { align, .. } = self.state;
        let matrix = self.matrix();
        let at = match align & TA_UPDATECP {
            0 => out.at,
            _ => self.state.position,
        };
        let mut line = Line {
            font: &self.state.font,
            text: Vec::new(),
            align: match align & TA_CENTER {
                TA_CENTER => LabelAlign::Center,
                TA_RIGHT => LabelAlign::End,
                _ => LabelAlign::Start,
            },
            anchor: match align & TA_BASELINE {
                TA_BASELINE => Anchor::Baseline,
                TA_BOTTOM => Anchor::Bottom,
                _ => Anchor::Top,
            },
            color: self.state.text_color,
            background: (self.state.is_opaque && out.options & ETO_NO_RECT == 0)
                .then_some(self.state.background),
            from_right: align & TA_RTLREADING != 0,
            at: matrix.apply(at),
            angle: self.text_angle(out, &matrix),
            scale: matrix.scales(),
        };
        let has_rises = out
            .text
            .iter()
            .any(|(_, step)| step.is_some_and(|[_, y]| y != 0.0));
        let (sin, cos) = line.angle.to_radians().sin_cos();
        let mut distance = [0.0; 2];
        if has_rises {
            // Every character has a position of its own.
            let start = line.at;
            line.align = LabelAlign::Start;
            for (c, step) in &out.text {
                line.at = [
                    start[0] + distance[0] * cos + distance[1] * sin,
                    start[1] + distance[0] * sin - distance[1] * cos,
                ];
                line.text = vec![(*c, None)];
                line.draw(&self.state.clip, scene);
                let [x, y] = step.unwrap_or_default();
                distance[0] += x * line.scale[0];
                distance[1] += y * line.scale[1];
            }
        } else {
            let text = out.text.iter();
            line.text = text.map(|(c, step)| (*c, step.map(|[x, _]| x))).collect();
            line.draw(&self.state.clip, scene);
            distance[0] = line.advance();
        }
        if align & TA_UPDATECP != 0
            && let Some(inverse) = matrix.inverse()
        {
            let end = [distance[0] * cos, distance[0] * sin];
            let [x, y] = inverse.apply_distance(end);
            self.state.position = [at[0] + x, at[1] + y];
        }
    }

    /// The direction of text in degrees, clockwise, as computed by
    /// `MtfTools::DrawText`.
    fn text_angle(&self, out: &TextOut, matrix: &Matrix) -> f64 {
        let mut angle = -self.state.font.angle;
        let Mapping {
            window_size: [width, height],
            ..
        } = self.state.mapping;
        if width * height < 0.0 {
            angle = -angle;
        }
        if out.is_advanced {
            let [a, _, c, d, _, _] = matrix.0;
            angle
                + match c.abs() < 1e-9 * d.abs() {
                    true if a < 0.0 && d < 0.0 => 180.0,
                    true => 0.0,
                    false => (-c).atan2(d).to_degrees(),
                }
        } else {
            match out.mirror {
                [true, true] => angle + 180.0,
                [false, false] => angle,
                _ => -angle,
            }
        }
    }

    // Bitmaps.

    /// Draws a bitmap. Some programs draw a mask and then the image; these are
    /// joined into one with transparency, as in
    /// `MtfTools::ResolveBitmapActions`.
    pub fn blit(&mut self, mut blit: Blit, scene: &mut Scene) {
        blit.crop();
        const AND: u8 = 0x88;
        const OR: u8 = 0xEE;
        const XOR: u8 = 0x66;
        let code = |blit: &Blit| (blit.operation >> 16) as u8;
        let waiting = self.waiting.take();
        if let Some(first) = waiting {
            let is_pair = first.to == blit.to
                && matches!((code(&first), code(&blit)), (AND, OR | XOR) | (OR, AND));
            let joined = match (is_pair, &first.bitmap, &blit.bitmap) {
                (true, Some(Bitmap::Raster(one)), Some(Bitmap::Raster(two))) => {
                    match code(&first) {
                        AND => image::join(one, two, false),
                        _ => image::join(one, two, true),
                    }
                }
                _ => None,
            };
            if let Some(joined) = joined {
                let bitmap = Bitmap::Raster(joined);
                return self.bitmap(blit.to, blit.from, &bitmap, scene);
            }
            self.draw_blit(first, scene);
        }
        match code(&blit) {
            AND | OR => self.waiting = Some(blit),
            _ => self.draw_blit(blit, scene),
        }
    }

    /// Draws a bitmap that waited for its counterpart.
    pub fn flush(&mut self, scene: &mut Scene) {
        if let Some(blit) = self.waiting.take() {
            self.draw_blit(blit, scene);
        }
    }

    fn draw_blit(&mut self, blit: Blit, scene: &mut Scene) {
        let rect = Rect::sized(blit.to);
        let code = (blit.operation >> 16) as u8;
        let plain = |gray: u8| Fill::from(Rgb(gray, gray, gray));
        let path = || transform(&rect.path(), &self.matrix());
        match (code, blit.bitmap) {
            (0xAA, _) => {}
            (0x00, _) => scene.path(&self.state.clip, path(), Some(plain(0)), None),
            (0xFF, _) => scene.path(&self.state.clip, path(), Some(plain(255)), None),
            (0x55 | 0x5A, _) => scene.dropped("inverting an area was left out"),
            (_, None) => {
                if code != 0xF0 {
                    scene
                        .approximated("a drawing mode that mixes colours was replaced by covering");
                }
                self.fill_rect(rect, scene);
            }
            (code, Some(Bitmap::Raster(mut raster))) => {
                let brush = match &self.state.brush {
                    Some(Brush::Solid(color) | Brush::Hatch(_, color)) => *color,
                    Some(Brush::Pattern(raster, _)) => {
                        let [r, g, b] = raster.average();
                        Rgb(r, g, b)
                    }
                    _ => self.state.background,
                };
                if !image::apply(&mut raster, code, brush) {
                    scene
                        .approximated("a drawing mode that mixes colours was replaced by covering");
                }
                self.bitmap(blit.to, blit.from, &Bitmap::Raster(raster), scene);
            }
            (_, Some(file)) => self.bitmap(blit.to, blit.from, &file, scene),
        }
    }

    /// Draws a bitmap that covers what is below it.
    pub fn bitmap(
        &mut self,
        to: [f64; 4],
        from: Option<[f64; 4]>,
        bitmap: &Bitmap,
        scene: &mut Scene,
    ) {
        if let Some((data, size)) = bitmap.encode(scene) {
            let [x, y, width, height] = to;
            let place = Matrix([width, 0.0, 0.0, height, x, y]).then(&self.matrix());
            image::draw(&self.state.clip, &place, from, size, data, scene);
        }
    }
}
