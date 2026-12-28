//! Words in text, and the letters by which they are compared.

use std::ops::Range;

/// Longer words are the same if they start with the same letters. The letters of
/// a word and the end after them fit in the bits of a `u64`.
pub const MAX_LETTERS: usize = 48;
/// Where a word is divided. It is part of the word, but not of its letters.
pub const SOFT_HYPHEN: char = '\u{ad}';

/// Finds the words: letters and digits without anything between them.
pub fn words(text: &str) -> impl Iterator<Item = Range<usize>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        at += length(&text[at..], |c| !c.is_alphanumeric());
        let start = at;
        at += length(&text[at..], |c| {
            c.is_alphanumeric() || c == SOFT_HYPHEN || is_mark(c)
        });
        (at > start).then_some(start..at)
    })
}

/// Bytes at the start of a text whose characters are of a kind.
fn length(text: &str, is_kind: impl Fn(char) -> bool) -> usize {
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        // Most text is ASCII, which needs no decoding.
        let c = match byte.is_ascii() {
            true => char::from(byte),
            false => text[at..].chars().next().unwrap_or_default(),
        };
        if !is_kind(c) {
            break;
        }
        at += c.len_utf8();
    }
    at
}

/// Whether a character is an accent on the letter before it.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}')
}

/// Puts the letters of a word in lower case and keeps the accents.
pub fn lower(word: &str, out: &mut String) {
    out.clear();
    if word.is_ascii() {
        out.push_str(&word[..word.len().min(MAX_LETTERS)]);
        out.make_ascii_lowercase();
        return;
    }
    let letters = word.chars().filter(|&c| c != SOFT_HYPHEN);
    out.extend(letters.flat_map(char::to_lowercase).take(MAX_LETTERS));
}

/// Letters of a word in lower case without accents. There is at least one,
/// because words start with a letter or digit.
pub fn fold(lower: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(lower.len().min(MAX_LETTERS));
    for c in lower.chars() {
        let plain = match c {
            _ if c.is_ascii() => {
                out.push(c);
                continue;
            }
            'à'..='å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ạ'..='ặ' | 'ª' => "a",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' | 'ð' => "d",
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ẹ'..='ệ' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ĥ' | 'ħ' => "h",
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' | 'ỉ'..='ị' => "i",
            'ĵ' => "j",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ǒ' | 'ọ'..='ợ' | 'º' => "o",
            'ŕ' | 'ŗ' | 'ř' => "r",
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ſ' => "s",
            'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ǔ' | 'ụ'..='ự' => {
                "u"
            }
            'ŵ' => "w",
            'ý' | 'ÿ' | 'ŷ' | 'ỳ'..='ỹ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            '²' => "2",
            '³' => "3",
            '¹' => "1",
            'æ' => "ae",
            'œ' => "oe",
            'ß' => "ss",
            'þ' => "th",
            'ά' => "α",
            'έ' => "ε",
            'ή' => "η",
            'ί' | 'ϊ' | 'ΐ' => "ι",
            'ό' => "ο",
            'ύ' | 'ϋ' | 'ΰ' => "υ",
            'ώ' => "ω",
            'ς' => "σ",
            'й' => "и",
            'ё' => "е",
            'ĳ' => "ij",
            'ﬀ' => "ff",
            'ﬁ' => "fi",
            'ﬂ' => "fl",
            'ﬃ' => "ffi",
            'ﬄ' => "ffl",
            _ if is_mark(c) => "",
            _ => {
                out.push(c);
                continue;
            }
        };
        out.extend(plain.chars());
    }
    out.truncate(MAX_LETTERS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_end_at_everything_but_letters_digits_and_their_accents() {
        let text = "¡El  AÑO-2024, cafe\u{301} docu\u{ad}mento! ﬁn_ß";
        let read: Vec<String> = words(text)
            .map(|range| {
                let mut word = String::new();
                lower(&text[range], &mut word);
                fold(&word).into_iter().collect()
            })
            .collect();
        assert_eq!(
            read,
            ["el", "ano", "2024", "cafe", "documento", "fin", "ss"]
        );
    }
}
