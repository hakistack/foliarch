//! Characters.

use crate::font::Coding;
use crate::lex::{Node, Token, destination};

/// Puts the codes of characters together to text. Characters of East Asian code
/// pages have two codes, and those outside of the first plane two numbers.
#[derive(Clone, Debug, Default)]
pub(crate) struct Decoder {
    bytes: Vec<u8>,
    /// The first half of a character.
    half: Option<u16>,
    text: String,
    /// Characters that only stand for one that is already known.
    skip: u32,
}

impl Decoder {
    /// Adds codes, of which those that repeat a character are dropped.
    pub fn bytes(&mut self, bytes: &[u8]) {
        let skipped = bytes.len().min(self.skip as usize);
        self.skip -= skipped as u32;
        self.bytes.extend(&bytes[skipped..]);
    }

    /// Adds a character by its number. `skip` characters after it repeat it.
    pub fn number(&mut self, value: i32, skip: u32, coding: Coding) {
        self.decode(coding);
        // Numbers above 32767 are negative.
        let unit = value as u16;
        let units = [self.half.take(), Some(unit)];
        if (0xD800..0xDC00).contains(&unit) {
            self.half = Some(unit);
        } else {
            let units = units.into_iter().flatten();
            let known = char::decode_utf16(units).filter_map(Result::ok);
            self.text.extend(known);
        }
        self.skip = skip;
    }

    /// Whether the next character repeats another one.
    pub fn is_skipping(&self) -> bool {
        self.skip > 0
    }

    /// Counts one more character as repeating another one, if one is to come. Returns whether it
    /// was.
    pub fn skips_one(&mut self) -> bool {
        let skips = self.skip > 0;
        self.skip = self.skip.saturating_sub(1);
        skips
    }

    /// Ends the characters that repeat another one.
    pub fn stop_skipping(&mut self) {
        self.skip = 0;
    }

    fn decode(&mut self, coding: Coding) {
        if !self.bytes.is_empty() {
            self.text.push_str(&coding.decode(&self.bytes));
            self.bytes.clear();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty() && self.text.is_empty()
    }

    /// The text so far.
    pub fn take(&mut self, coding: Coding) -> String {
        self.decode(coding);
        std::mem::take(&mut self.text)
    }
}

/// A character that has a word of its own.
pub(crate) fn sign(name: &str) -> Option<&'static str> {
    Some(match name {
        "bullet" => "\u{2022}",
        "lquote" => "\u{2018}",
        "rquote" => "\u{2019}",
        "ldblquote" => "\u{201C}",
        "rdblquote" => "\u{201D}",
        "endash" => "\u{2013}",
        "emdash" => "\u{2014}",
        "enspace" => "\u{2002}",
        "emspace" => "\u{2003}",
        "qmspace" => "\u{2005}",
        "ltrmark" => "\u{200E}",
        "rtlmark" => "\u{200F}",
        "zwj" => "\u{200D}",
        "zwnj" => "\u{200C}",
        "zwbo" => "\u{200B}",
        "zwnbo" => "\u{2060}",
        _ => return None,
    })
}

/// A character that has a symbol of its own.
pub(crate) fn symbol(symbol: u8) -> Option<&'static str> {
    Some(match symbol {
        b'~' => "\u{A0}",
        b'-' => "\u{AD}",
        b'_' => "\u{2011}",
        b'{' => "{",
        b'}' => "}",
        b'\\' => "\\",
        _ => return None,
    })
}

/// The text of a group without that of groups for something else.
pub(crate) fn plain(nodes: &[Node], coding: Coding) -> String {
    let mut out = Decoder::default();
    let mut text = String::new();
    collect(nodes, coding, &mut 1, &mut out, &mut text);
    text.push_str(&out.take(coding));
    text
}

fn collect(nodes: &[Node], coding: Coding, uc: &mut u32, out: &mut Decoder, text: &mut String) {
    let mut is_alternative = false;
    for node in nodes {
        match node {
            Node::Token(Token::Text(bytes)) => out.bytes(bytes),
            Node::Token(Token::Hex(byte)) => out.bytes(&[*byte]),
            Node::Token(Token::Word("u", Some(value))) => out.number(*value, *uc, coding),
            Node::Token(Token::Word("uc", Some(value))) => *uc = (*value).max(0) as u32,
            Node::Token(Token::Word("upr", _)) => is_alternative = true,
            Node::Token(token) => {
                let own = match token {
                    Token::Word(name, _) => sign(name),
                    Token::Symbol(own) => symbol(*own),
                    _ => None,
                };
                if let Some(own) = own
                    && !out.skips_one()
                {
                    text.push_str(&out.take(coding));
                    text.push_str(own);
                }
            }
            Node::Group(nodes) => {
                out.stop_skipping();
                let is_plain =
                    !matches!(nodes.first(), None | Some(Node::Token(Token::Symbol(b'*'))));
                let is_text = is_plain && destination(nodes) != Some("falt") && !is_alternative;
                if is_text || destination(nodes) == Some("ud") {
                    collect(nodes, coding, &mut uc.clone(), out, text);
                }
                out.stop_skipping();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex::Lexer;

    fn read(input: &[u8], page: i32) -> String {
        plain(&Lexer::new(input).group(), Coding::of_page(page))
    }

    #[test]
    fn numbers_replace_the_characters_after_them() {
        assert_eq!(
            read(b"\\u233\\'e9b\\uc2\\u-3913 ab c", 1252),
            "\u{e9}b\u{f0b7} c"
        );
        assert_eq!(read(b"\\uc0\\u-10179\\u-8704 x", 1252), "\u{1F600}x");
        // The end of a group also ends the characters that are left out.
        assert_eq!(read(b"{\\uc3\\u233 a}bcd", 1252), "\u{e9}bcd");
    }

    #[test]
    fn east_asian_characters_can_have_two_codes() {
        assert_eq!(read(b"\\'82\\'a0\\'83A", 932), "\u{3042}\u{30A2}");
    }

    #[test]
    fn unicode_counts_more_than_its_alternative() {
        assert_eq!(read(b"{\\upr{?}{\\*\\ud{\\uc0\\u8364}}}", 1252), "\u{20AC}");
    }
}
