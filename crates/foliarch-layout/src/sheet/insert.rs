//! Sheets that go on over the pages of another document like its own tables.
//!
//! A sheet is divided into pieces that no page divides: a row, or several that a merged cell
//! or an object joins. Each is drawn on its own, and what crosses the edge between two pieces
//! is cut there, so that it looks whole where they are together.

use std::sync::Arc;

use foliarch_core::sheet::{CellRange, MAX_COLUMNS, MAX_ROWS, Sheet, TablePart, Workbook};
use foliarch_core::{DiagnosticKind, Error, Result, Twips};

use crate::display::Area;
use crate::flow::Flow;
use crate::insert::{Insert, Inserts};
use crate::structure::Part as Meaning;

use super::cell::Composer;
use super::grid::Grid;
use super::paging::{Box, Paging, Part};
use super::reading::SheetReader;
use super::{Block, Painter, Slot, boxes, draw_objects, settings, slots};

/// What to show of a sheet, and the place for it.
#[derive(Clone, Copy, Debug)]
pub struct SheetView {
    /// Cells, instead of what is printed.
    pub range: Option<CellRange>,
    /// How many of the first rows are repeated on every page, instead of what the sheet says.
    pub header_rows: Option<u32>,
    /// Width, instead of that of the sheet if there is room for it.
    pub width: Option<Twips>,
    /// Width and height that a page has.
    pub room: [Twips; 2],
}

/// Rows of a sheet that follow each other, with the same header on each page.
#[derive(Clone, Debug)]
pub struct SheetPart {
    /// Width.
    pub width: Twips,
    /// Its rows, with those of the header first.
    pub rows: Vec<SheetRow>,
}

/// Rows of a sheet that stay together.
#[derive(Clone, Copy, Debug)]
pub struct SheetRow {
    /// Number of the insert.
    pub insert: usize,
    /// Height.
    pub height: Twips,
    /// Whether it is repeated on each page.
    pub is_header: bool,
}

/// Scale below which it is hard to read text of a usual size.
const SMALL: f32 = 0.5;

/// First and last rows.
type Rows = (u32, u32);

/// Rows of a printed area, below a header that they have in common.
struct Stretch {
    area: CellRange,
    header: Vec<Slot>,
    body: Vec<Slot>,
}

