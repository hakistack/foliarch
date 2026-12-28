//! Divides sheets into pages.
//!
//! The printed area, the scale and the page breaks follow
//! `ScPrintFunc::AdjustPrintArea`, `CalcZoom` and `CalcPages` in LibreOffice's
//! `sc/source/ui/view/printfun.cxx`, and `ScTable::UpdatePageBreaks` in
//! `sc/source/core/data/table5.cxx` (MPL-2.0).

use std::cell::RefCell;
use std::collections::HashMap;

use foliarch_core::Result;
use foliarch_core::sheet::{CellRange, MAX_COLUMNS, MAX_ROWS, PageMargins, PrintScale, PrintSetup};

use super::cell::Composer;
use super::grid::{Axis, Grid};

/// Smallest scale in percent.
const MIN_ZOOM: i32 = 10;
/// Empty rows below the data that a print area may have before the area ends
/// with the data.
const EMPTY_ROWS: u32 = 23 * 42;

/// Width of the numbers of rows and height of the letters of columns, if a
/// printed area up to this row has them.
pub(super) fn headings(print: &PrintSetup, last: u32) -> [i32; 2] {
    match print.headings {
        // Numbers with up to five digits have the usual width.
        true => [567.max(113 * ((last + 1).ilog10() as i32 + 1)), 256],
        false => [0; 2],
    }
}

/// A header or footer.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MarginBox {
    /// Height with the distance to the cells.
    pub height: i32,
    pub distance: i32,
}

/// Distances on a page in twips of the document, before it is scaled.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    /// Scale in percent.
    pub zoom: i32,
    /// Edges of the area for cells: left, top, right and bottom.
    pub body: [i32; 4],
    /// Left and right edges of the header and footer.
    pub sides: [i32; 2],
    pub header: Option<MarginBox>,
    pub footer: Option<MarginBox>,
}

/// Cells on one page, without the rows and columns that repeat on all pages.
#[derive(Clone, Copy, Debug)]
pub(super) struct Part {
    pub area: CellRange,
    /// The printed area that it is a part of.
    pub whole: CellRange,
    pub frame: Frame,
}

impl Part {
    /// The first cell on a page of its own.
    pub fn empty(composer: &mut Composer, print: &PrintSetup) -> Result<Self> {
        let area = CellRange {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let frame = frame(composer, print, 100)?;
        Ok(Self {
            area,
            whole: area,
            frame,
        })
    }
}

/// Where an object of a sheet is: left, top, right and bottom.
pub(super) type Box = [i64; 4];

pub(super) struct Paging<'g, 'b> {
    pub grid: &'g Grid<'b>,
    pub boxes: &'g [Box],
    /// The last columns that the texts of cells reach, once they are known.
    pub ends: RefCell<HashMap<(u32, u32), u32>>,
    /// Refuses a number of pages above the limit.
    pub check: &'g dyn Fn(usize) -> Result<()>,
}

impl Paging<'_, '_> {
    /// All pages of a sheet in order.
    pub fn parts(&self, composer: &mut Composer) -> Result<Vec<Part>> {
        let print = &self.grid.sheet.print;
        let mut out = Vec::new();
        if print.areas.is_empty() {
            let whole = CellRange {
                left: 0,
                top: 0,
                right: MAX_COLUMNS - 1,
                bottom: MAX_ROWS - 1,
            };
            self.area_parts(composer, whole, &mut out)?;
        }
        for area in &print.areas {
            self.area_parts(composer, *area, &mut out)?;
        }
        Ok(out)
    }

    fn area_parts(
        &self,
        composer: &mut Composer,
        area: CellRange,
        out: &mut Vec<Part>,
    ) -> Result<()> {
        let Some(area) = self.printed_area(composer, area)? else {
            return Ok(());
        };
        let (frame, pages) = self.scaled_pages(composer, area)?;
        let [columns, rows] = pages;
        let whole = area;
        let start = out.len();
        // Pages without any content do not count.
        for (top, bottom) in rows {
            let part = |(left, right)| CellRange {
                left,
                top,
                right,
                bottom,
            };
            // Finding out that there is nothing takes time, too.
            (self.check)(out.len())?;
            let mut left_is_empty = false;
            for columns in &columns {
                let area = part(*columns);
                let is_empty = self.is_blank(composer, &area, left_is_empty)?;
                left_is_empty = is_empty;
                if !is_empty {
                    out.push(Part { area, whole, frame });
                    (self.check)(out.len())?;
                }
            }
        }
        if !self.grid.sheet.print.across_first {
            out[start..].sort_by_key(|part| part.area.left);
        }
        Ok(())
    }

