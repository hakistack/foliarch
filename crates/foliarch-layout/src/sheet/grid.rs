//! Sizes, formats and merged areas of the cells of a sheet.
//!
//! The height of rows follows `ScColumn::GetOptimalHeight` and
//! `ScColumn::GetNeededSize` in LibreOffice's `sc/source/core/data/column2.cxx`,
//! and the used area `ScTable::GetPrintArea` in `table1.cxx` (MPL-2.0).

use std::collections::{BTreeMap, HashMap};

use foliarch_core::Result;
use foliarch_core::sheet::{
    Cell, CellFormat, CellRange, CellValue, ColumnWidth, HorizontalAlign, MAX_COLUMNS, MAX_ROWS,
    Sheet, Sparkline, Workbook,
};

use crate::shape::mixes_scripts;

use super::cell::{Composer, MARGIN, padding};
use super::look::{Looks, Shown};

/// Height of rows without any other in twips (`ScGlobal::nStdRowHeight`).
const ROW_HEIGHT: i32 = 256;
/// Tallest row, as heights have 16 bits in LibreOffice.
const MAX_HEIGHT: i32 = 0xFFFF;
/// Twips in a pixel of a screen, in which Calc measures heights of text. It
/// rounds pixels per twip to three places.
pub(super) const PIXEL: f32 = 1.0 / PIXELS as f32;
/// Pixels in a twip.
const PIXELS: f64 = 0.067;
/// Twips in a pixel where stored heights are compared with new ones.
const PIXEL_TWIPS: i32 = 15;
/// Twips of the pixels in which Excel measures widths.
const WIDTH_PIXEL: f64 = 15.0;
/// Rows with the same look below the data that do not count as used any more
/// (`SC_VISATTR_STOP`).
const SAME_ROWS: u32 = 84;
/// The same for columns (`SC_COLUMNS_STOP`).
const SAME_COLUMNS: u32 = 30;
/// Twips of the pixels in which Calc measures the width that a column needs. It
/// makes up for the difference between letters on the screen and on paper
/// (`ScDocShell::CalcOutputFactor`); this is what columns in its default font show.
const FITTED_PIXEL: f32 = 15.44;
/// Margins of a cell and space for rounding in these pixels, and what an import
/// adds in twips (`ScGlobal::nLastColWidthExtra`, 2 mm).
const FITTED_MARGIN: f32 = 4.0;
const FITTED_EXTRA: i32 = 113;
/// Widest column that is as wide as its text.
const MAX_FITTED: i32 = 0x7FFF + FITTED_EXTRA;
/// Merged areas with more rows are not listed by row.
const TALL: u32 = 256;

/// Rows or columns of the same size that follow each other.
#[derive(Clone, Copy, Debug)]
struct Span {
    first: u32,
    last: u32,
    size: i32,
    /// Where the first one starts.
    start: i64,
}

/// The sizes of all rows or columns.
pub(super) struct Axis {
    /// Those that differ from the usual size, in order.
    spans: Vec<Span>,
    usual: i32,
}

impl Axis {
    /// `sizes` are in order and do not overlap: first, last and size.
    pub fn new(usual: i32, sizes: impl IntoIterator<Item = (u32, u32, i32)>) -> Self {
        let mut out = Self {
            spans: Vec::new(),
            usual,
        };
        for (first, last, size) in sizes {
            if let Some(span) = out.spans.last_mut()
                && span.last + 1 == first
                && span.size == size
            {
                span.last = last;
                continue;
            }
            let start = out.offset(first);
            out.spans.push(Span {
                first,
                last,
                size,
                start,
            });
        }
        out
    }

    /// The last span that starts at or before an index.
    fn span(&self, index: u32) -> Option<&Span> {
        let after = self.spans.partition_point(|span| span.first <= index);
        self.spans.get(after.checked_sub(1)?)
    }

    pub fn size(&self, index: u32) -> i32 {
        let span = self.span(index).filter(|span| index <= span.last);
        span.map_or(self.usual, |span| span.size)
    }

    /// Size of one, and the last after it with the same size.
    pub fn run(&self, index: u32) -> (i32, u32) {
        match self.span(index).filter(|span| index <= span.last) {
            Some(span) => (span.size, span.last),
            None => {
                let after = self.spans.partition_point(|span| span.first <= index);
                let next = self.spans.get(after);
                (self.usual, next.map_or(u32::MAX, |span| span.first - 1))
            }
        }
    }

