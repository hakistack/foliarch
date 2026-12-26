//! Treemaps and sunbursts.
//!
//! Excel does not say how it arranges them. The rules here give the places of
//! all parts of the charts that Microsoft shows in its help.

use std::ops::Range;

use foliarch_core::Result;
use foliarch_core::chart::{
    Categories, Chart, DataLabels, Frame, GroupKind, ParentNames, SeriesGroup,
};

use super::polar::{middle, ring_part};
use super::text::Painter;
use super::{direction, moved};
use crate::display::Area;
use foliarch_calc::value_format::format_number;

/// Distance in twips of names from the edges of a rectangle.
const PAD: f32 = 70.0;

/// How far a name may reach beyond a ring, as a multiple of its width.
const BEYOND: f32 = 1.1;

/// A group of categories, or a single one.
struct Branch {
    /// Empty if the values belong to the group around it.
    name: String,
    /// The first of its points.
    first: usize,
    value: f64,
    children: Vec<Branch>,
}

impl Branch {
    /// Number of levels, without parts that have no name.
    fn depth(&self) -> usize {
        let inner = self.children.iter().map(Branch::depth).max().unwrap_or(0);
        match inner {
            0 if self.name.is_empty() => 0,
            _ => inner + 1,
        }
    }
}

/// Groups of the categories from the outside in, in the order of the file.
fn tree(chart: &Chart, group: &SeriesGroup) -> Vec<Branch> {
    let (Some(series), Some(axes)) = (group.series.first(), chart.axes.get(group.axes)) else {
        return Vec::new();
    };
    let builder = Builder {
        chart,
        group,
        categories: &axes.categories,
        values: &series.values,
    };
    builder.branches(axes.categories.levels.len(), 0..series.values.len())
}

struct Builder<'c> {
    chart: &'c Chart,
    group: &'c SeriesGroup,
    categories: &'c Categories,
    values: &'c [Option<f64>],
}

impl Builder<'_> {
    /// The parts of some points at a level, where 0 is that of single points.
    fn branches(&self, level: usize, rows: Range<usize>) -> Vec<Branch> {
        let Some(level) = level.checked_sub(1) else {
            let points = rows.filter_map(|index| {
                let value = self.values[index].filter(|v| v.is_finite() && *v > 0.0)?;
                Some(Branch {
                    name: super::category_name(self.chart, self.group.axes, index),
                    first: index,
                    value: value.min(1e300),
                    children: Vec::new(),
                })
            });
            return points.collect();
        };
        let groups = &self.categories.levels[level];
        let first = groups.partition_point(|(start, _)| *start < rows.start);
        let own = groups[first..]
            .iter()
            .take_while(|(start, _)| *start < rows.end);
        let own: Vec<_> = own.collect();
        let mut out = Vec::new();
        for (index, (start, name)) in own.iter().enumerate() {
            let end = own.get(index + 1).map_or(rows.end, |(next, _)| *next);
            let mut children = self.branches(level, *start..end);
            let value: f64 = children.iter().map(|child| child.value).sum();
            // Without any names below it, the group is a single part.
            if children.iter().all(|child| child.depth() == 0) {
                children.clear();
            }
            if value > 0.0 && value.is_finite() {
                out.push(Branch {
                    name: name.clone(),
                    first: *start,
                    value,
                    children,
                });
            }
        }
        out
    }
}

/// Names and formatting of the outermost groups, for the legend.
pub(super) fn branches(chart: &Chart, group: &SeriesGroup) -> Vec<(String, Frame)> {
    let branches = tree(chart, group).into_iter();
    branches
        .map(|branch| (branch.name, frame(group, branch.first)))
        .collect()
}

fn frame(group: &SeriesGroup, point: usize) -> Frame {
    let series = group.series.first();
    series.map_or_else(Frame::default, |series| series.point(point).frame.clone())
}

/// The largest parts come first, and equal ones in the order of the file.
fn sort(branches: &mut [Branch]) {
    branches.sort_by(|a, b| b.value.total_cmp(&a.value));
    branches
        .iter_mut()
        .for_each(|branch| sort(&mut branch.children));
}

