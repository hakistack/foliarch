//! The legend of a chart.

use foliarch_core::Result;
use foliarch_core::chart::{
    Chart, Frame, GroupKind, Legend, Marker, SeriesGroup, Side, Stacking, Symbol,
};
use foliarch_core::drawing::{PathCommand, Stroke};

use super::MM;
use super::text::{Block, Painter, rectangle};
use crate::display::Area;

/// Most entries that are drawn.
const MAX_ENTRIES: usize = 500;

/// Most characters of a name that are shown.
const MAX_NAME: usize = 520;

/// Widest outline of a symbol; LibreOffice draws the thinnest line there is.
const KEY_OUTLINE: f32 = 5.0;

/// What stands for a series or point.
#[derive(Clone, Debug)]
pub(super) enum Key {
    Area(Frame),
    Disc(Frame),
    Line(Option<Stroke>, Option<Marker>),
}

/// A symbol and its name.
struct Entry {
    key: Key,
    name: String,
}

/// The key of a point, or of the whole series.
pub(super) fn key(group: &SeriesGroup, series: usize, point: Option<usize>) -> Option<Key> {
    let series = group.series.get(series)?;
    let style = point.map_or(&series.style, |index| series.point(index));
    Some(match group.kind {
        GroupKind::Line { .. } | GroupKind::Scatter | GroupKind::Radar { filled: false, .. } => {
            Key::Line(style.frame.stroke, style.marker.clone())
        }
        GroupKind::Bubble { .. } => Key::Disc(style.frame.clone()),
        _ => Key::Area(style.frame.clone()),
    })
}

/// Entries in the order of `VSeriesPlotter::createLegendEntries`.
fn entries(chart: &Chart, legend: &Legend) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut index = 0;
    for group in &chart.groups {
        let mut own = Vec::new();
        let mut add = |entry: Entry, front: bool| {
            let hidden = legend.hidden.contains(&index);
            index += 1;
            if hidden || own.len() >= MAX_ENTRIES {
                return;
            }
            match front {
                true => own.insert(0, entry),
                false => own.push(entry),
            }
        };
        if matches!(group.kind, GroupKind::Treemap { .. } | GroupKind::Sunburst) {
            for (name, frame) in super::tree::branches(chart, group) {
                let key = Key::Area(frame);
                add(Entry { key, name }, false);
            }
            out.append(&mut own);
            continue;
        }
        if group.varied {
            let count = group.series.iter().map(|s| s.values.len()).max();
            for point in 0..count.unwrap_or(0).min(MAX_ENTRIES) {
                if let Some(key) = key(group, 0, Some(point)) {
                    let name = super::category_name(chart, group.axes, point);
                    add(Entry { key, name }, false);
                }
            }
            out.append(&mut own);
            continue;
        }
        let at_side = matches!(legend.side, Side::Left | Side::Right);
        let reversed = match group.kind {
            GroupKind::Bar {
                horizontal: true,
                stacking,
                ..
            } => stacking == Stacking::None,
            GroupKind::Bar { stacking, .. }
            | GroupKind::Line { stacking, .. }
            | GroupKind::Area { stacking, .. } => at_side && stacking != Stacking::None,
            _ => false,
        };
        for (i, series) in group.series.iter().enumerate() {
            let Some(key) = key(group, i, None) else {
                continue;
            };
            let name = super::series_name(series, i);
            add(Entry { key, name }, reversed);
        }
        for trend in group.series.iter().flat_map(|series| &series.trend_lines) {
            let entry = Entry {
                key: Key::Line(trend.stroke, None),
                name: trend.name.clone(),
            };
            add(entry, reversed);
        }
        out.append(&mut own);
    }
    out
}

