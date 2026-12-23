//! Functions that compare lists of numbers or describe them.

use crate::criteria::at;
use crate::distribution::{chi_squared, normal, ratio, student};
use crate::functions::{quantile, root, sorted, statistic, whole};
use crate::parser::Expr;
use crate::{Calculator, Place, Unsupported, Value, number};

/// Returns early with the error that an argument has.
macro_rules! known {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => return Ok(Some(error.into())),
        }
    };
}
pub(crate) use known;

fn invalid() -> Value {
    Value::error("#NUM!")
}

fn divided() -> Value {
    Value::error("#DIV/0!")
}

/// Sums over pairs of numbers.
struct Moments {
    count: f64,
    means: [f64; 2],
    /// Squares of the distances from the means, and their products.
    squares: [f64; 2],
    products: f64,
}

impl Moments {
    fn new(pairs: &[(f64, f64)]) -> Self {
        let count = pairs.len() as f64;
        let mean = |own: fn(&(f64, f64)) -> f64| {
            // Large numbers next to each other keep their digits this way.
            let first = pairs.first().map_or(0.0, own);
            first + pairs.iter().map(|pair| own(pair) - first).sum::<f64>() / count
        };
        let means = [mean(|pair| pair.0), mean(|pair| pair.1)];
        let mut out = Self {
            count,
            means,
            squares: [0.0; 2],
            products: 0.0,
        };
        for (a, b) in pairs {
            let (a, b) = (a - means[0], b - means[1]);
            out.squares[0] += a * a;
            out.squares[1] += b * b;
            out.products += a * b;
        }
        out
    }
}

