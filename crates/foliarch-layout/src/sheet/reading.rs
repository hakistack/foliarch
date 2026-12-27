//! Finds out what the cells of a sheet mean while its pages are drawn.
//!
//! A cell can show on several pages, and rows and columns can repeat on all of them. It is
//! read once, as a whole, where it shows first; all else is decoration.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use foliarch_core::drawing::Drawing;
use foliarch_core::sheet::{CellRange, MAX_COLUMNS, MAX_ROWS, Sheet, TablePart, column_name};
use foliarch_core::word::LinkTarget;

use crate::display::{Item, Tagged, untag};
use crate::reading::{NamedLink, Reader, element, empty_cell, scope};
use crate::structure::{ContentId, Part, Role, Scope};

use super::Block;
use super::cell::plain_text;
use super::grid::Grid;
use super::paging::Box as Edges;

/// What a cell can show besides each other.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Shown {
    Text,
    /// A bar or a picture instead of its value.
    Mark,
    Sparkline,
}

/// Rows and columns that together are one table.
#[derive(Default)]
struct Area {
    /// Contents of the cells by row and column.
    cells: BTreeMap<[u32; 2], Vec<Part>>,
    seen: HashSet<(u32, u32, Shown)>,
    /// Name of each link and the first of its cells on a page.
    links: BTreeMap<usize, (u32, [u32; 2])>,
    /// What the objects mean, with their left and top edges.
    objects: Vec<([i64; 2], Vec<Part>)>,
}

pub(super) struct SheetReader<'r, 'd> {
    reader: &'r mut Reader<'d>,
    /// What each object means until it is drawn.
    objects: Vec<Option<Vec<Part>>>,
    /// The printed area of the last page, and what is in it.
    area: Option<(CellRange, Area)>,
    out: Vec<Part>,
}

impl<'r, 'd> SheetReader<'r, 'd> {
    pub fn new(reader: &'r mut Reader<'d>) -> Self {
        Self {
            reader,
            objects: Vec::new(),
            area: None,
            out: Vec::new(),
        }
    }

    /// Names the next object of the sheet.
    pub fn object(&mut self, drawing: &mut Drawing) {
        self.objects.push(Some(self.reader.object(drawing)));
    }

    /// Starts a page of a printed area.
    pub fn page(&mut self, grid: &Grid, area: CellRange) {
        if self.area.as_ref().is_none_or(|(own, _)| *own != area) {
            self.end(grid);
            self.area = Some((area, Area::default()));
        }
    }

    /// Makes an object decoration that was drawn before. `edges` are those on the sheet.
    pub fn draw(&mut self, index: usize, edges: &Edges, items: &mut Vec<Item>) {
        match self.objects.get_mut(index).and_then(Option::take) {
            Some(parts) => {
                if let Some((_, area)) = &mut self.area {
                    area.objects.push(([edges[1], edges[0]], parts));
                }
            }
            None => untag(items),
        }
    }

    /// A name for what a cell shows, unless it is read elsewhere.
    pub fn name(&mut self, [row, column]: [u32; 2], shown: Shown) -> Option<u32> {
        let (_, area) = self.area.as_ref()?;
        (!area.seen.contains(&(row, column, shown))).then(|| self.reader.name())
    }

    /// Puts content with a name into the table, once it is on a page. What is not text has a
    /// description.
    pub fn add(
        &mut self,
        grid: &Grid,
        block: &Block,
        [row, column]: [u32; 2],
        (shown, tag, description): (Shown, u32, Option<String>),
    ) {
        let place = self.place(grid, block, [row, column]);
        let Some((_, area)) = &mut self.area else {
            return;
        };
        area.seen.insert((row, column, shown));
        let content = Part::Content(ContentId(tag));
        let part = match description {
            Some(description) => {
                let name = format!("the image in cell {}{}", column_name(column), row + 1);
                let description = Some(description).filter(|own| !own.is_empty());
                element(Role::Figure { description, name }, vec![content])
            }
            None => content,
        };
        area.cells.entry(place).or_default().push(part);
    }

    /// Items that together are the content of a cell.
    pub fn figure(
        &mut self,
        grid: &Grid,
        block: &Block,
        cell: [u32; 2],
        (shown, description): (Shown, String),
        items: Vec<Item>,
    ) -> Vec<Item> {
        if items.is_empty() {
            return items;
        }
        let Some(tag) = self.name(cell, shown) else {
            return items;
        };
        self.add(grid, block, cell, (shown, tag, Some(description)));
        vec![named(tag, None, items)]
    }