    /// Limits an area to what shows something, if it consists of whole rows or
    /// columns.
    pub fn printed_area(
        &self,
        composer: &mut Composer,
        area: CellRange,
    ) -> Result<Option<CellRange>> {
        let grid = self.grid;
        let all_columns = area.left == 0 && area.right == MAX_COLUMNS - 1;
        let mut all_rows = area.top == 0 && area.bottom == MAX_ROWS - 1;
        let used = self.used_part(&area);
        if !all_rows && area.top == 0 {
            let bottom = used.map_or(0, |used| used.bottom);
            all_rows = bottom + EMPTY_ROWS < area.bottom;
        }
        if !all_rows && !all_columns {
            return Ok(Some(area));
        }
        let Some(used) = used else {
            return Ok(None);
        };
        let mut out = area;
        if all_columns {
            out.right = used.right;
        }
        if all_rows {
            out.bottom = used.bottom;
        }
        // Merged areas are printed as a whole.
        loop {
            let before = out;
            for merge in &grid.sheet.merges {
                if merge.intersects(&out) {
                    if all_columns {
                        out.right = out.right.max(merge.right);
                    }
                    if all_rows {
                        out.bottom = out.bottom.max(merge.bottom);
                    }
                }
            }
            if out == before {
                break;
            }
        }
        if all_columns {
            out.right = self.text_end(composer, &out)?;
        }
        Ok(Some(out))
    }

    fn used_part(&self, area: &CellRange) -> Option<CellRange> {
        let grid = self.grid;
        let mut out = grid.used_part(area);
        let (left, top) = (grid.columns.offset(area.left), grid.rows.offset(area.top));
        let right = grid.columns.offset(area.right + 1);
        let bottom = grid.rows.offset(area.bottom + 1);
        for own in self.boxes {
            if own[2] < left || own[0] > right || own[3] < top || own[1] > bottom {
                continue;
            }
            let end = CellRange {
                right: grid.columns.at(own[2].max(0), MAX_COLUMNS).min(area.right),
                bottom: grid.rows.at(own[3].max(0), MAX_ROWS).min(area.bottom),
                ..*area
            };
            out = Some(match out {
                Some(out) => CellRange {
                    right: out.right.max(end.right),
                    bottom: out.bottom.max(end.bottom),
                    ..out
                },
                None => end,
            });
        }
        out
    }

    /// The last column that text reaches from the columns of an area.
    fn text_end(&self, composer: &mut Composer, area: &CellRange) -> Result<u32> {
        let grid = self.grid;
        let mut end = area.right;
        let cells = grid.sheet.cells.range((area.top, 0)..(area.bottom + 1, 0));
        let mut cells = cells.peekable();
        while let Some(((row, column), cell)) = cells.next() {
            // Text ends at the next cell with content.
            let next = cells.peek().filter(|((next, _), _)| next == row);
            let blocked = |((_, next), cell): &(&(u32, u32), &foliarch_core::sheet::Cell)| {
                *next == column + 1 && !cell.value.is_empty()
            };
            if *column > area.right
                || !cell.value.is_text()
                || next.is_some_and(blocked)
                || grid.columns.size(*column) == 0
                || grid.rows.size(*row) == 0
            {
                continue;
            }
            let known = self.ends.borrow().get(&(*row, *column)).copied();
            if let Some(last) = known {
                end = end.max(last);
                continue;
            }
            let mut missing = composer.overflow(grid, *row, *column)?;
            let mut last = *column;
            while missing > 0.0 && last + 1 < MAX_COLUMNS && grid.is_empty(*row, last + 1) {
                last += 1;
                missing -= grid.columns.size(last) as f32;
            }
            self.ends.borrow_mut().insert((*row, *column), last);
            end = end.max(last);
        }
        Ok(end)
    }

