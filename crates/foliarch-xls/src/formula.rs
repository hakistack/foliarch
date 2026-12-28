//! Formulas, which are stored in reverse Polish notation (MS-XLS 2.5.198), as
//! text like that in XLSX files. XLSB files store them with more room for rows,
//! columns and texts (MS-XLSB 2.5.98).

use std::cell::Cell;

use foliarch_core::sheet::column_name;

use crate::functions::FUNCTIONS;
use crate::record::{Reader, Record};

/// Longest text of a formula. Excel allows 8192 characters.
const MAX_TEXT: usize = 32_768;
/// Most bytes in the formulas of a workbook, and most that are copied to write them.
/// Names and shared parts let a small file have very long formulas.
const MAX_WRITTEN: u64 = 128 << 20;
const MAX_COPIED: u64 = 8 << 30;
/// Most values in a constant array.
const MAX_ARRAY: usize = 65_536;

/// The last row and column of a sheet, and of one in XLSB files.
const LAST: [u32; 2] = [0xFFFF, 0xFF];
const LAST_WIDE: [u32; 2] = [0xF_FFFF, 0x3FFF];

/// Operators with two operands, from number 3 on.
const OPERATORS: [&str; 15] = [
    "+", "-", "*", "/", "^", "&", "<", "<=", "=", ">=", ">", "<>", " ", ",", ":",
];

/// Whose sheets and names a reference means.
#[derive(Debug, Default)]
pub struct Book {
    /// Whether it is this workbook itself.
    pub is_own: bool,
    /// Whether it stands for functions that were added to Excel.
    pub is_addin: bool,
    /// Names in it.
    pub names: Vec<String>,
}

/// A table that formulas refer to.
#[derive(Debug)]
pub struct Table {
    /// The number that formulas use.
    pub id: u32,
    /// The name.
    pub name: String,
    /// The headings.
    pub columns: Vec<String>,
}

/// What formulas refer to by number.
#[derive(Debug, Default)]
pub struct Links {
    /// Whether the formulas are those of an XLSB file.
    pub is_wide: bool,
    /// Names of all sheets, whatever their kind.
    pub sheets: Vec<String>,
    /// Names in the workbook.
    pub names: Vec<String>,
    /// Workbooks, this one among them.
    pub books: Vec<Book>,
    /// Number of a book, and its first and last sheet.
    pub places: Vec<[u16; 3]>,
    /// Tables of all sheets.
    pub tables: Vec<Table>,
    /// Bytes in all formulas so far, and those that were copied for them.
    pub spent: Cell<[u64; 2]>,
}

/// The tokens of a formula, and the values of arrays in it.
#[derive(Clone, Copy, Debug)]
pub struct Tokens<'a> {
    /// The tokens.
    pub main: &'a [u8],
    /// Values that do not fit into them.
    pub extra: &'a [u8],
}

impl<'a> Tokens<'a> {
    /// Divides content that starts with the length of the tokens.
    pub fn read(bytes: &'a [u8]) -> Option<Self> {
        let len = foliarch_art::bytes::u16_at(bytes, 0)?;
        Self::split(bytes.get(2..)?, len.into())
    }

    /// Divides content after `len` bytes.
    pub fn split(bytes: &'a [u8], len: usize) -> Option<Self> {
        let (main, extra) = bytes.split_at_checked(len)?;
        Some(Self { main, extra })
    }

    /// The first cell of those that share the formula, if the tokens only refer
    /// to that.
    pub fn shared(&self) -> Option<(u32, u32)> {
        let &[1, a, b, c, d] = self.main else {
            return None;
        };
        let number = |bytes| u32::from(u16::from_le_bytes(bytes));
        Some((number([a, b]), number([c, d])))
    }
}

/// How references are stored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    /// Those to other sheets are positions.
    Cell,
    /// Those to other sheets are distances where they are relative.
    Name,
}

/// The name of an error by its number.
pub fn error_name(code: u8) -> Option<&'static str> {
    Some(match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2A => "#N/A",
        0x2B => "#GETTING_DATA",
        _ => return None,
    })
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn number(value: f64) -> Option<String> {
    let size = value.abs();
    Some(match size {
        _ if !size.is_finite() => return None,
        _ if size == 0.0 || (1e-5..1e15).contains(&size) => value.to_string(),
        _ => format!("{value:E}"),
    })
}

/// Row and column of a reference and whether they are relative.
#[derive(Clone, Copy)]
struct Corner {
    row: u32,
    column: u32,
    moves: [bool; 2],
    last: [u32; 2],
}

