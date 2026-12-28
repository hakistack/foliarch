//! Reader for the series of a chart.

use std::collections::{BTreeMap, BTreeSet};

use foliarch_core::Result;
use foliarch_core::chart::{
    DataLabels, Equation, ErrorAmount, ErrorBars, Frame, GroupKind, LabelPosition, LabelSpan,
    LineShape, Marker, PointStyle, Series, Solid, Span, Symbol, Trend, TrendLine,
};
use foliarch_core::drawing::Paint;
use foliarch_core::word::Rgb;
use roxmltree::Node;

use super::{PROPERTIES, Reader, TEXT_SIZE, rotation, symbol_size};
use crate::graphic::GRAPHIC;
use crate::number::code;
use crate::source::{Point, areas};
use crate::style::Chain;
use crate::text::{Content, paragraphs, pieces};
use crate::xml::{child, children, color, get, is, is_true, number};

/// Interior of points without a colour of their own.
const FILL: Rgb = Rgb(0x99, 0xCC, 0xFF);
/// Most points of a series.
pub(super) const MAX_POINTS: usize = 32_000;
/// Interiors that LibreOffice gives to the points of a series in turns.
const COLORS: [Rgb; 12] = [
    Rgb(0x00, 0x45, 0x86),
    Rgb(0xFF, 0x42, 0x0E),
    Rgb(0xFF, 0xD3, 0x20),
    Rgb(0x57, 0x9D, 0x1C),
    Rgb(0x7E, 0x00, 0x21),
    Rgb(0x83, 0xCA, 0xFF),
    Rgb(0x31, 0x40, 0x04),
    Rgb(0xAE, 0xCF, 0x00),
    Rgb(0x4B, 0x1F, 0x6F),
    Rgb(0xFF, 0x95, 0x0E),
    Rgb(0xC5, 0x00, 0x0B),
    Rgb(0x00, 0x84, 0xD1),
];
const MAX_TREND_LINES: usize = 16;

/// Symbols in the order in which LibreOffice gives them to series.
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

