//! What a field looks like.

use foliarch_core::calendar::first_of_month;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    /// A number in any notation, or a date in that of ISO 8601. Spreadsheets
    /// have them at the right.
    Number,
    Formula,
}

pub(crate) fn kind(text: &str) -> Kind {
    if text.len() > 1 && text.starts_with('=') {
        return Kind::Formula;
    }
    let text = text.trim_matches([' ', '\u{A0}']);
    match is_plain_number(text) || is_local_number(text) || is_date(text) {
        true => Kind::Number,
        false => Kind::Text,
    }
}

/// Whether text is a number such as `-1.5E3`.
fn is_plain_number(text: &str) -> bool {
    // This excludes names such as "inf".
    let is_number = |b: u8| b.is_ascii_digit() || b"+-.eE".contains(&b);
    text.bytes().all(is_number) && text.parse::<f64>().is_ok_and(f64::is_finite)
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Whether text is a number with a decimal comma or with groups of three
/// digits, such as `1,234.50` or `1.234,50`.
fn is_local_number(text: &str) -> bool {
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    let is_grouped = |text: &str, by: char| {
        let mut groups = text.split(by);
        let first = groups.next().unwrap_or_default();
        is_digits(first)
            && first.len() <= 3
            && groups.all(|group| group.len() == 3 && is_digits(group))
    };
    let Some(at) = text.rfind([',', '.']) else {
        return false;
    };
    let (whole, decimals) = (&text[..at], &text[at + 1..]);
    let (own, other) = match &text[at..=at] {
        "," => (',', '.'),
        _ => ('.', ','),
    };
    is_digits(decimals) && (is_digits(whole) || is_grouped(whole, other)) || is_grouped(text, own)
}

/// Whether text is a date such as `2024-01-31`, which a time can follow.
fn is_date(text: &str) -> bool {
    let number = |text: &str, length: usize| match text.len() == length && is_digits(text) {
        true => text.parse::<u32>().ok(),
        false => None,
    };
    let (date, time) = match text.split_once(['T', ' ']) {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let mut parts = date.split('-');
    let mut part = |length| number(parts.next()?, length);
    let (Some(year), Some(month @ 1..=12), Some(day)) = (part(4), part(2), part(2)) else {
        return false;
    };
    let first = |year, month| first_of_month(i64::from(year), month);
    let days = match month {
        12 => 31,
        _ => first(year, month + 1) - first(year, month),
    };
    if parts.next().is_some() || day == 0 || i64::from(day) > days {
        return false;
    }
    let Some(time) = time else { return true };
    let (time, fraction) = match time.split_once('.') {
        Some((time, fraction)) => (time, Some(fraction)),
        None => (time, None),
    };
    let parts: Vec<_> = time.split(':').map(|part| number(part, 2)).collect();
    match parts[..] {
        [Some(0..=23), Some(0..=59)] => fraction.is_none(),
        [Some(0..=23), Some(0..=59), Some(0..=59)] => fraction.is_none_or(is_digits),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_dates_are_recognised_in_every_notation() {
        for text in [
            "7",
            "007",
            "-5",
            "+7",
            ".5",
            "5.",
            "1.5E3",
            " 5 ",
            "1e-7",
            "3,50",
            "1,234.50",
            "1.234,50",
            "1.234.567",
            "-1,234",
            "12345,6",
            "2024-02-29",
            "2024-12-31",
            "2024-01-05 10:20:30",
            "2024-01-05T10:20",
            "2024-01-05 10:20:30.125",
        ] {
            assert_eq!(kind(text), Kind::Number, "{text}");
        }
        for text in [
            "",
            "-",
            ".",
            ",",
            "e5",
            "inf",
            "NaN",
            "1e999",
            "1.2.3",
            "1,2,3",
            "1234,567.8",
            "12a",
            "1,234.",
            "5 5",
            "2023-02-29",
            "2024-13-01",
            "2024-1-5",
            "2024-01-00",
            "2024-01-05 24:00",
            "2024-01-05T",
            "2024-01-05-1",
            "01/02/2024",
            "12:30",
            "50%",
            "=",
        ] {
            assert_eq!(kind(text), Kind::Text, "{text}");
        }
        assert_eq!(kind("=1+2"), Kind::Formula);
    }
}
