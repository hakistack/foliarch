//! Evaluates formulas on the stored values of a workbook.
//!
//! Folio shows the results that a workbook contains and never calculates them
//! again. Conditional formats store none, however, and neither do cells that
//! were written by a program without a calculator, so that this crate evaluates
//! their formulas. It knows the operators and the functions that such formulas
//! usually have. Everything else is [`Unsupported`]: a wrong result is worse
//! than none.
//!
//! Comparisons and conversions follow Excel, not LibreOffice, where the two
//! differ: numbers are less than text, and text less than truth values.

mod cells;
mod criteria;
mod finance;
mod functions;
mod lookup;
mod matrix;
mod parser;
mod text;
pub mod value_format;

use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use folio_core::sheet::{
    Cell, CellRange, CellValue, Comparison, MAX_COLUMNS, MAX_ROWS, Sheet, TablePart, Workbook,
};

pub use cells::{Key, Missing, calculate};
use criteria::List;
use functions::Total;
use parser::{Expr, Name, Operator, Reference, TableReference};

/// Why a formula has no result, for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported(pub String);

/// Result of a formula or a part of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// The value of an empty cell.
    Blank,
    /// A number.
    Number(f64),
    /// Text.
    Text(Arc<str>),
    /// A truth value.
    Bool(bool),
    /// An error, such as `#N/A`.
    Error(String),
}

impl Value {
    fn error(code: &str) -> Self {
        Self::Error(code.to_owned())
    }

    /// Fails if a number was needed and the text could be one for Excel.
    fn check(&self) -> Result<(), Unsupported> {
        match self {
            Self::Error(code) if code == text::UNSURE => {
                Err(Unsupported("text that could be a date".into()))
            }
            _ => Ok(()),
        }
    }

    /// The value as the content of a cell.
    pub fn into_cell(self) -> CellValue {
        match self {
            Self::Blank => CellValue::Empty,
            Self::Number(value) => CellValue::Number(value),
            Self::Text(text) => CellValue::Text(text),
            Self::Bool(value) => CellValue::Bool(value),
            Self::Error(code) => CellValue::Error(code),
        }
    }

    /// The value of a cell. A formula without a stored result has none.
    pub fn of(cell: Option<&Cell>) -> Result<Self, Unsupported> {
        let Some(cell) = cell else {
            return Ok(Self::Blank);
        };
        Ok(match &cell.value {
            CellValue::Empty if cell.formula.is_some() => {
                return Err(Unsupported("cells without a stored result".into()));
            }
            CellValue::Empty => Self::Blank,
            CellValue::Number(value) => Self::Number(*value),
            CellValue::Bool(value) => Self::Bool(*value),
            CellValue::Error(code) => Self::Error(code.clone()),
            CellValue::Text(text) => Self::Text(text.clone()),
            CellValue::Rich(runs) => {
                let text: String = runs.iter().map(|(_, text)| text.as_str()).collect();
                Self::Text(text.into())
            }
        })
    }

    fn number(&self) -> Result<f64, Self> {
        match self {
            Self::Blank => Ok(0.0),
            Self::Number(value) => Ok(*value),
            Self::Bool(value) => Ok(f64::from(u8::from(*value))),
            Self::Text(text) => text::read_number(text),
            Self::Error(_) => Err(self.clone()),
        }
    }

    /// The truth value, or the error that prevents one.
    pub fn truth(&self) -> Result<bool, Self> {
        match self {
            Self::Text(text) if text.eq_ignore_ascii_case("true") => Ok(true),
            Self::Text(text) if text.eq_ignore_ascii_case("false") => Ok(false),
            Self::Text(_) => Err(Self::error("#VALUE!")),
            other => Ok(other.number()? != 0.0),
        }
    }

    /// The value as text, or the error that prevents it.
    pub fn text(&self) -> Result<String, Self> {
        match self {
            Self::Blank => Ok(String::new()),
            Self::Number(value) => Ok(shown(*value)),
            Self::Text(text) => Ok(text.to_string()),
            Self::Bool(value) => Ok(if *value { "TRUE" } else { "FALSE" }.into()),
            Self::Error(_) => Err(self.clone()),
        }
    }

