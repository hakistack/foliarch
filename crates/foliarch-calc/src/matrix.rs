//! Formulas whose parts have many values at once.

use foliarch_core::sheet::CellRange;

use crate::parser::Expr;
use crate::tables::makes_table;
use crate::{Area, Calculator, Place, Unsupported, Value, binary, number};

/// Values of one matrix. Whole columns have more.
pub(crate) const MAX_VALUES: u64 = 200_000;

/// Bytes of the texts that a matrix makes, and of those that all formulas make.
pub(crate) const MAX_TEXTS: usize = 100_000_000;

/// Values in rows and columns.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Matrix {
    pub rows: usize,
    pub columns: usize,
    pub values: Vec<Value>,
}

impl From<Value> for Matrix {
    fn from(value: Value) -> Self {
        Self {
            rows: 1,
            columns: 1,
            values: vec![value],
        }
    }
}

impl Matrix {
    /// A value. A single row or column stands for as many as are needed.
    pub fn at(&self, row: usize, column: usize) -> Value {
        let row = if self.rows == 1 { 0 } else { row };
        let column = if self.columns == 1 { 0 } else { column };
        match row < self.rows && column < self.columns {
            true => self.values[row * self.columns + column].clone(),
            false => Value::error("#N/A"),
        }
    }

    pub fn transposed(&self) -> Self {
        let places = (0..self.columns).flat_map(|c| (0..self.rows).map(move |r| (r, c)));
        Self {
            rows: self.columns,
            columns: self.rows,
            values: places.map(|(r, c)| self.at(r, c)).collect(),
        }
    }

    fn map(mut self, mut change: impl FnMut(&Value) -> Value) -> Self {
        for value in &mut self.values {
            *value = change(value);
        }
        self
    }
}

/// Whether an argument of a function is a list of values instead of a single
/// one.
fn is_list(name: &str, index: usize) -> bool {
    match name {
        "SUM" | "MIN" | "MAX" | "AVERAGE" | "COUNT" | "COUNTA" | "PRODUCT" | "SUMSQ" | "MEDIAN"
        | "STDEV" | "STDEV.S" | "STDEV.P" | "STDEVP" | "VAR" | "VAR.S" | "VAR.P" | "VARP"
        | "SUMPRODUCT" | "AND" | "OR" | "XOR" | "COUNTBLANK" | "CONCAT" | "ROWS" | "COLUMNS"
        | "ROW" | "COLUMN" | "TRANSPOSE" | "MODE" | "MODE.SNGL" | "AVEDEV" | "DEVSQ" | "MAXA"
        | "MINA" | "AVERAGEA" | "ISREF" | "STDEVA" | "STDEVPA" | "VARA" | "VARPA" | "CORREL"
        | "PEARSON" | "RSQ" | "SLOPE" | "INTERCEPT" | "STEYX" | "COVAR" | "COVARIANCE.P"
        | "COVARIANCE.S" | "SUMX2MY2" | "SUMX2PY2" | "SUMXMY2" | "F.TEST" | "FTEST"
        | "CHISQ.TEST" | "CHITEST" | "GEOMEAN" | "HARMEAN" | "SKEW" | "SKEW.P" | "KURT" | "GCD"
        | "LCM" | "MULTINOMIAL" | "IMSUM" | "IMPRODUCT" => true,
        "LARGE" | "SMALL" | "PERCENTILE" | "PERCENTILE.INC" | "QUARTILE" | "QUARTILE.INC"
        | "COUNTIF" | "INDEX" | "OFFSET" | "IRR" | "MIRR" | "TRIMMEAN" | "PERCENTILE.EXC"
        | "QUARTILE.EXC" | "PERCENTRANK" | "PERCENTRANK.INC" | "PERCENTRANK.EXC" | "Z.TEST"
        | "ZTEST" => index == 0,
        "SUMIF" | "AVERAGEIF" => index != 1,
        "COUNTIFS" => index.is_multiple_of(2),
        "SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS" => index == 0 || index % 2 == 1,
        "RANK" | "RANK.EQ" | "RANK.AVG" | "VLOOKUP" | "HLOOKUP" | "MATCH" | "XMATCH"
        | "FVSCHEDULE" => index == 1,
        "T.TEST" | "TTEST" | "PROB" | "XIRR" => index < 2,
        "SERIESSUM" => index == 3,
        "LOOKUP" | "XLOOKUP" | "FORECAST" | "FORECAST.LINEAR" | "XNPV" => index == 1 || index == 2,
        "SUBTOTAL" | "NPV" => index > 0,
        "AGGREGATE" => index == 2,
        "TEXTJOIN" | "NETWORKDAYS" | "WORKDAY" => index > 1,
        "NETWORKDAYS.INTL" | "WORKDAY.INTL" => index > 2,
        _ => false,
    }
}

