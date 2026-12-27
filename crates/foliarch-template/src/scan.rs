//! Finds the tags of a template with their places.
//!
//! This only finds what composing needs. Scribra reads the composed template once more and
//! refuses markup that is wrong.

use std::ops::Range;

/// A tag, or the text of a `style` element.
#[derive(Debug)]
pub(crate) enum Part {
    Start(Tag),
    End {
        /// In small letters.
        name: String,
        range: Range<usize>,
    },
    Sheet(Range<usize>),
}

#[derive(Debug)]
pub(crate) struct Tag {
    /// In small letters.
    pub name: String,
    pub range: Range<usize>,
    pub attributes: Vec<Attribute>,
    /// Whether it ends with `/>`.
    pub is_closed: bool,
}

#[derive(Debug)]
pub(crate) struct Attribute {
    /// In small letters.
    pub name: String,
    pub name_range: Range<usize>,
    /// The value without its quotes; empty if there is none.
    pub value: Range<usize>,
    /// From the blanks before the name to the end of the value with its quotes.
    pub range: Range<usize>,
}

impl Tag {
    pub fn attribute(&self, name: &str) -> Option<&Attribute> {
        self.attributes.iter().find(|own| own.name == name)
    }
}

/// Finds the end of `{{ … }}`, which starts at a place. Quoted text can hold `}}`.
pub(crate) fn end_of_code(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut at = start + 2;
    let mut quote = None;
    while let Some(byte) = bytes.get(at) {
        match quote {
            Some(own) if *byte == b'\\' && own != b'`' => at += 1,
            Some(own) if *byte == own => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'' | b'`') => quote = Some(*byte),
            None if bytes[at..].starts_with(b"}}") => return at + 2,
            None => {}
        }
        at += 1;
    }
    text.len()
}

/// The places of all `{{ … }}` in a part of a text.
pub(crate) fn codes(text: &str, range: Range<usize>) -> Vec<Range<usize>> {
    let mut all = Vec::new();
    let mut at = range.start;
    while let Some(found) = text[at..range.end].find("{{") {
        let start = at + found;
        let end = end_of_code(text, start).min(range.end);
        all.push(start..end);
        at = end;
    }
    all
}

/// Finds all tags.
pub(crate) fn parts(text: &str) -> Vec<Part> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if rest.starts_with(b"{{") {
            at = end_of_code(text, at);
        } else if rest.starts_with(b"<!--") {
            at = after(text, at + 4, "-->");
        } else if rest.starts_with(b"<!") || rest.starts_with(b"<?") {
            at = after(text, at + 2, ">");
        } else if rest.starts_with(b"</") && rest.get(2).is_some_and(u8::is_ascii_alphabetic) {
            let end = after(text, at, ">");
            let name = name_at(text, at + 2);
            let name = text[name].to_ascii_lowercase();
            parts.push(Part::End {
                name,
                range: at..end,
            });
            at = end;
        } else if rest[0] == b'<' && rest.get(1).is_some_and(u8::is_ascii_alphabetic) {
            let tag = tag(text, at);
            at = tag.range.end;
            let has_text =
                matches!(&*tag.name, "script" | "style" | "textarea" | "title") && !tag.is_closed;
            let name = tag.name.clone();
            parts.push(Part::Start(tag));
            if has_text {
                let end = end_of_text(text, at, &name);
                if name == "style" {
                    parts.push(Part::Sheet(at..end));
                }
                at = end;
            }
        } else {
            at += 1;
        }
    }
    parts
}

/// The place after the next `end`, or the end of the text.
fn after(text: &str, at: usize, end: &str) -> usize {
    // The caller can be in the middle of a letter only at the end of the text.
    let found = text.get(at..).and_then(|rest| rest.find(end));
    found.map_or(text.len(), |found| at + found + end.len())
}

fn name_at(text: &str, start: usize) -> Range<usize> {
    let is_end = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>');
    let count = text.as_bytes()[start..].iter().position(is_end);
    start..count.map_or(text.len(), |count| start + count)
}

/// Where the end tag of an element starts whose content is text.
fn end_of_text(text: &str, start: usize, name: &str) -> usize {
    let bytes = text.as_bytes();
    let mut at = start;
    while let Some(found) = text[at..].find("</") {
        let own = name_at(text, at + found + 2);
        if bytes[own].eq_ignore_ascii_case(name.as_bytes()) {
            return at + found;
        }
        at += found + 2;
    }
    text.len()
}

fn tag(text: &str, start: usize) -> Tag {
    let bytes = text.as_bytes();
    let blank = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    };
    let name = name_at(text, start + 1);
    let mut at = name.end;
    let mut attributes = Vec::new();
    let mut is_closed = false;
    loop {
        let before = at;
        at = blank(at);
        match bytes.get(at) {
            None => break,
            Some(b'>') => {
                at += 1;
                break;
            }
            Some(b'/') => {
                is_closed = bytes.get(at + 1) == Some(&b'>');
                at += 1;
                continue;
            }
            Some(_) => {}
        }
        let own = at;
        // A sign `=` can only start a name.
        at += 1;
        while bytes
            .get(at)
            .is_some_and(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b'/' | b'>' | b'='))
        {
            at += 1;
        }
        let name_range = own..at;
        let mut value = at..at;
        let sign = blank(at);
        if bytes.get(sign) == Some(&b'=') {
            at = blank(sign + 1);
            value = match bytes.get(at) {
                Some(quote @ (b'"' | b'\'')) => {
                    let start = at + 1;
                    let mut end = start;
                    while end < bytes.len() && bytes[end] != *quote {
                        // Quotes of the other kind are usual inside of `{{ … }}`.
                        end += 1;
                    }
                    at = (end + 1).min(bytes.len());
                    start..end
                }
                _ => {
                    let start = at;
                    while bytes
                        .get(at)
                        .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'>')
                    {
                        at += 1;
                    }
                    start..at
                }
            };
        }
        attributes.push(Attribute {
            name: text[name_range.clone()].to_ascii_lowercase(),
            name_range,
            value,
            range: before..at,
        });
    }
    Tag {
        name: text[name].to_ascii_lowercase(),
        range: start..at,
        attributes,
        is_closed,
    }
}
