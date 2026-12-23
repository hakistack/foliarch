//! Functions about loans and savings.

use crate::functions::root;
use crate::{Value, number};

/// What a series of equal payments has in common: rate, number of payments,
/// payment, present value and future value, and whether payments are due at the
/// start of a period.
fn balance(rate: f64, count: f64, payment: f64, present: f64, is_early: bool) -> f64 {
    let interest = interest(rate, count);
    match rate == 0.0 {
        true => -(present + payment * count),
        false => {
            let due = payment * if is_early { 1.0 + rate } else { 1.0 };
            -(present * (interest + 1.0) + due * interest / rate)
        }
    }
}

/// What one unit of money earns, also for a rate near zero.
fn interest(rate: f64, count: f64) -> f64 {
    (count * rate.ln_1p()).exp_m1()
}

fn payment(rate: f64, count: f64, present: f64, future: f64, is_early: bool) -> f64 {
    let interest = interest(rate, count);
    match rate == 0.0 {
        true => -(present + future) / count,
        false => {
            let due = if is_early { 1.0 + rate } else { 1.0 };
            -(present * (interest + 1.0) + future) * rate / (due * interest)
        }
    }
}

/// `None` for an unknown name or number of arguments, and for a rate that is
/// not found.
pub(crate) fn finance(name: &str, values: &[Value]) -> Option<Result<Value, Value>> {
    let counts = match name {
        "PMT" | "PV" | "FV" | "NPER" => 3..=5,
        "IPMT" | "PPMT" => 4..=6,
        "RATE" => 3..=6,
        _ => return None,
    };
    if !counts.contains(&values.len()) {
        return None;
    }
    let mut numbers = [0.0; 6];
    for (number, value) in numbers.iter_mut().zip(values) {
        *number = match value.number() {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        };
    }
    let [rate, a, b, c, d, e] = numbers;
    let is_early = |kind: f64| kind != 0.0;
    let out = match name {
        "PMT" => payment(rate, a, b, c, is_early(d)),
        "FV" => balance(rate, a, b, c, is_early(d)),
        "PV" => {
            let grown = balance(rate, a, b, 0.0, is_early(d)) - c;
            grown / (1.0 + rate).powf(a)
        }
        "RATE" => {
            let (count, payment, present, future) = (rate, a, b, c);
            let guess = if values.len() == 6 { e } else { 0.1 };
            let missing = |rate| future - balance(rate, count, payment, present, is_early(d));
            root(missing, guess)?
        }
        "NPER" if rate == 0.0 => -(b + c) / a,
        "NPER" => {
            let due = a * if is_early(d) { 1.0 + rate } else { 1.0 } / rate;
            ((due - c) / (due + b)).ln() / (1.0 + rate).ln()
        }
        _ => {
            let (period, count, present, future, is_early) = (a, b, c, d, is_early(e));
            if period < 1.0 || period >= count + 1.0 {
                return Some(Err(Value::error("#NUM!")));
            }
            let all = payment(rate, count, present, future, is_early);
            let interest = match (is_early, period == 1.0) {
                (true, true) => 0.0,
                (true, false) => (balance(rate, period - 2.0, all, present, true) - all) * rate,
                (false, _) => balance(rate, period - 1.0, all, present, false) * rate,
            };
            if name == "IPMT" {
                interest
            } else {
                all - interest
            }
        }
    };
    Some(Ok(number(Ok(out))))
}
