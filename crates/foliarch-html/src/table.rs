//! Tables: columns whose widths follow from their cells, and rows.

use std::collections::VecDeque;
use std::rc::Rc;

use foliarch_core::{Error, Result};
use taffy::{
    AvailableSpace, Baselines, LayoutInput, LayoutOutput, OofCandidates, OofPositioningArea, Point,
    RequestedAxis, RunMode,
};

use crate::boxes::{BoxId, Boxes, Kind, Piece};
use crate::counters::Counters;
use crate::css::cascade::Added;
use crate::css::style::{Border, Display, LineStyle, Size, Style, VerticalAlign};
use crate::dom::NodeId;
use crate::layout::{Tree, right_edge};
use crate::pages::shows;

/// Most columns of a table.
pub(crate) const MAX_COLUMNS: usize = 10_000;

/// Most places of lines that cells share, which are rows times columns.
const MAX_SHARED: usize = 1 << 24;

/// Rows from which the body of a table is laid out in parts.
pub(crate) const LONG: usize = 5000;

/// Rows that have their boxes at the same time while a long table is laid out.
const PART: usize = 32;

/// Parts of a table in the order of the document.
#[derive(Default)]
pub(crate) struct Table {
    /// Whether rows of the body keep no boxes. See [`Source`].
    pub is_long: bool,
    /// Whether text goes around a box in one of these rows.
    pub has_floats: bool,
    pub values: SharedValues,
    pub captions: Vec<BoxId>,
    pub columns: Vec<Rc<Style>>,
    pub groups: Vec<TableGroup>,
    pub rows: Vec<TableRow>,
    pub cells: Vec<TableCell>,
    /// Number of columns.
    pub width: usize,
    /// First cell of each row in `cells`.
    pub starts: Vec<usize>,
}

pub(crate) struct TableGroup {
    pub kind: Display,
    pub style: Rc<Style>,
    pub element: Option<NodeId>,
    pub rows: [usize; 2],
}

#[derive(Clone)]
pub(crate) struct TableRow {
    pub style: Rc<Style>,
    pub group: Option<usize>,
    pub element: Option<NodeId>,
    /// What is kept of a row in a long table instead of the boxes of its cells.
    pub source: Option<Source>,
}

/// What it takes to make the boxes of a row again. Rows share what is equal.
#[derive(Clone)]
pub(crate) struct Source {
    pub before: Rc<Before>,
    pub borders: Rc<[CellBorders]>,
    /// Styles of its cells, if other rows have the same ones.
    pub styles: Option<Rc<[CellStyle]>>,
    /// Whether the place of something in it counts before pages are drawn.
    pub is_noted: bool,
}

/// The style of an element in a row and those of the boxes that rules add to it.
pub(crate) type CellStyle = (Rc<Style>, Added);

/// Rows whose values the next ones can share. Usually few kinds of rows take turns.
const SHARED: usize = 8;

/// The last different values that rows had.
pub(crate) struct Recent<T: ?Sized>(VecDeque<Rc<T>>);

impl<T: ?Sized> Default for Recent<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T: ?Sized> Recent<T> {
    /// A value that is the same as another one, and whether it was there before.
    pub fn share(&mut self, own: Rc<T>, is_same: impl Fn(&T, &T) -> bool) -> (Rc<T>, bool) {
        if let Some(known) = self.0.iter().find(|known| is_same(known, &own)) {
            return (known.clone(), true);
        }
        self.0.truncate(SHARED - 1);
        self.0.push_front(own.clone());
        (own, false)
    }
}

/// Values that the rows of a table that is read share.
#[derive(Default)]
pub(crate) struct SharedValues {
    pub before: Recent<Before>,
    pub borders: Recent<[CellBorders]>,
    pub styles: Recent<[CellStyle]>,
}

/// What a document has counted before a row.
#[derive(Clone, PartialEq)]
pub(crate) struct Before {
    pub counters: Counters,
    pub quotes: usize,
}

/// First column of a cell, how many it goes over, and its lines with their colours.
#[derive(Clone, PartialEq)]
pub(crate) struct CellBorders {
    pub column: usize,
    pub across: usize,
    pub border: [Border; 4],
}

impl CellBorders {
    pub fn new(cell: &TableCell, style: &Style) -> Self {
        Self {
            column: cell.column,
            across: cell.across,
            border: colored(style),
        }
    }
}

/// The lines around something, whose colour can be that of its text.
fn colored(style: &Style) -> [Border; 4] {
    style.border.map(|border| Border {
        color: Some(style.ink(border.color)),
        ..border
    })
}