    /// Where a row or column starts.
    pub fn offset(&self, index: u32) -> i64 {
        let Some(span) = self.span(index) else {
            return i64::from(index) * i64::from(self.usual);
        };
        let inside = index.min(span.last + 1) - span.first;
        let behind = index - span.first - inside;
        span.start
            + i64::from(inside) * i64::from(span.size)
            + i64::from(behind) * i64::from(self.usual)
    }

    /// Size of several together.
    pub fn length(&self, first: u32, last: u32) -> i64 {
        self.offset(last + 1) - self.offset(first)
    }

    /// The row or column at a position, among the first `count`.
    pub fn at(&self, position: i64, count: u32) -> u32 {
        let (mut low, mut high) = (0, count - 1);
        while low < high {
            let middle = (low + high).div_ceil(2);
            match self.offset(middle) <= position {
                true => low = middle,
                false => high = middle - 1,
            }
        }
        low
    }
}

/// Finds the merged area that a cell belongs to.
struct Merges<'b> {
    list: &'b [CellRange],
    by_row: HashMap<u32, Vec<usize>>,
    tall: Vec<usize>,
}

impl<'b> Merges<'b> {
    fn new(list: &'b [CellRange]) -> Self {
        let mut out = Self {
            list,
            by_row: HashMap::new(),
            tall: Vec::new(),
        };
        for (i, area) in list.iter().enumerate() {
            if area.bottom - area.top >= TALL {
                out.tall.push(i);
                continue;
            }
            for row in area.top..=area.bottom {
                out.by_row.entry(row).or_default().push(i);
            }
        }
        out
    }

    fn at(&self, row: u32, column: u32) -> Option<&'b CellRange> {
        let in_row = self.by_row.get(&row).into_iter().flatten();
        let mut all = in_row.chain(&self.tall).map(|i| &self.list[*i]);
        all.find(|area| area.contains(row, column))
    }
}

/// A sheet with the final sizes of its rows and columns.
pub(super) struct Grid<'b> {
    pub book: &'b Workbook,
    pub sheet: &'b Sheet,
    pub columns: Axis,
    /// Columns with the sizes that hidden ones would have.
    unhidden: Axis,
    pub rows: Axis,
    merges: Merges<'b>,
    pub looks: Looks<'b>,
    /// By the first row of their cells, and how many rows the cells of one have at most.
    sparklines: (BTreeMap<u32, Vec<&'b Sparkline>>, u32),
}

impl<'b> Grid<'b> {
    pub fn new(composer: &mut Composer, book: &'b Workbook, sheet: &'b Sheet) -> Result<Self> {
        let digit = composer.digit_width(&book.default_font)?;
        let width = |width: ColumnWidth| match width {
            ColumnWidth::Digits(count) => (count * digit).round() as i32,
            ColumnWidth::Content(count) => {
                let pixels = count * (digit / WIDTH_PIXEL).round() + 5.0;
                ((pixels / 8.0).ceil() * 8.0 * WIDTH_PIXEL) as i32
            }
            ColumnWidth::Length(length) => length.0,
            ColumnWidth::Fitted => 0,
        };
        let usual = width(sheet.default_width);
        let fitted = fitted_widths(composer, book, sheet)?;
        let columns = |hides: bool| {
            let sizes = sheet.columns.iter().map(|span| {
                let size = match (hides && span.hidden, span.width) {
                    (true, _) => 0,
                    (false, Some(ColumnWidth::Fitted)) => {
                        fitted.get(&span.first).copied().unwrap_or(usual)
                    }
                    (false, own) => own.map_or(usual, width),
                };
                (span.first, span.last, size)
            });
            Axis::new(usual, sizes)
        };
        let mut out = Self {
            book,
            sheet,
            columns: columns(true),
            unhidden: columns(false),
            rows: Axis::new(0, []),
            merges: Merges::new(&sheet.merges),
            looks: Looks::new(book, sheet),
            sparklines: Default::default(),
        };
        out.rows = out.row_sizes(composer)?;
        for own in &sheet.sparklines {
            let cells = out.cells(own.row, own.column);
            out.sparklines.0.entry(cells.top).or_default().push(own);
            out.sparklines.1 = out.sparklines.1.max(cells.bottom - cells.top);
        }
        Ok(out)
    }

