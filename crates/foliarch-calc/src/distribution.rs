//! Statistical distributions and the special functions behind them.

use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2, TAU};

use libm::{erf, erfc, lgamma, tgamma};

use crate::{Value, number};

/// Functions of single numbers; `None` for an unknown name or number of
/// arguments, and for results that would take too long.
pub(crate) fn distribution(name: &str, values: &[Value]) -> Option<Result<Value, Value>> {
    if !counts(name)?.contains(&values.len()) {
        return None;
    }
    let mut v = [0.0; 6];
    for (own, value) in v.iter_mut().zip(values) {
        *own = match value.number() {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        };
    }
    let result = match result(name, values.len(), v) {
        Outcome::Number(value) => Ok(number(Ok(value))),
        Outcome::Invalid => Err(Value::error("#NUM!")),
        Outcome::Divided => Err(Value::error("#DIV/0!")),
        Outcome::TooLong => return None,
    };
    Some(result)
}

enum Outcome {
    Number(f64),
    Invalid,
    Divided,
    TooLong,
}

/// Numbers of arguments that a function takes.
fn counts(name: &str) -> Option<std::ops::RangeInclusive<usize>> {
    Some(match name {
        "NORM.S.INV" | "NORMSINV" | "NORMSDIST" | "GAMMA" | "GAMMALN" | "GAMMALN.PRECISE"
        | "GAUSS" | "PHI" | "ERF.PRECISE" | "ERFC" | "ERFC.PRECISE" | "FISHER" | "FISHERINV" => {
            1..=1
        }
        "ERF" => 1..=2,
        "NORM.S.DIST" | "CHISQ.DIST.RT" | "CHIDIST" | "CHISQ.INV" | "CHISQ.INV.RT" | "CHIINV"
        | "T.DIST.2T" | "T.DIST.RT" | "T.INV" | "T.INV.2T" | "TINV" | "PERMUT" | "PERMUTATIONA"
        | "COMBINA" => 2..=2,
        "NORM.INV" | "NORMINV" | "LOGNORM.INV" | "LOGINV" | "LOGNORMDIST" | "EXPON.DIST"
        | "EXPONDIST" | "GAMMA.INV" | "GAMMAINV" | "CHISQ.DIST" | "T.DIST" | "TDIST"
        | "F.DIST.RT" | "FDIST" | "F.INV" | "F.INV.RT" | "FINV" | "BINOM.INV" | "CRITBINOM"
        | "POISSON.DIST" | "POISSON" | "NEGBINOMDIST" | "CONFIDENCE" | "CONFIDENCE.NORM"
        | "CONFIDENCE.T" | "STANDARDIZE" => 3..=3,
        "BINOM.DIST.RANGE" => 3..=4,
        "NORM.DIST" | "NORMDIST" | "LOGNORM.DIST" | "WEIBULL.DIST" | "WEIBULL" | "GAMMA.DIST"
        | "GAMMADIST" | "F.DIST" | "BINOM.DIST" | "BINOMDIST" | "NEGBINOM.DIST" | "HYPGEOMDIST" => {
            4..=4
        }
        "BETADIST" | "BETA.INV" | "BETAINV" => 3..=5,
        "BETA.DIST" => 4..=6,
        "HYPGEOM.DIST" => 5..=5,
        _ => return None,
    })
}

