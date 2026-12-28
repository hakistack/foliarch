//! Pictures, shapes and text boxes.

use std::sync::Arc;

use crate::Twips;
use crate::chart::Chart;
use crate::diagram::Diagram;
use crate::geometry::{WHOLE, flip, rectangle};
use crate::word::{
    Alignment, Block, CellAlign, Inline, Paragraph, ParagraphProps, Rgb, RoundBox, Run, RunProps,
    TextDirection,
};

/// An object in a document, either in a line of text or floating.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    /// What is drawn.
    pub content: DrawingContent,
    /// Width.
    pub width: Twips,
    /// Height.
    pub height: Twips,
    /// Turn around the centre in degrees, clockwise.
    pub rotation: f32,
    /// Space that thick lines, shadows and corners of a turned object take
    /// outside of its box: left, top, right, bottom.
    pub overflow: [Twips; 4],
    /// Height of its lower edge above the line of the text, for an object in
    /// the text.
    pub raise: Twips,
    /// Alternative text. An empty one says that the object is only decoration.
    pub description: Option<String>,
    /// Name of the object in the structure that the file gets, or zero.
    pub tag: u32,
    /// Position of a floating object; `None` places it in the line.
    pub placement: Option<Placement>,
    /// Outline that text beside the object follows instead of its box, in
    /// fractions of the width and height and before the rotation.
    pub wrap_outline: Option<Arc<[[f32; 2]]>>,
}

/// What a [`Drawing`] shows.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawingContent {
    /// Raster image.
    Picture(Picture),
    /// Geometric shape, possibly with text.
    Shape(Shape),
    /// Several objects.
    Group(Vec<GroupItem>),
    /// Vector drawing, stretched to the size of the object.
    Canvas(Arc<Canvas>),
    /// Chart, laid out for the size of the object.
    Chart(Arc<Chart>),
    /// Table, whose rows grow with their text.
    Table(Arc<Table>),
    /// Diagram, whose shapes are arranged for the size of the object.
    Diagram(Arc<Diagram>),
    /// Page of a PDF file, counted from zero, stretched to the size of the
    /// object.
    PdfPage(Arc<[u8]>, usize),
    /// Content of another document that was laid out before, by its position among all of
    /// it, stretched to the size of the object.
    Insert(usize),
    /// Content that gives the object its size. The width of the object is the most
    /// that it can take before it is turned and scaled.
    Stage(Arc<Stage>),
}

/// Content that is laid out on its own and drawn as one piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    /// Content.
    pub blocks: Arc<[Block]>,
    /// Space between its edges and the content: left, top, right, bottom.
    pub insets: [Twips; 4],
    /// Whether it is only as wide as its text.
    pub hugs: bool,
    /// Its background and the box around it.
    pub look: Option<(Option<Rgb>, RoundBox)>,
    /// Height that it has at least, and where its content is in it.
    pub least: (Twips, CellAlign),
    /// Height, if it does not follow from the content, which is then cut off.
    pub height: Option<Twips>,
    /// Shapes as large as it.
    pub layers: Vec<StageLayer>,
    /// Maps a point: `x' = a x + c y` and `y' = b x + d y`. The object is as large as
    /// the result.
    pub transform: [f32; 4],
    /// Distance to the right and downwards at which it is drawn, without a change to
    /// its place.
    pub shift: [Twips; 2],
    /// Width and height that it gets smaller for, if it needs more.
    pub room: Option<[Twips; 2]>,
    /// Whether its lines get longer when it gets smaller, so that it stays as wide.
    pub reflows: bool,
}

/// A shape behind or in front of a [`Stage`].
#[derive(Clone, Debug, PartialEq)]
pub struct StageLayer {
    /// The shape.
    pub shape: Shape,
    /// Whether it is behind the content.
    pub is_behind: bool,
    /// Turn around the middle in degrees, clockwise.
    pub turn: f32,
}

impl From<Fill> for DrawingContent {
    /// A rectangle with this interior and no line.
    fn from(fill: Fill) -> Self {
        Self::Shape(Shape {
            outlines: rectangle().outlines(Some(&fill), (None, [None; 2])),
            ..Default::default()
        })
    }
}

impl Drawing {
    /// An object without rotation, description or position.
    pub fn new(content: DrawingContent, width: Twips, height: Twips) -> Self {
        Self {
            content,
            width,
            height,
            rotation: 0.0,
            overflow: [Twips::ZERO; 4],
            raise: Twips::ZERO,
            description: None,
            tag: 0,
            placement: None,
            wrap_outline: None,
        }
    }

