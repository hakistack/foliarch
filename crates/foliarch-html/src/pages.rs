//! Divides laid-out boxes among pages.
//!
//! All pages are one below the other in one long strip. A box that does not fit at the end
//! of a page moves to the start of the next one, and what follows moves with it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use foliarch_core::{Error, Limits, Result};

use crate::boxes::{BoxId, Boxes, Kind, Marker, Piece};
use crate::css::style::{BreakAround, Position, Size, Style};
use crate::layout::Node;
use crate::rows::{Form, Loaded, Loads};
use crate::sheets::{PageForm, PageForms};
use crate::table::{Shows, Table, TableCell};
use crate::watch::Watch;

mod columns;
pub(crate) use columns::{Column, Shape, region};

/// Part of a pixel that a box can be over the end of a page.
const TOLERANCE: f64 = 0.5;

/// Largest share of a page that the head and foot of a table take on each one.
const MAX_REPEATED: f32 = 0.4;

/// Place of a box in the strip of pages. The left edge is that of the area inside of the
/// margins of its page.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place {
    pub x: f32,
    pub y: f64,
    pub width: f32,
    pub height: f32,
    /// The layout that it comes from.
    pub tree: usize,
    pub is_set: bool,
}

pub(crate) struct PageInfo {
    /// Start in the strip and height of the area inside of the margins.
    pub top: f64,
    pub height: f32,
    pub form: Rc<PageForm>,
    /// Whether anything is on it.
    is_used: bool,
    /// Whether it is only there so that the next one is a left or right one.
    pub is_blank: bool,
    /// How far down content goes in a column.
    end: f64,
}

/// The head or foot of a table on another page.
pub(crate) struct Repeat {
    pub table: BoxId,
    pub rows: [usize; 2],
    /// Top of the page.
    pub page: f64,
    /// How far it is below its place in the table.
    pub shift: f64,
}

/// Boxes with their places.
#[derive(Default)]
pub(crate) struct Paged {
    pub pages: Vec<PageInfo>,
    pub places: Vec<Place>,
    /// Tops of the lines of a box if a page divides them. See [`Self::tops`].
    lines: HashMap<BoxId, Vec<f64>>,
    /// Tops and heights of the rows of a table.
    pub rows: HashMap<BoxId, Vec<[f64; 2]>>,
    pub repeats: Vec<Repeat>,
    /// Columns by the number of their box.
    pub columns: Vec<Vec<Column>>,
    /// What was around the rows of each long table.
    around: HashMap<BoxId, Around>,
}

/// What counts for the rows of a table besides their places.
#[derive(Clone)]
struct Around {
    reserved: [f32; 2],
    solid: usize,
    name: Option<Rc<str>>,
    inherited: Option<Rc<str>>,
}

impl Paged {
    /// Tops of the lines of a box, which are one below the other unless a page divides them.
    pub fn tops(&self, id: BoxId, node: &Node) -> Vec<f64> {
        if let Some(own) = self.lines.get(&id) {
            return own.clone();
        }
        let edge = node.layout.padding.top + node.layout.border.top;
        let lines = node.lines.iter().filter(|_| self.places[id].is_set);
        lines
            .map(|line| self.places[id].y + f64::from(line.top + edge))
            .collect()
    }

    /// Drops the places of all boxes from one on.
    pub fn forget(&mut self, base: usize) {
        self.places.truncate(base);
        self.lines.retain(|id, _| *id < base);
    }

    /// Whether the lines of a box are not one below the other.
    pub fn has_divided_lines(&self, id: BoxId) -> bool {
        self.lines.contains_key(&id)
    }

    /// Height of what is on the last page.
    pub fn last_height(&self) -> f32 {
        let top = self.pages.last().map_or(0.0, |page| page.top);
        let is_on_page = |place: &&Place| place.is_set && region(place.y).is_none();
        let ends = self.places.iter().filter(is_on_page);
        let end = ends
            .map(|place| place.y + f64::from(place.height))
            .fold(top, f64::max);
        (end - top) as f32
    }
}

pub(crate) struct Paginator<'p, 'a, 'd> {
    boxes: &'a Boxes,
    /// Layouts for each width of pages.
    trees: &'p [Vec<Node>],
    /// The layout for each kind of page.
    of_name: &'p HashMap<Option<Rc<str>>, usize>,
    /// The layout for the first page if that has another width.
    first: Option<usize>,
    forms: &'p mut PageForms<'d>,
    limits: &'p Limits,
    watch: &'p Watch,
    loader: Option<&'p dyn Loads>,
    paged: Paged,
    tree: usize,
    name: Option<Rc<str>>,
    /// The kind of page that a box without one of its own gets from those around it.
    inherited: Option<Rc<str>>,
    /// Room that the heads and feet of tables take on each page.
    reserved: [f32; 2],
    /// Above zero while nothing is divided.
    solid: usize,
    /// Where a box around ends that cuts off what is below.
    clip: f64,
    /// Above zero inside of boxes that are not one below the other.
    beside: usize,
    /// Boxes whose break came with that of the box around them.
    done: HashSet<BoxId>,
    /// What is outside while columns are filled.
    flow: Option<Box<columns::Flow>>,
    /// Numbers of the boxes with columns.
    regions: HashMap<BoxId, usize>,
    /// Where the origin of the box around the next one would be without pages.
    flat: f64,
    /// How far what is at such places and below them moved, in the order in which that happened.
    moves: Vec<(f64, f64)>,
}

/// Boxes with their layout, for questions that change nothing.
#[derive(Clone, Copy)]
pub(crate) struct Laid<'a> {
    pub boxes: &'a Boxes,
    pub nodes: &'a [Node],
    /// Makes the rows of long tables.
    pub loader: Option<&'a dyn Loads>,
}

impl<'a> Laid<'a> {
    /// Makes the boxes of a row of a long table, with their layout.
    fn load(&self, id: BoxId, table: &Table, row: usize) -> Result<Loaded> {
        let form = Form::new(self.boxes, self.nodes, id);
        let (Some(loader), Some(form)) = (self.loader, form) else {
            return Ok(Loaded::new());
        };
        loader.load(vec![(row, table.rows[row].clone())], &form, Loaded::new())
    }

