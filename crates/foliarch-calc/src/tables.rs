//! Functions whose results fill rows and columns.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::matrix::{MAX_TEXTS, MAX_VALUES, Matrix};
use crate::parser::{Expr, Index, Reference};
use crate::regression::{self, Fit};
use crate::statistics::known;
use crate::technical::{cut, marks};
use crate::{Area, Calculator, Place, Unsupported, Value, number};

/// Whether a function can have more than one result, or needs whole tables.
pub(crate) fn makes_table(name: &str) -> bool {
    matches!(
        name,
        "FREQUENCY"
            | "MODE.MULT"
            | "SEQUENCE"
            | "FILTER"
            | "SORT"
            | "SORTBY"
            | "UNIQUE"
            | "MMULT"
            | "MINVERSE"
            | "MDETERM"
            | "MUNIT"
            | "CHOOSEROWS"
            | "CHOOSECOLS"
            | "TAKE"
            | "DROP"
            | "EXPAND"
            | "VSTACK"
            | "HSTACK"
            | "TOCOL"
            | "TOROW"
            | "WRAPROWS"
            | "WRAPCOLS"
            | "TEXTSPLIT"
            | "TEXTBEFORE"
            | "TEXTAFTER"
            | "LINEST"
            | "LOGEST"
            | "TREND"
            | "GROWTH"
            | "LET"
    )
}

/// The error of a table without any value.
fn nothing() -> Value {
    Value::error("#CALC!")
}

fn invalid() -> Value {
    Value::error("#VALUE!")
}

impl Matrix {
    fn lines(self) -> Vec<Vec<Value>> {
        self.values
            .chunks(self.columns)
            .map(<[Value]>::to_vec)
            .collect()
    }

    /// A table of rows with the same length, which has one value at least.
    fn from_lines(lines: Vec<Vec<Value>>) -> Result<Self, Value> {
        let columns = lines.first().map_or(0, Vec::len);
        match columns {
            0 => Err(nothing()),
            _ => Ok(Self {
                rows: lines.len(),
                columns,
                values: lines.into_iter().flatten().collect(),
            }),
        }
    }

    fn column(values: Vec<Value>) -> Result<Self, Value> {
        match values.is_empty() {
            true => Err(nothing()),
            false => Ok(Self {
                rows: values.len(),
                columns: 1,
                values,
            }),
        }
    }

    /// The table, turned if `is_turned`, so that functions for rows work for
    /// columns.
    fn turned(self, is_turned: bool) -> Self {
        if is_turned { self.transposed() } else { self }
    }

    /// The numbers, unless there is something else.
    fn numbers(&self) -> Result<Vec<f64>, Value> {
        let numbers = self.values.iter().map(|value| match value {
            Value::Number(own) => Ok(*own),
            Value::Error(_) => Err(value.clone()),
            _ => Err(invalid()),
        });
        numbers.collect()
    }
}

/// What makes two values the same for `UNIQUE`.
fn key(value: &Value) -> String {
    match value {
        Value::Blank => String::new(),
        Value::Number(own) => format!("n{:x}", (own + 0.0).to_bits()),
        Value::Text(own) => format!("t{}", own.to_lowercase()),
        Value::Bool(own) => format!("b{own}"),
        Value::Error(own) => format!("e{own}"),
    }
}

/// The order of values when they are sorted. Empty cells are always last.
fn order(a: &Value, b: &Value, is_falling: bool) -> Ordering {
    let rank = |value: &Value| match value {
        Value::Blank => 2,
        Value::Error(_) => 1,
        _ => 0,
    };
    let own = rank(a).cmp(&rank(b));
    let is_last = rank(a).max(rank(b)) == 2;
    let own = own.then_with(|| match (a, b) {
        // Numbers that only differ by noise would have no order among three.
        (Value::Number(a), Value::Number(b)) => (a + 0.0).total_cmp(&(b + 0.0)),
        _ => a.compare(b).unwrap_or(Ordering::Equal),
    });
    if is_falling && !is_last {
        own.reverse()
    } else {
        own
    }
}

/// The places that a number of rows means, counted from the end if it is
/// negative.
fn index(own: f64, count: usize) -> Result<usize, Value> {
    let own = own.trunc();
    match own.abs() >= 1.0 && own.abs() <= count as f64 {
        true if own > 0.0 => Ok(own as usize - 1),
        true => Ok(count - (-own) as usize),
        false => Err(invalid()),
    }
}

