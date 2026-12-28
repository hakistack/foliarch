//! Lays out the pages of a workbook.
//!
//! The order in which things are drawn and their place on the page follow
//! `ScPrintFunc::PrintPage` and `PrintArea` in LibreOffice's
//! `sc/source/ui/view/printfun.cxx` (MPL-2.0).

mod cell;
mod grid;
mod icon;
mod insert;
mod look;
mod paging;
mod reading;
mod sparkline;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use foliarch_core::drawing::{
    Drawing, DrawingContent, Fill, Gradient, GradientShape, GradientStop, Paint, PathCommand,
    Stroke,
};
use foliarch_core::sheet::{
    Anchored, CellPoint, CellRange, CellShare, HorizontalAlign, ObjectPlace, Workbook,
};
use foliarch_core::sheet::{
    Cell, MAX_COLUMNS, MarginText, PageMargins, PrintSetup, Sheet, column_name,
};
use foliarch_core::word::{Alignment, Border, NumberFormat, Paragraph, Rgb, WordDocument};
use foliarch_core::{Diagnostics, Error, Limits, Result, Twips};

use crate::borders::{border_items, stroked};
use crate::display::{
    Area, Destination, Group, Heading, Item, Layout, Outline, Page, PageSink, is_tagged,
};
use crate::drawing::flatten;
use crate::flow::{Column, Flow, visible};
use crate::fonts::{FontLibrary, FontSet};
use crate::reading::Reader;
use crate::shape::FieldValues;
use crate::structure::Structure;
use foliarch_calc::value_format::show_number;

pub(crate) use cell::clipped;
use cell::{Composer, SQUARE, meet, plain_text};
use grid::{Axis, Grid};
pub use insert::{SheetPart, SheetRow, SheetView};
use look::Bar;
use paging::{Box, Frame, MarginBox, Paging, Part, headings};
use reading::{SheetReader, Shown, named};

/// Width of the lines between cells in twips.
const GRID_LINE: f32 = 5.0;
/// Space between bars or pictures and the edges of their cell.
const MARK_MARGIN: f32 = 10.0;
/// How far in twips what goes on in the next piece of a sheet reaches into it.
const SEAM: f32 = 1.0;
const BLACK: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(255, 255, 255);

/// Lays out the visible sheets of a workbook as they are printed.
///
/// The diagnostics describe content that is drawn differently from the
/// source, such as text in a substituted font. With `is_read`, the layout says what the
/// content means: each printed area is a table, followed by the objects on it.
///
/// # Errors
///
/// Fails if the document exceeds one of the limits or no font can be used.
pub fn layout_workbook<'l>(
    book: &Workbook,
    library: &'l FontLibrary,
    limits: &Limits,
    is_read: bool,
) -> Result<(Layout<'l>, Diagnostics)> {
    layout_workbook_to(book, library, limits, is_read, None)
}

/// Lays out the visible sheets of a workbook as [`layout_workbook`] does, and gives each page to
/// the sink, if there is one, as soon as it is complete.
///
/// # Errors
///
/// Fails if the document exceeds one of the limits or no font can be used.
pub fn layout_workbook_to<'l>(
    book: &Workbook,
    library: &'l FontLibrary,
    limits: &Limits,
    is_read: bool,
    mut sink: Option<&mut dyn PageSink>,
) -> Result<(Layout<'l>, Diagnostics)> {
    let started = Instant::now();
    let check = |pages: usize| {
        if pages > limits.max_pages {
            return Err(Error::LimitExceeded {
                limit: "max_pages",
                max: limits.max_pages as u64,
            });
        }
        match limits.max_duration {
            Some(max) if started.elapsed() > max => Err(Error::LimitExceeded {
                limit: "max_duration (milliseconds)",
                max: max.as_millis() as u64,
            }),
            _ => Ok(()),
        }
    };
    let doc = settings(book);
    let mut reader = is_read.then(|| Reader::new(&doc));
    let mut structure = Structure::default();
    let fonts = FontSet::new(library, book.fonts.clone());
    let time = limits.max_duration.map(|max| (started, max));
    let mut composer = Composer::new(Flow::for_objects(&doc, fonts, time));
    let mut sheets = Vec::new();
    let mut page_count = 0;
    let is_printed = |sheet: &&Sheet| !sheet.hidden && !sheet.print.is_off;
    for sheet in book.sheets.iter().filter(is_printed) {
        let grid = Grid::new(&mut composer, book, sheet)?;
        if sheet.is_chart {
            let part = Part::empty(&mut composer, &sheet.print)?;
            let [left, top, right, bottom] = part.frame.body.map(i64::from);
            let body = [0, 0, (right - left).max(0), (bottom - top).max(0)];
            let boxes = vec![body; sheet.objects.len()];
            page_count += 1;
            check(page_count)?;
            sheets.push((grid, boxes, vec![part]));
            continue;
        }
        let (boxes, bounds) = boxes(&grid);
        let paging = Paging {
            grid: &grid,
            boxes: &bounds,
            ends: Default::default(),
            check: &check,
        };
        let parts = paging.parts(&mut composer)?;
        page_count += parts.len();
        check(page_count)?;
        sheets.push((grid, boxes, parts));
    }
    // A document needs a page, which can still have a header and a footer.
    if page_count == 0
        && let Some((grid, _, parts)) = sheets.first_mut()
    {
        parts.push(Part::empty(&mut composer, &grid.sheet.print)?);
        page_count = 1;
    }

    let mut pages = Vec::new();
    // Pages so far, with those that the sink took.
    let mut done = 0;
    let mut headings = Vec::new();
    let mut number = 1;
    // Pages since the last sheet that starts to count anew.
    let mut position = 0;
    for (grid, boxes, parts) in &sheets {
        let print = &grid.sheet.print;
        if let Some(first) = print.first_page {
            (number, position) = (first, 0);
        }
        if !parts.is_empty() {
            headings.push(Heading {
                level: 0,
                text: grid.sheet.name.clone(),
                target: Destination { page: done, y: 0.0 },
            });
        }
        let mut reader = reader.as_mut().map(SheetReader::new);
        let objects = draw_objects(&mut composer, grid, boxes, reader.as_mut())?;
        for part in parts {
            check(done)?;
            if let Some(reader) = &mut reader {
                reader.page(grid, part.whole);
            }
            let mut painter = Painter {
                composer: &mut composer,
                grid,
                boxes,
                objects: &objects,
                reader: reader.as_mut(),
                items: Vec::new(),
            };
            let fields = FieldValues {
                page: number,
                page_format: NumberFormat::Decimal,
                page_count: page_count as u32,
            };
            painter.margins(&part.frame, fields, position == 0)?;
            if grid.sheet.is_chart {
                let [left, top, ..] = part.frame.body.map(|v| v as f32);
                for (index, (own, items)) in boxes.iter().zip(&objects).enumerate() {
                    let mut items = items.clone();
                    if let Some(reader) = &mut painter.reader {
                        reader.draw(index, own, &mut items);
                    }
                    for mut item in items {
                        item.translate(left, top);
                        painter.items.push(item);
                    }
                }
            } else {
                painter.cells(part)?;
            }
            let scale = part.frame.zoom as f32 / 100.0;
            let mut items = painter.items;
            if part.frame.zoom != 100 {
                items = vec![Item::Group(Group {
                    transform: [scale, 0.0, 0.0, scale, 0.0, 0.0],
                    clip: None,
                    opacity: 1.0,
                    items,
                })];
            }
            let page = Page {
                width: print.paper[0],
                height: print.paper[1],
                number,
                items,
            };
            match &mut sink {
                Some(sink) => sink.page(page, &composer.flow.fonts, &HashMap::new()),
                None => pages.push(page),
            }
            done += 1;
            number += 1;
            position += 1;
        }
        structure.parts.extend(reader.map(|own| own.finish(grid)));
    }
    for (grid, ..) in &sheets {
        let found = grid.looks.take_diagnostics();
        composer.flow.diagnostics.extend(found);
    }
    if done == 0 {
        let print = book.sheets.first().map(|sheet| sheet.print.clone());
        let [width, height] = print.unwrap_or_default().paper;
        pages.push(Page {
            width,
            height,
            number: 1,
            items: Vec::new(),
        });
    }
    let structure = reader.map(|reader| {
        composer.flow.diagnostics.extend(reader.diagnostics);
        structure.into()
    });
    let layout = Layout {
        pages,
        fonts: composer.flow.fonts,
        headings,
        bookmarks: HashMap::new(),
        structure,
    };
    Ok((layout, composer.flow.diagnostics))
}

