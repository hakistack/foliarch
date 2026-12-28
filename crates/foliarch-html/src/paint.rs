//! Draws boxes that have their places.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use foliarch_core::drawing::{
    CanvasItem, Dashes, Fill, Gradient as Shading, GradientShape as ShadingShape, GradientStop,
    Halo, LineCap, Paint, PathCommand, Stroke,
};
use foliarch_core::word::{LinkTarget, Rgb};
use foliarch_core::{DiagnosticKind, Diagnostics, Twips};
use foliarch_layout::structure::ContentId;
use foliarch_layout::{
    Area, FontId, Glyph, GlyphRun, Group, Item, Outline, Tagged, TextMode, add_halos,
};

use crate::assets::{Assets, LoadedContent};
use crate::boxes::{BoxId, Boxes, Inline, Kind, Marker, Piece};
use crate::css::style::{
    Background, BackgroundSize, Border, BoxPart, DecorationPlace, LineStyle, ListStyle, ObjectFit,
    Position, Style, Transform,
};
use crate::css::value::{Color, Gradient, GradientShape, Image, Length, Reach};
use crate::dom::{Document, NodeId};
use crate::fonts::Fonts;
use crate::layout::Node;
use crate::line::{Part, PlacedContent, glyphs};
use crate::pages::{Column, PageInfo, Paged, Place, region};
use crate::reading::{Origin, Reading, Slot, leads_somewhere};
use crate::table::{Table, TableCell};

/// Twips in a pixel.
pub(crate) const TWIPS: f32 = 15.0;
/// Part of a pixel over the end of a page that nobody sees.
const SLIVER: f64 = 0.5;
/// Pixels that lines of text and lines between cells are away from their places at the most. What
/// is further away from a page is not looked at for it.
const LINE_REACH: f64 = 1000.0;
/// Most copies of an image behind a box.
const MAX_TILES: usize = 10_000;
/// Distance of the control points of a quarter circle from its ends.
const QUARTER: f32 = 0.552_284_8;

/// A page, or one of the columns on it: the number of its box and its own.
type Spot = (usize, Option<(usize, usize)>);

/// Where the page is on which something is drawn, and what the strip of pages has there.
#[derive(Clone, Copy)]
struct Slice {
    spot: Spot,
    /// Added to places in the strip, in pixels.
    dx: f64,
    dy: f64,
    /// Part of the page that can be drawn on, from top to bottom.
    seen: [f32; 2],
}

/// Items by page or column.
type Items = BTreeMap<Spot, Vec<Item>>;

/// A rectangle in the strip of pages.
#[derive(Clone, Copy, Debug)]
struct Frame {
    x: f32,
    y: f64,
    width: f32,
    height: f32,
}

impl Frame {
    fn inset(self, [top, right, bottom, left]: [f32; 4]) -> Self {
        Self {
            x: self.x + left,
            y: self.y + f64::from(top),
            width: (self.width - left - right).max(0.0),
            height: (self.height - top - bottom).max(0.0),
        }
    }
}

/// What documents share while they are drawn.
pub(crate) struct Shared<'s, 'd, 'l> {
    pub document: &'d Document,
    pub fonts: &'s RefCell<Fonts<'l>>,
    pub assets: &'s mut Assets<'d>,
    pub diagnostics: &'s mut Diagnostics,
    /// Page and distance from its top, in pixels, of elements.
    pub positions: &'s mut HashMap<NodeId, (usize, f32)>,
    /// Pixels that blurred shadows can still take.
    pub budget: &'s mut u64,
    /// What is read of the document, if the file needs its structure.
    pub reading: Option<&'s Reading<'d>>,
}

impl<'d, 'l> Shared<'_, 'd, 'l> {
    /// The same for another part of the document.
    pub fn again(&mut self) -> Shared<'_, 'd, 'l> {
        Shared {
            document: self.document,
            fonts: self.fonts,
            assets: self.assets,
            diagnostics: self.diagnostics,
            positions: self.positions,
            budget: self.budget,
            reading: self.reading,
        }
    }
}

/// Where boxes are drawn that are the same on every page.
#[derive(Clone, Copy)]
pub(crate) struct Fixed {
    pub page: usize,
    /// Place of their origin on the page.
    pub at: [f32; 2],
    /// Whether they are content and no decoration.
    pub is_read: bool,
}

/// What to do with the boxes of a document. All of it at once needs all pages in memory.
#[derive(Clone, Debug)]
pub(crate) enum Pass {
    All,
    /// Only find the places of elements and report problems.
    Places,
    /// Only draw some pages, after [`Pass::Places`].
    Pages(Range<usize>),
}

pub(crate) struct Painter<'s, 'a, 'd, 'l, 'p> {
    pub shared: Shared<'s, 'd, 'l>,
    boxes: &'a Boxes,
    trees: &'p [Vec<Node>],
    paged: &'p Paged,
    pages: &'p [PageInfo],
    fixed: Option<Fixed>,
    /// Where a repeated part of a table is drawn.
    repeat: Option<(Spot, f64)>,
    /// The page that takes all of a box that is turned.
    whole: Option<Spot>,
    stack: Vec<Items>,
    /// Elements besides those with a name whose place counts.
    noted: HashSet<NodeId>,
    pass: Pass,
    /// Whether a box has a place in front of or behind others.
    has_raised: bool,
    /// Boxes that are drawn with layers further outside than the box around them.
    hoisted: HashSet<BoxId>,
    /// Boxes that cut off what [`Raised`] ones show, each with the next one outside of it.
    cuts: Vec<(BoxId, Option<usize>)>,
}

/// What a box holds in the order in which it is drawn.
#[derive(Default)]
struct Layers {
    takes: Takes,
    /// Boxes with a place in front or behind.
    raised: Vec<Raised>,
    blocks: Vec<Step>,
    floats: Vec<BoxId>,
    lines: Vec<Step>,
}

/// A box in front of or behind usual ones.
struct Raised {
    z: i32,
    id: BoxId,
    /// The innermost of the boxes between it and the layers that cut it off.
    cut: Option<usize>,
}

/// A box in which [`Painter::hoist`] looks for raised ones.
struct Inside {
    id: BoxId,
    has_order: bool,
    /// Whether a box around it keeps those on its level.
    is_kept: bool,
    /// What cuts it off, and what does so if it is positioned absolutely: only boxes around
    /// the one that its place depends on.
    cuts: [Option<usize>; 2],
}

/// Which boxes in front or behind the layers of a box take from inside of the boxes in them.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Takes {
    /// The layers around the box have them.
    #[default]
    Nothing,
    /// Those with a place but no number for it.
    Usual,
    All,
}

#[derive(Clone, Copy)]
enum Step {
    Box(BoxId),
    /// A box with all that is inside of it.
    Whole(BoxId),
    Outline(BoxId),
    Lines(BoxId),
    Marker(BoxId),
    /// Lines that cells share.
    Borders(BoxId),
    Repeats(BoxId),
    /// Content in columns.
    Columns(BoxId),
}

impl<'s, 'a, 'd, 'l, 'p> Painter<'s, 'a, 'd, 'l, 'p> {
    pub fn new(
        shared: Shared<'s, 'd, 'l>,
        boxes: &'a Boxes,
        trees: &'p [Vec<Node>],
        paged: &'p Paged,
        pages: &'p [PageInfo],
        fixed: Option<Fixed>,
    ) -> Self {
        let stored = boxes.strings.iter().map(|(id, ..)| *id);
        let noted = boxes.wanted.iter().copied().chain(stored).collect();
        Self {
            shared,
            boxes,
            trees,
            paged,
            pages,
            fixed,
            repeat: None,
            whole: None,
            stack: vec![Items::new()],
            noted,
            pass: Pass::All,
            has_raised: boxes.all.iter().any(|own| is_raised(&own.style, true)),
            hoisted: HashSet::new(),
            cuts: Vec::new(),
        }
    }

    /// Does only a part of the work.
    pub fn pass(mut self, pass: Pass) -> Self {
        self.pass = pass;
        self
    }

    /// Whether this pass draws on a page.
    fn draws_on(&self, page: usize) -> bool {
        match &self.pass {
            Pass::All => true,
            Pass::Places => false,
            Pass::Pages(pages) => pages.contains(&page),
        }
    }

    /// Whether a part of the strip is surely not on the pages that this pass draws. This only
    /// saves time, because [`Self::emit`] decides.
    fn is_elsewhere(&self, from: f64, to: f64) -> bool {
        let Pass::Pages(pages) = &self.pass else {
            return false;
        };
        if self.whole.is_some() || self.repeat.is_some() {
            return false;
        }
        // Places in columns say nothing about the page.
        if region(from).or(region(to)).is_some() {
            return false;
        }
        let top = |page: usize| self.pages.get(page).map(|page| page.top);
        let is_before = pages.start > 0 && top(pages.start).is_some_and(|top| to < top - 1.0);
        is_before || top(pages.end).is_some_and(|top| from > top + 1.0)
    }

    /// Draws everything and returns it by page.
    pub fn run(mut self) -> BTreeMap<usize, Vec<Item>> {
        self.paint(self.boxes.root);
        let items = self.stack.pop().unwrap_or_default();
        items
            .into_iter()
            .map(|((page, _), items)| (page, items))
            .collect()
    }

    /// Goes through some cells alone, for [`Pass::Places`].
    pub fn look_at(mut self, cells: &[TableCell]) {
        cells.iter().for_each(|cell| self.paint(cell.index));
    }

    /// Draws a background and a border at a place of the page.
    pub fn backdrop(mut self, style: &Style, size: [f32; 2], has_border: bool) -> Vec<Item> {
        let frame = Frame {
            x: 0.0,
            y: 0.0,
            width: size[0],
            height: size[1],
        };
        if has_border {
            self.borders(style, style.border, frame, radii(style, frame));
        } else {
            self.background(style, frame, [[0.0; 2]; 4], [0.0; 4], [0.0; 4]);
        }
        let items = self.stack.pop().unwrap_or_default();
        items.into_values().flatten().collect()
    }

