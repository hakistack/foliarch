//! Reader for the types of charts that are new in Office 2016
//! (`cx:chartSpace` in [MS-ODRAWXML]): histograms, Pareto charts, waterfalls,
//! funnels, box plots, treemaps and sunbursts.
//!
//! The file has the data and what the author chose. The calculations and the
//! places of things are those of Microsoft's help and of the charts of Excel
//! that it shows. LibreOffice only draws histograms.

use std::collections::BTreeMap;

use foliarch_core::chart::{
    Axes, Axis, AxisKind, Categories, Category, Chart, Crossing, DataLabels, Frame, GroupKind,
    LabelFit, LabelPlace, LabelPosition, Legend, Marker, Means, ParentNames, PointStyle, Series,
    SeriesGroup, Side, Span, Stacking, Symbol, Ticks, Title,
};
use foliarch_core::drawing::{Fill, Stroke};
use foliarch_core::word::{Color, Rgb, RunProps};
use roxmltree::Node;

use super::statistics::{Binning, Limit, Shown, Size, bins, spread};
use super::{
    CellData, MAX_POINTS, MAX_SERIES, MAX_VALUES, Point, Reader, children, default_run, degrees,
    is_general, label_position, number, turn,
};
use crate::docx::color::{self, changed};
use crate::docx::drawing::child;
use crate::docx::paint::style_fill;
use crate::docx::xml::{integer, is_on};

/// Formatting of a chart without a part for it, with what Excel writes to that
/// part. `phClr` stands for the colour of the series.
const STYLE: &str = r#"<cs:chartStyle xmlns:cs="http://schemas.microsoft.com/office/drawing/2012/chartStyle" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><cs:axisTitle><cs:fontRef idx="minor"><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></cs:fontRef><cs:defRPr sz="900"/></cs:axisTitle><cs:categoryAxis><cs:fontRef idx="minor"><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></cs:fontRef><cs:spPr><a:ln w="9525"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="15000"/><a:lumOff val="85000"/></a:schemeClr></a:solidFill></a:ln></cs:spPr><cs:defRPr sz="900"/></cs:categoryAxis><cs:chartArea><cs:spPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill><a:ln w="9525"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="15000"/><a:lumOff val="85000"/></a:schemeClr></a:solidFill></a:ln></cs:spPr></cs:chartArea><cs:dataLabel><cs:fontRef idx="minor"><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></cs:fontRef><cs:defRPr sz="900"/></cs:dataLabel><cs:dataPoint><cs:spPr><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></cs:spPr></cs:dataPoint><cs:dataPointLine><cs:spPr><a:ln w="28575"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></cs:spPr></cs:dataPointLine><cs:gridlineMajor><cs:spPr><a:ln w="9525"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="15000"/><a:lumOff val="85000"/></a:schemeClr></a:solidFill></a:ln></cs:spPr></cs:gridlineMajor><cs:gridlineMinor><cs:spPr><a:ln w="9525"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="15000"/><a:lumOff val="85000"/></a:schemeClr></a:solidFill></a:ln></cs:spPr></cs:gridlineMinor><cs:legend><cs:fontRef idx="minor"><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></cs:fontRef><cs:defRPr sz="900"/></cs:legend><cs:seriesLine><cs:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="D9D9D9"/></a:solidFill></a:ln></cs:spPr></cs:seriesLine><cs:title><cs:fontRef idx="minor"><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></cs:fontRef><cs:defRPr sz="1400"/></cs:title><cs:valueAxis><cs:fontRef idx="minor"><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></cs:fontRef><cs:defRPr sz="900"/></cs:valueAxis></cs:chartStyle>"#;

/// The parts of [`STYLE`] that differ in treemaps and sunbursts.
const PLAIN_PARTS: [&str; 2] = [
    r#"<cs:dataLabel><cs:fontRef idx="minor"><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></cs:fontRef>"#,
    r#"<cs:dataPoint><cs:spPr><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></cs:spPr></cs:dataPoint>"#,
];
const TREE_PARTS: [&str; 2] = [
    r#"<cs:dataLabel><cs:fontRef idx="minor"><a:schemeClr val="lt1"/></cs:fontRef>"#,
    r#"<cs:dataPoint><cs:spPr><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:ln w="19050"><a:solidFill><a:schemeClr val="lt1"/></a:solidFill></a:ln></cs:spPr></cs:dataPoint>"#,
];

/// What stands for the part with the style of a chart that has none.
pub(super) fn usual_style(root: Node) -> String {
    let is_tree = root
        .descendants()
        .any(|n| matches!(n.attribute("layoutId"), Some("treemap" | "sunburst")));
    let mut out = STYLE.to_owned();
    if is_tree {
        for (plain, own) in PLAIN_PARTS.iter().zip(TREE_PARTS) {
            out = out.replace(plain, own);
        }
    }
    out
}

/// Colours of a chart without a part for them.
pub(super) const COLORS: &str = r#"<cs:colorStyle xmlns:cs="http://schemas.microsoft.com/office/drawing/2012/chartStyle" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" meth="cycle"><a:schemeClr val="accent1"/><a:schemeClr val="accent2"/><a:schemeClr val="accent3"/><a:schemeClr val="accent4"/><a:schemeClr val="accent5"/><a:schemeClr val="accent6"/><cs:variation/><cs:variation><a:lumMod val="60000"/></cs:variation><cs:variation><a:lumMod val="80000"/><a:lumOff val="20000"/></cs:variation></cs:colorStyle>"#;

/// Width in twips of lines without one, as in shapes.
const LINE: f32 = 15.0;

/// How much of the colour of a series the lines of its boxes keep. The rest is
/// black.
const BOX_LINE: f32 = 0.8;