/// A document whose text is laid out like that in text boxes and headers of a workbook.
fn settings(book: &Workbook) -> WordDocument {
    let mut doc = WordDocument::default();
    doc.settings.no_leading = true;
    doc.settings.word_lines = false;
    doc.styles.default_run = book.default_font.clone();
    doc.metadata.language = book.metadata.language.clone();
    doc
}

/// The cells of all visible sheets, with tabs between columns.
///
/// # Errors
///
/// Cells far from each other need many tabs, so the text can be longer than
/// [`Limits::max_expanded_bytes`].
pub fn workbook_text(book: &Workbook, limits: &Limits) -> Result<String> {
    let mut out = String::new();
    for sheet in book.sheets.iter().filter(|sheet| !sheet.hidden) {
        sheet_text(book, sheet, limits, &mut out)?;
    }
    Ok(out)
}

fn sheet_text(book: &Workbook, sheet: &Sheet, limits: &Limits, out: &mut String) -> Result<()> {
    let cells = sheet
        .cells
        .iter()
        .filter(|(_, cell)| !cell.value.is_empty());
    let mut last = None;
    for ((row, column), cell) in cells {
        // Empty rows and leading empty columns are left out.
        match last {
            Some((before, _)) if before != *row => out.push('\n'),
            Some((_, before)) => {
                out.extend(std::iter::repeat_n('\t', (column - before) as usize));
            }
            None => {}
        }
        let text = plain_text(book, cell);
        out.push_str(&text.replace(['\n', '\t'], " "));
        last = Some((*row, *column));
        if out.len() as u64 > limits.max_expanded_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_expanded_bytes",
                max: limits.max_expanded_bytes,
            });
        }
    }
    if last.is_some() {
        out.push('\n');
    }
    Ok(())
}

/// Where the objects of a sheet are, and the same with what turned ones need around.
fn boxes(grid: &Grid) -> (Vec<Box>, Vec<Box>) {
    let objects = &grid.sheet.objects;
    let boxes: Vec<_> = objects.iter().map(|own| place(grid, own)).collect();
    let bounds = objects.iter().zip(&boxes).map(|(object, own)| {
        let [x, y] = reach(&object.drawing, own);
        [own[0] - x, own[1] - y, own[2] + x, own[3] + y]
    });
    let bounds = bounds.collect();
    (boxes, bounds)
}