/// Divides an area in proportion to sorted values, so that the parts are close
/// to squares (Bruls, Huizing and van Wijk, "Squarified Treemaps", 2000).
fn divided(values: &[f64], area: Area) -> Vec<Area> {
    let mut out = Vec::new();
    let mut rest = area;
    let mut start = 0;
    let mut left: f64 = values.iter().sum();
    while start < values.len() && left > 0.0 {
        let (width, height) = (f64::from(rest.width), f64::from(rest.height));
        // A row is along the shorter side.
        let side = width.min(height).max(1e-6);
        let scale = width * height / left;
        let worst = |sum: f64, part: f64| {
            let depth = sum * scale / side;
            let length = part * scale / depth.max(1e-12);
            (length / depth).max(depth / length)
        };
        let mut sum = values[start];
        let mut ratio = worst(sum, sum);
        let mut end = start + 1;
        while end < values.len() {
            let more = sum + values[end];
            // The first part is the largest, the last one the smallest.
            let next = worst(more, values[start]).max(worst(more, values[end]));
            if next > ratio || next.is_nan() {
                break;
            }
            (sum, ratio) = (more, next);
            end += 1;
        }
        let share = if end == values.len() { 1.0 } else { sum / left } as f32;
        let is_upright = rest.width > rest.height;
        let mut before = 0.0;
        for value in &values[start..end] {
            let (from, size) = ((before / sum) as f32, (value / sum) as f32);
            out.push(match is_upright {
                true => Area {
                    x: rest.x,
                    y: rest.y + rest.height * from,
                    width: rest.width * share,
                    height: rest.height * size,
                },
                false => Area {
                    x: rest.x + rest.width * from,
                    y: rest.y,
                    width: rest.width * size,
                    height: rest.height * share,
                },
            });
            before += value;
        }
        if is_upright {
            rest.x += rest.width * share;
            rest.width *= 1.0 - share;
        } else {
            rest.y += rest.height * share;
            rest.height *= 1.0 - share;
        }
        left -= sum;
        start = end;
    }
    out
}

