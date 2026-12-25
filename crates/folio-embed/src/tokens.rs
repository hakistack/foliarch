//! Divides text into tokens, the pieces of words that the network knows.
//!
//! Every token has a score, the logarithm of how often it occurs. Of all ways to divide
//! a word, the one with the highest sum is right. Before that, letters that mean the same
//! are made equal, such as wide and narrow ones.

use std::collections::HashMap;

/// Stands for a space, which belongs to the word after it.
const SPACE: char = '▁';
/// Longer words are cut, because no language has them.
const MAX_WORD: usize = 256;
/// How much worse a letter that no token has is than the worst token.
const UNKNOWN: f64 = 10.0;

/// Knows the tokens of a network.
pub struct Tokenizer {
    /// What replaces some letters and sequences of letters.
    replacements: Replacements,
    /// Number and score of each token.
    tokens: HashMap<String, (u32, f32)>,
    /// The token for letters that no other one has.
    unknown: u32,
    /// Letters of the longest token.
    longest: usize,
    unknown_score: f64,
}

/// Sequences of letters and what stands for them.
pub struct Replacements {
    all: HashMap<String, String>,
    /// Letters of the longest sequence.
    longest: usize,
}

impl Replacements {
    pub fn new(all: HashMap<String, String>) -> Self {
        let longest = all.keys().map(|key| key.chars().count()).max();
        Self {
            longest: longest.unwrap_or(0),
            all,
        }
    }

    /// Replaces the longest sequence at each place.
    fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(letter) = rest.chars().next() {
            // Most letters are ASCII, and accents of their own do not follow them.
            let next = rest.as_bytes().get(1);
            if matches!(letter, ' '..='~') && next.is_none_or(u8::is_ascii) {
                out.push(letter);
                rest = &rest[1..];
                continue;
            }
            let ends = rest
                .char_indices()
                .map(|(at, letter)| at + letter.len_utf8());
            let ends: Vec<_> = ends.take(self.longest).collect();
            let found = ends.iter().rev().find_map(|&end| {
                let replacement = self.all.get(&rest[..end])?;
                Some((end, replacement))
            });
            match found {
                Some((end, replacement)) => {
                    out.push_str(replacement);
                    rest = &rest[end..];
                }
                None => {
                    out.push(letter);
                    rest = &rest[letter.len_utf8()..];
                }
            }
        }
        out
    }
}

impl Tokenizer {
    pub fn new(
        replacements: Replacements,
        tokens: HashMap<String, (u32, f32)>,
        unknown: u32,
    ) -> Self {
        let longest = tokens.keys().map(|token| token.chars().count()).max();
        let worst = tokens.values().fold(0.0, |worst, token| token.1.min(worst));
        Self {
            replacements,
            tokens,
            unknown,
            longest: longest.unwrap_or(0),
            unknown_score: f64::from(worst) - UNKNOWN,
        }
    }

    /// Adds the tokens of the words of a text until there are so many.
    pub fn split(&self, text: &str, most: usize, out: &mut Vec<u32>) {
        let text = self.replacements.apply(text);
        for word in text.split_whitespace() {
            if out.len() >= most {
                break;
            }
            let word: String = [SPACE]
                .into_iter()
                .chain(word.chars().take(MAX_WORD))
                .collect();
            self.divide(&word, out);
        }
        out.truncate(most);
    }

    fn divide(&self, word: &str, out: &mut Vec<u32>) {
        // Where letters start, and the end of the word.
        let places = word.char_indices().map(|(at, _)| at);
        let places: Vec<_> = places.chain([word.len()]).collect();
        // For each place the best sum up to it, and the last token with its start.
        let mut best = vec![(f64::NEG_INFINITY, self.unknown, 0); places.len()];
        best[0].0 = 0.0;
        for from in 0..places.len() - 1 {
            let sum = best[from].0;
            let last = places.len().min(from + self.longest.max(1) + 1);
            for to in from + 1..last {
                let (token, score) = match self.tokens.get(&word[places[from]..places[to]]) {
                    Some(&(token, score)) => (token, f64::from(score)),
                    None if to == from + 1 => (self.unknown, self.unknown_score),
                    None => continue,
                };
                if sum + score > best[to].0 {
                    best[to] = (sum + score, token, from);
                }
            }
        }
        let start = out.len();
        let mut at = places.len() - 1;
        while at > 0 {
            let (_, token, from) = best[at];
            // Unknown letters that follow each other are one token.
            if token != self.unknown || out.len() == start || out.last() != Some(&token) {
                out.push(token);
            }
            at = from;
        }
        out[start..].reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_sum_divides_a_word() {
        let tokens = [
            ("▁", 1, -3.0),
            ("a", 2, -4.0),
            ("b", 3, -4.0),
            ("ab", 4, -5.0),
            ("▁a", 5, -4.5),
            ("ba", 6, -7.0),
            ("é", 7, -6.0),
        ];
        let tokens = tokens.map(|(text, number, score)| (text.to_owned(), (number, score)));
        let replacements = [("e\u{301}", "é"), ("ａ", "a"), ("\u{200b}", " ")];
        let replacements = replacements.map(|(from, to)| (from.to_owned(), to.to_owned()));
        let replacements = Replacements::new(replacements.into());
        let tokenizer = Tokenizer::new(replacements, tokens.into(), 0);
        let split = |text, most| {
            let mut out = Vec::new();
            tokenizer.split(text, most, &mut out);
            out
        };
        // -3 - 5 is better than -4.5 - 4, and -4.5 - 7 than -3 - 5 - 4.
        assert_eq!(split("ab", 9), [1, 4]);
        assert_eq!(split("aba", 9), [5, 6]);
        assert_eq!(split(" ab\n a", 9), [1, 4, 5]);
        assert_eq!(split("ab ab", 3), [1, 4, 1]);
        // Letters of another width, with an accent of their own, and a hidden space.
        assert_eq!(split("ａe\u{301}\u{200b}b", 9), [5, 7, 1, 3]);
        assert_eq!(split("xya", 9), [1, 0, 2]);
        assert_eq!(split("xax", 9), [1, 0, 2, 0]);
    }
}