    fn style(&self, id: BoxId) -> &'a Style {
        &self.boxes.all[id].style
    }

    fn frame(&self, id: BoxId) -> Option<Frame> {
        let Place {
            x,
            y,
            width,
            height,
            is_set,
            ..
        } = self.paged.places[id];
        is_set.then_some(Frame {
            x,
            y,
            width,
            height,
        })
    }

    /// Pages or columns that a part of the strip is on.
    fn slices(&self, from: f64, to: f64) -> Vec<Slice> {
        let own = region(from);
        let held = self.whole.or(self.repeat.map(|(spot, _)| spot));
        // What is in columns of its own goes along with these.
        if let Some(spot) = held.filter(|(_, column)| column.map(|(own, _)| own) == own) {
            let shift = self.repeat.map_or(0.0, |(_, shift)| shift);
            let slice = self.slice(spot, shift).map(|slice| Slice {
                seen: [f32::MIN, f32::MAX],
                ..slice
            });
            return slice.into_iter().collect();
        }
        // Starts, up to the first one after the end.
        let ends_before = |top: f64| top >= to - SLIVER;
        if let Some(number) = own {
            let Some(columns) = self.paged.columns.get(number) else {
                return Vec::new();
            };
            let first = columns.partition_point(|column| column.top <= from + SLIVER);
            let first = first.saturating_sub(1);
            return (first..columns.len())
                .take_while(|index| *index == first || !ends_before(columns[*index].top))
                .filter_map(|index| self.slice((0, Some((number, index))), 0.0))
                .collect();
        }
        if let Some(fixed) = self.fixed {
            return self.slice((fixed.page, None), 0.0).into_iter().collect();
        }
        let first = self.pages.partition_point(|page| page.top <= from + SLIVER);
        let first = first.saturating_sub(1);
        (first..self.pages.len())
            .take_while(|page| *page == first || !ends_before(self.pages[*page].top))
            .filter_map(|page| self.slice((page, None), 0.0))
            .collect()
    }

    /// Where a page or column is, with a distance by which its content is lower.
    fn slice(&self, (page, column): Spot, shift: f64) -> Option<Slice> {
        if let Some((number, index)) = column {
            let own: &Column = self.paged.columns.get(number)?.get(index)?;
            let around = self.slices(own.y, own.y).first().copied()?;
            let top = (own.y + around.dy) as f32;
            return Some(Slice {
                spot: (around.spot.0, column),
                dx: around.dx + f64::from(own.x),
                dy: around.dy + own.y - own.top + shift,
                seen: [top, top + own.height],
            });
        }
        if let Some(fixed) = self.fixed {
            let [x, y] = fixed.at;
            return Some(Slice {
                spot: (fixed.page, None),
                dx: f64::from(x),
                dy: f64::from(y) + shift,
                seen: [f32::MIN, f32::MAX],
            });
        }
        let own = self.pages.get(page)?;
        let [left, top] = own.form.origin();
        Some(Slice {
            spot: (page, None),
            dx: f64::from(left),
            dy: f64::from(top) - own.top + shift,
            seen: [top, top + own.height],
        })
    }

    fn emit(&mut self, spot: Spot, item: Item) {
        if self.draws_on(spot.0)
            && let Some(items) = self.stack.last_mut()
        {
            items.entry(spot).or_default().push(item);
        }
    }

    /// The name of what is drawn next, if it is content that is read.
    fn content(&self, origin: Origin) -> Option<ContentId> {
        // What is on many pages is only read once.
        let is_read = match self.fixed {
            Some(own) => own.is_read,
            None => self.repeat.is_none(),
        };
        self.shared.reading.filter(|_| is_read)?.id(origin)
    }

    /// Draws content that has a place in the structure of the document.
    fn tagged(&mut self, origin: Origin, at: usize, draw: impl FnOnce(&mut Self)) {
        let Some(id) = self.content(origin) else {
            return draw(self);
        };
        for (spot, items) in self.collect(draw) {
            let own = Tagged {
                id,
                at: at as u32,
                description: None,
                text: None,
                items,
            };
            self.emit(spot, Item::Tagged(Box::new(own)));
        }
    }

    /// Makes an area lead to where an element does.
    fn link(&mut self, element: Option<NodeId>, frame: Frame) {
        let Some(id) = element else { return };
        let Some(target) = self.target(id) else {
            return;
        };
        let content = self.content(Origin::new(id, Slot::Own));
        let content = content.zip(self.shared.reading).map(|(content, reading)| {
            let description = reading.link_text(id);
            (content, description.map(Arc::from))
        });
        self.draw(frame, |area| {
            let link = Item::Link(area, target.clone());
            match &content {
                Some((id, description)) => vec![Item::Tagged(Box::new(Tagged {
                    id: *id,
                    at: u32::MAX,
                    description: description.clone(),
                    text: None,
                    items: vec![link],
                }))],
                None => vec![link],
            }
        });
    }

    /// Draws something in a frame, cut off at the ends of its pages.
    fn draw(&mut self, frame: Frame, mut item: impl FnMut(Area) -> Vec<Item>) {
        let end = frame.y + f64::from(frame.height);
        let slices = self.slices(frame.y, end);
        for slice in slices {
            if !self.draws_on(slice.spot.0) {
                continue;
            }
            let y = (frame.y + slice.dy) as f32;
            let area = area(frame.x + slice.dx as f32, y, frame.width, frame.height);
            let items = item(area);
            let [top, bottom] = slice.seen;
            let is_cut = y < top - SLIVER as f32 || y + frame.height > bottom + SLIVER as f32;
            if !is_cut || items.is_empty() {
                items
                    .into_iter()
                    .for_each(|item| self.emit(slice.spot, item));
                continue;
            }
            // Wide enough for shadows and the like.
            let clip = Area {
                x: -200_000.0,
                y: top * TWIPS,
                width: 400_000.0,
                height: (bottom - top) * TWIPS,
            };
            let group = Group {
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                clip: Some((clip, rectangle())),
                opacity: 1.0,
                items,
            };
            self.emit(slice.spot, Item::Group(group));
        }
    }

    /// Collects what is drawn next instead of adding it to the pages.
    fn collect(&mut self, draw: impl FnOnce(&mut Self)) -> Items {
        self.stack.push(Items::new());
        draw(self);
        self.stack.pop().unwrap_or_default()
    }

    /// Draws a box with all that is inside of it.
    fn paint(&mut self, id: BoxId) {
        let style = self.style(id);
        let Some(frame) = self.frame(id) else { return };
        let has_group = style.opacity < 1.0 || style.is_transformed();
        if style.opacity <= 0.0 {
            return;
        }
        if !has_group {
            return self.layers(id);
        }
        let before = self.whole;
        if style.is_transformed() && self.fixed.is_none() && self.whole.is_none() {
            let slices = self.slices(frame.y, frame.y + f64::from(frame.height));
            if slices.len() <= 1 {
                self.whole = slices.first().map(|slice| slice.spot);
            } else if style.transforms().any(Transform::changes_shape) {
                let message = "a box on several pages is turned or scaled on each of them apart";
                self.report("html.transform", message);
            }
        }
        let items = self.collect(|this| this.layers(id));
        let slices = self.slices(frame.y, frame.y + f64::from(frame.height));
        self.whole = before;
        for (spot, items) in items {
            let slice = slices
                .iter()
                .find(|slice| slice.spot == spot)
                .or(slices.first());
            let transform = slice.map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |slice| {
                let x = frame.x + slice.dx as f32;
                let y = (frame.y + slice.dy) as f32;
                matrix(style, [x, y], [frame.width, frame.height])
            });
            let group = Group {
                transform,
                clip: None,
                opacity: style.opacity.min(1.0),
                items,
            };
            self.emit(spot, Item::Group(group));
        }
    }

    /// Draws a box and its content from the back to the front.
    fn layers(&mut self, id: BoxId) {
        self.decorate(id);
        let style = self.style(id);
        let clips = style.clips[0] || style.clips[1];
        let mut layers = Layers {
            takes: match self.has_raised {
                true if id == self.boxes.root || is_context(style, true) => Takes::All,
                true if self.is_raised(id, true) => Takes::Usual,
                _ => Takes::Nothing,
            },
            ..Layers::default()
        };
        self.gather(id, &mut layers);
        layers.raised.sort_by_key(|own| own.z);
        let in_front = layers.raised.partition_point(|own| own.z < 0);
        let content = |this: &mut Self| {
            for own in &layers.raised[..in_front] {
                this.raised(own);
            }
            layers.blocks.iter().for_each(|step| this.step(*step));
            layers.floats.iter().for_each(|id| this.paint(*id));
            layers.lines.iter().for_each(|step| this.step(*step));
            for own in &layers.raised[in_front..] {
                this.raised(own);
            }
        };
        match clips {
            true => {
                let items = self.collect(content);
                self.cut_off(id, items);
            }
            false => content(self),
        }
        self.outline(id);
    }

    /// Draws a raised box, cut off by those around it that do so.
    fn raised(&mut self, own: &Raised) {
        let Some(mut cut) = own.cut else {
            return self.paint(own.id);
        };
        let mut items = self.collect(|this| this.paint(own.id));
        loop {
            let (around, outer) = self.cuts[cut];
            let Some(outer) = outer else {
                return self.cut_off(around, items);
            };
            items = self.collect(|this| this.cut_off(around, items));
            cut = outer;
        }
    }

    /// Adds what a box shows of its content.
    fn cut_off(&mut self, id: BoxId, items: Items) {
        let Some(frame) = self.frame(id) else { return };
        let style = self.style(id);
        let mut inner = frame.inset(style.border_widths());
        let radii = inner_radii(radii(style, frame), style.border_widths());
        // What is only cut off in one direction goes on in the other one.
        if !style.clips[0] {
            (inner.x, inner.width) = (-10_000.0, 20_000.0);
        }
        if !style.clips[1] {
            (inner.y, inner.height) = (inner.y - 1e5, inner.height + 2e5);
        }
        self.clipped(items, inner, radii);
    }

    /// Adds items by page, cut off outside of a frame.
    fn clipped(&mut self, items: Items, frame: Frame, radii: [[f32; 2]; 4]) {
        let slices = self.slices(frame.y, frame.y + f64::from(frame.height));
        for (spot, items) in items {
            let Some(slice) = slices.iter().find(|slice| slice.spot == spot) else {
                // Content that went to a page on which the box is not.
                continue;
            };
            let y = (frame.y + slice.dy) as f32;
            let area = area(frame.x + slice.dx as f32, y, frame.width, frame.height);
            let path = rounded([frame.width, frame.height], radii);
            let group = Group {
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                clip: Some((area, path.into())),
                opacity: 1.0,
                items,
            };
            self.emit(spot, Item::Group(group));
        }
    }

    fn step(&mut self, step: Step) {
        match step {
            Step::Box(id) => self.decorate(id),
            Step::Whole(id) => self.paint(id),
            Step::Outline(id) => self.outline(id),
            Step::Lines(id) => self.lines(id),
            Step::Marker(id) => self.marker(id),
            Step::Borders(id) => self.shared_borders(id),
            Step::Repeats(id) => self.repeats(id),
            Step::Columns(id) => self.columns(id),
        }
    }

    /// Finds out in which order the content of a box is drawn.
    fn gather(&mut self, id: BoxId, layers: &mut Layers) {
        let own = &self.boxes.all[id];
        if own.marker.is_some() {
            layers.lines.push(Step::Marker(id));
        }
        match &own.kind {
            Kind::Inline(inline) => {
                layers.lines.push(Step::Lines(id));
                for (_, piece) in &inline.pieces {
                    match piece {
                        Piece::Float(id) | Piece::Absolute(id) => self.sort(*id, layers),
                        Piece::Box(id, _) if self.is_raised(*id, false) => {
                            self.sort(*id, layers);
                        }
                        Piece::Box(id, _) => self.hoist(*id, false, layers),
                        _ => {}
                    }
                }
                return;
            }
            Kind::Columns(_) => {
                layers.lines.push(Step::Columns(id));
                return;
            }
            Kind::Image(_) | Kind::Code(_) => return,
            _ => {}
        }
        let has_order = matches!(own.kind, Kind::Flex | Kind::Grid);
        for child in &own.children {
            match self.is_raised(*child, has_order) {
                true => self.raise(*child, has_order, layers),
                false => self.sort(*child, layers),
            }
        }
        if let Kind::Table(_) = own.kind {
            if self.trees[self.paged.places[id].tree][id].shared.is_some() {
                layers.blocks.push(Step::Borders(id));
            }
            if self.paged.repeats.iter().any(|own| own.table == id) {
                layers.lines.push(Step::Repeats(id));
            }
        }
    }

    /// Whether a box is drawn in front of or behind usual ones.
    fn is_raised(&self, id: BoxId, has_order: bool) -> bool {
        is_raised(self.style(id), has_order)
    }

    fn raise(&mut self, id: BoxId, has_order: bool, layers: &mut Layers) {
        if !self.hoisted.contains(&id) {
            let z = level(self.style(id), has_order).unwrap_or(0);
            layers.raised.push(Raised { z, id, cut: None });
            self.hoist(id, has_order, layers);
        }
    }

    /// Adds boxes in front or behind that are inside of one that is drawn as a whole, but does
    /// not keep them for itself.
    fn hoist(&mut self, id: BoxId, has_order: bool, layers: &mut Layers) {
        let is_raised = self.is_raised(id, has_order);
        let takes = match layers.takes {
            Takes::Nothing => return,
            Takes::Usual => !is_raised,
            Takes::All => true,
        };
        if !takes || is_context(self.style(id), has_order) {
            return;
        }
        let mut open = Vec::new();
        self.look_inside(id, is_raised, [None; 2], &mut open);
        while let Some(inside) = open.pop() {
            let Inside {
                id,
                has_order,
                mut is_kept,
                cuts,
            } = inside;
            let style = self.style(id);
            if self.is_raised(id, has_order) {
                let z = level(style, has_order).unwrap_or(0);
                let is_taken = match z {
                    0 => !is_kept,
                    _ => layers.takes == Takes::All,
                };
                if is_taken && self.hoisted.insert(id) {
                    let cut = cuts[usize::from(style.position == Position::Absolute)];
                    layers.raised.push(Raised { z, id, cut });
                }
                if z != 0 || layers.takes != Takes::All {
                    continue;
                }
                is_kept = true;
            }
            if !is_context(style, has_order) {
                self.look_inside(id, is_kept, cuts, &mut open);
            }
        }
    }

    /// Adds the boxes inside of one, the first one on top. `cuts` are those of the box itself.
    fn look_inside(
        &mut self,
        id: BoxId,
        is_kept: bool,
        cuts: [Option<usize>; 2],
        open: &mut Vec<Inside>,
    ) {
        let own = &self.boxes.all[id];
        let style = &own.style;
        let mut cut = cuts[usize::from(style.position == Position::Absolute)];
        if style.clips[0] || style.clips[1] {
            self.cuts.push((id, cut));
            cut = Some(self.cuts.len() - 1);
        }
        let cuts = match style.position {
            Position::Static => [cut, cuts[1]],
            _ => [cut; 2],
        };
        let has_order = matches!(own.kind, Kind::Flex | Kind::Grid);
        let mut add = |id: &BoxId| {
            open.push(Inside {
                id: *id,
                has_order,
                is_kept,
                cuts,
            });
        };
        match &own.kind {
            Kind::Inline(inline) => {
                for (_, piece) in inline.pieces.iter().rev() {
                    if let Piece::Float(id) | Piece::Absolute(id) | Piece::Box(id, _) = piece {
                        add(id);
                    }
                }
            }
            Kind::Columns(_) => {}
            _ => own.children.iter().rev().for_each(add),
        }
    }

    fn sort(&mut self, id: BoxId, layers: &mut Layers) {
        let style = self.style(id);
        if self.is_raised(id, false) {
            self.raise(id, false, layers);
        } else if style.float.is_floated() {
            layers.floats.push(id);
            self.hoist(id, false, layers);
        } else if style.clips[0] || style.clips[1] {
            layers.blocks.push(Step::Whole(id));
            self.hoist(id, false, layers);
        } else {
            layers.blocks.push(Step::Box(id));
            self.gather(id, layers);
            if style.outline.used() > 0.0 {
                layers.lines.push(Step::Outline(id));
            }
        }
    }

    /// Draws the background, border and shadow of a box, or the image that it is.
    fn decorate(&mut self, id: BoxId) {
        let own = &self.boxes.all[id];
        let style = self.style(id);
        let Some(mut frame) = self.frame(id) else {
            return;
        };
        self.note(own.element, frame.y);
        if !style.text.visible {
            return;
        }
        let has_more = !style.shadows.is_empty() || matches!(own.kind, Kind::Table(_));
        if !has_more && self.is_elsewhere(frame.y, frame.y + f64::from(frame.height)) {
            return;
        }
        let node = &self.trees[self.paged.places[id].tree][id];
        let table = match &own.kind {
            Kind::Table(table) => {
                // The caption is outside of the border.
                if let Some(grid) = &node.grid {
                    let grown = frame.height - node.layout.size.height;
                    frame.y += f64::from(grid.area[0]);
                    frame.height = grid.area[1] + grown;
                }
                Some(table)
            }
            _ => None,
        };
        let is_cell = own.style.display == crate::css::style::Display::TableCell;
        if is_cell && style.text.hides_empty_cells && own.children.is_empty() {
            return;
        }
        let layout = &node.layout;
        let borders = match node.shared.is_some() || is_cell && style.text.border_collapse {
            // They are drawn once for all cells.
            true => {
                [Border {
                    width: 0.0,
                    ..Border::NONE
                }; 4]
            }
            false => style.border,
        };
        let radii = radii(style, frame);
        self.shadows(style, frame, radii, false);
        let sides = |own: &taffy::Rect<f32>| [own.top, own.right, own.bottom, own.left];
        let widths = borders.map(Border::used);
        let padding = sides(&layout.padding);
        self.background(style, frame, radii, widths, padding);
        self.shadows(style, frame, radii, true);
        if let Some(table) = table {
            self.table_backgrounds(id, table);
        }
        self.borders(style, borders, frame, radii);
        let around = [0, 1, 2, 3].map(|side| widths[side] + padding[side]);
        let inner = frame.inset(around);
        let draw = |this: &mut Self| match &own.kind {
            Kind::Image(image) => {
                let radii = inner_radii(radii, around);
                this.image(&image.content, image.size, style, inner, radii);
            }
            Kind::Code(code) => this.code(code, inner),
            _ => {}
        };
        match (&own.kind, own.element) {
            (Kind::Image(_) | Kind::Code(_), Some(id)) => {
                self.tagged(Origin::new(id, Slot::Own), 0, draw);
            }
            _ => draw(self),
        }
        self.link(own.element, frame);
    }

    /// Remembers where an element is that is a heading, has a name for links, or that the
    /// content of the pages depends on.
    fn note(&mut self, element: Option<NodeId>, y: f64) {
        let Some(element) = element.filter(|_| !matches!(self.pass, Pass::Pages(_))) else {
            return;
        };
        let document = self.shared.document;
        let is_heading = || {
            let name = document.html_name(element);
            name.is_some_and(|name| matches!(&**name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"))
        };
        let has = |name: &str| document.attribute(element, name).is_some();
        if !(self.noted.contains(&element) || has("id") || has("name") || is_heading()) {
            return;
        }
        if self.repeat.is_some() || self.shared.positions.contains_key(&element) {
            return;
        }
        if let Some(slice) = self.slices(y, y).first() {
            let at = (y + slice.dy) as f32;
            self.shared.positions.insert(element, (slice.spot.0, at));
        }
    }

    /// Where the address of a link leads.
    fn target(&mut self, id: NodeId) -> Option<Arc<LinkTarget>> {
        let name = self.shared.document.html_name(id)?;
        if !matches!(&**name, "a" | "area") {
            return None;
        }
        let address = self.shared.document.attribute(id, "href")?.trim();
        if let Some(name) = address.strip_prefix('#') {
            let own = self
                .shared
                .assets
                .element_named(self.shared.document, name)?;
            return Some(Arc::new(LinkTarget::Bookmark(format!("{own}"))));
        }
        if leads_somewhere(address) {
            return Some(Arc::new(LinkTarget::Uri(address.to_owned())));
        }
        // Relative ones lead nowhere from a PDF file, and scripts never run.
        if !address.is_empty() {
            let message = "links to other addresses than `http`, `https`, `mailto`, `tel` and \
                           places in the document do not lead anywhere";
            self.report("html.link", message);
        }
        None
    }

    fn report(&mut self, code: &'static str, message: &str) {
        if let Pass::Pages(_) = self.pass {
            return;
        }
        self.shared
            .diagnostics
            .report(DiagnosticKind::Unsupported, code, message);
    }

    fn shadows(&mut self, style: &Style, frame: Frame, radii: [[f32; 2]; 4], is_inside: bool) {
        for shadow in style
            .shadows
            .iter()
            .rev()
            .filter(|own| own.is_inside == is_inside)
        {
            let color = style.ink(shadow.color);
            if !color.is_visible() {
                continue;
            }
            let [dx, dy] = shadow.offset;
            let grow = if is_inside {
                -shadow.spread
            } else {
                shadow.spread
            };
            let mut copy = Frame {
                x: frame.x + dx - grow,
                y: frame.y + f64::from(dy - grow),
                width: frame.width + 2.0 * grow,
                height: frame.height + 2.0 * grow,
            };
            if copy.width <= 0.0 || copy.height <= 0.0 {
                if !is_inside {
                    continue;
                }
                (copy.width, copy.height) = (copy.width.max(0.01), copy.height.max(0.01));
            }
            let own_radii = radii.map(|radius| {
                radius.map(|side| {
                    if side > 0.0 {
                        (side + grow).max(0.0)
                    } else {
                        0.0
                    }
                })
            });
            let blur = shadow.blur;
            let reach = blur + grow.abs() + dx.abs().max(dy.abs()) + 2.0;
            let around = Frame {
                x: frame.x - reach,
                y: frame.y - f64::from(reach),
                width: frame.width + 2.0 * reach,
                height: frame.height + 2.0 * reach,
            };
            let mut budget = *self.shared.budget;
            let fonts = self.shared.fonts;
            let mut is_sharp = false;
            self.draw(around, |area| {
                let at = |own: Frame| {
                    let dy = (own.y - around.y) as f32;
                    self::area(
                        area.x / TWIPS + own.x - around.x,
                        area.y / TWIPS + dy,
                        own.width,
                        own.height,
                    )
                };
                let (place, copy_place) = (at(frame), at(copy));
                let size = [copy.width, copy.height];
                let path: Vec<_> = match is_inside {
                    false => rounded(size, own_radii),
                    // Everything but the inside, which throws the shadow.
                    true => ring(area, copy_place, size, own_radii),
                };
                let shape = Outline {
                    path: path.into(),
                    fill: Some(Fill {
                        opacity: if blur > 0.0 { 1.0 } else { color.opacity },
                        ..color.rgb.into()
                    }),
                    stroke: None,
                };
                let shape_area = if is_inside { area } else { copy_place };
                let mut items = vec![Item::Path(shape_area, Box::new(shape))];
                if blur > 0.0 {
                    let halo = Halo {
                        color: color.rgb,
                        opacity: color.opacity,
                        offset: [Twips(0); 2],
                        scale: [1.0; 2],
                        skew: [0.0; 2],
                        origin: [0.5; 2],
                        spread: Twips(0),
                        blur: Twips((blur * TWIPS) as i32),
                    };
                    let left = budget;
                    let set = &fonts.borrow().set;
                    add_halos(
                        &mut items,
                        Some(shape_area),
                        &[halo],
                        false,
                        set,
                        &mut budget,
                    );
                    is_sharp |= left == budget;
                    items.truncate(1);
                }
                // It never shows under the box itself.
                let clip = match is_inside {
                    true => (place, rounded([frame.width, frame.height], radii)),
                    false => {
                        let size = [frame.width, frame.height];
                        (area, ring(area, place, size, radii))
                    }
                };
                vec![Item::Group(Group {
                    transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    clip: Some((clip.0, clip.1.into())),
                    opacity: 1.0,
                    items,
                })]
            });
            *self.shared.budget = budget;
        }
    }

    fn background(
        &mut self,
        style: &Style,
        frame: Frame,
        radii: [[f32; 2]; 4],
        borders: [f32; 4],
        padding: [f32; 4],
    ) {
        let part = |part: BoxPart| match part {
            BoxPart::Border => [0.0; 4],
            BoxPart::Padding => borders,
            BoxPart::Content => [0, 1, 2, 3].map(|side| borders[side] + padding[side]),
        };
        let inset = part(style.background_clip);
        let clip = frame.inset(inset);
        let clip_radii = inner_radii(radii, inset);
        let color = style.ink(style.background_color);
        self.fill(clip, clip_radii, color);
        let origin = frame.inset(part(style.background_origin));
        // Images that nobody sees below a border need no copies there.
        let is_hidden = style.background_clip == BoxPart::Border
            && (0..4).all(|side| {
                let own = &style.border[side];
                own.style == LineStyle::Solid && style.ink(own.color).opacity >= 1.0
            });
        let hidden = borders.map(|width| if is_hidden { width } else { 0.0 });
        let clip = clip.inset(hidden);
        let clip_radii = inner_radii(clip_radii, hidden);
        for own in style.backgrounds.iter().rev() {
            self.background_image(style, own, origin, clip, clip_radii);
        }
    }

    /// Fills a frame with one colour.
    fn fill(&mut self, frame: Frame, radii: [[f32; 2]; 4], color: Color) {
        if !color.is_visible() || frame.width <= 0.0 || frame.height <= 0.0 {
            return;
        }
        let is_plain = radii == [[0.0; 2]; 4];
        if is_plain && color.opacity >= 1.0 {
            // Cut off by numbers, which keeps the page simple.
            let end = frame.y + f64::from(frame.height);
            for slice in self.slices(frame.y, end) {
                let [top, bottom] = slice.seen;
                let y = ((frame.y + slice.dy) as f32).max(top);
                let end = ((end + slice.dy) as f32).min(bottom);
                if end > y {
                    let area = area(frame.x + slice.dx as f32, y, frame.width, end - y);
                    self.emit(slice.spot, Item::Rect(area, color.rgb));
                }
            }
            return;
        }
        let path: Arc<[PathCommand]> = rounded([frame.width, frame.height], radii).into();
        self.draw(frame, |area| {
            vec![Item::Path(
                area,
                Box::new(Outline {
                    path: path.clone(),
                    fill: Some(Fill {
                        opacity: color.opacity,
                        ..color.rgb.into()
                    }),
                    stroke: None,
                }),
            )]
        });
    }

    fn background_image(
        &mut self,
        style: &Style,
        own: &Background,
        origin: Frame,
        clip: Frame,
        radii: [[f32; 2]; 4],
    ) {
        let Some(image) = &own.image else { return };
        let loaded = match image {
            Image::Address(address) => match self.shared.assets.image(address) {
                Some(loaded) => Some(loaded),
                None => return,
            },
            Image::Gradient(_) => None,
        };
        let room = [origin.width, origin.height];
        let natural = loaded.as_ref().map(|own| own.size);
        let ratio = loaded.as_ref().and_then(|own| own.ratio);
        let size = background_size(own.size, room, natural, ratio);
        if size.iter().chain(&room).any(|side| *side <= 0.0) || clip.width <= 0.0 {
            return;
        }
        let at = [0, 1].map(|axis| own.position[axis].at(room[axis] - size[axis]));
        // Copies that touch the box.
        let starts = |axis: usize, start: f32, end: f32| -> Vec<f32> {
            if !own.repeats[axis] {
                return vec![at[axis]];
            }
            let first = ((start - at[axis]) / size[axis]).floor() as i64;
            let last = ((end - at[axis]) / size[axis]).ceil() as i64;
            let count = (last - first).clamp(1, MAX_TILES as i64);
            (first..first + count)
                .map(|i| at[axis] + i as f32 * size[axis])
                .collect()
        };
        let left = clip.x - origin.x;
        let top = (clip.y - origin.y) as f32;
        let columns = starts(0, left, left + clip.width);
        let rows = starts(1, top, top + clip.height);
        if columns.len() * rows.len() > MAX_TILES {
            let message = "a background image that is repeated too often was left out";
            return self.report("html.background", message);
        }
        let mut places = Vec::with_capacity(columns.len() * rows.len());
        for y in &rows {
            for x in &columns {
                places.push(Frame {
                    x: origin.x + x,
                    y: origin.y + f64::from(*y),
                    width: size[0],
                    height: size[1],
                });
            }
        }
        let covers = matches!(places[..], [own] if radii == [[0.0; 2]; 4]
            && own.x >= clip.x - 0.01
            && own.y >= clip.y - 0.01
            && own.x + own.width <= clip.x + clip.width + 0.01
            && own.y + f64::from(own.height) <= clip.y + f64::from(clip.height) + 0.01);
        let items = self.collect(|this| {
            for place in places {
                match (image, &loaded) {
                    (Image::Gradient(gradient), _) => this.gradient(style, gradient, place),
                    (_, Some(loaded)) => this.picture(&loaded.content, place),
                    _ => {}
                }
            }
        });
        match covers {
            true => {
                for (spot, items) in items {
                    items.into_iter().for_each(|item| self.emit(spot, item));
                }
            }
            false => self.clipped(items, clip, radii),
        }
    }

    fn gradient(&mut self, style: &Style, own: &Gradient, frame: Frame) {
        let [width, height] = [frame.width, frame.height];
        let degrees = match own.shape {
            GradientShape::Angle(degrees) => degrees,
            GradientShape::Towards([x, y]) => {
                // The middle colour goes through the other two corners.
                let (x, y) = (f32::from(x) * height, f32::from(y) * width);
                x.atan2(-y).to_degrees()
            }
            GradientShape::Around {
                center,
                is_circle,
                reach,
            } => {
                let center = [center[0].at(width), center[1].at(height)];
                let radii = radii_of(reach, is_circle, center, [width, height]);
                return self.around(style, own, frame, center, radii);
            }
            GradientShape::Turning { center, from } => {
                let center = [center[0].at(width), center[1].at(height)];
                return self.turning(style, own, frame, center, from);
            }
        };
        let (sin, cos) = degrees.to_radians().sin_cos();
        let length = (width * sin.abs() + height * cos.abs()).max(0.001);
        let fill = Fill {
            paint: Paint::Gradient(Shading {
                stops: stops(style, own, length, 1.0),
                shape: ShadingShape::Linear(degrees - 90.0),
            }),
            opacity: 1.0,
            even_odd: false,
        };
        self.draw(frame, |area| {
            vec![Item::Path(
                area,
                Box::new(Outline {
                    path: rectangle(),
                    fill: Some(fill.clone()),
                    stroke: None,
                }),
            )]
        });
    }

    /// Draws a gradient outwards from a point, whose last colour is on an ellipse.
    fn around(
        &mut self,
        style: &Style,
        own: &Gradient,
        frame: Frame,
        center: [f32; 2],
        radii: [f32; 2],
    ) {
        // The ellipse is a circle in a space that is lower or higher.
        let factor = radii[1] / radii[0];
        // That space includes the point, which can be outside of the box.
        let [x, y] = [center[0], center[1] / factor];
        let [width, height] = [frame.width, frame.height / factor];
        let (left, right) = (x.min(0.0), x.max(width));
        let (top, bottom) = (y.min(0.0), y.max(height));
        let size = [right - left, bottom - top];
        let far = (x - left).max(right - x).hypot((y - top).max(bottom - y));
        if !far.is_finite() || size.iter().any(|side| *side <= 0.0) {
            return;
        }
        let share = |[x, y]: [f32; 2]| [(x - left) / size[0], (y - top) / size[1]];
        let path: Arc<[PathCommand]> = [
            PathCommand::Move(share([0.0, 0.0])),
            PathCommand::Line(share([width, 0.0])),
            PathCommand::Line(share([width, height])),
            PathCommand::Line(share([0.0, height])),
            PathCommand::Close,
            // The colours are placed in the box of the whole outline.
            PathCommand::Move(share([x, y])),
            PathCommand::Line(share([x, y])),
            PathCommand::Close,
        ]
        .into();
        let outline = Outline {
            path,
            fill: Some(Fill {
                paint: Paint::Gradient(Shading {
                    stops: stops(style, own, radii[0], radii[0] / far),
                    shape: ShadingShape::Radial(share([x, y])),
                }),
                opacity: 1.0,
                even_odd: false,
            }),
            stroke: None,
        };
        self.draw(frame, |area| {
            let space = Area {
                x: area.x + left * TWIPS,
                y: area.y + top * TWIPS,
                width: size[0] * TWIPS,
                height: size[1] * TWIPS,
            };
            vec![Item::Group(Group {
                transform: [1.0, 0.0, 0.0, factor, 0.0, area.y * (1.0 - factor)],
                clip: None,
                opacity: 1.0,
                items: vec![Item::Path(space, Box::new(outline.clone()))],
            })]
        });
    }

    /// Draws a gradient that turns around a point, as slices with one colour each.
    fn turning(
        &mut self,
        style: &Style,
        own: &Gradient,
        frame: Frame,
        center: [f32; 2],
        from: f32,
    ) {
        /// Slices of a whole turn whose colour changes.
        const SLICES: f32 = 240.0;
        let stops = stops(style, own, 1.0, 1.0);
        let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
            return;
        };
        let start = GradientStop {
            position: 0.0,
            ..*first
        };
        let end = GradientStop {
            position: 1.0,
            ..*last
        };
        let all: Vec<_> = [start]
            .into_iter()
            .chain(stops.iter().copied())
            .chain([end])
            .collect();
        let mut slices: Vec<([f32; 2], Color)> = Vec::new();
        for pair in all.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let share = b.position - a.position;
            if share <= 0.0 {
                continue;
            }
            let is_plain = a.color == b.color && a.opacity == b.opacity;
            // A slice is never wider than a quarter.
            let count = if is_plain {
                share * 4.0
            } else {
                share * SLICES
            };
            let count = count.ceil().max(1.0);
            for index in 0..count as usize {
                let at = |index: f32| a.position + share * index / count;
                let middle = (index as f32 + 0.5) / count;
                let mix = |a: f32, b: f32| a + (b - a) * middle;
                let part = |a: u8, b: u8| mix(f32::from(a), f32::from(b)).round() as u8;
                let color = Color {
                    rgb: Rgb(
                        part(a.color.0, b.color.0),
                        part(a.color.1, b.color.1),
                        part(a.color.2, b.color.2),
                    ),
                    opacity: mix(a.opacity, b.opacity),
                };
                slices.push(([at(index as f32), at(index as f32 + 1.0)], color));
            }
        }
        let count = slices.len();
        for (index, ([start, end], color)) in slices.into_iter().enumerate() {
            if !color.is_visible() {
                continue;
            }
            // Each goes on below the next ones, so that no gap shows between them.
            let is_below = index + 1 < count && color.opacity >= 1.0;
            let end = if is_below {
                end.max((start + 0.25).min(1.0))
            } else {
                end
            };
            let angles = [start, end].map(|at| (from + at * 360.0).to_radians());
            let points = slice([frame.width, frame.height], center, angles);
            self.polygon(frame, &points, color);
        }
    }

    /// Fills an area between points, whose places are relative to a frame.
    fn polygon(&mut self, frame: Frame, points: &[[f32; 2]], color: Color) {
        if points.len() < 3 {
            return;
        }
        let share = |[x, y]: [f32; 2]| [x / frame.width.max(0.001), y / frame.height.max(0.001)];
        let steps = points.iter().enumerate().map(|(index, point)| match index {
            0 => PathCommand::Move(share(*point)),
            _ => PathCommand::Line(share(*point)),
        });
        let path: Arc<[PathCommand]> = steps.chain([PathCommand::Close]).collect();
        let outline = Outline {
            path,
            fill: Some(Fill {
                opacity: color.opacity,
                ..color.rgb.into()
            }),
            stroke: None,
        };
        self.draw(frame, |area| {
            vec![Item::Path(area, Box::new(outline.clone()))]
        });
    }

    fn picture(&mut self, content: &LoadedContent, frame: Frame) {
        self.draw(frame, |area| {
            vec![match content {
                LoadedContent::Picture(picture) => Item::Image(area, picture.clone()),
                LoadedContent::Page(file) => Item::PdfPage(area, file.clone(), 0),
            }]
        });
    }

    fn image(
        &mut self,
        content: &LoadedContent,
        natural: [Option<f32>; 2],
        style: &Style,
        frame: Frame,
        radii: [[f32; 2]; 4],
    ) {
        if frame.width <= 0.0 || frame.height <= 0.0 {
            return;
        }
        let own = [
            natural[0].unwrap_or(frame.width).max(0.01),
            natural[1].unwrap_or(frame.height).max(0.01),
        ];
        let scales = [frame.width / own[0], frame.height / own[1]];
        let contain = scales[0].min(scales[1]);
        let size = match style.object_fit {
            ObjectFit::Fill => [frame.width, frame.height],
            ObjectFit::Contain => own.map(|side| side * contain),
            ObjectFit::Cover => own.map(|side| side * scales[0].max(scales[1])),
            ObjectFit::None => own,
            ObjectFit::ScaleDown => own.map(|side| side * contain.min(1.0)),
        };
        let at = [
            style.object_position[0].at(frame.width - size[0]),
            style.object_position[1].at(frame.height - size[1]),
        ];
        let place = Frame {
            x: frame.x + at[0],
            y: frame.y + f64::from(at[1]),
            width: size[0],
            height: size[1],
        };
        let is_over = size[0] > frame.width + 0.01 || size[1] > frame.height + 0.01;
        if radii == [[0.0; 2]; 4] && !is_over {
            return self.picture(content, place);
        }
        let items = self.collect(|this| this.picture(content, place));
        self.clipped(items, frame, radii);
    }

    /// Draws a QR code or barcode as large as its box.
    fn code(&mut self, code: &foliarch_pdf::document::Code, frame: Frame) {
        let points = [frame.width, frame.height].map(|side| side * 0.75);
        let own = code.clone().width(points[0]).height(points[1]);
        let canvas = match own.canvas(points) {
            Ok(canvas) => canvas,
            Err(error) => {
                let message = format!("a code was left out: {error}");
                return self.report("html.code", &message);
            }
        };
        let [width, height] = canvas.size.map(|side| side / 0.75);
        let inner = Frame {
            x: frame.x + (frame.width - width) / 2.0,
            y: frame.y + f64::from((frame.height - height) / 2.0),
            width,
            height,
        };
        for item in &canvas.items {
            match item {
                CanvasItem::Path { path, fill, .. } => {
                    let [w, h] = canvas.size;
                    let scale = |[x, y]: [f32; 2]| [x / w, y / h];
                    let path: Arc<[PathCommand]> =
                        path.iter().map(|own| mapped(own, scale)).collect();
                    self.draw(inner, |area| {
                        vec![Item::Path(
                            area,
                            Box::new(Outline {
                                path: path.clone(),
                                fill: fill.clone(),
                                stroke: None,
                            }),
                        )]
                    });
                }
                CanvasItem::Label(label) => {
                    let size = label.size / 0.75;
                    let mut fonts = self.shared.fonts.borrow_mut();
                    let Some((font, _)) = fonts.set.family("Arial", 400, false) else {
                        continue;
                    };
                    let style = Style::initial();
                    let word = fonts.word(font, &label.text, &style.text, false);
                    drop(fonts);
                    let color = match &label.props.color {
                        Some(foliarch_core::word::Color::Rgb(color)) => *color,
                        _ => Rgb(0, 0, 0),
                    };
                    let [x, y] = label.position.map(|own| own / 0.75);
                    let run = GlyphRun {
                        font,
                        size: size * TWIPS,
                        color,
                        x: (inner.x + x - word.width * size / 2.0) * TWIPS,
                        y: 0.0,
                        text: label.text.as_str().into(),
                        glyphs: word.glyphs.clone(),
                        upright: false,
                        stretch: 1.0,
                        mode: TextMode::Filled,
                    };
                    self.text(run, inner.y + f64::from(y), 1.0);
                }
                _ => {}
            }
        }
    }

    /// Adds glyphs whose baseline is at a place of the strip.
    fn text(&mut self, run: GlyphRun, baseline: f64, opacity: f32) {
        let Some(slice) = self.slices(baseline, baseline).first().copied() else {
            return;
        };
        let run = GlyphRun {
            x: run.x + slice.dx as f32 * TWIPS,
            y: (baseline + slice.dy) as f32 * TWIPS,
            ..run
        };
        let item = Item::Text(run);
        let item = match opacity < 1.0 {
            true => Item::Group(Group {
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                clip: None,
                opacity,
                items: vec![item],
            }),
            false => item,
        };
        self.emit(slice.spot, item);
    }

    fn borders(&mut self, style: &Style, borders: [Border; 4], frame: Frame, radii: [[f32; 2]; 4]) {
        let widths = borders.map(Border::used);
        if widths == [0.0; 4] {
            return;
        }
        let colors = borders.map(|own| style.ink(own.color));
        let has_radius = radii != [[0.0; 2]; 4];
        let seen = [0, 1, 2, 3].map(|side| widths[side] > 0.0 && colors[side].is_visible());
        let first = borders[0];
        let is_same = borders
            .iter()
            .all(|own| own.style == first.style && own.width == first.width)
            && colors.iter().all(|color| *color == colors[0]);
        let solid = |own: LineStyle| matches!(own, LineStyle::Solid | LineStyle::Wavy);
        if is_same && solid(first.style) {
            if seen[0] {
                self.ring(frame, radii, widths, colors[0]);
            }
            return;
        }
        if is_same && first.style == LineStyle::Double && first.width >= 3.0 {
            let third = (first.width / 3.0).round().max(1.0);
            self.ring(frame, radii, [third; 4], colors[0]);
            let inset = [first.width - third; 4];
            self.ring(
                frame.inset(inset),
                inner_radii(radii, inset),
                [third; 4],
                colors[0],
            );
            return;
        }
        if is_same && has_radius && matches!(first.style, LineStyle::Dashed | LineStyle::Dotted) {
            let half = [first.width / 2.0; 4];
            let inner = frame.inset(half);
            let path = rounded([inner.width, inner.height], inner_radii(radii, half));
            let length = 2.0 * (inner.width + inner.height);
            let stroke = dashed(first, colors[0], length);
            return self.stroke(inner, path, stroke);
        }
        let draw = |this: &mut Self| {
            for (side, _) in seen.iter().enumerate().filter(|(_, seen)| **seen) {
                this.border_side(borders, colors, frame, side, has_radius);
            }
        };
        if !has_radius {
            return draw(self);
        }
        // Straight sides that are cut to the round form of the border.
        let items = self.collect(draw);
        let slices = self.slices(frame.y, frame.y + f64::from(frame.height));
        for (spot, items) in items {
            let Some(slice) = slices.iter().find(|slice| slice.spot == spot) else {
                continue;
            };
            let y = (frame.y + slice.dy) as f32;
            let place = area(frame.x + slice.dx as f32, y, frame.width, frame.height);
            let path = ring_path(frame, radii, widths);
            let group = Group {
                transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                clip: Some((place, path.into())),
                opacity: 1.0,
                items,
            };
            self.emit(spot, Item::Group(group));
        }
    }

    /// Fills the space between a frame and the one inside of its border.
    fn ring(&mut self, frame: Frame, radii: [[f32; 2]; 4], widths: [f32; 4], color: Color) {
        if radii == [[0.0; 2]; 4] {
            let [top, right, bottom, left] = widths;
            let middle = frame.height - top - bottom;
            let end = frame.y + f64::from(frame.height - bottom);
            let y = frame.y + f64::from(top);
            let parts = [
                (frame.x, frame.y, frame.width, top.min(frame.height)),
                (frame.x, end, frame.width, bottom),
                (frame.x, y, left, middle),
                (frame.x + frame.width - right, y, right, middle),
            ];
            for (x, y, width, height) in parts {
                let part = Frame {
                    x,
                    y,
                    width,
                    height,
                };
                self.fill(part, radii, color);
            }
            return;
        }
        let path: Arc<[PathCommand]> = ring_path(frame, radii, widths).into();
        self.draw(frame, |area| {
            vec![Item::Path(
                area,
                Box::new(Outline {
                    path: path.clone(),
                    fill: Some(Fill {
                        opacity: color.opacity,
                        ..color.rgb.into()
                    }),
                    stroke: None,
                }),
            )]
        });
    }

    /// Draws one side of a border: top, right, bottom or left.
    fn border_side(
        &mut self,
        borders: [Border; 4],
        colors: [Color; 4],
        frame: Frame,
        side: usize,
        has_radius: bool,
    ) {
        let widths = borders.map(Border::used);
        let (border, color, width) = (borders[side], colors[side], widths[side]);
        let is_across = side.is_multiple_of(2);
        let (w, h) = (frame.width, frame.height);
        // The side as a frame of its own.
        let own = match side {
            0 => Frame {
                height: width,
                ..frame
            },
            1 => Frame {
                x: frame.x + w - width,
                width,
                ..frame
            },
            2 => Frame {
                y: frame.y + f64::from(h - width),
                height: width,
                ..frame
            },
            _ => Frame { width, ..frame },
        };
        let is_first = matches!(side, 0 | 3);
        match border.style {
            LineStyle::Dashed | LineStyle::Dotted if !has_radius => {
                let length = if is_across { w } else { h };
                let stroke = dashed(border, color, length);
                return self.straight(own, is_across, stroke);
            }
            _ => {}
        }
        // Lines from the outside of the border to its inside, as parts of its width.
        let bands = match border.style {
            LineStyle::Double if width >= 3.0 => {
                let line = (width / 3.0).round().max(1.0) / width;
                vec![([0.0, line], color), ([1.0 - line, 1.0], color)]
            }
            LineStyle::Groove | LineStyle::Ridge if width >= 2.0 => {
                let is_groove = border.style == LineStyle::Groove;
                let outer = color.shaded(is_first == is_groove);
                let inner = color.shaded(is_first != is_groove);
                vec![([0.0, 0.5], outer), ([0.5, 1.0], inner)]
            }
            LineStyle::Inset => vec![([0.0, 1.0], color.shaded(is_first))],
            LineStyle::Outset => vec![([0.0, 1.0], color.shaded(!is_first))],
            _ => vec![([0.0, 1.0], color)],
        };
        let next = [(side + 1) % 4, (side + 3) % 4];
        let is_straight = next.iter().all(|side| widths[*side] == 0.0);
        for ([from, to], color) in bands {
            if is_straight {
                let before = f64::from(from * width);
                let line = match side {
                    0 => own.y + before,
                    2 => own.y + f64::from((1.0 - to) * width),
                    _ => own.y,
                };
                let thickness = (to - from) * width;
                let frame = match is_across {
                    true => Frame {
                        y: line,
                        height: thickness,
                        ..own
                    },
                    false => Frame {
                        x: own.x + width * if side == 3 { from } else { 1.0 - to },
                        width: thickness,
                        ..own
                    },
                };
                self.fill(frame, [[0.0; 2]; 4], color);
                continue;
            }
            // Sides of different colours meet in a slanted line.
            let corners = |part: f32| {
                let [top, right, bottom, left] = widths.map(|width| width * part);
                [
                    [left, top],
                    [w - right, top],
                    [w - right, h - bottom],
                    [left, h - bottom],
                ]
            };
            let (outer, inner) = (corners(from), corners(to));
            let end = (side + 1) % 4;
            self.polygon(
                frame,
                &[outer[side], outer[end], inner[end], inner[side]],
                color,
            );
        }
    }

    /// Draws a line through the middle of a frame.
    fn straight(&mut self, frame: Frame, is_across: bool, stroke: Stroke) {
        let half = |side: f32| side / 2.0;
        let inset = stroke.cap == LineCap::Round;
        let (line, end) = match is_across {
            true => {
                let edge = if inset { half(frame.height) } else { 0.0 };
                let line = Frame {
                    x: frame.x + edge,
                    y: frame.y + f64::from(half(frame.height)),
                    width: (frame.width - 2.0 * edge).max(0.01),
                    height: 0.001,
                };
                (line, [1.0, 0.0])
            }
            false => {
                let edge = if inset { half(frame.width) } else { 0.0 };
                let line = Frame {
                    x: frame.x + half(frame.width),
                    y: frame.y + f64::from(edge),
                    width: 0.001,
                    height: (frame.height - 2.0 * edge).max(0.01),
                };
                (line, [0.0, 1.0])
            }
        };
        let path = vec![PathCommand::Move([0.0; 2]), PathCommand::Line(end)];
        self.stroke(line, path, stroke);
    }

    fn stroke(&mut self, frame: Frame, path: Vec<PathCommand>, stroke: Stroke) {
        let path: Arc<[PathCommand]> = path.into();
        self.draw(frame, |area| {
            vec![Item::Path(
                area,
                Box::new(Outline {
                    path: path.clone(),
                    fill: None,
                    stroke: Some(stroke),
                }),
            )]
        });
    }

    fn outline(&mut self, id: BoxId) {
        let style = self.style(id);
        let (Some(frame), true) = (self.frame(id), Style::draws(style.outline.style)) else {
            return;
        };
        self.outline_around(style, frame);
    }

    fn outline_around(&mut self, style: &Style, frame: Frame) {
        let width = style.outline.used();
        if width <= 0.0 || !style.text.visible {
            return;
        }
        let frame = frame.inset([-(width + style.outline_offset); 4]);
        let radii = [[0.0; 2]; 4];
        self.borders(style, [style.outline; 4], frame, radii);
    }

    /// Backgrounds of the columns and rows of a table.
    fn table_backgrounds(&mut self, id: BoxId, table: &Table) {
        let node = &self.trees[self.paged.places[id].tree][id];
        let (Some(grid), Some(rows)) = (&node.grid, self.paged.rows.get(&id)) else {
            return;
        };
        let has_background = |style: &Style| {
            style.background_color.is_none_or(Color::is_visible) || !style.backgrounds.is_empty()
        };
        let x = self.paged.places[id].x;
        let all = 0..rows.len();
        for (index, style) in table.columns.iter().enumerate() {
            let Some([left, width]) = grid.columns.get(index) else {
                break;
            };
            if has_background(style) {
                for [top, height] in rows {
                    let frame = Frame {
                        x: x + left,
                        y: *top,
                        width: *width,
                        height: *height as f32,
                    };
                    self.background(style, frame, [[0.0; 2]; 4], [0.0; 4], [0.0; 4]);
                }
            }
        }
        for group in &table.groups {
            self.note(
                group.element,
                rows.get(group.rows[0]).map_or(0.0, |row| row[0]),
            );
            if has_background(&group.style) {
                for row in group.rows[0]..group.rows[1] {
                    self.row_background(id, table, row, &group.style);
                }
            }
        }
        for row in all {
            self.note(table.rows[row].element, rows[row][0]);
            if has_background(&table.rows[row].style) && table.rows[row].style.text.visible {
                self.row_background(id, table, row, &table.rows[row].style);
            }
        }
    }

    fn row_background(&mut self, id: BoxId, table: &Table, row: usize, style: &Style) {
        let is_shared = style.text.border_collapse || style.text.border_spacing[0] == 0.0;
        let rows = &self.paged.rows[&id];
        let [top, height] = rows[row];
        let cells = table.row_cells(row);
        if cells.is_empty() || cells.len() > 1 && self.is_elsewhere(top, top + height) {
            return;
        }
        let frames: Vec<Frame> = cells
            .iter()
            .filter_map(|cell| self.frame(cell.index))
            .collect();
        let mut whole: Option<Frame> = None;
        for own in frames {
            let own = Frame {
                y: top,
                height: match cells.len() {
                    1 => own.height,
                    _ => (height as f32).max(own.height.min(height as f32)),
                },
                ..own
            };
            match &mut whole {
                Some(all) if is_shared => {
                    let end = (all.x + all.width).max(own.x + own.width);
                    all.x = all.x.min(own.x);
                    all.width = end - all.x;
                }
                _ => {
                    if let Some(all) = whole.replace(own) {
                        self.background(style, all, [[0.0; 2]; 4], [0.0; 4], [0.0; 4]);
                    }
                }
            }
        }
        if let Some(all) = whole {
            self.background(style, all, [[0.0; 2]; 4], [0.0; 4], [0.0; 4]);
        }
    }

    /// Lines that the cells of a table share.
    fn shared_borders(&mut self, id: BoxId) {
        let count = self.paged.rows.get(&id).map_or(0, Vec::len);
        self.row_borders(id, [0, count]);
    }

    fn row_borders(&mut self, id: BoxId, [start, end]: [usize; 2]) {
        let node = &self.trees[self.paged.places[id].tree][id];
        let (Some(shared), Some(grid)) = (&node.shared, &node.grid) else {
            return;
        };
        let rows = &self.paged.rows[&id];
        let columns = grid.columns.len();
        if start >= end || rows.is_empty() || columns == 0 {
            return;
        }
        let x = self.paged.places[id].x;
        let is_rtl = self.style(id).text.rtl;
        let draw = |this: &mut Self, own: Border, frame: Frame, is_across: bool| {
            let width = own.used();
            let color = own.color.unwrap_or(Color::BLACK);
            if width <= 0.0 || !color.is_visible() {
                return;
            }
            match own.style {
                LineStyle::Dashed | LineStyle::Dotted => {
                    let length = if is_across { frame.width } else { frame.height };
                    this.straight(frame, is_across, dashed(own, color, length));
                }
                LineStyle::Double if width >= 3.0 => {
                    let third = (width / 3.0).round().max(1.0);
                    for at in [0.0, width - third] {
                        let line = match is_across {
                            true => Frame {
                                y: frame.y + f64::from(at),
                                height: third,
                                ..frame
                            },
                            false => Frame {
                                x: frame.x + at,
                                width: third,
                                ..frame
                            },
                        };
                        this.fill(line, [[0.0; 2]; 4], color);
                    }
                }
                _ => this.fill(frame, [[0.0; 2]; 4], color),
            }
        };
        // Equal lines next to each other are one, so that dashes go on.
        for row in start..=end {
            let [first, last] = [row.max(1) - 1, row.min(rows.len() - 1)].map(|row| rows[row]);
            if self.is_elsewhere(first[0] - LINE_REACH, last[0] + last[1] + LINE_REACH) {
                continue;
            }
            let mut column = 0;
            while column < columns {
                let own = shared.above(row, column);
                let from = column;
                while column < columns && shared.above(row, column) == own {
                    column += 1;
                }
                let width = own.used();
                let (first, last) = (grid.columns[from], grid.columns[column - 1]);
                let left = first[0].min(last[0]);
                let right = (first[0] + first[1]).max(last[0] + last[1]);
                // Lines from left to right cover the corners.
                let corner = |row: usize, column: usize| shared.left(row, column).used() / 2.0;
                let touching = |column: usize| {
                    let above = row.checked_sub(1).map_or(0.0, |row| corner(row, column));
                    let below = if row < rows.len() {
                        corner(row, column)
                    } else {
                        0.0
                    };
                    above.max(below)
                };
                let (mut before, mut after) = (touching(from), touching(column));
                if is_rtl {
                    std::mem::swap(&mut before, &mut after);
                }
                // The line belongs to the row above it at the end of a page.
                let edges: Vec<f64> = match (row.checked_sub(1).filter(|_| row > start), row < end)
                {
                    (Some(above), true) => {
                        let bottom = rows[above][0] + rows[above][1];
                        match (rows[row][0] - bottom).abs() < 0.01 {
                            true => vec![rows[row][0]],
                            false => vec![bottom, rows[row][0]],
                        }
                    }
                    (Some(above), false) => vec![rows[above][0] + rows[above][1]],
                    (None, _) => vec![rows[row][0]],
                };
                for y in edges {
                    let frame = Frame {
                        x: x + left - before,
                        y: y - f64::from(width / 2.0),
                        width: right - left + before + after,
                        height: width,
                    };
                    draw(self, own, frame, true);
                }
            }
        }
        for column in 0..=columns {
            let mut row = start;
            while row < end {
                let own = shared.left(row, column);
                let from = row;
                row += 1;
                while row < end
                    && shared.left(row, column) == own
                    && (rows[row][0] - rows[row - 1][0] - rows[row - 1][1]).abs() < 0.01
                {
                    row += 1;
                }
                let width = own.used();
                let at = match (column.checked_sub(1), is_rtl) {
                    (None, false) => grid.columns[0][0],
                    (None, true) => grid.columns[0][0] + grid.columns[0][1],
                    (Some(before), false) => grid.columns[before][0] + grid.columns[before][1],
                    (Some(before), true) => grid.columns[before][0],
                };
                let bottom = rows[row - 1][0] + rows[row - 1][1];
                if self.is_elsewhere(rows[from][0], bottom) {
                    continue;
                }
                let frame = Frame {
                    x: x + at - width / 2.0,
                    y: rows[from][0],
                    width,
                    height: (bottom - rows[from][0]) as f32,
                };
                draw(self, own, frame, false);
            }
        }
    }

    /// Draws the head and foot of a table on its other pages.
    fn repeats(&mut self, id: BoxId) {
        let paged = self.paged;
        let Kind::Table(table) = &self.boxes.all[id].kind else {
            return;
        };
        if self.repeat.is_some() {
            return;
        }
        for own in paged.repeats.iter().filter(|own| own.table == id) {
            let Some(slice) = self.slices(own.page, own.page).first().copied() else {
                continue;
            };
            if let Pass::Pages(_) = self.pass
                && !self.draws_on(slice.spot.0)
            {
                continue;
            }
            self.repeat = Some((slice.spot, own.shift));
            // Each repetition draws all of its boxes itself.
            let hoisted = std::mem::take(&mut self.hoisted);
            let [start, end] = own.rows;
            for row in start..end {
                let style = &table.rows[row].style;
                if let Some(group) = table.rows[row].group {
                    self.row_background(id, table, row, &table.groups[group].style);
                }
                self.row_background(id, table, row, style);
            }
            for row in start..end {
                for cell in table.row_cells(row) {
                    self.paint(cell.index);
                }
            }
            self.row_borders(id, own.rows);
            self.repeat = None;
            self.hoisted = hoisted;
        }
    }

    /// Draws content in columns, with the lines between these.
    fn columns(&mut self, id: BoxId) {
        let own = &self.boxes.all[id];
        let (Kind::Columns(style), [content]) = (&own.kind, &own.children[..]) else {
            return;
        };
        let paged = self.paged;
        let Some(number) = region(paged.places[*content].y) else {
            return;
        };
        let columns = &paged.columns[number];
        let (rule, color) = (style.columns.rule, style.ink(style.columns.rule.color));
        let width = rule.used();
        if width > 0.0 && color.is_visible() {
            let across = self.trees[paged.places[id].tree][*content]
                .layout
                .size
                .width;
            for pair in columns.windows(2).filter(|pair| !pair[1].is_first) {
                let [left, right] = [pair[0].x.min(pair[1].x), pair[0].x.max(pair[1].x)];
                let frame = Frame {
                    x: (left + across + right - width) / 2.0,
                    y: pair[0].y,
                    width,
                    height: pair[0].row_height,
                };
                let sides = [Border::NONE, Border::NONE, Border::NONE, rule];
                self.border_side(sides, [color; 4], frame, 3, false);
            }
        }
        let items = self.collect(|this| this.paint(*content));
        for ((_, column), items) in items {
            let Some(own) = column.and_then(|(_, index)| columns.get(index)) else {
                continue;
            };
            if let Some(slice) = self.slices(own.y, own.y).first().copied() {
                items
                    .into_iter()
                    .for_each(|item| self.emit(slice.spot, item));
            }
        }
    }

    /// Sign or number of an item of a list, before its first line.
    fn marker(&mut self, id: BoxId) {
        let Some(frame) = self.frame(id) else { return };
        let style = self.style(id);
        if !style.text.visible {
            return;
        }
        let node = &self.trees[self.paged.places[id].tree][id];
        let [left, right] = [
            node.layout.border.left + node.layout.padding.left,
            node.layout.border.right + node.layout.padding.right,
        ];
        let top = node.layout.border.top + node.layout.padding.top;
        let line = self.first_line(id);
        let is_rtl = style.text.rtl;
        match self.boxes.all[id].marker.as_deref() {
            Some(Marker::Sign(sign, own)) => {
                let family = own.text.families.clone();
                let mut fonts = self.shared.fonts.borrow_mut();
                let font = family.iter().find_map(|family| match family {
                    crate::css::style::Family::Named(name) => {
                        fonts.set.family(name, own.text.weight, false)
                    }
                    _ => fonts.set.family("Arial", own.text.weight, false),
                });
                let metrics = font.map(|(font, _)| fonts.line(font, own.text.size));
                drop(fonts);
                let ascent = metrics.map_or(own.text.size, |metrics| metrics.ascent);
                let baseline = line.unwrap_or(frame.y + f64::from(top + ascent));
                // The sizes that browsers use, in whole pixels.
                let ascent = ascent.round();
                let part = (ascent * 2.0 / 3.0).floor();
                let side = ((part + 1.0) / 2.0).floor().max(2.0);
                let away = part + 7.0;
                let x = match is_rtl {
                    false => frame.x + left - away,
                    true => frame.x + frame.width - right + away - side,
                };
                let down = (1.5 * (ascent - part)).floor();
                let place = Frame {
                    x,
                    y: baseline - f64::from(ascent) + f64::from(down),
                    width: side,
                    height: side,
                };
                let round = [[side / 2.0; 2]; 4];
                let color = own.text.color;
                match sign {
                    // Its line is half outside of the place.
                    ListStyle::Circle => {
                        let round = [[side / 2.0 + 0.5; 2]; 4];
                        self.ring(place.inset([-0.5; 4]), round, [1.0; 4], color);
                    }
                    ListStyle::Square => self.fill(place, [[0.0; 2]; 4], color),
                    _ => self.fill(place, round, color),
                }
            }
            Some(Marker::Box(marker)) => {
                let node = &self.trees[self.paged.places[id].tree][*marker];
                let Some(first) = node.lines.first() else {
                    return;
                };
                let baseline =
                    line.unwrap_or(frame.y + f64::from(top + first.top + first.baseline));
                let width = node.layout.size.width;
                let x = match is_rtl {
                    false => frame.x + left - width,
                    true => frame.x + frame.width - right,
                };
                let y = baseline - f64::from(first.top + first.baseline);
                let tops: Vec<f64> = node
                    .lines
                    .iter()
                    .map(|line| y + f64::from(line.top))
                    .collect();
                self.lines_at(*marker, x, &tops);
            }
            None => {}
        }
    }

    /// Baseline of the first line in a box.
    fn first_line(&self, id: BoxId) -> Option<f64> {
        let own = &self.boxes.all[id];
        if let Kind::Inline(_) = own.kind {
            let node = &self.trees[self.paged.places[id].tree][id];
            let line = node.lines.first()?;
            let tops = self.paged.tops(id, node);
            let top = tops.first()?;
            return Some(top + f64::from(line.baseline));
        }
        if own.style.clips[1] || matches!(own.kind, Kind::Columns(_)) {
            return None;
        }
        let mut children = own.children.iter();
        children.find_map(|child| {
            let style = self.style(*child);
            let is_usual = !style.is_out_of_flow() && !style.float.is_floated();
            is_usual.then(|| self.first_line(*child)).flatten()
        })
    }

    fn lines(&mut self, id: BoxId) {
        let paged = self.paged;
        let Some(frame) = self.frame(id) else {
            return;
        };
        let node = &self.trees[paged.places[id].tree][id];
        // Plain text is where its lines are, which can go on below the box.
        let below = node.lines.last().map_or(0.0, |line| line.top + line.height);
        let end = frame.y + f64::from(frame.height + below);
        if self.is_elsewhere(frame.y - LINE_REACH, end + LINE_REACH)
            && let Kind::Inline(own) = &self.boxes.all[id].kind
            && matches!(own.pieces[..], [(_, Piece::Text(..))])
            && !paged.has_divided_lines(id)
        {
            return;
        }
        let left = node.layout.padding.left + node.layout.border.left;
        self.lines_at(id, frame.x + left, &paged.tops(id, node));
    }

    fn lines_at(&mut self, id: BoxId, x: f32, tops: &[f64]) {
        let boxes = self.boxes;
        let Kind::Inline(inline) = &boxes.all[id].kind else {
            return;
        };
        let node = &self.trees[self.paged.places[id].tree][id];
        let lines = node.lines.clone();
        for (line, top) in lines.iter().zip(tops) {
            let baseline = top + f64::from(line.baseline);
            for own in &line.fragments {
                let area = [x + own.x[0], x + own.x[1]];
                self.fragment(id, inline, own.span, area, baseline, [own.starts, own.ends]);
            }
            let last = line.placed.iter().map(|own| match &own.content {
                PlacedContent::Glyphs { parts, .. } => end_of(parts),
                PlacedContent::Box(_) => 0,
            });
            let last = last.max().unwrap_or(0);
            for own in &line.placed {
                match &own.content {
                    PlacedContent::Box(inner) => {
                        if !self.is_raised(*inner, false) {
                            self.paint(*inner);
                        }
                    }
                    PlacedContent::Glyphs { font, size, parts } => {
                        let style = &inline.spans[own.span].style;
                        if !style.text.visible {
                            continue;
                        }
                        let shift = self.span_shift(id, own.span);
                        let [dx, dy] = self.span_offset(inline, own.span);
                        let baseline = baseline - f64::from(shift) + f64::from(dy);
                        let color = style.text.color;
                        let opacity = color.opacity * span_opacity(inline, own.span);
                        let place = [x + own.x + dx, own.width];
                        let is_drawn = !matches!(self.pass, Pass::Places)
                            && !self.is_elsewhere(baseline, baseline);
                        self.decorations(style, *font, place, baseline, false);
                        if opacity > 0.0 && is_drawn {
                            let mut left = place[0];
                            for (origin, parts) in self.sources(inline, parts) {
                                let mut glyphs = glyphs(parts, *size);
                                if origin.and_then(|own| self.content(own)).is_some()
                                    && last == end_of(parts)
                                {
                                    glyphs.extend(self.blank_after(*font, inline, last));
                                }
                                let run = GlyphRun {
                                    font: *font,
                                    size: size * TWIPS,
                                    color: color.rgb,
                                    x: left * TWIPS,
                                    y: 0.0,
                                    // Blanks and ends of lines that the source has count as one
                                    // blank when copied.
                                    text: inline.text.clone(),
                                    glyphs,
                                    upright: false,
                                    stretch: 1.0,
                                    mode: TextMode::Filled,
                                };
                                match origin {
                                    Some(origin) => {
                                        let starts = parts.iter().map(|part| part.range().start);
                                        let at = starts.min().unwrap_or(0);
                                        self.tagged(origin, at, |this| {
                                            this.text(run, baseline, opacity);
                                        });
                                    }
                                    None => self.text(run, baseline, opacity),
                                }
                                left += parts.iter().map(|part| part.width(*size)).sum::<f32>();
                            }
                        }
                        self.decorations(style, *font, place, baseline, true);
                    }
                }
            }
        }
    }

    /// Parts of a line that come from different places, if the file needs its structure.
    fn sources<'t>(&self, inline: &Inline, parts: &'t [Part]) -> Vec<(Option<Origin>, &'t [Part])> {
        if self.shared.reading.is_none() {
            return vec![(None, parts)];
        }
        let groups = parts.chunk_by(|a, b| origin(inline, a) == origin(inline, b));
        groups.map(|own| (origin(inline, &own[0]), own)).collect()
    }

    /// The blank at which a line ends. Nobody sees it, but it keeps the words of two lines apart
    /// when they are read.
    fn blank_after(&self, font: FontId, inline: &Inline, end: usize) -> Option<Glyph> {
        let next = inline.text[end..].chars().next()?;
        if !matches!(next, ' ' | '\n') {
            return None;
        }
        let style = &inline.spans[0].style.text;
        let word = self.shared.fonts.borrow_mut().word(font, " ", style, false);
        let glyph = word.glyphs.first()?.clone();
        Some(Glyph {
            text: end..end + 1,
            ..glyph
        })
    }

    /// How far the baseline of a span is above that of its line.
    fn span_shift(&self, id: BoxId, span: usize) -> f32 {
        let node = &self.trees[self.paged.places[id].tree][id];
        node.prepared().map_or(0.0, |own| own.spans[span].shift)
    }

    /// How far `position: relative` moves a span.
    fn span_offset(&self, inline: &Inline, mut span: usize) -> [f32; 2] {
        let mut out = [0.0; 2];
        while span != 0 {
            let own = &inline.spans[span];
            if own.style.position == Position::Relative {
                let [top, right, bottom, left] = own.style.inset;
                let one = |first: Option<Length>, second: Option<Length>| match first {
                    Some(own) => own.at(0.0),
                    None => second.map_or(0.0, |own| -own.at(0.0)),
                };
                out[0] += one(left, right);
                out[1] += one(top, bottom);
            }
            span = own.parent;
        }
        out
    }

    /// Draws the background and border of an element in a line.
    fn fragment(
        &mut self,
        id: BoxId,
        inline: &Inline,
        span: usize,
        [left, right]: [f32; 2],
        baseline: f64,
        [starts, ends]: [bool; 2],
    ) {
        let own = &inline.spans[span];
        let style = &own.style;
        let node = &self.trees[self.paged.places[id].tree][id];
        let Some(metrics) = node.prepared().map(|own| own.spans[span]) else {
            return;
        };
        let [dx, dy] = self.span_offset(inline, span);
        let mut borders = style.border;
        let (starts, ends) = match style.text.rtl {
            true => (ends, starts),
            false => (starts, ends),
        };
        if !starts {
            borders[3] = Border::NONE;
        }
        if !ends {
            borders[1] = Border::NONE;
        }
        let widths = borders.map(Border::used);
        let padding = style.padding.map(|own| own.at(0.0));
        let top = metrics.font.ascent + widths[0] + padding[0];
        let bottom = metrics.font.descent + widths[2] + padding[2];
        let frame = Frame {
            x: left + dx,
            y: baseline - f64::from(metrics.shift + top - dy),
            width: right - left,
            height: top + bottom,
        };
        self.note(own.element, frame.y);
        if style.text.visible && own.has_box() {
            let mut radii = radii(style, frame);
            if !starts {
                (radii[0], radii[3]) = ([0.0; 2], [0.0; 2]);
            }
            if !ends {
                (radii[1], radii[2]) = ([0.0; 2], [0.0; 2]);
            }
            self.shadows(style, frame, radii, false);
            self.background(style, frame, radii, widths, padding);
            self.shadows(style, frame, radii, true);
            self.borders(style, borders, frame, radii);
            if Style::draws(style.outline.style) {
                self.outline_around(style, frame);
            }
        }
        self.link(own.element, frame);
    }

    /// Draws lines below, above or through text.
    fn decorations(
        &mut self,
        style: &Style,
        font: foliarch_layout::FontId,
        [x, width]: [f32; 2],
        baseline: f64,
        is_front: bool,
    ) {
        let size = style.text.size;
        for own in style.text.decorations.iter() {
            if (own.place == DecorationPlace::Through) != is_front || !own.color.is_visible() {
                continue;
            }
            let line = self.shared.fonts.borrow_mut().line(font, size);
            let thick = own.width.unwrap_or(size / 10.0).max(1.0);
            let gap = (thick / 2.0).ceil().max(1.0);
            let y = match own.place {
                DecorationPlace::Under => own.offset.unwrap_or(gap),
                DecorationPlace::Over => -line.ascent,
                DecorationPlace::Through => -line.ascent / 3.0 - thick / 2.0,
            };
            let frame = Frame {
                x,
                y: baseline + f64::from(y),
                width,
                height: thick,
            };
            let border = Border {
                width: thick,
                style: own.style,
                color: None,
            };
            match own.style {
                LineStyle::Dashed | LineStyle::Dotted => {
                    self.straight(frame, true, dashed(border, own.color, width));
                }
                LineStyle::Double => {
                    for at in [0.0, 2.0 * thick] {
                        let line = Frame {
                            y: frame.y + f64::from(at),
                            ..frame
                        };
                        self.fill(line, [[0.0; 2]; 4], own.color);
                    }
                }
                LineStyle::Wavy => {
                    let step = 3.0 * thick;
                    let count = (width / step).ceil().clamp(1.0, 2000.0) as usize;
                    let mut path = vec![PathCommand::Move([0.0, 0.5])];
                    for index in 0..count {
                        let at = |part: f32| (index as f32 + part) / count as f32;
                        let y = if index % 2 == 0 { -0.5 } else { 1.5 };
                        path.push(PathCommand::Curve(
                            [at(0.4), y],
                            [at(0.6), y],
                            [at(1.0), 0.5],
                        ));
                    }
                    let wave = Frame {
                        y: frame.y,
                        height: 2.0 * thick,
                        ..frame
                    };
                    self.stroke(wave, path, line_of(own.color, thick));
                }
                _ => self.fill(frame, [[0.0; 2]; 4], own.color),
            }
        }
    }
}

