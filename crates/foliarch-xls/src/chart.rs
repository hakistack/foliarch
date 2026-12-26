//! Charts, which are parts of the stream with records of their own.
//!
//! What records mean together, and what is used where they say nothing, follows
//! `sc/source/filter/excel/xichart.cxx` and `xlchart.cxx` in LibreOffice
//! (MPL-2.0).

mod axis;
mod series;

use std::collections::BTreeMap;

use foliarch_art::bytes::{i16_at, i32_at, u8_at, u16_at};
use foliarch_art::{Painter, Properties};
use foliarch_calc::value_format::format_number;
use foliarch_core::chart::{
    Blanks, Categories, Category, Chart, DataTable, Frame, GroupKind, Legend, PlotPosition, Region,
    SecondPlot, SeriesGroup, Side, Span, Stacking, Title, UpDownBars, View,
};
use foliarch_core::drawing::{Fill, Stroke};
use foliarch_core::excel::{CellData, Point, Source};
use foliarch_core::word::{Color, Rgb, RunProps};
use foliarch_core::{DiagnosticKind, Twips};

use crate::formula::{Form, Links, Tokens};
use crate::page::float_at;
use crate::record::{Record, Records, RichText};
use crate::sheet::{END, START, skip};
use crate::style::{Styles, fill};

/// Marks around the records that belong to the one before them.
const OPEN: u16 = 0x1033;
const CLOSE: u16 = 0x1034;

const CHART: u16 = 0x1002;
const SERIES: u16 = 0x1003;
const DATA_FORMAT: u16 = 0x1006;
const LINE_FORMAT: u16 = 0x1007;
const AREA_FORMAT: u16 = 0x100A;
const STRING: u16 = 0x100D;
const GROUP: u16 = 0x1014;
const LEGEND: u16 = 0x1015;
const CHART_LINE: u16 = 0x101C;
const DEFAULT_TEXT: u16 = 0x1024;
const TEXT: u16 = 0x1025;
const FONT: u16 = 0x1026;
const TARGET: u16 = 0x1027;
const FRAME: u16 = 0x1032;
const VIEW: u16 = 0x103A;
const UP_DOWN_BAR: u16 = 0x103D;
const AXES: u16 = 0x1041;
const SWITCHES: u16 = 0x1044;
const SERIES_GROUP: u16 = 0x1045;
const PARENT: u16 = 0x104A;
const PLACE: u16 = 0x104F;
const RUNS: u16 = 0x1050;
const LINK: u16 = 0x1051;
const TABLE: u16 = 0x1063;
const CACHE: u16 = 0x1065;
const SHAPE_FORMAT: u16 = 0x1066;

/// Levels of records inside of others that are read. Excel writes fewer.
const MAX_DEPTH: usize = 16;
/// Most points of a series, series of a chart and values of all of them.
const MAX_POINTS: usize = 32_000;
const MAX_SERIES: usize = 255;
const MAX_VALUES: usize = 200_000;
/// Most levels of categories.
const MAX_LEVELS: usize = 8;

/// Numbers of colours that charts use where nothing else is said.
const WINDOW_TEXT: u16 = 0x4D;
const WINDOW: u16 = 0x4E;

/// Unit of the dashes of lines in twips.
const DASH: f32 = 59.5;
/// Places are counted in this many parts of the chart without its margin.
const UNITS: f32 = 4000.0;
/// Margin of a chart: 5 pixels.
const MARGIN: f32 = 75.0;

/// Flags of a text.
const AUTOMATIC_COLOR: u16 = 1;
const DELETED: u16 = 0x40;

/// A record with those that belong to it.
pub(crate) struct Node<'a> {
    pub record: Record<'a>,
    pub children: Vec<Node<'a>>,
}

fn new(record: Record) -> Node {
    Node {
        record,
        children: Vec::new(),
    }
}

/// The last record of a kind, which replaces those before it.
fn last<'n, 'a>(nodes: &'n [Node<'a>], id: u16) -> Option<&'n Node<'a>> {
    nodes.iter().rfind(|node| node.record.id == id)
}

impl<'a> Node<'a> {
    /// Reads the part of the stream that starts at a position. All its records
    /// belong to the first one.
    pub fn read(stream: &'a [u8], start: usize) -> Option<Self> {
        let mut records = Records::new(stream, start);
        // Records whose end is still to come, from the outside in.
        let mut open = vec![new(records.next()?)];
        let mut too_deep = 0;
        while let Some(record) = records.next() {
            let depth = open.len();
            match record.id {
                END => break,
                START => skip(&mut records),
                OPEN => {
                    let node = match depth <= MAX_DEPTH {
                        true => open.last_mut().and_then(|outer| outer.children.pop()),
                        false => None,
                    };
                    match node {
                        Some(node) => open.push(node),
                        None => too_deep += 1,
                    }
                }
                CLOSE if too_deep > 0 => too_deep -= 1,
                CLOSE => Self::close(&mut open),
                // Marks for versions of Excel that do not know some records.
                0x850..=0x856 => {}
                _ => open.last_mut()?.children.push(new(record)),
            }
        }
        // The stream can end too early.
        while open.len() > 1 {
            Self::close(&mut open);
        }
        open.pop()
    }

