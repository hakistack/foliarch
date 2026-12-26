//! Blocks of text in a chart, and what draws everything on it.

use foliarch_core::Result;
use foliarch_core::chart::{Frame, Span};
use foliarch_core::drawing::{CanvasItem, Fill, Halo, Label, PathCommand, Stroke};
use foliarch_core::word::RunProps;

use crate::display::Area;
use crate::flow::Flow;

/// Most characters in a block of text.
const MAX_TEXT: usize = 2000;

/// Bytes of a word that is probably longer than a line.
const LONG_WORD: usize = 100;

/// Side of a point where a block of text goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Center,
    Left,
    Right,
    Above,
    Below,
}

/// Lines of text.
#[derive(Clone, Debug, Default)]
pub(super) struct Block {
    pub width: f32,
    pub height: f32,
    lines: Vec<Line>,
    /// Whether a word is divided between lines.
    pub broken: bool,
    /// Whether lines start at the left instead of being centred.
    pub flush: bool,
    /// Shadows and glows of its letters.
    pub halos: Vec<Halo>,
}

#[derive(Clone, Debug, Default)]
struct Line {
    width: f32,
    height: f32,
    ascent: f32,
    /// Width of the blanks at its end.
    blank: f32,
    pieces: Vec<Piece>,
}

/// Text with the same formatting in a line.
#[derive(Clone, Debug)]
struct Piece {
    x: f32,
    text: String,
    props: RunProps,
    width: f32,
}

impl Block {
    /// Adds space on every side.
    pub fn pad(&mut self, across: f32, along: f32) {
        self.width += 2.0 * across;
        self.height += 2.0 * along;
        if let Some(first) = self.lines.first_mut() {
            first.ascent += along;
            first.height += along;
        }
    }

    /// Size of the upright rectangle around the block after a turn.
    pub fn turned_size(&self, degrees: f32) -> [f32; 2] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        [
            self.width * cos + self.height * sin,
            self.width * sin + self.height * cos,
        ]
    }

    /// The middle of a turned block next to a point. An end of the text is
    /// at the point, as in `LabelPositionHelper::correctPositionForRotation`.
    pub fn center(&self, [x, y]: [f32; 2], place: Place, degrees: f32) -> [f32; 2] {
        let (width, height) = (self.width / 2.0, self.height / 2.0);
        let (sin, cos) = degrees.to_radians().sin_cos();
        // From the end at the point along the text, if it is turned.
        let along = |sign: f32| [sign * cos * width, sign * sin * width];
        let rising = if degrees < 0.0 { -1.0 } else { 1.0 };
        let ([dx, dy], [shift_x, shift_y]) = match place {
            Place::Center => return [x, y],
            Place::Below if degrees == 0.0 => ([0.0; 2], [0.0, height]),
            Place::Above if degrees == 0.0 => ([0.0; 2], [0.0, -height]),
            Place::Below => (along(rising), [0.0, height * cos]),
            Place::Above => (along(-rising), [0.0, -height * cos]),
            Place::Left => (along(-1.0), [-height * sin.abs(), 0.0]),
            Place::Right => (along(1.0), [height * sin.abs(), 0.0]),
        };
        [x + dx + shift_x, y + dy + shift_y]
    }

    /// The middle of a block whose upright rectangle touches a point.
    pub fn beside(&self, [x, y]: [f32; 2], place: Place, degrees: f32) -> [f32; 2] {
        let [width, height] = self.turned_size(degrees).map(|size| size / 2.0);
        match place {
            Place::Center => [x, y],
            Place::Left => [x - width, y],
            Place::Right => [x + width, y],
            Place::Above => [x, y - height],
            Place::Below => [x, y + height],
        }
    }

    /// The upright rectangle around the block with its middle at a point.
    pub fn bounds(&self, [x, y]: [f32; 2], degrees: f32) -> Area {
        let [width, height] = self.turned_size(degrees);
        Area {
            x: x - width / 2.0,
            y: y - height / 2.0,
            width,
            height,
        }
    }
}

