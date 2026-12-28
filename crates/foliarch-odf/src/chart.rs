//! Reader for charts.
//!
//! Defaults are those of the charts of LibreOffice, from which its importer in
//! `xmloff/source/chart/` starts (MPL-2.0).

mod series;

use foliarch_core::chart::{
    Axes, Axis, AxisKind, Blanks, Categories, Category, Chart, Crossing, DateUnit, DateUnits,
    Frame, GroupKind, LabelFit, LabelPlace, Legend, Marker, PlotPosition, Region, SecondPlot,
    SeriesGroup, Side, Span, Stacking, Symbol, Ticks, Title, UpDownBars, View, is_date_format,
};
use foliarch_core::drawing::Stroke;
use foliarch_core::word::{Rgb, RunProps};
use foliarch_core::{DiagnosticKind, Diagnostics, Result, Twips};
use roxmltree::Node;

use crate::graphic::{Files, GRAPHIC, Look};
use crate::number::code;
use crate::source::{Data, OwnTable, Point, Source, areas};
use crate::style::{Chain, Styles, lists};
use crate::text::{Content, paragraphs, pieces};
use crate::xml::{child, children, get, is, is_true, length, local, number, points};

const PROPERTIES: &str = "style:chart-properties";
const FONT: &str = "Liberation Sans";
/// Sizes of titles and of all other text.
const TITLE_SIZE: Twips = Twips(260);
const TEXT_SIZE: Twips = Twips(200);
/// Interior of what has a fill but no colour, and of points.
const GRAY: Rgb = Rgb(0xD9, 0xD9, 0xD9);
const WHITE: Rgb = Rgb(255, 255, 255);
const BLACK: Rgb = Rgb(0, 0, 0);
/// Most series in a chart.
const MAX_SERIES: usize = 255;
/// Most levels of categories.
const MAX_LEVELS: usize = 8;

/// What a chart is read with.
pub(crate) struct Context<'a, 'f> {
    /// Folder of its files.
    pub base: &'a str,
    pub source: Source<'a>,
    /// Index of the sheet that it is on.
    pub sheet: usize,
    pub files: &'a mut Files<'f>,
    pub diagnostics: &'a mut Diagnostics,
}

struct Reader<'a, 'f, 'd, 'x> {
    context: Context<'a, 'f>,
    styles: &'a Styles<'d, 'x>,
    own: OwnTable,
    /// Whether all data are in that table.
    is_closed: bool,
    /// Style of the plot area, which also has defaults for the series.
    plot: Chain<'d, 'x>,
    /// Width and height in points.
    size: [f64; 2],
    /// Whether hidden cells do not count.
    visible_only: bool,
    /// How many more points can have a colour of their own.
    points_left: usize,
}

/// Reads the chart in a document with the root `content`. `styles` is the root
/// of its other part. There is none if the document is not a chart, or one of
/// a type that is not known.
pub(crate) fn read<'d, 'x: 'd>(
    content: Node<'d, 'x>,
    styles: Option<Node<'d, 'x>>,
    context: Context,
) -> Result<Option<Chart>> {
    const SHARED: &[&str] = &["office:font-face-decls", "office:styles"];
    const OWN: &[&str] = &["office:font-face-decls", "office:automatic-styles"];
    let body = child(content, "office:body").and_then(|n| child(n, "office:chart"));
    let Some(chart) = body.and_then(|n| child(n, "chart:chart")) else {
        return Ok(None);
    };
    let Some(plot) = child(chart, "chart:plot-area") else {
        return Ok(None);
    };
    let common = lists(styles.unwrap_or(content), SHARED);
    let styles = Styles::read(common.chain(lists(content, OWN)));
    let own = styles.chain("chart", get(plot, "chart:style-name"));
    let side = |name| get(chart, name).and_then(points).filter(|v| *v > 0.0);
    let own_data = OwnTable::read(chart);
    let mut reader = Reader {
        context,
        // `SchXMLChartContext::endFastElement`
        is_closed: !own_data.is_empty()
            && match get(chart, "xlink:href").unwrap_or_default() {
                "" => areas(plot, "table:cell-range-address").is_none(),
                address => address != "..",
            },
        own: own_data,
        size: [
            side("svg:width").unwrap_or(453.5),
            side("svg:height").unwrap_or(255.1),
        ],
        visible_only: own.get(PROPERTIES, "chart:include-hidden-cells") == Some("false"),
        points_left: series::MAX_POINTS,
        plot: own,
        styles: &styles,
    };
    // The versions before 1.2 have no positions of axes.
    let version = get(content, "office:version").unwrap_or_default();
    reader.chart(chart, plot, version)
}

/// Name of a type of chart such as `chart:bar`, and nothing for others.
fn class<'x>(n: Node<'x, '_>) -> Option<&'x str> {
    get(n, "chart:class")?.strip_prefix("chart:")
}