/// Where an object is on its sheet, from the first cell.
fn place(grid: &Grid, object: &Anchored) -> Box {
    let point = |point: &CellPoint| {
        // A point past its cell stays in the cell.
        let inside = |axis: &Axis, index: u32, by: Twips| {
            axis.offset(index) + i64::from(by.0.clamp(0, (axis.size(index) - 1).max(0)))
        };
        [
            inside(&grid.columns, point.column, point.x),
            inside(&grid.rows, point.row, point.y),
        ]
    };
    let drawing = &object.drawing;
    let mut size = [drawing.width, drawing.height];
    let [left, top] = match &object.place {
        ObjectPlace::Between(from, to) => {
            let ([left, top], [right, bottom]) = (point(from), point(to));
            return [left, top, right.max(left), bottom.max(top)];
        }
        ObjectPlace::Shares(from, to) => {
            let point = |at: &CellShare| {
                let inside = |axis: &Axis, index: u32, share: f32| {
                    let part = axis.size(index) as f32 * share.clamp(0.0, 1.0);
                    axis.offset(index) + part.round() as i64
                };
                [
                    inside(&grid.columns, at.column, at.x),
                    inside(&grid.rows, at.row, at.y),
                ]
            };
            let ([left, top], [right, bottom]) = (point(from), point(to));
            return [left, top, right.max(left), bottom.max(top)];
        }
        ObjectPlace::At(at, own) => {
            size = *own;
            // What is turned can start before its cell.
            let [left, top] = point(at);
            let before = |by: Twips| i64::from(by.0.min(0));
            [left + before(at.x), top + before(at.y)]
        }
        ObjectPlace::Fixed(x, y) => [i64::from(x.0), i64::from(y.0)],
    };
    let [width, height] = size.map(|v| i64::from(v.0));
    [left, top, left + width, top + height]
}

/// Whether an object lies on its side, so that the cells around it are those of
/// the turned one.
fn is_on_side(drawing: &Drawing) -> bool {
    (45.0..135.0).contains(&drawing.rotation.rem_euclid(180.0))
}

/// How far a turned object goes past its box to the sides, and up and down.
fn reach(drawing: &Drawing, own: &Box) -> [i64; 2] {
    let (width, height) = ((own[2] - own[0]) as f32, (own[3] - own[1]) as f32);
    let angle = drawing.rotation - if is_on_side(drawing) { 90.0 } else { 0.0 };
    let (sin, cos) = angle.to_radians().sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    let across = width * cos + height * sin - width;
    let down = height * cos + width * sin - height;
    [across, down].map(|more| (more / 2.0).max(0.0) as i64)
}

/// Draws the objects of a sheet, each in its own box.
fn draw_objects(
    composer: &mut Composer,
    grid: &Grid,
    boxes: &[Box],
    mut reader: Option<&mut SheetReader>,
) -> Result<Vec<Vec<Item>>> {
    let objects = grid.sheet.objects.iter().zip(boxes);
    let drawn = objects.map(|(object, own)| {
        let mut drawing = Cow::Borrowed(&*object.drawing);
        if let Some(reader) = &mut reader {
            reader.object(drawing.to_mut());
        }
        draw_object(&mut composer.flow, &drawing, own)
    });
    drawn.collect()
}

/// Draws an object into its box on the sheet. Positions count from the top
/// left corner of the box.
fn draw_object(flow: &mut Flow, drawing: &Drawing, own: &Box) -> Result<Vec<Item>> {
    let limit = |size: i64| size.clamp(0, 1 << 24) as i32;
    let (width, height) = (limit(own[2] - own[0]), limit(own[3] - own[1]));
    let size = match is_on_side(drawing) {
        true => [height, width],
        false => [width, height],
    };
    let column = Column::new(size[0], FieldValues::default());
    let old = [drawing.width.0, drawing.height.0];
    let mut drawing = drawing.clone();
    drawing.placement = None;
    drawing.overflow = Default::default();
    let mut scale = [1.0; 2];
    if matches!(drawing.content, DrawingContent::Group(_)) {
        // The objects inside have fixed places and sizes.
        for (scale, (new, old)) in scale.iter_mut().zip(size.iter().zip(old)) {
            if old > 0 {
                *scale = *new as f32 / old as f32;
            }
        }
    } else {
        [drawing.width, drawing.height] = size.map(Twips);
    }
    let object = flow.draw_box(&drawing, &column)?;
    let left = (width as f32 - object.width as f32 * scale[0]) / 2.0;
    let top = (height as f32 - object.height as f32 * scale[1]) / 2.0;
    if scale == [1.0; 2] && left == 0.0 && top == 0.0 {
        return Ok(object.items);
    }
    Ok(vec![Item::Group(Group {
        transform: [scale[0], 0.0, 0.0, scale[1], left, top],
        clip: None,
        opacity: 1.0,
        items: object.items,
    })])
}

/// A visible row or column on a page.
#[derive(Clone, Copy)]
struct Slot {
    index: u32,
    /// Left or top edge.
    start: f32,
    size: f32,
}

/// Cells that are drawn together, with nothing outside of `area`.
struct Block {
    columns: Vec<Slot>,
    rows: Vec<Slot>,
    area: Area,
    /// Rows right above and below whose borders count, although others draw them.
    near: [Option<u32>; 2],
}

/// Draws one page in twips of the document, before it is scaled.
struct Painter<'p, 'b, 'd, 'l, 'r> {
    composer: &'p mut Composer<'d, 'l>,
    grid: &'p Grid<'b>,
    boxes: &'p [Box],
    objects: &'p [Vec<Item>],
    /// Finds out what the content means, if somebody needs it.
    reader: Option<&'p mut SheetReader<'r, 'd>>,
    items: Vec<Item>,
}

