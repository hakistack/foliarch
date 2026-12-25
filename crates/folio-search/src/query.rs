//! What a query asks for.

use crate::text::{fold, lower, words};

/// Letters of a query that are read.
const MAX_QUERY: usize = 1000;
/// Words of a query that are looked for, with those that are excluded.
pub const MAX_WORDS: usize = 16;

/// A query in parts.
#[derive(Debug, Default)]
pub struct Query {
    /// Phrases that a document must have, and words that it should have.
    pub wanted: Vec<Part>,
    /// Words and phrases that it must not have.
    pub excluded: Vec<Part>,
}

/// A word, or the words of a phrase.
#[derive(Debug, PartialEq)]
pub struct Part {
    /// In the order of the query.
    pub words: Vec<QueryWord>,
    /// Whether the words must follow each other without errors, as in quotation
    /// marks.
    pub is_phrase: bool,
}

/// One word.
#[derive(Debug, PartialEq)]
pub struct QueryWord {
    /// In lower case.
    pub lower: String,
    /// Without accents.
    pub letters: Vec<char>,
    /// Whether other words can start with it, because it may not be finished.
    pub is_prefix: bool,
}

impl Query {
    /// Reads a query. Every text is one.
    pub fn read(text: &str) -> Self {
        let end = text.char_indices().nth(MAX_QUERY).map(|(at, _)| at);
        let mut rest = &text[..end.unwrap_or(text.len())];
        let mut left = MAX_WORDS;
        let mut query = Self::default();
        // Whether the last word can still get letters.
        let mut is_open = false;
        while left > 0 {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            let after_minus = rest
                .strip_prefix('-')
                .filter(|rest| rest.starts_with(|c: char| is_quote(c) || c.is_alphanumeric()));
            rest = after_minus.unwrap_or(rest);
            let quoted = rest.strip_prefix(is_quote);
            let inside = quoted.unwrap_or(rest);
            let end = inside.find(|c: char| is_quote(c) || quoted.is_none() && c.is_whitespace());
            let (part, after) = inside.split_at(end.unwrap_or(inside.len()));
            rest = match quoted {
                Some(_) => after.strip_prefix(is_quote).unwrap_or(after),
                None => after,
            };

            let words = words(part).take(left).map(|range| {
                let mut word = String::new();
                lower(&part[range], &mut word);
                QueryWord {
                    letters: fold(&word),
                    lower: word,
                    is_prefix: false,
                }
            });
            let words: Vec<_> = words.collect();
            if words.is_empty() {
                continue;
            }
            left -= words.len();
            let is_phrase = quoted.is_some();
            is_open = after_minus.is_none() && (!is_phrase || end.is_none());
            match (after_minus, is_phrase) {
                (Some(_), _) => query.excluded.push(Part {
                    words,
                    is_phrase: true,
                }),
                (None, true) => query.wanted.push(Part { words, is_phrase }),
                (None, false) => query.wanted.extend(words.into_iter().map(|word| Part {
                    words: vec![word],
                    is_phrase,
                })),
            }
        }
        if is_open
            && left > 0
            && end.is_none()
            && let Some(part) = query.wanted.last_mut()
            && let Some(word) = part.words.last_mut()
        {
            word.is_prefix = true;
        }
        remove_repeated(&mut query.wanted);
        query
    }

    /// The words of a question in plain language. In it, quotation marks and hyphens are
    /// only punctuation, and the last word is finished.
    pub fn words_of(question: &str) -> Vec<Part> {
        let mark = |c: char| is_quote(c) || c == '-';
        let mut words = Self::read(&question.replace(mark, " ")).wanted;
        for word in words.iter_mut().flat_map(|part| &mut part.words) {
            word.is_prefix = false;
        }
        remove_repeated(&mut words);
        words
    }
}

/// Twice the same word asks for no more than once.
fn remove_repeated(parts: &mut Vec<Part>) {
    for index in (1..parts.len()).rev() {
        if parts[..index].contains(&parts[index]) {
            parts.remove(index);
        }
    }
}

/// Whether a character starts or ends a phrase. Keyboards of telephones write
/// curved ones.
fn is_quote(c: char) -> bool {
    matches!(c, '"' | '“' | '”' | '„' | '«' | '»')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words as `word`, `word*` if others can start with it, phrases in brackets.
    fn read(text: &str) -> (Vec<String>, Vec<String>) {
        let show = |parts: Vec<Part>| {
            let parts = parts.iter().map(|part| {
                let words = part.words.iter().map(|word| {
                    let end = if word.is_prefix { "*" } else { "" };
                    format!("{}{end}", word.lower)
                });
                let words = words.collect::<Vec<_>>().join(" ");
                match part.is_phrase {
                    true => format!("[{words}]"),
                    false => words,
                }
            });
            parts.collect()
        };
        let query = Query::read(text);
        (show(query.wanted), show(query.excluded))
    }

    #[test]
    fn only_a_word_that_is_being_typed_is_a_prefix() {
        for (text, wanted, excluded) in [
            ("Casa BLAN", vec!["casa", "blan*"], vec![]),
            ("\"casa blanca\"", vec!["[casa blanca]"], vec![]),
            ("\"casa blan", vec!["[casa blan*]"], vec![]),
            ("“casa blanca” rio", vec!["[casa blanca]", "rio*"], vec![]),
            ("casa -blan", vec!["casa"], vec!["[blan]"]),
            ("-\"la casa\" rio", vec!["rio*"], vec!["[la casa]"]),
            ("e-mail - uno", vec!["e", "mail", "uno*"], vec![]),
            ("casa rio casa", vec!["casa", "rio", "casa*"], vec![]),
            ("casa rio casa rio", vec!["casa", "rio", "rio*"], vec![]),
            (" -- \"\" ,", vec![], vec![]),
        ] {
            let excluded: Vec<_> = excluded.into_iter().map(str::to_owned).collect();
            assert_eq!(
                read(text),
                (wanted.into_iter().map(str::to_owned).collect(), excluded),
                "{text}"
            );
        }
        let (wanted, _) = read(&"a1 b2 c3 ".repeat(100_000));
        assert_eq!(wanted, ["a1", "b2", "c3"]);
    }
}
