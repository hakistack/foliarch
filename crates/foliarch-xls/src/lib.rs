//! Reads the binary workbooks of Excel 97 to 2003 (MS-XLS).
//!
//! The formats of the structures are those of Microsoft's specification. Where
//! it leaves open what Excel does, the reader follows LibreOffice's importer in
//! `sc/source/filter/excel` (MPL-2.0) and craft-libs' `xls` (MIT or
//! Apache-2.0).

mod chart;
mod condition;
pub mod formula;
mod functions;
mod link;
mod object;
mod page;
mod record;
mod sheet;
mod style;

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::rc::Rc;

use foliarch_art::bytes::{u8_at, u16_at, u32_at};
use foliarch_art::{Painter, Store, summary};
use foliarch_core::excel::{Source, apply_name, areas};
use foliarch_core::sheet::{CellValue, Sheet, Surroundings, Workbook};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result};

use crate::formula::{Form, Links, Tokens};
use crate::object::Artist;
use crate::record::{Record, Records, RichText};
use crate::sheet::{Book, END, Rest, START};
use crate::style::Styles;

/// Version of the format since Excel 97.
const EXCEL_97: u16 = 0x600;

/// Names that Excel gives to areas, by number.
const BUILT_IN_NAMES: [&str; 14] = [
    "Consolidate_Area",
    "Auto_Open",
    "Auto_Close",
    "Extract",
    "Database",
    "Criteria",
    "Print_Area",
    "Print_Titles",
    "Recorder",
    "Data_Form",
    "Auto_Activate",
    "Auto_Deactivate",
    "Sheet_Title",
    "_FilterDatabase",
];

/// A sheet as the workbook lists it.
struct Entry {
    start: usize,
    is_hidden: bool,
    kind: u8,
    name: String,
}

/// A name for a formula.
struct Name {
    name: String,
    /// Number of the sheet that it belongs to, counted from 1.
    sheet: u16,
    tokens: Vec<u8>,
    /// Length of the tokens without the values of arrays.
    len: usize,
}

/// What comes before the sheets.
#[derive(Default)]
struct Globals {
    date_1904: bool,
    styles: Styles,
    strings: Vec<RichText>,
    links: Links,
    names: Vec<Name>,
    sheets: Vec<Entry>,
    /// What all drawings share.
    drawings: Vec<u8>,
}