    /// Mirrors an object from left to right and from top to bottom. Text stays
    /// readable, but can turn over with the top of its shape.
    pub fn mirror(&mut self, axes: [bool; 2], turns_text: bool) {
        if axes == [false; 2] {
            return;
        }
        if axes[0] != axes[1] {
            self.rotation = -self.rotation;
        }
        let (width, height) = (self.width, self.height);
        match &mut self.content {
            DrawingContent::Picture(picture) => {
                for (mirror, axis) in picture.mirror.iter_mut().zip(axes) {
                    *mirror ^= axis;
                }
            }
            DrawingContent::Shape(shape) => {
                if let Some(text) = shape.text.as_mut().filter(|_| turns_text) {
                    let [left, top, right, bottom] = &mut text.area;
                    if axes[0] {
                        (*left, *right) = (1.0 - *right, 1.0 - *left);
                    }
                    if axes[1] {
                        (*top, *bottom) = (1.0 - *bottom, 1.0 - *top);
                        text.rotation = (text.rotation + 180.0) % 360.0;
                    }
                }
                let warp = shape.text.as_mut().and_then(|text| text.warp.as_mut());
                for guide in warp.into_iter().flat_map(|warp| &mut warp.guides) {
                    flip(guide, axes);
                }
                for outline in &mut shape.outlines {
                    flip(&mut outline.path, axes);
                    if let Some(fill) = &mut outline.fill
                        && let Paint::Picture(picture, _) = &mut fill.paint
                    {
                        for (mirror, axis) in picture.mirror.iter_mut().zip(axes) {
                            *mirror ^= axis;
                        }
                    }
                }
            }
            DrawingContent::Group(items) => {
                for item in items {
                    if axes[0] {
                        item.x = width - item.x - item.drawing.width;
                    }
                    if axes[1] {
                        item.y = height - item.y - item.drawing.height;
                    }
                    item.drawing.mirror(axes, turns_text);
                }
            }
            DrawingContent::Canvas(canvas) => {
                *canvas = canvas.cropped([0.0; 4], axes).into();
            }
            DrawingContent::Chart(_)
            | DrawingContent::Table(_)
            | DrawingContent::Diagram(_)
            | DrawingContent::PdfPage(..)
            | DrawingContent::Insert(_)
            | DrawingContent::Stage(_) => {}
        }
    }

    /// Turns the object, but not its text, as Word does with shapes of its older
    /// formats.
    #[must_use]
    pub fn turned_below_text(mut self, rotation: f32) -> Self {
        self.rotation = rotation;
        let text = match &mut self.content {
            DrawingContent::Shape(shape) if rotation != 0.0 => {
                shape.text.take_if(|text| text.warp.is_none())
            }
            _ => None,
        };
        if text.is_none() {
            return self;
        }
        let (width, height) = (self.width, self.height);
        let label = DrawingContent::Shape(Shape {
            text,
            ..Default::default()
        });
        let items = [self, Self::new(label, width, height)].map(|drawing| GroupItem {
            x: Twips::ZERO,
            y: Twips::ZERO,
            drawing,
        });
        Self::new(DrawingContent::Group(items.into()), width, height)
    }
}

/// An object inside a group.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupItem {
    /// Left edge, from that of the group.
    pub x: Twips,
    /// Top edge, from that of the group.
    pub y: Twips,
    /// The object, whose placement has no meaning.
    pub drawing: Drawing,
}

/// A raster image.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Encoded image file.
    pub data: Arc<[u8]>,
    /// Fractions of the image cut off at the left, top, right and bottom.
    pub crop: [f32; 4],
    /// Whether it is mirrored from left to right and from top to bottom.
    pub mirror: [bool; 2],
}

/// A vector drawing in units of its own, such as a metafile or a chart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Canvas {
    /// Width and height.
    pub size: [f32; 2],
    /// Content in drawing order.
    pub items: Vec<CanvasItem>,
}

