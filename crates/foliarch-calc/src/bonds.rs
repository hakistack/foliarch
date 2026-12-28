//! Functions about securities, and the parts of years between dates.

use foliarch_core::calendar::{EPOCH_1904, date, first_of_month};

use crate::functions::root;
use crate::{Value, number};

fn invalid() -> Value {
    Value::error("#NUM!")
}

/// How the days of months and years count.
#[derive(Clone, Copy, PartialEq)]
enum Basis {
    /// Twelve months of 30 days, as in the United States.
    Months,
    Actual,
    /// Days of the calendar in years of 360 or 365 days.
    Days(f64),
    /// Twelve months of 30 days, as in Europe.
    European,
}

impl Basis {
    fn new(own: f64) -> Result<Self, Value> {
        Ok(match own.trunc() {
            0.0 => Self::Months,
            1.0 => Self::Actual,
            2.0 => Self::Days(360.0),
            3.0 => Self::Days(365.0),
            4.0 => Self::European,
            _ => return Err(invalid()),
        })
    }

    /// Days between two dates.
    fn between(self, from: i64, to: i64) -> f64 {
        match self {
            Self::Months => months(from, to, false),
            Self::European => {
                let ((y1, m1, d1), (y2, m2, d2)) = (date(from), date(to));
                thirties((y1, m1, d1.min(30)), (y2, m2, d2.min(30)))
            }
            _ => (to - from) as f64,
        }
    }

    /// Days of the year in which something starts and ends.
    fn year(self, from: i64, to: i64) -> f64 {
        match self {
            Self::Months | Self::European => 360.0,
            Self::Days(own) => own,
            Self::Actual => {
                let ((y1, m1, d1), (y2, m2, d2)) = (date(from), date(to));
                if y1 == y2 || y1 + 1 == y2 && (m1, d1) >= (m2, d2) {
                    let has_day = |year: i64| {
                        let day = first_of_month(year, 3) - 1;
                        is_leap(year) && (from..=to).contains(&day)
                    };
                    let is_long = y1 == y2 && is_leap(y1) || has_day(y1) || has_day(y2);
                    return if is_long { 366.0 } else { 365.0 };
                }
                // The usual length of the years.
                let days = first_of_month(y2 + 1, 1) - first_of_month(y1, 1);
                days as f64 / (y2 - y1 + 1) as f64
            }
        }
    }
}

fn is_leap(year: i64) -> bool {
    first_of_month(year, 3) - first_of_month(year, 2) == 29
}

/// Days between two dates in months of 30 days.
fn thirties((y1, m1, d1): (i64, u32, u32), (y2, m2, d2): (i64, u32, u32)) -> f64 {
    let months = (y2 - y1) * 12 + i64::from(m2) - i64::from(m1);
    (months * 30 + i64::from(d2) - i64::from(d1)) as f64
}

/// The same with the rules of the United States. `is_whole` if the end of
/// February is the end of a month whatever the first date is.
fn months(from: i64, to: i64, is_whole: bool) -> f64 {
    let ((y1, m1, mut d1), (y2, m2, mut d2)) = (date(from), date(to));
    let is_end = |day: i64, month: u32| month == 2 && date(day + 1).2 == 1;
    if is_end(to, m2) && (is_end(from, m1) || is_whole) {
        d2 = 30;
    }
    if d2 == 31 && (d1 >= 30 || is_whole) {
        d2 = 30;
    }
    if d1 == 31 || is_end(from, m1) {
        d1 = 30;
    }
    thirties((y1, m1, d1), (y2, m2, d2))
}

/// The part of a year between two dates.
fn part_of_year(first: i64, second: i64, basis: Basis) -> f64 {
    let (from, to) = (first.min(second), first.max(second));
    basis.between(from, to) / basis.year(from, to)
}

/// The dates between which a security pays interest.
struct Coupons {
    before: i64,
    after: i64,
    /// Number of payments after the settlement.
    count: f64,
    /// Days from the payment before to the settlement, and between payments.
    passed: f64,
    size: f64,
    /// Days from the settlement to the next payment.
    rest: f64,
}