    /// Puts the innermost open record into the one around it.
    fn close(open: &mut Vec<Self>) {
        if open.len() > 1
            && let Some(node) = open.pop()
            && let Some(outer) = open.last_mut()
        {
            outer.children.push(node);
        }
    }

    fn all(&self, id: u16) -> impl Iterator<Item = &Node<'a>> {
        self.children
            .iter()
            .filter(move |node| node.record.id == id)
    }

    fn child(&self, id: u16) -> Option<&Node<'a>> {
        last(&self.children, id)
    }

    /// The record of a kind right after the first one of another kind with this
    /// number.
    fn after(&self, id: u16, number: u16, next: u16) -> Option<&Node<'a>> {
        let mut pairs = self.children.windows(2);
        let pair = pairs.find(|pair| pair[0].record.id == id && pair[0].word(0) == number)?;
        Some(&pair[1]).filter(|node| node.record.id == next)
    }

    /// A number in the record, or 0 if it ends before that.
    fn word(&self, at: usize) -> u16 {
        u16_at(self.record.data, at).unwrap_or(0)
    }

    fn byte(&self, at: usize) -> u8 {
        u8_at(self.record.data, at).unwrap_or(0)
    }

    fn signed(&self, at: usize) -> i16 {
        i16_at(self.record.data, at).unwrap_or(0)
    }

    /// The place of a text or legend: left, top, width and height.
    fn area(&self, at: usize) -> [i32; 4] {
        [0, 4, 8, 12].map(|i| i32_at(self.record.data, at + i).unwrap_or(0))
    }

    /// What a text belongs to: its kind, a series and a point.
    fn target(&self) -> [u16; 3] {
        let target = self.child(TARGET);
        target.map_or([0; 3], |node| [0, 2, 4].map(|at| node.word(at)))
    }

    /// Where the data of a kind come from, and the text stored for it.
    fn link(&self, kind: u8) -> Option<Reference<'_, 'a>> {
        let is_link = |node: &Node| node.record.id == LINK && node.byte(0) == kind;
        let index = self.children.iter().rposition(is_link)?;
        let next = self.children.get(index + 1);
        let text = next.filter(|node| node.record.id == STRING);
        Some(Reference {
            node: &self.children[index],
            text: text.and_then(|node| {
                let mut reader = node.record.reader();
                reader.skip(2);
                reader.short_text().filter(|text| !text.is_empty())
            }),
        })
    }
}

/// Where data or texts come from.
struct Reference<'n, 'a> {
    node: &'n Node<'a>,
    text: Option<String>,
}

/// Parts of a chart with a line and an interior.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Background,
    Plot,
    Wall,
    Floor,
    Text,
    Legend,
    /// Bar in a line chart whose last value is higher.
    Rise,
    /// Bar in a line chart whose last value is lower.
    Fall,
}

impl Part {
    /// Number of the automatic colour of its interior.
    fn color(self) -> u16 {
        match self {
            Self::Floor => 23,
            Self::Fall => WINDOW_TEXT,
            _ => WINDOW,
        }
    }

    /// Whether it is visible if the chart does not describe it.
    fn is_usual(self) -> bool {
        !matches!(self, Self::Background | Self::Plot | Self::Text)
    }
}

/// Widths of lines in twips.
const HAIR: f32 = 5.0;
const SINGLE: f32 = 20.0;
const DOUBLE: f32 = 40.0;
const TRIPLE: f32 = 60.0;

/// Series that are drawn in the same way, before they are read.
struct Group<'n, 'a> {
    node: &'n Node<'a>,
    set: &'n Node<'a>,
    /// Records of the series and their numbers.
    series: Vec<(u16, &'n Node<'a>)>,
}

/// Records by the series and point that they are about.
type ByPoint<'n, 'a> = BTreeMap<(u16, u16), &'n Node<'a>>;

/// Records that belong to series but are not inside of them.
struct Parts<'n, 'a> {
    series: Vec<&'n Node<'a>>,
    formats: ByPoint<'n, 'a>,
    labels: ByPoint<'n, 'a>,
    /// Usual formatting of labels and of texts at axes.
    text: Option<&'n Node<'a>>,
}

