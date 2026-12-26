//! Functions that count or add up the cells that meet criteria.

use std::rc::Rc;

use foliarch_core::sheet::{Comparison, MAX_COLUMNS, MAX_ROWS};

use crate::parser::Expr;
use crate::text::{Pattern, read_number};
use crate::{Area, Calculator, Place, Unsupported, Value, number};

enum Wanted {
    Value(Value),
    Pattern(Pattern),
    /// Cells without anything in them.
    Nothing,
}

/// What cells are compared with, such as `>=5`.
pub(crate) struct Criterion {
    comparison: Comparison,
    wanted: Wanted,
}

impl Criterion {
    fn new(value: Value) -> Self {
        let plain = |value| Self {
            comparison: Comparison::Equal,
            wanted: Wanted::Value(value),
        };
        let text = match value {
            Value::Blank => return plain(Value::Number(0.0)),
            Value::Text(text) => text,
            value => return plain(value),
        };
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
        let (rest, comparison) = found.unwrap_or((&text, Comparison::Equal));
        let is_equality = matches!(comparison, Comparison::Equal | Comparison::NotEqual);
        let wanted = match rest {
            "" if found.is_some() => Wanted::Nothing,
            _ if rest.eq_ignore_ascii_case("true") => Wanted::Value(Value::Bool(true)),
            _ if rest.eq_ignore_ascii_case("false") => Wanted::Value(Value::Bool(false)),
            _ if rest.starts_with('#') && rest.ends_with(['!', '?', 'A']) => {
                Wanted::Value(Value::error(rest))
            }
            _ => match (read_number(rest).ok(), Pattern::read(rest)) {
                (Some(number), _) => Wanted::Value(Value::Number(number)),
                (None, Some(pattern)) if is_equality => Wanted::Pattern(pattern),
                _ => Wanted::Value(Value::Text(rest.to_lowercase().into())),
            },
        };
        Self { comparison, wanted }
    }

    /// A criterion in the table for a function such as `DSUM`, where text
    /// without a sign stands for all that starts with it. `None` for empty text,
    /// whose meaning is not known.
    pub fn of_database(value: Value) -> Option<Self> {
        if value == Value::Text("".into()) {
            return None;
        }
        let is_start = matches!(&value, Value::Text(own) if !own.starts_with(['=', '<', '>']));
        let mut out = Self::new(value);
        if is_start && let Wanted::Value(Value::Text(own)) = &out.wanted {
            out.wanted = Wanted::Pattern(Pattern::start(own));
        } else if is_start && let Wanted::Pattern(own) = out.wanted {
            out.wanted = Wanted::Pattern(own.at_start());
        }
        Some(out)
    }

    pub fn meets(&self, value: &Value) -> bool {
        let is_equal = match (&self.wanted, value) {
            (Wanted::Nothing, value) => *value == Value::Blank,
            (Wanted::Pattern(pattern), Value::Text(text)) => {
                pattern.fits(&text.to_lowercase().chars().collect::<Vec<_>>())
            }
            (Wanted::Pattern(_), _) => false,
            (Wanted::Value(Value::Text(own)), Value::Blank) => own.is_empty(),
            (Wanted::Value(Value::Error(own)), Value::Error(other)) => own == other,
            // Text that looks like the number counts, too.
            (Wanted::Value(own @ Value::Number(_)), Value::Text(text)) => read_number(text)
                .is_ok_and(|number| {
                    own.is(Comparison::Equal, &Value::Number(number))
                        .unwrap_or(false)
                }),
            (Wanted::Value(own), value) => {
                std::mem::discriminant(own) == std::mem::discriminant(value)
                    && own.is(Comparison::Equal, value).unwrap_or(false)
            }
        };
        match (self.comparison, &self.wanted) {
            (Comparison::Equal, _) => is_equal,
            (Comparison::NotEqual, _) => !is_equal,
            (comparison, Wanted::Value(own)) => {
                std::mem::discriminant(own) == std::mem::discriminant(value)
                    && value.is(comparison, own).unwrap_or(false)
            }
            _ => false,
        }
    }

    pub fn cost(&self, value: &Value) -> u64 {
        match (&self.wanted, value) {
            (Wanted::Pattern(pattern), Value::Text(text)) => pattern.cost(text.len()),
            _ => 1,
        }
    }
}

