//! Reader for the small charts in cells.

use folio_core::DiagnosticKind;
use folio_core::sheet::{Sparkline, SparklinePoint};
use folio_core::word::Rgb;
use roxmltree::Node;

use super::sheet::{flag, range};
use super::source::Source;
use super::styles::Colors;
use crate::docx::chart::Point;
use crate::docx::drawing::child;
use crate::docx::props::Context;

/// Charts that share their look and, if they say so, their limits.
pub(super) struct Group {
    kind: Kind,
    /// Width of lines in twips.
    width: f32,
    blanks: Blanks,
    shows_hidden: bool,
    reversed: bool,
    limits: [Limit; 2],
    color: Rgb,
    axis: Option<Rgb>,
    /// Colours of points that stand out.
    marks: Marks,
    /// Cells with the dates of the values.
    dates: Option<String>,
    /// Row and column of a chart, and the cells with its values.
    charts: Vec<([u32; 2], String)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Line,
    Bars,
    /// Bars that only show whether a value is above or below 0.
    WinLoss,
}

/// What cells without a value do.
enum Blanks {
    Zero,
    Gap,
    Span,
}

enum Limit {
    /// The lowest or highest value of the chart.
    Own,
    /// The one of all charts of the group.
    Shared,
    Fixed(f64),
}

struct Marks {
    first: Option<Rgb>,
    last: Option<Rgb>,
    high: Option<Rgb>,
    low: Option<Rgb>,
    negative: Option<Rgb>,
    others: Option<Rgb>,
}

pub(super) fn read(root: Node, colors: &Colors) -> Vec<Group> {
    let extensions = child(root, "extLst").into_iter();
    let groups = extensions
        .flat_map(|n| n.descendants())
        .filter(|n| n.tag_name().name() == "sparklineGroup");
    groups.map(|n| group(n, colors)).collect()
}

fn group(node: Node, colors: &Colors) -> Group {
    let number = |name| {
        let value: Option<f64> = node.attribute(name).and_then(|v| v.trim().parse().ok());
        value.filter(|v| v.is_finite())
    };
    let color = |name| child(node, name).and_then(|n| colors.read(n));
    let limit = |kind, value| match node.attribute(kind) {
        Some("group") => Limit::Shared,
        Some("custom") => number(value).map_or(Limit::Own, Limit::Fixed),
        _ => Limit::Own,
    };
    let kind = match node.attribute("type") {
        Some("column") => Kind::Bars,
        Some("stacked") => Kind::WinLoss,
        _ => Kind::Line,
    };
    let series = color("colorSeries").unwrap_or(Rgb(0, 0, 0));
    let mark = |shown, name| flag(node, shown).then(|| color(name).unwrap_or(series));
    let text = |node, name| child(node, name).and_then(|n| n.text());
    let charts = child(node, "sparklines").into_iter();
    let charts = charts.flat_map(|n| n.children()).filter_map(|n| {
        let place = range(text(n, "sqref")?)?;
        Some(([place.top, place.left], text(n, "f")?.to_owned()))
    });
    Group {
        kind,
        width: number("lineWeight").unwrap_or(0.75).clamp(0.0, 1584.0) as f32 * 20.0,
        blanks: match node.attribute("displayEmptyCellsAs") {
            Some("gap") => Blanks::Gap,
            Some("span") => Blanks::Span,
            _ => Blanks::Zero,
        },
        shows_hidden: flag(node, "displayHidden"),
        reversed: flag(node, "rightToLeft"),
        limits: [
            limit("minAxisType", "manualMin"),
            limit("maxAxisType", "manualMax"),
        ],
        color: series,
        axis: mark("displayXAxis", "colorAxis"),
        marks: Marks {
            first: mark("first", "colorFirst"),
            last: mark("last", "colorLast"),
            high: mark("high", "colorHigh"),
            low: mark("low", "colorLow"),
            negative: mark("negative", "colorNegative"),
            others: match kind {
                Kind::Line => mark("markers", "colorMarkers"),
                _ => Some(series),
            },
        },
        dates: match flag(node, "dateAxis") {
            true => text(node, "f").map(str::to_owned),
            false => None,
        },
        charts: charts.collect(),
    }
}

