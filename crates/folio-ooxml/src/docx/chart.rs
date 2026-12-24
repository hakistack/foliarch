//! Reader for chart parts (`c:chartSpace`).
//!
//! Defaults follow the importer of LibreOffice in
//! `oox/source/drawingml/chart/`, whose files the comments name.

mod extended;
mod shapes;
mod statistics;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use folio_core::chart::{
    Axes, Axis, AxisKind, Blanks, Categories, Category, Chart, Crossing, DataLabels, DataTable,
    DateUnit, DateUnits, Equation, ErrorAmount, ErrorBars, Frame, GroupKind, LabelField, LabelFit,
    LabelPlace, LabelPosition, LabelSpan, Legend, LineShape, Marker, PlotPosition, PointStyle,
    Region, SecondPlot, Series, SeriesGroup, Side, Solid, Span, Stacking, Symbol, Ticks, Title,
    Trend, TrendLine, UpDownBars, View, is_date_format,
};
use folio_core::drawing::{Drawing, DrawingContent, Fill, GroupItem, Halo, Paint, Picture, Stroke};
use folio_core::word::{Color, Rgb, RunProps, Underline, UnderlinePattern};
use folio_core::{DiagnosticKind, Diagnostics, Result, Twips};
use roxmltree::{Document, Node};

use super::body::BodyReader;
use super::color::{self, linear};
use super::damaged_part;
use super::drawing::child;
use super::effects;
use super::paint::{dashes, gradient, pattern_fill, style_fill, tiling};
use super::props::Theme;
use super::xml::{find, integer, is_on, qualified_attr};
use crate::package::{parse_xml, part_of_kind};

/// Most points of a series; more than Excel draws in a flat chart.
const MAX_POINTS: usize = 32_000;

/// Most values in a chart.
const MAX_VALUES: usize = 200_000;

/// Most series in a chart, as in Excel.
const MAX_SERIES: usize = 255;

/// English Metric Units in a twip.
const TWIP: f32 = 635.0;

/// Charts that were read before, and facts about the file that they depend on.
#[derive(Default)]
pub(crate) struct Charts {
    parts: HashMap<String, Option<StoredChart>>,
    office_2007: Option<bool>,
    /// Whether the shapes on top of a chart are being read.
    pub in_shapes: bool,
    /// The cells that charts of a workbook refer to.
    pub cells: Option<Box<Cells>>,
}

/// Finds the cells of a reference, only visible ones if asked to. There are
/// none if the reference is of a kind that is not known.
pub(crate) type Cells = dyn Fn(&str, bool) -> Option<CellData>;

/// Content of the cells that a chart refers to.
pub(crate) struct CellData {
    /// Cells row by row.
    pub points: Vec<Point>,
    /// Number of columns of the first area.
    pub width: usize,
    /// Number format of the first cell with content.
    pub format: Option<String>,
}

/// Content of a cell.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Point {
    Empty,
    Number(f64),
    Text(String),
}

#[derive(Clone)]
struct StoredChart {
    chart: Arc<Chart>,
    /// Part with the shapes on top of it.
    shapes: Option<String>,
}

impl BodyReader<'_, '_, '_> {
    /// Reads the chart that `c:chart` or `cx:chart` refers to.
    pub fn chart(&mut self, node: Node, width: Twips, height: Twips) -> Result<DrawingContent> {
        let relationship = qualified_attr(node, "id").and_then(|id| self.relationships.get(id));
        let part = relationship
            .filter(|r| !r.external)
            .map(|r| r.target.clone());
        let chart = match part {
            Some(part) => self.chart_part(part)?,
            None => None,
        };
        let Some(chart) = chart else {
            return Ok(self.blank("docx.chart", "a chart without readable data was dropped"));
        };
        let content = DrawingContent::Chart(chart.chart);
        let Some(part) = chart.shapes else {
            return Ok(content);
        };
        let mut items = vec![GroupItem {
            x: Twips::ZERO,
            y: Twips::ZERO,
            drawing: Drawing::new(content, width, height),
        }];
        // Charts can refer to each other in a circle.
        if self.charts.in_shapes {
            let message = "shapes on a chart that is on another chart were dropped";
            self.ctx.unsupported("docx.chart-shapes", message);
            return Ok(DrawingContent::Group(items));
        }
        self.charts.in_shapes = true;
        let result = self.chart_shapes(&part, [width, height], &mut items);
        self.charts.in_shapes = false;
        if let Err(error) = result {
            damaged_part(error, &mut self.ctx)?;
        }
        Ok(DrawingContent::Group(items))
    }

    fn chart_part(&mut self, part: String) -> Result<Option<StoredChart>> {
        if let Some(chart) = self.charts.parts.get(&part) {
            return Ok(chart.clone());
        }
        let chart = match self.read_chart(&part) {
            Ok(chart) => chart,
            Err(error) => {
                damaged_part(error, &mut self.ctx)?;
                None
            }
        };
        self.charts.parts.insert(part, chart.clone());
        Ok(chart)
    }

    fn read_chart(&mut self, part: &str) -> Result<Option<StoredChart>> {
        let Some(xml) = self.package.read_xml(part)? else {
            return Ok(None);
        };
        let doc = parse_xml(part, &xml, self.limits)?;
        let relationships = self.package.relationships(part)?;
        let mut pictures = HashMap::new();
        for id in doc
            .descendants()
            .filter(|n| n.tag_name().name() == "blip")
            .filter_map(|n| qualified_attr(n, "embed"))
        {
            let target = relationships.get(id).filter(|r| !r.external);
            if let Some(target) = target
                && !pictures.contains_key(id)
                && let Some(data) = self.package.read(&target.target)?
            {
                pictures.insert(id.to_owned(), Arc::from(data));
            }
        }
        let own_theme = match part_of_kind(&relationships, "themeOverride") {
            Some(part) => match self.package.read_xml(&part)? {
                Some(xml) => Some(Theme::read(
                    parse_xml(&part, &xml, self.limits)?.root_element(),
                )),
                None => None,
            },
            None => None,
        };
        let office_2007 = match self.charts.office_2007 {
            Some(known) => known,
            None => self.is_office_2007()?,
        };
        self.charts.office_2007 = Some(office_2007);

        let root = doc.root_element();
        let theme = &self.ctx.theme;
        let fills = Document::parse(&theme.fills).ok();
        let fills = fills
            .as_ref()
            .and_then(|doc| child(doc.root_element(), "fillStyleLst"));
        let mut reader = Reader {
            colors: own_theme
                .as_ref()
                .filter(|theme| theme.color("accent1").is_some())
                .unwrap_or(theme),
            theme,
            pictures,
            office_2007,
            on_slide: self.slide.is_some(),
            style: value(root, "style")
                .or_else(|| {
                    // New files have it twice, once for older programs.
                    let mut choices = children(root, "AlternateContent");
                    choices.find_map(|n| value(child(n, "Fallback")?, "style"))
                })
                .and_then(integer)
                .filter(|v| (1..=48).contains(v))
                .unwrap_or(2),
            intense: fills.and_then(|n| n.children().filter(Node::is_element).nth(2)),
            is_solid: false,
            last_series: 0,
            text: RunProps::default(),
            own_size: false,
            values: 0,
            cells: self.charts.cells.as_deref(),
            visible_only: true,
            diagnostics: Diagnostics::default(),
        };
        let is_extended = root
            .tag_name()
            .namespace()
            .is_some_and(|ns| ns.contains("chartex"));
        let chart = match is_extended {
            true => {
                let mut part = |kind| -> Result<Option<String>> {
                    let part = part_of_kind(&relationships, kind);
                    let part = part.map(|part| self.package.read_xml(&part));
                    Ok(part.transpose()?.flatten())
                };
                let style = part("chartStyle")?;
                let style = style.unwrap_or_else(|| extended::usual_style(root));
                let colors = part("chartColorStyle")?;
                let colors = colors.unwrap_or_else(|| extended::COLORS.to_owned());
                let style = parse_xml("style", &style, self.limits)?;
                let colors = parse_xml("colors", &colors, self.limits)?;
                reader.extended_chart(root, style.root_element(), colors.root_element())
            }
            false => reader.chart(root),
        };
        self.ctx.diagnostics.extend(reader.diagnostics);
        let shapes = child(root, "userShapes").and_then(|n| {
            let target = relationships.get(qualified_attr(n, "id")?)?;
            (!target.external).then(|| target.target.clone())
        });
        if shapes.is_none() && child(root, "userShapes").is_some() {
            let message = "the part with the shapes on top of a chart is missing";
            self.ctx.unsupported("docx.chart-shapes", message);
        }
        Ok(chart.map(|chart| StoredChart {
            chart: Arc::new(chart),
            shapes,
        }))
    }

    /// Office 2007 writes other defaults than the standard has
    /// (`XmlFilterBase::checkDocumentProperties` in LibreOffice).
    fn is_office_2007(&mut self) -> Result<bool> {
        let root = self.package.relationships("")?;
        let Some(part) = part_of_kind(&root, "extended-properties") else {
            return Ok(false);
        };
        let Some(xml) = self.package.read_xml(&part)? else {
            return Ok(false);
        };
        let Ok(doc) = parse_xml(&part, &xml, self.limits) else {
            return Ok(false);
        };
        let starts = |name, prefix| {
            let text = find(doc.root_element(), name).and_then(|n| n.text());
            text.is_some_and(|text| text.trim().starts_with(prefix))
        };
        Ok(starts("Application", "Microsoft") && starts("AppVersion", "12."))
    }
}

/// The `val` attribute of a child element.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name)?.attribute("val")
}

fn children<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.tag_name().name() == name)
}

/// A finite number.
fn number(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

fn number_of(node: Node, name: &str) -> Option<f64> {
    number(value(node, name)?)
}

/// Parts of a chart whose default colours depend on its style.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Axis,
    MajorGrid,
    MinorGrid,
    Other,
}