    /// Whether a page would show nothing.
    fn is_blank(
        &self,
        composer: &mut Composer,
        area: &CellRange,
        left_is_empty: bool,
    ) -> Result<bool> {
        let grid = self.grid;
        let formats = &grid.book.formats;
        let sheet = grid.sheet;
        let mut has_lines = false;
        // Cells without a format of their own, which show that of their row or
        // column, are those that are left.
        let mut in_rows: HashMap<u32, u32> = HashMap::new();
        let mut in_columns: HashMap<u32, u32> = HashMap::new();
        let row_format = |row: &u32| sheet.rows.get(row).and_then(|row| row.format);
        for ((row, column), cell) in sheet.cells.range((area.top, 0)..(area.bottom + 1, 0)) {
            if !(area.left..=area.right).contains(column) {
                continue;
            }
            if cell.value != foliarch_core::sheet::CellValue::Empty || cell.formula.is_some() {
                return Ok(false);
            }
            has_lines |= formats[cell.format].has_lines();
            *in_rows.entry(*row).or_default() += 1;
            if row_format(row).is_none() {
                *in_columns.entry(*column).or_default() += 1;
            }
        }
        let width = area.right - area.left + 1;
        let mut height = area.bottom - area.top + 1;
        for (index, row) in sheet.rows.range(area.top..=area.bottom) {
            if let Some(format) = row.format {
                height -= 1;
                let is_covered = in_rows.get(index) == Some(&width);
                has_lines |= formats[format].has_lines() && !is_covered;
            }
        }
        let is_covered = |column: u32| in_columns.get(&column).copied().unwrap_or(0) == height;
        let mut columns = sheet.columns.iter();
        has_lines |= columns.any(|span| {
            let mut shown = span.first.max(area.left)..=span.last.min(area.right);
            formats[span.format].has_lines() && shown.any(|column| !is_covered(column))
        });
        if has_lines {
            return Ok(false);
        }
        let mut sparklines = sheet.sparklines.iter();
        if sparklines.any(|own| grid.cells(own.row, own.column).intersects(area)) {
            return Ok(false);
        }
        let (left, top) = (grid.columns.offset(area.left), grid.rows.offset(area.top));
        let right = grid.columns.offset(area.right + 1);
        let bottom = grid.rows.offset(area.bottom + 1);
        let shows =
            |own: &Box| own[0] <= right && own[2] >= left && own[1] <= bottom && own[3] >= top;
        if self.boxes.iter().any(shows) {
            return Ok(false);
        }
        if area.left > 0 && !left_is_empty {
            let before = CellRange {
                left: 0,
                right: area.left - 1,
                ..*area
            };
            let mut merges = sheet.merges.iter();
            if merges.any(|merge| merge.right >= area.left && merge.intersects(&before)) {
                return Ok(false);
            }
            return Ok(self.text_end(composer, &before)? < area.left);
        }
        Ok(true)
    }

