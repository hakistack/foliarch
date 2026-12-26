//! The content of a sheet.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_art::bytes::{u8_at, u16_at, u32_at};
use foliarch_calc::Missing;
use foliarch_core::excel::HeaderFacts;
use foliarch_core::sheet::{
    Cell, CellRange, CellValue, ColumnSpan, ColumnWidth, Row, Sheet, Surroundings,
};
use foliarch_core::word::RunProps;
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result, Twips};

use crate::condition::{self, areas};
use crate::formula::{Form, Links, Tokens, error_name};
use crate::link::link;
use crate::object::Object;
use crate::page::{Page, float_at};
use crate::record::{Record, Records};
use crate::style::{Styles, theme};

/// Records with this number start and end a part of the stream.
pub(crate) const START: u16 = 0x809;
pub(crate) const END: u16 = 0x0A;

/// Starts the settings of a view that somebody named, which repeat records about
/// pages and filters.
const VIEW: u16 = 0x1AA;
const VIEW_END: u16 = 0x1AB;

/// Columns of a sheet.
const COLUMNS: usize = 256;
/// Memory that a cell takes.
const CELL: u64 = 64;
/// Conditions and links of a sheet that are read. Nobody has more.
const MAX_ITEMS: usize = 65_536;

/// What sheets refer to.
pub(crate) struct Book<'a> {
    pub styles: Styles,
    /// Number of formats.
    pub format_count: usize,
    pub strings: Vec<CellValue>,
    pub links: Links,
    pub default_font: RunProps,
    pub around: &'a Surroundings<'a>,
    pub limits: &'a Limits,
}

/// Content of a sheet that can need the cells of others.
#[derive(Default)]
pub(crate) struct Rest<'a> {
    pub drawing: Vec<u8>,
    /// Objects, and the length of the drawing before their records.
    pub objects: Vec<(usize, Object<'a>)>,
    /// Records with the texts of objects in the same way.
    pub texts: Vec<(usize, Record<'a>)>,
    /// Whether a filter hides rows.
    pub is_filtered: bool,
    /// Whether this is a window with controls, which is not printed.
    pub is_dialog: bool,
    /// Whether a formula has a result other than 0.
    pub has_results: bool,
    /// All formulas if none has.
    pub missing: Vec<Missing>,
    /// Where the records of a chart start that is the whole sheet.
    pub chart: Option<usize>,
    /// Bytes of the sheet in the stream.
    pub len: usize,
}

/// Reads a sheet that starts at a position in the stream. `room` is the memory
/// that cells can still take.
pub(crate) fn read<'a>(
    stream: &'a [u8],
    start: usize,
    sheet: &mut Sheet,
    book: &Book,
    room: &mut u64,
    diagnostics: &mut Diagnostics,
) -> Result<Rest<'a>> {
    sheet.default_width = ColumnWidth::Content(8.0);
    let mut reader = Reader {
        sheet,
        book,
        room,
        diagnostics,
        page: Page::default(),
        columns: vec![None; COLUMNS],
        waiting: None,
        last: None,
        shared: HashMap::new(),
        sharing: Vec::new(),
        arrays: HashMap::new(),
        has_results: false,
        ranges: None,
    };
    let mut rest = Rest::default();
    let mut records = Records::new(stream, start);
    let is_start = records.next().is_some_and(|record| record.id == START);
    if !is_start {
        return Err(Error::invalid(
            "Workbook",
            "a sheet does not start where it should",
        ));
    }
    loop {
        let at = records.position();
        let Some(record) = records.next() else { break };
        match record.id {
            END => break,
            START => {
                // A chart, which belongs to the object before it.
                if let Some((_, object)) = rest.objects.last_mut() {
                    object.chart = Some(at);
                }
                skip(&mut records);
            }
            0xEC => rest.drawing.extend(record.joined()),
            0x5D if u16_at(record.data, 0) != Some(0x15) => reader.unsupported(
                "xls.object",
                "an object in the format of Excel 95 was dropped",
            ),
            0x5D => {
                let object = Object {
                    data: record.data,
                    chart: None,
                };
                rest.objects.push((rest.drawing.len(), object));
                // What follows an object goes on with the drawing.
                rest.drawing.extend(record.more.concat());
            }
            0x1B6 => {
                let at = rest.drawing.len();
                rest.drawing.extend(record.shape_text().1.concat());
                rest.texts.push((at, record));
            }
            0x81 => {
                let flags = u16_at(record.data, 0).unwrap_or(0);
                rest.is_dialog = flags & 0x10 != 0;
                reader.page.fits = flags & 0x100 != 0;
            }
            0x9E => rest.is_filtered = true,
            VIEW => skip_view(&mut records),
            _ => reader.record(&record)?,
        }
    }
    rest.len = records.position() - start;
    rest.has_results = reader.has_results;
    rest.missing = reader.finish();
    Ok(rest)
}