impl Canvas {
    /// Cuts off parts of the drawing and then mirrors it from left to right and
    /// from top to bottom.
    #[must_use]
    pub fn cropped(
        &self,
        [left, top, right, bottom]: [f32; 4],
        [mirror_x, mirror_y]: [bool; 2],
    ) -> Self {
        let [width, height] = self.size;
        let (x, y) = (left * width, top * height);
        let size = [
            width * (1.0 - left - right).max(0.001),
            height * (1.0 - top - bottom).max(0.001),
        ];
        let axis = |mirror: bool, start: f32, size: f32| match mirror {
            true => (-1.0, start + size),
            false => (1.0, -start),
        };
        let (scale_x, shift_x) = axis(mirror_x, x, size[0]);
        let (scale_y, shift_y) = axis(mirror_y, y, size[1]);
        let clip = vec![
            PathCommand::Move([x, y]),
            PathCommand::Line([x + size[0], y]),
            PathCommand::Line([x + size[0], y + size[1]]),
            PathCommand::Line([x, y + size[1]]),
            PathCommand::Close,
        ];
        Self {
            size,
            items: vec![CanvasItem::Group {
                transform: [scale_x, 0.0, 0.0, scale_y, shift_x, shift_y],
                clip: Some(clip),
                items: self.items.clone(),
            }],
        }
    }
}

/// Something on a [`Canvas`]. Positions count from the top left corner.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasItem {
    /// Filled or stroked outline.
    Path {
        /// Steps.
        path: Vec<PathCommand>,
        /// Interior.
        fill: Option<Fill>,
        /// Line around it, whose width is in units of the canvas.
        stroke: Option<Stroke>,
    },
    /// One line of text.
    Label(Label),
    /// Image, with its left edge, top edge, width and height.
    Picture([f32; 4], Picture),
    /// Items with coordinates of their own.
    Group {
        /// Maps a point: `x' = a x + c y + e` and `y' = b x + d y + f`.
        transform: [f32; 6],
        /// Outline, in the coordinates of the items, outside of which
        /// nothing shows.
        clip: Option<Vec<PathCommand>>,
        /// Content.
        items: Vec<CanvasItem>,
    },
    /// Shadows and glows of items, which are not drawn themselves.
    Halos {
        /// Shadows and glows of all items together, the lowest first.
        halos: Vec<Halo>,
        /// What has them.
        items: Vec<CanvasItem>,
    },
}

/// One line of text on a [`Canvas`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Label {
    /// Text.
    pub text: String,
    /// Point on the baseline that `align` refers to.
    pub position: [f32; 2],
    /// Which part of the text is at the position.
    pub align: LabelAlign,
    /// Font size in units of the canvas.
    pub size: f32,
    /// Formatting; its font size is not used.
    pub props: RunProps,
    /// Width to stretch or squeeze the text to.
    pub width: Option<f32>,
}

/// Which part of a [`Label`] is at its position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LabelAlign {
    /// The left end.
    #[default]
    Start,
    /// The middle.
    Center,
    /// The right end.
    End,
}

/// How the interior of an outline is painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// Colours.
    pub paint: Paint,
    /// From 0, invisible, to 1.
    pub opacity: f32,
    /// Whether areas that the outline surrounds twice stay empty.
    pub even_odd: bool,
}

impl From<Rgb> for Fill {
    fn from(color: Rgb) -> Self {
        Self {
            paint: Paint::Solid(color),
            opacity: 1.0,
            even_odd: false,
        }
    }
}

impl Fill {
    /// One colour that stands for the fill on white paper, for text on top of
    /// it. Images have none, as in LibreOffice's
    /// `SdrAllFillAttributesHelper::getAverageColor`.
    pub fn color(&self) -> Option<Rgb> {
        let mix = |Rgb(r, g, b): Rgb, Rgb(x, y, z): Rgb, share: f32| {
            let part = |a, b| (f32::from(a) * share + f32::from(b) * (1.0 - share)).round() as u8;
            Rgb(part(r, x), part(g, y), part(b, z))
        };
        let (color, opacity) = match &self.paint {
            Paint::Gradient(gradient) => {
                let (first, last) = (gradient.stops.first()?, gradient.stops.last()?);
                let opacity = (first.opacity + last.opacity) / 2.0;
                (mix(first.color, last.color, 0.5), opacity)
            }
            _ => (self.paint_color()?, 1.0),
        };
        let opacity = (opacity * self.opacity).clamp(0.0, 1.0);
        Some(mix(color, Rgb(255, 255, 255), opacity))
    }

