//! The binary parts of XLSB files (MS-XLSB), written as the parts of XLSX files
//! that say the same.
//!
//! Both kinds of files share their packages, drawings, charts and themes. Only
//! workbooks, sheets, styles, shared strings, tables and pivot tables differ,
//! and their records have the same content as the elements in XLSX files.

mod condition;
mod sheet;
mod styles;
mod table;
mod write;

use std::collections::BTreeSet;

use foliarch_core::sheet::{MAX_COLUMNS, MAX_ROWS, column_name};
use foliarch_core::{Error, Limits, Result};
use foliarch_xls::formula::{Book, Form, Links, Table, Tokens};

use self::write::Xml;

/// Names of defined names in this file have a prefix in XLSX files if Excel
/// gave them.
const BUILT_IN: &str = "_xlnm.";

/// What the parts of a workbook refer to in others, which have been read before.
#[derive(Default)]
pub(crate) struct Facts {
    links: Links,
    /// The fonts as elements, for parts of texts.
    fonts: Vec<String>,
    /// Formats of newer conditions, as elements.
    changes: Vec<String>,
    /// What was damaged.
    pub damage: BTreeSet<&'static str>,
}

/// Whether a part consists of records. XML starts with a tag, after white space
/// or a mark for its encoding. No record of a part's start has such a number.
pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    let is_xml = |byte| {
        matches!(
            byte,
            b'<' | b' ' | b'\t' | b'\r' | b'\n' | 0xEF | 0xFE | 0xFF
        )
    };
    bytes.first().is_some_and(|byte| !is_xml(*byte))
}

/// A record: its number and content.
type Record<'a> = (u16, Bytes<'a>);

/// The records of a part. One that is cut off ends them.
#[derive(Clone)]
struct Records<'a> {
    rest: Bytes<'a>,
    is_cut: bool,
}

impl<'a> Records<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            rest: Bytes(bytes),
            is_cut: false,
        }
    }

    fn read(&mut self) -> Option<Record<'a>> {
        // Numbers have 7 bits in each byte and 1 that says if there are more.
        let low = u16::from(self.rest.u8()?);
        let id = match low & 0x80 {
            0 => low,
            _ => low & 0x7F | u16::from(self.rest.u8()? & 0x7F) << 7,
        };
        let mut len = 0;
        for i in 0..4 {
            let byte = self.rest.u8()?;
            len |= usize::from(byte & 0x7F) << (7 * i);
            if byte & 0x80 == 0 {
                break;
            }
        }
        Some((id, Bytes(self.rest.take(len)?)))
    }
}

impl<'a> Iterator for Records<'a> {
    type Item = Record<'a>;

    fn next(&mut self) -> Option<Record<'a>> {
        if self.is_cut || self.rest.0.is_empty() {
            return None;
        }
        let record = self.read();
        self.is_cut = record.is_none();
        record
    }
}

/// Content that is read from its start.
#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (out, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(out)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (out, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*out)
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(|[byte]| byte)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Option<i32> {
        self.array().map(i32::from_le_bytes)
    }

    fn f64(&mut self) -> Option<f64> {
        self.array().map(f64::from_le_bytes)
    }

    fn units(&mut self, count: usize) -> Option<Vec<u16>> {
        let pairs = self.take(count.checked_mul(2)?)?.as_chunks().0;
        Some(pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect())
    }

    /// Text that can be missing, which is as good as an empty one.
    fn text(&mut self) -> Option<String> {
        match self.u32()? {
            u32::MAX => Some(String::new()),
            count => Some(String::from_utf16_lossy(&self.units(count as usize)?)),
        }
    }

    /// First and last row, first and last column, which a sheet must have.
    fn area(&mut self) -> Option<[u32; 4]> {
        let area = [self.u32()?, self.u32()?, self.u32()?, self.u32()?];
        let [top, bottom, left, right] = area;
        (top.max(bottom) < MAX_ROWS && left.max(right) < MAX_COLUMNS).then_some(area)
    }

    fn areas(&mut self) -> Option<Vec<[u32; 4]>> {
        let count = self.i32()?.max(0) as usize;
        let bytes = self.take(count.checked_mul(16)?)?;
        let mut bytes = Bytes(bytes);
        (0..count).map(|_| bytes.area()).collect()
    }

    /// A formula, whose tokens and what belongs to them have lengths.
    fn tokens(&mut self) -> Option<Tokens<'a>> {
        let len = self.u32()? as usize;
        let main = self.take(len)?;
        let len = self.u32()? as usize;
        let extra = self.take(len)?;
        Some(Tokens { main, extra })
    }
}

/// What newer records start with: the cells and formulas that they use.
#[derive(Default)]
struct Header<'a> {
    areas: Vec<[u32; 4]>,
    formulas: Vec<Tokens<'a>>,
}