impl Coupons {
    fn new(settled: i64, end: i64, yearly: f64, basis: Basis) -> Self {
        let step = 12 / yearly as i64;
        let (year, month, _) = date(end);
        let last = year * 12 + i64::from(month) - 1;
        // Payments are counted back from the end.
        let at = |i: i64| months_after(end, -i * step);
        let (year, month, _) = date(settled);
        let mut count = (last - year * 12 - i64::from(month) + 1) / step;
        while at(count) > settled {
            count += 1;
        }
        while count > 0 && at(count - 1) <= settled {
            count -= 1;
        }
        let (before, after) = (at(count), at(count - 1));
        let passed = basis.between(before, settled);
        let size = match basis {
            Basis::Actual => (after - before) as f64,
            Basis::Days(own) => own / yearly,
            _ => 360.0 / yearly,
        };
        let rest = match basis {
            Basis::Months => months(before, after, true) - passed,
            _ => basis.between(settled, after),
        };
        Self {
            before,
            after,
            count: count as f64,
            passed,
            size,
            rest,
        }
    }

    /// What a security is worth that pays a rate and earns another one.
    fn price(&self, rate: f64, earned: f64, end: f64, yearly: f64) -> f64 {
        let payment = 100.0 * rate / yearly;
        let rest = (self.size - self.passed) / self.size;
        let due = payment * self.passed / self.size;
        let growth = earned / yearly;
        if self.count == 1.0 {
            return (end + payment) / (1.0 + rest * growth) - due;
        }
        let logarithm = growth.ln_1p();
        let payments = match growth == 0.0 {
            true => self.count,
            false => (-self.count * logarithm).exp_m1() / (-logarithm).exp_m1(),
        };
        let last = end * (-(self.count - 1.0 + rest) * logarithm).exp();
        last + payment * payments * (-rest * logarithm).exp() - due
    }
}