/// Reads how a sheet that is a chart is printed.
pub(crate) fn read_chart<'a>(
    stream: &'a [u8],
    start: usize,
    sheet: &mut Sheet,
    book: &Book,
    diagnostics: &mut Diagnostics,
) -> Result<Rest<'a>> {
    let mut records = Records::new(stream, start);
    let is_start = records.next().is_some_and(|record| record.id == START);
    if !is_start {
        return Err(Error::invalid(
            "Workbook",
            "a sheet does not start where it should",
        ));
    }
    let mut page = Page::of_chart();
    while let Some(record) = records.next() {
        match record.id {
            END => break,
            START => skip(&mut records),
            VIEW => skip_view(&mut records),
            _ => page.read(&record, true, diagnostics),
        }
    }
    let facts = HeaderFacts {
        sheet: &sheet.name,
        font: &book.default_font,
        around: book.around,
        theme: &theme,
    };
    sheet.print = page.finish(&facts, diagnostics);
    Ok(Rest {
        chart: Some(start),
        len: records.position() - start,
        ..Default::default()
    })
}

/// Goes to the end of a part that has just started.
pub(crate) fn skip(records: &mut Records) {
    let mut depth = 1;
    for record in records {
        match record.id {
            START => depth += 1,
            END => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            break;
        }
    }
}

fn skip_view(records: &mut Records) {
    _ = records.find(|record| record.id == VIEW_END);
}

struct Reader<'r, 'b> {
    sheet: &'r mut Sheet,
    book: &'r Book<'b>,
    room: &'r mut u64,
    diagnostics: &'r mut Diagnostics,
    page: Page,
    /// Width, whether they are hidden, and format of the columns.
    columns: Vec<Option<(u16, bool, usize)>>,
    /// The cell whose text is in one of the next records.
    waiting: Option<(u32, u32)>,
    /// The last cell with a formula.
    last: Option<(u32, u32)>,
    /// Formulas that cells share, by the first of them.
    shared: HashMap<(u32, u32), Arc<str>>,
    /// Cells that share a formula, and the first of those.
    sharing: Vec<[(u32, u32); 2]>,
    /// Areas of formulas whose results fill several cells, by the first one.
    arrays: HashMap<(u32, u32), CellRange>,
    /// Whether a formula has a result other than 0.
    has_results: bool,
    /// Areas of the next conditions.
    ranges: Option<Arc<[CellRange]>>,
}

/// A number with 30 bits, either a whole one or the start of one with 64 bits,
/// that can be a hundred times too large.
fn short_number(value: u32) -> CellValue {
    let number = match value & 2 != 0 {
        true => f64::from(value.cast_signed() >> 2),
        false => f64::from_bits(u64::from(value & !3) << 32),
    };
    number_value(if value & 1 != 0 {
        number / 100.0
    } else {
        number
    })
}

fn number_value(number: f64) -> CellValue {
    match number.is_finite() {
        true => CellValue::Number(number),
        false => CellValue::Empty,
    }
}

fn error_value(code: u8) -> CellValue {
    CellValue::Error(error_name(code).unwrap_or("#N/A").to_owned())
}

