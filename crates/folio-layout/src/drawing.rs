//! Lays out pictures, shapes, text boxes and frames.

use folio_core::drawing::{
    Drawing, DrawingContent, Fill, HorizontalAnchor, Offset, Placement, Shape, VerticalAnchor, Wrap,
};
use folio_core::word::{Block, CellAlign, Color, Frame, PageGeometry, RowHeight, RunProps};
use folio_core::{DiagnosticKind, Result};

use crate::display::{Area, Group, Item, Outline};
use crate::flow::{Column, Flow, Placed};
use crate::lines::Obstacle;

/// Something drawn as a unit. Item positions count from its top left corner.
#[derive(Clone, Debug, Default)]
pub(crate) struct Object {
    pub width: i32,
    pub height: i32,
    pub items: Vec<Item>,
}

/// Vertical position of a floating object.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Top {
    /// Distance from the top of the strip that holds the anchor.
    Strip(i32),
    /// Position on the canvas.
    Canvas(i32),
}

/// A floating object next to a strip.
#[derive(Clone, Debug)]
pub(crate) struct Float {
    pub object: Object,
    /// Distance from the left edge of the column.
    pub left: i32,
    pub top: Top,
    placement: Placement,
}

impl Float {
    /// Items at their place, for a strip at `y` in a column at `x`.
    pub fn items(self, x: i32, y: i32) -> Vec<Item> {
        let y = self.y(y);
        let mut items = self.object.items;
        for item in &mut items {
            item.translate((x + self.left) as f32, y as f32);
        }
        items
    }

    fn y(&self, strip: i32) -> i32 {
        match self.top {
            Top::Strip(offset) => strip + offset,
            Top::Canvas(y) => y,
        }
    }

    pub fn is_behind(&self) -> bool {
        self.placement.behind_text
    }

    pub fn order(&self) -> i64 {
        self.placement.order
    }

    /// The area that text must avoid.
    pub fn obstacle(&self, x: i32, y: i32) -> Option<Obstacle> {
        let [left, top, right, bottom] = self.placement.distance.map(|d| d.0);
        let y = self.y(y);
        let area = Obstacle {
            left: (x + self.left - left) as f32,
            top: (y - top) as f32,
            right: (x + self.left + self.object.width + right) as f32,
            bottom: (y + self.object.height + bottom) as f32,
        };
        match self.placement.wrap {
            Wrap::None => None,
            Wrap::Square => Some(area),
            Wrap::TopAndBottom => Some(Obstacle {
                left: f32::MIN,
                right: f32::MAX,
                ..area
            }),
        }
    }
}

/// Where the next strip of a column goes. All positions are on a canvas: the
/// page for body text, and the area itself for cells, headers and so on.
#[derive(Clone, Default)]
pub(crate) struct Site {
    /// Left edge of the column.
    pub x: i32,
    /// End of the content above.
    pub y: i32,
    /// Height of the lines that end the box or table above.
    pub closing: i32,
    /// Set when there is nothing above: whether the document itself starts
    /// the page here.
    pub top: Option<bool>,
    /// End of the page body.
    pub bottom: Option<i32>,
    pub obstacles: Vec<Obstacle>,
    /// The page, and the position of the canvas on it.
    pub page: Option<(PageGeometry, [i32; 2])>,
}

impl Site {
    /// Left edge and width of what a horizontal position refers to, relative
    /// to the column.
    fn horizontal(&self, anchor: HorizontalAnchor, column: i32) -> (i32, i32) {
        let Some((page, origin)) = &self.page else {
            return (0, column);
        };
        let left = page.left.0 + page.gutter.0;
        let (from, to) = match anchor {
            HorizontalAnchor::Column => return (0, column),
            HorizontalAnchor::Page => (0, page.width.0),
            HorizontalAnchor::Margin => (left, page.width.0 - page.right.0),
            HorizontalAnchor::LeftMargin => (0, left),
            HorizontalAnchor::RightMargin => (page.width.0 - page.right.0, page.width.0),
        };
        (from - origin[0] - self.x, to - from)
    }

