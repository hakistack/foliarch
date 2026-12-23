//! Functions about loans and savings.

use crate::functions::root;
use crate::{Value, number};

/// Periods of a depreciation. In a hostile file they could be billions.
const MAX_LIFE: f64 = 1e4;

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
    match rate < -1.0 {
        true => (1.0 + rate).powf(count) - 1.0,
        false => (count * rate.ln_1p()).exp_m1(),
    }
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
        "EFFECT" | "NOMINAL" | "DOLLARDE" | "DOLLARFR" => 2..=2,
        "SLN" | "RRI" | "PDURATION" => 3..=3,
        "SYD" | "ISPMT" => 4..=4,
        "DB" | "DDB" => 4..=5,
        "VDB" => 5..=7,
        "CUMIPMT" | "CUMPRINC" => 6..=6,
        _ => return None,
    };
    if !counts.contains(&values.len()) {
        return None;
    }
    let mut numbers = [0.0; 7];
    for (number, value) in numbers.iter_mut().zip(values) {
        *number = match value.number() {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        };
    }
    let [rate, a, b, c, d, e, _] = numbers;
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
        "IPMT" | "PPMT" => {
            let (period, count, present, future, is_early) = (a, b, c, d, is_early(e));
            if rate <= -1.0 || period < 1.0 || period >= count + 1.0 {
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
        _ => {
            let result = savings(name, values.len(), numbers)?;
            return Some(result.map(|own| number(Ok(own))));
        }
    };
    Some(Ok(number(Ok(out))))
}

/// Functions about depreciation, rates and prices; `None` for cases in which
/// Excel's rule is not known.
fn savings(name: &str, count: usize, numbers: [f64; 7]) -> Option<Result<f64, Value>> {
    let [a, b, c, d, e, f, g] = numbers;
    let invalid = || Err(Value::error("#NUM!"));
    let checked = |is_valid: bool, value: f64| if is_valid { Ok(value) } else { invalid() };
    Some(match name {
        "EFFECT" | "NOMINAL" => {
            let times = b.trunc();
            let is_valid = a > 0.0 && times >= 1.0;
            checked(
                is_valid,
                match name {
                    "EFFECT" => (times * (a / times).ln_1p()).exp_m1(),
                    _ => (a.ln_1p() / times).exp_m1() * times,
                },
            )
        }
        // A price such as 1.02 stands for 1 and 2/16.
        "DOLLARDE" | "DOLLARFR" => match b.trunc() {
            ..0.0 => invalid(),
            0.0 => Err(Value::error("#DIV/0!")),
            parts => {
                let unit = 10f64.powf(parts.log10().ceil()) / parts;
                let unit = if name == "DOLLARDE" { unit } else { 1.0 / unit };
                Ok(a.trunc() + a.fract() * unit)
            }
        },
        "SLN" if c == 0.0 => Err(Value::error("#DIV/0!")),
        "SLN" => Ok((a - b) / c),
        "RRI" => checked(a > 0.0 && b != 0.0, (c / b).powf(1.0 / a) - 1.0),
        "PDURATION" => checked(a > 0.0 && b > 0.0 && c > 0.0, (c.ln() - b.ln()) / a.ln_1p()),
        "SYD" => checked(
            c > 0.0 && d > 0.0 && d <= c,
            (a - b) * (c - d + 1.0) * 2.0 / (c * (c + 1.0)),
        ),
        "ISPMT" if c == 0.0 => Err(Value::error("#DIV/0!")),
        "ISPMT" => Ok(d * a * (b / c - 1.0)),
        "DB" => {
            let first = if count > 4 { e.trunc() } else { 12.0 };
            let is_valid = a >= 0.0
                && b >= 0.0
                && c > 0.0
                && d > 0.0
                && (1.0..=12.0).contains(&first)
                && d.trunc() <= c.trunc() + f64::from(u8::from(first < 12.0));
            if !is_valid {
                return Some(invalid());
            }
            if a == 0.0 {
                return Some(Ok(0.0));
            }
            let rate = ((1.0 - (b / a).powf(1.0 / c)) * 1000.0).round() / 1000.0;
            let earliest = a * rate * first / 12.0;
            let left = |periods: f64| (a - earliest) * (1.0 - rate).powf(periods);
            Ok(match d.trunc() {
                ..=1.0 => earliest,
                own if own > c.trunc() => left(own - 2.0) * rate * (12.0 - first) / 12.0,
                own => left(own - 2.0) * rate,
            })
        }
        "DDB" => {
            let factor = if count > 4 { e } else { 2.0 };
            let is_valid = a >= 0.0 && b >= 0.0 && c > 0.0 && d > 0.0 && d <= c && factor > 0.0;
            if !is_valid {
                return Some(invalid());
            }
            // A part of the first period counts as all of it. The second one
            // starts with the first until it is over.
            Ok(match d {
                ..1.0 => declining(a, b, c, 1.0, factor),
                _ if d.fract() == 0.0 => declining(a, b, c, d, factor),
                _ if d > MAX_LIFE => return None,
                ..2.0 => variable([a, b, c, 0.0, d, factor], true),
                _ => variable([a, b, c, d - 1.0, d, factor], true),
            })
        }
        "VDB" => {
            let factor = if count > 5 { f } else { 2.0 };
            let keeps = count > 6 && g != 0.0;
            let is_valid = a >= 0.0 && b >= 0.0 && c > 0.0 && d >= 0.0 && d <= e && e <= c;
            if !is_valid || factor < 0.0 {
                return Some(invalid());
            }
            // Excel's result for a start within a period is not the rest of the
            // whole period.
            if c > MAX_LIFE || !keeps && d.fract() != 0.0 {
                return None;
            }
            Ok(variable([a, b, c, d, e, factor], keeps))
        }
        "CUMIPMT" | "CUMPRINC" => {
            // Periods that have only begun do not count.
            let (rate, all, present, from, to) = (a, b, c, d.ceil(), e.floor());
            let is_valid = rate > 0.0
                && all > 0.0
                && present > 0.0
                && d >= 1.0
                && e >= d
                && e <= all
                && (f == 0.0 || f == 1.0);
            if !is_valid {
                return Some(invalid());
            }
            if from > to {
                return None;
            }
            let is_early = f == 1.0;
            let own = payment(rate, all, present, 0.0, is_early);
            // What is left of the loan after some payments.
            let left = |count: f64| match (count == 0.0, is_early) {
                (true, _) => present,
                (_, true) => -balance(rate, count - 1.0, own, present + own, false),
                (_, false) => -balance(rate, count, own, present, false),
            };
            let paid = left(to) - left(from - 1.0);
            Ok(match name {
                "CUMPRINC" => paid,
                _ => own * (to - from + 1.0) - paid,
            })
        }
        _ => return None,
    })
}