    /// The sparklines that can be in these rows.
    pub fn sparklines(&self, (first, last): (u32, u32)) -> impl Iterator<Item = &'b Sparkline> {
        let (all, tallest) = &self.sparklines;
        let shown = all.range(first.saturating_sub(*tallest)..=last);
        shown.flat_map(|(_, own)| own.iter().copied())
    }

    pub fn cell(&self, row: u32, column: u32) -> Option<&'b Cell> {
        self.sheet.cells.get(&(row, column))
    }

    /// Whether a cell shows nothing of its own.
    pub fn is_empty(&self, row: u32, column: u32) -> bool {
        let cell = self.cell(row, column);
        cell.is_none_or(|cell| cell.value.is_empty())
    }

    pub fn merge(&self, row: u32, column: u32) -> Option<&'b CellRange> {
        self.merges.at(row, column)
    }

    /// A cell with those that are merged with it.
    pub fn cells(&self, row: u32, column: u32) -> CellRange {
        self.merge(row, column).copied().unwrap_or(CellRange {
            left: column,
            top: row,
            right: column,
            bottom: row,
        })
    }

    /// The format of cells in a column that do not exist.
    fn column_format(&self, column: u32) -> usize {
        let columns = &self.sheet.columns;
        let after = columns.partition_point(|span| span.first <= column);
        let span = after.checked_sub(1).map(|i| &columns[i]);
        span.filter(|span| column <= span.last)
            .map_or(0, |span| span.format)
    }

    pub fn format_index(&self, row: u32, column: u32) -> usize {
        if let Some(cell) = self.cell(row, column) {
            return cell.format;
        }
        let row = self.sheet.rows.get(&row).and_then(|row| row.format);
        row.unwrap_or_else(|| self.column_format(column))
    }

    /// How a cell looks with its table and its conditions.
    pub fn format(&self, row: u32, column: u32) -> Shown<'b> {
        let format = &self.book.formats[self.format_index(row, column)];
        self.looks.show(row, column, format)
    }

    /// Whether a row keeps its height whatever it contains.
    pub fn is_fixed(&self, row: u32) -> bool {
        let row = self.sheet.rows.get(&row);
        row.unwrap_or(&self.sheet.default_row).is_fixed
    }

    /// Heights of rows, which the content decides unless the document fixes
    /// them.
    fn row_sizes(&self, composer: &mut Composer) -> Result<Axis> {
        let sheet = self.sheet;
        let given = sheet.default_row.height.map_or(0, |height| height.0);
        let least = if given > 0 { given } else { ROW_HEIGHT };
        let plain = |format: &CellFormat| {
            let size = format.font.size.unwrap_or_default().0;
            // The margins, and what Calc takes away again.
            let [_, above, _, below] = padding(format);
            let height = (size as f32 * 1.18) as i32 + (above + below) as i32 - 23;
            height.max(least)
        };
        let plain: Vec<_> = self.book.formats.iter().map(plain).collect();
        // Text that stands on its side has no usual height.
        let usual = |format: usize| {
            let own = &self.book.formats[format];
            match own.stacked || own.rotation.abs() == 90 {
                true => least,
                false => plain[format],
            }
        };

        // What columns ask for in rows without cells there.
        let mut spans: Vec<(u32, u32, i32)> = Vec::new();
        for span in &sheet.columns {
            let height = usual(span.format);
            match spans.last_mut() {
                Some((_, last, same)) if *last + 1 == span.first && *same == height => {
                    *last = span.last;
                }
                _ if height > least => spans.push((span.first, span.last, height)),
                _ => {}
            }
        }
        spans.sort_by_key(|(.., height)| std::cmp::Reverse(*height));
        let empty = spans.first().map_or(least, |(.., height)| *height);

        let mut needed: BTreeMap<u32, i32> = BTreeMap::new();
        let mut cells = sheet.cells.iter().peekable();
        for (index, row) in &sheet.rows {
            if row.hidden || row.is_fixed {
                continue;
            }
            composer.flow.check_time()?;
            let mut height = least;
            let mut counts = vec![0; spans.len()];
            let conditions = sheet.conditions.iter().filter(|_| sheet.keeps_heights);
            let ranges = conditions.flat_map(|own| own.ranges.iter());
            let ranges = ranges.filter(|range| (range.top..=range.bottom).contains(index));
            let conditional: Vec<_> = ranges.map(|range| range.left..=range.right).collect();
            while let Some(((own, column), cell)) = cells.next_if(|((row, _), _)| row <= index) {
                if own != index {
                    continue;
                }
                for ((first, last, _), count) in spans.iter().zip(&mut counts) {
                    *count += u32::from((*first..=*last).contains(column));
                }
                let merge = self.merge(*index, *column);
                if merge.is_some_and(|m| m.bottom > m.top || m.left != *column || m.top != *index) {
                    continue;
                }
                height = height.max(usual(cell.format));
                height = height.max(self.needed_height(
                    composer,
                    [*index, *column],
                    cell,
                    conditional.iter().any(|range| range.contains(column)),
                )?);
            }
            match row.format {
                Some(format) => height = height.max(usual(format)),
                None => {
                    let mut spans = spans.iter().zip(&counts);
                    // The rest of a column format is behind the cells.
                    let open = spans.find(|((first, last, _), count)| last - first + 1 > **count);
                    height = height.max(open.map_or(0, |((.., own), _)| *own));
                }
            }
            needed.insert(*index, height.min(MAX_HEIGHT));
        }

        if sheet.keeps_heights {
            self.keep_heights(&mut needed);
        }

        let last = self.used_area().map_or(0, |area| area.bottom);
        let usual = match sheet.default_row {
            row if row.hidden => 0,
            _ => least,
        };
        let between = match sheet.default_row {
            row if row.hidden || row.is_fixed => usual,
            _ => empty,
        };
        let mut sizes = Vec::new();
        let mut next = 0;
        for (index, row) in &sheet.rows {
            if next < *index && next <= last {
                sizes.push((next, (index - 1).min(last), between));
            }
            next = index + 1;
            let size = match needed.get(index) {
                _ if row.hidden => 0,
                Some(height) if *index <= last => *height,
                _ => row.height.map_or(least, |height| height.0),
            };
            sizes.push((*index, *index, size));
        }
        if next <= last {
            sizes.push((next, last, between));
        }
        Ok(Axis::new(usual, sizes))
    }

    /// Restores the heights in the document where the new ones hardly differ.
    /// Rows that follow each other with the same new height change together
    /// (`ScTable::SetRowHeightRange` in `table2.cxx`).
    fn keep_heights(&self, needed: &mut BTreeMap<u32, i32>) {
        let pixels = |height: i32| height / PIXEL_TWIPS;
        let stored = |row: u32| self.sheet.rows.get(&row)?.height.map(|height| height.0);
        let mut runs: Vec<(u32, u32, i32)> = Vec::new();
        for (row, height) in &*needed {
            match runs.last_mut() {
                Some((_, last, own)) if *last + 1 == *row && own == height => *last = *row,
                _ => runs.push((*row, *row, *height)),
            }
        }
        for (first, last, height) in runs {
            let changes = |row: u32| stored(row).is_none_or(|old| pixels(old) != pixels(height));
            if !(first..=last).any(changes) {
                for (row, height) in needed.range_mut(first..=last) {
                    *height = stored(*row).unwrap_or(*height);
                }
            }
        }
    }

    /// Height of a cell whose text does not simply stand in one line, or 0.
    fn needed_height(
        &self,
        composer: &mut Composer,
        [row, column]: [u32; 2],
        cell: &Cell,
        is_conditional: bool,
    ) -> Result<i32> {
        let format = &self.book.formats[cell.format];
        let wraps = format.wraps() && cell.value.is_text();
        let is_rich = matches!(cell.value, CellValue::Rich(_));
        let turned =
            format.horizontal != HorizontalAlign::Fill && (format.rotation != 0 || format.stacked);
        let has_lines = format.keeps_lines
            && matches!(&cell.value, CellValue::Text(text) if text.contains('\n'));
        // `ScColumn::HasEditCells`
        let is_mixed = matches!(&cell.value, CellValue::Text(text) if mixes_scripts(text));
        let is_simple = !(wraps || is_rich || has_lines || turned || is_mixed);
        if cell.value.is_empty() || is_simple && !is_conditional {
            return Ok(0);
        }
        let last = self.merge(row, column).map_or(column, |area| area.right);
        let width = self.unhidden.length(column, last) as i32;
        let height = composer.needed_height(self.book, cell, format, width, wraps)?;
        if height <= 0.0 {
            return Ok(0);
        }
        // Margins are whole pixels, and so is text as a whole.
        let [_, above, _, below] = padding(format);
        let margins = (above / PIXEL).floor() + (below / PIXEL).floor();
        Ok((((height / PIXEL).round() + margins) * PIXEL) as i32)
    }

    /// The area from the first cell to the last one that shows something.
    /// Objects do not count.
    pub fn used_area(&self) -> Option<CellRange> {
        self.used_part(&CellRange {
            left: 0,
            top: 0,
            right: MAX_COLUMNS - 1,
            bottom: MAX_ROWS - 1,
        })
    }

    /// The end of what an area shows; its start stays as it is.
    pub fn used_part(&self, area: &CellRange) -> Option<CellRange> {
        let sheet = self.sheet;
        // Formats that look the same get the same number, and invisible ones 0.
        let mut looks = HashMap::new();
        let look = |format: &'b CellFormat| {
            if !format.is_visible() {
                return 0;
            }
            let next = looks.len() + 1;
            let own = (format.fill, format.borders, format.diagonals);
            *looks.entry(own).or_insert(next)
        };
        let looks: Vec<usize> = self.book.formats.iter().map(look).collect();

        let mut columns: BTreeMap<u32, Look> = BTreeMap::new();
        for ((row, column), cell) in sheet
            .cells
            .range((area.top, 0)..=(area.bottom, MAX_COLUMNS))
        {
            if !(area.left..=area.right).contains(column) || self.columns.size(*column) == 0 {
                continue;
            }
            let entry = columns.entry(*column).or_default();
            entry.cells.push((*row, looks[cell.format]));
            if cell.value != CellValue::Empty || cell.formula.is_some() {
                entry.data = Some(*row);
            }
        }
        for own in &sheet.sparklines {
            if area.contains(own.row, own.column) && self.columns.size(own.column) > 0 {
                let entry = columns.entry(own.column).or_default();
                entry.data = entry.data.max(Some(own.row));
            }
        }
        let rows = sheet.rows.range(area.top..=area.bottom);
        let rows: Vec<_> = rows
            .filter_map(|(index, row)| Some((*index, looks[row.format?])))
            .collect();

        // Columns without cells in between only have the look of rows and of
        // their column format.
        let mut groups: Vec<(u32, u32, Look)> = Vec::new();
        let gap = |first: u32, last: u32, groups: &mut Vec<(u32, u32, Look)>| {
            let mut next = first;
            while next <= last {
                let after = sheet.columns.partition_point(|span| span.first <= next);
                let inside = after.checked_sub(1).map(|i| &sheet.columns[i]);
                let inside = inside.filter(|span| next <= span.last);
                let end = match inside {
                    Some(span) => span.last,
                    None => sheet.columns.get(after).map_or(last, |span| span.first - 1),
                };
                let base = looks[inside.map_or(0, |span| span.format)];
                let end = end.min(last);
                if self.columns.size(next) > 0 || inside.is_none() {
                    let look = Look::default().complete(base, &rows);
                    groups.push((next, end, look));
                }
                next = end + 1;
            }
        };
        let mut next = area.left;
        for (column, look) in columns {
            if column > next {
                gap(next, column - 1, &mut groups);
            }
            next = column + 1;
            let look = look.complete(looks[self.column_format(column)], &rows);
            groups.push((column, column, look));
        }
        if next <= area.right {
            gap(next, area.right, &mut groups);
        }

        let with_data = groups.iter().filter(|(.., look)| look.data.is_some());
        let last_data = with_data.clone().map(|(_, last, _)| *last).max();
        let mut bottom = with_data.filter_map(|(.., look)| look.data).max();
        let mut right = last_data;
        for (_, last, look) in &groups {
            if let Some(row) = look.last_visible(area) {
                bottom = bottom.max(Some(row));
                right = right.max(Some(*last));
            }
        }
        let (mut right, bottom) = (right?, bottom?);
        // Formats up to the end of the sheet and many equal columns behind the
        // data do not count.
        let first = last_data.map_or(area.left, |column| column + 1);
        let behind: Vec<_> = groups
            .iter()
            .filter(|(_, last, _)| *last >= first)
            .collect();
        let mut i = 0;
        while i < behind.len() {
            let start = behind[i].0.max(first);
            let mut end = i;
            while end + 1 < behind.len() && behind[end + 1].2.looks == behind[i].2.looks {
                end += 1;
            }
            let count = behind[end].1 + 1 - start;
            if behind[end].1 == MAX_COLUMNS - 1 || count >= SAME_COLUMNS {
                if right >= start {
                    let before = behind[..i].iter().rev();
                    let mut visible = before.filter(|(.., look)| look.last_visible(area).is_some());
                    right = visible.next().map(|group| group.1).or(last_data)?;
                }
                break;
            }
            i = end + 1;
        }
        Some(CellRange {
            right,
            bottom,
            ..*area
        })
    }
}

