//! The functions of formulas.

use foliarch_core::calendar::{EPOCH_1904, date, excel_date, first_of_month};
use foliarch_core::sheet::{CellRange, Comparison, MAX_COLUMNS, MAX_ROWS};

use crate::bessel::bessel;
use crate::bonds::bonds;
use crate::complex::complex;
use crate::convert::convert;
use crate::distribution::distribution;
use crate::finance::finance;
use crate::matrix::{Matrix, has_constant};
use crate::parser::Expr;
use crate::statistics::exclusive;
use crate::technical::technical;
use crate::text::{Pattern, date_of_year, read_moment, text};
use crate::value_format::{format_number, needs_translation, show_text};
use crate::{Area, Calculator, Place, Unsupported, Value, number};

/// What functions over many cells need.
#[derive(Clone, Debug)]
pub(crate) struct Total {
    sum: f64,
    /// Number of numbers.
    pub(crate) count: u32,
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

/// The last day of the year 9999.
const LAST_DAY: i64 = 2_958_465;

/// Takes away the noise of a calculation whose result should be whole.
pub(crate) fn whole(value: f64) -> f64 {
    let near = value.round();
    // The digits after the point of large numbers are no noise.
    match (value - near).abs() < (5e-15 * value.abs()).min(0.01) {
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
            ("IFERROR" | "IFNA", 2) => {
                let value = self.value(&arguments[0], place)?;
                return match &value {
                    Value::Error(code) if name == "IFERROR" || code == "#N/A" => {
                        self.value(&arguments[1], place)
                    }
                    _ => Ok(value),
                };
            }
            ("IFS", 2..) if count.is_multiple_of(2) => {
                for pair in arguments.as_chunks::<2>().0 {
                    match self.value(&pair[0], place)?.truth() {
                        Ok(true) => return self.value(&pair[1], place),
                        Ok(false) => {}
                        Err(error) => return Ok(error),
                    }
                }
                return Ok(Value::error("#N/A"));
            }
            ("SWITCH", 3..) => {
                let wanted = self.value(&arguments[0], place)?;
                if matches!(wanted, Value::Error(_)) {
                    return Ok(wanted);
                }
                for pair in arguments[1..].chunks(2) {
                    let [own, result] = pair else {
                        return self.value(&pair[0], place);
                    };
                    let own = self.value(own, place)?;
                    match own.is(Comparison::Equal, &wanted) {
                        Ok(true) => return self.value(result, place),
                        Ok(false) => {}
                        Err(error) => return Ok(error),
                    }
                }
                return Ok(Value::error("#N/A"));
            }
            ("CHOOSE", 2..) => {
                let index = match self.value(&arguments[0], place)?.number() {
                    Ok(index) => index.clamp(0.0, 1e6) as usize,
                    Err(error) => return Ok(error),
                };
                return match arguments.get(index).filter(|_| index > 0) {
                    Some(own) => self.value(own, place),
                    None => Ok(Value::error("#VALUE!")),
                };
            }
            ("HYPERLINK", 1..=2) => return self.value(&arguments[count - 1], place),
            ("SUBTOTAL", 2..) => return self.subtotal(arguments, place),
            ("AGGREGATE", 3..) => return self.aggregate(arguments, place),
            ("SINGLE", 1) => {
                let was = std::mem::replace(&mut self.is_array, false);
                let out = self.value(&arguments[0], place);
                self.is_array = was;
                return out;
            }
            ("TYPE", 1) if has_constant(&arguments[0]) => return Ok(Value::Number(64.0)),
            ("IMSUM" | "IMPRODUCT", 1..) => return self.complex_total(name, arguments, place),
            ("SHEETS", 0) => return Ok(Value::Number(self.book.sheets.len() as f64)),
            ("SHEET", 0) if self.current < self.book.sheets.len() => {
                return Ok(Value::Number(self.current as f64 + 1.0));
            }
            ("SHEET" | "ISFORMULA", 1) => {
                let (sheet, range) = match self.target(&arguments[0], place)? {
                    Some(Ok(area)) => area,
                    Some(Err(error)) => return Ok(error),
                    None => return Err(Unsupported(format!("the function {name} in this form"))),
                };
                if name == "SHEET" {
                    return Ok(Value::Number(sheet as f64 + 1.0));
                }
                self.read(1)?;
                let cell = self.sheet(sheet).cells.get(&(range.top, range.left));
                return Ok(Value::Bool(cell.is_some_and(|cell| cell.formula.is_some())));
            }
            ("SUMPRODUCT", 1..) => {
                let mut parts = Vec::new();
                for argument in arguments {
                    parts.push(self.with_arrays(|own| own.matrix(argument, place))?);
                }
                let first = &parts[0];
                let is_alike =
                    |part: &Matrix| (part.rows, part.columns) == (first.rows, first.columns);
                if !parts.iter().all(is_alike) {
                    return Ok(Value::error("#VALUE!"));
                }
                let mut sum = 0.0;
                for i in 0..first.values.len() {
                    let mut product = 1.0;
                    for part in &parts {
                        product *= match &part.values[i] {
                            Value::Number(value) => *value,
                            error @ Value::Error(_) => return Ok(error.clone()),
                            Value::Text(_) if first.values.len() == 1 => {
                                return Ok(Value::error("#VALUE!"));
                            }
                            _ => 0.0,
                        };
                    }
                    sum += product;
                }
                return Ok(number(Ok(sum)));
            }
            ("COUNTBLANK", 1) => {
                let area = match self.target(&arguments[0], place)? {
                    Some(Ok(area)) => area,
                    Some(Err(error)) => return Ok(error),
                    None => return Err(Unsupported("COUNTBLANK without an area".into())),
                };
                let range = area.1;
                let list = self.list(area)?;
                self.read(list.len() as u64 / 8)?;
                let is_filled = |(_, value): &&(u64, Value)| *value != Value::Text("".into());
                let filled = list.iter().filter(is_filled).count();
                let rows = f64::from(range.bottom - range.top) + 1.0;
                let columns = f64::from(range.right - range.left) + 1.0;
                return Ok(Value::Number(rows * columns - filled as f64));
            }
            ("MODE" | "MODE.SNGL", 2..) => {
                return Err(Unsupported("MODE of many lists".into()));
            }
            (
                "MEDIAN" | "MODE" | "MODE.SNGL" | "AVEDEV" | "DEVSQ" | "STDEV" | "STDEV.S"
                | "STDEV.P" | "STDEVP" | "VAR" | "VAR.S" | "VAR.P" | "VARP" | "PRODUCT" | "SUMSQ",
                1..,
            ) => {
                let numbers = self.numbers(arguments, place)?;
                return Ok(numbers.map_or_else(|error| error, |own| statistic(name, &own)));
            }
            (
                "LARGE" | "SMALL" | "PERCENTILE" | "PERCENTILE.INC" | "QUARTILE" | "QUARTILE.INC",
                2,
            ) => {
                let numbers = self.numbers(&arguments[..1], place)?;
                let which = self.value(&arguments[1], place)?.number();
                let (numbers, which) = match (numbers, which) {
                    (Ok(numbers), Ok(which)) => (numbers, which),
                    (Err(error), _) | (_, Err(error)) => return Ok(error),
                };
                return Ok(ranked(name, &numbers, which));
            }
            ("RANK" | "RANK.EQ", 2..=3) => {
                let own = self.value(&arguments[0], place)?.number();
                let numbers = self.numbers(&arguments[1..2], place)?;
                let is_rising = match arguments.get(2) {
                    Some(order) => self.value(order, place)?.truth(),
                    None => Ok(false),
                };
                let (own, numbers, is_rising) = match (own, numbers, is_rising) {
                    (Ok(own), Ok(numbers), Ok(is_rising)) => (own, numbers, is_rising),
                    (Err(error), ..) | (_, Err(error), _) | (.., Err(error)) => return Ok(error),
                };
                if !numbers.contains(&own) {
                    return Ok(Value::error("#N/A"));
                }
                let before = numbers.iter().filter(|other| match is_rising {
                    true => **other < own,
                    false => **other > own,
                });
                return Ok(Value::Number(before.count() as f64 + 1.0));
            }
            ("NPV", 2..) => {
                let rate = self.value(&arguments[0], place)?.number();
                let numbers = self.numbers(&arguments[1..], place)?;
                return Ok(match (rate, numbers) {
                    (Ok(rate), Ok(numbers)) => {
                        let values = numbers.iter().zip(1..);
                        let values = values.map(|(value, i)| value / (1.0 + rate).powi(i));
                        number(Ok(values.sum()))
                    }
                    (Err(error), _) | (_, Err(error)) => error,
                });
            }
            ("T" | "N", 1) => {
                // Of an area, the first cell counts.
                if let Some(Ok((sheet, range))) = self.target(&arguments[0], place)? {
                    self.read(1)?;
                    let own = self.content(sheet, range.top, range.left)?;
                    return Ok(match (name, own) {
                        (_, own @ Value::Error(_)) => own,
                        ("T", own @ Value::Text(_)) => own,
                        ("T", _) => Value::Text("".into()),
                        (_, Value::Text(_)) => Value::Number(0.0),
                        (_, own) => number(own.number()),
                    });
                }
            }
            ("IRR", 1..=2) => {
                let numbers = self.numbers(&arguments[..1], place)?;
                let guess = match arguments.get(1) {
                    Some(own) => self.value(own, place)?.number(),
                    None => Ok(0.1),
                };
                let (numbers, guess) = match (numbers, guess) {
                    (Ok(numbers), Ok(guess)) => (numbers, guess),
                    (Err(error), _) | (_, Err(error)) => return Ok(error),
                };
                let has = |is_own: fn(&f64) -> bool| numbers.iter().any(is_own);
                if !has(|value| *value > 0.0) || !has(|value| *value < 0.0) {
                    return Ok(Value::error("#NUM!"));
                }
                self.read(numbers.len() as u64 * 10)?;
                let worth = |rate: f64| {
                    let values = numbers.iter().rev();
                    values.fold(0.0, |sum, value| sum / (1.0 + rate) + value)
                };
                let found = root(worth, guess).map(Value::Number);
                return found
                    .ok_or_else(|| Unsupported("the function IRR of these numbers".into()));
            }
            ("MAXA" | "MINA" | "AVERAGEA", 1..) => {
                let numbers = self.numbers_and_texts(arguments, place)?;
                let name = name.trim_end_matches('A');
                return Ok(numbers.map_or_else(|error| error, |own| statistic(name, &own)));
            }
            ("ISREF", 1) => {
                let is_area = matches!(self.target(&arguments[0], place)?, Some(Ok(_)));
                return Ok(Value::Bool(is_area));
            }
            ("CONCAT", 1..) => return self.joined("", false, arguments, place),
            ("TEXTJOIN", 3..) => {
                let between = self.target(&arguments[0], place)?;
                let has_many = |(_, own): Area| (own.top, own.left) != (own.bottom, own.right);
                if matches!(between, Some(Ok(area)) if has_many(area))
                    || has_constant(&arguments[0])
                {
                    return Err(Unsupported("TEXTJOIN with many separators".into()));
                }
                let between = self.value(&arguments[0], place)?.text();
                let skips_empty = self.value(&arguments[1], place)?.truth();
                return match (between, skips_empty) {
                    (Ok(between), Ok(skips_empty)) => {
                        self.joined(&between, skips_empty, &arguments[2..], place)
                    }
                    (Err(error), _) | (_, Err(error)) => Ok(error),
                };
            }
            ("NETWORKDAYS" | "WORKDAY", 2..=3) | ("NETWORKDAYS.INTL" | "WORKDAY.INTL", 2..=4) => {
                let from = self.value(&arguments[0], place)?;
                let to = self.value(&arguments[1], place)?;
                let is_free_choice = name.ends_with("INTL");
                let rest = match arguments.get(2) {
                    Some(own) if is_free_choice && !own.is_omitted() => {
                        weekend(&self.value(own, place)?)
                    }
                    _ => weekend(&Value::Number(1.0)),
                };
                let rest = match rest {
                    Ok(rest) => rest,
                    Err(error) => return Ok(error),
                };
                let from_free = count.min(if is_free_choice { 3 } else { 2 });
                let free = self.values(&arguments[from_free..], place)?;
                if free.iter().any(|day| matches!(day, Value::Text(_))) {
                    return Err(Unsupported("holidays that are text".into()));
                }
                let free: Result<Vec<f64>, Value> = free.iter().map(Value::number).collect();
                self.read(10_000)?;
                let name = name.trim_end_matches(".INTL");
                return Ok(free
                    .and_then(|free| workdays(name, [&from, &to], &free, rest, self.book.date_1904))
                    .unwrap_or_else(|error| error));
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
            (
                "COUNTIF" | "COUNTIFS" | "SUMIF" | "SUMIFS" | "AVERAGEIF" | "AVERAGEIFS" | "MAXIFS"
                | "MINIFS",
                2..,
            ) => return self.conditional(name, arguments, place),
            _ => {
                if let Some(value) = self.look_up(name, arguments, place)? {
                    return Ok(value);
                }
                if let Some(value) = self.listed(name, arguments, place)? {
                    return Ok(value);
                }
                if let Some(table) = self.tabled(name, arguments, place)? {
                    return Ok(table.at(0, 0));
                }
                if let Some(value) = self.database(name, arguments, place)? {
                    return Ok(value);
                }
            }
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
        if name == "ERROR.TYPE" && count == 1 {
            let codes = [
                "#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A",
            ];
            let own = codes
                .iter()
                .position(|code| values[0] == Value::error(code));
            return Ok(own.map_or(Value::error("#N/A"), |own| Value::Number(own as f64 + 1.0)));
        }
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
        // What takes long, in cells. Dates stand for the payments up to them.
        let size = |i: usize| values.get(i).and_then(|own: &Value| own.number().ok());
        let size = |i: usize| size(i).unwrap_or_default().max(0.0);
        let cost = match name {
            "DURATION" | "MDURATION" | "ACCRINT" => size(1) / 80.0,
            "VDB" => size(2),
            "AMORDEGRC" => size(4),
            "ODDFPRICE" | "ODDFYIELD" | "ODDLPRICE" | "ODDLYIELD" => size(1) / 80.0,
            "BESSELI" | "BESSELJ" | "BESSELK" | "BESSELY" => size(1),
            _ if ["INV", "BINOM", "HYPGEOM", "POISSON"]
                .iter()
                .any(|part| name.contains(part)) =>
            {
                // Sums get longer with the numbers.
                1_000.0 + 3.0 * (0..values.len()).map(size).fold(0.0, f64::max).sqrt()
            }
            _ => 0.0,
        };
        self.read(cost.min(1e5) as u64)?;
        if let ("VALUE" | "DATEVALUE", [Value::Text(own)], Some(now)) =
            (name, &values[..], self.book.now)
            && let Some(day) = date_of_year(own, date(now.days()).0)
        {
            let shift = if self.book.date_1904 { EPOCH_1904 } else { 0 };
            return Ok(Value::Number(day - shift as f64));
        }
        // In languages without characters of two bytes, bytes are characters.
        let name = match name {
            "LENB" | "LEFTB" | "RIGHTB" | "MIDB" | "FINDB" | "SEARCHB" | "REPLACEB" => {
                name.trim_end_matches('B')
            }
            _ => name,
        };
        if name == "SEARCH"
            && let [Value::Text(own), Value::Text(all), ..] = &values[..]
            && let Some(pattern) = Pattern::read(own)
        {
            self.read(pattern.at_start().search_cost(all))?;
        }
        let result = simple(name, &values, self.book.date_1904);
        let result = result.or_else(|| technical(name, &values));
        let result = result.or_else(|| distribution(name, &values));
        let result = result.or_else(|| finance(name, &values));
        let result = match result {
            Some(result) => Some(result),
            None => {
                // These take longer than others.
                self.read(500)?;
                let result = bonds(name, &values, self.book.date_1904);
                let result = result.or_else(|| complex(name, &values));
                let result = result.or_else(|| bessel(name, &values));
                result.or_else(|| convert(name, &values))
            }
        };
        let result = result.ok_or_else(unknown)?;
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
                self.visit(area, |_, _, value| {
                    if !matches!(value, Value::Text(_) | Value::Blank) {
                        found.push(value.truth());
                    }
                })?;
            } else if self.has_many(argument) {
                let values = self.matrix(argument, place)?.values.into_iter();
                let values = values.filter(|value| !matches!(value, Value::Text(_)));
                found.extend(values.map(|value| value.truth()));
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

    pub(crate) fn total(&mut self, arguments: &[Expr], place: Place) -> Result<Total, Unsupported> {
        let mut out = Total::default();
        for argument in arguments {
            let Some(area) = self.target(argument, place)? else {
                if self.has_many(argument) {
                    for value in self.matrix(argument, place)?.values {
                        out.filled += u32::from(value != Value::Blank);
                        match value {
                            Value::Number(value) => out.add(value),
                            Value::Error(_) => out.error = out.error.or(Some(value)),
                            _ => {}
                        }
                    }
                    continue;
                }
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
            self.visit(area, |_, _, value| {
                own.filled += u32::from(value != Value::Blank);
                match value {
                    Value::Number(value) => own.add(value),
                    Value::Error(_) if own.error.is_none() => own.error = Some(value),
                    _ => {}
                }
            })?;
            self.totals.insert(area, own.clone());
            out.merge(own);
        }
        Ok(out)
    }

    /// The numbers of a list, without other values in cells.
    pub(crate) fn numbers(
        &mut self,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Result<Vec<f64>, Value>, Unsupported> {
        let mut out = Vec::new();
        for value in self.values(arguments, place)? {
            match value {
                Value::Number(value) => out.push(value),
                Value::Error(_) => return Ok(Err(value)),
                _ => {}
            }
        }
        Ok(Ok(out))
    }

    /// The numbers of a list in which texts count as zero.
    pub(crate) fn numbers_and_texts(
        &mut self,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Result<Vec<f64>, Value>, Unsupported> {
        let values = self.values(arguments, place)?.into_iter();
        let numbers = values.map(|value| match value {
            Value::Text(_) => Ok(0.0),
            value => value.number(),
        });
        Ok(numbers.collect())
    }

    /// The values of a list that are not empty. Those that stand in the formula
    /// itself are numbers if possible.
    fn values(&mut self, arguments: &[Expr], place: Place) -> Result<Vec<Value>, Unsupported> {
        let mut out = Vec::new();
        for argument in arguments {
            match self.target(argument, place)? {
                Some(Ok(area)) => {
                    let list = self.list(area)?;
                    self.read(list.len() as u64 / 8)?;
                    out.extend(list.iter().map(|(_, value)| value.clone()));
                }
                Some(Err(error)) => out.push(error),
                None if self.has_many(argument) => {
                    out.extend(self.matrix(argument, place)?.values);
                }
                None => {
                    let value = self.value(argument, place)?;
                    out.push(number(value.number()));
                }
            }
        }
        Ok(out)
    }

    /// Whether an argument that is no area has many values.
    pub(crate) fn has_many(&self, argument: &Expr) -> bool {
        match argument {
            Expr::Name(_) => true,
            Expr::Value(_) | Expr::Omitted => false,
            _ => self.is_array || has_constant(argument),
        }
    }

    /// Joins texts, with a text between them.
    fn joined(
        &mut self,
        between: &str,
        skips_empty: bool,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Value, Unsupported> {
        let mut out = String::new();
        let mut is_first = true;
        for argument in arguments {
            let values = match self.target(argument, place)? {
                Some(Ok(area)) => self.cells(area)?.values,
                Some(Err(error)) => return Ok(error),
                None if self.has_many(argument) => self.matrix(argument, place)?.values,
                None => vec![self.value(argument, place)?],
            };
            for value in values {
                let own = match value.text() {
                    Ok(own) => own,
                    Err(error) => return Ok(error),
                };
                if skips_empty && own.is_empty() {
                    continue;
                }
                if !is_first {
                    out += between;
                }
                is_first = false;
                out += &own;
                if out.len() > MAX_JOINED {
                    return Ok(Value::error("#VALUE!"));
                }
            }
        }
        Ok(text(out).unwrap_or_else(|error| error))
    }

    /// `SUBTOTAL`, which leaves out others of its kind.
    fn subtotal(&mut self, arguments: &[Expr], place: Place) -> Result<Value, Unsupported> {
        let kind = match self.value(&arguments[0], place)?.number() {
            Ok(kind) => kind,
            Err(error) => return Ok(error),
        };
        let (kind, skips_hidden) = match kind {
            101.0..112.0 => (kind as usize - 100, true),
            1.0..12.0 => (kind as usize, false),
            _ => return Ok(Value::error("#VALUE!")),
        };
        let skips = [true, skips_hidden, false];
        let numbers = self.shown_numbers(kind, &arguments[1..], skips, place)?;
        Ok(numbers.map_or_else(|error| error, |own| statistic(TOTALS[kind - 1], &own)))
    }

    /// `AGGREGATE`, which can leave out more than `SUBTOTAL`.
    fn aggregate(&mut self, arguments: &[Expr], place: Place) -> Result<Value, Unsupported> {
        let mut own = [0.0; 2];
        for (own, argument) in own.iter_mut().zip(arguments) {
            *own = match self.value(argument, place)?.number() {
                Ok(own) => own.trunc(),
                Err(error) => return Ok(error),
            };
        }
        let [kind, options] = own;
        if !(1.0..=19.0).contains(&kind) || !(0.0..=7.0).contains(&options) {
            return Ok(Value::error("#VALUE!"));
        }
        let (kind, options) = (kind as usize, options as u32);
        let skips = [
            options < 4,
            options % 2 == 1,
            matches!(options, 2 | 3 | 6 | 7),
        ];
        let name = TOTALS[kind - 1];
        if kind < 14 {
            let numbers = self.shown_numbers(kind, &arguments[2..], skips, place)?;
            return Ok(numbers.map_or_else(|error| error, |own| statistic(name, &own)));
        }
        let [_, _, list, which] = arguments else {
            return Ok(Value::error("#VALUE!"));
        };
        let numbers = match self.target(list, place)? {
            Some(_) => self.shown_numbers(kind, std::slice::from_ref(list), skips, place)?,
            // Calculated values have no rows that could be hidden.
            None => {
                let values = self.with_arrays(|own| own.matrix(list, place))?.values;
                let mut values = values.into_iter();
                let is_known = |value: &Value| !skips[2] || !matches!(value, Value::Error(_));
                values.try_fold(Vec::new(), |mut out, value| {
                    match value {
                        Value::Number(own) => out.push(own),
                        Value::Error(_) if is_known(&value) => return Err(value),
                        _ => {}
                    }
                    Ok(out)
                })
            }
        };
        let which = self.value(which, place)?.number();
        Ok(match (numbers, which) {
            (Ok(numbers), Ok(which)) => ranked(name, &numbers, which),
            (Err(error), _) | (_, Err(error)) => error,
        })
    }

    /// The numbers of areas without other totals, hidden rows or errors, if
    /// those are skipped. For the kinds that count, there is a one for all that
    /// counts.
    fn shown_numbers(
        &mut self,
        kind: usize,
        arguments: &[Expr],
        [skips_totals, skips_hidden, skips_errors]: [bool; 3],
        place: Place,
    ) -> Result<Result<Vec<f64>, Value>, Unsupported> {
        let mut numbers = Vec::new();
        let mut failure = None;
        for argument in arguments {
            let area = match self.target(argument, place)? {
                Some(Ok(area)) => area,
                Some(Err(error)) => return Ok(Err(error)),
                None => return Err(Unsupported("subtotals of calculated values".into())),
            };
            let sheet = self.sheet(area.0);
            // Rows that a filter hides never count.
            let is_hidden = |row: u32| {
                let own = sheet.rows.get(&row).unwrap_or(&sheet.default_row);
                let is_filtered = |own: &CellRange| (own.top..=own.bottom).contains(&row);
                own.hidden && (skips_hidden || sheet.filters.iter().any(is_filtered))
            };
            let mut length = 0;
            self.visit(area, |row, column, value| {
                let formula = sheet.cells.get(&(row, column));
                let formula = formula.and_then(|cell| cell.formula.as_deref());
                let is_total = skips_totals
                    && formula.is_some_and(|formula| {
                        length += formula.len() as u64;
                        let formula = formula.to_ascii_uppercase();
                        formula.contains("SUBTOTAL(") || formula.contains("AGGREGATE(")
                    });
                if is_total || is_hidden(row) {
                    return;
                }
                match value {
                    Value::Number(_) if kind == 2 => numbers.push(1.0),
                    Value::Number(value) if kind != 3 => numbers.push(value),
                    Value::Error(_) if skips_errors || kind == 2 => {}
                    value if kind == 3 => {
                        numbers.extend((value != Value::Blank).then_some(1.0));
                    }
                    Value::Error(_) if failure.is_none() => failure = Some(value),
                    _ => {}
                }
            })?;
            self.read(length / 64)?;
        }
        Ok(failure.map_or(Ok(numbers), Err))
    }
}

/// What the numbers of `SUBTOTAL` and `AGGREGATE` mean. Those that count add up
/// ones.
const TOTALS: [&str; 19] = [
    "AVERAGE",
    "SUM",
    "SUM",
    "MAX",
    "MIN",
    "PRODUCT",
    "STDEV.S",
    "STDEV.P",
    "SUM",
    "VAR.S",
    "VAR.P",
    "MEDIAN",
    "MODE.SNGL",
    "LARGE",
    "SMALL",
    "PERCENTILE.INC",
    "QUARTILE.INC",
    "PERCENTILE.EXC",
    "QUARTILE.EXC",
];

/// The number at a place in the order of others, or below which a part of them
/// is.
fn ranked(name: &str, numbers: &[f64], which: f64) -> Value {
    let count = numbers.len();
    let part = match name {
        "LARGE" | "SMALL" => (which.ceil() - 1.0) / (count.max(2) - 1) as f64,
        "PERCENTILE.EXC" => return number(exclusive(numbers, which)),
        "QUARTILE.EXC" => return number(exclusive(numbers, which.trunc() / 4.0)),
        "QUARTILE" | "QUARTILE.INC" => which.trunc() / 4.0,
        _ => which,
    };
    if count == 0
        || !(0.0..=1.0).contains(&part)
        || part > 0.0 && which > count as f64 && name.len() == 5
    {
        return Value::error("#NUM!");
    }
    Value::Number(match name {
        "LARGE" => sorted(numbers)[count - which.ceil() as usize],
        "SMALL" => sorted(numbers)[which.ceil() as usize - 1],
        _ => quantile(numbers, part),
    })
}

/// Bytes of joined texts, which are cut to the length of a cell afterwards.
const MAX_JOINED: usize = 200_000;

/// Facts about a list of numbers.
pub(crate) fn statistic(name: &str, numbers: &[f64]) -> Value {
    let count = numbers.len() as f64;
    let sum: f64 = numbers.iter().sum();
    let least = |count: f64| {
        if count < 1.0 {
            Err(Value::error("#DIV/0!"))
        } else {
            Ok(count)
        }
    };
    let variance = |divisor: f64| {
        let divisor = least(divisor)?;
        // Equal numbers have no variance, however large they are.
        let first = numbers[0];
        let mean = first + numbers.iter().map(|value| value - first).sum::<f64>() / count;
        let squares = numbers.iter().map(|value| (value - mean).powi(2));
        Ok(squares.sum::<f64>() / divisor)
    };
    number(match name {
        "SUM" => Ok(sum),
        "AVERAGE" => least(count).map(|count| sum / count),
        "MIN" if numbers.is_empty() => Ok(0.0),
        "MIN" => Ok(numbers.iter().copied().fold(f64::INFINITY, f64::min)),
        "MAX" if numbers.is_empty() => Ok(0.0),
        "MAX" => Ok(numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        "PRODUCT" if numbers.is_empty() => Ok(0.0),
        "PRODUCT" => Ok(numbers.iter().product()),
        "SUMSQ" => Ok(numbers.iter().map(|value| value * value).sum()),
        "MEDIAN" if numbers.is_empty() => Err(Value::error("#NUM!")),
        "MEDIAN" => Ok(quantile(numbers, 0.5)),
        "MODE" | "MODE.SNGL" => mode(numbers).ok_or_else(|| Value::error("#N/A")),
        "DEVSQ" | "AVEDEV" if numbers.is_empty() => Err(Value::error("#NUM!")),
        "DEVSQ" => variance(count).map(|value| value * count),
        "AVEDEV" => {
            let distances = numbers.iter().map(|value| (value - sum / count).abs());
            Ok(distances.sum::<f64>() / count)
        }
        "VAR.S" | "VAR" => variance(count - 1.0),
        "VAR.P" | "VARP" => variance(count),
        "STDEV.S" | "STDEV" => variance(count - 1.0).map(f64::sqrt),
        _ => variance(count).map(f64::sqrt),
    })
}

/// The number that occurs most often, and first of those.
fn mode(numbers: &[f64]) -> Option<f64> {
    let sorted = sorted(numbers);
    let runs = sorted.chunk_by(|a, b| a == b);
    let most = runs
        .clone()
        .map(<[f64]>::len)
        .max()
        .filter(|most| *most > 1)?;
    let often: Vec<f64> = runs
        .filter(|run| run.len() == most)
        .map(|run| run[0])
        .collect();
    let is_often = |own: &&f64| often.binary_search_by(|other| other.total_cmp(own)).is_ok();
    numbers.iter().find(is_often).copied()
}

pub(crate) fn sorted(numbers: &[f64]) -> Vec<f64> {
    let mut sorted = numbers.to_vec();
    sorted.sort_unstable_by(f64::total_cmp);
    sorted
}

/// The number below which a part of others is.
pub(crate) fn quantile(numbers: &[f64], part: f64) -> f64 {
    let sorted = sorted(numbers);
    let at = part * (sorted.len() - 1) as f64;
    let below = sorted[at.floor() as usize];
    below + (sorted[at.ceil() as usize] - below) * at.fract()
}

/// Functions of single values; `None` for an unknown name or number of
/// arguments.
fn simple(name: &str, values: &[Value], date_1904: bool) -> Option<Result<Value, Value>> {
    let string = |i: usize| values[i].text();
    let digits = |i: usize| values[i].number_in(date_1904);
    // A number of characters or a position, which counts from one.
    let length = |i: usize, usual: f64| -> Result<usize, Value> {
        let value = values.get(i).map_or(Ok(usual), Value::number)?;
        match value >= 0.0 {
            true => Ok(value.min(1e6) as usize),
            false => Err(Value::error("#VALUE!")),
        }
    };
    let part = |text: String, from: usize, count: usize| {
        Value::Text(
            text.chars()
                .skip(from)
                .take(count)
                .collect::<String>()
                .into(),
        )
    };
    let shift = if date_1904 { EPOCH_1904 } else { 0 };
    let day = |i: usize| -> Result<i64, Value> {
        let value = digits(i)?;
        match (0.0..2_958_466.0).contains(&value) {
            true => Ok(value.floor() as i64 + shift),
            false => Err(Value::error("#NUM!")),
        }
    };
    // Day 0 is also what an empty cell counts as.
    let calendar = |i: usize| day(i).map(excel_date);
    // The first day of a month that is counted from the year 0.
    let first_day = |months: i64| {
        let first = first_of_month(months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
        first - i64::from(!date_1904 && months <= 1900 * 12 + 1)
    };
    let week = |day: i64| {
        // The Thursday of a week decides about its year.
        let thursday = day - (day + 5).rem_euclid(7) + 3;
        let first = first_of_month(date(thursday).0, 1);
        Value::Number(((thursday - first) / 7 + 1) as f64)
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
            let steps = whole(a / b);
            Ok(number(Ok(match b == 0.0 {
                true => return Err(Value::error("#DIV/0!")),
                // Excel has this limit.
                false if steps.abs() >= 1_125_900_000_000.0 => {
                    return Err(Value::error("#NUM!"));
                }
                // The rest of whole numbers is exact.
                false if a.fract() == 0.0 && b.fract() == 0.0 => match a % b {
                    rest if rest != 0.0 && (rest < 0.0) != (b < 0.0) => rest + b,
                    rest => rest,
                },
                false if steps.fract() == 0.0 => 0.0,
                false => a - b * steps.floor(),
            })))
        }),
        ("ROUND" | "ROUNDUP" | "ROUNDDOWN", 2) => digits(0).and_then(|value| {
            let places = digits(1)?.clamp(-300.0, 300.0) as i32;
            let unit = 10f64.powi(places);
            if !(value * unit * 2.0).is_finite() {
                return Ok(Value::Number(value));
            }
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
        ("LEN", 1) => string(0).map(|text| Value::Number(text.chars().count() as f64)),
        ("TRIM", 1) => string(0).map(|text| {
            let words: Vec<_> = text.split(' ').filter(|word| !word.is_empty()).collect();
            Value::Text(words.join(" ").into())
        }),
        ("UPPER", 1) => string(0).map(|text| Value::Text(text.to_uppercase().into())),
        ("LOWER", 1) => string(0).map(|text| Value::Text(text.to_lowercase().into())),
        ("EXACT", 2) => string(0).and_then(|a| Ok(Value::Bool(a == string(1)?))),
        ("LEFT", 1..=2) => string(0).and_then(|text| Ok(part(text, 0, length(1, 1.0)?))),
        ("RIGHT", 1..=2) => string(0).and_then(|text| {
            let count = length(1, 1.0)?;
            let all = text.chars().count();
            Ok(part(text, all.saturating_sub(count), count))
        }),
        ("MID", 3) => string(0).and_then(|text| match length(1, 0.0)? {
            0 => Err(Value::error("#VALUE!")),
            from => Ok(part(text, from - 1, length(2, 0.0)?)),
        }),
        ("SEARCH" | "FIND", 2..=3) => {
            let is_exact = name == "FIND";
            string(0).and_then(|own| {
                let fold = |text: String| -> Vec<char> {
                    match is_exact {
                        true => text.chars().collect(),
                        // One for one, as places are counted.
                        false => {
                            let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
                            text.chars().map(lower).collect()
                        }
                    }
                };
                let (own, all) = (fold(own), fold(string(1)?));
                let from = length(2, 1.0)?;
                let missing = || Value::error("#VALUE!");
                let rest = all.get(from.checked_sub(1).ok_or_else(missing)?..);
                let rest = rest.ok_or_else(missing)?;
                if !is_exact && let Some(pattern) = Pattern::read(&own.iter().collect::<String>()) {
                    let pattern = pattern.at_start();
                    let last = if pattern.starts_free() { 0 } else { rest.len() };
                    let found = (0..=last).find(|at| pattern.fits(&rest[*at..]));
                    return Ok(Value::Number((from + found.ok_or_else(missing)?) as f64));
                }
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
                kind @ 11..=17 => (from_monday + 18 - kind as i64) % 7 + 1,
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
            dated(first_day(months) + day as i64 - 1 - shift, shift)
        }),
        ("EDATE" | "EOMONTH", 2) => calendar(0).and_then(|(year, month, day)| {
            let count = digits(1)?;
            if count.abs() > 1e5 {
                return Err(Value::error("#NUM!"));
            }
            let months = year * 12 + i64::from(month) - 1 + count as i64;
            let end = first_day(months + 1) - 1;
            let day = match name {
                "EDATE" => (first_day(months) + i64::from(day) - 1).min(end),
                _ => end,
            };
            dated(day - shift, shift)
        }),
        ("DAYS", 2) => day(0).and_then(|to| Ok(Value::Number((to - day(1)?) as f64))),
        ("WEEKNUM", 1..=2) => day(0).and_then(|own| {
            // The day on which weeks start, from Monday to Sunday.
            let start = match length(1, 1.0)? {
                1 => 6,
                2 => 0,
                kind @ 11..=17 => kind as i64 - 11,
                21 => return Ok(week(own)),
                _ => return Err(Value::error("#NUM!")),
            };
            let first = first_day(calendar(0)?.0 * 12);
            let start = (first + 5 - start).rem_euclid(7);
            Ok(Value::Number(((own - first + start) / 7 + 1) as f64))
        }),
        ("ISOWEEKNUM", 1) => day(0).map(week),
        ("DAYS360", 2..=3) => calendar(0).and_then(|(y1, m1, d1)| {
            let (y2, m2, d2) = calendar(1)?;
            let is_european = values.get(2).map_or(Ok(false), Value::truth)?;
            // The 28th or 29th of February counts as the end of a month, too.
            let is_end = first_day(y1 * 12 + i64::from(m1)) - 1 == day(0)?;
            let d1 = if is_end && !is_european {
                30
            } else {
                d1.min(30)
            };
            let d2 = if is_european || d1 == 30 {
                d2.min(30)
            } else {
                d2
            };
            let months = (y2 - y1) * 12 + i64::from(m2) - i64::from(m1);
            Ok(Value::Number(
                (months * 30 + i64::from(d2) - i64::from(d1)) as f64,
            ))
        }),
        ("DATEDIF", 3) if string(2).is_ok_and(|unit| unit.eq_ignore_ascii_case("YD")) => {
            return None;
        }
        ("DATEDIF", 3) => day(0).and_then(|from| {
            let (to, unit) = (day(1)?, string(2)?.to_ascii_uppercase());
            if from > to {
                return Err(Value::error("#NUM!"));
            }
            let ((y1, m1, d1), (y2, m2, d2)) = (date(from), date(to));
            let months = (y2 - y1) * 12 + i64::from(m2) - i64::from(m1) - i64::from(d2 < d1);
            Ok(Value::Number(match unit.as_str() {
                "D" => to - from,
                "M" => months,
                "Y" => months.div_euclid(12),
                "YM" => months.rem_euclid(12),
                "MD" if d1 <= d2 => i64::from(d2 - d1),
                // Counted from the same day of the month before, or as many
                // days after its end.
                "MD" => {
                    let before = y2 * 12 + i64::from(m2) - 2;
                    to - (first_day(before) + i64::from(d1) - 1)
                }
                _ => return Err(Value::error("#NUM!")),
            } as f64))
        }),
        ("HOUR" | "MINUTE" | "SECOND", 1) => digits(0).and_then(|value| {
            if !(0.0..2_958_466.0).contains(&value) {
                return Err(Value::error("#NUM!"));
            }
            // Only the second is rounded, but noise must not change the others.
            let seconds = value.fract() * 86_400.0;
            let whole = (seconds + 5e-4) as u32 % 86_400;
            Ok(Value::Number(f64::from(match name {
                "HOUR" => whole / 3600,
                "MINUTE" => whole / 60 % 60,
                _ => seconds.round() as u32 % 60,
            })))
        }),
        ("TIME", 3) => digits(0).and_then(|hours| {
            let seconds = (hours.trunc() * 60.0 + digits(1)?.trunc()) * 60.0 + digits(2)?.trunc();
            match seconds < 0.0 {
                true => Err(Value::error("#NUM!")),
                false => Ok(number(Ok((seconds / 86_400.0).fract()))),
            }
        }),
        ("PI", 0) => Ok(Value::Number(std::f64::consts::PI)),
        ("EXP", 1) => result(digits(0).map(f64::exp)),
        ("LN", 1) => result(digits(0).map(logarithm)),
        ("LOG10", 1) => result(digits(0).map(|value| match value > 0.0 {
            true => value.log10(),
            false => f64::INFINITY,
        })),
        ("LOG", 1..=2) => digits(0).and_then(|value| {
            let base = values.get(1).map_or(Ok(10.0), Value::number)?;
            if base <= 0.0 {
                return Err(Value::error("#NUM!"));
            }
            match base == 1.0 && value > 0.0 {
                true => Err(Value::error("#DIV/0!")),
                false if base == 10.0 && value > 0.0 => Ok(Value::Number(value.log10())),
                false => Ok(number(Ok(logarithm(value) / logarithm(base)))),
            }
        }),
        ("SIN", 1) => result(digits(0).map(f64::sin)),
        ("COS", 1) => result(digits(0).map(f64::cos)),
        ("TAN", 1) => result(digits(0).map(f64::tan)),
        ("SINH", 1) => result(digits(0).map(f64::sinh)),
        ("COSH", 1) => result(digits(0).map(f64::cosh)),
        ("TANH", 1) => result(digits(0).map(f64::tanh)),
        ("ASINH", 1) => result(digits(0).map(f64::asinh)),
        ("ACOSH", 1) => result(digits(0).map(f64::acosh)),
        ("ATANH", 1) => result(digits(0).map(f64::atanh)),
        ("ASIN", 1) => result(digits(0).map(f64::asin)),
        ("ACOS", 1) => result(digits(0).map(f64::acos)),
        ("ATAN", 1) => result(digits(0).map(f64::atan)),
        ("ATAN2", 2) => digits(0).and_then(|x| {
            let y = digits(1)?;
            match x == 0.0 && y == 0.0 {
                true => Err(Value::error("#DIV/0!")),
                false => Ok(Value::Number(y.atan2(x))),
            }
        }),
        ("RADIANS", 1) => result(digits(0).map(f64::to_radians)),
        ("DEGREES", 1) => result(digits(0).map(f64::to_degrees)),
        ("POWER", 2) => digits(0).and_then(|_| {
            let power = crate::parser::Operator::Power;
            crate::binary(power, &values[0], &values[1], date_1904)
        }),
        ("QUOTIENT", 2) => digits(0).and_then(|a| match digits(1)? {
            0.0 => Err(Value::error("#DIV/0!")),
            b => Ok(number(Ok((a / b).trunc()))),
        }),
        ("FACT", 1) => result(digits(0).map(|value| match value {
            0.0..171.0 => (1..=value as u32).map(f64::from).product(),
            _ => f64::INFINITY,
        })),
        ("COMBIN", 2) => digits(0).and_then(|all| {
            let (all, own) = (all.trunc(), digits(1)?.trunc());
            if own < 0.0 || all < own || all > 1e9 {
                return Err(Value::error("#NUM!"));
            }
            let own = own.min(all - own);
            let mut out = 1.0f64;
            // Results are too large long before that.
            for i in 1..=own.min(2_000.0) as u32 {
                out = out * (all - own + f64::from(i)) / f64::from(i);
            }
            Ok(number(Ok(out.round())))
        }),
        ("EVEN" | "ODD", 1) => digits(0).map(|value| {
            let shift = if name == "ODD" { 1.0 } else { 0.0 };
            let size = whole((value.abs() - shift) / 2.0).ceil().max(0.0) * 2.0 + shift;
            Value::Number(if value < 0.0 { -size } else { size })
        }),
        ("CEILING", 2) => digits(0).and_then(|value| {
            let step = digits(1)?;
            match step == 0.0 {
                true => Ok(Value::Number(0.0)),
                false if value > 0.0 && step < 0.0 => Err(Value::error("#NUM!")),
                false => Ok(number(Ok(whole(value / step).ceil() * step))),
            }
        }),
        (
            "CEILING.MATH" | "FLOOR.MATH" | "CEILING.PRECISE" | "FLOOR.PRECISE" | "ISO.CEILING",
            1..=3,
        ) if count_fits(name, values.len()) => digits(0).and_then(|value| {
            let step = match values.get(1) {
                None | Some(Value::Blank) if name.ends_with("MATH") => 1.0,
                None => 1.0,
                Some(step) => step.number()?.abs(),
            };
            let is_turned = value < 0.0 && values.get(2).map_or(Ok(0.0), Value::number)? != 0.0;
            let steps = whole(value / step);
            Ok(match step == 0.0 {
                true => Value::Number(0.0),
                // The mode turns the direction for negative numbers.
                false if name.contains("CEILING") != is_turned => number(Ok(steps.ceil() * step)),
                false => number(Ok(steps.floor() * step)),
            })
        }),
        ("ADDRESS", 2..=5) => digits(0).and_then(|row| {
            let column = digits(1)?;
            let kind = length(2, 1.0)?;
            let kind = if values.get(2) == Some(&Value::Blank) {
                1
            } else {
                kind
            };
            let has_letters = match values.get(3) {
                None | Some(Value::Blank) => true,
                Some(own) => own.truth()?,
            };
            let sheet = values.get(4).map_or(Ok(String::new()), Value::text)?;
            let limits = (f64::from(MAX_ROWS) + 1.0, f64::from(MAX_COLUMNS) + 1.0);
            if !(1.0..limits.0).contains(&row)
                || !(1.0..limits.1).contains(&column)
                || !(1..=4).contains(&kind)
            {
                return Err(Value::error("#VALUE!"));
            }
            let (row, column) = (row as u32, column as u32);
            let (has_row, has_column) = (kind < 3, kind % 2 == 1);
            let cell = if has_letters {
                let mut letters = String::new();
                let mut left = column;
                while left > 0 {
                    letters.insert(0, char::from(b'A' + ((left - 1) % 26) as u8));
                    left = (left - 1) / 26;
                }
                let sign = |is_absolute: bool| if is_absolute { "$" } else { "" };
                format!("{}{letters}{}{row}", sign(has_column), sign(has_row))
            } else {
                let part = |letter: char, own: u32, is_absolute: bool| match is_absolute {
                    true => format!("{letter}{own}"),
                    false => format!("{letter}[{own}]"),
                };
                part('R', row, has_row) + &part('C', column, has_column)
            };
            text(match sheet.is_empty() {
                true => cell,
                false if is_plain_sheet(&sheet) => format!("{sheet}!{cell}"),
                false => format!("'{}'!{cell}", sheet.replace('\'', "''")),
            })
        }),
        ("MROUND", 2) => digits(0).and_then(|value| {
            let step = digits(1)?;
            match step == 0.0 || value == 0.0 {
                true => Ok(Value::Number(0.0)),
                false if (value < 0.0) != (step < 0.0) => Err(Value::error("#NUM!")),
                false => Ok(number(Ok((whole(value / step * 2.0) / 2.0).round() * step))),
            }
        }),
        ("TRUNC", 1..=2) => digits(0).and_then(|value| {
            let places = values.get(1).map_or(Ok(0.0), Value::number)?;
            let unit = 10f64.powi(places.clamp(-300.0, 300.0) as i32);
            if !(value * unit).is_finite() {
                return Ok(Value::Number(value));
            }
            Ok(number(Ok(whole(value * unit).trunc() / unit)))
        }),
        ("CONCATENATE", 1..) => {
            let parts: Result<Vec<_>, _> = values.iter().map(Value::text).collect();
            parts.and_then(|parts| text(parts.concat()))
        }
        ("SUBSTITUTE", 3..=4) => string(0).and_then(|all| {
            let (own, new) = (string(1)?, string(2)?);
            if own.is_empty() {
                return Ok(Value::Text(all.into()));
            }
            let Some(which) = values.get(3) else {
                return match all.matches(&own).count().saturating_mul(new.len()) > MAX_JOINED {
                    true => Err(Value::error("#VALUE!")),
                    false => text(all.replace(&own, &new)),
                };
            };
            let which = which.number()?;
            if which < 1.0 {
                return Err(Value::error("#VALUE!"));
            }
            match all.match_indices(&own).nth(which as usize - 1) {
                Some((at, _)) => text(format!("{}{new}{}", &all[..at], &all[at + own.len()..])),
                None => Ok(Value::Text(all.into())),
            }
        }),
        ("REPLACE", 4) => string(0).and_then(|all| {
            let (from, count) = (length(1, 0.0)?, length(2, 0.0)?);
            let from = from.checked_sub(1).ok_or_else(|| Value::error("#VALUE!"))?;
            let start: String = all.chars().take(from).collect();
            let end: String = all.chars().skip(from + count).collect();
            text(start + &string(3)? + &end)
        }),
        ("REPT", 2) => string(0).and_then(|own| {
            let count = length(1, 0.0)?;
            match own.len().saturating_mul(count) > MAX_JOINED {
                true => Err(Value::error("#VALUE!")),
                false => text(own.repeat(count)),
            }
        }),
        ("PROPER", 1) => string(0).map(|own| {
            let mut out = String::new();
            let mut is_inside = false;
            for c in own.chars() {
                match is_inside {
                    true => out.extend(c.to_lowercase()),
                    false => out.extend(c.to_uppercase()),
                }
                is_inside = c.is_alphabetic();
            }
            Value::Text(out.into())
        }),
        ("CLEAN", 1) => string(0).map(|own| {
            Value::Text(
                own.chars()
                    .filter(|c| u32::from(*c) >= 32)
                    .collect::<String>()
                    .into(),
            )
        }),
        ("UNICHAR", 1) => digits(0).and_then(|code| {
            let c = char::from_u32(code.clamp(0.0, 1e7) as u32).filter(|c| *c != '\0');
            c.map(|c| Value::Text(c.to_string().into()))
                .ok_or_else(|| Value::error("#VALUE!"))
        }),
        ("T", 1) => match &values[0] {
            own @ (Value::Text(_) | Value::Error(_)) => Ok(own.clone()),
            _ => Ok(Value::Text("".into())),
        },
        ("N", 1) => match &values[0] {
            Value::Text(_) => Ok(Value::Number(0.0)),
            own => own.number().map(Value::Number),
        },
        ("VALUE" | "DATEVALUE" | "TIMEVALUE", 1) => {
            let own = match &values[0] {
                own @ Value::Text(_) if name == "VALUE" => own.number_in(date_1904),
                Value::Text(own) => read_moment(own),
                own if name != "VALUE" => Err(own.text().err().unwrap_or(Value::error("#VALUE!"))),
                Value::Bool(_) => Err(Value::error("#VALUE!")),
                own => own.number(),
            };
            own.map(|own| match name {
                "DATEVALUE" => Value::Number(own.floor() - shift as f64),
                "TIMEVALUE" => Value::Number(own.fract()),
                _ => Value::Number(own),
            })
        }
        ("TEXT", 2) => {
            let code = match string(1) {
                Ok(code) => code,
                Err(error) => return Some(Err(error)),
            };
            if needs_translation(&code) {
                return None;
            }
            match (&values[0], values[0].number()) {
                (_, Err(error)) if error.check().is_err() => Err(error),
                (Value::Error(_), Err(error)) => Err(error),
                (Value::Bool(_), _) => string(0).map(|own| Value::Text(own.into())),
                (_, Ok(own)) => text(format_number(&code, own, date_1904)),
                (_, Err(_)) => string(0).map(|own| Value::Text(show_text(&code, &own).text.into())),
            }
        }
        _ => return None,
    })
}

/// Whether the name of a sheet stands without apostrophes before a cell. Those
/// that look like a cell need them.
fn is_plain_sheet(name: &str) -> bool {
    let rest = name.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let is_cell = name.len() - rest.len() <= 3 && rest.bytes().all(|c| c.is_ascii_digit());
    name.starts_with(|c: char| c.is_alphabetic() || "_[".contains(c))
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "_.[]".contains(c))
        && !is_cell
}

/// Whether a function that rounds to steps takes this many values.
fn count_fits(name: &str, count: usize) -> bool {
    count < 3 || name.ends_with("MATH")
}

/// Where a function is zero, searched from a guess; `None` if the search
/// leads nowhere.
pub(crate) fn root(function: impl Fn(f64) -> f64, guess: f64) -> Option<f64> {
    let mut at = guess;
    for _ in 0..50 {
        let value = function(at);
        let step = (at.abs() * 1e-6).max(1e-7);
        let slope = (function(at + step) - function(at - step)) / (2.0 * step);
        let next = at - value / slope;
        if !next.is_finite() || next <= -1.0 {
            return None;
        }
        if (next - at).abs() < 1e-12 * next.abs().max(1.0) {
            return Some(next);
        }
        at = next;
    }
    None
}

fn logarithm(value: f64) -> f64 {
    match value > 0.0 {
        true => value.ln(),
        false => f64::INFINITY,
    }
}

/// Which days from Monday to Sunday are free: a number, or seven digits with
/// ones for them.
fn weekend(own: &Value) -> Result<[bool; 7], Value> {
    if let Value::Text(text) = own {
        let mut out = [false; 7];
        if text.len() != 7 || !text.bytes().all(|own| matches!(own, b'0' | b'1')) {
            return Err(Value::error("#VALUE!"));
        }
        for (own, digit) in out.iter_mut().zip(text.bytes()) {
            *own = digit == b'1';
        }
        return Ok(out);
    }
    let days = match own.number()?.trunc() {
        // Saturday and Sunday, Sunday and Monday, and so on.
        own @ 1.0..=7.0 => [(own as usize + 4) % 7, (own as usize + 5) % 7],
        own @ 11.0..=17.0 => [(own as usize - 11 + 6) % 7; 2],
        _ => return Err(Value::error("#NUM!")),
    };
    Ok(std::array::from_fn(|day| days.contains(&day)))
}

/// The working days between two dates, or the date after a number of them.
fn workdays(
    name: &str,
    [from, to]: [&Value; 2],
    free: &[f64],
    rest: [bool; 7],
    date_1904: bool,
) -> Result<Value, Value> {
    let shift = if date_1904 { EPOCH_1904 } else { 0 };
    let day = |value: &Value| {
        let value = value.number_in(date_1904)?;
        match (0.0..2_958_466.0).contains(&value) {
            true => Ok(value.floor() as i64),
            false => Err(Value::error("#NUM!")),
        }
    };
    let mut free: Vec<i64> = free.iter().map(|value| value.floor() as i64).collect();
    free.sort_unstable();
    free.dedup();
    // Day 0 was a Saturday.
    let is_weekend = |day: i64| rest[(day + shift + 5).rem_euclid(7) as usize];
    let length = rest.iter().filter(|is_free| !**is_free).count() as i64;
    free.retain(|day| !is_weekend(*day));
    let from = day(from)?;
    if name == "NETWORKDAYS" {
        let to = day(to)?;
        let (first, last) = (from.min(to), from.max(to));
        let weeks = (last - first + 1).div_euclid(7);
        let rest = (first + weeks * 7..=last).filter(|day| !is_weekend(*day));
        let free = free.iter().filter(|day| (first..=last).contains(*day));
        let count = weeks * length + rest.count() as i64 - free.count() as i64;
        return Ok(Value::Number(if from > to { -count } else { count } as f64));
    }
    let count = to.number()?.trunc();
    if count.abs() > 1e5 {
        return Err(Value::error("#NUM!"));
    }
    if length == 0 {
        return Err(Value::error("#VALUE!"));
    }
    let step = if count < 0.0 { -1 } else { 1 };
    let (mut day, mut left) = (from, count.abs() as i64);
    while left > 0 {
        day += step;
        if !is_weekend(day) && free.binary_search(&day).is_err() {
            left -= 1;
        }
    }
    dated(day, shift)
}

/// A day as a value, unless it is before the first or after the last one, in 9999.
fn dated(day: i64, shift: i64) -> Result<Value, Value> {
    match (0..=LAST_DAY - shift).contains(&day) {
        true => Ok(Value::Number(day as f64)),
        false => Err(Value::error("#NUM!")),
    }
}
