//! Functions that find cells.

use std::cmp::Ordering;
use std::rc::Rc;

use foliarch_core::sheet::{CellRange, MAX_COLUMNS, MAX_ROWS};

use crate::criteria::List;
use crate::matrix::Matrix;
use crate::parser::{self, Expr};
use crate::text::Pattern;
use crate::{Area, Calculator, Place, Unsupported, Value};

/// Where values are looked up.
pub(crate) enum Source {
    Area(Area),
    Matrix(Matrix),
}

impl Source {
    pub fn rows(&self) -> u32 {
        match self {
            Self::Area((_, range)) => range.bottom - range.top + 1,
            Self::Matrix(matrix) => matrix.rows as u32,
        }
    }

    pub fn columns(&self) -> u32 {
        match self {
            Self::Area((_, range)) => range.right - range.left + 1,
            Self::Matrix(matrix) => matrix.columns as u32,
        }
    }
}

/// Which value a search ends at.
#[derive(Clone, Copy, PartialEq)]
enum Search {
    Equal,
    /// The last one that is not more, in values that increase.
    NotMore,
    /// The last one that is not less, in values that decrease.
    NotLess,
}

impl Matrix {
    /// A row, a column or a value, whose numbers count from one. Zero stands
    /// for all.
    pub fn part(self, indexes: &[Value]) -> Result<Self, Value> {
        let mut numbers = [0usize; 2];
        for (own, index) in numbers.iter_mut().zip(indexes) {
            let index = index.number()?;
            if !(0.0..1e9).contains(&index) {
                return Err(Value::error("#VALUE!"));
            }
            *own = index as usize;
        }
        // One number is enough for a single row.
        if indexes.len() == 1 && self.rows == 1 {
            numbers = [0, numbers[0]];
        }
        let [row, column] = numbers;
        if row > self.rows || column > self.columns {
            return Err(Value::error("#REF!"));
        }
        let chosen = |index: usize, count: usize| match index {
            0 => 0..count,
            index => index - 1..index,
        };
        let (rows, columns) = (chosen(row, self.rows), chosen(column, self.columns));
        let places = rows
            .clone()
            .flat_map(|r| columns.clone().map(move |c| (r, c)));
        Ok(Self {
            rows: rows.len(),
            columns: columns.len(),
            values: places.map(|(r, c)| self.at(r, c)).collect(),
        })
    }
}