/// Collects what a chart consists of.
pub(super) struct Painter<'p, 'l, 'd> {
    pub flow: &'p mut Flow<'l, 'd>,
    /// Width and height of the chart.
    pub size: [f32; 2],
    pub items: Vec<CanvasItem>,
    /// Whether there are shadows or glows.
    pub has_halos: bool,
}

impl Painter<'_, '_, '_> {
    /// Measures one line of text: width, ascent, height, and width of the blanks
    /// at its end.
    fn measure(&mut self, text: &str, props: &RunProps) -> Result<[f32; 4]> {
        let line = self.flow.text_line(text, props)?;
        Ok([line.width, line.ascent, line.height, line.blank])
    }

    pub fn plain(&mut self, text: &str, props: &RunProps, limit: Option<f32>) -> Result<Block> {
        let span = Span {
            text: text.to_owned(),
            props: props.clone(),
        };
        self.block(&[vec![span]], limit)
    }

    /// A line of text without the end that there is no room for, or nothing if
    /// not even one letter fits.
    pub fn shortened(&mut self, text: &str, props: &RunProps, room: f32) -> Result<Option<Block>> {
        let text = text.replace('\n', " ");
        let block = self.plain(&text, props, None)?;
        if block.width <= room {
            return Ok(Some(block));
        }
        let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).skip(1).collect();
        let (mut low, mut high) = (0, ends.len());
        let mut best = None;
        while low < high {
            let half = (low + high) / 2;
            let start = text.get(..ends[half]).unwrap_or(&text);
            let block = self.plain(&format!("{}...", start.trim_end()), props, None)?;
            if block.width <= room {
                best = Some(block);
                low = half + 1;
            } else {
                high = half;
            }
        }
        Ok(best)
    }

    /// Arranges paragraphs in lines that are no wider than `limit`.
    pub fn block(&mut self, paragraphs: &[Vec<Span>], limit: Option<f32>) -> Result<Block> {
        let limit = limit.map_or(f32::MAX, |limit| limit.max(1.0));
        let mut out = Block::default();
        let mut left = MAX_TEXT;
        for spans in paragraphs {
            let mut line = Line::default();
            for span in spans {
                let text: String = span.text.chars().take(left).collect();
                left -= text.chars().count().min(left);
                for (index, part) in text.split('\n').enumerate() {
                    if index > 0 {
                        self.end_line(&mut out, &mut line, &span.props)?;
                    }
                    self.wrap(&mut out, &mut line, part, &span.props, limit)?;
                }
            }
            let props = spans.last().map(|span| span.props.clone());
            self.end_line(&mut out, &mut line, &props.unwrap_or_default())?;
        }
        out.width = out.lines.iter().map(|line| line.width).fold(0.0, f32::max);
        out.height = out.lines.iter().map(|line| line.height).sum();
        Ok(out)
    }

    fn end_line(&mut self, out: &mut Block, line: &mut Line, props: &RunProps) -> Result<()> {
        let mut line = std::mem::take(line);
        if line.pieces.is_empty() {
            let [_, ascent, height, _] = self.measure("", props)?;
            (line.ascent, line.height) = (ascent, height);
        }
        out.lines.push(line);
        Ok(())
    }

    /// Adds text to a line, and starts new ones where it is full.
    fn wrap(
        &mut self,
        out: &mut Block,
        line: &mut Line,
        text: &str,
        props: &RunProps,
        limit: f32,
    ) -> Result<()> {
        let mut rest = text;
        while !rest.is_empty() {
            // The longest start that fits, up to a place to break.
            let mut chars = rest.char_indices().peekable();
            let mut breaks = Vec::new();
            while let Some((index, c)) = chars.next() {
                // Numbers such as 2000-01 stay together.
                let is_number = chars.peek().is_some_and(|(_, c)| c.is_ascii_digit());
                if c.is_whitespace() || (c == '-' && !is_number) {
                    breaks.push(index + c.len_utf8());
                }
            }
            if breaks.last() != Some(&rest.len()) {
                breaks.push(rest.len());
            }
            let ends: Vec<usize> = rest.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
            let room = limit - line.width - line.blank;
            // A long word is not measured whole for each of its lines.
            let is_beyond =
                breaks[0] > LONG_WORD && self.fitting(rest, props, room, &ends)? < Some(breaks[0]);
            let fitting = match is_beyond {
                true => None,
                false => self.fitting(rest, props, room, &breaks)?,
            };
            let end = match fitting {
                Some(end) if end == rest.len() => {
                    let size = self.measure(rest, props)?;
                    line.push(rest, props, size);
                    return Ok(());
                }
                Some(end) => end,
                None if !line.pieces.is_empty() => {
                    self.end_line(out, line, props)?;
                    continue;
                }
                None => {
                    out.broken = true;
                    let first = ends.first().copied().unwrap_or(rest.len());
                    self.fitting(rest, props, limit, &ends)?.unwrap_or(first)
                }
            };
            let (start, after) = rest.split_at(end);
            let start = start.trim_end();
            let size = self.measure(start, props)?;
            line.push(start, props, size);
            self.end_line(out, line, props)?;
            rest = after.trim_start();
        }
        Ok(())
    }

    /// The last of some positions in a text up to which it fits.
    fn fitting(
        &mut self,
        text: &str,
        props: &RunProps,
        limit: f32,
        ends: &[usize],
    ) -> Result<Option<usize>> {
        let (mut low, mut high) = (0, ends.len());
        // Long texts are not measured far beyond the end of the line.
        let mut step = 1;
        while low < high {
            let middle = ((low + high) / 2).min(low + step);
            step *= 2;
            let start = text.get(..ends[middle]).unwrap_or(text);
            if self.measure(start.trim_end(), props)?[0] <= limit {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low.checked_sub(1).map(|index| ends[index]))
    }

    /// Draws a block of text with its middle at a point.
    pub fn text(&mut self, block: &Block, [x, y]: [f32; 2], degrees: f32) {
        let mut items = Vec::new();
        let mut top = -block.height / 2.0;
        for line in &block.lines {
            let start = match block.flush {
                true => -block.width / 2.0,
                false => -line.width / 2.0,
            };
            for piece in &line.pieces {
                if piece.text.trim().is_empty() {
                    continue;
                }
                items.push(CanvasItem::Label(Label {
                    text: piece.text.clone(),
                    position: [start + piece.x, top + line.ascent],
                    size: piece.props.size.map_or(200.0, |size| size.0 as f32),
                    props: piece.props.clone(),
                    width: Some(piece.width),
                    ..Default::default()
                }));
            }
            top += line.height;
        }
        if items.is_empty() {
            return;
        }
        if degrees == 0.0 {
            for item in &mut items {
                if let CanvasItem::Label(label) = item {
                    label.position[0] += x;
                    label.position[1] += y;
                }
            }
        } else {
            let (sin, cos) = degrees.to_radians().sin_cos();
            items = vec![CanvasItem::Group {
                transform: [cos, sin, -sin, cos, x, y],
                clip: None,
                items,
            }];
        }
        self.with_halos(&block.halos, |painter| painter.items.append(&mut items));
    }

    /// Draws a block of text on a background that turns with it.
    pub fn framed_text(&mut self, block: &Block, center: [f32; 2], degrees: f32, frame: &Frame) {
        // Shadows do not turn with it.
        self.with_halos(&frame.halos, |painter| {
            let path = rectangle(block.bounds([0.0; 2], 0.0));
            let items = painter.apart(|p| p.path(path, frame.fill.clone(), frame.stroke));
            if !items.is_empty() {
                let (sin, cos) = degrees.to_radians().sin_cos();
                painter.items.push(CanvasItem::Group {
                    transform: [cos, sin, -sin, cos, center[0], center[1]],
                    clip: None,
                    items,
                });
            }
        });
        self.text(block, center, degrees);
    }

    /// What `draw` draws, instead of adding it to the chart.
    fn apart(&mut self, draw: impl FnOnce(&mut Self)) -> Vec<CanvasItem> {
        let outside = std::mem::take(&mut self.items);
        draw(self);
        std::mem::replace(&mut self.items, outside)
    }

    /// Runs `draw`, and puts halos behind all that it draws.
    pub fn with_halos(&mut self, halos: &[Halo], draw: impl FnOnce(&mut Self)) {
        if halos.is_empty() {
            return draw(self);
        }
        let items = self.apart(draw);
        if !items.is_empty() {
            self.has_halos = true;
            self.items.push(CanvasItem::Halos {
                halos: halos.to_vec(),
                items: items.clone(),
            });
            self.items.extend(items);
        }
    }

    /// Moves the halos of all items from `start` on behind these items, and
    /// cuts them off at the edges of an area. In Excel, the shadow of a bar
    /// falls neither on other bars nor beyond the axes.
    pub fn lower_halos(&mut self, start: usize, area: Option<Area>) {
        if !self.has_halos {
            return;
        }
        let (halos, items) = divided(self.items.split_off(start));
        match area {
            Some(area) => self.clipped(area, true, |painter| painter.items.extend(halos)),
            None => self.items.extend(halos),
        }
        self.items.extend(items);
    }

    pub fn path(&mut self, path: Vec<PathCommand>, fill: Option<Fill>, stroke: Option<Stroke>) {
        if fill.is_some() || stroke.is_some() {
            self.items.push(CanvasItem::Path { path, fill, stroke });
        }
    }

    /// Draws an outline with all its formatting.
    pub fn shape(&mut self, path: Vec<PathCommand>, frame: &Frame) {
        self.with_halos(&frame.halos, |painter| {
            painter.path(path, frame.fill.clone(), frame.stroke);
        });
    }

    pub fn frame(&mut self, area: Area, frame: &Frame) {
        self.shape(rectangle(area), frame);
    }

    pub fn line(&mut self, from: [f32; 2], to: [f32; 2], stroke: Option<Stroke>) {
        let path = vec![PathCommand::Move(from), PathCommand::Line(to)];
        self.path(path, None, stroke);
    }

    /// Runs `draw`, and cuts what it draws off at the edges of an area if
    /// something lies beyond them. Otherwise lines at the edges keep their
    /// width.
    pub fn clipped(&mut self, area: Area, is_beyond: bool, draw: impl FnOnce(&mut Self)) {
        if !is_beyond {
            return draw(self);
        }
        let items = self.apart(draw);
        if !items.is_empty() {
            self.items.push(CanvasItem::Group {
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                clip: Some(rectangle(area)),
                items,
            });
        }
    }
}