/// Where the text of a part of a line comes from. `None` for signs that only fill the line.
fn origin(inline: &Inline, part: &Part) -> Option<Origin> {
    let start = part.range().start;
    let end = inline.pieces.partition_point(|(at, _)| *at <= start);
    let mut before = inline.pieces[..end].iter().rev();
    before.find_map(|(_, piece)| match piece {
        Piece::Text(.., origin) => Some(Some(*origin)),
        Piece::Leader(_) => Some(None),
        _ => None,
    })?
}

/// The byte of the text of a block at which parts of a line end.
fn end_of(parts: &[Part]) -> usize {
    parts.iter().map(|part| part.range().end).max().unwrap_or(0)
}

fn span_opacity(inline: &Inline, mut span: usize) -> f32 {
    let mut out = 1.0;
    while span != 0 {
        out *= inline.spans[span].style.opacity.clamp(0.0, 1.0);
        span = inline.spans[span].parent;
    }
    out
}

/// An area in twips from pixels.
fn area(x: f32, y: f32, width: f32, height: f32) -> Area {
    Area {
        x: x * TWIPS,
        y: y * TWIPS,
        width: width * TWIPS,
        height: height * TWIPS,
    }
}

fn line_of(color: Color, width: f32) -> Stroke {
    Stroke {
        color: color.rgb,
        opacity: color.opacity,
        width: width * TWIPS,
        dash: Dashes::default(),
        dash_unit: None,
        cap: LineCap::Flat,
    }
}

