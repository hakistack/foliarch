//! Smooth lines and trend lines.

use foliarch_core::chart::Trend;
use foliarch_core::drawing::PathCommand;

/// Most digits of the numbers in a formula. LibreOffice shows 15, but the last
/// ones are only errors of rounding.
pub(super) const DIGITS: u8 = 12;

/// Steps from every point to the next on a smooth line, a cubic spline
/// without curvature at its ends (`Splines.cxx`).
pub(super) fn smooth(points: &[[f32; 2]]) -> Vec<PathCommand> {
    let axis = |i: usize| -> Vec<f64> { points.iter().map(|p| f64::from(p[i])).collect() };
    let (xs, ys) = (axis(0), axis(1));
    // Lines that only go to the right are functions. For others, the square
    // root of the distance takes the place of x.
    let is_function = xs.windows(2).all(|pair| pair[0] < pair[1]);
    let knots: Vec<f64> = if is_function {
        xs.clone()
    } else {
        let mut sum = 0.0;
        let mut knots = vec![0.0];
        for (x, y) in xs.windows(2).zip(ys.windows(2)) {
            sum += (x[1] - x[0]).hypot(y[1] - y[0]).sqrt().max(1e-3);
            knots.push(sum);
        }
        knots
    };
    let (dx, dy) = (slopes(&knots, &xs), slopes(&knots, &ys));
    let at = |i: usize, distance: f64| {
        [
            (xs[i] + dx[i] * distance) as f32,
            (ys[i] + dy[i] * distance) as f32,
        ]
    };
    (1..points.len())
        .map(|i| {
            let third = (knots[i] - knots[i - 1]) / 3.0;
            PathCommand::Curve(at(i - 1, third), at(i, -third), points[i])
        })
        .collect()
}

/// Slopes of a natural cubic spline. `knots` rise and have as many items as
/// `values`.
fn slopes(knots: &[f64], values: &[f64]) -> Vec<f64> {
    let count = values.len();
    if count < 2 {
        return vec![0.0; count];
    }
    // Solves the tridiagonal system of the slopes from the first row down.
    let mut upper = vec![0.0; count];
    let mut out = vec![0.0; count];
    for i in 0..count {
        let before = (i > 0).then(|| 1.0 / (knots[i] - knots[i - 1]));
        let after = (i + 1 < count).then(|| 1.0 / (knots[i + 1] - knots[i]));
        let (a, c) = (before.unwrap_or(0.0), after.unwrap_or(0.0));
        let mut right = 0.0;
        if i > 0 {
            right += 3.0 * a * a * (values[i] - values[i - 1]);
        }
        if i + 1 < count {
            right += 3.0 * c * c * (values[i + 1] - values[i]);
        }
        let (previous, previous_upper) = match i {
            0 => (0.0, 0.0),
            _ => (out[i - 1], upper[i - 1]),
        };
        let pivot = 2.0 * (a + c) - a * previous_upper;
        upper[i] = c / pivot;
        out[i] = (right - a * previous) / pivot;
    }
    for i in (0..count - 1).rev() {
        out[i] -= upper[i] * out[i + 1];
    }
    out
}

/// A curve fitted to points.
#[derive(Clone, Debug)]
pub(super) struct Fit {
    kind: Trend,
    /// Coefficients from the constant one up, for `(x - shift) / scale`.
    terms: Vec<f64>,
    shift: f64,
    scale: f64,
    /// Whether exponential curves are upside down.
    negative: bool,
    /// Share of the variance that the curve explains, called R².
    pub quality: f64,
}

