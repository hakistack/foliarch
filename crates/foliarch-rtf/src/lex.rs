//! Tokens of RTF, and the groups of the tables at the start of a document.

use std::cell::{Cell, OnceCell};

/// Groups inside of others that are read as a tree.
const MAX_DEPTH: usize = 32;

/// A piece of the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Token<'a> {
    /// Start of a group.
    Open,
    /// End of a group.
    Close,
    /// Control word with its number.
    Word(&'a str, Option<i32>),
    /// Control symbol.
    Symbol(u8),
    /// Character by its code.
    Hex(u8),
    /// Text without line ends.
    Text(&'a [u8]),
    /// Binary data.
    Binary(&'a [u8]),
}

/// Reads tokens one after the other.
#[derive(Clone, Debug)]
pub(crate) struct Lexer<'a> {
    input: &'a [u8],
    at: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(input: &'a [u8]) -> Self {
        Self { input, at: 0 }
    }

    /// The next token, without reading it.
    pub fn peek(&self) -> Option<Token<'a>> {
        self.clone().next()
    }

    /// The word that tells what a group is for, whose start has been read.
    pub fn destination(&self) -> Option<&'a str> {
        let mut ahead = self.clone();
        loop {
            match ahead.next()? {
                Token::Symbol(b'*') => {}
                Token::Word(name, _) => return Some(name),
                _ => return None,
            }
        }
    }

    /// Reads the rest of a group, whose start has been read, and drops it.
    pub fn skip_group(&mut self) {
        let mut depth = 1;
        while depth > 0 {
            match self.next() {
                Some(Token::Open) => depth += 1,
                Some(Token::Close) => depth -= 1,
                Some(_) => {}
                None => return,
            }
        }
    }

    /// Reads the rest of a group, whose start has been read.
    pub fn group(&mut self) -> Vec<Node<'a>> {
        self.nodes(0)
    }

    fn nodes(&mut self, depth: usize) -> Vec<Node<'a>> {
        let mut out = Vec::new();
        while let Some(token) = self.next() {
            match token {
                Token::Open if depth < MAX_DEPTH => out.push(Node::Group(self.nodes(depth + 1))),
                Token::Open => self.skip_group(),
                Token::Close => break,
                token => out.push(Node::Token(token)),
            }
        }
        out
    }

    fn word(&mut self) -> Token<'a> {
        let rest = &self.input[self.at..];
        let len = rest.iter().take_while(|c| c.is_ascii_alphabetic()).count();
        let name = str::from_utf8(&rest[..len]).unwrap_or_default();
        let rest = &rest[len..];
        let is_negative =
            rest.first() == Some(&b'-') && rest.get(1).is_some_and(u8::is_ascii_digit);
        let digits = &rest[usize::from(is_negative)..];
        let count = digits.iter().take_while(|c| c.is_ascii_digit()).count();
        self.at += len + usize::from(is_negative) + count;
        let value = digits[..count].iter().fold(0_i64, |value, digit| {
            (value * 10 + i64::from(digit - b'0')).min(1 << 40)
        });
        let value = if is_negative { -value } else { value };
        // Some programs write numbers without a sign that need one.
        let value = match i32::try_from(value) {
            Ok(value) => value,
            Err(_) => u32::try_from(value).map_or(i32::MAX, u32::cast_signed),
        };
        // One space only ends the word.
        if self.input.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        let value = (count > 0).then_some(value);
        if name == "bin" {
            let len = usize::try_from(value.unwrap_or(0)).unwrap_or(0);
            let end = self.at.saturating_add(len).min(self.input.len());
            let data = &self.input[self.at..end];
            self.at = end;
            return Token::Binary(data);
        }
        Token::Word(name, value)
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        // The end of a line means nothing.
        while matches!(self.input.get(self.at), Some(b'\r' | b'\n' | 0)) {
            self.at += 1;
        }
        let first = *self.input.get(self.at)?;
        self.at += 1;
        Some(match first {
            b'{' => Token::Open,
            b'}' => Token::Close,
            b'\\' => {
                let next = *self.input.get(self.at)?;
                if next.is_ascii_alphabetic() {
                    return Some(self.word());
                }
                self.at += 1;
                if next != b'\'' {
                    return Some(Token::Symbol(next));
                }
                let digit = |at: usize| {
                    let digit = char::from(*self.input.get(at)?).to_digit(16)?;
                    Some(digit as u8)
                };
                let Some(high) = digit(self.at) else {
                    return Some(Token::Text(&[]));
                };
                let low = digit(self.at + 1);
                self.at += 1 + usize::from(low.is_some());
                match low {
                    Some(low) => Token::Hex(high << 4 | low),
                    None => Token::Hex(high),
                }
            }
            _ => {
                let start = self.at - 1;
                let is_end = |c: &u8| matches!(c, b'{' | b'}' | b'\\' | b'\r' | b'\n' | 0);
                let rest = &self.input[start..];
                let len = rest.iter().position(is_end).unwrap_or(rest.len());
                self.at = start + len;
                Token::Text(&rest[..len])
            }
        })
    }
}