fn result(name: &str, count: usize, v: [f64; 6]) -> Outcome {
    let [a, b, c, d, ..] = v;
    let is_part = |p: f64| 0.0 < p && p < 1.0;
    // Degrees of freedom are whole.
    let is_free = |own: f64| (1.0..1e10).contains(&own);
    let checked = |is_valid: bool, value: &dyn Fn() -> f64| match is_valid {
        true => Outcome::Number(value()),
        false => Outcome::Invalid,
    };
    match name {
        "PHI" => Outcome::Number(density(a)),
        "GAUSS" => Outcome::Number(erf(a * FRAC_1_SQRT_2) / 2.0),
        "ERF" if count == 2 => Outcome::Number(erf(b) - erf(a)),
        "ERF" | "ERF.PRECISE" => Outcome::Number(erf(a)),
        "ERFC" | "ERFC.PRECISE" => Outcome::Number(erfc(a)),
        "FISHER" => checked(a.abs() < 1.0, &|| a.atanh()),
        "FISHERINV" => Outcome::Number(a.tanh()),
        "GAMMA" => checked(a > 0.0 || a.fract() != 0.0, &|| tgamma(a)),
        "GAMMALN" | "GAMMALN.PRECISE" => checked(a > 0.0, &|| lgamma(a)),
        "STANDARDIZE" => checked(c > 0.0, &|| (a - b) / c),

        "NORM.S.DIST" if b == 0.0 => Outcome::Number(density(a)),
        "NORM.S.DIST" | "NORMSDIST" => Outcome::Number(normal(a)),
        "NORM.S.INV" | "NORMSINV" => checked(is_part(a), &|| normal_inverse(a)),
        "NORM.DIST" | "NORMDIST" => checked(c > 0.0, &|| match d != 0.0 {
            true => normal((a - b) / c),
            false => density((a - b) / c) / c,
        }),
        "NORM.INV" | "NORMINV" => checked(is_part(a) && c > 0.0, &|| normal_inverse(a) * c + b),
        "LOGNORM.DIST" | "LOGNORMDIST" => checked(a > 0.0 && c > 0.0, &|| {
            let own = (a.ln() - b) / c;
            match d != 0.0 || count == 3 {
                true => normal(own),
                false => density(own) / c / a,
            }
        }),
        "LOGNORM.INV" | "LOGINV" => {
            checked(is_part(a) && c > 0.0, &|| (normal_inverse(a) * c + b).exp())
        }
        "CONFIDENCE" | "CONFIDENCE.NORM" => {
            let size = c.trunc();
            checked(is_part(a) && b > 0.0 && size >= 1.0, &|| {
                -normal_inverse(a / 2.0) * b / size.sqrt()
            })
        }
        "CONFIDENCE.T" if is_part(a) && b > 0.0 && c.trunc() == 1.0 => Outcome::Divided,
        "CONFIDENCE.T" => {
            let size = c.trunc();
            checked(is_part(a) && b > 0.0 && size >= 1.0, &|| {
                student_inverse(a / 2.0, size - 1.0) * b / size.sqrt()
            })
        }

        "EXPON.DIST" | "EXPONDIST" => checked(a >= 0.0 && b > 0.0, &|| match c != 0.0 {
            true => -(-b * a).exp_m1(),
            false => b * (-b * a).exp(),
        }),
        "WEIBULL.DIST" | "WEIBULL" => checked(a >= 0.0 && b > 0.0 && c > 0.0, &|| {
            let power = (a / c).powf(b);
            match d != 0.0 {
                true => -(-power).exp_m1(),
                false => b / c * (a / c).powf(b - 1.0) * (-power).exp(),
            }
        }),
        "GAMMA.DIST" | "GAMMADIST" => checked(a >= 0.0 && b > 0.0 && c > 0.0, &|| match d != 0.0 {
            true => gamma_parts(b, a / c).0,
            false => gamma_density(b, a / c) / c,
        }),
        "GAMMA.INV" | "GAMMAINV" => {
            let is_valid = (0.0..1.0).contains(&a) && b > 0.0 && c > 0.0;
            checked(is_valid, &|| inverse(|x| gamma_parts(b, x).0, a, None) * c)
        }
        "CHISQ.DIST" => {
            let half = b.trunc() / 2.0;
            checked(a >= 0.0 && is_free(b), &|| match c != 0.0 {
                true => gamma_parts(half, a / 2.0).0,
                false => gamma_density(half, a / 2.0) / 2.0,
            })
        }
        // Excel only accepts what is not negative; there, nothing is left.
        "CHISQ.DIST.RT" | "CHIDIST" => checked(a >= 0.0 && is_free(b), &|| {
            gamma_parts(b.trunc() / 2.0, a / 2.0).1
        }),
        "CHISQ.INV" => checked((0.0..1.0).contains(&a) && is_free(b), &|| {
            2.0 * inverse(|x| gamma_parts(b.trunc() / 2.0, x).0, a, None)
        }),
        "CHISQ.INV.RT" | "CHIINV" => checked(0.0 < a && a <= 1.0 && is_free(b), &|| {
            2.0 * inverse(|x| -gamma_parts(b.trunc() / 2.0, x).1, -a, None)
        }),

        "BETA.DIST" | "BETADIST" => {
            let is_new = name == "BETA.DIST";
            let (is_sum, from) = if is_new { (d != 0.0, 4) } else { (true, 3) };
            let least = if count > from { v[from] } else { 0.0 };
            let most = if count > from + 1 { v[from + 1] } else { 1.0 };
            let size = most - least;
            let is_valid = b > 0.0 && c > 0.0 && size > 0.0 && (least..=most).contains(&a);
            let x = (a - least) / size;
            checked(is_valid, &|| match is_sum {
                true => beta_parts(b, c, x, (most - a) / size).0,
                false => {
                    let power = |base: f64, power: f64| match power == 0.0 {
                        true => 0.0,
                        false => power * base.ln(),
                    };
                    let own = power(x, b - 1.0) + power(1.0 - x, c - 1.0);
                    (own - beta_logarithm(b, c)).exp() / size
                }
            })
        }
        "BETA.INV" | "BETAINV" => {
            let least = if count > 3 { d } else { 0.0 };
            let most = if count > 4 { v[4] } else { 1.0 };
            let is_valid = 0.0 < a && a <= 1.0 && b > 0.0 && c > 0.0 && most > least;
            checked(is_valid, &|| {
                let x = inverse(|x| beta_parts(b, c, x, 1.0 - x).0, a, Some(1.0));
                least + x * (most - least)
            })
        }
        "T.DIST" => checked(is_free(b), &|| {
            let own = b.trunc();
            match c != 0.0 {
                true if a < 0.0 => student(-a, own),
                true => 1.0 - student(a, own),
                false => {
                    let power = -(own + 1.0) / 2.0 * (a * a / own).ln_1p();
                    (power - beta_logarithm(own / 2.0, 0.5)).exp() / own.sqrt()
                }
            }
        }),
        "T.DIST.2T" => checked(a >= 0.0 && is_free(b), &|| 2.0 * student(a, b.trunc())),
        "T.DIST.RT" => checked(is_free(b), &|| match a < 0.0 {
            true => 1.0 - student(-a, b.trunc()),
            false => student(a, b.trunc()),
        }),
        "TDIST" => {
            let tails = c.trunc();
            checked(
                a >= 0.0 && is_free(b) && (tails == 1.0 || tails == 2.0),
                &|| tails * student(a, b.trunc()),
            )
        }
        "T.INV" => checked(is_part(a) && is_free(b), &|| match a < 0.5 {
            true => -student_inverse(a, b.trunc()),
            false => student_inverse(1.0 - a, b.trunc()),
        }),
        "T.INV.2T" | "TINV" => checked(0.0 < a && a <= 1.0 && is_free(b), &|| {
            student_inverse(a / 2.0, b.trunc())
        }),
        "F.DIST" => {
            let (m, n) = (b.trunc(), c.trunc());
            checked(a >= 0.0 && is_free(b) && is_free(c), &|| match d != 0.0 {
                true => ratio(a, m, n).0,
                false => {
                    let own = m / 2.0 * (m / n).ln() + (m / 2.0 - 1.0) * a.ln();
                    let rest = (m + n) / 2.0 * (m / n * a).ln_1p();
                    match a == 0.0 {
                        true if m > 2.0 => 0.0,
                        true if m == 2.0 => 1.0,
                        _ => (own - rest - beta_logarithm(m / 2.0, n / 2.0)).exp(),
                    }
                }
            })
        }
        "F.DIST.RT" | "FDIST" => checked(a >= 0.0 && is_free(b) && is_free(c), &|| {
            ratio(a, b.trunc(), c.trunc()).1
        }),
        "F.INV" => checked((0.0..1.0).contains(&a) && is_free(b) && is_free(c), &|| {
            inverse(|x| ratio(x, b.trunc(), c.trunc()).0, a, None)
        }),
        "F.INV.RT" | "FINV" => checked(0.0 < a && a <= 1.0 && is_free(b) && is_free(c), &|| {
            inverse(|x| -ratio(x, b.trunc(), c.trunc()).1, -a, None)
        }),

        "PERMUT" => {
            let (all, own) = (a.trunc(), b.trunc());
            checked(own >= 0.0 && all >= own && all > 0.0, &|| {
                rounded((lgamma(all + 1.0) - lgamma(all - own + 1.0)).exp(), all)
            })
        }
        "PERMUTATIONA" => checked(a.trunc() >= 0.0 && b.trunc() >= 0.0, &|| {
            a.trunc().powf(b.trunc())
        }),
        "COMBINA" => {
            let (all, own) = (a.trunc(), b.trunc());
            checked(
                all >= 0.0 && own >= 0.0 && (all > 0.0 || own == 0.0),
                &|| match own == 0.0 {
                    true => 1.0,
                    false => rounded(choices(all + own - 1.0, own).exp(), all + own),
                },
            )
        }
        "BINOM.DIST" | "BINOMDIST" => {
            let (own, all) = (a.trunc(), b.trunc());
            let is_valid = own >= 0.0 && own <= all && (0.0..=1.0).contains(&c);
            checked(is_valid, &|| match d != 0.0 {
                true => binomial_sum(own, all, c),
                false => binomial(own, all, c),
            })
        }
        "BINOM.DIST.RANGE" => {
            let (all, first) = (a.trunc(), c.trunc());
            let last = if count > 3 { d.trunc() } else { first };
            let is_valid = (0.0..=1.0).contains(&b) && first >= 0.0 && last >= first && last <= all;
            checked(is_valid, &|| match first == last {
                true => binomial(first, all, b),
                false if first == 0.0 => binomial_sum(last, all, b),
                false => binomial_sum(last, all, b) - binomial_sum(first - 1.0, all, b),
            })
        }
        "BINOM.INV" | "CRITBINOM" => {
            let all = a.trunc();
            // Beyond it, the sums are not exact enough to find a whole number.
            checked(
                (0.0..=1e10).contains(&all) && is_part(b) && is_part(c),
                &|| {
                    let (mut from, mut to) = (0.0, all);
                    while from < to {
                        let middle = ((from + to) / 2.0f64).floor();
                        match binomial_sum(middle, all, b) >= c {
                            true => to = middle,
                            false => from = middle + 1.0,
                        }
                    }
                    to
                },
            )
        }
        "NEGBINOM.DIST" | "NEGBINOMDIST" => {
            let (lost, won) = (a.trunc(), b.trunc());
            let is_valid = lost >= 0.0 && won >= 1.0 && is_part(c);
            checked(is_valid, &|| match d != 0.0 {
                true => beta_parts(won, lost + 1.0, c, 1.0 - c).0,
                false => {
                    let own = choices(lost + won - 1.0, lost);
                    (own + won * c.ln() + lost * (-c).ln_1p()).exp()
                }
            })
        }
        "POISSON.DIST" | "POISSON" => {
            let own = a.trunc();
            checked(own >= 0.0 && b >= 0.0, &|| match c != 0.0 {
                true => gamma_parts(own + 1.0, b).1,
                false if b == 0.0 => f64::from(u8::from(own == 0.0)),
                false => gamma_factor(own + 1.0, b) / b,
            })
        }
        "HYPGEOM.DIST" | "HYPGEOMDIST" => {
            let [own, drawn, good, all] = [a, b, c, d].map(f64::trunc);
            let least = (drawn + good - all).max(0.0);
            let is_valid = 0.0 < drawn && drawn <= all && 0.0 < good && good <= all && own >= 0.0;
            if !is_valid || own > drawn.min(good) || own < least && count == 4 {
                return Outcome::Invalid;
            }
            let part = |own: f64| {
                let ways = choices(good, own) + choices(all - good, drawn - own);
                (ways - choices(all, drawn)).exp()
            };
            match count == 5 && v[4] != 0.0 {
                true if own - least > 10_000.0 => Outcome::TooLong,
                true => {
                    let owns = (0..).map(|i| least + f64::from(i));
                    Outcome::Number(owns.take_while(|i| *i <= own).map(part).sum())
                }
                false => Outcome::Number(if own < least { 0.0 } else { part(own) }),
            }
        }
        _ => Outcome::TooLong,
    }
}