    fn style(&self, id: BoxId) -> &'a Style {
        &self.boxes.all[id].style
    }

    /// Boxes one below or beside the other inside of a box.
    fn in_flow(&self, id: BoxId) -> impl Iterator<Item = BoxId> + use<'a> {
        let boxes = self.boxes;
        let children = boxes.all[id].children.iter().copied();
        children.filter(|id| !boxes.all[*id].style.is_out_of_flow())
    }

    /// The first block in a block, whose breaks are those of the block.
    fn first(&self, id: BoxId) -> Option<BoxId> {
        matches!(self.boxes.all[id].kind, Kind::Block)
            .then(|| self.in_flow(id).next())
            .flatten()
    }

    fn last(&self, id: BoxId) -> Option<BoxId> {
        matches!(self.boxes.all[id].kind, Kind::Block)
            .then(|| self.in_flow(id).last())
            .flatten()
    }

    /// Whether a box stays on one page if one has the room.
    fn is_whole(&self, id: BoxId) -> bool {
        let own = &self.boxes.all[id];
        let style = &own.style;
        let clips = style.clips[1] && matches!(style.height, Size::Length(_));
        matches!(own.kind, Kind::Image(_) | Kind::Code(_))
            || style.break_inside_avoid
            || clips
            || style.is_transformed()
    }

    /// Height from the top of a box to the end of its first part that is not divided.
    fn lead(&self, id: BoxId, room: f64) -> f64 {
        let node = &self.nodes[id];
        let own = &self.boxes.all[id];
        let height = f64::from(node.layout.size.height);
        if self.is_whole(id) && height <= room {
            return height;
        }
        match &own.kind {
            Kind::Image(_) | Kind::Code(_) => height,
            Kind::Inline(inline) => {
                let lines = &node.lines;
                let style = &inline.spans[0].style.text;
                let mut count = style.orphans.max(1);
                // What would be left alone on the next page goes along.
                if count + style.widows > lines.len() {
                    count = lines.len();
                }
                let whole = lines.last().map_or(0.0, |line| line.top + line.height);
                match lines.get(count - 1) {
                    Some(line) if f64::from(line.top + line.height) <= room => {
                        f64::from(line.top + line.height)
                    }
                    _ => lines
                        .first()
                        .map_or(0.0, |line| f64::from(line.top + line.height))
                        .min(f64::from(whole)),
                }
            }
            Kind::Columns(_) => self.lead(own.children[0], room),
            Kind::Table(table) => {
                let Some(grid) = &node.grid else {
                    return height;
                };
                let head = table.repeated()[0].map_or(0, |rows| rows[1]);
                let first = head.min(table.rows.len().saturating_sub(1));
                match grid.rows.get(first) {
                    Some([top, _]) => f64::from(*top) + self.row_lead(id, table, first, room),
                    None => 0.0,
                }
            }
            Kind::Block => {
                let mut end = 0.0;
                let mut children = self.in_flow(id).peekable();
                while let Some(child) = children.next() {
                    let layout = &self.nodes[child].layout;
                    let top = f64::from(layout.location.y + node.shift);
                    let next = children.peek().copied();
                    if next.is_some_and(|next| self.are_kept(child, next))
                        && top + f64::from(layout.size.height) <= room
                    {
                        end = top + f64::from(layout.size.height);
                        continue;
                    }
                    let lead = top + self.lead(child, room);
                    return if lead <= room { lead } else { end.max(top) };
                }
                height.min(f64::from(node.layout.padding.top + node.layout.border.top))
            }
            Kind::Flex | Kind::Grid => {
                let rows = self.bands(id);
                let Some((top, row)) = rows.first() else {
                    return height;
                };
                self.band_lead(*top, row, room) + f64::from(*top)
            }
        }
    }

    /// Whether two boxes that follow each other should be on the same page.
    fn are_kept(&self, before: BoxId, after: BoxId) -> bool {
        let is_avoid = |id: BoxId, of: fn(&Style) -> BreakAround, next: fn(&Self, BoxId) -> _| {
            let mut own = Some(id);
            while let Some(id) = own {
                match of(self.style(id)) {
                    BreakAround::Avoid => return true,
                    BreakAround::Auto => own = next(self, id),
                    _ => return false,
                }
            }
            false
        };
        is_avoid(before, |style| style.break_after, Self::last)
            || is_avoid(after, |style| style.break_before, Self::first)
    }

    fn row_lead(&self, id: BoxId, table: &Table, row: usize, room: f64) -> f64 {
        let height = self.nodes[id]
            .grid
            .as_ref()
            .map_or(0.0, |grid| f64::from(grid.rows[row][1]));
        if table.rows[row].style.break_inside_avoid && height <= room {
            return height;
        }
        if table.rows[row].source.is_some() {
            let Ok(own) = self.load(id, table, row) else {
                // Whatever ended the work ends it at the next page, too.
                return height;
            };
            let inside = own.laid();
            let leads = own.cells.iter().map(|cell| inside.lead(cell.index, room));
            return leads.fold(0.0, f64::max).min(height);
        }
        let cells = table.row_cells(row).iter();
        cells
            .map(|cell| self.lead(cell.index, room))
            .fold(0.0, f64::max)
            .min(height)
    }

    /// Boxes of a flex container or grid in rows, with the tops of these.
    fn bands(&self, id: BoxId) -> Vec<(f32, Vec<BoxId>)> {
        let nodes = self.nodes;
        let mut children: Vec<BoxId> = self.in_flow(id).collect();
        let top = |id: &BoxId| nodes[*id].layout.location.y;
        children.sort_by(|a, b| top(a).total_cmp(&top(b)));
        let mut rows: Vec<(f32, Vec<BoxId>)> = Vec::new();
        let mut end = f32::NEG_INFINITY;
        for child in children {
            let own = top(&child);
            match rows.last_mut() {
                Some((_, row)) if own < end - 0.01 => row.push(child),
                _ => rows.push((own, vec![child])),
            }
            end = end.max(own + nodes[child].layout.size.height);
        }
        rows
    }

    fn band_lead(&self, top: f32, row: &[BoxId], room: f64) -> f64 {
        let nodes = self.nodes;
        let leads = row.iter().map(|id| {
            let shift = f64::from(nodes[*id].layout.location.y - top);
            (shift, self.lead(*id, room))
        });
        // Boxes further down in the same row can go to the next page on their own.
        leads
            .filter(|(shift, lead)| *shift == 0.0 || shift + lead <= room / 2.0)
            .map(|(shift, lead)| shift + lead)
            .fold(0.0, f64::max)
    }
}