/// Widths of the columns that are as wide as their text.
///
/// `ScColumn::GetOptimalColWidth` measures the text with the most characters.
/// Here, columns get wider if another text would not fit.
fn fitted_widths(
    composer: &mut Composer,
    book: &Workbook,
    sheet: &Sheet,
) -> Result<HashMap<u32, i32>> {
    let spans = sheet.columns.iter();
    let fitted = spans.filter(|span| span.width == Some(ColumnWidth::Fitted));
    let mut longest: HashMap<u32, (usize, Option<&Cell>)> =
        fitted.map(|span| (span.first, (0, None))).collect();
    if longest.is_empty() {
        return Ok(HashMap::new());
    }
    for ((_, column), cell) in &sheet.cells {
        if let Some(own) = longest.get_mut(column) {
            let length = Composer::length(book, cell);
            if length > own.0 {
                *own = (length, Some(cell));
            }
        }
    }
    let mut widths = HashMap::new();
    for (column, (_, cell)) in longest {
        if let Some(cell) = cell {
            let pixels = composer.screen_width(book, cell)? + FITTED_MARGIN;
            let width = pixels * FITTED_PIXEL;
            widths.insert(column, width as i32 + FITTED_EXTRA);
        }
    }
    for ((_, column), cell) in &sheet.cells {
        if let Some(width) = widths.get_mut(column) {
            let room = (*width - 2 * MARGIN) as f32;
            if composer.may_exceed(book, cell, room) {
                let needed = composer.text_width(book, cell)?.ceil() as i32 + 2 * MARGIN;
                *width = (*width).max(needed);
            }
            *width = (*width).min(MAX_FITTED);
        }
    }
    Ok(widths)
}