/// A line with dashes or dots whose gaps are such that it ends with one.
fn dashed(border: Border, color: Color, length: f32) -> Stroke {
    let width = border.used();
    let mut stroke = line_of(color, width);
    let (dash, gap) = match border.style {
        LineStyle::Dotted => (0.0, 2.0 * width),
        _ if width >= 3.0 => (2.0 * width, width),
        _ => (3.0 * width, 2.0 * width),
    };
    let length = if dash == 0.0 { length - width } else { length };
    let count = ((length - dash) / (dash + gap)).round().max(1.0);
    let gap = ((length - dash) / count - dash).max(0.1);
    if dash == 0.0 {
        stroke.cap = LineCap::Round;
    }
    let unit = width.max(0.001);
    // Round caps count as a part of the dashes.
    let caps = if dash == 0.0 { 1.0 } else { 0.0 };
    stroke.dash = Dashes::from(&[dash / unit + caps, gap / unit - caps][..]);
    stroke
}

/// Radii of the corners of a box, made smaller if they do not fit.
fn radii(style: &Style, frame: Frame) -> [[f32; 2]; 4] {
    let (width, height) = (frame.width, frame.height);
    let own = style
        .radius
        .map(|[x, y]| [x.at(width).max(0.0), y.at(height).max(0.0)]);
    if own == [[0.0; 2]; 4] {
        return own;
    }
    let [a, b, c, d] = own;
    let sides = [
        (width, a[0] + b[0]),
        (width, c[0] + d[0]),
        (height, b[1] + c[1]),
        (height, d[1] + a[1]),
    ];
    let factors = sides
        .iter()
        .filter(|(_, sum)| *sum > 0.0)
        .map(|(side, sum)| side / sum);
    let factor = factors.fold(1.0, f32::min);
    own.map(|radius| radius.map(|side| side * factor))
}