/// Diameter in twips of the points of a box plot.
const DOT: f32 = 75.0;

/// Width and height in twips of the cross at the mean of a box.
const MEAN: f32 = 135.0;

/// Most points that all boxes of a chart show.
const MAX_DOTS: usize = 20_000;

/// Most levels of categories.
const MAX_LEVELS: usize = 8;

/// Formatting of a chart that applies to all its parts.
#[derive(Clone, Copy)]
struct Looks<'a, 'i> {
    style: Node<'a, 'i>,
    colors: Node<'a, 'i>,
}

/// Formatting of a part of a chart.
struct Look {
    frame: Frame,
    text: RunProps,
}

/// Data of a series.
#[derive(Default)]
struct Data {
    categories: Option<Categories>,
    values: Vec<Option<f64>>,
    /// Number format of the values.
    format: String,
}

impl Data {
    fn known(&self) -> Vec<f64> {
        let known = self.values.iter().flatten().copied();
        known.filter(|v| v.is_finite()).collect()
    }
}

/// A series before its points are arranged.
struct Source<'a, 'i> {
    node: Node<'a, 'i>,
    /// Name; empty if there is none.
    name: String,
    /// Colour that it has by default.
    color: Rgb,
    data: Data,
}

/// The labels of a series and those of some points.
type Labels = (Option<DataLabels>, BTreeMap<usize, Option<DataLabels>>);

impl Source<'_, '_> {
    /// The child of `cx:layoutPr` with this name.
    fn option(&self, name: &str) -> Option<Node<'_, '_>> {
        child(child(self.node, "layoutPr")?, name)
    }

    /// Whether a part of the series is visible.
    fn shows(&self, name: &str, usual: bool) -> bool {
        let value = self.option("visibility").and_then(|n| n.attribute(name));
        value.map_or(usual, |value| is_on(Some(value)))
    }
}

