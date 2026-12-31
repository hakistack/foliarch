//! Finds lines of text.

use std::ops::Range;

use foliarch_core::Error;

use crate::view::{Grid, View};
use crate::{Reader, failure};

/// Longest side of the picture that the network sees.
const MAX_SIDE: f32 = 1600.0;
/// The network halves its picture this often.
const STEP: usize = 32;
/// Mean and spread of the colours that the network learned with.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];
/// Difference of brightness within a column or a row up to which it is only paper.
const PAPER: f32 = 16.0;
/// How likely a pixel has to be part of a line, and a line to be one.
const PIXEL: f32 = 0.2;
const LINE: f32 = 0.45;
/// Pixels that are this likely keep apart what others join, such as a line and
/// the signature over it.
const SURE_PIXEL: f32 = 0.8;
/// How much higher than most lines an area is that may be several.
const TALL: f32 = 2.0;
/// The network marks the middle of a line; this makes it as high as the text.
const GROWTH: f32 = 1.4;
/// The same for areas of sure pixels, which are smaller.
const SURE_GROWTH: f32 = 2.2;
/// Shortest side of a marked area.
const MIN_SIDE: f32 = 3.0;
/// Most lines of a picture.
const MAX_LINES: usize = 10_000;

/// A rectangle around a line, in pixels of the picture.
#[derive(Clone, Debug, Default)]
pub struct Region {
    pub center: [f32; 2],
    /// Length in the direction of reading.
    pub width: f32,
    pub height: f32,
    /// Clockwise, in radians.
    pub angle: f32,
    /// What the region may consist of if it makes no sense as one line.
    pub parts: Vec<Region>,
}

impl Reader {
    pub(crate) fn detect(&self, view: &View) -> Result<Vec<Region>, Error> {
        let size = [view.width, view.height].map(|v| v as f32);
        let scale = (MAX_SIDE / size[0].max(size[1])).min(1.0);
        let size = size.map(|v| ((v * scale / STEP as f32).round() as usize).max(1) * STEP);
        let [columns, rows] = size;
        let square = [
            view.width as f32 / columns as f32,
            view.height as f32 / rows as f32,
        ];
        let pixels = view.sample(&Grid {
            origin: [0.0; 2],
            right: [square[0], 0.0],
            down: [0.0, square[1]],
            size,
        });
        // The empty edges of a page are no work.
        let Some([across, down]) = used(&pixels, columns) else {
            return Ok(Vec::new());
        };
        let corner = [across.start as f32, down.start as f32];
        let part = down
            .clone()
            .flat_map(|row| &pixels[row * columns..][across.clone()]);
        let [columns, rows] = [across.len(), down.len()];
        // The network expects blue, green and red.
        let input = part.flat_map(|[r, g, b]| {
            let colors = [*b, *g, *r];
            std::array::from_fn::<_, 3, _>(|i| (colors[i] / 255.0 - MEAN[i]) / SPREAD[i])
        });
        let output = self.detector.run(input.collect(), [1, rows, columns, 3]);
        let output = output.map_err(failure)?;
        if output.shape != [1, 1, rows, columns] {
            return Err(failure("the result of the detector has another size"));
        }
        let map = output.data;
        let found = areas(&map, columns, PIXEL, GROWTH);
        let to_picture = |region: Region| {
            // Squares of the grid are nearly as wide as high.
            let [x, y] = region.center;
            let (sin, cos) = region.angle.sin_cos();
            let along = (cos * square[0]).hypot(sin * square[1]);
            let across = (sin * square[0]).hypot(cos * square[1]);
            Region {
                center: [(x + corner[0]) * square[0], (y + corner[1]) * square[1]],
                width: region.width * along,
                height: region.height * across,
                angle: (sin * square[1]).atan2(cos * square[0]),
                parts: Vec::new(),
            }
        };
        let mut heights: Vec<_> = found.iter().map(|area| area.region.height).collect();
        heights.sort_by(f32::total_cmp);
        let usual = heights.get(heights.len() / 2).copied().unwrap_or(0.0);
        let regions = found.into_iter().map(|area| {
            let is_tall = area.region.height > TALL * usual;
            let parts = match is_tall {
                true => area.parts(&map, columns),
                false => Vec::new(),
            };
            Region {
                parts: parts.into_iter().map(&to_picture).collect(),
                ..to_picture(area.region)
            }
        });
        Ok(regions.collect())
    }
}

/// The columns and rows that have more than paper, with some around them, or nothing on an
/// empty page. Their numbers are multiples of what the network needs.
fn used(pixels: &[[f32; 3]], columns: usize) -> Option<[Range<usize>; 2]> {
    let rows = pixels.len() / columns;
    let bright = |[r, g, b]: [f32; 3]| (r + 2.0 * g + b) / 4.0;
    // The darkest and brightest pixel of each column and row.
    let [mut across, mut down] = [columns, rows].map(|count| vec![[f32::MAX, f32::MIN]; count]);
    for (y, row) in pixels.chunks_exact(columns).enumerate() {
        for (x, pixel) in row.iter().enumerate() {
            let value = bright(*pixel);
            for [low, high] in [&mut across[x], &mut down[y]] {
                *low = low.min(value);
                *high = high.max(value);
            }
        }
    }
    let part = |spans: &[[f32; 2]]| {
        let is_used = |[low, high]: &[f32; 2]| high - low > PAPER;
        let first = spans.iter().position(is_used)?;
        let last = spans.iter().rposition(is_used)?;
        let from = first.saturating_sub(STEP) / STEP * STEP;
        let to = (last + 1 + STEP).next_multiple_of(STEP).min(spans.len());
        Some(from..to)
    };
    Some([part(&across)?, part(&down)?])
}