    /// The fill with a changed brightness, from -1 for black to 1 for white.
    #[must_use]
    pub fn shaded(&self, change: f32) -> Self {
        let mut fill = self.clone();
        if change == 0.0 {
            return fill;
        }
        let (grey, amount) = (if change > 0.0 { 255.0 } else { 0.0 }, 1.0 - change.abs());
        let part = |v: u8| (f32::from(v) * amount + grey * (1.0 - amount)).round() as u8;
        let shade = |Rgb(r, g, b): &mut Rgb| [r, g, b].into_iter().for_each(|v| *v = part(*v));
        match &mut fill.paint {
            Paint::Solid(color) => shade(color),
            Paint::Gradient(gradient) => {
                let stops = gradient.stops.iter_mut();
                stops.for_each(|stop| shade(&mut stop.color));
            }
            Paint::Pattern(pattern) => {
                shade(&mut pattern.front);
                shade(&mut pattern.back);
            }
            Paint::Hatch(hatch) => {
                shade(&mut hatch.color);
                hatch.back.iter_mut().for_each(shade);
            }
            Paint::Picture(..) => {}
        }
        fill
    }

    /// The colour, the first of several colours or the mean of a pattern,
    /// whatever the opacity.
    pub fn paint_color(&self) -> Option<Rgb> {
        match &self.paint {
            Paint::Solid(color) => Some(*color),
            Paint::Gradient(gradient) => gradient.stops.first().map(|stop| stop.color),
            Paint::Pattern(pattern) => Some(pattern.mean()),
            Paint::Hatch(hatch) => Some(hatch.back.unwrap_or(Rgb(255, 255, 255))),
            Paint::Picture(..) => None,
        }
    }
}

/// Colours of a [`Fill`].
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    /// One colour.
    Solid(Rgb),
    /// Several colours that run into each other.
    Gradient(Gradient),
    /// Two colours in small squares.
    Pattern(Pattern),
    /// Parallel lines.
    Hatch(Hatch),
    /// Image in tiles, or stretched over the outline.
    Picture(Picture, Option<Tiling>),
}

/// Thin parallel lines, whose first one starts at the edge of the outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Hatch {
    /// Degrees by which the lines are turned clockwise from horizontal ones.
    /// There are as many sets of lines as angles.
    pub angles: Vec<f32>,
    /// Distance between the lines of a set in units of the outline.
    pub distance: f32,
    /// Colour of the lines.
    pub color: Rgb,
    /// Colour between them.
    pub back: Option<Rgb>,
}

/// Squares of two colours that repeat in both directions. Each square is
/// 3/4 pt wide, a pixel on the screens that such patterns were made for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pattern {
    /// Eight rows from the top. The highest bit is the left square, and a set
    /// bit has the colour `front`.
    pub rows: [u8; 8],
    /// Colour of the set squares.
    pub front: Rgb,
    /// Colour of the other squares.
    pub back: Rgb,
}

impl Pattern {
    /// The colour that the squares have from afar.
    pub fn mean(&self) -> Rgb {
        let front: u32 = self.rows.iter().map(|row| row.count_ones()).sum();
        let part = |front_part: u8, back_part: u8| {
            let sum = u32::from(front_part) * front + u32::from(back_part) * (64 - front);
            (sum / 64) as u8
        };
        let (Rgb(r, g, b), Rgb(x, y, z)) = (self.front, self.back);
        Rgb(part(r, x), part(g, y), part(b, z))
    }
}

/// How an image repeats inside an outline. Lengths are in units of the
/// outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tiling {
    /// Width and height of one tile.
    pub size: [f32; 2],
    /// Where the first tile lies in the outline, from 0 for left and top to 1
    /// for right and bottom.
    pub align: [f32; 2],
    /// Distance of the first tile from there.
    pub offset: [f32; 2],
    /// Whether every second column and row is mirrored.
    pub mirror: [bool; 2],
}

impl Tiling {
    /// Tiles of this size from the top left corner of the outline.
    pub fn new(size: [f32; 2]) -> Self {
        Self {
            size,
            align: [0.0; 2],
            offset: [0.0; 2],
            mirror: [false; 2],
        }
    }
}

/// Colours that run into each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// Colours in order of their positions.
    pub stops: Vec<GradientStop>,
    /// Direction.
    pub shape: GradientShape,
}

impl Gradient {
    /// The gradient of a VML shape or of one in the binary formats, whose colours
    /// in order go from the main to the second one. `center` is that of a radial
    /// one. As in LibreOffice's `FillModel::pushToPropMap`.
    pub fn of_shape(
        mut stops: Vec<GradientStop>,
        angle: f32,
        focus: f32,
        center: Option<[f32; 2]>,
    ) -> Self {
        let reversed = |stops: &[GradientStop]| -> Vec<_> {
            let turned = stops.iter().rev().map(|stop| GradientStop {
                position: 1.0 - stop.position,
                ..*stop
            });
            turned.collect()
        };
        if let Some(center) = center {
            if focus.abs() <= 0.5 {
                stops = reversed(&stops);
            }
            let shape = GradientShape::Radial(center);
            return Self { stops, shape };
        }
        if (0.25..=0.75).contains(&focus.abs()) {
            if (focus > 0.0) == (angle < 0.0) {
                stops = reversed(&stops);
            }
            let half = |stop: &GradientStop| GradientStop {
                position: stop.position / 2.0,
                ..*stop
            };
            let first: Vec<_> = stops.iter().map(half).collect();
            let second = reversed(&first);
            stops = first.into_iter().chain(second).collect();
        } else if (focus.abs() <= 0.5) == (angle >= 0.0) {
            stops = reversed(&stops);
        }
        let shape = GradientShape::Linear(90.0 - angle);
        Self { stops, shape }
    }
}