impl Painter<'_, '_, '_> {
    /// Draws a treemap or a sunburst.
    pub fn tree(&mut self, chart: &Chart, group: &SeriesGroup, room: Area) -> Result<()> {
        let mut branches = tree(chart, group);
        sort(&mut branches);
        self.frame(room, &chart.plot);
        let start = self.items.len();
        match &group.kind {
            GroupKind::Treemap { parents } => {
                let values: Vec<f64> = branches.iter().map(|branch| branch.value).collect();
                for (branch, area) in branches.iter().zip(divided(&values, room)) {
                    self.outer_rectangle(chart, group, branch, area, parents)?;
                }
            }
            _ => {
                // Everything that is drawn fills the room, which can move the
                // centre away from the middle.
                let mut place = Place {
                    center: [0.0; 2],
                    ring: 1.0,
                    from: 0.0,
                    to: 360.0,
                };
                let mut edges = [0.0; 4];
                extend(&branches, 1, &place, &mut edges);
                let [left, top, right, bottom] = edges;
                let (width, height) = (right - left, bottom - top);
                if width <= 0.0 || height <= 0.0 {
                    return Ok(());
                }
                place.ring = (room.width / width).min(room.height / height);
                let [x, y] = middle(room);
                place.center = [
                    x - (left + right) / 2.0 * place.ring,
                    y - (top + bottom) / 2.0 * place.ring,
                ];
                self.rings(chart, group, &branches, 1, &place)?;
            }
        }
        self.lower_halos(start, None);
        Ok(())
    }

    /// An outermost group of a treemap, with its name.
    fn outer_rectangle(
        &mut self,
        chart: &Chart,
        group: &SeriesGroup,
        branch: &Branch,
        mut area: Area,
        parents: &ParentNames,
    ) -> Result<()> {
        let labels = group
            .series
            .first()
            .and_then(|series| series.labels.as_ref());
        let is_named = !branch.children.is_empty();
        let mut name = None;
        if let (Some(labels), true) = (labels, is_named) {
            name = match parents {
                ParentNames::None => None,
                _ => self.shortened(&branch.name, &labels.props, area.width - 2.0 * PAD)?,
            };
        }
        if let (ParentNames::Banner(frame), true) = (parents, is_named) {
            let size = labels.and_then(|labels| labels.props.size);
            let line = size.map_or(200.0, |size| size.0 as f32);
            let height = (line * 1.2 + 1.5 * PAD).min(area.height / 2.0);
            let banner = Area { height, ..area };
            self.frame(banner, frame);
            area.y += height;
            area.height -= height;
            if let Some(name) = name.take_if(|name| name.height <= height) {
                let center = [area.x + PAD + name.width / 2.0, area.y - height / 2.0];
                self.text(&name, center, 0.0);
            }
        }
        self.rectangle(
            chart,
            group,
            branch,
            area,
            name.as_ref().map(|name| name.height),
        )?;
        if let Some(name) = name.filter(|name| name.height + PAD <= area.height) {
            let center = [
                area.x + PAD + name.width / 2.0,
                area.y + PAD + name.height / 2.0,
            ];
            self.text(&name, center, 0.0);
        }
        Ok(())
    }

    /// A group of a treemap. If its corner has a name already, `taken` is the
    /// height of that.
    fn rectangle(
        &mut self,
        chart: &Chart,
        group: &SeriesGroup,
        branch: &Branch,
        area: Area,
        taken: Option<f32>,
    ) -> Result<()> {
        if !branch.children.is_empty() {
            let values: Vec<f64> = branch.children.iter().map(|child| child.value).collect();
            for (index, (child, area)) in branch
                .children
                .iter()
                .zip(divided(&values, area))
                .enumerate()
            {
                let taken = taken.filter(|_| index == 0);
                self.rectangle(chart, group, child, area, taken)?;
            }
            return Ok(());
        }
        self.frame(area, &frame(group, branch.first));
        let labels = group
            .series
            .first()
            .and_then(|series| series.labels.as_ref());
        let Some(labels) = labels else { return Ok(()) };
        let line = labels.props.size.map_or(200.0, |size| size.0 as f32);
        if area.height < line + taken.unwrap_or(0.0) || area.width < line {
            return Ok(());
        }
        let text = label_text(chart, group, labels, branch);
        let block = self.shortened(&text, &labels.props, area.width - 2.0 * PAD)?;
        let needed = taken.map_or(PAD, |taken| taken + 2.0 * PAD);
        if let Some(block) = block.filter(|block| block.height + needed <= area.height) {
            let bottom = area.y + area.height - PAD / 2.0;
            let center = [
                area.x + PAD + block.width / 2.0,
                bottom - block.height / 2.0,
            ];
            self.text(&block, center, 0.0);
        }
        Ok(())
    }

    /// The parts of a ring, and the rings around them.
    fn rings(
        &mut self,
        chart: &Chart,
        group: &SeriesGroup,
        branches: &[Branch],
        level: usize,
        place: &Place,
    ) -> Result<()> {
        for (branch, place) in branches.iter().zip(place.divided(branches)) {
            // The hole is as wide as a ring.
            let inner = place.ring * level as f32;
            if !branch.name.is_empty() {
                let radii = [inner, inner + place.ring];
                let frame = frame(group, branch.first);
                let path = ring_part(place.center, radii, [place.from, place.to]);
                self.shape(path, &frame);
            }
            self.rings(chart, group, &branch.children, level + 1, &place)?;
            let labels = group
                .series
                .first()
                .and_then(|series| series.labels.as_ref());
            if let Some(labels) = labels.filter(|_| !branch.name.is_empty()) {
                self.ring_label(chart, group, labels, branch, inner, &place)?;
            }
        }
        Ok(())
    }

    /// A name along the radius, if its part of the ring is wide enough.
    fn ring_label(
        &mut self,
        chart: &Chart,
        group: &SeriesGroup,
        labels: &DataLabels,
        branch: &Branch,
        inner: f32,
        place: &Place,
    ) -> Result<()> {
        let width = (place.to - place.from).to_radians().min(1.0) as f32 * inner;
        let line = labels.props.size.map_or(200.0, |size| size.0 as f32);
        if width < line {
            return Ok(());
        }
        let text = label_text(chart, group, labels, branch);
        let block = self.shortened(&text, &labels.props, place.ring * BEYOND)?;
        if let Some(block) = block.filter(|block| block.height <= width) {
            let angle = (place.from + place.to) / 2.0;
            let center = moved(place.center, direction(angle), inner + place.ring / 2.0);
            // It is never upside down.
            let turn = if angle <= 180.0 { -90.0 } else { -270.0 };
            self.text(&block, center, (angle + turn) as f32);
        }
        Ok(())
    }
}