/// Radii inside of a border: top, right, bottom and left.
fn inner_radii(radii: [[f32; 2]; 4], [top, right, bottom, left]: [f32; 4]) -> [[f32; 2]; 4] {
    let less = [[left, top], [right, top], [right, bottom], [left, bottom]];
    [0, 1, 2, 3].map(|corner| {
        let [x, y] = radii[corner];
        let own = [x - less[corner][0], y - less[corner][1]];
        match own.iter().all(|side| *side > 0.0) {
            true => own,
            false => [0.0; 2],
        }
    })
}

fn rectangle() -> Arc<[PathCommand]> {
    rounded([1.0; 2], [[0.0; 2]; 4]).into()
}

/// The outline of a box with round corners, in fractions of its size.
fn rounded([width, height]: [f32; 2], radii: [[f32; 2]; 4]) -> Vec<PathCommand> {
    let (w, h) = (width.max(0.0001), height.max(0.0001));
    let k = 1.0 - QUARTER;
    // Each corner with the directions towards its start and its end.
    let corners = [
        ([w, 0.0], radii[1], [-1.0, 0.0], [0.0, 1.0]),
        ([w, h], radii[2], [0.0, -1.0], [-1.0, 0.0]),
        ([0.0, h], radii[3], [1.0, 0.0], [0.0, -1.0]),
        ([0.0, 0.0], radii[0], [0.0, 1.0], [1.0, 0.0]),
    ];
    let mut path = vec![PathCommand::Move([radii[0][0] / w, 0.0])];
    for ([x, y], [rx, ry], start, end) in corners {
        let at =
            |to: [f32; 2], part: f32| [(x + to[0] * rx * part) / w, (y + to[1] * ry * part) / h];
        path.push(PathCommand::Line(at(start, 1.0)));
        if rx > 0.0 && ry > 0.0 {
            path.push(PathCommand::Curve(at(start, k), at(end, k), at(end, 1.0)));
        }
    }
    path.push(PathCommand::Close);
    path
}