    /// The area of a link of the sheet, which has a place in the structure.
    pub fn link(
        &mut self,
        grid: &Grid,
        block: &Block,
        index: usize,
        (range, target): (&CellRange, &Arc<LinkTarget>),
        link: Item,
    ) -> Item {
        let start = [range.top, range.left];
        let place = self.place(grid, block, start);
        let Some((_, area)) = &mut self.area else {
            return link;
        };
        let reader = &mut self.reader;
        let (tag, _) = area
            .links
            .entry(index)
            .or_insert_with(|| (reader.name(), place));
        let text = grid.cell(range.top, range.left);
        let text = text.map(|cell| plain_text(grid.book, cell));
        let (LinkTarget::Uri(target) | LinkTarget::Bookmark(target)) = &**target;
        let description = text.filter(|text| !text.trim().is_empty());
        NamedLink {
            id: ContentId(*tag),
            description: description.as_deref().unwrap_or(target).into(),
        }
        .around(link)
    }

    /// Where the table has a cell. Text that comes from outside of the printed area is where it
    /// shows first.
    fn place(&self, grid: &Grid, block: &Block, [row, column]: [u32; 2]) -> [u32; 2] {
        let is_printed = |(area, _): &(CellRange, Area)| area.contains(row, column);
        let mut place = [row, column];
        if !self.area.as_ref().is_some_and(is_printed) {
            for (own, slots) in place.iter_mut().zip([&block.rows, &block.columns]) {
                if let (Some(first), Some(last)) = (slots.first(), slots.last()) {
                    *own = (*own).clamp(first.index, last.index);
                }
            }
        }
        let cells = grid.cells(place[0], place[1]);
        [cells.top, cells.left]
    }

    /// What the whole sheet means.
    pub fn finish(mut self, grid: &Grid) -> Part {
        self.end(grid);
        element(Role::Section, self.out)
    }

    /// Ends a printed area.
    fn end(&mut self, grid: &Grid) {
        let Some((_, area)) = self.area.take() else {
            return;
        };
        let Area {
            mut cells,
            links,
            mut objects,
            ..
        } = area;
        let mut linked = HashSet::new();
        for (index, (tag, first)) in links {
            let (range, _) = &grid.sheet.links[index];
            let is_inside = |[row, column]: &[u32; 2]| range.contains(*row, *column);
            let mut all = cells.range([range.top, range.left]..=[range.bottom, range.right]);
            let place = all.find(|(at, _)| is_inside(at)).map(|(at, _)| *at);
            let place = place.unwrap_or(first);
            let own = cells.entry(place).or_default();
            // Links are not inside of others.
            let mut inside = match linked.insert(place) {
                true => std::mem::take(own),
                false => Vec::new(),
            };
            inside.push(Part::Content(ContentId(tag)));
            own.push(element(Role::Link, inside));
        }
        self.out.extend(table(grid, cells));
        objects.sort_by_key(|(edges, _)| *edges);
        self.out
            .extend(objects.into_iter().flat_map(|(_, own)| own));
    }
}

/// Content with a name, and a text that is read instead of its letters.
pub(super) fn named(tag: u32, text: Option<String>, mut items: Vec<Item>) -> Item {
    untag(&mut items);
    Item::Tagged(Box::new(Tagged {
        id: ContentId(tag),
        at: 0,
        description: None,
        text: text.map(Arc::from),
        items,
    }))
}