impl Painter<'_, '_, '_> {
    /// Draws the legend and takes its room from the rest of the chart
    /// (`VLegend.cxx`).
    pub fn legend(&mut self, chart: &Chart, legend: &Legend, rest: &mut Area) -> Result<()> {
        let mut entries = entries(chart, legend);
        if entries.is_empty() {
            return Ok(());
        }
        let [page_width, page_height] = self.size;
        let font = legend.text.size.map_or(200.0, |size| size.0 as f32);
        let distance = |part: f32| (font * part).max(100.0 * MM);
        let symbol = [
            key_width(entries.iter().map(|entry| &entry.key), font),
            font * 0.6,
        ];
        let before_text = symbol[0] + distance(0.22);
        let fixed = legend
            .size
            .map(|[width, height]| [width * page_width, height * page_height]);
        let is_high = matches!(legend.side, Side::Left | Side::Right) || legend.corner;
        let room = fixed.unwrap_or([rest.width, rest.height]);
        let text_limit = match fixed {
            None if is_high => room[0] * 0.3,
            _ => room[0] - before_text,
        };
        let mut texts = Vec::new();
        for entry in &entries {
            let mut name: String = entry.name.chars().take(MAX_NAME).collect();
            if name.is_empty() {
                name.push(' ');
            }
            let mut block = self.plain(&name, &legend.text, Some(text_limit))?;
            block.flush = true;
            texts.push(block);
        }

        let mut gaps = Gaps {
            pad: [distance(0.33), distance(0.2)],
            between: [distance(0.66), distance(0.2)],
        };
        let widest = texts.iter().map(|text| text.width).fold(0.0, f32::max);
        let highest = texts.iter().map(|text| text.height).fold(0.0, f32::max);
        let entry = [
            gaps.between[0] + before_text + widest,
            gaps.between[1] + highest,
        ];
        let entry_size = [entry[0], entry[1] + gaps.pad[1]];
        let columns = match fixed {
            Some(room) => fixed_columns(&texts, before_text, room[0]),
            None => automatic_columns(texts.len(), is_high, room, entry, &gaps),
        };
        let Some(columns) = columns else {
            return Ok(());
        };
        if let Some(room) = fixed {
            let kept = rows_that_fit(&texts, columns, room[1]) * columns;
            if kept == 0 && columns == 1 {
                self.shorten(&entries, legend, text_limit, room[1], &mut texts)?;
            }
            if kept.max(1) < texts.len() {
                self.flow.diagnostics.report(
                    foliarch_core::DiagnosticKind::Approximated,
                    "docx.chart-legend",
                    "entries that do not fit in the legend of a chart are left out",
                );
                texts.truncate(kept.max(1));
                entries.truncate(kept.max(1));
            }
        }
        let rows = texts.len().div_ceil(columns);
        let widths: Vec<f32> = (0..columns)
            .map(|column| {
                let texts = texts.iter().skip(column).step_by(columns);
                before_text + texts.map(|text| text.width).fold(0.0, f32::max)
            })
            .collect();
        let heights: Vec<f32> = texts
            .chunks(columns)
            .map(|row| row.iter().map(|text| text.height).fold(0.0, f32::max))
            .collect();
        let used = [widths.iter().sum::<f32>(), heights.iter().sum::<f32>()];
        if let Some(room) = fixed {
            gaps.spread(0, room[0] - used[0], columns);
            gaps.spread(1, room[1] - used[1], rows);
        }
        let size = fixed.unwrap_or([
            used[0] + 2.0 * gaps.pad[0] + gaps.between[0] * (columns - 1) as f32,
            used[1] + 2.0 * gaps.pad[1] + gaps.between[1] * (rows - 1) as f32,
        ]);
        // The room that a legend with a fixed position takes from the rest
        // is that of a single entry.
        let taken = match legend.position {
            Some(_) => entry_size,
            None => size,
        };
        let area = self.legend_area(legend, size, taken, rest);
        self.frame(area, &legend.frame);

        let mut y = area.y + gaps.pad[1];
        for (row, height) in heights.iter().enumerate() {
            let mut x = area.x + gaps.pad[0];
            for (column, width) in widths.iter().enumerate() {
                let index = row * columns + column;
                let (Some(entry), Some(text)) = (entries.get(index), texts.get(index)) else {
                    break;
                };
                let line = self.plain(" ", &legend.text, None)?.height;
                let key = Area {
                    x,
                    y: y + (line - symbol[1]) / 2.0,
                    width: symbol[0],
                    height: symbol[1],
                };
                self.key(&entry.key, key);
                let left = x + before_text + text.width / 2.0;
                self.text(text, [left, y + text.height / 2.0], 0.0);
                x += width + gaps.between[0];
            }
            y += height + gaps.between[1];
        }
        Ok(())
    }

    /// Cuts the end off the first entry until it is low enough.
    fn shorten(
        &mut self,
        entries: &[Entry],
        legend: &Legend,
        limit: f32,
        room: f32,
        texts: &mut [Block],
    ) -> Result<()> {
        let (Some(entry), Some(text)) = (entries.first(), texts.first_mut()) else {
            return Ok(());
        };
        let mut count = entry.name.chars().count().min(MAX_NAME);
        while text.height > room && count > 4 {
            count = (count - 1).min(count * 9 / 10);
            let mut name: String = entry.name.chars().take(count).collect();
            name += "...";
            *text = self.plain(&name, &legend.text, Some(limit))?;
            text.flush = true;
        }
        Ok(())
    }

    /// Positions the legend (`VLegend::changePosition`).
    fn legend_area(
        &self,
        legend: &Legend,
        [width, height]: [f32; 2],
        taken: [f32; 2],
        rest: &mut Area,
    ) -> Area {
        let [page_width, page_height] = self.size;
        let (at_side, at_edge) = (210.0 * MM, 185.0 * MM);
        let middle = [(page_width - width) / 2.0, (page_height - height) / 2.0];
        let [mut x, mut y] = match legend.side {
            _ if legend.corner => [page_width - width, 0.0],
            Side::Left => [at_side, middle[1]],
            Side::Right => [page_width - at_side - width, middle[1]],
            Side::Top => [middle[0], rest.y + at_edge],
            // Its distance from the edge gets lost in `lcl_getDefaultPosition`.
            Side::Bottom => [middle[0], rest.y + rest.height - height],
        };
        if let Some([left, top]) = legend.position {
            [x, y] = [left * page_width, top * page_height];
        }
        if !legend.overlay {
            match legend.side {
                Side::Left => {
                    rest.x += taken[0] + at_side;
                    rest.width -= taken[0] + at_side;
                }
                Side::Right => rest.width -= taken[0] + at_side,
                Side::Top => {
                    rest.y += taken[1] + at_edge;
                    rest.height -= taken[1] + at_edge;
                }
                Side::Bottom => rest.height -= taken[1] + at_edge,
            }
        }
        let edge = 30.0 * MM;
        if x + width > page_width && page_width - width - edge > page_width / 4.0 {
            x = page_width - width - edge;
        }
        if y + height > page_height && page_height - height - edge > page_height / 4.0 {
            y = page_height - height - edge;
        }
        Area {
            x,
            y,
            width,
            height,
        }
    }

    /// Draws a symbol of the legend, without shadows
    /// (`VLegendSymbolFactory::createSymbol`).
    pub fn key(&mut self, key: &Key, area: Area) {
        let limited = |stroke: Option<Stroke>, most: f32| {
            stroke.map(|stroke| Stroke {
                width: stroke.width.min(most),
                ..stroke
            })
        };
        match key {
            Key::Area(frame) => {
                let stroke = limited(frame.stroke, KEY_OUTLINE);
                self.path(rectangle(area), frame.fill.clone(), stroke);
            }
            Key::Disc(frame) => {
                let center = [area.x + area.width / 2.0, area.y + area.height / 2.0];
                let path = super::disc(center, area.width.min(area.height) / 2.0);
                let stroke = limited(frame.stroke, KEY_OUTLINE);
                self.path(path, frame.fill.clone(), stroke);
            }
            Key::Line(stroke, marker) => {
                let y = area.y + area.height / 2.0;
                let stroke = &limited(*stroke, area.height);
                self.line([area.x, y], [area.x + area.width, y], *stroke);
                if let Some(marker) = marker {
                    let mut marker = Marker {
                        size: area.width.min(area.height),
                        ..marker.clone()
                    };
                    marker.frame.halos.clear();
                    self.marker(&marker, [area.x + area.width / 2.0, y]);
                }
            }
        }
    }

    /// Draws a symbol with its middle at a point.
    pub fn marker(&mut self, marker: &Marker, [x, y]: [f32; 2]) {
        let half = marker.size / 2.0;
        let at = |dx: f32, dy: f32| [x + dx * half, y + dy * half];
        let polygon = |points: &[[f32; 2]]| {
            let mut path: Vec<PathCommand> = Vec::new();
            for [dx, dy] in points {
                path.push(match path.is_empty() {
                    true => PathCommand::Move(at(*dx, *dy)),
                    false => PathCommand::Line(at(*dx, *dy)),
                });
            }
            path.push(PathCommand::Close);
            path
        };
        let square = |width: f32, height: f32| {
            rectangle(Area {
                x: x - width,
                y: y - height,
                width: width * 2.0,
                height: height * 2.0,
            })
        };
        let strokes = |lines: &[[f32; 4]]| -> Vec<PathCommand> {
            lines
                .iter()
                .flat_map(|[a, b, c, d]| {
                    [PathCommand::Move(at(*a, *b)), PathCommand::Line(at(*c, *d))]
                })
                .collect()
        };
        let path = match marker.symbol {
            Symbol::Square => square(half, half),
            Symbol::Dash => square(half, half / 4.0),
            Symbol::Dot => rectangle(Area {
                x,
                y: y - half / 4.0,
                width: half,
                height: half / 2.0,
            }),
            Symbol::Diamond => polygon(&[[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]]),
            Symbol::Triangle => polygon(&[[0.0, -1.0], [1.0, 1.0], [-1.0, 1.0]]),
            Symbol::TriangleDown => polygon(&[[0.0, 1.0], [1.0, -1.0], [-1.0, -1.0]]),
            Symbol::TriangleRight => polygon(&[[1.0, 0.0], [-1.0, 1.0], [-1.0, -1.0]]),
            Symbol::TriangleLeft => polygon(&[[-1.0, 0.0], [1.0, 1.0], [1.0, -1.0]]),
            Symbol::Circle => super::disc([x, y], half),
            Symbol::Cross | Symbol::Star | Symbol::Plus => {
                let diagonal = [[-1.0, -1.0, 1.0, 1.0], [-1.0, 1.0, 1.0, -1.0]];
                let upright = [0.0, -1.0, 0.0, 1.0];
                let path = match marker.symbol {
                    Symbol::Plus => strokes(&[upright, [-1.0, 0.0, 1.0, 0.0]]),
                    Symbol::Star => strokes(&[diagonal[0], diagonal[1], upright]),
                    _ => strokes(&diagonal),
                };
                // These have no interior; its colour stands in for a line.
                let color = marker
                    .frame
                    .fill
                    .as_ref()
                    .and_then(|fill| fill.paint_color());
                let stroke = marker.frame.stroke;
                let stroke = stroke.or(color.map(|color| Stroke::solid(color, 15.0)));
                let frame = Frame {
                    fill: None,
                    stroke,
                    halos: marker.frame.halos.clone(),
                };
                return self.shape(path, &frame);
            }
        };
        self.shape(path, &marker.frame);
    }
}

