//! Bends text to outlines, as WordArt does.
//!
//! The method is that of LibreOffice's
//! `svx/source/customshapes/EnhancedCustomShapeFontWork.cxx` (MPL-2.0). The
//! text is laid out as usual, and the outlines of its letters are then moved.

use std::ops::Range;

use foliarch_core::drawing::{Fill, PathCommand, Stroke, TextBox, Warp};
use foliarch_core::word::{Alignment, Block, CellAlign, ParagraphProps, Rgb};
use foliarch_core::{DiagnosticKind, Result};
use skrifa::outline::OutlinePen;

use crate::display::{Area, GlyphRun, Item, Outline, TextMode};
use crate::flow::{Column, Flow, paragraph_props};
use crate::fonts::{DocumentFont, FontSet};

type Point = [f32; 2];

/// Length of lines that never break by themselves, in twips.
const ENDLESS: i32 = 10_000_000;

/// Most letters of a text that is bent.
const MAX_LETTERS: usize = 5000;

/// Straight parts that stand for a curve of a guide.
const GUIDE_PARTS: usize = 32;

/// A letter whose outline counts from the start of its line.
pub(crate) struct Letter {
    /// Points of each contour.
    pub contours: Vec<Vec<Point>>,
    color: Rgb,
    /// Width of a line that makes it bold, if the font has no bold letters.
    pub weight: Option<f32>,
}

/// A line of text.
struct Line {
    letters: Vec<Letter>,
    /// Box around the letters: left, top, right, bottom.
    bounds: [f32; 4],
    /// Font size.
    size: f32,
}

impl Flow<'_, '_> {
    /// Draws text along the guides of `warp` in an area. Returns `None` if the
    /// text cannot be bent.
    pub(crate) fn warped_text(
        &mut self,
        source: &TextBox,
        warp: &Warp,
        area: Area,
        column: &Column,
    ) -> Result<Option<Vec<Item>>> {
        let size = [area.width, area.height];
        let guides: Vec<_> = warp
            .guides
            .iter()
            .filter_map(|g| Guide::new(g, size))
            .collect();
        if guides.is_empty() || area.width <= 0.0 || area.height <= 0.0 {
            return Ok(Some(Vec::new()));
        }
        let mut blocks = source.blocks.to_vec();
        let mut alignment = None;
        for block in &mut blocks {
            if let Block::Paragraph(paragraph) = block {
                let props = paragraph_props(self.doc, paragraph, &ParagraphProps::default());
                let is_rtl = props.rtl == Some(true);
                alignment.get_or_insert(match props.alignment {
                    Some(Alignment::Center) => 0.5,
                    Some(Alignment::End) if is_rtl => 0.0,
                    Some(Alignment::End) => 1.0,
                    _ if is_rtl => 1.0,
                    _ => 0.0,
                });
                paragraph.props.alignment = Some(Alignment::Start);
                // The fill of the warp has it already.
                for run in &mut paragraph.runs {
                    run.props.transparency = Some(0);
                }
            }
        }
        let mut inner = Column {
            width: ENDLESS,
            ..column.clone()
        };
        let counters = self.counters.clone();
        let (placed, _) = self.stack(&blocks, &mut inner)?;
        let count: usize = placed.iter().map(|line| letter_count(&line.items)).sum();
        if count > MAX_LETTERS {
            self.diagnostics.report(
                DiagnosticKind::Approximated,
                "layout.word-art",
                "a long text that follows a shape is drawn on straight lines",
            );
            self.counters = counters;
            return Ok(None);
        }
        let mut lines = Vec::new();
        let mut size = 240.0;
        for line in placed {
            let line = Line::new(&line.items, &self.fonts, size);
            size = line.size;
            lines.push(line);
        }
        let fit = Fit {
            align: alignment.unwrap_or(0.0),
            keeps_size: warp.keeps_size,
            anchor: match source.align {
                CellAlign::Top => 0.5,
                CellAlign::Center => 0.0,
                CellAlign::Bottom => -0.5,
            },
        };
        match guides.len() % 2 {
            0 => fit.between(&mut lines, &guides),
            _ => fit.along(&mut lines, &guides),
        }
        Ok(Some(paint(&lines, warp, area)))
    }
}