impl Inserts<'_> {
    /// Adds a sheet by its position in the workbook, even if it is hidden. Returns nothing if
    /// there is nothing to show.
    ///
    /// # Errors
    ///
    /// Fails if the workbook has no such sheet, or it exceeds one of the limits.
    pub fn sheet(
        &mut self,
        book: &Arc<Workbook>,
        index: usize,
        view: &SheetView,
    ) -> Result<Vec<SheetPart>> {
        let Some(sheet) = book.sheets.get(index) else {
            let message = format!("there is no sheet {}", index + 1);
            return Err(Error::invalid("workbook", message));
        };
        let mut doc = settings(book);
        let language = &mut doc.metadata.language;
        *language = language.take().or_else(|| self.language.clone());
        let fonts = self.start(book.clone(), &book.fonts);
        let mut composer = Composer::new(Flow::for_objects(&doc, fonts, self.time()));
        let mut reader = self.reader(&doc);
        let grid = Grid::new(&mut composer, book, sheet)?;
        let mut own = reader.as_mut().map(SheetReader::new);
        let first = self.all.len();
        let parts = match sheet.is_chart {
            true => self.chart_sheet(&mut composer, &grid, own.as_mut(), view)?,
            false => self.cells(&mut composer, &grid, own.as_mut(), view)?,
        };
        if let Some(Meaning::Element(meaning)) = own.map(|own| own.finish(&grid)) {
            self.mean(first, book.metadata.language.clone(), meaning.parts);
        }
        self.diagnostics.extend(grid.looks.take_diagnostics());
        self.end(Arc::as_ptr(book).cast(), composer.flow, reader);
        Ok(parts)
    }

    /// A sheet that only has a chart, which gets the shape of its page.
    fn chart_sheet(
        &mut self,
        composer: &mut Composer,
        grid: &Grid,
        mut reader: Option<&mut SheetReader>,
        view: &SheetView,
    ) -> Result<Vec<SheetPart>> {
        let part = Part::empty(composer, &grid.sheet.print)?;
        let [left, top, right, bottom] = part.frame.body.map(i64::from);
        let body: Box = [0, 0, (right - left).max(1), (bottom - top).max(1)];
        let boxes = vec![body; grid.sheet.objects.len()];
        let objects = draw_objects(composer, grid, &boxes, reader.as_deref_mut())?;
        if let Some(reader) = &mut reader {
            reader.page(grid, part.whole);
        }
        let mut items = Vec::new();
        for (index, mut own) in objects.into_iter().enumerate() {
            if let Some(reader) = &mut reader {
                reader.draw(index, &body, &mut own);
            }
            items.append(&mut own);
        }
        let size = [body[2] as f32, body[3] as f32];
        let scale = scale(view, size[0]).min(view.room[1].0 as f32 / size[1]);
        let insert = self.add(Insert { size, items });
        let [width, height] = size.map(|side| Twips((side * scale) as i32));
        let row = SheetRow {
            insert,
            height,
            is_header: false,
        };
        Ok(vec![SheetPart {
            width,
            rows: vec![row],
        }])
    }

    fn cells<'d>(
        &mut self,
        composer: &mut Composer<'d, '_>,
        grid: &Grid,
        mut reader: Option<&mut SheetReader<'_, 'd>>,
        view: &SheetView,
    ) -> Result<Vec<SheetPart>> {
        let (boxes, bounds) = boxes(grid);
        let paging = Paging {
            grid,
            boxes: &bounds,
            ends: Default::default(),
            check: &|_| Ok(()),
        };
        let whole = CellRange {
            left: 0,
            top: 0,
            right: MAX_COLUMNS - 1,
            bottom: MAX_ROWS - 1,
        };
        let printed = &grid.sheet.print.areas;
        let asked = match (view.range, printed.is_empty()) {
            (Some(range), _) => vec![range],
            (None, true) => vec![whole],
            (None, false) => printed.clone(),
        };
        let limit = Err(Error::LimitExceeded {
            limit: "max_pages",
            max: self.limits.max_pages as u64,
        });
        let [across, down] = view.room.map(|side| f64::from(side.0.max(1)));
        let mut stretches = Vec::new();
        let mut filled = 0.0;
        for area in asked {
            if let Some(area) = paging.printed_area(composer, area)? {
                // Pages that it fills if it is not made smaller, as all of its cells are drawn.
                let width = grid.columns.length(area.left, area.right) as f64;
                let height = grid.rows.length(area.top, area.bottom) as f64;
                filled += (width / across).max(1.0) * height / down;
                if filled > self.limits.max_pages as f64 {
                    return limit;
                }
                let joins = joins(grid, &bounds, &area);
                stretches.extend(divide(grid, area, view.header_rows, &joins));
            }
        }

        // One scale for all of them, so that their letters have the same size.
        let width = |area: &CellRange| grid.columns.length(area.left, area.right) as f32;
        let widest = stretches.iter().map(|own| width(&own.area));
        let widest = widest.fold(0.0, f32::max);
        if widest <= 0.0 {
            return Ok(Vec::new());
        }
        let room = view.room[1].0 as f32;
        let mut scale = scale(view, widest);
        for own in &mut stretches {
            // A header needs to leave room for what it is about.
            if height(&own.header) * scale > room / 2.0 {
                let header = std::mem::take(&mut own.header);
                own.body.splice(0..0, header);
            }
            let tallest = own.body.iter().map(|row| row.size).fold(0.0, f32::max);
            scale = scale.min(room / (height(&own.header) + tallest).max(1.0));
        }
        let total: f32 = stretches.iter().map(|own| height(&own.body)).sum();
        if total * scale / room > self.limits.max_pages as f32 {
            return limit;
        }

        if scale < SMALL && view.width.is_none() {
            self.diagnostics.report(
                DiagnosticKind::Approximated,
                "sheet.scale",
                format!(
                    "the sheet `{}` has {:.1}% of its size, so that all of it has room; a range \
                     of its cells would be easier to read",
                    grid.sheet.name,
                    scale * 100.0
                ),
            );
        }
        let objects = draw_objects(composer, grid, &boxes, reader.as_deref_mut())?;
        let mut parts = Vec::new();
        for own in &stretches {
            if let Some(reader) = &mut reader {
                reader.page(grid, own.area);
            }
            let width = width(&own.area);
            let mirror = grid.sheet.rtl.then_some(width);
            let columns = slots(&grid.columns, own.area.left, own.area.right, 0.0, mirror);
            let joins = joins(grid, &bounds, &own.area);
            let most = room / scale - height(&own.header);
            let headers = pieces(&own.header, &joins, room / scale);
            let headers = headers.into_iter().map(|rows| (rows, true));
            let bodies = pieces(&own.body, &joins, most).into_iter();
            let all: Vec<_> = headers.chain(bodies.map(|rows| (rows, false))).collect();
            let mut rows = Vec::with_capacity(all.len());
            // The ends are rounded, not the heights, so that nothing adds up.
            let (mut end, mut last) = (0.0, 0);
            for (at, (own, is_header)) in all.iter().enumerate() {
                self.check_time()?;
                let height = height(own);
                let area = Area {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                };
                let start = own.first().map_or(0.0, |row| row.start);
                let moved = own.iter().map(|row| Slot {
                    start: row.start - start,
                    ..*row
                });
                let before = at.checked_sub(1).and_then(|at| all[at].0.last());
                let after = all.get(at + 1).and_then(|(rows, _)| rows.first());
                let mut painter = Painter {
                    composer,
                    grid,
                    boxes: &boxes,
                    objects: &objects,
                    reader: reader.as_deref_mut(),
                    items: Vec::new(),
                };
                painter.block(&Block {
                    columns: columns.clone(),
                    rows: moved.collect(),
                    area,
                    near: [before, after].map(|row| row.map(|row| row.index)),
                })?;
                if grid.sheet.print.grid_lines {
                    painter.frame(area);
                }
                let mut items = painter.items;
                items.shrink_to_fit();
                let insert = self.add(Insert {
                    size: [width, height],
                    items,
                });
                end += f64::from(height * scale);
                let bottom = end.round() as i32;
                rows.push(SheetRow {
                    insert,
                    height: Twips(bottom - last),
                    is_header: *is_header,
                });
                last = bottom;
            }
            parts.push(SheetPart {
                width: Twips((width * scale) as i32),
                rows,
            });
        }
        Ok(parts)
    }
}