/// Results that count something are whole while numbers are exact.
fn rounded(value: f64, size: f64) -> f64 {
    match value < 1e12 && size < 1e6 {
        true => value.round(),
        false => value,
    }
}

fn density(x: f64) -> f64 {
    (-x * x / 2.0).exp() / TAU.sqrt()
}

pub(crate) fn normal(x: f64) -> f64 {
    erfc(-x * FRAC_1_SQRT_2) / 2.0
}

fn normal_inverse(p: f64) -> f64 {
    let tail = p.min(1.0 - p);
    // The other tail is the exact one.
    let own = inverse(|x| -erfc(x) / 2.0, -tail, None) * SQRT_2;
    if p < 0.5 { -own } else { own }
}

/// The part of Student's distribution beyond a number that is not negative.
pub(crate) fn student(x: f64, free: f64) -> f64 {
    let sum = free + x * x;
    beta_parts(free / 2.0, 0.5, free / sum, x * x / sum).0 / 2.0
}

fn student_inverse(tail: f64, free: f64) -> f64 {
    inverse(|x| -student(x, free), -tail, None)
}

/// The parts of the F distribution below and beyond a number.
pub(crate) fn ratio(x: f64, m: f64, n: f64) -> (f64, f64) {
    let sum = m * x + n;
    beta_parts(m / 2.0, n / 2.0, m * x / sum, n / sum)
}