impl<'a, 'd: 'a, 'x: 'd> Reader<'a, '_, 'd, 'x> {
    /// Reads a series; `None` if it has no values. `shared` keeps the first
    /// positions of the chart, which series without their own have, too.
    pub(super) fn series(
        &mut self,
        n: Node<'d, 'x>,
        kind: &GroupKind,
        index: usize,
        shared: &mut Option<Vec<Option<f64>>>,
    ) -> Result<Option<Series>> {
        let mut name = String::new();
        let own_name = areas(n, "chart:label-cell-address").and_then(|areas| self.data(areas));
        if let Some(text) = get(n, "loext:label-string") {
            text.clone_into(&mut name);
        } else if let Some(data) = own_name {
            name = data.text();
        }
        let values = areas(n, "chart:values-cell-range-address");
        let mut data = values.and_then(|areas| self.data(areas));
        if data.is_none() || name.is_empty() {
            let own = self.own.column(index + 1);
            if let Some((Point::Text(text), _)) = &own
                && name.is_empty()
                && data.is_none()
            {
                name.clone_from(text);
            }
            data = data.or(own.map(|(_, data)| data));
        }
        let Some(data) = data else {
            return Ok(None);
        };
        if name.is_empty() {
            name.clone_from(&data.usual_name);
        }
        let mut values = data.numbers();
        values.truncate(MAX_POINTS);

        let domains = children(Some(n), "chart:domain");
        let mut domains = domains.map(|n| {
            let data = areas(n, "table:cell-range-address").and_then(|areas| self.data(areas));
            data.map(|data| data.numbers()).unwrap_or_default()
        });
        let (first, second) = (domains.next(), domains.next());
        drop(domains);
        let mut sizes = Vec::new();
        let is_pair = matches!(kind, GroupKind::Scatter | GroupKind::Bubble { .. });
        let mut positions = first;
        if matches!(kind, GroupKind::Bubble { .. }) {
            let heights = positions.take().unwrap_or_default();
            sizes = std::mem::replace(&mut values, heights);
            positions = second;
        }
        if shared.is_none() {
            shared.clone_from(&positions);
        }
        let positions = positions.or_else(|| shared.clone()).filter(|_| is_pair);
        // Positions that are text are counted.
        let positions = positions.filter(|all| all.iter().any(Option::is_some));

        let own = self.style(n);
        let format = own.attribute("style:data-style-name");
        let format = format.and_then(|name| code(self.styles, name));
        let is_linked = own.get(PROPERTIES, "chart:link-data-style-to-source");
        let format = match (is_linked, format) {
            (Some("false"), Some(format)) => format,
            (_, format) => data.format.or(format).unwrap_or_default(),
        };
        let style = self.point_style(&own, kind, index)?;
        let mut labels = self.labels(&own, &format)?;
        if let Some(n) = child(n, "chart:data-label") {
            labels = self.edited_label(n, labels, &format)?;
        }
        if matches!(kind, GroupKind::Bar { .. }) {
            above_bars(&mut labels);
        }
        let mut points = BTreeMap::new();
        let mut point_labels = BTreeMap::new();
        let mut colored = BTreeSet::new();
        let mut next = 0_usize;
        for n in children(Some(n), "chart:data-point") {
            let count = number(n, "chart:repeated").unwrap_or(1_usize).max(1);
            let first = next;
            next = first.saturating_add(count);
            // One more stands for all points in a second plot.
            if first > values.len() {
                break;
            }
            let label = child(n, "chart:data-label");
            let name = get(n, "chart:style-name");
            if name.is_none() && label.is_none() {
                continue;
            }
            let mut chain = own.without_default();
            if name.is_some() {
                let own = self.style(n);
                if own.get(GRAPHIC, "draw:fill-color").is_some() {
                    colored.extend(first..next.min(values.len()));
                }
                let mut styles = self.style(n).styles;
                styles.extend(chain.styles);
                chain.styles = styles;
            }
            let point = self.point_style(&chain, kind, index)?;
            let mut own_labels = self.labels(&chain, &format)?;
            if let Some(n) = label {
                own_labels = self.edited_label(n, own_labels, &format)?;
            }
            if matches!(kind, GroupKind::Bar { .. }) {
                above_bars(&mut own_labels);
            }
            let side = |name: &str| get(n, name).and_then(|v| v.parse::<f32>().ok());
            let shift = [
                side("loext:custom-label-pos-x"),
                side("loext:custom-label-pos-y"),
            ];
            if shift.iter().any(Option::is_some) {
                self.approximated("a label of a chart that was moved is at its usual place");
            }
            for index in first..next.min(values.len() + 1) {
                points.insert(index, point.clone());
                if own_labels != labels {
                    point_labels.insert(index, own_labels.clone());
                }
            }
        }

        if matches!(kind, GroupKind::Pie { .. } | GroupKind::Doughnut { .. }) {
            // `PieChart::createOneRing`
            let count = (values.len() + 1).min(self.points_left);
            if count <= values.len() {
                self.approximated("some of very many points of a chart have the same colour");
            }
            self.points_left -= count;
            for index in 0..count {
                if colored.contains(&index) {
                    continue;
                }
                let point = points.entry(index).or_insert_with(|| style.clone());
                if let Some(fill) = &mut point.frame.fill
                    && matches!(fill.paint, Paint::Solid(_))
                {
                    fill.paint = Paint::Solid(COLORS[index % COLORS.len()]);
                }
            }
        }

        let interpolation = self.with_default(&own, "chart:interpolation");
        let is_line = matches!(kind, GroupKind::Line { .. } | GroupKind::Scatter);
        let line = match interpolation.filter(|_| is_line) {
            Some("cubic-spline") => LineShape::Smooth,
            Some("b-spline") => {
                self.approximated("a smooth line of a chart passes through its points");
                LineShape::Smooth
            }
            Some("step-start") => LineShape::StepAcross,
            Some("step-end") => LineShape::StepUp,
            Some("step-center-x") => LineShape::StepMiddle,
            Some("step-center-y") => LineShape::StepHalfway,
            _ => LineShape::Straight,
        };
        let trend_lines = self.trend_lines(n, &own, &name)?;
        let error_bars = self.error_bars(n, &own, values.len())?;
        Ok(Some(Series {
            name,
            values,
            positions: positions.unwrap_or_default(),
            sizes,
            format,
            style,
            points,
            line,
            solid: match self.with_default(&own, "chart:solid-type") {
                Some("cylinder") => Solid::Cylinder,
                Some("cone") => Solid::Cone,
                Some("pyramid") => Solid::Pyramid,
                _ => Solid::Block,
            },
            labels,
            point_labels,
            trend_lines,
            error_bars,
            ..Default::default()
        }))
    }

    /// A property of a series, which the plot area can have for all.
    fn with_default(&self, own: &Chain<'d, 'x>, name: &str) -> Option<&'d str> {
        let own = own.get(PROPERTIES, name);
        own.or_else(|| self.plot_property(name))
    }

    fn point_style(
        &mut self,
        own: &Chain<'d, 'x>,
        kind: &GroupKind,
        index: usize,
    ) -> Result<PointStyle> {
        let is_line = matches!(
            kind,
            GroupKind::Line { .. } | GroupKind::Scatter | GroupKind::Radar { filled: false, .. }
        );
        if !is_line {
            let explosion = own.get(PROPERTIES, "chart:pie-offset");
            let explosion: f32 = explosion.and_then(|v| v.parse().ok()).unwrap_or(0.0);
            return Ok(PointStyle {
                frame: self.frame(own, Some(FILL), true)?,
                marker: None,
                explosion: (explosion / 100.0).clamp(0.0, 1.0),
            });
        }
        let mut stroke = self.stroke(own, true);
        let line = own.get(GRAPHIC, "svg:stroke-color").and_then(color);
        if let Some(stroke) = &mut stroke
            && line.is_none()
        {
            stroke.color = FILL;
        }
        if self.with_default(own, "chart:lines") == Some("false")
            && matches!(kind, GroupKind::Line { .. })
        {
            stroke = None;
        }
        let marker = self.marker(own, kind, index, line.unwrap_or(FILL));
        Ok(PointStyle {
            frame: Frame {
                stroke,
                ..Default::default()
            },
            marker,
            explosion: 0.0,
        })
    }

    fn marker(
        &mut self,
        own: &Chain<'d, 'x>,
        kind: &GroupKind,
        index: usize,
        color: Rgb,
    ) -> Option<Marker> {
        let symbol = match self.with_default(own, "chart:symbol-type")? {
            "automatic" => {
                // `VDataSeries::getSymbolProperties` skips the first symbol.
                let shift = usize::from(*kind == GroupKind::Scatter);
                AUTOMATIC[(index + shift) % AUTOMATIC.len()]
            }
            "named-symbol" => match self.with_default(own, "chart:symbol-name")? {
                "square" => Symbol::Square,
                "diamond" => Symbol::Diamond,
                "arrow-down" => Symbol::TriangleDown,
                "arrow-up" => Symbol::Triangle,
                "arrow-right" => Symbol::TriangleRight,
                "arrow-left" => Symbol::TriangleLeft,
                "circle" => Symbol::Circle,
                "x" => Symbol::Cross,
                "plus" => Symbol::Plus,
                "star" | "asterisk" => Symbol::Star,
                "horizontal-bar" => Symbol::Dash,
                _ => {
                    self.approximated("a symbol of a chart is a square instead of another form");
                    Symbol::Square
                }
            },
            "image" => {
                self.approximated("a picture that stands for a point of a chart is a square");
                Symbol::Square
            }
            _ => return None,
        };
        // About what `lcl_setAutomaticSymbolSize` finds for charts of old files.
        let usual = self.size[1] as f32 * 20.0 * 0.02;
        Some(Marker {
            symbol,
            size: symbol_size(own, &self.plot).unwrap_or(usual),
            frame: Frame {
                fill: Some(color.into()),
                stroke: None,
                halos: Vec::new(),
            },
        })
    }

    /// The labels that a style gives to points, if any.
    fn labels(&mut self, own: &Chain<'d, 'x>, format: &str) -> Result<Option<DataLabels>> {
        let number = self.with_default(own, "chart:data-label-number");
        let is_set = |name| is_true(self.with_default(own, name));
        let mut out = DataLabels {
            value: matches!(number, Some("value" | "value-and-percentage")),
            percent: matches!(number, Some("percentage" | "value-and-percentage")),
            category: is_set("chart:data-label-text"),
            series: is_set("chart:data-label-series"),
            key: is_set("chart:data-label-symbol"),
            ..Default::default()
        };
        if !(out.value || out.percent || out.category || out.series) {
            return Ok(None);
        }
        let separator = own.properties(PROPERTIES).find_map(|n| {
            let n = child(n, "chart:label-separator")?;
            let mut text = String::new();
            for piece in paragraphs(n).into_iter().flat_map(|n| pieces(n, false)) {
                match piece.content {
                    Content::Text(part) => text += &part,
                    Content::Line => text.push('\n'),
                    _ => text.push(' '),
                }
            }
            Some(text)
        });
        out.separator = separator.unwrap_or_else(|| " ".to_owned());
        let percent = own.attribute("style:percentage-data-style-name");
        let percent = percent.and_then(|name| code(self.styles, name));
        out.format = match out.value {
            true => format.to_owned(),
            false => percent.unwrap_or_else(|| "0%".to_owned()),
        };
        out.position = self
            .with_default(own, "chart:label-position")
            .and_then(label_position);
        out.props = self.text(own, TEXT_SIZE);
        out.rotation = -rotation(own).unwrap_or(0.0);
        out.leader = own.get(PROPERTIES, "loext:custom-leader-lines") != Some("false");
        if let Some(value) = own
            .get(PROPERTIES, "loext:label-stroke-color")
            .and_then(color)
            && own.get(PROPERTIES, "loext:label-stroke") == Some("solid")
        {
            out.frame.stroke = Some(foliarch_core::drawing::Stroke::solid(value, 1.0));
        }
        if let Some(value) = own
            .get(PROPERTIES, "loext:label-fill-color")
            .and_then(color)
            && own.get(PROPERTIES, "loext:label-fill") == Some("solid")
        {
            out.frame.fill = Some(value.into());
        }
        Ok(Some(out))
    }

    /// A label with a text or a frame of its own.
    fn edited_label(
        &mut self,
        n: Node<'d, 'x>,
        base: Option<DataLabels>,
        format: &str,
    ) -> Result<Option<DataLabels>> {
        let own = self.style(n);
        let mut out = match base {
            Some(base) => base,
            None => match self.labels(&own, format)? {
                Some(own) => own,
                None => DataLabels {
                    props: self.text(&own, TEXT_SIZE),
                    ..Default::default()
                },
            },
        };
        if !own.styles.is_empty() {
            out.frame = self.frame(&own, None, false)?;
        }
        let mut lines: Vec<Vec<LabelSpan>> = Vec::new();
        for n in paragraphs(n) {
            let mut line = Vec::new();
            for piece in pieces(n, false) {
                let mut props = out.props.clone();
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
                line.push(LabelSpan {
                    field: None,
                    span: Span { text, props },
                });
            }
            lines.push(line);
        }
        if lines.iter().any(|line| !line.is_empty()) {
            out.text = Some(lines);
        }
        let shows = out.value || out.percent || out.category || out.series || out.text.is_some();
        Ok(shows.then_some(out))
    }

    fn trend_lines(
        &mut self,
        n: Node<'d, 'x>,
        own: &Chain<'d, 'x>,
        series: &str,
    ) -> Result<Vec<TrendLine>> {
        let mut out = Vec::new();
        let curves = children(Some(n), "chart:regression-curve");
        let curves = curves.map(|n| (Some(n), self.style(n)));
        let mut curves: Vec<_> = curves.take(MAX_TREND_LINES).collect();
        // Older files have them in the style of the series.
        if curves.is_empty() {
            curves.push((None, own.clone()));
        }
        for (node, style) in curves {
            let property = |name: &str| {
                let own = style.get(PROPERTIES, &format!("chart:{name}"));
                own.or_else(|| style.get(PROPERTIES, &format!("loext:{name}")))
            };
            let value = |name: &str| -> Option<f64> {
                let value: f64 = property(name)?.parse().ok()?;
                value.is_finite().then_some(value)
            };
            let (kind, title) = match property("regression-type").unwrap_or("none") {
                "linear" => (Trend::Linear, "Linear"),
                "logarithmic" => (Trend::Logarithmic, "Logarithmic"),
                "exponential" => (Trend::Exponential, "Exponential"),
                "power" => (Trend::Power, "Power"),
                "polynomial" => {
                    let degree = value("regression-max-degree").unwrap_or(2.0);
                    (
                        Trend::Polynomial(degree.clamp(1.0, 6.0) as u8),
                        "Polynomial",
                    )
                }
                "moving-average" => {
                    let count = value("regression-period").unwrap_or(2.0);
                    let kind = Trend::MovingAverage(count.clamp(2.0, 255.0) as usize);
                    if !matches!(property("regression-moving-type"), None | Some("prior")) {
                        let message = "a moving average in a chart is that of the points before";
                        self.approximated(message);
                    }
                    (kind, "Moving average")
                }
                _ => continue,
            };
            let name = property("regression-name").filter(|name| !name.is_empty());
            let forced = is_true(property("regression-force-intercept"));
            let equation = node.and_then(|n| child(n, "chart:equation"));
            let equation = match equation {
                Some(n) => self.equation(n)?,
                None => None,
            };
            let distance = |name| value(name).unwrap_or(0.0);
            out.push(TrendLine {
                kind,
                name: match name {
                    Some(name) => name.to_owned(),
                    None => format!("{title} ({series})"),
                },
                forward: distance("regression-extrapolate-forward"),
                backward: distance("regression-extrapolate-backward"),
                intercept: value("regression-intercept-value").filter(|_| forced),
                stroke: self.stroke(&style, true),
                equation,
            });
        }
        let mean = n.children().find(|n| is(*n, "chart:mean-value"));
        if mean.is_some() || is_true(own.get(PROPERTIES, "chart:mean-value")) {
            let style = mean.map_or_else(|| own.clone(), |n| self.style(n));
            out.push(TrendLine {
                kind: Trend::Polynomial(0),
                name: format!("Mean ({series})"),
                forward: 0.0,
                backward: 0.0,
                intercept: None,
                stroke: self.stroke(&style, true),
                equation: None,
            });
        }
        Ok(out)
    }

    fn equation(&mut self, n: Node<'d, 'x>) -> Result<Option<Equation>> {
        let is_set = |name| is_true(get(n, name));
        let formula = is_set("chart:display-equation") || is_set("loext:automatic-content");
        let fit = is_set("chart:display-r-square");
        if !formula && !fit {
            return Ok(None);
        }
        let own = self.style(n);
        let format = own.attribute("style:data-style-name");
        let format = format.and_then(|name| code(self.styles, name));
        Ok(Some(Equation {
            formula,
            fit,
            format: format.filter(|code| code != "General").unwrap_or_default(),
            position: self.position(n, &own),
            props: self.text(&own, TEXT_SIZE),
            frame: self.frame(&own, None, false)?,
        }))
    }

    fn error_bars(
        &mut self,
        n: Node<'d, 'x>,
        own: &Chain<'d, 'x>,
        count: usize,
    ) -> Result<Vec<ErrorBars>> {
        let mut out = Vec::new();
        let bars = children(Some(n), "chart:error-indicator").take(2);
        let bars = bars.map(|n| (get(n, "chart:dimension") == Some("x"), self.style(n)));
        let mut bars: Vec<_> = bars.collect();
        // Older files have them in the style of the series.
        if bars.is_empty() {
            bars.push((false, own.clone()));
        }
        for (horizontal, style) in bars {
            let property = |name| style.get(PROPERTIES, name);
            let value = |name| -> Option<f64> {
                let value: f64 = property(name)?.parse().ok()?;
                value.is_finite().then_some(value)
            };
            let cells = |name| {
                let data = property(name).and_then(|areas| self.data(areas));
                data.map(|data| data.numbers()).unwrap_or_default()
            };
            let amount = match property("chart:error-category").unwrap_or("none") {
                "constant" => {
                    // LibreOffice reads these limits the other way round.
                    let up = value("chart:error-lower-limit").unwrap_or(0.0);
                    let down = value("chart:error-upper-limit").unwrap_or(0.0);
                    match up == down {
                        true => ErrorAmount::Fixed(up),
                        false => ErrorAmount::Each(vec![Some(up); count], vec![Some(down); count]),
                    }
                }
                "percentage" => {
                    ErrorAmount::Fraction(value("chart:error-percentage").unwrap_or(0.0) / 100.0)
                }
                "standard-deviation" => {
                    let weight = value("chart:std-weight").or_else(|| value("loext:std-weight"));
                    ErrorAmount::Deviation(weight.unwrap_or(1.0))
                }
                "standard-error" => ErrorAmount::StandardError,
                "cell-range" => ErrorAmount::Each(
                    cells("chart:error-upper-range"),
                    cells("chart:error-lower-range"),
                ),
                "none" => continue,
                _ => {
                    self.dropped("error bars of a chart were dropped, as their kind is not known");
                    continue;
                }
            };
            let directions = [
                is_true(property("chart:error-upper-indicator")),
                is_true(property("chart:error-lower-indicator")),
            ];
            if directions == [false; 2] {
                continue;
            }
            out.push(ErrorBars {
                horizontal,
                amount,
                directions,
                caps: true,
                stroke: self.stroke(&style, true),
            });
        }
        Ok(out)
    }
}

/// Labels above bars are beyond their ends.
fn above_bars(labels: &mut Option<DataLabels>) {
    if let Some(labels) = labels
        && labels.position == Some(LabelPosition::Above)
    {
        labels.position = Some(LabelPosition::OutsideEnd);
    }
}

fn label_position(name: &str) -> Option<LabelPosition> {
    Some(match name {
        "center" => LabelPosition::Center,
        "inside" => LabelPosition::InsideEnd,
        "near-origin" => LabelPosition::InsideBase,
        "outside" => LabelPosition::OutsideEnd,
        "left" | "top-left" | "bottom-left" => LabelPosition::Left,
        "right" | "top-right" | "bottom-right" => LabelPosition::Right,
        "top" => LabelPosition::Above,
        "bottom" => LabelPosition::Below,
        "avoid-overlap" => LabelPosition::BestFit,
        _ => return None,
    })
}
