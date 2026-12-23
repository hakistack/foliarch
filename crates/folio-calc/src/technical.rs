//! Functions of single values about number systems, bits, angles and text.

use crate::functions::whole;
use crate::text::{read_number, text};
use crate::value_format::format_number;
use crate::{Unsupported, Value, number};

/// The characters 128 to 159 of Windows-1252, where they are not the same as in
/// Unicode.
const WINDOWS: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

const ROMANS: [(char, u32); 7] = [
    ('M', 1000),
    ('D', 500),
    ('C', 100),
    ('L', 50),
    ('X', 10),
    ('V', 5),
    ('I', 1),
];

fn invalid() -> Value {
    Value::error("#NUM!")
}

/// `None` for an unknown name or number of arguments.
pub(crate) fn technical(name: &str, values: &[Value]) -> Option<Result<Value, Value>> {
    let digits = |i: usize| values[i].number();
    let string = |i: usize| values[i].text();
    // An argument that can be left out.
    let optional = |i: usize, usual: f64| match values.get(i) {
        None => Ok(usual),
        Some(own) => own.number(),
    };
    let result = |value: Result<f64, Value>| value.map(|value| number(Ok(value)));
    let inverse = |value: f64| match value == 0.0 {
        true => Err(Value::error("#DIV/0!")),
        false => Ok(number(Ok(1.0 / value))),
    };
    if let Some(result) = system(name, values) {
        return Some(result);
    }
    Some(match (name, values.len()) {
        ("SEC", 1) => digits(0).and_then(|own| inverse(own.cos())),
        ("CSC", 1) => digits(0).and_then(|own| inverse(own.sin())),
        ("COT", 1) => digits(0).and_then(|own| inverse(own.tan())),
        ("SECH", 1) => digits(0).and_then(|own| inverse(own.cosh())),
        ("CSCH", 1) => digits(0).and_then(|own| inverse(own.sinh())),
        ("COTH", 1) => digits(0).and_then(|own| inverse(own.tanh())),
        ("ACOT", 1) => result(digits(0).map(|own| std::f64::consts::FRAC_PI_2 - own.atan())),
        ("ACOTH", 1) => result(digits(0).map(|own| match own.abs() > 1.0 {
            true => (1.0 / own).atanh(),
            false => f64::NAN,
        })),
        ("SQRTPI", 1) => result(digits(0).map(|own| (own * std::f64::consts::PI).sqrt())),
        ("DELTA", 1..=2) => digits(0).and_then(|own| {
            let is_same = own == optional(1, 0.0)?;
            Ok(Value::Number(f64::from(u8::from(is_same))))
        }),
        ("GESTEP", 1..=2) => digits(0).and_then(|own| {
            let is_more = own >= optional(1, 0.0)?;
            Ok(Value::Number(f64::from(u8::from(is_more))))
        }),
        ("FACTDOUBLE", 1) => digits(0).and_then(|own| match own.trunc() {
            own @ 0.0..=300.0 => {
                let own = own as i32;
                let parts = (1..=own).rev().step_by(2).map(f64::from);
                Ok(number(Ok(parts.product())))
            }
            _ => Err(invalid()),
        }),
        ("BITAND" | "BITOR" | "BITXOR", 2) => bits(&values[0]).and_then(|a| {
            let b = bits(&values[1])?;
            Ok(Value::Number(match name {
                "BITAND" => a & b,
                "BITOR" => a | b,
                _ => a ^ b,
            } as f64))
        }),
        ("BITLSHIFT" | "BITRSHIFT", 2) => bits(&values[0]).and_then(|own| {
            let count = digits(1)?.trunc();
            let count = if name == "BITLSHIFT" { count } else { -count };
            if count.abs() > 53.0 {
                return Err(invalid());
            }
            let own = (own as f64 * 2f64.powi(count as i32)).floor();
            match own < MAX_BITS {
                true => Ok(Value::Number(own)),
                false => Err(invalid()),
            }
        }),
        ("ROMAN", 1..=2) => digits(0).and_then(|own| {
            let form = match values.get(1) {
                Some(Value::Bool(is_classic)) => {
                    if *is_classic {
                        0.0
                    } else {
                        4.0
                    }
                }
                _ => optional(1, 0.0)?.trunc(),
            };
            match (0.0..4000.0).contains(&own) && (0.0..=4.0).contains(&form) {
                true => Ok(Value::Text(roman(own as u32, form as usize).into())),
                false => Err(Value::error("#VALUE!")),
            }
        }),
        ("ARABIC", 1) => string(0).and_then(|own| arabic(own.trim())),
        ("UNICODE", 1) => string(0).and_then(|own| match own.chars().next() {
            Some(c) => Ok(Value::Number(u32::from(c).into())),
            None => Err(Value::error("#VALUE!")),
        }),
        ("CODE", 1) => string(0).and_then(|own| {
            let c = own.chars().next().ok_or_else(|| Value::error("#VALUE!"))?;
            let special = WINDOWS.iter().position(|own| *own == c);
            Ok(Value::Number(match (special, u32::from(c)) {
                (Some(at), _) => at as f64 + 128.0,
                (None, code @ 0..256) => code.into(),
                // Characters of other code pages become question marks.
                _ => 63.0,
            }))
        }),
        ("CHAR", 1) => digits(0).and_then(|code| {
            let c = match code.trunc() {
                own @ 1.0..256.0 => match own as u8 {
                    own @ 128..160 => WINDOWS[usize::from(own) - 128],
                    own => char::from(own),
                },
                _ => return Err(Value::error("#VALUE!")),
            };
            Ok(Value::Text(c.to_string().into()))
        }),
        ("DOLLAR" | "FIXED", 1..=3) if name == "FIXED" || values.len() < 3 => {
            digits(0).and_then(|own| {
                let places = optional(1, 2.0)?.trunc();
                if places.abs() > 127.0 {
                    return Err(Value::error("#VALUE!"));
                }
                let unit = 10f64.powi(places.min(15.0) as i32);
                let own = (whole(own.abs() * unit * 2.0) / 2.0).round() / unit * own.signum();
                let zeros = "0".repeat(places.max(0.0) as usize);
                let point = if zeros.is_empty() { "" } else { "." };
                let is_plain = values.get(2).map_or(Ok(false), Value::truth)?;
                let whole = if is_plain { "0" } else { "#,##0" };
                let code = match name {
                    "FIXED" => format!("{whole}{point}{zeros}"),
                    _ => format!("$#,##0{point}{zeros};($#,##0{point}{zeros})"),
                };
                text(format_number(&code, own, false))
            })
        }
        ("NUMBERVALUE", 1..=3) => string(0).and_then(|own| {
            let mark = |i: usize, usual: char| match values.get(i) {
                None => Ok(usual),
                Some(own) => own.text()?.chars().next().ok_or(Value::error("#VALUE!")),
            };
            let (point, group) = (mark(1, '.')?, mark(2, ',')?);
            let own: String = own.chars().filter(|c| !c.is_whitespace()).collect();
            let (before, after) = own.split_once(point).unwrap_or((&own, ""));
            let end = after.trim_end_matches('%');
            let is_valid = point != group && !after.contains([point, group]);
            let count = after.len() - end.len();
            let whole = before.replace(group, "");
            let (whole, percents) = match after.is_empty() {
                true => (
                    whole.trim_end_matches('%'),
                    whole.len() - whole.trim_end_matches('%').len(),
                ),
                false => (&*whole, count),
            };
            if own.is_empty() {
                return Ok(Value::Number(0.0));
            }
            let plain = format!("{whole}.{end}0");
            match read_number(&plain) {
                Ok(own) if is_valid => Ok(Value::Number(own / 100f64.powi(percents as i32))),
                _ => Err(Value::error("#VALUE!")),
            }
        }),
        ("ENCODEURL", 1) => string(0).and_then(|own| {
            let mut out = String::new();
            for byte in own.bytes() {
                match byte {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                        out.push(char::from(byte));
                    }
                    _ => out += &format!("%{byte:02X}"),
                }
            }
            text(out)
        }),
        ("TYPE", 1) => Ok(Value::Number(match &values[0] {
            Value::Blank | Value::Number(_) => 1.0,
            Value::Text(_) => 2.0,
            Value::Bool(_) => 4.0,
            Value::Error(_) => 16.0,
        })),
        _ => return None,
    })
}

