//! Rows of long tables, whose boxes are only there while somebody needs them.
//!
//! The boxes of all cells of a table with thousands of rows take far more memory than the
//! document. So the body of such a table keeps what makes a row again, and its rows get
//! their boxes a few at a time: for the widths of the columns, for their heights, where a page
//! ends within them, and when their pages are drawn.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use foliarch_core::{Diagnostics, Limits, Result};

use crate::assets::Assets;
use crate::boxes::{BoxId, Boxes, Builder, Inline, Kind, Known};
use crate::css::cascade::Cascade;
use crate::css::sheet::FontFace;
use crate::dom::Document;
use crate::fonts::Fonts;
use crate::layout::{Node, Tree};
use crate::line::{Prepared, prepare};
use crate::pages::{self, Paged, Paginator, Place};
use crate::paint::{self, Fixed, Painter};
use crate::sheets::PageForms;
use crate::table::{Grid, Shared, TableCell, TableRow};
use crate::watch::Watch;

/// Distance in pixels over which content of a row can reach into other pages.
const REACH: f64 = 1000.0;

/// Makes the boxes of rows again.
pub(crate) trait Loads {
    /// Adds the boxes of rows to others, and tells their cells.
    fn boxes(&self, rows: Vec<(usize, TableRow)>, boxes: Boxes) -> (Boxes, Vec<TableCell>);

    fn prepare(&self, inline: &Inline, fonts: &mut Fonts<'_>) -> Result<Prepared>;

    /// Adds the boxes of rows to others and lays them out as the table has them.
    fn load(&self, rows: Vec<(usize, TableRow)>, table: &Form, own: Loaded) -> Result<Loaded>;
}

/// What the rows of a table have in common.
pub(crate) struct Form {
    pub grid: Rc<Grid>,
    pub shared: Option<Rc<Shared>>,
    pub is_rtl: bool,
}

impl Form {
    /// That of a table with its layout.
    pub fn new(boxes: &Boxes, nodes: &[Node], id: BoxId) -> Option<Self> {
        Some(Self {
            grid: nodes[id].grid.clone()?,
            shared: nodes[id].shared.clone(),
            is_rtl: boxes.all[id].style.text.rtl,
        })
    }
}

/// Boxes with their layout.
pub(crate) struct Loaded {
    pub boxes: Boxes,
    pub nodes: Vec<Node>,
    /// Cells of the rows that were added.
    pub cells: Vec<TableCell>,
}

impl Loaded {
    pub fn laid(&self) -> pages::Laid<'_> {
        pages::Laid {
            boxes: &self.boxes,
            nodes: &self.nodes,
            loader: None,
        }
    }

    pub fn new() -> Self {
        Self {
            boxes: Boxes::new(),
            nodes: Vec::new(),
            cells: Vec::new(),
        }
    }
}

pub(crate) struct Loader<'s, 'd, 'l> {
    pub document: &'d Document,
    pub cascade: RefCell<&'s mut Cascade<'d>>,
    pub assets: RefCell<&'s mut Assets<'d>>,
    pub fonts: &'s RefCell<Fonts<'l>>,
    pub faces: &'s [FontFace],
    pub known: &'s Known,
    pub watch: &'s Watch,
}

impl Loads for Loader<'_, '_, '_> {
    fn boxes(&self, rows: Vec<(usize, TableRow)>, boxes: Boxes) -> (Boxes, Vec<TableCell>) {
        let mut cascade = self.cascade.borrow_mut();
        let mut assets = self.assets.borrow_mut();
        // Whoever read the table for the first time has reported them.
        let mut diagnostics = Diagnostics::default();
        let builder = Builder::new(
            self.document,
            &mut cascade,
            &mut assets,
            &mut diagnostics,
            self.known,
        );
        let out = builder.rows(rows, boxes);
        cascade.trim();
        out
    }

    fn prepare(&self, inline: &Inline, fonts: &mut Fonts<'_>) -> Result<Prepared> {
        prepare(inline, fonts, self.faces, &mut self.assets.borrow_mut())
    }

    fn load(&self, rows: Vec<(usize, TableRow)>, table: &Form, own: Loaded) -> Result<Loaded> {
        self.watch.check()?;
        let base = own.nodes.len();
        let (boxes, cells) = self.boxes(rows, own.boxes);
        let mut tree = Tree::with_rows(&boxes, own.nodes, self.fonts, self, self.watch)?;
        tree.fit_cells(&cells, table.shared.as_deref());
        tree.find_floats(cells.iter().map(|cell| cell.index));
        tree.lay_rows(&cells, &table.grid, table.is_rtl);
        tree.finish(base);
        let nodes = tree.into_nodes()?;
        Ok(Loaded {
            boxes,
            nodes,
            cells,
        })
    }
}

/// A document with its layout, whose long tables get the rows for some of the pages.
pub(crate) struct Laid {
    pub boxes: Boxes,
    pub trees: Vec<Vec<Node>>,
    pub paged: Paged,
    /// Cells and children of the tables without the rows that were added.
    before: Vec<(BoxId, Vec<TableCell>, Vec<BoxId>)>,
    base: usize,
}

