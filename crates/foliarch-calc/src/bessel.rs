//! Bessel functions.

use crate::{Value, number};

/// The highest order. Beyond it, results are zero or too large for most values.
const MAX_ORDER: f64 = 1_000.0;

/// `None` for an unknown name or number of arguments, and for orders that are
/// very high.
pub(crate) fn bessel(name: &str, values: &[Value]) -> Option<Result<Value, Value>> {
    let ("BESSELI" | "BESSELJ" | "BESSELK" | "BESSELY", [x, order]) = (name, values) else {
        return None;
    };
    let (x, order) = match (x.number(), order.number()) {
        (Ok(x), Ok(order)) => (x, order.trunc()),
        (Err(error), _) | (_, Err(error)) => return Some(Err(error)),
    };
    let is_valid = matches!(name, "BESSELI" | "BESSELJ") || x > 0.0;
    if order < 0.0 || !is_valid {
        return Some(Err(Value::error("#NUM!")));
    }
    if order > MAX_ORDER {
        return None;
    }
    let sign = if x < 0.0 && order % 2.0 == 1.0 {
        -1.0
    } else {
        1.0
    };
    Some(Ok(number(Ok(match name {
        "BESSELJ" => sign * libm::jn(order as i32, x.abs()),
        "BESSELY" => libm::yn(order as i32, x),
        "BESSELI" => sign * first_modified(x.abs(), order),
        _ => second_modified(x, order),
    }))))
}

/// The sum of the powers, none of which is negative.
fn first_modified(x: f64, order: f64) -> f64 {
    if x > 720.0 {
        return f64::INFINITY;
    }
    if x == 0.0 {
        return if order == 0.0 { 1.0 } else { 0.0 };
    }
    let half = x / 2.0;
    let mut term = (order * half.ln() - libm::lgamma(order + 1.0)).exp();
    let mut sum = term;
    let mut i = 1.0;
    while term > sum * 1e-17 {
        term *= half / i * (half / (i + order));
        sum += term;
        i += 1.0;
    }
    sum
}

/// Polynomials that Excel uses as well, so that only eight digits are right.
#[allow(clippy::approx_constant, reason = "Excel uses eight digits of it")]
fn second_modified(x: f64, order: f64) -> f64 {
    let sum = |factors: [f64; 7], y: f64| {
        let factors = factors.iter().rev();
        factors.fold(0.0, |sum, own| sum * y + own)
    };
    let half = x / 2.0;
    let (mut before, mut own) = if x <= 2.0 {
        let y = half * half;
        let first = [
            -0.577_215_66,
            0.422_784_20,
            0.230_697_56,
            0.034_885_90,
            0.002_626_98,
            0.000_107_50,
            0.000_007_4,
        ];
        let second = [
            1.0,
            0.154_431_44,
            -0.672_785_79,
            -0.181_568_97,
            -0.019_194_02,
            -0.001_104_04,
            -0.000_046_86,
        ];
        (
            sum(first, y) - half.ln() * first_modified(x, 0.0),
            sum(second, y) / x + half.ln() * first_modified(x, 1.0),
        )
    } else {
        let first = [
            1.253_314_14,
            -0.078_323_58,
            0.021_895_68,
            -0.010_624_46,
            0.005_878_72,
            -0.002_515_40,
            0.000_532_08,
        ];
        let second = [
            1.253_314_14,
            0.234_986_19,
            -0.036_556_20,
            0.015_042_68,
            -0.007_803_53,
            0.003_256_14,
            -0.000_682_45,
        ];
        let size = (-x).exp() / x.sqrt();
        (
            size * sum(first, 1.0 / half),
            size * sum(second, 1.0 / half),
        )
    };
    if order == 0.0 {
        return before;
    }
    for i in 1..order as u32 {
        (before, own) = (own, before + f64::from(i) / half * own);
    }
    own
}
