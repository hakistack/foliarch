//! The functions of formulas.

use folio_core::calendar::{EPOCH_1904, date, first_of_month};
use folio_core::sheet::{Cell, CellValue, Comparison};

use crate::parser::Expr;
use crate::{Calculator, Place, Unsupported, Value, number};

/// What functions over many cells need.
#[derive(Clone, Debug)]
pub(crate) struct Total {
    sum: f64,
    /// Number of numbers.
    count: u32,
    /// Number of values of any kind.
    filled: u32,
    least: f64,
    most: f64,
    error: Option<Value>,
}

impl Default for Total {
    fn default() -> Self {
        Self {
            sum: 0.0,
            count: 0,
            filled: 0,
            least: f64::INFINITY,
            most: f64::NEG_INFINITY,
            error: None,
        }
    }
}

impl Total {
    fn add(&mut self, value: f64) {
        self.sum += value;
        self.count += 1;
        self.least = self.least.min(value);
        self.most = self.most.max(value);
    }

    fn merge(&mut self, other: Self) {
        self.sum += other.sum;
        self.count += other.count;
        self.filled += other.filled;
        self.least = self.least.min(other.least);
        self.most = self.most.max(other.most);
        if self.error.is_none() {
            self.error = other.error;
        }
    }
}

fn boolean(result: Result<bool, Value>) -> Value {
    result.map_or_else(|error| error, Value::Bool)
}

/// Takes away the noise of a calculation whose result should be whole.
fn whole(value: f64) -> f64 {
    let near = value.round();
    match (value - near).abs() < 1e-9 * value.abs().max(1.0) {
        true => near,
        false => value,
    }
}