impl<'a> Header<'a> {
    fn read(bytes: &mut Bytes<'a>) -> Option<Self> {
        let flags = bytes.u32()?;
        let mut out = Self::default();
        if flags & 1 != 0 {
            let count = bytes.u32()?;
            for _ in 0..count {
                bytes.take(20)?;
            }
        }
        if flags & 2 != 0 {
            let count = bytes.u32()?;
            for _ in 0..count {
                bytes.u32()?;
                out.areas.extend(bytes.areas()?);
            }
        }
        if flags & 4 != 0 {
            let count = bytes.u32()?;
            for _ in 0..count {
                bytes.u32()?;
                let [main, extra] = [bytes.u32()? as usize, bytes.u32()? as usize];
                let main = bytes.take(main)?;
                let extra = bytes.take(extra)?;
                out.formulas.push(Tokens { main, extra });
            }
        }
        if flags & 8 != 0 {
            bytes.text()?;
        }
        Some(out)
    }
}

fn cell_name(row: u32, column: u32) -> String {
    format!("{}{}", column_name(column), u64::from(row) + 1)
}

fn area_name([top, bottom, left, right]: [u32; 4]) -> String {
    let [first, last] = [(top, left), (bottom, right)].map(|(row, column)| cell_name(row, column));
    match first == last {
        true => first,
        false => format!("{first}:{last}"),
    }
}

impl Facts {
    /// Writes a part as XML. Tables must be known before the workbook, and the
    /// styles before what has texts.
    pub fn translate(&mut self, part: &str, bytes: &[u8], limits: &Limits) -> Result<String> {
        let mut records = Records::new(bytes);
        let mut xml = Xml::default();
        // Notes about versions can come first.
        let kind = records.clone().take(8).map(|record| record.0);
        let kind = kind
            .into_iter()
            .find(|id| matches!(id, 129 | 131 | 159 | 278 | 280 | 343));
        match kind {
            Some(129) => self.sheet(&mut records, &mut xml, limits)?,
            Some(131) => self.workbook(&mut records, &mut xml, limits)?,
            Some(159) => self.strings(&mut records, &mut xml, limits)?,
            Some(278) => self.styles(&mut records, &mut xml, limits)?,
            Some(280) => self.pivot(&mut records, &mut xml, limits)?,
            Some(343) => self.table(&mut records, &mut xml, limits)?,
            _ => return Err(Error::invalid(part, "a binary part of an unknown kind")),
        }
        if records.is_cut {
            self.damage.insert("the end of a part");
        }
        Ok(xml.0)
    }

    /// Notes a record that could not be read, unless `result` exists.
    fn known(&mut self, result: Option<()>, what: &'static str) {
        if result.is_none() {
            self.damage.insert(what);
        }
    }

    /// The text of a formula for a cell; `None` if it is about other files or
    /// damaged.
    fn formula(&self, tokens: Tokens, base: (u32, u32), form: Form) -> Option<String> {
        self.links.text(tokens, base, form)
    }

    /// Whether formulas were left out because there are too many.
    pub fn has_too_many_formulas(&self) -> bool {
        self.links.is_exhausted()
    }

    /// Reads what formulas need to know about a table.
    pub fn add_table(&mut self, bytes: &[u8]) {
        let mut table = None;
        for (id, mut bytes) in Records::new(bytes) {
            match (id, &mut table) {
                (343, _) => {
                    table = table::Head::read(&mut bytes).map(|head| Table {
                        id: head.id,
                        name: head.name,
                        columns: Vec::new(),
                    });
                }
                (347, Some(table)) => {
                    let name = table::column(&mut bytes).unwrap_or_default();
                    table.columns.push(name);
                }
                _ => {}
            }
        }
        self.links.tables.extend(table);
    }

    fn workbook(&mut self, records: &mut Records, xml: &mut Xml, limits: &Limits) -> Result<()> {
        self.links.is_wide = true;
        let mut names = Vec::new();
        let mut sheets = Xml::default();
        xml.root("workbook");
        for (id, mut bytes) in records {
            let result = match id {
                153 => bytes.u32().map(|flags| {
                    xml.tag("workbookPr").flag("date1904", flags & 1 != 0).end();
                }),
                156 => self.sheet_entry(bytes, &mut sheets),
                355 | 357 | 358 | 667 => {
                    // The names after a link to the same sheet or to functions
                    // that were added are those of the names or functions.
                    self.links.books.push(Book {
                        is_own: id == 357,
                        is_addin: matches!(id, 358 | 667),
                        names: Vec::new(),
                    });
                    Some(())
                }
                361 => {
                    let name = bytes.text();
                    let book = self.links.books.last_mut();
                    book.zip(name).map(|(book, name)| book.names.push(name))
                }
                362 => self.places(bytes),
                39 => {
                    let name = Name::read(bytes);
                    let text = name.as_ref().map(|own| own.name.clone());
                    // Formulas refer to names by their number.
                    self.links.names.push(text.unwrap_or_default());
                    let is_known = name.is_some();
                    names.extend(name);
                    is_known.then_some(())
                }
                _ => Some(()),
            };
            self.known(result, "a part of the workbook");
            sheets.check(limits)?;
        }
        xml.wrap("sheets", &sheets);
        xml.tag("definedNames").open();
        for own in names.iter().filter(|own| !own.is_function) {
            let text = self.formula(own.tokens, (0, 0), Form::Name);
            if let Some(text) = text {
                let tag = xml.tag("definedName").attr("name", &own.name);
                tag.some("localSheetId", own.sheet).text(&text);
                xml.check(limits)?;
            }
        }
        xml.close("definedNames");
        xml.close("workbook");
        Ok(())
    }

