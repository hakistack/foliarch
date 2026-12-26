//! Reads formulas.

use foliarch_core::sheet::{Comparison, MAX_COLUMNS, MAX_ROWS};

use crate::matrix::Matrix;
use crate::{Unsupported, Value};

/// Parentheses and functions inside of each other that are read.
const MAX_DEPTH: usize = 64;
/// Length of a formula, which is the same in Excel.
const MAX_LENGTH: usize = 8_192;

/// A part of a formula.
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    Value(Value),
    /// An argument that was left out.
    Omitted,
    /// Values in braces.
    Array(Matrix),
    Reference(Reference),
    Name(Name),
    Table(TableReference),
    Negative(Box<Expr>),
    Percent(Box<Expr>),
    Binary(Operator, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

impl Expr {
    pub fn is_omitted(&self) -> bool {
        matches!(self, Self::Omitted)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Operator {
    Compare(Comparison),
    Join,
    Add,
    Subtract,
    Multiply,
    Divide,
    Power,
}

/// A cell or an area.
#[derive(Clone, Debug)]
pub(crate) struct Reference {
    /// Name of another sheet.
    pub sheet: Option<String>,
    /// Row and column of the first and the last corner.
    pub first: [Index; 2],
    pub last: [Index; 2],
}

/// A name that the workbook defines.
#[derive(Clone, Debug)]
pub(crate) struct Name {
    /// Name of the sheet that it belongs to.
    pub sheet: Option<String>,
    pub name: String,
}

/// Cells of a table.
#[derive(Clone, Debug, Default)]
pub(crate) struct TableReference {
    pub table: String,
    /// Rows such as `#Headers`; those with data if there are none.
    pub parts: Vec<String>,
    /// The first and the last column, or all.
    pub columns: Option<[String; 2]>,
}

/// A row or a column.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Index {
    pub value: u32,
    pub is_absolute: bool,
}

/// Operators from the weakest to the strongest.
const LEVELS: [&[(&str, Operator)]; 5] = [
    &[
        ("<>", Operator::Compare(Comparison::NotEqual)),
        ("<=", Operator::Compare(Comparison::LessOrEqual)),
        (">=", Operator::Compare(Comparison::GreaterOrEqual)),
        ("=", Operator::Compare(Comparison::Equal)),
        ("<", Operator::Compare(Comparison::Less)),
        (">", Operator::Compare(Comparison::Greater)),
    ],
    &[("&", Operator::Join)],
    &[("+", Operator::Add), ("-", Operator::Subtract)],
    &[("*", Operator::Multiply), ("/", Operator::Divide)],
    &[("^", Operator::Power)],
];

const ERRORS: [&str; 7] = [
    "#DIV/0!", "#N/A", "#NAME?", "#NULL!", "#NUM!", "#REF!", "#VALUE!",
];

pub(crate) fn parse(text: &str) -> Result<Expr, Unsupported> {
    if text.chars().nth(MAX_LENGTH).is_some() {
        return Err(Unsupported("a very long formula".into()));
    }
    let mut parser = Parser {
        rest: text.trim().trim_start_matches('='),
        depth: 0,
    };
    let expr = parser.level(0)?;
    match parser.rest.trim_start() {
        "" => Ok(expr),
        rest => Err(unreadable(rest)),
    }
}

fn unreadable(rest: &str) -> Unsupported {
    let start: String = rest.chars().take(20).collect();
    Unsupported(format!("\"{start}\""))
}

struct Parser<'t> {
    rest: &'t str,
    depth: usize,
}

impl<'t> Parser<'t> {
    fn accept(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn take(&mut self, is_part: impl Fn(char) -> bool) -> &'t str {
        let end = self.rest.find(|c| !is_part(c)).unwrap_or(self.rest.len());
        let (own, rest) = self.rest.split_at(end);
        self.rest = rest;
        own
    }

    fn level(&mut self, level: usize) -> Result<Expr, Unsupported> {
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.level(level + 1)?;
        while let Some((_, operator)) = operators.iter().find(|(text, _)| self.accept(text)) {
            let right = self.level(level + 1)?;
            left = Expr::Binary(*operator, left.into(), right.into());
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, Unsupported> {
        let mut is_negative = false;
        loop {
            if self.accept("-") {
                is_negative = !is_negative;
            } else if !self.accept("+") {
                break;
            }
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Unsupported("deeply nested parts".into()));
        }
        let mut expr = self.operand()?;
        self.depth -= 1;
        while self.accept("%") {
            expr = Expr::Percent(expr.into());
        }
        Ok(match is_negative {
            true => Expr::Negative(expr.into()),
            false => expr,
        })
    }

    fn operand(&mut self) -> Result<Expr, Unsupported> {
        self.rest = self.rest.trim_start();
        let start = self.rest;
        match start.chars().next() {
            Some('(') => {
                self.accept("(");
                let inner = self.level(0)?;
                match self.accept(")") {
                    true => Ok(inner),
                    false => Err(unreadable(start)),
                }
            }
            Some('"') => {
                let text = self.quoted('"').ok_or_else(|| unreadable(start))?;
                Ok(Expr::Value(Value::Text(text.into())))
            }
            Some('#') => {
                let error = ERRORS.into_iter().find(|error| self.accept(error));
                let error = error.ok_or_else(|| unreadable(start))?;
                Ok(Expr::Value(Value::error(error)))
            }
            Some('\'') => {
                let sheet = self.quoted('\'').ok_or_else(|| unreadable(start))?;
                match self.accept("!") {
                    true if sheet.contains('[') => Err(Unsupported("another workbook".into())),
                    true => self.reference(Some(sheet)),
                    false => Err(unreadable(start)),
                }
            }
            // Some programs leave out the apostrophes around such sheets.
            Some('0'..='9') if self.is_sheet() => self.name(),
            Some('0'..='9' | '.') => self.number(),
            Some('{') => self.array().ok_or_else(|| unreadable(start)),
            Some('[') => Err(Unsupported("another workbook".into())),
            _ => self.name(),
        }
    }

    /// Whether a name and an exclamation mark come next.
    fn is_sheet(&self) -> bool {
        let rest = self
            .rest
            .trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
        rest.starts_with('!')
    }

    /// Values such as `{1,2;3,4}`.
    fn array(&mut self) -> Option<Expr> {
        self.accept("{");
        let mut values = Vec::new();
        let mut rows = 1;
        loop {
            let value = match self.unary().ok()? {
                Expr::Value(value) => value,
                Expr::Negative(inner) => match *inner {
                    Expr::Value(Value::Number(value)) => Value::Number(-value),
                    _ => return None,
                },
                _ => return None,
            };
            values.push(value);
            if self.accept(",") {
                continue;
            }
            // All rows have the same length.
            if !values.len().is_multiple_of(rows) {
                return None;
            }
            if self.accept("}") {
                break;
            }
            if !self.accept(";") {
                return None;
            }
            rows += 1;
        }
        Some(Expr::Array(Matrix {
            rows,
            columns: values.len() / rows,
            values,
        }))
    }

    /// Text up to the next quotation mark that does not stand twice.
    fn quoted(&mut self, mark: char) -> Option<String> {
        let mut out = String::new();
        let mut rest = self.rest.strip_prefix(mark)?;
        loop {
            let (own, after) = rest.split_once(mark)?;
            out.push_str(own);
            match after.strip_prefix(mark) {
                Some(after) => {
                    out.push(mark);
                    rest = after;
                }
                None => {
                    self.rest = after;
                    return Some(out);
                }
            }
        }
    }

    fn number(&mut self) -> Result<Expr, Unsupported> {
        let start = self.rest;
        self.take(|c| c.is_ascii_digit() || c == '.');
        if self.rest.starts_with(':') {
            self.rest = start;
            return self.reference(None);
        }
        if let Some(exponent) = self.rest.strip_prefix(['E', 'e']) {
            let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
            if digits.starts_with(|c: char| c.is_ascii_digit()) {
                self.rest = digits;
                self.take(|c| c.is_ascii_digit());
            }
        }
        let own = &start[..start.len() - self.rest.len()];
        let number = own.parse().ok().filter(|v: &f64| v.is_finite());
        let number = number.ok_or_else(|| unreadable(start))?;
        Ok(Expr::Value(Value::Number(number)))
    }

    /// A function, a reference, a truth value or a sheet before a reference.
    fn name(&mut self) -> Result<Expr, Unsupported> {
        let start = self.rest;
        let name = self.take(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\'));
        if name.is_empty() {
            return Err(unreadable(start));
        }
        if self.rest.starts_with('(') {
            self.accept("(");
            let name = name.to_ascii_uppercase();
            let name = name.trim_start_matches("_XLFN.");
            let name = name.trim_start_matches("_XLWS.");
            // LibreOffice writes some functions with the names that it has for
            // them itself.
            let name = name.trim_start_matches("COM.SUN.STAR.SHEET.ADDIN.ANALYSIS.GET");
            return Ok(Expr::Call(name.to_owned(), self.arguments(start)?));
        }
        if self.accept("!") {
            return self.reference(Some(name.to_owned()));
        }
        for (text, value) in [("TRUE", true), ("FALSE", false)] {
            if name.eq_ignore_ascii_case(text) {
                return Ok(Expr::Value(Value::Bool(value)));
            }
        }
        if self.accept("[") {
            return self.table(name).ok_or_else(|| unreadable(start));
        }
        self.rest = start;
        self.reference(None)
    }

    /// The rest of a reference to a table, such as `Total]` or
    /// `[#Headers],[First]:[Last]]`.
    fn table(&mut self, name: &str) -> Option<Expr> {
        let mut out = TableReference {
            table: name.to_owned(),
            ..Default::default()
        };
        if self.accept("@") {
            out.parts.push("#This Row".into());
        }
        if self.accept("]") {
            return Some(Expr::Table(out));
        }
        let is_list = self.accept("[");
        loop {
            let (item, is_part) = self.item()?;
            if is_part {
                out.parts.push(item);
            } else {
                let last = match is_list && self.accept(":") {
                    true => self.accept("[").then(|| self.item())??.0,
                    false => item.clone(),
                };
                out.columns = Some([item, last]);
            }
            if !is_list || self.accept("]") {
                return Some(Expr::Table(out));
            }
            if !self.accept(",") || !self.accept("[") {
                return None;
            }
        }
    }

    /// Text up to `]`, and whether it stands for rows. An apostrophe comes
    /// before characters that have a meaning.
    fn item(&mut self) -> Option<(String, bool)> {
        let mut out = String::new();
        let is_part = self.rest.starts_with('#');
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                ']' => {
                    self.rest = &self.rest[at + 1..];
                    return Some((out, is_part));
                }
                '\'' => out.push(chars.next()?.1),
                _ => out.push(c),
            }
        }
        None
    }

    /// A name at a place where a reference could stand.
    fn defined(&mut self, sheet: Option<String>) -> Option<Expr> {
        let name = self.take(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?'));
        let is_name = name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '\\'));
        let is_whole = !self.rest.starts_with([':', '(', '[', '!', '$']);
        (is_name && is_whole).then(|| {
            Expr::Name(Name {
                sheet,
                name: name.to_owned(),
            })
        })
    }

    fn arguments(&mut self, start: &str) -> Result<Vec<Expr>, Unsupported> {
        let mut out = Vec::new();
        if self.accept(")") {
            return Ok(out);
        }
        loop {
            self.rest = self.rest.trim_start();
            out.push(match self.rest.starts_with([',', ')']) {
                true => Expr::Omitted,
                false => self.level(0)?,
            });
            if self.accept(")") {
                return Ok(out);
            }
            if !self.accept(",") {
                return Err(unreadable(start));
            }
        }
    }

    fn reference(&mut self, sheet: Option<String>) -> Result<Expr, Unsupported> {
        let start = self.rest;
        if self.accept("#REF!") {
            return Ok(Expr::Value(Value::error("#REF!")));
        }
        let reference = self.cells(sheet.clone());
        if let Some(reference) = reference {
            return Ok(Expr::Reference(reference));
        }
        self.rest = start;
        self.defined(sheet).ok_or_else(|| unreadable(start))
    }

    /// A cell or an area.
    fn cells(&mut self, sheet: Option<String>) -> Option<Reference> {
        let is_part = |c: char| c.is_ascii_alphanumeric() || c == '$';
        let first = corner(self.take(is_part))?;
        let mut last = first;
        let is_area = self.rest.starts_with(':');
        if is_area {
            self.accept(":");
            last = corner(self.take(is_part))?;
        }
        // A name, a call or a table can start like a reference.
        let is_whole = !self.rest.starts_with(|c: char| {
            c.is_alphanumeric() || matches!(c, '_' | '.' | '[' | '(' | '!' | ':')
        });
        let full = |index: Option<Index>, value: u32| {
            index.unwrap_or(Index {
                value,
                is_absolute: true,
            })
        };
        let pairs = [0, 1].map(|i| first[i].is_some() == last[i].is_some());
        let is_cell = first.iter().all(Option::is_some);
        if !is_whole || pairs != [true; 2] || !(is_cell || is_area) {
            return None;
        }
        Some(Reference {
            sheet,
            first: [full(first[0], 0), full(first[1], 0)],
            last: [full(last[0], MAX_ROWS - 1), full(last[1], MAX_COLUMNS - 1)],
        })
    }
}

