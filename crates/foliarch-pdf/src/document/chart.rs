//! Charts.

use foliarch_core::chart::{
    self as model, Axes, Axis, AxisKind, Categories, Category, DataLabels, Frame, GroupKind,
    LabelPosition, Legend, Marker, PointStyle, Series, SeriesGroup, Span, Stacking, Symbol, Title,
};
use foliarch_core::drawing::Stroke;
use foliarch_core::word::{Alignment, Color, Rgb, RunProps};
use foliarch_core::{Error, Result, Twips};

use super::text::Style;

const TEXT: Rgb = Rgb(84, 92, 104);
const TITLE: Rgb = Rgb(40, 46, 56);
const AXIS: Rgb = Rgb(160, 168, 178);
const GRID: Rgb = Rgb(224, 228, 233);
const WHITE: Rgb = Rgb(255, 255, 255);

/// Colours of the series, or of the sectors of a pie.
const COLORS: [Rgb; 8] = [
    Rgb(46, 108, 164),
    Rgb(232, 131, 58),
    Rgb(74, 157, 111),
    Rgb(129, 114, 178),
    Rgb(218, 175, 65),
    Rgb(196, 78, 82),
    Rgb(88, 178, 194),
    Rgb(140, 148, 160),
];

/// Most values in a chart, more than anybody can see on a page.
const MAX_VALUES: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Columns,
    Bars,
    Lines,
    Areas,
    Pie,
    Doughnut,
}

impl Kind {
    fn is_round(self) -> bool {
        matches!(self, Self::Pie | Self::Doughnut)
    }
}

/// Edge of a chart where its legend is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// Left.
    Left,
    /// Top.
    Top,
    /// Right.
    Right,
    /// Bottom.
    Bottom,
}

/// A chart, drawn as sharp lines at any size.
///
/// ```
/// use foliarch_pdf::document::Chart;
///
/// let sales = Chart::columns(["Q1", "Q2", "Q3", "Q4"])
///     .title("Sales")
///     .series("2025", [31.0, 34.5, 29.0, 41.0])
///     .series("2026", [35.0, 39.5, 36.0, 48.0])
///     .format("$0.0 M")
///     .height(180.0);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    kind: Kind,
    categories: Vec<String>,
    series: Vec<(String, Vec<Option<f64>>)>,
    title: Option<String>,
    /// Titles of the axis with the categories and of that with the values.
    axis_titles: [Option<String>; 2],
    /// `None` if it depends on what there is to show.
    legend: Option<Option<Side>>,
    colors: Vec<Rgb>,
    stacked: bool,
    labels: bool,
    format: Option<String>,
    range: [Option<f64>; 2],
    style: Style,
    pub(crate) width: Option<f32>,
    pub(crate) height: f32,
    pub(crate) alignment: Option<Alignment>,
    pub(crate) description: Option<String>,
}

impl Chart {
    fn new<T: Into<String>>(kind: Kind, categories: impl IntoIterator<Item = T>) -> Self {
        Self {
            kind,
            categories: categories.into_iter().map(Into::into).collect(),
            series: Vec::new(),
            title: None,
            axis_titles: [None, None],
            legend: None,
            colors: COLORS.into(),
            stacked: false,
            labels: false,
            format: None,
            range: [None; 2],
            style: Style::new(),
            width: None,
            height: 200.0,
            alignment: None,
            description: None,
        }
    }

    /// What the chart tells, for people who do not see it. [`Standards::accessible`] needs it.
    ///
    /// [`Standards::accessible`]: super::Standards::accessible
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Upright bars for these categories.
    pub fn columns<T: Into<String>>(categories: impl IntoIterator<Item = T>) -> Self {
        Self::new(Kind::Columns, categories)
    }

    /// Bars from left to right, with the first category at the top.
    pub fn bars<T: Into<String>>(categories: impl IntoIterator<Item = T>) -> Self {
        Self::new(Kind::Bars, categories)
    }

    /// Points joined by lines.
    pub fn lines<T: Into<String>>(categories: impl IntoIterator<Item = T>) -> Self {
        Self::new(Kind::Lines, categories)
    }