impl<'p, 'a, 'd> Paginator<'p, 'a, 'd> {
    pub fn new(
        boxes: &'a Boxes,
        trees: &'p [Vec<Node>],
        of_name: &'p HashMap<Option<Rc<str>>, usize>,
        first: Option<usize>,
        forms: &'p mut PageForms<'d>,
        limits: &'p Limits,
        watch: &'p Watch,
    ) -> Self {
        Self {
            boxes,
            trees,
            of_name,
            first,
            forms,
            limits,
            watch,
            loader: None,
            paged: Paged {
                places: vec![Place::default(); boxes.all.len()],
                ..Paged::default()
            },
            tree: 0,
            name: None,
            inherited: None,
            reserved: [0.0; 2],
            solid: 0,
            clip: f64::INFINITY,
            beside: 0,
            done: HashSet::new(),
            flow: None,
            regions: HashMap::new(),
            flat: 0.0,
            moves: Vec::new(),
        }
    }

    /// Lets long tables have rows without boxes.
    pub fn with_rows(mut self, loader: &'p dyn Loads) -> Self {
        self.loader = Some(loader);
        self
    }

    /// Gives the cells of rows that were loaded again the places that their rows have.
    pub fn again(mut self, paged: Paged, id: BoxId, cells: &[TableCell]) -> Result<Paged> {
        self.paged = paged;
        let place = self.paged.places[id];
        let known = self.paged.rows.get(&id).cloned();
        let (Some(around), Some(rows)) = (self.paged.around.get(&id).cloned(), known) else {
            return Ok(self.paged);
        };
        let count = self.paged.pages.len();
        self.tree = place.tree;
        self.reserved = around.reserved;
        self.solid = around.solid;
        self.name = around.name;
        self.inherited = around.inherited;
        self.beside = 1;
        for row in cells.chunk_by(|a, b| a.row == b.row) {
            let [top, height] = rows[row[0].row];
            self.cells(id, row, place.x, top)?;
            for cell in row {
                let own = &mut self.paged.places[cell.index];
                own.height = (top + height - own.y) as f32;
            }
        }
        // Only looking for room brings more.
        self.paged.pages.truncate(count);
        Ok(self.paged)
    }

    /// Gives the cells of a row their places, and returns how much higher these made it.
    fn cells(&mut self, id: BoxId, cells: &[TableCell], x: f32, at: f64) -> Result<f64> {
        let Some(cell) = cells.first() else {
            return Ok(0.0);
        };
        let nodes = &self.trees[self.tree];
        let height = match &nodes[id].grid {
            Some(grid) => grid.rows[cell.row][1],
            None => nodes[cell.index].layout.size.height,
        };
        let is_divided = self.is_divided(at, height)?;
        self.solid += usize::from(!is_divided);
        let mut grown = 0.0_f64;
        for cell in cells {
            let own = nodes[cell.index].layout;
            let new = self.place(cell.index, x + own.location.x, at)?;
            // Cells that end in this row are as high as it is afterwards.
            if cell.down == 1 {
                grown = grown.max(f64::from(new - own.size.height));
            }
        }
        self.solid -= usize::from(!is_divided);
        Ok(real(grown))
    }

    /// Whether a page ends within a row.
    fn is_divided(&mut self, at: f64, height: f32) -> Result<bool> {
        let page = self.page_at(at)?;
        Ok(at + f64::from(height) > self.bottom(page) + TOLERANCE)
    }

    /// Gives what is in a row of a long table its places, and returns how much higher these
    /// made the row.
    fn look(
        &mut self,
        id: BoxId,
        table: &Table,
        row: usize,
        x: f32,
        at: f64,
        is_divided: bool,
    ) -> Result<f64> {
        let own = self.laid().load(id, table, row)?;
        let trees = [own.nodes];
        let mut inner = Paginator::new(
            &own.boxes,
            &trees,
            self.of_name,
            None,
            self.forms,
            self.limits,
            self.watch,
        );
        inner.paged.pages = std::mem::take(&mut self.paged.pages);
        inner.reserved = self.reserved;
        inner.solid = self.solid + usize::from(!is_divided);
        inner.clip = self.clip;
        inner.name.clone_from(&self.name);
        inner.inherited.clone_from(&self.inherited);
        inner.beside = 1;
        let mut grown = 0.0_f64;
        let mut failed = None;
        for cell in &own.cells {
            let layout = trees[0][cell.index].layout;
            match inner.place(cell.index, x + layout.location.x, at) {
                Ok(new) => grown = grown.max(f64::from(new - layout.size.height)),
                Err(error) => failed = Some(error),
            }
        }
        self.paged.pages = inner.paged.pages;
        failed.map_or(Ok(real(grown)), Err)
    }

    /// Gives all boxes their places on one page without an end.
    pub fn on_one_page(mut self) -> Result<Paged> {
        let form = self.forms.form(None, 0, false);
        self.paged.pages.push(PageInfo {
            top: 0.0,
            height: f32::MAX,
            form,
            is_used: true,
            is_blank: false,
            end: 0.0,
        });
        self.solid = 1;
        let root = self.boxes.root;
        let at = self.trees[0][root].layout.location;
        self.place(root, at.x, f64::from(at.y))?;
        Ok(self.paged)
    }

    pub fn run(mut self) -> Result<Paged> {
        let root = self.boxes.root;
        self.name = first_name(self.boxes, root);
        self.tree = self.tree_at(0);
        self.page_at(0.0)?;
        let at = self.trees[self.tree][root].layout.location;
        self.mark(root);
        self.place(root, at.x, f64::from(at.y))?;
        // Pages at the end that only looking for room brought.
        let used = self.paged.pages.iter().rposition(|page| page.is_used);
        self.paged.pages.truncate(used.map_or(1, |last| last + 1));
        Ok(self.paged)
    }

    /// The breaks before a box and before the first boxes inside of it are the same one.
    fn mark(&mut self, id: BoxId) {
        let mut own = Some(id);
        while let Some(id) = own {
            self.done.insert(id);
            own = self.laid().first(id);
        }
    }

