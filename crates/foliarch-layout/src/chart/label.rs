//! Labels of data points.

use foliarch_core::Result;
use foliarch_core::chart::{Chart, DataLabels, GroupKind, LabelField, SeriesGroup, Span};
use foliarch_core::drawing::Stroke;
use foliarch_core::word::Rgb;

use super::MM;
use super::legend::key;
use super::text::{Block, Painter, Place};
use crate::display::Area;
use foliarch_calc::value_format::format_number;

/// A point that has a label.
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot {
    pub series: usize,
    pub index: usize,
    /// Where the label goes, and its distance from there.
    pub at: [f32; 2],
    pub place: Place,
    pub gap: f32,
    pub value: f64,
    /// What the value is a share of.
    pub total: f64,
}

/// The point of an area that is closest to another point.
pub(super) fn nearest(area: Area, [x, y]: [f32; 2]) -> [f32; 2] {
    [
        x.min(area.x + area.width).max(area.x),
        y.min(area.y + area.height).max(area.y),
    ]
}

impl Painter<'_, '_, '_> {
    /// Text of a label (`VSeriesPlotter::createDataLabel`).
    pub fn label_block(
        &mut self,
        chart: &Chart,
        group: &SeriesGroup,
        spot: &Spot,
        labels: &DataLabels,
        limit: f32,
    ) -> Result<Option<Block>> {
        let series = &group.series[spot.series];
        let number = |code: &str, value| format_number(code, value, chart.date_1904);
        let share = (spot.value / spot.total).abs();
        let share = if share.is_finite() { share } else { 0.0 };
        let field = |field| match field {
            LabelField::Value => number(&labels.format, spot.value),
            // The format belongs to the value if both are shown.
            LabelField::Percent if labels.value => number("0%", share),
            LabelField::Percent => number(&labels.format, share),
            LabelField::Category => match group.kind {
                GroupKind::Scatter | GroupKind::Bubble { .. } => {
                    let position = series.positions.get(spot.index).copied().flatten();
                    number("", position.unwrap_or(spot.index as f64 + 1.0))
                }
                _ => super::category_name(chart, group.axes, spot.index),
            },
            LabelField::Series => super::series_name(series, spot.series),
        };
        let paragraphs = match &labels.text {
            Some(text) => {
                let filled = text.iter().map(|spans| {
                    let spans = spans.iter().map(|part| Span {
                        text: part.field.map_or_else(|| part.span.text.clone(), field),
                        props: part.span.props.clone(),
                    });
                    spans.collect()
                });
                filled.collect()
            }
            None => {
                let size = series.sizes.get(spot.index).copied().flatten();
                let size = size.filter(|_| labels.size);
                let parts = [
                    labels.category.then(|| field(LabelField::Category)),
                    labels.series.then(|| field(LabelField::Series)),
                    labels.value.then(|| field(LabelField::Value)),
                    size.map(|size| number(&labels.format, size)),
                    labels.percent.then(|| field(LabelField::Percent)),
                ];
                let parts: Vec<String> = parts
                    .into_iter()
                    .flatten()
                    .filter(|part| !part.is_empty())
                    .collect();
                vec![vec![Span {
                    text: parts.join(&labels.separator),
                    props: labels.props.clone(),
                }]]
            }
        };
        if paragraphs.iter().flatten().all(|span| span.text.is_empty()) {
            return Ok(None);
        }
        self.block(&paragraphs, Some(limit)).map(Some)
    }

    /// Draws the label of a point.
    pub fn label(&mut self, chart: &Chart, group: &SeriesGroup, spot: &Spot) -> Result<()> {
        let Some(labels) = group.series[spot.series].label(spot.index) else {
            return Ok(());
        };
        let [width, height] = self.size;
        let limit = width.min(height) / 3.0;
        let Some(block) = self.label_block(chart, group, spot, labels, limit)? else {
            return Ok(());
        };
        let [mut x, mut y] = spot.at;
        match spot.place {
            Place::Center => {}
            Place::Left => x -= spot.gap,
            Place::Right => x += spot.gap,
            Place::Above => y -= spot.gap,
            Place::Below => y += spot.gap,
        }
        let center = block.center([x, y], spot.place, labels.rotation);
        let [dx, dy] = labels.offset;
        if labels.leader && labels.offset != [0.0; 2] {
            let moved = [center[0] + dx * width, center[1] + dy * height];
            let end = nearest(block.bounds(moved, labels.rotation), spot.at);
            self.leader_line(spot.at, end, Rgb(0, 0, 0));
        }
        self.draw_label(group, spot, labels, &block, center);
        Ok(())
    }

    /// Joins a point with its label unless they are close to each other.
    pub fn leader_line(&mut self, from: [f32; 2], to: [f32; 2], color: Rgb) {
        let length = (to[0] - from[0]).hypot(to[1] - from[1]);
        if length >= self.size[0].hypot(self.size[1]) * 0.01 {
            self.line(from, to, Some(Stroke::solid(color, 5.0)));
        }
    }

    /// Draws a label with its background and symbol, with the middle of the
    /// text at a point.
    pub fn draw_label(
        &mut self,
        group: &SeriesGroup,
        spot: &Spot,
        labels: &DataLabels,
        block: &Block,
        [x, y]: [f32; 2],
    ) {
        let mut x = x + labels.offset[0] * self.size[0];
        let y = y + labels.offset[1] * self.size[1];
        let point = group.varied.then_some(spot.index);
        if labels.key
            && let Some(key) = key(group, spot.series, point)
        {
            let font = labels.props.size.map_or(200.0, |size| size.0 as f32);
            let side = font * 0.6;
            let room = side + (font * 0.22).max(100.0 * MM);
            x += match spot.place {
                Place::Left => 0.0,
                Place::Right => room,
                _ => room / 2.0,
            };
            let area = Area {
                x: x - block.width / 2.0 - room,
                y: y - side / 2.0,
                width: side,
                height: side,
            };
            self.key(&key, area);
        }
        self.framed_text(block, [x, y], labels.rotation, &labels.frame);
    }
}