impl Painter<'_, '_, '_, '_, '_> {
    fn margins(&mut self, frame: &Frame, fields: FieldValues, is_first: bool) -> Result<()> {
        let print = &self.grid.sheet.print;
        let even = print
            .even
            .as_ref()
            .filter(|_| fields.page.is_multiple_of(2));
        let first = print.first.as_ref().filter(|_| is_first);
        let own: &PageMargins = first.or(even).unwrap_or(&print.odd);
        let [_, top, _, bottom] = frame.body;
        let [left, right] = frame.sides;
        if let Some(header) = frame.header {
            let y = top - header.height;
            self.margin(&own.header, header, [left, y, right], fields)?;
        }
        if let Some(footer) = frame.footer {
            let y = bottom + footer.distance;
            self.margin(&own.footer, footer, [left, y, right], fields)?;
        }
        Ok(())
    }

    fn margin(
        &mut self,
        text: &MarginText,
        own: MarginBox,
        [left, top, right]: [i32; 3],
        fields: FieldValues,
    ) -> Result<()> {
        let height = own.height - own.distance;
        let alignments = [Alignment::Start, Alignment::Center, Alignment::End];
        for (paragraphs, alignment) in text.parts.iter().zip(alignments) {
            if paragraphs.is_empty() {
                continue;
            }
            let mut column = Column::new(right - left, fields);
            column.paragraph.alignment = Some(alignment);
            let blocks = blocks(paragraphs);
            let (lines, needed) = self.composer.flow.stack(&blocks, &mut column)?;
            let y = top + (height - needed).max(0) / 2;
            let items = flatten(lines, left, y);
            if needed > height {
                let area = Area {
                    x: left as f32,
                    y: top as f32,
                    width: (right - left) as f32,
                    height: height as f32,
                };
                self.items.push(clipped(items, area));
            } else {
                self.items.extend(items);
            }
        }
        Ok(())
    }

    /// Draws the cells with the rows and columns that repeat.
    fn cells(&mut self, part: &Part) -> Result<()> {
        let grid = self.grid;
        let print: &PrintSetup = &grid.sheet.print;
        let mut area = part.area;
        let repeated = |own: Option<(u32, u32)>, first: &mut u32| {
            let (from, to) = own?;
            if *first > from && *first <= to {
                *first = to + 1;
            }
            (*first > to).then_some((from, to))
        };
        let repeated_columns = repeated(print.repeated_columns, &mut area.left);
        let repeated_rows = repeated(print.repeated_rows, &mut area.top);
        let headings = headings(print, part.whole.bottom);

        let [left, top, right, bottom] = part.frame.body.map(|v| v as f32);
        let length = |axis: &Axis, own: Option<(u32, u32)>, first: u32, last: u32| {
            let repeated = own.map_or(0, |(from, to)| axis.length(from, to));
            let own = if first <= last {
                axis.length(first, last)
            } else {
                0
            };
            [repeated as f32, own as f32]
        };
        let widths = length(&grid.columns, repeated_columns, area.left, area.right);
        let heights = length(&grid.rows, repeated_rows, area.top, area.bottom);
        let headings = headings.map(|v| v as f32);
        let width = headings[0] + widths[0] + widths[1];
        let height = headings[1] + heights[0] + heights[1];
        let rtl = grid.sheet.rtl;
        let mut x = left;
        let mut y = top;
        if print.centered[0] {
            x += (right - left - width) / 2.0;
        } else if rtl {
            x += right - left - width;
        }
        if print.centered[1] {
            y += (bottom - top - height) / 2.0;
        }

        // Start and size of the headings, what repeats and the rest.
        let across = |i: usize| {
            let sizes = [headings[0], widths[0], widths[1]];
            let before: f32 = sizes[..i].iter().sum();
            match rtl {
                true => (x + width - before - sizes[i], sizes[i]),
                false => (x + before, sizes[i]),
            }
        };
        let down = |i: usize| {
            let sizes = [headings[1], heights[0], heights[1]];
            (y + sizes[..i].iter().sum::<f32>(), sizes[i])
        };
        let columns = [repeated_columns, Some((area.left, area.right))];
        let rows = [repeated_rows, Some((area.top, area.bottom))];
        let is_shown = |(first, last): &(u32, u32)| first <= last;
        // What repeats can go on far below the paper, on every page.
        let visible = |axis: &Axis, first: u32, last: u32, room: f32| {
            let end = axis.offset(first) + (room.max(0.0) + bottom - top) as i64;
            last.min(axis.at(end, last + 1)).max(first)
        };
        let mut parts = Vec::new();
        for (i, own) in columns.iter().enumerate() {
            if let Some((first, last)) = own.filter(is_shown) {
                let (x, width) = across(i + 1);
                let room = if rtl { x + width - left } else { right - x };
                let last = if i == 0 {
                    visible(&grid.columns, first, last, room)
                } else {
                    last
                };
                let mirror = rtl.then_some(x + width);
                let slots = slots(&grid.columns, first, last, x, mirror);
                parts.push((x, width, slots));
            }
        }
        let mut all_rows = Vec::new();
        for (i, own) in rows.iter().enumerate() {
            let Some((first, last)) = own.filter(is_shown) else {
                continue;
            };
            let (y, height) = down(i + 1);
            let last = if i == 0 {
                visible(&grid.rows, first, last, bottom - y)
            } else {
                last
            };
            let rows = slots(&grid.rows, first, last, y, None);
            for (x, width, columns) in &parts {
                let area = Area {
                    x: *x,
                    y,
                    width: *width,
                    height,
                };
                self.block(&Block {
                    columns: columns.clone(),
                    rows: rows.clone(),
                    area,
                    near: [None; 2],
                })?;
            }
            all_rows.extend(rows);
        }
        if print.headings {
            let all_columns: Vec<_> = parts.into_iter().flat_map(|part| part.2).collect();
            self.headings(&all_columns, &all_rows, [across(0), down(0)])?;
        }
        if print.headings || print.grid_lines {
            self.frame(Area {
                x,
                y,
                width,
                height,
            });
        }
        Ok(())
    }

    fn block(&mut self, block: &Block) -> Result<()> {
        self.draw_objects(block, true);
        self.fills(block);
        self.marks(block);
        self.sparklines(block);
        self.borders(block);
        let covered = self.texts(block)?;
        if self.grid.sheet.print.grid_lines {
            self.grid_lines(block, &covered);
        }
        self.links(block);
        self.draw_objects(block, false);
        Ok(())
    }

    /// Edges of an area of cells, of which some can be outside of the block.
    fn area(&self, block: &Block, range: &CellRange) -> Area {
        let grid = self.grid;
        let first = |slots: &[Slot]| slots.first().map(|slot| (slot.index, slot.start));
        let (row, y) = first(&block.rows).unwrap_or((range.top, block.area.y));
        let height = grid.rows.length(range.top, range.bottom) as f32;
        let y = y + (grid.rows.offset(range.top) - grid.rows.offset(row)) as f32;
        let column = block.columns.first().copied().unwrap_or(Slot {
            index: range.left,
            start: block.area.x,
            size: 0.0,
        });
        let width = grid.columns.length(range.left, range.right) as f32;
        let before = grid.columns.offset(range.left) - grid.columns.offset(column.index);
        let x = match grid.sheet.rtl {
            true => column.start + column.size - before as f32 - width,
            false => column.start + before as f32,
        };
        Area {
            x,
            y,
            width,
            height,
        }
    }

    fn single(&self, block: &Block, row: u32, column: u32) -> Area {
        self.area(block, &self.grid.cells(row, column))
    }

    fn fills(&mut self, block: &Block) {
        let grid = self.grid;
        let fill = |row: u32, column: u32| {
            let merge = grid.merge(row, column);
            let (row, column) = merge.map_or((row, column), |m| (m.top, m.left));
            grid.format(row, column).fill
        };
        for (index, row) in block.rows.iter().enumerate() {
            // The next colour covers this, so that nothing shines through between them.
            let below = block.near[1].filter(|_| index + 1 == block.rows.len());
            let more = |column: u32| {
                below
                    .and_then(|row| fill(row, column))
                    .map_or(0.0, |_| SEAM)
            };
            let mut open: Option<(Area, Rgb)> = None;
            for column in &block.columns {
                let fill = fill(row.index, column.index);
                let own = Area {
                    x: column.start,
                    y: row.start,
                    width: column.size,
                    height: row.size + more(column.index),
                };
                match (&mut open, fill) {
                    (Some((area, color)), Some(fill))
                        if *color == fill && area.height == own.height =>
                    {
                        let end = (area.x + area.width).max(own.x + own.width);
                        area.x = area.x.min(own.x);
                        area.width = end - area.x;
                    }
                    (_, fill) => {
                        let done = std::mem::replace(&mut open, fill.map(|fill| (own, fill)));
                        let done = done.map(|(area, color)| Item::Rect(area, color));
                        self.items.extend(done);
                    }
                }
            }
            self.items
                .extend(open.map(|(area, color)| Item::Rect(area, color)));
        }
    }

    /// Draws bars and pictures that show the values of cells.
    fn marks(&mut self, block: &Block) {
        let grid = self.grid;
        if grid.sheet.conditions.is_empty() {
            return;
        }
        for row in &block.rows {
            for column in &block.columns {
                let shown = grid.format(row.index, column.index);
                let Some(look) = shown.look() else {
                    continue;
                };
                let area = self.single(block, row.index, column.index);
                let mut items = Vec::new();
                if let Some(bar) = &look.bar {
                    items.extend(bar_items(bar, area));
                }
                if let Some(icon) = look.icon {
                    let size = shown.font.size.unwrap_or_default().0 as f32;
                    let place = Area {
                        x: area.x + MARK_MARGIN,
                        y: area.y + area.height - MARK_MARGIN - size,
                        width: size,
                        height: size,
                    };
                    let icon = icon::draw(icon, place);
                    let is_inside = size <= area.width.min(area.height);
                    match is_inside {
                        true => items.extend(icon),
                        false => items.push(clipped(icon, area)),
                    }
                }
                if look.hides_value
                    && let Some(reader) = &mut self.reader
                    && let Some(cell) = grid.cell(row.index, column.index)
                {
                    let value = (Shown::Mark, plain_text(grid.book, cell));
                    items = reader.figure(grid, block, [row.index, column.index], value, items);
                }
                self.items.extend(items);
            }
        }
    }

    fn sparklines(&mut self, block: &Block) {
        let ends = |slots: &[Slot]| Some((slots.first()?.index, slots.last()?.index));
        let (Some(rows), Some(columns)) = (ends(&block.rows), ends(&block.columns)) else {
            return;
        };
        let shown = CellRange {
            left: columns.0,
            top: rows.0,
            right: columns.1,
            bottom: rows.1,
        };
        let grid = self.grid;
        for own in grid.sparklines(rows) {
            let cells = grid.cells(own.row, own.column);
            if cells.intersects(&shown) {
                let mut items = sparkline::draw(own, self.area(block, &cells));
                if let Some(reader) = &mut self.reader {
                    let points = own.points.iter().flatten();
                    let values = points.map(|own| show_number("", own.value, false).text);
                    let values = (Shown::Sparkline, values.collect::<Vec<_>>().join(", "));
                    items = reader.figure(grid, block, [own.row, own.column], values, items);
                }
                self.items.push(clipped(items, block.area));
            }
        }
    }

    /// The line between two cells beside or below each other.
    fn edge(
        &self,
        first: Option<[u32; 2]>,
        second: Option<[u32; 2]>,
        down: bool,
    ) -> Option<Border> {
        let grid = self.grid;
        if let (Some(a), Some(b)) = (first, second)
            && let Some(merge) = grid.merge(a[0], a[1])
            && merge.contains(b[0], b[1])
        {
            return None;
        }
        // Left, top, right and bottom; in sheets from right to left the first
        // column is at the right, but borders keep their side.
        let (before, after) = match down {
            true => (3, 1),
            false => (2, 0),
        };
        let side = |cell: Option<[u32; 2]>, side: usize| {
            let [mut row, mut column] = cell?;
            if grid.sheet.merges_share_borders
                && let Some(merge) = grid.merge(row, column)
            {
                [row, column] = [merge.top, merge.left];
            }
            visible(grid.format(row, column).borders[side])
        };
        let (a, b) = (side(first, before), side(second, after));
        match (a, b) {
            (Some(a), Some(b)) if a.width.0 > b.width.0 => Some(a),
            (a, b) => b.or(a),
        }
    }

    fn borders(&mut self, block: &Block) {
        let rtl = self.grid.sheet.rtl;
        let mut columns = block.columns.clone();
        if rtl {
            columns.reverse();
        }
        let rows = &block.rows;
        let (Some(right), Some(bottom)) = (columns.last(), rows.last()) else {
            return;
        };
        // A border shows only on the page of its cell, so there are no cells
        // before the first one and after the last one.
        let near = |slots: &[Slot], [before, after]: [Option<u32>; 2]| -> Vec<Option<u32>> {
            let own = slots.iter().map(|slot| Some(slot.index));
            [before].into_iter().chain(own).chain([after]).collect()
        };
        let (across, down) = (near(&columns, [None; 2]), near(rows, block.near));
        let mut xs: Vec<f32> = columns.iter().map(|slot| slot.start).collect();
        xs.push(right.start + right.size);
        let mut ys: Vec<f32> = rows.iter().map(|slot| slot.start).collect();
        ys.push(bottom.start + bottom.size);
        let cell = |row: usize, column: usize| Some([down[row]?, across[column]?]);

        // Lines from top to bottom, then from left to right, whose ends reach
        // over the others.
        let vertical: Vec<Vec<Option<Border>>> = (0..xs.len())
            .map(|x| {
                let rows = 1..=rows.len();
                rows.map(|y| self.edge(cell(y, x), cell(y, x + 1), false))
                    .collect()
            })
            .collect();
        let horizontal: Vec<Vec<Option<Border>>> = (0..ys.len())
            .map(|y| {
                let columns = 1..=columns.len();
                columns
                    .map(|x| self.edge(cell(y, x), cell(y + 1, x), true))
                    .collect()
            })
            .collect();
        let wide = |border: Option<Border>| border.map_or(0, |border| border.width.0);
        let mut out = Vec::new();
        for (index, (x, line)) in xs.iter().zip(&vertical).enumerate() {
            let below = down.last().copied().flatten();
            let beside = |column: usize| Some([below?, across[column]?]);
            let next = below.and_then(|_| self.edge(beside(index), beside(index + 1), false));
            for (from, to, border) in stretches(line) {
                let width = border.width.0;
                let start = ys[from].round() as i32;
                let left = (x - width as f32 / 2.0).round() as i32;
                let mut height = ys[to].round() as i32 - start;
                if to == rows.len() && next == Some(border) {
                    height += SEAM as i32;
                }
                out.extend(border_items(left, start, width, height, border));
            }
        }
        for (i, (y, line)) in ys.iter().zip(&horizontal).enumerate() {
            for (from, to, border) in stretches(line) {
                let crossing = |x: usize| {
                    let above = i.checked_sub(1).map_or(0, |i| wide(vertical[x][i]));
                    let below = vertical[x].get(i).map_or(0, |border| wide(*border));
                    above.max(below) / 2
                };
                let start = xs[from].round() as i32 - crossing(from);
                let end = xs[to].round() as i32 + crossing(to);
                let height = border.width.0;
                let top = (y - height as f32 / 2.0).round() as i32;
                out.extend(border_items(start, top, end - start, height, border));
            }
        }
        self.items.append(&mut out);
        self.diagonals(block);
    }

    fn diagonals(&mut self, block: &Block) {
        let grid = self.grid;
        if grid.book.formats.iter().all(|f| f.diagonals == [None; 2]) {
            return;
        }
        let mut seen = HashSet::new();
        for row in &block.rows {
            for column in &block.columns {
                let merge = grid.merge(row.index, column.index);
                let origin = merge.map_or((row.index, column.index), |m| (m.top, m.left));
                if !seen.insert(origin) {
                    continue;
                }
                let lines = grid.format(origin.0, origin.1).diagonals;
                let area = self.single(block, origin.0, origin.1);
                for (border, [from, to]) in lines.into_iter().zip([[0.0, 1.0], [1.0, 0.0]]) {
                    let Some(border) = visible(border) else {
                        continue;
                    };
                    let path = [PathCommand::Move([0.0, from]), PathCommand::Line([1.0, to])];
                    let stroke = Stroke::solid(border.color, border.width.0 as f32);
                    let line = stroked(area, &path, stroke);
                    self.items.push(clipped(vec![line], meet(area, block.area)));
                }
            }
        }
    }

    /// Draws the texts and returns the cells whose right edge they cover.
    fn texts(&mut self, block: &Block) -> Result<HashSet<(u32, u32)>> {
        let grid = self.grid;
        let mut covered = HashSet::new();
        let (Some(first), Some(last)) = (block.columns.first(), block.columns.last()) else {
            return Ok(covered);
        };
        let mut merges = HashSet::new();
        for row in &block.rows {
            let mut columns: Vec<u32> = Vec::new();
            for slot in &block.columns {
                match grid.merge(row.index, slot.index) {
                    None => columns.push(slot.index),
                    Some(merge) => {
                        if merges.insert((merge.top, merge.left)) {
                            self.text(block, merge.top, merge.left, &mut covered)?;
                        }
                    }
                }
            }
            // Text from cells outside that goes on in this block.
            let in_row =
                |from: u32, to: u32| grid.sheet.cells.range((row.index, from)..(row.index, to));
            let shows = |cell: &(&(u32, u32), &Cell)| !cell.1.value.is_empty();
            let outside = |at: &(u32, u32)| grid.merge(at.0, at.1).is_none().then_some(at.1);
            if grid.is_empty(row.index, first.index) {
                let before = in_row(0, first.index).rev().find(shows);
                columns.extend(before.and_then(|(at, _)| outside(at)));
            }
            if grid.is_empty(row.index, last.index) {
                let after = in_row(last.index + 1, MAX_COLUMNS).find(shows);
                columns.extend(after.and_then(|(at, _)| outside(at)));
            }
            for column in columns {
                self.text(block, row.index, column, &mut covered)?;
            }
        }
        Ok(covered)
    }

    fn text(
        &mut self,
        block: &Block,
        row: u32,
        column: u32,
        covered: &mut HashSet<(u32, u32)>,
    ) -> Result<()> {
        let grid = self.grid;
        if grid.is_empty(row, column) {
            return Ok(());
        }
        let mut area = self.single(block, row, column);
        if area.width <= 0.0 || area.height <= 0.0 {
            return Ok(());
        }
        let format = grid.format(row, column);
        if format.horizontal == HorizontalAlign::CenterAcross {
            // The empty cells that follow with the same alignment belong to it.
            let mut last = column;
            while last + 1 < MAX_COLUMNS
                && grid.is_empty(row, last + 1)
                && grid.format(row, last + 1).horizontal == HorizontalAlign::CenterAcross
            {
                last += 1;
                covered.insert((row, last - 1));
            }
            area = self.area(
                block,
                &CellRange {
                    left: column,
                    top: row,
                    right: last,
                    bottom: row,
                },
            );
        }
        let name = self.reader.as_mut();
        let name = name.and_then(|reader| reader.name([row, column], Shown::Text));
        self.composer.tag = name.unwrap_or(0);
        let drawn = self.composer.draw(grid, [row, column], area, block.area);
        self.composer.tag = 0;
        let mut drawn = drawn?;
        if let (Some(tag), Some(reader)) = (name, &mut self.reader)
            && drawn.items.iter().any(is_tagged)
        {
            reader.add(grid, block, [row, column], (Shown::Text, tag, None));
            if drawn.text.is_some() {
                drawn.items = vec![named(tag, drawn.text, drawn.items)];
            }
        }
        self.items.extend(drawn.items);
        covered.extend(drawn.covered.into_iter().map(|column| (row, column)));
        Ok(())
    }

    fn links(&mut self, block: &Block) {
        let grid = self.grid;
        let (Some(first), Some(last)) = (block.rows.first(), block.rows.last()) else {
            return;
        };
        for (index, (range, target)) in grid.sheet.links.iter().enumerate() {
            if range.bottom < first.index || range.top > last.index {
                continue;
            }
            let area = meet(self.area(block, range), block.area);
            if area.width > 0.0 && area.height > 0.0 {
                let mut link = Item::Link(area, target.clone());
                if let Some(reader) = &mut self.reader {
                    link = reader.link(grid, block, index, (range, target), link);
                }
                self.items.push(link);
            }
        }
    }

    /// Draws the lines between cells, except inside merged areas and where
    /// text goes on.
    fn grid_lines(&mut self, block: &Block, covered: &HashSet<(u32, u32)>) {
        let grid = self.grid;
        let same = |a: [u32; 2], b: [u32; 2]| {
            grid.merge(a[0], a[1])
                .is_some_and(|merge| merge.contains(b[0], b[1]))
        };
        let mut out = Vec::new();
        let mut line = |x: f32, y: f32, width: f32, height: f32| {
            let half = GRID_LINE / 2.0;
            let area = Area {
                x: x - half,
                y: y - half,
                width: width + GRID_LINE,
                height: height + GRID_LINE,
            };
            out.push(Item::Rect(area, BLACK));
        };
        for (i, column) in block.columns.iter().enumerate() {
            let next = block.columns.get(i + 1);
            let x = match grid.sheet.rtl {
                true => column.start,
                false => column.start + column.size,
            };
            let mut start = None;
            for row in &block.rows {
                let hidden = covered.contains(&(row.index, column.index))
                    || next.is_some_and(|next| {
                        same([row.index, column.index], [row.index, next.index])
                    });
                match (hidden, start) {
                    (true, Some(from)) => {
                        line(x, from, 0.0, row.start - from);
                        start = None;
                    }
                    (false, None) => start = Some(row.start),
                    _ => {}
                }
            }
            if let Some(from) = start {
                line(x, from, 0.0, block.area.y + block.area.height - from);
            }
        }
        for (i, row) in block.rows.iter().enumerate() {
            let next = block.rows.get(i + 1);
            let y = row.start + row.size;
            for column in &block.columns {
                let hidden = next.is_some_and(|next| {
                    same([row.index, column.index], [next.index, column.index])
                });
                if !hidden {
                    line(column.start, y, column.size, 0.0);
                }
            }
        }
        self.items.append(&mut out);
    }

    /// Draws the objects that are behind the cells or in front of them.
    fn draw_objects(&mut self, block: &Block, is_behind: bool) {
        let grid = self.grid;
        let (Some(column), Some(row)) = (block.columns.first(), block.rows.first()) else {
            return;
        };
        let [left, top] = [
            grid.columns.offset(column.index),
            grid.rows.offset(row.index),
        ];
        let objects = grid.sheet.objects.iter().zip(self.boxes);
        for (index, ((object, own), items)) in objects.zip(self.objects).enumerate() {
            if object.is_behind != is_behind {
                continue;
            }
            let width = (own[2] - own[0]) as f32;
            let x = match grid.sheet.rtl {
                true => column.start + column.size - (own[0] - left) as f32 - width,
                false => column.start + (own[0] - left) as f32,
            };
            let y = row.start + (own[1] - top) as f32;
            let height = (own[3] - own[1]) as f32;
            let page = block.area;
            let [across, down] = reach(&object.drawing, own).map(|more| more as f32);
            let (left, right) = (x - across, x + width + across);
            let (top, bottom) = (y - down, y + height + down);
            if left > page.x + page.width
                || top > page.y + page.height
                || right < page.x
                || bottom < page.y
            {
                continue;
            }
            let mut items = items.clone();
            if let Some(reader) = &mut self.reader {
                reader.draw(index, own, &mut items);
            }
            items.iter_mut().for_each(|item| item.translate(x, y));
            let is_inside = left >= page.x
                && top >= page.y
                && right <= page.x + page.width
                && bottom <= page.y + page.height;
            match is_inside {
                true => self.items.extend(items),
                false => self.items.push(clipped(items, page)),
            }
        }
    }

    /// Letters above columns and numbers beside rows.
    fn headings(
        &mut self,
        columns: &[Slot],
        rows: &[Slot],
        [(x, width), (y, height)]: [(f32, f32); 2],
    ) -> Result<()> {
        let font = self.grid.book.default_font.clone();
        let mut boxes = Vec::new();
        for column in columns {
            let area = Area {
                x: column.start,
                y,
                width: column.size,
                height,
            };
            boxes.push((area, column_name(column.index)));
        }
        for row in rows {
            let area = Area {
                x,
                y: row.start,
                width,
                height: row.size,
            };
            boxes.push((area, (row.index + 1).to_string()));
        }
        for (area, text) in boxes {
            self.frame(area);
            let (items, width, height) = self.composer.simple(&text, &font)?;
            for mut item in items {
                let x = area.x + (area.width - width) / 2.0;
                item.translate(x, area.y + (area.height - height) / 2.0);
                self.items.push(item);
            }
        }
        Ok(())
    }

    fn frame(&mut self, area: Area) {
        let stroke = Stroke::solid(BLACK, GRID_LINE);
        self.items.push(stroked(area, &SQUARE, stroke));
    }
}