    fn sheet_entry(&mut self, mut bytes: Bytes, xml: &mut Xml) -> Option<()> {
        let state = bytes.u32()?;
        // Test versions of Excel 2007 wrote another number first.
        let mut newer = bytes;
        let texts = |bytes: &mut Bytes, len| {
            bytes.take(len)?;
            Some((bytes.text()?, bytes.text()?))
        };
        let own = texts(&mut bytes, 4).filter(|_| bytes.0.is_empty());
        let (id, name) = own.or_else(|| texts(&mut newer, 8))?;
        let state = ["visible", "hidden", "veryHidden"].get(state as usize);
        let tag = xml.tag("sheet").attr("name", &name).attr("r:id", &id);
        tag.some("state", state).end();
        self.links.sheets.push(name);
        Some(())
    }

    fn places(&mut self, mut bytes: Bytes) -> Option<()> {
        for _ in 0..bytes.u32()? {
            let place = [bytes.u32()?, bytes.u32()?, bytes.u32()?];
            // Sheets that do not exist any more have a negative number.
            let place = place.map(|number| u16::try_from(number).unwrap_or(u16::MAX));
            self.links.places.push(place);
        }
        Some(())
    }

    fn strings(&mut self, records: &mut Records, xml: &mut Xml, limits: &Limits) -> Result<()> {
        xml.root("sst");
        for (id, bytes) in records {
            if id == 19 {
                // Cells refer to texts by their number.
                xml.tag("si").open();
                let result = self.rich_text(bytes, xml, limits);
                self.known(result, "a text");
                xml.close("si");
                xml.check(limits)?;
            }
        }
        xml.close("sst");
        Ok(())
    }

    /// Writes a text with the fonts of its parts.
    fn rich_text(&self, mut bytes: Bytes, xml: &mut Xml, limits: &Limits) -> Option<()> {
        let flags = bytes.u8()?;
        let count = bytes.u32()? as usize;
        let units = bytes.units(count)?;
        let mut runs = Vec::new();
        if flags & 1 != 0 {
            for _ in 0..bytes.u32()? {
                runs.push([bytes.u16()?, bytes.u16()?].map(usize::from));
            }
        }
        let write = |xml: &mut Xml, units: &[u16]| {
            xml.tag("t").value(&String::from_utf16_lossy(units));
        };
        if runs.is_empty() {
            write(xml, &units);
            return Some(());
        }
        let starts = runs.iter().map(|run| run[0].min(units.len()));
        let ends = starts.clone().skip(1).chain([units.len()]);
        let first = starts.clone().next().unwrap_or(0);
        let fonts = runs.iter().map(|run| self.fonts.get(run[1]));
        // The text before the first part has the font of the cell.
        let all = [((0, first), None)].into_iter();
        for ((start, end), font) in all.chain(starts.zip(ends).zip(fonts)) {
            let Some(text) = units.get(start..end).filter(|text| !text.is_empty()) else {
                continue;
            };
            xml.tag("r").open();
            if let Some(font) = font {
                xml.wrap("rPr", &Xml(font.clone()));
            }
            write(xml, text);
            xml.close("r");
            // The caller reports the limit.
            xml.check(limits).ok()?;
        }
        Some(())
    }
}

/// A defined name.
struct Name<'a> {
    name: String,
    /// The sheet that it belongs to, if not to the workbook.
    sheet: Option<u32>,
    /// Whether it only makes a macro or newer function known.
    is_function: bool,
    tokens: Tokens<'a>,
}

impl<'a> Name<'a> {
    fn read(mut bytes: Bytes<'a>) -> Option<Self> {
        let flags = bytes.u32()?;
        bytes.u8()?;
        let sheet = bytes.u32()?;
        let name = bytes.text()?;
        Some(Self {
            name: match flags & 0x20 != 0 && !name.starts_with(BUILT_IN) {
                true => format!("{BUILT_IN}{name}"),
                false => name,
            },
            is_function: flags & 0x0A != 0,
            sheet: (sheet != u32::MAX).then_some(sheet),
            tokens: bytes.tokens()?,
        })
    }
}
