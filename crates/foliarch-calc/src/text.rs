//! What text means as a number or as a pattern.

use foliarch_core::calendar::{EPOCH_1904, Moment};

use crate::Value;
use crate::value_format::MONTHS;

/// Characters that a cell can have.
const MAX_TEXT: usize = 32_767;

/// Text as a value, unless it is longer than a cell can hold.
pub(crate) fn text(text: String) -> Result<Value, Value> {
    // Each has one byte at least.
    match text.len() > MAX_TEXT && text.encode_utf16().count() > MAX_TEXT {
        true => Err(Value::error("#VALUE!")),
        false => Ok(Value::Text(text.into())),
    }
}

/// Code of the error for text that Excel could read as a number and this crate
/// cannot. It never leaves the crate.
pub(crate) const UNSURE: &str = "?";

/// Reads a number, an amount, a percentage, a date or a time as Excel in the
/// United States does. Dates count from 1899-12-30, also in workbooks that
/// count from 1904.
pub(crate) fn read_number(text: &str) -> Result<f64, Value> {
    amount(text.trim()).map_or_else(|| read_moment(text), Ok)
}

/// The same for workbooks that count from 1904.
pub(crate) fn read_number_1904(text: &str) -> Result<f64, Value> {
    amount(text.trim()).map_or_else(
        || {
            read_moment(text).map(|own| match own >= 1.0 {
                true => own - EPOCH_1904 as f64,
                // A time has no day.
                false => own,
            })
        },
        Ok,
    )
}

/// Reads a date or a time.
pub(crate) fn read_moment(text: &str) -> Result<f64, Value> {
    let text = text.trim();
    moment(text).ok_or_else(|| {
        let mut words = text.split(|c: char| !c.is_alphabetic());
        let is_known = |word: &str| {
            let word = word.to_ascii_lowercase();
            matches!(&*word, "" | "a" | "p" | "am" | "pm") || month(&word).is_some()
        };
        let is_date = text.contains(|c: char| c.is_ascii_digit())
            && text.contains(|c: char| !c.is_ascii_digit())
            && words.all(is_known)
            && !text.contains(|c: char| !c.is_alphanumeric() && !" /-:.,".contains(c));
        Value::error(if is_date { UNSURE } else { "#VALUE!" })
    })
}

/// The number of a month with an English name of three letters or more.
fn month(name: &str) -> Option<u32> {
    let name = name.to_ascii_lowercase();
    let mut names = MONTHS.iter().zip(1..);
    let is_own = |own: &str| name.len() == 3 && own[..3] == *name || own == name;
    let found = names.find(|(own, _)| is_own(&own.to_ascii_lowercase()));
    found.map(|(_, number)| number)
}

/// Reads a date such as `1-May-2026` or `May 1, 2026`.
fn named_date(text: &str) -> Option<(i64, u32, u32)> {
    let parts = text.split([' ', '-', '/', ',']);
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    let (month, day, year) = match parts[..] {
        [a, b, c] => match month(a) {
            Some(month) => (month, b, c),
            None => (month(b)?, a, c),
        },
        _ => return None,
    };
    Some((full_year(year)?, month, digits(day, 2)?))
}

/// Reads a date without a year, such as `Jan 5` or `1/5`.
pub(crate) fn date_of_year(text: &str, year: i64) -> Option<f64> {
    let is_slashed = text.contains('/');
    let parts = text.trim().split([' ', '-', '/']);
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    let [a, b] = parts[..] else { return None };
    let (month, day) = match (month(a), month(b)) {
        (Some(month), None) => (month, b),
        (None, Some(month)) => (month, a),
        (None, None) if is_slashed => (digits(a, 2)?, b),
        _ => return None,
    };
    let date = (year, month, digits(day, 2)?);
    Some(serial(&Moment::new(date, (0, 0, 0))?))
}

fn digits(text: &str, most: usize) -> Option<u32> {
    let is_number = (1..=most).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| text.parse().ok())?
}

/// A year with four digits or with two.
fn full_year(text: &str) -> Option<i64> {
    let year = digits(text, 4)?;
    Some(i64::from(match text.len() {
        4 => year,
        2 if year < 30 => 2000 + year,
        2 => 1900 + year,
        _ => return None,
    }))
}

fn amount(text: &str) -> Option<f64> {
    if let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        let inner = amount(inner)?;
        return (inner >= 0.0).then_some(-inner);
    }
    let (text, unit) = match text.strip_suffix('%') {
        Some(rest) => (rest.trim_end(), 100.0),
        None => (text, 1.0),
    };
    let (sign, rest) = match text.strip_prefix(['-', '+']) {
        Some(rest) => (if text.starts_with('-') { -1.0 } else { 1.0 }, rest),
        None => (1.0, text),
    };
    let rest = rest.strip_prefix('$').unwrap_or(rest);
    let whole = &rest[..rest.find(['.', 'e', 'E']).unwrap_or(rest.len())];
    let mut groups = whole.split(',');
    let is_first = groups.next().is_some_and(|own| !own.is_empty()) || !whole.contains(',');
    let is_grouped = is_first && groups.all(|group| group.len() == 3);
    // This excludes names such as "inf" and signs after the first one.
    let is_plain = rest.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && rest
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.eE,".contains(&b));
    let value: f64 = match is_plain && is_grouped {
        true => rest.replace(',', "").parse().ok()?,
        false => return None,
    };
    value.is_finite().then_some(sign * value / unit)
}