impl<'a, 'd: 'a, 'x: 'd> Reader<'a, '_, 'd, 'x> {
    fn report(&mut self, kind: DiagnosticKind, code: &'static str, message: &str) {
        self.context.diagnostics.report(kind, code, message);
    }

    fn approximated(&mut self, message: &str) {
        self.report(DiagnosticKind::Approximated, "odf.chart", message);
    }

    fn dropped(&mut self, message: &str) {
        self.report(DiagnosticKind::Unsupported, "odf.chart", message);
    }

    fn style(&self, n: Node<'d, 'x>) -> Chain<'d, 'x> {
        self.styles.chain("chart", get(n, "chart:style-name"))
    }

    fn plot_property(&self, name: &str) -> Option<&'d str> {
        self.plot.get(PROPERTIES, name)
    }

    fn look(&self, chain: &Chain<'d, 'x>) -> Look<'a, 'd, 'x> {
        Look {
            styles: self.styles,
            chain: chain.clone(),
            kind: GRAPHIC,
            base: self.context.base,
        }
    }

    fn stroke(&mut self, chain: &Chain<'d, 'x>, is_drawn: bool) -> Option<Stroke> {
        self.look(chain).stroke(is_drawn)
    }

    /// Interior and outline of a style. Without a word about the interior, it
    /// has the colour `fill`, if any.
    fn frame(&mut self, chain: &Chain<'d, 'x>, fill: Option<Rgb>, line: bool) -> Result<Frame> {
        let look = self.look(chain);
        let has_fill = fill.is_some() || look.get("draw:fill").is_some();
        let context = &mut self.context;
        Ok(Frame {
            fill: match has_fill {
                true => {
                    let usual = fill.unwrap_or(GRAY);
                    look.fill(usual, context.files, context.diagnostics)?
                }
                false => None,
            },
            stroke: look.stroke(line),
            halos: look.halos(),
        })
    }

    fn text(&self, chain: &Chain<'d, 'x>, size: Twips) -> RunProps {
        let mut out = RunProps {
            font: Some(FONT.to_owned()),
            size: Some(size),
            size_complex: Some(size),
            ..Default::default()
        };
        out.overlay(&self.styles.run_props(chain));
        out
    }

    /// Top left corner of an element that was moved, in fractions of the chart.
    fn position(&self, n: Node, chain: &Chain<'d, 'x>) -> Option<[f32; 2]> {
        if is_true(chain.get(PROPERTIES, "chart:auto-position")) {
            return None;
        }
        self.corner(n)
    }

    fn corner(&self, n: Node) -> Option<[f32; 2]> {
        let side = |name, i: usize| {
            let part = get(n, name).and_then(points)? / self.size[i];
            Some(part.clamp(0.0, 1.0) as f32)
        };
        Some([side("svg:x", 0)?, side("svg:y", 1)?])
    }

    /// The cells of areas in the document or in the chart itself.
    fn data(&self, areas: &str) -> Option<Data> {
        let context = &self.context;
        let data = self.own.area(areas);
        if self.is_closed {
            return data;
        }
        data.or_else(|| {
            let source = &context.source;
            source.read(areas, context.sheet, self.visible_only)
        })
    }

    fn chart(
        &mut self,
        chart: Node<'d, 'x>,
        plot: Node<'d, 'x>,
        version: &str,
    ) -> Result<Option<Chart>> {
        let own = self.style(chart);
        let mut out = Chart {
            frame: self.frame(&own, Some(WHITE), false)?,
            blanks: match self.plot_property("chart:treat-empty-cells") {
                Some("use-zero") => Blanks::Zero,
                Some("ignore") => Blanks::Span,
                Some(_) => Blanks::Gap,
                None if class(chart) == Some("area") => Blanks::Zero,
                None => Blanks::Gap,
            },
            ..Default::default()
        };
        for (name, slot) in [
            ("chart:title", &mut out.title),
            ("chart:subtitle", &mut out.subtitle),
        ] {
            *slot = match child(chart, name) {
                Some(n) => self.title(n)?,
                None => None,
            };
        }
        self.axes(plot, &mut out)?;
        if !self.groups(chart, plot, &mut out)? {
            return Ok(None);
        }
        self.finish_axes(plot, &mut out, version);
        let mut hidden = 0;
        let mut index = 0;
        if let Some(n) = child(chart, "chart:legend") {
            let mut legend = self.legend(n)?;
            for n in children(Some(plot), "chart:series") {
                if is_true(get(n, "loext:hide-legend")) {
                    legend.hidden.insert(index);
                    hidden += 1;
                }
                index += 1;
            }
            if hidden < index {
                out.legend = Some(legend);
            }
        }

        let is_pie = matches!(
            out.groups.first().map(|group| &group.kind),
            Some(GroupKind::Pie { .. } | GroupKind::Doughnut { .. })
        );
        if !is_pie && let Some(wall) = child(plot, "chart:wall") {
            let own = self.style(wall);
            out.plot = self.frame(&own, Some(GRAY), false)?;
        }
        out.position = self.plot_position(plot, is_pie);
        if let Some(position) = out.position.as_mut().filter(|_| is_pie) {
            grow(&mut position.region, &out.groups[0]);
        }
        out.view = self.view(plot, &out)?;
        out.tight = out.view.is_some();
        if child(chart, "table:shapes").is_some_and(|n| n.has_children()) {
            self.dropped("shapes on top of a chart were dropped");
        }
        if child(plot, "chart:data-table").is_some() || child(chart, "chart:data-table").is_some() {
            self.dropped("the data table of a chart was dropped");
        }
        Ok(Some(out))
    }

    fn plot_position(&self, plot: Node, is_pie: bool) -> Option<PlotPosition> {
        let is_automatic = |name| is_true(self.plot_property(name));
        if is_automatic("chart:auto-position") || is_automatic("chart:auto-size") {
            return None;
        }
        let inside = plot
            .children()
            .find(|n| is(*n, "chart:coordinate-region") || is(*n, "loext:coordinate-region"));
        let n = inside.unwrap_or(plot);
        let [x, y] = self.corner(n)?;
        let side = |name, i: usize| {
            let part = get(n, name).and_then(points)? / self.size[i];
            (part > 0.0).then_some(part.min(1.0) as f32)
        };
        Some(PlotPosition {
            region: Region {
                x,
                y,
                width: side("svg:width", 0)?,
                height: side("svg:height", 1)?,
            },
            with_labels: inside.is_none() && !is_pie,
        })
    }

    fn view(&mut self, plot: Node<'d, 'x>, chart: &Chart) -> Result<Option<View>> {
        if !is_true(self.plot_property("chart:three-dimensional")) {
            return Ok(None);
        }
        let is_solid = |group: &SeriesGroup| {
            matches!(
                group.kind,
                GroupKind::Bar { .. } | GroupKind::Pie { second: None, .. }
            )
        };
        if !chart.groups.iter().all(is_solid) {
            self.approximated("a three-dimensional chart is drawn flat");
            return Ok(None);
        }
        let is_pie = matches!(chart.groups[0].kind, GroupKind::Pie { .. });
        self.approximated("a three-dimensional chart is seen from the usual direction");
        let floor = match child(plot, "chart:floor") {
            Some(n) => {
                let own = self.style(n);
                self.frame(&own, Some(GRAY), false)?
            }
            None => Frame::default(),
        };
        Ok(Some(View {
            elevation: if is_pie { 30.0 } else { 15.0 },
            turn: if is_pie { 0.0 } else { 20.0 },
            oblique: !is_pie,
            distance: None,
            floor,
        }))
    }

    fn title(&mut self, n: Node<'d, 'x>) -> Result<Option<Title>> {
        let own = self.style(n);
        let base = self.text(&own, TITLE_SIZE);
        let mut lines: Vec<Vec<Span>> = Vec::new();
        for n in paragraphs(n) {
            let mut line = Vec::new();
            for piece in pieces(n, false) {
                let mut props = base.clone();
                if let Some(name) = piece.style {
                    let style = self.styles.chain("text", Some(name)).without_default();
                    props.overlay(&self.styles.run_props(&style));
                }
                let text = match piece.content {
                    Content::Text(text) => text,
                    Content::Field(field) => field.stored,
                    Content::Tab => " ".to_owned(),
                    Content::Line => {
                        lines.push(std::mem::take(&mut line));
                        continue;
                    }
                };
                // Line feeds in the text itself count, too.
                for (i, text) in text.split('\n').enumerate() {
                    if i > 0 {
                        lines.push(std::mem::take(&mut line));
                    }
                    line.push(Span {
                        text: text.to_owned(),
                        props: props.clone(),
                    });
                }
            }
            lines.push(line);
        }
        let mut spans = lines.iter().flatten();
        if spans.all(|span| span.text.is_empty()) {
            return Ok(None);
        }
        Ok(Some(Title {
            text: lines,
            rotation: -rotation(&own).unwrap_or(0.0),
            halos: Vec::new(),
            frame: self.frame(&own, None, false)?,
            position: self.position(n, &own),
        }))
    }

    fn legend(&mut self, n: Node<'d, 'x>) -> Result<Legend> {
        let own = self.style(n);
        let place = get(n, "chart:legend-position").unwrap_or("end");
        let expansion = get(n, "style:legend-expansion");
        let side = |name, i: usize| {
            let part = get(n, name).and_then(points)? / self.size[i];
            (part > 0.0).then_some(part.min(1.0) as f32)
        };
        let size = || Some([side("loext:width", 0)?, side("loext:height", 1)?]);
        Ok(Legend {
            side: match place {
                "start" | "top-start" | "bottom-start" => Side::Left,
                "top" => Side::Top,
                "bottom" => Side::Bottom,
                _ => Side::Right,
            },
            corner: matches!(place, "top-start" | "top-end"),
            position: self.position(n, &own),
            size: (expansion == Some("custom")).then(size).flatten(),
            overlay: is_true(get(n, "loext:overlay")),
            frame: self.frame(&own, None, true)?,
            text: self.text(&own, TEXT_SIZE),
            hidden: Default::default(),
        })
    }

    // Axes

    /// Reads the primary axes and, if there are any, the secondary ones.
    fn axes(&mut self, plot: Node<'d, 'x>, chart: &mut Chart) -> Result<()> {
        let mut nodes: [[Option<Node>; 2]; 2] = [[None; 2]; 2];
        for n in children(Some(plot), "chart:axis") {
            let name = get(n, "chart:name").unwrap_or_default();
            let dimension = match get(n, "chart:dimension") {
                Some("x") => 0,
                Some("y") => 1,
                _ => continue,
            };
            let set = &mut nodes[usize::from(name.starts_with("secondary"))][dimension];
            *set = set.or(Some(n));
        }
        let is_across = is_true(self.plot_property("chart:vertical"));
        let mut attached = children(Some(plot), "chart:series");
        let is_used = attached.any(|n| {
            get(n, "chart:attached-axis").is_some_and(|name| name.starts_with("secondary"))
        });
        let has_second = is_used || nodes[1].iter().any(Option::is_some);
        for own in &nodes[..1 + usize::from(has_second)] {
            let set = Axes {
                x: self.axis(own[0], is_across)?,
                y: self.axis(own[1], !is_across)?,
                categories: Categories::default(),
            };
            chart.axes.push(set);
        }
        if let [first, second] = &mut chart.axes[..]
            && nodes[1][0].is_none()
        {
            // The series still have the positions of the primary axis.
            second.x = Axis {
                hidden: true,
                major_grid: None,
                minor_grid: None,
                title: None,
                ..first.x.clone()
            };
        }
        let list = nodes.iter().flatten().flatten();
        let mut list = list.filter_map(|n| child(*n, "chart:categories"));
        if let Some(areas) = list.find_map(|n| areas(n, "table:cell-range-address")) {
            let categories = self.categories(areas);
            for set in &mut chart.axes {
                set.categories.clone_from(&categories);
            }
        } else if let Some((_, data)) = self.own.column(0)
            && !children(Some(plot), "chart:series").any(|n| {
                // Those with an address have numbers if they lack categories.
                let address = areas(n, "chart:values-cell-range-address");
                let is_elsewhere = address.is_some_and(|areas| self.own.area(areas).is_none());
                (is_elsewhere && !self.is_closed) || child(n, "chart:domain").is_some()
            })
        {
            for set in &mut chart.axes {
                set.categories = names(&data);
            }
        }
        Ok(())
    }

    fn axis(&mut self, node: Option<Node<'d, 'x>>, is_upright: bool) -> Result<Axis> {
        let Some(n) = node else {
            return Ok(Axis {
                hidden: true,
                ..Default::default()
            });
        };
        let own = self.style(n);
        let property = |name| own.get(PROPERTIES, name);
        let value = |name| {
            let value: Option<f64> = property(name).and_then(|v| v.trim().parse().ok());
            value.filter(|v| v.is_finite())
        };
        let is_set = |name| is_true(property(name));
        let ticks = |inner, outer, usual| Ticks {
            inside: is_set(inner),
            outside: property(outer).map_or(usual, |v| v == "true"),
        };
        let mut grids = [None; 2];
        for n in children(Some(n), "chart:grid") {
            let kind = usize::from(get(n, "chart:class") == Some("minor"));
            let style = self.style(n);
            grids[kind] = self.stroke(&style, true);
        }
        let turn = rotation(&own).unwrap_or(0.0);
        let may_overlap = is_set("chart:text-overlap");
        let major = value("chart:interval-major").filter(|v| *v > 0.0);
        let parts = value("chart:interval-minor-divisor").filter(|v| (1.0..=100.0).contains(v));
        let is_staggered = matches!(
            property("chart:label-arrangement"),
            Some("stagger-even" | "stagger-odd")
        );
        let staggers = property("loext:try-staggering-first") != Some("false");
        let mut text = self.text(&own, TEXT_SIZE);
        if property("style:direction") == Some("ttb") {
            self.approximated("letters that stand below each other in a chart stand side by side");
        }
        // The colour of the line of an axis has no meaning for its text.
        text.background = None;
        let labels = match property("chart:axis-label-position") {
            _ if !is_set("chart:display-label") => LabelPlace::None,
            Some("outside-start") => LabelPlace::Low,
            Some("outside-end") => LabelPlace::High,
            _ => LabelPlace::Axis,
        };
        let format = own.attribute("style:data-style-name");
        let format = format.and_then(|name| code(self.styles, name));
        let title = match child(n, "chart:title") {
            Some(n) => self.title(n)?.map(|mut title| {
                // Titles of upright axes stand on their side unless the file
                // says otherwise.
                let style = self.style(n);
                if is_upright && rotation(&style).is_none() {
                    title.rotation = 0.0;
                }
                title
            }),
            None => None,
        };
        let mut units = DateUnits::default();
        let mut date_major = None;
        let mut date_minor = None;
        if let Some(n) = date_scale(n) {
            let unit = |name| {
                Some(match get(n, name)? {
                    "months" => DateUnit::Month,
                    "years" => DateUnit::Year,
                    _ => DateUnit::Day,
                })
            };
            units = DateUnits {
                base: unit("chart:base-time-unit"),
                major: unit("chart:major-interval-unit").unwrap_or_default(),
                minor: unit("chart:minor-interval-unit").unwrap_or_default(),
            };
            date_major = number::<f64>(n, "chart:major-interval-value").filter(|v| *v > 0.0);
            date_minor = number::<f64>(n, "chart:minor-interval-value").filter(|v| *v > 0.0);
        }
        Ok(Axis {
            kind: AxisKind::Value,
            hidden: property("chart:visible") == Some("false"),
            min: value("chart:minimum"),
            max: value("chart:maximum"),
            major: date_major.or(major),
            minor: date_minor,
            minor_parts: Some(match parts {
                Some(parts) => parts as usize,
                None if is_set("chart:logarithmic") => 9,
                None => 2,
            }),
            units,
            log: is_set("chart:logarithmic").then_some(10.0),
            reversed: is_set("chart:reverse-direction"),
            crossing: match property("chart:axis-position") {
                Some("start") => Crossing::Min,
                Some("end") => Crossing::Max,
                Some(_) => value("chart:axis-position").map_or(Crossing::Zero, Crossing::At),
                None => Crossing::Zero,
            },
            stroke: self.stroke(&own, true),
            major_ticks: ticks(
                "chart:tick-marks-major-inner",
                "chart:tick-marks-major-outer",
                true,
            ),
            minor_ticks: ticks(
                "chart:tick-marks-minor-inner",
                "chart:tick-marks-minor-outer",
                false,
            ),
            major_grid: grids[0],
            minor_grid: grids[1],
            labels,
            format: format.unwrap_or_default(),
            text,
            // Labels that may cover each other stay as they are.
            rotation: (turn != 0.0 || may_overlap).then_some(-turn),
            fit: match () {
                () if is_set("text:line-break") => LabelFit::Wrap,
                () if is_staggered || staggers => LabelFit::Stagger,
                () => LabelFit::Keep,
            },
            label_step: 0,
            title,
        })
    }

    /// What axes need to know about the data.
    fn finish_axes(&mut self, plot: Node<'d, 'x>, chart: &mut Chart, version: &str) {
        let is_pair =
            |kind: &GroupKind| matches!(kind, GroupKind::Scatter | GroupKind::Bubble { .. });
        let has_pairs = chart.groups.iter().any(|group| is_pair(&group.kind));
        let is_radar = |kind: &GroupKind| matches!(kind, GroupKind::Radar { .. });
        let has_spokes = chart.groups.iter().any(|group| is_radar(&group.kind));
        let mut nodes = children(Some(plot), "chart:axis");
        let node = nodes.find(|n| get(*n, "chart:dimension") == Some("x"));
        let style = node.map(|n| self.style(n)).unwrap_or_default();
        let has_bars = chart.groups.iter().any(|group| match &group.kind {
            GroupKind::Bar { .. } => true,
            GroupKind::Line { up_down, .. } => up_down.is_some(),
            _ => false,
        });
        let origin = style.get(PROPERTIES, "loext:major-origin");
        let between = match origin.and_then(|v| v.parse::<f64>().ok()) {
            Some(origin) if origin == 0.5 || origin == 0.0 => origin == 0.5,
            _ => has_bars,
        };
        let kind = node.and_then(|n| get(n, "loext:axis-type"));
        let is_date = match kind {
            Some("text") => false,
            Some("date") => true,
            _ => node.is_some_and(|n| date_scale(n).is_some()),
        };
        for set in &mut chart.axes {
            if has_pairs {
                continue;
            }
            let names = &set.categories.names;
            let is_number = |name: &Category| matches!(name, Category::Number(_));
            let is_text = |name: &Category| !is_number(name) && *name != Category::default();
            let is_dates = is_date
                && !has_spokes
                && set.categories.levels.is_empty()
                && is_date_format(&set.categories.format)
                && names.iter().any(is_number)
                && !names.iter().any(is_text);
            set.x.kind = match is_dates {
                true => AxisKind::Date { between },
                // `SeriesPlotterContainer::isCategoryPositionShifted`
                false => AxisKind::Category {
                    between: !has_spokes
                        && (between || has_bars || !set.categories.levels.is_empty()),
                },
            };
            if has_spokes {
                set.x.stroke = None;
            }
        }

        let is_linked = |n: &Node<'d, 'x>, reader: &Self| {
            let own = reader.style(*n);
            is_true(own.get(PROPERTIES, "chart:link-data-style-to-source"))
        };
        for (index, set) in chart.axes.iter_mut().enumerate() {
            let is_own = |n: &Node, dimension| {
                let name = get(*n, "chart:name").unwrap_or_default();
                get(*n, "chart:dimension") == Some(dimension)
                    && name.starts_with("secondary") == (index == 1)
            };
            let find =
                |dimension| children(Some(plot), "chart:axis").find(|n| is_own(n, dimension));
            let mut groups = chart.groups.iter().filter(|group| group.axes == index);
            let first = children(Some(plot), "chart:series").find(|n| {
                let attached = get(*n, "chart:attached-axis").unwrap_or_default();
                attached.starts_with("secondary") == (index == 1)
            });
            let first = first.and_then(|n| areas(n, "chart:values-cell-range-address"));
            let is_percent = groups.any(|group| {
                matches!(
                    group.kind,
                    GroupKind::Bar {
                        stacking: Stacking::Percent,
                        ..
                    } | GroupKind::Line {
                        stacking: Stacking::Percent,
                        ..
                    } | GroupKind::Area {
                        stacking: Stacking::Percent,
                        ..
                    }
                )
            });
            if find("y").is_some_and(|n| is_linked(&n, self))
                && !is_percent
                && let Some(format) = first.and_then(|areas| self.data(areas)?.format)
            {
                set.y.format = format;
            }
            if find("x").is_none_or(|n| is_linked(&n, self))
                && !has_pairs
                && !set.categories.format.is_empty()
            {
                set.x.format.clone_from(&set.categories.format);
            }
        }

        // `SchXMLAxisContext::CorrectAxisPositions`
        let mut all = children(Some(plot), "chart:axis");
        let has_position = all.any(|n| {
            let own = self.style(n);
            own.get(PROPERTIES, "chart:axis-position").is_some()
        });
        let is_old = matches!(version, "" | "1.0" | "1.1");
        if !(is_old || version == "1.2" && !has_position) {
            return;
        }
        for (index, set) in chart.axes.iter_mut().enumerate() {
            let is_second = index == 1;
            let far = |is_reversed: bool| match is_reversed != is_second {
                true => Crossing::Max,
                false => Crossing::Min,
            };
            let outside = |is_reversed: bool| match is_reversed {
                true => LabelPlace::High,
                false => LabelPlace::Low,
            };
            let [across, up] = [set.x.reversed, set.y.reversed];
            if has_pairs && !is_second {
                set.y.crossing = Crossing::Zero;
                if set.y.labels != LabelPlace::None {
                    set.y.labels = outside(across);
                }
            } else {
                set.y.crossing = far(across);
            }
            set.x.crossing = if is_second { far(up) } else { Crossing::Zero };
            if !is_second && set.x.labels != LabelPlace::None {
                set.x.labels = outside(up);
            }
        }
    }

    /// Names of categories. In several columns or rows, all but the last one
    /// have the names of groups.
    fn categories(&self, areas: &str) -> Categories {
        let Some(data) = self.data(areas) else {
            return Categories::default();
        };
        let height = data.points.len() / data.width.max(1);
        let in_rows = self.plot_property("chart:series-source") == Some("rows");
        let is_single = data.width <= 1 || height <= 1;
        if is_single {
            return names(&data);
        }
        let (count, levels) = match in_rows {
            true => (data.width, height),
            false => (height, data.width),
        };
        if levels > MAX_LEVELS {
            return names(&data);
        }
        let cell = |level: usize, index: usize| match in_rows {
            true => &data.points[level * data.width + index],
            false => &data.points[index * data.width + level],
        };
        let level = |level: usize| Data {
            points: (0..count).map(|index| cell(level, index).clone()).collect(),
            format: data.format.clone(),
            ..Default::default()
        };
        let mut out = names(&level(levels - 1));
        for outer in (0..levels - 1).rev() {
            let points = level(outer).points.into_iter().enumerate();
            let names = points.filter_map(|(index, point)| match point {
                Point::Empty => (index == 0).then(|| (index, String::new())),
                Point::Number(value) => Some((index, value.to_string())),
                Point::Text(text) => Some((index, text)),
            });
            out.levels.push(names.collect());
        }
        out
    }

    // Data

    /// Reads the series. The result says whether the chart is of a known type.
    fn groups(&mut self, chart: Node<'d, 'x>, plot: Node<'d, 'x>, out: &mut Chart) -> Result<bool> {
        let Some(usual) = class(chart) else {
            return Ok(false);
        };
        let mut shared = None;
        let mut position = 0;
        for (index, n) in children(Some(plot), "chart:series").enumerate() {
            if index >= MAX_SERIES {
                self.dropped("some of the series of a chart were dropped");
                break;
            }
            let own = class(n).filter(|own| match usual {
                // The parts of these have names of other types.
                "ring" | "circle" | "filled-radar" | "bubble" => false,
                "stock" => *own == "bar",
                _ => *own != usual,
            });
            let name = match own.unwrap_or(usual) {
                // LibreOffice also writes the type `chart:bar` for them.
                "histogram" => "bar",
                name => name,
            };
            let attached = get(n, "chart:attached-axis").unwrap_or_default();
            let axes = usize::from(attached.starts_with("secondary"));
            let kind = match self.kind(name, own.is_none(), plot, axes)? {
                Some(kind) => kind,
                None => return Ok(false),
            };
            let Some(series) = self.series(n, &kind, position, &mut shared)? else {
                continue;
            };
            position += 1;
            let same = std::mem::discriminant(&kind);
            let mut groups = out.groups.iter_mut();
            let group = groups
                .find(|group| group.axes == axes && std::mem::discriminant(&group.kind) == same);
            match group {
                Some(group) => group.series.push(series),
                None => out.groups.push(SeriesGroup {
                    // `lcl_reorderSeries` in `AreaChart.cxx`
                    first_in_front: matches!(
                        kind,
                        GroupKind::Scatter
                            | GroupKind::Radar { filled: true, .. }
                            | GroupKind::Area {
                                stacking: Stacking::None,
                                ..
                            }
                    ),
                    varied: matches!(kind, GroupKind::Pie { .. } | GroupKind::Doughnut { .. }),
                    kind,
                    axes,
                    series: vec![series],
                }),
            }
        }
        let mut nodes = children(Some(plot), "chart:axis");
        let is_inward = nodes.find(|n| get(*n, "chart:dimension") == Some("x"));
        let is_inward = is_inward.is_some_and(|n| {
            let own = self.style(n);
            is_true(own.get(PROPERTIES, "chart:reverse-direction"))
        });
        for group in &mut out.groups {
            if matches!(group.kind, GroupKind::Doughnut { .. }) {
                group.first_in_front = is_inward;
                explode_outermost(group);
            }
            finish(group);
        }
        // Lines and points are in front of bars and areas.
        out.groups.sort_by_key(|group| match group.kind {
            GroupKind::Area { .. } => 0,
            GroupKind::Bar { .. } => 1,
            _ => 2,
        });
        if out.groups.is_empty() {
            self.dropped("a chart without readable data was dropped");
            return Ok(false);
        }
        Ok(true)
    }

    /// The type with a name. Only the usual type of a chart can be stacked.
    fn kind(
        &mut self,
        name: &str,
        is_usual: bool,
        plot: Node<'d, 'x>,
        axes: usize,
    ) -> Result<Option<GroupKind>> {
        let is_set = |reader: &Self, name| is_true(reader.plot_property(name));
        let stacking = match () {
            () if !is_usual => Stacking::None,
            () if is_set(self, "chart:percentage") => Stacking::Percent,
            () if is_set(self, "chart:stacked") => Stacking::Stacked,
            () => Stacking::None,
        };
        let is_named = |n: &Node, start: &str| {
            let name = get(*n, "chart:name").unwrap_or_default();
            get(*n, "chart:dimension") == Some("y") && name.starts_with(start)
        };
        let axis = |start| children(Some(plot), "chart:axis").find(|n| is_named(n, start));
        let mut all = children(Some(plot), "chart:axis");
        let across = all.find(|n| get(*n, "chart:dimension") == Some("x"));
        let start = match self
            .plot_property("chart:angle-offset")
            .map(str::parse::<f32>)
        {
            Some(Ok(angle)) => 90.0 - angle,
            _ => 0.0_f32,
        };
        let start = if start.is_finite() {
            start % 360.0
        } else {
            0.0
        };
        let is_reversed = |reader: &Self, n: Option<Node<'d, 'x>>| {
            n.is_some_and(|n| {
                let own = reader.style(n);
                is_true(own.get(PROPERTIES, "chart:reverse-direction"))
            })
        };
        let leftward = !is_reversed(self, axis("primary"));
        Ok(Some(match name {
            "bar" => {
                let own = axis(if axes == 0 { "primary" } else { "secondary" });
                let own = own.map(|n| self.style(n)).unwrap_or_default();
                let part = |name, usual: f32, low, high| {
                    let value = own.get(PROPERTIES, name).and_then(|v| v.parse().ok());
                    (value.unwrap_or(usual) / 100.0).clamp(low, high)
                };
                let connects = is_set(self, "chart:connect-bars") && stacking != Stacking::None;
                GroupKind::Bar {
                    horizontal: is_set(self, "chart:vertical"),
                    stacking,
                    gap: part("chart:gap-width", 100.0, 0.0, 6.0),
                    overlap: match stacking {
                        Stacking::None => part("chart:overlap", 0.0, -1.0, 1.0),
                        _ => 1.0,
                    },
                    connectors: connects.then(|| Stroke::solid(BLACK, 1.0)),
                    deep: is_set(self, "chart:deep"),
                }
            }
            "line" => GroupKind::Line {
                stacking,
                high_low: None,
                drop: None,
                up_down: None,
            },
            "area" => GroupKind::Area {
                stacking,
                drop: None,
            },
            "circle" => {
                let is_on = |name| {
                    let chart = plot.parent();
                    chart.is_some_and(|n| is_true(get(n, name)))
                };
                let points = plot.parent();
                let points = points.and_then(|n| number(n, "loext:split-position"));
                let is_bar = is_on("loext:sub-bar");
                GroupKind::Pie {
                    start,
                    leftward,
                    second: (is_bar || is_on("loext:sub-pie")).then(|| SecondPlot {
                        points: points.unwrap_or(2),
                        bar: is_bar,
                    }),
                }
            }
            "ring" => GroupKind::Doughnut { start, leftward },
            "scatter" => GroupKind::Scatter,
            "bubble" => GroupKind::Bubble {
                scale: 1.0,
                diameter: false,
            },
            "radar" | "filled-radar" => GroupKind::Radar {
                filled: name == "filled-radar",
                leftward: !is_reversed(self, across),
                // `VPolarRadiusAxis::estimateMaximumAutoMainIncrementCount`
                rings: Some(2),
            },
            "stock" => {
                let is_candle = is_set(self, "chart:japanese-candle-stick");
                let style = |name| {
                    let n = child(plot, name);
                    n.map(|n| self.style(n)).unwrap_or_default()
                };
                let range = style("chart:stock-range-line");
                let [gain, loss] = [
                    style("chart:stock-gain-marker"),
                    style("chart:stock-loss-marker"),
                ];
                let bars = UpDownBars {
                    gap: 1.0,
                    up: self.frame(&gain, Some(WHITE), true)?,
                    down: self.frame(&loss, Some(BLACK), true)?,
                };
                GroupKind::Line {
                    stacking: Stacking::None,
                    high_low: self.stroke(&range, true),
                    drop: None,
                    up_down: is_candle.then(|| Box::new(bars)),
                }
            }
            _ => return Ok(None),
        }))
    }
}