struct Reader<'t> {
    /// Colours, which the chart can override.
    colors: &'t Theme,
    theme: &'t Theme,
    pictures: HashMap<String, Arc<[u8]>>,
    office_2007: bool,
    /// Whether the chart is in a presentation.
    on_slide: bool,
    /// Number of the chart style.
    style: i32,
    /// The intense fill of the theme.
    intense: Option<Node<'t, 't>>,
    /// Whether the chart is three-dimensional.
    is_solid: bool,
    /// Highest index of a series, for the shades of default colours.
    last_series: usize,
    /// Text formatting of the whole chart.
    text: RunProps,
    /// Whether that sets a font size.
    own_size: bool,
    /// Values read so far.
    values: usize,
    cells: Option<&'t Cells>,
    /// Whether data in hidden cells is left out.
    visible_only: bool,
    diagnostics: Diagnostics,
}

/// Message for effects of filled parts that are left out.
const LEFT_OUT: &str = "a bevel, inner shadow or similar effect in a chart is left out";

impl Reader<'_> {
    fn unsupported(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Unsupported, code, message);
    }

    fn approximated(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Approximated, code, message);
    }

    /// An on/off element. Without a value it is on, except in Office 2007.
    fn is_set(&self, node: Node, name: &str, absent: bool) -> bool {
        match child(node, name) {
            Some(n) => match n.attribute("val") {
                Some(value) => is_on(Some(value)),
                None => !self.office_2007,
            },
            None => absent,
        }
    }

    fn chart(&mut self, root: Node) -> Option<Chart> {
        let node = child(root, "chart")?;
        let plot = child(node, "plotArea")?;
        self.report_unsupported(root, node, plot);
        self.visible_only = self.is_set(node, "plotVisOnly", !self.office_2007);

        let base = self.usual_text();
        let text = child(root, "txPr").and_then(default_run);
        self.own_size = text.is_some_and(|n| n.attribute("sz").is_some());
        self.text = self.run_props(text, &base);

        let types: Vec<Node> = plot
            .children()
            .filter(|n| n.tag_name().name().ends_with("Chart") && child(*n, "ser").is_some())
            .collect();
        self.is_solid = types.iter().any(|n| n.tag_name().name().contains("3D"));
        self.last_series = types
            .iter()
            .flat_map(|n| children(*n, "ser"))
            .filter_map(|n| usize::try_from(value(n, "idx").and_then(integer)?).ok())
            .max()
            .unwrap_or(0);
        let mut chart = Chart {
            date_1904: self.is_set(root, "date1904", false),
            tight: self.is_solid,
            frame: self.chart_frame(root),
            plot: self.plot_frame(plot, types.first().copied()),
            position: child(plot, "layout").and_then(|n| plot_position(n, is_pie(&types))),
            blanks: match value(node, "dispBlanksAs") {
                Some("gap") => Blanks::Gap,
                Some("span") => Blanks::Span,
                Some("zero") => Blanks::Zero,
                _ if self.office_2007 => Blanks::Gap,
                _ => Blanks::Zero,
            },
            legend: child(node, "legend").map(|n| self.legend(n)),
            view: self.view(node, &types),
            table: self.data_table(plot, &types),
            ..Default::default()
        };
        // LibreOffice leaves gaps between months (tdf#134118).
        let first_axis = plot
            .children()
            .find(|n| matches!(n.tag_name().name(), "catAx" | "dateAx" | "valAx"));
        if first_axis.and_then(|n| value(n, "baseTimeUnit")) == Some("months") {
            chart.blanks = Blanks::Gap;
        }
        self.groups(plot, &types, &mut chart);
        if chart.blanks == Blanks::Gap && has_text_values(&types) {
            chart.blanks = Blanks::Zero;
        }
        chart.title = self.chart_title(node, &chart, &types);
        Some(chart)
    }

    /// Formatting of text without any of its own.
    fn usual_text(&self) -> RunProps {
        RunProps {
            font: self.theme.font("minorHAnsi"),
            font_east_asia: self.theme.font("minorEastAsia"),
            font_complex: self.theme.font("minorBidi"),
            size: Some(Twips(200)),
            size_complex: Some(Twips(200)),
            color: Some(Color::Rgb(self.scheme(match self.style {
                ..41 => "tx1",
                _ => "lt1",
            }))),
            ..Default::default()
        }
    }

    /// Reports what is left out of the drawing as a whole.
    fn report_unsupported(&mut self, root: Node, chart: Node, plot: Node) {
        for n in root.descendants() {
            let on = |value: &str| n.attribute("val").is_some_and(|v| v != value);
            let (code, message) = match n.tag_name().name() {
                "effectLst" if n.first_element_child().is_some() && !has_halos(n) => (
                    "docx.chart-effects",
                    "a shadow or glow of a line, text or solid body in a chart is left out",
                ),
                "sp3d" if effects::is_embossed(n) => ("docx.chart-effects", LEFT_OUT),
                "tickMarkSkip" if on("1") => (
                    "docx.chart-axis",
                    "an axis of a chart has a tick at every category",
                ),
                "pictureFormat" if on("stretch") => (
                    "docx.chart-fill",
                    "a picture in a chart is stretched instead of repeated",
                ),
                "bodyPr" if n.attribute("vert").is_some_and(|v| v != "horz") => {
                    ("docx.chart-text", "vertical text in a chart is horizontal")
                }
                _ => continue,
            };
            self.approximated(code, message);
        }
        if let Some(map) = child(root, "clrMapOvr") {
            let usual = [
                ("bg1", "lt1"),
                ("tx1", "dk1"),
                ("bg2", "lt2"),
                ("tx2", "dk2"),
            ];
            let changes = |(name, usual): &(&str, &str)| {
                map.attribute(*name).is_some_and(|value| value != *usual)
            };
            if usual.iter().any(changes) {
                let message = "the colour mapping of a chart is ignored";
                self.approximated("docx.chart-colors", message);
            }
        }
        if let Some(name) = plot.children().find_map(|n| {
            let name = n.tag_name().name();
            matches!(name, "line3DChart" | "area3DChart").then_some(name)
        }) {
            let message = format!("a three-dimensional chart ({name}) is drawn flat");
            self.approximated("docx.chart-3d", message);
        }
        let is_deep = child(plot, "bar3DChart").and_then(|n| value(n, "grouping"));
        if is_deep == Some("standard")
            && child(plot, "serAx").is_some_and(|n| !self.is_set(n, "delete", false))
        {
            let message = "the names of series along the depth of a chart are left out";
            self.approximated("docx.chart-axis", message);
        }
        if chart.children().any(|n| n.tag_name().name() == "pivotFmts")
            && child(root, "pivotSource").is_some()
        {
            let message = "the field buttons of a pivot chart are left out";
            self.approximated("docx.chart-pivot", message);
        }
    }

    // Colours and lines

    fn scheme(&self, name: &str) -> Rgb {
        self.colors.color(name).unwrap_or(Rgb(0, 0, 0))
    }

    /// Default colours of parts, from the tables in `objectformatter.cxx`.
    fn part_color(&self, part: Part) -> Rgb {
        let dark = self.scheme("dk1");
        match (part, self.style) {
            (Part::MinorGrid, 41..) => tint(dark, 0.9),
            (Part::MinorGrid, _) => tint(dark, 0.5),
            (Part::Axis | Part::MajorGrid, _) => tint(dark, 0.75),
            (Part::Other, 35..=40) => shade(dark, 0.25),
            (Part::Other, 41..) => self.scheme("lt1"),
            (Part::Other, _) => dark,
        }
    }

    /// Width in twips of the thinnest line of the theme.
    fn thin(&self) -> f32 {
        let width = self.theme.lines.first().map_or(15, |width| width.0);
        width.clamp(1, 200) as f32
    }

    fn part_line(&self, part: Part) -> Stroke {
        Stroke::solid(self.part_color(part), self.thin())
    }

    /// Default colour of a series, or of a point if colours vary
    /// (`DetailFormatterBase::getPhColor`).
    fn series_color(&self, index: usize, last: usize) -> Rgb {
        const TINTS: [f32; 6] = [0.885, 0.55, 0.78, 0.925, 0.7, 0.3];
        const DARK_TINTS: [f32; 6] = [0.05, 0.55, 0.78, 0.15, 0.7, 0.3];
        const ACCENTS: [&str; 6] = [
            "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
        ];
        let (base, size) = match (self.style - 1) % 8 {
            0 => {
                let tints = if self.style == 41 { DARK_TINTS } else { TINTS };
                (tint(self.scheme("dk1"), tints[index % 6]), 6)
            }
            1 => (self.scheme(ACCENTS[index % 6]), 6),
            column => (self.scheme(ACCENTS[(column - 2) as usize % 6]), 1),
        };
        let (cycle, cycles) = (index / size, last.max(index) / size);
        let change = (cycle + 1) as f32 / (cycles + 2) as f32 * 1.4 - 0.7;
        if change < 0.0 {
            shade(base, 1.0 + change)
        } else {
            tint(base, 1.0 - change)
        }
    }

    /// Default interior of bars, sectors and areas in a colour
    /// (`spFilledSeries2dFills` and `spFilledSeries3dFills`).
    fn series_fill(&self, color: Rgb) -> Fill {
        let is_intense = match self.is_solid {
            true => matches!(self.style, 18 | 26 | 42),
            false => matches!(self.style, 17..=32 | 41..),
        };
        let style = self.intense.filter(|_| is_intense);
        let fill = style.and_then(|style| style_fill(style, color, self.colors));
        fill.unwrap_or(color.into())
    }

    /// Default outline of bars, sectors and areas (`spFilledSeriesLines`).
    fn filled_outline(&self, index: usize) -> Option<Stroke> {
        let color = match self.style {
            9..=16 => self.scheme("lt1"),
            33 => shade(self.scheme("dk1"), 0.5),
            34 => shade(self.scheme(&format!("accent{}", index % 6 + 1)), 0.5),
            35..=40 => shade(self.scheme(&format!("accent{}", self.style - 34)), 0.5),
            _ => return None,
        };
        Some(Stroke::solid(color, self.thin()))
    }

    /// Default line of a series (`spLinearSeriesLines`).
    fn series_line(&self, index: usize) -> Stroke {
        let width = match self.style {
            1..=8 => 3.0,
            25..=32 => 7.0,
            _ => 5.0,
        };
        let color = self.series_color(index, self.last_series);
        Stroke::solid(color, self.thin() * width)
    }

    /// Reads the outline in shape properties on top of the default one.
    fn stroke(&mut self, properties: Option<Node>, default: Option<Stroke>) -> Option<Stroke> {
        let Some(line) = properties.and_then(|n| child(n, "ln")) else {
            return default;
        };
        // A line without a width is 1 pt wide in charts
        // (`LinePropertiesContext::LinePropertiesContext`).
        let width = line.attribute("w").and_then(number).unwrap_or(12_700.0);
        let width = (width as f32 / TWIP).clamp(0.0, 1000.0);
        let paint = line.children().find_map(|n| {
            Some(match n.tag_name().name() {
                "noFill" => None,
                "solidFill" => Some(n),
                "gradFill" | "pattFill" => n.descendants().find(|n| {
                    let name = n.tag_name().name();
                    name == "gs" || name == "fgClr"
                }),
                _ => return None,
            })
        });
        let mut out = match paint {
            Some(None) => return None,
            Some(Some(n)) => match color::read_transparent(n, self.colors) {
                Some((_, 0.0)) => return None,
                Some((color, opacity)) => Stroke {
                    opacity,
                    ..Stroke::solid(color, width)
                },
                None => default?,
            },
            None => default?,
        };
        out.width = width;
        if let Some(dash) = value(line, "prstDash") {
            out.dash = dashes(dash);
        }
        Some(out)
    }

    /// Reads the interior in shape properties on top of the default one.
    fn fill(&mut self, properties: Option<Node>, default: Option<Fill>) -> Option<Fill> {
        let fill = properties.into_iter().flat_map(|n| n.children()).find(|n| {
            matches!(
                n.tag_name().name(),
                "noFill" | "solidFill" | "gradFill" | "pattFill" | "blipFill"
            )
        });
        let Some(n) = fill else { return default };
        match n.tag_name().name() {
            "solidFill" => {
                let (color, opacity) = color::read_transparent(n, self.colors)?;
                Some(Fill {
                    opacity,
                    ..color.into()
                })
            }
            "gradFill" => match gradient(n, self.colors) {
                Some(gradient) => Some(Fill {
                    paint: Paint::Gradient(gradient),
                    opacity: 1.0,
                    even_odd: false,
                }),
                None => default,
            },
            "pattFill" => Some(pattern_fill(n, self.colors)),
            "blipFill" => {
                let id = find(n, "blip").and_then(|n| qualified_attr(n, "embed"));
                let Some(data) = id.and_then(|id| self.pictures.get(id)) else {
                    let message = "a picture that fills a part of a chart was dropped";
                    self.unsupported("docx.chart-fill", message);
                    return default;
                };
                let picture = Picture {
                    data: data.clone(),
                    crop: [0.0; 4],
                    mirror: [false; 2],
                };
                let size = folio_image::natural_size(&picture.data);
                let tiling = size.and_then(|size| tiling(child(n, "tile")?, size));
                Some(Fill {
                    paint: Paint::Picture(picture, tiling),
                    opacity: 1.0,
                    even_odd: false,
                })
            }
            _ => None,
        }
    }

    /// Reads `c:spPr` on top of the default formatting.
    fn frame(&mut self, node: Node, default: Frame) -> Frame {
        let properties = child(node, "spPr");
        Frame {
            fill: self.fill(properties, default.fill),
            stroke: self.stroke(properties, default.stroke),
            halos: match properties.and_then(|n| child(n, "effectLst")) {
                Some(list) => self.effects(list, self.colors),
                None => default.halos,
            },
        }
    }

    /// Reads `a:effectLst`.
    fn effects(&mut self, list: Node, colors: &Theme) -> Vec<Halo> {
        let mut ignored = false;
        let halos = effects::read(list, colors, &mut ignored);
        if ignored {
            self.approximated("docx.chart-effects", LEFT_OUT);
        }
        halos
    }

    /// Default effects of points, markers, and bars between lines, from the
    /// tables of `ST_Style` in the standard. Solid bodies have none.
    fn point_halos(&mut self) -> Vec<Halo> {
        let number = match self.style {
            _ if self.is_solid => return Vec::new(),
            9..=16 => 1,
            17..=24 => 2,
            25..=32 | 41.. => 3,
            _ => return Vec::new(),
        };
        let colors = self.colors.with_placeholder(self.scheme("dk1"));
        let mut ignored = false;
        let halos = effects::of_theme(&self.theme.effects, number, &colors, &mut ignored);
        if ignored {
            self.approximated("docx.chart-effects", LEFT_OUT);
        }
        halos
    }

    fn chart_frame(&mut self, root: Node) -> Frame {
        let fill = match self.style {
            ..33 => self.scheme("bg1"),
            33..=40 => self.scheme("lt1"),
            _ => self.scheme("dk1"),
        };
        // Word draws this line when the file does not set any
        // (`LineFormatter::LineFormatter`).
        let line = Stroke::solid(Rgb(0xD9, 0xD9, 0xD9), 15.0);
        // On slides, only what the file sets is visible.
        let default = match self.on_slide {
            true => Frame::default(),
            false => Frame {
                fill: Some(fill.into()),
                stroke: Some(line),
                ..Default::default()
            },
        };
        self.frame(root, default)
    }

    /// The direction that a chart is seen from
    /// (`View3DConverter::convertFromModel`).
    fn view(&mut self, chart: Node, types: &[Node]) -> Option<View> {
        let is_pie = match types.first()?.tag_name().name() {
            "pie3DChart" => true,
            "bar3DChart" => false,
            _ => return None,
        };
        if types.iter().any(|n| !n.tag_name().name().contains("3D")) {
            let message = "a chart that combines solid and flat data is drawn flat";
            self.approximated("docx.chart-3d", message);
            return None;
        }
        let node = child(chart, "view3D");
        let angle = |name, usual| node.and_then(|n| number_of(n, name)).unwrap_or(usual);
        let elevation = angle("rotX", 15.0) as f32;
        let oblique = match node {
            Some(n) => self.is_set(n, "rAngAx", !self.office_2007),
            None => !self.office_2007,
        };
        let oblique = oblique && !is_pie;
        // Between 0 for a parallel projection and 100 for an eye close to the
        // chart; Office writes twice as much.
        let perspective = (angle("perspective", 30.0) / 2.0).floor().clamp(0.0, 100.0);
        // `ThreeDHelper::PerspectiveToCameraDistance`
        let (nearest, farthest) = (0.75, 20.0);
        let factor = 100.0 * farthest * nearest / (farthest - nearest);
        let distance = factor / (perspective + factor / farthest);
        let fill = self.wall_fill();
        Some(View {
            elevation: elevation.clamp(if is_pie { 0.0 } else { -90.0 }, 90.0),
            turn: if is_pie {
                0.0
            } else {
                (angle("rotY", 20.0) % 360.0) as f32
            },
            oblique,
            distance: (!oblique && perspective > 0.0).then_some(distance as f32),
            floor: self.wall(child(chart, "floor"), fill),
        })
    }

    /// Formatting of a wall or the floor.
    fn wall(&mut self, node: Option<Node>, fill: Option<Fill>) -> Frame {
        let stroke = (self.style < 41).then(|| self.part_line(Part::Axis));
        let default = Frame {
            fill,
            stroke,
            ..Default::default()
        };
        match node {
            Some(n) => self.frame(n, default),
            None => default,
        }
    }

    /// Default interior of walls (`spWallFloorFills`).
    fn wall_fill(&self) -> Option<Fill> {
        let dark = |amount| Some(tint(self.scheme("dk1"), amount).into());
        match self.style {
            ..33 => None,
            33 | 34 => dark(0.2),
            35..=40 => Some(tint(self.scheme(&format!("accent{}", self.style - 34)), 0.2).into()),
            _ => dark(0.95),
        }
    }

    /// Reads `c:dTable` (`DataTableConverter::convertFromModel`).
    fn data_table(&mut self, plot: Node, types: &[Node]) -> Option<DataTable> {
        let node = child(plot, "dTable")?;
        let name = types.first()?.tag_name().name();
        if !["bar", "line", "area", "stock"]
            .iter()
            .any(|kind| name.starts_with(kind))
        {
            let message = format!("the data table of a chart of type {name} was dropped");
            self.unsupported("docx.chart-data-table", message);
            return None;
        }
        let properties = child(node, "spPr");
        if self.fill(properties, None).is_some() {
            let message = "the background of a data table is white";
            self.approximated("docx.chart-data-table", message);
        }
        let stroke = (self.style < 41).then(|| self.part_line(Part::Axis));
        let is_on = |name| child(node, name).is_some_and(is_set_on);
        Some(DataTable {
            rows: is_on("showHorzBorder"),
            columns: is_on("showVertBorder"),
            outline: is_on("showOutline"),
            keys: is_on("showKeys"),
            stroke: self.stroke(properties, stroke),
            text: self.text_props(node, &self.text),
        })
    }

    fn plot_frame(&mut self, plot: Node, kind: Option<Node>) -> Frame {
        let kind = kind.map_or("", |n| n.tag_name().name());
        let fill = match self.style {
            _ if kind.contains("ie") || kind.contains("oughnut") => None,
            ..33 => Some(self.scheme("bg1").into()),
            _ => self.wall_fill(),
        };
        if kind == "bar3DChart" {
            let wall = plot.parent().and_then(|n| child(n, "backWall"));
            let fill = self.wall_fill();
            return self.wall(wall, fill);
        }
        let default = Frame {
            fill,
            ..Default::default()
        };
        self.frame(plot, default)
    }

    // Text

    /// Applies `a:defRPr` or `a:rPr` to other formatting.
    fn run_props(&self, node: Option<Node>, base: &RunProps) -> RunProps {
        let mut out = base.clone();
        let Some(node) = node else { return out };
        if let Some(size) = node.attribute("sz").and_then(integer) {
            let size = Some(Twips((size / 5).clamp(20, 32_760)));
            (out.size, out.size_complex) = (size, size);
        }
        let flag = |name| node.attribute(name).map(|value| is_on(Some(value)));
        if let Some(bold) = flag("b") {
            (out.bold, out.bold_complex) = (Some(bold), Some(bold));
        }
        if let Some(italic) = flag("i") {
            (out.italic, out.italic_complex) = (Some(italic), Some(italic));
        }
        match node.attribute("u") {
            Some("none") => out.underline = Some(None),
            Some("dbl") => {
                out.underline = Some(Some(Underline {
                    pattern: UnderlinePattern::Double,
                    ..Default::default()
                }));
            }
            Some(_) => out.underline = Some(Some(Underline::default())),
            None => {}
        }
        if let Some(strike) = node.attribute("strike") {
            out.strike = Some(strike != "noStrike");
        }
        if node.attribute("cap") == Some("all") {
            out.caps = Some(true);
        }
        let face = |name| {
            let face = child(node, name)?.attribute("typeface")?;
            match face.strip_prefix('+') {
                Some(name) => self.theme.drawing_font(name),
                None => (!face.is_empty()).then(|| face.to_owned()),
            }
        };
        out.font = face("latin").or(out.font);
        out.font_east_asia = face("ea").or(out.font_east_asia);
        out.font_complex = face("cs").or(out.font_complex);
        let fill = child(node, "solidFill").or_else(|| child(node, "gradFill"));
        let color = fill.and_then(|n| {
            color::read(n, self.colors)
                .or_else(|| n.descendants().find_map(|n| color::read(n, self.colors)))
        });
        out.color = color.map(Color::Rgb).or(out.color);
        out
    }

    /// Formatting of text next to its `c:txPr`.
    fn text_props(&self, node: Node, base: &RunProps) -> RunProps {
        self.run_props(child(node, "txPr").and_then(default_run), base)
    }

    fn paragraphs(&self, body: Node, base: &RunProps) -> Vec<Vec<LabelSpan>> {
        let paragraphs = children(body, "p").map(|p| {
            let props = child(p, "pPr").and_then(|n| child(n, "defRPr"));
            let props = self.run_props(props, base);
            let spans = p.children().filter_map(|n| {
                let name = n.tag_name().name();
                let text = match name {
                    "br" => "\n",
                    "r" | "fld" => child(n, "t").and_then(|n| n.text()).unwrap_or_default(),
                    _ => return None,
                };
                Some(LabelSpan {
                    field: match n.attribute("type").filter(|_| name == "fld") {
                        Some("VALUE" | "YVALUE") => Some(LabelField::Value),
                        Some("PERCENTAGE") => Some(LabelField::Percent),
                        Some("CATEGORYNAME" | "XVALUE") => Some(LabelField::Category),
                        Some("SERIESNAME") => Some(LabelField::Series),
                        _ => None,
                    },
                    span: Span {
                        text: text.to_owned(),
                        props: self.run_props(child(n, "rPr"), &props),
                    },
                })
            });
            spans.collect()
        });
        paragraphs.take(200).collect()
    }

    /// Title of an axis or a chart; `automatic` is the text for one that has
    /// none.
    fn title(
        &mut self,
        node: Node,
        automatic: &str,
        base: &RunProps,
        rotation: f32,
    ) -> Option<Title> {
        let base = self.text_props(node, base);
        let source = child(node, "tx");
        let rich = source.and_then(|n| child(n, "rich"));
        let mut text: Vec<Vec<Span>> = match rich {
            Some(rich) => self
                .paragraphs(rich, &base)
                .into_iter()
                .map(|spans| spans.into_iter().map(|span| span.span).collect())
                .collect(),
            None => Vec::new(),
        };
        if text.iter().flatten().all(|span| span.text.is_empty()) {
            let linked = source.and_then(|n| self.linked_text(n));
            let linked = linked.filter(|text| !text.is_empty());
            text = vec![vec![Span {
                text: linked.unwrap_or_else(|| automatic.to_owned()),
                props: base,
            }]];
        }
        if text.iter().flatten().all(|span| span.text.is_empty()) {
            return None;
        }
        let body = child(node, "txPr").or(rich);
        Some(Title {
            text,
            rotation: body.map_or(rotation, |n| turn(n).unwrap_or(rotation)),
            halos: self.title_halos(node),
            frame: self.frame(node, Frame::default()),
            position: child(node, "layout").and_then(position),
        })
    }

    /// Shadows and glows of the letters of a title: those of its first run.
    fn title_halos(&mut self, node: Node) -> Vec<Halo> {
        let rich = child(node, "tx").and_then(|n| child(n, "rich"));
        let bodies = [rich, child(node, "txPr")].into_iter().flatten();
        let mut runs = bodies.flat_map(|body| {
            let run = child(body, "p").and_then(|n| child(n, "r"));
            [run.and_then(|n| child(n, "rPr")), default_run(body)]
        });
        match runs.find_map(|n| child(n?, "effectLst")) {
            Some(list) => self.effects(list, self.colors),
            None => Vec::new(),
        }
    }

    /// The title of the chart, which can come from its only series
    /// (`ChartSpaceConverter::convertFromModel`).
    fn chart_title(&mut self, node: Node, chart: &Chart, types: &[Node]) -> Option<Title> {
        let title = child(node, "title");
        let is_deleted = self.is_set(node, "autoTitleDeleted", !self.office_2007);
        if title.is_none() && is_deleted {
            return None;
        }
        let first = chart.groups.first();
        let named = types.first().and_then(|n| child(child(*n, "ser")?, "tx"));
        let mut automatic = match first {
            Some(group)
                if chart.groups.len() == 1
                    && (group.series.len() == 1 || matches!(group.kind, GroupKind::Pie { .. })) =>
            {
                let name = group.series.first().map_or("", |series| &series.name);
                named.map_or("", |_| name).to_owned()
            }
            _ => String::new(),
        };
        let mut base = self.text.clone();
        let size = match self.own_size {
            true => base.size.map(|size| Twips(size.0 * 6 / 5)),
            false => Some(Twips(360)),
        };
        (base.size, base.size_complex) = (size, size);
        base.bold = base.bold.or(Some(true));
        let Some(title) = title else {
            let props = base;
            return (!automatic.is_empty()).then(|| Title {
                text: vec![vec![Span {
                    text: automatic,
                    props,
                }]],
                ..Default::default()
            });
        };
        // An empty text is a title that the author cleared.
        let is_cleared = child(title, "tx")
            .and_then(|n| child(n, "rich"))
            .is_some_and(|n| find(n, "t").is_none_or(|n| n.text().unwrap_or_default().is_empty()));
        // The first axes have a single named series, but others have more
        // (`bShowEmptyTitle`).
        let axis = types.first().and_then(|n| value(*n, "axId"));
        let own = types.iter().filter(|n| value(**n, "axId") == axis);
        let has_one = own.count() == 1 && first.is_some_and(|group| group.series.len() == 1);
        let is_formatted = child(title, "spPr").is_some() && child(title, "txPr").is_some();
        let is_empty = has_one && named.is_some() && is_formatted && !is_deleted;
        if automatic.is_empty() && !is_cleared && !is_empty {
            automatic = "Chart Title".to_owned();
        }
        self.title(title, &automatic, &base, 0.0)
    }

    fn legend(&mut self, node: Node) -> Legend {
        let layout = child(node, "layout").and_then(|n| child(n, "manualLayout"));
        let position = child(node, "layout").and_then(position);
        let size = |name| layout.and_then(|n| number_of(n, name));
        let size = match (size("w"), size("h")) {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
                let [x, y] = position.unwrap_or_default();
                let part = |size: f64, start: f32, mode| match layout.and_then(|n| value(n, mode)) {
                    Some("edge") => (size as f32 - start).clamp(0.0, 1.0),
                    _ => (size as f32).clamp(0.0, 1.0 - start.min(1.0)),
                };
                Some([part(w, x, "wMode"), part(h, y, "hMode")])
            }
            _ => None,
        };
        let side = value(node, "legendPos");
        let text = self.text.clone();
        Legend {
            side: match side {
                Some("l") => Side::Left,
                Some("t") => Side::Top,
                Some("b") => Side::Bottom,
                _ => Side::Right,
            },
            corner: side == Some("tr"),
            position,
            size: size.filter(|[w, h]| *w > 0.0 && *h > 0.0),
            overlay: self.is_set(node, "overlay", false),
            frame: self.frame(node, Frame::default()),
            text: self.text_props(node, &text),
            hidden: children(node, "legendEntry")
                .filter(|n| self.is_set(*n, "delete", false))
                .filter_map(|n| usize::try_from(value(n, "idx").and_then(integer)?).ok())
                .collect(),
        }
    }

    // Data

    /// Reads all series, and the axes that they use.
    fn groups(&mut self, plot: Node, types: &[Node], chart: &mut Chart) {
        let mut sets: Vec<Vec<&str>> = Vec::new();
        let mut count = 0;
        for node in types {
            let Some(mut kind) = self.kind(*node) else {
                continue;
            };
            let ids: Vec<&str> = children(*node, "axId")
                .filter_map(|n| n.attribute("val"))
                .take(2)
                .collect();
            let axes = match sets.iter().position(|set| *set == ids) {
                Some(index) => index,
                None if sets.len() >= 2 => {
                    let message = "a third pair of axes was left out";
                    self.approximated("docx.chart-axis", message);
                    0
                }
                None => {
                    sets.push(ids);
                    sets.len() - 1
                }
            };
            let mut nodes: Vec<Node> = children(*node, "ser").collect();
            // Office stores no values for a series whose cells are all hidden.
            if self.visible_only && self.cells.is_none() {
                nodes.retain(|n| {
                    let values = child(*n, "val").and_then(|n| child(n, "numRef"));
                    values.is_none_or(|n| child(n, "numCache").is_some())
                });
            }
            if nodes.len() > MAX_SERIES - count {
                self.unsupported("docx.chart-data", "a chart has too many series");
                nodes.truncate(MAX_SERIES - count);
            }
            count += nodes.len();
            let is_pie = matches!(kind, GroupKind::Pie { .. } | GroupKind::Doughnut { .. });
            let varied = self.is_set(*node, "varyColors", false)
                && types.len() == 1
                && match kind {
                    GroupKind::Area { .. } | GroupKind::Radar { filled: true, .. } => false,
                    _ => is_pie || nodes.len() == 1,
                };
            let shared = child(*node, "dLbls");
            let series: Vec<Series> = nodes
                .iter()
                .enumerate()
                .map(|(order, n)| self.series(*n, order, &kind, varied, shared))
                .collect();
            if node.tag_name().name() == "stockChart" {
                self.stock(&mut kind);
            }
            chart.groups.push(SeriesGroup {
                first_in_front: false,
                kind,
                axes,
                series,
                varied: varied || is_pie,
            });
            if chart.axes.len() <= axes {
                let set = self.axes(plot, &sets[axes], *node);
                chart.axes.push(set);
            }
            let set = &mut chart.axes[axes];
            if set.categories.names.is_empty() {
                let source = nodes.iter().find_map(|n| child(*n, "cat"));
                set.categories = source.map(|n| self.categories(n)).unwrap_or_default();
                self.date_axis(plot, &sets[axes], set);
            }
        }
        self.sort_axes(plot, types, chart);
        // Without a visible secondary axis of values, all series use the
        // primary one (`SeriesPlotterContainer::initializeCooSysAndSeriesPlotter`).
        if chart.axes.get(1).is_some_and(|set| set.y.hidden) {
            chart.groups.iter_mut().for_each(|group| group.axes = 0);
            chart.axes.truncate(1);
        }
    }

    /// Makes the axes of the group whose value axis comes first in the file
    /// the primary ones, as `PlotAreaConverter::convertFromModel` does for
    /// combined charts.
    fn sort_axes(&self, plot: Node, types: &[Node], chart: &mut Chart) {
        let [first, second] = types else { return };
        if first.tag_name().name() == second.tag_name().name() || chart.axes.len() != 2 {
            return;
        }
        let y = |n: &Node| {
            let id = children(*n, "axId").nth(1)?.attribute("val")?;
            axis_node(plot, id).filter(|n| n.tag_name().name() == "valAx")
        };
        if let (Some(first), Some(second)) = (y(first), y(second))
            && second.range().start < first.range().start
        {
            chart.axes.swap(0, 1);
            for group in &mut chart.groups {
                group.axes = 1 - group.axes.min(1);
            }
        }
    }

    fn kind(&mut self, node: Node) -> Option<GroupKind> {
        let stacking = match value(node, "grouping") {
            Some("stacked") => Stacking::Stacked,
            Some("percentStacked") => Stacking::Percent,
            _ => Stacking::None,
        };
        let part = |name, default, low, high| {
            let percent = value(node, name).map(|v| v.trim_end_matches('%'));
            percent
                .and_then(number)
                .map_or(default, |v| v / 100.0)
                .clamp(low, high) as f32
        };
        let line = |reader: &mut Self, name| {
            let n = child(node, name)?;
            let default = reader.part_line(Part::Other);
            reader.stroke(child(n, "spPr"), Some(default))
        };
        let start = (number_of(node, "firstSliceAng").unwrap_or(0.0) % 360.0) as f32;
        Some(match node.tag_name().name() {
            "barChart" | "bar3DChart" => GroupKind::Bar {
                horizontal: value(node, "barDir") == Some("bar"),
                stacking,
                gap: part("gapWidth", 1.5, 0.0, 5.0),
                overlap: part("overlap", 0.0, -1.0, 1.0),
                connectors: line(self, "serLines").filter(|_| stacking != Stacking::None),
                deep: value(node, "grouping") == Some("standard"),
            },
            "lineChart" | "line3DChart" | "stockChart" => GroupKind::Line {
                stacking,
                high_low: line(self, "hiLowLines"),
                drop: line(self, "dropLines"),
                up_down: child(node, "upDownBars").map(|n| Box::new(self.up_down_bars(n))),
            },
            "areaChart" | "area3DChart" => GroupKind::Area {
                stacking,
                drop: line(self, "dropLines"),
            },
            "pieChart" => GroupKind::Pie {
                start,
                leftward: false,
                second: None,
            },
            "pie3DChart" => {
                let view = node
                    .ancestors()
                    .find_map(|n| child(n, "view3D"))
                    .and_then(|n| number_of(n, "rotY"));
                GroupKind::Pie {
                    start: (view.unwrap_or(0.0) % 360.0) as f32,
                    leftward: false,
                    second: None,
                }
            }
            "ofPieChart" => {
                // The file can also choose the points by their values
                // (`splitType`), which LibreOffice does not read.
                if !matches!(value(node, "splitType"), None | Some("auto" | "pos")) {
                    let message = "the last points of a pie chart are in its second plot, not \
                                   those with small values";
                    self.approximated("docx.chart-of-pie", message);
                }
                let points = value(node, "splitPos").and_then(integer).unwrap_or(2);
                GroupKind::Pie {
                    start: 0.0,
                    leftward: false,
                    second: Some(SecondPlot {
                        points: usize::try_from(points).unwrap_or(0),
                        bar: value(node, "ofPieType") == Some("bar"),
                    }),
                }
            }
            "doughnutChart" => GroupKind::Doughnut {
                start,
                leftward: false,
            },
            "scatterChart" => GroupKind::Scatter,
            "bubbleChart" => GroupKind::Bubble {
                scale: part("bubbleScale", 1.0, 0.0, 3.0),
                diameter: value(node, "sizeRepresents") == Some("w"),
            },
            "radarChart" => GroupKind::Radar {
                filled: value(node, "radarStyle") == Some("filled"),
                leftward: false,
                rings: None,
            },
            name => {
                let message = format!("the data of a chart of type {name} was dropped");
                self.unsupported("docx.chart-type", message);
                return None;
            }
        })
    }

    /// Defaults of a stock chart, whose series have no lines of their own.
    fn stock(&self, kind: &mut GroupKind) {
        if let GroupKind::Line { stacking, .. } = kind {
            *stacking = Stacking::None;
        }
    }

    fn up_down_bars(&mut self, node: Node) -> UpDownBars {
        let dark = self.scheme("dk1");
        let accent = (self.style - 3) % 8 + 1;
        let color = self.scheme(&format!("accent{accent}"));
        let (up, down) = match (self.style - 1) % 8 {
            0 => (tint(dark, 0.25), tint(dark, 0.85)),
            1 => (tint(dark, 0.05), tint(dark, 0.95)),
            _ => (tint(color, 0.25), shade(color, 0.25)),
        };
        let line = match self.style {
            17..=32 | 41.. => None,
            _ => Some(self.part_line(Part::Other)),
        };
        let halos = self.point_halos();
        let mut frame = |name, color: Rgb| {
            let default = Frame {
                fill: Some(color.into()),
                stroke: line,
                halos: halos.clone(),
            };
            match child(node, name) {
                Some(n) => self.frame(n, default),
                None => default,
            }
        };
        UpDownBars {
            up: frame("upBars", up),
            down: frame("downBars", down),
            gap: number_of(node, "gapWidth").map_or(1.5, |v| (v / 100.0).clamp(0.0, 5.0)) as f32,
        }
    }

    /// The cells that a source refers to, if they are in the document. The
    /// chart also has a copy of them, which can be old.
    fn referred_cells(&mut self, node: Node) -> Option<CellData> {
        let reference = find(node, "f")?.text()?;
        let mut data = self.cells?(reference, self.visible_only)?;
        let limit = MAX_POINTS.min(MAX_VALUES - self.values);
        if data.points.len() > limit {
            self.unsupported("docx.chart-data", "a chart has too many points");
            data.points.truncate(limit);
        }
        self.values += data.points.len();
        Some(data)
    }

    /// The text that a name or a title refers to.
    fn linked_text(&mut self, node: Node) -> Option<String> {
        let copy = find(node, "v").and_then(|n| n.text());
        let texts = self.referred_cells(node).and_then(|data| {
            let points = data.points.into_iter();
            let texts = points
                .filter(|point| *point != Point::Empty)
                .map(|p| match p {
                    Point::Text(text) => Some(text),
                    // The copy has numbers in their format.
                    _ if copy.is_some() => None,
                    Point::Number(value) => Some(value.to_string()),
                    Point::Empty => None,
                });
            texts.collect::<Option<Vec<_>>>()
        });
        match texts {
            Some(texts) => Some(texts.join(" ")),
            None => copy.map(str::to_owned),
        }
    }

    /// The part of a reference or literal that holds the points.
    fn cache<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
        node.descendants().find(|n| {
            matches!(
                n.tag_name().name(),
                "numCache" | "numLit" | "strCache" | "strLit"
            )
        })
    }

    /// Texts of points with their indexes, and the number of points.
    fn points<'a>(&mut self, cache: Node<'a, '_>) -> (Vec<(usize, &'a str)>, usize) {
        let count = value(cache, "ptCount").and_then(integer).unwrap_or(0);
        let mut points = Vec::new();
        let mut size = usize::try_from(count).unwrap_or(0);
        for n in children(cache, "pt") {
            let index = n.attribute("idx").and_then(integer);
            let index = index.and_then(|v| usize::try_from(v).ok());
            if let (Some(index), Some(v)) = (index, child(n, "v")) {
                points.push((index, v.text().unwrap_or_default()));
                size = size.max(index.saturating_add(1));
            }
        }
        let limit = MAX_POINTS.min(MAX_VALUES - self.values);
        if size > limit {
            self.unsupported("docx.chart-data", "a chart has too many points");
            size = limit;
            points.retain(|(index, _)| *index < limit);
        }
        self.values += size;
        (points, size)
    }

    /// Numbers of a source, and their format.
    fn numbers(&mut self, node: Option<Node>) -> (Vec<Option<f64>>, String) {
        if let Some(data) = node.and_then(|n| self.referred_cells(n)) {
            // Text counts as 0, as below.
            let points = data.points.into_iter().map(|point| match point {
                Point::Empty => None,
                Point::Number(value) => Some(value),
                Point::Text(_) => Some(0.0),
            });
            return (points.collect(), data.format.unwrap_or_default());
        }
        let Some(cache) = node.and_then(Self::cache) else {
            return Default::default();
        };
        let (points, size) = self.points(cache);
        let mut out = vec![None; size];
        for (index, text) in points {
            if let Some(slot) = out.get_mut(index) {
                // Values that are not numbers count as 0, as in LibreOffice.
                *slot = Some(number(text).unwrap_or(0.0));
            }
        }
        (out, format_code(cache))
    }

    fn categories(&mut self, node: Node) -> Categories {
        if let Some(cache) = find(node, "multiLvlStrCache") {
            return self.levels(cache);
        }
        let copy = Self::cache(node);
        if let Some(data) = self.referred_cells(node) {
            let is_number = |point: &Point| matches!(point, Point::Number(_));
            // The copy of a reference to text has numbers in their format.
            let is_text = copy.is_some_and(|n| n.tag_name().name().starts_with("str"));
            if !is_text || !data.points.iter().any(is_number) {
                let points = data.points.into_iter();
                return Categories {
                    names: points
                        .map(|point| match point {
                            Point::Empty => Category::default(),
                            Point::Number(value) => Category::Number(value),
                            Point::Text(text) => Category::Text(text),
                        })
                        .collect(),
                    format: data.format.unwrap_or_default(),
                    levels: Vec::new(),
                };
            }
        }
        let Some(cache) = copy else {
            return Categories::default();
        };
        let (points, size) = self.points(cache);
        let mut names = vec![Category::default(); size];
        let is_number = cache.tag_name().name().starts_with("num");
        for (index, text) in points {
            if let Some(slot) = names.get_mut(index) {
                *slot = match number(text).filter(|_| is_number) {
                    Some(value) => Category::Number(value),
                    None => Category::Text(text.to_owned()),
                };
            }
        }
        Categories {
            names,
            format: format_code(cache),
            levels: Vec::new(),
        }
    }

    fn levels(&mut self, cache: Node) -> Categories {
        let mut out = Categories::default();
        let count = value(cache, "ptCount").and_then(integer).unwrap_or(0);
        for (level, node) in children(cache, "lvl").take(8).enumerate() {
            let (points, size) = self.points(node);
            if level > 0 {
                let owned = points.into_iter().map(|(i, text)| (i, text.to_owned()));
                out.levels.push(owned.collect());
                continue;
            }
            let size = size.max(usize::try_from(count).unwrap_or(0).min(MAX_POINTS));
            out.names = vec![Category::default(); size];
            for (index, text) in points {
                if let Some(slot) = out.names.get_mut(index) {
                    *slot = Category::Text(text.to_owned());
                }
            }
        }
        out
    }

    fn series(
        &mut self,
        node: Node,
        order: usize,
        kind: &GroupKind,
        varied: bool,
        shared: Option<Node>,
    ) -> Series {
        let index = value(node, "idx").and_then(integer);
        let index = index.and_then(|v| usize::try_from(v).ok()).unwrap_or(order);
        let is_pair = matches!(kind, GroupKind::Scatter | GroupKind::Bubble { .. });
        let source = |name| child(node, name);
        let (values, format) = self.numbers(source("val").or(source("yVal")));
        let positions = match source("xVal").filter(|_| is_pair) {
            // Positions that are text are counted.
            Some(n) if find(n, "strCache").is_some() || find(n, "strLit").is_some() => Vec::new(),
            n => self.numbers(n).0,
        };
        let name = child(node, "tx").and_then(|n| self.linked_text(n));
        let name = name.unwrap_or_default();
        let shown_name = match name.is_empty() {
            true => format!("Series{}", order + 1),
            false => name.clone(),
        };
        let properties = child(node, "spPr");
        if self.is_set(node, "invertIfNegative", false)
            && values.iter().flatten().any(|value| *value < 0.0)
        {
            let message = "bars for negative values have the colour of the others";
            self.approximated("docx.chart-invert", message);
        }
        let style = self.series_style(node, kind, index);
        let mut points = BTreeMap::new();
        let is_pie = matches!(kind, GroupKind::Pie { .. } | GroupKind::Doughnut { .. });
        let own_fill = properties.is_some_and(|n| {
            let mut children = n.children();
            children.any(|n| n.tag_name().name().ends_with("Fill"))
        });
        let is_filled = !matches!(
            kind,
            GroupKind::Line { .. } | GroupKind::Scatter | GroupKind::Radar { .. }
        );
        if varied && is_filled && (is_pie || !own_fill) {
            // One more stands for all points in a second plot.
            let more = matches!(
                kind,
                GroupKind::Pie {
                    second: Some(_),
                    ..
                }
            );
            for i in 0..values.len() + usize::from(more) {
                let color = self.series_color(i, values.len().saturating_sub(1));
                let mut point = style.clone();
                point.frame.fill = Some(self.series_fill(color));
                points.insert(i, point);
            }
        }
        for n in children(node, "dPt") {
            let i = value(n, "idx").and_then(integer);
            if let Some(i) = i.and_then(|v| usize::try_from(v).ok())
                && i < values.len()
            {
                // Only points without formatting have a colour of their own.
                let inherits = properties.is_some() && child(n, "spPr").is_none();
                let base = match points.get(&i).filter(|_| !inherits) {
                    Some(point) => point.clone(),
                    None => style.clone(),
                };
                let point = self.point_style(n, base, kind);
                points.insert(i, point);
            }
        }
        let labels = child(node, "dLbls").or(shared);
        let (labels, point_labels) = self.labels(node, labels, &format, values.len(), is_pie);
        Series {
            positions,
            sizes: match kind {
                GroupKind::Bubble { .. } => self.numbers(source("bubbleSize")).0,
                _ => Vec::new(),
            },
            line: match kind {
                GroupKind::Line { .. } | GroupKind::Scatter
                    if self.is_set(node, "smooth", false) =>
                {
                    LineShape::Smooth
                }
                _ => LineShape::Straight,
            },
            trend_lines: children(node, "trendline")
                .take(16)
                .filter_map(|n| self.trend_line(n, &shown_name))
                .collect(),
            name,
            error_bars: children(node, "errBars")
                .take(2)
                .filter_map(|n| self.error_bars(n))
                .collect(),
            solid: match value(node, "shape").or_else(|| value(node.parent()?, "shape")) {
                Some("cylinder") => Solid::Cylinder,
                Some("cone" | "coneToMax") => Solid::Cone,
                Some("pyramid" | "pyramidToMax") => Solid::Pyramid,
                _ => Solid::Block,
            },
            values,
            format,
            style,
            points,
            labels,
            point_labels,
            ..Default::default()
        }
    }

    fn series_style(&mut self, node: Node, kind: &GroupKind, index: usize) -> PointStyle {
        let color = self.series_color(index, self.last_series);
        let explosion = number_of(node, "explosion").unwrap_or(0.0) / 100.0;
        let explosion = explosion.clamp(0.0, 1.0) as f32;
        let is_line = matches!(
            kind,
            GroupKind::Line { .. } | GroupKind::Scatter | GroupKind::Radar { filled: false, .. }
        );
        if !is_line {
            let default = Frame {
                fill: Some(self.series_fill(color)),
                stroke: self.filled_outline(index),
                halos: self.point_halos(),
            };
            return PointStyle {
                frame: self.frame(node, default),
                marker: None,
                explosion,
            };
        }
        let default = Frame {
            stroke: Some(self.series_line(index)),
            ..Default::default()
        };
        let frame = Frame {
            fill: None,
            ..self.frame(node, default)
        };
        // `VDataSeries::getSymbolProperties` skips the first symbol.
        let is_pair = usize::from(child(node, "xVal").is_some());
        let color = frame.stroke.map_or(color, |stroke| stroke.color);
        PointStyle {
            frame,
            marker: self.marker(child(node, "marker"), index + is_pair, color, None),
            explosion: 0.0,
        }
    }

    /// Reads `c:marker` (`TypeGroupConverter::convertMarker`).
    fn marker(
        &mut self,
        node: Option<Node>,
        index: usize,
        color: Rgb,
        base: Option<&Marker>,
    ) -> Option<Marker> {
        // The order of LibreOffice's symbols, without those that are drawn
        // nowhere else.
        const AUTOMATIC: [Symbol; 8] = [
            Symbol::Square,
            Symbol::Diamond,
            Symbol::TriangleDown,
            Symbol::Triangle,
            Symbol::TriangleRight,
            Symbol::TriangleLeft,
            Symbol::Circle,
            Symbol::Star,
        ];
        let symbol = match node.and_then(|n| value(n, "symbol")) {
            Some("none") => return None,
            Some("square") => Symbol::Square,
            Some("diamond") => Symbol::Diamond,
            Some("triangle") => Symbol::Triangle,
            Some("x") => Symbol::Cross,
            Some("star") => Symbol::Star,
            Some("dot") => Symbol::Dot,
            Some("dash") => Symbol::Dash,
            Some("circle") => Symbol::Circle,
            Some("plus") => Symbol::Plus,
            _ => base.map_or(AUTOMATIC[index % 8], |base| base.symbol),
        };
        let size = node
            .and_then(|n| number_of(n, "size"))
            .map(|v| v.clamp(2.0, 72.0) as f32 * 20.0);
        let line = Stroke::solid(color, 15.0);
        let frame = match base {
            Some(base) => base.frame.clone(),
            None => Frame {
                fill: Some(color.into()),
                stroke: Some(line),
                halos: self.point_halos(),
            },
        };
        Some(Marker {
            symbol,
            size: size.unwrap_or(base.map_or(100.0, |base| base.size)),
            frame: match node {
                Some(n) => self.frame(n, frame),
                None => frame,
            },
        })
    }

    /// Reads `c:dPt` on top of the formatting of the series.
    fn point_style(&mut self, node: Node, base: PointStyle, kind: &GroupKind) -> PointStyle {
        let explosion = number_of(node, "explosion");
        let frame = self.frame(node, base.frame);
        let is_line = matches!(
            kind,
            GroupKind::Line { .. } | GroupKind::Scatter | GroupKind::Radar { filled: false, .. }
        );
        let marker = match child(node, "marker") {
            Some(n) if is_line => {
                let color = frame.stroke.map_or(Rgb(0, 0, 0), |stroke| stroke.color);
                self.marker(Some(n), 0, color, base.marker.as_ref())
            }
            _ => base.marker,
        };
        PointStyle {
            frame,
            marker,
            explosion: explosion.map_or(base.explosion, |v| (v / 100.0).clamp(0.0, 1.0) as f32),
        }
    }

    /// Reads `c:dLbls` (`lclConvertLabelFormatting`).
    fn labels(
        &mut self,
        series: Node,
        node: Option<Node>,
        source_format: &str,
        count: usize,
        is_pie: bool,
    ) -> (Option<DataLabels>, BTreeMap<usize, Option<DataLabels>>) {
        let Some(node) = node else {
            return Default::default();
        };
        let base = DataLabels {
            format: source_format.to_owned(),
            props: self.text.clone(),
            ..Default::default()
        };
        let common = self.label(node, &base, None, is_pie);
        let ranges = find(series, "datalabelsRange").and_then(|n| child(n, "dlblRangeCache"));
        let mut points = BTreeMap::new();
        for n in children(node, "dLbl") {
            let index = value(n, "idx").and_then(integer);
            let Some(index) = index.and_then(|v| usize::try_from(v).ok()) else {
                continue;
            };
            if index >= count {
                continue;
            }
            let cell = ranges.and_then(|cache| {
                let mut points = children(cache, "pt");
                let point = points.find(|n| {
                    let own = n.attribute("idx").and_then(integer);
                    own.and_then(|v| usize::try_from(v).ok()) == Some(index)
                })?;
                child(point, "v")?.text()
            });
            let base = common.as_ref().unwrap_or(&base);
            let label = self.label(n, base, Some(cell.unwrap_or_default()), is_pie);
            points.insert(index, label);
        }
        let is_shown = |label: &DataLabels| {
            label.value || label.percent || label.category || label.series || label.size
        };
        (common.filter(is_shown), points)
    }

    /// One `c:dLbls`, or a `c:dLbl` with the text of the cell it can show.
    fn label(
        &mut self,
        node: Node,
        base: &DataLabels,
        cell: Option<&str>,
        is_pie: bool,
    ) -> Option<DataLabels> {
        if self.is_set(node, "delete", false) {
            return None;
        }
        let names = [
            "showVal",
            "showPercent",
            "showCatName",
            "showSerName",
            "showLegendKey",
            "showBubbleSize",
        ];
        // In Office 2007, a point without any of these keeps those of the
        // series.
        let keep = cell.is_some()
            && self.office_2007
            && names[..5].iter().all(|name| child(node, name).is_none());
        let own = [
            base.value,
            base.percent,
            base.category,
            base.series,
            base.key,
            base.size,
        ];
        let [value_shown, percent, category, name, key, size] = std::array::from_fn(|i| {
            if keep {
                return own[i];
            }
            let absent = !self.office_2007 && i < 5;
            match value(node, names[i]) {
                Some(value) => is_on(Some(value)),
                None => absent,
            }
        });
        let percent = percent && is_pie;
        let separator = child(node, "separator").and_then(|n| n.text());
        let format = child(node, "numFmt").and_then(|n| n.attribute("formatCode"));
        let linked = child(node, "numFmt")
            .and_then(|n| n.attribute("sourceLinked"))
            .is_none_or(|v| is_on(Some(v)));
        let format = match format {
            Some(code) if percent && !value_shown => match linked || is_general(code) {
                true => "0%".to_owned(),
                false => code.to_owned(),
            },
            Some(code) if !code.is_empty() => code.to_owned(),
            _ if percent && !value_shown => "0%".to_owned(),
            _ => base.format.clone(),
        };
        let props = self.text_props(node, &base.props);
        let rich = child(node, "tx").and_then(|n| child(n, "rich"));
        let mut text = rich.map(|n| self.paragraphs(n, &props));
        if let Some(cell) = cell
            && let Some(rich) = rich
        {
            // The text of a field for a cell comes from the cached range.
            let is_cell = |n: &Node| n.attribute("type") == Some("CELLRANGE");
            let runs = children(rich, "p").map(|p| {
                p.children()
                    .filter(|n| matches!(n.tag_name().name(), "br" | "r" | "fld"))
                    .collect::<Vec<_>>()
            });
            for (nodes, spans) in runs.zip(text.iter_mut().flatten()) {
                for (_, span) in nodes.iter().zip(spans).filter(|(n, _)| is_cell(n)) {
                    span.span.text = cell.to_owned();
                }
            }
        }
        text = text.filter(|text| text.iter().any(|spans| !spans.is_empty()));
        if text.is_none() && find(node, "showDataLabelsRange").is_some_and(is_set_on) {
            let message = "labels do not show the cells they are linked to";
            self.approximated("docx.chart-label", message);
        }
        let shift = child(node, "layout").and_then(|n| child(n, "manualLayout"));
        let shift = |name| {
            let value = shift.and_then(|n| number_of(n, name)).unwrap_or(0.0);
            value.clamp(-1.0, 1.0) as f32
        };
        let own_text = child(node, "txPr").or(rich);
        Some(DataLabels {
            value: value_shown,
            percent,
            category,
            series: name,
            size,
            key,
            separator: match separator {
                Some(text) => text.to_owned(),
                None if cell.is_some() && !base.separator.is_empty() => base.separator.clone(),
                None if percent && !value_shown => "\n".to_owned(),
                None => "; ".to_owned(),
            },
            format,
            text,
            position: value(node, "dLblPos")
                .and_then(label_position)
                .or(base.position),
            offset: [shift("x"), shift("y")],
            props,
            rotation: own_text.and_then(|n| turn(n)).unwrap_or(base.rotation),
            frame: self.frame(node, base.frame.clone()),
            leader: match cell {
                Some(_) => base.leader,
                // The extension for other charts than pies comes last.
                None => node
                    .descendants()
                    .rfind(|n| n.tag_name().name() == "showLeaderLines")
                    .is_some_and(is_set_on),
            },
        })
    }

    fn trend_line(&mut self, node: Node, series: &str) -> Option<TrendLine> {
        let whole = |name, default: i32| value(node, name).and_then(integer).unwrap_or(default);
        let (kind, title) = match value(node, "trendlineType").unwrap_or("linear") {
            "linear" => (Trend::Linear, "Linear"),
            "log" => (Trend::Logarithmic, "Logarithmic"),
            "exp" => (Trend::Exponential, "Exponential"),
            "power" => (Trend::Power, "Power"),
            "poly" => (
                Trend::Polynomial(whole("order", 2).clamp(1, 6) as u8),
                "Polynomial",
            ),
            "movingAvg" => (
                Trend::MovingAverage(whole("period", 2).clamp(2, 255) as usize),
                "Moving average",
            ),
            _ => return None,
        };
        let equation = self.equation(node);
        let line = self.part_line(Part::Other);
        let name = child(node, "name").and_then(|n| n.text());
        let distance = |name| number_of(node, name).unwrap_or(0.0).max(0.0);
        Some(TrendLine {
            kind,
            name: match name {
                Some(name) => name.to_owned(),
                None => format!("{title} ({series})"),
            },
            stroke: self.stroke(child(node, "spPr"), Some(line)),
            forward: distance("forward"),
            backward: distance("backward"),
            intercept: number_of(node, "intercept"),
            equation,
        })
    }

    /// Text next to a trend line (`TrendlineConverter::convertFromModel`).
    fn equation(&mut self, node: Node) -> Option<Equation> {
        let [formula, fit] = ["dispEq", "dispRSqr"].map(|name| self.is_set(node, name, false));
        if !formula && !fit {
            return None;
        }
        let label = child(node, "trendlineLbl");
        // LibreOffice's importer does not read any of these.
        let has = |name| label.and_then(|n| child(n, name));
        let format = has("numFmt").and_then(|n| n.attribute("formatCode"));
        let ignored = [
            (
                has("tx").is_some(),
                "the edited text of a trend line is replaced by its equation",
            ),
            (
                has("layout").is_some_and(|n| child(n, "manualLayout").is_some()),
                "the equation of a trend line is at its usual place, not where it was moved",
            ),
            (
                format.is_some_and(|code| !is_general(code)),
                "the numbers in the equation of a trend line have all digits",
            ),
        ];
        for (_, message) in ignored.into_iter().filter(|(is_set, _)| *is_set) {
            self.approximated("docx.chart-trend-equation", message);
        }
        let base = self.text.clone();
        Some(Equation {
            formula,
            fit,
            format: String::new(),
            position: None,
            props: label.map_or(base.clone(), |n| self.text_props(n, &base)),
            frame: match label {
                Some(n) => self.frame(n, Frame::default()),
                None => Frame::default(),
            },
        })
    }

    fn error_bars(&mut self, node: Node) -> Option<ErrorBars> {
        let amount = number_of(node, "val").unwrap_or(0.0);
        let amount = match value(node, "errValType").unwrap_or("fixedVal") {
            "cust" => ErrorAmount::Each(
                self.numbers(child(node, "plus")).0,
                self.numbers(child(node, "minus")).0,
            ),
            "percentage" => ErrorAmount::Fraction(amount / 100.0),
            "stdDev" => ErrorAmount::Deviation(amount),
            "stdErr" => ErrorAmount::StandardError,
            _ => ErrorAmount::Fixed(amount),
        };
        let kind = value(node, "errBarType").unwrap_or("both");
        let line = self.part_line(Part::Other);
        Some(ErrorBars {
            horizontal: value(node, "errDir") == Some("x"),
            amount,
            directions: [kind != "minus", kind != "plus"],
            caps: !self.is_set(node, "noEndCap", !self.office_2007),
            stroke: self.stroke(child(node, "spPr"), Some(line)),
        })
    }

    // Axes

    fn axes(&mut self, plot: Node, ids: &[&str], group: Node) -> Axes {
        let nodes = [0, 1].map(|i| axis_node(plot, ids.get(i)?));
        let between = nodes[1].and_then(|n| value(n, "crossBetween"));
        let name = group.tag_name().name();
        let between = match between {
            _ if name == "bar3DChart" || child(plot, "dTable").is_some() => true,
            _ if name == "radarChart" => false,
            Some(value) => value == "between",
            None => matches!(
                name,
                "barChart" | "lineChart" | "line3DChart" | "stockChart"
            ),
        };
        let is_bar = name.starts_with("bar") && value(group, "barDir") == Some("bar");
        let is_pair = matches!(name, "scatterChart" | "bubbleChart");
        let mut set = Axes {
            x: self.axis(nodes[0], is_bar),
            y: self.axis(nodes[1], !is_bar),
            categories: Categories::default(),
        };
        if !is_pair {
            set.x.kind = AxisKind::Category { between };
        }
        if name == "radarChart" {
            set.x.stroke = None;
        }
        set
    }

    /// Switches to dates if the names of the categories are dates
    /// (`lcl_fillDateCategories` in `ExplicitCategoriesProvider.cxx`).
    fn date_axis(&self, plot: Node, ids: &[&str], set: &mut Axes) {
        let AxisKind::Category { between } = set.x.kind else {
            return;
        };
        let Some(node) = ids.first().and_then(|id| axis_node(plot, id)) else {
            return;
        };
        let is_date = is_date_format(&set.categories.format);
        let is_wanted =
            node.tag_name().name() == "dateAx" || (is_date && self.is_set(node, "auto", false));
        let names = &set.categories.names;
        let is_number = |name: &Category| matches!(name, Category::Number(_));
        let is_text = |name: &Category| !is_number(name) && *name != Category::default();
        if is_wanted && names.iter().any(is_number) && !names.iter().any(is_text) {
            set.x.kind = AxisKind::Date { between };
        }
    }

    fn axis(&mut self, node: Option<Node>, vertical: bool) -> Axis {
        let Some(node) = node else {
            return Axis {
                hidden: true,
                ..Default::default()
            };
        };
        let scaling = child(node, "scaling");
        let limit = |name| scaling.and_then(|n| number_of(n, name));
        let mut title_text = self.text.clone();
        title_text.bold = title_text.bold.or(Some(true));
        let line = self.part_line(Part::Axis);
        let mut grid = |name, part| {
            let n = child(node, name)?;
            let default = self.part_line(part);
            self.stroke(child(n, "spPr"), Some(default))
        };
        let major_grid = grid("majorGridlines", Part::MajorGrid);
        let minor_grid = grid("minorGridlines", Part::MinorGrid);
        if child(node, "dispUnits").is_some() {
            let message = "values on an axis are written in full instead of in larger units";
            self.approximated("docx.chart-display-units", message);
        }
        let ticks = |name| {
            let default = if self.office_2007 {
                (name == "majorTickMark").then_some("out")
            } else {
                Some("cross")
            };
            let kind = value(node, name).or(default);
            Ticks {
                inside: matches!(kind, Some("in" | "cross")),
                outside: matches!(kind, Some("out" | "cross")),
            }
        };
        let (major_ticks, minor_ticks) = (ticks("majorTickMark"), ticks("minorTickMark"));
        let unit = |name| match value(node, name) {
            Some("months") => DateUnit::Month,
            Some("years") => DateUnit::Year,
            _ => DateUnit::Day,
        };
        let is_upright = matches!(value(node, "axPos"), Some("l" | "r"));
        let body = child(node, "txPr");
        Axis {
            kind: AxisKind::Value,
            hidden: self.is_set(node, "delete", false),
            min: limit("min"),
            max: limit("max"),
            log: limit("logBase").filter(|base| (2.0..=1000.0).contains(base)),
            major: number_of(node, "majorUnit").filter(|v| *v > 0.0),
            minor: number_of(node, "minorUnit").filter(|v| *v > 0.0),
            minor_parts: None,
            units: DateUnits {
                base: child(node, "baseTimeUnit").map(|_| unit("baseTimeUnit")),
                major: unit("majorTimeUnit"),
                minor: unit("minorTimeUnit"),
            },
            reversed: scaling.and_then(|n| value(n, "orientation")) == Some("maxMin"),
            crossing: match number_of(node, "crossesAt") {
                Some(value) => Crossing::At(value),
                None => match value(node, "crosses") {
                    Some("min") => Crossing::Min,
                    Some("max") => Crossing::Max,
                    _ => Crossing::Zero,
                },
            },
            major_ticks,
            minor_ticks,
            major_grid,
            minor_grid,
            labels: match value(node, "tickLblPos") {
                Some("none") => LabelPlace::None,
                Some("high") => LabelPlace::High,
                Some("low") => LabelPlace::Low,
                _ => LabelPlace::Axis,
            },
            format: child(node, "numFmt")
                .and_then(|n| n.attribute("formatCode"))
                .unwrap_or_default()
                .to_owned(),
            text: self.text_props(node, &self.text),
            fit: LabelFit::Wrap,
            rotation: body
                .and_then(degrees)
                // Office writes -1000 for automatic.
                .filter(|degrees| (-90.0..=90.0).contains(degrees)),
            stroke: self.stroke(child(node, "spPr"), Some(line)),
            label_step: value(node, "tickLblSkip")
                .and_then(integer)
                .map_or(0, |v| v.clamp(0, MAX_POINTS as i32) as usize),
            title: child(node, "title").and_then(|n| {
                let turned = vertical && is_upright;
                self.title(
                    n,
                    "Axis Title",
                    &title_text,
                    if turned { -90.0 } else { 0.0 },
                )
            }),
        }
    }
}

