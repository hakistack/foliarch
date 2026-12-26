//! Box plots, with the proportions of those that Microsoft shows in its help.

use foliarch_core::chart::Series;

use super::axis::Grid;
use super::label::Spot;
use super::plot::{LABEL_GAP, Layer, corners};
use super::text::{Painter, Place, rectangle};

/// Share of its room that a box fills.
const FILLED: f64 = 0.95;

/// Half the length in twips of the lines at the ends of whiskers.
const CAP: f32 = 37.5;

impl Painter<'_, '_, '_> {
    /// Draws the boxes of all series, those of a category next to each other.
    pub fn boxes(&mut self, grid: &Grid, layer: &Layer, gap: f32, spots: &mut Vec<Spot>) {
        let count = layer.group.series.len().max(1) as f64;
        let room = grid.x.slot() / (1.0 + f64::from(gap)) / count;
        let direction = if grid.x.is_reversed() { -1.0 } else { 1.0 };
        for (s, series) in layer.group.series.iter().enumerate() {
            let offset = (s as f64 + 0.5 - count / 2.0) * room * direction;
            let half = room * FILLED / 2.0;
            // The means are on top of the boxes, but below the next series.
            let mut means = Vec::new();
            for index in 0..series.spreads.len() {
                let Some(x) = grid.x.point(index) else {
                    continue;
                };
                if let Some(mean) = self.one_box(grid, s, series, index, [x + offset, half], spots)
                {
                    means.push(mean);
                }
            }
            for pair in means.windows(2) {
                self.line(pair[0], pair[1], series.means.line);
            }
            if let Some(marker) = &series.means.marker {
                means.iter().for_each(|at| self.marker(marker, *at));
            }
        }
    }

    /// Draws a box and returns the place of its mean. `x` has its middle and
    /// half its width.
    fn one_box(
        &mut self,
        grid: &Grid,
        s: usize,
        series: &Series,
        index: usize,
        [x, half]: [f64; 2],
        spots: &mut Vec<Spot>,
    ) -> Option<[f32; 2]> {
        let spread = series.spreads[index].as_ref()?;
        let frame = &series.point(index).frame;
        let at = |x: f64, value: f64| grid.at(x, grid.y.inside(value));
        let is_visible = |value: f64| grid.y.reaches(value, value);
        let [first, median, third] = spread.quartiles;

        self.with_halos(&frame.halos, |painter| {
            for (from, to) in [(first, spread.low), (third, spread.high)] {
                if from == to || !grid.y.reaches(from, to) {
                    continue;
                }
                let end = at(x, to);
                painter.line(at(x, from), end, frame.stroke);
                if is_visible(to) {
                    let [x, y] = end;
                    painter.line([x - CAP, y], [x + CAP, y], frame.stroke);
                }
            }
            if grid.y.reaches(first, third) {
                let area = corners(at(x - half, first), at(x + half, third));
                painter.path(rectangle(area), frame.fill.clone(), frame.stroke);
            }
            if is_visible(median) {
                painter.line(at(x - half, median), at(x + half, median), frame.stroke);
            }
        });
        let marker = series.point(index).marker.as_ref();
        let marker = marker.or(series.style.marker.as_ref());
        for value in spread.points.iter().filter(|value| is_visible(**value)) {
            if let Some(marker) = marker {
                self.marker(marker, at(x, *value));
            }
        }

        let mean = is_visible(spread.mean).then(|| at(x, spread.mean));
        if series.label(index).is_some() {
            let size = |marker: Option<&foliarch_core::chart::Marker>| {
                marker.map_or(0.0, |marker| marker.size / 2.0)
            };
            let [middle, edge] = [at(x, median)[0], at(x + half, median)[0]];
            let sides = spread.quartiles.map(|value| (value, edge, 0.0));
            let ends = [spread.low, spread.high].map(|value| (value, middle, CAP));
            let points = spread.points.iter();
            let points = points.map(|value| (*value, middle, size(marker)));
            let shown = series.means.marker.as_ref();
            let own = shown.map(|marker| (spread.mean, middle, size(Some(marker))));
            let all = sides.into_iter().chain(ends).chain(points).chain(own);
            for (value, x, gap) in all.filter(|(value, ..)| is_visible(*value)) {
                spots.push(Spot {
                    series: s,
                    index,
                    at: [x, at(0.0, value)[1]],
                    place: Place::Right,
                    gap: LABEL_GAP + gap,
                    value,
                    total: 0.0,
                });
            }
        }
        mean
    }
}