/// Reads a workbook. Formulas keep the results that it stores.
///
/// # Errors
///
/// Fails if the workbook is encrypted, damaged beyond use, of a version before
/// Excel 97 or exceeds a limit.
pub fn import_xls(
    input: &[u8],
    around: &Surroundings,
    limits: &Limits,
) -> Result<(Workbook, Diagnostics)> {
    let [stream, summary] = streams(input, limits)?;
    let mut diagnostics = Diagnostics::default();
    let globals = globals(&stream)?;
    let default_font = globals.styles.default_font();
    let formats = globals.styles.formats();
    let strings = globals.strings.iter();
    let strings = strings.map(|text| globals.styles.text(text)).collect();
    let book = Book {
        format_count: formats.len(),
        strings,
        links: globals.links,
        default_font: default_font.clone(),
        around,
        limits,
        styles: globals.styles,
    };
    let mut out = Workbook {
        metadata: summary::metadata(&summary),
        date_1904: globals.date_1904,
        default_font,
        fonts: book.styles.infos.clone(),
        formats,
        now: around.now,
        ..Default::default()
    };
    // Names refer to sheets by their number among all of them.
    let mut positions = Vec::new();
    let mut rests = Vec::new();
    let mut room = limits
        .max_expanded_bytes
        .saturating_sub(stream.len() as u64);
    let mut left = stream.len();
    for entry in globals.sheets {
        let mut sheet = Sheet {
            name: entry.name,
            hidden: entry.is_hidden,
            is_chart: entry.kind == 2,
            ..Default::default()
        };
        let mut drop = |kind| {
            if !entry.is_hidden {
                diagnostics.report(
                    DiagnosticKind::Unsupported,
                    "xls.sheet-kind",
                    format!("a {kind} was dropped"),
                );
            }
        };
        positions.push(None);
        match entry.kind {
            0 | 2 => {}
            1 => {
                drop("sheet with macros");
                continue;
            }
            // Program code.
            _ => continue,
        }
        let start = entry.start;
        let rest = match sheet.is_chart {
            true => sheet::read_chart(&stream, start, &mut sheet, &book, &mut diagnostics)?,
            false => sheet::read(
                &stream,
                start,
                &mut sheet,
                &book,
                &mut room,
                &mut diagnostics,
            )?,
        };
        // Otherwise a small file could have the same cells many times.
        left = left
            .checked_sub(rest.len)
            .ok_or_else(|| Error::invalid("Workbook", "sheets overlap"))?;
        if rest.is_dialog {
            continue;
        }
        positions.pop();
        positions.push(Some(out.sheets.len()));
        rests.push(rest);
        out.sheets.push(sheet);
    }
    let mut names = HashMap::new();
    for own in &globals.names {
        let index = match usize::from(own.sheet).checked_sub(1) {
            None => None,
            Some(position) => match positions.get(position) {
                Some(Some(index)) => Some(*index),
                _ => continue,
            },
        };
        let tokens = Tokens::split(&own.tokens, own.len);
        let text = tokens.and_then(|tokens| book.links.text(tokens, (0, 0), Form::Name));
        let Some(text) = text else { continue };
        if let Some(index) = index {
            let sheet = &mut out.sheets[index];
            apply_name(Some(&own.name), &text, sheet);
            if own.name == "_xlnm._FilterDatabase" && rests[index].is_filtered {
                sheet.filters.extend(areas(&text));
            }
        }
        names.insert((index, own.name.to_lowercase()), text);
    }
    out.names = names.clone();
    if !rests.iter().any(|rest| rest.has_results) {
        calculate(&mut out, &mut rests, &mut diagnostics);
    }
    // Charts and lists can refer to the cells of any sheet.
    let sheets = Rc::new(std::mem::take(&mut out.sheets));
    let source = Source {
        sheets: sheets.clone(),
        numbers: out.formats.iter().map(|own| own.number.clone()).collect(),
        names,
    };
    let palette = book.styles.palette.all();
    let store = Store::read(&globals.drawings, &palette).0;
    let mut artist = Artist {
        painter: Painter::new(store.pictures.clone(), &[], limits),
        store,
        stream: &stream,
        palette: &palette,
        date_1904: globals.date_1904,
        styles: &book.styles,
        links: &book.links,
        source: &source,
    };
    let objects = sheets.iter().zip(&rests);
    let objects: Vec<_> = objects
        .map(|(sheet, rest)| artist.sheet(rest, sheet))
        .collect();
    diagnostics.extend(artist.painter.diagnostics);
    if book.links.is_exhausted() {
        diagnostics.report(
            DiagnosticKind::Unsupported,
            "xls.formula",
            "the formulas of a workbook are too long; the rest only has its stored results",
        );
    }
    drop(source);
    out.sheets = Rc::unwrap_or_clone(sheets);
    for (sheet, objects) in out.sheets.iter_mut().zip(objects) {
        sheet.objects = objects;
    }
    Ok((out, diagnostics))
}

/// Calculates the formulas of a workbook in which all results are 0, because the
/// program that wrote it left them to Excel.
fn calculate(book: &mut Workbook, rests: &mut [Rest], diagnostics: &mut Diagnostics) {
    let mut missing = Vec::new();
    for (index, rest) in rests.iter_mut().enumerate() {
        for mut formula in rest.missing.drain(..) {
            formula.cell.0 = index;
            missing.push(formula);
        }
    }
    let cells = book
        .sheets
        .iter_mut()
        .flat_map(|sheet| sheet.cells.values_mut());
    for cell in cells.filter(|cell| cell.formula.is_some()) {
        cell.value = CellValue::Empty;
    }
    for ((index, row, column), result) in foliarch_calc::calculate(book, &missing) {
        let sheet = &mut book.sheets[index];
        let Some(cell) = sheet.cells.get_mut(&(row, column)) else {
            continue;
        };
        cell.value = match result {
            Ok(value) => value.into_cell(),
            Err(reason) => {
                if !sheet.hidden {
                    diagnostics.report(
                        DiagnosticKind::Unsupported,
                        "xls.uncalculated-formula",
                        format!("a formula without a result shows 0 because of {}", reason.0),
                    );
                }
                CellValue::Number(0.0)
            }
        };
    }
}