/// Whether what has these effects is drawn with shadows and glows.
fn has_halos(list: Node) -> bool {
    let named =
        |n: Option<Node>, names: &[&str]| n.is_some_and(|n| names.contains(&n.tag_name().name()));
    if named(list.parent(), &["defRPr", "rPr"]) {
        return list.ancestors().any(|n| named(Some(n), &["title"]));
    }
    let owner = list.parent().and_then(|n| n.parent());
    let is_point = named(owner, &["ser", "dPt"]);
    let is_solid = |n| named(Some(n), &["bar3DChart", "pie3DChart"]);
    if is_point && list.ancestors().any(is_solid) {
        return false;
    }
    let others = [
        "chartSpace",
        "plotArea",
        "plotSurface",
        "title",
        "legend",
        "marker",
        "dLbls",
        "dLbl",
        "upBars",
        "downBars",
        "trendlineLbl",
        // Those of the charts of Office 2016.
        "series",
        "dataPt",
        "dataLabels",
        "dataLabel",
    ];
    is_point || named(owner, &others)
}

fn label_position(name: &str) -> Option<LabelPosition> {
    Some(match name {
        "outEnd" => LabelPosition::OutsideEnd,
        "inEnd" => LabelPosition::InsideEnd,
        "ctr" => LabelPosition::Center,
        "inBase" => LabelPosition::InsideBase,
        "t" => LabelPosition::Above,
        "b" => LabelPosition::Below,
        "l" => LabelPosition::Left,
        "r" => LabelPosition::Right,
        "bestFit" => LabelPosition::BestFit,
        _ => return None,
    })
}

