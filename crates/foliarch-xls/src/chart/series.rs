//! Series of charts with their points, labels, trend lines and error bars.

use std::collections::{BTreeMap, BTreeSet};

use foliarch_core::chart::{
    Chart, DataLabels, Equation, ErrorAmount, ErrorBars, Frame, GroupKind, LabelPosition,
    LabelSpan, LineShape, Marker, PointStyle, Series, SeriesGroup, Solid, Symbol, Trend, TrendLine,
};
use foliarch_core::drawing::Stroke;
use foliarch_core::excel::Point;
use foliarch_core::word::Rgb;

use super::{
    AREA_FORMAT, ChartReader, DATA_FORMAT, DELETED, DOUBLE, FRAME, Group, HAIR, LINE_FORMAT,
    MAX_POINTS, Node, PARENT, Part, Parts, SHAPE_FORMAT, SINGLE, VIEW, WINDOW_TEXT,
    is_automatic_area, is_automatic_line, is_round, last,
};
use crate::page::float_at;

const MARKER: u16 = 0x1009;
const SECTOR: u16 = 0x100B;
const ATTACHED_LABEL: u16 = 0x100C;
const PIE: u16 = 0x1019;
const TREND_LINE: u16 = 0x104B;
const ERROR_BAR: u16 = 0x105B;
const LINE_SHAPE: u16 = 0x105D;
const SOLID: u16 = 0x105F;
const LABEL_CONTENT: u16 = 0x86B;

/// Stands for all points of a series.
const ALL: u16 = 0xFFFF;
/// Number of the format that all series of a group share.
const SHARED: u16 = 0xFFFD;

/// Number of the colour of a line that is automatic.
fn line_color(format: u16) -> u16 {
    match format % 56 {
        index @ 0..=30 => 32 + index,
        55 => 63,
        index => index - 31 + 8,
    }
}

/// Number of the colour of an interior that is automatic.
fn fill_color(format: u16) -> u16 {
    match format % 56 {
        index @ 0..=39 => 24 + index,
        index => index - 40 + 8,
    }
}

fn symbol(kind: u16) -> Option<Symbol> {
    Some(match kind {
        1 => Symbol::Square,
        2 => Symbol::Diamond,
        3 => Symbol::Triangle,
        4 => Symbol::Cross,
        5 => Symbol::Star,
        6 => Symbol::Dot,
        7 => Symbol::Dash,
        8 => Symbol::Circle,
        9 => Symbol::Plus,
        _ => return None,
    })
}

/// How a series is drawn.
#[derive(Clone, Copy)]
struct Look<'k> {
    kind: &'k GroupKind,
    /// Whether its points have an interior, instead of a line between them.
    is_filled: bool,
    is_solid: bool,
    /// Whether lines join labels to sectors that they are not close to.
    has_leaders: bool,
}

/// The first of these records that has one of a kind inside.
fn first<'n, 'a>(nodes: &[&'n Node<'a>], id: u16) -> Option<&'n Node<'a>> {
    nodes.iter().find_map(|node| node.child(id))
}

/// The record of error bars, their line and the length of each.
type ErrorBar<'n, 'a> = (&'n Node<'a>, Option<Stroke>, Vec<Option<f64>>);