/// An area whose columns are numbers with 8 bits.
fn small_area(data: &[u8]) -> Option<CellRange> {
    let area = CellRange {
        top: u16_at(data, 0)?.into(),
        bottom: u16_at(data, 2)?.into(),
        left: u8_at(data, 4)?.into(),
        right: u8_at(data, 5)?.into(),
    };
    (area.top <= area.bottom && area.left <= area.right).then_some(area)
}

/// The first two numbers of a record, which often are a row and a column.
fn place(data: &[u8]) -> Option<(u32, u32)> {
    let column = u16_at(data, 2)?;
    let place = (u32::from(u16_at(data, 0)?), u32::from(column));
    (usize::from(column) < COLUMNS).then_some(place)
}

impl Reader<'_, '_> {
    fn format(&self, number: u16) -> usize {
        match usize::from(number) < self.book.format_count {
            true => number.into(),
            false => 0,
        }
    }

    fn put(&mut self, place: (u32, u32), format: u16, value: CellValue) -> Result<()> {
        *self.room = self.room.checked_sub(CELL).ok_or(Error::LimitExceeded {
            limit: "max_expanded_bytes",
            max: self.book.limits.max_expanded_bytes,
        })?;
        let cell = Cell {
            value,
            formula: None,
            format: self.format(format),
        };
        self.sheet.cells.insert(place, cell);
        Ok(())
    }

    /// Reads a record. One that is damaged is left out.
    fn record(&mut self, record: &Record) -> Result<()> {
        let data = record.data;
        match record.id {
            0x201 | 0x203..=0x205 | 0xD6 | 0xFD | 0x27E => {
                let (Some(place), Some(format)) = (place(data), u16_at(data, 4)) else {
                    return Ok(());
                };
                self.put(place, format, self.value(record).unwrap_or_default())?;
            }
            0xBD => self.several(data, 6, |bytes| u32_at(bytes, 2).map(short_number))?,
            0xBE => self.several(data, 2, |_| Some(CellValue::Empty))?,
            0x06 => self.formula(record)?,
            0x207 => {
                let cell = self.waiting.take();
                let cell = cell.and_then(|place| self.sheet.cells.get_mut(&place));
                if let (Some(cell), Some(text)) = (cell, record.reader().text()) {
                    let text = text.replace("\r\n", "\n").replace('\r', "");
                    cell.value = CellValue::Text(text.into());
                }
            }
            0x4BC => self.share(record, 8),
            0x221 => {
                if let (Some(first), Some(area)) = (self.last, small_area(data)) {
                    self.arrays.insert(first, area);
                }
                self.share(record, 12);
            }
            0x55 => {
                if let Some(width) = u16_at(data, 0)
                    && !matches!(self.sheet.default_width, ColumnWidth::Digits(_))
                {
                    self.sheet.default_width = ColumnWidth::Content(width.min(255).into());
                }
            }
            0x99 => {
                if let Some(width) = u16_at(data, 0) {
                    self.sheet.default_width = ColumnWidth::Digits(f64::from(width) / 256.0);
                }
            }
            0x7D => _ = self.columns(data),
            0x208 => _ = self.row(data),
            0x225 => {
                if let (Some(flags), Some(height)) = (u16_at(data, 0), u16_at(data, 2)) {
                    let height = i32::from(height & 0x7FFF);
                    self.sheet.default_row = Row {
                        height: (height > 0).then_some(Twips(height)),
                        is_fixed: flags & 1 != 0,
                        hidden: flags & 2 != 0,
                        format: None,
                    };
                }
            }
            0xE5 => {
                let count = usize::from(u16_at(data, 0).unwrap_or(0));
                let areas = areas(data.get(2..).unwrap_or_default());
                self.sheet.merges.extend(areas.take(count));
            }
            0x23E => {
                let flags = u16_at(data, 0).unwrap_or(0);
                self.sheet.rtl = flags & 0x40 != 0;
                if flags & 1 != 0 {
                    self.diagnostics.report(
                        DiagnosticKind::Approximated,
                        "xls.show-formulas",
                        "a sheet that shows formulas is printed with their results",
                    );
                }
            }
            0x1B0 => self.ranges = condition::ranges(&record.joined()),
            0x1B1 => {
                let Some(ranges) = &self.ranges else {
                    return Ok(());
                };
                let (styles, links) = (&self.book.styles, &self.book.links);
                match condition::condition(record, ranges, styles, links) {
                    Some(condition) if self.sheet.conditions.len() < MAX_ITEMS => {
                        self.sheet.conditions.push(condition);
                    }
                    _ => self.unsupported(
                        "xls.conditional-format",
                        "a conditional format was left out",
                    ),
                }
            }
            0x1B8 if self.sheet.links.len() < MAX_ITEMS => {
                self.sheet.links.extend(link(&record.joined()));
            }
            _ => self.page.read(record, false, self.diagnostics),
        }
        Ok(())
    }