/// Only the sectors of the outermost ring can be pulled out.
fn explode_outermost(group: &mut SeriesGroup) {
    let outermost = match group.first_in_front {
        true => 0,
        false => group.series.len().saturating_sub(1),
    };
    for (index, series) in group.series.iter_mut().enumerate() {
        if index != outermost {
            series.style.explosion = 0.0;
            for point in series.points.values_mut() {
                point.explosion = 0.0;
            }
        }
    }
}

/// The size in the file leaves out single sectors that are pulled out
/// (`PieChart::getMaxOffset`), but the model includes them.
fn grow(region: &mut Region, group: &SeriesGroup) {
    let rings = match group.kind {
        GroupKind::Doughnut { .. } => group.series.len() + 1,
        _ => 1,
    };
    let all = group.series.iter();
    let whole = all.clone().map(|series| series.style.explosion);
    let whole = whole.fold(0.0, f32::max);
    let points = all.flat_map(|series| series.points.values().map(|point| point.explosion));
    let most = points.fold(whole, f32::max);
    let factor = (rings as f32 + most) / (rings as f32 + whole);
    region.x -= region.width * (factor - 1.0) / 2.0;
    region.y -= region.height * (factor - 1.0) / 2.0;
    region.width *= factor;
    region.height *= factor;
}

