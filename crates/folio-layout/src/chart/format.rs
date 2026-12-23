//! Number formats of spreadsheets.

use std::fmt::Write;

use folio_core::chart::is_date_format;

/// Longest format code that is read.
const MAX_CODE: usize = 256;

/// Days from 1899-12-30, day 0 of spreadsheets, to 1970-01-01.
const EPOCH: i64 = 25_569;

/// Days between day 0 and 1904-01-01.
const EPOCH_1904: f64 = 1462.0;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Formats a number with a code such as `#,##0.00` or `d-mmm-yy`.
pub(super) fn format_number(code: &str, value: f64, date_1904: bool) -> String {
    let (section, value) = section(code, value);
    let tokens = tokens(&section);
    if tokens.iter().any(|t| matches!(t, Token::Date(..))) {
        let days = value + if date_1904 { EPOCH_1904 } else { 0.0 };
        // Office knows the years up to 9999.
        if (0.0..2_958_466.0).contains(&days) {
            return date(&tokens, days);
        }
        return general(value);
    }
    number(&tokens, value)
}

/// A number without a format: up to ten digits.
pub(super) fn general(value: f64) -> String {
    rounded(value, 10)
}

/// A number without a format, with up to this many digits.
pub(super) fn rounded(value: f64, digits: u8) -> String {
    let size = value.abs();
    if value == 0.0 || !value.is_finite() {
        return "0".to_owned();
    }
    if !(1e-9..1e15).contains(&size) {
        let text = format!("{value:.4E}");
        let (digits, exponent) = text.split_once('E').unwrap_or((&text, "0"));
        let digits = trim_zeros(digits);
        let sign = if exponent.starts_with('-') { '-' } else { '+' };
        let exponent = exponent.trim_start_matches('-');
        return format!("{digits}E{sign}{exponent:0>2}");
    }
    let decimals = (f64::from(digits) - 1.0 - size.log10().floor()).clamp(0.0, 23.0) as usize;
    let text = format!("{value:.decimals$}");
    match text.contains('.') {
        true => trim_zeros(&text).to_owned(),
        false => text,
    }
}

fn trim_zeros(text: &str) -> &str {
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.'),
        false => text,
    }
}

/// Whether a format shows names of months or days in another language than
/// English.
pub(super) fn needs_translation(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    let Some((_, locale)) = lower.split_once("[$-") else {
        return false;
    };
    let locale = locale.split([']', ',']).next().unwrap_or_default();
    let is_english = locale.ends_with("09") || locale.starts_with("en") || locale == "f800";
    !is_english && is_date_format(code) && (lower.contains("mmm") || lower.contains("ddd"))
}

/// The part of a code that applies to a value, and the value to format.
fn section(code: &str, value: f64) -> (String, f64) {
    let mut sections = vec![String::new()];
    let mut chars = code.chars().take(MAX_CODE);
    let mut end = None;
    while let Some(c) = chars.next() {
        let last = sections.len() - 1;
        if c == ';' && end.is_none() {
            sections.push(String::new());
            continue;
        }
        sections[last].push(c);
        match (end, c) {
            (Some(close), c) if c == close => end = None,
            (Some(_), _) => {}
            (None, '"') => end = Some('"'),
            (None, '[') => end = Some(']'),
            (None, '\\') => sections[last].extend(chars.next()),
            _ => {}
        }
    }
    let conditions: Vec<_> = sections.iter().map(|s| condition(s)).collect();
    let conditions = &conditions[..];
    let index = if conditions.iter().any(Option::is_some) {
        let holds = |c: &Option<(String, f64)>| match c {
            None => true,
            Some((operator, limit)) => match operator.as_str() {
                "<" => value < *limit,
                "<=" => value <= *limit,
                ">" => value > *limit,
                ">=" => value >= *limit,
                "<>" => value != *limit,
                _ => value == *limit,
            },
        };
        match conditions.iter().position(holds) {
            Some(index) => index,
            None => return ("General".to_owned(), value),
        }
    } else {
        match sections.len() {
            1 => 0,
            2 => usize::from(value < 0.0),
            _ if value == 0.0 => 2,
            _ => usize::from(value < 0.0),
        }
    };
    // A section for negative numbers writes the sign itself.
    let value = if index == 1 && conditions[0].is_none() {
        value.abs()
    } else {
        value
    };
    (sections.swap_remove(index), value)
}