/// How much larger a sheet of a width is drawn.
fn scale(view: &SheetView, width: f32) -> f32 {
    let room = view.room[0].0 as f32;
    match view.width {
        Some(asked) => (asked.0 as f32).min(room) / width,
        None => (room / width).min(1.0),
    }
}

fn height(rows: &[Slot]) -> f32 {
    rows.iter().map(|row| row.size).sum()
}

/// Rows that merged cells and objects join, in order of the first one.
fn joins(grid: &Grid, bounds: &[Box], area: &CellRange) -> Vec<Rows> {
    let merges = grid.sheet.merges.iter();
    let merges = merges.filter(|merge| merge.bottom > merge.top && merge.intersects(area));
    let mut out: Vec<Rows> = merges.map(|merge| (merge.top, merge.bottom)).collect();
    let left = grid.columns.offset(area.left);
    let right = grid.columns.offset(area.right + 1);
    let shown = bounds.iter().filter(|own| own[0] < right && own[2] > left);
    out.extend(shown.map(|own| {
        let row = |y: i64| grid.rows.at(y.max(0), MAX_ROWS);
        (row(own[1]), row(own[3] - 1))
    }));
    out.retain(|(top, bottom)| bottom > top && *top <= area.bottom && *bottom >= area.top);
    out.sort_unstable();
    out
}