impl Corner {
    /// `base` is given if the relative parts are distances from there.
    fn new(row: u32, column: u16, base: Option<(u32, u32)>, last: [u32; 2]) -> Self {
        let moves = [column & 0x8000 != 0, column & 0x4000 != 0];
        let (mut row, mut column) = (row & last[0], u32::from(column) & last[1]);
        if let Some(base) = base {
            // Distances to the left or up go around the edge of the sheet.
            row = (row + u32::from(moves[0]) * base.0) & last[0];
            column = (column + u32::from(moves[1]) * base.1) & last[1];
        }
        Self {
            row,
            column,
            moves,
            last,
        }
    }

    fn row(&self) -> String {
        let sign = if self.moves[0] { "" } else { "$" };
        format!("{sign}{}", self.row + 1)
    }

    fn column(&self) -> String {
        let sign = if self.moves[1] { "" } else { "$" };
        format!("{sign}{}", column_name(self.column))
    }

    fn cell(&self) -> String {
        self.column() + &self.row()
    }
}

fn area(first: Corner, last: Corner) -> String {
    match () {
        () if first.row == 0 && last.row == last.last[0] => {
            format!("{}:{}", first.column(), last.column())
        }
        () if first.column == 0 && last.column == last.last[1] => {
            format!("{}:{}", first.row(), last.row())
        }
        () => format!("{}:{}", first.cell(), last.cell()),
    }
}

impl Links {
    /// The sheets that a reference means, as text before it; the inner value is
    /// missing if they do not exist any more.
    fn sheets_of(&self, place: u16) -> Option<Option<String>> {
        let [book, first, last] = *self.places.get(usize::from(place))?;
        let book = self.books.get(usize::from(book))?;
        if !book.is_own {
            return None;
        }
        let name = |index: u16| {
            let name = self.sheets.get(usize::from(index))?;
            Some(name.replace('\'', "''"))
        };
        Some(match (name(first), name(last)) {
            (Some(name), Some(_)) if first == last => Some(format!("'{name}'!")),
            (Some(first), Some(last)) => Some(format!("'{first}:{last}'!")),
            _ => None,
        })
    }

    fn outer_name(&self, place: u16, index: u32) -> Option<&str> {
        let [book, ..] = *self.places.get(usize::from(place))?;
        let book = self.books.get(usize::from(book))?;
        let names = match book {
            Book { is_own: true, .. } => &self.names,
            Book { is_addin: true, .. } => &book.names,
            _ => return None,
        };
        let index = usize::try_from(index).ok()?.checked_sub(1)?;
        names.get(index).map(String::as_str)
    }

    /// The cells of a table that a formula means, or an error if there are none.
    fn table(&self, reader: &mut Reader) -> Option<String> {
        reader.skip(2);
        let flags = reader.u16()?;
        let id = reader.u32()?;
        let columns = [reader.u16()?, reader.u16()?];
        match flags >> 12 & 3 {
            0 => {}
            // In another workbook.
            2 => return None,
            _ => return Some("#REF!".to_owned()),
        }
        let table = self.tables.iter().find(|table| table.id == id)?;
        let column = |index: u16| {
            let name = table.columns.get(usize::from(index))?;
            let mut out = String::from("[");
            for c in name.chars() {
                if matches!(c, '[' | ']' | '#' | '\'') {
                    out.push('\'');
                }
                out.push(c);
            }
            Some(out + "]")
        };
        let rows = flags >> 2 & 0x1F;
        let names = [
            (1, "[#All]"),
            (2, "[#Headers]"),
            // This is usual, unless there are others.
            (4, if rows == 4 { "" } else { "[#Data]" }),
            (8, "[#Totals]"),
            (0x10, "[#This Row]"),
        ];
        let names = names.into_iter().filter(|(bit, _)| rows & bit != 0);
        let mut parts: Vec<_> = names.map(|(_, name)| name.to_owned()).collect();
        parts.retain(|part| !part.is_empty());
        match flags & 3 {
            0 => {}
            1 => parts.push(column(columns[0])?),
            _ => parts.push(format!("{}:{}", column(columns[0])?, column(columns[1])?)),
        }
        let name = &table.name;
        Some(match parts.as_slice() {
            [] => format!("{name}[]"),
            [part] if flags & 3 != 2 => format!("{name}{part}"),
            _ => format!("{name}[{}]", parts.join(",")),
        })
    }

    fn corner(&self, reader: &mut Reader, base: Option<(u32, u32)>) -> Option<Corner> {
        Some(match self.is_wide {
            true => Corner::new(reader.u32()?, reader.u16()?, base, LAST_WIDE),
            false => Corner::new(reader.u16()?.into(), reader.u16()?, base, LAST),
        })
    }