/// Pixels next to each other in one row.
struct Run {
    row: usize,
    from: usize,
    to: usize,
    parent: usize,
}

/// Pixels that touch each other.
struct Area {
    region: Region,
    /// Row, first column and column after the last one.
    runs: Vec<[usize; 3]>,
}

impl Area {
    /// Smaller areas within this one, if there are several.
    fn parts(&self, map: &[f32], columns: usize) -> Vec<Region> {
        let first = self.runs.first().map_or(0, |run| run[0]);
        let last = self.runs.last().map_or(0, |run| run[0]);
        let mut own = vec![0.0; (last + 1 - first) * columns];
        for &[row, from, to] in &self.runs {
            let start = (row - first) * columns;
            own[start + from..start + to]
                .copy_from_slice(&map[row * columns + from..row * columns + to]);
        }
        let mut parts = areas(&own, columns, SURE_PIXEL, SURE_GROWTH);
        if parts.len() < 2 {
            parts.clear();
        }
        let shifted = parts.into_iter().map(|Area { mut region, .. }| {
            region.center[1] += first as f32;
            region
        });
        shifted.collect()
    }
}

/// The areas whose pixels are likely, as rectangles in any direction.
fn areas(map: &[f32], columns: usize, min: f32, growth: f32) -> Vec<Area> {
    let mut runs: Vec<Run> = Vec::new();
    let mut above = 0..0;
    for (row, values) in map.chunks_exact(columns).enumerate() {
        let start = runs.len();
        let mut from = None;
        for (x, value) in values.iter().chain([&0.0]).enumerate() {
            match (from, *value > min) {
                (None, true) => from = Some(x),
                (Some(first), false) => {
                    let parent = runs.len();
                    runs.push(Run {
                        row,
                        from: first,
                        to: x,
                        parent,
                    });
                    from = None;
                }
                _ => {}
            }
        }
        // Runs touch at corners, too.
        let mut other = above.start;
        for index in start..runs.len() {
            while other < above.end && runs[other].to < runs[index].from {
                other += 1;
            }
            let mut next = other;
            while next < above.end && runs[next].from <= runs[index].to {
                let (a, b) = (root(&mut runs, next), root(&mut runs, index));
                runs[a.max(b)].parent = a.min(b);
                next += 1;
            }
        }
        above = start..runs.len();
    }

    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut places = vec![usize::MAX; runs.len()];
    for index in 0..runs.len() {
        let root = root(&mut runs, index);
        if places[root] == usize::MAX {
            places[root] = groups.len();
            groups.push(Vec::new());
        }
        groups[places[root]].push(index);
    }
    let mut out = Vec::new();
    for group in groups {
        let own = group.iter().map(|index| &runs[*index]);
        let own: Vec<_> = own.map(|run| [run.row, run.from, run.to]).collect();
        let mut points = Vec::new();
        let (mut sum, mut count) = (0.0, 0);
        for &[row, first, end] in &own {
            let [y, from, to] = [row, first, end].map(|v| v as f32);
            points.extend([[from, y], [to, y], [from, y + 1.0], [to, y + 1.0]]);
            let values = &map[row * columns + first..row * columns + end];
            sum += values.iter().sum::<f32>();
            count += values.len();
        }
        if sum / (count as f32) < LINE || out.len() == MAX_LINES {
            continue;
        }
        if let Some(region) = smallest_rectangle(points)
            && region.width.min(region.height) >= MIN_SIDE
        {
            let (width, height) = (region.width, region.height);
            let growth = growth * width * height / (width + height);
            let region = Region {
                width: width + growth,
                height: height + growth,
                ..region
            };
            out.push(Area { region, runs: own });
        }
    }
    out
}

fn root(runs: &mut [Run], mut index: usize) -> usize {
    while runs[index].parent != index {
        runs[index].parent = runs[runs[index].parent].parent;
        index = runs[index].parent;
    }
    index
}