impl Fit {
    /// Finds the curve with the least squares
    /// (`chart2/source/tools/*RegressionCurveCalculator.cxx`). `None` if the
    /// points do not determine it.
    pub fn new(kind: Trend, intercept: Option<f64>, points: &[[f64; 2]]) -> Option<Self> {
        let is_exponential = matches!(kind, Trend::Exponential | Trend::Power);
        let negative = is_exponential && !points.is_empty() && points.iter().all(|p| p[1] < 0.0);
        let sign = if negative { -1.0 } else { 1.0 };
        let is_log_x = matches!(kind, Trend::Logarithmic | Trend::Power);
        let points: Vec<[f64; 2]> = points
            .iter()
            .map(|[x, y]| {
                let x = if is_log_x { x.ln() } else { *x };
                let y = if is_exponential { (y * sign).ln() } else { *y };
                [x, y]
            })
            .filter(|p| p.iter().all(|v| v.is_finite()))
            .collect();
        let degree = match kind {
            Trend::Polynomial(degree) => usize::from(degree.min(6)),
            Trend::MovingAverage(_) => return None,
            _ => 1,
        };
        let constant = match kind {
            Trend::Exponential => intercept.map(|v| (v * sign).ln()),
            Trend::Linear | Trend::Polynomial(_) => intercept,
            _ => None,
        };
        let constant = constant.filter(|v| v.is_finite());

        // Numbers around 1 keep the powers exact.
        let count = points.len() as f64;
        let shift = match constant {
            Some(_) => 0.0,
            None => points.iter().map(|p| p[0] / count).sum(),
        };
        let farthest = points.iter().map(|p| (p[0] - shift).abs());
        let scale = farthest.fold(0.0, f64::max);
        if points.len() + usize::from(constant.is_some()) <= degree || scale <= 0.0 {
            return None;
        }
        let first = usize::from(constant.is_some());
        let size = degree + 1 - first;
        let mut rows = vec![vec![0.0; size + 1]; size];
        for [x, y] in &points {
            let x = (x - shift) / scale;
            let y = y - constant.unwrap_or(0.0);
            for (i, row) in rows.iter_mut().enumerate() {
                let own = x.powi((i + first) as i32);
                for (j, cell) in row.iter_mut().take(size).enumerate() {
                    *cell += own * x.powi((j + first) as i32);
                }
                row[size] += own * y;
            }
        }
        let mut terms = solve(rows)?;
        if let Some(constant) = constant {
            terms.insert(0, constant);
        }
        let mut out = Self {
            kind,
            terms,
            shift,
            scale,
            negative,
            quality: 1.0,
        };
        // With a fixed value at 0, the variance is around that
        // (`computeCorrelationCoefficient`).
        let middle = constant.unwrap_or(points.iter().map(|p| p[1] / count).sum());
        let all: f64 = points.iter().map(|p| (p[1] - middle).powi(2)).sum();
        let rest = points.iter().map(|p| (p[1] - out.polynomial(p[0])).powi(2));
        let rest: f64 = rest.sum();
        if all > 0.0 {
            out.quality = (1.0 - rest / all).max(0.0);
        }
        Some(out)
    }

    /// The value before it is raised to a power.
    fn polynomial(&self, x: f64) -> f64 {
        let x = (x - self.shift) / self.scale;
        let terms = self.terms.iter().rev();
        terms.fold(0.0, |sum, term| sum * x + term)
    }

    /// Coefficients from the constant one up, for x itself.
    fn coefficients(&self) -> Vec<f64> {
        let (factor, shift) = (1.0 / self.scale, -self.shift / self.scale);
        let mut out = vec![0.0; self.terms.len()];
        // Sizes of what was added, to tell what is only an error of rounding.
        let mut sizes = out.clone();
        for term in self.terms.iter().rev() {
            for i in (0..out.len()).rev() {
                let lower = |values: &[f64]| i.checked_sub(1).map_or(0.0, |i| values[i]);
                let (value, size) = (lower(&out) * factor, lower(&sizes) * factor);
                out[i] = out[i] * shift + value;
                sizes[i] = sizes[i] * shift.abs() + size;
            }
            out[0] += term;
            sizes[0] += term.abs();
        }
        let exact = |(value, size): (f64, f64)| match value.abs() < size * 1e-13 {
            true => 0.0,
            false => value,
        };
        out.into_iter().zip(sizes).map(exact).collect()
    }

