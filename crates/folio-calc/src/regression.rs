//! Lines and planes through values, and what else needs systems of equations.

use crate::Value;

/// A line or plane that is as near to values as possible.
pub(crate) struct Fit {
    /// Whether the values stand in a row.
    pub is_row: bool,
    slopes: Vec<f64>,
    /// The value at zero.
    start: f64,
    is_free: bool,
    /// Variances of the slopes and of the start, without the part that depends
    /// on the values.
    spreads: Vec<f64>,
    start_spread: f64,
    /// Number of values that the line does not determine.
    free: f64,
    /// Squares that the line explains, and those that are left.
    squares: [f64; 2],
}

impl Fit {
    /// `None` if a list depends on the others, for which Excel's choice is not
    /// known, or if there are too few values.
    pub fn new(
        results: &[f64],
        mut lists: Vec<Vec<f64>>,
        is_free: bool,
        is_row: bool,
    ) -> Option<Self> {
        let count = results.len();
        let size = lists.len();
        let free = count as f64 - size as f64 - f64::from(u8::from(is_free));
        if free < 0.0 {
            return None;
        }
        let center = |list: &mut [f64]| {
            let first = list[0];
            let mean = first + list.iter().map(|own| own - first).sum::<f64>() / count as f64;
            list.iter_mut().for_each(|own| *own -= mean);
            mean
        };
        let mut results = results.to_vec();
        let mut means = vec![0.0; size];
        let mut mean = 0.0;
        if is_free {
            mean = center(&mut results);
            means = lists.iter_mut().map(|own| center(own)).collect();
        }
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let all = dot(&results, &results);
        // Every list loses what those before it explain, twice for the noise.
        let mut factors = vec![vec![0.0; size]; size];
        for i in 0..size {
            let before = dot(&lists[i], &lists[i]);
            for _ in 0..2 {
                for j in 0..i {
                    let (done, rest) = lists.split_at_mut(i);
                    let own = dot(&done[j], &rest[0]);
                    factors[j][i] += own;
                    let pairs = rest[0].iter_mut().zip(&done[j]);
                    pairs.for_each(|(value, other)| *value -= own * other);
                }
            }
            let length = dot(&lists[i], &lists[i]);
            if length.is_nan() || length <= before * 1e-18 {
                return None;
            }
            factors[i][i] = length.sqrt();
            lists[i].iter_mut().for_each(|own| *own /= length.sqrt());
        }
        let mut parts = Vec::new();
        for list in &lists {
            let own = dot(list, &results);
            let pairs = results.iter_mut().zip(list);
            pairs.for_each(|(value, other)| *value -= own * other);
            parts.push(own);
        }
        // Rows of the inverse of the factors, which have only zeros below the
        // diagonal.
        let mut inverse = vec![vec![0.0; size]; size];
        for column in 0..size {
            for row in (0..=column).rev() {
                let own = f64::from(u8::from(row == column));
                let known = (row + 1..=column).map(|i| factors[row][i] * inverse[i][column]);
                inverse[row][column] = (own - known.sum::<f64>()) / factors[row][row];
            }
        }
        let slopes: Vec<f64> = inverse.iter().map(|row| dot(row, &parts)).collect();
        let shares = (0..size).map(|i| {
            let own = inverse.iter().zip(&means).map(|(row, mean)| row[i] * mean);
            own.sum::<f64>().powi(2)
        });
        let left = dot(&results, &results);
        Some(Self {
            is_row,
            start: mean - dot(&slopes, &means),
            slopes,
            is_free,
            spreads: inverse.iter().map(|row| dot(row, row)).collect(),
            start_spread: 1.0 / count as f64 + shares.sum::<f64>(),
            free,
            squares: [all - left, left],
        })
    }

    /// Number of lists that the values depend on.
    pub fn count(&self) -> usize {
        self.slopes.len()
    }

    pub fn at(&self, causes: impl Iterator<Item = f64>) -> f64 {
        let parts = self.slopes.iter().zip(causes).map(|(a, b)| a * b);
        self.start + parts.sum::<f64>()
    }

    /// The slopes from the last to the first one, and the start.
    pub fn factors(&self, is_curve: bool) -> Vec<Result<f64, Value>> {
        let own = self.slopes.iter().rev().chain([&self.start]);
        own.map(|own| Ok(if is_curve { own.exp() } else { *own }))
            .collect()
    }

    /// How well the line fits: four rows of facts, the first of which has the
    /// errors of the factors.
    pub fn facts(&self) -> Vec<Vec<Result<f64, Value>>> {
        let [explained, left] = self.squares;
        let invalid = || Value::error("#NUM!");
        let variance = match self.free > 0.0 {
            true => Ok(left / self.free),
            false => Err(invalid()),
        };
        let error = |own: &f64| variance.clone().map(|variance| (variance * own).sqrt());
        let mut errors: Vec<_> = self.spreads.iter().rev().map(error).collect();
        errors.push(match self.is_free {
            true => error(&self.start_spread),
            false => Err(Value::error("#N/A")),
        });
        let count = self.slopes.len() as f64;
        let quotient = variance.clone().map(|own| explained / count / own);
        vec![
            errors,
            vec![Ok(explained / (explained + left)), variance.map(f64::sqrt)],
            vec![quotient, Ok(self.free)],
            vec![Ok(explained), Ok(left)],
        ]
    }
}

/// The inverse of a square table, unless it has none, and its determinant. The
/// inverse is not a number where only noise keeps it from having none.
pub(crate) fn inverse(numbers: &[f64], size: usize) -> (Option<Vec<f64>>, f64) {
    let mut own: Vec<Vec<f64>> = numbers.chunks(size).map(<[f64]>::to_vec).collect();
    for (i, row) in own.iter_mut().enumerate() {
        row.extend((0..size).map(|j| f64::from(u8::from(i == j))));
    }
    let size_of = |row: &[f64]| row.iter().fold(0.0f64, |most, own| most.max(own.abs()));
    let sizes: Vec<f64> = own.iter().map(|row| size_of(&row[..size])).collect();
    let least = sizes.iter().copied().fold(0.0, f64::max) * 1e-14;
    let mut is_noise = false;
    let mut determinant = 1.0;
    for i in 0..size {
        let largest = (i..size).max_by(|a, b| own[*a][i].abs().total_cmp(&own[*b][i].abs()));
        let largest = largest.unwrap_or(i);
        if own[largest][i] == 0.0 {
            return (None, 0.0);
        }
        if largest != i {
            own.swap(i, largest);
            determinant = -determinant;
        }
        let first = own[i][i];
        determinant *= first;
        is_noise |= first.abs() < least;
        own[i].iter_mut().for_each(|value| *value /= first);
        let row = own[i].clone();
        for (j, other) in own.iter_mut().enumerate() {
            let factor = other[i];
            if j != i && factor != 0.0 {
                let pairs = other.iter_mut().zip(&row);
                pairs.for_each(|(value, own)| *value -= factor * own);
            }
        }
    }
    let rows = own.iter().flat_map(|row| row[size..].iter());
    let rows = rows.map(|own| if is_noise { f64::NAN } else { *own });
    (Some(rows.collect()), determinant)
}