    /// Compares two values as the operators of formulas do. Upper and lower
    /// case are equal. Errors compare with nothing.
    pub fn compare(&self, other: &Self) -> Result<Ordering, Self> {
        use Value::*;
        let rank = |value: &Self| match value {
            Blank | Number(_) => 0,
            Text(_) => 1,
            Bool(_) => 2,
            Error(_) => 3,
        };
        Ok(match (self, other) {
            (Error(_), _) => return Err(self.clone()),
            (_, Error(_)) => return Err(other.clone()),
            (Blank, Text(_)) => Text("".into()).compare(other)?,
            (Text(_), Blank) => self.compare(&Text("".into()))?,
            (Blank, Bool(_)) => false.cmp(&other.truth()?),
            (Bool(_), Blank) => self.truth()?.cmp(&false),
            (Text(a), Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (Bool(a), Bool(b)) => a.cmp(b),
            (Blank | Number(_), Blank | Number(_)) => {
                let (a, b) = (self.number()?, other.number()?);
                match is_near(a, b) {
                    true => Ordering::Equal,
                    false => a.total_cmp(&b),
                }
            }
            _ => rank(self).cmp(&rank(other)),
        })
    }

    /// Whether two values compare in a certain way.
    pub fn is(&self, comparison: Comparison, other: &Self) -> Result<bool, Self> {
        let order = self.compare(other)?;
        Ok(match comparison {
            Comparison::Equal => order.is_eq(),
            Comparison::NotEqual => order.is_ne(),
            Comparison::Less => order.is_lt(),
            Comparison::LessOrEqual => order.is_le(),
            Comparison::Greater => order.is_gt(),
            Comparison::GreaterOrEqual => order.is_ge(),
        })
    }
}

/// Whether two numbers only differ by what calculations with them add.
fn is_near(a: f64, b: f64) -> bool {
    // Whole numbers of this size have no noise.
    if a.fract() == 0.0 && b.fract() == 0.0 && a.abs().max(b.abs()) < 9e15 {
        return a == b;
    }
    a == b || (a - b).abs() < a.abs().max(b.abs()) * 1e-15 * 4.0
}

/// A number with 15 digits, as in cells without a format.
fn shown(value: f64) -> String {
    value_format::rounded(value, value_format::MAX_DIGITS)
}

/// A formula that has been read.
#[derive(Clone, Debug)]
pub struct Formula(Expr);

impl Formula {
    /// Reads a formula without the equals sign before it.
    pub fn parse(text: &str) -> Result<Self, Unsupported> {
        parser::parse(text).map(Self)
    }
}

/// Where a formula is evaluated.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    /// Row and column of the cell that the formula was written for.
    pub origin: [u32; 2],
    /// Row and column of the cell that it is evaluated for, by which relative
    /// references move.
    pub at: [u32; 2],
}

/// Cells that the formulas of one sheet can read before evaluation ends. This
/// limits the time that a hostile workbook takes.
const MAX_READS: u64 = 100_000_000;

/// Values inside of each other, including those behind names, that are
/// evaluated.
const MAX_DEPTH: usize = 200;

/// What the use of a name counts for in cells.
const NAME_READS: u64 = 100;

/// Evaluates formulas of a sheet.
pub struct Calculator<'b> {
    book: &'b Workbook,
    sheet: &'b Sheet,
    /// Position of the sheet with the formula, or `usize::MAX` for `sheet` if it
    /// is not in the workbook.
    current: usize,
    /// Formulas without a result, by the cells that show it, and the results
    /// so far.
    pending: HashMap<Key, usize>,
    results: HashMap<Key, Result<Value, Unsupported>>,
    /// Cells whose results the last formula needed first.
    missing: Vec<Key>,
    /// Whether areas mean all of their cells.
    is_array: bool,
    /// Areas that many cells ask for: totals, values and places of texts.
    totals: HashMap<Area, Total>,
    lists: HashMap<Area, List>,
    texts: HashMap<Area, HashMap<String, u64>>,
    /// Number of values in lists.
    kept: usize,
    /// Formulas of names that have been read.
    names: HashMap<(Option<usize>, String), Result<Rc<Expr>, Unsupported>>,
    /// Number of values inside of each other that are being evaluated.
    depth: usize,
    reads: u64,
}

/// An area and the position of its sheet.
type Area = (usize, CellRange);

impl<'b> Calculator<'b> {
    /// Evaluates formulas on one of the sheets of a workbook.
    pub fn new(book: &'b Workbook, sheet: &'b Sheet) -> Self {
        Self {
            book,
            sheet,
            current: book
                .sheets
                .iter()
                .position(|own| std::ptr::eq(own, sheet))
                .unwrap_or(usize::MAX),
            pending: HashMap::new(),
            results: HashMap::new(),
            missing: Vec::new(),
            is_array: false,
            totals: HashMap::new(),
            lists: HashMap::new(),
            texts: HashMap::new(),
            kept: 0,
            names: HashMap::new(),
            depth: 0,
            reads: 0,
        }
    }

    /// Evaluates a formula for a cell.
    pub fn evaluate(&mut self, formula: &Formula, place: Place) -> Result<Value, Unsupported> {
        self.value(&formula.0, place)
    }