/// A token, or a group with its content.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Node<'a> {
    Token(Token<'a>),
    Group(Vec<Node<'a>>),
}

impl<'a> Node<'a> {
    /// The content, if it is a group for this purpose.
    pub fn part(&self, name: &str) -> Option<&[Node<'a>]> {
        match self {
            Node::Group(nodes) if destination(nodes) == Some(name) => Some(nodes),
            _ => None,
        }
    }
}

/// The word that tells what a group is for.
pub(crate) fn destination<'a>(nodes: &[Node<'a>]) -> Option<&'a str> {
    let mut nodes = nodes.iter();
    match nodes.find(|node| **node != Node::Token(Token::Symbol(b'*')))? {
        Node::Token(Token::Word(name, _)) => Some(name),
        _ => None,
    }
}

/// The words in a group, but not those of the groups inside of it.
pub(crate) fn words<'n, 'a: 'n>(
    nodes: &'n [Node<'a>],
) -> impl Iterator<Item = (&'a str, Option<i32>)> + 'n {
    nodes.iter().filter_map(|node| match node {
        Node::Token(Token::Word(name, value)) => Some((*name, *value)),
        _ => None,
    })
}

/// The groups in a group.
pub(crate) fn groups<'n, 'a: 'n>(nodes: &'n [Node<'a>]) -> impl Iterator<Item = &'n [Node<'a>]> {
    nodes.iter().filter_map(|node| match node {
        Node::Group(nodes) => Some(nodes.as_slice()),
        Node::Token(_) => None,
    })
}

/// Keeps data that is made while reading as long as the document. It has room
/// for one entry for every place in the file that needs one.
pub(crate) struct Arena {
    slots: Box<[OnceCell<Vec<u8>>]>,
    next: Cell<usize>,
}

impl Arena {
    /// An arena for pictures, properties of shapes and old drawings.
    pub fn new(input: &[u8]) -> Self {
        let mut count = 0;
        for (i, _) in input.iter().enumerate().filter(|(_, c)| **c == b'\\') {
            let rest = &input[i + 1..];
            let has = |name: &[u8]| rest.starts_with(name);
            if has(b"pict") || has(b"sv") || has(b"dppolycount") {
                count += 1;
            }
        }
        Self {
            slots: (0..count).map(|_| OnceCell::new()).collect(),
            next: Cell::new(0),
        }
    }

    pub fn keep(&self, data: Vec<u8>) -> &[u8] {
        let slot = self.slots.get(self.next.replace(self.next.get() + 1));
        slot.map_or(&[], |slot| slot.get_or_init(|| data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_end_at_one_space_or_any_other_character() {
        let tokens: Vec<_> = Lexer::new(b"{\\b0  a\\par\r\nb\\u-10179?\\'e9\\~}").collect();
        let expected = [
            Token::Open,
            Token::Word("b", Some(0)),
            Token::Text(b" a"),
            Token::Word("par", None),
            Token::Text(b"b"),
            Token::Word("u", Some(-10179)),
            Token::Text(b"?"),
            Token::Hex(0xE9),
            Token::Symbol(b'~'),
            Token::Close,
        ];
        assert_eq!(tokens, expected);
    }

    #[test]
    fn binary_data_can_contain_braces() {
        let mut lexer = Lexer::new(b"\\bin3 }{\\x}y");
        lexer.skip_group();
        assert_eq!(lexer.next(), Some(Token::Text(b"y")));
    }
}