/// Where any of some marks stand in a text.
pub(crate) fn marks(
    text: &str,
    marks: &[String],
    ignores_case: bool,
) -> Result<Vec<(usize, usize)>, Unsupported> {
    let is_plain = |own: &str| own.is_ascii();
    // Only these keep their length for sure.
    if ignores_case && !(is_plain(text) && marks.iter().all(|own| is_plain(own))) {
        return Err(Unsupported("text that ignores upper and lower case".into()));
    }
    let fold = |own: &str| match ignores_case {
        true => own.to_ascii_lowercase(),
        false => own.to_owned(),
    };
    let text = fold(text);
    let marks: Vec<String> = marks.iter().map(|own| fold(own)).collect();
    let mut found: Vec<(usize, usize)> = Vec::new();
    for own in marks.iter().filter(|own| !own.is_empty()) {
        found.extend(
            text.match_indices(&**own)
                .map(|(at, own)| (at, at + own.len())),
        );
    }
    // The longest one counts where several start.
    found.sort_unstable_by_key(|(from, to)| (*from, std::cmp::Reverse(*to)));
    let mut end = 0;
    found.retain(|(from, to)| {
        let is_next = *from >= end;
        end = if is_next { *to } else { end };
        is_next
    });
    Ok(found)
}

/// The text before or after one of the marks in it, or `None` without such a
/// mark. `which` counts from the end if it is negative.
pub(crate) fn cut(
    text: &str,
    mut places: Vec<(usize, usize)>,
    which: f64,
    has_end: bool,
    is_before: bool,
) -> Result<Option<Value>, Value> {
    if which == 0.0 {
        return Err(Value::error("#VALUE!"));
    }
    if has_end {
        match which > 0.0 {
            true => places.push((text.len(), text.len())),
            false => places.insert(0, (0, 0)),
        }
    }
    let index = match which > 0.0 {
        true => Some(which as usize - 1),
        false => places.len().checked_sub(-which as usize),
    };
    let found = index.and_then(|index| places.get(index));
    Ok(found.map(|(from, to)| match is_before {
        true => Value::Text(text[..*from].into()),
        false => Value::Text(text[*to..].into()),
    }))
}

