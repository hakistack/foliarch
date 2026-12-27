//! Draws charts.
//!
//! The arrangement follows `chart2/source/view/` of LibreOffice, whose files
//! the comments name. Lengths that it has in 1/100 mm are multiples of [`MM`].

mod axis;
mod curve;
mod label;
mod legend;
mod plot;
mod polar;
mod scale;
mod scene;
mod solid;
mod spread;
mod table;
mod text;
mod tree;

use foliarch_core::chart::{
    Categories, Category, Chart, GroupKind, NumberRange, Series, Side, Title,
};
use foliarch_core::drawing::{Canvas, PathCommand};
use foliarch_core::{DiagnosticKind, Result};

use self::text::{Block, Painter};
use crate::display::Area;
use crate::flow::Flow;
use foliarch_calc::value_format::{format_number, general, needs_translation};

/// Twips in 1/100 mm.
const MM: f32 = 1440.0 / 2540.0;

/// Distance between the parts of a chart as a fraction of its size.
const DISTANCE: f32 = 0.02;

/// Space around the text of titles
/// (`PropertyMapper::getPreparedTextShapePropertyLists`).
const TITLE_PAD: [f32; 2] = [250.0 * MM, 125.0 * MM];

/// Largest width and height; more than a page can have.
const MAX_SIZE: f32 = 100_000.0;

impl Flow<'_, '_> {
    /// Lays out a chart for an area of this size in twips.
    pub(crate) fn chart(&mut self, chart: &Chart, width: f32, height: f32) -> Result<Canvas> {
        let size = [width.min(MAX_SIZE), height.min(MAX_SIZE)];
        if !(size[0] > 0.0 && size[1] > 0.0) {
            return Ok(Canvas::default());
        }
        if has_foreign_names(chart) {
            self.diagnostics.report(
                DiagnosticKind::Approximated,
                "docx.chart-language",
                "names of months and days in a chart are written in English",
            );
        }
        let mut painter = Painter {
            flow: self,
            size,
            items: Vec::new(),
            has_halos: false,
        };
        painter.chart(chart)?;
        Ok(Canvas {
            size,
            items: painter.items,
        })
    }
}

fn has_foreign_names(chart: &Chart) -> bool {
    let axes = chart.axes.iter().flat_map(|set| {
        let own = [&set.x, &set.y].map(|axis| &axis.format);
        own.into_iter().chain([&set.categories.format])
    });
    let series = chart.groups.iter().flat_map(|group| &group.series);
    let labels = series
        .filter_map(|series| series.labels.as_ref())
        .map(|labels| &labels.format);
    axes.chain(labels).any(|code| needs_translation(code))
}

/// Where a title goes.
struct TitlePlace {
    /// Edge of the chart.
    side: Side,
    /// Distance from the area next to it.
    gap: f32,
    /// Widest line.
    limit: f32,
}

