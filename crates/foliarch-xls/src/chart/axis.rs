//! Axes of charts, and the walls behind them.

use foliarch_art::bytes::u16_at;
use foliarch_core::calendar::{EPOCH_1904, first_of_month};
use foliarch_core::chart::{
    Axes, Axis, AxisKind, Category, Crossing, DateUnit, DateUnits, Frame, GroupKind, LabelPlace,
    Ticks, is_date_format,
};
use foliarch_core::drawing::Stroke;

use super::{
    AREA_FORMAT, ChartReader, FONT, Group, HAIR, LINE_FORMAT, Node, Part, SHAPE_FORMAT, TABLE,
    TEXT, VIEW, WINDOW_TEXT,
};
use crate::page::float_at;

const AXIS: u16 = 0x101D;
const TICK: u16 = 0x101E;
const VALUES: u16 = 0x101F;
const LABELS: u16 = 0x1020;
/// Says which part of an axis the next record is about.
const AXIS_LINE: u16 = 0x1021;
const FORMAT: u16 = 0x104E;
const DATES: u16 = 0x1062;

fn unit(number: u16) -> DateUnit {
    match number {
        1 => DateUnit::Month,
        2 => DateUnit::Year,
        _ => DateUnit::Day,
    }
}

fn ticks(flags: u8) -> Ticks {
    Ticks {
        inside: flags & 1 != 0,
        outside: flags & 2 != 0,
    }
}

/// An axis of a set by its number: 0 for the categories, 1 for the values.
fn find<'n, 'a>(set: &'n Node<'a>, number: u16) -> Option<&'n Node<'a>> {
    set.all(AXIS).filter(|axis| axis.word(0) == number).last()
}