fn letter_count(items: &[Item]) -> usize {
    let letters = items.iter().map(|item| match item {
        Item::Text(run) if run.mode != TextMode::Decoration => run.glyphs.len(),
        _ => 0,
    });
    letters.sum()
}

/// Turns letters into paths, one for each colour in a row.
fn paint(lines: &[Line], warp: &Warp, area: Area) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut path = Vec::new();
    let mut letters = lines.iter().flat_map(|line| &line.letters).peekable();
    while let Some(letter) = letters.next() {
        for contour in &letter.contours {
            for (i, [x, y]) in contour.iter().enumerate() {
                let point = [x / area.width, y / area.height];
                path.push(match i {
                    0 => PathCommand::Move(point),
                    _ => PathCommand::Line(point),
                });
            }
            path.push(PathCommand::Close);
        }
        let look = (letter.color, letter.weight);
        // A fill spreads over the whole text.
        let goes_on = |next: &&Letter| warp.fill.is_some() || (next.color, next.weight) == look;
        if letters.peek().is_some_and(goes_on) || path.is_empty() {
            continue;
        }
        let fill = match &warp.fill {
            Some(fill) => fill.clone(),
            None => Some(Fill::from(letter.color)),
        };
        let bold = letter.weight.and_then(|weight| {
            let fill = fill.as_ref()?;
            Some(Stroke {
                opacity: fill.opacity,
                ..Stroke::solid(fill.paint_color()?, weight)
            })
        });
        let outline = Outline {
            path: std::mem::take(&mut path).into(),
            fill,
            stroke: warp.stroke.or(bold),
        };
        out.push(Item::Path(area, Box::new(outline)));
    }
    out
}

/// The outlines of the letters of a run.
pub(crate) fn letters(run: &GlyphRun, fonts: &FontSet) -> Vec<Letter> {
    let font = fonts.get(run.font);
    let slope = if font.synthetic_italic {
        DocumentFont::ITALIC_SLOPE
    } else {
        0.0
    };
    let mut out = Vec::new();
    let mut x = run.x;
    for glyph in &run.glyphs {
        let from = [
            x + glyph.x_offset * run.size,
            run.y - glyph.y_offset * run.size,
        ];
        x += glyph.advance * run.size;
        let mut pen = Pen {
            contours: Vec::new(),
            scale: run.size / font.face.units_per_em,
        };
        if !font.face.outline(glyph.id, &mut pen) {
            continue;
        }
        pen.contours.retain(|contour| contour.len() > 2);
        for point in pen.contours.iter_mut().flatten() {
            let [right, up] = *point;
            let across = right + slope * up;
            *point = match run.upright {
                false => [from[0] + across * run.stretch, from[1] - up],
                // Turned around the middle of its square.
                true => {
                    let half = run.size / 2.0;
                    let middle = DocumentFont::EM_MIDDLE * run.size;
                    [from[0] + half + middle - up, run.y - middle + half - across]
                }
            };
        }
        out.push(Letter {
            contours: pen.contours,
            color: run.color,
            weight: font
                .synthetic_bold
                .then_some(run.size * DocumentFont::BOLD_STROKE),
        });
    }
    out
}

impl Line {
    fn new(items: &[Item], fonts: &FontSet, size: f32) -> Self {
        let mut line = Self {
            letters: Vec::new(),
            bounds: NOTHING,
            size: 0.0,
        };
        for item in items {
            let Item::Text(run) = item else {
                continue;
            };
            if run.mode == TextMode::Decoration {
                continue;
            }
            line.size = line.size.max(run.size);
            line.letters.extend(letters(run, fonts));
        }
        // Lines without text are as high as the one before.
        if line.size == 0.0 {
            line.size = size;
        }
        line.measure();
        line
    }

    fn measure(&mut self) {
        let bounds = self.letters.iter().map(Letter::bounds);
        self.bounds = bounds.fold(NOTHING, union);
    }

    fn width(&self) -> f32 {
        (self.bounds[2] - self.bounds[0]).max(0.0)
    }

    fn middle(&self) -> f32 {
        (self.bounds[1] + self.bounds[3]) / 2.0
    }