impl<'a> ChartReader<'a, '_> {
    pub(super) fn group(
        &mut self,
        group: &Group<'_, 'a>,
        kind: GroupKind,
        axes: usize,
        parts: &Parts<'_, 'a>,
        chart: &mut Chart,
    ) -> SeriesGroup {
        let is_pie = is_round(&kind);
        let is_area = matches!(
            kind,
            GroupKind::Area { .. } | GroupKind::Radar { filled: true, .. }
        );
        let varied = group.node.word(16) & 1 != 0
            && (is_pie || (!is_area && group.series.len() == 1 && chart.groups.is_empty()));
        let look = Look {
            kind: &kind,
            is_filled: !matches!(
                kind,
                GroupKind::Line { .. }
                    | GroupKind::Scatter
                    | GroupKind::Radar { filled: false, .. }
            ),
            is_solid: group.node.child(VIEW).is_some(),
            has_leaders: group
                .node
                .child(PIE)
                .is_some_and(|node| node.word(4) & 2 != 0),
        };
        let shared = group
            .node
            .all(DATA_FORMAT)
            .find(|node| node.word(4) == SHARED);
        // Series without a format get the first number that no other one has.
        let format = |index: u16| parts.formats.get(&(index, ALL)).copied();
        let used = group.series.iter().filter_map(|(index, _)| format(*index));
        let mut used: BTreeSet<u16> = used.map(|node| node.word(4)).collect();
        let mut series = Vec::new();
        for (index, node) in &group.series {
            let own = format(*index);
            let number = own.map(|own| own.word(4)).unwrap_or_else(|| {
                let free = (0..=255).find(|number| !used.contains(number));
                let free = free.unwrap_or(0);
                used.insert(free);
                free
            });
            let formats: Vec<_> = own.into_iter().chain(shared).collect();
            series.push(self.series(*index, node, number, &formats, look, varied, parts));
        }
        SeriesGroup {
            kind,
            axes,
            series,
            varied: varied || is_pie,
            first_in_front: false,
        }
    }

    #[expect(clippy::too_many_arguments, reason = "all of them describe one series")]
    fn series(
        &mut self,
        index: u16,
        node: &Node<'a>,
        number: u16,
        formats: &[&Node<'a>],
        look: Look,
        varied: bool,
        parts: &Parts<'_, 'a>,
    ) -> Series {
        let kind = look.kind;
        let (values, format) = self.numbers(node, index, 1);
        let is_pair = matches!(kind, GroupKind::Scatter | GroupKind::Bubble { .. });
        let positions = match is_pair {
            true => self.data(node, index, 2).map(|data| data.points),
            false => None,
        };
        // Positions that are text are counted.
        let positions = positions.unwrap_or_default();
        let has_text = positions
            .iter()
            .any(|point| matches!(point, Point::Text(_)));
        let positions = match has_text {
            true => Vec::new(),
            false => positions.into_iter().map(value).collect(),
        };
        let sizes = match kind {
            GroupKind::Bubble { .. } => self.numbers(node, index, 3).0,
            _ => Vec::new(),
        };
        let name = self.name(node, index);

        let style = self.style(formats, number, look);
        let mut points = BTreeMap::new();
        let area = formats.iter().find_map(|node| {
            last(&node.children, SHAPE_FORMAT).or(last(&node.children, AREA_FORMAT))
        });
        let is_automatic =
            area.is_none_or(|node| node.record.id == AREA_FORMAT && is_automatic_area(node));
        if varied && look.is_filled && is_automatic {
            // One more stands for all points in a second plot.
            let has_second = matches!(kind, GroupKind::Pie { second, .. } if second.is_some());
            for point in 0..values.len() + usize::from(has_second) {
                let mut own = style.clone();
                own.frame.fill = Some(self.color(fill_color(point as u16)).into());
                points.insert(point, own);
            }
        }
        for ((_, point), own) in parts.formats.range((index, 0)..(index, MAX_POINTS as u16)) {
            let position = usize::from(*point);
            if position < values.len() {
                let base = points.get(&position).unwrap_or(&style).clone();
                let own = self.point_style(own, formats, base, look);
                points.insert(position, own);
            }
        }

        let base = DataLabels {
            format: format.clone(),
            leader: look.has_leaders,
            ..Default::default()
        };
        let text = parts.labels.get(&(index, ALL)).copied();
        let attached = first(formats, ATTACHED_LABEL);
        let labels = self.label(text, attached, &[parts.text], &base, kind);
        let mut point_labels = BTreeMap::new();
        let places = parts.labels.range((index, 0)..(index, MAX_POINTS as u16));
        let mut places: BTreeSet<u16> = places.map(|((_, point), _)| *point).collect();
        let formats_of = parts.formats.range((index, 0)..(index, MAX_POINTS as u16));
        let with_label = formats_of.filter(|(_, node)| node.child(ATTACHED_LABEL).is_some());
        places.extend(with_label.map(|((_, point), _)| *point));
        for point in places {
            let own = parts.labels.get(&(index, point)).copied();
            let format = parts.formats.get(&(index, point));
            let attached = format.and_then(|node| node.child(ATTACHED_LABEL));
            let base = labels.as_ref().unwrap_or(&base);
            let label = self.label(own, attached, &[text, parts.text], base, kind);
            point_labels.insert(point.into(), label);
        }

        let mut out = Series {
            line: match first(formats, LINE_SHAPE) {
                Some(node)
                    if node.word(0) & 1 != 0
                        && matches!(kind, GroupKind::Line { .. } | GroupKind::Scatter) =>
                {
                    LineShape::Smooth
                }
                _ => LineShape::Straight,
            },
            solid: first(formats, SOLID).map_or(Solid::Block, |node| {
                match (node.byte(0), node.byte(1)) {
                    (0, 0) => Solid::Block,
                    (0, _) => Solid::Pyramid,
                    (_, 0) => Solid::Cylinder,
                    _ => Solid::Cone,
                }
            }),
            name,
            values,
            positions,
            sizes,
            format,
            style,
            points,
            labels,
            point_labels,
            ..Default::default()
        };
        self.children(index, parts, &mut out);
        out
    }

    fn numbers(&mut self, node: &Node, index: u16, kind: u8) -> (Vec<Option<f64>>, String) {
        let Some(data) = self.data(node, index, kind) else {
            return Default::default();
        };
        let values = data.points.into_iter().map(value).collect();
        (values, data.format.unwrap_or_default())
    }

    /// The name of a series, for which the chart also has a copy. Without one,
    /// it is that of its position in the chart.
    fn name(&mut self, node: &Node, index: u16) -> String {
        let cells = self.data(node, index, 0).map(|data| {
            let mut texts = self.texts(&data);
            texts.retain(|text| !text.is_empty());
            texts.join(" ")
        });
        let cells = cells.filter(|text| !text.is_empty());
        let copy = || node.link(0)?.text;
        let name = cells.or_else(copy);
        name.unwrap_or_else(|| format!("Series{}", index + 1))
    }

    // Looks

    fn style(&mut self, formats: &[&Node<'a>], number: u16, look: Look) -> PointStyle {
        let line = first(formats, LINE_FORMAT);
        if look.is_filled {
            let color = self.color(fill_color(number));
            let mut fill = None;
            for node in formats {
                fill = fill.or_else(|| self.interior(&node.children, color));
            }
            let distance = first(formats, SECTOR).filter(|_| is_round(look.kind));
            let width = if look.is_solid { HAIR } else { SINGLE };
            return PointStyle {
                frame: Frame {
                    fill: fill.unwrap_or_else(|| Some(color.into())),
                    stroke: self.border(line, width),
                    ..Default::default()
                },
                marker: None,
                explosion: distance.map_or(0.0, |node| f32::from(node.word(0).min(100)) / 100.0),
            };
        }
        let color = self.color(line_color(number));
        // In a solid chart these are ribbons, whose colour is that of an area.
        if look.is_solid {
            let area = first(formats, AREA_FORMAT).filter(|node| !is_automatic_area(node));
            let color = self.color(area.map_or(fill_color(number), |node| node.word(12)));
            return PointStyle {
                frame: Frame {
                    stroke: Some(Stroke::solid(color, DOUBLE)),
                    ..Default::default()
                },
                ..Default::default()
            };
        }
        let stroke = match line {
            Some(line) => self.stroke(line, color, SINGLE),
            None => Some(Stroke::solid(color, SINGLE)),
        };
        let width = stroke.map_or(SINGLE, |stroke| stroke.width);
        PointStyle {
            frame: Frame {
                stroke,
                ..Default::default()
            },
            marker: self.marker(first(formats, MARKER), number, width),
            explosion: 0.0,
        }
    }

    /// The outline of a point with an interior.
    fn border(&self, line: Option<&Node>, width: f32) -> Option<Stroke> {
        let black = self.color(WINDOW_TEXT);
        match line {
            Some(line) => self.stroke(line, black, width),
            None => Some(Stroke::solid(black, width)),
        }
    }

    fn marker(&self, node: Option<&Node>, number: u16, width: f32) -> Option<Marker> {
        const AUTOMATIC: [u16; 9] = [2, 1, 3, 4, 5, 8, 9, 6, 7];
        let frame = |fill: Option<Rgb>, line: Option<Rgb>| Frame {
            fill: fill.map(Into::into),
            stroke: line.map(|color| Stroke::solid(color, 15.0)),
            ..Default::default()
        };
        let Some(node) = node.filter(|node| node.word(10) & 1 == 0) else {
            let color = self.color(line_color(number));
            return Some(Marker {
                symbol: symbol(AUTOMATIC[usize::from(number) % 9])?,
                size: match width {
                    HAIR => 60.0,
                    DOUBLE => 140.0,
                    width if width > DOUBLE => 180.0,
                    _ => 100.0,
                },
                frame: frame(Some(color), Some(color)),
            });
        };
        let flags = node.word(10);
        let color = |bit: u16, at| (flags & bit == 0).then(|| self.color(node.word(at)));
        Some(Marker {
            symbol: symbol(node.word(8))?,
            // Excel allows 2 to 72 points.
            size: f32::from(node.word(16)).clamp(40.0, 1440.0),
            frame: frame(color(0x10, 14), color(0x20, 12)),
        })
    }

    /// The look of a point with a format of its own. What is automatic both
    /// there and in the series stays as in the series.
    fn point_style(
        &mut self,
        node: &Node<'a>,
        series: &[&Node<'a>],
        base: PointStyle,
        look: Look,
    ) -> PointStyle {
        let mut out = base;
        let number = node.word(4);
        let is_kept = |id: u16, is_automatic: fn(&Node) -> bool| {
            let own = node.child(id);
            let shared = first(series, id);
            own.is_some_and(is_automatic) && shared.is_none_or(is_automatic)
        };
        if let Some(line) = node.child(LINE_FORMAT)
            && !is_kept(LINE_FORMAT, is_automatic_line)
        {
            out.frame.stroke = match look.is_filled {
                true => self.border(Some(line), if look.is_solid { HAIR } else { SINGLE }),
                false => self.stroke(line, self.color(line_color(number)), SINGLE),
            };
        }
        if look.is_filled {
            let has_shape = node.child(SHAPE_FORMAT).is_some();
            if has_shape || !is_kept(AREA_FORMAT, is_automatic_area) {
                let color = self.color(fill_color(number));
                if let Some(fill) = self.interior(&node.children, color) {
                    out.frame.fill = fill;
                }
            }
            if let Some(distance) = node.child(SECTOR).filter(|_| is_round(look.kind)) {
                out.explosion = f32::from(distance.word(0).min(100)) / 100.0;
            }
        } else if let Some(marker) = node.child(MARKER)
            && !is_kept(MARKER, |node| node.word(10) & 1 != 0)
            && !look.is_solid
        {
            let width = out.frame.stroke.map_or(SINGLE, |stroke| stroke.width);
            out.marker = self.marker(Some(marker), number, width);
        }
        out
    }

    // Labels

    /// Reads the label of a point or of all points: a text, or only what it
    /// shows. `outer` are texts whose formatting it takes over.
    fn label(
        &mut self,
        text: Option<&Node<'a>>,
        attached: Option<&Node<'a>>,
        outer: &[Option<&Node<'a>>],
        base: &DataLabels,
        kind: &GroupKind,
    ) -> Option<DataLabels> {
        let all: Vec<_> = [text].into_iter().chain(outer.iter().copied()).collect();
        let mut out = DataLabels {
            props: self.letters(&all),
            separator: "\n".to_owned(),
            text: None,
            ..base.clone()
        };
        let flags = text.map_or(0, |node| node.word(24));
        if flags & DELETED != 0 {
            return None;
        }
        let has = |flags: u16, bits: u16| flags & bits != 0;
        if let Some(content) = text.and_then(|node| node.child(LABEL_CONTENT)) {
            let mut reader = content.record.reader();
            reader.skip(12);
            let shown = reader.u16().unwrap_or(0);
            let len = reader.u16().unwrap_or(0);
            out.separator = match len {
                0 => "; ".to_owned(),
                _ => reader.flagged(len.into()).unwrap_or_default(),
            };
            out.series = has(shown, 1);
            out.category = has(shown, 2);
            out.value = has(shown, 4);
            out.percent = has(shown, 8);
            out.size = has(shown, 0x10);
        } else if text.is_some() {
            out.category = has(flags, 0x4800);
            out.value = has(flags, 4);
            out.percent = has(flags, 0x1800);
            out.size = has(flags, 0x2000);
            out.series = false;
        } else {
            let shown = attached?.word(0);
            out.category = has(shown, 0x14);
            out.value = has(shown, 1);
            out.percent = has(shown, 6);
            out.size = has(shown, 0x20);
            out.series = false;
        }
        out.percent &= is_round(kind);
        out.size &= matches!(kind, GroupKind::Bubble { .. });
        out.key = has(flags, 2);

        let link = text.and_then(|node| node.link(0));
        // A text that somebody wrote instead of what the flags say.
        let own = link.as_ref().and_then(|link| link.text.as_deref());
        if let Some(own) = own.filter(|_| !has(flags, 0x10)) {
            let lines = self.spans(text, own, &out.props).into_iter();
            let lines = lines.map(|spans| {
                let spans = spans.into_iter();
                spans.map(|span| LabelSpan { field: None, span }).collect()
            });
            out.text = Some(lines.collect());
        }
        let is_shown = out.value || out.percent || out.category || out.series || out.size;
        if !is_shown && out.text.is_none() {
            return None;
        }
        let code = link.filter(|link| link.node.word(2) & 1 != 0);
        if let Some(link) = code {
            out.format = self.styles.code(link.node.word(4)).to_string();
        } else if out.percent && !out.value {
            out.format = "0%".to_owned();
        }
        if let Some(text) = text {
            out.rotation = self.turn(text.word(30));
            out.position = match text.word(28) & 15 {
                1 => Some(LabelPosition::OutsideEnd),
                2 => Some(LabelPosition::InsideEnd),
                3 => Some(LabelPosition::Center),
                4 => Some(LabelPosition::InsideBase),
                5 => Some(LabelPosition::Above),
                6 => Some(LabelPosition::Below),
                7 => Some(LabelPosition::Left),
                8 => Some(LabelPosition::Right),
                9 => Some(LabelPosition::BestFit),
                10 => {
                    let message = "a label that was moved is at its usual place";
                    self.approximated("xls.chart-label", message);
                    base.position
                }
                _ => base.position,
            };
        }
        let mut frames = all.iter().flatten();
        let frame = frames.find_map(|node| node.child(FRAME));
        out.frame = self.framed(frame, Part::Text);
        Some(out)
    }

    // Trend lines and error bars

    /// Adds what is stored as series of their own that belong to this one.
    fn children(&mut self, parent: u16, parts: &Parts<'_, 'a>, out: &mut Series) {
        // Bars towards higher and lower values, across and upright.
        let mut bars: [[Option<ErrorBar>; 2]; 2] = Default::default();
        let all = parts.series.iter().enumerate();
        let is_own = |node: &Node| {
            let own = node.child(PARENT);
            own.is_some_and(|own| usize::from(own.word(0)) == usize::from(parent) + 1)
        };
        for (index, node) in all.filter(|(_, node)| is_own(node)) {
            let index = index as u16;
            let format = parts.formats.get(&(index, ALL));
            let line = format.and_then(|format| format.child(LINE_FORMAT));
            let black = self.color(WINDOW_TEXT);
            let stroke = |reader: &Self, width| match line {
                Some(line) => reader.stroke(line, black, width),
                None => Some(Stroke::solid(black, width)),
            };
            for own in node.all(TREND_LINE) {
                let stroke = stroke(self, DOUBLE);
                let label = parts.labels.get(&(index, ALL)).copied();
                let name = node.link(0).and_then(|link| link.text);
                out.trend_lines
                    .extend(self.trend_line(own, stroke, label, name, &out.name, parts));
            }
            for own in node.all(ERROR_BAR) {
                let kind = usize::from(own.byte(0));
                let is_custom = own.byte(1) == 4;
                let values = match is_custom {
                    true => self.numbers(node, index, 1).0,
                    false => Vec::new(),
                };
                if (1..=4).contains(&kind) {
                    let place = &mut bars[(kind - 1) / 2][(kind - 1) % 2];
                    *place = Some((own, stroke(self, SINGLE), values));
                }
            }
        }
        for (direction, [higher, lower]) in bars.into_iter().enumerate() {
            let directions = [higher.is_some(), lower.is_some()];
            let Some((node, stroke, _)) = higher.as_ref().or(lower.as_ref()) else {
                continue;
            };
            let amount = float_at(node.record.data, 4).unwrap_or(0.0);
            let (caps, stroke, kind) = (node.byte(2) == 1, *stroke, node.byte(1));
            let amount = match kind {
                1 => ErrorAmount::Fraction(amount / 100.0),
                2 => ErrorAmount::Fixed(amount),
                3 => ErrorAmount::Deviation(amount),
                4 => {
                    let values = |bar: Option<(_, _, Vec<_>)>| bar.map_or(Vec::new(), |bar| bar.2);
                    ErrorAmount::Each(values(higher), values(lower))
                }
                5 => ErrorAmount::StandardError,
                _ => continue,
            };
            out.error_bars.push(ErrorBars {
                horizontal: direction == 0,
                amount,
                directions,
                caps,
                stroke,
            });
        }
    }

    fn trend_line(
        &mut self,
        node: &Node,
        stroke: Option<Stroke>,
        label: Option<&Node<'a>>,
        name: Option<String>,
        series: &str,
        parts: &Parts<'_, 'a>,
    ) -> Option<TrendLine> {
        let order = node.byte(1);
        let (kind, title) = match node.byte(0) {
            0 if order <= 1 => (Trend::Linear, "Linear"),
            0 => (Trend::Polynomial(order.min(6)), "Polynomial"),
            1 => (Trend::Exponential, "Exponential"),
            2 => (Trend::Logarithmic, "Logarithmic"),
            3 => (Trend::Power, "Power"),
            4 => (Trend::MovingAverage(order.max(2).into()), "Moving average"),
            _ => return None,
        };
        let number = |at| float_at(node.record.data, at);
        let (formula, fit) = (node.byte(10) != 0, node.byte(11) != 0);
        let equation = (formula || fit).then(|| {
            let link = label.and_then(|node| node.link(0));
            let code = link.filter(|link| link.node.word(2) & 1 != 0);
            let frame = label.and_then(|node| node.child(FRAME));
            Equation {
                formula,
                fit,
                format: code.map_or_else(String::new, |link| {
                    self.styles.code(link.node.word(4)).to_string()
                }),
                position: label.and_then(|node| self.moved(node)),
                props: self.letters(&[label, parts.text]),
                frame: self.framed(frame, Part::Text),
            }
        });
        Some(TrendLine {
            kind,
            name: name.unwrap_or_else(|| format!("{title} ({series})")),
            stroke,
            forward: number(12).unwrap_or(0.0),
            backward: number(20).unwrap_or(0.0),
            // Without one, it is not a number.
            intercept: number(2),
            equation,
        })
    }
}

/// The number at a point. Text counts as 0, as in other formats.
fn value(point: Point) -> Option<f64> {
    match point {
        Point::Empty => None,
        Point::Number(value) => Some(value),
        Point::Text(_) => Some(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_colors_go_around_the_palette() {
        // Both ends of the tables in `xlchart.cxx`, and where they turn back.
        let lines = [0, 30, 31, 54, 55, 56].map(line_color);
        assert_eq!(lines, [32, 62, 8, 31, 63, 32]);
        let fills = [0, 39, 40, 55, 56].map(fill_color);
        assert_eq!(fills, [24, 63, 8, 23, 24]);
    }
}
