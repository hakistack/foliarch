//! Lays out pictures, shapes, text boxes and frames.

use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::drawing::{
    Drawing, DrawingContent, Fill, GroupItem, HorizontalAnchor, Offset, PathCommand, Placement,
    Shape, Stage, StageLayer, Stroke, TextBox, TextFit, VerticalAnchor, Wrap,
};
use foliarch_core::geometry::turned_inside;
use foliarch_core::word::{
    Alignment, Block, Border, Borders, CellAlign, Change, Color, Frame, Inline, PageGeometry,
    ParagraphProps, RowHeight, RunProps, TextDirection,
};

use foliarch_core::{DiagnosticKind, Result, Twips};

use crate::borders::box_items;
use crate::changes::author_color;
use crate::columns::split_lines;
use crate::display::{Area, Group, Item, Outline, Tagged};
use crate::flow::{Column, Flow, Mark, Placed, paragraph_props, visible};
use crate::halo::add_halos;
use crate::line_ends::with_ends;
use crate::lines::{Contour, MIN_BESIDE, MIN_BESIDE_TABLE, Obstacle, Turn};
use crate::structure::ContentId;
use crate::table::BoxFace;

/// Longest line of a [`Stage`]: 1000 inches.
const MAX_STAGE: f32 = 1_440_000.0;
/// Outline of an area.
pub(crate) const RECTANGLE: [PathCommand; 5] = [
    PathCommand::Move([0.0, 0.0]),
    PathCommand::Line([1.0, 0.0]),
    PathCommand::Line([1.0, 1.0]),
    PathCommand::Line([0.0, 1.0]),
    PathCommand::Close,
];

/// Something drawn as a unit. Item positions count from its top left corner.
#[derive(Clone, Debug, Default)]
pub(crate) struct Object {
    pub width: i32,
    pub height: i32,
    /// Space outside of the box that text must avoid too: left, top, right,
    /// bottom.
    pub around: [i32; 4],
    /// Height above the baseline of the line that it is in.
    pub raise: i32,
    /// Outline that text follows instead of the box.
    pub outline: Option<Rc<[[f32; 2]]>>,
    pub is_table: bool,
    pub items: Vec<Item>,
    /// Rows of a table inside a cell, which are not among the items.
    pub rows: Vec<Placed>,
    /// Bookmarks and headings in its content.
    pub marks: Vec<Mark>,
    /// Footnotes that its content refers to.
    pub notes: Vec<usize>,
}

impl Object {
    /// Takes over what others need to know of lines that are only drawn.
    fn refer(&mut self, lines: &mut [Placed]) {
        for line in lines {
            self.marks.append(&mut line.take_marks());
            self.notes.append(&mut line.notes);
        }
    }

    /// Turns the object against vertical lines, so that it stands upright.
    fn stand_up(&mut self) {
        (self.width, self.height) = (self.height, self.width);
        let [left, top, right, bottom] = self.around;
        self.around = [top, right, bottom, left];
        self.outline = None;
        let area = [0.0, 0.0, self.width as f32, self.height as f32];
        let items = std::mem::take(&mut self.items);
        self.items = vec![turned(items, TextDirection::Up, area)];
    }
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
    /// Whether the end of the page kept it from its place below the anchor.
    is_raised: bool,
    placement: Placement,
}

impl Float {
    /// An object at a position in the column and on the canvas.
    pub fn fixed(object: Object, left: i32, y: i32, placement: &Placement) -> Self {
        Self {
            object,
            left,
            top: Top::Canvas(y),
            is_raised: false,
            placement: *placement,
        }
    }

    /// Items at their place, for a strip at `y` in a column at `x`.
    pub fn items(self, x: i32, y: i32) -> Vec<Item> {
        let y = self.y(y);
        let mut items = self.object.items;
        for item in &mut items {
            item.translate((x + self.left) as f32, y as f32);
        }
        items
    }

    /// Keeps the object in its place when the strip moves down.
    pub fn stay(&mut self, down: i32) {
        if let Top::Strip(offset) = &mut self.top {
            *offset -= down;
        }
    }

    pub fn y(&self, strip: i32) -> i32 {
        match self.top {
            Top::Strip(offset) => strip + offset,
            Top::Canvas(y) => y,
        }
    }

    /// Whether its place on the page does not depend on that of its anchor.
    pub fn is_fixed(&self) -> bool {
        self.is_raised || matches!(self.top, Top::Canvas(_))
    }

    pub fn is_behind(&self) -> bool {
        self.placement.behind_text
    }

    /// Whether the text of the body is drawn over the object. The background of
    /// text that goes around it would hide it, so Word 2013 ignores the
    /// setting there, and LibreOffice does so for outlines in all versions
    /// (`GraphicImport`).
    pub fn is_behind_body(&self, compatibility_mode: u32) -> bool {
        let goes_around = self.placement.wrap != Wrap::None;
        let ignored = goes_around && (compatibility_mode > 14 || self.object.outline.is_some());
        self.is_behind() && !ignored
    }

    pub fn order(&self) -> i64 {
        self.placement.order
    }