/// The operator and number of a condition such as `[>=100]`.
fn condition(section: &str) -> Option<(String, f64)> {
    section.split('[').skip(1).find_map(|part| {
        let text = part.split(']').next()?;
        let digits = text.trim_start_matches(['<', '>', '=']);
        let operator = &text[..text.len() - digits.len()];
        let limit = digits.trim().parse().ok()?;
        (!operator.is_empty()).then(|| (operator.to_owned(), limit))
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Literal(String),
    /// Place of a digit: `0`, `#` or `?`.
    Digit(char),
    Point,
    Comma,
    Percent,
    /// Exponent, and whether positive ones have a sign.
    Exponent(bool),
    /// Lowercase letter and how often it occurs; elapsed time in brackets.
    Date(char, usize, bool),
    /// `AM/PM` or `A/P`.
    Noon(bool),
    General,
}

fn tokens(section: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut chars = section.chars().peekable();
    let dates = is_date_format(section);
    while let Some(c) = chars.next() {
        let lower = c.to_ascii_lowercase();
        let token = match c {
            '"' => Token::Literal(chars.by_ref().take_while(|c| *c != '"').collect()),
            '\\' => Token::Literal(chars.next().into_iter().collect()),
            '_' => {
                chars.next();
                Token::Literal(" ".to_owned())
            }
            '*' => {
                chars.next();
                continue;
            }
            '[' => {
                let text: String = chars.by_ref().take_while(|c| *c != ']').collect();
                let first = text.chars().next().unwrap_or_default().to_ascii_lowercase();
                if let Some(currency) = text.strip_prefix('$') {
                    let symbol = currency.split('-').next().unwrap_or_default();
                    Token::Literal(symbol.to_owned())
                } else if matches!(first, 'h' | 'm' | 's')
                    && text.chars().all(|c| c.eq_ignore_ascii_case(&first))
                {
                    Token::Date(first, text.len(), true)
                } else {
                    // A colour or a condition.
                    continue;
                }
            }
            'G' | 'g' if section_rest(&mut chars, "eneral") => Token::General,
            'A' | 'a' if dates && section_rest(&mut chars, "m/pm") => Token::Noon(true),
            'A' | 'a' if dates && section_rest(&mut chars, "/p") => Token::Noon(false),
            _ if dates && matches!(lower, 'y' | 'm' | 'd' | 'h' | 's') => {
                let mut count = 1;
                while chars.next_if(|c| c.eq_ignore_ascii_case(&lower)).is_some() {
                    count += 1;
                }
                Token::Date(lower, count, false)
            }
            '0' | '#' | '?' => Token::Digit(c),
            '.' => Token::Point,
            ',' if !dates => Token::Comma,
            '%' => Token::Percent,
            'E' | 'e' if matches!(chars.peek(), Some('+' | '-')) => {
                Token::Exponent(chars.next() == Some('+'))
            }
            '@' => Token::General,
            c => Token::Literal(c.to_string()),
        };
        out.push(token);
    }
    out
}

/// Consumes `rest` if the text goes on with it.
fn section_rest(chars: &mut std::iter::Peekable<std::str::Chars>, rest: &str) -> bool {
    let mut ahead = chars.clone();
    let matches = rest.chars().all(|expected| {
        ahead
            .next()
            .is_some_and(|c| c.eq_ignore_ascii_case(&expected))
    });
    if matches {
        *chars = ahead;
    }
    matches
}

fn number(tokens: &[Token], value: f64) -> String {
    let is_digit = |t: &Token| matches!(t, Token::Digit(_));
    if !tokens.iter().any(is_digit) {
        let mut out = String::new();
        for token in tokens {
            match token {
                Token::Literal(text) => out += text,
                Token::General => out += &general(value),
                Token::Percent => out.push('%'),
                _ => {}
            }
        }
        // An empty code means no format, while an empty literal hides the
        // value.
        return if tokens.is_empty() {
            general(value)
        } else {
            out
        };
    }

    let point = tokens.iter().position(|t| *t == Token::Point);
    let exponent = tokens.iter().position(|t| matches!(t, Token::Exponent(_)));
    let end = exponent.unwrap_or(tokens.len());
    let whole = &tokens[..point.unwrap_or(end).min(end)];
    let decimals = match point {
        Some(point) if point < end => &tokens[point..end],
        _ => &[],
    };
    let places = |tokens: &[Token], kinds: &str| {
        let matches = |t: &&Token| matches!(t, Token::Digit(c) if kinds.contains(*c));
        tokens.iter().filter(matches).count()
    };
    let last_digit = tokens[..end].iter().rposition(is_digit).unwrap_or(0);
    let is_comma = |t: &&Token| **t == Token::Comma;
    let thousands = tokens[last_digit..end].iter().filter(is_comma).count();
    let first_digit = tokens.iter().position(is_digit).unwrap_or(0);
    let last_whole = whole.iter().rposition(is_digit).unwrap_or(0);
    let groups =
        first_digit < last_whole && tokens[first_digit..last_whole].contains(&Token::Comma);
    let percents = tokens.iter().filter(|t| **t == Token::Percent).count();

    let mut scaled = value.abs() * 100f64.powi(percents.min(4) as i32);
    scaled /= 1000f64.powi(thousands.min(8) as i32);
    let (most, least) = (
        places(decimals, "0#?").min(15),
        places(decimals, "0").min(15),
    );
    let mut power = 0;
    if exponent.is_some() && scaled > 0.0 {
        power = scaled.log10().floor() as i32;
        scaled /= 10f64.powi(power);
    }
    if !scaled.is_finite() || scaled >= 1e18 {
        return general(value);
    }
    // Decimal fractions in the middle are rounded up although their binary
    // values can be slightly below it.
    let mut text = format!("{:.most$}", scaled * (1.0 + 1e-15));
    if power != 0 && text.starts_with("10") {
        power += 1;
        text = format!("{:.most$}", scaled / 10.0);
    }
    let (integer, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut fraction = fraction.to_owned();
    while fraction.len() > least && fraction.ends_with('0') {
        fraction.pop();
    }
    let is_zero = integer.chars().chain(fraction.chars()).all(|c| c == '0');
    let least_whole = places(whole, "0").min(30);
    let integer = match integer {
        "0" if least_whole == 0 && (point.is_some() || is_zero) => "",
        integer => integer,
    };
    let mut integer = format!("{integer:0>least_whole$}");
    if groups {
        integer = grouped(&integer);
    }

    let mut out = String::new();
    if value < 0.0 && !is_zero {
        out.push('-');
    }
    // Literals between places divide the digits, counted from the right.
    let between = tokens.get(first_digit..last_whole).unwrap_or_default();
    if between.iter().any(|t| matches!(t, Token::Literal(_))) {
        integer = divided(&integer, &tokens[first_digit..=last_whole]);
    }
    let mut written = false;
    let mut in_exponent = false;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Literal(_) if (first_digit..last_whole).contains(&index) => {}
            Token::Literal(text) => out += text,
            Token::Digit(_) if !written => {
                written = true;
                out += &integer;
            }
            Token::Point if !in_exponent => {
                if !written {
                    written = true;
                    out += &integer;
                }
                out.push('.');
                out += &fraction;
            }
            Token::Percent => out.push('%'),
            Token::Exponent(sign) => {
                in_exponent = true;
                let digits = places(&tokens[end..], "0#?").min(4);
                let sign = match power {
                    ..0 => "-",
                    _ if *sign => "+",
                    _ => "",
                };
                let _ = write!(out, "E{sign}{:0>digits$}", power.abs());
            }
            _ => {}
        }
    }
    out
}

/// Puts literals between the digits of a whole number, such as `0'000`
/// (`SvNumberformat::ImpNumberFill`).
fn divided(digits: &str, places: &[Token]) -> String {
    let mut rest: Vec<char> = digits.chars().collect();
    let mut out: Vec<char> = Vec::new();
    for (index, place) in places.iter().enumerate().rev() {
        match place {
            Token::Literal(text) => out.extend(text.chars().rev()),
            Token::Digit(_) if index == 0 => out.extend(rest.drain(..).rev()),
            Token::Digit(_) => {
                // A comma belongs to the digit on its right.
                out.extend(rest.pop());
                if rest.last() == Some(&',') {
                    out.extend(rest.pop());
                }
            }
            _ => {}
        }
    }
    out.iter().rev().collect()
}

/// Puts a comma between groups of three digits.
fn grouped(digits: &str) -> String {
    let mut out = String::new();
    for (index, c) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Year, month and day of a number of days since 1899-12-30.
pub(super) fn civil(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant's algorithm for the Gregorian calendar.
    let z = days.saturating_sub(EPOCH).saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let day = z.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let shifted = (5 * day + 2) / 153;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + i64::from(month <= 2);
    let day = day - (153 * shifted + 2) / 5 + 1;
    (year, month as u32, day as u32)
}

/// The inverse of [`civil`] for the first day of a month.
pub(super) fn first_of_month(year: i64, month: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let in_era = year.rem_euclid(400);
    let shifted = (i64::from(month) + 9) % 12;
    let day = (153 * shifted + 2) / 5;
    era * 146_097 + in_era * 365 + in_era / 4 - in_era / 100 + day - 719_468 + EPOCH
}

fn date(tokens: &[Token], days: f64) -> String {
    let seconds = (days * 86_400.0).round() as i64;
    let (day_number, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = civil(day_number);
    let weekday = WEEKDAYS[(day_number + 6).rem_euclid(7) as usize];
    let month_name = MONTHS.get(month as usize - 1).copied().unwrap_or_default();
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    let noon = tokens.iter().any(|t| matches!(t, Token::Noon(_)));
    let shown_hour = match noon {
        true => (hour + 11) % 12 + 1,
        false => hour,
    };
    let mut out = String::new();
    let mut previous = ' ';
    for (index, token) in tokens.iter().enumerate() {
        let two = |value: i64, count: usize| match count {
            1 => value.to_string(),
            _ => format!("{value:02}"),
        };
        let next = tokens[index + 1..].iter().find_map(|t| match t {
            Token::Date(c, ..) => Some(*c),
            _ => None,
        });
        match token {
            Token::Date('y', 1 | 2, _) => out += &two(year % 100, 2),
            Token::Date('y', ..) => out += &year.to_string(),
            Token::Date('h', _, true) => out += &(seconds / 3600).to_string(),
            Token::Date('m', _, true) => out += &(seconds / 60).to_string(),
            Token::Date('s', _, true) => out += &seconds.to_string(),
            Token::Date('m', count @ (1 | 2), _) if previous == 'h' || next == Some('s') => {
                out += &two(minute, *count);
            }
            Token::Date('m', count, _) => match count {
                1 | 2 => out += &two(i64::from(month), *count),
                3 => out += &month_name[..3],
                5 => out += &month_name[..1],
                _ => out += month_name,
            },
            Token::Date('d', count, _) => match count {
                1 | 2 => out += &two(i64::from(day), *count),
                3 => out += &weekday[..3],
                _ => out += weekday,
            },
            Token::Date('h', count, _) => out += &two(shown_hour, *count),
            Token::Date('s', count, _) => out += &two(second, *count),
            Token::Noon(long) => {
                out += match (hour < 12, long) {
                    (true, true) => "AM",
                    (false, true) => "PM",
                    (true, false) => "A",
                    (false, false) => "P",
                }
            }
            Token::Literal(text) => out += text,
            // Fractions of seconds are left out with their point.
            Token::Point if !matches!(tokens.get(index + 1), Some(Token::Digit(_))) => out += ".",
            _ => {}
        }
        if let Token::Date(c, ..) = token {
            previous = *c;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_the_code() {
        let cases = [
            ("General", 0.1 + 0.2, "0.3"),
            ("General", 1_234_567.0, "1234567"),
            ("General", 1e20, "1E+20"),
            ("", 4.5, "4.5"),
            ("0", 2.5, "3"),
            ("0.00", -1.005, "-1.01"),
            ("#,##0", 1_234_567.4, "1,234,567"),
            ("#,##0.0#", 1234.5, "1,234.5"),
            ("0%", 0.256, "26%"),
            ("0.00%", 0.2564, "25.64%"),
            ("\"$\"#,##0", 1500.0, "$1,500"),
            ("[$€-407] #,##0.00", 9.5, "€ 9.50"),
            ("0.0,\"k\"", 12_345.0, "12.3k"),
            ("0.00E+00", 12_345.0, "1.23E+04"),
            ("#,##0;(#,##0)", -1200.0, "(1,200)"),
            ("0;-0;\"none\"", 0.0, "none"),
            ("[<>0]General;\"kt\"", 0.0, "kt"),
            ("[<>0]General;\"kt\"", 7.0, "7"),
            ("[Red]0", 3.0, "3"),
            ("#.##", 0.0, "."),
            ("0\\ \"kg\"", 5.0, "5 kg"),
            ("#\\'##0", 1_400_000.0, "1400'000"),
            ("#\\'##0", 0.0, "'0"),
            ("000-00-0000", 123_456_789.0, "123-45-6789"),
        ];
        for (code, value, expected) in cases {
            assert_eq!(format_number(code, value, false), expected, "{code}");
        }
    }

    #[test]
    fn dates_follow_the_code() {
        let cases = [
            ("m/d/yyyy", 37_261.0, "1/5/2002"),
            ("dd.mm.yy", 45_292.0, "01.01.24"),
            ("mmm-yy", 45_351.0, "Feb-24"),
            ("dddd, d mmmm yyyy", 45_351.0, "Thursday, 29 February 2024"),
            ("h:mm AM/PM", 0.5, "12:00 PM"),
            ("hh:mm:ss", 0.25, "06:00:00"),
            ("[h]:mm", 1.5, "36:00"),
        ];
        for (code, value, expected) in cases {
            assert_eq!(format_number(code, value, false), expected, "{code}");
        }
        assert_eq!(format_number("yyyy", 0.0, true), "1904");
        assert_eq!(civil(first_of_month(2024, 2)), (2024, 2, 1));
    }

    #[test]
    fn hostile_codes_and_values_do_not_fail() {
        let codes = [
            "\"",
            "\\",
            "[",
            "_",
            "*",
            ";;;;",
            "0.0.0",
            "E+",
            "[>",
            "[$",
            "yyyyyyyy",
            "#,,,,,,,,,",
            "%%%%%%%%%0",
            "0E+",
            "é0ü",
            "[h",
            "am/pm",
            "??/??",
            "#,'#\"é\"0,-0.0",
            ".0-0E+0'0",
        ];
        for code in codes {
            for value in [0.0, -1.0, 1e308, 5e-324, f64::NAN, f64::INFINITY] {
                format_number(code, value, true);
            }
        }
    }
}