impl Calculator<'_> {
    /// Functions such as `COUNTIF` and `SUMIFS`.
    pub(crate) fn conditional(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Value, Unsupported> {
        let unknown = || Unsupported(format!("the function {name} in this form"));
        // Those for many criteria have the values first.
        let is_many = name.ends_with('S');
        let (values, pairs) = match (name, arguments) {
            ("COUNTIFS", pairs) => (None, pairs),
            (_, [values, pairs @ ..]) if is_many => (Some(values), pairs),
            (_, [_, _]) => (None, arguments),
            (_, [pairs @ .., values]) if arguments.len() == 3 && name != "COUNTIF" => {
                (Some(values), pairs)
            }
            _ => return Err(unknown()),
        };
        if pairs.is_empty() || pairs.len() % 2 != 0 {
            return Err(unknown());
        }
        let mut tests: Vec<(Area, Criterion)> = Vec::new();
        for pair in pairs.as_chunks::<2>().0 {
            let area = match self.target(&pair[0], place)?.ok_or_else(unknown)? {
                Ok(area) => area,
                Err(error) => return Ok(error),
            };
            tests.push((area, Criterion::new(self.value(&pair[1], place)?)));
        }
        let size = |(_, range): Area| (range.bottom - range.top, range.right - range.left);
        let shape = size(tests[0].0);
        let mut area = match values {
            None => tests[0].0,
            Some(values) => match self.target(values, place)?.ok_or_else(unknown)? {
                Ok(area) => area,
                Err(error) => return Ok(error),
            },
        };
        if !is_many {
            // Only the first cell counts.
            area.1.bottom = (area.1.top + shape.0).min(MAX_ROWS - 1);
            area.1.right = (area.1.left + shape.1).min(MAX_COLUMNS - 1);
        }
        if tests
            .iter()
            .map(|test| test.0)
            .chain([area])
            .any(|own| size(own) != shape)
        {
            return Ok(Value::error("#VALUE!"));
        }

        let mut lists = Vec::new();
        for (area, _) in &tests {
            lists.push(self.list(*area)?);
        }
        let values = self.list(area)?;
        // One criterion that empty cells do not meet leaves few candidates.
        let first = tests.iter().position(|test| !test.1.meets(&Value::Blank));
        let mut places: Vec<u64> = match first {
            Some(first) => lists[first].iter().map(|(place, _)| *place).collect(),
            None => {
                let all = lists.iter().chain([&values]);
                all.flat_map(|list| list.iter().map(|(place, _)| *place))
                    .collect()
            }
        };
        places.sort_unstable();
        places.dedup();
        let known = places.len() as u64;
        for ((_, test), list) in tests.iter().zip(&lists) {
            let mut cost = 0;
            places.retain(|place| {
                let value = at(list, *place);
                cost += test.cost(value);
                test.meets(value)
            });
            self.read(cost)?;
        }
        let mut count = places.len() as u64;
        if first.is_none() {
            count += (u64::from(shape.0) + 1) * (u64::from(shape.1) + 1) - known;
        }
        if name.starts_with("COUNT") {
            return Ok(Value::Number(count as f64));
        }
        let mut numbers = Vec::new();
        for place in places {
            match at(&values, place) {
                Value::Number(value) => numbers.push(*value),
                error @ Value::Error(_) => return Ok(error.clone()),
                _ => {}
            }
        }
        let numbers = numbers.into_iter();
        let count = numbers.len();
        Ok(match name {
            "MAXIFS" | "MINIFS" if count == 0 => Value::Number(0.0),
            "MAXIFS" => Value::Number(numbers.fold(f64::NEG_INFINITY, f64::max)),
            "MINIFS" => Value::Number(numbers.fold(f64::INFINITY, f64::min)),
            "SUMIF" | "SUMIFS" => number(Ok(numbers.sum())),
            _ if count == 0 => Value::error("#DIV/0!"),
            _ => number(Ok(numbers.sum::<f64>() / count as f64)),
        })
    }

    /// The cells of an area that are not empty, with their places counted row
    /// by row.
    pub(crate) fn list(&mut self, area: Area) -> Result<List, Unsupported> {
        if let Some(known) = self.lists.get(&area) {
            return Ok(known.clone());
        }
        let range = area.1;
        let columns = u64::from(range.right - range.left) + 1;
        let mut out = Vec::new();
        self.visit(area, |row, column, value| {
            if value != Value::Blank {
                let place = u64::from(row - range.top) * columns + u64::from(column - range.left);
                out.push((place, value));
            }
        })?;
        let out = Rc::new(out);
        // Areas that overlap would need much memory.
        let size = |(_, value): &(u64, Value)| match value {
            Value::Text(text) => 1 + text.len() / 32,
            _ => 1,
        };
        self.kept += out.iter().map(size).sum::<usize>();
        if self.kept <= MAX_KEPT {
            self.lists.insert(area, out.clone());
        }
        Ok(out)
    }
}

/// Values in lists that are kept for other formulas.
const MAX_KEPT: usize = 2_000_000;

/// Values with their places in an area, in order.
pub(crate) type List = Rc<Vec<(u64, Value)>>;

/// The value at a place.
pub(crate) fn at(list: &[(u64, Value)], place: u64) -> &Value {
    let found = list.binary_search_by_key(&place, |(own, _)| *own);
    found.map_or(&Value::Blank, |index| &list[index].1)
}