/// `None` for an unknown name or number of arguments, for dates before March
/// 1900, and for a yield that is not found.
pub(crate) fn bonds(name: &str, values: &[Value], date_1904: bool) -> Option<Result<Value, Value>> {
    // The most arguments, of which the last one is the basis, and how many of
    // them are dates.
    let (most, dates) = match name {
        "YEARFRAC" => (3, 2),
        "COUPPCD" | "COUPNCD" | "COUPNUM" | "COUPDAYBS" | "COUPDAYS" | "COUPDAYSNC" => (4, 2),
        "PRICE" | "YIELD" => (7, 2),
        "DURATION" | "MDURATION" => (6, 2),
        "INTRATE" | "RECEIVED" | "DISC" | "PRICEDISC" | "YIELDDISC" | "ACCRINTM" => (5, 2),
        "PRICEMAT" | "YIELDMAT" => (6, 3),
        "ACCRINT" => (8, 3),
        "ODDFPRICE" | "ODDFYIELD" => (9, 4),
        "ODDLPRICE" | "ODDLYIELD" => (8, 3),
        "AMORLINC" | "AMORDEGRC" => (7, 2),
        "TBILLEQ" | "TBILLPRICE" | "TBILLYIELD" => (3, 2),
        _ => return None,
    };
    let is_bill = name.starts_with("TBILL");
    let least = match name {
        _ if is_bill => most,
        "ACCRINT" => 6,
        _ => most - 1,
    };
    if !(least..=most).contains(&values.len()) {
        return None;
    }
    let mut values = values.to_vec();
    if name.starts_with("AMOR") {
        // The cost comes before the dates.
        values[..3].rotate_left(1);
    }
    let mut v = [0.0; 9];
    for (own, value) in v.iter_mut().zip(&values) {
        *own = match value {
            Value::Bool(own) if name == "ACCRINT" && values.len() == 8 => f64::from(u8::from(*own)),
            // A truth value is no number here.
            Value::Bool(_) => return Some(Err(Value::error("#VALUE!"))),
            value => match value.number_in(date_1904) {
                Ok(own) => own,
                Err(error) => return Some(Err(error)),
            },
        };
    }
    let shift = if date_1904 { EPOCH_1904 } else { 0 };
    let mut days = [0; 4];
    for (day, own) in days.iter_mut().zip(&v[..dates]) {
        if !(0.0..2_958_466.0).contains(own) {
            return Some(Err(invalid()));
        }
        *day = *own as i64 + shift;
        if *day < 61 {
            return None;
        }
    }
    let basis = match name {
        _ if is_bill => 2.0,
        "ACCRINT" => v[6],
        _ => v[most - 1],
    };
    let basis = match Basis::new(basis) {
        Ok(basis) => basis,
        Err(error) => return Some(Err(error)),
    };
    if name == "YEARFRAC" {
        return Some(Ok(number(Ok(part_of_year(days[0], days[1], basis)))));
    }
    if name == "ACCRINT" {
        let is_whole = values.len() < 8 || v[7] != 0.0;
        let [issue, first, settled, _] = days;
        return accrued([issue, first, settled], [v[3], v[4], v[5]], basis, is_whole);
    }
    let [from, to, issue, first] = days;
    // Whether Excel allows a first period without days is not known.
    if name.starts_with("AMOR") && from == to {
        return None;
    }
    if from >= to || issue > from {
        return Some(Err(invalid()));
    }
    if name.starts_with("AMOR") {
        return written_off(name, [from, to], [v[2], v[3], v[4], v[5]], basis);
    }
    if name.starts_with("ODD") {
        let own = [v[most - 5], v[most - 4], v[most - 3], v[most - 2].trunc()];
        let [rate, given, end, yearly] = own;
        let is_price = name.ends_with("PRICE");
        let is_valid = rate >= 0.0 && end > 0.0 && (given > 0.0 || is_price && given == 0.0);
        if !is_valid || ![1.0, 2.0, 4.0].contains(&yearly) || issue == from {
            return Some(Err(invalid()));
        }
        let worth = |earned| match name.starts_with("ODDF") {
            true => odd_first([from, to, issue, first], [rate, earned, end, yearly], basis),
            false => odd_last([from, to, issue], [rate, earned, end, yearly], basis),
        };
        if name.starts_with("ODDF") {
            let is_payment = first < to && Coupons::new(first, to, yearly, basis).before == first;
            if first <= from || !is_payment {
                return Some(Err(invalid()));
            }
        }
        return Some(Ok(number(Ok(match name {
            "ODDLYIELD" => odd_last_yield([from, to, issue], own, basis),
            "ODDFYIELD" => root(|earned| worth(earned) - given, rate.max(0.01))?,
            _ => worth(given),
        }))));
    }
    let (a, b) = (v[2], v[3]);
    let checked = |is_valid: bool, value: f64| match is_valid {
        true => Ok(number(Ok(value))),
        false => Err(invalid()),
    };
    // Discounts and interest that are paid once.
    let (span, year) = (basis.between(from, to), basis.year(from, to));
    let bill = |days: f64| 1.0 - a * days / 360.0;
    let out = match name {
        _ if is_bill && to > same_day(from, 12) => Err(invalid()),
        "TBILLPRICE" => checked(a > 0.0 && bill(span) > 0.0, 100.0 * bill(span)),
        "TBILLYIELD" => checked(a > 0.0, (100.0 - a) / a * 360.0 / span),
        "TBILLEQ" if a <= 0.0 || bill(span) <= 0.0 => Err(invalid()),
        "TBILLEQ" if span <= 182.0 => checked(true, 365.0 * a / (360.0 - a * span)),
        "TBILLEQ" => {
            // Interest is paid after half a year.
            let part = span / if span == 366.0 { 366.0 } else { 365.0 };
            let price = bill(span);
            let own = part * part - (2.0 * part - 1.0) * (1.0 - 1.0 / price);
            checked(true, 2.0 * (own.sqrt() - part) / (2.0 * part - 1.0))
        }
        "INTRATE" => checked(a > 0.0 && b > 0.0, (b - a) / a * year / span),
        "RECEIVED" => {
            let rest = 1.0 - b * span / year;
            checked(a > 0.0 && b > 0.0 && rest > 0.0, a / rest)
        }
        "DISC" => checked(a > 0.0 && b > 0.0, (b - a) / b * year / span),
        "PRICEDISC" => checked(a > 0.0 && b > 0.0, b - a * b * span / year),
        "YIELDDISC" => checked(a > 0.0 && b > 0.0, (b - a) / a * year / span),
        "ACCRINTM" => checked(a > 0.0 && b > 0.0, a * b * span / year),
        "PRICEMAT" | "YIELDMAT" => {
            let year = basis.year(issue, from);
            let (rate, all) = (v[3], basis.between(issue, to) / year);
            let passed = basis.between(issue, from) / year;
            let rest = all - passed;
            let (own, end) = (v[4], 1.0 + all * rate);
            match name {
                "PRICEMAT" => {
                    let price = end / (1.0 + rest * own) - passed * rate;
                    checked(rate >= 0.0 && own >= 0.0, 100.0 * price)
                }
                _ => {
                    let paid = own / 100.0 + passed * rate;
                    checked(rate >= 0.0 && own > 0.0, (end - paid) / paid / rest)
                }
            }
        }
        _ => {
            let yearly = v[most - 2].trunc();
            if ![1.0, 2.0, 4.0].contains(&yearly) {
                return Some(Err(invalid()));
            }
            let own = Coupons::new(from, to, yearly, basis);
            let day = |day: i64| checked(true, (day - shift) as f64);
            match name {
                "COUPPCD" => day(own.before),
                "COUPNCD" => day(own.after),
                "COUPNUM" => checked(true, own.count),
                "COUPDAYBS" => checked(true, own.passed),
                // Excel counts to a day that does not exist if the payments are
                // on different days of their months.
                "COUPDAYS" if basis == Basis::Actual && date(own.before).2 != date(own.after).2 => {
                    return None;
                }
                "COUPDAYS" => checked(true, own.size),
                "COUPDAYSNC" => checked(true, own.rest),
                "PRICE" => {
                    let is_valid = a >= 0.0 && b >= 0.0 && v[4] > 0.0;
                    checked(is_valid, own.price(a, b, v[4], yearly))
                }
                "YIELD" => {
                    if a < 0.0 || b <= 0.0 || v[4] <= 0.0 {
                        return Some(Err(invalid()));
                    }
                    let missing = |earned| own.price(a, earned, v[4], yearly) - b;
                    checked(true, root(missing, a.max(0.01))?)
                }
                _ => {
                    if a < 0.0 || b < 0.0 {
                        return Some(Err(invalid()));
                    }
                    let (payment, growth) = (100.0 * a / yearly, 1.0 + b / yearly);
                    let rest = (own.size - own.passed) / own.size;
                    let (mut worth, mut late) = (0.0, 0.0);
                    for i in 0..own.count as u32 {
                        let time = f64::from(i) + rest;
                        let is_last = f64::from(i) + 1.0 == own.count;
                        let paid = payment + if is_last { 100.0 } else { 0.0 };
                        let paid = paid / growth.powf(time);
                        worth += paid;
                        late += paid * time;
                    }
                    let duration = late / worth / yearly;
                    let is_plain = name == "DURATION";
                    checked(
                        true,
                        if is_plain {
                            duration
                        } else {
                            duration / growth
                        },
                    )
                }
            }
        }
    };
    Some(out)
}

