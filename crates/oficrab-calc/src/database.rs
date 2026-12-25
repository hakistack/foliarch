//! Functions such as `DSUM`, over the rows of a table that meet criteria in
//! another one.

use crate::criteria::Criterion;
use crate::functions::statistic;
use crate::matrix::Matrix;
use crate::parser::Expr;
use crate::{Area, Calculator, Place, Unsupported, Value};

impl Calculator<'_> {
    /// `None` for an unknown name or number of arguments.
    pub(crate) fn database(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Option<Value>, Unsupported> {
        let kind = match name {
            "DSUM" => "SUM",
            "DAVERAGE" => "AVERAGE",
            "DMAX" => "MAX",
            "DMIN" => "MIN",
            "DPRODUCT" => "PRODUCT",
            "DSTDEV" => "STDEV.S",
            "DSTDEVP" => "STDEV.P",
            "DVAR" => "VAR.S",
            "DVARP" => "VAR.P",
            "DCOUNT" | "DCOUNTA" | "DGET" => name,
            _ => return Ok(None),
        };
        let [table, field, criteria] = arguments else {
            return Ok(None);
        };
        let mut parts: Vec<Matrix> = Vec::new();
        for own in [table, criteria] {
            let area: Area = match self.target(own, place)? {
                Some(Ok(area)) => area,
                Some(Err(error)) => return Ok(Some(error)),
                None => return Ok(Some(Value::error("#VALUE!"))),
            };
            parts.push(self.cells(area)?);
        }
        let (table, criteria) = (&parts[0], &parts[1]);
        let column_of = |own: &Value| {
            let wanted = own
                .text()
                .ok()
                .filter(|own| !own.is_empty())?
                .to_lowercase();
            let mut columns = 0..table.columns;
            columns.find(|i| {
                let own = table.values[*i].text();
                own.is_ok_and(|own| own.to_lowercase() == wanted)
            })
        };
        let field = self.value(field, place)?;
        let column = match &field {
            Value::Error(_) => return Ok(Some(field)),
            // Without a field, all rows count.
            Value::Blank => None,
            Value::Number(0.0) if name == "DCOUNT" => None,
            Value::Text(_) => match column_of(&field) {
                Some(column) => Some(column),
                None => return Ok(Some(Value::error("#VALUE!"))),
            },
            own => match own.number() {
                Ok(own) if own >= 1.0 && own < table.columns as f64 + 1.0 => Some(own as usize - 1),
                _ => return Ok(Some(Value::error("#VALUE!"))),
            },
        };
        // The rows of criteria are alternatives.
        let mut tests: Vec<Vec<(usize, Criterion)>> = Vec::new();
        for row in 1..criteria.rows {
            let mut own = Vec::new();
            for i in 0..criteria.columns {
                let value = criteria.values[row * criteria.columns + i].clone();
                if value == Value::Blank {
                    continue;
                }
                let Some(column) = column_of(&criteria.values[i]) else {
                    return Err(Unsupported("criteria that are formulas".into()));
                };
                let criterion = Criterion::of_database(value);
                let unknown = || Unsupported("a criterion that is empty text".into());
                own.push((column, criterion.ok_or_else(unknown)?));
            }
            tests.push(own);
        }
        let mut found = Vec::new();
        for row in table.values.chunks(table.columns).skip(1) {
            let mut fits = false;
            for test in &tests {
                let cost = test.iter().map(|(i, own)| own.cost(&row[*i]));
                self.read(cost.sum::<u64>() + 1)?;
                fits |= test.iter().all(|(i, own)| own.meets(&row[*i]));
            }
            if fits {
                found.push(column.map_or(&Value::Bool(true), |i| &row[i]));
            }
        }
        if name == "DGET" {
            return Ok(Some(match found[..] {
                _ if column.is_none() => Value::error("#VALUE!"),
                [] => Value::error("#VALUE!"),
                [own] => own.clone(),
                _ => Value::error("#NUM!"),
            }));
        }
        let is_filled = |own: &&&Value| **own != &Value::Blank;
        if name == "DCOUNTA" || name == "DCOUNT" && column.is_none() {
            return Ok(Some(Value::Number(
                found.iter().filter(is_filled).count() as f64
            )));
        }
        if column.is_none() {
            return Ok(Some(Value::error("#VALUE!")));
        }
        let mut numbers = Vec::new();
        for own in found {
            match own {
                Value::Number(own) => numbers.push(*own),
                Value::Error(_) if name != "DCOUNT" => return Ok(Some(own.clone())),
                _ => {}
            }
        }
        Ok(Some(match name {
            "DCOUNT" => Value::Number(numbers.len() as f64),
            _ => statistic(kind, &numbers),
        }))
    }
}
