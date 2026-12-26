//! Charts, independent of the file format they come from.
//!
//! Importers resolve every colour, font and default, so that layout needs
//! nothing but the chart and the size of its area.

use std::collections::{BTreeMap, BTreeSet};

use crate::drawing::{Fill, Halo, Stroke};
use crate::word::RunProps;

/// A chart with its data and formatting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chart {
    /// Background of the whole chart.
    pub frame: Frame,
    /// Title.
    pub title: Option<Title>,
    /// Text below the title.
    pub subtitle: Option<Title>,
    /// Legend.
    pub legend: Option<Legend>,
    /// Background of the plot area, inside the axes.
    pub plot: Frame,
    /// Fixed position of the plot area.
    pub position: Option<PlotPosition>,
    /// Data, from back to front.
    pub groups: Vec<SeriesGroup>,
    /// The primary axes and, if there are any, the secondary ones.
    pub axes: Vec<Axes>,
    /// How missing values are drawn.
    pub blanks: Blanks,
    /// Whether day 0 is in 1904 instead of 1899.
    pub date_1904: bool,
    /// Whether the scales of values can end right at the highest one, as in
    /// three-dimensional charts.
    pub tight: bool,
    /// How the chart is seen, if bars or sectors are solid bodies.
    pub view: Option<View>,
    /// Table with the values below the plot area.
    pub table: Option<DataTable>,
}

/// The direction from which a three-dimensional chart is seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// Angle in degrees above the horizon.
    pub elevation: f32,
    /// Turn in degrees around the vertical axis. Pies have a start angle
    /// instead.
    pub turn: f32,
    /// Whether the front stays a rectangle and only what is behind it shifts.
    pub oblique: bool,
    /// Distance of the eye from the middle, in multiples of the longest edge;
    /// `None` for a parallel projection.
    pub distance: Option<f32>,
    /// Floor. The walls look like the plot area.
    pub floor: Frame,
}

/// A table with the values of a chart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DataTable {
    /// Whether there are lines between rows.
    pub rows: bool,
    /// Whether there are lines between columns.
    pub columns: bool,
    /// Whether there is a line around the values and their headings.
    pub outline: bool,
    /// Whether the names of series have the symbols of the legend.
    pub keys: bool,
    /// Lines.
    pub stroke: Option<Stroke>,
    /// Formatting of the text.
    pub text: RunProps,
}

/// Interior and outline of a part of a chart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// Interior.
    pub fill: Option<Fill>,
    /// Outline, whose width is in twips.
    pub stroke: Option<Stroke>,
    /// Shadows and glows, the lowest first.
    pub halos: Vec<Halo>,
}

/// A piece of text with uniform formatting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    /// Text.
    pub text: String,
    /// Formatting, including the font size.
    pub props: RunProps,
}

/// Title of a chart or an axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Title {
    /// Paragraphs.
    pub text: Vec<Vec<Span>>,
    /// Turn in degrees, clockwise.
    pub rotation: f32,
    /// Shadows and glows of the letters, the lowest first.
    pub halos: Vec<Halo>,
    /// Background.
    pub frame: Frame,
    /// Top left corner in fractions of the chart's size; `None` for the
    /// default position.
    pub position: Option<[f32; 2]>,
}

/// A rectangle in fractions of the chart's size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Region {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

/// Position of the plot area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlotPosition {
    /// The rectangle.
    pub region: Region,
    /// Whether it includes the labels of the axes.
    pub with_labels: bool,
}

/// The list of series or points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Legend {
    /// Edge of the chart it is at.
    pub side: Side,
    /// Whether it is at the top of that edge instead of its middle.
    pub corner: bool,
    /// Fixed top left corner in fractions of the chart's size.
    pub position: Option<[f32; 2]>,
    /// Fixed width and height in fractions of the chart's size.
    pub size: Option<[f32; 2]>,
    /// Whether it may cover the plot area.
    pub overlay: bool,
    /// Background.
    pub frame: Frame,
    /// Formatting of its text.
    pub text: RunProps,
    /// Entries that are left out, counted from 0.
    pub hidden: BTreeSet<usize>,
}