/// Reads a chart.
pub(crate) struct ChartReader<'a, 'r> {
    styles: &'a Styles,
    links: &'a Links,
    source: &'a Source,
    palette: &'a [Rgb],
    painter: &'r mut Painter<'a>,
    date_1904: bool,
    /// Width and height in twips.
    size: [f32; 2],
    /// Whether hidden cells do not count.
    visible_only: bool,
    /// Values that can still be read.
    room: usize,
    /// Copies of the data by their kind and series.
    copies: BTreeMap<(u16, u16), BTreeMap<u16, Point>>,
}

impl<'a, 'r> ChartReader<'a, 'r> {
    pub fn new(
        styles: &'a Styles,
        links: &'a Links,
        source: &'a Source,
        palette: &'a [Rgb],
        painter: &'r mut Painter<'a>,
    ) -> Self {
        Self {
            styles,
            links,
            source,
            palette,
            painter,
            date_1904: false,
            size: [1.0; 2],
            visible_only: false,
            room: MAX_VALUES,
            copies: BTreeMap::new(),
        }
    }

    fn approximated(&mut self, code: &'static str, message: &str) {
        let diagnostics = &mut self.painter.diagnostics;
        diagnostics.report(DiagnosticKind::Approximated, code, message);
    }

    fn unsupported(&mut self, code: &'static str, message: &str) {
        let diagnostics = &mut self.painter.diagnostics;
        diagnostics.report(DiagnosticKind::Unsupported, code, message);
    }

    // The chart as a whole