/// Changes that depend on all series of a group.
fn finish(group: &mut SeriesGroup) {
    if let GroupKind::Line {
        high_low: Some(line),
        up_down,
        ..
    } = &group.kind
    {
        // Prices have no lines from day to day. The last ones have a short mark
        // to the right unless they are the end of a bar.
        let count = group.series.len();
        let line = *line;
        let has_bars = up_down.is_some();
        for (index, series) in group.series.iter_mut().enumerate() {
            series.style.frame.stroke = None;
            series.points.clear();
            let is_close = !has_bars && count == 3 && index == 2;
            series.style.marker = is_close.then(|| Marker {
                symbol: Symbol::Dot,
                size: 200.0,
                frame: Frame {
                    fill: Some(line.color.into()),
                    ..Default::default()
                },
            });
        }
    }
}

/// The element that lets an axis have dates.
fn date_scale<'d, 'x>(axis: Node<'d, 'x>) -> Option<Node<'d, 'x>> {
    let mut all = axis.children();
    all.find(|n| is(*n, "loext:date-scale") || local(*n, "chart") == "date-scale")
}

/// Turn of a text in degrees, counterclockwise from -180 to 180.
fn rotation(chain: &Chain) -> Option<f32> {
    let mut all = chain.properties(PROPERTIES);
    let angle = all.find_map(|n| crate::style::degrees(n, "style:rotation-angle"))?;
    let angle = angle.rem_euclid(360.0);
    Some(if angle > 180.0 { angle - 360.0 } else { angle } as f32)
}

fn names(data: &Data) -> Categories {
    let names = data.points.iter().map(|point| match point {
        Point::Empty => Category::default(),
        Point::Number(value) => Category::Number(*value),
        Point::Text(text) => Category::Text(text.clone()),
    });
    Categories {
        names: names.collect(),
        format: data.format.clone().unwrap_or_default(),
        levels: Vec::new(),
    }
}

/// Reads the size of a symbol in twips.
fn symbol_size(chain: &Chain, plot: &Chain) -> Option<f32> {
    let side = |name| {
        let value = chain.get(PROPERTIES, name);
        value
            .or_else(|| plot.get(PROPERTIES, name))
            .and_then(length)
    };
    let (width, height) = (side("chart:symbol-width")?, side("chart:symbol-height")?);
    let size = f32::midpoint(width.0 as f32, height.0 as f32);
    (size > 0.0).then_some(size.min(5000.0))
}