/// An edge of a chart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Side {
    /// Left.
    Left,
    /// Top.
    Top,
    /// Right.
    #[default]
    Right,
    /// Bottom.
    Bottom,
}

/// How missing values are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blanks {
    /// As a gap.
    #[default]
    Gap,
    /// As zero.
    Zero,
    /// By a line between the neighbours.
    Span,
}

/// Series that are drawn in the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct SeriesGroup {
    /// How they are drawn.
    pub kind: GroupKind,
    /// Index of its axes in [`Chart::axes`].
    pub axes: usize,
    /// Series in order.
    pub series: Vec<Series>,
    /// Whether every point has a colour, and an entry in the legend, of its
    /// own.
    pub varied: bool,
    /// Whether the first series covers the others where areas or lines meet,
    /// instead of the last one. In doughnuts, it is then the outermost ring.
    pub first_in_front: bool,
}

/// Type of a chart.
#[derive(Clone, Debug, PartialEq)]
pub enum GroupKind {
    /// Rectangles.
    Bar {
        /// Whether they start at the left instead of the bottom.
        horizontal: bool,
        /// How series are combined.
        stacking: Stacking,
        /// Space between categories as a fraction of the width of a bar.
        gap: f32,
        /// How far the bars of a category cover each other: from -1, a gap
        /// as wide as a bar, to 1.
        overlap: f32,
        /// Lines between the ends of stacked bars, or from every bar with a
        /// start of its own to the next one.
        connectors: Option<Stroke>,
        /// Whether series are behind each other in a three-dimensional chart
        /// instead of side by side.
        deep: bool,
    },
    /// Points joined by lines.
    Line {
        /// How series are combined.
        stacking: Stacking,
        /// Lines from the highest to the lowest value of a category.
        high_low: Option<Stroke>,
        /// Lines from the highest value to the category axis.
        drop: Option<Stroke>,
        /// Bars from the first to the last series.
        up_down: Option<Box<UpDownBars>>,
    },
    /// Areas below lines.
    Area {
        /// How series are combined.
        stacking: Stacking,
        /// Lines from the highest value to the category axis.
        drop: Option<Stroke>,
    },
    /// Sectors of a circle for the points of the first series.
    Pie {
        /// Start of the first sector in degrees, clockwise from the top.
        start: f32,
        /// Whether the sectors follow each other counterclockwise.
        leftward: bool,
        /// A second plot for the last points.
        second: Option<SecondPlot>,
    },
    /// Sectors of a ring for every series.
    Doughnut {
        /// Start of the first sector in degrees, clockwise from the top.
        start: f32,
        /// Whether the sectors follow each other counterclockwise.
        leftward: bool,
    },
    /// Points at pairs of numbers.
    Scatter,
    /// Discs at pairs of numbers.
    Bubble {
        /// Size of the largest disc relative to the normal one.
        scale: f32,
        /// Whether sizes stand for diameters instead of areas.
        diameter: bool,
    },
    /// Points on rays that start at the centre.
    Radar {
        /// Whether the outlines are filled.
        filled: bool,
        /// Whether the rays follow each other counterclockwise.
        leftward: bool,
        /// Most rings, if the axis chooses their distance; `None` for as many
        /// as there is room for.
        rings: Option<usize>,
    },
    /// Boxes and lines for [`Series::spreads`].
    Boxes {
        /// Space between categories as a fraction of the width of all boxes of
        /// a category.
        gap: f32,
    },
    /// Rectangles for the points of the first series, inside those for the
    /// groups of their categories. Points have the formatting of their
    /// outermost group.
    Treemap {
        /// Where the names of the outermost groups are.
        parents: ParentNames,
    },
    /// Rings for the groups of categories, from the outermost groups at the
    /// centre to the points of the first series. Points have the formatting of
    /// their outermost group.
    Sunburst,
}