/// A colour of a [`Gradient`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// From 0 to 1.
    pub position: f32,
    /// Colour.
    pub color: Rgb,
    /// From 0, invisible, to 1.
    pub opacity: f32,
}

/// Direction of a [`Gradient`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientShape {
    /// Along a line at this angle in degrees, clockwise from left to right.
    Linear(f32),
    /// Outwards from a point, given in fractions of the outline's size, as far
    /// as its last corner.
    Radial([f32; 2]),
    /// Outwards from a point, given in the same way, in a form that has a size
    /// of its own, whatever the point.
    Around {
        /// The point.
        center: [f32; 2],
        /// Where the last colour is.
        form: GradientForm,
        /// Degrees by which the form is turned clockwise.
        angle: f32,
    },
}

/// Places with the same colour in a [`Gradient`] around a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradientForm {
    /// A circle through the corners of the outline's box.
    Circle,
    /// An ellipse through those corners.
    Ellipse,
    /// A square as wide as the longer side of the box.
    Square,
    /// The box itself.
    Rectangle,
}

/// A geometric shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// Outlines in drawing order.
    pub outlines: Vec<ShapeOutline>,
    /// Text inside.
    pub text: Option<TextBox>,
    /// Shadows and glows, the lowest first.
    pub halos: Vec<Halo>,
}

/// A copy of a shape in one colour behind it, such as a shadow or a glow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Halo {
    /// Colour.
    pub color: Rgb,
    /// From 0, invisible, to 1.
    pub opacity: f32,
    /// Distance from the shape to the right and downwards.
    pub offset: [Twips; 2],
    /// Width and height compared with those of the shape.
    pub scale: [f32; 2],
    /// How far a point moves to the right for each unit it is below `origin`,
    /// and downwards for each unit it is to the right of it.
    pub skew: [f32; 2],
    /// The point of the shape that scale and skew keep in its place, from 0 for
    /// left and top to 1 for right and bottom.
    pub origin: [f32; 2],
    /// How far it reaches beyond the shape on every side.
    pub spread: Twips,
    /// Distance over which its edge fades away, inwards and outwards.
    pub blur: Twips,
}

/// A part of a [`Shape`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShapeOutline {
    /// Steps, in fractions of the shape's width and height.
    pub path: Vec<PathCommand>,
    /// Interior.
    pub fill: Option<Fill>,
    /// Line around it.
    pub stroke: Option<Stroke>,
    /// What is drawn at the start and end of the line.
    pub ends: [Option<LineEnd>; 2],
}

/// An arrowhead or similar mark at the end of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineEnd {
    /// Form.
    pub kind: LineEndKind,
    /// Size across the line in multiples of the line's width, or of
    /// [`Self::THINNEST`] if that is more.
    pub width: f32,
    /// Size along the line in the same unit.
    pub length: f32,
}

impl LineEnd {
    /// Thinnest line, in twips, that marks are in proportion to, as in
    /// LibreOffice.
    pub const THINNEST: f32 = 40.0;

    /// Reads the kind and size of an arrowhead; both formats use similar names.
    pub fn named(kind: &str, width: Option<&str>, length: Option<&str>) -> Option<Self> {
        let kind = match kind {
            "triangle" | "block" => LineEndKind::Triangle,
            "stealth" | "classic" => LineEndKind::Stealth,
            "arrow" | "open" => LineEndKind::Open,
            "diamond" => LineEndKind::Diamond,
            "oval" => LineEndKind::Oval,
            _ => return None,
        };
        let more = if kind == LineEndKind::Open { 0.5 } else { 0.0 };
        let size = |name: Option<&str>| {
            more + match name {
                Some("sm" | "narrow" | "short") => 2.0,
                Some("lg" | "wide" | "long") => 5.0,
                _ => 3.0,
            }
        };
        Some(Self {
            kind,
            width: size(width),
            length: size(length),
        })
    }
}