/// Bits that the functions for them know.
const MAX_BITS: f64 = 281_474_976_710_656.0;

fn bits(value: &Value) -> Result<u64, Value> {
    let own = value.number()?;
    match (0.0..MAX_BITS).contains(&own) && own.fract() == 0.0 {
        true => Ok(own as u64),
        false => Err(invalid()),
    }
}

/// Functions between number systems.
fn system(name: &str, values: &[Value]) -> Option<Result<Value, Value>> {
    if let ("BASE", 2..=3) = (name, values.len()) {
        let own = || {
            let (own, radix) = (values[0].number()?.trunc(), values[1].number()?.trunc());
            let least = values.get(2).map_or(Ok(0.0), Value::number)?;
            let is_valid = (0.0..9e15).contains(&own)
                && (2.0..=36.0).contains(&radix)
                && (0.0..256.0).contains(&least);
            match is_valid {
                true => Ok(Value::Text(
                    written(own as u64, radix as u64, least as usize).into(),
                )),
                false => Err(invalid()),
            }
        };
        return Some(own());
    }
    if let ("DECIMAL", 2) = (name, values.len()) {
        let own = || {
            let (own, radix) = (values[0].text()?, values[1].number()?.trunc());
            if !(2.0..=36.0).contains(&radix) || own.len() > 255 {
                return Err(invalid());
            }
            let own = own.trim().to_ascii_lowercase();
            let own = match radix {
                16.0 => own
                    .trim_start_matches("0x")
                    .trim_start_matches('x')
                    .trim_end_matches('h'),
                2.0 => own.trim_end_matches('b'),
                _ => &own,
            };
            let mut digits = own.chars().map(|c| c.to_digit(radix as u32));
            let sum = digits.try_fold(0.0, |sum, digit| Some(sum * radix + f64::from(digit?)));
            sum.map(|sum| number(Ok(sum))).ok_or_else(invalid)
        };
        return Some(own());
    }
    let (from, to) = name.split_once('2')?;
    let radix = |name: &str| {
        Some(match name {
            "BIN" => 2u64,
            "OCT" => 8,
            "DEC" => 10,
            "HEX" => 16,
            _ => return None,
        })
    };
    let (from, to) = (radix(from)?, radix(to)?);
    let most = if to == 10 { 1 } else { 2 };
    if from == to || values.is_empty() || values.len() > most {
        return None;
    }
    // Numbers have ten digits; the first bit is the sign.
    let size = |radix: u64| {
        if radix == 2 {
            1i64 << 10
        } else {
            (radix as i64).pow(10)
        }
    };
    let convert = || {
        let own = match from {
            10 => {
                let own = values[0].number()?.trunc();
                if own.abs() > 1e12 {
                    return Err(invalid());
                }
                own as i64
            }
            _ => {
                let text = values[0].text()?;
                if text.len() > 10 {
                    return Err(invalid());
                }
                let mut digits = text.chars().map(|c| c.to_digit(from as u32));
                let own =
                    digits.try_fold(0, |sum, digit| Some(sum * from as i64 + i64::from(digit?)));
                let own = own.ok_or_else(invalid)?;
                if own >= size(from) / 2 {
                    own - size(from)
                } else {
                    own
                }
            }
        };
        if to == 10 {
            return Ok(Value::Number(own as f64));
        }
        let half = size(to) / 2;
        if !(-half..half).contains(&own) {
            return Err(invalid());
        }
        if own < 0 {
            return Ok(Value::Text(written((own + size(to)) as u64, to, 10).into()));
        }
        let least = match values.get(1) {
            None => 0.0,
            Some(own) => own.number()?.trunc(),
        };
        let out = written(own as u64, to, 0);
        match values.get(1) {
            Some(_) if least < out.len() as f64 || least > 10.0 => Err(invalid()),
            _ => Ok(Value::Text(format!("{out:0>0$}", least as usize).into())),
        }
    };
    Some(convert())
}