impl Calculator<'_> {
    /// Functions that result in tables; `None` for all others.
    pub(crate) fn tabled(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Option<Matrix>, Unsupported> {
        match (makes_table(name), name) {
            (false, _) => Ok(None),
            (true, "LET") => self.with_arrays(|own| own.defining(arguments, place)),
            (true, _) => self.with_arrays(|own| own.table_result(name, arguments, place)),
        }
    }

    fn table_result(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Option<Matrix>, Unsupported> {
        let result = match (name, arguments) {
            ("SEQUENCE", [_, ..]) if arguments.len() <= 4 => {
                let mut own = [0.0; 4];
                for (i, own) in own.iter_mut().enumerate() {
                    *own = known!(self.optional(arguments, i, 1.0, place)?);
                }
                let [rows, columns, first, step] = own;
                let (rows, columns) = (rows.trunc(), columns.trunc());
                if rows < 1.0 || columns < 1.0 {
                    return Ok(Some(nothing().into()));
                }
                self.sized(rows * columns)?;
                let count = (rows * columns) as usize;
                Ok(Matrix {
                    rows: rows as usize,
                    columns: columns as usize,
                    values: (0..count)
                        .map(|i| Value::Number(first + step * i as f64))
                        .collect(),
                })
            }
            ("FILTER", [table, test, ..]) if arguments.len() <= 3 => {
                let table = self.matrix(table, place)?;
                let test = self.matrix(test, place)?;
                // A row of tests chooses columns.
                let is_turned = test.rows == 1 && test.columns > 1;
                let table = table.turned(is_turned);
                if test.rows.min(test.columns) != 1 || test.values.len() != table.rows {
                    return Ok(Some(invalid().into()));
                }
                let mut out = Vec::new();
                for (line, test) in table.lines().into_iter().zip(&test.values) {
                    if known!(test.truth()) {
                        out.push(line);
                    }
                }
                match (out.is_empty(), arguments.get(2)) {
                    (true, Some(own)) if !own.is_omitted() => Ok(self.matrix(own, place)?),
                    _ => Matrix::from_lines(out).map(|own| own.turned(is_turned)),
                }
            }
            ("UNIQUE", [table, ..]) if arguments.len() <= 3 => {
                let table = self.matrix(table, place)?;
                let by_columns = known!(self.optional(arguments, 1, 0.0, place)?) != 0.0;
                let once = known!(self.optional(arguments, 2, 0.0, place)?) != 0.0;
                self.read(table.values.len() as u64 * 4)?;
                let lines = table.turned(by_columns).lines();
                let keys: Vec<Vec<String>> = lines
                    .iter()
                    .map(|line| line.iter().map(key).collect())
                    .collect();
                let mut counts: HashMap<&[String], u32> = HashMap::new();
                for key in &keys {
                    *counts.entry(key).or_default() += 1;
                }
                let mut seen = HashSet::new();
                let own = lines.into_iter().zip(&keys);
                let own = own.filter(|(_, key)| match once {
                    true => counts[&key[..]] == 1,
                    false => seen.insert(*key),
                });
                Matrix::from_lines(own.map(|(line, _)| line).collect())
                    .map(|own| own.turned(by_columns))
            }
            ("SORT", [table, ..]) if arguments.len() <= 4 => {
                let table = self.matrix(table, place)?;
                let by_columns = known!(self.optional(arguments, 3, 0.0, place)?) != 0.0;
                let mut lists = Vec::new();
                for i in [1, 2] {
                    lists.push(match arguments.get(i) {
                        Some(own) if !own.is_omitted() => {
                            let own = self.matrix(own, place)?;
                            let numbers = own.values.iter().map(Value::number);
                            known!(numbers.collect::<Result<Vec<f64>, _>>())
                        }
                        _ => vec![1.0],
                    });
                }
                let table = table.turned(by_columns);
                let (places, orders) = (&lists[0], &lists[1]);
                let is_valid = orders.len() == 1 || orders.len() == places.len();
                if !is_valid || orders.iter().any(|own| own.abs() != 1.0) {
                    return Ok(Some(invalid().into()));
                }
                let mut wanted = Vec::new();
                for (i, own) in places.iter().enumerate() {
                    if *own < 1.0 {
                        return Ok(Some(invalid().into()));
                    }
                    let is_falling = orders[i.min(orders.len() - 1)] < 0.0;
                    wanted.push((known!(index(*own, table.columns)), is_falling));
                }
                self.read((table.rows * wanted.len()) as u64 * 4)?;
                let mut lines = table.lines();
                lines.sort_by(|a, b| {
                    let own = wanted
                        .iter()
                        .map(|(at, falls)| order(&a[*at], &b[*at], *falls));
                    own.fold(Ordering::Equal, Ordering::then)
                });
                Matrix::from_lines(lines).map(|own| own.turned(by_columns))
            }
            ("SORTBY", [table, rest @ ..]) if !rest.is_empty() => {
                let table = self.matrix(table, place)?;
                let mut lists = Vec::new();
                for pair in rest.chunks(2) {
                    let own = self.matrix(&pair[0], place)?;
                    let direction = known!(self.optional(pair, 1, 1.0, place)?);
                    if own.rows.min(own.columns) != 1 || direction.abs() != 1.0 {
                        return Ok(Some(invalid().into()));
                    }
                    lists.push((own, direction < 0.0));
                }
                let is_turned = lists[0].0.rows == 1 && lists[0].0.columns > 1;
                let table = table.turned(is_turned);
                if lists.iter().any(|(own, _)| own.values.len() != table.rows) {
                    return Ok(Some(invalid().into()));
                }
                self.read((table.rows * lists.len()) as u64 * 4)?;
                let mut places: Vec<usize> = (0..table.rows).collect();
                places.sort_by(|a, b| {
                    let own = lists.iter();
                    let own =
                        own.map(|(own, falls)| order(&own.values[*a], &own.values[*b], *falls));
                    own.fold(Ordering::Equal, Ordering::then)
                });
                let lines = table.lines();
                let lines = places.into_iter().map(|i| lines[i].clone()).collect();
                Matrix::from_lines(lines).map(|own| own.turned(is_turned))
            }
            ("CHOOSEROWS" | "CHOOSECOLS", [table, rest @ ..]) if !rest.is_empty() => {
                let is_turned = name == "CHOOSECOLS";
                let table = self.matrix(table, place)?.turned(is_turned);
                let mut places = Vec::new();
                for own in rest {
                    for own in self.matrix(own, place)?.values {
                        places.push(known!(own.number().and_then(|own| index(own, table.rows))));
                    }
                }
                self.sized((places.len() * table.columns) as f64)?;
                let lines = table.lines();
                let lines = places.into_iter().map(|i| lines[i].clone()).collect();
                Matrix::from_lines(lines).map(|own| own.turned(is_turned))
            }
            ("TAKE" | "DROP", [table, _] | [table, _, _]) => {
                let table = self.matrix(table, place)?;
                let is_kept = name == "TAKE";
                let mut chosen = Vec::new();
                for (i, count) in [table.rows, table.columns].into_iter().enumerate() {
                    let usual = if is_kept { count as f64 } else { 0.0 };
                    let own = known!(self.optional(arguments, i + 1, usual, place)?).trunc();
                    let part = (own.abs().min(count as f64)) as usize;
                    chosen.push(match (is_kept, own < 0.0) {
                        (true, false) => 0..part,
                        (true, true) => count - part..count,
                        (false, false) => part..count,
                        (false, true) => 0..count - part,
                    });
                }
                let lines = table.lines();
                let lines = lines[chosen[0].clone()].iter();
                Matrix::from_lines(lines.map(|own| own[chosen[1].clone()].to_vec()).collect())
            }
            ("EXPAND", [table, _, ..]) if arguments.len() <= 4 => {
                let table = self.matrix(table, place)?;
                let rows = known!(self.optional(arguments, 1, table.rows as f64, place)?);
                let columns = known!(self.optional(arguments, 2, table.columns as f64, place)?);
                let filler = match arguments.get(3) {
                    Some(own) if !own.is_omitted() => self.value(own, place)?,
                    _ => Value::error("#N/A"),
                };
                if rows.trunc() < table.rows as f64 || columns.trunc() < table.columns as f64 {
                    return Ok(Some(invalid().into()));
                }
                self.sized(rows * columns)?;
                Ok(padded(
                    &table.lines(),
                    rows as usize,
                    columns as usize,
                    &filler,
                ))
            }
            ("VSTACK" | "HSTACK", [_, ..]) => {
                let is_turned = name == "HSTACK";
                let mut lines = Vec::new();
                let (mut count, mut bytes) = (0, 0);
                for own in arguments {
                    let own = self.matrix(own, place)?.turned(is_turned);
                    count += own.values.len();
                    let texts = own.values.iter().filter_map(|value| match value {
                        Value::Text(text) => Some(text.len()),
                        _ => None,
                    });
                    bytes += texts.sum::<usize>();
                    if bytes > MAX_TEXTS || count as u64 > MAX_VALUES {
                        return Err(Unsupported("a very large table".into()));
                    }
                    lines.extend(own.lines());
                }
                let columns = lines.iter().map(Vec::len).max().unwrap_or(1);
                self.sized((lines.len() * columns) as f64)?;
                let own = padded(&lines, lines.len(), columns, &Value::error("#N/A"));
                Ok(own.turned(is_turned))
            }
            ("TOCOL" | "TOROW", [table, ..]) if arguments.len() <= 3 => {
                let table = self.matrix(table, place)?;
                let kind = known!(self.optional(arguments, 1, 0.0, place)?).trunc();
                let by_columns = known!(self.optional(arguments, 2, 0.0, place)?) != 0.0;
                if !(0.0..=3.0).contains(&kind) {
                    return Ok(Some(invalid().into()));
                }
                let mut values = table.turned(by_columns).values;
                values.retain(|value| match value {
                    Value::Blank => kind != 1.0 && kind != 3.0,
                    Value::Error(_) => kind < 2.0,
                    _ => true,
                });
                Matrix::column(values).map(|own| own.turned(name == "TOROW"))
            }
            ("WRAPROWS" | "WRAPCOLS", [list, _, ..]) if arguments.len() <= 3 => {
                let list = self.matrix(list, place)?;
                let count = known!(self.optional(arguments, 1, 0.0, place)?).trunc();
                let filler = match arguments.get(2) {
                    Some(own) if !own.is_omitted() => self.value(own, place)?,
                    _ => Value::error("#N/A"),
                };
                if list.rows.min(list.columns) != 1 {
                    return Ok(Some(invalid().into()));
                }
                if count < 1.0 {
                    return Ok(Some(Value::error("#NUM!").into()));
                }
                let count = count.min(list.values.len() as f64) as usize;
                let lines = list.values.chunks(count).map(<[Value]>::to_vec);
                let lines: Vec<_> = lines.collect();
                let own = padded(&lines, lines.len(), count, &filler);
                Ok(own.turned(name == "WRAPCOLS"))
            }
            ("FREQUENCY", [data, limits]) => {
                let data = known!(self.numbers(std::slice::from_ref(data), place)?);
                let limits = known!(self.numbers(std::slice::from_ref(limits), place)?);
                self.read(data.len() as u64 + limits.len() as u64)?;
                let mut places: Vec<usize> = (0..limits.len()).collect();
                places.sort_by(|a, b| limits[*a].total_cmp(&limits[*b]));
                let mut counts = vec![0.0; limits.len() + 1];
                for own in data {
                    let at = places.partition_point(|i| limits[*i] < own);
                    counts[places.get(at).copied().unwrap_or(limits.len())] += 1.0;
                }
                Matrix::column(counts.into_iter().map(Value::Number).collect())
            }
            ("MODE.MULT", [_, ..]) => {
                let numbers = known!(self.numbers(arguments, place)?);
                let mut counts: HashMap<u64, u32> = HashMap::new();
                for own in &numbers {
                    *counts.entry((own + 0.0).to_bits()).or_default() += 1;
                }
                let most = counts.values().copied().max().unwrap_or_default();
                if most < 2 {
                    return Ok(Some(Value::error("#N/A").into()));
                }
                let often = numbers
                    .into_iter()
                    .filter(|own| counts.remove(&(own + 0.0).to_bits()) == Some(most));
                Matrix::column(often.map(Value::Number).collect())
            }
            ("MUNIT", [count]) => {
                let count = known!(self.value(count, place)?.number()).trunc();
                if count < 1.0 {
                    return Ok(Some(invalid().into()));
                }
                self.sized(count * count)?;
                let count = count as usize;
                let one = |i: usize| f64::from(u8::from(i.is_multiple_of(count + 1)));
                Ok(Matrix {
                    rows: count,
                    columns: count,
                    values: (0..count * count).map(|i| Value::Number(one(i))).collect(),
                })
            }
            ("MMULT", [first, second]) => {
                let first = self.matrix(first, place)?;
                let second = self.matrix(second, place)?;
                let (a, b) = (known!(first.numbers()), known!(second.numbers()));
                if first.columns != second.rows {
                    return Ok(Some(invalid().into()));
                }
                self.sized((first.rows * second.columns) as f64)?;
                self.read((first.rows * second.columns) as u64 * first.columns as u64)?;
                let mut values = Vec::new();
                for row in a.chunks(first.columns) {
                    for column in 0..second.columns {
                        let own = b.iter().skip(column).step_by(second.columns);
                        let sum = row.iter().zip(own).map(|(a, b)| a * b).sum();
                        values.push(number(Ok(sum)));
                    }
                }
                Ok(Matrix {
                    rows: first.rows,
                    columns: second.columns,
                    values,
                })
            }
            ("MINVERSE" | "MDETERM", [own]) => {
                let own = self.matrix(own, place)?;
                let numbers = known!(own.numbers());
                if own.rows != own.columns {
                    return Ok(Some(invalid().into()));
                }
                self.read((own.rows as u64).pow(3))?;
                let (inverse, determinant) = regression::inverse(&numbers, own.rows);
                match (name, inverse) {
                    ("MDETERM", _) => Ok(number(Ok(determinant)).into()),
                    (_, None) => Err(Value::error("#NUM!")),
                    (_, Some(inverse)) if inverse[0].is_nan() => {
                        return Err(Unsupported("a table that hardly has an inverse".into()));
                    }
                    (_, Some(inverse)) => Ok(Matrix {
                        rows: own.rows,
                        columns: own.rows,
                        values: inverse.into_iter().map(|own| number(Ok(own))).collect(),
                    }),
                }
            }
            ("TEXTBEFORE" | "TEXTAFTER", [text, mark, ..]) if arguments.len() <= 6 => {
                let text = self.matrix(text, place)?;
                let own = self.matrix(mark, place)?;
                let own: Result<Vec<String>, _> = own.values.iter().map(Value::text).collect();
                let own = known!(own);
                let which = known!(self.optional(arguments, 2, 1.0, place)?).trunc();
                let folds = known!(self.optional(arguments, 3, 0.0, place)?) != 0.0;
                let has_end = known!(self.optional(arguments, 4, 0.0, place)?) != 0.0;
                let other = match arguments.get(5) {
                    Some(own) if !own.is_omitted() => self.value(own, place)?,
                    _ => Value::error("#N/A"),
                };
                let mut values = Vec::new();
                for text in &text.values {
                    self.read(1)?;
                    let text = match text.text() {
                        Ok(text) => text,
                        Err(error) => {
                            values.push(error);
                            continue;
                        }
                    };
                    let places = marks(&text, &own, folds)?;
                    let own = cut(&text, places, which, has_end, name == "TEXTBEFORE");
                    values.push(match own {
                        Ok(Some(own)) => own,
                        Ok(None) => other.clone(),
                        Err(error) => error,
                    });
                }
                Ok(Matrix { values, ..text })
            }
            ("TEXTSPLIT", [text, _, ..]) if arguments.len() <= 6 => {
                let text = known!(self.value(text, place)?.text());
                let mut own = Vec::new();
                for i in [1, 2] {
                    own.push(match arguments.get(i) {
                        Some(mark) if !mark.is_omitted() => {
                            let marks = self.matrix(mark, place)?;
                            let marks = marks.values.iter().map(Value::text);
                            known!(marks.collect::<Result<Vec<String>, _>>())
                        }
                        _ => Vec::new(),
                    });
                }
                let skips_empty = known!(self.optional(arguments, 3, 0.0, place)?) != 0.0;
                let folds = known!(self.optional(arguments, 4, 0.0, place)?) != 0.0;
                let filler = match arguments.get(5) {
                    Some(own) if !own.is_omitted() => self.value(own, place)?,
                    _ => Value::error("#N/A"),
                };
                if own.iter().all(Vec::is_empty) || own.iter().flatten().any(String::is_empty) {
                    return Ok(Some(invalid().into()));
                }
                let split = |text: &str, own: &[String]| -> Result<Vec<String>, Unsupported> {
                    let mut out = Vec::new();
                    let mut start = 0;
                    for (from, to) in marks(text, own, folds)? {
                        out.push(text[start..from].to_owned());
                        start = to;
                    }
                    out.push(text[start..].to_owned());
                    out.retain(|own| !skips_empty || !own.is_empty());
                    Ok(out)
                };
                let mut lines = Vec::new();
                for line in split(&text, &own[1])? {
                    let own = split(&line, &own[0])?.into_iter();
                    lines.push(own.map(|own| Value::Text(own.into())).collect::<Vec<_>>());
                }
                let columns = lines.iter().map(Vec::len).max().unwrap_or_default();
                self.sized((columns * lines.len()) as f64)?;
                match columns {
                    0 => Err(nothing()),
                    _ => Ok(padded(&lines, lines.len(), columns, &filler)),
                }
            }
            ("LINEST" | "LOGEST", [_, ..]) if arguments.len() <= 4 => {
                let fit = known!(self.fit(name == "LOGEST", arguments, 2, place)?);
                let has_facts = known!(self.optional(arguments, 3, 0.0, place)?) != 0.0;
                let mut lines = vec![fit.factors(name == "LOGEST")];
                if has_facts {
                    lines.extend(fit.facts());
                }
                let columns = lines[0].len();
                let lines: Vec<Vec<Value>> = lines
                    .into_iter()
                    .map(|line| {
                        line.into_iter()
                            .map(|own| own.map_or_else(|error| error, |own| number(Ok(own))))
                            .collect()
                    })
                    .collect();
                Ok(padded(&lines, lines.len(), columns, &Value::error("#N/A")))
            }
            ("TREND" | "GROWTH", [y, ..]) if arguments.len() <= 4 => {
                let fit = known!(self.fit(name == "GROWTH", arguments, 3, place)?);
                let is_given = |i: usize| arguments.get(i).is_some_and(|own| !own.is_omitted());
                let new = match (is_given(2), is_given(1)) {
                    (true, _) => self.matrix(&arguments[2], place)?,
                    (_, true) => self.matrix(&arguments[1], place)?,
                    _ => {
                        let y = self.matrix(y, place)?;
                        let values = (1..=y.values.len()).map(|i| Value::Number(i as f64));
                        Matrix {
                            values: values.collect(),
                            ..y
                        }
                    }
                };
                let numbers = known!(new.numbers());
                let count = fit.count();
                let (rows, columns) = match (count, fit.is_row) {
                    (1, _) => (new.rows, new.columns),
                    (_, false) if new.columns == count => (new.rows, 1),
                    (_, true) if new.rows == count => (1, new.columns),
                    _ => return Ok(Some(Value::error("#REF!").into())),
                };
                let places = rows * columns;
                let at = |place: usize, i: usize| match fit.is_row {
                    _ if count == 1 => numbers[place],
                    true => numbers[i * columns + place],
                    false => numbers[place * count + i],
                };
                let values = (0..places).map(|place| {
                    let own = fit.at((0..count).map(|i| at(place, i)));
                    number(Ok(if name == "GROWTH" { own.exp() } else { own }))
                });
                Ok(Matrix {
                    rows,
                    columns,
                    values: values.collect(),
                })
            }
            _ => return Err(Unsupported(format!("the function {name} in this form"))),
        };
        Ok(Some(result.unwrap_or_else(Matrix::from)))
    }

    /// The line or plane through values, for functions whose first arguments
    /// are the results and what they depend on. `constant` is the position of
    /// the argument that says whether it can be anywhere at zero.
    fn fit(
        &mut self,
        is_curve: bool,
        arguments: &[Expr],
        constant: usize,
        place: Place,
    ) -> Result<Result<Fit, Value>, Unsupported> {
        let y = self.matrix(&arguments[0], place)?;
        let results = match y.numbers() {
            Ok(own) if is_curve && own.iter().any(|own| *own <= 0.0) => {
                return Ok(Err(Value::error("#NUM!")));
            }
            Ok(own) if is_curve => own.into_iter().map(f64::ln).collect(),
            Ok(own) => own,
            Err(error) => return Ok(Err(error)),
        };
        let is_free = match self.optional(arguments, constant, 1.0, place)? {
            Ok(own) => own != 0.0,
            Err(error) => return Ok(Err(error)),
        };
        let causes = match arguments.get(1) {
            Some(own) if !own.is_omitted() => self.matrix(own, place)?,
            _ => {
                let values = (1..=results.len()).map(|i| Value::Number(i as f64));
                Matrix {
                    values: values.collect(),
                    ..y
                }
            }
        };
        let numbers = match causes.numbers() {
            Ok(own) => own,
            Err(error) => return Ok(Err(error)),
        };
        let is_row = y.rows == 1 && y.columns > 1;
        let count = results.len();
        let lists: Vec<Vec<f64>> = match (is_row, y.rows.min(y.columns)) {
            _ if (causes.rows, causes.columns) == (y.rows, y.columns) => vec![numbers],
            (false, 1) if causes.rows == count => (0..causes.columns)
                .map(|i| {
                    numbers
                        .iter()
                        .skip(i)
                        .step_by(causes.columns)
                        .copied()
                        .collect()
                })
                .collect(),
            (true, _) if causes.columns == count => {
                numbers.chunks(count).map(<[f64]>::to_vec).collect()
            }
            _ => return Ok(Err(Value::error("#REF!"))),
        };
        self.read(count as u64 * (lists.len() as u64 + 1).pow(2))?;
        let fit = Fit::new(&results, lists, is_free, is_row);
        fit.map(Ok)
            .ok_or_else(|| Unsupported("a line through values that depend on each other".into()))
    }

    /// An argument that can be left out.
    pub(crate) fn optional(
        &mut self,
        arguments: &[Expr],
        index: usize,
        usual: f64,
        place: Place,
    ) -> Result<Result<f64, Value>, Unsupported> {
        Ok(match arguments.get(index) {
            Some(own) if !own.is_omitted() => self.value(own, place)?.number(),
            _ => Ok(usual),
        })
    }

    /// Fails if a table would have too many values.
    fn sized(&mut self, count: f64) -> Result<(), Unsupported> {
        match count <= MAX_VALUES as f64 {
            true => self.read(count as u64),
            false => Err(Unsupported("a very large table".into())),
        }
    }

    /// `LET`, which gives names to values and then calculates with them.
    fn defining(
        &mut self,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Option<Matrix>, Unsupported> {
        let unknown = || Unsupported("the function LET in this form".into());
        let (pairs, rest) = arguments.as_chunks::<2>();
        let ([_, ..], [result]) = (pairs, rest) else {
            return Err(unknown());
        };
        let before = self.bound.len();
        let mut define = || {
            for [name, own] in pairs {
                let Expr::Name(name) = name else {
                    return Err(unknown());
                };
                let own = match self.target(own, place)? {
                    Some(Ok(area)) => Expr::Reference(self.reference(area)),
                    Some(Err(error)) => Expr::Value(error),
                    None => Expr::Array(self.matrix(own, place)?),
                };
                self.bound.push((name.name.to_lowercase(), Rc::new(own)));
            }
            self.matrix(result, place).map(Some)
        };
        let out = define();
        self.bound.truncate(before);
        out
    }

    /// A reference to an area that means the same everywhere.
    fn reference(&self, (sheet, range): Area) -> Reference {
        let corner = |row, column| {
            [row, column].map(|value| Index {
                value,
                is_absolute: true,
            })
        };
        Reference {
            sheet: (sheet != self.current).then(|| self.sheet(sheet).name.clone()),
            first: corner(range.top, range.left),
            last: corner(range.bottom, range.right),
        }
    }
}

/// Rows with a value where they end too early.
fn padded(lines: &[Vec<Value>], rows: usize, columns: usize, filler: &Value) -> Matrix {
    let at = |row: usize, column: usize| lines.get(row).and_then(|line| line.get(column));
    let places = (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column)));
    let values = places.map(|(row, column)| at(row, column).unwrap_or(filler).clone());
    Matrix {
        rows,
        columns,
        values: values.collect(),
    }
}