    /// Top and height of what a vertical position refers to, on the canvas.
    fn vertical(&self, anchor: VerticalAnchor) -> Option<(i32, i32)> {
        let (page, origin) = self.page.as_ref()?;
        let (top, bottom) = (page.top.0.abs(), page.height.0 - page.bottom.0.abs());
        let (from, to) = match anchor {
            VerticalAnchor::Paragraph => return None,
            VerticalAnchor::Page => (0, page.height.0),
            VerticalAnchor::Margin => (top, bottom),
            VerticalAnchor::TopMargin => (0, top),
            VerticalAnchor::BottomMargin => (bottom, page.height.0),
        };
        Some((from - origin[1], to - from))
    }

    /// Positions an object whose anchor is a strip at `y`.
    pub fn place(&self, object: Object, placement: &Placement, column: i32, y: i32) -> Float {
        let align = |(from, size): (i32, i32), own: i32, offset| match offset {
            Offset::Fixed(distance) => from.saturating_add(distance.0),
            Offset::Start => from,
            Offset::Center => from + (size - own) / 2,
            Offset::End => from + size - own,
            Offset::Fraction(part) => from + (size as f32 * part) as i32,
        };
        let base = self.horizontal(placement.horizontal.0, column);
        let left = align(base, object.width, placement.horizontal.1);
        let top = match self.vertical(placement.vertical.0) {
            Some(base) => Top::Canvas(align(base, object.height, placement.vertical.1)),
            None => {
                let mut offset = match placement.vertical.1 {
                    Offset::Fixed(distance) => distance.0,
                    _ => 0,
                };
                // Word keeps objects on the page.
                if let Some((page, origin)) = &self.page {
                    let end = y.saturating_add(offset).saturating_add(object.height);
                    let over = end - (page.height.0 - origin[1]);
                    offset -= over.clamp(0, (y + offset + origin[1]).max(0));
                }
                Top::Strip(offset)
            }
        };
        Float {
            object,
            left,
            top,
            placement: *placement,
        }
    }
}

impl Flow<'_, '_> {
    /// Draws an object, whether it floats or not.
    pub(crate) fn draw(&mut self, drawing: &Drawing, column: &Column) -> Result<Object> {
        let (site, placement) = (&column.site, drawing.placement.as_ref());
        let part = |size: i32, part: f32| (size as f32 * part) as i32;
        let width = placement
            .and_then(|p| p.relative_width)
            .filter(|_| site.page.is_some())
            .map(|(anchor, size)| part(site.horizontal(anchor, column.width).1, size));
        let fits_text = matches!(&drawing.content, DrawingContent::Shape(shape)
            if shape.text.as_ref().is_some_and(|text| text.fit_height));
        let height = placement
            .and_then(|p| p.relative_height)
            .filter(|_| !fits_text)
            .and_then(|(anchor, size)| Some(part(site.vertical(anchor)?.1, size)));
        let mut object = Object {
            width: width.unwrap_or(drawing.width.0).max(0),
            height: height.unwrap_or(drawing.height.0).max(0),
            items: Vec::new(),
        };
        match &drawing.content {
            DrawingContent::Picture(picture) => {
                let area = object.area();
                object.items.push(Item::Image(area, picture.clone()));
            }
            DrawingContent::Shape(shape) => self.shape(shape, &mut object, column)?,
            DrawingContent::Group(items) => {
                for item in items {
                    let mut inner = self.draw(&item.drawing, column)?;
                    for drawn in &mut inner.items {
                        drawn.translate(item.x.0 as f32, item.y.0 as f32);
                    }
                    object.items.append(&mut inner.items);
                }
            }
            DrawingContent::Canvas(canvas) => {
                let items = self.canvas(canvas, object.area())?;
                object.items.extend(items);
            }
            DrawingContent::Chart(chart) => {
                let area = object.area();
                let canvas = self.chart(chart, area.width, area.height)?;
                let items = self.canvas(&canvas, area)?;
                object.items.extend(items);
            }
        }
        if drawing.rotation != 0.0 {
            let center = [object.width as f32 / 2.0, object.height as f32 / 2.0];
            let items = std::mem::take(&mut object.items);
            let turned = Group::turned(items, drawing.rotation, center);
            object.items.push(Item::Group(turned));
        }
        Ok(object)
    }