    /// The formula of the curve (`ImplGetRepresentation` in
    /// `*RegressionCurveCalculator.cxx`), with a function that writes numbers.
    pub fn formula(&self, number: &dyn Fn(f64) -> String) -> String {
        let sum = |terms: &[(f64, &str)]| sum(terms, number);
        const POWERS: [&str; 7] = ["", "x", "x²", "x³", "x⁴", "x⁵", "x⁶"];
        let terms = self.coefficients();
        let [constant, slope] = [0, 1].map(|i| terms.get(i).copied().unwrap_or(0.0));
        let factor = match self.negative {
            true => -constant.exp(),
            false => constant.exp(),
        };
        // Beyond the range of numbers, only the exponent is known.
        let is_known = factor.is_normal();
        let formula = match self.kind {
            Trend::Logarithmic => sum(&[(slope, "ln(x)"), (constant, "")]),
            Trend::Exponential if is_known => {
                let power = format!("exp( {} )", sum(&[(slope, "x")]));
                sum(&[(factor, &power)])
            }
            Trend::Exponential => {
                let power = format!("exp( {} )", sum(&[(constant, ""), (slope, "x")]));
                sum(&[(factor.signum(), &power)])
            }
            Trend::Power => {
                let power = format!("x^{}", number(slope));
                match is_known {
                    true => sum(&[(factor, &power)]),
                    false => {
                        let power = format!("exp( {} ) {power}", sum(&[(constant, "")]));
                        sum(&[(factor.signum(), &power)])
                    }
                }
            }
            _ => {
                let terms = terms.into_iter().zip(POWERS).rev();
                sum(&terms.collect::<Vec<_>>())
            }
        };
        format!("f(x) = {formula}")
    }

    /// The value of the curve at a position.
    pub fn at(&self, x: f64) -> Option<f64> {
        let x = match self.kind {
            Trend::Logarithmic | Trend::Power => x.ln(),
            _ => x,
        };
        let y = self.polynomial(x);
        let y = match self.kind {
            Trend::Exponential | Trend::Power if self.negative => -y.exp(),
            Trend::Exponential | Trend::Power => y.exp(),
            _ => y,
        };
        y.is_finite().then_some(y)
    }
}

/// A sum of products of numbers with other factors, such as `2 x² − 1`.
fn sum(terms: &[(f64, &str)], number: &dyn Fn(f64) -> String) -> String {
    let mut out = String::new();
    for (value, factor) in terms.iter().filter(|(value, _)| *value != 0.0) {
        out += match (out.is_empty(), *value < 0.0) {
            (true, true) => "\u{2212} ",
            (true, false) => "",
            (false, true) => " \u{2212} ",
            (false, false) => " + ",
        };
        let number = number(value.abs());
        match (factor.is_empty(), number == "1") {
            (true, _) => out += &number,
            (false, true) => out += factor,
            (false, false) => out += &format!("{number} {factor}"),
        }
    }
    if out.is_empty() {
        out.push('0');
    }
    out
}

/// Solves linear equations whose rows end with the right side.
fn solve(mut rows: Vec<Vec<f64>>) -> Option<Vec<f64>> {
    let size = rows.len();
    for column in 0..size {
        let pivot = (column..size)
            .max_by(|a, b| rows[*a][column].abs().total_cmp(&rows[*b][column].abs()))?;
        rows.swap(column, pivot);
        let top = rows[column].clone();
        if !top[column].is_finite() || top[column].abs() < 1e-12 {
            return None;
        }
        for (index, row) in rows.iter_mut().enumerate() {
            if index == column {
                continue;
            }
            let factor = row[column] / top[column];
            for (cell, above) in row.iter_mut().zip(&top) {
                *cell -= factor * above;
            }
        }
    }
    let solution = rows
        .iter()
        .enumerate()
        .map(|(index, row)| row[size] / row[index]);
    let solution: Vec<f64> = solution.collect();
    solution.iter().all(|v| v.is_finite()).then_some(solution)
}

/// Averages of this many points, each at the last of them.
pub(super) fn moving_average(period: usize, points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let period = period.max(1);
    let averages = points.windows(period).filter_map(|window| {
        let sum: f64 = window.iter().map(|p| p[1] / period as f64).sum();
        Some([window.last()?[0], sum])
    });
    averages.collect()
}