impl Reader<'_> {
    /// Reads `cx:chartSpace`, given the parts with the style and the colours.
    pub fn extended_chart(&mut self, root: Node, style: Node, colors: Node) -> Option<Chart> {
        let node = child(root, "chart")?;
        let plot = child(node, "plotArea")?;
        let region = child(plot, "plotAreaRegion")?;
        self.report_unsupported(root, node, plot);
        self.text = self.usual_text();
        let looks = Looks { style, colors };
        if !matches!(colors.attribute("meth"), None | Some("cycle")) {
            let message = "the shades of the colour of a chart are not those of Office";
            self.approximated("docx.chart-colors", message);
        }
        if child(root, "fmtOvrs").is_some_and(|n| n.first_element_child().is_some()) {
            let message = "additional formatting for the data of a chart is ignored";
            self.approximated("docx.chart-format", message);
        }

        let area = self.look(looks, "chartArea", Rgb(0, 0, 0)).frame;
        let plot_area = self.look(looks, "plotArea", Rgb(0, 0, 0)).frame;
        let mut chart = Chart {
            frame: self.frame(root, area),
            plot: match child(region, "plotSurface") {
                Some(n) => self.frame(n, plot_area),
                None => plot_area,
            },
            title: child(node, "title")
                .and_then(|n| self.extended_title(n, looks, "title", "Chart Title", 0.0)),
            legend: child(node, "legend").map(|n| self.extended_legend(n, looks)),
            ..Default::default()
        };
        self.extended_data(root, plot, region, looks, &mut chart)
            .then_some(chart)
    }

    /// Reads the series and the axes. Returns whether there is any of them.
    fn extended_data(
        &mut self,
        root: Node,
        plot: Node,
        region: Node,
        looks: Looks,
        chart: &mut Chart,
    ) -> bool {
        let nodes = children(region, "series").enumerate();
        let mut nodes: Vec<(usize, Node)> = nodes
            .filter(|(_, n)| !n.attribute("hidden").is_some_and(|v| is_on(Some(v))))
            .collect();
        let layout = |n: Node| n.attribute("layoutId").unwrap_or_default().to_owned();
        let line = nodes.iter().position(|(_, n)| layout(*n) == "paretoLine");
        let line = line.map(|index| nodes.remove(index));
        let Some((_, first)) = nodes.first() else {
            return false;
        };
        let kind = layout(*first);
        if kind == "regionMap" {
            // The file has the outlines of the regions in a form that is not
            // documented.
            let message = "the map of a chart was left out";
            self.unsupported("docx.chart-map", message);
            return true;
        }
        let most = if kind == "boxWhisker" { MAX_SERIES } else { 1 };
        if nodes.len() > most {
            let message = format!("a chart of type {kind} only shows its first series");
            self.unsupported("docx.chart-data", message);
            nodes.truncate(most);
        }
        let sources = nodes.into_iter().map(|(order, node)| {
            let index = node.attribute("formatIdx").and_then(integer);
            let index = index.and_then(|v| usize::try_from(v).ok());
            let name = child(node, "tx").and_then(|n| self.linked_text(n));
            Source {
                node,
                name: name.unwrap_or_default(),
                color: self.palette_color(looks, index.unwrap_or(order)),
                data: self.data(root, node),
            }
        });
        let sources: Vec<Source> = sources.collect();
        let Some(source) = sources.first() else {
            return false;
        };
        match kind.as_str() {
            "clusteredColumn" => self.columns(plot, source, line, looks, chart),
            "waterfall" => self.waterfall(plot, source, looks, chart),
            "funnel" => self.funnel(plot, source, looks, chart),
            "boxWhisker" => self.boxes(plot, &sources, looks, chart),
            "treemap" | "sunburst" => self.tree(source, &kind, looks, chart),
            _ => {
                let message = format!("the data of a chart of type {kind} was dropped");
                self.unsupported("docx.chart-type", message);
                return false;
            }
        }
        true
    }

    // Formatting

    /// The formatting of a part of the chart, where `color` is the one of its
    /// series.
    fn look(&mut self, looks: Looks, part: &str, color: Rgb) -> Look {
        let node = child(looks.style, part);
        let properties = node.and_then(|n| child(n, "spPr"));
        let paint = |parent: Option<Node>| -> Option<Fill> {
            let mut fills = parent?.children();
            fills.find_map(|n| style_fill(n, color, self.colors))
        };
        let line = properties.and_then(|n| child(n, "ln"));
        let stroke = paint(line).and_then(|fill| {
            let width = line?.attribute("w").and_then(number);
            let width = width.map_or(LINE, |width| (width / 635.0) as f32);
            let color = fill.paint_color()?;
            (fill.opacity > 0.0).then(|| Stroke {
                opacity: fill.opacity,
                ..Stroke::solid(color, width.clamp(0.0, 1000.0))
            })
        });
        let auto = || {
            let n = node.and_then(|n| child(n, "fillRef"))?;
            let is_auto = child(n, "styleClr")?.attribute("val") == Some("auto");
            (is_auto && n.attribute("idx") != Some("0")).then(|| color.into())
        };
        let fill = paint(properties).or_else(auto);
        let list = properties.and_then(|n| child(n, "effectLst"));
        let halos = match list {
            Some(list) => self.effects(list, &self.colors.with_placeholder(color)),
            None => Vec::new(),
        };
        let mut text = self.run_props(node.and_then(|n| child(n, "defRPr")), &self.text);
        let own = node.and_then(|n| color::read(child(n, "fontRef")?, self.colors));
        text.color = own.map(Color::Rgb).or(text.color);
        Look {
            frame: Frame {
                fill,
                stroke,
                halos,
            },
            text,
        }
    }

    /// Colour of a series or of a group of points.
    fn palette_color(&self, looks: Looks, index: usize) -> Rgb {
        let colors = looks.colors.children();
        let colors: Vec<Rgb> = colors
            .filter_map(|n| Some(color::element(n, self.colors)?.0))
            .collect();
        let count = colors.len().max(1);
        let base = colors.get(index % count);
        let base = base.copied().unwrap_or(self.scheme("accent1"));
        let variations: Vec<Node> = children(looks.colors, "variation").collect();
        match variations.get(index / count % variations.len().max(1)) {
            Some(variation) => changed(base, *variation).0,
            None => base,
        }
    }

    /// Text formatting in `cx:txPr`. Excel repeats it for the first run, or for
    /// the end of an empty paragraph.
    fn own_text(&self, node: Node, base: &RunProps) -> RunProps {
        let Some(body) = child(node, "txPr") else {
            return base.clone();
        };
        let base = self.run_props(default_run(body), base);
        let own = child(body, "p").and_then(|p| {
            let mut parts = p.children();
            parts.find_map(|n| match n.tag_name().name() {
                "r" => child(n, "rPr"),
                "endParaRPr" => Some(n),
                _ => None,
            })
        });
        self.run_props(own, &base)
    }

    fn extended_title(
        &mut self,
        node: Node,
        looks: Looks,
        part: &str,
        automatic: &str,
        rotation: f32,
    ) -> Option<Title> {
        let base = self.look(looks, part, Rgb(0, 0, 0)).text;
        let source = child(node, "tx");
        let body = source.and_then(|n| child(n, "rich"));
        let body = body.or_else(|| child(node, "txPr"));
        let props = self.own_text(node, &base);
        let mut text: Vec<Vec<Span>> = Vec::new();
        if let Some(body) = body {
            let base = self.run_props(default_run(body), &base);
            let paragraphs = self.paragraphs(body, &base).into_iter();
            text.extend(paragraphs.map(|spans| spans.into_iter().map(|part| part.span).collect()));
        }
        let shown: String = text
            .iter()
            .flatten()
            .map(|span| span.text.as_str())
            .collect();
        // The text can come from a cell.
        let linked = source.and_then(|n| child(n, "txData"));
        let linked = linked.and_then(|n| self.linked_text(n));
        let linked = linked.filter(|text| !text.is_empty() && *text != shown);
        let replaced = linked.or_else(|| shown.is_empty().then(|| automatic.to_owned()));
        if let Some(replaced) = replaced {
            text = vec![vec![Span {
                text: replaced,
                props,
            }]];
        }
        if !matches!(node.attribute("pos"), None | Some("t")) && part == "title"
            || !matches!(node.attribute("align"), None | Some("ctr"))
        {
            let message = "a title of a chart is in the middle of its usual edge";
            self.approximated("docx.chart-title", message);
        }
        Some(Title {
            text,
            rotation: body.and_then(turn_if_set).unwrap_or(rotation),
            halos: self.title_halos(node),
            frame: self.frame(node, Frame::default()),
            position: None,
        })
    }

    fn extended_legend(&mut self, node: Node, looks: Looks) -> Legend {
        let text = self.look(looks, "legend", Rgb(0, 0, 0)).text;
        let side = match node.attribute("pos") {
            Some("l") => Side::Left,
            Some("t") => Side::Top,
            Some("b") => Side::Bottom,
            _ => Side::Right,
        };
        Legend {
            side,
            corner: side == Side::Right && node.attribute("align") == Some("min"),
            overlay: node.attribute("overlay").is_some_and(|v| is_on(Some(v))),
            frame: self.frame(node, Frame::default()),
            text: self.own_text(node, &text),
            ..Default::default()
        }
    }

    // Data

    /// Reads the data that a series refers to.
    fn data(&mut self, root: Node, series: Node) -> Data {
        let id = child(series, "dataId").and_then(|n| n.attribute("val"));
        let list = child(root, "chartData").into_iter();
        let mut list = list.flat_map(|n| children(n, "data"));
        let Some(node) = list.find(|n| n.attribute("id") == id) else {
            return Data::default();
        };
        let dimension = |kinds: &[&str]| {
            let mut parts = node.children().filter(Node::is_element);
            parts.find(|n| {
                n.attribute("type")
                    .is_some_and(|kind| kinds.contains(&kind))
            })
        };
        let categories = dimension(&["cat"]).map(|n| {
            let (levels, format) = self.levels_of(n);
            categories(levels, format)
        });
        let (mut levels, format) = match dimension(&["val", "size", "y"]) {
            Some(n) => self.levels_of(n),
            None => Default::default(),
        };
        // Text is not part of any calculation.
        let values = levels.pop().unwrap_or_default().into_iter();
        Data {
            categories,
            values: values
                .map(|point| match point {
                    Point::Number(value) => Some(value),
                    Point::Text(text) => number(&text),
                    Point::Empty => None,
                })
                .collect(),
            format,
        }
    }

    /// The points of a dimension, from the outermost level of categories to the
    /// innermost, and their number format.
    fn levels_of(&mut self, node: Node) -> (Vec<Vec<Point>>, String) {
        if let Some(data) = self.referred_cells(node) {
            let by_row = child(node, "f").and_then(|n| n.attribute("dir")) == Some("row");
            let format = data.format.clone().unwrap_or_default();
            let mut levels = levels(data, by_row);
            let more = levels.len().saturating_sub(MAX_LEVELS);
            if more > 0 {
                let message = "the categories of a chart have too many levels";
                self.unsupported("docx.chart-data", message);
                levels.drain(..more);
            }
            return (levels, format);
        }
        let mut format = String::new();
        let mut out = Vec::new();
        for level in children(node, "lvl").take(MAX_LEVELS) {
            let count = level.attribute("ptCount").and_then(integer).unwrap_or(0);
            let limit = MAX_POINTS.min(MAX_VALUES - self.values);
            let count = usize::try_from(count).unwrap_or(0);
            if count > limit {
                self.unsupported("docx.chart-data", "a chart has too many points");
            }
            let mut points = vec![Point::Empty; count.min(limit)];
            self.values += points.len();
            for n in children(level, "pt") {
                let index = n.attribute("idx").and_then(integer);
                let index = index.and_then(|v| usize::try_from(v).ok());
                let slot = index.and_then(|index| points.get_mut(index));
                if let (Some(slot), Some(text)) = (slot, n.text()) {
                    *slot = Point::Text(text.to_owned());
                }
            }
            if let Some(code) = level.attribute("formatCode") {
                code.clone_into(&mut format);
            }
            out.push(points);
        }
        // The innermost level comes first.
        out.reverse();
        (out, format)
    }

    // Series

    /// The part of a series that does not depend on its type.
    fn extended_series(
        &mut self,
        source: &Source,
        values: Vec<Option<f64>>,
        frame: Frame,
        labels: Labels,
    ) -> Series {
        let mut points = BTreeMap::new();
        for n in children(source.node, "dataPt") {
            let index = n.attribute("idx").and_then(integer);
            let index = index.and_then(|v| usize::try_from(v).ok());
            if let Some(index) = index.filter(|index| *index < values.len()) {
                let frame = self.frame(n, frame.clone());
                points.insert(index, plain(frame));
            }
        }
        Series {
            name: source.name.clone(),
            values,
            format: source.data.format.clone(),
            style: plain(frame),
            points,
            labels: labels.0,
            point_labels: labels.1,
            ..Default::default()
        }
    }

    /// Formatting of the points of a series.
    fn point_frame(&mut self, source: &Source, looks: Looks) -> Frame {
        let frame = self.look(looks, "dataPoint", source.color).frame;
        self.frame(source.node, frame)
    }

    /// Reads `cx:dataLabels`, which show the value or the name of the category
    /// unless they say what.
    fn extended_labels(
        &mut self,
        source: &Source,
        looks: Looks,
        by_name: bool,
        position: LabelPosition,
        format: &str,
    ) -> Labels {
        let Some(node) = child(source.node, "dataLabels") else {
            return Default::default();
        };
        let base = DataLabels {
            value: !by_name,
            category: by_name,
            separator: ", ".to_owned(),
            format: format.to_owned(),
            position: Some(position),
            props: self.look(looks, "dataLabel", source.color).text,
            ..Default::default()
        };
        let common = self.extended_label(node, &base);
        let mut points = BTreeMap::new();
        for n in node.children().filter(Node::is_element) {
            let label = match n.tag_name().name() {
                "dataLabel" => Some(self.extended_label(n, &common)),
                "dataLabelHidden" => None,
                _ => continue,
            };
            let index = n.attribute("idx").and_then(integer);
            if let Some(index) = index.and_then(|v| usize::try_from(v).ok()) {
                points.insert(index, label);
            }
        }
        (Some(common), points)
    }

    fn extended_label(&mut self, node: Node, base: &DataLabels) -> DataLabels {
        let shown = child(node, "visibility");
        let shows = |name, usual| match shown.and_then(|n| n.attribute(name)) {
            Some(value) => is_on(Some(value)),
            None => usual,
        };
        let separator = child(node, "separator").and_then(|n| n.text());
        let own = node.attribute("pos").and_then(label_position);
        DataLabels {
            value: shows("value", base.value),
            category: shows("categoryName", base.category),
            series: shows("seriesName", base.series),
            separator: separator.unwrap_or(&base.separator).to_owned(),
            format: own_format(node).unwrap_or(&base.format).to_owned(),
            position: own.or(base.position),
            props: self.own_text(node, &base.props),
            rotation: child(node, "txPr")
                .and_then(turn_if_set)
                .unwrap_or(base.rotation),
            frame: self.frame(node, base.frame.clone()),
            ..base.clone()
        }
    }

    /// Histograms, columns for the sums of categories, and Pareto charts, which
    /// sort them and have a line.
    fn columns(
        &mut self,
        plot: Node,
        source: &Source,
        line: Option<(usize, Node)>,
        looks: Looks,
        chart: &mut Chart,
    ) {
        let data = &source.data;
        let mut names = data.categories.clone().unwrap_or_default();
        let mut values = data.values.clone();
        let mut format = data.format.as_str();
        if let Some(n) = source.option("binning") {
            let bins = bins(&data.known(), &binning(n));
            (names.names, values) = bins
                .into_iter()
                .map(|(range, count)| (Category::Range(range), Some(count as f64)))
                .unzip();
            names.format.clone_from(&data.format);
            names.levels.clear();
            // The values are numbers of values.
            format = "";
        } else if source.option("aggregation").is_some() && !names.names.is_empty() {
            (names.names, values) = sums(&names.names, &values);
            names.levels.clear();
        }
        let mut shares = Vec::new();
        if line.is_some() {
            let count = values.len().max(names.names.len());
            names.names.resize(count, Category::default());
            let mut pairs: Vec<_> = names.names.drain(..).zip(values).collect();
            let size = |value: Option<f64>| value.filter(|v| v.is_finite()).unwrap_or(f64::MIN);
            pairs.sort_by(|a, b| size(b.1).total_cmp(&size(a.1)));
            (names.names, values) = pairs.into_iter().unzip();
            names.levels.clear();
            shares = cumulative(&values);
        }

        let frame = self.point_frame(source, looks);
        let labels = self.extended_labels(source, looks, false, LabelPosition::OutsideEnd, format);
        let mut series = self.extended_series(source, values, frame, labels);
        series.format = format.to_owned();
        let (x, y) = extended_axes(plot);
        let first = own_axis(plot, source.node).or(y.first().copied());
        let mut axes = Axes {
            x: self.extended_axis(x, "categoryAxis", looks, ""),
            y: self.extended_axis(first, "valueAxis", looks, format),
            categories: names,
        };
        chart
            .groups
            .push(group(column_kind(x, None), vec![series], 0));
        if let Some((order, node)) = line {
            let color = self.palette_color(looks, order);
            let look = self.look(looks, "dataPointLine", color).frame;
            let frame = Frame {
                fill: None,
                ..self.frame(node, look)
            };
            let kind = GroupKind::Line {
                stacking: Stacking::None,
                high_low: None,
                drop: None,
                up_down: None,
            };
            let series = Series {
                name: source.name.clone(),
                values: shares,
                style: plain(frame),
                ..Default::default()
            };
            chart.groups.push(group(kind, vec![series], 1));
            // The legend only has an entry for the columns.
            if let Some(legend) = &mut chart.legend {
                legend.hidden.insert(1);
            }
            let second = own_axis(plot, node).or(y.get(1).copied());
            let mut second = self.extended_axis(second, "valueAxis", looks, "0%");
            second.min = second.min.or(Some(0.0));
            second.max = second.max.or(Some(1.0));
            second.crossing = Crossing::Max;
            second.major_grid = None;
            let mut hidden = self.extended_axis(None, "categoryAxis", looks, "");
            hidden.kind = axes.x.kind;
            chart.axes.push(Axes {
                x: hidden,
                y: second,
                categories: axes.categories.clone(),
            });
        }
        axes.x.kind = AxisKind::Category { between: true };
        chart.axes.insert(0, axes);
    }

    /// Changes of a running total.
    fn waterfall(&mut self, plot: Node, source: &Source, looks: Looks, chart: &mut Chart) {
        let totals = source.option("subtotals").into_iter();
        let totals = totals.flat_map(|n| children(n, "idx"));
        let totals: Vec<usize> = totals
            .filter_map(|n| usize::try_from(integer(n.attribute("val")?)?).ok())
            .collect();
        let format = source.data.format.as_str();
        let labels = self.extended_labels(source, looks, false, LabelPosition::OutsideEnd, format);
        let kinds = ["Increase", "Decrease", "Total"];
        let mut series: Vec<Series> = Vec::new();
        for (index, name) in kinds.into_iter().enumerate() {
            // The kinds have colours as if they were series.
            let own = Source {
                node: source.node,
                name: name.to_owned(),
                color: self.palette_color(looks, index),
                data: Data::default(),
            };
            let frame = self.point_frame(&own, looks);
            let count = source.data.values.len();
            let mut own = self.extended_series(&own, vec![None; count], frame, labels.clone());
            own.format = format.to_owned();
            own.starts = vec![0.0; count];
            series.push(own);
        }
        let mut sum = 0.0;
        for (index, value) in source.data.values.iter().enumerate() {
            let Some(value) = value.filter(|v| v.is_finite()) else {
                continue;
            };
            let kind = match totals.contains(&index) {
                true => 2,
                false if value < 0.0 => 1,
                false => 0,
            };
            let start = if kind == 2 { 0.0 } else { sum };
            series[kind].values[index] = Some(value);
            series[kind].starts[index] = start;
            sum = start + value;
        }
        let (x, y) = extended_axes(plot);
        let connectors = self.look(looks, "seriesLine", source.color).frame.stroke;
        let connectors = connectors.filter(|_| source.shows("connectorLines", true));
        chart
            .groups
            .push(group(column_kind(x, connectors), series, 0));
        let mut axes = Axes {
            x: self.extended_axis(x, "categoryAxis", looks, ""),
            y: self.extended_axis(y.first().copied(), "valueAxis", looks, format),
            categories: source.data.categories.clone().unwrap_or_default(),
        };
        axes.x.kind = AxisKind::Category { between: true };
        chart.axes.push(axes);
    }

    /// Bars in the middle that are as long as their values.
    fn funnel(&mut self, plot: Node, source: &Source, looks: Looks, chart: &mut Chart) {
        let format = source.data.format.as_str();
        let values = source.data.values.clone();
        let frame = self.point_frame(source, looks);
        let labels = self.extended_labels(source, looks, false, LabelPosition::Center, format);
        let starts: Vec<f64> = values.iter().map(|v| v.unwrap_or(0.0) / -2.0).collect();
        let half = starts_reach(&starts);
        let mut series = self.extended_series(source, values, frame, labels);
        series.starts = starts;
        let (x, _) = extended_axes(plot);
        let mut kind = column_kind(x, None);
        if let GroupKind::Bar { horizontal, .. } = &mut kind {
            *horizontal = true;
        }
        chart.groups.push(group(kind, vec![series], 0));
        let mut axis = self.extended_axis(x, "categoryAxis", looks, "");
        axis.kind = AxisKind::Category { between: true };
        axis.reversed = true;
        axis.crossing = Crossing::Min;
        // Excel draws no line here, although the style has one.
        if x.is_none_or(|n| child(n, "spPr").is_none()) {
            axis.stroke = None;
        }
        let mut values = self.extended_axis(None, "valueAxis", looks, "");
        (values.min, values.max) = (Some(-half), Some(half));
        chart.axes.push(Axes {
            x: axis,
            y: values,
            categories: source.data.categories.clone().unwrap_or_default(),
        });
    }

    /// Box plots.
    fn boxes(&mut self, plot: Node, sources: &[Source], looks: Looks, chart: &mut Chart) {
        // Categories of all series, in the order in which they appear.
        let mut names: Vec<Category> = Vec::new();
        let mut known: BTreeMap<String, usize> = BTreeMap::new();
        let mut format = String::new();
        let mut places: Vec<Vec<usize>> = Vec::new();
        for source in sources {
            let own = source.data.categories.as_ref();
            if let Some(own) = own.filter(|own| !own.format.is_empty()) {
                format.clone_from(&own.format);
            }
            let own = own.map_or(&[][..], |own| &own.names);
            let place = own.iter().take(source.data.values.len()).map(|name| {
                *known.entry(key(name)).or_insert_with(|| {
                    names.push(name.clone());
                    names.len() - 1
                })
            });
            places.push(place.collect());
        }
        let count = names.len().max(1);
        let mut dots = 0;
        let mut all = Vec::new();
        for (source, places) in sources.iter().zip(places) {
            let shown = Shown {
                inclusive: source
                    .option("statistics")
                    .and_then(|n| n.attribute("quartileMethod"))
                    == Some("inclusive"),
                outliers: source.shows("outliers", true),
                others: source.shows("nonoutliers", false),
            };
            let mut values: Vec<Vec<f64>> = vec![Vec::new(); count];
            for (index, value) in source.data.values.iter().enumerate() {
                let place = places.get(index).copied().unwrap_or(0);
                if let Some(value) = value.filter(|v| v.is_finite()) {
                    values[place].push(value);
                }
            }
            let spreads = values.into_iter().map(|values| spread(values, shown));
            let mut spreads: Vec<_> = spreads.collect();
            for spread in spreads.iter_mut().flatten() {
                spread.points.truncate(MAX_DOTS - dots);
                dots += spread.points.len();
            }

            let mut frame = self.point_frame(source, looks);
            let base = frame.fill.as_ref().and_then(Fill::paint_color);
            let dark = base.unwrap_or(source.color).mix(Rgb(0, 0, 0), BOX_LINE);
            let properties = child(source.node, "spPr");
            let stroke = self.stroke(properties, Some(Stroke::solid(dark, LINE)));
            frame.stroke = stroke;
            let format = source.data.format.as_str();
            let labels = self.extended_labels(source, looks, false, LabelPosition::Right, format);
            let medians = spreads
                .iter()
                .map(|spread| Some(spread.as_ref()?.quartiles[1]));
            let medians = medians.collect();
            let mut series = self.extended_series(source, medians, frame.clone(), labels);
            series.style.marker = Some(Marker {
                symbol: Symbol::Circle,
                size: DOT,
                frame,
            });
            let mean = Marker {
                symbol: Symbol::Cross,
                size: MEAN,
                frame: Frame {
                    stroke,
                    ..Default::default()
                },
            };
            series.means = Means {
                marker: source.shows("meanMarker", true).then_some(mean),
                line: stroke.filter(|_| source.shows("meanLine", false)),
            };
            series.spreads = spreads;
            all.push(series);
        }
        if dots == MAX_DOTS {
            self.unsupported("docx.chart-data", "a chart has too many points");
        }
        let (x, y) = extended_axes(plot);
        let gap = gap(x);
        let format = sources.first().map_or("", |source| &source.data.format);
        let mut axes = Axes {
            x: self.extended_axis(x, "categoryAxis", looks, ""),
            y: self.extended_axis(y.first().copied(), "valueAxis", looks, format),
            categories: Categories {
                names,
                ..Default::default()
            },
        };
        axes.x.kind = AxisKind::Category { between: true };
        chart.groups.push(group(GroupKind::Boxes { gap }, all, 0));
        chart.axes.push(axes);
    }

    /// Treemaps and sunbursts.
    fn tree(&mut self, source: &Source, kind: &str, looks: Looks, chart: &mut Chart) {
        let kind = match kind {
            "sunburst" => GroupKind::Sunburst,
            _ => GroupKind::Treemap {
                parents: match source
                    .option("parentLabelLayout")
                    .and_then(|n| n.attribute("val"))
                {
                    Some("banner") => ParentNames::Banner(self.banner(looks).into()),
                    Some("overlapping") => ParentNames::Inside,
                    _ => ParentNames::None,
                },
            },
        };
        let is_formatted = |n: &Node| child(*n, "spPr").is_some();
        if children(source.node, "dataPt").any(|n| is_formatted(&n)) {
            let message = "parts of a treemap or sunburst have the colours of their groups";
            self.approximated("docx.chart-format", message);
        }
        let categories = source.data.categories.clone().unwrap_or_default();
        let values = source.data.values.clone();
        let format = source.data.format.as_str();
        let labels = self.extended_labels(source, looks, true, LabelPosition::Center, format);
        let labels = (labels.0, BTreeMap::new());
        let mut points = BTreeMap::new();
        let starts = categories.levels.last();
        for index in 0..values.len() {
            let group_index = match starts {
                Some(level) => {
                    let after = level.partition_point(|(start, _)| *start <= index);
                    after.saturating_sub(1)
                }
                None => index,
            };
            let own = Source {
                node: source.node,
                name: String::new(),
                color: self.palette_color(looks, group_index),
                data: Data::default(),
            };
            points.insert(index, plain(self.point_frame(&own, looks)));
        }
        let series = Series {
            points,
            ..self.extended_series(source, values, Frame::default(), labels)
        };
        chart.groups.push(group(kind, vec![series], 0));
        chart.axes.push(Axes {
            categories,
            ..Default::default()
        });
    }

    /// Formatting of the strips above the groups of a treemap. Its style has it
    /// in the place of the titles of axes, which it lacks.
    fn banner(&mut self, looks: Looks) -> Frame {
        let own = self.look(looks, "axisTitle", Rgb(0, 0, 0)).frame;
        Frame {
            fill: own.fill.or(Some(Rgb(166, 166, 166).into())),
            stroke: own.stroke.or(Some(Stroke::solid(self.scheme("bg1"), 30.0))),
            halos: own.halos,
        }
    }

    // Axes

    /// Reads `cx:axis`; `source` is the number format of the data.
    fn extended_axis(
        &mut self,
        node: Option<Node>,
        part: &str,
        looks: Looks,
        source: &str,
    ) -> Axis {
        let Some(node) = node else {
            return Axis {
                hidden: true,
                ..Default::default()
            };
        };
        let is_x = part == "categoryAxis";
        let look = self.look(looks, part, Rgb(0, 0, 0));
        let scaling = child(node, "valScaling");
        let limit = |name| scaling.and_then(|n| number(n.attribute(name)?));
        let mut grid = |name, part| {
            let n = child(node, name)?;
            let usual = self.look(looks, part, Rgb(0, 0, 0)).frame.stroke;
            self.stroke(child(n, "spPr"), usual)
        };
        let major_grid = grid("majorGridlines", "gridlineMajor");
        let minor_grid = grid("minorGridlines", "gridlineMinor");
        let ticks = |name| {
            let kind = child(node, name).and_then(|n| n.attribute("type"));
            Ticks {
                inside: matches!(kind, Some("in" | "cross")),
                outside: matches!(kind, Some("out" | "cross")),
            }
        };
        let unit = child(node, "units").and_then(|n| n.attribute("unit"));
        if !matches!(unit, None | Some("percentage")) {
            let message = "values on an axis are written in full instead of in larger units";
            self.approximated("docx.chart-display-units", message);
        }
        let usual = if unit == Some("percentage") {
            "0%"
        } else {
            source
        };
        Axis {
            hidden: node.attribute("hidden").is_some_and(|v| is_on(Some(v))),
            min: limit("min"),
            max: limit("max"),
            major: limit("majorUnit").filter(|v| *v > 0.0),
            minor: limit("minorUnit").filter(|v| *v > 0.0),
            major_ticks: ticks("majorTickMarks"),
            minor_ticks: ticks("minorTickMarks"),
            major_grid,
            minor_grid,
            labels: match child(node, "tickLabels") {
                // Next to the axis, they would cover negative values.
                Some(_) if is_x => LabelPlace::Low,
                Some(_) => LabelPlace::Axis,
                None => LabelPlace::None,
            },
            format: own_format(node).unwrap_or(usual).to_owned(),
            text: self.own_text(node, &look.text),
            fit: if is_x {
                LabelFit::Shorten
            } else {
                LabelFit::Wrap
            },
            rotation: child(node, "txPr")
                .and_then(turn_if_set)
                .filter(|degrees| (-90.0..=90.0).contains(degrees)),
            stroke: self.stroke(child(node, "spPr"), look.frame.stroke),
            title: child(node, "title").and_then(|n| {
                let rotation = if is_x { 0.0 } else { -90.0 };
                self.extended_title(n, looks, "axisTitle", "Axis Title", rotation)
            }),
            ..Default::default()
        }
    }
}