/// What it takes to give rows their places again.
pub(crate) struct Placing<'p, 'd> {
    pub loader: &'p dyn Loads,
    pub forms: &'p mut PageForms<'d>,
    pub limits: &'p Limits,
    pub watch: &'p Watch,
}

impl Laid {
    pub fn new(boxes: Boxes, trees: Vec<Vec<Node>>, paged: Paged) -> Self {
        Self {
            base: boxes.all.len(),
            boxes,
            trees,
            paged,
            before: Vec::new(),
        }
    }

    pub fn painter<'s, 'd, 'l>(
        &self,
        shared: paint::Shared<'s, 'd, 'l>,
        fixed: Option<Fixed>,
    ) -> Painter<'s, '_, 'd, 'l, '_> {
        let pages = &self.paged.pages;
        Painter::new(shared, &self.boxes, &self.trees, &self.paged, pages, fixed)
    }

    /// Tables whose rows are missing.
    pub fn tables(&self) -> Vec<BoxId> {
        let all = self.boxes.all[..self.base].iter().enumerate();
        let is_long = |own: &Kind| matches!(own, Kind::Table(table) if table.is_long);
        all.filter(|(id, own)| is_long(&own.kind) && self.paged.places[*id].is_set)
            .map(|(id, _)| id)
            .collect()
    }

    /// Number of boxes and rows that are looked at whenever something is drawn.
    pub fn count(&self) -> usize {
        let rows = self.tables().into_iter().map(|id| self.rows(id).len());
        self.base + rows.sum::<usize>()
    }

    fn rows(&self, id: BoxId) -> &[TableRow] {
        match &self.boxes.all[id].kind {
            Kind::Table(table) => &table.rows,
            _ => &[],
        }
    }

    /// Rows of a table with something whose place counts before pages are drawn.
    pub fn noted(&self, id: BoxId) -> Vec<usize> {
        let rows = self.rows(id).iter().enumerate();
        let noted = rows.filter(|(_, row)| row.source.as_ref().is_some_and(|own| own.is_noted));
        noted.map(|(index, _)| index).collect()
    }

    /// Adds the rows that are on some of the pages.
    pub fn load_pages(&mut self, pages: Range<usize>, with: &mut Placing) -> Result<()> {
        let from = self.paged.pages[pages.start].top - REACH;
        let to = self
            .paged
            .pages
            .get(pages.end)
            .map_or(f64::MAX, |page| page.top + REACH);
        for id in self.tables() {
            let Some(rows) = self.paged.rows.get(&id) else {
                continue;
            };
            let first = rows.partition_point(|[top, height]| top + height < from);
            let last = rows.partition_point(|[top, _]| *top <= to);
            self.load(id, first..last.max(first), with)?;
        }
        Ok(())
    }

    /// Adds rows of a table, and tells their cells.
    pub fn load(
        &mut self,
        id: BoxId,
        rows: impl IntoIterator<Item = usize>,
        with: &mut Placing,
    ) -> Result<Vec<TableCell>> {
        let all = self.rows(id);
        let rows = rows.into_iter().map(|row| (row, all[row].clone()));
        let rows: Vec<_> = rows.filter(|(_, row)| row.source.is_some()).collect();
        let tree = self.paged.places[id].tree;
        let Some(form) = Form::new(&self.boxes, &self.trees[tree], id) else {
            return Ok(Vec::new());
        };
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        // Rows of a table in another layout can have come before.
        let count = self.boxes.all.len();
        self.trees[tree].resize_with(count, Node::default);
        let own = Loaded {
            boxes: std::mem::replace(&mut self.boxes, Boxes::new()),
            nodes: std::mem::take(&mut self.trees[tree]),
            cells: Vec::new(),
        };
        let own = with.loader.load(rows, &form, own)?;
        (self.boxes, self.trees[tree]) = (own.boxes, own.nodes);
        let place = Place {
            tree,
            ..Place::default()
        };
        self.paged.places.resize(self.boxes.all.len(), place);
        let paged = std::mem::take(&mut self.paged);
        let names = Default::default();
        let paginator = Paginator::new(
            &self.boxes,
            &self.trees,
            &names,
            None,
            with.forms,
            with.limits,
            with.watch,
        );
        self.paged = paginator.again(paged, id, &own.cells)?;

        let own_box = &mut self.boxes.all[id];
        if let Kind::Table(table) = &mut own_box.kind {
            let mut cells = table.cells.clone();
            cells.extend(&own.cells);
            // Those of the head come first, and those of the foot last.
            cells.sort_by_key(|cell| cell.row);
            let children = cells.iter().map(|cell| cell.index);
            let children = children.chain(table.captions.iter().copied()).collect();
            let children = std::mem::replace(&mut own_box.children, children);
            self.before
                .push((id, std::mem::replace(&mut table.cells, cells), children));
            table.index();
        }
        Ok(own.cells)
    }

    /// Drops all rows that were added.
    pub fn unload(&mut self) {
        for (id, cells, children) in self.before.drain(..).rev() {
            let own = &mut self.boxes.all[id];
            own.children = children;
            if let Kind::Table(table) = &mut own.kind {
                table.cells = cells;
                table.index();
            }
        }
        self.boxes.all.truncate(self.base);
        for tree in &mut self.trees {
            tree.truncate(self.base);
        }
        self.paged.forget(self.base);
    }
}