impl Line {
    fn push(&mut self, text: &str, props: &RunProps, [width, ascent, height, blank]: [f32; 4]) {
        let descent = (self.height - self.ascent).max(height - ascent);
        self.ascent = self.ascent.max(ascent);
        self.height = self.ascent + descent;
        if width == 0.0 {
            self.blank += blank;
            return;
        }
        let x = self.width + self.blank;
        self.pieces.push(Piece {
            x,
            text: text.to_owned(),
            props: props.clone(),
            width,
        });
        self.width = x + width;
        self.blank = blank;
    }
}

/// Halos, and everything else.
fn divided(items: Vec<CanvasItem>) -> (Vec<CanvasItem>, Vec<CanvasItem>) {
    let (mut halos, mut rest) = (Vec::new(), Vec::new());
    for item in items {
        match item {
            CanvasItem::Halos { .. } => halos.push(item),
            CanvasItem::Group {
                transform,
                clip,
                items,
            } => {
                let (inner, items) = divided(items);
                if !inner.is_empty() {
                    halos.push(CanvasItem::Group {
                        transform,
                        clip: clip.clone(),
                        items: inner,
                    });
                }
                rest.push(CanvasItem::Group {
                    transform,
                    clip,
                    items,
                });
            }
            item => rest.push(item),
        }
    }
    (halos, rest)
}

pub(super) fn rectangle(area: Area) -> Vec<PathCommand> {
    let (right, bottom) = (area.x + area.width, area.y + area.height);
    vec![
        PathCommand::Move([area.x, area.y]),
        PathCommand::Line([right, area.y]),
        PathCommand::Line([right, bottom]),
        PathCommand::Line([area.x, bottom]),
        PathCommand::Close,
    ]
}
