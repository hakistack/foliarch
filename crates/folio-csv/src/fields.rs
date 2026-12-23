//! Divides text into rows and fields.

use std::borrow::Cow;
use std::collections::HashSet;

/// Longest field in bytes whose closing quote is searched for.
const MAX_QUOTED: usize = 1 << 20;
/// After searching this many bytes in vain, quotes are content. Otherwise, a
/// file of quotes that are never closed takes for ever.
const MAX_WASTED: usize = 10 << 20;

/// Characters that can separate fields. The first one wins if several fit, as
/// commas are also in numbers.
const SEPARATORS: [char; 4] = ['\t', ';', '|', ','];
/// Bytes at the start of a file in which the separator is searched for.
const SAMPLE: usize = 1 << 20;

/// A field with its position.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Field<'t> {
    pub row: u32,
    pub column: u32,
    pub text: Cow<'t, str>,
}

/// The fields of a table in order.
pub(crate) struct Fields<'t> {
    rest: &'t str,
    separator: char,
    row: u32,
    column: u32,
    /// Whether a separator came last, so that a field follows even if it is
    /// empty.
    is_open: bool,
    /// Bytes that were searched for closing quotes in vain.
    wasted: usize,
}

impl<'t> Fields<'t> {
    pub fn new(text: &'t str, separator: char) -> Self {
        Self {
            rest: text,
            separator,
            row: 0,
            column: 0,
            is_open: false,
            wasted: 0,
        }
    }

    /// The content between quotes and its length with the quotes, or nothing if
    /// the quote at the start of the text is part of the content.
    fn quoted(&mut self, text: &'t str) -> Option<(Cow<'t, str>, usize)> {
        if self.wasted > MAX_WASTED {
            return None;
        }
        let bytes = text.as_bytes();
        let mut out = String::new();
        let mut start = 1;
        let mut at = 1;
        // Whether the last quote was neither doubled nor at the end of a field.
        let mut is_stray = false;
        let special = |b: &u8| matches!(b, b'"' | b'\r' | b'\n');
        while let Some(found) = bytes[at..].iter().take(MAX_QUOTED).position(special) {
            at += found;
            if at > MAX_QUOTED {
                break;
            }
            if bytes[at] != b'"' {
                // Such a field was not meant to have further lines.
                if is_stray {
                    break;
                }
                if bytes[at] == b'\r' {
                    out.push_str(&text[start..at]);
                    out.push('\n');
                    start = at + 1 + usize::from(bytes.get(at + 1) == Some(&b'\n'));
                    at = start;
                } else {
                    at += 1;
                }
                continue;
            }
            if bytes.get(at + 1) == Some(&b'"') {
                out.push_str(&text[start..=at]);
                at += 2;
                start = at;
                is_stray = false;
                continue;
            }
            let after = text[at + 1..].trim_start_matches(' ');
            if after.is_empty() || after.starts_with([self.separator, '\r', '\n']) {
                let content = &text[start..at];
                let content = match out.is_empty() {
                    true => Cow::Borrowed(content),
                    false => Cow::Owned(out + content),
                };
                return Some((content, text.len() - after.len()));
            }
            is_stray = true;
            at += 1;
        }
        self.wasted += at;
        None
    }
}

impl<'t> Iterator for Fields<'t> {
    type Item = Field<'t>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() && !self.is_open {
            return None;
        }
        let text = self.rest;
        let trimmed = match self.separator {
            ' ' => text,
            _ => text.trim_start_matches(' '),
        };
        let quoted = match trimmed.starts_with('"') && self.separator != '"' {
            true => self.quoted(trimmed),
            false => None,
        };
        let (content, rest) = match quoted {
            Some((content, length)) => (content, &trimmed[length..]),
            None => {
                let end = text.find([self.separator, '\r', '\n']);
                let (content, rest) = text.split_at(end.unwrap_or(text.len()));
                (Cow::Borrowed(content), rest)
            }
        };
        let mut content = match content.contains('\0') {
            true => Cow::Owned(content.replace('\0', "")),
            false => content,
        };
        if content.ends_with('\n') {
            content = match content {
                Cow::Borrowed(text) => Cow::Borrowed(&text[..text.len() - 1]),
                Cow::Owned(mut text) => {
                    text.pop();
                    Cow::Owned(text)
                }
            };
        }
        let field = Field {
            row: self.row,
            column: self.column,
            text: content,
        };
        if let Some(rest) = rest.strip_prefix(self.separator) {
            self.rest = rest;
            self.column = self.column.saturating_add(1);
            self.is_open = true;
        } else {
            let rest = rest.strip_prefix('\r').unwrap_or(rest);
            self.rest = rest.strip_prefix('\n').unwrap_or(rest);
            self.row = self.row.saturating_add(1);
            self.column = 0;
            self.is_open = false;
        }
        Some(field)
    }
}