fn is_set_on(node: Node) -> bool {
    is_on(node.attribute("val"))
}

fn is_general(code: &str) -> bool {
    code.is_empty() || code.eq_ignore_ascii_case("general")
}

fn is_pie(types: &[Node]) -> bool {
    types.first().is_some_and(|n| {
        let name = n.tag_name().name();
        name.contains("ie") || name.starts_with("doughnut")
    })
}

/// Whether a line chart has cells with text or errors but no empty ones
/// (`lcl_useWorkaroundForNoGapInOOXML`).
fn has_text_values(types: &[Node]) -> bool {
    let Some(first) = types.first().filter(|n| n.tag_name().name() == "lineChart") else {
        return false;
    };
    let mut found = false;
    for cache in children(*first, "ser")
        .filter_map(|n| child(n, "val"))
        .filter_map(Reader::cache)
    {
        let count = value(cache, "ptCount").and_then(integer).unwrap_or(0);
        let points = children(cache, "pt").count();
        if usize::try_from(count).is_ok_and(|count| count > points) {
            return false;
        }
        let mut texts = children(cache, "pt").filter_map(|n| child(n, "v"));
        found |= texts.any(|n| n.text().and_then(number).is_none());
    }
    found
}

/// Default run properties in the first paragraph of a text body.
fn default_run<'a, 'i>(body: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    child(child(child(body, "p")?, "pPr")?, "defRPr")
}