    fn unsupported(&mut self, code: &'static str, message: &str) {
        self.diagnostics
            .report(DiagnosticKind::Unsupported, code, message);
    }

    /// The content of a single cell.
    fn value(&self, record: &Record) -> Option<CellValue> {
        let data = record.data;
        Some(match record.id {
            0x203 => number_value(float_at(data, 6)?),
            0x27E => short_number(u32_at(data, 6)?),
            0x205 => match u8_at(data, 7)? {
                0 => CellValue::Bool(u8_at(data, 6)? != 0),
                _ => error_value(u8_at(data, 6)?),
            },
            0xFD => {
                let index = usize::try_from(u32_at(data, 6)?).ok()?;
                self.book.strings.get(index)?.clone()
            }
            0x204 | 0xD6 => {
                let mut reader = record.reader();
                reader.skip(6);
                let mut text = reader.rich_text()?;
                if record.id == 0xD6 {
                    for _ in 0..reader.u16()? {
                        text.runs.push([reader.u16()?, reader.u16()?]);
                    }
                }
                self.book.styles.text(&text)
            }
            _ => CellValue::Empty,
        })
    }

    /// Reads cells beside each other: their row, the first column, format and
    /// content of each, and the last column.
    fn several(
        &mut self,
        data: &[u8],
        size: usize,
        value: impl Fn(&[u8]) -> Option<CellValue>,
    ) -> Result<()> {
        let Some((row, first)) = place(data) else {
            return Ok(());
        };
        let end = data.len().saturating_sub(2).max(4);
        for (bytes, column) in data[4..end].chunks_exact(size).zip(first..COLUMNS as u32) {
            let format = u16_at(bytes, 0).unwrap_or(0);
            self.put((row, column), format, value(bytes).unwrap_or_default())?;
        }
        Ok(())
    }

    fn formula(&mut self, record: &Record) -> Result<()> {
        let data = record.data;
        let (Some(place), Some(format)) = (place(data), u16_at(data, 4)) else {
            return Ok(());
        };
        self.waiting = None;
        self.has_results |= data.get(6..14).is_some_and(|result| *result != [0; 8]);
        let value = match (u16_at(data, 12), u8_at(data, 6), u8_at(data, 8)) {
            (Some(0xFFFF), Some(kind), Some(value)) => match kind {
                0 => {
                    self.waiting = Some(place);
                    CellValue::Text("".into())
                }
                1 => CellValue::Bool(value != 0),
                2 => error_value(value),
                _ => CellValue::Text("".into()),
            },
            _ => float_at(data, 6).map_or(CellValue::Empty, number_value),
        };
        self.put(place, format, value)?;
        self.last = Some(place);
        let joined = record.joined();
        let Some(tokens) = Tokens::read(joined.get(20..).unwrap_or_default()) else {
            return Ok(());
        };
        if let Some(first) = tokens.shared() {
            self.sharing.push([place, first]);
        } else if let Some(text) = self.book.links.text(tokens, place, Form::Cell)
            && let Some(cell) = self.sheet.cells.get_mut(&place)
        {
            cell.formula = Some(text.into());
        }
        Ok(())
    }