/// Angles in degrees and rings that a group of a sunburst has room in.
#[derive(Clone, Copy)]
struct Place {
    center: [f32; 2],
    /// Width of a ring.
    ring: f32,
    from: f64,
    to: f64,
}

impl Place {
    /// The rooms of the parts of a group.
    fn divided(self, parts: &[Branch]) -> Vec<Self> {
        let total: f64 = parts.iter().map(|part| part.value).sum();
        let mut sum = 0.0;
        let mut out = Vec::new();
        let mut from = self.from;
        for part in parts {
            sum += part.value;
            let to = self.from + (self.to - self.from) * f64::min(sum / total, 1.0);
            out.push(Self { from, to, ..self });
            from = to;
        }
        out
    }
}

/// Extends left, top, right and bottom edges to all parts of a sunburst.
fn extend(branches: &[Branch], level: usize, place: &Place, edges: &mut [f32; 4]) {
    for (branch, place) in branches.iter().zip(place.divided(branches)) {
        if !branch.name.is_empty() {
            let radius = place.ring * (level as f32 + 1.0);
            let sides = [0.0, 90.0, 180.0, 270.0, 360.0].into_iter();
            let sides = sides.filter(|side| (place.from..=place.to).contains(side));
            for angle in sides.chain([place.from, place.to]) {
                let [x, y] = moved(place.center, direction(angle), radius);
                let [left, top, right, bottom] = *edges;
                *edges = [left.min(x), top.min(y), right.max(x), bottom.max(y)];
            }
        }
        extend(&branch.children, level + 1, &place, edges);
    }
}

fn label_text(chart: &Chart, group: &SeriesGroup, labels: &DataLabels, branch: &Branch) -> String {
    let series = group.series.first();
    let parts = [
        series
            .filter(|_| labels.series)
            .map(|series| super::series_name(series, 0)),
        labels.category.then(|| branch.name.clone()),
        labels
            .value
            .then(|| format_number(&labels.format, branch.value, chart.date_1904)),
    ];
    let parts = parts.into_iter().flatten().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(&labels.separator)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rectangles for lunch in the treemap of Microsoft's help, whose edges
    /// were measured in the picture.
    #[test]
    fn rectangles_are_where_excel_has_them() {
        let area = Area {
            x: 0.0,
            y: 0.0,
            width: 350.0,
            height: 355.0,
        };
        // Salad, sandwich, soup, pie and cookie.
        let parts = divided(&[7.0, 6.0, 4.0, 3.0, 1.0], area);
        let expected = [
            [0.0, 0.0, 187.0, 220.0],
            [189.0, 0.0, 161.0, 220.0],
            [0.0, 222.0, 175.0, 133.0],
            [175.0, 222.0, 131.0, 133.0],
            [308.0, 222.0, 42.0, 133.0],
        ];
        for (part, expected) in parts.iter().zip(expected) {
            let own = [part.x, part.y, part.width, part.height];
            for (own, expected) in own.iter().zip(expected) {
                assert!((own - expected).abs() < 4.0, "{part:?}, not {expected:?}");
            }
        }
        assert_eq!(parts.len(), 5);
    }
}