    fn sheet(&self, index: usize) -> &'b Sheet {
        self.book.sheets.get(index).unwrap_or(self.sheet)
    }

    /// The value of a cell, if it is known by now.
    fn content(&mut self, sheet: usize, row: u32, column: u32) -> Result<Value, Unsupported> {
        let cell = self.sheet(sheet).cells.get(&(row, column));
        self.known((sheet, row, column), cell)
    }

    fn known(&mut self, key: Key, cell: Option<&Cell>) -> Result<Value, Unsupported> {
        if !self.pending.is_empty() && cell.is_none_or(|cell| cell.value == CellValue::Empty) {
            // These take longer than others.
            self.read(2)?;
            if let Some(result) = self.results.get(&key) {
                return result.clone();
            }
            if self.pending.contains_key(&key) {
                self.missing.push(key);
                return Err(Unsupported("cells without a stored result".into()));
            }
        }
        if let Some(CellValue::Rich(runs)) = cell.map(|cell| &cell.value) {
            // Those are not shared with the cell.
            let length: usize = runs.iter().map(|(_, text)| text.len()).sum();
            self.read(length as u64 / 4)?;
        }
        Value::of(cell)
    }

    fn read(&mut self, count: u64) -> Result<(), Unsupported> {
        self.reads += count;
        match self.reads > MAX_READS {
            true => Err(Unsupported("too many cells".into())),
            false => Ok(()),
        }
    }

    /// The position of a sheet with a name.
    fn find(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        let mut sheets = self.book.sheets.iter();
        sheets.position(|sheet| sheet.name.to_lowercase() == name)
    }

    /// The area behind an expression, or the error that prevents one. `None`
    /// if the expression has a value of its own.
    fn target(
        &mut self,
        expr: &Expr,
        place: Place,
    ) -> Result<Option<Result<Area, Value>>, Unsupported> {
        Ok(match expr {
            Expr::Reference(reference) => Some(self.area(reference, place)),
            Expr::Table(reference) => Some(self.table(reference, place)?),
            Expr::Name(name) => {
                self.named(name, place, |own, expr, place| own.target(expr, place))?
            }
            Expr::Call(name, arguments) => self.nested(|own| own.moved(name, arguments, place))?,
            _ => None,
        })
    }

    /// Does something with the formula of a name.
    fn named<T>(
        &mut self,
        name: &Name,
        place: Place,
        action: impl FnOnce(&mut Self, &Expr, Place) -> Result<T, Unsupported>,
    ) -> Result<T, Unsupported> {
        let unknown = || Unsupported(format!("\"{}\"", name.name));
        let sheet = match &name.sheet {
            Some(sheet) => Some(self.find(sheet).ok_or_else(unknown)?),
            None => Some(self.current),
        };
        let lower = name.name.to_lowercase();
        // Names of the sheet come before those of the workbook.
        let mut keys = [(sheet, lower.clone()), (None, lower)].into_iter();
        let names = &self.book.names;
        let (key, text) = keys
            .find_map(|key| names.get(&key).map(|text| (key, text)))
            .ok_or_else(unknown)?;
        let read = self.names.entry(key);
        let expr = read.or_insert_with(|| parser::parse(text).map(Rc::new));
        let expr = expr.clone()?;
        self.read(NAME_READS)?;
        // Relative references in names start at the first cell.
        let place = Place {
            origin: [0, 0],
            at: place.at,
        };
        self.nested(|own| action(own, &expr, place))
    }

    fn nested<T>(
        &mut self,
        action: impl FnOnce(&mut Self) -> Result<T, Unsupported>,
    ) -> Result<T, Unsupported> {
        if self.depth >= MAX_DEPTH {
            return Err(Unsupported("deeply nested parts".into()));
        }
        self.depth += 1;
        let out = action(self);
        self.depth -= 1;
        out
    }

    /// The area that a reference to a table means.
    fn table(
        &self,
        reference: &TableReference,
        place: Place,
    ) -> Result<Result<Area, Value>, Unsupported> {
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        let sheets = self.book.sheets.iter().enumerate();
        let mut tables = sheets.flat_map(|(i, sheet)| sheet.tables.iter().map(move |t| (i, t)));
        let found = tables.find(|(_, table)| same(&table.name, &reference.table));
        let unknown = || Unsupported(format!("the table \"{}\"", reference.table));
        let (sheet, table) = found.ok_or_else(unknown)?;
        let missing = Ok(Err(Value::error("#REF!")));
        let mut out = table.range;
        if let Some(columns) = &reference.columns {
            let index = |name: &String| {
                let mut own = table.columns.iter();
                own.position(|column| same(column, name)).map(|i| i as u32)
            };
            let (Some(first), Some(last)) = (index(&columns[0]), index(&columns[1])) else {
                return missing;
            };
            out.left = table.range.left + first.min(last);
            out.right = table.range.left + first.max(last);
        }
        let has = |part| table.shown.contains(&part);
        let CellRange { top, bottom, .. } = table.range;
        let data = (
            top + u32::from(has(TablePart::HeaderRow)),
            bottom.saturating_sub(u32::from(has(TablePart::TotalRow))),
        );
        let mut rows: Option<(u32, u32)> = None;
        let usual = [String::from("#Data")];
        let parts = match reference.parts.is_empty() {
            true => &usual[..],
            false => &reference.parts[..],
        };
        for part in parts {
            let (first, last) = match part.to_lowercase().as_str() {
                "#all" => (top, bottom),
                "#data" => data,
                "#headers" if has(TablePart::HeaderRow) => (top, top),
                "#totals" if has(TablePart::TotalRow) => (bottom, bottom),
                "#headers" | "#totals" => return missing,
                "#this row" => match (data.0..=data.1).contains(&place.at[0]) {
                    true => (place.at[0], place.at[0]),
                    false => return Ok(Err(Value::error("#VALUE!"))),
                },
                _ => return Err(Unsupported(format!("\"{part}\""))),
            };
            rows = Some(rows.map_or((first, last), |(a, b)| (a.min(first), b.max(last))));
        }
        let (first, last) = rows.unwrap_or(data);
        if first > last || last > bottom {
            return missing;
        }
        (out.top, out.bottom) = (first, last);
        Ok(Ok((sheet, out)))
    }

    /// The area that a reference means, unless its sheet does not exist.
    fn area(&self, reference: &Reference, place: Place) -> Result<Area, Value> {
        let sheet = match &reference.sheet {
            None => self.current,
            Some(name) => self.find(name).ok_or_else(|| Value::error("#REF!"))?,
        };
        let limits = [MAX_ROWS, MAX_COLUMNS];
        let moved = |corner: [parser::Index; 2]| {
            let mut out = [0; 2];
            for (i, index) in corner.into_iter().enumerate() {
                let mut value = i64::from(index.value);
                if !index.is_absolute {
                    value += i64::from(place.at[i]) - i64::from(place.origin[i]);
                }
                // Beyond the last cell comes the first one. Names need that to
                // mean the cells above and at the left.
                out[i] = value.rem_euclid(limits[i].into()) as u32;
            }
            out
        };
        let ([a, b], [c, d]) = (moved(reference.first), moved(reference.last));
        let range = CellRange {
            left: b.min(d),
            top: a.min(c),
            right: b.max(d),
            bottom: a.max(c),
        };
        Ok((sheet, range))
    }

    /// Calls a function with row, column and value of every cell of an area that
    /// exists.
    fn visit(
        &mut self,
        (sheet, range): Area,
        mut each: impl FnMut(u32, u32, Value),
    ) -> Result<(), Unsupported> {
        // One failure is enough, but all missing results should be known.
        let mut failure = None;
        let mut take =
            |own: &mut Self, row, column, cell| match own.known((sheet, row, column), cell) {
                Ok(value) => each(row, column, value),
                Err(reason) => failure = Some(reason),
            };
        let cells = &self.sheet(sheet).cells;
        let rows = u64::from(range.bottom - range.top) + 1;
        if rows <= cells.len() as u64 {
            for row in range.top..=range.bottom {
                let own = cells.range((row, range.left)..=(row, range.right));
                let mut count = 1;
                for ((row, column), cell) in own {
                    take(self, *row, *column, Some(cell));
                    count += 1;
                }
                self.read(count)?;
            }
        } else {
            self.read(cells.len() as u64)?;
            for ((row, column), cell) in cells {
                if range.contains(*row, *column) {
                    take(self, *row, *column, Some(cell));
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    fn value(&mut self, expr: &Expr, place: Place) -> Result<Value, Unsupported> {
        // Long sums are nested at the left.
        let mut first = expr;
        let mut rest = Vec::new();
        while let Expr::Binary(operator, a, b) = first {
            rest.push((*operator, b));
            first = a;
        }
        let mut out = self.nested(|own| own.single(first, place))?;
        for (operator, b) in rest.into_iter().rev() {
            let b = self.nested(|own| own.value(b, place))?;
            out = binary(operator, &out, &b).unwrap_or_else(|error| error);
            out.check()?;
        }
        Ok(out)
    }

    /// The value of an expression without an operator between two others.
    fn single(&mut self, expr: &Expr, place: Place) -> Result<Value, Unsupported> {
        // Formulas can be large without any cell.
        self.read(1)?;
        let is_moved = matches!(expr, Expr::Call(name, _) if matches!(name.as_str(), "INDEX" | "OFFSET" | "INDIRECT"));
        let out = match expr {
            Expr::Value(value) => value.clone(),
            Expr::Omitted => Value::Blank,
            Expr::Array(matrix) => matrix.at(0, 0),
            Expr::Call(name, arguments) if !is_moved => self.call(name, arguments, place)?,
            Expr::Reference(_) | Expr::Name(_) | Expr::Table(_) | Expr::Call(..) => {
                match self.target(expr, place)? {
                    None => match expr {
                        Expr::Call(name, arguments) => self.call(name, arguments, place)?,
                        Expr::Name(name) => {
                            self.named(name, place, |own, expr, place| own.value(expr, place))?
                        }
                        _ => Value::error("#REF!"),
                    },
                    Some(Err(error)) => error,
                    Some(Ok((sheet, range))) => {
                        // An area stands for its cell in the same row or column.
                        let [row, column] = place.at;
                        let row = if range.top == range.bottom {
                            range.top
                        } else {
                            row
                        };
                        let column = if range.left == range.right {
                            range.left
                        } else {
                            column
                        };
                        self.read(1)?;
                        match range.contains(row, column) {
                            true => self.content(sheet, row, column)?,
                            false => Value::error("#VALUE!"),
                        }
                    }
                }
            }
            Expr::Negative(inner) => number(self.value(inner, place)?.number().map(|v| -v)),
            Expr::Percent(inner) => number(self.value(inner, place)?.number().map(|v| v / 100.0)),
            Expr::Binary(..) => self.value(expr, place)?,
        };
        out.check()?;
        Ok(out)
    }
}

/// A number, unless calculating it failed.
fn number(result: Result<f64, Value>) -> Value {
    match result {
        // There is no negative zero.
        Ok(value) if value.is_finite() => Value::Number(value + 0.0),
        Ok(_) => Value::error("#NUM!"),
        Err(error) => error,
    }
}

fn binary(operator: Operator, a: &Value, b: &Value) -> Result<Value, Value> {
    match operator {
        Operator::Compare(comparison) => return a.is(comparison, b).map(Value::Bool),
        Operator::Join => return text::text(a.text()? + &b.text()?),
        _ => {}
    }
    let (a, b) = (a.number()?, b.number()?);
    let result = match operator {
        // What is left of numbers that only differ by noise is nothing.
        Operator::Add if is_near(a, -b) => 0.0,
        Operator::Subtract if is_near(a, b) => 0.0,
        Operator::Add => a + b,
        Operator::Subtract => a - b,
        Operator::Multiply => a * b,
        Operator::Divide if b == 0.0 => return Err(Value::error("#DIV/0!")),
        Operator::Divide => a / b,
        _ if a == 0.0 && b == 0.0 => return Err(Value::error("#NUM!")),
        _ if a == 0.0 && b < 0.0 => return Err(Value::error("#DIV/0!")),
        _ => a.powf(b),
    };
    Ok(number(Ok(result)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "a failed setup fails the test")]
mod tests {
    use folio_core::calendar::Moment;
    use folio_core::sheet::Table;

    use super::*;

    /// A sheet "Data" with numbers in A1 to A4, other values in column B, and
    /// a second sheet with 7 in A1.
    fn book() -> Workbook {
        let cell = |value| Cell {
            value,
            ..Default::default()
        };
        let text = |text: &str| cell(CellValue::Text(text.into()));
        let mut data = Sheet {
            name: "Data".into(),
            ..Default::default()
        };
        for (row, value) in [3.0, -1.5, 0.0, 10.0].into_iter().enumerate() {
            data.cells
                .insert((row as u32, 0), cell(CellValue::Number(value)));
        }
        let others = [
            text("Yes"),
            text(" two  words "),
            cell(CellValue::Bool(true)),
            cell(CellValue::Error("#N/A".into())),
            text("12"),
        ];
        for (row, value) in others.into_iter().enumerate() {
            data.cells.insert((row as u32, 1), value);
        }
        data.cells.insert(
            (0, 2),
            Cell {
                formula: Some("A1".into()),
                ..Default::default()
            },
        );
        let mut other = Sheet {
            name: "It's 2".into(),
            ..Default::default()
        };
        other.cells.insert((0, 0), cell(CellValue::Number(7.0)));
        // A table in A1 to B5 with headers and a total row.
        data.tables.push(Table {
            name: "Deals".into(),
            columns: vec!["Total [$]".into(), "Note".into()],
            range: CellRange {
                left: 0,
                top: 0,
                right: 1,
                bottom: 4,
            },
            style: Default::default(),
            shown: vec![TablePart::HeaderRow, TablePart::TotalRow],
        });
        let names = [
            (None, "all", "Data!$A$1:$A$4"),
            (None, "limit", "SUM(All)*2"),
            (Some(1), "limit", "0"),
            (None, "beside", "Data!B1"),
            (None, "income", "SUM(Deals[Total '[$']])"),
            (None, "endless", "1+Endless"),
        ];
        let names = names.map(|(sheet, name, text)| ((sheet, name.into()), text.into()));
        Workbook {
            sheets: vec![data, other],
            names: names.into(),
            now: Moment::parse("2024-02-29T18:00"),
            ..Default::default()
        }
    }

    fn evaluate(formula: &str, place: Place) -> Result<Value, Unsupported> {
        let book = book();
        Calculator::new(&book, &book.sheets[0]).evaluate(&Formula::parse(formula)?, place)
    }

    const HERE: Place = Place {
        origin: [0, 0],
        at: [0, 0],
    };

    #[test]
    fn results_are_those_of_excel() {
        for (formula, expected) in [
            // Operators from strong to weak, with the minus sign first of all.
            ("-2^2", "4"),
            ("2-3-4", "-5"),
            ("2+3*4^2/8", "8"),
            ("50%*8", "4"),
            ("1&2+3", "15"),
            ("1+1=2", "TRUE"),
            ("0.1+0.2=0.3", "TRUE"),
            ("1/3", "0.333333333333333"),
            // Text is more than numbers, and truth values are more than text.
            ("\"a\">99", "TRUE"),
            ("\"A\"=\"a\"", "TRUE"),
            ("TRUE>\"z\"", "TRUE"),
            ("\"3\"+1", "4"),
            ("\"x\"+1", "#VALUE!"),
            ("1/0", "#DIV/0!"),
            ("\"say \"\"hi\"\"\"", "say \"hi\""),
            // Empty cells are zero and no text at the same time.
            ("D9=0", "TRUE"),
            ("D9=\"\"", "TRUE"),
            ("ISBLANK(D9)", "TRUE"),
            // Areas count numbers in cells, not texts that look like them.
            ("SUM(A1:A4,\"2\")", "13.5"),
            ("SUM(B1:B3,B5)", "0"),
            ("SUM(B:B)", "#N/A"),
            ("AVERAGE($A$1:$A$4)", "2.875"),
            ("MIN(A:A)*1.1", "-1.65"),
            ("MAX(2:2)", "-1.5"),
            ("COUNT(B1:B5)", "0"),
            ("COUNTA(A1:B9)", "9"),
            ("COUNTIF(A1:A9,\">=0\")", "3"),
            ("COUNTIF(B1:B9,\"yes\")", "1"),
            ("COUNTIF(A1:B9,\"<>3\")", "17"),
            ("'It''s 2'!A1+data!A4", "17"),
            ("Missing!A1", "#REF!"),
            ("#REF!=TRUE", "#REF!"),
            // Only the chosen branch counts.
            ("IF(A1>2,\"big\",1/0)", "big"),
            ("IF(FALSE(),1)", "FALSE"),
            ("IFERROR(B4,\"none\")", "none"),
            ("AND(A1:B3)", "FALSE"),
            ("AND(A1:A2,B1:B3)", "TRUE"),
            ("OR(B1:B2)", "#VALUE!"),
            ("ISNA(B4)", "TRUE"),
            ("ISERR(B4)", "FALSE"),
            ("LEN(TRIM(B2))", "9"),
            ("LEFT(B1,2)&RIGHT(B1)&MID(B1,2,9)", "Yeses"),
            ("SEARCH(\"E\",B1)", "2"),
            ("FIND(\"E\",B1)", "#VALUE!"),
            ("MOD(-7,3)", "2"),
            ("INT(-1.5)", "-2"),
            ("ROUND(-2.5,0)", "-3"),
            ("ROUND(1.005,2)", "1.01"),
            ("ISEVEN(-3)", "FALSE"),
            // 2024-02-29 is day 45351, a Thursday.
            ("DATE(2024,2,29)", "45351"),
            ("WEEKDAY(45351)", "5"),
            ("WEEKDAY(45351,2)", "4"),
            ("EDATE(DATE(2024,1,31),1)", "45351"),
            ("MONTH(45351.9)", "2"),
            ("NOW()-TODAY()", "0.75"),
            ("FLOOR(NOW(),1)=DATE(2024,2,29)", "TRUE"),
            ("FLOOR(-2.5,2)", "-4"),
            ("FLOOR(2.5,-2)", "#NUM!"),
            // Excel's calendar starts with a day 0 in January 1900, which is
            // the date of an empty cell, and has a leap day in that year.
            ("YEAR(D9)&\"-\"&MONTH(D9)&\"-\"&DAY(D9)", "1900-1-0"),
            ("DATE(1900,2,29)&\"-\"&DATE(1900,3,1)", "60-61"),
            ("EOMONTH(1,0)", "31"),
            // 2023-01-01 was a Sunday, in the last week of 2022.
            ("WEEKNUM(44927)&WEEKNUM(44927,21)&WEEKNUM(44928,2)", "1522"),
            ("WEEKDAY(44927,11)&WEEKDAY(44927,16)", "72"),
            ("DATEDIF(DATE(2011,1,31),DATE(2011,3,1),\"md\")", "-2"),
            ("DAYS360(DATE(2011,2,28),DATE(2011,3,31))", "30"),
            // Only the second is rounded.
            ("HOUR(0.4583287)&\":\"&MINUTE(0.4583287)", "10:59"),
            ("DATEVALUE(\"1-May-2026\")=DATE(2026,5,1)", "TRUE"),
            ("VALUE(\"May 1, 2026\")=DATEVALUE(\"5/1/26\")", "TRUE"),
            ("DATEVALUE(\"10\")", "#VALUE!"),
            // Large whole numbers are exact.
            ("842020700000001=842020700000002", "FALSE"),
            ("MOD(5310866044487,128)", "71"),
            ("ROUNDDOWN(726498.789999828,2)", "726498.78"),
            ("INT(0.7/0.1)", "7"),
            ("STDEV(1E+18,1E+18,1E+18)", "0"),
            // Values in braces make a list of results.
            ("SUM(LARGE(A1:A4,{1,2}))", "13"),
            ("SUM(COUNTIF(B1:B5,{\"yes\",\"12\"}))", "2"),
            ("SUMPRODUCT((A1:A4>0)*A1:A4)", "13"),
            ("SUMPRODUCT(A1:A4>0,A1:A4)", "0"),
            // Searches: exact, in order, and with patterns.
            ("VLOOKUP(\"y*\",B1:B5,1,FALSE)", "Yes"),
            ("MATCH(5,{1,3,7})", "2"),
            ("MATCH(1E+300,A1:A4)", "4"),
            ("INDEX(A1:B5,1,2)&INDEX(A1:A4,4)", "Yes10"),
            ("SUM(OFFSET(A1,1,0,3))", "8.5"),
            ("SUM(INDIRECT(\"A\"&2&\":A4\"))", "8.5"),
            ("XLOOKUP(4,A1:A4,A1:A4,\"none\",1)", "10"),
            ("SUMIFS(A1:A4,A1:A4,\">-1\",A1:A4,\"<>10\")", "3"),
            ("COUNTIF(B1:B9,\"*o*\")&COUNTIF(B1:B9,\"???\")", "11"),
            ("SUBTOTAL(9,A1:A4)&SUBTOTAL(102,A1:A4)", "11.54"),
            ("IFS(FALSE,1,TRUE,2)&SWITCH(2,1,\"a\",2,\"b\")", "2b"),
            (
                "TEXT(1234.5,\"#,##0.00\")&TEXT(45351,\" mmm d\")",
                "1,234.50 Feb 29",
            ),
            ("TEXTJOIN(\"-\",TRUE,\"a\",D9,\"b\")", "a-b"),
            (
                "SUBSTITUTE(\"a-b-c\",\"-\",\"+\",2)&PROPER(\"o'neil\")",
                "a-b+cO'Neil",
            ),
            // A loan of 1000 for a year at 1% a month.
            ("ROUND(PMT(0.01,12,1000),2)", "-88.85"),
            ("ROUND(RATE(12,-88.84878868,1000),6)", "0.01"),
            ("ROUND(PMT(1E-16,10,1000),6)", "-100"),
            ("ROUND(IRR({-100,60,60}),4)", "0.1307"),
            (
                "CEILING.MATH(-2.5,2)&FLOOR.MATH(-2.5,2)&CEILING.MATH(-2.5,2,1)",
                "-2-4-4",
            ),
            ("ADDRESS(3,28)&ADDRESS(3,28,4)", "$AB$3AB3"),
            ("MONTH(59)&\"-\"&DAY(59)", "2-28"),
            ("MONTH(60)&\"-\"&DAY(60)", "2-29"),
            ("MONTH(61)&\"-\"&DAY(61)", "3-1"),
            // The name of a sheet comes before that of the workbook.
            ("Limit+1", "24"),
            ("'It''s 2'!limit", "0"),
            ("COUNTIF(all,\">0\")", "2"),
            ("Beside", "Yes"),
            // The first and the last row of the table are no data.
            ("Income", "8.5"),
            ("SUM(Deals[[#All],[Total '[$']]])", "11.5"),
            ("COUNTA(Deals[])", "6"),
            ("COUNTA(deals[[Total '[$']]:[Note]])", "6"),
            ("COUNTA(Deals[[#Headers],[#Data],[Note]])", "4"),
            ("Deals[[#Totals],[Note]]", "12"),
            ("Deals[Other]", "#REF!"),
            // The first row is not one with data.
            ("Deals[@Note]", "#VALUE!"),
        ] {
            let value = evaluate(formula, HERE).unwrap();
            let shown = match &value {
                Value::Error(code) => code.clone(),
                other => other.text().unwrap(),
            };
            assert_eq!(shown, expected, "{formula}");
        }
    }

    #[test]
    fn cells_are_calculated_in_the_order_in_which_they_need_each_other() {
        let mut book = book();
        let area = |left, top, right, bottom| CellRange {
            left,
            top,
            right,
            bottom,
        };
        let mut missing = Vec::new();
        let mut add = |row, column, text: &str, origin, area| {
            missing.push(Missing {
                cell: (0, row, column),
                text: text.into(),
                origin,
                area,
            });
        };
        // The chain in column F ends at its last cell, whose formula has 1 in
        // it. All others share that of the first one.
        for row in 0..50_000 {
            add(row, 5, "F2+1", [0, 5], None);
        }
        add(50_000, 5, "1", [50_000, 5], None);
        // An array formula, and a sum of its results.
        add(0, 6, "A1:A2*{1,2}", [0, 6], Some(area(6, 0, 7, 1)));
        add(2, 6, "SUM(G1:H2)", [2, 6], None);
        // Two cells that need each other, one that needs them, and one that
        // does not get that far.
        add(3, 6, "G5", [3, 6], None);
        add(4, 6, "G4", [4, 6], None);
        add(5, 6, "IFERROR(G4,1)", [5, 6], None);
        add(6, 6, "IF(TRUE,2,G4)", [6, 6], None);
        add(7, 6, "MADEUP(1)", [7, 6], None);
        add(8, 6, "D9", [8, 6], None);
        for own in &missing {
            for key in own.area.map_or(vec![own.cell], |_| {
                vec![(0, 0, 6), (0, 0, 7), (0, 1, 6), (0, 1, 7)]
            }) {
                let cells = &mut book.sheets[0].cells;
                cells.insert((key.1, key.2), Cell::default());
            }
        }
        let results = calculate(&book, &missing);
        let number = |row, column| match &results[&(0, row, column)] {
            Ok(Value::Number(value)) => Some(*value),
            _ => None,
        };
        assert_eq!(number(0, 5), Some(50_001.0));
        let array = [(0, 6), (0, 7), (1, 6), (1, 7)].map(|(row, column)| number(row, column));
        assert_eq!(array, [3.0, 6.0, -1.5, -3.0].map(Some));
        assert_eq!(number(2, 6), Some(4.5));
        let unknown = [3, 4, 5, 7].map(|row| results[&(0, row, 6)].is_err());
        assert_eq!(unknown, [true; 4]);
        assert_eq!(number(6, 6), Some(2.0));
        // The value of an empty cell is zero in another one.
        assert_eq!(number(8, 6), Some(0.0));
    }

    #[test]
    fn relative_references_move_with_the_cell() {
        let place = Place {
            origin: [1, 1],
            at: [3, 1],
        };
        let shown = |formula| evaluate(formula, place).unwrap().text().unwrap();
        assert_eq!(shown("A2"), "10");
        assert_eq!(shown("A$2"), "-1.5");
        assert_eq!(shown("SUM(A$1:A2)"), "11.5");
        assert_eq!(shown("ROW()*10+COLUMN()"), "42");
        // Those in names start at the first cell, not at that of the formula.
        assert_eq!(evaluate("Beside", place), Ok(Value::Blank));
        assert_eq!(shown("Deals[[#This Row],[Total '[$']]]"), "10");
        let back = Place {
            origin: [3, 0],
            at: [0, 0],
        };
        // The cell above the first one is the last one.
        assert_eq!(evaluate("A2", back), Ok(Value::Blank));
        assert_eq!(evaluate("A4", back), Ok(Value::Number(3.0)));
    }

    #[test]
    fn the_present_is_only_known_from_outside() {
        let mut book = book();
        let today = || {
            let formula = Formula::parse("TODAY()").unwrap();
            Calculator::new(&book, &book.sheets[0]).evaluate(&formula, HERE)
        };
        assert_eq!(today(), Ok(Value::Number(45_351.0)));
        book.date_1904 = true;
        let mut calculator = Calculator::new(&book, &book.sheets[0]);
        let formula = Formula::parse("TODAY()=DATE(2024,2,29)").unwrap();
        assert_eq!(calculator.evaluate(&formula, HERE), Ok(Value::Bool(true)));
        book.now = None;
        let mut calculator = Calculator::new(&book, &book.sheets[0]);
        assert!(calculator.evaluate(&formula, HERE).is_err());
    }

    #[test]
    fn what_is_not_known_has_no_result() {
        for formula in [
            "NOW(1)",
            "Name",
            "Table1[Total]",
            "Deals[Total",
            "Deals[[Note]",
            "Endless",
            "{1,2;3}",
            "{A1}",
            "[1]Data!A1",
            // Excel would read these as dates of the present year or could.
            "VALUE(\"1/2\")",
            "IFERROR(\"Jan 5\"+1,0)",
            // The result depends on how Excel searches.
            "MATCH(3,{1,5,2,7})",
            "SUM(A1:A4*{1,2})",
            "RAND()",
            "A1:A2:A3",
            "A",
            "1+",
            "(1",
            // C1 has a formula whose result is not in the file.
            "C1+1",
            "SUM(C:C)",
        ] {
            assert!(evaluate(formula, HERE).is_err(), "{formula}");
        }
        assert!(evaluate(&"(".repeat(100_000), HERE).is_err());
        assert!(evaluate(&"1+".repeat(100_000), HERE).is_err());
        let long = format!("1{}", "+1".repeat(4_000));
        assert_eq!(evaluate(&long, HERE), Ok(Value::Number(4_001.0)));
        let deep = format!("{}1{}", "ABS(".repeat(60), ")".repeat(60));
        assert_eq!(evaluate(&deep, HERE), Ok(Value::Number(1.0)));
    }
}