/// The stream with the workbook, and that with its title and author.
fn streams(input: &[u8], limits: &Limits) -> Result<[Vec<u8>; 2]> {
    if input.len() as u64 > limits.max_input_bytes {
        return Err(Error::LimitExceeded {
            limit: "max_input_bytes",
            max: limits.max_input_bytes,
        });
    }
    let mut container =
        cfb::CompoundFile::open(Cursor::new(input)).map_err(|e| Error::invalid("container", e))?;
    let mut stream = |name: &str| -> Result<Option<Vec<u8>>> {
        if !container.is_stream(name) {
            return Ok(None);
        }
        let stream = container
            .open_stream(name)
            .map_err(|e| Error::invalid(name, e))?;
        let len = stream.len();
        if len > limits.max_expanded_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_expanded_bytes",
                max: limits.max_expanded_bytes,
            });
        }
        let mut out = Vec::new();
        stream
            .take(len)
            .read_to_end(&mut out)
            .map_err(|e| Error::invalid(name, e))?;
        Ok(Some(out))
    };
    // The second name is that of older versions, but some programs use it for
    // all of them.
    let workbook = match stream("/Workbook")? {
        Some(workbook) => workbook,
        None => {
            stream("/Book")?.ok_or_else(|| Error::invalid("Workbook", "the stream is missing"))?
        }
    };
    // A damaged title is no reason to refuse the workbook.
    let summary = stream("/\u{5}SummaryInformation");
    let summary = summary.ok().flatten().unwrap_or_default();
    Ok([workbook, summary])
}

fn too_old() -> Error {
    Error::invalid("Workbook", "a version before Excel 97 is not supported")
}

fn globals(stream: &[u8]) -> Result<Globals> {
    let mut records = Records::new(stream, 0);
    let first = records.next().filter(|record| record.id == START);
    let version = first.and_then(|record| u16_at(record.data, 0));
    match version {
        Some(EXCEL_97) => {}
        Some(_) => return Err(too_old()),
        None => return Err(Error::invalid("Workbook", "the workbook has no start")),
    }
    let mut out = Globals::default();
    for record in records {
        match record.id {
            END => break,
            0x2F => return Err(Error::Encrypted),
            0xEB => out.drawings.extend(record.joined()),
            0x22 => out.date_1904 = u16_at(record.data, 0) == Some(1),
            0x85 => out.sheets.extend(entry(&record)),
            0xFC => {
                let mut reader = record.reader();
                reader.skip(8);
                while !reader.is_at_end()
                    && let Some(text) = reader.rich_text()
                {
                    out.strings.push(text);
                }
            }
            0x17 => {
                let bytes = record.joined();
                let count = usize::from(u16_at(&bytes, 0).unwrap_or(0));
                let places = bytes.get(2..).unwrap_or_default().as_chunks::<6>().0;
                let places = places.iter().take(count);
                out.links.places = places
                    .map(|b| [[b[0], b[1]], [b[2], b[3]], [b[4], b[5]]].map(u16::from_le_bytes))
                    .collect();
            }
            0x1AE => {
                let kind = u16_at(record.data, 2);
                out.links.books.push(formula::Book {
                    is_own: kind == Some(0x401),
                    is_addin: kind == Some(0x3A01),
                    names: Vec::new(),
                });
            }
            0x23 => {
                let mut reader = record.reader();
                reader.skip(6);
                if let Some(book) = out.links.books.last_mut() {
                    book.names.push(reader.short_text().unwrap_or_default());
                }
            }
            0x18 => {
                let own = name(&record).unwrap_or(Name {
                    name: String::new(),
                    sheet: 0,
                    tokens: Vec::new(),
                    len: 0,
                });
                out.links.names.push(own.name.clone());
                out.names.push(own);
            }
            _ => out.styles.read(&record),
        }
    }
    out.links.sheets = out.sheets.iter().map(|sheet| sheet.name.clone()).collect();
    if out.sheets.is_empty() {
        return Err(Error::invalid("Workbook", "the workbook has no sheets"));
    }
    Ok(out)
}

fn entry(record: &Record) -> Option<Entry> {
    let mut reader = record.reader();
    reader.skip(6);
    Some(Entry {
        start: usize::try_from(u32_at(record.data, 0)?).ok()?,
        is_hidden: u8_at(record.data, 4)? & 3 != 0,
        kind: u8_at(record.data, 5)?,
        name: reader.short_text()?,
    })
}

fn name(record: &Record) -> Option<Name> {
    let data = record.data;
    let mut reader = record.reader();
    reader.skip(14);
    let mut name = reader.flagged(u8_at(data, 3)?.into())?;
    if u16_at(data, 0)? & 0x20 != 0 {
        let number = name.chars().next()? as usize;
        name = format!("_xlnm.{}", BUILT_IN_NAMES.get(number)?);
    }
    Some(Name {
        name,
        sheet: u16_at(data, 8)?,
        tokens: reader.rest(),
        len: u16_at(data, 4)?.into(),
    })
}
