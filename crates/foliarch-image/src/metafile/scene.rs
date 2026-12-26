//! Collects what a metafile draws and keeps it within limits.

use std::sync::Arc;

use foliarch_core::drawing::{CanvasItem, Fill, PathCommand, Picture, Stroke};
use foliarch_core::{DiagnosticKind, Diagnostics};

use super::geometry::{Matrix, Point, Rect, area, ends, even_odd_to_nonzero, reversed, transform};
use crate::raster::Raster;

/// Most path steps, labels and pictures of a drawing.
const MAX_STEPS: usize = 2_000_000;
/// Most outlines whose common part limits the drawing.
const MAX_CLIPS: usize = 16;
/// Edges of an area around everything.
const FAR: f64 = 1e7;

type Path = Arc<[PathCommand]>;

/// The area that shows: what is inside all of these outlines, by the nonzero
/// rule.
#[derive(Clone, Default)]
pub struct Clip(Vec<Path>);

/// How a new area combines with the current one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Combine {
    Replace,
    Intersect,
    Union,
    /// What is in one but not in the other.
    Xor,
    /// The current area without the new one.
    Exclude,
    /// The new area without the current one.
    Complement,
}

impl Clip {
    /// An area where nothing shows.
    pub fn nothing() -> Self {
        Self(vec![Vec::new().into()])
    }

    /// The inside of an outline.
    pub fn new(path: Vec<PathCommand>, even_odd: bool) -> Self {
        let path = match even_odd {
            true => even_odd_to_nonzero(path),
            false => path,
        };
        Self(vec![path.into()])
    }

    /// Combines two areas. Returns `false` if the result is not exact.
    pub fn combine(&mut self, other: Self, mode: Combine) -> bool {
        match mode {
            Combine::Replace => *self = other,
            Combine::Intersect => {
                let new = other.0.into_iter().filter(|new| !self.0.contains(new));
                let new: Vec<_> = new.collect();
                match (self.rect(), new.as_slice()) {
                    // Keeps long series of rectangles short.
                    (Some(old), [new]) if let Some(new) = rect(new) => {
                        let common = Rect {
                            left: old.left.max(new.left),
                            top: old.top.max(new.top),
                            right: old.right.min(new.right),
                            bottom: old.bottom.min(new.bottom),
                        };
                        let is_empty = common.left >= common.right || common.top >= common.bottom;
                        let path = if is_empty { Vec::new() } else { common.path() };
                        self.0 = vec![path.into()];
                    }
                    _ => self.0.extend(new),
                }
                if self.0.len() > MAX_CLIPS {
                    self.0.truncate(MAX_CLIPS);
                    return false;
                }
            }
            Combine::Union => match (self.0.as_slice(), other.0.as_slice()) {
                // Everything shows already.
                ([], _) => {}
                (_, []) => self.0.clear(),
                ([old], [new]) => {
                    let path = old.iter().chain(new.iter()).copied().collect();
                    self.0 = vec![path];
                }
                _ => return false,
            },
            Combine::Exclude => match other.0.as_slice() {
                [] => *self = Self::nothing(),
                [path] => return self.combine(Self(vec![outside(path)]), Combine::Intersect),
                _ => return false,
            },
            Combine::Complement => {
                let mut new = other;
                let is_exact = new.combine(self.clone(), Combine::Exclude);
                *self = new;
                return is_exact;
            }
            Combine::Xor => return false,
        }
        true
    }

    /// Combines two areas and reports a result that is not exact.
    pub fn combine_in(&mut self, scene: &mut Scene, other: Self, mode: Combine) {
        /// Copied steps that take as much time as one drawn step.
        const COPIES_PER_STEP: usize = 8;
        if scene.charge(self.steps() / COPIES_PER_STEP) && !self.combine(other, mode) {
            scene.approximated("a combination of clip regions is not exact");
        }
    }

    pub fn shift(&mut self, [x, y]: Point, scene: &mut Scene) {
        if scene.charge(self.steps()) {
            let matrix = Matrix::shift(x, y);
            for path in &mut self.0 {
                *path = transform(path, &matrix).into();
            }
        }
    }

    /// The area, if it is one upright rectangle.
    fn rect(&self) -> Option<Rect> {
        match self.0.as_slice() {
            [path] => rect(path),
            _ => None,
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self
                .0
                .iter()
                .zip(&other.0)
                .all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }

    fn steps(&self) -> usize {
        self.0.iter().map(|path| path.len()).sum()
    }
}

/// The rectangle that a path consists of.
fn rect(path: &[PathCommand]) -> Option<Rect> {
    let bounds = Rect::of(path)?;
    (path.len() <= 6 && path == bounds.path().as_slice()).then_some(bounds)
}

/// Everything but the inside of a path.
fn outside(path: &[PathCommand]) -> Path {
    let mut out = Rect::new(-FAR, -FAR, FAR, FAR).path();
    // A hole needs the direction opposite to the frame, which has a positive
    // area.
    let contours = path.chunk_by(|_, next| !matches!(next, PathCommand::Move(_)));
    match contours.clone().map(|c| area(&ends(c))).sum::<f64>() > 0.0 {
        true => out.extend(contours.flat_map(reversed)),
        false => out.extend_from_slice(path),
    }
    out.into()
}

/// The drawing so far.
pub struct Scene<'d> {
    /// Finished items, and those that share the clip of the last one.
    items: Vec<CanvasItem>,
    open: Vec<CanvasItem>,
    clip: Clip,
    steps: usize,
    /// Pixels that may still be decoded.
    pub pixels: u64,
    diagnostics: &'d mut Diagnostics,
}