/// Where a treemap shows the names of the outermost groups.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ParentNames {
    /// Nowhere.
    #[default]
    None,
    /// In a strip above the group.
    Banner(Box<Frame>),
    /// On top of the group, in its corner.
    Inside,
}

/// A plot next to a pie that divides one of its sectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SecondPlot {
    /// Number of points in it.
    pub points: usize,
    /// Whether it is a bar instead of a smaller pie.
    pub bar: bool,
}

/// Shape of the bars of three-dimensional charts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Solid {
    /// Block.
    #[default]
    Block,
    /// Cylinder.
    Cylinder,
    /// Cone.
    Cone,
    /// Pyramid with four sides.
    Pyramid,
}

/// How the series of a group are combined.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Stacking {
    /// They all start at the axis.
    #[default]
    None,
    /// Each starts where the previous one ends.
    Stacked,
    /// Stacked, and scaled to a sum of 1.
    Percent,
}

/// Bars between the first and the last series of a line chart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UpDownBars {
    /// Space between bars as a fraction of their width.
    pub gap: f32,
    /// Formatting where the last value is higher.
    pub up: Frame,
    /// Formatting where the last value is lower.
    pub down: Frame,
}

/// A row of values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Series {
    /// Name.
    pub name: String,
    /// Values. For scatter and bubble charts, the vertical positions.
    pub values: Vec<Option<f64>>,
    /// Where the bar of each value starts; empty if that depends on the other
    /// series.
    pub starts: Vec<f64>,
    /// How the values of each category are distributed, for boxes.
    pub spreads: Vec<Option<Spread>>,
    /// How the means of [`Series::spreads`] are shown.
    pub means: Means,
    /// Horizontal positions in scatter and bubble charts; without them,
    /// points are counted from 1.
    pub positions: Vec<Option<f64>>,
    /// Sizes of bubbles.
    pub sizes: Vec<Option<f64>>,
    /// Number format of the values.
    pub format: String,
    /// Formatting of the points and the line between them.
    pub style: PointStyle,
    /// Points with formatting of their own.
    pub points: BTreeMap<usize, PointStyle>,
    /// How the line runs from point to point.
    pub line: LineShape,
    /// Shape of its bars in a three-dimensional chart.
    pub solid: Solid,
    /// Text at every point.
    pub labels: Option<DataLabels>,
    /// Points with other labels, or none.
    pub point_labels: BTreeMap<usize, Option<DataLabels>>,
    /// Trend lines.
    pub trend_lines: Vec<TrendLine>,
    /// Error bars.
    pub error_bars: Vec<ErrorBars>,
}

impl Series {
    /// Formatting of a point.
    pub fn point(&self, index: usize) -> &PointStyle {
        self.points.get(&index).unwrap_or(&self.style)
    }

    /// The label of a point.
    pub fn label(&self, index: usize) -> Option<&DataLabels> {
        match self.point_labels.get(&index) {
            Some(own) => own.as_ref(),
            None => self.labels.as_ref(),
        }
    }
}

/// How a line runs from one point to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineShape {
    /// Directly.
    #[default]
    Straight,
    /// As a smooth curve.
    Smooth,
    /// Across first, then up or down.
    StepAcross,
    /// Up or down first, then across.
    StepUp,
    /// Up or down in the middle between the points.
    StepMiddle,
    /// Across at the middle between the values.
    StepHalfway,
}

/// How some values are distributed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spread {
    /// The lowest value that is not far from the others.
    pub low: f64,
    /// First quartile, median and third quartile.
    pub quartiles: [f64; 3],
    /// The highest value that is not far from the others.
    pub high: f64,
    /// Mean.
    pub mean: f64,
    /// Values that are shown as points.
    pub points: Vec<f64>,
}

/// How means are shown in a box plot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Means {
    /// Symbol at each one.
    pub marker: Option<Marker>,
    /// Line between those of a series.
    pub line: Option<Stroke>,
}