#[cfg(test)]
mod tests {
    use foliarch_calc::value_format::rounded;

    use super::*;

    #[test]
    fn curves_go_through_exact_data() {
        let points = |f: fn(f64) -> f64| -> Vec<[f64; 2]> {
            (1..=6).map(|x| [f64::from(x), f(f64::from(x))]).collect()
        };
        type Function = fn(f64) -> f64;
        let cases: [(Trend, Function); 5] = [
            (Trend::Linear, |x| 3.0 * x - 2.0),
            (Trend::Logarithmic, |x| 2.0 * x.ln() + 1.0),
            (Trend::Exponential, |x| -2.0 * (0.5 * x).exp()),
            (Trend::Power, |x| 3.0 * x.powf(1.5)),
            (Trend::Polynomial(3), |x| x * x * x - 4.0 * x),
        ];
        for (kind, f) in cases {
            let fit = Fit::new(kind, None, &points(f)).expect("enough points");
            for x in [1.0, 3.5, 8.0] {
                let y = fit.at(x).expect("finite");
                assert!((y - f(x)).abs() < 1e-6 * f(x).abs().max(1.0), "{kind:?}");
            }
        }
    }

    #[test]
    fn formulas_leave_out_what_has_no_effect() {
        let formula = |kind, f: fn(f64) -> f64| {
            let points: Vec<_> = (1..=6).map(|x| [f64::from(x), f(f64::from(x))]).collect();
            let fit = Fit::new(kind, None, &points).expect("enough points");
            assert!((fit.quality - 1.0).abs() < 1e-9, "{kind:?}");
            fit.formula(&|v| rounded(v, DIGITS))
        };
        type Function = fn(f64) -> f64;
        let cases: [(Trend, Function, &str); 6] = [
            (Trend::Linear, |x| 3.0 * x - 2.0, "3 x \u{2212} 2"),
            (Trend::Linear, |_| 0.0, "0"),
            (Trend::Polynomial(2), |x| 0.5 - x * x, "\u{2212} x² + 0.5"),
            (Trend::Logarithmic, |x| x.ln() + 1.0, "ln(x) + 1"),
            (
                Trend::Exponential,
                |x| -2.0 * (-0.5 * x).exp(),
                "\u{2212} 2 exp( \u{2212} 0.5 x )",
            ),
            (Trend::Power, |x| 3.0 * x * x, "3 x^2"),
        ];
        for (kind, f, expected) in cases {
            assert_eq!(formula(kind, f), format!("f(x) = {expected}"));
        }
    }

    #[test]
    fn a_fixed_intercept_is_kept() {
        let points = [[1.0, 3.0], [2.0, 5.0], [3.0, 7.0]];
        let fit = Fit::new(Trend::Linear, Some(0.0), &points).expect("enough points");
        assert_eq!(fit.at(0.0), Some(0.0));
    }

    #[test]
    fn points_that_do_not_determine_a_curve_give_none() {
        for points in [&[][..], &[[1.0, 1.0]], &[[1.0, 1.0], [1.0, 2.0]]] {
            assert!(Fit::new(Trend::Linear, None, points).is_none());
        }
        let extreme = [[1e300, 1e300], [-1e300, 1e300], [0.0, -1e300]];
        for degree in 1..=6 {
            if let Some(fit) = Fit::new(Trend::Polynomial(degree), None, &extreme) {
                fit.at(1e300);
            }
        }
    }

    #[test]
    fn a_smooth_line_passes_through_its_points() {
        let points = [[0.0, 0.0], [10.0, 10.0], [20.0, 0.0]];
        let curve = smooth(&points);
        assert_eq!(curve.len(), 2);
        let PathCommand::Curve(_, before, middle) = curve[0] else {
            panic!("not a curve");
        };
        assert_eq!(middle, [10.0, 10.0]);
        // The highest point of a symmetric curve is flat.
        assert!((before[1] - 10.0).abs() < 1e-4);
    }
}