/// What something loses in a period, as a part of what it is worth by then.
fn declining(cost: f64, rest: f64, life: f64, period: f64, factor: f64) -> f64 {
    let rate = (factor / life).min(1.0);
    let before = match rate == 1.0 {
        true if period == 1.0 => cost,
        true => 0.0,
        false => cost * (1.0 - rate).powf(period - 1.0),
    };
    let after = cost * (1.0 - rate).powf(period);
    (before - after.max(rest)).max(0.0)
}

/// `VDB`: what something loses between two times. Unless it `keeps` to that,
/// equal parts take over as soon as they are more
/// (`ScInterpreter::ScVDB`).
fn variable([cost, rest, life, from, to, factor]: [f64; 6], keeps: bool) -> f64 {
    let (first, last) = (from.floor(), to.ceil());
    if keeps {
        let mut sum = 0.0;
        for i in first as u32 + 1..=last as u32 {
            let i = f64::from(i);
            // Only a part of the first and of the last period counts.
            let part = (to.min(i) - from.max(i - 1.0)).max(0.0);
            sum += declining(cost, rest, life, i, factor) * part;
        }
        return sum;
    }
    let lost = |cost: f64, left: f64, count: f64| {
        let mut worth = cost - rest;
        let mut equal = None;
        let mut sum = 0.0;
        let periods = count.ceil() as u32;
        for i in 1..=periods {
            let own = equal.unwrap_or_else(|| {
                let own = declining(cost, rest, life, i.into(), factor);
                let even = worth / (left - f64::from(i) + 1.0);
                match even > own {
                    true => {
                        equal = Some(even);
                        even
                    }
                    false => {
                        worth -= own;
                        own
                    }
                }
            });
            let part = if i == periods {
                count + 1.0 - f64::from(i)
            } else {
                1.0
            };
            sum += own * part;
        }
        sum
    };
    // From the start of a period to its end, or a part of it.
    let after = |time: f64| cost - lost(cost, life, time);
    let mut out = lost(after(first), life - first, last - first);
    if from > first {
        out -= (from - first) * lost(after(first), life - first, 1.0);
    }
    if to < last {
        out -= (last - to) * lost(after(last - 1.0), life - last + 1.0, 1.0);
    }
    out
}