/// The part of the chi-squared distribution beyond a number.
pub(crate) fn chi_squared(x: f64, free: f64) -> f64 {
    gamma_parts(free / 2.0, x / 2.0).1
}

/// Logarithm of the number of ways to choose some of all.
fn choices(all: f64, own: f64) -> f64 {
    lgamma(all + 1.0) - lgamma(own + 1.0) - lgamma(all - own + 1.0)
}

fn binomial(own: f64, all: f64, p: f64) -> f64 {
    // Zero times the logarithm of zero is zero here.
    let power = |count: f64, logarithm: f64| match count == 0.0 {
        true => 0.0,
        false => count * logarithm,
    };
    (choices(all, own) + power(own, p.ln()) + power(all - own, (-p).ln_1p())).exp()
}

fn binomial_sum(own: f64, all: f64, p: f64) -> f64 {
    match own >= all {
        true => 1.0,
        false => beta_parts(all - own, own + 1.0, 1.0 - p, p).0,
    }
}

fn gamma_density(shape: f64, x: f64) -> f64 {
    match x == 0.0 {
        true if shape == 1.0 => 1.0,
        true if shape > 1.0 => 0.0,
        _ => gamma_factor(shape, x) / x,
    }
}

/// `x^shape * e^-x / Γ(shape)`.
fn gamma_factor(shape: f64, x: f64) -> f64 {
    if shape < 30.0 {
        return (shape * x.ln() - x - lgamma(shape)).exp();
    }
    // The logarithms of large numbers would cost digits. This is Stirling's
    // series (DLMF 5.11.1).
    let distance = (x - shape) / shape;
    let square = shape * shape;
    let rest = (1.0 / 12.0 - (1.0 / 360.0 - 1.0 / (1260.0 * square)) / square) / shape;
    (shape * (distance.ln_1p() - distance) - rest).exp() * (shape / TAU).sqrt()
}