    /// Reads the chart in a part of the stream.
    pub fn chart(&mut self, root: &Node<'a>, size: [Twips; 2], date_1904: bool) -> Option<Chart> {
        let node = root.child(CHART)?;
        self.size = size.map(|side| side.0.max(1) as f32);
        self.date_1904 = date_1904;
        let (switches, blanks) = node
            .child(SWITCHES)
            .map_or((0, 0), |node| (node.word(0), node.byte(2)));
        self.visible_only = switches & 2 != 0;
        let is_manual = switches & 0x10 != 0;
        self.copy(root);
        if root.all(0x5D).next().is_some() {
            self.unsupported("xls.chart-shapes", "shapes on top of a chart were dropped");
        }

        let mut parts = Parts {
            series: node.all(SERIES).collect(),
            formats: BTreeMap::new(),
            labels: BTreeMap::new(),
            text: None,
        };
        if parts.series.len() > MAX_SERIES {
            self.unsupported("xls.chart-data", "a chart has too many series");
            parts.series.truncate(MAX_SERIES);
        }
        // The first record about a point counts, whatever series it is in.
        for format in parts.series.iter().flat_map(|own| own.all(DATA_FORMAT)) {
            let place = (format.word(2), format.word(0));
            parts.formats.entry(place).or_insert(format);
        }
        for text in node.all(TEXT) {
            if let [4, series, point] = text.target() {
                parts.labels.entry((series, point)).or_insert(text);
            }
        }

        let groups = groups(node, &parts.series);
        let usual = |number| {
            let own = node.after(DEFAULT_TEXT, number, TEXT);
            own.or_else(|| {
                let mut groups = groups.iter();
                groups.find_map(|group| group.node.after(DEFAULT_TEXT, number, TEXT))
            })
        };
        parts.text = usual(3);
        let text = usual(2);
        let is_solid = groups.iter().any(|group| group.node.child(VIEW).is_some());

        let mut chart = Chart {
            frame: self.framed(node.child(FRAME), Part::Background),
            blanks: match blanks {
                1 => Blanks::Zero,
                2 => Blanks::Span,
                _ => Blanks::Gap,
            },
            date_1904,
            tight: is_solid,
            ..Default::default()
        };
        let mut sets: Vec<&Node> = Vec::new();
        for group in &groups {
            let Some(kind) = self.kind(group) else {
                continue;
            };
            let is_same = |set: &&Node| std::ptr::eq(*set, group.set);
            let axes = sets.iter().position(is_same).unwrap_or_else(|| {
                sets.push(group.set);
                let set = self.axes(group, &kind, parts.text);
                chart.axes.push(set);
                sets.len() - 1
            });
            let own = self.group(group, kind, axes, &parts, &mut chart);
            chart.groups.push(own);
        }
        // Axes without a format of their own show numbers like the first cells.
        for (index, set) in chart.axes.iter_mut().enumerate() {
            let mut groups = chart.groups.iter().filter(|group| group.axes == index);
            let first = groups.next().filter(|_| set.y.format.is_empty());
            let is_percent = |kind: &GroupKind| {
                matches!(
                    kind,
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
            };
            let first = first.filter(|group| !is_percent(&group.kind));
            if let Some(series) = first.and_then(|group| group.series.first()) {
                set.y.format.clone_from(&series.format);
            }
        }
        // Without a visible secondary axis of values, all series use the primary
        // one, as in other formats.
        if chart.axes.get(1).is_some_and(|set| set.y.hidden) {
            chart.groups.iter_mut().for_each(|group| group.axes = 0);
            chart.axes.truncate(1);
        }

        if let (Some(first), Some(group)) = (groups.first(), chart.groups.first()) {
            let is_pie = is_round(&group.kind);
            chart.view = self.view(first, &chart.groups);
            chart.plot = match chart.view {
                Some(_) if !is_pie => self.wall(first.set, 0, Part::Wall),
                _ => {
                    let frame = first.set.child(FRAME);
                    self.framed(frame, Part::Plot)
                }
            };
            chart.position = is_manual
                .then(|| self.plot_position(first.set, is_pie))
                .flatten();
        }
        let legend = groups.iter().find_map(|group| group.node.child(LEGEND));
        // The names can be in the table with the values instead.
        let legend = legend.filter(|node| node.word(18) & 0x20 == 0);
        chart.legend = legend.map(|legend| self.legend(legend, text, is_manual, &parts));
        chart.table = node.child(TABLE).map(|table| self.table(table, text));
        chart.title = self.chart_title(node, text, &groups, &chart);
        Some(chart)
    }

    /// Remembers the copies of the data that the chart keeps.
    fn copy(&mut self, root: &Node) {
        let mut kind = 0;
        for node in &root.children {
            let point = match node.record.id {
                CACHE => {
                    kind = node.word(0);
                    continue;
                }
                0x203 => float_at(node.record.data, 6).map(Point::Number),
                0x204 => {
                    let mut reader = node.record.reader();
                    reader.skip(6);
                    reader.text().map(Point::Text)
                }
                _ => continue,
            };
            if let Some(point) = point {
                let copy = self.copies.entry((kind, node.word(2))).or_default();
                copy.insert(node.word(0), point);
            }
        }
    }

    fn view(&mut self, first: &Group<'_, 'a>, groups: &[SeriesGroup]) -> Option<View> {
        let node = first.node.child(VIEW)?;
        let is_drawn = |group: &SeriesGroup| {
            matches!(group.kind, GroupKind::Bar { .. } | GroupKind::Pie { .. })
        };
        if !groups.iter().all(is_drawn) {
            self.approximated("xls.chart-3d", "a three-dimensional chart is drawn flat");
            return None;
        }
        let is_pie = is_round(&groups.first()?.kind);
        let elevation = f32::from(node.signed(2));
        let oblique = !is_pie && node.word(12) & 1 == 0;
        let perspective = f32::from(node.word(4).min(100));
        // `ThreeDHelper::PerspectiveToCameraDistance`
        let (nearest, farthest) = (0.75, 20.0);
        let factor = 100.0 * farthest * nearest / (farthest - nearest);
        let distance = factor / (perspective + factor / farthest);
        Some(View {
            elevation: match is_pie {
                true => elevation.clamp(10.0, 80.0),
                false => elevation.clamp(-90.0, 90.0),
            },
            turn: match is_pie {
                true => 0.0,
                false => f32::from(node.word(0) % 360),
            },
            oblique,
            distance: (!oblique && perspective > 0.0).then_some(distance),
            floor: match is_pie {
                true => Frame::default(),
                false => self.wall(first.set, 1, Part::Floor),
            },
        })
    }

    /// The name of the only series is the title if the chart has none.
    fn chart_title(
        &mut self,
        node: &Node<'a>,
        base: Option<&Node<'a>>,
        groups: &[Group<'_, 'a>],
        chart: &Chart,
    ) -> Option<Title> {
        let titles = node.all(TEXT).filter(|text| text.target()[0] == 1);
        let title = titles.last();
        let automatic = match (groups, &chart.groups[..]) {
            ([own], [group]) => {
                let (_, first) = own.series.first()?;
                let has_name = first.link(0).is_some_and(|link| {
                    // Series without a name only have a reference to nothing.
                    link.text.is_some() || link.node.byte(1) == 2
                });
                let is_single =
                    group.series.len() == 1 || matches!(group.kind, GroupKind::Pie { .. });
                let series = group.series.first().filter(|own| {
                    let is_plain = own.trend_lines.is_empty() && own.error_bars.is_empty();
                    has_name && is_single && is_plain
                });
                series.map_or("", |series| &series.name)
            }
            _ => "",
        };
        let automatic = match automatic {
            "" if title.is_some() => "Chart Title",
            automatic => automatic,
        };
        self.title(title, base, automatic)
    }

    fn title(
        &mut self,
        node: Option<&Node<'a>>,
        base: Option<&Node<'a>>,
        automatic: &str,
    ) -> Option<Title> {
        if node.is_some_and(|node| node.word(24) & DELETED != 0) {
            return None;
        }
        let props = self.letters(&[node, base]);
        let text = node.and_then(|node| node.link(0)?.text);
        let text = text.unwrap_or_else(|| automatic.to_owned());
        if text.is_empty() {
            return None;
        }
        let frame = [node, base].into_iter().flatten();
        let frame = frame.filter_map(|node| node.child(FRAME)).next();
        Some(Title {
            text: self.spans(node, &text, &props),
            rotation: node.map_or(0.0, |node| self.turn(node.word(30))),
            frame: self.framed(frame, Part::Text),
            position: node.and_then(|node| self.moved(node)),
            ..Default::default()
        })
    }

    /// The lines of a text whose parts can have fonts of their own.
    fn spans(&self, node: Option<&Node>, text: &str, props: &RunProps) -> Vec<Vec<Span>> {
        let runs = node.and_then(|node| node.child(RUNS));
        let runs = runs.map_or(&[][..], |node| {
            node.record.data.get(2..).unwrap_or_default()
        });
        let number = |a, b| u16::from_le_bytes([a, b]);
        let runs = runs.as_chunks::<4>().0.iter();
        let text = RichText {
            units: text.encode_utf16().collect(),
            runs: runs
                .map(|b| [number(b[0], b[1]), number(b[2], b[3])])
                .collect(),
        };
        let mut out = vec![Vec::new()];
        for (own, text) in self.styles.runs(&text, None) {
            let props = match own == RunProps::default() {
                true => props,
                false => &own,
            };
            for (index, line) in text.split('\n').enumerate() {
                if index > 0 {
                    out.push(Vec::new());
                }
                if let Some(spans) = out.last_mut().filter(|_| !line.is_empty()) {
                    spans.push(Span {
                        text: line.to_owned(),
                        props: props.clone(),
                    });
                }
            }
        }
        out
    }

    /// Where a text is if somebody moved it. The record for that has the
    /// distance from the usual place, but the text itself knows where it is.
    fn moved(&self, node: &Node) -> Option<[f32; 2]> {
        let place = node.child(PLACE)?;
        let [x, y, width, height] = node.area(8);
        let is_moved = place.word(0) == 2 && (place.word(4) != 0 || place.word(8) != 0);
        (is_moved && width > 0 && height > 0).then(|| self.point([x, y]))
    }

    /// Fractions of the size of the chart for a place in its own units.
    fn point(&self, place: [i32; 2]) -> [f32; 2] {
        let part = |i: usize| {
            let side = self.size[i];
            let unit = (side - 2.0 * MARGIN).max(MARGIN) / UNITS;
            ((unit * place[i] as f32 + MARGIN) / side).clamp(0.0, 1.0)
        };
        [part(0), part(1)]
    }

    fn plot_position(&self, set: &Node, is_pie: bool) -> Option<PlotPosition> {
        let place = set.child(PLACE)?;
        if place.word(0) != 2 || place.word(2) != 2 {
            return None;
        }
        let [x, y, width, height] = [4, 8, 12, 16].map(|at| i32::from(place.signed(at)));
        let [left, top] = self.point([x, y]);
        let [right, bottom] = self.point([x + width, y + height]);
        (right > left && bottom > top).then_some(PlotPosition {
            region: Region {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            },
            with_labels: !is_pie,
        })
    }

    fn legend(
        &mut self,
        node: &Node<'a>,
        base: Option<&Node<'a>>,
        is_manual: bool,
        parts: &Parts,
    ) -> Legend {
        let dock = node.byte(16);
        let mut out = Legend {
            side: match dock {
                0 => Side::Bottom,
                2 => Side::Top,
                4 => Side::Left,
                _ => Side::Right,
            },
            corner: dock == 1,
            frame: self.framed(node.child(FRAME), Part::Legend),
            text: self.letters(&[node.child(TEXT), base]),
            ..Default::default()
        };
        if is_manual || dock == 7 {
            (out.side, out.corner) = (Side::Right, false);
            if let Some(place) = node.child(PLACE) {
                let [x, y, width, height] = [4, 8, 12, 16].map(|at| i32::from(place.signed(at)));
                out.position = Some(self.point([x, y]));
                if place.word(2) == 1 && width > 0 && height > 0 {
                    // In points.
                    let part = |length: i32, side: f32| (length as f32 * 20.0 / side).min(1.0);
                    out.size = Some([part(width, self.size[0]), part(height, self.size[1])]);
                } else if node.word(18) & 0x10 == 0 {
                    out.side = Side::Bottom;
                }
            }
        }
        for (index, series) in parts.series.iter().enumerate() {
            for entry in series.all(0x1043).filter(|entry| entry.word(2) & 1 != 0) {
                out.hidden.insert(match entry.word(0) {
                    0xFFFF => index,
                    point => point.into(),
                });
            }
        }
        out
    }

    fn table(&mut self, node: &Node<'a>, base: Option<&Node<'a>>) -> DataTable {
        let flags = node.word(0);
        let legend = node.child(LEGEND).unwrap_or(node);
        let frame = self.framed(legend.child(FRAME), Part::Legend);
        DataTable {
            rows: flags & 1 != 0,
            columns: flags & 2 != 0,
            outline: flags & 4 != 0,
            keys: flags & 8 != 0,
            stroke: frame.stroke,
            text: self.letters(&[legend.child(TEXT), base]),
        }
    }

    /// How the series of a group are drawn.
    fn kind(&mut self, group: &Group<'_, 'a>) -> Option<GroupKind> {
        let node = group.node;
        let view = node.child(VIEW);
        let is_type = |own: &&Node| {
            matches!(
                own.record.id,
                0x1017..=0x101B | 0x103E..=0x1040 | 0x1061
            )
        };
        let own = node.children.iter().rfind(is_type)?;
        let line = |number| {
            let line = node.after(CHART_LINE, number, LINE_FORMAT)?;
            self.stroke(line, self.color(WINDOW_TEXT), HAIR)
        };
        let [drop, high_low, connectors] = [line(0), line(1), line(2)];
        let stacking = |flags: u16| match flags & 3 {
            1 => Stacking::Stacked,
            3 => Stacking::Percent,
            _ => Stacking::None,
        };
        let percent = |at| f32::from(own.signed(at)) / 100.0;
        Some(match own.record.id {
            0x1017 => {
                let flags = own.word(4);
                let stacking = stacking(flags >> 1);
                GroupKind::Bar {
                    horizontal: flags & 1 != 0,
                    stacking,
                    gap: percent(2).clamp(0.0, 5.0),
                    // A positive number is a gap.
                    overlap: (-percent(0)).clamp(-1.0, 1.0),
                    connectors: connectors.filter(|_| stacking != Stacking::None),
                    deep: view.is_some_and(|view| view.word(12) & 2 == 0),
                }
            }
            0x1018 => {
                let mut bars = node.all(UP_DOWN_BAR);
                let up_down = bars.next().map(|up| {
                    let down = bars.next().map_or(&[][..], |bar| &bar.children);
                    Box::new(UpDownBars {
                        gap: f32::from(up.word(0).min(500)) / 100.0,
                        up: self.frame(&up.children, Part::Rise),
                        down: self.frame(down, Part::Fall),
                    })
                });
                GroupKind::Line {
                    stacking: stacking(own.word(0)),
                    high_low,
                    drop,
                    up_down,
                }
            }
            0x101A => GroupKind::Area {
                stacking: stacking(own.word(0)),
                drop,
            },
            0x1019 => {
                let start = f32::from(view.map_or(own.word(0), |view| view.word(0)) % 360);
                let leftward = false;
                match own.word(2) {
                    0 => GroupKind::Pie {
                        start,
                        leftward,
                        second: None,
                    },
                    _ => GroupKind::Doughnut { start, leftward },
                }
            }
            0x1061 => {
                if own.byte(1) == 0 && own.word(2) != 0 {
                    self.approximated(
                        "xls.chart-of-pie",
                        "the last points of a pie chart are in its second plot, not those with \
                         small values",
                    );
                }
                let points = usize::try_from(own.signed(4)).unwrap_or(0);
                GroupKind::Pie {
                    start: 0.0,
                    leftward: false,
                    second: Some(SecondPlot {
                        points: if points == 0 { 2 } else { points },
                        bar: own.byte(0) == 2,
                    }),
                }
            }
            0x101B if own.word(4) & 1 != 0 => GroupKind::Bubble {
                scale: percent(0).clamp(0.0, 3.0),
                diameter: own.word(2) == 2,
            },
            0x101B => GroupKind::Scatter,
            0x103F => {
                self.unsupported("xls.chart-type", "the data of a surface chart were dropped");
                return None;
            }
            id => GroupKind::Radar {
                filled: id == 0x1040,
                leftward: false,
                rings: None,
            },
        })
    }

    // Looks

    fn color(&self, index: u16) -> Rgb {
        let color = self.styles.palette.color(index.into());
        color.unwrap_or(match index {
            WINDOW => Rgb(255, 255, 255),
            _ => Rgb(0, 0, 0),
        })
    }

    /// The line that a record describes. Colour and width are those of an
    /// automatic one.
    fn stroke(&self, node: &Node, color: Rgb, width: f32) -> Option<Stroke> {
        if is_automatic_line(node) {
            return Some(Stroke::solid(color, width));
        }
        let (dash, opacity): (&'static [f32], f32) = match node.word(4) {
            1 => (&[4.0, 1.0], 1.0),
            2 => (&[1.0, 1.0], 1.0),
            3 => (&[4.0, 1.0, 1.0, 1.0], 1.0),
            4 => (&[4.0, 1.0, 1.0, 1.0, 1.0, 1.0], 1.0),
            5 => return None,
            6 => (&[], 0.75),
            7 => (&[], 0.5),
            8 => (&[], 0.25),
            _ => (&[], 1.0),
        };
        let width = match node.signed(6) {
            -1 => HAIR,
            1 => DOUBLE,
            2 => TRIPLE,
            _ => SINGLE,
        };
        Some(Stroke {
            opacity,
            dash: dash.into(),
            dash_unit: (!dash.is_empty()).then_some(DASH),
            ..Stroke::solid(self.color(node.word(10)), width)
        })
    }

    /// The interior that one of these records describes, if any does. `usual`
    /// is the automatic colour.
    fn interior(&mut self, nodes: &[Node<'a>], usual: Rgb) -> Option<Option<Fill>> {
        if let Some(own) = last(nodes, SHAPE_FORMAT) {
            if own.record.more.is_empty() {
                let properties = Properties::of_record(own.record.data, self.palette);
                return Some(self.painter.fill(&properties));
            }
            self.approximated(
                "xls.chart-fill",
                "a large picture that fills a part of a chart is replaced by a colour",
            );
        }
        let own = last(nodes, AREA_FORMAT)?;
        if is_automatic_area(own) {
            return Some(Some(usual.into()));
        }
        let [front, back] = [12, 14].map(|at| Some(self.color(own.word(at))));
        Some(fill(own.word(8).into(), front, back).map(Into::into))
    }

    /// The look of a part that these records describe.
    fn frame(&mut self, nodes: &[Node<'a>], part: Part) -> Frame {
        let (usual, black) = (self.color(part.color()), self.color(WINDOW_TEXT));
        let stroke = match last(nodes, LINE_FORMAT) {
            Some(line) => self.stroke(line, black, HAIR),
            None => part.is_usual().then(|| Stroke::solid(black, HAIR)),
        };
        let interior = self.interior(nodes, usual);
        Frame {
            fill: interior.unwrap_or_else(|| part.is_usual().then(|| usual.into())),
            stroke,
            ..Default::default()
        }
    }

    fn framed(&mut self, node: Option<&Node<'a>>, part: Part) -> Frame {
        if node.is_some_and(|node| node.word(0) == 4) {
            self.approximated("xls.chart-shadow", "the shadow of a frame is left out");
        }
        self.frame(node.map_or(&[], |node| &node.children), part)
    }

    /// Formatting of a text: that of the first record with a font.
    fn letters(&self, nodes: &[Option<&Node>]) -> RunProps {
        let mut own = nodes.iter().flatten();
        let first = own.clone().next();
        let Some(node) = own.find(|node| node.child(FONT).is_some()).or(first) else {
            return self.font(0, true, 0);
        };
        let font = node.child(FONT).map_or(0, |font| font.word(0));
        self.font(font, node.word(24) & AUTOMATIC_COLOR != 0, node.word(26))
    }

    fn font(&self, number: u16, is_automatic: bool, color: u16) -> RunProps {
        let color = if is_automatic { WINDOW_TEXT } else { color };
        RunProps {
            color: Some(Color::Rgb(self.color(color))),
            ..self.styles.font(number)
        }
    }

    /// Turn of a text in degrees, clockwise.
    fn turn(&mut self, rotation: u16) -> f32 {
        match rotation {
            0..=90 => -f32::from(rotation),
            91..=180 => f32::from(rotation) - 90.0,
            _ => {
                self.approximated("xls.chart-text", "vertical text in a chart is horizontal");
                0.0
            }
        }
    }

    // Data

    /// The data of a kind that belong to a series: those in the cells, or the
    /// copy in the chart if it has no cells or they cannot be read.
    fn data(&mut self, node: &Node, series: u16, kind: u8) -> Option<CellData> {
        let link = node.link(kind)?.node;
        let tokens = link.record.data.get(6..).and_then(Tokens::read);
        let tokens = tokens.filter(|tokens| link.byte(1) == 2 && !tokens.main.is_empty());
        let formula = tokens.and_then(|tokens| self.links.text(tokens, (0, 0), Form::Cell));
        let cells = formula.and_then(|text| self.source.read(&text, self.visible_only));
        let mut data = match cells {
            Some(cells) => cells,
            None => {
                let copy = self.copies.get(&(kind.into(), series))?;
                let len = usize::from(*copy.last_key_value()?.0) + 1;
                let mut points = vec![Point::Empty; len];
                for (index, point) in copy {
                    points[usize::from(*index)] = point.clone();
                }
                CellData {
                    points,
                    formats: Vec::new(),
                    width: 1,
                    format: None,
                }
            }
        };
        let limit = MAX_POINTS.min(self.room);
        if data.points.len() > limit {
            self.unsupported("xls.chart-data", "a chart has too many points");
            data.points.truncate(limit);
            data.formats.truncate(limit);
        }
        self.room -= data.points.len();
        Some(data)
    }

    /// The content of cells as they show it.
    fn texts(&self, data: &CellData) -> Vec<String> {
        let formats = data.formats.iter().map(Some).chain(std::iter::repeat(None));
        let texts = data.points.iter().zip(formats).map(|(point, format)| {
            let format = format.and_then(|format| self.source.numbers.get(*format));
            let format = format.map_or("General", String::as_str);
            match point {
                Point::Empty => String::new(),
                Point::Number(value) => format_number(format, *value, self.date_1904),
                Point::Text(text) => text.clone(),
            }
        });
        texts.collect()
    }

    /// Names of the points of a group, which are those of its first series.
    fn categories(&mut self, group: &Group) -> Categories {
        let Some((index, first)) = group.series.first() else {
            return Categories::default();
        };
        let Some(data) = self.data(first, *index, 2) else {
            return Categories::default();
        };
        let height = data.points.len().div_ceil(data.width.max(1));
        let is_whole = data.points.len() == data.width * height;
        let format = data.format.clone().unwrap_or_default();
        let name = |point: &Point| match point {
            Point::Empty => Category::default(),
            Point::Number(value) => Category::Number(*value),
            Point::Text(text) => Category::Text(text.clone()),
        };
        let mut levels = data.width;
        let mut in_rows = false;
        if levels > 1 && height > 1 {
            // Names are beside each other if the values are.
            in_rows = self.data(first, *index, 1).is_some_and(|own| own.width > 1);
            levels = if in_rows { height } else { data.width };
        }
        if data.width <= 1 || height <= 1 || levels > MAX_LEVELS || !is_whole {
            return Categories {
                names: data.points.iter().map(name).collect(),
                format,
                levels: Vec::new(),
            };
        }
        let count = data.points.len() / levels;
        // Each level has a format of its own.
        let texts = self.texts(&data);
        let cell = |level: usize, index: usize| match in_rows {
            true => &texts[level * data.width + index],
            false => &texts[index * data.width + level],
        };
        // All but the last one have the names of groups.
        let outer = (0..levels - 1).rev().map(|level| {
            let names = (0..count).map(|index| (index, cell(level, index).clone()));
            names
                .filter(|(index, name)| *index == 0 || !name.is_empty())
                .collect()
        });
        Categories {
            names: (0..count)
                .map(|index| Category::Text(cell(levels - 1, index).clone()))
                .collect(),
            format,
            levels: outer.collect(),
        }
    }
}

/// The groups of a chart that have series, those with the primary axes first.
fn groups<'n, 'a>(chart: &'n Node<'a>, all: &[&'n Node<'a>]) -> Vec<Group<'n, 'a>> {
    let mut out: Vec<Group> = Vec::new();
    for number in [0, 1] {
        let sets = chart.all(AXES).filter(|set| set.word(0) == number);
        let Some(set) = sets.last() else { continue };
        let own = set.all(GROUP).map(|node| (node.word(18), node));
        // Of several groups with the same number, the last one counts.
        let own: BTreeMap<_, _> = own.collect();
        out.extend(own.into_values().map(|node| Group {
            node,
            set,
            series: Vec::new(),
        }));
    }
    // Trend lines and error bars are series that belong to another one.
    let is_own = |node: &Node| node.child(PARENT).is_none_or(|parent| parent.word(0) == 0);
    for (index, node) in all.iter().enumerate().filter(|(_, node)| is_own(node)) {
        let number = node.child(SERIES_GROUP).map_or(0, |group| group.word(0));
        let position = out.iter().position(|group| group.node.word(18) == number);
        if let Some(group) = out.get_mut(position.unwrap_or(0)) {
            group.series.push((index as u16, node));
        }
    }
    out.retain(|group| !group.series.is_empty());
    out
}

fn is_automatic_line(node: &Node) -> bool {
    node.word(8) & 1 != 0
}

fn is_automatic_area(node: &Node) -> bool {
    node.word(10) & 1 != 0
}

/// Whether a chart consists of sectors.
fn is_round(kind: &GroupKind) -> bool {
    matches!(kind, GroupKind::Pie { .. } | GroupKind::Doughnut { .. })
}