/// Space around and between entries, horizontally and vertically.
struct Gaps {
    pad: [f32; 2],
    between: [f32; 2],
}

impl Gaps {
    /// Uses all of the free space for gaps.
    fn spread(&mut self, axis: usize, free: f32, count: usize) {
        let gaps = count as f32 + 1.0;
        let normal = 2.0 * self.pad[axis] + (gaps - 2.0) * self.between[axis];
        if free < normal {
            let gap = (free / gaps).max(0.0);
            (self.pad[axis], self.between[axis]) = (gap, gap);
        } else {
            let more = (free - normal) / gaps;
            self.pad[axis] += more;
            self.between[axis] += more;
        }
    }
}

/// Width of the widest symbol (`getPreferredLegendKeyAspectRatio`).
pub(super) fn key_width<'k>(keys: impl Iterator<Item = &'k Key>, font: f32) -> f32 {
    let widths = keys.map(|key| match key {
        Key::Line(Some(stroke), _) if !stroke.dash.is_empty() => 1600.0 * MM,
        Key::Line(Some(_), _) => 800.0 * MM,
        _ => font * 0.6,
    });
    widths.fold(font * 0.6, f32::max)
}

/// Columns of a legend without a fixed size.
fn automatic_columns(
    count: usize,
    is_high: bool,
    room: [f32; 2],
    entry: [f32; 2],
    gaps: &Gaps,
) -> Option<usize> {
    let fitting = |axis: usize| ((room[axis] - 2.0 * gaps.pad[axis]) / entry[axis]) as usize;
    let most = match is_high {
        true => fitting(1),
        false => fitting(0),
    };
    if most == 0 {
        return None;
    }
    Some(match is_high {
        true => count.div_ceil(most),
        false => count.div_ceil(count.div_ceil(most)),
    })
}

/// The most columns that fit in a legend with a fixed width.
fn fixed_columns(texts: &[Block], before_text: f32, room: f32) -> Option<usize> {
    let fits = |columns: &usize| {
        let widths = (0..*columns).map(|column| {
            let texts = texts.iter().skip(column).step_by(*columns);
            before_text + texts.map(|text| text.width).fold(0.0, f32::max)
        });
        widths.sum::<f32>() <= room
    };
    (1..=texts.len().min(100))
        .rev()
        .find(|n| *n == 1 || fits(n))
}

fn rows_that_fit(texts: &[Block], columns: usize, room: f32) -> usize {
    let mut used = 0.0;
    let rows = texts.chunks(columns).take_while(|row| {
        used += row.iter().map(|text| text.height).fold(0.0, f32::max);
        // LibreOffice lets the text stand out by 1 mm.
        used <= room + 100.0 * MM
    });
    rows.count()
}