impl Painter<'_, '_, '_> {
    /// `ChartView::createShapes2D`
    fn chart(&mut self, chart: &Chart) -> Result<()> {
        let [width, height] = self.size;
        let whole = Area {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let mut rest = whole;
        self.frame(rest, &chart.frame);
        self.has_halos = false;
        let background = self.items.len();
        for title in [&chart.title, &chart.subtitle].into_iter().flatten() {
            let place = TitlePlace {
                side: Side::Top,
                gap: 0.0,
                limit: width * 0.8 - 2.0 * TITLE_PAD[0],
            };
            let distance = height * DISTANCE + 135.0 * MM;
            self.reserve(title, &place, distance, &mut rest)?;
            self.title(title, &place, rest)?;
        }
        if let Some(legend) = &chart.legend {
            self.legend(chart, legend, &mut rest)?;
        }
        // They are on top of the data if they overlap it.
        let front = self.items.split_off(background);

        let swapped = chart.groups.first().is_some_and(is_horizontal);
        let mut titles = Vec::new();
        for (index, axes) in chart.axes.iter().take(2).enumerate() {
            for (axis, upright) in [(&axes.x, swapped), (&axes.y, !swapped)] {
                let Some(title) = &axis.title else { continue };
                if axis.hidden {
                    continue;
                }
                let gap = if upright { width } else { height } * DISTANCE;
                let (side, distance) = match (index, upright) {
                    (0, false) => (Side::Bottom, 420.0 * MM),
                    (0, true) => (Side::Left, 450.0 * MM),
                    (_, false) => (Side::Top, gap),
                    (_, true) => (Side::Right, gap),
                };
                // `lcl_createTitle` limits the space on the page.
                let limit = match (upright, title.rotation == 0.0) {
                    (true, true) => width * 0.2,
                    (true, false) => height * 0.8,
                    _ => width * 0.8,
                };
                let place = TitlePlace { side, gap, limit };
                self.reserve(title, &place, distance, &mut rest)?;
                titles.push((title, place));
            }
        }

        let used = self.diagram(chart, rest)?;
        self.items.extend(front);
        for (title, place) in titles {
            self.title(title, &place, used)?;
        }
        // Only the shadow of the chart itself can lie outside of it.
        let content = self.items.split_off(background);
        self.clipped(whole, self.has_halos, |painter| {
            painter.items.extend(content);
        });
        Ok(())
    }

    /// Takes the room of a title from the rest of the chart
    /// (`lcl_createTitle`).
    fn reserve(
        &mut self,
        title: &Title,
        place: &TitlePlace,
        distance: f32,
        rest: &mut Area,
    ) -> Result<()> {
        let block = self.title_block(title, place)?;
        let [width, height] = block.turned_size(title.rotation);
        let (across, along) = (width + distance, height + distance);
        match place.side {
            Side::Left => (rest.x, rest.width) = (rest.x + across, rest.width - across),
            Side::Right => rest.width -= across,
            Side::Top => (rest.y, rest.height) = (rest.y + along, rest.height - along),
            Side::Bottom => rest.height -= along,
        }
        Ok(())
    }

    fn title_block(&mut self, title: &Title, place: &TitlePlace) -> Result<Block> {
        let mut block = self.block(&title.text, Some(place.limit))?;
        block.pad(TITLE_PAD[0], TITLE_PAD[1]);
        block.halos.clone_from(&title.halos);
        Ok(block)
    }

    /// Draws a title next to an area (`changePositionOfAxisTitle`).
    fn title(&mut self, title: &Title, place: &TitlePlace, area: Area) -> Result<()> {
        let block = self.title_block(title, place)?;
        let [width, height] = block.turned_size(title.rotation);
        let [page_width, page_height] = self.size;
        let middle = [area.x + area.width / 2.0, area.y + area.height / 2.0];
        let center = match (title.position, place.side) {
            (Some([x, y]), _) => [x * page_width + width / 2.0, y * page_height + height / 2.0],
            (None, Side::Top) => [middle[0], area.y - height / 2.0 - place.gap],
            (None, Side::Bottom) => [middle[0], area.y + area.height + height / 2.0 + place.gap],
            (None, Side::Left) => [area.x - width / 2.0 - place.gap, middle[1]],
            (None, Side::Right) => [area.x + area.width + width / 2.0 + place.gap, middle[1]],
        };
        let kept = |at: f32, size: f32, page: f32| at.min(page - size / 2.0).max(size / 2.0);
        let center = [
            kept(center[0], width, page_width),
            kept(center[1], height, page_height),
        ];
        self.framed_text(&block, center, title.rotation, &title.frame);
        Ok(())
    }

    /// Draws the plot area with its axes, and returns the area that is used
    /// (`getAvailablePosAndSizeForDiagram`).
    fn diagram(&mut self, chart: &Chart, rest: Area) -> Result<Area> {
        let [width, height] = self.size;
        let Some(first) = chart.groups.first() else {
            return Ok(rest);
        };
        let [x, y] = match first.kind {
            GroupKind::Pie { .. } | GroupKind::Doughnut { .. } => [350.0 * MM; 2],
            _ => [width * DISTANCE, height * DISTANCE],
        };
        let mut room = Area {
            x: rest.x + x,
            y: rest.y + y,
            width: rest.width - 2.0 * x,
            height: rest.height - 2.0 * y,
        };
        let mut fixed = None;
        if let Some(position) = &chart.position {
            let region = position.region;
            room = Area {
                x: region.x * width,
                y: region.y * height,
                width: region.width * width,
                height: region.height * height,
            };
            room.width = room.width.min(width - room.x);
            room.height = room.height.min(height - room.y);
            fixed = (!position.with_labels).then_some(room);
        }
        if !(room.width > 1.0 && room.height > 1.0) {
            self.flow.diagnostics.report(
                DiagnosticKind::Approximated,
                "docx.chart-size",
                "the data of a chart was left out because there is no room for it",
            );
            return Ok(rest);
        }
        match first.kind {
            GroupKind::Pie { .. } | GroupKind::Doughnut { .. } => {
                self.pie(chart, first, room, fixed)?;
                Ok(room)
            }
            GroupKind::Radar { .. } => {
                self.radar(chart, room, fixed)?;
                Ok(room)
            }
            GroupKind::Treemap { .. } | GroupKind::Sunburst => {
                self.tree(chart, first, room)?;
                Ok(room)
            }
            _ => self.cartesian(chart, room, fixed),
        }
    }
}