    /// Areas below lines.
    pub fn areas<T: Into<String>>(categories: impl IntoIterator<Item = T>) -> Self {
        Self::new(Kind::Areas, categories)
    }

    /// A circle whose sectors are the categories. It shows one series.
    pub fn pie<T: Into<String>>(categories: impl IntoIterator<Item = T>) -> Self {
        Self::new(Kind::Pie, categories)
    }

    /// Like [`Chart::pie`] with a hole. Every series is a ring.
    pub fn doughnut<T: Into<String>>(categories: impl IntoIterator<Item = T>) -> Self {
        Self::new(Kind::Doughnut, categories)
    }

    /// Adds a series with one value for each category. `None` leaves a gap, and
    /// so does a value that is not a number or is infinite.
    #[must_use]
    pub fn series<T: Into<Option<f64>>>(
        mut self,
        name: impl Into<String>,
        values: impl IntoIterator<Item = T>,
    ) -> Self {
        let values = values.into_iter().map(Into::into);
        let values = values.map(|value| value.filter(|value| value.is_finite()));
        self.series.push((name.into(), values.collect()));
        self
    }

    /// Title above it.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Title of the axis with the categories.
    #[must_use]
    pub fn category_title(mut self, title: impl Into<String>) -> Self {
        self.axis_titles[0] = Some(title.into());
        self
    }

    /// Title of the axis with the values.
    #[must_use]
    pub fn value_title(mut self, title: impl Into<String>) -> Self {
        self.axis_titles[1] = Some(title.into());
        self
    }

    /// Where the legend is. By default it is at the bottom if there are several
    /// series or sectors.
    #[must_use]
    pub fn legend(mut self, side: Side) -> Self {
        self.legend = Some(Some(side));
        self
    }

    /// Leaves out the legend.
    #[must_use]
    pub fn without_legend(mut self) -> Self {
        self.legend = Some(None);
        self
    }

    /// Colours of the series, or of the sectors of a pie. They start again after
    /// the last one.
    #[must_use]
    pub fn colors(mut self, colors: impl IntoIterator<Item = Rgb>) -> Self {
        self.colors = colors.into_iter().collect();
        self
    }

    /// Puts the series on top of each other instead of side by side.
    #[must_use]
    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    /// Writes the values at the bars and points, and the shares in the sectors of
    /// a pie.
    #[must_use]
    pub fn labels(mut self) -> Self {
        self.labels = true;
        self
    }

    /// How numbers look, as a code of Excel such as `$#,##0.00` or `0%`. Unlike in
    /// Excel, letters stand for themselves and not for parts of a date: `0.0 M`.
    #[must_use]
    pub fn format(mut self, code: impl Into<String>) -> Self {
        self.format = Some(with_plain_letters(&code.into()));
        self
    }

    /// Lowest value on the axis.
    #[must_use]
    pub fn min(mut self, value: f64) -> Self {
        self.range[0] = Some(value);
        self
    }

    /// Highest value on the axis.
    #[must_use]
    pub fn max(mut self, value: f64) -> Self {
        self.range[1] = Some(value);
        self
    }

    /// Formatting of all its text.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Width in points, instead of all the room there is.
    #[must_use]
    pub fn width(mut self, points: f32) -> Self {
        self.width = Some(points);
        self
    }

    /// Height in points, 200 by default.
    #[must_use]
    pub fn height(mut self, points: f32) -> Self {
        self.height = points;
        self
    }