/// Form of a [`LineEnd`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineEndKind {
    /// Filled triangle.
    Triangle,
    /// Triangle with a notch at the back.
    Stealth,
    /// Two strokes that meet in the tip.
    Open,
    /// Diamond around the end of the line.
    Diamond,
    /// Ellipse around the end of the line.
    Oval,
}

/// One step of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    /// Starts a new contour.
    Move([f32; 2]),
    /// Straight line.
    Line([f32; 2]),
    /// Cubic Bézier curve with two control points and an end point.
    Curve([f32; 2], [f32; 2], [f32; 2]),
    /// Closes the contour.
    Close,
}

/// Lengths of dashes and the gaps after them, in turns.
#[derive(Clone, Copy, Default)]
pub struct Dashes {
    parts: [f32; Self::MOST],
    count: usize,
}

impl Dashes {
    /// Most lengths; others are left out.
    pub const MOST: usize = 24;
}

impl From<&[f32]> for Dashes {
    fn from(all: &[f32]) -> Self {
        let count = all.len().min(Self::MOST);
        let mut parts = [0.0; Self::MOST];
        parts[..count].copy_from_slice(&all[..count]);
        Self { parts, count }
    }
}

impl<const N: usize> From<&[f32; N]> for Dashes {
    fn from(all: &[f32; N]) -> Self {
        Self::from(&all[..])
    }
}

impl std::ops::Deref for Dashes {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        &self.parts[..self.count]
    }
}

impl PartialEq for Dashes {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl std::fmt::Debug for Dashes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

/// A line of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    /// Colour.
    pub color: Rgb,
    /// From 0, invisible, to 1.
    pub opacity: f32,
    /// Width in twips, or in units of the [`Canvas`] that holds the line.
    pub width: f32,
    /// Lengths of dashes and gaps; none for a solid line.
    pub dash: Dashes,
    /// What the lengths of dashes are multiples of, instead of the width.
    pub dash_unit: Option<f32>,
    /// Form of the ends, also of those of dashes.
    pub cap: LineCap,
}

/// Form of the ends of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineCap {
    /// The line ends at its last point.
    #[default]
    Flat,
    /// Half a circle around the last point.
    Round,
    /// Half a square around the last point.
    Square,
}

impl Stroke {
    /// Lengths of dashes and gaps without the caps, which Office counts as part
    /// of the dashes.
    pub fn drawn_dashes(&self) -> impl Iterator<Item = f32> {
        // Some programs draw nothing for a dash without length.
        const LEAST: f32 = 0.01;
        let cap = match self.cap {
            LineCap::Flat => 0.0,
            LineCap::Round | LineCap::Square => 1.0 - LEAST,
        };
        self.dash
            .iter()
            .enumerate()
            .map(move |(i, part)| match i % 2 {
                0 => part - cap,
                _ => part + cap,
            })
    }

    /// Lengths of dashes and gaps. DrawingML and VML use the same names, apart
    /// from their case.
    pub fn dashes(name: &str) -> &'static [f32] {
        match name.to_ascii_lowercase().as_str() {
            "solid" => &[],
            "sysdot" | "shortdot" | "1 1" => &[1.0, 1.0],
            "sysdash" | "shortdash" | "3 1" => &[3.0, 1.0],
            "dot" => &[1.0, 3.0],
            "lgdash" | "longdash" => &[8.0, 3.0],
            "dashdot" => &[4.0, 3.0, 1.0, 3.0],
            "lgdashdot" | "longdashdot" => &[8.0, 3.0, 1.0, 3.0],
            "lgdashdotdot" | "longdashdotdot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
            "sysdashdot" | "shortdashdot" | "3 1 1 1" => &[3.0, 1.0, 1.0, 1.0],
            "sysdashdotdot" | "shortdashdotdot" | "3 1 1 1 1 1" => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            _ => Self::DASHED,
        }
    }

    /// Short dashes.
    pub const DASHED: &'static [f32] = &[4.0, 3.0];

    /// A solid line.
    pub fn solid(color: Rgb, width: f32) -> Self {
        Self {
            color,
            opacity: 1.0,
            width,
            dash: Dashes::default(),
            dash_unit: None,
            cap: LineCap::Flat,
        }
    }
}

/// A table that is an object of its own, as on slides.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// Widths of the columns.
    pub columns: Vec<Twips>,
    /// Rows from the top.
    pub rows: Vec<TableRow>,
    /// Fill below that of the cells.
    pub background: Option<Fill>,
    /// Whether the first row names the columns, and the first column the rows.
    pub has_headers: [bool; 2],
}