/// Formatting of a point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointStyle {
    /// Interior, and outline or line to the previous point.
    pub frame: Frame,
    /// Symbol at the point.
    pub marker: Option<Marker>,
    /// Distance of a sector from the centre, as a fraction of the radius.
    pub explosion: f32,
}

/// A symbol at a point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marker {
    /// Outline.
    pub symbol: Symbol,
    /// Width and height in twips.
    pub size: f32,
    /// Formatting.
    pub frame: Frame,
}

/// Outline of a [`Marker`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Symbol {
    /// Square.
    #[default]
    Square,
    /// Square on a corner.
    Diamond,
    /// Triangle with a corner at the top.
    Triangle,
    /// Triangle with a corner at the bottom.
    TriangleDown,
    /// Triangle with a corner at the right.
    TriangleRight,
    /// Triangle with a corner at the left.
    TriangleLeft,
    /// Diagonal cross.
    Cross,
    /// Diagonal cross with a vertical line.
    Star,
    /// Short horizontal bar to the right of the middle.
    Dot,
    /// Horizontal bar.
    Dash,
    /// Disc.
    Circle,
    /// Upright cross.
    Plus,
}

/// Text at the points of a series.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DataLabels {
    /// Whether it shows the value.
    pub value: bool,
    /// Whether it shows the share of the sum.
    pub percent: bool,
    /// Whether it shows the category, or the horizontal position.
    pub category: bool,
    /// Whether it shows the name of the series.
    pub series: bool,
    /// Whether it shows the size of a bubble.
    pub size: bool,
    /// Whether it shows the symbol of the legend.
    pub key: bool,
    /// Text between these parts.
    pub separator: String,
    /// Number format of the value, or of the share if only that is shown.
    pub format: String,
    /// Paragraphs that replace the parts.
    pub text: Option<Vec<Vec<LabelSpan>>>,
    /// Place relative to the point; `None` for the usual one.
    pub position: Option<LabelPosition>,
    /// Shift in fractions of the chart's size.
    pub offset: [f32; 2],
    /// Formatting of the text.
    pub props: RunProps,
    /// Turn in degrees, clockwise.
    pub rotation: f32,
    /// Background.
    pub frame: Frame,
    /// Whether a line joins it to its sector if it is not close to it.
    pub leader: bool,
}

/// A piece of a data label.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LabelSpan {
    /// What replaces the text.
    pub field: Option<LabelField>,
    /// Text and formatting.
    pub span: Span,
}

/// A value that is filled into a data label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LabelField {
    /// The value.
    Value,
    /// The share of the sum.
    Percent,
    /// The category, or the horizontal position.
    Category,
    /// The name of the series.
    Series,
}

/// Place of a data label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LabelPosition {
    /// In the middle.
    Center,
    /// Inside, at the end.
    InsideEnd,
    /// Inside, at the start.
    InsideBase,
    /// Beyond the end.
    OutsideEnd,
    /// Left of the point.
    Left,
    /// Right of the point.
    Right,
    /// Above the point.
    Above,
    /// Below the point.
    Below,
    /// Inside if there is room.
    BestFit,
}

/// A curve fitted to a series.
#[derive(Clone, Debug, PartialEq)]
pub struct TrendLine {
    /// Kind of curve.
    pub kind: Trend,
    /// Name in the legend.
    pub name: String,
    /// Line.
    pub stroke: Option<Stroke>,
    /// Distance it extends beyond the last point; negative if it ends before.
    pub forward: f64,
    /// Distance it extends before the first point; negative if it starts after
    /// it.
    pub backward: f64,
    /// Value at 0 that the curve is forced through.
    pub intercept: Option<f64>,
    /// Text with its formula.
    pub equation: Option<Equation>,
}

/// Text that describes a [`TrendLine`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Equation {
    /// Whether it shows the formula.
    pub formula: bool,
    /// Whether it shows how well the curve fits, as R².
    pub fit: bool,
    /// Code for the format of its numbers; empty to show all their digits.
    pub format: String,
    /// Fixed top left corner in fractions of the chart's size. Otherwise, it is
    /// at the curve.
    pub position: Option<[f32; 2]>,
    /// Formatting of the text.
    pub props: RunProps,
    /// Background.
    pub frame: Frame,
}