/// Finds the values of charts. Those whose cells are not in the document or
/// have no result are reported and left out.
pub(super) fn resolve(groups: &[Group], source: &Source, ctx: &mut Context) -> Vec<Sparkline> {
    let mut out = Vec::new();
    for group in groups {
        let mut own = Vec::new();
        for ([row, column], formula) in &group.charts {
            let Some((points, places)) = group.points(formula, source) else {
                ctx.diagnostics.report(
                    DiagnosticKind::Unsupported,
                    "xlsx.sparkline",
                    "a small chart in a cell was dropped because its values are not known",
                );
                continue;
            };
            own.push(Sparkline {
                row: *row,
                column: *column,
                is_bars: group.kind != Kind::Line,
                range: extent(&points).unwrap_or_default(),
                points,
                places,
                color: group.color,
                width: group.width,
                axis: group.axis,
            });
        }
        group.finish(&mut own);
        out.extend(own);
    }
    out
}

/// Lowest and highest value.
fn extent(points: &[Option<SparklinePoint>]) -> Option<[f64; 2]> {
    let values = points.iter().flatten().map(|point| point.value);
    values.fold(None, |range, v| {
        let [low, high] = range.unwrap_or([v, v]);
        Some([low.min(v), high.max(v)])
    })
}

impl Group {
    /// The points of a chart and the number of their places.
    fn points(&self, formula: &str, source: &Source) -> Option<(Vec<Option<SparklinePoint>>, f64)> {
        let values = source.read(formula, !self.shows_hidden)?.points;
        let mut places: Vec<Option<f64>> = (0..values.len()).map(|i| Some(i as f64)).collect();
        let mut count = values.len() as f64;
        if let Some(dates) = &self.dates {
            let dates = source.read(dates, !self.shows_hidden)?.points;
            let date = |i| match dates.get(i) {
                Some(Point::Number(value)) => Some(value.floor()),
                _ => None,
            };
            let days: Vec<_> = (0..values.len()).map(date).collect();
            let known = || days.iter().flatten().copied();
            let first = known().fold(f64::INFINITY, f64::min);
            let last = known().fold(f64::NEG_INFINITY, f64::max);
            count = if first <= last {
                last - first + 1.0
            } else {
                0.0
            };
            places = days.iter().map(|day| Some((*day)? - first)).collect();
        }
        let mut out = Vec::new();
        for (value, place) in values.into_iter().zip(places) {
            let Some(place) = place else {
                continue;
            };
            let value = match (value, &self.blanks) {
                (Point::Number(value), _) => value,
                (Point::Text(_), _) | (Point::Empty, Blanks::Zero) => 0.0,
                (Point::Empty, Blanks::Span) => continue,
                (Point::Empty, Blanks::Gap) => {
                    out.push(None);
                    continue;
                }
            };
            out.push(Some(SparklinePoint {
                place,
                // Differences of such numbers are finite.
                value: value.clamp(-1e300, 1e300),
                color: None,
            }));
        }
        if self.dates.is_some() {
            out.sort_by(|a, b| {
                let place = |point: &Option<SparklinePoint>| point.map_or(0.0, |p| p.place);
                place(a).total_cmp(&place(b))
            });
        }
        if self.reversed {
            out.reverse();
            for point in out.iter_mut().flatten() {
                point.place = count - 1.0 - point.place;
            }
        }
        self.color(&mut out);
        Some((out, count))
    }

    /// Gives points their colours.
    fn color(&self, points: &mut [Option<SparklinePoint>]) {
        let marks = &self.marks;
        let [low, high] = extent(points).unwrap_or_default();
        let count = points.iter().flatten().count();
        for (i, point) in points.iter_mut().flatten().enumerate() {
            let own = [
                marks.first.filter(|_| i == 0),
                marks.last.filter(|_| i + 1 == count),
                marks.high.filter(|_| point.value == high),
                marks.low.filter(|_| point.value == low),
                marks.negative.filter(|_| point.value < 0.0),
                marks.others,
            ];
            point.color = own.into_iter().flatten().next();
        }
    }

    /// Sets the limits, some of which depend on all charts of the group.
    fn finish(&self, charts: &mut [Sparkline]) {
        if self.kind == Kind::WinLoss {
            for chart in charts {
                chart.range = [-1.0, 1.0];
                for point in chart.points.iter_mut().flatten() {
                    point.value = match point.value {
                        v if v > 0.0 => 1.0,
                        v if v < 0.0 => -1.0,
                        _ => 0.0,
                    };
                }
            }
            return;
        }
        let ranges = || charts.iter().map(|chart| chart.range);
        let shared = [
            ranges().map(|range| range[0]).fold(f64::INFINITY, f64::min),
            ranges().map(|r| r[1]).fold(f64::NEG_INFINITY, f64::max),
        ];
        for chart in charts {
            for (side, limit) in self.limits.iter().enumerate() {
                match limit {
                    Limit::Own => {}
                    Limit::Shared => chart.range[side] = shared[side],
                    Limit::Fixed(value) => chart.range[side] = value.clamp(-1e300, 1e300),
                }
            }
        }
    }
}