fn plain(frame: Frame) -> PointStyle {
    PointStyle {
        frame,
        ..Default::default()
    }
}

fn group(kind: GroupKind, series: Vec<Series>, axes: usize) -> SeriesGroup {
    SeriesGroup {
        kind,
        axes,
        series,
        varied: false,
        first_in_front: false,
    }
}

/// The turn of a text body, if the file has any.
fn turn_if_set(body: Node) -> Option<f32> {
    degrees(body)?;
    turn(body)
}

/// The number format of a part, unless it is that of the data.
fn own_format<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let node = child(node, "numFmt")?;
    let is_linked = node
        .attribute("sourceLinked")
        .is_some_and(|v| is_on(Some(v)));
    let code = node.attribute("formatCode")?;
    (!is_linked && !is_general(code)).then_some(code)
}

/// The axis of categories, and those of values in the order of the file.
fn extended_axes<'a, 'i>(plot: Node<'a, 'i>) -> (Option<Node<'a, 'i>>, Vec<Node<'a, 'i>>) {
    let with =
        |name: &'static str| children(plot, "axis").filter(move |n| child(*n, name).is_some());
    (with("catScaling").next(), with("valScaling").collect())
}

/// The axis of values that a series names.
fn own_axis<'a, 'i>(plot: Node<'a, 'i>, series: Node) -> Option<Node<'a, 'i>> {
    let ids: Vec<&str> = children(series, "axisId")
        .filter_map(|n| n.attribute("val"))
        .collect();
    let (_, axes) = extended_axes(plot);
    axes.into_iter()
        .find(|n| n.attribute("id").is_some_and(|id| ids.contains(&id)))
}