    /// The area that text must avoid.
    pub fn obstacle(&self, x: i32, y: i32) -> Option<Obstacle> {
        let mut distance = self.placement.distance.map(|d| d.0);
        for (distance, around) in distance.iter_mut().zip(self.object.around) {
            *distance += around;
        }
        let [left, top, right, bottom] = distance;
        let y = self.y(y);
        let side = match self.placement.wrap {
            Wrap::None => return None,
            Wrap::Square(side) => Some(side),
            Wrap::TopAndBottom => None,
        };
        let (from_x, from_y) = ((x + self.left) as f32, y as f32);
        let own = [
            from_x,
            from_y,
            from_x + self.object.width as f32,
            from_y + self.object.height as f32,
        ];
        if side.is_some()
            && let Some(outline) = &self.object.outline
        {
            // The space for effects belongs to the box, not to the outline.
            let [left, top, right, bottom] = self.placement.distance.map(|d| d.0 as f32);
            let contour = Contour {
                points: outline.clone(),
                origin: [from_x, from_y],
                margins: [left, right],
            };
            let side_of = |axis: usize| {
                let values = outline.iter().map(|p| p[axis]);
                let low = values.clone().fold(f32::MAX, f32::min);
                (low, values.fold(f32::MIN, f32::max))
            };
            let ((low_x, high_x), (low_y, high_y)) = (side_of(0), side_of(1));
            return Some(Obstacle {
                left: from_x + low_x - left,
                top: from_y + low_y - top,
                right: from_x + high_x + right,
                bottom: from_y + high_y + bottom,
                side,
                least: MIN_BESIDE,
                contour: Some(contour),
                own,
                is_table: false,
            });
        }
        Some(Obstacle {
            left: from_x - left as f32,
            top: from_y - top as f32,
            right: from_x + (self.object.width + right) as f32,
            bottom: from_y + (self.object.height + bottom) as f32,
            side,
            least: match self.object.is_table {
                true => MIN_BESIDE_TABLE,
                false => MIN_BESIDE,
            },
            contour: None,
            own,
            is_table: self.object.is_table,
        })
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
    pub obstacles: Vec<Obstacle>,
    /// Where a paragraph that is laid out again goes on in other columns.
    pub turns: Vec<Turn>,
    /// The page, and the position of the canvas on it.
    pub page: Option<(PageGeometry, [i32; 2])>,
    /// Whether the canvas is the page turned for vertical lines.
    pub turned: bool,
    /// Margins of the cell that the canvas is in: left, top, right. Tables in
    /// it are placed as if it were the page.
    pub cell: Option<[i32; 3]>,
}

/// A page as vertical lines see it, whose first one is at the right.
pub(crate) fn turned_page(page: &PageGeometry) -> PageGeometry {
    PageGeometry {
        width: page.height,
        height: page.width,
        top: page.right,
        right: page.bottom,
        bottom: page.left + page.gutter,
        left: page.top,
        header: Twips::ZERO,
        footer: Twips::ZERO,
        gutter: Twips::ZERO,
    }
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

    /// Where the paper ends, on the canvas.
    pub fn paper_end(&self) -> Option<i32> {
        let (page, origin) = self.page.as_ref()?;
        Some(page.height.0 - origin[1])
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

    /// Positions an object on a page with vertical lines, where the file still
    /// counts from the top left corner of the page.
    fn place_turned(&self, object: Object, placement: &Placement, page: &PageGeometry) -> Float {
        // Turning the page three more times gives the original.
        let original = turned_page(&turned_page(&turned_page(page)));
        let site = Self {
            page: Some((original, [0, 0])),
            ..Default::default()
        };
        let mut upright = *placement;
        // Lines and paragraphs have no such position.
        if upright.horizontal.0 == HorizontalAnchor::Column {
            upright.horizontal.0 = HorizontalAnchor::Margin;
        }
        if upright.vertical.0 == VerticalAnchor::Paragraph {
            upright.vertical.0 = VerticalAnchor::Margin;
        }
        let seen = Object {
            width: object.height,
            height: object.width,
            ..Default::default()
        };
        let place = site.place(seen, &upright, 0, 0);
        let [left, top, right, bottom] = placement.distance;
        Float {
            left: place.y(0) - self.x,
            top: Top::Canvas(page.height.0 - place.left - object.height),
            is_raised: false,
            placement: Placement {
                distance: [top, right, bottom, left],
                ..*placement
            },
            object,
        }
    }

    /// Positions an object whose anchor is a strip at `y`.
    pub fn place(&self, object: Object, placement: &Placement, column: i32, y: i32) -> Float {
        if let Some((page, _)) = self
            .page
            .as_ref()
            .filter(|_| self.turned && !object.is_table)
        {
            return self.place_turned(object, placement, page);
        }
        // The space around a table also counts where it is aligned
        // (`SwAnchoredObjectPosition::CalcRelPosX`).
        let gaps = match object.is_table {
            true => placement.distance.map(|d| d.0),
            false => [0; 4],
        };
        let align =
            |(from, size): (i32, i32), own: i32, [before, after]: [i32; 2], offset| match offset {
                Offset::Fixed(distance) => from.saturating_add(distance.0),
                Offset::Start => from + before,
                Offset::Center => from + (size - own) / 2,
                Offset::End => from + size - own - after,
                Offset::Fraction(part) => from + (size as f32 * part) as i32,
            };
        let mut base = self.horizontal(placement.horizontal.0, column);
        if let Some([left, _, right]) = self.cell.filter(|_| object.is_table)
            && placement.horizontal.0 == HorizontalAnchor::Page
        {
            base = (-left, left + column + right);
        }
        let sides = [gaps[0], gaps[2]];
        let left = align(base, object.width, sides, placement.horizontal.1);
        let mut is_raised = false;
        let top = match self.vertical(placement.vertical.0) {
            Some(base) => {
                let sides = [gaps[1], gaps[3]];
                let y = align(base, object.height, sides, placement.vertical.1);
                Top::Canvas(y)
            }
            None => {
                let mut offset = match placement.vertical.1 {
                    Offset::Fixed(distance) => distance.0,
                    _ => 0,
                };
                // Word keeps objects on the page.
                if let Some((page, origin)) = &self.page {
                    let end = y.saturating_add(offset).saturating_add(object.height);
                    let over = end - (page.height.0 - origin[1]);
                    let raised = over.clamp(0, (y + offset + origin[1]).max(0));
                    offset -= raised;
                    is_raised = raised > 0;
                }
                Top::Strip(offset)
            }
        };
        let mut float = Float {
            object,
            left,
            top,
            is_raised,
            placement: *placement,
        };
        if float.object.is_table {
            self.avoid_tables(&mut float, column, y);
        }
        float
    }

    /// Keeps a floating table in its cell and off the others
    /// (`SwToContentAnchoredObjectPosition::CalcOverlap`).
    pub fn avoid_tables(&self, float: &mut Float, column: i32, y: i32) {
        if let Some([left, top, right]) = self.cell {
            let most = (column + right - float.object.width).max(-left);
            float.left = float.left.clamp(-left, most);
            if let Top::Strip(at) = &mut float.top {
                *at = (*at).max(-top - y);
            }
        }
        for area in self.obstacles.iter().filter(|area| area.is_table) {
            let [left, top, right, bottom] = area.own;
            let (x, own) = ((self.x + float.left) as f32, float.y(y) as f32);
            let (width, height) = (float.object.width as f32, float.object.height as f32);
            if x < right && x + width > left && own < bottom && own + height > top {
                let shift = (bottom - own).ceil() as i32;
                match &mut float.top {
                    Top::Strip(at) | Top::Canvas(at) => *at += shift,
                }
            }
        }
    }
}

impl Flow<'_, '_> {
    /// Draws an object, crossed out if a tracked change deletes it.
    pub(crate) fn draw_changed(
        &mut self,
        drawing: &Drawing,
        changes: &[Change],
        column: &Column,
    ) -> Result<Object> {
        let mut object = self.draw(drawing, column)?;
        if let Some(change) = changes.iter().rfind(|change| change.kind.removes()) {
            let area = Area {
                x: 0.0,
                y: 0.0,
                width: object.width as f32,
                height: object.height as f32,
            };
            let path = [
                PathCommand::Move([0.0, 0.0]),
                PathCommand::Line([1.0, 1.0]),
                PathCommand::Move([0.0, 1.0]),
                PathCommand::Line([1.0, 0.0]),
            ];
            let outline = Outline {
                path: path.as_slice().into(),
                fill: None,
                stroke: Some(Stroke::solid(author_color(change.author), 10.0)),
            };
            object.items.push(Item::Path(area, Box::new(outline)));
        }
        Ok(object)
    }

    /// Draws an object. One in a line of text gets the space around it as part
    /// of its box.
    pub(crate) fn draw(&mut self, drawing: &Drawing, column: &Column) -> Result<Object> {
        let mut object = self.draw_box(drawing, column)?;
        object.around = drawing.overflow.map(|side| side.0);
        // Word reserves the space of an object that lies on its side.
        if (45.0..135.0).contains(&drawing.rotation.rem_euclid(180.0)) {
            let more = (object.height - object.width) / 2;
            for (side, more) in object.around.iter_mut().zip([more, -more, more, -more]) {
                *side += more;
            }
        }
        object.outline = drawing.wrap_outline.as_ref().map(|outline| {
            let (width, height) = (object.width as f32, object.height as f32);
            let (sin, cos) = drawing.rotation.to_radians().sin_cos();
            let points = outline.iter().map(|[x, y]| {
                let (x, y) = ((x - 0.5) * width, (y - 0.5) * height);
                [
                    width / 2.0 + cos * x - sin * y,
                    height / 2.0 + sin * x + cos * y,
                ]
            });
            points.collect()
        });
        if column.upright {
            object.stand_up();
        }
        if drawing.placement.is_none() {
            let [left, top, right, bottom] = std::mem::take(&mut object.around);
            for item in &mut object.items {
                item.translate(left as f32, top as f32);
            }
            object.width = (object.width + left + right).max(0);
            object.height = (object.height + top + bottom).max(0);
        }
        Ok(object)
    }

    /// Draws an object into its own box.
    pub(crate) fn draw_box(&mut self, drawing: &Drawing, column: &Column) -> Result<Object> {
        let (site, placement) = (&column.site, drawing.placement.as_ref());
        let part = |size: i32, part: f32| (size as f32 * part) as i32;
        let width = placement
            .and_then(|p| p.relative_width)
            .filter(|_| site.page.is_some())
            .map(|(anchor, size)| part(site.horizontal(anchor, column.width).1, size));
        let fits_text = matches!(&drawing.content, DrawingContent::Shape(shape)
            if shape.text.as_ref().is_some_and(|text| text.fit == TextFit::Grow));
        let height = placement
            .and_then(|p| p.relative_height)
            .filter(|_| !fits_text)
            .and_then(|(anchor, size)| Some(part(site.vertical(anchor)?.1, size)));
        let mut object = Object {
            width: width.unwrap_or(drawing.width.0).max(0),
            height: height.unwrap_or(drawing.height.0).max(0),
            ..Default::default()
        };
        let mut upright = None;
        match &drawing.content {
            DrawingContent::Picture(picture) => {
                let area = object.area();
                object.items.push(Item::Image(area, picture.clone()));
            }
            DrawingContent::Shape(shape) if drawing.rotation != 0.0 => {
                let is_upright = |text: &&TextBox| text.stays_upright;
                match shape.text.as_ref().filter(is_upright) {
                    Some(text) => {
                        let plain = Shape {
                            text: None,
                            ..shape.clone()
                        };
                        self.shape(&plain, &mut object, column)?;
                        upright = Some(self.upright_text(text, &object, drawing, column)?);
                    }
                    None => self.shape(shape, &mut object, column)?,
                }
            }
            DrawingContent::Shape(shape) => self.shape(shape, &mut object, column)?,
            DrawingContent::Group(items) => self.draw_all(items, &mut object, column)?,
            DrawingContent::Canvas(canvas) => {
                let items = self.canvas(canvas, object.area())?;
                object.items.extend(items);
            }
            DrawingContent::PdfPage(file, index) => {
                let page = Item::PdfPage(object.area(), file.clone(), *index);
                object.items.push(page);
            }
            DrawingContent::Insert(index) => {
                let insert = self.inserts.get(*index);
                let group = insert.map(|own| own.draw(object.area(), drawing.tag != 0));
                object.items.extend(group);
            }
            DrawingContent::Stage(stage) => self.stage(stage, &mut object, column)?,
            DrawingContent::Table(table) => self.drawing_table(table, &mut object, column)?,
            DrawingContent::Diagram(diagram) => {
                let (width, height) = (Twips(object.width), Twips(object.height));
                let items = self.diagram(diagram, width, height, column.fields)?;
                self.draw_all(&items, &mut object, column)?;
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
        object.items.extend(upright.into_iter().flatten());
        // They do not turn with the object, as in LibreOffice.
        if let DrawingContent::Shape(shape) = &drawing.content
            && !shape.halos.is_empty()
        {
            let warp = shape.text.as_ref().and_then(|text| text.warp.as_ref());
            let is_hollow = shape.outlines.iter().all(|outline| outline.fill.is_none())
                && warp.is_none_or(|warp| warp.fill == Some(None));
            let area = Some(object.area());
            let (halos, budget) = (&shape.halos, &mut self.halo_pixels);
            add_halos(
                &mut object.items,
                area,
                halos,
                is_hollow,
                &self.fonts,
                budget,
            );
        }
        // What is in an insert has names of its own.
        if drawing.tag != 0 && !matches!(drawing.content, DrawingContent::Insert(_)) {
            let own = Tagged {
                id: ContentId(drawing.tag),
                at: 0,
                description: None,
                text: None,
                items: std::mem::take(&mut object.items),
            };
            object.items.push(Item::Tagged(Box::new(own)));
        }
        Ok(object)
    }

    /// Draws the objects of a group.
    fn draw_all(
        &mut self,
        items: &[GroupItem],
        object: &mut Object,
        column: &Column,
    ) -> Result<()> {
        for item in items {
            let mut inner = self.draw_box(&item.drawing, column)?;
            for drawn in &mut inner.items {
                drawn.translate(item.x.0 as f32, item.y.0 as f32);
            }
            object.items.append(&mut inner.items);
            object.marks.append(&mut inner.marks);
            object.notes.append(&mut inner.notes);
        }
        Ok(())
    }

    /// Lays out content that is drawn as one piece.
    fn stage(&mut self, stage: &Stage, object: &mut Object, column: &Column) -> Result<()> {
        /// How often the size is halved in on.
        const ATTEMPTS: usize = 8;
        let most = object.width;
        // Width and height once it is turned.
        let [a, b, c, d] = stage.transform;
        let outer = |[width, height]: [i32; 2]| {
            let [width, height] = [width as f32, height as f32];
            [
                (a * width).abs() + (c * height).abs(),
                (b * width).abs() + (d * height).abs(),
            ]
        };
        let mut scale = 1.0;
        let mut own = self.staged(stage, most, column)?;
        if let Some(room) = stage.room {
            let room = room.map(|side| side.0.max(1) as f32);
            // How much smaller content of this size has to be.
            let needs = |size| {
                let [width, height] = outer(size);
                (room[0] / width.max(1.0)).min(room[1] / height.max(1.0))
            };
            let mut fitting = needs(own.1).min(1.0);
            if fitting < 1.0 && stage.reflows {
                let mut too_large = 1.0;
                for _ in 0..ATTEMPTS {
                    let next = (fitting + too_large) / 2.0;
                    let longer = (most as f32 / next).min(MAX_STAGE) as i32;
                    let other = self.staged(stage, longer, column)?;
                    // A twip is lost in the rounding.
                    if needs(other.1) * 1.0005 >= next {
                        (own, fitting) = (other, next);
                    } else {
                        too_large = next;
                    }
                }
            }
            scale = fitting;
        }
        let (lines, [width, height]) = own;
        let mut items = Vec::new();
        let mut text = Vec::new();
        for mut line in lines {
            let y = line.y;
            object.refer(std::slice::from_mut(&mut line));
            text.extend(line.draw().0.into_iter().map(|mut item| {
                item.translate(0.0, y as f32);
                item
            }));
        }
        let (behind, front): (Vec<_>, Vec<_>) =
            stage.layers.iter().partition(|layer| layer.is_behind);
        if let Some((background, round)) = stage.look {
            let face = BoxFace {
                edges: [0, width],
                background,
                round,
                is_whole: [true; 2],
            };
            items.extend(face.shadow(height));
            items.push(face.draw(height));
        }
        for layer in behind {
            items.extend(self.stage_layer(layer, [width, height], column)?);
        }
        items.append(&mut text);
        for layer in front {
            items.extend(self.stage_layer(layer, [width, height], column)?);
        }

        let sides = outer([width, height]);
        let [x, y] = stage.shift.map(|shift| shift.0 as f32);
        object.width = (sides[0] * scale).round() as i32;
        object.height = (sides[1] * scale).round() as i32;
        if stage.transform == [1.0, 0.0, 0.0, 1.0] && scale == 1.0 && stage.height.is_none() {
            for item in &mut items {
                item.translate(x, y);
            }
            object.items = items;
            return Ok(());
        }
        // The corner that is the farthest to the left and to the top is at zero.
        let start = |across: f32, down: f32| {
            (across * width as f32).min(0.0) + (down * height as f32).min(0.0)
        };
        let clip = stage.height.map(|_| {
            let area = Area {
                x: 0.0,
                y: 0.0,
                width: width as f32,
                height: height as f32,
            };
            (area, RECTANGLE.as_slice().into())
        });
        object.items.push(Item::Group(Group {
            transform: [
                a * scale,
                b * scale,
                c * scale,
                d * scale,
                x - start(a, c) * scale,
                y - start(b, d) * scale,
            ],
            clip,
            opacity: 1.0,
            items,
        }));
        Ok(())
    }

    /// Lines of a stage of this width, or less if it is as wide as its text, with
    /// its width and height.
    fn staged(
        &mut self,
        stage: &Stage,
        most: i32,
        column: &Column,
    ) -> Result<(Vec<Placed>, [i32; 2])> {
        let [left, top, right, bottom] = stage.insets.map(|inset| inset.0);
        let counters = self.counters.clone();
        let mut inner = Column::new(most - left - right, column.fields);
        let (mut lines, mut height) = self.stack(&stage.blocks, &mut inner)?;
        let mut width = most;
        if stage.hugs && inner.extent < inner.width {
            // Repeat with the width of the text, for its alignment.
            self.counters = counters;
            inner = Column::new(inner.extent + 1, column.fields);
            width = inner.width + left + right;
            (lines, height) = self.stack(&stage.blocks, &mut inner)?;
        }
        let height = height + top + bottom;
        let (least, align) = stage.least;
        let least = stage.height.unwrap_or(least);
        let free = (least.0 - height).max(0);
        let down = match align {
            CellAlign::Top => 0,
            CellAlign::Center => free / 2,
            CellAlign::Bottom => free,
        };
        for line in &mut lines {
            line.move_right(left as f32);
            line.y += top + down;
        }
        let height = stage.height.map_or(height + free, |own| own.0);
        Ok((lines, [width, height]))
    }

    fn stage_layer(
        &mut self,
        layer: &StageLayer,
        size: [i32; 2],
        column: &Column,
    ) -> Result<Vec<Item>> {
        let [across, down] = size.map(|side| side as f32);
        let [width, height] = turned_inside([across, down], layer.turn);
        let content = DrawingContent::Shape(layer.shape.clone());
        let mut drawing = Drawing::new(content, Twips(width as i32), Twips(height as i32));
        drawing.rotation = layer.turn;
        let mut object = self.draw_box(&drawing, column)?;
        for item in &mut object.items {
            item.translate((across - width) / 2.0, (down - height) / 2.0);
        }
        Ok(object.items)
    }

    /// The text of a turned shape that itself is not turned.
    fn upright_text(
        &mut self,
        text: &TextBox,
        turned: &Object,
        drawing: &Drawing,
        column: &Column,
    ) -> Result<Vec<Item>> {
        let mut text = text.clone();
        // Its area turns with the shape by quarters.
        let [left, top, right, bottom] = text.area;
        text.area = match ((drawing.rotation / 90.0).round() as i32).rem_euclid(4) {
            1 => [1.0 - bottom, left, 1.0 - top, right],
            2 => [1.0 - right, 1.0 - bottom, 1.0 - left, 1.0 - top],
            3 => [top, 1.0 - right, bottom, 1.0 - left],
            _ => text.area,
        };
        let shape = Shape {
            text: Some(text),
            ..Default::default()
        };
        let (width, height) = (turned.width, turned.height);
        let mut object = Object {
            width,
            height,
            ..Default::default()
        };
        // What is above the text is now one of the other sides.
        if (45.0..135.0).contains(&drawing.rotation.rem_euclid(180.0)) {
            (object.width, object.height) = (height, width);
        }
        self.shape(&shape, &mut object, column)?;
        for item in &mut object.items {
            item.translate(
                (width - object.width) as f32 / 2.0,
                (height - object.height) as f32 / 2.0,
            );
        }
        Ok(object.items)
    }

    pub(crate) fn shape(
        &mut self,
        shape: &Shape,
        object: &mut Object,
        column: &Column,
    ) -> Result<()> {
        // A horizontal rule is as wide as the column.
        if object.width == 0 && shape.outlines.iter().all(|o| o.stroke.is_none()) {
            object.width = column.width;
        }
        let mut text = Vec::new();
        if let Some(source) = &shape.text {
            let vertical = source.direction != TextDirection::Horizontal;
            let part = |size: i32, part: f32| (size as f32 * part) as i32;
            let mut insets = source.insets.map(|inset| inset.0);
            if self.doc.settings.fixed_lines {
                // Distances that leave no room get smaller, both by as much.
                let room = [
                    part(object.width, source.area[2] - source.area[0]),
                    part(object.height, source.area[3] - source.area[1]),
                ];
                for (axis, room) in room.into_iter().enumerate() {
                    let over = insets[axis] + insets[axis + 2] - room;
                    if over > 0 && insets[axis].min(insets[axis + 2]) >= 0 {
                        insets[axis] -= over / 2;
                        insets[axis + 2] -= over - over / 2;
                    }
                }
            }
            let [left, top] = [
                part(object.width, source.area[0]) + insets[0],
                part(object.height, source.area[1]) + insets[1],
            ];
            let width = part(object.width, source.area[2]) - left - insets[2];
            let height = part(object.height, source.area[3]) - top - insets[3];
            // The length of the lines, and the space across them.
            let (length, depth) = match vertical {
                true => (height, width),
                false => (width, height),
            };
            let mut inner = Column::new(length, column.fields);
            inner.upright = source.direction.is_upright();
            inner.run = RunProps {
                color: source.color.map(Color::Rgb),
                ..Default::default()
            };
            let fill = shape.outlines.iter().find_map(|o| o.fill.as_ref());
            inner.background = fill.and_then(Fill::color);
            let bent = match &source.warp {
                Some(warp) => {
                    let area = Area {
                        x: 0.0,
                        y: 0.0,
                        width: (source.area[2] - source.area[0]) * object.width as f32,
                        height: (source.area[3] - source.area[1]) * object.height as f32,
                    };
                    self.warped_text(source, warp, area, &inner)?
                }
                None => None,
            };
            if matches!(source.fit, TextFit::Zoom | TextFit::Stretch) {
                text = self.zoomed_text(source, [left, top, width, height], &inner)?;
            } else if let Some(mut items) = bent {
                for item in &mut items {
                    let [left, top] = [source.area[0], source.area[1]];
                    item.translate(left * object.width as f32, top * object.height as f32);
                }
                text = items;
            } else {
                let linked = source.continues || !source.before.is_empty();
                let mut shift = 0;
                let blocks = match source.fit {
                    TextFit::Shrink if !linked => self.shrunk_text(source, depth, &inner)?,
                    _ => source.blocks.clone(),
                };
                let (lines, needed, below) = match linked {
                    _ if source.columns.is_some() => {
                        self.text_columns(source, &blocks, depth, &inner)?
                    }
                    true => {
                        let (lines, needed) = self.linked_text(source, depth, &inner)?;
                        (lines, needed, 0)
                    }
                    false => {
                        let column = inner.clone();
                        let (mut lines, mut needed) = self.stack(&blocks, &mut inner)?;
                        if let Some(place) = source.place
                            && inner.extent < length
                        {
                            // Repeat with the width of the text, for its alignment.
                            let extent = inner.extent + 1;
                            shift = match place {
                                Alignment::Center => (length - extent) / 2,
                                Alignment::End => length - extent,
                                _ => 0,
                            };
                            inner = column;
                            inner.width = extent;
                            (lines, needed) = self.stack(&blocks, &mut inner)?;
                        }
                        // The space below the last paragraph does not count.
                        let below = inner.previous.as_ref().map_or(0, |p| p.space_below());
                        (lines, needed, below)
                    }
                };
                let (mut lines, mut needed) = (lines, needed);
                if source.clips && needed - below > depth {
                    lines = split_box(lines, depth).0;
                    needed = lines.last().map_or(0, |line| line.y + line.height);
                }
                let mut free = depth - (needed - below);
                if !self.text_spills {
                    free = free.max(0);
                }
                // The sizes in presentations already count the text.
                let (grows, needs, spare) = match source.fit {
                    TextFit::Grow => (!self.doc.settings.fixed_lines, needed, below),
                    TextFit::GrowToLines => (true, needed - below, 0),
                    _ => (false, needed, 0),
                };
                if grows && !vertical && needs > height {
                    object.height += needs - height;
                    free = spare;
                }
                let offset = match source.align {
                    CellAlign::Top => 0,
                    CellAlign::Center => free / 2,
                    CellAlign::Bottom => free,
                };
                object.refer(&mut lines);
                text = match vertical {
                    true => {
                        let area = [left, top, width, height].map(|v| v as f32);
                        for line in &mut lines {
                            line.move_right(shift as f32);
                        }
                        vec![sideways(lines, offset, source.direction, area)]
                    }
                    false => flatten(lines, left + shift, top + offset),
                };
            }
        }
        if let Some(source) = &shape.text
            && source.rotation != 0.0
        {
            let [left, top, right, bottom] = source.area;
            let center = [
                (left + right) / 2.0 * object.width as f32,
                (top + bottom) / 2.0 * object.height as f32,
            ];
            text = vec![Item::Group(Group::turned(text, source.rotation, center))];
        }
        let area = object.area();
        for outline in &shape.outlines {
            if outline.path.is_empty() {
                continue;
            }
            if outline.ends.iter().any(Option::is_some) {
                object.items.extend(with_ends(outline, area));
                continue;
            }
            let drawn = Outline {
                path: outline.path.as_slice().into(),
                fill: outline.fill.clone(),
                stroke: outline.stroke,
            };
            object.items.push(Item::Path(area, Box::new(drawn)));
        }
        object.items.append(&mut text);
        Ok(())
    }

    /// Text in the middle of an area, `[left, top, width, height]`, that is as
    /// large as fits, or fills it.
    fn zoomed_text(
        &mut self,
        source: &TextBox,
        [left, top, width, height]: [i32; 4],
        column: &Column,
    ) -> Result<Vec<Item>> {
        /// Room in which no line wraps.
        const ROOM: i32 = 0x8_0000;
        let mut inner = Column {
            width: ROOM,
            ..column.clone()
        };
        self.stack(&source.blocks, &mut inner)?;
        // Repeat with the width of the text, for its alignment.
        let own = inner.extent.max(1);
        inner = Column {
            width: own,
            ..column.clone()
        };
        let (lines, needed) = self.stack(&source.blocks, &mut inner)?;
        let part = |room: i32, own: i32| room.max(1) as f32 / own.max(1) as f32;
        let (mut across, mut down) = (part(width, own), part(height, needed));
        if source.fit == TextFit::Zoom {
            across = across.min(down);
            down = across;
        }
        let middle = |start: i32, room: i32, own: i32, scale: f32| {
            start as f32 + (room as f32 - own as f32 * scale) / 2.0
        };
        Ok(vec![Item::Group(Group {
            transform: [
                across,
                0.0,
                0.0,
                down,
                middle(left, width, own, across),
                middle(top, height, needed, down),
            ],
            clip: None,
            opacity: 1.0,
            items: flatten(lines, 0, 0),
        })])
    }

    /// The text with smaller letters and less space, if it needs them to fit
    /// into a depth.
    fn shrunk_text(
        &mut self,
        source: &TextBox,
        depth: i32,
        column: &Column,
    ) -> Result<Arc<[Block]>> {
        /// Sizes of letters and of the space between lines in percent that are
        /// tried one after another, those of LibreOffice
        /// (`ImpEditEngine::ScaleContentToFitWindow`).
        const STEPS: [[f32; 2]; 13] = [
            [100.0, 100.0],
            [100.0, 90.0],
            [92.5, 90.0],
            [85.0, 90.0],
            [85.0, 80.0],
            [77.5, 80.0],
            [70.0, 80.0],
            [62.5, 80.0],
            [55.0, 80.0],
            [47.5, 80.0],
            [40.0, 80.0],
            [32.5, 80.0],
            [25.0, 80.0],
        ];
        let mut out = source.blocks.clone();
        for [letters, space] in STEPS {
            if letters < 100.0 || space < 100.0 {
                let own = source.blocks.iter().map(|block| match block {
                    Block::Paragraph(own) => Block::Paragraph(own.scaled(letters, space)),
                    block => block.clone(),
                });
                out = own.collect();
            }
            let (_, needed, below) = self.text_columns(source, &out, depth, column)?;
            if needed - below <= depth {
                break;
            }
        }
        Ok(out)
    }

    /// Text in as many columns as a box has, of which each is filled before the
    /// next one, the height of the highest, and the part of it that is only the
    /// space below the last paragraph.
    fn text_columns(
        &mut self,
        source: &TextBox,
        blocks: &[Block],
        depth: i32,
        column: &Column,
    ) -> Result<(Vec<Placed>, i32, i32)> {
        let (count, gap) = source.columns.unwrap_or((1, Twips::ZERO));
        let count = count.max(1) as i32;
        let width = ((column.width - (count - 1) * gap.0) / count).max(1);
        let mut inner = Column {
            width,
            ..column.clone()
        };
        let (mut rest, whole) = self.stack(blocks, &mut inner)?;
        let below = inner.previous.as_ref().map_or(0, |p| p.space_below());
        if count == 1 {
            return Ok((rest, whole, below));
        }
        let (mut out, mut needed) = (Vec::new(), 0);
        for index in 0..count {
            let (mut own, next) = match index + 1 < count {
                true => split_box(rest, depth),
                false => (rest, Vec::new()),
            };
            rest = next;
            needed = needed.max(own.last().map_or(0, |line| line.y + line.height));
            for line in &mut own {
                line.move_right((index * (width + gap.0)) as f32);
            }
            out.append(&mut own);
        }
        Ok((out, needed, 0))
    }

    /// The part of a text that a box shows, and its height. The boxes before it
    /// show the start.
    fn linked_text(
        &mut self,
        source: &TextBox,
        depth: i32,
        column: &Column,
    ) -> Result<(Vec<Placed>, i32)> {
        let length = source
            .before
            .first()
            .map_or(column.width, |first| first[0].0);
        let mut inner = Column {
            width: length.max(1),
            ..column.clone()
        };
        let counters = self.counters.clone();
        let (mut lines, _) = self.stack(&source.blocks, &mut inner)?;
        if !source.before.is_empty() {
            self.counters = counters;
        }
        for room in &source.before {
            lines = split_box(lines, room[1].0).1;
        }
        let mut is_shared = !source.before.is_empty() && !lines.is_empty();
        if source.continues {
            let (own, rest) = split_box(lines, depth);
            lines = own;
            is_shared |= !rest.is_empty();
        }
        let lengths = source.before.iter().map(|room| room[0].0);
        let mut lengths = lengths.chain([column.width]);
        if is_shared && lengths.any(|other| (other - length).abs() > 20) {
            self.diagnostics.report(
                DiagnosticKind::Approximated,
                "layout.linked-text-box",
                "the lines of linked text boxes are all as long as in the first one",
            );
        }
        let needed = lines.last().map_or(0, |line| line.y + line.height);
        Ok((lines, needed))
    }

    /// Lays out a frame. It waits in the column for the paragraph it is
    /// anchored to.
    pub(crate) fn frame(&mut self, frame: &Frame, column: &mut Column) -> Result<()> {
        if column.site.page.is_some()
            && let Some(rest) = self.page_objects(frame, column)?
        {
            return self.frame(&rest, column);
        }
        let counters = self.counters.clone();
        let edges = self.frame_edges(frame);
        if frame.direction != TextDirection::Horizontal {
            let object = self.turned_frame(frame, &edges, column)?;
            column.frames.push((object, frame.placement));
            return Ok(());
        }
        let [left, top, right, bottom] = edges.insets;
        let width = edges.outer_width(frame).unwrap_or(column.width) - left - right;
        let mut inner = Column::new(width, column.fields);
        inner.floating = true;
        inner.bordered = edges.are_drawn();
        let (mut lines, mut height) = self.stack(&frame.blocks, &mut inner)?;
        let is_table = matches!(frame.blocks[..], [Block::Table(_)]);
        if frame.width.is_none() && !is_table && inner.extent < width {
            // Repeat with the width of the text, for its alignment.
            self.counters = counters;
            let extent = inner.extent;
            inner = Column::new(extent + 1, column.fields);
            inner.bordered = edges.are_drawn();
            (lines, height) = self.stack(&frame.blocks, &mut inner)?;
        }
        // Space below the last paragraph has no effect.
        if !is_table && let Some(last) = &inner.previous {
            height -= last.space_below();
        }
        height += top + bottom;
        let width = edges.outer_width(frame);
        let width = width.unwrap_or(inner.extent + left + right);
        let height = match frame.height {
            Some(RowHeight::Exact(exact)) => exact.0,
            Some(RowHeight::AtLeast(least)) => height.max(least.0),
            None => height,
        };
        if matches!(frame.height, Some(RowHeight::Exact(_))) {
            // Word cuts off what does not fit. Programs hide text this way.
            let room = height - top - bottom;
            lines.retain(|line| line.y + line.height / 2 <= room);
        }
        let mut items = box_items([0, 0, width, height], edges.borders);
        let mut object = Object {
            width,
            height,
            is_table,
            ..Default::default()
        };
        if is_table && column.in_table {
            object.rows = lines;
        } else {
            object.refer(&mut lines);
            items.extend(flatten(lines, left, top));
        }
        object.items = items;
        let placement = frame.placement.moved_left(inner.outdent);
        column.frames.push((object, placement));
        Ok(())
    }
}

/// Whether a place does not depend on where the text with the anchor is.
fn is_on_page(placement: &Placement) -> bool {
    placement.horizontal.0 != HorizontalAnchor::Column
        && placement.vertical.0 != VerticalAnchor::Paragraph
}

impl Flow<'_, '_> {
    /// Objects in a frame can have a place on the page, which does not depend
    /// on that of the frame. Returns the frame without them if there are any.
    fn page_objects(&mut self, frame: &Frame, column: &mut Column) -> Result<Option<Frame>> {
        let mut rest = frame.clone();
        let mut found = false;
        for block in &mut rest.blocks {
            let Block::Paragraph(paragraph) = block else {
                continue;
            };
            for run in &mut paragraph.runs {
                let own = |item: &mut Inline| match item {
                    Inline::Drawing(d) => d.placement.as_ref().is_some_and(is_on_page),
                    _ => false,
                };
                for item in run.content.extract_if(.., own) {
                    if let Inline::Drawing(drawing) = item
                        && let Some(placement) = drawing.placement
                    {
                        let object = self.draw_changed(&drawing, &run.changes, column)?;
                        column.frames.push((object, placement));
                        found = true;
                    }
                }
            }
        }
        Ok(found.then_some(rest))
    }

    /// Borders that all paragraphs of a frame share, which are drawn around it
    /// (`lcl_MoveBorderPropertiesToFrame`).
    fn frame_edges(&self, frame: &Frame) -> FrameEdges {
        let mut borders = frame.blocks.iter().map(|block| match block {
            Block::Paragraph(paragraph) => {
                let defaults = ParagraphProps::default();
                paragraph_props(self.doc, paragraph, &defaults).borders
            }
            _ => Borders::default(),
        });
        let first = borders.next().unwrap_or_default();
        if borders.any(|other| other != first) {
            return FrameEdges::default();
        }
        let borders = [first.start, first.top, first.end, first.bottom].map(visible);
        let [left, top, right, bottom] = borders.map(|b| b.map_or(0, |b| b.width.0));
        let [before, above, after, below] = borders.map(|b| b.map_or(0, |b| b.space.0));
        FrameEdges {
            borders,
            insets: [left + before, top + above, right + after, bottom + below],
            spaces: before + after,
        }
    }

    /// Lays out a frame with vertical lines, which are as long as it is high.
    fn turned_frame(
        &mut self,
        frame: &Frame,
        edges: &FrameEdges,
        column: &Column,
    ) -> Result<Object> {
        let [left, top, right, bottom] = edges.insets;
        let length = match (frame.height, column.site.page) {
            (Some(RowHeight::Exact(height) | RowHeight::AtLeast(height)), _) => height.0,
            (None, Some((page, _))) => page.height.0 - page.top.0.abs() - page.bottom.0.abs(),
            (None, None) => column.width,
        };
        let mut inner = Column::new(length - top - bottom, column.fields);
        inner.upright = frame.direction.is_upright();
        inner.bordered = edges.are_drawn();
        let (mut lines, needed) = self.stack(&frame.blocks, &mut inner)?;
        let length = match frame.height {
            Some(_) => inner.width,
            None => inner.extent.clamp(1, inner.width),
        };
        let width = edges.outer_width(frame);
        let width = width.unwrap_or(needed + left + right);
        let height = length + top + bottom;
        let area = [left, top, width - left - right, length].map(|v| v as f32);
        let mut items = box_items([0, 0, width, height], edges.borders);
        let mut object = Object {
            width,
            height,
            ..Default::default()
        };
        object.refer(&mut lines);
        items.push(sideways(lines, 0, frame.direction, area));
        object.items = items;
        Ok(object)
    }
}

/// Borders around a frame, and the space they take inside it: left, top,
/// right and bottom.
#[derive(Default)]
struct FrameEdges {
    borders: [Option<Border>; 4],
    insets: [i32; 4],
    /// Gaps between the borders and the text, which are not part of the width
    /// that the document gives.
    spaces: i32,
}

impl FrameEdges {
    fn are_drawn(&self) -> bool {
        self.borders.iter().any(Option::is_some)
    }

    fn outer_width(&self, frame: &Frame) -> Option<i32> {
        frame.width.map(|width| width.0 + self.spaces)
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

/// Turns stacked lines by 90 degrees into an area: left, top, width, height.
/// They start `offset` from the edge where the first line is.
pub(crate) fn sideways(
    mut lines: Vec<Placed>,
    offset: i32,
    direction: TextDirection,
    area: [f32; 4],
) -> Item {
    if direction == TextDirection::UprightFromLeft {
        for line in &mut lines {
            line.y = area[2] as i32 - 2 * offset - line.y - line.height;
        }
    }
    turned(flatten(lines, 0, offset), direction, area)
}

/// Turns items by 90 degrees into an area.
pub(crate) fn turned(
    items: Vec<Item>,
    direction: TextDirection,
    [left, top, width, height]: [f32; 4],
) -> Item {
    let transform = match direction {
        TextDirection::Horizontal => [1.0, 0.0, 0.0, 1.0, left, top],
        TextDirection::Down | TextDirection::Upright | TextDirection::UprightFromLeft => {
            [0.0, 1.0, -1.0, 0.0, left + width, top]
        }
        TextDirection::Up => [0.0, -1.0, 1.0, 0.0, left, top + height],
    };
    Item::Group(Group {
        transform,
        clip: None,
        opacity: 1.0,
        items,
    })
}

/// Divides stacked lines at a height, where the text allows it.
fn split_box(lines: Vec<Placed>, room: i32) -> (Vec<Placed>, Vec<Placed>) {
    let fits = |line: &&Placed| line.y + line.height <= room;
    let count = lines.iter().take_while(fits).count();
    let mut allowed = (1..=count).rev();
    let at = allowed.find(|i| lines.get(*i).is_none_or(|line| line.can_break));
    // Every box shows something, so that the text always advances.
    let last = lines.get(at.unwrap_or(1).saturating_sub(1));
    let end = last.map_or(0, |line| line.y + line.height);
    split_lines(lines, end)
}

/// Items of stacked lines, moved by the given distance.
pub(crate) fn flatten(lines: Vec<Placed>, x: i32, y: i32) -> Vec<Item> {
    let mut out = Vec::new();
    for line in lines {
        let y = y + line.y;
        out.extend(line.draw().0.into_iter().map(|mut item| {
            item.translate(x as f32, y as f32);
            item
        }));
    }
    out
}