    fn laid(&self) -> Laid<'_> {
        Laid {
            boxes: self.boxes,
            nodes: &self.trees[self.tree],
            loader: self.loader,
        }
    }

    fn style(&self, id: BoxId) -> &'a Style {
        &self.boxes.all[id].style
    }

    fn is_forced(&self, own: BreakAround) -> bool {
        match own {
            BreakAround::Page | BreakAround::Left | BreakAround::Right => true,
            BreakAround::Column => self.flow.is_some(),
            BreakAround::Auto | BreakAround::Avoid => false,
        }
    }

    /// The break that has to be before a box.
    fn break_before(&self, id: BoxId) -> Option<BreakAround> {
        let mut own = Some(id);
        while let Some(id) = own {
            let style = self.style(id);
            if self.is_forced(style.break_before) && !self.done.contains(&id) {
                return Some(style.break_before);
            }
            own = self.laid().first(id);
        }
        None
    }

    fn break_after(&self, id: BoxId) -> Option<BreakAround> {
        let mut own = Some(id);
        while let Some(id) = own {
            let style = self.style(id);
            if self.is_forced(style.break_after) {
                return Some(style.break_after);
            }
            own = self.laid().last(id);
        }
        None
    }

    /// Index of the page at a place of the strip.
    fn page_at(&mut self, y: f64) -> Result<usize> {
        while self.end_of_pages() <= y + TOLERANCE || self.paged.pages.is_empty() {
            self.add_page(false)?;
        }
        let pages = &self.paged.pages;
        let after = pages.partition_point(|page| page.top <= y + TOLERANCE);
        Ok(after.saturating_sub(1))
    }

    fn end_of_pages(&self) -> f64 {
        let last = self.paged.pages.last();
        let start = self.flow.as_ref().map_or(0.0, |flow| flow.base());
        last.map_or(start, |page| page.top + f64::from(page.height))
    }

    fn add_page(&mut self, is_blank: bool) -> Result<usize> {
        if self.flow.is_some() {
            return self.add_column();
        }
        let index = self.paged.pages.len();
        if index >= self.limits.max_pages {
            return Err(Error::LimitExceeded {
                limit: "max_pages",
                max: self.limits.max_pages as u64,
            });
        }
        self.watch.check()?;
        let form = self.forms.form(self.name.as_ref(), index, is_blank);
        self.paged.pages.push(PageInfo {
            top: self.end_of_pages(),
            height: form.area()[1].max(1.0),
            form,
            is_used: false,
            is_blank,
            end: 0.0,
        });
        Ok(index)
    }

    /// End of the part of a page that content can use.
    fn bottom(&self, page: usize) -> f64 {
        let own = &self.paged.pages[page];
        own.top + f64::from(own.height - self.reserved[1])
    }

    /// Top of the next page, below the head of a table.
    fn next_top(&mut self, page: usize) -> Result<f64> {
        while self.paged.pages.len() <= page + 1 {
            self.add_page(false)?;
        }
        Ok(self.paged.pages[page + 1].top + f64::from(self.reserved[0]))
    }

    /// Height that content has on a page.
    fn room(&self, page: usize) -> f64 {
        f64::from(self.paged.pages[page].height - self.reserved[0] - self.reserved[1])
    }

    /// Starts a new page of the current kind for a box that has to be on one.
    fn forced(&mut self, y: f64, kind: BreakAround) -> Result<f64> {
        let page = self.page_at(y)?;
        let own = &self.paged.pages[page];
        // An empty page is new enough.
        let is_new = (y - own.top).abs() <= TOLERANCE && !own.is_used;
        let mut next = if is_new { page } else { page + 1 };
        // Pages that nobody has used yet can be of another kind.
        let first_unused = self.paged.pages.iter().rposition(|page| page.is_used);
        let first_unused = first_unused.map_or(0, |last| last + 1).max(next);
        self.paged.pages.truncate(first_unused);
        next = next.max(first_unused);
        if let Some(flow) = self.flow.as_ref().filter(|_| kind != BreakAround::Column) {
            next = flow.next_page(next);
        }
        let is_column = self.flow.is_some();
        let is_right = |page: usize| page.is_multiple_of(2);
        let fits = |page: usize| match kind {
            _ if is_column => true,
            BreakAround::Left => !is_right(page),
            BreakAround::Right => is_right(page),
            _ => true,
        };
        while self.paged.pages.len() < next {
            self.add_page(false)?;
        }
        if !fits(next) {
            let blank = self.add_page(true)?;
            self.paged.pages[blank].is_used = true;
            next += 1;
        }
        while self.paged.pages.len() <= next {
            self.add_page(false)?;
        }
        Ok(self.paged.pages[next].top)
    }

    fn mark_used(&mut self, from: f64, to: f64) -> Result<()> {
        let to = to.min(self.clip);
        if to - from <= 0.0 {
            return Ok(());
        }
        let first = self.page_at(from)?;
        // What is a little over the end of a page does not need the next one.
        let last = self.page_at((to - 2.0 * TOLERANCE).max(from))?;
        for page in &mut self.paged.pages[first..=last] {
            page.is_used = true;
        }
        Ok(())
    }

    /// Where something starts whose first part has a height: here, or on the next page.
    fn fitted(&mut self, y: f64, lead: f64) -> Result<f64> {
        if self.solid > 0 {
            return Ok(y);
        }
        let page = self.page_at(y)?;
        let start = self.paged.pages[page].top + f64::from(self.reserved[0]);
        if y < start {
            // Below the head of the table on this page.
            return self.fitted(start, lead);
        }
        let fits = y + lead <= self.bottom(page) + TOLERANCE;
        if fits || y <= start + TOLERANCE || lead > self.room(page) + TOLERANCE {
            return Ok(y);
        }
        self.next_top(page)
    }

    /// Gives a box and what is inside of it their places, and returns its height.
    fn place(&mut self, id: BoxId, x: f32, y: f64) -> Result<f32> {
        let tree = &self.trees[self.tree];
        let node = &tree[id];
        let own = &self.boxes.all[id];
        let old = node.layout.size.height;
        let is_beside = usize::from(!matches!(own.kind, Kind::Block));
        self.beside += is_beside;
        let outer = self.inherited.clone();
        if own.style.page.is_some() {
            self.inherited.clone_from(&own.style.page);
        }
        let is_solid = self.laid().is_whole(id) && {
            let page = self.page_at(y)?;
            y + f64::from(old) <= self.bottom(page) + TOLERANCE
        };
        let is_cut = !is_solid && self.solid == 0 && self.laid().is_whole(id);
        if let Some(flow) = &mut self.flow {
            flow.is_cut |= is_cut;
        }
        let is_solid = is_solid || matches!(own.kind, Kind::Image(_) | Kind::Code(_));
        self.solid += usize::from(is_solid);
        let clip = self.clip;
        if own.style.clips[1] && matches!(own.style.height, Size::Length(_)) {
            self.clip = clip.min(y + f64::from(old));
        }
        let around = self.flat;
        let flat = around + f64::from(node.layout.location.y);
        let (down, count) = (f64::from(node.shift), self.moves.len());
        self.moved(flat, y);
        self.flat = flat + down;
        let mut height = match &own.kind {
            Kind::Image(_) | Kind::Code(_) => old,
            Kind::Inline(inline) => self.lines(id, inline, x, y)?,
            Kind::Table(table) => self.table(id, table, x, y)?,
            Kind::Block => self.block(id, x, y)?,
            Kind::Flex | Kind::Grid => self.bands_of(id, x, y)?,
            Kind::Columns(style) => self.columns(id, style, x, y)?,
        };
        self.flat = flat;
        if matches!(own.kind, Kind::Columns(_)) {
            // Places in columns say nothing about what is around them.
            self.moves.truncate(count);
        }
        // A height that the author gives does not grow.
        if matches!(own.style.height, Size::Length(_))
            && !matches!(own.kind, Kind::Table(_) | Kind::Inline(_))
            && own.style.display != crate::css::style::Display::TableCell
        {
            height = old;
        }
        self.paged.places[id] = Place {
            x,
            y,
            width: node.layout.size.width,
            height,
            tree: self.tree,
            is_set: true,
        };
        if let Some(Marker::Box(marker)) = own.marker.as_deref() {
            // It is where the item is, in the same layout.
            self.paged.places[*marker].tree = self.tree;
        }
        if shows(&own.style) || matches!(own.kind, Kind::Image(_) | Kind::Code(_)) {
            self.mark_used(y, y + f64::from(height))?;
        }
        // The space below the last block in a column does not count.
        let is_inside = self.flow.as_ref().is_some_and(|flow| flow.content != id);
        if is_inside && !own.style.is_out_of_flow() {
            let is_leaf = own.children.is_empty() && !matches!(own.kind, Kind::Inline(_));
            self.reach(y, height, is_leaf)?;
        }
        // What refers to the first page stays there when the document grows.
        let is_page = id == self.boxes.root && own.style.position == Position::Static;
        let grown = if is_page { 0.0 } else { height - old };
        for hoisted in &node.hoisted {
            let own = tree[*hoisted].layout;
            let style = self.style(*hoisted);
            let shift = match (style.inset[0], style.inset[2]) {
                (Some(_), _) => 0.0,
                (None, Some(_)) => f64::from(grown),
                (None, None) => {
                    // It is where it would be in the text.
                    let at = flat + down + f64::from(own.location.y);
                    let mut before = self.moves.iter().rev();
                    let found = before.find(|(top, _)| *top <= at + 0.01);
                    down + found.map_or(0.0, |(_, shift)| shift - (y - flat))
                }
            };
            let top = y + f64::from(own.location.y) + shift;
            let page = self.page_at(top.max(0.0))?;
            let is_whole = f64::from(own.size.height) <= self.room(page);
            self.solid += usize::from(is_whole);
            let count = self.moves.len();
            self.place(*hoisted, x + own.location.x, top)?;
            self.moves.truncate(count);
            self.solid -= usize::from(is_whole);
            if style.inset[0].is_some() && style.inset[2].is_some() && style.height == Size::Auto {
                self.paged.places[*hoisted].height += grown;
            }
        }
        self.solid -= usize::from(is_solid);
        self.clip = clip;
        self.beside -= is_beside;
        self.inherited = outer;
        self.flat = around;
        Ok(height)
    }

    /// Remembers how far something moved, for what is below it.
    fn moved(&mut self, flat: f64, y: f64) {
        let last = self.moves.last().map_or(0.0, |(_, shift)| *shift);
        if (y - flat - last).abs() > 0.001 {
            self.moves.push((flat, y - flat));
        }
    }

    /// Blocks one below the other.
    fn block(&mut self, id: BoxId, x: f32, y: f64) -> Result<f32> {
        let node = &self.trees[self.tree][id];
        let (old, down) = (node.layout.size.height, node.shift);
        let mut shift = 0.0;
        let mut lowest = 0.0_f64;
        let mut before: Option<(BoxId, f64)> = None;
        let children: Vec<BoxId> = self.laid().in_flow(id).collect();
        for (index, child) in children.iter().copied().enumerate() {
            let style = self.style(child);
            let is_new_page = self.solid == 0
                && !style.float.is_floated()
                && self.change_page(child, before.map(|(id, _)| id), y, &mut shift)?;
            let mut own = self.trees[self.tree][child].layout;
            let mut top = own.location.y + down;
            let mut at = y + f64::from(top) + shift;
            if self.solid == 0 {
                if let Some((_, end)) = before.filter(|_| !is_new_page) {
                    // Space between blocks does not go on after the end of a page, but a
                    // box keeps its margin on a page that it asked for.
                    let (page, last) = (self.page_at(at)?, self.page_at(end - TOLERANCE)?);
                    if page > last && !style.float.is_floated() {
                        let start = self.paged.pages[last + 1].top + f64::from(self.reserved[0]);
                        at = at.min(start).max(end);
                    }
                }
                let page = self.page_at(at)?;
                let room = self.room(page);
                // The first box of several that are kept together has decided where these start. If
                // a page has no room for all of them, they go on as others do.
                let is_kept = before
                    .filter(|_| !is_new_page)
                    .is_some_and(|(before, _)| self.laid().are_kept(before, child));
                let lead = match is_kept {
                    true => self.laid().lead(child, room),
                    false => self.lead_with_next(&children[index..], room),
                };
                at = self.fitted(at, lead)?;
                if self.first == Some(self.tree) && self.beside == 0 && self.page_at(at)? > 0 {
                    self.tree = self.tree_at(1);
                    own = self.trees[self.tree][child].layout;
                    top = own.location.y + down;
                }
            }
            let height = self.place(child, x + own.location.x, at)?;
            let end = at + f64::from(height);
            lowest = lowest.max(end - y);
            if style.float.is_floated() {
                continue;
            }
            shift = at + f64::from(height) - y - f64::from(top + own.size.height);
            before = Some((child, end));
        }
        let inside = f64::from(node.layout.padding.bottom + node.layout.border.bottom);
        let old = f64::from(old);
        let grown = old + shift.max(0.0);
        // Floats only make a box higher that was high enough for them.
        Ok(
            match lowest + inside > grown && lowest + inside > old && real(shift.abs()) != 0.0 {
                true if self.is_apart(id) => lowest + inside,
                _ => grown,
            } as f32,
        )
    }

    fn is_apart(&self, id: BoxId) -> bool {
        use crate::css::style::Display;
        matches!(
            self.style(id).display,
            Display::FlowRoot | Display::InlineBlock | Display::TableCell
        )
    }

    /// The lead of the first of several boxes with those that it should not be parted from.
    fn lead_with_next(&self, children: &[BoxId], room: f64) -> f64 {
        let nodes = &self.trees[self.tree];
        let first = nodes[children[0]].layout.location.y;
        let mut end = 0.0;
        for (index, child) in children.iter().copied().enumerate() {
            let layout = &nodes[child].layout;
            let top = f64::from(layout.location.y - first);
            let bottom = top + f64::from(layout.size.height);
            let next = children.get(index + 1);
            if next.is_some_and(|next| self.laid().are_kept(child, *next)) && bottom <= room {
                end = bottom;
                continue;
            }
            let lead = top + self.laid().lead(child, room);
            return if lead <= room || index == 0 {
                lead
            } else {
                end
            };
        }
        end
    }

    /// Starts a new page before a box if it or the one before it asks for one, or if it is
    /// for another kind of page. Tells whether it did.
    fn change_page(
        &mut self,
        id: BoxId,
        before: Option<BoxId>,
        y: f64,
        shift: &mut f64,
    ) -> Result<bool> {
        let asked = before.and_then(|before| self.break_after(before));
        let asked = asked.or_else(|| self.break_before(id));
        let own = first_name(self.boxes, id).or_else(|| self.inherited.clone());
        // Kinds of pages only change between blocks that are one below the other.
        let is_other = own != self.name && self.beside == 0;
        if asked.is_none() && !is_other {
            return Ok(false);
        }
        let node = &self.trees[self.tree][id];
        let at = y + f64::from(node.layout.location.y) + *shift;
        let at = match before {
            Some(before) => {
                let place = &self.paged.places[before];
                place.y + f64::from(place.height)
            }
            None => at,
        };
        if is_other {
            self.name = own;
        }
        self.mark(id);
        let kind = asked.unwrap_or(BreakAround::Page);
        let page = self.page_at(at)?;
        if before.is_none() && !self.paged.pages[page].is_used {
            // Only the space around it is before it, so it is where it asks to be.
            let start = self.paged.pages[page].top;
            let top = self.forced(start, kind)?;
            *shift += top - start;
            self.change_tree(top)?;
            return Ok(true);
        }
        let top = self.forced(at, kind)?;
        self.change_tree(top)?;
        let layout = &self.trees[self.tree][id].layout;
        let margin = f64::from(layout.margin.top.max(0.0));
        *shift = top + margin - y - f64::from(layout.location.y);
        Ok(true)
    }

    /// Takes the layout for a page at whose top a box is.
    fn change_tree(&mut self, top: f64) -> Result<()> {
        if self.beside == 0 {
            let page = self.page_at(top)?;
            self.tree = self.tree_at(page);
        }
        Ok(())
    }

    /// The layout for a page of the current kind.
    fn tree_at(&self, page: usize) -> usize {
        let first = self.first.filter(|_| page == 0);
        first.unwrap_or_else(|| self.of_name.get(&self.name).copied().unwrap_or(0))
    }

    /// Rows of boxes side by side.
    fn bands_of(&mut self, id: BoxId, x: f32, y: f64) -> Result<f32> {
        let nodes = &self.trees[self.tree];
        let old = nodes[id].layout.size.height;
        let mut shift = 0.0;
        let mut before: Option<Vec<BoxId>> = None;
        for (top, row) in self.laid().bands(id) {
            let mut at = y + f64::from(top) + shift;
            if self.solid == 0 {
                let asked = before
                    .iter()
                    .flatten()
                    .find_map(|id| self.break_after(*id))
                    .or_else(|| row.iter().find_map(|id| self.break_before(*id)));
                row.iter().for_each(|id| self.mark(*id));
                let page = self.page_at(at)?;
                let is_start = before.is_none() && !self.paged.pages[page].is_used;
                if let Some(kind) = asked.filter(|_| !is_start) {
                    at = self.forced(at, kind)?;
                } else {
                    let lead = self.laid().band_lead(top, &row, self.room(page));
                    at = self.fitted(at, lead)?;
                }
            }
            // Boxes below others in the same row move with these.
            let mut done: Vec<(f32, f64)> = Vec::new();
            let mut ends = [0.0_f32; 2];
            for child in &row {
                let own = nodes[*child].layout;
                let above = done.iter().filter(|(end, _)| *end <= own.location.y + 0.01);
                let grown = above.map(|(_, grown)| *grown).fold(0.0, f64::max);
                let mut own_at = at + f64::from(own.location.y - top) + grown;
                if self.solid == 0 && own.location.y > top {
                    let page = self.page_at(own_at)?;
                    let lead = self.laid().lead(*child, self.room(page));
                    own_at = self.fitted(own_at, lead)?;
                }
                let height = self.place(*child, x + own.location.x, own_at)?;
                let end = own_at + f64::from(height) - y;
                let old_end = own.location.y + own.size.height;
                done.push((
                    old_end,
                    end - f64::from(old_end) - (at - y - f64::from(top)),
                ));
                ends = [ends[0].max(old_end), ends[1].max(end as f32)];
            }
            // Boxes that were as high as the row stay so.
            for child in &row {
                let own = nodes[*child].layout;
                let was_full = (own.location.y + own.size.height - ends[0]).abs() < 0.01;
                let place = &mut self.paged.places[*child];
                let missing = y + f64::from(ends[1]) - place.y - f64::from(place.height);
                let is_auto = !matches!(self.boxes.all[*child].style.height, Size::Length(_));
                if was_full && is_auto && missing > 0.0 {
                    place.height += missing as f32;
                }
            }
            shift = f64::from(ends[1] - ends[0]);
            before = Some(row);
        }
        Ok((f64::from(old) + shift.max(0.0)) as f32)
    }

    fn lines(&mut self, id: BoxId, inline: &crate::boxes::Inline, x: f32, y: f64) -> Result<f32> {
        let node = &self.trees[self.tree][id];
        let lines = node.lines.clone();
        let style = &inline.spans[0].style.text;
        let edge = node.layout.padding.top + node.layout.border.top;
        let mut shift = 0.0;
        let mut tops = Vec::with_capacity(lines.len());
        // First line on the page.
        let mut start = 0;
        for (index, line) in lines.iter().enumerate() {
            let mut at = y + f64::from(line.top + edge) + shift;
            if self.solid == 0 && index >= start {
                let page = self.page_at(at)?;
                let end = at + f64::from(line.height);
                let top = self.paged.pages[page].top + f64::from(self.reserved[0]);
                let is_first = at <= top + TOLERANCE;
                if at < top - TOLERANCE {
                    shift += top - at;
                    at = top;
                }
                let bottom = self.bottom(page);
                if let Some(flow) = &mut self.flow {
                    flow.is_cut |= is_first && end > bottom + TOLERANCE;
                }
                // A line that ended just where the page does leaves this one on the next.
                let begins = is_first && index > start && tops[index - 1] < top - TOLERANCE;
                if begins || (end > self.bottom(page) + TOLERANCE && !is_first) {
                    // The next page gets as many lines as the style wants, if enough stay.
                    let left = lines.len() - index;
                    let back = style.widows.saturating_sub(left);
                    let stays = index - start;
                    let least = if start == 0 { style.orphans } else { 1 };
                    let back = if stays >= back + least { back } else { 0 };
                    let first = index - back;
                    let before = y + f64::from(lines[first].top + edge) + shift;
                    let next = if begins { top } else { self.next_top(page)? };
                    shift += next - before;
                    for (own, line) in tops[first..].iter_mut().zip(&lines[first..]) {
                        *own = y + f64::from(line.top + edge) + shift;
                    }
                    let own = f64::from(lines[first].top + edge);
                    self.moved(self.flat + own, y + own + shift);
                    at = y + f64::from(line.top + edge) + shift;
                    start = first;
                }
            }
            tops.push(at);
        }
        for (line, top) in lines.iter().zip(&tops) {
            if !line.placed.is_empty() {
                self.mark_used(*top, *top + f64::from(line.height))?;
            }
            if self.flow.is_some() {
                self.reach(*top, line.height, false)?;
            }
        }
        // Boxes in the lines are where these are.
        self.solid += 1;
        for (line, top) in lines.iter().zip(&tops) {
            for own in &line.placed {
                if let crate::line::PlacedContent::Box(id) = own.content {
                    let at = self.trees[self.tree][id].layout.location;
                    let inside = f64::from(at.y - line.top - edge);
                    self.place(id, x + at.x, top + inside)?;
                }
            }
        }
        self.solid -= 1;
        for (_, piece) in &inline.pieces {
            if let Piece::Float(id) = piece {
                let at = self.trees[self.tree][*id].layout.location;
                let line = lines.iter().rposition(|line| line.top <= at.y + 0.01);
                let moved = line.map_or(0.0, |line| {
                    tops[line] - y - f64::from(lines[line].top + edge)
                });
                let own = y + f64::from(at.y) + moved;
                let page = self.page_at(own)?;
                let lead = self.laid().lead(*id, self.room(page));
                let own = self.fitted(own, lead)?;
                self.place(*id, x + at.x, own)?;
            }
        }
        if shift != 0.0 {
            self.paged.lines.insert(id, tops);
        }
        Ok((f64::from(node.layout.size.height) + shift) as f32)
    }

    fn table(&mut self, id: BoxId, table: &Table, x: f32, y: f64) -> Result<f32> {
        let nodes = &self.trees[self.tree];
        let layout = nodes[id].layout;
        let Some(grid) = nodes[id].grid.clone() else {
            return Ok(layout.size.height);
        };
        for caption in &table.captions {
            let at = nodes[*caption].layout.location;
            if at.y <= grid.area[0] {
                self.place(*caption, x + at.x, y + f64::from(at.y))?;
            }
        }
        let count = table.rows.len();
        let page_height = {
            let page = self.page_at(y)?;
            self.paged.pages[page].height
        };
        // What every page repeats, with its height.
        let height_of = |[start, end]: [usize; 2]| {
            let next = grid
                .rows
                .get(end)
                .map_or(grid.rows[end - 1][0] + grid.rows[end - 1][1], |row| row[0]);
            next - grid.rows[start][0]
        };
        let outer = self.reserved;
        // Tables around this one repeat theirs on the same pages.
        let mut used = outer[0] + outer[1];
        let repeated = table.repeated().map(|rows| {
            let rows = rows.filter(|[start, end]| end - start < count)?;
            let height = height_of(rows);
            let most = page_height * MAX_REPEATED;
            let fits = height <= most && used + height <= 2.0 * most && self.solid == 0;
            used += if fits { height } else { 0.0 };
            fits.then_some((rows, height))
        });
        let earlier = self.paged.repeats.len();
        let [mut head, mut foot] = repeated.map(|own| own.map_or(0.0, |(_, height)| height));
        // Halves of shared borders are above the head and below the foot on every page.
        let outside = nodes[id].shared.as_ref().map(|shared| shared.outside());
        let [edge, _, under, _] = outside.unwrap_or_default();
        let edge = repeated[0].map_or(0.0, |_| edge);
        head += edge;
        // The space that separates the foot from the rows is free on every page.
        let gap = repeated[1].map_or(0.0, |([start, _], _)| {
            let before = start.checked_sub(1).map(|row| grid.rows[row]);
            before.map_or(0.0, |[top, height]| grid.rows[start][0] - top - height)
        });
        foot += gap + repeated[1].map_or(0.0, |_| under);
        let head_end = repeated[0].map_or(0, |(rows, _)| rows[1]);
        let foot_start = repeated[1].map_or(count, |(rows, _)| rows[0]);
        let mut shift = 0.0;
        let mut rows: Vec<[f64; 2]> = Vec::with_capacity(count);
        for row in 0..count {
            let [top, height] = grid.rows[row];
            let mut at = y + f64::from(top) + shift;
            let is_body = (head_end..foot_start).contains(&row);
            self.reserved = match is_body {
                true => [outer[0] + head, outer[1] + foot],
                false => outer,
            };
            let page = self.page_at(at)?;
            if self.solid == 0 && is_body {
                let style = &table.rows[row].style;
                let after = row
                    .checked_sub(1)
                    .map(|row| table.rows[row].style.break_after);
                let is_group_start = table.rows[row].group.map(|group| &table.groups[group]);
                let group = is_group_start.filter(|group| group.rows[0] == row);
                let asked = [
                    Some(style.break_before),
                    after,
                    group.map(|group| group.style.break_before),
                ];
                let asked = asked.into_iter().flatten().find(|own| self.is_forced(*own));
                if let (Some(kind), true) = (asked, row > head_end) {
                    at = self.forced(at, kind)? + f64::from(self.reserved[0]);
                } else if row > head_end || head_end == 0 {
                    let room = self.room(page);
                    let start = self.paged.pages[page].top + f64::from(self.reserved[0]);
                    let left = self.bottom(page) + TOLERANCE - at.max(start);
                    // The first part of a row that starts some way below this one. If the whole
                    // row fits, nothing has to be known about what is in it.
                    let lead_of = |this: &Self, row: usize| {
                        let [own, height] = grid.rows[row];
                        let down = f64::from(own - top);
                        let whole = down + f64::from(height);
                        match whole <= left && table.rows[row].source.is_some() {
                            true => whole,
                            false => down + this.laid().row_lead(id, table, row, room),
                        }
                    };
                    let mut lead = lead_of(self, row);
                    // A group that stays together, or a row that goes with the next one.
                    if let Some(group) = group
                        && group.style.break_inside_avoid
                        && group.kind == crate::css::style::Display::TableBody
                    {
                        let whole = f64::from(height_of(group.rows));
                        lead = if whole <= room { whole } else { lead };
                    }
                    let is_kept = |row: usize| {
                        table.rows[row].style.break_after == BreakAround::Avoid
                            || table.rows[row + 1].style.break_before == BreakAround::Avoid
                    };
                    let mut next = row;
                    // As with blocks, the first of these rows decides for all.
                    let is_first = row == head_end || !is_kept(row - 1);
                    while is_first && next + 1 < foot_start && is_kept(next) {
                        next += 1;
                        let all = lead_of(self, next);
                        if all > room {
                            break;
                        }
                        lead = lead.max(all);
                    }
                    at = self.fitted(at, lead)?;
                }
            } else if self.solid == 0 && row == foot_start {
                at = self.fitted(at, f64::from(foot - gap))?;
            }
            let grown = if table.rows[row].source.is_none() {
                self.cells(id, table.row_cells(row), x, at)?
            } else {
                let is_divided = self.is_divided(at, height)?;
                match grid.shows[row] {
                    Shows::Beyond => self.look(id, table, row, x, at, is_divided)?,
                    _ if self.solid == 0 && is_divided => self.look(id, table, row, x, at, true)?,
                    Shows::Inside => {
                        self.mark_used(at, at + f64::from(height))?;
                        0.0
                    }
                    Shows::Nothing => 0.0,
                }
            };
            let height = f64::from(height) + grown;
            // The head and foot on the pages that this row brings.
            let last_end = rows.last().map(|[top, height]| top + height);
            // Rows can end exactly where their page does, which is still on it.
            let first = self.page_at(last_end.map_or(at, |end| end - 2.0 * TOLERANCE))?;
            let last = self.page_at((at + height - 2.0 * TOLERANCE).max(at))?;
            if is_body && self.solid == 0 {
                let starts = self.page_at(at)?;
                for page in first..last {
                    let own = [
                        repeated[0].map(|(rows, _)| {
                            let top = self.paged.pages[page + 1].top + f64::from(outer[0] + edge);
                            (rows, self.paged.pages[page + 1].top, top)
                        }),
                        repeated[1].map(|(rows, _)| {
                            let end = match last_end {
                                // After the last row, if the next one starts on another page.
                                Some(end) if page == first && starts > first => {
                                    self.bottom(page).min(end + f64::from(gap))
                                }
                                _ => self.bottom(page),
                            };
                            (rows, self.paged.pages[page].top, end)
                        }),
                    ];
                    for (rows, page, top) in own.into_iter().flatten() {
                        self.paged.repeats.push(Repeat {
                            table: id,
                            rows,
                            page,
                            shift: top,
                        });
                    }
                }
            }
            rows.push([at, height]);
            shift = at + height - y - f64::from(top + grid.rows[row][1]);
        }
        self.reserved = outer;
        // Where the foot itself is, from which it moves, is only known now.
        let own = self.paged.repeats[earlier..].iter_mut();
        for own in own.filter(|own| own.table == id) {
            own.shift -= rows[own.rows[0]][0];
        }
        if table.is_long {
            let around = Around {
                reserved: [outer[0] + head, outer[1] + foot],
                solid: self.solid,
                name: self.name.clone(),
                inherited: self.inherited.clone(),
            };
            self.paged.around.insert(id, around);
        }
        for cell in &table.cells {
            let end = rows[cell.row + cell.down - 1];
            let place = &mut self.paged.places[cell.index];
            place.height = (end[0] + end[1] - place.y) as f32;
        }
        self.paged.rows.insert(id, rows);
        for caption in &table.captions {
            let at = nodes[*caption].layout.location;
            if at.y > grid.area[0] {
                self.place(*caption, x + at.x, y + f64::from(at.y) + shift)?;
            }
        }
        Ok((f64::from(layout.size.height) + shift) as f32)
    }
}