/// The smallest rectangle around points, read along its longer side unless it
/// is nearly a square.
fn smallest_rectangle(mut points: Vec<[f32; 2]>) -> Option<Region> {
    let hull = hull(&mut points);
    let mut best: Option<(f32, Region)> = None;
    for (index, from) in hull.iter().enumerate() {
        let to = hull[(index + 1) % hull.len()];
        let angle = (to[1] - from[1]).atan2(to[0] - from[0]);
        let (sin, cos) = angle.sin_cos();
        let mut low = [f32::MAX; 2];
        let mut high = [f32::MIN; 2];
        for [x, y] in &hull {
            for (axis, v) in [x * cos + y * sin, y * cos - x * sin]
                .into_iter()
                .enumerate()
            {
                low[axis] = low[axis].min(v);
                high[axis] = high[axis].max(v);
            }
        }
        let [width, height] = [high[0] - low[0], high[1] - low[1]];
        if best
            .as_ref()
            .is_some_and(|(area, _)| *area <= width * height)
        {
            continue;
        }
        let [u, v] = [(low[0] + high[0]) / 2.0, (low[1] + high[1]) / 2.0];
        let region = Region {
            center: [u * cos - v * sin, u * sin + v * cos],
            width,
            height,
            angle,
            parts: Vec::new(),
        };
        best = Some((width * height, region));
    }
    best.map(|(_, region)| upright(region))
}

/// The same rectangle, seen in the direction in which it is probably read.
fn upright(mut region: Region) -> Region {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let quarter = |region: &mut Region| {
        region.angle += FRAC_PI_2;
        (region.width, region.height) = (region.height, region.width);
    };
    // From left to right, within 45 degrees.
    region.angle = region.angle.rem_euclid(PI);
    if region.angle > PI - FRAC_PI_4 {
        region.angle -= PI;
    } else if region.angle > FRAC_PI_4 {
        region.angle -= PI;
        quarter(&mut region);
    }
    if region.height > 1.5 * region.width {
        quarter(&mut region);
    }
    region
}

/// The corners of the convex outline of points.
fn hull(points: &mut Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    let turns_right = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) <= 0.0
    };
    let chain = |points: &mut dyn Iterator<Item = &[f32; 2]>| {
        let mut out: Vec<[f32; 2]> = Vec::new();
        for point in points {
            while let [.., a, b] = out[..]
                && turns_right(a, b, *point)
            {
                out.pop();
            }
            out.push(*point);
        }
        out.pop();
        out
    };
    let mut out = chain(&mut points.iter());
    out.extend(chain(&mut points.iter().rev()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map with sure pixels in the rectangles, given by their corners.
    fn map(columns: usize, rows: usize, inside: impl Fn(f32, f32) -> bool) -> Vec<f32> {
        let places = (0..rows).flat_map(|y| (0..columns).map(move |x| (x as f32, y as f32)));
        places
            .map(|(x, y)| if inside(x, y) { 0.9 } else { 0.0 })
            .collect()
    }

    #[test]
    fn only_what_is_used_of_a_page_is_looked_at() {
        let page = |ink: &[[usize; 2]]| {
            let mut page = vec![[250.0; 3]; 320 * 640];
            for [x, y] in ink {
                page[y * 320 + x] = [20.0; 3];
            }
            used(&page, 320)
        };
        assert_eq!(page(&[]), None);
        assert_eq!(page(&[[100, 200]]), Some([64..160, 160..256]));
        assert_eq!(page(&[[0, 330], [319, 639]]), Some([0..320, 288..640]));
    }

    #[test]
    fn a_line_grows_around_what_the_network_marks() {
        let map = map(100, 50, |x, y| {
            (10.0..70.0).contains(&x) && (20.0..26.0).contains(&y)
        });
        let found = areas(&map, 100, PIXEL, GROWTH);
        let [Area { region, .. }] = &found[..] else {
            panic!("{} areas", found.len());
        };
        // The network leaves out as much on each side as 0.7 times the area over
        // half of the outline.
        let growth = 1.4 * 360.0 / 66.0;
        assert_eq!(region.center, [40.0, 23.0]);
        assert!((region.width - 60.0 - growth).abs() < 0.01);
        assert!((region.height - 6.0 - growth).abs() < 0.01);
        assert_eq!(region.angle, 0.0);
    }

    #[test]
    fn lines_keep_their_slope_and_steep_ones_are_read_along() {
        for (degrees, expected) in [
            (10.0_f32, 10.0),
            (-30.0, -30.0),
            (80.0, 80.0),
            (100.0, 100.0),
        ] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let map = map(200, 200, |x, y| {
                let (x, y) = (x - 100.0, y - 100.0);
                (x * cos + y * sin).abs() < 60.0 && (y * cos - x * sin).abs() < 5.0
            });
            let found = areas(&map, 200, PIXEL, GROWTH);
            assert_eq!(found.len(), 1);
            let region = &found[0].region;
            assert!(
                (region.angle.to_degrees() - expected).abs() < 2.0,
                "{degrees}"
            );
            assert!(region.width > 4.0 * region.height);
        }
    }

    #[test]
    fn a_line_and_what_touches_it_come_apart() {
        // Two lines and unsure pixels between them.
        let mut map = map(100, 60, |x, y| {
            x > 9.0 && x < 90.0 && (y - 30.0).abs() > 8.0 && (y - 30.0).abs() < 16.0
        });
        for y in 20..40 {
            map[y * 100 + 50] = 0.5;
        }
        let found = areas(&map, 100, PIXEL, GROWTH);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].parts(&map, 100).len(), 2);
    }
}