/// A number in another system, with at least this many digits.
fn written(mut own: u64, radix: u64, least: usize) -> String {
    let mut out = Vec::new();
    while own > 0 || out.is_empty() {
        let digit = char::from_digit((own % radix) as u32, radix as u32).unwrap_or('0');
        out.push(digit.to_ascii_uppercase());
        own /= radix;
    }
    while out.len() < least {
        out.push('0');
    }
    out.iter().rev().collect()
}

/// Roman numerals, whose forms from 0 to 4 are shorter and shorter
/// (`ScInterpreter::ScRoman`).
fn roman(mut own: u32, form: usize) -> String {
    let mut out = String::new();
    let last = ROMANS.len() - 1;
    for half in 0..=last / 2 {
        let mut index = 2 * half;
        let digit = own / ROMANS[index].1;
        if digit % 5 == 4 {
            let larger = if digit == 4 { index - 1 } else { index - 2 };
            for _ in 0..form {
                if index < last && ROMANS[larger].1 - ROMANS[index + 1].1 <= own {
                    index += 1;
                } else {
                    break;
                }
            }
            out.push(ROMANS[index].0);
            out.push(ROMANS[larger].0);
            own = own + ROMANS[index].1 - ROMANS[larger].1;
        } else {
            if digit > 4 {
                out.push(ROMANS[index - 1].0);
            }
            out.extend((0..digit % 5).map(|_| ROMANS[index].0));
            own %= ROMANS[index].1;
        }
    }
    out
}

fn arabic(own: &str) -> Result<Value, Value> {
    let (sign, own) = match own.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, own),
    };
    let mut sum = 0.0;
    let mut before = 0.0;
    for c in own.to_ascii_uppercase().chars().rev().take(255) {
        let found = ROMANS.iter().find(|(own, _)| *own == c);
        let value = f64::from(found.ok_or_else(|| Value::error("#VALUE!"))?.1);
        match value < before {
            true => sum -= value,
            false => {
                sum += value;
                before = value;
            }
        }
    }
    Ok(Value::Number(sign * sum))
}