/// A row of a [`Table`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableRow {
    /// Least height.
    pub height: Twips,
    /// Cells from the left. A column that a cell to the left or above covers
    /// has none.
    pub cells: Vec<TableCell>,
}

/// A cell of a [`Table`].
#[derive(Clone, Debug, PartialEq)]
pub struct TableCell {
    /// Index of its first column.
    pub column: usize,
    /// Number of columns and rows that it covers.
    pub span: [usize; 2],
    /// Background.
    pub fill: Option<Fill>,
    /// Lines at the left, top, right and bottom.
    pub borders: [Option<TableLine>; 4],
    /// Lines from the top left to the bottom right, and from the bottom left to
    /// the top right.
    pub diagonals: [Option<Stroke>; 2],
    /// Content.
    pub text: TextBox,
}

/// A line between the cells of a table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TableLine {
    /// Its colour and whole width.
    pub stroke: Stroke,
    /// Whether it consists of two lines with a gap between them.
    pub double: bool,
}

/// How a text and its box get along.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextFit {
    /// Text that is too long goes on outside of the box.
    #[default]
    Spill,
    /// The shape gets as high as its text.
    Grow,
    /// The shape gets as high as its text without the space below its last
    /// paragraph.
    GrowToLines,
    /// The text is drawn as large as the box allows, without wrapping.
    Zoom,
    /// The same, but it fills the box, which changes the form of its letters.
    Stretch,
    /// Letters get smaller until the text fits.
    Shrink,
}

impl TextFit {
    /// For formats that only say whether the shape grows.
    pub fn growing(grows: bool) -> Self {
        match grows {
            true => Self::Grow,
            false => Self::Spill,
        }
    }
}

/// Text inside a shape.
#[derive(Clone, Debug, PartialEq)]
pub struct TextBox {
    /// Content. Boxes that share a text all have the whole of it.
    pub blocks: Arc<[Block]>,
    /// The boxes that show the start of the text, with the length of their
    /// lines and the room for them.
    pub before: Vec<[Twips; 2]>,
    /// Whether the text goes on in another box.
    pub continues: bool,
    /// Part of the shape that holds the text, in fractions of its width and
    /// height: left, top, right, bottom.
    pub area: [f32; 4],
    /// Space between the edges of that part and the text: left, top, right,
    /// bottom.
    pub insets: [Twips; 4],
    /// Direction of the lines.
    pub direction: TextDirection,
    /// Whether the text does not turn with the shape.
    pub stays_upright: bool,
    /// Degrees by which the box is turned clockwise against the shape, around its
    /// middle.
    pub rotation: f32,
    /// Whether lines that do not fit into the box are left out.
    pub clips: bool,
    /// Vertical position of the text.
    pub align: CellAlign,
    /// Where in the box the lines are together, as wide as the longest of them.
    /// `None` leaves that to the alignment of each.
    pub place: Option<Alignment>,
    /// Number of columns and the space between them, if there are several.
    pub columns: Option<(u32, Twips)>,
    /// What happens if the text and the box have different sizes.
    pub fit: TextFit,
    /// Colour of text that sets none.
    pub color: Option<Rgb>,
    /// Outlines that the text is bent to, instead of standing in lines.
    pub warp: Option<Box<Warp>>,
}

impl TextBox {
    /// Lines of text that are bent to outlines.
    pub fn word_art(text: &str, props: &RunProps, alignment: Alignment, warp: Warp) -> Self {
        let lines = text.trim_end().lines().map(|line| {
            Block::Paragraph(Paragraph {
                props: ParagraphProps {
                    alignment: Some(alignment),
                    ..Default::default()
                }
                .into(),
                runs: vec![Run {
                    props: props.clone().into(),
                    content: vec![Inline::Text(line.trim().to_owned())],
                    ..Default::default()
                }],
                ..Default::default()
            })
        });
        Self {
            blocks: lines.collect(),
            before: Vec::new(),
            continues: false,
            area: WHOLE,
            insets: [Twips::ZERO; 4],
            direction: TextDirection::Horizontal,
            stays_upright: false,
            rotation: 0.0,
            clips: false,
            align: CellAlign::Center,
            place: None,
            columns: None,
            fit: TextFit::Spill,
            color: None,
            warp: Some(warp.into()),
        }
    }