/// Space between categories as a fraction of the width of their content.
fn gap(axis: Option<Node>) -> f32 {
    // Excel leaves a thin line free even between columns without a gap.
    const LEAST: f64 = 0.02;
    let gap = axis.and_then(|n| number(child(n, "catScaling")?.attribute("gapWidth")?));
    gap.unwrap_or(1.0).clamp(LEAST, 5.0) as f32
}

fn column_kind(axis: Option<Node>, connectors: Option<Stroke>) -> GroupKind {
    GroupKind::Bar {
        horizontal: false,
        stacking: Stacking::None,
        gap: gap(axis),
        overlap: 1.0,
        connectors,
        deep: false,
    }
}

fn starts_reach(starts: &[f64]) -> f64 {
    let most = starts.iter().map(|v| v.abs()).filter(|v| v.is_finite());
    most.fold(0.0, f64::max)
}

fn binning(node: Node) -> Binning {
    let limit = |name| match node.attribute(name)? {
        "auto" => Some(Limit::Automatic),
        value => number(value).map(Limit::At),
    };
    // The schema has text here, but other elements have an attribute.
    let own = |name| {
        let n = child(node, name)?;
        number(n.attribute("val").or(n.text())?)
    };
    let size = match (own("binSize"), own("binCount")) {
        (Some(width), _) => Size::Width(width),
        (None, Some(count)) => Size::Count(count.clamp(1.0, 1e6) as usize),
        _ => Size::Automatic,
    };
    Binning {
        size,
        underflow: limit("underflow"),
        overflow: limit("overflow"),
        left_closed: node.attribute("intervalClosed") == Some("l"),
    }
}