fn is_horizontal(group: &foliarch_core::chart::SeriesGroup) -> bool {
    matches!(
        group.kind,
        GroupKind::Bar {
            horizontal: true,
            ..
        }
    )
}

/// The size that a plot area starts with, before the room for labels is known
/// (`VDiagram::reduceToMinimumSize`).
fn reduced(room: Area) -> Area {
    let (width, height) = (room.width / 2.2, room.height / 2.2);
    Area {
        x: room.x + width,
        y: room.y + height,
        width,
        height,
    }
}

/// Changes a plot area so that everything around it, which covers `outer`
/// now, fills the room (`VDiagram::adjustInnerSize`).
fn adjusted(area: Area, outer: Area, room: Area) -> Area {
    let axis = |at: f32, size: f32, outer: [f32; 2], room: [f32; 2]| {
        let least = room[1] / 3.0;
        let change = (room[1] - outer[1]).max(least - size);
        let before = outer[0] - room[0];
        let after = (room[0] + room[1]) - (outer[0] + outer[1]);
        let shift = if before >= 0.0 {
            -before
        } else if after < 0.0 {
            0.0
        } else if after > -before {
            -before
        } else if after > change.abs() {
            after
        } else {
            change.abs()
        };
        (at + shift, size + change)
    };
    let (x, width) = axis(
        area.x,
        area.width,
        [outer.x, outer.width],
        [room.x, room.width],
    );
    let (y, height) = axis(
        area.y,
        area.height,
        [outer.y, outer.height],
        [room.y, room.height],
    );
    Area {
        x,
        y,
        width,
        height,
    }
}

/// Name of a category, in the format of the axis or else of the source.
fn name(categories: &Categories, index: usize, format: &str, date_1904: bool) -> String {
    let is_general = format.is_empty() || format.eq_ignore_ascii_case("general");
    let format = if is_general {
        &categories.format
    } else {
        format
    };
    let number = |value| format_number(format, value, date_1904);
    match categories.names.get(index) {
        Some(Category::Text(text)) => text.clone(),
        Some(Category::Number(value)) => number(*value),
        Some(Category::Range(range)) => range_name(range, number),
        None if categories.names.is_empty() => general(index as f64 + 1.0),
        None => String::new(),
    }
}