/// The kind of page that a box or the first one inside of it asks for.
pub(crate) fn first_name(boxes: &Boxes, id: BoxId) -> Option<Rc<str>> {
    let mut own = Some(id);
    while let Some(id) = own {
        let this = &boxes.all[id];
        if let Some(name) = &this.style.page {
            return Some(name.clone());
        }
        if !matches!(this.kind, Kind::Block) {
            return None;
        }
        let mut children = this.children.iter().copied();
        own = children.find(|id| !boxes.all[*id].style.is_out_of_flow());
    }
    None
}

/// What something grew or moved by, without the noise of the sums before, which thousands of
/// rows would add up.
fn real(grown: f64) -> f64 {
    if grown < 0.01 { 0.0 } else { grown }
}

/// Whether a box shows even without content.
pub(crate) fn shows(style: &Style) -> bool {
    style
        .background_color
        .is_none_or(|color| color.is_visible())
        || style.backgrounds.iter().any(|own| own.image.is_some())
        || style.border_widths().iter().any(|width| *width > 0.0)
}

/// All kinds of pages that boxes ask for.
pub(crate) fn names(boxes: &Boxes) -> Vec<Option<Rc<str>>> {
    let mut all = vec![None];
    for own in &boxes.all {
        if own.style.page.is_some() && !all.contains(&own.style.page) {
            all.push(own.style.page.clone());
        }
    }
    all
}