/// Text that is the same for equal names.
fn key(name: &Category) -> String {
    match name {
        Category::Text(text) => text.clone(),
        Category::Number(value) => value.to_string(),
        Category::Range(range) => format!("{range:?}"),
    }
}

/// Sums of the values with the same name, in the order in which names appear.
fn sums(names: &[Category], values: &[Option<f64>]) -> (Vec<Category>, Vec<Option<f64>>) {
    let mut out: (Vec<Category>, Vec<Option<f64>>) = Default::default();
    let mut places: BTreeMap<String, usize> = BTreeMap::new();
    for (index, value) in values.iter().enumerate() {
        let name = names.get(index).cloned().unwrap_or_default();
        let place = *places.entry(key(&name)).or_insert_with(|| {
            out.0.push(name);
            out.1.push(None);
            out.0.len() - 1
        });
        if let Some(value) = value.filter(|v| v.is_finite()) {
            *out.1[place].get_or_insert(0.0) += value;
        }
    }
    out
}

/// The share of all values up to each one.
fn cumulative(values: &[Option<f64>]) -> Vec<Option<f64>> {
    let total: f64 = values.iter().flatten().sum();
    let mut sum = 0.0;
    values
        .iter()
        .map(|value| {
            sum += value.unwrap_or(0.0);
            let share = sum / total;
            share.is_finite().then_some(share)
        })
        .collect()
}