/// The same steps in the other direction, so that they cut a hole.
fn reversed(path: &[PathCommand]) -> Vec<PathCommand> {
    let mut points = Vec::new();
    let mut last = [0.0; 2];
    for step in path {
        match step {
            PathCommand::Move(to) => last = *to,
            PathCommand::Line(to) => {
                points.push((last, None, *to));
                last = *to;
            }
            PathCommand::Curve(a, b, to) => {
                points.push((last, Some((*a, *b)), *to));
                last = *to;
            }
            PathCommand::Close => {}
        }
    }
    let mut out = vec![PathCommand::Move(last)];
    for (from, control, _) in points.iter().rev() {
        out.push(match control {
            None => PathCommand::Line(*from),
            Some((a, b)) => PathCommand::Curve(*b, *a, *from),
        });
    }
    out.push(PathCommand::Close);
    out
}

fn mapped(step: &PathCommand, map: impl Fn([f32; 2]) -> [f32; 2]) -> PathCommand {
    match step {
        PathCommand::Move(to) => PathCommand::Move(map(*to)),
        PathCommand::Line(to) => PathCommand::Line(map(*to)),
        PathCommand::Curve(a, b, to) => PathCommand::Curve(map(*a), map(*b), map(*to)),
        PathCommand::Close => PathCommand::Close,
    }
}