impl Composer<'_, '_> {
    /// Height of one part of a header or footer.
    fn stacked_height(&mut self, paragraphs: &[Paragraph], width: i32) -> Result<i32> {
        if paragraphs.is_empty() {
            return Ok(0);
        }
        let mut column = Column::new(width, FieldValues::default());
        Ok(self.flow.stack(&blocks(paragraphs), &mut column)?.1)
    }
}

/// Draws a bar into the box of its cell.
fn bar_items(bar: &Bar, area: Area) -> Vec<Item> {
    let inner = Area {
        x: area.x + MARK_MARGIN,
        y: area.y + MARK_MARGIN,
        width: (area.width - 2.0 * MARK_MARGIN).max(0.0),
        height: (area.height - 2.0 * MARK_MARGIN).max(0.0),
    };
    let zero = inner.x + inner.width * bar.zero;
    let own = match bar.length < 0.0 {
        true => {
            let width = (zero - inner.x) * -bar.length;
            Area {
                x: zero - width,
                width,
                ..inner
            }
        }
        false => Area {
            x: zero,
            width: (inner.x + inner.width - zero) * bar.length,
            ..inner
        },
    };
    let mut out = Vec::new();
    if own.width > 0.0 {
        let stop = |position: f32, color: Rgb| GradientStop {
            position,
            color,
            opacity: 1.0,
        };
        let colors = match bar.length < 0.0 {
            true => [WHITE, bar.color],
            false => [bar.color, WHITE],
        };
        let fill = Paint::Gradient(Gradient {
            stops: vec![stop(0.0, colors[0]), stop(1.0, colors[1])],
            shape: GradientShape::Linear(0.0),
        });
        out.push(match bar.fades {
            false => Item::Rect(own, bar.color),
            true => Item::Path(
                own,
                std::boxed::Box::new(Outline {
                    path: SQUARE.into(),
                    fill: Some(Fill {
                        paint: fill,
                        opacity: 1.0,
                        even_odd: false,
                    }),
                    stroke: None,
                }),
            ),
        });
    }
    if bar.zero > 0.0 && bar.zero < 1.0 {
        let line = Area {
            x: zero,
            width: 0.0,
            ..area
        };
        let path = [PathCommand::Move([0.0, 0.0]), PathCommand::Line([0.0, 1.0])];
        let mut stroke = Stroke::solid(bar.axis_color, GRID_LINE);
        stroke.dash = (&[3.0, 3.0]).into();
        stroke.dash_unit = Some(MARK_MARGIN);
        out.push(stroked(line, &path, stroke));
    }
    out
}