/// Cells of categories, by level from the outermost to the innermost.
fn levels(data: CellData, by_row: bool) -> Vec<Vec<Point>> {
    let width = data.width.max(1);
    let rows = data.points.chunks(width);
    if by_row {
        return rows.map(<[Point]>::to_vec).collect();
    }
    let mut out = vec![Vec::new(); width];
    for row in rows {
        for (column, point) in out.iter_mut().zip(row) {
            column.push(point.clone());
        }
    }
    out
}

/// Names of points in groups. An empty cell continues the group above it
/// unless a new group of an outer level starts there.
fn categories(mut levels: Vec<Vec<Point>>, format: String) -> Categories {
    let names = levels.pop().unwrap_or_default();
    let mut starts = vec![false; names.len()];
    if let Some(first) = starts.first_mut() {
        *first = true;
    }
    let mut groups = Vec::new();
    for level in levels {
        let mut own: Vec<(usize, String)> = Vec::new();
        for (index, starts) in starts.iter_mut().enumerate() {
            let text = match level.get(index) {
                Some(Point::Text(text)) => text.clone(),
                Some(Point::Number(value)) => value.to_string(),
                Some(Point::Empty) | None => String::new(),
            };
            let is_other = own.last().is_none_or(|(_, last)| *last != text);
            if *starts || (!text.is_empty() && is_other) {
                *starts = true;
                own.push((index, text));
            }
        }
        groups.push(own);
    }
    groups.reverse();
    Categories {
        names: names
            .into_iter()
            .map(|point| match point {
                Point::Empty => Category::default(),
                Point::Number(value) => Category::Number(value),
                Point::Text(text) => Category::Text(text),
            })
            .collect(),
        format,
        levels: groups,
    }
}