/// Name of the numbers between two others, as mathematicians write it. A
/// bracket means that the number next to it is one of them.
fn range_name(range: &NumberRange, number: impl Fn(f64) -> String) -> String {
    let [low, high] = range.ends.map(|end| end.map(&number));
    let sign = |is_closed, signs: [&'static str; 2]| signs[usize::from(is_closed)];
    let [from, to] = range.closed;
    match (low, high) {
        (Some(low), Some(high)) => {
            let (open, close) = (sign(from, ["(", "["]), sign(to, [")", "]"]));
            format!("{open}{low}, {high}{close}")
        }
        (None, Some(high)) => format!("{} {high}", sign(to, ["<", "≤"])),
        (Some(low), None) => format!("{} {low}", sign(from, [">", "≥"])),
        (None, None) => String::new(),
    }
}

/// The title of a chart with its series and their values, for people who do not see it. Of
/// charts with many values it only has the lowest and the highest of each series.
pub(crate) fn chart_text(chart: &Chart) -> String {
    const MOST: usize = 200;
    let mut out = Vec::new();
    for title in chart.title.iter().chain(&chart.subtitle) {
        let lines = title.text.iter();
        let lines = lines.map(|line| line.iter().map(|span| &*span.text).collect::<String>());
        out.extend(lines.filter(|line| !line.trim().is_empty()));
    }
    let all = chart.groups.iter().flat_map(|group| &group.series);
    let is_long = all.map(|series| series.values.len()).sum::<usize>() > MOST;
    for group in &chart.groups {
        for (index, series) in group.series.iter().enumerate() {
            let number = |value| format_number(&series.format, value, chart.date_1904);
            let known = series.values.iter().enumerate();
            let known = known.filter_map(|(point, value)| Some((point, (*value)?)));
            let values = if is_long {
                let ends = known.fold(None, |ends: Option<[f64; 2]>, (_, value)| {
                    let [low, high] = ends.unwrap_or([value; 2]);
                    Some([low.min(value), high.max(value)])
                });
                ends.map_or_else(String::new, |[low, high]| {
                    format!("{} – {}", number(low), number(high))
                })
            } else {
                let place = |point: usize| match series.positions.get(point) {
                    Some(position) => position.map(general).unwrap_or_default(),
                    None => category_name(chart, group.axes, point),
                };
                let values = known
                    .map(|(point, value)| format!("{} {}", place(point).trim(), number(value)));
                values.collect::<Vec<_>>().join(", ")
            };
            out.push(format!("{}: {values}", series_name(series, index)));
        }
    }
    out.join("; ")
}

/// The name of a series, given its position in its group.
fn series_name(series: &Series, index: usize) -> String {
    match series.name.is_empty() {
        true => format!("Series{}", index + 1),
        false => series.name.clone(),
    }
}

/// Name of a point.
fn category_name(chart: &Chart, axes: usize, point: usize) -> String {
    match chart.axes.get(axes) {
        Some(set) => name(&set.categories, point, &set.x.format, chart.date_1904),
        None => general(point as f64 + 1.0),
    }
}

/// A direction in degrees, clockwise from the top.
fn direction(degrees: f64) -> [f32; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [sin as f32, -cos as f32]
}

fn moved([x, y]: [f32; 2], [dx, dy]: [f32; 2], distance: f32) -> [f32; 2] {
    [x + dx * distance, y + dy * distance]
}

/// Curves along a circle, for angles in degrees clockwise from the top. The
/// path must be at the start of the arc already.
pub(crate) fn arc(center: [f32; 2], radius: f32, from: f64, to: f64) -> Vec<PathCommand> {
    let count = ((to - from).abs() / 90.0).ceil().clamp(1.0, 4.0);
    let step = (to - from) / count;
    // Distance of the control points along the tangents.
    let handle = (4.0 / 3.0 * (step.to_radians() / 4.0).tan()) as f32 * radius;
    let point = |degrees| moved(center, direction(degrees), radius);
    let tangent = |degrees: f64| direction(degrees + 90.0);
    (0..count as usize)
        .map(|i| {
            let (a, b) = (from + step * i as f64, from + step * (i as f64 + 1.0));
            PathCommand::Curve(
                moved(point(a), tangent(a), handle),
                moved(point(b), tangent(b), -handle),
                point(b),
            )
        })
        .collect()
}

/// A circle around a point.
pub(crate) fn disc(center: [f32; 2], radius: f32) -> Vec<PathCommand> {
    let start = moved(center, direction(0.0), radius);
    let mut path = vec![PathCommand::Move(start)];
    path.extend(arc(center, radius, 0.0, 360.0));
    path.push(PathCommand::Close);
    path
}