/// Steps of a series or a fraction before it counts as endless. Large shapes
/// need about ten times their root.
const MAX_STEPS: u32 = 100_000;

/// The lower and the upper regularised incomplete gamma function (DLMF
/// 8.11.4 and 8.9.2).
fn gamma_parts(shape: f64, x: f64) -> (f64, f64) {
    if x <= 0.0 {
        return (0.0, 1.0);
    }
    if x == f64::INFINITY {
        return (1.0, 0.0);
    }
    let factor = gamma_factor(shape, x);
    if x < shape + 1.0 {
        let mut term = 1.0 / shape;
        let mut sum = term;
        for i in 1..MAX_STEPS {
            term *= x / (shape + f64::from(i));
            sum += term;
            if term < sum * 1e-17 {
                let lower = (sum * factor).min(1.0);
                return (lower, 1.0 - lower);
            }
        }
        return (f64::NAN, f64::NAN);
    }
    let start = x + 1.0 - shape;
    let terms = |i: f64| (i * (shape - i), start + 2.0 * i);
    match fraction(start, terms) {
        Some(value) => {
            let upper = (factor / value).min(1.0);
            (1.0 - upper, upper)
        }
        None => (f64::NAN, f64::NAN),
    }
}

/// A continued fraction by the method of Lentz, from its first term and what
/// stands above and beside the line of the others.
fn fraction(first: f64, terms: impl Fn(f64) -> (f64, f64)) -> Option<f64> {
    let safe = |value: f64| if value == 0.0 { 1e-300 } else { value };
    let mut out = safe(first);
    let (mut c, mut d) = (out, 0.0);
    for i in 1..MAX_STEPS {
        let (above, beside) = terms(f64::from(i));
        d = 1.0 / safe(beside + above * d);
        c = safe(beside + above / c);
        out *= c * d;
        if (c * d - 1.0).abs() < 1e-16 {
            return Some(out);
        }
    }
    None
}