/// Whether an expression has many values because of those in braces, or of
/// functions that make them.
pub(crate) fn has_constant(mut expr: &Expr) -> bool {
    // Long sums are nested at the left.
    while let Expr::Binary(_, first, second) = expr {
        if has_constant(second) {
            return true;
        }
        expr = first;
    }
    match expr {
        Expr::Array(_) => true,
        Expr::Negative(inner) | Expr::Percent(inner) => has_constant(inner),
        Expr::Call(name, _) if makes_table(name) => true,
        Expr::Call(name, arguments) => {
            let mut arguments = arguments.iter().enumerate();
            arguments.any(|(i, own)| !is_list(name, i) && has_constant(own))
        }
        _ => false,
    }
}

impl Calculator<'_> {
    /// Does something while areas mean all of their cells, as in array
    /// formulas, and not the one beside the formula.
    pub(crate) fn with_arrays<T>(&mut self, action: impl FnOnce(&mut Self) -> T) -> T {
        let was = std::mem::replace(&mut self.is_array, true);
        let out = action(self);
        self.is_array = was;
        out
    }

    /// All cells of an area.
    pub(crate) fn cells(&mut self, area: Area) -> Result<Matrix, Unsupported> {
        let CellRange {
            left,
            top,
            right,
            bottom,
        } = area.1;
        let rows = u64::from(bottom - top) + 1;
        let columns = u64::from(right - left) + 1;
        if rows * columns > MAX_VALUES {
            return Err(Unsupported("calculations with a very large area".into()));
        }
        self.read(rows * columns)?;
        let mut values = vec![Value::Blank; (rows * columns) as usize];
        self.visit(area, |row, column, value| {
            let index = u64::from(row - top) * columns + u64::from(column - left);
            values[index as usize] = value;
        })?;
        Ok(Matrix {
            rows: rows as usize,
            columns: columns as usize,
            values,
        })
    }

    fn combined(
        &mut self,
        parts: &[Matrix],
        mut action: impl FnMut(&mut Self, Vec<Value>) -> Result<Value, Unsupported>,
    ) -> Result<Matrix, Unsupported> {
        let rows = parts.iter().map(|part| part.rows).max().unwrap_or(1);
        let columns = parts.iter().map(|part| part.columns).max().unwrap_or(1);
        if (rows * columns) as u64 > MAX_VALUES {
            return Err(Unsupported("calculations with a very large area".into()));
        }
        self.read((rows * columns) as u64)?;
        let mut values = Vec::with_capacity(rows * columns);
        let mut length = 0;
        for row in 0..rows {
            for column in 0..columns {
                let own = parts.iter().map(|part| part.at(row, column)).collect();
                let value = action(self, own)?;
                if let Value::Text(text) = &value {
                    length += text.len();
                }
                if length > MAX_TEXTS {
                    return Err(Unsupported("very long texts".into()));
                }
                values.push(value);
            }
        }
        Ok(Matrix {
            rows,
            columns,
            values,
        })
    }

    /// The values of an expression in an array formula.
    pub(crate) fn matrix(&mut self, expr: &Expr, place: Place) -> Result<Matrix, Unsupported> {
        // Long sums are nested at the left.
        let mut first = expr;
        let mut rest = Vec::new();
        while let Expr::Binary(operator, a, b) = first {
            rest.push((*operator, b));
            first = a;
        }
        let mut out = self.nested(|own| own.single_matrix(first, place))?;
        for (operator, b) in rest.into_iter().rev() {
            let b = self.nested(|own| own.matrix(b, place))?;
            out = self.combined(&[out, b], |_, values| {
                let out = binary(operator, &values[0], &values[1], self.book.date_1904)
                    .unwrap_or_else(|error| error);
                out.check()?;
                Ok(out)
            })?;
        }
        Ok(out)
    }

    fn single_matrix(&mut self, expr: &Expr, place: Place) -> Result<Matrix, Unsupported> {
        Ok(match expr {
            Expr::Value(value) => value.clone().into(),
            Expr::Omitted => Value::Blank.into(),
            Expr::Array(matrix) => matrix.clone(),
            Expr::Negative(inner) => {
                let inner = self.matrix(inner, place)?;
                inner.map(|value| number(value.number().map(|v| -v)))
            }
            Expr::Percent(inner) => {
                let inner = self.matrix(inner, place)?;
                inner.map(|value| number(value.number().map(|v| v / 100.0)))
            }
            Expr::Binary(..) => self.matrix(expr, place)?,
            Expr::Reference(_) | Expr::Table(_) | Expr::Name(_) => {
                match (self.target(expr, place)?, expr) {
                    (Some(Ok((_, range))), _)
                        if !self.is_array
                            && (range.top, range.left) != (range.bottom, range.right) =>
                    {
                        return Err(Unsupported("an area next to values in braces".into()));
                    }
                    (Some(Ok(area)), _) => self.cells(area)?,
                    (Some(Err(error)), _) => error.into(),
                    // Names calculate with all values.
                    (None, Expr::Name(name)) => self.named(name, place, |own, expr, place| {
                        own.with_arrays(|own| own.matrix(expr, place))
                    })?,
                    (None, _) => Value::error("#REF!").into(),
                }
            }
            Expr::Call(name, arguments) => {
                if let Some(area) = self.target(expr, place)? {
                    return match area {
                        Ok(area) => self.cells(area),
                        Err(error) => Ok(error.into()),
                    };
                }
                self.lifted(name, arguments, place)?
            }
        })
    }

    /// Calls a function once for every value of its arguments.
    fn lifted(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Matrix, Unsupported> {
        if let Some(table) = self.tabled(name, arguments, place)? {
            return Ok(table);
        }
        match (name, arguments) {
            ("TRANSPOSE", [own]) => return Ok(self.matrix(own, place)?.transposed()),
            ("INDEX", [own, indexes @ ..]) => {
                let own = self.matrix(own, place)?;
                let mut places = Vec::new();
                for index in indexes {
                    places.push(self.value(index, place)?);
                }
                return Ok(own.part(&places).unwrap_or_else(Matrix::from));
            }
            ("ROW" | "COLUMN", [own]) => {
                let area = match self.target(own, place)? {
                    Some(Ok((_, area))) => area,
                    Some(Err(error)) => return Ok(error.into()),
                    None => return Err(Unsupported(format!("the function {name}"))),
                };
                let indexes = match name {
                    "ROW" => area.top..=area.bottom,
                    _ => area.left..=area.right,
                };
                let count = indexes.end() - indexes.start() + 1;
                if u64::from(count) > MAX_VALUES {
                    return Err(Unsupported("calculations with a very large area".into()));
                }
                self.read(count.into())?;
                let column = Matrix {
                    rows: count as usize,
                    columns: 1,
                    values: indexes.map(|i| Value::Number(f64::from(i + 1))).collect(),
                };
                return Ok(match name {
                    "ROW" => column,
                    _ => column.transposed(),
                });
            }
            _ => {}
        }
        let mut parts = Vec::new();
        let mut positions = Vec::new();
        for (i, argument) in arguments.iter().enumerate() {
            // An argument that was left out is not the same as an empty cell.
            if !is_list(name, i) && !argument.is_omitted() {
                parts.push(self.matrix(argument, place)?);
                positions.push(i);
            }
        }
        let mut arguments = arguments.to_vec();
        self.combined(&parts, |own, values| {
            for (position, value) in positions.iter().zip(values) {
                arguments[*position] = Expr::Value(value);
            }
            own.call(name, &arguments, place)
        })
    }
}