    /// Reads a formula that belongs to several cells. It follows the first one.
    fn share(&mut self, record: &Record, start: usize) {
        let joined = record.joined();
        let tokens = joined.get(start..).and_then(Tokens::read);
        if let (Some(tokens), Some(first)) = (tokens, self.last)
            && let Some(text) = self.book.links.text(tokens, first, Form::Cell)
        {
            self.shared.insert(first, text.into());
        }
    }

    fn columns(&mut self, data: &[u8]) -> Option<()> {
        let word = |at| u16_at(data, at);
        let (first, last) = (usize::from(word(0)?), usize::from(word(2)?));
        let (width, format) = (word(4)?, self.format(word(6)?));
        // The settings of some writers end after the format.
        let is_hidden = word(8).unwrap_or(0) & 1 != 0 || width == 0;
        let own = self.columns.get_mut(first..=last.min(COLUMNS - 1))?;
        own.fill(Some((width, is_hidden, format)));
        Some(())
    }

    fn row(&mut self, data: &[u8]) -> Option<()> {
        let (row, height, flags) = (u16_at(data, 0)?, u16_at(data, 6)?, u32_at(data, 12)?);
        let is_usual = height & 0x8000 != 0 || height == 0;
        let format = u16::try_from(flags >> 16 & 0xFFF).unwrap_or(0);
        let row_format = (flags & 0x80 != 0).then(|| self.format(format));
        let own = Row {
            height: match is_usual {
                true => self.sheet.default_row.height,
                false => Some(Twips(height.into())),
            },
            // Excel stores the height that it shows, whoever chose it.
            is_fixed: flags & 0x40 != 0 || !is_usual,
            hidden: flags & 0x20 != 0,
            format: row_format,
        };
        self.sheet.rows.insert(row.into(), own);
        Some(())
    }

    /// Completes the sheet and returns the formulas if none has a result.
    fn finish(self) -> Vec<Missing> {
        let Self { sheet, book, .. } = self;
        for [place, first] in &self.sharing {
            if let (Some(cell), Some(text)) = (sheet.cells.get_mut(place), self.shared.get(first)) {
                cell.formula = Some(text.clone());
            }
        }
        let mut missing = Vec::new();
        if !self.has_results {
            let mut origins = HashMap::new();
            let mut counts: HashMap<_, u64> = HashMap::new();
            for [place, first] in &self.sharing {
                origins.insert(*place, *first);
                *counts.entry(*first).or_default() += 1;
            }
            // An array fills cells that all refer to the first of them.
            let area_of = |first| {
                let area: &CellRange = self.arrays.get(&first)?;
                let [width, height] = [area.right - area.left, area.bottom - area.top];
                let count = u64::from(width + 1) * u64::from(height + 1);
                (counts.get(&first) == Some(&count)).then_some(*area)
            };
            for (place, cell) in &sheet.cells {
                let Some(text) = &cell.formula else { continue };
                let first = origins.get(place).copied().unwrap_or(*place);
                let area = area_of(first);
                // The first cell of an array has the results of all of them.
                if area.is_some() && *place != first {
                    continue;
                }
                missing.push(Missing {
                    cell: (0, place.0, place.1),
                    text: text.clone(),
                    origin: [first.0, first.1],
                    area,
                });
            }
        }
        let mut last: Option<(u16, bool, usize)> = None;
        for (index, own) in self.columns.into_iter().enumerate() {
            if let Some((width, hidden, format)) = own {
                let index = index as u32;
                match sheet.columns.last_mut() {
                    Some(span) if span.last + 1 == index && last == own => span.last = index,
                    _ => sheet.columns.push(ColumnSpan {
                        first: index,
                        last: index,
                        width: (width > 0).then(|| ColumnWidth::Digits(f64::from(width) / 256.0)),
                        hidden,
                        format,
                    }),
                }
            }
            last = own;
        }
        sheet.separate_merges();
        let facts = HeaderFacts {
            sheet: &sheet.name,
            font: &book.default_font,
            around: book.around,
            theme: &theme,
        };
        sheet.print = self.page.finish(&facts, self.diagnostics);
        missing
    }
}