/// `ACCRINT`: what a security has earned from its issue to the settlement, or
/// since the last payment. `None` for a settlement after the first payment, for
/// which Excel's rule is not known.
fn accrued(
    [issue, first, settled]: [i64; 3],
    [rate, value, yearly]: [f64; 3],
    basis: Basis,
    is_whole: bool,
) -> Option<Result<Value, Value>> {
    let yearly = yearly.trunc();
    let is_valid = issue < settled && rate > 0.0 && value > 0.0;
    if !is_valid || ![1.0, 2.0, 4.0].contains(&yearly) {
        return Some(Err(invalid()));
    }
    if settled > first {
        return None;
    }
    let step = 12 / yearly as i64;
    let mut end = months_after(first, -step);
    let days = basis.between(end.max(issue), settled);
    let size = match basis {
        Basis::Actual => (first - end) as f64,
        Basis::Days(own) => own / yearly,
        _ => 360.0 / yearly,
    };
    let mut periods = days / size;
    // Whole periods before, the first of which can be shorter.
    while end > issue {
        let start = months_after(end, -step);
        periods += match (issue > start, basis) {
            (false, _) => f64::from(u8::from(is_whole)),
            (true, Basis::Months) => months(issue, end, false) / months(start, end, true),
            (true, Basis::Days(365.0)) => basis.between(issue, end) * yearly / 365.0,
            (true, Basis::Days(_)) => basis.between(issue, end) / months(start, end, false),
            (true, _) => basis.between(issue, end) / basis.between(start, end),
        };
        end = start;
    }
    Some(Ok(number(Ok(value * rate / yearly * periods))))
}