impl<'d> Scene<'d> {
    pub fn new(pixels: u64, diagnostics: &'d mut Diagnostics) -> Self {
        Self {
            items: Vec::new(),
            open: Vec::new(),
            clip: Clip::default(),
            steps: MAX_STEPS,
            pixels,
            diagnostics,
        }
    }

    pub fn finish(mut self) -> Vec<CanvasItem> {
        self.close();
        self.items
    }

    /// Draws something apart from the rest and returns its items.
    pub fn apart<T>(&mut self, draw: impl FnOnce(&mut Self) -> T) -> (T, Vec<CanvasItem>) {
        let items = std::mem::take(&mut self.items);
        let open = std::mem::take(&mut self.open);
        let clip = std::mem::take(&mut self.clip);
        let result = draw(self);
        self.close();
        let drawn = std::mem::replace(&mut self.items, items);
        self.open = open;
        self.clip = clip;
        (result, drawn)
    }

    /// Reports content that is missing.
    pub fn dropped(&mut self, message: impl Into<String>) {
        self.report(DiagnosticKind::Unsupported, message);
    }

    /// Reports content that looks different.
    pub fn approximated(&mut self, message: impl Into<String>) {
        self.report(DiagnosticKind::Approximated, message);
    }

    /// Reports a record whose type has no meaning here.
    pub fn unknown(&mut self, format: &str, kind: u32) {
        self.dropped(format!("{format} records of type {kind:#x} were left out"));
    }

    pub fn malformed(&mut self, message: impl Into<String>) {
        self.report(DiagnosticKind::Malformed, message);
    }

    fn report(&mut self, kind: DiagnosticKind, message: impl Into<String>) {
        /// Most different problems of a file, so that a damaged one leaves room
        /// for those of the document.
        const MAX_DISTINCT: usize = 50;
        let message = match self.diagnostics.len() < MAX_DISTINCT {
            true => message.into(),
            false => "a metafile has many other problems".into(),
        };
        self.diagnostics.report(kind, "image.metafile", message);
    }

    /// Whether the drawing has reached its limit.
    pub fn is_full(&self) -> bool {
        self.steps == 0
    }

    /// Counts work of a certain size. Returns `false` when it is too much.
    pub fn charge(&mut self, steps: usize) -> bool {
        if self.steps == 0 {
            return false;
        }
        self.steps = self.steps.saturating_sub(steps.saturating_add(1));
        if self.steps == 0 {
            self.dropped("a metafile is too complex; the rest was left out");
        }
        self.steps > 0
    }

    pub fn add(&mut self, clip: &Clip, item: CanvasItem) {
        let steps = match &item {
            CanvasItem::Path { path, .. } => path.len(),
            CanvasItem::Label(label) => label.text.len(),
            CanvasItem::Picture(..) => 1,
            CanvasItem::Group { items, .. } | CanvasItem::Halos { items, .. } => items.len(),
        };
        if !self.charge(steps) {
            return;
        }
        if !self.clip.is_same(clip) {
            self.close();
            self.clip = clip.clone();
            self.charge(clip.steps());
        }
        self.open.push(item);
    }

    /// Wraps the open items in their clip.
    fn close(&mut self) {
        let mut items = std::mem::take(&mut self.open);
        if items.is_empty() {
            return;
        }
        for path in self.clip.0.iter().rev() {
            items = vec![CanvasItem::Group {
                transform: Matrix::IDENTITY.to_f32(),
                clip: Some(path.to_vec()),
                items,
            }];
        }
        self.items.append(&mut items);
    }

    pub fn path(
        &mut self,
        clip: &Clip,
        path: Vec<PathCommand>,
        fill: Option<Fill>,
        stroke: Option<Stroke>,
    ) {
        if path.len() > 1 && (fill.is_some() || stroke.is_some()) {
            self.add(clip, CanvasItem::Path { path, fill, stroke });
        }
    }

    /// Draws a picture whose unit square is mapped by `matrix`.
    pub fn picture(&mut self, clip: &Clip, matrix: &Matrix, mut picture: Picture) {
        let [a, b, c, d, e, f] = matrix.0;
        if b == 0.0 && c == 0.0 {
            let rect = Rect::sized([e, f, a, d]);
            let [mirror_x, mirror_y] = &mut picture.mirror;
            *mirror_x ^= a < 0.0;
            *mirror_y ^= d < 0.0;
            let place = [rect.left, rect.top, rect.width(), rect.height()];
            let place = place.map(super::geometry::limited);
            return self.add(clip, CanvasItem::Picture(place, picture));
        }
        // Backends divide by the size, so it should not be tiny.
        const UNIT: f64 = 1000.0;
        let matrix = Matrix::scale(1.0 / UNIT, 1.0 / UNIT).then(matrix);
        self.add(
            clip,
            CanvasItem::Group {
                transform: matrix.to_f32(),
                clip: None,
                items: vec![CanvasItem::Picture(
                    [0.0, 0.0, UNIT as f32, UNIT as f32],
                    picture,
                )],
            },
        );
    }

    /// Turns pixels into a picture.
    pub fn encode(&mut self, raster: &Raster) -> Option<Arc<[u8]>> {
        match raster.to_png() {
            Ok(data) => Some(data.into()),
            Err(error) => {
                self.dropped(format!("a bitmap was left out: {error}"));
                None
            }
        }
    }

    /// Counts pixels against the limit after decoding them.
    pub fn spend(&mut self, raster: &Raster) {
        self.pixels = self
            .pixels
            .saturating_sub(raster.pixels.len().try_into().unwrap_or(u64::MAX));
    }
}