    /// Finds the scale, and the first and last columns and rows of all pages.
    #[expect(clippy::type_complexity, reason = "a pair for each direction")]
    fn scaled_pages(
        &self,
        composer: &mut Composer,
        area: CellRange,
    ) -> Result<(Frame, [Vec<(u32, u32)>; 2])> {
        let print = &self.grid.sheet.print;
        let mut pages = |zoom| -> Result<_> {
            let frame = frame(composer, print, zoom)?;
            let [columns, mut rows] = self.pages(&frame, area);
            if !matches!(print.scale, PrintScale::Percent(_)) {
                // Pages that are not printed do not make the others smaller.
                let mut shown = Vec::new();
                for (top, bottom) in rows {
                    let part = CellRange {
                        top,
                        bottom,
                        ..area
                    };
                    if !self.is_blank(composer, &part, false)? {
                        shown.push((top, bottom));
                    }
                }
                rows = shown;
            }
            Ok((frame, [columns, rows]))
        };
        let (across, down) = match print.scale {
            PrintScale::Percent(percent) => return pages(i32::from(percent).max(MIN_ZOOM)),
            PrintScale::Fit { across, down } => (usize::from(across), usize::from(down)),
            PrintScale::Pages(_) => (0, 0),
        };
        let fits = |[columns, rows]: &[Vec<(u32, u32)>; 2]| {
            if let PrintScale::Pages(count) = print.scale {
                return columns.len() * rows.len() <= usize::from(count);
            }
            (across == 0 || columns.len() <= across) && (down == 0 || rows.len() <= down)
        };
        let mut zoom = 100;
        let mut found = pages(zoom)?;
        // The largest scale that fits and the smallest that does not.
        let (mut good, mut bad) = (0, 0);
        while zoom > MIN_ZOOM {
            if fits(&found.1) {
                if zoom == 100 {
                    break;
                }
                good = zoom;
                zoom = (bad + zoom) / 2;
                if zoom == good {
                    break;
                }
            } else if zoom - good <= 1 {
                zoom = good.max(MIN_ZOOM);
                found = pages(zoom)?;
                break;
            } else {
                bad = zoom;
                zoom = (good + zoom) / 2;
            }
            found = pages(zoom)?;
        }
        let count = found.1[1].len();
        if across > 0 && down == 0 && count > 1 {
            // A slightly smaller scale can avoid an almost empty last page.
            let smaller = pages((zoom * 98 / 100).max(MIN_ZOOM))?;
            if smaller.1[1].len() < count {
                found = smaller;
            }
        }
        Ok(found)
    }

    fn pages(&self, frame: &Frame, area: CellRange) -> [Vec<(u32, u32)>; 2] {
        let print = &self.grid.sheet.print;
        let [left, top, right, bottom] = frame.body;
        let headings = headings(print, area.bottom);
        let is_fit = |down: bool| match print.scale {
            PrintScale::Fit { across, .. } if !down => across > 0,
            PrintScale::Fit { down, .. } => down > 0,
            PrintScale::Pages(_) => true,
            PrintScale::Percent(_) => false,
        };
        let manual = |breaks: &'_ [u32], down| match is_fit(down) {
            true => Vec::new(),
            false => breaks.to_vec(),
        };
        [
            divide(
                &self.grid.columns,
                (area.left, area.right),
                right - left + 1 - headings[0],
                &manual(&print.column_breaks, false),
                print.repeated_columns,
            ),
            divide(
                &self.grid.rows,
                (area.top, area.bottom),
                bottom - top + 1 - headings[1],
                &manual(&print.row_breaks, true),
                print.repeated_rows,
            ),
        ]
    }
}

/// Divides rows or columns over pages with room for `room` twips.
fn divide(
    axis: &Axis,
    (first, last): (u32, u32),
    room: i32,
    breaks: &[u32],
    repeated: Option<(u32, u32)>,
) -> Vec<(u32, u32)> {
    let mut room = i64::from(room);
    let mut repeated = repeated;
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut start = first;
    // Whether the page has anything that is not hidden.
    let mut is_visible = false;
    let mut size = 0;
    let mut index = first;
    let mut breaks = breaks.iter().copied().filter(|b| *b >= first).peekable();
    while index <= last {
        let (own, run_end) = axis.run(index);
        let own = i64::from(own);
        let is_manual = breaks.next_if(|b| *b <= index).is_some();
        let starts = size + own > room || is_manual;
        if starts {
            if index > start && is_visible {
                out.push((start, index - 1));
                start = index;
                is_visible = false;
            }
            size = 0;
        }
        if (starts || index == first)
            && let Some((from, to)) = repeated.filter(|(from, _)| index > *from)
        {
            // From here on every page starts with them.
            room -= axis.length(from, to);
            repeated = None;
        }
        is_visible |= own > 0;
        // Many equal ones are counted together.
        let mut end = run_end.min(last);
        if let Some(next) = breaks.peek() {
            end = end.min((*next).max(index + 1) - 1);
        }
        let mut count = i64::from(end - index) + 1;
        if own > 0 {
            count = count.min((room - size) / own).max(1);
        }
        size += own * count;
        index += count as u32;
    }
    if is_visible {
        out.push((start, last));
    }
    out
}