/// Divides an area where a header starts or ends that is repeated on each page.
fn divide(grid: &Grid, area: CellRange, asked: Option<u32>, joins: &[Rows]) -> Vec<Stretch> {
    let sheet = grid.sheet;
    let rows = |(first, last): Rows| match first <= last {
        true => slots(&grid.rows, first, last, 0.0, None),
        false => Vec::new(),
    };
    // Header, and the last row that it is about.
    let headers: Vec<(Rows, u32)> = match (asked, sheet.print.repeated_rows) {
        (Some(0), _) => Vec::new(),
        (Some(count), _) => {
            let shown = rows((area.top, area.bottom));
            let last = shown.get(count as usize - 1).map(|row| row.index);
            let last = last.unwrap_or(area.bottom);
            vec![((area.top, last), area.bottom)]
        }
        (None, Some((first, last))) if first <= area.bottom => {
            vec![((first, last.min(area.bottom)), area.bottom)]
        }
        (None, Some(_)) => Vec::new(),
        (None, None) => {
            let crosses = |row: u32| joins.iter().any(|(top, end)| *top <= row && *end > row);
            let mut tables = tables(sheet, &area);
            tables.retain(|(top, _)| !crosses(*top));
            tables
                .into_iter()
                .map(|(top, end)| ((top, top), end))
                .collect()
        }
    };
    let mut out = Vec::new();
    let mut next = area.top;
    let mut add = |header: Rows, body: Rows| {
        let (mut header, mut body) = (rows(header), rows(body));
        if body.is_empty() {
            std::mem::swap(&mut header, &mut body);
        }
        if !body.is_empty() {
            out.push(Stretch { area, header, body });
        }
    };
    for ((first, last), end) in headers {
        if first > next {
            add((1, 0), (next, first - 1));
        }
        let end = end.min(area.bottom);
        add((first, last), (next.max(last + 1), end));
        next = end + 1;
    }
    add((1, 0), (next, area.bottom));
    out
}

/// First and last rows of the tables with a header inside of an area, without those beside
/// others.
fn tables(sheet: &Sheet, area: &CellRange) -> Vec<Rows> {
    let tables = sheet.tables.iter();
    let tables = tables.filter(|own| own.shown.contains(&TablePart::HeaderRow));
    let ranges = tables.map(|own| &own.range).chain(&sheet.filters);
    let ranges = ranges.filter(|own| own.intersects(area) && own.top >= area.top);
    let mut rows: Vec<Rows> = ranges.map(|own| (own.top, own.bottom)).collect();
    rows.sort_unstable();
    let mut out: Vec<Rows> = Vec::new();
    for own in rows {
        if out.last().is_none_or(|(_, end)| *end < own.0) {
            out.push(own);
        }
    }
    out
}

/// Divides rows into pieces that stay together, which are not higher than a page.
fn pieces(rows: &[Slot], joins: &[Rows], most: f32) -> Vec<Vec<Slot>> {
    let mut out: Vec<Vec<Slot>> = Vec::with_capacity(rows.len());
    let mut joins = joins.iter().peekable();
    // The last row that has to be in the same piece.
    let mut end = 0;
    let mut open: Vec<Slot> = Vec::new();
    let mut close = |open: &mut Vec<Slot>| {
        let own = std::mem::take(open);
        match height(&own) > most {
            // It goes on on the next page anyway.
            true => out.extend(own.into_iter().map(|row| vec![row])),
            false if own.is_empty() => {}
            false => out.push(own),
        }
    };
    for row in rows {
        if row.index > end {
            close(&mut open);
        }
        while let Some((_, last)) = joins.next_if(|(first, _)| *first <= row.index) {
            end = end.max(*last);
        }
        open.push(*row);
    }
    close(&mut open);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn indices(rows: std::ops::Range<u32>, joins: &[Rows], most: f32) -> Vec<Vec<u32>> {
        let rows: Vec<_> = rows
            .map(|index| Slot {
                index,
                start: index as f32 * 10.0,
                size: 10.0,
            })
            .collect();
        let pieces = pieces(&rows, joins, most).into_iter();
        pieces
            .map(|own| own.iter().map(|row| row.index).collect())
            .collect()
    }

    #[test]
    fn joined_rows_stay_together_unless_no_page_has_room() {
        let joins = [(1, 2), (2, 3), (5, 6)];
        let whole = indices(0..8, &joins, 30.0);
        assert_eq!(
            whole,
            [vec![0], vec![1, 2, 3], vec![4], vec![5, 6], vec![7]]
        );
        let divided = indices(0..8, &joins, 29.0);
        assert_eq!(
            divided,
            [
                vec![0],
                vec![1],
                vec![2],
                vec![3],
                vec![4],
                vec![5, 6],
                vec![7]
            ]
        );
        // It starts above the first row.
        assert_eq!(indices(2..5, &joins, 30.0), [vec![2, 3], vec![4]]);
    }
}