/// An area without a box with round corners inside of it.
fn ring(outer: Area, hole: Area, size: [f32; 2], radii: [[f32; 2]; 4]) -> Vec<PathCommand> {
    let mut path = rounded([1.0; 2], [[0.0; 2]; 4]);
    let inner = reversed(&rounded(size, radii));
    let map = |[x, y]: [f32; 2]| {
        [
            (hole.x + x * hole.width - outer.x) / outer.width,
            (hole.y + y * hole.height - outer.y) / outer.height,
        ]
    };
    path.extend(inner.iter().map(|step| mapped(step, map)));
    path
}

/// A border as one outline with a hole.
fn ring_path(frame: Frame, radii: [[f32; 2]; 4], widths: [f32; 4]) -> Vec<PathCommand> {
    let mut path = rounded([frame.width, frame.height], radii);
    let inner = frame.inset(widths);
    if inner.width > 0.0 && inner.height > 0.0 {
        let own = reversed(&rounded(
            [inner.width, inner.height],
            inner_radii(radii, widths),
        ));
        let (left, top) = (widths[3], widths[0]);
        let map = |[x, y]: [f32; 2]| {
            [
                (left + x * inner.width) / frame.width,
                (top + y * inner.height) / frame.height,
            ]
        };
        path.extend(own.iter().map(|step| mapped(step, map)));
    }
    path
}