/// Makes a table of cells, without the rows and columns in which all of them are empty.
fn table(grid: &Grid, cells: BTreeMap<[u32; 2], Vec<Part>>) -> Option<Part> {
    if cells.len() < 2 {
        let (_, parts) = cells.into_iter().next()?;
        return Some(match parts[..] {
            [Part::Element(_)] if !has_text(&parts) => parts.into_iter().next()?,
            _ => element(Role::Paragraph, parts),
        });
    }
    let headers = Headers::new(grid.sheet);
    let rows: BTreeSet<u32> = cells.keys().map(|[row, _]| *row).collect();
    let rows: Vec<u32> = rows.into_iter().collect();
    let columns: BTreeSet<u32> = cells.keys().map(|[_, column]| *column).collect();
    let columns: Vec<u32> = columns.into_iter().collect();
    let mut cells = cells.into_iter().peekable();
    let mut out = Vec::with_capacity(rows.len());
    // The first row below the cell that covers each column.
    let mut free = vec![0; columns.len()];
    let mut head = Some(0);
    for (index, row) in rows.iter().enumerate() {
        let mut own = Vec::new();
        let mut is_head = true;
        let mut column = 0;
        while column < columns.len() {
            let here = |at: &[u32; 2]| *at == [*row, columns[column]];
            if let Some((_, parts)) = cells.next_if(|(at, _)| here(at)) {
                let range = grid.cells(*row, columns[column]);
                let right = columns.partition_point(|own| *own <= range.right);
                let bottom = rows.partition_point(|own| *own <= range.bottom);
                let (right, bottom) = (right.max(column + 1), bottom.max(index + 1));
                free[column..right].fill(bottom);
                let mut cell = empty_cell(right - column, bottom - index, parts);
                let scope = headers.scope(*row, columns[column]);
                is_head &= matches!(scope, Some(Scope::Column | Scope::Both));
                if let (Some(scope), Role::Cell(span)) = (scope, &cell.role) {
                    cell.role = Role::HeaderCell(scope, *span);
                }
                own.push(Part::Element(cell));
                column = right;
                continue;
            }
            let start = column;
            let next = cells.peek().filter(|([next, _], _)| next == row);
            let next = next.map_or(u32::MAX, |([_, next], _)| *next);
            while column < columns.len() && free[column] <= index && columns[column] < next {
                column += 1;
            }
            match column > start {
                true => {
                    let cell = empty_cell(column - start, 1, Vec::new());
                    own.push(Part::Element(cell));
                }
                // A cell from above covers it.
                false => column += 1,
            }
        }
        if is_head && head == Some(index) {
            head = Some(index + 1);
        }
        out.push(element(Role::Row, own));
    }
    // The head ends above the body, and so do its cells.
    let head = head.filter(|head| *head > 0 && *head < rows.len());
    let head = head.filter(|head| free_below(&out, *head)).unwrap_or(0);
    let body = out.split_off(head);
    let mut parts = Vec::new();
    if !out.is_empty() {
        parts.push(element(Role::TableHead, out));
    }
    parts.push(element(Role::TableBody, body));
    let name = Some(grid.sheet.name.clone());
    Some(element(Role::Table(name), parts))
}

/// Whether no cell of the first rows reaches the one after them.
fn free_below(rows: &[Part], count: usize) -> bool {
    let is_short = |(index, row): (usize, &Part)| {
        let Part::Element(row) = row else { return true };
        row.parts.iter().all(|cell| {
            let Part::Element(cell) = cell else {
                return true;
            };
            match &cell.role {
                Role::Cell(span) | Role::HeaderCell(_, span) => index + span.rows as usize <= count,
                _ => true,
            }
        })
    };
    rows[..count].iter().enumerate().all(is_short)
}

/// Whether a part is or has more than images.
fn has_text(parts: &[Part]) -> bool {
    parts.iter().any(|part| match part {
        Part::Content(_) => true,
        Part::Element(own) => !matches!(own.role, Role::Figure { .. }) && has_text(&own.parts),
    })
}

/// Cells that name others.
struct Headers {
    /// Those that name columns.
    rows: Vec<CellRange>,
    /// Those that name rows.
    columns: Vec<CellRange>,
}

impl Headers {
    /// Knows those that repeat on every page, those of tables, and those with a filter.
    fn new(sheet: &Sheet) -> Self {
        let whole = CellRange {
            left: 0,
            top: 0,
            right: MAX_COLUMNS - 1,
            bottom: MAX_ROWS - 1,
        };
        let print = &sheet.print;
        let rows = print.repeated_rows.map(|(top, bottom)| CellRange {
            top,
            bottom,
            ..whole
        });
        let columns = print.repeated_columns.map(|(left, right)| CellRange {
            left,
            right,
            ..whole
        });
        let having = |part| {
            let tables = sheet.tables.iter();
            tables.filter(move |table| table.shown.contains(&part))
        };
        let tops = having(TablePart::HeaderRow).map(|table| &table.range);
        let tops = tops.chain(&sheet.filters).map(|range| CellRange {
            bottom: range.top,
            ..*range
        });
        let sides = having(TablePart::FirstColumn).map(|table| CellRange {
            right: table.range.left,
            ..table.range
        });
        Self {
            rows: rows.into_iter().chain(tops).collect(),
            columns: columns.into_iter().chain(sides).collect(),
        }
    }

    fn scope(&self, row: u32, column: u32) -> Option<Scope> {
        let is_in = |all: &[CellRange]| all.iter().any(|range| range.contains(row, column));
        scope([is_in(&self.rows), is_in(&self.columns)])
    }
}