    fn shape(&mut self, shape: &Shape, object: &mut Object, column: &Column) -> Result<()> {
        // A horizontal rule is as wide as the column.
        if object.width == 0 && shape.stroke.is_none() {
            object.width = column.width;
        }
        let mut text = Vec::new();
        if let Some(source) = &shape.text {
            let [left, top, right, bottom] = source.insets.map(|inset| inset.0);
            let mut inner = Column::new(object.width - left - right, column.fields);
            inner.run = RunProps {
                color: source.color.map(Color::Rgb),
                ..Default::default()
            };
            inner.background = shape.fill.as_ref().and_then(Fill::color);
            let (lines, height) = self.stack(&source.blocks, &mut inner)?;
            if source.fit_height {
                object.height = object.height.max(height + top + bottom);
            }
            // The space below the last paragraph does not count.
            let below = inner.previous.as_ref().map_or(0, |p| p.space_below());
            let free = (object.height - top - bottom - (height - below)).max(0);
            let offset = match source.align {
                CellAlign::Top => 0,
                CellAlign::Center => free / 2,
                CellAlign::Bottom => free,
            };
            text = flatten(lines, left, top + offset);
        }
        if !shape.path.is_empty() && (shape.fill.is_some() || shape.stroke.is_some()) {
            let outline = Outline {
                path: shape.path.as_slice().into(),
                fill: shape.fill.clone(),
                stroke: shape.stroke,
            };
            object.items.push(Item::Path(object.area(), outline));
        }
        object.items.append(&mut text);
        Ok(())
    }

    /// Lays out a frame. It waits in the column for the paragraph it is
    /// anchored to. Returns false for a table that does not fit on the page
    /// and must go into the text flow, where it can be divided.
    pub(crate) fn frame(&mut self, frame: &Frame, column: &mut Column) -> Result<bool> {
        let counters = self.counters.clone();
        let width = frame.width.map_or(column.width, |w| w.0);
        let mut inner = Column::new(width, column.fields);
        inner.floating = true;
        let (mut lines, mut height) = self.stack(&frame.blocks, &mut inner)?;
        let is_table = matches!(frame.blocks[..], [Block::Table(_)]);
        if frame.width.is_none() && !is_table && inner.extent < width {
            // Repeat with the width of the text, for its alignment.
            self.counters = counters.clone();
            let extent = inner.extent;
            inner = Column::new(extent + 1, column.fields);
            (lines, height) = self.stack(&frame.blocks, &mut inner)?;
        }
        if is_table
            && let Some(bottom) = column.site.bottom
            && column.site.y + height > bottom
        {
            self.counters = counters;
            self.diagnostics.report(
                DiagnosticKind::Approximated,
                "layout.floating-table",
                "a floating table that does not fit on its page is placed in the text flow",
            );
            return Ok(false);
        }
        let object = Object {
            width: match frame.width {
                Some(width) => width.0,
                None => inner.extent,
            },
            height: match frame.height {
                Some(RowHeight::Exact(exact)) => exact.0,
                Some(RowHeight::AtLeast(least)) => height.max(least.0),
                None => height,
            },
            items: flatten(lines, 0, 0),
        };
        column.frames.push((object, frame.placement));
        Ok(true)
    }
}

impl Object {
    fn area(&self) -> Area {
        Area {
            x: 0.0,
            y: 0.0,
            width: self.width as f32,
            height: self.height as f32,
        }
    }
}

/// Items of stacked lines, moved by the given distance.
fn flatten(lines: Vec<Placed>, x: i32, y: i32) -> Vec<Item> {
    let mut out = Vec::new();
    for line in lines {
        out.extend(line.items.into_iter().map(|mut item| {
            item.translate(x as f32, (y + line.y) as f32);
            item
        }));
    }
    out
}