/// Kind of a [`TrendLine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trend {
    /// `a x + b`
    Linear,
    /// `a ln x + b`
    Logarithmic,
    /// `b e^(a x)`
    Exponential,
    /// `b x^a`
    Power,
    /// Polynomial of this degree. One of degree 0 is the mean.
    Polynomial(u8),
    /// Average of this many points.
    MovingAverage(usize),
}

/// Lines that show how exact values are.
#[derive(Clone, Debug, PartialEq)]
pub struct ErrorBars {
    /// Whether they are horizontal.
    pub horizontal: bool,
    /// How long they are.
    pub amount: ErrorAmount,
    /// Whether they extend to higher and to lower values.
    pub directions: [bool; 2],
    /// Whether they end in a short line across.
    pub caps: bool,
    /// Line.
    pub stroke: Option<Stroke>,
}

/// Length of [`ErrorBars`].
#[derive(Clone, Debug, PartialEq)]
pub enum ErrorAmount {
    /// The same for all.
    Fixed(f64),
    /// This fraction of the value.
    Fraction(f64),
    /// This multiple of the standard deviation.
    Deviation(f64),
    /// The standard error.
    StandardError,
    /// One for every point, towards higher and lower values.
    Each(Vec<Option<f64>>, Vec<Option<f64>>),
}

/// Two axes that belong together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axes {
    /// Axis of the categories, or of the horizontal positions.
    pub x: Axis,
    /// Axis of the values.
    pub y: Axis,
    /// Names of the points.
    pub categories: Categories,
}

/// Names of the points along an axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Categories {
    /// Names.
    pub names: Vec<Category>,
    /// Number format of numeric names.
    pub format: String,
    /// Groups of names from the inside out: index of the first and text.
    pub levels: Vec<Vec<(usize, String)>>,
}

/// Name of a category.
#[derive(Clone, Debug, PartialEq)]
pub enum Category {
    /// Text.
    Text(String),
    /// Number or date.
    Number(f64),
    /// All numbers between two others.
    Range(NumberRange),
}

/// Numbers between two others.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NumberRange {
    /// Lower and upper end; `None` if there is none.
    pub ends: [Option<f64>; 2],
    /// Whether the ends are part of it.
    pub closed: [bool; 2],
}

impl Default for Category {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

/// An axis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axis {
    /// What its positions stand for.
    pub kind: AxisKind,
    /// Whether the axis itself, with ticks and labels, is left out.
    pub hidden: bool,
    /// Lowest value.
    pub min: Option<f64>,
    /// Highest value.
    pub max: Option<f64>,
    /// Distance between labels.
    pub major: Option<f64>,
    /// Distance between minor ticks.
    pub minor: Option<f64>,
    /// Number of parts into which minor ticks divide the distance between
    /// major ones, if the file gives that instead of [`Axis::minor`].
    pub minor_parts: Option<usize>,
    /// Units of these distances on an axis of dates.
    pub units: DateUnits,
    /// Base of a logarithmic scale.
    pub log: Option<f64>,
    /// Whether it runs from right to left or from top to bottom.
    pub reversed: bool,
    /// Where it meets the other axis.
    pub crossing: Crossing,
    /// Line of the axis and its ticks.
    pub stroke: Option<Stroke>,
    /// Major ticks.
    pub major_ticks: Ticks,
    /// Minor ticks.
    pub minor_ticks: Ticks,
    /// Lines across the plot area at major ticks.
    pub major_grid: Option<Stroke>,
    /// Lines across the plot area at minor ticks.
    pub minor_grid: Option<Stroke>,
    /// Where labels are.
    pub labels: LabelPlace,
    /// Number format of labels.
    pub format: String,
    /// Formatting of labels.
    pub text: RunProps,
    /// Turn of labels in degrees, clockwise; `None` if it is up to layout.
    pub rotation: Option<f32>,
    /// What happens to labels that do not fit beside each other.
    pub fit: LabelFit,
    /// Distance between labels of categories that are shown; 0 if it is up to
    /// layout.
    pub label_step: usize,
    /// Title.
    pub title: Option<Title>,
}