    fn corners(&self, reader: &mut Reader, base: Option<(u32, u32)>) -> Option<String> {
        let mut row = || match self.is_wide {
            true => reader.u32(),
            false => reader.u16().map(u32::from),
        };
        let [top, bottom] = [row()?, row()?];
        let [left, right] = [reader.u16()?, reader.u16()?];
        let last = if self.is_wide { LAST_WIDE } else { LAST };
        Some(area(
            Corner::new(top, left, base, last),
            Corner::new(bottom, right, base, last),
        ))
    }

    /// Whether the formulas are longer than a workbook may have. The rest has no text.
    pub fn is_exhausted(&self) -> bool {
        let [written, copied] = self.spent.get();
        written > MAX_WRITTEN || copied > MAX_COPIED
    }

    /// The text of a formula without the equals sign. `base` is the cell that it
    /// belongs to. There is none for formulas about other files, for damaged ones and
    /// when the workbook has too many.
    pub fn text(&self, tokens: Tokens, base: (u32, u32), form: Form) -> Option<String> {
        if self.is_exhausted() {
            return None;
        }
        let mut copied = 0;
        let text = self.compose(tokens, base, form, &mut copied);
        let [all, all_copied] = self.spent.get();
        let written = text.as_ref().map_or(0, |text| text.len() as u64);
        self.spent.set([all + written, all_copied + copied]);
        text
    }

    fn compose(
        &self,
        tokens: Tokens,
        base: (u32, u32),
        form: Form,
        copied: &mut u64,
    ) -> Option<String> {
        let [main, extra] = [tokens.main, tokens.extra].map(|data| Record {
            id: 0,
            data,
            more: Vec::new(),
        });
        let (mut main, mut extra) = (main.reader(), extra.reader());
        let mut stack: Vec<String> = Vec::new();
        while !main.is_at_end() {
            let token = main.u8()?;
            // Bits 5 and 6 say whether a reference, value or array is wanted.
            let kind = match token & 0x60 {
                0 => token,
                _ => token & 0x1F | 0x20,
            };
            let outer = (form == Form::Name).then_some(base);
            let text = match kind {
                3..=0x11 => {
                    let (right, left) = (stack.pop()?, stack.pop()?);
                    left + OPERATORS[usize::from(kind) - 3] + &right
                }
                0x12 => format!("+{}", stack.pop()?),
                0x13 => format!("-{}", stack.pop()?),
                0x14 => stack.pop()? + "%",
                0x15 => format!("({})", stack.pop()?),
                // An argument that was left out.
                0x16 => String::new(),
                0x17 if self.is_wide => quoted(&wide_text(&mut main)?),
                0x17 => quoted(&main.short_text()?),
                0x18 if self.is_wide && main.u8()? == 0x19 => self.table(&mut main)?,
                0x19 => {
                    let flags = main.u8()?;
                    let value = main.u16()?;
                    if flags & 4 != 0 {
                        // Where the arguments of CHOOSE start.
                        main.skip((usize::from(value) + 1) * 2);
                    }
                    if flags & 0x10 == 0 {
                        continue;
                    }
                    format!("SUM({})", stack.pop()?)
                }
                0x1C => error_name(main.u8()?)?.to_owned(),
                0x1D => if main.u8()? == 0 { "FALSE" } else { "TRUE" }.to_owned(),
                0x1E => main.u16()?.to_string(),
                0x1F => number(float(&mut main)?)?,
                0x20 => {
                    main.skip(if self.is_wide { 14 } else { 7 });
                    array(&mut extra, self.is_wide)?
                }
                0x21 | 0x22 => {
                    let count = match kind {
                        0x22 => Some(usize::from(main.u8()? & 0x7F)),
                        _ => None,
                    };
                    let id = main.u16()?;
                    call(id, count, &mut stack)?
                }
                0x23 => {
                    let index = usize::try_from(main.u32()?).ok()?.checked_sub(1)?;
                    self.names.get(index)?.clone()
                }
                0x24 | 0x2C => {
                    let base = (kind == 0x2C).then_some(base);
                    self.corner(&mut main, base)?.cell()
                }
                0x25 | 0x2D => {
                    let base = (kind == 0x2D).then_some(base);
                    self.corners(&mut main, base)?
                }
                // What follows was calculated before.
                0x26 => {
                    main.skip(6);
                    let size = match self.is_wide {
                        true => (extra.u32()? as usize).saturating_mul(16),
                        false => usize::from(extra.u16()?) * 8,
                    };
                    extra.skip(size);
                    continue;
                }
                0x27 | 0x28 => {
                    main.skip(6);
                    continue;
                }
                0x29 => {
                    main.skip(2);
                    continue;
                }
                0x2A | 0x2B | 0x3C | 0x3D => {
                    let [cell, place] = if self.is_wide { [6, 2] } else { [4, 2] };
                    main.skip(match kind {
                        0x2A => cell,
                        0x2B => cell * 2,
                        0x3C => cell + place,
                        _ => cell * 2 + place,
                    });
                    "#REF!".to_owned()
                }
                0x39 => {
                    let (place, index) = (main.u16()?, main.u32()?);
                    self.outer_name(place, index)?.to_owned()
                }
                0x3A | 0x3B => {
                    let sheets = self.sheets_of(main.u16()?)?;
                    let own = match kind {
                        0x3A => self.corner(&mut main, outer)?.cell(),
                        _ => self.corners(&mut main, outer)?,
                    };
                    match sheets {
                        Some(sheets) => sheets + &own,
                        None => "#REF!".to_owned(),
                    }
                }
                _ => return None,
            };
            *copied += text.len() as u64;
            if text.len() > MAX_TEXT || stack.len() > MAX_TEXT {
                return None;
            }
            stack.push(text);
        }
        let text = stack.pop()?;
        stack.is_empty().then_some(text)
    }
}

