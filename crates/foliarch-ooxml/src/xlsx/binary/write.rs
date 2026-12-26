//! Writer for XML.

use std::fmt::{Display, Write};

use foliarch_core::{Error, Limits, Result};

/// Elements one after the other.
#[derive(Default)]
pub(super) struct Xml(pub String);

/// The start of an element.
#[must_use]
pub(super) struct Tag<'x> {
    out: &'x mut String,
    name: &'static str,
}

/// Writes text with references instead of what XML would read differently.
/// Characters that it does not allow are left out.
struct Escaped<'x>(&'x mut String);

impl Write for Escaped<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        for c in text.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\t' | '\n' | '\r' => write!(self.0, "&#{};", u32::from(c))?,
                '\0'..' ' | '\u{FFFE}' | '\u{FFFF}' => {}
                _ => self.0.push(c),
            }
        }
        Ok(())
    }
}

/// Writes into a string, which never fails.
fn put(out: &mut String, value: impl Display) {
    let _ = write!(Escaped(out), "{value}");
}

impl Tag<'_> {
    pub fn attr(self, name: &str, value: impl Display) -> Self {
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        put(self.out, value);
        self.out.push('"');
        self
    }

    pub fn some(self, name: &str, value: Option<impl Display>) -> Self {
        match value {
            Some(value) => self.attr(name, value),
            None => self,
        }
    }

    pub fn flag(self, name: &str, value: bool) -> Self {
        self.attr(name, u8::from(value))
    }

    /// Goes on with the content, after which [`Xml::close`] is needed.
    pub fn open(self) {
        self.out.push('>');
    }

    /// Ends an element without content.
    pub fn end(self) {
        self.out.push_str("/>");
    }

    pub fn text(self, text: impl Display) {
        self.out.push('>');
        put(self.out, text);
        self.finish();
    }

    /// Writes text of cells, where files write the characters that XML does not
    /// allow as `_x0001_`.
    pub fn value(self, text: &str) {
        self.out.push('>');
        let is_plain = |c: char| (' '..'\u{FFFE}').contains(&c) || matches!(c, '\n' | '\t');
        if text.chars().all(is_plain) && !text.contains("_x") {
            put(self.out, text);
        } else {
            for c in text.replace("_x", "_x005F_x").chars() {
                match is_plain(c) || c > '\u{FFFF}' {
                    true => put(self.out, c),
                    false => put(self.out, format_args!("_x{:04X}_", u32::from(c))),
                }
            }
        }
        self.finish();
    }

    fn finish(self) {
        self.out.push_str("</");
        self.out.push_str(self.name);
        self.out.push('>');
    }
}

impl Xml {
    pub fn tag(&mut self, name: &'static str) -> Tag<'_> {
        self.0.push('<');
        self.0.push_str(name);
        Tag {
            out: &mut self.0,
            name,
        }
    }

    /// Starts the first element, with the names that others in it use.
    pub fn root(&mut self, name: &'static str) {
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let relationships = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let newer = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
        let tag = self.tag(name).attr("xmlns", main);
        tag.attr("xmlns:r", relationships)
            .attr("xmlns:x14", newer)
            .open();
    }

    pub fn close(&mut self, name: &'static str) {
        Tag {
            out: &mut self.0,
            name,
        }
        .finish();
    }

    /// Writes an element around others, or nothing if there are none.
    pub fn wrap(&mut self, name: &'static str, content: &Xml) {
        if !content.0.is_empty() {
            self.tag(name).open();
            self.0.push_str(&content.0);
            self.close(name);
        }
    }

    /// Small records can become long text.
    pub fn check(&self, limits: &Limits) -> Result<()> {
        match self.0.len() as u64 > limits.max_expanded_bytes {
            true => Err(Error::LimitExceeded {
                limit: "max_expanded_bytes",
                max: limits.max_expanded_bytes,
            }),
            false => Ok(()),
        }
    }
}