    /// Lets the lines be longer than the box, by giving the text more room on
    /// the sides that it can grow to.
    pub fn unwrap(&mut self) {
        const ROOM: Twips = Twips(0x4000);
        let first = self.blocks.iter().find_map(|block| match block {
            Block::Paragraph(paragraph) => paragraph.props.alignment,
            _ => None,
        });
        let (start, end) = match self.direction {
            TextDirection::Horizontal => (0, 2),
            TextDirection::Up => (3, 1),
            _ => (1, 3),
        };
        let sides = match self.place.or(first) {
            Some(Alignment::Center) => &[start, end][..],
            Some(Alignment::End) => &[start],
            _ => &[end],
        };
        for side in sides {
            self.insets[*side] -= ROOM;
        }
    }
}

/// Outlines that the letters of a text are bent to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Warp {
    /// Lines along the text, in fractions of the size of the shape. An even
    /// number are pairs of the upper and the lower edge of the text. Of an odd
    /// number, each is a line that the text follows. The lines of the text are
    /// shared among the pairs or lines.
    pub guides: Vec<Vec<PathCommand>>,
    /// Whether text that follows a line keeps its size, unless it is too long,
    /// instead of getting as long as the line.
    pub keeps_size: bool,
    /// Interior of the letters. The outer `None` leaves them the colour of the
    /// text, the inner one leaves them empty.
    pub fill: Option<Option<Fill>>,
    /// Line around the letters.
    pub stroke: Option<Stroke>,
}

/// Position of a floating object and its effect on the text around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Horizontal position.
    pub horizontal: (HorizontalAnchor, Offset),
    /// Vertical position.
    pub vertical: (VerticalAnchor, Offset),
    /// Width as a fraction of an anchor, which replaces the fixed one.
    pub relative_width: Option<(HorizontalAnchor, f32)>,
    /// Height as a fraction of an anchor, which replaces the fixed one.
    pub relative_height: Option<(VerticalAnchor, f32)>,
    /// How text flows around it.
    pub wrap: Wrap,
    /// Space between object and text: left, top, right, bottom.
    pub distance: [Twips; 4],
    /// Drawn behind the text instead of in front of it.
    pub behind_text: bool,
    /// Objects with higher values cover those with lower ones.
    pub order: i64,
}

impl Placement {
    /// The same place, further left unless the object is aligned.
    #[must_use]
    pub fn moved_left(mut self, distance: i32) -> Self {
        if let Offset::Fixed(x) = &mut self.horizontal.1 {
            x.0 = x.0.saturating_sub(distance);
        }
        self
    }
}

/// What a horizontal position counts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HorizontalAnchor {
    /// The page.
    Page,
    /// The area between the page margins.
    Margin,
    /// The column that holds the anchor.
    Column,
    /// The left page margin.
    LeftMargin,
    /// The right page margin.
    RightMargin,
}

/// What a vertical position counts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VerticalAnchor {
    /// The page.
    Page,
    /// The area between the page margins.
    Margin,
    /// The paragraph that holds the anchor.
    Paragraph,
    /// The top page margin.
    TopMargin,
    /// The bottom page margin.
    BottomMargin,
}

/// Position relative to an anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Offset {
    /// Distance from the left or top edge.
    Fixed(Twips),
    /// At the left or top edge.
    Start,
    /// Centred.
    Center,
    /// At the right or bottom edge.
    End,
    /// Distance from the left or top edge as a fraction of the anchor.
    Fraction(f32),
}

/// Where text goes beside a floating object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WrapSide {
    /// On both sides; a line continues on the other side.
    #[default]
    Both,
    /// Only on the left.
    Left,
    /// Only on the right.
    Right,
    /// On the side with more room.
    Largest,
}

/// How text flows around a floating object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wrap {
    /// It does not; object and text overlap.
    #[default]
    None,
    /// Beside the object.
    Square(WrapSide),
    /// Above and below the object only.
    TopAndBottom,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing_is_cropped_and_then_mirrored() {
        let canvas = Canvas {
            size: [100.0, 50.0],
            items: Vec::new(),
        };
        let out = canvas.cropped([0.2, 0.0, 0.3, 0.0], [true, false]);
        assert!((out.size[0] - 50.0).abs() < 1e-3);
        let [CanvasItem::Group { transform, .. }] = out.items.as_slice() else {
            panic!("the drawing is one group");
        };
        // The left edge of the visible part is on the right.
        let [a, _, _, _, shift, _] = *transform;
        assert!((a * 20.0 + shift - 50.0).abs() < 1e-3);
        assert!((a * 70.0 + shift).abs() < 1e-3);
    }
}