fn blocks(paragraphs: &[Paragraph]) -> Vec<foliarch_core::word::Block> {
    let paragraphs = paragraphs.iter().cloned();
    paragraphs
        .map(foliarch_core::word::Block::Paragraph)
        .collect()
}

/// The visible rows or columns from one to another. `mirror` is the right end
/// if the first one is there.
fn slots(axis: &Axis, first: u32, last: u32, start: f32, mirror: Option<f32>) -> Vec<Slot> {
    let mut out = Vec::new();
    let origin = axis.offset(first);
    let mut index = first;
    while index <= last {
        let (size, end) = axis.run(index);
        if size == 0 {
            index = end.saturating_add(1);
            continue;
        }
        let before = (axis.offset(index) - origin) as f32;
        let size = size as f32;
        let start = match mirror {
            Some(end) => end - before - size,
            None => start + before,
        };
        out.push(Slot { index, start, size });
        index += 1;
    }
    out
}

/// Neighbours with the same border: the first, the one after the last and the
/// border.
fn stretches(line: &[Option<Border>]) -> Vec<(usize, usize, Border)> {
    let mut out: Vec<(usize, usize, Border)> = Vec::new();
    for (i, border) in line.iter().enumerate() {
        let Some(border) = border else { continue };
        match out.last_mut() {
            Some((_, end, last)) if *end == i && last == border => *end = i + 1,
            _ => out.push((i, i + 1, *border)),
        }
    }
    out
}