impl Calculator<'_> {
    /// Functions that look up values; `None` for all others.
    pub(crate) fn look_up(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Option<Value>, Unsupported> {
        Ok(Some(match (name, arguments) {
            ("MATCH", [wanted, list] | [wanted, list, _]) => {
                let search = match arguments.get(2) {
                    None => Search::NotMore,
                    Some(kind) => match self.value(kind, place)?.number() {
                        Err(error) => return Ok(Some(error)),
                        Ok(0.0) => Search::Equal,
                        Ok(kind) if kind > 0.0 => Search::NotMore,
                        Ok(_) => Search::NotLess,
                    },
                };
                let wanted = self.value(wanted, place)?;
                let list = match self.source(list, place, false)? {
                    Ok(list) => list,
                    Err(error) => return Ok(Some(error)),
                };
                if list.rows() != 1 && list.columns() != 1 {
                    return Ok(Some(Value::error("#N/A")));
                }
                match self.search(&wanted, &list, search)? {
                    Ok(index) => Value::Number(index as f64 + 1.0),
                    Err(error) => error,
                }
            }
            ("VLOOKUP" | "HLOOKUP", [wanted, table, index] | [wanted, table, index, _]) => {
                let is_sorted = match arguments.get(3) {
                    None => true,
                    Some(own) => match self.value(own, place)?.truth() {
                        Ok(truth) => truth,
                        Err(error) => return Ok(Some(error)),
                    },
                };
                let search = match is_sorted {
                    true => Search::NotMore,
                    false => Search::Equal,
                };
                let wanted = self.value(wanted, place)?;
                let index = match self.value(index, place)?.number() {
                    Ok(index) => index.clamp(0.0, 1e9) as u32,
                    Err(error) => return Ok(Some(error)),
                };
                let table = match self.source(table, place, false)? {
                    Ok(table) => table,
                    Err(error) => return Ok(Some(error)),
                };
                let is_vertical = name == "VLOOKUP";
                let (first, count) = match is_vertical {
                    true => (line(&table, None, Some(0)), table.columns()),
                    false => (line(&table, Some(0), None), table.rows()),
                };
                let found = self.search(&wanted, &first, search)?;
                let index = match index.checked_sub(1) {
                    None if found.is_ok() => return Ok(Some(Value::error("#VALUE!"))),
                    Some(index) if index >= count => return Ok(Some(Value::error("#REF!"))),
                    index => index.unwrap_or_default(),
                };
                match found {
                    Ok(found) if is_vertical => self.pick(&table, found as u32, index)?,
                    Ok(found) => self.pick(&table, index, found as u32)?,
                    Err(error) => error,
                }
            }
            ("LOOKUP", [wanted, list] | [wanted, list, _]) => {
                let wanted = self.value(wanted, place)?;
                let list = match self.source(list, place, true)? {
                    Ok(list) => list,
                    Err(error) => return Ok(Some(error)),
                };
                // Without results, those are at the other end of the table.
                let (first, results) = match arguments.get(2) {
                    Some(results) => match self.source(results, place, true)? {
                        Ok(results) => (list, results),
                        Err(error) => return Ok(Some(error)),
                    },
                    None if list.columns() > list.rows() => {
                        let last = line(&list, Some(list.rows() - 1), None);
                        (line(&list, Some(0), None), last)
                    }
                    None => {
                        let last = line(&list, None, Some(list.columns() - 1));
                        (line(&list, None, Some(0)), last)
                    }
                };
                match self.search(&wanted, &first, Search::NotMore)? {
                    Ok(found) => self.nth(&results, found as u32)?,
                    Err(error) => error,
                }
            }
            ("XLOOKUP", [wanted, list, results, rest @ ..]) if rest.len() <= 3 => {
                let mut modes = [0.0, 1.0];
                for (mode, own) in modes.iter_mut().zip(rest.iter().skip(1)) {
                    if !own.is_omitted() {
                        *mode = match self.value(own, place)?.number() {
                            Ok(own) => own,
                            Err(error) => return Ok(Some(error)),
                        };
                    }
                }
                let wanted = self.value(wanted, place)?;
                let list = match self.source(list, place, true)? {
                    Ok(list) => list,
                    Err(error) => return Ok(Some(error)),
                };
                let results = match self.source(results, place, true)? {
                    Ok(results) => results,
                    Err(error) => return Ok(Some(error)),
                };
                if results.rows() != 1 && results.columns() != 1 {
                    return Err(Unsupported("XLOOKUP with many results".into()));
                }
                let count = list.rows() * list.columns();
                if results.rows() * results.columns() != count {
                    return Ok(Some(Value::error("#VALUE!")));
                }
                match self.nearest(&wanted, &list, modes)? {
                    Ok(Some(found)) => self.nth(&results, found as u32)?,
                    Ok(None) => match rest.first() {
                        Some(own) if !own.is_omitted() => self.value(own, place)?,
                        _ => Value::error("#N/A"),
                    },
                    Err(error) => error,
                }
            }
            ("XMATCH", [wanted, list, rest @ ..]) if rest.len() <= 2 => {
                let mut modes = [0.0, 1.0];
                for (i, mode) in modes.iter_mut().enumerate() {
                    *mode = match self.optional(rest, i, *mode, place)? {
                        Ok(own) => own,
                        Err(error) => return Ok(Some(error)),
                    };
                }
                let wanted = self.value(wanted, place)?;
                let list = match self.source(list, place, true)? {
                    Ok(list) => list,
                    Err(error) => return Ok(Some(error)),
                };
                match self.nearest(&wanted, &list, modes)? {
                    Ok(Some(found)) => Value::Number(found as f64 + 1.0),
                    Ok(None) => Value::error("#N/A"),
                    Err(error) => error,
                }
            }
            ("INDEX", [own, _] | [own, _, _]) => {
                let source = match self.source(own, place, true)? {
                    Ok(Source::Matrix(matrix)) => matrix,
                    Ok(Source::Area(_)) => return Err(Unsupported("INDEX in this form".into())),
                    Err(error) => return Ok(Some(error)),
                };
                let mut indexes = Vec::new();
                for index in &arguments[1..] {
                    indexes.push(self.value(index, place)?);
                }
                source
                    .part(&indexes)
                    .map_or_else(|error| error, |part| part.at(0, 0))
            }
            ("ROWS" | "COLUMNS", [own]) => match self.source(own, place, true)? {
                Ok(source) if name == "ROWS" => Value::Number(source.rows().into()),
                Ok(source) => Value::Number(source.columns().into()),
                Err(error) => error,
            },
            _ => return Ok(None),
        }))
    }

    /// The area or the values that an argument stands for. `is_free` if the
    /// function calculates with all values even outside of array formulas.
    pub(crate) fn source(
        &mut self,
        expr: &Expr,
        place: Place,
        is_free: bool,
    ) -> Result<Result<Source, Value>, Unsupported> {
        Ok(match self.target(expr, place)? {
            Some(Ok(area)) => Ok(Source::Area(area)),
            Some(Err(error)) => Err(error),
            None => Ok(Source::Matrix(match is_free || self.has_many(expr) {
                true => self.with_arrays(|own| own.matrix(expr, place))?,
                false => self.value(expr, place)?.into(),
            })),
        })
    }

    fn pick(&mut self, source: &Source, row: u32, column: u32) -> Result<Value, Unsupported> {
        match source {
            Source::Matrix(matrix) => Ok(matrix.at(row as usize, column as usize)),
            Source::Area((sheet, range)) => {
                self.read(1)?;
                self.content(*sheet, range.top + row, range.left + column)
            }
        }
    }

    /// A value of a single row or column.
    fn nth(&mut self, source: &Source, index: u32) -> Result<Value, Unsupported> {
        let count = source.rows().max(source.columns());
        match source.rows() == 1 {
            _ if index >= count => Ok(Value::error("#N/A")),
            true => self.pick(source, 0, index),
            false => self.pick(source, index, 0),
        }
    }

    /// The values of a single row or column that are not empty.
    pub(crate) fn line(&mut self, source: &Source) -> Result<List, Unsupported> {
        Ok(match source {
            Source::Area(area) => self.list(*area)?,
            Source::Matrix(matrix) => {
                let values = matrix.values.iter().cloned().enumerate();
                let values = values.filter(|(_, value)| *value != Value::Blank);
                Rc::new(values.map(|(i, value)| (i as u64, value)).collect())
            }
        })
    }

    /// The place of a value in a single row or column.
    fn search(
        &mut self,
        wanted: &Value,
        source: &Source,
        search: Search,
    ) -> Result<Result<u64, Value>, Unsupported> {
        let zero = Value::Number(0.0);
        let wanted = match wanted {
            Value::Error(_) => return Ok(Err(wanted.clone())),
            Value::Blank => &zero,
            wanted => wanted,
        };
        let missing = Value::error("#N/A");
        let list = self.line(source)?;
        if search == Search::Equal {
            return Ok(self.first_equal(wanted, source, &list)?.ok_or(missing));
        }
        self.read(compare_cost(&list, wanted))?;
        // Only values of the same type count.
        let own = list.iter().filter(|(_, value)| is_alike(value, wanted));
        let limit = match search {
            Search::NotMore => Ordering::Greater,
            _ => Ordering::Less,
        };
        let mut found = None;
        let mut before: Option<&Value> = None;
        let (mut is_sorted, mut is_beyond) = (true, true);
        for (place, value) in own {
            let order = value.compare(wanted).unwrap_or(limit);
            if order != limit {
                found = Some(*place);
            }
            is_beyond &= order == limit.reverse();
            is_sorted &= before.is_none_or(|before| before.compare(value) != Ok(limit));
            before = Some(value);
        }
        // Without order, the result depends on how the search proceeds, unless
        // it always goes on to the end.
        match is_sorted || is_beyond {
            true => Ok(found.ok_or(missing)),
            false => Err(Unsupported("a search in values without order".into())),
        }
    }

    fn first_equal(
        &mut self,
        wanted: &Value,
        source: &Source,
        list: &List,
    ) -> Result<Option<u64>, Unsupported> {
        if let Value::Text(text) = wanted
            && let Some(pattern) = Pattern::read(text)
        {
            for (place, value) in list.iter() {
                if let Value::Text(text) = value {
                    self.read(pattern.cost(text.len()))?;
                    if pattern.fits(&text.to_lowercase().chars().collect::<Vec<_>>()) {
                        return Ok(Some(*place));
                    }
                }
            }
            return Ok(None);
        }
        // Many formulas look up in the same cells.
        if let (Source::Area(area), Value::Text(text)) = (source, wanted)
            && self.lists.contains_key(area)
        {
            let index = self.texts.entry(*area).or_insert_with(|| {
                let mut index = std::collections::HashMap::new();
                for (place, value) in list.iter() {
                    if let Value::Text(text) = value {
                        index.entry(text.to_lowercase()).or_insert(*place);
                    }
                }
                index
            });
            return Ok(index.get(&text.to_lowercase()).copied());
        }
        self.read(compare_cost(list, wanted))?;
        let mut list = list.iter();
        let found = list.find(|(_, value)| {
            is_alike(value, wanted) && value.compare(wanted).is_ok_and(Ordering::is_eq)
        });
        Ok(found.map(|(place, _)| *place))
    }

    /// The place that `XLOOKUP` and `XMATCH` find with its modes of comparing and of
    /// searching.
    fn nearest(
        &mut self,
        wanted: &Value,
        source: &Source,
        [comparing, searching]: [f64; 2],
    ) -> Result<Result<Option<u64>, Value>, Unsupported> {
        let wanted = match wanted {
            Value::Error(_) => return Ok(Err(wanted.clone())),
            // These two find empty cells.
            Value::Blank => return Err(Unsupported("a search for an empty cell".into())),
            wanted => wanted,
        };
        if source.rows() != 1 && source.columns() != 1 {
            return Ok(Err(Value::error("#VALUE!")));
        }
        let list = self.line(source)?;
        if searching.abs() != 1.0 || !matches!(comparing, -1.0 | 0.0 | 1.0 | 2.0) {
            return Err(Unsupported("XLOOKUP in this form".into()));
        }
        if comparing == 2.0 && searching == 1.0 {
            return Ok(Ok(self.first_equal(wanted, source, &list)?));
        }
        if comparing == 2.0 {
            return Err(Unsupported("XLOOKUP in this form".into()));
        }
        self.read(compare_cost(&list, wanted))?;
        let mut best: Option<&(u64, Value)> = None;
        for own in list.iter().filter(|(_, value)| is_alike(value, wanted)) {
            let Ok(order) = own.1.compare(wanted) else {
                continue;
            };
            let is_allowed = match order {
                Ordering::Equal => true,
                Ordering::Less => comparing == -1.0,
                Ordering::Greater => comparing == 1.0,
            };
            let is_better = best.is_none_or(|best| match own.1.compare(&best.1) {
                Ok(Ordering::Equal) => searching == -1.0,
                Ok(Ordering::Less) => comparing == 1.0,
                Ok(Ordering::Greater) => comparing == -1.0,
                Err(_) => false,
            });
            if is_allowed && is_better {
                best = Some(own);
            }
        }
        Ok(Ok(best.map(|(place, _)| *place)))
    }

    /// The area that a function results in; `None` if it has a value of its
    /// own.
    pub(crate) fn moved(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Option<Result<Area, Value>>, Unsupported> {
        let invalid = || Some(Err(Value::error("#REF!")));
        Ok(match (name, arguments) {
            // In array formulas, every value of the test chooses for itself.
            ("IF" | "CHOOSE", _) if self.is_array => None,
            ("IF", [test, rest @ ..]) if rest.iter().take(2).any(is_area) => {
                let truth = match self.value(test, place)?.truth() {
                    Ok(truth) => truth,
                    Err(error) => return Ok(Some(Err(error))),
                };
                match rest.get(usize::from(!truth)) {
                    Some(own) => self.target(own, place)?,
                    None => None,
                }
            }
            ("CHOOSE", [index, rest @ ..]) if rest.iter().any(is_area) => {
                let index = match self.value(index, place)?.number() {
                    Ok(index) => index,
                    Err(error) => return Ok(Some(Err(error))),
                };
                match rest.get((index.clamp(0.0, 1e6) as usize).wrapping_sub(1)) {
                    Some(own) => self.target(own, place)?,
                    None => Some(Err(Value::error("#VALUE!"))),
                }
            }
            ("INDEX", [own, _] | [own, _, _]) if is_area(own) => {
                let (sheet, range) = match self.target(own, place)? {
                    Some(Ok(area)) => area,
                    other => return Ok(other),
                };
                let count = [range.bottom - range.top + 1, range.right - range.left + 1];
                let mut indexes = [0u32; 2];
                for (i, index) in arguments[1..].iter().enumerate() {
                    indexes[i] = match self.value(index, place)?.number() {
                        Ok(index) if index < 0.0 => return Ok(Some(Err(Value::error("#VALUE!")))),
                        Ok(index) => index.min(1e9) as u32,
                        Err(error) => return Ok(Some(Err(error))),
                    };
                }
                if arguments.len() == 2 && count[0] == 1 {
                    indexes = [0, indexes[0]];
                }
                if indexes[0] > count[0] || indexes[1] > count[1] {
                    return Ok(invalid());
                }
                let mut out = range;
                if indexes[0] > 0 {
                    out.top = range.top + indexes[0] - 1;
                    out.bottom = out.top;
                }
                if indexes[1] > 0 {
                    out.left = range.left + indexes[1] - 1;
                    out.right = out.left;
                }
                Some(Ok((sheet, out)))
            }
            ("OFFSET", [own, _, _, ..]) if arguments.len() <= 5 => {
                let (sheet, range) = match self.target(own, place)? {
                    Some(Ok(area)) => area,
                    Some(Err(error)) => return Ok(Some(Err(error))),
                    None => return Err(Unsupported("the function OFFSET in this form".into())),
                };
                let mut numbers = [
                    0.0,
                    0.0,
                    f64::from(range.bottom - range.top) + 1.0,
                    f64::from(range.right - range.left) + 1.0,
                ];
                for (number, own) in numbers.iter_mut().zip(&arguments[1..]) {
                    if !own.is_omitted() {
                        *number = match self.value(own, place)?.number() {
                            Ok(own) => own.trunc(),
                            Err(error) => return Ok(Some(Err(error))),
                        };
                    }
                }
                let side = |first: u32, moved: f64, count: f64, limit: u32| {
                    let first = f64::from(first) + moved;
                    // Negative sizes reach up or to the left.
                    let (first, last) = match count > 0.0 {
                        true => (first, first + count - 1.0),
                        false => (first + count + 1.0, first),
                    };
                    let is_valid = count != 0.0 && first >= 0.0 && last < f64::from(limit);
                    is_valid.then_some((first as u32, last as u32))
                };
                let rows = side(range.top, numbers[0], numbers[2], MAX_ROWS);
                let columns = side(range.left, numbers[1], numbers[3], MAX_COLUMNS);
                match (rows, columns) {
                    (Some((top, bottom)), Some((left, right))) => Some(Ok((
                        sheet,
                        CellRange {
                            left,
                            top,
                            right,
                            bottom,
                        },
                    ))),
                    _ => invalid(),
                }
            }
            ("INDIRECT", [text] | [text, _]) => {
                if let Some(style) = arguments.get(1) {
                    match self.value(style, place)?.truth() {
                        Ok(true) => {}
                        Ok(false) => {
                            return Err(Unsupported(
                                "INDIRECT with rows and columns as numbers".into(),
                            ));
                        }
                        Err(error) => return Ok(Some(Err(error))),
                    }
                }
                let text = match self.value(text, place)?.text() {
                    Ok(text) => text,
                    Err(error) => return Ok(Some(Err(error))),
                };
                // The text has no place that relative references start from.
                let place = Place {
                    origin: place.at,
                    at: place.at,
                };
                self.read(text.len() as u64)?;
                match parser::parse(&text) {
                    Ok(own @ (Expr::Reference(_) | Expr::Table(_) | Expr::Name(_))) => {
                        match self.nested(|calculator| calculator.target(&own, place))? {
                            Some(area) => Some(area),
                            None => invalid(),
                        }
                    }
                    _ if text.contains(['[', '(']) => {
                        return Err(Unsupported("INDIRECT in this form".into()));
                    }
                    _ => invalid(),
                }
            }
            _ => None,
        })
    }
}

/// Whether an expression can mean an area, so that it is worth to ask.
fn is_area(expr: &Expr) -> bool {
    match expr {
        Expr::Reference(_) | Expr::Name(_) | Expr::Table(_) => true,
        Expr::Call(name, arguments) => match name.as_str() {
            "OFFSET" | "INDIRECT" => true,
            "INDEX" => arguments.first().is_some_and(is_area),
            "IF" | "CHOOSE" => arguments.iter().skip(1).any(is_area),
            _ => false,
        },
        _ => false,
    }
}

fn is_alike(a: &Value, b: &Value) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// What comparing a value with all of a list costs, in cells.
fn compare_cost(list: &[(u64, Value)], wanted: &Value) -> u64 {
    let length = |(_, value): &(u64, Value)| match value {
        Value::Text(text) => text.len() as u64,
        _ => 0,
    };
    let letters = match wanted {
        Value::Text(_) => list.iter().map(length).sum(),
        _ => 0,
    };
    list.len() as u64 / 8 + letters / 256
}

/// One row or column of a table.
fn line(source: &Source, row: Option<u32>, column: Option<u32>) -> Source {
    match source {
        Source::Area((sheet, range)) => {
            let mut own = *range;
            if let Some(row) = row {
                own.top = range.top + row;
                own.bottom = own.top;
            }
            if let Some(column) = column {
                own.left = range.left + column;
                own.right = own.left;
            }
            Source::Area((*sheet, own))
        }
        Source::Matrix(matrix) => {
            let rows = row.map_or(0..matrix.rows, |row| row as usize..row as usize + 1);
            let columns = column.map_or(0..matrix.columns, |c| c as usize..c as usize + 1);
            let places = rows
                .clone()
                .flat_map(|r| columns.clone().map(move |c| (r, c)));
            Source::Matrix(Matrix {
                rows: rows.len(),
                columns: columns.len(),
                values: places.map(|(r, c)| matrix.at(r, c)).collect(),
            })
        }
    }
}