/// How the cells of one or more equal columns look.
#[derive(Default)]
struct Look {
    /// Looks of cells that exist, by row.
    cells: Vec<(u32, usize)>,
    /// Row of the last cell with content.
    data: Option<u32>,
    /// Rows from which on the look differs from the one above.
    looks: Vec<(u32, usize)>,
}

impl Look {
    /// Finds the changes for a column with a format of its own, where rows can
    /// have others.
    fn complete(mut self, base: usize, rows: &[(u32, usize)]) -> Self {
        let mut rows = rows.iter().copied().peekable();
        let mut looks: Vec<(u32, usize)> = vec![(0, base)];
        let mut end = 0;
        let mut change = |row: u32, look: usize| match looks.last_mut() {
            Some(last) if last.1 == look => {}
            Some(last) if last.0 == row => last.1 = look,
            _ => looks.push((row, look)),
        };
        let mut add = |row: u32, look: usize| {
            if row > end {
                change(end, base);
            }
            change(row, look);
            end = row + 1;
        };
        for (row, look) in std::mem::take(&mut self.cells) {
            while let Some((other, own)) = rows.next_if(|(other, _)| *other <= row) {
                if other < row {
                    add(other, own);
                }
            }
            add(row, look);
        }
        for (row, look) in rows {
            add(row, look);
        }
        change(end, base);
        self.looks = looks;
        self
    }