fn float(reader: &mut Reader) -> Option<f64> {
    let [low, high] = [reader.u32()?, reader.u32()?];
    Some(f64::from_bits(u64::from(high) << 32 | u64::from(low)))
}

/// Calls a function with the operands on the stack, by default as many as it
/// always has.
fn call(id: u16, count: Option<usize>, stack: &mut Vec<String>) -> Option<String> {
    // Commands of macros have the highest bit.
    let index = FUNCTIONS.binary_search_by_key(&id, |(id, ..)| *id).ok();
    let known = index.map(|index| FUNCTIONS[index]);
    let count = match count {
        Some(count) => count,
        None => usize::try_from(known?.2).ok()?,
    };
    let mut arguments = stack.split_off(stack.len().checked_sub(count)?);
    let name = match id {
        // The first operand is the name.
        0xFF if arguments.is_empty() => return None,
        0xFF => arguments.remove(0),
        _ => known?.1.to_owned(),
    };
    Some(format!("{name}({})", arguments.join(",")))
}

/// Reads a text of an XLSB file.
fn wide_text(reader: &mut Reader) -> Option<String> {
    let count = usize::from(reader.u16()?);
    Some(String::from_utf16_lossy(&reader.characters(count, true)))
}

/// Reads a constant array.
fn array(reader: &mut Reader, is_wide: bool) -> Option<String> {
    let (rows, columns) = match is_wide {
        true => (reader.u32()? as usize, reader.u32()? as usize),
        false => {
            let columns = usize::from(reader.u8()?) + 1;
            (usize::from(reader.u16()?) + 1, columns)
        }
    };
    if rows == 0 || columns == 0 || columns.saturating_mul(rows) > MAX_ARRAY {
        return None;
    }
    let mut lines = Vec::new();
    for _ in 0..rows {
        let mut values = Vec::new();
        for _ in 0..columns {
            let kind = reader.u8()?;
            values.push(match kind {
                0 if is_wide => number(float(reader)?)?,
                1 if is_wide => quoted(&wide_text(reader)?),
                2 if is_wide => if reader.u8()? == 0 { "FALSE" } else { "TRUE" }.to_owned(),
                4 if is_wide => {
                    let code = reader.u8()?;
                    reader.skip(3);
                    error_name(code)?.to_owned()
                }
                _ if is_wide => return None,
                1 => number(float(reader)?)?,
                2 => quoted(&reader.text()?),
                _ => {
                    let value = reader.u8()?;
                    reader.skip(7);
                    match kind {
                        0 => String::new(),
                        4 => if value == 0 { "FALSE" } else { "TRUE" }.to_owned(),
                        16 => error_name(value)?.to_owned(),
                        _ => return None,
                    }
                }
            });
        }
        lines.push(values.join(","));
    }
    Some(format!("{{{}}}", lines.join(";")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links() -> Links {
        let own = Book {
            is_own: true,
            ..Default::default()
        };
        let added = Book {
            is_addin: true,
            names: vec!["_xlfn.IFERROR".into()],
            ..Default::default()
        };
        Links {
            sheets: vec!["Data".into(), "Bob's".into()],
            names: vec!["Rate".into()],
            books: vec![own, added, Book::default()],
            places: vec![
                [0, 1, 1],
                [0, 0, 1],
                [0, 0xFFFF, 0xFFFF],
                [1, 0, 0],
                [2, 0, 0],
            ],
            ..Default::default()
        }
    }

    fn at(base: (u32, u32), form: Form, main: &[u8], extra: &[u8]) -> Option<String> {
        links().text(Tokens { main, extra }, base, form)
    }

    fn text(main: &[u8]) -> Option<String> {
        at((0, 0), Form::Cell, main, &[])
    }

    #[test]
    fn tokens_become_text() {
        // B$3-2 as a percentage in parentheses, then a name.
        let tokens = [
            0x44, 2, 0, 1, 0x40, 0x1E, 2, 0, 4, 0x15, 0x14, 0x23, 1, 0, 0, 0, 8,
        ];
        assert_eq!(text(&tokens).unwrap(), "(B$3-2)%&Rate");
        // A function with a fixed and one with a variable number of operands.
        let tokens = [
            0x1E, 1, 0, 0x16, 0x1D, 1, 0x42, 3, 1, 0, 0x1E, 7, 0, 0x41, 27, 0,
        ];
        assert_eq!(text(&tokens).unwrap(), "ROUND(IF(1,,TRUE),7)");
        let tokens = [
            0x39, 3, 0, 1, 0, 0, 0, 0x1C, 0x2A, 0x1E, 5, 0, 0x42, 3, 255, 0,
        ];
        assert_eq!(text(&tokens).unwrap(), "_xlfn.IFERROR(#N/A,5)");
    }

    #[test]
    fn references_name_their_sheets() {
        let whole_columns = [0x3B, 1, 0, 0, 0, 0xFF, 0xFF, 1, 0, 3, 0x40];
        assert_eq!(text(&whole_columns).unwrap(), "'Data:Bob''s'!$B:D");
        let row = [0x3B, 0, 0, 4, 0, 6, 0, 0, 0, 255, 0];
        assert_eq!(text(&row).unwrap(), "'Bob''s'!$5:$7");
        assert_eq!(text(&[0x3A, 2, 0, 0, 0, 0, 0]).unwrap(), "#REF!");
        // Another workbook.
        assert_eq!(text(&[0x3A, 4, 0, 0, 0, 0, 0]), None);
    }

    #[test]
    fn distances_count_from_the_cell_and_around_the_sheet() {
        // One row up and two columns to the left.
        let tokens = [0x2C, 0xFF, 0xFF, 0xFE, 0xC0];
        assert_eq!(at((4, 5), Form::Cell, &tokens, &[]).unwrap(), "D4");
        assert_eq!(at((0, 1), Form::Cell, &tokens, &[]).unwrap(), "IV65536");
        let outer = [0x3A, 0, 0, 1, 0, 1, 0xC0];
        assert_eq!(at((4, 5), Form::Cell, &outer, &[]).unwrap(), "'Bob''s'!B2");
        assert_eq!(at((4, 5), Form::Name, &outer, &[]).unwrap(), "'Bob''s'!G6");
    }

    #[test]
    fn deleted_references_have_their_own_lengths() {
        for (token, len) in [(0x2A, 4), (0x2B, 8), (0x3C, 6), (0x3D, 10)] {
            let mut tokens = vec![token];
            tokens.resize(len + 1, 0xEE);
            tokens.extend([0x1E, 3, 0, 3]);
            assert_eq!(text(&tokens).unwrap(), "#REF!+3", "{token:X}");
        }
    }

    #[test]
    fn arrays_are_after_the_tokens() {
        let mut extra = vec![1, 1, 0, 1];
        extra.extend(1.5f64.to_le_bytes());
        extra.extend([2, 1, 0, 0, b'"', 4, 1, 0, 0, 0, 0, 0, 0, 0]);
        extra.extend([16, 7, 0, 0, 0, 0, 0, 0, 0]);
        let found = at((0, 0), Form::Cell, &[0x60, 0, 0, 0, 0, 0, 0, 0], &extra);
        assert_eq!(found.unwrap(), "{1.5,\"\"\"\";TRUE,#DIV/0!}");
    }

    #[test]
    fn damaged_formulas_have_no_text() {
        for tokens in [
            &[3][..],
            &[0x1E, 1, 0, 0x1E, 2, 0],
            &[0x41, 0xFF, 0x7F],
            &[2],
            &[],
        ] {
            assert_eq!(text(tokens), None, "{tokens:?}");
        }
        // Each step makes the text longer.
        let mut tokens = vec![0x1E, 1, 0];
        tokens.resize(60_000, 0x15);
        assert_eq!(text(&tokens), None);
    }
}