fn moment(text: &str) -> Option<f64> {
    if let Some(date) = named_date(text) {
        return Some(serial(&Moment::new(date, (0, 0, 0))?));
    }
    let (date, time) = match text.split_once(' ') {
        Some((date, time)) if !date.contains(':') => (Some(date), Some(time.trim())),
        _ if text.contains(':') => (None, Some(text)),
        _ => (Some(text), None),
    };
    let day = match date {
        None => (1900, 1, 1),
        Some(date) => {
            let is_slashed = date.contains('/');
            let parts: Vec<_> = date.split(['/', '-']).collect();
            let [a, b, c] = parts[..] else { return None };
            let (year, month, day) = match (is_slashed, a.len()) {
                (_, 4) => (full_year(a)?, digits(b, 2)?, digits(c, 2)?),
                (true, ..) => (full_year(c)?, digits(a, 2)?, digits(b, 2)?),
                _ => return None,
            };
            (year, month, day)
        }
    };
    let clock = match time {
        None => (0, 0, 0),
        Some(time) => {
            let lower = time.to_ascii_lowercase();
            let half = ["am", "pm"].into_iter().find_map(|half| {
                let rest = lower.strip_suffix(half)?;
                Some((rest.trim_end(), half == "pm"))
            });
            let (clock, half) = half.map_or((&*lower, None), |(rest, half)| (rest, Some(half)));
            let mut parts = clock.split(':');
            let mut part = || digits(parts.next()?, 2);
            let (hour, minute) = (part()?, part()?);
            let second = match part() {
                Some(second) => second,
                None if clock.matches(':').count() == 1 => 0,
                None => return None,
            };
            if parts.next().is_some() {
                return None;
            }
            let hour = match half {
                None => hour,
                Some(is_late) if (1..=12).contains(&hour) => {
                    hour % 12 + if is_late { 12 } else { 0 }
                }
                Some(_) => return None,
            };
            (hour, minute, second)
        }
    };
    let moment = Moment::new(day, clock)?;
    let time = f64::from(moment.seconds()) / 86_400.0;
    Some(match date {
        Some(_) => serial(&moment) + time,
        None => time,
    })
}

/// The day of a date. Excel has a 29th of February 1900.
fn serial(moment: &Moment) -> f64 {
    let days = moment.days();
    (days - i64::from(days <= 60)) as f64
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    One(char),
    Any,
    Many,
}

/// Text in which `*` stands for any text and `?` for any character. Upper and
/// lower case are equal.
#[derive(Clone, Debug)]
pub(crate) struct Pattern(Vec<Part>);

impl Pattern {
    /// Reads a pattern; `None` if the text has nothing special.
    pub fn read(text: &str) -> Option<Self> {
        if !text.contains(['*', '?', '~']) {
            return None;
        }
        let mut out = Vec::new();
        let lower = text.to_lowercase();
        let mut chars = lower.chars().peekable();
        while let Some(c) = chars.next() {
            let part = match c {
                '*' if out.last() == Some(&Part::Many) => continue,
                '*' => Part::Many,
                '?' => Part::Any,
                '~' if matches!(chars.peek(), Some('*' | '?' | '~')) => {
                    Part::One(chars.next().unwrap_or(c))
                }
                c => Part::One(c),
            };
            out.push(part);
        }
        Some(Self(out))
    }

    /// A pattern for all that starts with a text.
    pub fn start(text: &str) -> Self {
        let parts = text.to_lowercase().chars().map(Part::One).collect();
        Self(parts).at_start()
    }

    /// The same pattern with any text after it.
    pub fn at_start(mut self) -> Self {
        if self.0.last() != Some(&Part::Many) {
            self.0.push(Part::Many);
        }
        self
    }

    /// What a comparison with a text of this length can cost, in cells.
    pub fn cost(&self, length: usize) -> u64 {
        1 + (self.0.len() * length / 64) as u64
    }

    /// Whether it starts with any text.
    pub fn starts_free(&self) -> bool {
        self.0.first() == Some(&Part::Many)
    }

    /// What trying it at every place of a text can cost, in cells.
    pub fn search_cost(&self, text: &str) -> u64 {
        let starts = match self.0.first() {
            Some(Part::One(first)) => {
                let letters = text.chars().flat_map(char::to_lowercase);
                letters.filter(|c| c == first).count()
            }
            Some(Part::Any) => text.chars().count(),
            _ => 1,
        };
        let length = text.chars().count();
        self.cost(length).saturating_mul(starts as u64)
    }

    /// Whether text in lower case fits.
    pub fn fits(&self, text: &[char]) -> bool {
        let (mut at, mut part) = (0, 0);
        // Where the last `*` is, and how much it stands for so far.
        let mut many: Option<(usize, usize)> = None;
        while at < text.len() {
            match self.0.get(part) {
                Some(Part::Many) => {
                    many = Some((part, at));
                    part += 1;
                }
                Some(own) if matches!(own, Part::Any) || *own == Part::One(text[at]) => {
                    at += 1;
                    part += 1;
                }
                _ => {
                    let Some((star, from)) = many else {
                        return false;
                    };
                    many = Some((star, from + 1));
                    (part, at) = (star + 1, from + 1);
                }
            }
        }
        self.0[part..].iter().all(|part| *part == Part::Many)
    }
}
