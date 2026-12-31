//! What the text of a cell looks like.

/// Words after which a text goes on, in some languages.
const JOINING: [&str; 13] = [
    "and", "de", "del", "for", "in", "la", "o", "of", "or", "the", "to", "with", "y",
];

/// Whether a text is a number, perhaps with signs around it and a unit of two letters.
pub fn is_number(text: &str) -> bool {
    let is_digit = |c: char| c.is_numeric();
    let Some(letters) = text.find(char::is_alphabetic) else {
        return text.contains(is_digit);
    };
    let (number, unit) = text.split_at(letters);
    let rest = unit.trim_start_matches(char::is_alphabetic);
    let count = unit.chars().take_while(|c| c.is_alphabetic()).count();
    number.contains(is_digit) && count <= 2 && !rest.contains(char::is_alphanumeric)
}

/// Whether a text says that there is nothing.
pub fn is_empty_mark(text: &str) -> bool {
    let is_dash = |c| matches!(c, '-' | '–' | '—' | '一' | '.' | '·');
    !text.is_empty() && text.chars().all(is_dash)
        || ["N/A", "n/a", "NA", "ns", "n.s."].contains(&text)
}

/// Whether a text looks like the rest of another one.
pub fn starts_low(text: &str) -> bool {
    text.starts_with(|c: char| c.is_lowercase() || matches!(c, '(' | '&'))
}

/// Whether a text looks as if it goes on.
pub fn ends_open(text: &str) -> bool {
    text.ends_with([',', ';', '&', '-'])
        || text
            .rsplit(' ')
            .next()
            .is_some_and(|word| JOINING.contains(&word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_can_have_signs_and_short_units() {
        for text in [
            "12",
            "-3.5%",
            "$1,298",
            "4.79±0.37",
            "(12)",
            "99 a",
            "15 kg",
            "5*",
        ] {
            assert!(is_number(text), "{text}");
        }
        for text in ["", "-", "A 12", "12 May 2020", "3 rows", "N/A", "1a2"] {
            assert!(!is_number(text), "{text}");
        }
    }
}