impl Calculator<'_> {
    /// Functions that need lists; `None` for all others.
    pub(crate) fn listed(
        &mut self,
        name: &str,
        arguments: &[Expr],
        place: Place,
    ) -> Result<Option<Value>, Unsupported> {
        let result =
            match (name, arguments) {
                (
                    "CORREL" | "PEARSON" | "RSQ" | "SLOPE" | "INTERCEPT" | "STEYX" | "COVAR"
                    | "COVARIANCE.P" | "COVARIANCE.S",
                    [first, second],
                ) => {
                    let own = Moments::new(&known!(self.pairs(first, second, place)?));
                    // The first list depends on the second one.
                    let slope = own.products / own.squares[1];
                    let rest = own.squares[0] - own.products * slope;
                    let least = match name {
                        "STEYX" => 3.0,
                        "COVARIANCE.S" => 2.0,
                        _ => 1.0,
                    };
                    let covers = name.starts_with("COVAR");
                    match name {
                        _ if own.count < least => Err(divided()),
                        _ if !covers && own.squares[1] == 0.0 => Err(divided()),
                        "CORREL" | "PEARSON" | "RSQ" if own.squares[0] == 0.0 => Err(divided()),
                        "COVARIANCE.S" => Ok(own.products / (own.count - 1.0)),
                        "COVAR" | "COVARIANCE.P" => Ok(own.products / own.count),
                        "SLOPE" => Ok(slope),
                        "INTERCEPT" => Ok(own.means[0] - slope * own.means[1]),
                        "STEYX" => Ok((rest / (own.count - 2.0)).sqrt()),
                        "RSQ" => Ok(own.products * own.products / own.squares[0] / own.squares[1]),
                        _ => Ok(own.products / (own.squares[0] * own.squares[1]).sqrt()),
                    }
                }
                ("FORECAST" | "FORECAST.LINEAR", [x, first, second]) => {
                    let x = known!(self.value(x, place)?.number());
                    let own = Moments::new(&known!(self.pairs(first, second, place)?));
                    match own.count == 0.0 || own.squares[1] == 0.0 {
                        true => Err(divided()),
                        false => {
                            let slope = own.products / own.squares[1];
                            Ok(own.means[0] + slope * (x - own.means[1]))
                        }
                    }
                }
                ("SUMX2MY2" | "SUMX2PY2" | "SUMXMY2", [first, second]) => {
                    let pairs = known!(self.pairs(first, second, place)?);
                    if pairs.is_empty() {
                        return Ok(Some(divided()));
                    }
                    Ok(pairs
                        .iter()
                        .map(|(a, b)| match name {
                            "SUMX2MY2" => a * a - b * b,
                            "SUMX2PY2" => a * a + b * b,
                            _ => (a - b) * (a - b),
                        })
                        .sum())
                }
                ("PROB", [values, parts, least, ..]) if arguments.len() <= 4 => {
                    let pairs = known!(self.pairs(values, parts, place)?);
                    let least = known!(self.value(least, place)?.number());
                    let most = match arguments.get(3) {
                        Some(most) => known!(self.value(most, place)?.number()),
                        None => least,
                    };
                    let sum: f64 = pairs.iter().map(|pair| pair.1).sum();
                    let is_part = pairs.iter().all(|pair| pair.1 > 0.0 && pair.1 <= 1.0);
                    match is_part && (sum - 1.0).abs() < 1e-9 {
                        false => Err(invalid()),
                        true => {
                            let own = pairs.iter().filter(|pair| (least..=most).contains(&pair.0));
                            Ok(own.map(|pair| pair.1).sum())
                        }
                    }
                }
                ("T.TEST" | "TTEST", [first, second, tails, kind]) => {
                    let tails = known!(self.value(tails, place)?.number()).trunc();
                    let kind = known!(self.value(kind, place)?.number()).trunc();
                    if !(1.0..=2.0).contains(&tails) || !(1.0..=3.0).contains(&kind) {
                        return Ok(Some(invalid()));
                    }
                    let (size, free) = if kind == 1.0 {
                        let pairs = known!(self.pairs(first, second, place)?);
                        let distances: Vec<f64> = pairs.iter().map(|(a, b)| a - b).collect();
                        let (count, mean, variance) = known!(spread(&distances));
                        (mean / (variance / count).sqrt(), count - 1.0)
                    } else {
                        let first = known!(self.numbers(std::slice::from_ref(first), place)?);
                        let second = known!(self.numbers(std::slice::from_ref(second), place)?);
                        let (n, mean, own) = known!(spread(&first));
                        let (m, other_mean, other) = known!(spread(&second));
                        let distance = mean - other_mean;
                        if kind == 2.0 {
                            let free = n + m - 2.0;
                            let common = ((n - 1.0) * own + (m - 1.0) * other) / free;
                            (distance / (common * (1.0 / n + 1.0 / m)).sqrt(), free)
                        } else {
                            let (a, b) = (own / n, other / m);
                            let free = (a + b).powi(2) / (a * a / (n - 1.0) + b * b / (m - 1.0));
                            (distance / (a + b).sqrt(), free)
                        }
                    };
                    match size.is_finite() {
                        false => Err(divided()),
                        true => Ok(tails * student(size.abs(), free)),
                    }
                }
                ("F.TEST" | "FTEST", [first, second]) => {
                    let first = known!(self.numbers(std::slice::from_ref(first), place)?);
                    let second = known!(self.numbers(std::slice::from_ref(second), place)?);
                    let (n, _, own) = known!(spread(&first));
                    let (m, _, other) = known!(spread(&second));
                    match own == 0.0 || other == 0.0 {
                        true => Err(divided()),
                        false => {
                            let (below, beyond) = ratio(own / other, n - 1.0, m - 1.0);
                            Ok(2.0 * below.min(beyond))
                        }
                    }
                }
                ("CHISQ.TEST" | "CHITEST", [first, second]) => {
                    let source = known!(self.source(first, place, true)?);
                    let (rows, columns) = (f64::from(source.rows()), f64::from(source.columns()));
                    let pairs = known!(self.pairs(first, second, place)?);
                    let free = match rows == 1.0 || columns == 1.0 {
                        true => rows * columns - 1.0,
                        false => (rows - 1.0) * (columns - 1.0),
                    };
                    if free == 0.0 {
                        return Ok(Some(Value::error("#N/A")));
                    }
                    let parts = pairs
                        .iter()
                        .map(|(own, wanted)| (own - wanted).powi(2) / wanted);
                    match pairs.iter().any(|pair| pair.1 == 0.0) {
                        true => Err(divided()),
                        false => Ok(chi_squared(parts.sum(), free)),
                    }
                }
                ("Z.TEST" | "ZTEST", [list, x, ..]) if arguments.len() <= 3 => {
                    let numbers = known!(self.numbers(std::slice::from_ref(list), place)?);
                    let x = known!(self.value(x, place)?.number());
                    let count = numbers.len() as f64;
                    let deviation = match arguments.get(2) {
                        Some(own) => known!(self.value(own, place)?.number()),
                        None => known!(spread(&numbers)).2.sqrt(),
                    };
                    let mean = numbers.iter().sum::<f64>() / count;
                    match (numbers.is_empty(), deviation) {
                        (true, _) => Err(Value::error("#N/A")),
                        (_, 0.0) => Err(divided()),
                        (_, ..0.0) => Err(invalid()),
                        _ => Ok(normal((x - mean) / deviation * count.sqrt())),
                    }
                }
                ("GEOMEAN" | "HARMEAN", [_, ..]) => {
                    let numbers = known!(self.numbers(arguments, place)?);
                    let count = numbers.len() as f64;
                    match numbers.is_empty() || numbers.iter().any(|own| *own <= 0.0) {
                        true => Err(invalid()),
                        false if name == "GEOMEAN" => {
                            let sum: f64 = numbers.iter().map(|own| own.ln()).sum();
                            Ok((sum / count).exp())
                        }
                        false => Ok(count / numbers.iter().map(|own| 1.0 / own).sum::<f64>()),
                    }
                }
                ("SKEW" | "SKEW.P" | "KURT", [_, ..]) => {
                    let numbers = known!(self.numbers(arguments, place)?);
                    let count = numbers.len() as f64;
                    let least = if name == "KURT" { 4.0 } else { 3.0 };
                    if count < least {
                        return Ok(Some(divided()));
                    }
                    let (_, mean, variance) = known!(spread(&numbers));
                    let part = match name == "SKEW.P" {
                        true => variance * (count - 1.0) / count,
                        false => variance,
                    };
                    let power = if name == "KURT" { 4 } else { 3 };
                    let powers = numbers
                        .iter()
                        .map(|own| ((own - mean) / part.sqrt()).powi(power));
                    let sum: f64 = powers.sum();
                    let (a, b, c) = (count - 1.0, count - 2.0, count - 3.0);
                    match name {
                        _ if part == 0.0 => Err(divided()),
                        "SKEW" => Ok(sum * count / a / b),
                        "SKEW.P" => Ok(sum / count),
                        _ => Ok(sum * count * (count + 1.0) / a / b / c - 3.0 * a * a / b / c),
                    }
                }
                ("STDEVA" | "STDEVPA" | "VARA" | "VARPA", [_, ..]) => {
                    let numbers = known!(self.numbers_and_texts(arguments, place)?);
                    let name = match name {
                        "STDEVA" => "STDEV.S",
                        "STDEVPA" => "STDEV.P",
                        "VARA" => "VAR.S",
                        _ => "VAR.P",
                    };
                    return Ok(Some(statistic(name, &numbers)));
                }
                ("TRIMMEAN", [list, part]) => {
                    let numbers = known!(self.numbers(std::slice::from_ref(list), place)?);
                    let part = known!(self.value(part, place)?.number());
                    if numbers.is_empty() || !(0.0..1.0).contains(&part) {
                        return Ok(Some(invalid()));
                    }
                    let count = numbers.len();
                    let cut = whole(count as f64 * part / 2.0).floor() as usize;
                    let own = &sorted(&numbers)[cut..count - cut];
                    Ok(own.iter().sum::<f64>() / own.len() as f64)
                }
                ("PERCENTILE.EXC" | "QUARTILE.EXC", [list, part]) => {
                    let numbers = known!(self.numbers(std::slice::from_ref(list), place)?);
                    let part = known!(self.value(part, place)?.number());
                    let part = match name == "QUARTILE.EXC" {
                        true => part.trunc() / 4.0,
                        false => part,
                    };
                    exclusive(&numbers, part)
                }
                ("PERCENTRANK" | "PERCENTRANK.INC" | "PERCENTRANK.EXC", [list, x, ..])
                    if arguments.len() <= 3 =>
                {
                    let numbers = known!(self.numbers(std::slice::from_ref(list), place)?);
                    let x = known!(self.value(x, place)?.number());
                    let digits = match arguments.get(2) {
                        Some(own) if !own.is_omitted() => known!(self.value(own, place)?.number()),
                        _ => 3.0,
                    };
                    if numbers.is_empty() || digits < 1.0 {
                        return Ok(Some(invalid()));
                    }
                    let numbers = sorted(&numbers);
                    let below = numbers.partition_point(|own| *own < x);
                    let count = numbers.len() as f64;
                    let place = match numbers.get(below) {
                        Some(own) if *own == x => below as f64,
                        Some(own) if below > 0 => {
                            let before = numbers[below - 1];
                            below as f64 - 1.0 + (x - before) / (own - before)
                        }
                        _ => return Ok(Some(Value::error("#N/A"))),
                    };
                    let part = match name == "PERCENTRANK.EXC" {
                        true => (place + 1.0) / (count + 1.0),
                        false if count == 1.0 => 1.0,
                        false => place / (count - 1.0),
                    };
                    let unit = 10f64.powi(digits.min(15.0) as i32);
                    Ok(whole(part * unit).floor() / unit)
                }
                ("RANK.AVG", [own, list, ..]) if arguments.len() <= 3 => {
                    let own = known!(self.value(own, place)?.number());
                    let numbers = known!(self.numbers(std::slice::from_ref(list), place)?);
                    let is_rising = match arguments.get(2) {
                        Some(order) => known!(self.value(order, place)?.truth()),
                        None => false,
                    };
                    let before = numbers.iter().filter(|other| match is_rising {
                        true => **other < own,
                        false => **other > own,
                    });
                    let same = numbers.iter().filter(|other| **other == own).count();
                    match same {
                        0 => Err(Value::error("#N/A")),
                        same => Ok(before.count() as f64 + (same as f64 + 1.0) / 2.0),
                    }
                }
                ("GCD" | "LCM", [_, ..]) => {
                    let numbers = known!(self.numbers(arguments, place)?);
                    if numbers.iter().any(|own| *own < 0.0 || *own >= 9e15) {
                        return Ok(Some(invalid()));
                    }
                    let divisor = |mut a: f64, mut b: f64| {
                        while b != 0.0 {
                            (a, b) = (b, a % b);
                        }
                        a
                    };
                    let numbers = numbers.iter().map(|own| own.trunc());
                    let own = match name == "GCD" {
                        true => numbers.fold(0.0, divisor),
                        false => numbers.fold(1.0, |a, b| match a == 0.0 || b == 0.0 {
                            true => 0.0,
                            false => a / divisor(a, b) * b,
                        }),
                    };
                    match own < 9e15 {
                        true => Ok(own),
                        false => Err(invalid()),
                    }
                }
                ("MULTINOMIAL", [_, ..]) => {
                    let numbers = known!(self.numbers(arguments, place)?);
                    if numbers.iter().any(|own| *own < 0.0) || numbers.iter().sum::<f64>() > 1e5 {
                        return Ok(Some(invalid()));
                    }
                    self.read(numbers.iter().sum::<f64>() as u64)?;
                    let (mut all, mut out) = (0.0, 1.0f64);
                    for own in &numbers {
                        for i in 1..=own.trunc() as u32 {
                            all += 1.0;
                            out = out * all / f64::from(i);
                        }
                    }
                    Ok(if out < 1e15 { out.round() } else { out })
                }
                ("FVSCHEDULE", [own, rates]) => {
                    let own = known!(self.value(own, place)?.number());
                    let rates = known!(self.numbers(std::slice::from_ref(rates), place)?);
                    Ok(rates.iter().fold(own, |own, rate| own * (1.0 + rate)))
                }
                ("SERIESSUM", [x, first, step, factors]) => {
                    let x = known!(self.value(x, place)?.number());
                    let first = known!(self.value(first, place)?.number());
                    let step = known!(self.value(step, place)?.number());
                    let factors = known!(self.numbers(std::slice::from_ref(factors), place)?);
                    let factors = factors.iter().zip(0..);
                    Ok(factors
                        .map(|(own, i)| own * x.powf(first + step * f64::from(i)))
                        .sum())
                }
                ("MIRR", [list, paid, earned]) => {
                    let numbers = known!(self.numbers(std::slice::from_ref(list), place)?);
                    let paid = known!(self.value(paid, place)?.number());
                    let earned = known!(self.value(earned, place)?.number());
                    let worth = |rate: f64, is_own: fn(&f64) -> bool| {
                        let own = numbers.iter().zip(0..).filter(|(own, _)| is_own(own));
                        own.map(|(own, i)| own / (1.0 + rate).powi(i)).sum::<f64>()
                    };
                    let (gains, costs) = (worth(earned, |v| *v > 0.0), worth(paid, |v| *v < 0.0));
                    let periods = numbers.len() as f64 - 1.0;
                    match gains == 0.0 || costs == 0.0 {
                        true => Err(divided()),
                        false => {
                            let growth = -gains * (1.0 + earned).powf(periods) / costs;
                            Ok(growth.powf(1.0 / periods) - 1.0)
                        }
                    }
                }
                ("XNPV", [rate, amounts, days]) => {
                    let rate = known!(self.value(rate, place)?.number());
                    let pairs = known!(self.payments(amounts, days, place)?);
                    match (pairs.is_empty() || rate <= -1.0, dated(&pairs)) {
                        (false, Some(worth)) => Ok(worth(rate)),
                        _ => Err(invalid()),
                    }
                }
                ("XIRR", [amounts, days, ..]) if arguments.len() <= 3 => {
                    let pairs = known!(self.payments(amounts, days, place)?);
                    let guess = match arguments.get(2) {
                        Some(own) if !own.is_omitted() => known!(self.value(own, place)?.number()),
                        _ => 0.1,
                    };
                    let has = |is_own: fn(&f64) -> bool| pairs.iter().any(|pair| is_own(&pair.0));
                    let is_valid = has(|own| *own > 0.0) && has(|own| *own < 0.0) && guess > -1.0;
                    let worth = dated(&pairs).filter(|_| is_valid);
                    let Some(worth) = worth else {
                        return Ok(Some(invalid()));
                    };
                    self.read(pairs.len() as u64 * 20)?;
                    let guesses = [guess, 0.0, -0.5, -0.9, 0.5, 2.0, 10.0];
                    let found = guesses.into_iter().find_map(|guess| root(&worth, guess));
                    Ok(found
                        .ok_or_else(|| Unsupported("the function XIRR of these numbers".into()))?)
                }
                _ => return Ok(None),
            };
        Ok(Some(number(result)))
    }

    /// Amounts and their days. What Excel does with an amount without a day, or
    /// the reverse, is not known.
    fn payments(
        &mut self,
        amounts: &Expr,
        days: &Expr,
        place: Place,
    ) -> Result<Result<Vec<(f64, f64)>, Value>, Unsupported> {
        let pairs = self.pairs(amounts, days, place)?;
        if let Ok(pairs) = &pairs {
            for own in [amounts, days] {
                let count = self.total(std::slice::from_ref(own), place)?.count;
                if count as usize != pairs.len() {
                    return Err(Unsupported("a payment without an amount or a day".into()));
                }
            }
        }
        Ok(pairs)
    }

    /// The numbers at the same places of two lists.
    fn pairs(
        &mut self,
        first: &Expr,
        second: &Expr,
        place: Place,
    ) -> Result<Result<Vec<(f64, f64)>, Value>, Unsupported> {
        let mut lists = Vec::new();
        let mut sizes = Vec::new();
        for own in [first, second] {
            let source = match self.source(own, place, true)? {
                Ok(source) => source,
                Err(error) => return Ok(Err(error)),
            };
            sizes.push(u64::from(source.rows()) * u64::from(source.columns()));
            lists.push(self.line(&source)?);
        }
        if sizes[0] != sizes[1] {
            return Ok(Err(Value::error("#N/A")));
        }
        self.read((lists[0].len() + lists[1].len()) as u64 / 8)?;
        let mut out = Vec::new();
        for (place, own) in lists[0].iter() {
            match (own, at(&lists[1], *place)) {
                (Value::Number(a), Value::Number(b)) => out.push((*a, *b)),
                (Value::Error(_), _) => return Ok(Err(own.clone())),
                (_, error @ Value::Error(_)) => return Ok(Err(error.clone())),
                _ => {}
            }
        }
        Ok(Ok(out))
    }
}