/// Size of one copy of a background image.
fn background_size(
    size: BackgroundSize,
    room: [f32; 2],
    natural: Option<[Option<f32>; 2]>,
    ratio: Option<f32>,
) -> [f32; 2] {
    let natural = natural.unwrap_or([None; 2]);
    let fit = |is_cover: bool| match ratio {
        Some(ratio) => {
            let by_width = [room[0], room[0] / ratio];
            let by_height = [room[1] * ratio, room[1]];
            let is_wide = by_width[1] >= room[1];
            if is_wide == is_cover {
                by_width
            } else {
                by_height
            }
        }
        None => room,
    };
    match size {
        BackgroundSize::Auto => match natural {
            [Some(width), Some(height)] => [width, height],
            _ => fit(false),
        },
        BackgroundSize::Cover => fit(true),
        BackgroundSize::Contain => fit(false),
        BackgroundSize::Sides([width, height]) => {
            let own = [
                width.map(|own| own.at(room[0])),
                height.map(|own| own.at(room[1])),
            ];
            match own {
                [Some(width), Some(height)] => [width, height],
                [Some(width), None] => {
                    let height = ratio.map(|ratio| width / ratio);
                    [width, height.or(natural[1]).unwrap_or(room[1])]
                }
                [None, Some(height)] => {
                    let width = ratio.map(|ratio| height * ratio);
                    [width.or(natural[0]).unwrap_or(room[0]), height]
                }
                [None, None] => match natural {
                    [Some(width), Some(height)] => [width, height],
                    _ => room,
                },
            }
        }
    }
}

/// Sizes of the ellipse with the last colour of a gradient around a point in a box.
fn radii_of(reach: Reach, is_circle: bool, center: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    let sides = [0, 1].map(|axis| [center[axis].abs(), (size[axis] - center[axis]).abs()]);
    let near = sides.map(|[a, b]| a.min(b));
    let far = sides.map(|[a, b]| a.max(b));
    let corner = |[x, y]: [f32; 2]| match is_circle {
        true => [x.hypot(y); 2],
        // It has the ratio of the one that reaches to the sides.
        false => [x * std::f32::consts::SQRT_2, y * std::f32::consts::SQRT_2],
    };
    let own = match reach {
        Reach::ClosestSide if is_circle => [near[0].min(near[1]); 2],
        Reach::FarthestSide if is_circle => [far[0].max(far[1]); 2],
        Reach::ClosestSide => near,
        Reach::FarthestSide => far,
        Reach::ClosestCorner => corner(near),
        Reach::FarthestCorner => corner(far),
        Reach::Sizes([x, y]) => [x.at(size[0]), y.at(size[1])],
    };
    own.map(|side| side.max(0.01))
}

/// The part of a box between two angles around a point, clockwise from upwards. They are at
/// most half a turn apart.
fn slice([width, height]: [f32; 2], center: [f32; 2], angles: [f32; 2]) -> Vec<[f32; 2]> {
    let mut points = vec![[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]];
    for (angle, sign) in [(angles[0], 1.0), (angles[1], -1.0)] {
        let (sin, cos) = angle.sin_cos();
        // Positive on the side of the line that belongs to the slice.
        let side = |[x, y]: [f32; 2]| sign * (sin * (y - center[1]) + cos * (x - center[0]));
        let mut kept = Vec::with_capacity(points.len() + 1);
        for (index, point) in points.iter().enumerate() {
            let next = points[(index + 1) % points.len()];
            let (own, other) = (side(*point), side(next));
            if own >= 0.0 {
                kept.push(*point);
            }
            if (own >= 0.0) != (other >= 0.0) {
                let share = own / (own - other);
                kept.push([0, 1].map(|axis| point[axis] + (next[axis] - point[axis]) * share));
            }
        }
        points = kept;
        if points.is_empty() {
            break;
        }
    }
    points
}

/// Colours of a gradient at their places along a line of a length, which is a part of the
/// line that they are for.
fn stops(style: &Style, own: &Gradient, length: f32, part: f32) -> Vec<GradientStop> {
    /// Most colours after repeating them.
    const MOST: usize = 400;
    let count = own.stops.len();
    let mut places: Vec<Option<f32>> = own
        .stops
        .iter()
        .map(|(_, at)| at.map(|at| at.at(length) / length))
        .collect();
    places[0] = places[0].or(Some(0.0));
    places[count - 1] = places[count - 1].or(Some(1.0));
    // None is before the one that comes before it.
    let mut last = f32::NEG_INFINITY;
    for place in places.iter_mut().flatten() {
        *place = place.max(last);
        last = *place;
    }
    let mut index = 0;
    while index < count {
        if places[index].is_some() {
            index += 1;
            continue;
        }
        let end = (index..count)
            .find(|at| places[*at].is_some())
            .unwrap_or(count - 1);
        let (from, to) = (places[index - 1].unwrap_or(0.0), places[end].unwrap_or(1.0));
        let parts = (end - index + 1) as f32;
        for (step, place) in places[index..end].iter_mut().enumerate() {
            *place = Some(from + (to - from) * (step + 1) as f32 / parts);
        }
        index = end;
    }
    let colors: Vec<Color> = own
        .stops
        .iter()
        .map(|(color, _)| style.ink(*color))
        .collect();
    let places = places.iter().map(|at| at.unwrap_or(0.0) * part);
    let mut all: Vec<(f32, Color)> = places.zip(colors).collect();
    if own.repeats {
        let (start, end) = (all[0].0, all[count - 1].0);
        let period = end - start;
        if period > 0.0 {
            let first = (-start / period).floor() as i64;
            let last = ((1.0 - start) / period).ceil() as i64;
            let copies = (last - first).clamp(1, (MOST / count).max(1) as i64);
            let once = all.clone();
            all = (first..first + copies)
                .flat_map(|copy| {
                    let shift = copy as f32 * period;
                    once.iter().map(move |(at, color)| (at + shift, *color))
                })
                .collect();
        }
    }
    // Only what is between the ends of the line counts.
    let mix = |a: (f32, Color), b: (f32, Color), at: f32| {
        let share = if b.0 > a.0 {
            (at - a.0) / (b.0 - a.0)
        } else {
            1.0
        };
        let part =
            |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * share).round() as u8;
        let (Rgb(r, g, b1), Rgb(r2, g2, b2)) = (a.1.rgb, b.1.rgb);
        Color {
            rgb: Rgb(part(r, r2), part(g, g2), part(b1, b2)),
            opacity: a.1.opacity + (b.1.opacity - a.1.opacity) * share,
        }
    };
    // A colour that nobody sees takes that of its neighbour, so that nothing gets grey.
    let mut clear: Vec<(f32, Color)> = Vec::with_capacity(all.len());
    for index in 0..all.len() {
        let (at, color) = all[index];
        if color.opacity > 0.0 {
            clear.push((at, color));
            continue;
        }
        let seen = |own: Option<&(f32, Color)>| {
            own.filter(|(_, color)| color.opacity > 0.0)
                .map(|(_, color)| color.rgb)
        };
        let before = seen(index.checked_sub(1).and_then(|index| all.get(index)));
        let after = seen(all.get(index + 1));
        let sides = [before.or(after), after.or(before)];
        for rgb in sides.into_iter().flatten() {
            clear.push((at, Color { rgb, opacity: 0.0 }));
        }
        if sides == [None; 2] {
            clear.push((at, color));
        }
    }
    let mut out: Vec<(f32, Color)> = Vec::with_capacity(clear.len());
    for (index, own) in clear.iter().enumerate() {
        let next = clear.get(index + 1);
        if own.0 < 0.0 {
            if let Some(next) = next.filter(|next| next.0 > 0.0) {
                out.push((0.0, mix(*own, *next, 0.0)));
            } else if next.is_none() {
                out.push((0.0, own.1));
            }
        } else if own.0 > 1.0 {
            match index.checked_sub(1).map(|index| clear[index]) {
                Some(before) if before.0 < 1.0 => out.push((1.0, mix(before, *own, 1.0))),
                None => out.push((1.0, own.1)),
                _ => {}
            }
            break;
        } else {
            out.push(*own);
        }
    }
    // Repeated places can be a tiny bit before the ones that they follow.
    let mut last = 0.0_f32;
    let stops = out.into_iter().map(|(position, color)| GradientStop {
        position: {
            last = last.max(position.min(1.0));
            last
        },
        color: color.rgb,
        opacity: color.opacity,
    });
    stops.collect()
}

/// Whether a box is drawn in front of or behind usual ones.
fn is_raised(style: &Style, has_order: bool) -> bool {
    style.is_own_layer()
        || style.position != Position::Static
        || has_order && style.z_index.is_some()
}

/// The number that says how far in front or behind a box is.
fn level(style: &Style, has_order: bool) -> Option<i32> {
    let counts = has_order || style.position != Position::Static;
    style.z_index.filter(|_| counts)
}

/// Whether the layers inside of a box do not mix with those around it.
fn is_context(style: &Style, has_order: bool) -> bool {
    style.is_own_layer() || has_order && style.z_index.is_some()
}

/// What `transform` does with a box, in twips on its page.
fn matrix(style: &Style, at: [f32; 2], size: [f32; 2]) -> [f32; 6] {
    let origin = [0, 1].map(|axis| at[axis] + style.transform_origin[axis].at(size[axis]));
    let mut all = [1.0, 0.0, 0.0, 1.0, origin[0], origin[1]];
    let mut times = |[a, b, c, d, e, f]: [f32; 6]| {
        let [a1, b1, c1, d1, e1, f1] = all;
        all = [
            a1 * a + c1 * b,
            b1 * a + d1 * b,
            a1 * c + c1 * d,
            b1 * c + d1 * d,
            a1 * e + c1 * f + e1,
            b1 * e + d1 * f + f1,
        ];
    };
    for step in style.transforms() {
        match step {
            Transform::Move([x, y]) => {
                times([1.0, 0.0, 0.0, 1.0, x.at(size[0]), y.at(size[1])]);
            }
            Transform::Matrix(own) => times(*own),
        }
    }
    times([1.0, 0.0, 0.0, 1.0, -origin[0], -origin[1]]);
    let [a, b, c, d, e, f] = all;
    [a, b, c, d, e * TWIPS, f * TWIPS]
}

/// The text of an element as one line.
pub(crate) fn plain_text(document: &Document, id: NodeId) -> String {
    let text = document.text(id);
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ")
}