/// Reads `$B7`, `B` or `$7` into row and column.
fn corner(text: &str) -> Option<[Option<Index>; 2]> {
    let mut rest = text;
    let mut part = |is_own: fn(&char) -> bool| {
        let (is_absolute, after) = match rest.strip_prefix('$') {
            Some(after) => (true, after),
            None => (false, rest),
        };
        let end = after.find(|c| !is_own(&c)).unwrap_or(after.len());
        if end == 0 {
            return None;
        }
        let own = &after[..end];
        rest = &after[end..];
        Some((own, is_absolute))
    };
    let column = part(char::is_ascii_alphabetic);
    let row = part(char::is_ascii_digit);
    if !rest.is_empty() || column.is_none() && row.is_none() {
        return None;
    }
    let index = |value: u32, limit: u32, is_absolute: bool| {
        let value = value.checked_sub(1).filter(|value| *value < limit)?;
        Some(Index { value, is_absolute })
    };
    let column = match column {
        None => None,
        Some((letters, is_absolute)) => {
            let value = letters.chars().try_fold(0u32, |sum, c| {
                let letter = u32::from(c.to_ascii_uppercase()) - u32::from('A') + 1;
                sum.checked_mul(26)?.checked_add(letter)
            });
            Some(index(value?, MAX_COLUMNS, is_absolute)?)
        }
    };
    let row = match row {
        None => None,
        Some((digits, is_absolute)) => Some(index(digits.parse().ok()?, MAX_ROWS, is_absolute)?),
    };
    Some([row, column])
}
