//! Gradients between a point and an outline around it.

use super::geometry::{Point, Rect};
use super::objects::{Ink, Shares, Stops, color_at};
use super::scene::Scene;
use crate::raster::Raster;

/// A gradient of `BrushTypePathGradient`.
pub struct Radial {
    /// Corners of the outline.
    pub outline: Vec<Point>,
    pub center: Point,
    /// Colour at the centre.
    pub inner: Ink,
    /// Colours at the corners; the last one is also that of all others.
    pub outer: Vec<Ink>,
    /// Colours from the centre outwards that replace the others.
    pub stops: Stops,
    /// Shares of the outer colour at distances from the centre.
    pub shares: Shares,
}

impl Radial {
    /// Draws the gradient into an image of its bounds: a triangle between the
    /// centre and each side, as in `EmfPlusHelperData::EMFPPlusFillPolygon` of
    /// LibreOffice's `emfphelperdata.cxx`.
    pub fn raster(&self, bounds: &Rect, scene: &mut Scene) -> Option<Raster> {
        const SIZE: f64 = 256.0;
        /// Pixels that take as much time as one step.
        const PIXELS_PER_STEP: usize = 16;
        let scale = SIZE / bounds.width().max(bounds.height());
        if !scale.is_finite() || self.outline.len() < 3 {
            return None;
        }
        let [width, height] =
            [bounds.width(), bounds.height()].map(|size| (size * scale).round().clamp(1.0, SIZE));
        // Corners in pixels.
        let place = |[x, y]: Point| {
            [
                (x - bounds.left) / bounds.width() * width,
                (y - bounds.top) / bounds.height() * height,
            ]
        };
        let mut raster = Raster::new(width as u32, height as u32, [0; 4], scene.pixels).ok()?;
        scene.spend(&raster);
        // Every pixel looks for its place among the colours.
        let stops = 1 + (self.stops.len() + self.shares.len()) / PIXELS_PER_STEP;
        let center = place(self.center);
        let next = self.outline.iter().enumerate().cycle().skip(1);
        for ((i, from), (j, to)) in self.outline.iter().enumerate().zip(next) {
            let corners = [center, place(*from), place(*to)];
            let area = Rect::around(corners)?;
            let edge = |low: f64, high: f64, size: f64| {
                let low = (low - 1.0).clamp(0.0, size) as usize;
                low..(high + 1.0).clamp(0.0, size).ceil() as usize
            };
            let columns = edge(area.left, area.right, width);
            let rows = edge(area.top, area.bottom, height);
            if !scene.charge(columns.len() * rows.len() * stops / PIXELS_PER_STEP) {
                return None;
            }
            let colors = [i, j].map(|i| self.outer_ink(i));
            for y in rows {
                let row = raster.row_mut(y as u32);
                for x in columns.clone() {
                    let at = [x as f64 + 0.5, y as f64 + 0.5];
                    if let (Some([a, b]), Some(pixel)) = (weights(corners, at), row.get_mut(x)) {
                        *pixel = self.ink(colors, a, b).pixel();
                    }
                }
            }
        }
        Some(raster)
    }

    fn outer_ink(&self, index: usize) -> Ink {
        let ink = self.outer.get(index).or(self.outer.last());
        ink.copied().unwrap_or(self.inner)
    }

    /// The colour at a place with the shares `a` and `b` of two corners.
    fn ink(&self, [first, second]: [Ink; 2], a: f64, b: f64) -> Ink {
        let distance = (a + b).min(1.0);
        if !self.stops.is_empty() {
            return color_at(&self.stops, distance);
        }
        let share = match (a + b) > 0.0 {
            true => b / (a + b),
            false => 0.0,
        };
        self.inner
            .mix(first.mix(second, share), self.share(distance))
    }

    fn share(&self, distance: f64) -> f64 {
        let after = self.shares.iter().position(|(at, _)| *at >= distance);
        let index = after.unwrap_or(self.shares.len());
        let before = index.checked_sub(1).and_then(|i| self.shares.get(i));
        match (before, self.shares.get(index)) {
            (Some((a, low)), Some((b, high))) => low + (high - low) * (distance - a) / (b - a),
            (_, Some((_, share))) | (Some((_, share)), None) => *share,
            (None, None) => distance,
        }
    }
}

/// How much the second and the third corner of a triangle count at a point,
/// or `None` outside of it. Points just beyond its sides count as inside, so
/// that no gaps remain.
fn weights([center, a, b]: [Point; 3], [x, y]: Point) -> Option<[f64; 2]> {
    /// Reach beyond the outline in pixels.
    const MARGIN: f64 = 1.0;
    let ([ax, ay], [bx, by]) = (
        [a[0] - center[0], a[1] - center[1]],
        [b[0] - center[0], b[1] - center[1]],
    );
    let (x, y) = (x - center[0], y - center[1]);
    let double_area = ax * by - ay * bx;
    let (first, second) = (
        (x * by - y * bx) / double_area,
        (ax * y - ay * x) / double_area,
    );
    let height = double_area.abs() / (bx - ax).hypot(by - ay);
    let is_inside = first >= -1e-6 && second >= -1e-6 && (first + second - 1.0) * height <= MARGIN;
    is_inside.then(|| [first.max(0.0), second.max(0.0)])
}