impl<'a> ChartReader<'a, '_> {
    /// The look of the walls, which belongs to the first axis, or of the floor,
    /// which belongs to the second one.
    pub(super) fn wall(&mut self, set: &Node<'a>, number: u16, part: Part) -> Frame {
        let nodes = find(set, number).map_or(&[][..], |axis| &axis.children);
        let is_start = |node: &Node| node.record.id == AXIS_LINE && node.word(0) == 3;
        let start = nodes.iter().rposition(is_start);
        let nodes = start.map_or(&[][..], |start| &nodes[start + 1..]);
        let is_look = |node: &&Node| {
            let looks = [LINE_FORMAT, AREA_FORMAT, SHAPE_FORMAT];
            looks.contains(&node.record.id)
        };
        let count = nodes.iter().take_while(is_look).count();
        self.frame(&nodes[..count], part)
    }

    pub(super) fn axes(
        &mut self,
        group: &Group<'_, 'a>,
        kind: &GroupKind,
        base: Option<&Node<'a>>,
    ) -> Axes {
        let is_pair = matches!(kind, GroupKind::Scatter | GroupKind::Bubble { .. });
        let is_radar = matches!(kind, GroupKind::Radar { .. });
        let nodes = [0, 1].map(|number| find(group.set, number));
        let mut set = Axes {
            x: self.axis(nodes[0], base, !is_pair),
            y: self.axis(nodes[1], base, false),
            ..Default::default()
        };
        // The record of an axis says where the other one meets it.
        set.x.crossing = nodes[1].map_or(Crossing::Zero, value_crossing);
        set.y.crossing = match nodes[0] {
            Some(node) if is_pair => value_crossing(node),
            Some(node) => self.category_crossing(node, group.node.child(VIEW).is_some()),
            None => Crossing::Zero,
        };
        // Titles of the second and the first axis have the numbers 2 and 3.
        for (axis, number) in [(&mut set.x, 3), (&mut set.y, 2)] {
            let titles = group.set.all(TEXT);
            let title = titles.filter(|text| text.target()[0] == number).last();
            axis.title = title.and_then(|title| self.title(Some(title), base, "Axis Title"));
        }
        if is_pair {
            let first = group.series.first().filter(|_| set.x.format.is_empty());
            let data = first.and_then(|(index, node)| self.data(node, *index, 2));
            set.x.format = data.and_then(|data| data.format).unwrap_or(set.x.format);
            return set;
        }

        set.categories = self.categories(group);
        let labels = nodes[0].and_then(|node| node.child(LABELS));
        let is_bar = matches!(kind, GroupKind::Bar { .. });
        let has_table = group.set.child(TABLE).is_some();
        let between = labels.is_none_or(|node| node.word(6) & 1 != 0);
        let between = !is_radar && (between || is_bar || has_table);
        set.x.kind = AxisKind::Category { between };
        if is_radar {
            set.x.stroke = None;
            let is_type = |node: &&Node| matches!(node.record.id, 0x103E | 0x1040);
            let own = group.node.children.iter().find(is_type);
            if own.is_some_and(|node| node.word(0) & 1 == 0) {
                set.x.labels = LabelPlace::None;
            }
            return set;
        }

        let Some(dates) = nodes[0].and_then(|node| node.child(DATES)) else {
            return set;
        };
        let flags = dates.word(16);
        let is_wanted = match flags & 0x80 != 0 {
            true => is_date_format(&set.categories.format),
            false => flags & 0x10 != 0,
        };
        let names = &set.categories.names;
        let is_number = |name: &Category| matches!(name, Category::Number(_));
        let is_text = |name: &Category| !is_number(name) && *name != Category::default();
        if is_wanted
            && set.categories.levels.is_empty()
            && names.iter().any(is_number)
            && !names.iter().any(is_text)
        {
            self.date_scale(&mut set.x, dates);
            set.x.kind = AxisKind::Date { between };
        }
        set
    }

    /// Reads the scale of an axis of dates.
    fn date_scale(&self, axis: &mut Axis, node: &Node) {
        let flags = node.word(16);
        // Without this flag, the axis was never one of dates.
        if flags & 0x10 == 0 {
            return;
        }
        let base = node.word(12);
        let day = |bit, at| (flags & bit == 0).then(|| self.day(node.word(at), base));
        let step = |bit, at| {
            let step = node.word(at);
            (flags & bit == 0 && step > 0).then(|| f64::from(step))
        };
        (axis.min, axis.max) = (day(1, 0), day(2, 2));
        (axis.major, axis.minor) = (step(4, 4), step(8, 8));
        axis.units = DateUnits {
            base: (flags & 0x20 == 0).then(|| unit(base)),
            major: unit(node.word(6)),
            minor: unit(node.word(10)),
        };
    }

    /// The day that a number of days, months or years stands for.
    fn day(&self, value: u16, unit: u16) -> f64 {
        let (year, shift) = match self.date_1904 {
            true => (1904, EPOCH_1904),
            false => (1900, 0),
        };
        let first = |year, month| (first_of_month(year, month) - shift) as f64;
        match unit {
            1 => first(year + i64::from(value / 12), u32::from(value % 12) + 1),
            2 => first(year + i64::from(value), 1),
            _ => value.into(),
        }
    }

    fn category_crossing(&self, node: &Node, is_solid: bool) -> Crossing {
        let labels = node.child(LABELS);
        let (at, flags) = labels.map_or((1, 0), |node| (node.word(0), node.word(6)));
        // In a solid chart, the axis of values stays at the left.
        let last = if is_solid { 4 } else { 2 };
        if flags & last != 0 {
            return Crossing::Max;
        }
        let dates = node.child(DATES).filter(|node| node.word(16) & 0x10 != 0);
        match dates {
            _ if is_solid => Crossing::Zero,
            Some(dates) if dates.word(16) & 0x40 != 0 => Crossing::Zero,
            Some(dates) => Crossing::At(self.day(dates.word(14), dates.word(12))),
            None if at <= 1 => Crossing::Zero,
            None => Crossing::At(at.into()),
        }
    }

    /// Reads an axis without what depends on others.
    fn axis(&mut self, node: Option<&Node<'a>>, base: Option<&Node<'a>>, has_names: bool) -> Axis {
        let black = self.color(WINDOW_TEXT);
        let mut out = Axis {
            stroke: Some(Stroke::solid(black, HAIR)),
            major_ticks: ticks(2),
            text: self.letters(&[base]),
            ..Default::default()
        };
        let Some(node) = node else { return out };

        let line = |number| node.after(AXIS_LINE, number, LINE_FORMAT);
        if let Some(own) = line(0) {
            out.hidden = own.word(8) & 4 == 0;
            out.stroke = self.stroke(own, black, HAIR);
        }
        out.major_grid = line(1).and_then(|own| self.stroke(own, black, HAIR));
        out.minor_grid = line(2).and_then(|own| self.stroke(own, black, HAIR));

        let tick = node.child(TICK);
        if let Some(tick) = tick {
            out.major_ticks = ticks(tick.byte(0));
            out.minor_ticks = ticks(tick.byte(1));
            out.labels = match tick.byte(2) {
                0 => LabelPlace::None,
                1 => LabelPlace::Low,
                2 => LabelPlace::High,
                _ => LabelPlace::Axis,
            };
            let (flags, rotation) = (tick.word(24), tick.word(28));
            let is_free = rotation == 0 && flags & 0x20 != 0;
            out.rotation = (!is_free).then(|| self.turn(rotation));
        }
        if let Some(font) = node.child(FONT) {
            let (flags, color) = tick.map_or((1, 0), |tick| (tick.word(24), tick.word(26)));
            out.text = self.font(font.word(0), flags & 1 != 0, color);
        }
        if let Some(format) = node.child(FORMAT) {
            out.format = self.styles.code(format.word(0)).to_string();
        }

        if has_names {
            if let Some(labels) = node.child(LABELS) {
                out.reversed = labels.word(6) & 4 != 0;
                let step = usize::from(labels.word(2));
                out.label_step = if step > 1 { step } else { 0 };
            }
        } else if let Some(values) = node.child(VALUES) {
            let flags = values.word(40);
            let is_log = flags & 0x20 != 0;
            let number = |bit, at| {
                let value = float_at(values.record.data, at)?;
                (flags & bit == 0).then_some(value)
            };
            let end = |bit, at| {
                let value = number(bit, at)?;
                Some(if is_log { 10f64.powf(value) } else { value })
            };
            (out.min, out.max) = (end(1, 0), end(2, 8));
            out.major = number(4, 16).filter(|step| *step > 0.0);
            out.minor = number(8, 24).filter(|step| *step > 0.0);
            out.log = is_log.then_some(10.0);
            out.reversed = flags & 0x40 != 0;
        }
        out
    }
}

/// Where the other axis meets one of values.
fn value_crossing(node: &Node) -> Crossing {
    let Some(values) = node.child(VALUES) else {
        return Crossing::Zero;
    };
    let data = values.record.data;
    let flags = u16_at(data, 40).unwrap_or(0x10);
    match float_at(data, 32) {
        _ if flags & 0x80 != 0 => Crossing::Max,
        Some(at) if flags & 0x10 == 0 => match flags & 0x20 != 0 {
            true => Crossing::At(10f64.powf(at)),
            false => Crossing::At(at),
        },
        _ => Crossing::Zero,
    }
}