    /// The last row below the data whose look counts.
    fn last_visible(&self, area: &CellRange) -> Option<u32> {
        let start = self.data.map_or(area.top, |row| row + 1);
        let mut out = None;
        for (i, (row, look)) in self.looks.iter().enumerate() {
            let end = match self.looks.get(i + 1) {
                Some((next, _)) => next - 1,
                // The rest of the sheet never counts.
                None if self.looks.len() == 1 || area.bottom == MAX_ROWS - 1 => break,
                None => area.bottom,
            };
            if end < start {
                continue;
            }
            if end + 1 - (*row).max(start) >= SAME_ROWS {
                break;
            }
            if *look > 0 {
                out = Some(end);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_follow_the_sizes() {
        let axis = Axis::new(10, [(2, 3, 0), (4, 4, 25), (7, 7, 10)]);
        assert_eq!(axis.offset(2), 20);
        assert_eq!(axis.offset(4), 20);
        assert_eq!(axis.offset(5), 45);
        assert_eq!(axis.offset(9), 85);
        assert_eq!(axis.length(1, 4), 35);
        assert_eq!((axis.size(3), axis.size(5)), (0, 10));
        assert_eq!((axis.run(0), axis.run(2)), ((10, 1), (0, 3)));
        assert_eq!((axis.at(44, 100), axis.at(45, 100)), (4, 5));
        // Of those without a size, the last counts.
        assert_eq!(axis.at(20, 100), 4);
        assert_eq!(axis.at(1_000_000, 100), 99);
    }
}