impl Calculator<'_> {
    pub(crate) fn call(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Value, Unsupported> {
        // Functions that do not need all of their arguments, or need the
        // cells behind them.
        let count = arguments.len();
        match (name, count) {
            ("TRUE", 0) => return Ok(Value::Bool(true)),
            ("FALSE", 0) => return Ok(Value::Bool(false)),
            ("TODAY" | "NOW", 0) => {
                let unknown = || Unsupported("the current date, which is not known".into());
                let now = self.book.now.ok_or_else(unknown)?;
                let shift = if self.book.date_1904 { EPOCH_1904 } else { 0 };
                let time = match name {
                    "NOW" => f64::from(now.seconds()) / 86_400.0,
                    _ => 0.0,
                };
                return Ok(Value::Number((now.days() - shift) as f64 + time));
            }
            ("IF", 1..=3) => {
                let truth = match self.value(&arguments[0], place)?.truth() {
                    Ok(truth) => truth,
                    Err(error) => return Ok(error),
                };
                return match arguments.get(if truth { 1 } else { 2 }) {
                    Some(own) => self.value(own, place),
                    None => Ok(Value::Bool(truth)),
                };
            }
            ("IFERROR", 2) => {
                let value = self.value(&arguments[0], place)?;
                return match value {
                    Value::Error(_) => self.value(&arguments[1], place),
                    value => Ok(value),
                };
            }
            ("AND" | "OR" | "XOR", 1..) => return self.logical(name, arguments, place),
            ("ROW" | "COLUMN", 0..=1) => {
                let i = usize::from(name == "COLUMN");
                let index = match arguments.first() {
                    None => place.at[i],
                    Some(own) => match self.target(own, place)? {
                        Some(Ok((_, range))) => [range.top, range.left][i],
                        Some(Err(error)) => return Ok(error),
                        None => return Err(Unsupported(format!("the function {name}"))),
                    },
                };
                return Ok(Value::Number(f64::from(index + 1)));
            }
            ("SUM" | "MIN" | "MAX" | "AVERAGE" | "COUNT" | "COUNTA", 1..) => {
                let total = self.total(arguments, place)?;
                return Ok(match name {
                    "COUNT" => Value::Number(total.count.into()),
                    "COUNTA" => Value::Number(total.filled.into()),
                    _ if total.error.is_some() => total.error.unwrap_or(Value::Blank),
                    "SUM" => number(Ok(total.sum)),
                    "AVERAGE" if total.count == 0 => Value::error("#DIV/0!"),
                    "AVERAGE" => number(Ok(total.sum / f64::from(total.count))),
                    _ if total.count == 0 => Value::Number(0.0),
                    "MIN" => Value::Number(total.least),
                    _ => Value::Number(total.most),
                });
            }
            ("COUNTIF", 2) => return self.count_if(&arguments[0], &arguments[1], place),
            _ => {}
        }

        let mut values = Vec::with_capacity(count);
        for argument in arguments {
            values.push(self.value(argument, place)?);
        }
        let unknown = || Unsupported(format!("the function {name}"));
        let error = |value: &Value, others: bool| match value {
            Value::Error(code) => (code == "#N/A") != others,
            _ => false,
        };
        if let [value] = &values[..] {
            let answer = match name {
                "ISBLANK" => Some(*value == Value::Blank),
                "ISNUMBER" => Some(matches!(value, Value::Number(_))),
                "ISTEXT" => Some(matches!(value, Value::Text(_))),
                "ISNONTEXT" => Some(!matches!(value, Value::Text(_))),
                "ISLOGICAL" => Some(matches!(value, Value::Bool(_))),
                "ISERROR" => Some(matches!(value, Value::Error(_))),
                "ISNA" => Some(error(value, false)),
                "ISERR" => Some(error(value, true)),
                _ => None,
            };
            if let Some(answer) = answer {
                return Ok(Value::Bool(answer));
            }
        }
        let result = simple(name, &values, self.book.date_1904).ok_or_else(unknown)?;
        Ok(result.unwrap_or_else(|error| error))
    }

    fn logical(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Value, Unsupported> {
        let mut found: Vec<Result<bool, Value>> = Vec::new();
        for argument in arguments {
            if let Some(area) = self.target(argument, place)? {
                let area = match area {
                    Ok(area) => area,
                    Err(error) => return Ok(error),
                };
                // Text in cells does not count.
                self.visit(area, |cell| {
                    let value = Value::of(Some(cell))?;
                    if !matches!(value, Value::Text(_) | Value::Blank) {
                        found.push(value.truth());
                    }
                    Ok(())
                })?;
            } else {
                found.push(self.value(argument, place)?.truth());
            }
        }
        let found: Result<Vec<bool>, Value> = found.into_iter().collect();
        Ok(boolean(found.and_then(|found| match name {
            _ if found.is_empty() => Err(Value::error("#VALUE!")),
            "AND" => Ok(found.iter().all(|v| *v)),
            "OR" => Ok(found.iter().any(|v| *v)),
            _ => Ok(found.iter().filter(|v| **v).count() % 2 == 1),
        })))
    }

    fn total(&mut self, arguments: &[Expr], place: Place) -> Result<Total, Unsupported> {
        let mut out = Total::default();
        for argument in arguments {
            let Some(area) = self.target(argument, place)? else {
                let value = self.value(argument, place)?;
                out.filled += 1;
                match value.number() {
                    Ok(number) => out.add(number),
                    Err(error) => out.error = out.error.or(Some(error)),
                }
                continue;
            };
            let area = match area {
                Ok(area) => area,
                Err(error) => {
                    out.error = out.error.or(Some(error));
                    continue;
                }
            };
            if let Some(known) = self.totals.get(&area) {
                out.merge(known.clone());
                continue;
            }
            let mut own = Total::default();
            self.visit(area, |cell| {
                let value = Value::of(Some(cell))?;
                own.filled += u32::from(value != Value::Blank);
                match value {
                    Value::Number(value) => own.add(value),
                    Value::Error(_) if own.error.is_none() => own.error = Some(value),
                    _ => {}
                }
                Ok(())
            })?;
            self.totals.insert(area, own.clone());
            out.merge(own);
        }
        Ok(out)
    }

    fn count_if(&mut self, cells: &Expr, test: &Expr, place: Place) -> Result<Value, Unsupported> {
        let Some(area) = self.target(cells, place)? else {
            return Err(Unsupported("COUNTIF without an area".into()));
        };
        let area = match area {
            Ok(area) => area,
            Err(error) => return Ok(error),
        };
        let mut wanted = self.value(test, place)?;
        let mut comparison = Comparison::Equal;
        if let Value::Text(text) = &wanted {
            let signs = [
                ("<>", Comparison::NotEqual),
                ("<=", Comparison::LessOrEqual),
                (">=", Comparison::GreaterOrEqual),
                ("=", Comparison::Equal),
                ("<", Comparison::Less),
                (">", Comparison::Greater),
            ];
            let found = signs
                .into_iter()
                .find_map(|(sign, own)| Some((text.strip_prefix(sign)?, own)));
            let (rest, own) = found.unwrap_or((text, Comparison::Equal));
            if rest.contains(['*', '?', '~']) {
                return Err(Unsupported("COUNTIF with a pattern".into()));
            }
            comparison = own;
            wanted = match Value::Text(rest.into()).number() {
                Ok(number) => Value::Number(number),
                Err(_) => Value::Text(rest.into()),
            };
        }
        let mut count = 0u64;
        let mut filled = 0;
        let is_text = matches!(wanted, Value::Text(_));
        self.visit(area, |cell: &Cell| {
            if cell.value == CellValue::Empty {
                return Ok(());
            }
            let value = Value::of(Some(cell))?;
            let is_alike = matches!(value, Value::Text(_)) == is_text;
            let is_met = match is_alike {
                true => value
                    .is(comparison, &wanted)
                    .unwrap_or(comparison == Comparison::NotEqual),
                false => comparison == Comparison::NotEqual,
            };
            filled += 1;
            count += u64::from(is_met);
            Ok(())
        })?;
        if comparison == Comparison::NotEqual {
            let range = area.1;
            let rows = u64::from(range.bottom - range.top) + 1;
            count += rows * (u64::from(range.right - range.left) + 1) - filled;
        }
        Ok(Value::Number(count as f64))
    }
}

/// Functions of single values; `None` for an unknown name or number of
/// arguments.
fn simple(name: &str, values: &[Value], date_1904: bool) -> Option<Result<Value, Value>> {
    let text = |i: usize| values[i].text();
    let digits = |i: usize| values[i].number();
    // A number of characters or a position, which counts from one.
    let length = |i: usize, usual: f64| -> Result<usize, Value> {
        let value = values.get(i).map_or(Ok(usual), Value::number)?;
        match value >= 0.0 {
            true => Ok(value.min(1e6) as usize),
            false => Err(Value::error("#VALUE!")),
        }
    };
    let part = |text: String, from: usize, count: usize| {
        Value::Text(text.chars().skip(from).take(count).collect())
    };
    let shift = if date_1904 { EPOCH_1904 } else { 0 };
    let day = |i: usize| -> Result<i64, Value> {
        let value = digits(i)?;
        match (0.0..2_958_466.0).contains(&value) {
            true => Ok(value.floor() as i64 + shift),
            false => Err(Value::error("#NUM!")),
        }
    };
    // Excel has a 29th of February 1900 and calls day 0, which is also what an
    // empty cell counts as, the 0th of January.
    let calendar = |i: usize| {
        day(i).map(|day| match day {
            0 => (1900, 1, 0),
            1..60 => date(day + 1),
            60 => (1900, 2, 29),
            _ => date(day),
        })
    };
    let result = |value: Result<f64, Value>| value.map(|value| number(Ok(value)));
    Some(match (name, values.len()) {
        ("NOT", 1) => values[0].truth().map(|v| Value::Bool(!v)),
        ("NA", 0) => Err(Value::error("#N/A")),
        ("ISEVEN" | "ISODD", 1) => digits(0).map(|value| {
            let is_even = value.trunc() % 2.0 == 0.0;
            Value::Bool(is_even == (name == "ISEVEN"))
        }),
        ("ABS", 1) => result(digits(0).map(f64::abs)),
        ("INT", 1) => result(digits(0).map(|value| whole(value).floor())),
        ("SIGN", 1) => result(digits(0).map(|v| if v == 0.0 { 0.0 } else { v.signum() })),
        ("SQRT", 1) => result(
            digits(0)
                .map(f64::sqrt)
                .map(|v| if v.is_nan() { f64::INFINITY } else { v }),
        ),
        ("MOD", 2) => digits(0).and_then(|a| {
            let b = digits(1)?;
            match b == 0.0 {
                true => Err(Value::error("#DIV/0!")),
                false => Ok(number(Ok(a - b * whole(a / b).floor()))),
            }
        }),
        ("ROUND" | "ROUNDUP" | "ROUNDDOWN", 2) => digits(0).and_then(|value| {
            let places = digits(1)?.clamp(-300.0, 300.0) as i32;
            let unit = 10f64.powi(places);
            // Halves are as much subject to noise as whole numbers.
            let scaled = whole(value.abs() * unit * 2.0) / 2.0;
            let rounded = match name {
                "ROUND" => scaled.round(),
                "ROUNDUP" => scaled.ceil(),
                _ => scaled.floor(),
            };
            Ok(number(Ok(rounded / unit * value.signum())))
        }),
        ("FLOOR", 2) => digits(0).and_then(|value| {
            let step = digits(1)?;
            match (value, step) {
                (0.0, _) => Ok(Value::Number(0.0)),
                (_, 0.0) => Err(Value::error("#DIV/0!")),
                _ if value > 0.0 && step < 0.0 => Err(Value::error("#NUM!")),
                _ => Ok(number(Ok(whole(value / step).floor() * step))),
            }
        }),
        ("LEN", 1) => text(0).map(|text| Value::Number(text.encode_utf16().count() as f64)),
        ("TRIM", 1) => text(0).map(|text| {
            let words: Vec<_> = text.split(' ').filter(|word| !word.is_empty()).collect();
            Value::Text(words.join(" "))
        }),
        ("UPPER", 1) => text(0).map(|text| Value::Text(text.to_uppercase())),
        ("LOWER", 1) => text(0).map(|text| Value::Text(text.to_lowercase())),
        ("EXACT", 2) => text(0).and_then(|a| Ok(Value::Bool(a == text(1)?))),
        ("LEFT", 1..=2) => text(0).and_then(|text| Ok(part(text, 0, length(1, 1.0)?))),
        ("RIGHT", 1..=2) => text(0).and_then(|text| {
            let count = length(1, 1.0)?;
            let all = text.chars().count();
            Ok(part(text, all.saturating_sub(count), count))
        }),
        ("MID", 3) => text(0).and_then(|text| match length(1, 0.0)? {
            0 => Err(Value::error("#VALUE!")),
            from => Ok(part(text, from - 1, length(2, 0.0)?)),
        }),
        ("SEARCH" | "FIND", 2..=3) => {
            let is_exact = name == "FIND";
            if !is_exact && text(0).is_ok_and(|own| own.contains(['*', '?', '~'])) {
                return None;
            }
            text(0).and_then(|own| {
                let fold = |text: String| -> Vec<char> {
                    match is_exact {
                        true => text.chars().collect(),
                        false => text.chars().flat_map(char::to_lowercase).collect(),
                    }
                };
                let (own, all) = (fold(own), fold(text(1)?));
                let from = length(2, 1.0)?;
                let missing = || Value::error("#VALUE!");
                let rest = all.get(from.checked_sub(1).ok_or_else(missing)?..);
                let rest = rest.ok_or_else(missing)?;
                let found = match own.is_empty() {
                    true => Some(0),
                    false => rest.windows(own.len()).position(|part| part == own),
                };
                let found = found.ok_or_else(missing)?;
                Ok(Value::Number((from + found) as f64))
            })
        }
        ("YEAR", 1) => calendar(0).map(|date| Value::Number(date.0 as f64)),
        ("MONTH", 1) => calendar(0).map(|date| Value::Number(date.1.into())),
        ("DAY", 1) => calendar(0).map(|date| Value::Number(date.2.into())),
        ("WEEKDAY", 1..=2) => day(0).and_then(|day| {
            // Day 0 was a Saturday.
            let from_sunday = (day + 6).rem_euclid(7);
            let from_monday = (day + 5).rem_euclid(7);
            Ok(Value::Number(match length(1, 1.0)? {
                1 => from_sunday + 1,
                2 => from_monday + 1,
                3 => from_monday,
                _ => return Err(Value::error("#NUM!")),
            } as f64))
        }),
        ("DATE", 3) => digits(0).and_then(|year| {
            let (month, day) = (digits(1)?, digits(2)?);
            let year = if year < 1900.0 { year + 1900.0 } else { year };
            if !(1900.0..10_000.0).contains(&year) || month.abs() > 1e5 || day.abs() > 1e7 {
                return Err(Value::error("#NUM!"));
            }
            let months = year as i64 * 12 + month as i64 - 1;
            let first = first_of_month(months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
            Ok(Value::Number((first + day as i64 - 1 - shift) as f64))
        }),
        ("EDATE" | "EOMONTH", 2) => day(0).and_then(|from| {
            let count = digits(1)?;
            if count.abs() > 1e5 {
                return Err(Value::error("#NUM!"));
            }
            let (year, month, day) = date(from);
            let months = year * 12 + i64::from(month) - 1 + count as i64;
            let first = |months: i64| {
                first_of_month(months.div_euclid(12), months.rem_euclid(12) as u32 + 1)
            };
            let end = first(months + 1) - 1;
            let day = match name {
                "EDATE" => (first(months) + i64::from(day) - 1).min(end),
                _ => end,
            };
            Ok(Value::Number((day - shift) as f64))
        }),
        _ => return None,
    })
}