/// Number, mean and variance of a sample.
fn spread(numbers: &[f64]) -> Result<(f64, f64, f64), Value> {
    let count = numbers.len() as f64;
    if count < 2.0 {
        return Err(divided());
    }
    let first = numbers[0];
    let mean = first + numbers.iter().map(|own| own - first).sum::<f64>() / count;
    let squares = numbers.iter().map(|own| (own - mean).powi(2));
    Ok((count, mean, squares.sum::<f64>() / (count - 1.0)))
}

/// The number below which a part of others is, if none is known for the
/// parts beyond the first and the last one.
pub(crate) fn exclusive(numbers: &[f64], part: f64) -> Result<f64, Value> {
    let count = numbers.len() as f64;
    let at = whole(part * (count + 1.0));
    match at >= 1.0 && at <= count {
        true if count == 1.0 => Ok(numbers[0]),
        true => Ok(quantile(numbers, (at - 1.0) / (count - 1.0))),
        false => Err(invalid()),
    }
}

/// What amounts on certain days are worth on the first one, by the rate.
fn dated(pairs: &[(f64, f64)]) -> Option<impl Fn(f64) -> f64> {
    let first = pairs.first()?.1.floor();
    let is_later = pairs.iter().all(|pair| pair.1.floor() >= first);
    is_later.then_some(move |rate: f64| {
        let years = pairs
            .iter()
            .map(|(own, day)| (own, (day.floor() - first) / 365.0));
        years
            .map(|(own, years)| own / (1.0 + rate).powf(years))
            .sum()
    })
}