/// Positions of header, cells and footer at a scale.
fn frame(composer: &mut Composer, print: &PrintSetup, zoom: i32) -> Result<Frame> {
    let [paper_width, paper_height] = print.paper.map(|v| v.0);
    let [left, top, right, bottom] = print.margins.map(|v| v.0.max(0));
    let at = |v: i32| (i64::from(v) * 100 / i64::from(zoom)) as i32;
    let own = print.header_sides.map_or([left, right], |side| [side.0; 2]);
    let sides = [at(own[0]), at(paper_width - own[1])];
    let mut margin = |is_header: bool, page_margin: i32| -> Result<Option<MarginBox>> {
        let part = |margins: &PageMargins| match is_header {
            true => margins.header.clone(),
            false => margins.footer.clone(),
        };
        let all = [Some(&print.odd), print.even.as_ref(), print.first.as_ref()];
        let texts: Vec<_> = all.into_iter().flatten().map(part).collect();
        if texts.iter().all(|text| text.is_empty()) {
            return Ok(None);
        }
        let own = print.header_margins[usize::from(!is_header)].0;
        let least = page_margin - own;
        let expected = texts.iter().map(|text| text.height.0).max();
        let distance = least - expected.unwrap_or(0);
        if texts.iter().any(|text| text.is_fixed) {
            return Ok(Some(MarginBox {
                height: least,
                distance: distance.clamp(0, least.max(0)),
            }));
        }
        if distance < 0 {
            // The text is cut off so that the cells stay in their place.
            let height = least.max(0);
            return Ok(Some(MarginBox {
                height,
                distance: 0,
            }));
        }
        let mut height = 0;
        for paragraphs in texts.iter().flat_map(|text| &text.parts) {
            height = height.max(composer.stacked_height(paragraphs, sides[1] - sides[0])?);
        }
        Ok(Some(MarginBox {
            height: (height + distance).max(least),
            distance,
        }))
    };
    let header = margin(true, top)?;
    let footer = margin(false, bottom)?;
    let edge = |margin: Option<MarginBox>, own: i32, page: i32| match margin {
        Some(margin) => (own, margin.height),
        None => (page, 0),
    };
    let (top, above) = edge(header, print.header_margins[0].0, top);
    let (bottom, below) = edge(footer, print.header_margins[1].0, bottom);
    Ok(Frame {
        zoom,
        body: [
            at(left),
            at(top) + above,
            at(paper_width - right),
            at(paper_height - bottom) - below,
        ],
        sides,
        header,
        footer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn divided(sizes: &[i32], room: i32, breaks: &[u32], repeated: Option<(u32, u32)>) -> String {
        let sizes = (0..).zip(sizes).map(|(i, size)| (i, i, *size));
        let axis = Axis::new(10, sizes);
        let pages = divide(&axis, (0, 7), room, breaks, repeated);
        let page = |(first, last): &(u32, u32)| format!("{first}-{last}");
        pages.iter().map(page).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn pages_end_where_the_next_one_does_not_fit() {
        assert_eq!(divided(&[], 30, &[], None), "0-2 3-5 6-7");
        assert_eq!(divided(&[], 29, &[], None), "0-1 2-3 4-5 6-7");
        // One that is higher than a page gets its own.
        assert_eq!(divided(&[10, 50, 10], 30, &[], None), "0-0 1-1 2-4 5-7");
    }

    #[test]
    fn manual_breaks_start_pages() {
        assert_eq!(divided(&[], 30, &[1, 5], None), "0-0 1-3 4-4 5-7");
        // Hidden ones alone do not make a page.
        assert_eq!(divided(&[10, 0, 0], 100, &[1, 2, 3], None), "0-0 1-7");
    }

    #[test]
    fn repeated_rows_take_room_from_the_second_page_on() {
        assert_eq!(divided(&[], 40, &[], Some((0, 1))), "0-3 4-5 6-7");
    }
}