    fn change(&mut self, change: impl Fn(Point) -> Point) {
        let contours = self.letters.iter_mut().flat_map(|l| &mut l.contours);
        for point in contours.flatten() {
            *point = change(*point);
        }
        self.measure();
    }
}

const NOTHING: [f32; 4] = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

impl Letter {
    fn bounds(&self) -> [f32; 4] {
        let points = self.contours.iter().flatten();
        points.fold(NOTHING, |all, [x, y]| union(all, [*x, *y, *x, *y]))
    }
}

/// How text lies on its guides.
struct Fit {
    /// From 0 for the left end to 1 for the right one.
    align: f32,
    keeps_size: bool,
    /// How far several lines move down from the middle of the guide, in
    /// multiples of the distance between the first line and the last.
    anchor: f32,
}

impl Fit {
    /// Stretches lines between pairs of guides.
    fn between(&self, lines: &mut [Line], guides: &[Guide]) {
        let (pairs, _) = guides.as_chunks::<2>();
        for ([above, below], range) in pairs.iter().zip(shares(lines.len(), pairs.len())) {
            let lines = &mut lines[range];
            let [left, top, right, bottom] = stack(lines);
            let (width, height) = (right - left, bottom - top);
            if width <= 0.0 || height <= 0.0 {
                continue;
            }
            let mut corners: Vec<f32> = [above, below]
                .iter()
                .flat_map(|guide| guide.points.iter().map(|point| point.0))
                .collect();
            corners.sort_by(f32::total_cmp);
            corners.dedup();
            // The letters of a font without weight get heavier with the size.
            let scale = (above.middle_distance(below) / height).max(0.0);
            for line in lines {
                let shift = self.align * (width - line.width()) + left - line.bounds[0];
                for letter in &mut line.letters {
                    letter.weight = letter.weight.map(|weight| weight * scale);
                    for contour in &mut letter.contours {
                        for [x, y] in contour.iter_mut() {
                            *x = (*x + shift - left) / width;
                            *y = (*y - top) / height;
                        }
                        *contour = divided(contour, &corners);
                        for point in contour {
                            let (a, b) = (above.at(point[0]), below.at(point[0]));
                            *point = [0, 1].map(|i| a[i] + (b[i] - a[i]) * point[1]);
                        }
                    }
                }
            }
        }
    }

    /// Sets each letter on a guide, whose middle it covers.
    fn along(&self, lines: &mut [Line], guides: &[Guide]) {
        let ranges: Vec<_> = shares(lines.len(), guides.len()).collect();
        let mut scale = f32::MAX;
        for (guide, range) in guides.iter().zip(&ranges) {
            for line in &lines[range.clone()] {
                if line.width() > 0.0 {
                    scale = scale.min(guide.length / line.width());
                }
            }
        }
        if scale == f32::MAX {
            return;
        }
        if self.keeps_size {
            scale = scale.min(1.0);
        }
        for (guide, range) in guides.iter().zip(ranges) {
            let lines = &mut lines[range];
            for line in lines.iter_mut() {
                line.size *= scale;
                line.change(|[x, y]| [x * scale, y * scale]);
                for letter in &mut line.letters {
                    letter.weight = letter.weight.map(|weight| weight * scale);
                }
            }
            let [_, top, _, bottom] = stack(lines);
            let between: f32 = lines.iter().skip(1).map(|line| line.size).sum();
            let middle = (top + bottom) / 2.0 - self.anchor * between;
            let is_only = lines.len() == 1;
            for line in lines {
                let (start, width, center) = (line.bounds[0], line.width(), line.middle());
                if width <= 0.0 {
                    continue;
                }
                // Lines above and below have guides of their own beside it.
                let own = guide.beside(middle - center);
                let spare = own.length - width;
                let place = |x: f32| match spare > 0.0 && (self.keeps_size || !is_only) {
                    true => (x - start + self.align * spare) / own.length,
                    false => (x - start) / width,
                };
                for letter in &mut line.letters {
                    let [left, _, right, _] = letter.bounds();
                    if left > right {
                        continue;
                    }
                    let (a, b) = (own.at(place(left)), own.at(place(right)));
                    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
                    let (sin, cos) = dy.atan2(dx).sin_cos();
                    let [x, y] = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                    for point in letter.contours.iter_mut().flatten() {
                        let from = [point[0] - (left + right) / 2.0, point[1] - center];
                        *point = [
                            x + cos * from[0] - sin * from[1],
                            y + sin * from[0] + cos * from[1],
                        ];
                    }
                }
            }
        }
    }
}