/// The same day in another month, or the last one if the day is the last one
/// or does not exist there.
fn months_after(day: i64, count: i64) -> i64 {
    let there = same_day(day, count);
    match end_of_month(day) == day {
        true => end_of_month(there),
        false => there,
    }
}

/// The same day in another month, or the last one if it does not exist there.
fn same_day(day: i64, count: i64) -> i64 {
    let (year, month, own) = date(day);
    let months = year * 12 + i64::from(month) - 1 + count;
    let first = first_of_month(months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
    (first + i64::from(own) - 1).min(end_of_month(first))
}

fn end_of_month(day: i64) -> i64 {
    let (year, month, _) = date(day);
    first_of_month(year + i64::from(month == 12), month % 12 + 1) - 1
}

/// What payments of one are worth that start after a period.
fn payments(growth: f64, count: f64) -> f64 {
    match growth == 0.0 {
        true => count,
        false => -(-count * growth.ln_1p()).exp_m1() / growth,
    }
}

/// `ODDFPRICE`: what a security is worth whose first period is shorter or
/// longer than the others.
fn odd_first(
    [settled, end, issue, first]: [i64; 4],
    [rate, earned, redemption, yearly]: [f64; 4],
    basis: Basis,
) -> f64 {
    let (payment, growth) = (100.0 * rate / yearly, earned / yearly);
    let own = Coupons::new(settled, first, yearly, basis);
    let after = Coupons::new(first, end, yearly, basis).count;
    let (size, all) = (own.size, basis.between(issue, first));
    let worth = |time: f64| (-time * growth.ln_1p()).exp();
    // Interest of the first payment and the part that belongs to the seller, in
    // payments, and the time until then.
    let (paid, due, time) = if all < size {
        let passed = basis.between(issue, settled).max(0.0) / size;
        (
            all / size,
            passed,
            basis.between(settled, first).max(0.0) / size,
        )
    } else {
        let (mut paid, mut due, mut late) = (0.0, 0.0, first);
        for i in (1..=Coupons::new(issue, first, yearly, basis).count as u32).rev() {
            let early = same_day(late, -12 / yearly as i64);
            let size = match basis {
                Basis::Actual => (late - early) as f64,
                _ => size,
            };
            let whole = if i > 1 {
                size
            } else {
                basis.between(issue, late).max(0.0)
            };
            paid += whole / size;
            due += basis.between(issue.max(early), settled.min(late)).max(0.0) / size;
            late = early;
        }
        let rest = match basis {
            Basis::Days(_) => (own.after - settled) as f64,
            _ => size - own.passed,
        };
        let periods = periods_until(first, settled, 12 / yearly as i64);
        (paid, due, periods + rest / size)
    };
    let later = payment * payments(growth, after);
    worth(time) * (redemption * worth(after) + payment * paid + later) - payment * due
}

/// Number of whole periods from a settlement to a first payment.
fn periods_until(first: i64, settled: i64, step: i64) -> f64 {
    let (_, month, day) = date(first);
    let is_end = |day: i64| end_of_month(day) == day;
    let is_end = is_end(first) || month != 2 && day > 28 && is_end(settled);
    let moved = |day: i64, count: i64| match is_end {
        true => end_of_month(same_day(day, count)),
        false => same_day(day, count),
    };
    let start = moved(settled, 0);
    let mut count = f64::from(u8::from(settled < start));
    let mut at = moved(start, step);
    while at < first {
        count += 1.0;
        at = moved(at, step);
    }
    count
}

/// For a security whose last period is shorter or longer than the others: the
/// interest of the last payment, the part of it that belongs to the seller, and
/// the time until then, in payments.
fn odd_last_parts([settled, end, last]: [i64; 3], yearly: f64, basis: Basis) -> [f64; 3] {
    let whole = |from: i64, to: i64| match basis {
        Basis::Months => months(from, to, true),
        _ => basis.between(from, to),
    };
    let count = Coupons::new(last, end, yearly, basis).count as u32;
    let mut out = [0.0; 3];
    let mut early = last;
    for i in 1..=count {
        let late = same_day(early, 12 / yearly as i64);
        let size = whole(early, late).max(0.0);
        let paid = if i < count {
            size
        } else {
            whole(early, end).max(0.0)
        };
        let due = match () {
            () if late < settled => paid,
            () if early < settled => basis.between(early, settled).max(0.0),
            () => 0.0,
        };
        let rest = basis.between(settled.max(early), end.min(late)).max(0.0);
        for (sum, part) in out.iter_mut().zip([paid, due, rest]) {
            *sum += part / size;
        }
        early = late;
    }
    out
}

/// `ODDLPRICE`.
fn odd_last(days: [i64; 3], [rate, earned, redemption, yearly]: [f64; 4], basis: Basis) -> f64 {
    let [paid, due, time] = odd_last_parts(days, yearly, basis);
    let payment = 100.0 * rate / yearly;
    (paid * payment + redemption) / (1.0 + time * earned / yearly) - due * payment
}

/// `ODDLYIELD`.
fn odd_last_yield(
    days: [i64; 3],
    [rate, price, redemption, yearly]: [f64; 4],
    basis: Basis,
) -> f64 {
    let [paid, due, time] = odd_last_parts(days, yearly, basis);
    let payment = 100.0 * rate / yearly;
    let cost = due * payment + price;
    (paid * payment + redemption - cost) / cost * yearly / time
}

/// `AMORLINC` and `AMORDEGRC`: what something loses in a year by the rules of
/// France. `None` if there is nothing to lose, and for lives at which the rule
/// changes.
fn written_off(
    name: &str,
    [bought, first]: [i64; 2],
    [cost, rest, period, rate]: [f64; 4],
    basis: Basis,
) -> Option<Result<Value, Value>> {
    let life = 1.0 / rate;
    let is_linear = name == "AMORLINC";
    let is_valid = cost >= 0.0 && rest >= 0.0 && period >= 0.0 && rate > 0.0;
    if !is_valid || basis == Basis::Days(360.0) {
        return Some(Err(invalid()));
    }
    if rest >= cost || !is_linear && [3.0, 4.0, 5.0].contains(&life) {
        return None;
    }
    if !is_linear && (life < 3.0 || life > 4.0 && life < 5.0) {
        return Some(Err(invalid()));
    }
    let life = life.ceil();
    if period > life {
        return Some(Ok(Value::Number(0.0)));
    }
    let factor = match life {
        _ if is_linear => 1.0,
        ..=4.0 => 1.5,
        ..=6.0 => 2.0,
        _ => 2.5,
    };
    let rate = rate * factor;
    let day = |own: i64| {
        let is_last = date(own).1 == 2 && date(own).2 == 29;
        let is_actual = matches!(basis, Basis::Actual | Basis::Days(_));
        own - i64::from(is_actual && is_last)
    };
    let year = match basis {
        Basis::Actual if is_leap(date(bought).0) => 366.0,
        Basis::Actual => 365.0,
        _ => basis.year(bought, first),
    };
    let earliest = basis.between(day(bought), day(first)) / year * rate * cost;
    let (earliest, life) = match earliest == 0.0 {
        true => (rate * cost, life),
        false => (earliest, life + 1.0),
    };
    let earliest = earliest.min(cost - rest);
    if is_linear {
        let left = cost - rest - earliest - (period.trunc() - 1.0) * rate * cost;
        let own = match period {
            0.0 => earliest,
            ..1.0 => rate * cost,
            _ => (rate * cost).min(left).max(0.0),
        };
        return Some(Ok(number(Ok(own))));
    }
    // Excel calculates with fewer digits, so that almost a half is a half.
    let round = |own: f64| ((own * 1e13).round() / 1e13).round();
    let earliest = round(earliest);
    if period == 0.0 {
        return Some(Ok(number(Ok(earliest))));
    }
    if period > 1e4 {
        return None;
    }
    let (mut left, mut lost) = (cost - earliest, 0.0);
    for i in 1..=period as u32 {
        // Half of what is left in the year before the last, then all of it.
        let part = match life - f64::from(i) - 1.0 {
            ..2.0 => 1.0,
            2.0 => 0.5,
            _ => rate,
        };
        lost = if left < rest { 0.0 } else { left * part };
        left -= lost;
    }
    Some(Ok(number(Ok(round(lost)))))
}