/// The turn of a text body in degrees. Office allows -90 to 90
/// (`ObjectFormatter::convertTextRotation`).
fn turn(body: Node) -> Option<f32> {
    let degrees = degrees(body)?;
    Some(match degrees {
        -90.0..=90.0 => degrees,
        _ => 0.0,
    })
}

fn degrees(body: Node) -> Option<f32> {
    let turn = number(child(body, "bodyPr")?.attribute("rot")?)?;
    Some((turn / 60_000.0) as f32)
}

fn format_code(cache: Node) -> String {
    let code = child(cache, "formatCode").and_then(|n| n.text());
    code.unwrap_or_default().to_owned()
}

fn axis_node<'a, 'i>(plot: Node<'a, 'i>, id: &str) -> Option<Node<'a, 'i>> {
    plot.children()
        .filter(|n| n.tag_name().name().ends_with("Ax"))
        .find(|n| value(*n, "axId") == Some(id))
}

/// The corner in `c:layout`. Only positions that count from the edge of the
/// chart are known; those relative to the usual place are not, as in
/// `LayoutConverter::convertFromModel`.
fn position(layout: Node) -> Option<[f32; 2]> {
    let n = child(layout, "manualLayout")?;
    let edge = |mode, name| {
        let is_edge = value(n, mode) == Some("edge");
        let position = number_of(n, name).filter(|v| is_edge && *v >= 0.0)?;
        Some(position.min(1.0) as f32)
    };
    Some([edge("xMode", "x")?, edge("yMode", "y")?])
}

fn plot_position(layout: Node, is_pie: bool) -> Option<PlotPosition> {
    let [x, y] = position(layout)?;
    let n = child(layout, "manualLayout")?;
    let size = |mode, name, start: f32| {
        let size = number_of(n, name)?.min(1.0) as f32;
        let size = match value(n, mode) {
            Some("edge") => size - start,
            _ => size,
        };
        (size > 0.0).then_some(size)
    };
    Some(PlotPosition {
        region: Region {
            x,
            y,
            width: size("wMode", "w", x)?,
            height: size("hMode", "h", y)?,
        },
        with_labels: value(n, "layoutTarget") != Some("inner") && !is_pie,
    })
}

/// Keeps `amount` of a colour and fills up with white, in light instead of in
/// stored values (`Color::getColor`).
fn tint(color: Rgb, amount: f32) -> Rgb {
    linear(color, |light| 1.0 - (1.0 - light) * amount)
}

/// Keeps `amount` of a colour and fills up with black.
fn shade(color: Rgb, amount: f32) -> Rgb {
    linear(color, |light| light * amount)
}