/// Divides lines among areas; the first areas get more.
fn shares(lines: usize, areas: usize) -> impl Iterator<Item = Range<usize>> {
    let mut start = 0;
    (0..areas).map(move |i| {
        let end = start + (lines - start).div_ceil(areas - i);
        std::mem::replace(&mut start, end)..end
    })
}

/// Puts lines below each other, a font size apart, and returns their bounds.
fn stack(lines: &mut [Line]) -> [f32; 4] {
    let mut baseline = 0.0;
    let mut bounds = NOTHING;
    for (i, line) in lines.iter_mut().enumerate() {
        if i > 0 {
            baseline += line.size;
        }
        line.change(|[x, y]| [x, y + baseline]);
        if line.width() > 0.0 {
            // Alignment moves lines later, so only their widths count.
            let [_, top, _, bottom] = line.bounds;
            bounds = union(bounds, [0.0, top, line.width(), bottom]);
        }
    }
    bounds
}

/// Adds points to a contour where it crosses one of the sorted `corners`, so
/// that its straight parts bend there.
fn divided(contour: &[Point], corners: &[f32]) -> Vec<Point> {
    let mut out = Vec::with_capacity(contour.len());
    let ends = contour.iter().skip(1).chain(contour.first());
    for (from, to) in contour.iter().zip(ends) {
        out.push(*from);
        let (low, high) = (from[0].min(to[0]), from[0].max(to[0]));
        let first = corners.partition_point(|x| *x <= low);
        let last = corners.partition_point(|x| *x < high).max(first);
        let between = |x: &f32| {
            let share = (x - from[0]) / (to[0] - from[0]);
            [*x, from[1] + (to[1] - from[1]) * share]
        };
        let crossed = corners[first..last].iter().map(between);
        match from[0] < to[0] {
            true => out.extend(crossed),
            false => out.extend(crossed.rev()),
        }
    }
    out
}

/// A line that text follows.
struct Guide {
    /// Points with their distance from the start as a fraction of the length.
    points: Vec<(f32, Point)>,
    length: f32,
}

impl Guide {
    /// `None` for a line without length.
    fn new(path: &[PathCommand], [width, height]: [f32; 2]) -> Option<Self> {
        let scale = |[x, y]: Point| [x * width, y * height];
        let mut points: Vec<Point> = Vec::new();
        for step in path {
            match *step {
                PathCommand::Move(p) | PathCommand::Line(p) => points.push(scale(p)),
                PathCommand::Curve(a, b, c) => {
                    let from = points.last().copied().unwrap_or_default();
                    let curve = [from, scale(a), scale(b), scale(c)];
                    points.extend(flattened(curve, GUIDE_PARTS));
                }
                PathCommand::Close => points.extend(points.first().copied()),
            }
        }
        Self::through(points)
    }

    fn through(points: Vec<Point>) -> Option<Self> {
        let mut length = 0.0;
        let mut last = *points.first()?;
        let mut points: Vec<_> = points
            .into_iter()
            .map(|point| {
                length += (point[0] - last[0]).hypot(point[1] - last[1]);
                last = point;
                (length, point)
            })
            .collect();
        for point in &mut points {
            point.0 /= length;
        }
        (length > 0.0 && length.is_finite()).then_some(Self { points, length })
    }

    /// The point at a fraction of the length.
    fn at(&self, place: f32) -> Point {
        let next = self.points.partition_point(|point| point.0 < place);
        let next = next.min(self.points.len() - 1);
        let (end, to) = self.points[next];
        let (start, from) = self.points[next.saturating_sub(1)];
        if end <= start {
            return to;
        }
        let share = ((place - start) / (end - start)).clamp(0.0, 1.0);
        [0, 1].map(|i| from[i] + (to[i] - from[i]) * share)
    }