/// What happens to horizontal labels that do not fit beside each other, before
/// they are turned or some of them are left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LabelFit {
    /// Names of categories continue on further lines.
    #[default]
    Wrap,
    /// Nothing.
    Keep,
    /// They are on two lines in turns.
    Stagger,
    /// Long names of categories are cut, and all are on two lines in turns if
    /// they still do not fit. They are never turned or left out.
    Shorten,
}

/// What the positions of an [`Axis`] stand for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AxisKind {
    /// Numbers.
    #[default]
    Value,
    /// Names at equal distances.
    Category {
        /// Whether the points are between the ticks instead of on them.
        between: bool,
    },
    /// Days, at distances that match their dates.
    Date {
        /// Whether the points are between the ticks instead of on them.
        between: bool,
    },
}

/// Units of an axis of dates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DateUnits {
    /// Distance between neighbouring points; `None` to derive it from them.
    pub base: Option<DateUnit>,
    /// Unit of [`Axis::major`].
    pub major: DateUnit,
    /// Unit of [`Axis::minor`].
    pub minor: DateUnit,
}

/// A unit of time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DateUnit {
    /// Days.
    #[default]
    Day,
    /// Months.
    Month,
    /// Years.
    Year,
}

/// Where an axis meets the other one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Crossing {
    /// At 0 or the value next to it.
    #[default]
    Zero,
    /// At the lowest value.
    Min,
    /// At the highest value.
    Max,
    /// At a value, or the number of a category.
    At(f64),
}

/// Sides of an axis that have ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Ticks {
    /// Towards the plot area.
    pub inside: bool,
    /// Towards the labels.
    pub outside: bool,
}

/// Place of the labels of an [`Axis`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LabelPlace {
    /// Next to the axis.
    #[default]
    Axis,
    /// At the edge of the plot area with the lowest values.
    Low,
    /// At the edge of the plot area with the highest values.
    High,
    /// There are none.
    None,
}

/// Whether a number format shows a date or a time.
pub fn is_date_format(code: &str) -> bool {
    let mut chars = code.chars();
    // Letters for years of other calendars, unless a number follows the code.
    let mut has_year = false;
    let mut has_digits = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => drop(chars.by_ref().find(|c| *c == '"')),
            '[' => drop(chars.by_ref().find(|c| *c == ']')),
            '\\' | '_' | '*' => drop(chars.next()),
            // Other values can look differently.
            ';' => break,
            'G' | 'g' if chars.as_str().to_ascii_lowercase().starts_with("eneral") => {
                has_digits = true;
            }
            'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' => return true,
            'e' | 'E' | 'g' | 'G' | 'b' | 'B' => has_year = true,
            '0' | '#' | '?' | '@' => has_digits = true,
            _ => {}
        }
    }
    has_year && !has_digits
}

#[cfg(test)]
mod tests {
    use super::is_date_format;

    #[test]
    fn letters_in_literals_do_not_make_a_date() {
        assert!(is_date_format("m/d/yyyy"));
        assert!(is_date_format("[$-40E]mmm\\-yy;@"));
        assert!(is_date_format("[$-411]ggge"));
        assert!(is_date_format("bbbb"));
        assert!(is_date_format("[$-de-DE;all]dd.mm.yy"));
        assert!(!is_date_format("0;yy"));
        for code in [
            "General",
            "0\\d",
            "#,##0\"days\"",
            "[Red]0.00",
            "0%",
            "0.0E+0",
            "[Blue]General",
            "0 g",
        ] {
            assert!(!is_date_format(code), "{code}");
        }
    }
}