impl TableRow {
    pub fn new(style: Rc<Style>, group: Option<usize>, element: Option<NodeId>) -> Self {
        Self {
            style,
            group,
            element,
            source: None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TableCell {
    pub index: BoxId,
    pub column: usize,
    pub row: usize,
    /// Columns and rows that it goes over.
    pub across: usize,
    pub down: usize,
}

impl TableCell {
    pub fn new(index: BoxId, [column, row]: [usize; 2], [across, down]: [usize; 2]) -> Self {
        Self {
            index,
            column,
            row,
            across,
            down,
        }
    }
}

impl Table {
    pub fn add_group(&mut self, kind: Display, style: Rc<Style>, element: Option<NodeId>) -> usize {
        self.groups.push(TableGroup {
            kind,
            style,
            element,
            rows: [self.rows.len(); 2],
        });
        self.groups.len() - 1
    }

    /// Whether a group is the head or foot, which every page can repeat.
    pub fn is_repeated(&self, group: Option<usize>) -> bool {
        let Some(group) = group else { return false };
        let kind = self.groups[group].kind;
        let is_first = self.groups.iter().position(|own| own.kind == kind) == Some(group);
        is_first && matches!(kind, Display::TableHead | Display::TableFoot)
    }

    pub fn end_group(&mut self, group: usize) {
        self.groups[group].rows[1] = self.rows.len();
    }

    /// Brings the head to the top and the foot to the bottom, and limits cells to the rows
    /// that there are.
    pub fn finish(&mut self) {
        self.values = SharedValues::default();
        let group_kind = |row: &TableRow| row.group.map(|group| self.groups[group].kind);
        let first_of = |kind: Display| self.groups.iter().position(|group| group.kind == kind);
        let (head, foot) = (first_of(Display::TableHead), first_of(Display::TableFoot));
        let _ = group_kind;
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        // Only the first head and foot have their place; others are usual rows.
        order.sort_by_key(|row| match self.rows[*row].group {
            Some(group) if Some(group) == head => 0,
            Some(group) if Some(group) == foot => 2,
            _ => 1,
        });
        for (index, group) in self.groups.iter_mut().enumerate() {
            let is_special = Some(index) == head || Some(index) == foot;
            if !is_special {
                group.kind = Display::TableBody;
            }
        }
        // A cell ends with its group.
        for cell in &mut self.cells {
            let end = match self.rows[cell.row].group {
                Some(group) => self.groups[group].rows[1].max(cell.row + 1),
                None => {
                    let rest = self.rows[cell.row..].iter();
                    cell.row + rest.take_while(|row| row.group.is_none()).count()
                }
            };
            cell.down = cell.down.min(end - cell.row).max(1);
        }
        if order.iter().enumerate().any(|(new, old)| new != *old) {
            let mut places = vec![0; order.len()];
            for (new, old) in order.iter().enumerate() {
                places[*old] = new;
            }
            for cell in &mut self.cells {
                cell.row = places[cell.row];
            }
            self.cells.sort_by_key(|cell| cell.row);
            let mut rows: Vec<Option<TableRow>> = self.rows.drain(..).map(Some).collect();
            let sorted = order.iter().filter_map(|old| rows[*old].take());
            self.rows = sorted.collect();
            for (index, group) in self.groups.iter_mut().enumerate() {
                let own = |row: &TableRow| row.group == Some(index);
                let start = self.rows.iter().position(own).unwrap_or(0);
                let count = self.rows.iter().filter(|row| own(row)).count();
                group.rows = [start, start + count];
            }
        }
        let widths = self.cells.iter().map(|cell| cell.column + cell.across);
        let sources = self.rows.iter().filter_map(|row| row.source.as_ref());
        let others = sources.filter_map(|own| own.borders.last());
        let widths = widths.chain(others.map(|own| own.column + own.across));
        self.width = widths
            .max()
            .unwrap_or(0)
            .max(self.columns.len().min(MAX_COLUMNS));
        self.index();
    }

    /// Finds the first cell of each row.
    pub fn index(&mut self) {
        self.starts = vec![0; self.rows.len() + 1];
        for cell in &self.cells {
            self.starts[cell.row + 1] += 1;
        }
        for row in 0..self.rows.len() {
            self.starts[row + 1] += self.starts[row];
        }
    }

    /// Rows that every page repeats at its top and bottom.
    pub fn repeated(&self) -> [Option<[usize; 2]>; 2] {
        [Display::TableHead, Display::TableFoot].map(|kind| {
            let mut groups = self.groups.iter();
            let group = groups.find(|group| group.kind == kind)?;
            (group.rows[1] > group.rows[0]).then_some(group.rows)
        })
    }

    pub fn row_cells(&self, row: usize) -> &[TableCell] {
        &self.cells[self.starts[row]..self.starts[row + 1]]
    }
}

/// Lines between cells that share them.
#[derive(Default)]
pub(crate) struct Shared {
    /// Lines above each row and below the last one, by column.
    pub across: Vec<Border>,
    /// Lines at the left of each column and at the right of the last one, by row.
    pub down: Vec<Border>,
    pub columns: usize,
}

impl Shared {
    pub fn above(&self, row: usize, column: usize) -> Border {
        self.across[row * self.columns + column]
    }

    pub fn left(&self, row: usize, column: usize) -> Border {
        self.down[row * (self.columns + 1) + column]
    }

    /// Finds the strongest line for each place.
    pub fn new(table: &Table, style: &Style, styles: impl Fn(BoxId) -> Rc<Style>) -> Result<Self> {
        let (columns, rows) = (table.width, table.rows.len());
        if (rows + 1).saturating_mul(columns + 1) > MAX_SHARED {
            return Err(Error::LimitExceeded {
                limit: "cells of a table with collapsed borders",
                max: MAX_SHARED as u64,
            });
        }
        let mut own = Self {
            across: vec![Border::NONE; (rows + 1) * columns],
            down: vec![Border::NONE; rows * (columns + 1)],
            columns,
        };
        let mut add = |border: [Border; 4], [left, top, right, bottom]: [usize; 4]| {
            let [above, at_right, below, at_left] = border;
            for column in left..right.min(columns) {
                stronger(&mut own.across[top * columns + column], above);
                stronger(&mut own.across[bottom * columns + column], below);
            }
            for row in top..bottom {
                stronger(&mut own.down[row * (columns + 1) + left], at_left);
                let right = right.min(columns);
                stronger(&mut own.down[row * (columns + 1) + right], at_right);
            }
        };
        // Of two lines that are as strong, that of the cell counts.
        for (row, own) in table.rows.iter().enumerate() {
            for cell in table.row_cells(row) {
                let (right, bottom) = (cell.column + cell.across, cell.row + cell.down);
                let area = [cell.column, cell.row, right, bottom];
                add(colored(&styles(cell.index)), area);
            }
            for cell in own.source.iter().flat_map(|own| own.borders.iter()) {
                let right = cell.column + cell.across;
                add(cell.border, [cell.column, row, right, row + 1]);
            }
        }
        for (index, row) in table.rows.iter().enumerate() {
            add(colored(&row.style), [0, index, columns, index + 1]);
        }
        for group in &table.groups {
            let [start, end] = group.rows;
            if end > start {
                add(colored(&group.style), [0, start, columns, end]);
            }
        }
        for (index, column) in table.columns.iter().enumerate().take(columns) {
            add(colored(column), [index, 0, index + 1, rows]);
        }
        if rows > 0 && columns > 0 {
            add(colored(style), [0, 0, columns, rows]);
        }
        // Nothing goes through a cell.
        for cell in &table.cells {
            let (right, bottom) = (cell.column + cell.across, cell.row + cell.down);
            for row in cell.row + 1..bottom {
                own.across[row * columns + cell.column..row * columns + right.min(columns)]
                    .fill(Border::NONE);
            }
            for row in cell.row..bottom {
                let start = row * (columns + 1);
                if right > cell.column + 1 {
                    own.down[start + cell.column + 1..start + right].fill(Border::NONE);
                }
            }
        }
        for (row, source) in table.rows.iter().enumerate() {
            for cell in source.source.iter().flat_map(|own| own.borders.iter()) {
                let start = row * (columns + 1);
                if cell.across > 1 {
                    let right = cell.column + cell.across;
                    own.down[start + cell.column + 1..start + right].fill(Border::NONE);
                }
            }
        }
        Ok(own)
    }

    /// Halves of the lines around a cell, which take space inside of it: top, right,
    /// bottom and left.
    pub fn around(&self, cell: &TableCell) -> [f32; 4] {
        let (right, bottom) = (
            (cell.column + cell.across).min(self.columns),
            cell.row + cell.down,
        );
        let columns = cell.column..right;
        let rows = cell.row..bottom;
        let widest =
            |all: &mut dyn Iterator<Item = Border>| all.map(Border::used).fold(0.0, f32::max) / 2.0;
        [
            widest(&mut columns.clone().map(|column| self.above(cell.row, column))),
            widest(&mut rows.clone().map(|row| self.left(row, right))),
            widest(&mut columns.map(|column| self.above(bottom, column))),
            widest(&mut rows.map(|row| self.left(row, cell.column))),
        ]
    }

    /// Halves of the lines around the table.
    pub fn outside(&self) -> [f32; 4] {
        let rows = self.down.len() / (self.columns + 1);
        let widest =
            |all: &mut dyn Iterator<Item = Border>| all.map(Border::used).fold(0.0, f32::max) / 2.0;
        [
            widest(&mut (0..self.columns).map(|column| self.above(0, column))),
            widest(&mut (0..rows).map(|row| self.left(row, self.columns))),
            widest(&mut (0..self.columns).map(|column| self.above(rows, column))),
            widest(&mut (0..rows).map(|row| self.left(row, 0))),
        ]
    }
}

/// Keeps the stronger one of two lines, as CSS 2.2 has it in section 17.6.2.1.
fn stronger(own: &mut Border, other: Border) {
    let rank = |style: LineStyle| match style {
        LineStyle::Hidden => 9,
        LineStyle::Double => 8,
        LineStyle::Solid | LineStyle::Wavy => 7,
        LineStyle::Dashed => 6,
        LineStyle::Dotted => 5,
        LineStyle::Ridge => 4,
        LineStyle::Outset => 3,
        LineStyle::Groove => 2,
        LineStyle::Inset => 1,
        LineStyle::None => 0,
    };
    if own.style == LineStyle::Hidden || other.style == LineStyle::None {
        return;
    }
    let wins = other.style == LineStyle::Hidden
        || own.style == LineStyle::None
        || other.width > own.width
        || other.width == own.width && rank(other.style) > rank(own.style);
    if wins {
        *own = other;
    }
}

/// Places of the rows and columns, from the top left corner of the table.
#[derive(Clone, Default)]
pub(crate) struct Grid {
    /// Start and size of each.
    pub columns: Vec<[f32; 2]>,
    pub rows: Vec<[f32; 2]>,
    /// Top and height of the table without its captions.
    pub area: [f32; 2],
    /// The columns from left to right, also if the text goes the other way.
    ltr: Vec<[f32; 2]>,
    width: f32,
    /// Space between columns.
    gap: f32,
    /// How far to the right the rows of a long table go, and whether each row shows.
    pub edge: f32,
    pub shows: Vec<Shows>,
    /// Width of the page.
    page: f32,
}

/// Heights of rows as their cells ask for them.
#[derive(Default)]
pub(crate) struct RowSizes {
    widths: Vec<f32>,
    heights: Vec<f32>,
    /// Distances of the common line of the text from the top and from the bottom.
    lines: Vec<f32>,
    depths: Vec<f32>,
    /// Sizes of the cells that have their boxes.
    natural: Vec<CellSize>,
    /// Boxes in cells whose place depends on what is around the table.
    outside: Vec<(BoxId, OofCandidates)>,
    edge: f32,
    shows: Vec<Shows>,
}

/// What a row without boxes puts on its page.
#[derive(Clone, Copy, Default, PartialEq, PartialOrd)]
pub(crate) enum Shows {
    #[default]
    Nothing,
    /// Something that ends where its cell does, or before.
    Inside,
    /// Something that goes on below its cell.
    Beyond,
}

#[derive(Clone, Copy)]
struct CellSize {
    content: f32,
    line: f32,
    height: f32,
}

/// Widths that a column can have.
#[derive(Clone, Copy, Default)]
pub(crate) struct Column {
    least: f32,
    most: f32,
    px: Option<f32>,
    fraction: Option<f32>,
}

impl Column {
    /// Takes a width that a style sheet gives.
    fn ask(&mut self, width: Size, extra: f32) {
        let Size::Length(length) = width else { return };
        match length.as_linear() {
            Some(own) if own.px == 0.0 && own.fraction > 0.0 => {
                let known = self.fraction.unwrap_or(0.0);
                self.fraction = Some(own.fraction.max(known));
            }
            Some(own) if own.fraction == 0.0 => {
                let known = self.px.unwrap_or(0.0);
                self.px = Some((own.px + extra).max(known));
            }
            _ => {}
        }
    }
}

impl Grid {
    /// Left edge and width of a cell.
    fn place(&self, cell: &TableCell, is_rtl: bool) -> [f32; 2] {
        let end = (cell.column + cell.across).min(self.ltr.len());
        let [x, _] = self.ltr[cell.column];
        let [last, last_width] = self.ltr[end - 1];
        let wide = last + last_width - x;
        [if is_rtl { self.width - x - wide } else { x }, wide]
    }
}

/// Space around the cells.
struct Space {
    /// Border and padding of the table: top, right, bottom and left.
    edges: [f32; 4],
    /// Between columns and between rows.
    gaps: [f32; 2],
}

impl<'l> Tree<'_, 'l> {
    fn table_space(&self, id: BoxId, basis: f32) -> Space {
        let style = &self.boxes.all[id].style;
        if let Some(shared) = &self.nodes[id].shared {
            return Space {
                edges: shared.outside(),
                gaps: [0.0; 2],
            };
        }
        let borders = style.border_widths();
        Space {
            edges: [0, 1, 2, 3].map(|side| borders[side] + style.padding[side].at(basis)),
            gaps: style.text.border_spacing,
        }
    }

    /// The least and the usual width of a cell with its border and padding.
    fn cell_widths(&mut self, id: BoxId) -> [f32; 2] {
        let mut measure = |available: AvailableSpace| {
            let inputs = LayoutInput {
                run_mode: RunMode::ComputeSize,
                sizing_mode: taffy::SizingMode::ContentSize,
                axis: RequestedAxis::Horizontal,
                known_dimensions: taffy::Size::NONE,
                known_dimensions_are_definite: taffy::Size {
                    width: true,
                    height: true,
                },
                parent_size: taffy::Size::NONE,
                available_space: taffy::Size {
                    width: available,
                    height: AvailableSpace::MaxContent,
                },
                vertical_margins_are_collapsible: taffy::Line::FALSE,
            };
            self.compute(id, inputs, None).size.width
        };
        let least = measure(AvailableSpace::MinContent);
        [least, measure(AvailableSpace::MaxContent).max(least)]
    }

    /// Widths that the columns can have. They do not depend on the room for the table.
    fn table_columns(&mut self, id: BoxId, table: &Table) -> Rc<[Column]> {
        if let Some(known) = &self.nodes[id].columns {
            return known.clone();
        }
        let own: Rc<[Column]> = self.find_columns(id, table).into();
        self.nodes[id].columns = Some(own.clone());
        own
    }

    /// Goes through the cells of the first rows from the top. Those of a long table have
    /// their boxes only meanwhile, in a tree of their own.
    fn each_part(
        &mut self,
        id: BoxId,
        table: &Table,
        count: usize,
        work: &mut dyn FnMut(&mut Tree<'_, 'l>, &[TableCell], bool),
    ) {
        let mut row = 0;
        while row < count {
            let is_apart = table.rows[row].source.is_some();
            let most = if is_apart { PART } else { count };
            let same = table.rows[row..count].iter().take(most);
            let same = same.take_while(|row| row.source.is_some() == is_apart);
            let end = row + same.count();
            if !is_apart {
                let cells = &table.cells[table.starts[row]..table.starts[end]];
                work(self, cells, false);
            } else if self.failed.is_none()
                && let Err(error) = self.part(id, table, row..end, work)
            {
                self.failed = Some(error);
            }
            row = end;
        }
    }

    fn part(
        &mut self,
        id: BoxId,
        table: &Table,
        rows: std::ops::Range<usize>,
        work: &mut dyn FnMut(&mut Tree<'_, 'l>, &[TableCell], bool),
    ) -> Result<()> {
        let Some(loader) = self.loader else {
            return Ok(());
        };
        self.watch.check()?;
        let rows = rows.map(|row| (row, table.rows[row].clone())).collect();
        let (boxes, cells) = loader.boxes(rows, Boxes::new());
        let mut tree = Tree::with_rows(&boxes, Vec::new(), self.fonts, loader, self.watch)?;
        tree.page = self.page;
        tree.fit_cells(&cells, self.nodes[id].shared.as_deref());
        tree.find_floats(cells.iter().map(|cell| cell.index));
        work(&mut tree, &cells, true);
        Ok(())
    }

    fn find_columns(&mut self, id: BoxId, table: &Table) -> Vec<Column> {
        let is_fixed = self.is_fixed(id);
        let mut columns = vec![Column::default(); table.width];
        for (column, style) in columns.iter_mut().zip(&table.columns) {
            column.ask(style.width, 0.0);
        }
        let mut wide = Vec::new();
        let count = if is_fixed { 1 } else { table.rows.len() };
        let count = count.min(table.rows.len());
        self.each_part(id, table, count, &mut |tree, cells, _| {
            for cell in cells {
                tree.add_widths(cell, is_fixed, &mut columns, &mut wide);
            }
        });
        for column in &mut columns {
            if let Some(px) = &mut column.px {
                *px = px.max(column.least);
                column.most = *px;
            }
        }
        // Shares of more than the whole leave nothing for the columns after them.
        let mut left = 1.0_f32;
        for share in columns
            .iter_mut()
            .filter_map(|column| column.fraction.as_mut())
        {
            *share = share.min(left);
            left -= *share;
        }
        // Cells over several columns, the narrowest first.
        wide.sort_by_key(|(cell, _)| cell.across);
        let gap = self.table_space(id, 0.0).gaps[0];
        for (cell, own) in wide {
            let end = (cell.column + cell.across).min(columns.len());
            let columns = &mut columns[cell.column..end];
            let gaps = gap * columns.len().saturating_sub(1) as f32;
            if let (true, Some(px)) = (is_fixed, own.px) {
                let is_open = |own: &Column| own.px.is_none() && own.fraction.is_none();
                let known: f32 = columns.iter().filter_map(|column| column.px).sum();
                let open = columns.iter().filter(|column| is_open(column)).count();
                for column in columns.iter_mut().filter(|column| is_open(column)) {
                    column.px = Some((px - gaps - known).max(0.0) / open as f32);
                }
            }
            if let Some(whole) = own.fraction {
                let known: f32 = columns.iter().filter_map(|column| column.fraction).sum();
                let open = columns
                    .iter()
                    .filter(|column| column.fraction.is_none())
                    .count();
                for column in columns
                    .iter_mut()
                    .filter(|column| column.fraction.is_none())
                {
                    column.fraction = Some((whole - known).max(0.0) / open as f32);
                }
            }
            for is_most in [false, true] {
                let value = |column: &Column| if is_most { column.most } else { column.least };
                let needed = if is_most { own.most } else { own.least };
                let sum: f32 = columns.iter().map(value).sum();
                let missing = needed - gaps - sum;
                if missing <= 0.0 {
                    continue;
                }
                // Columns without a width of their own take it, by their content.
                let has_open = columns.iter().any(|column| column.px.is_none());
                let takes = |column: &Column| !has_open || column.px.is_none();
                let weights = columns.iter().filter(|column| takes(column));
                let weight: f32 = weights.clone().map(|column| column.most).sum();
                let count = weights.count() as f32;
                for column in columns.iter_mut() {
                    if !takes(column) {
                        continue;
                    }
                    let share = match weight > 0.0 {
                        true => column.most / weight,
                        false => 1.0 / count,
                    };
                    match is_most {
                        true => column.most += missing * share,
                        false => column.least += missing * share,
                    }
                }
                for column in columns.iter_mut() {
                    column.most = column.most.max(column.least);
                }
            }
        }
        columns
    }

    /// Adds what a cell asks for to its column, or to the cells over several ones.
    fn add_widths(
        &mut self,
        cell: &TableCell,
        is_fixed: bool,
        columns: &mut [Column],
        wide: &mut Vec<(TableCell, Column)>,
    ) {
        let style = self.boxes.all[cell.index].style.clone();
        let [least, most] = match is_fixed {
            true => [0.0; 2],
            false => self.cell_widths(cell.index),
        };
        // Nobody asks for them again.
        self.forget(cell.index);
        let inside = self.nodes[cell.index].edges(0.0);
        let extra = if style.border_box { 0.0 } else { inside[0] };
        let mut own = Column::default();
        own.ask(style.width, extra);
        let limit = |size: Size| match size {
            Size::Length(length) => length.fixed().map(|px| px + extra),
            _ => None,
        };
        let least = least.max(limit(style.min_width).unwrap_or(0.0));
        let most = match limit(style.max_width) {
            Some(limit) => most.min(limit),
            None => most,
        };
        own.least = least;
        own.most = most.max(least);
        // Text that does not wrap needs its width whatever the cell says.
        if let Some(px) = &mut own.px {
            *px = px.max(least);
            own.most = *px;
        }
        if cell.across > 1 {
            wide.push((*cell, own));
            return;
        }
        let Some(column) = columns.get_mut(cell.column) else {
            return;
        };
        column.least = column.least.max(own.least);
        column.most = column.most.max(own.most);
        column.fraction = match (column.fraction, own.fraction) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        column.px = match (column.px, own.px) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }

    /// Lays out a cell in its columns.
    fn cell_size(
        &mut self,
        cell: &TableCell,
        widths: &[f32],
        gap: f32,
        outside: &mut Vec<(BoxId, OofCandidates)>,
    ) -> CellSize {
        let end = (cell.column + cell.across).min(widths.len());
        let own: f32 = widths[cell.column..end].iter().sum();
        let own = own + gap * (end - cell.column).saturating_sub(1) as f32;
        let mut output = self.lay(cell.index, Some(own), None, own);
        let inside = output.oof_candidates.take();
        if !inside.is_empty() {
            outside.push((cell.index, inside));
        }
        let style = &self.boxes.all[cell.index].style;
        let own = match style.height {
            Size::Length(length) => length.fixed().unwrap_or(0.0),
            _ => 0.0,
        };
        let inside = if style.border_box {
            0.0
        } else {
            self.nodes[cell.index].edges(0.0)[1]
        };
        let least = if own > 0.0 { own + inside } else { 0.0 };
        let content = output.size.height;
        CellSize {
            content,
            line: output.baselines.first.unwrap_or(content),
            height: content.max(least),
        }
    }

    fn is_on_line(&self, cell: &TableCell) -> bool {
        is_baseline(self.boxes.all[cell.index].style.vertical_align)
    }

    /// Lays out all cells and finds the heights that their rows need.
    fn row_sizes(&mut self, id: BoxId, table: &Table, grid: &Grid, is_final: bool) -> Rc<RowSizes> {
        let widths: Vec<f32> = grid.ltr.iter().map(|[_, width]| *width).collect();
        let known = self.nodes[id].sizes.as_ref();
        if let Some(known) = known.filter(|own| own.widths == widths) {
            return known.clone();
        }
        let rows = table.rows.len();
        let heights = table.rows.iter().map(|row| match row.style.height {
            Size::Length(length) => length.fixed().unwrap_or(0.0),
            _ => 0.0,
        });
        let mut own = RowSizes {
            heights: heights.collect(),
            lines: vec![0.0; rows],
            depths: vec![0.0; rows],
            natural: Vec::with_capacity(table.cells.len()),
            outside: Vec::new(),
            edge: f32::NEG_INFINITY,
            shows: vec![Shows::Nothing; if table.is_long { rows } else { 0 }],
            widths,
        };
        let is_rtl = self.boxes.all[id].style.text.rtl;
        self.each_part(id, table, rows, &mut |tree, cells, is_apart| {
            for cell in cells {
                let size = tree.cell_size(cell, &own.widths, grid.gap, &mut own.outside);
                if is_final {
                    tree.forget(cell.index);
                }
                if cell.down == 1 {
                    let row = cell.row;
                    own.heights[row] = own.heights[row].max(size.height);
                    if tree.is_on_line(cell) {
                        own.lines[row] = own.lines[row].max(size.line);
                        own.depths[row] = own.depths[row].max(size.height - size.line);
                    }
                }
                if !is_apart {
                    own.natural.push(size);
                    continue;
                }
                tree.put(cell.index, grid.place(cell, is_rtl)[0], 0.0);
            }
            if is_apart {
                let mut from = cells.iter().map(|cell| cell.index);
                own.edge = own
                    .edge
                    .max(right_edge(tree.boxes, &tree.nodes, &mut from, &|_| true));
                for cell in cells {
                    let shows = tree.shows(cell.index);
                    if shows > own.shows[cell.row] {
                        own.shows[cell.row] = shows;
                    }
                }
            }
        });
        for row in 0..rows {
            own.heights[row] = own.heights[row].max(own.lines[row] + own.depths[row]);
        }
        let own = Rc::new(own);
        if table.is_long {
            self.nodes[id].sizes = Some(own.clone());
        }
        own
    }

    /// Whether something in a cell makes the page that it is on one with content.
    fn shows(&self, cell: BoxId) -> Shows {
        let height = self.nodes[cell].layout.size.height;
        let mut out = Shows::Nothing;
        let mut open = vec![(cell, 0.0, f32::MAX)];
        while let Some((id, y, mut most)) = open.pop() {
            let (own, node) = (&self.boxes.all[id], &self.nodes[id]);
            let y = if id == cell {
                0.0
            } else {
                y + node.layout.location.y
            };
            let mut bottom = f32::NEG_INFINITY;
            if matches!(own.kind, Kind::Image(_) | Kind::Code(_)) || shows(&own.style) {
                bottom = y + node.layout.size.height;
            }
            if own.style.clips[1] {
                most = most.min(y + node.layout.size.height);
            }
            if let Kind::Inline(inline) = &own.kind {
                let edge = node.layout.padding.top + node.layout.border.top;
                let lines = node.lines.iter().filter(|line| !line.placed.is_empty());
                let ends = lines.map(|line| y + edge + line.top + line.height);
                bottom = ends.fold(bottom, f32::max);
                open.extend(inline.pieces.iter().filter_map(|(_, piece)| match piece {
                    Piece::Box(id, _) | Piece::Float(id) => Some((*id, y, most)),
                    _ => None,
                }));
            }
            let end = match bottom.min(most) {
                end if end == f32::NEG_INFINITY => Shows::Nothing,
                end if end <= height + 0.01 => Shows::Inside,
                _ => Shows::Beyond,
            };
            if end > out {
                out = end;
            }
            open.extend(own.children.iter().map(|id| (*id, y, most)));
        }
        out
    }

    /// Lays out the cells of whole rows for a table whose layout is known.
    pub fn lay_rows(&mut self, cells: &[TableCell], grid: &Grid, is_rtl: bool) {
        self.page = grid.page;
        let widths: Vec<f32> = grid.ltr.iter().map(|[_, width]| *width).collect();
        let sizes = cells
            .iter()
            .map(|cell| self.cell_size(cell, &widths, grid.gap, &mut Vec::new()));
        let sizes: Vec<_> = sizes.collect();
        let mut from = 0;
        for row in cells.chunk_by(|a, b| a.row == b.row) {
            let own = &sizes[from..from + row.len()];
            from += row.len();
            let lines = row
                .iter()
                .zip(own)
                .filter(|(cell, _)| self.is_on_line(cell));
            let line = lines.map(|(_, size)| size.line).fold(0.0, f32::max);
            self.settle(row, own, grid, is_rtl, |_| line);
        }
        self.place_markers(cells.iter().map(|cell| cell.index).collect());
    }

    /// Gives cells their places and the heights of their rows.
    fn settle(
        &mut self,
        cells: &[TableCell],
        sizes: &[CellSize],
        grid: &Grid,
        is_rtl: bool,
        line_of: impl Fn(usize) -> f32,
    ) {
        for (cell, size) in cells.iter().zip(sizes) {
            let [y, _] = grid.rows[cell.row];
            let [bottom, last_height] = grid.rows[cell.row + cell.down - 1];
            let high = bottom + last_height - y;
            self.put(cell.index, grid.place(cell, is_rtl)[0], y);
            let node = &mut self.nodes[cell.index];
            node.layout.size.height = high;
            let spare = (high - size.content).max(0.0);
            node.shift = match self.boxes.all[cell.index].style.vertical_align {
                VerticalAlign::Middle => spare / 2.0,
                VerticalAlign::Bottom => spare,
                align if is_baseline(align) => (line_of(cell.row) - size.line).clamp(0.0, spare),
                _ => 0.0,
            };
        }
    }

    fn is_fixed(&self, id: BoxId) -> bool {
        let style = &self.boxes.all[id].style;
        style.fixed_table && style.width != Size::Auto
    }

    /// Lays out a table.
    pub fn table(&mut self, id: BoxId, table: &Table, inputs: LayoutInput) -> LayoutOutput {
        let style = self.boxes.all[id].style.clone();
        let basis = inputs.parent_size.width.unwrap_or(0.0);
        let space = self.table_space(id, basis);
        let [top, right, bottom, left] = space.edges;
        let count = table.width;
        let gaps = match count {
            0 => 0.0,
            _ => space.gaps[0] * (count + 1) as f32,
        };
        let around = left + right + gaps;
        let columns = self.table_columns(id, table);
        let sum = |value: fn(&Column) -> f32| columns.iter().map(value).sum::<f32>();
        let (least, most) = (sum(|column| column.least), sum(|column| column.most));

        let resolve = |size: Size| match size {
            Size::Length(length) => {
                let own = match length.fixed() {
                    Some(px) => Some(px),
                    None => inputs.parent_size.width.map(|basis| length.at(basis)),
                };
                let is_outer = style.border_box || self.nodes[id].shared.is_some();
                own.map(|own| if is_outer { own } else { own + left + right })
            }
            _ => None,
        };
        let asked = inputs
            .known_dimensions
            .width
            .or_else(|| resolve(style.width));
        let mut width = asked.unwrap_or_else(|| {
            // Columns with a share of the width need a table that is wide enough for it.
            let shares: f32 = columns.iter().filter_map(|column| column.fraction).sum();
            let own = columns.iter().filter_map(|column| {
                let share = column.fraction.filter(|share| *share > 0.0)?;
                Some(column.most / share)
            });
            let rest: f32 = columns
                .iter()
                .filter(|column| column.fraction.is_none())
                .map(|column| column.most)
                .sum();
            let rest = match shares < 0.99 {
                true if shares > 0.0 => rest / (1.0 - shares),
                _ => rest,
            };
            let most = own.fold(most.max(rest), f32::max);
            match inputs.available_space.width {
                AvailableSpace::MinContent => least + around,
                AvailableSpace::MaxContent => most + around,
                AvailableSpace::Definite(room) => (most + around).min(room),
            }
        });
        if let Some(limit) = resolve(style.max_width) {
            width = width.min(limit);
        }
        if let Some(limit) = resolve(style.min_width) {
            width = width.max(limit);
        }
        if !self.is_fixed(id) || asked.is_none() {
            width = width.max(least + around);
        }
        // A caption can have a word that is wider.
        for caption in &table.captions {
            let [least, _] = self.cell_widths(*caption);
            width = width.max(least);
        }
        if inputs.run_mode == RunMode::ComputeSize && inputs.axis == RequestedAxis::Horizontal {
            return LayoutOutput::from_outer_size(taffy::Size { width, height: 0.0 });
        }
        let widths = match self.is_fixed(id) {
            true => fixed_widths(&columns, width - around),
            false => shared_widths(&columns, width - around),
        };
        let is_final = inputs.run_mode == RunMode::PerformLayout;
        let mut grid = Grid {
            width,
            gap: space.gaps[0],
            page: self.page,
            ..Grid::default()
        };
        let mut x = left + space.gaps[0];
        for own in &widths {
            grid.ltr.push([x, *own]);
            x += own + space.gaps[0];
        }

        // Captions are as wide as the table.
        let mut y = 0.0;
        let mut below = Vec::new();
        let mut outside = Vec::new();
        for caption in &table.captions {
            let is_below = self.boxes.all[*caption].style.text.caption_below;
            let own = self.boxes.all[*caption].style.clone();
            let sides = [0, 1, 2, 3].map(|side| own.margin[side].map_or(0.0, |own| own.at(width)));
            let mut size = self.lay(*caption, Some(width - sides[1] - sides[3]), None, width);
            outside.push((*caption, size.oof_candidates.take()));
            match is_below {
                true => below.push((*caption, sides, size.size.height)),
                false => {
                    self.put(*caption, sides[3], y + sides[0]);
                    y += sides[0] + size.size.height + sides[2];
                }
            }
        }
        grid.area[0] = y;

        // Heights of the rows.
        let rows = table.rows.len();
        let sizes = self.row_sizes(id, table, &grid, is_final);
        let mut heights = sizes.heights.clone();
        let lines = &sizes.lines;
        // Cells over several rows make the last ones higher.
        for (cell, size) in table.cells.iter().zip(&sizes.natural) {
            if cell.down > 1 {
                let end = cell.row + cell.down;
                let own: f32 = heights[cell.row..end].iter().sum();
                let own = own + space.gaps[1] * (cell.down - 1) as f32;
                heights[end - 1] += (size.height - own).max(0.0);
            }
        }
        // Groups can ask for more than their rows need.
        for group in &table.groups {
            let own = &mut heights[group.rows[0]..group.rows[1]];
            let Size::Length(asked) = group.style.height else {
                continue;
            };
            let between = space.gaps[1] * own.len().saturating_sub(1) as f32;
            let sum: f32 = own.iter().sum();
            let missing = asked.fixed().unwrap_or(0.0) - between - sum;
            if missing > 0.0 && sum > 0.0 {
                own.iter_mut()
                    .for_each(|height| *height += *height * missing / sum);
            }
        }
        let gaps = if rows == 0 {
            0.0
        } else {
            space.gaps[1] * (rows + 1) as f32
        };
        let sum: f32 = heights.iter().sum();
        let asked = inputs.known_dimensions.height.or(match style.height {
            Size::Length(length) => match length.fixed() {
                Some(px) => Some(px),
                None => inputs.parent_size.height.map(|basis| length.at(basis)),
            },
            _ => None,
        });
        if let Some(asked) = asked {
            let missing = asked - y - sum - gaps - top - bottom;
            if missing > 0.0 && sum > 0.0 {
                // Rows of the body take it.
                let fixed: f32 = table
                    .repeated()
                    .into_iter()
                    .flatten()
                    .fold(0.0, |all, rows| {
                        all + heights[rows[0]..rows[1]].iter().sum::<f32>()
                    });
                let has_body = sum - fixed > 0.0;
                let repeated = table.repeated();
                let factor = missing / if has_body { sum - fixed } else { sum };
                for (row, height) in heights.iter_mut().enumerate() {
                    let is_fixed = repeated
                        .iter()
                        .flatten()
                        .any(|rows| (rows[0]..rows[1]).contains(&row));
                    if !has_body || !is_fixed {
                        *height += *height * factor;
                    }
                }
            }
        }
        let mut at = y + top + if rows == 0 { 0.0 } else { space.gaps[1] };
        for height in &heights {
            grid.rows.push([at, *height]);
            at += height + space.gaps[1];
        }
        let mut height = at + bottom;
        if let Some(asked) = asked
            && rows == 0
        {
            height = height.max(asked);
        }
        grid.area[1] = height - y;
        let baseline = (rows > 0).then(|| match lines[0] > 0.0 {
            true => grid.rows[0][0] + lines[0],
            false => grid.rows[0][0] + heights[0],
        });
        for (caption, sides, own) in below {
            self.put(caption, sides[3], height + sides[0]);
            height += sides[0] + own + sides[2];
        }
        if is_final {
            let is_rtl = style.text.rtl;
            self.settle(&table.cells, &sizes.natural, &grid, is_rtl, |row| {
                lines[row]
            });
            grid.columns.clone_from(&grid.ltr);
            if is_rtl {
                for column in &mut grid.columns {
                    column[0] = width - column[0] - column[1];
                }
            }
            grid.edge = sizes.edge;
            grid.shows.clone_from(&sizes.shows);
            self.nodes[id].grid = Some(Rc::new(grid));
        }
        let mut output = LayoutOutput::from_sizes_and_baselines(
            taffy::Size { width, height },
            taffy::ScrollableOverflow::ZERO,
            Baselines::from_first(baseline),
        );
        if is_final {
            outside.extend(sizes.outside.iter().cloned());
            for (own, mut inside) in outside {
                let node = &self.nodes[own];
                let Point { x, y } = node.layout.location;
                let y = y + node.shift;
                inside.translate(Point { x, y });
                output.oof_candidates.append(&mut inside);
            }
            let [above, at_right, below, at_left] = match self.nodes[id].shared {
                Some(_) => [0.0; 4],
                None => style.border_widths(),
            };
            output.oof_positioning_area = Some(OofPositioningArea {
                size: taffy::Size {
                    width: width - at_left - at_right,
                    height: height - above - below,
                },
                offset: Point {
                    x: at_left,
                    y: above,
                },
            });
        }
        output
    }
}

fn is_baseline(align: VerticalAlign) -> bool {
    !matches!(
        align,
        VerticalAlign::Top | VerticalAlign::Middle | VerticalAlign::Bottom
    )
}

/// Widths for `table-layout: fixed`: what the first row says; the others share the rest.
fn fixed_widths(columns: &[Column], width: f32) -> Vec<f32> {
    let own = |column: &Column| {
        let share = column.fraction.map(|share| share * width);
        share.or(column.px)
    };
    let known: f32 = columns.iter().filter_map(own).sum();
    let open = columns
        .iter()
        .filter(|column| own(column).is_none())
        .count();
    let rest = (width - known).max(0.0);
    let factor = match open == 0 && known > 0.0 {
        true => (width / known).max(1.0),
        false => 1.0,
    };
    let widths = columns.iter().map(|column| match own(column) {
        Some(own) => own * factor,
        None => rest / open as f32,
    });
    widths.collect()
}

/// Divides a width among columns as browsers do: between the least widths and those that
/// the content or the author asks for.
fn shared_widths(columns: &[Column], width: f32) -> Vec<f32> {
    let part = |column: &Column| {
        column
            .fraction
            .map(|share| (share * width).max(column.least))
    };
    // From one set of widths to the next, more kinds of columns get what they ask for.
    let sets: [Vec<f32>; 4] = [
        columns.iter().map(|column| column.least).collect(),
        columns
            .iter()
            .map(|column| part(column).unwrap_or(column.least))
            .collect(),
        columns
            .iter()
            .map(|column| part(column).or(column.px).unwrap_or(column.least))
            .collect(),
        columns
            .iter()
            .map(|column| part(column).unwrap_or(column.most))
            .collect(),
    ];
    let sums = sets.each_ref().map(|set| set.iter().sum::<f32>());
    if width <= sums[0] {
        return sets[0].clone();
    }
    for index in 1..4 {
        if width <= sums[index] {
            let (from, to) = (sums[index - 1], sums[index]);
            let share = if to > from {
                (width - from) / (to - from)
            } else {
                1.0
            };
            let both = sets[index - 1].iter().zip(&sets[index]);
            return both.map(|(a, b)| a + (b - a) * share).collect();
        }
    }
    // More than enough: columns without a width of their own take it, or else all.
    let mut widths = sets[3].clone();
    let spare = width - sums[3];
    let open = |column: &Column| column.px.is_none() && column.fraction.is_none();
    let fixed = |column: &Column| column.fraction.is_none();
    let takes: &dyn Fn(&Column) -> bool = match () {
        () if columns.iter().any(open) => &open,
        () if columns.iter().any(fixed) => &fixed,
        () => &|_| true,
    };
    let weights: f32 = columns
        .iter()
        .filter(|own| takes(own))
        .map(|own| own.most)
        .sum();
    let count = columns.iter().filter(|own| takes(own)).count() as f32;
    for (own, column) in widths.iter_mut().zip(columns) {
        if takes(column) {
            *own += match weights > 0.0 {
                true => spare * column.most / weights,
                false => spare / count,
            };
        }
    }
    widths
}