fn beta_logarithm(a: f64, b: f64) -> f64 {
    lgamma(a) + lgamma(b) - lgamma(a + b)
}

/// The regularised incomplete beta function and what is missing from one
/// (DLMF 8.17.22). `y` is `1 - x`, which can be known better.
fn beta_parts(a: f64, b: f64, x: f64, y: f64) -> (f64, f64) {
    if x <= 0.0 {
        return (0.0, 1.0);
    }
    if y <= 0.0 {
        return (1.0, 0.0);
    }
    if x > (a + 1.0) / (a + b + 2.0) {
        let (lower, upper) = beta_parts_below(b, a, y, x);
        return (upper, lower);
    }
    beta_parts_below(a, b, x, y)
}

fn beta_parts_below(a: f64, b: f64, x: f64, y: f64) -> (f64, f64) {
    let factor = (a * x.ln() + b * y.ln() - beta_logarithm(a, b)).exp() / a;
    let terms = |i: f64| {
        let half = (i / 2.0).floor();
        let above = match i % 2.0 == 0.0 {
            true => half * (b - half) * x / ((a + i - 1.0) * (a + i)),
            false => -(a + half) * (a + b + half) * x / ((a + i - 1.0) * (a + i)),
        };
        (above, 1.0)
    };
    match fraction(1.0, terms) {
        Some(value) => {
            let lower = (factor / value).min(1.0);
            (lower, 1.0 - lower)
        }
        None => (f64::NAN, f64::NAN),
    }
}

/// Where a function that does not decrease reaches a value, from zero up to a
/// limit or without one.
fn inverse(function: impl Fn(f64) -> f64, wanted: f64, limit: Option<f64>) -> f64 {
    if function(0.0) >= wanted {
        return 0.0;
    }
    if let Some(limit) = limit.filter(|limit| function(*limit) <= wanted) {
        return limit;
    }
    let mut to = limit.unwrap_or(1.0);
    while limit.is_none() && function(to) < wanted {
        to *= 2.0;
        if to > 1e300 {
            return f64::NAN;
        }
    }
    let mut from = 0.0;
    loop {
        let middle = f64::midpoint(from, to);
        if middle <= from || middle >= to || to < 1e-300 {
            return to;
        }
        match function(middle) {
            own if own.is_nan() => return own,
            own if own < wanted => from = middle,
            _ => to = middle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tails_keep_their_digits() {
        // From tables of the distributions with more digits than Excel shows.
        let close = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 1e-11, "{a} is not {b}");
        close(normal(-10.0), 7.619_853_024_160_527e-24);
        close(normal_inverse(1e-10), -6.361_340_902_404_056);
        close(student(1.0, 1.0), 0.25);
        close(2.0 * student(12.706_204_736_174_698, 1.0), 0.05);
        close(chi_squared(3.841_458_820_694_124, 1.0), 0.05);
        close(ratio(161.447_638_797_588_27, 1.0, 1.0).1, 0.05);
        close(gamma_parts(1e6, 1e6).0, 0.500_132_980_759_962_4);
        close(binomial_sum(1.0, 3.0, 0.5), 0.5);
    }
}