    /// In the middle.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.alignment = Some(Alignment::Center);
        self
    }

    /// At the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.alignment = Some(Alignment::End);
        self
    }

    /// The chart for the layout, with text like that of its place.
    pub(crate) fn model(&self, run: &RunProps) -> Result<model::Chart> {
        let is_round = self.kind.is_round();
        if self.kind == Kind::Pie && self.series.len() > 1 {
            return wrong("a pie shows one series; a doughnut can show several");
        }
        let count = self.categories.len();
        for (name, values) in &self.series {
            if values.len() != count {
                return wrong(format!(
                    "the series `{name}` of a chart has {} values for {count} categories",
                    values.len()
                ));
            }
        }
        if count.max(1) * self.series.len() > MAX_VALUES {
            return wrong(format!("a chart has more than {MAX_VALUES} values"));
        }
        let text = |scale: f32, color: Rgb| {
            let mut own = run.clone();
            let size = own.size.map_or(200.0, |size| size.0 as f32);
            own.size = Some(Twips((size * scale).round().max(20.0) as i32));
            own.size_complex = own.size;
            own.color = Some(Color::Rgb(color));
            own.overlay(&self.style.run);
            own
        };
        let small = text(0.85, TEXT);
        let title = |text: &Option<String>, mut props: RunProps, scale: f32| {
            let text = text.as_ref().filter(|text| !text.trim().is_empty())?;
            props.bold = Some(true);
            if let Some(size) = self.style.run.size {
                props.size = Some(Twips((size.0 as f32 * scale).round() as i32));
            }
            let line = |line: &str| {
                vec![Span {
                    text: line.to_owned(),
                    props: props.clone(),
                }]
            };
            Some(Title {
                text: text.lines().map(line).collect(),
                ..Title::default()
            })
        };

        let values = || self.series.iter().flat_map(|(_, values)| values).flatten();
        let highest = values().fold(0.0, |most: f64, value| most.max(value.abs()));
        let usual = if highest >= 1000.0 {
            "#,##0"
        } else {
            "General"
        };
        let format = self.format.as_deref().unwrap_or(usual).to_owned();
        let color = |index: usize| match self.colors.len() {
            0 => COLORS[index % COLORS.len()],
            count => self.colors[index % count],
        };
        let series = self.series.iter().enumerate().map(|(index, (name, own))| {
            let mut series = Series {
                name: name.clone(),
                values: own.clone(),
                format: format.clone(),
                style: self.point(color(index)),
                ..Series::default()
            };
            if is_round {
                let points = (0..count).map(|point| (point, self.point(color(point))));
                series.points = points.collect();
            }
            series.labels = self.labels.then(|| self.label(&small, &format));
            series
        });
        let stacking = match self.stacked && self.series.len() > 1 {
            true => Stacking::Stacked,
            false => Stacking::None,
        };
        let group = SeriesGroup {
            kind: self.group(stacking),
            axes: 0,
            series: series.collect(),
            varied: is_round,
            first_in_front: false,
        };

        let is_upright = self.kind == Kind::Bars;
        let named = |index: usize, turned: bool| {
            let mut title = title(&self.axis_titles[index], small.clone(), 1.0)?;
            title.rotation = if turned { -90.0 } else { 0.0 };
            Some(title)
        };
        let categories = Axis {
            kind: AxisKind::Category {
                between: matches!(self.kind, Kind::Columns | Kind::Bars),
            },
            reversed: is_upright,
            stroke: Some(Stroke::solid(AXIS, 15.0)),
            labels: model::LabelPlace::Low,
            text: small.clone(),
            title: named(0, is_upright),
            ..Axis::default()
        };
        let amounts = Axis {
            min: self.range[0].filter(|value| value.is_finite()),
            max: self.range[1].filter(|value| value.is_finite()),
            major_grid: Some(Stroke::solid(GRID, 10.0)),
            // The first category is at the top, so that the start of the other
            // axis is there as well.
            labels: match is_upright {
                true => model::LabelPlace::High,
                false => model::LabelPlace::Low,
            },
            format,
            text: small.clone(),
            title: named(1, !is_upright),
            ..Axis::default()
        };
        let names = self.categories.iter().cloned().map(Category::Text);
        let shown = match is_round {
            true => count,
            false => self.series.len(),
        };
        let side = self.legend.unwrap_or((shown > 1).then_some(Side::Bottom));
        Ok(model::Chart {
            title: title(&self.title, text(1.1, TITLE), 1.3),
            legend: side.map(|side| Legend {
                side: match side {
                    Side::Left => model::Side::Left,
                    Side::Top => model::Side::Top,
                    Side::Right => model::Side::Right,
                    Side::Bottom => model::Side::Bottom,
                },
                text: small,
                ..Legend::default()
            }),
            groups: vec![group],
            axes: vec![Axes {
                x: categories,
                y: amounts,
                categories: Categories {
                    names: names.collect(),
                    ..Categories::default()
                },
            }],
            ..model::Chart::default()
        })
    }

    fn group(&self, stacking: Stacking) -> GroupKind {
        match self.kind {
            Kind::Columns | Kind::Bars => GroupKind::Bar {
                horizontal: self.kind == Kind::Bars,
                stacking,
                gap: 0.6,
                overlap: if stacking == Stacking::None { 0.0 } else { 1.0 },
                connectors: None,
                deep: false,
            },
            Kind::Lines => GroupKind::Line {
                stacking,
                high_low: None,
                drop: None,
                up_down: None,
            },
            Kind::Areas => GroupKind::Area {
                stacking,
                drop: None,
            },
            Kind::Pie => GroupKind::Pie {
                start: 0.0,
                leftward: false,
                second: None,
            },
            Kind::Doughnut => GroupKind::Doughnut {
                start: 0.0,
                leftward: false,
            },
        }
    }

    fn point(&self, color: Rgb) -> PointStyle {
        let filled = |stroke| Frame {
            fill: Some(color.into()),
            stroke,
            ..Frame::default()
        };
        match self.kind {
            Kind::Lines => PointStyle {
                frame: Frame {
                    stroke: Some(Stroke::solid(color, 35.0)),
                    ..Frame::default()
                },
                marker: Some(Marker {
                    symbol: Symbol::Circle,
                    size: 90.0,
                    frame: filled(None),
                }),
                ..PointStyle::default()
            },
            // One area can cover another.
            Kind::Areas if !self.stacked && self.series.len() > 1 => {
                let mut frame = filled(Some(Stroke::solid(color, 25.0)));
                frame.fill.iter_mut().for_each(|fill| fill.opacity = 0.45);
                PointStyle {
                    frame,
                    ..PointStyle::default()
                }
            }
            Kind::Pie | Kind::Doughnut => PointStyle {
                frame: filled(Some(Stroke::solid(WHITE, 20.0))),
                ..PointStyle::default()
            },
            _ => PointStyle {
                frame: filled(None),
                ..PointStyle::default()
            },
        }
    }

    fn label(&self, text: &RunProps, format: &str) -> DataLabels {
        let is_round = self.kind.is_round();
        let is_inside = is_round || (self.stacked && self.series.len() > 1);
        let mut props = text.clone();
        if is_inside && self.style.run.color.is_none() {
            props.color = Some(Color::Rgb(WHITE));
        }
        DataLabels {
            value: !is_round,
            percent: is_round,
            format: if is_round { "0%" } else { format }.to_owned(),
            position: match self.kind {
                Kind::Pie => None,
                Kind::Lines | Kind::Areas if !is_inside => Some(LabelPosition::Above),
                _ if is_inside => Some(LabelPosition::Center),
                _ => Some(LabelPosition::OutsideEnd),
            },
            props,
            ..DataLabels::default()
        }
    }
}

fn wrong<T>(message: impl ToString) -> Result<T> {
    Err(Error::invalid("document", message))
}

/// Marks the letters of a number code that Excel would read as parts of a date.
fn with_plain_letters(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(c) = rest.chars().next() {
        // Text, conditions and colours, and what already has a mark stay as they are.
        let end = match c {
            '"' => rest[1..].find('"').map(|end| end + 2),
            '[' => rest.find(']').map(|end| end + 1),
            '\\' | '_' | '*' => rest.char_indices().nth(2).map(|(end, _)| end),
            _ if rest.starts_with("General") => Some("General".len()),
            'E' | 'e' if rest[1..].starts_with(['+', '-']) => Some(2),
            _ => {
                if c.is_alphabetic() {
                    out.push('\\');
                }
                Some(c.len_utf8())
            }
        };
        let (own, after) = rest.split_at(end.unwrap_or(rest.len()));
        out.push_str(own);
        rest = after;
    }
    out
}