    /// A line to the left of this one, seen in its direction.
    fn beside(&self, distance: f32) -> Self {
        let last = self.points.len() - 1;
        let points = self.points.iter().enumerate().map(|(i, (_, [x, y]))| {
            let (_, before) = self.points[i.saturating_sub(1)];
            let (_, after) = self.points[(i + 1).min(last)];
            let (dx, dy) = (after[0] - before[0], after[1] - before[1]);
            let length = dx.hypot(dy);
            match length > 0.0 {
                true => [x + dy / length * distance, y - dx / length * distance],
                false => [*x, *y],
            }
        });
        Self::through(points.collect()).unwrap_or(Self {
            points: self.points.clone(),
            length: self.length,
        })
    }

    /// Distance between the middles of two lines.
    fn middle_distance(&self, other: &Self) -> f32 {
        let (a, b) = (self.at(0.5), other.at(0.5));
        (a[0] - b[0]).hypot(a[1] - b[1])
    }
}

/// Points of a cubic curve after its start.
fn flattened([a, b, c, d]: [Point; 4], parts: usize) -> impl Iterator<Item = Point> {
    (1..=parts).map(move |i| {
        let t = i as f32 / parts as f32;
        let s = 1.0 - t;
        let weights = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
        [0, 1]
            .map(|i| weights[0] * a[i] + weights[1] * b[i] + weights[2] * c[i] + weights[3] * d[i])
    })
}

/// Collects the outline of a glyph as straight parts, with `y` upwards.
struct Pen {
    contours: Vec<Vec<Point>>,
    scale: f32,
}

impl Pen {
    fn last(&self) -> Point {
        let contour = self.contours.last();
        contour.and_then(|c| c.last().copied()).unwrap_or_default()
    }

    fn push(&mut self, points: impl IntoIterator<Item = Point>) {
        if let Some(contour) = self.contours.last_mut() {
            contour.extend(points);
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let start = [x * self.scale, y * self.scale];
        self.contours.push(vec![start]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push([[x * self.scale, y * self.scale]]);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let from = self.last();
        let (control, end) = ([cx, cy], [x, y]);
        let near =
            |end: Point| [0, 1].map(|i| end[i] + (control[i] * self.scale - end[i]) * 2.0 / 3.0);
        let end = end.map(|v| v * self.scale);
        let curve = [from, near(from), near(end), end];
        self.push(flattened(curve, 8));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let points = [[cx0, cy0], [cx1, cy1], [x, y]];
        let [a, b, end] = points.map(|p| p.map(|v| v * self.scale));
        let curve = [self.last(), a, b, end];
        self.push(flattened(curve, 12));
    }

    fn close(&mut self) {}
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use super::*;

    #[test]
    fn lines_beside_a_curve_are_longer_outside() {
        // Half a circle from left to right over the top, with a radius of 100.
        let points = (0..=180).map(|angle| {
            let (sin, cos) = (angle as f32).to_radians().sin_cos();
            [100.0 - 100.0 * cos, 100.0 - 100.0 * sin]
        });
        let guide = Guide::through(points.collect()).unwrap();
        // The arc consists of parts of one degree, which turn its ends a little.
        let near = |a: f32, b: f32| (a - b).abs() < 1.0;
        assert!(near(guide.length, 100.0 * PI), "{}", guide.length);
        let outer = guide.beside(50.0);
        assert!(near(outer.length, 150.0 * PI), "{}", outer.length);
        let [x, y] = outer.at(0.5);
        assert!(near(x, 100.0) && near(y, -50.0), "{x} {y}");
    }

    #[test]
    fn first_areas_get_more_lines() {
        let found: Vec<_> = shares(5, 3).collect();
        assert_eq!(found, [0..2, 2..4, 4..5]);
        let found: Vec<_> = shares(1, 3).collect();
        assert_eq!(found, [0..1, 1..1, 1..1]);
    }

    #[test]
    fn contours_get_points_where_guides_bend() {
        let triangle = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0]];
        let found = divided(&triangle, &[0.0, 0.25, 0.5, 1.0]);
        let expected = [
            [0.0, 0.0],
            [0.25, 0.25],
            [0.5, 0.5],
            [1.0, 1.0],
            [1.0, 0.0],
            [0.5, 0.0],
            [0.25, 0.0],
        ];
        assert_eq!(found, expected);
    }
}