/// Finds the character that separates fields: the one in most lines, and among
/// those the one with the fewest different numbers of occurrences.
pub(crate) fn separator(text: &str) -> char {
    let mut end = text.len().min(SAMPLE);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut lines = [0_u32; SEPARATORS.len()];
    let mut counts: [HashSet<u32>; SEPARATORS.len()] = Default::default();
    let mut current = [0; SEPARATORS.len()];
    let mut is_quoted = false;
    let mut end_line = |current: &mut [u32; SEPARATORS.len()]| {
        for (i, count) in current
            .iter_mut()
            .enumerate()
            .filter(|(_, count)| **count > 0)
        {
            lines[i] += 1;
            counts[i].insert(std::mem::take(count));
        }
    };
    for c in text[..end].chars() {
        match c {
            '"' => is_quoted = !is_quoted,
            _ if is_quoted => {}
            '\r' | '\n' => end_line(&mut current),
            _ => {
                if let Some(i) = SEPARATORS.iter().position(|separator| *separator == c) {
                    current[i] += 1;
                }
            }
        }
    }
    end_line(&mut current);
    let found = (0..SEPARATORS.len()).filter(|i| lines[*i] > 0);
    let best = found.min_by_key(|i| (std::cmp::Reverse(lines[*i]), counts[*i].len()));
    best.map_or(',', |i| SEPARATORS[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fields joined with `·`, and rows with `/`.
    fn divided(text: &str, separator: char) -> String {
        let mut out = String::new();
        for field in Fields::new(text, separator) {
            if field.column > 0 {
                out.push('·');
            } else if field.row > 0 {
                out.push('/');
            }
            out += &field.text;
        }
        out
    }

    #[test]
    fn fields_end_at_separators_and_lines() {
        assert_eq!(divided("a,b\r\nc,\n\nd\re", ','), "a·b/c·//d/e");
        assert_eq!(divided("a;b,c", ';'), "a·b,c");
        assert_eq!(divided("a,", ','), "a·");
        assert_eq!(divided("", ','), "");
    }

    #[test]
    fn quotes_protect_separators_lines_and_quotes() {
        assert_eq!(divided(r#""a,b","c ""d""",e"#, ','), r#"a,b·c "d"·e"#);
        assert_eq!(divided("\"a\r\nb\",c\nd", ','), "a\nb·c/d");
        assert_eq!(divided(r#"a, "b,c" ,d"#, ','), "a·b,c·d");
        assert_eq!(divided("\"a\n\",b", ','), "a·b");
        assert_eq!(divided(r#""""",b"#, ','), r#""·b"#);
        assert_eq!(divided(r#""",b"#, ','), "·b");
    }

    #[test]
    fn wrong_quotes_are_content() {
        assert_eq!(divided("\"a,b\nc,d", ','), "\"a·b/c·d");
        assert_eq!(divided(r#""x"y,z"#, ','), r#""x"y·z"#);
        assert_eq!(divided("a\"b,c", ','), "a\"b·c");
        // A quote in quotes that is not doubled is content, too, but such a
        // field has a single line.
        assert_eq!(divided(r#""5" pipe",b"#, ','), "5\" pipe·b");
        assert_eq!(divided("\"x\"y,3\n\"z\",4", ','), "\"x\"y·3/z·4");
    }

    #[test]
    fn unclosed_quotes_do_not_take_for_ever() {
        let text = "\"x\"y,".repeat(300_000);
        assert_eq!(Fields::new(&text, ',').count(), 300_001);
    }

    #[test]
    fn the_separator_is_the_most_regular_character() {
        assert_eq!(separator("a,b;x\nc,d\n"), ',');
        assert_eq!(separator("a;b\n1,5;2\n3;4,5"), ';');
        // Commas as regular as the separator are in numbers.
        assert_eq!(separator("a;1,5\nb;2,5"), ';');
        assert_eq!(separator("a\tb, c\nd\te, f, g"), '\t');
        assert_eq!(separator("\"a;b\",1\n\"c;d\",2"), ',');
        assert_eq!(separator("one word\nanother"), ',');
    }
}
