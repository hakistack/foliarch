//! Makes the text that Scribra has written a part of a Word file again.
//!
//! Repeated content must not have the same identifiers, cells need a paragraph and tables a
//! row, and values can have ends of lines, pictures and addresses of links.

use std::collections::HashSet;
use std::ops::Range;

use super::{GAP, MARKS};

/// Gives pictures and links their identifiers, and pictures their sizes.
pub(super) type Resolve<'r> = dyn FnMut(&str) -> Result<String, String> + 'r;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    Nothing,
    Table,
    Other,
}

struct Open<'t> {
    name: &'t str,
    /// Where it starts in the result.
    start: usize,
    last: Last,
    /// Whether a paragraph was left out after `last`.
    has_gap: bool,
    has_row: bool,
}

/// Counts what has to be different in the whole file.
#[derive(Default)]
pub(super) struct Numbers {
    drawing: u32,
}

/// Writes the part. The prefix is that of the elements of Word, with its colon.
pub(super) fn finish(
    xml: &str,
    prefix: &str,
    numbers: &mut Numbers,
    resolve: &mut Resolve,
) -> Result<String, String> {
    let mut out = String::with_capacity(xml.len());
    let mut open: Vec<Open> = Vec::new();
    let mut bookmarks = Bookmarks::default();
    let mut rest = xml;
    while !rest.is_empty() {
        let start = rest.find('<').unwrap_or(rest.len());
        let (text, after) = rest.split_at(start);
        write_text(text, prefix, &mut open, &mut out);
        let length = markup(after).ok_or("the result has markup without an end")?;
        let (tag, after) = after.split_at(length);
        rest = after;
        if tag.is_empty() || tag.starts_with("<!") || tag.starts_with("<?") {
            out.push_str(tag);
            continue;
        }
        if let Some(name) = tag.strip_prefix("</") {
            let name = name.trim_end_matches('>').trim_end();
            let own = open.pop().filter(|own| own.name == name);
            let own = own.ok_or_else(|| format!("the result has a wrong `</{name}>`"))?;
            let local = local(name, prefix);
            if local == Some("tbl") && !own.has_row {
                // Nothing is left of the table.
                out.truncate(own.start);
                if let Some(parent) = open.last_mut() {
                    parent.has_gap = true;
                }
                continue;
            }
            let needs_paragraph = matches!(
                local,
                Some("tc" | "txbxContent" | "hdr" | "ftr" | "footnote" | "endnote")
            );
            if needs_paragraph && own.last != Last::Other {
                out.push_str(&format!("<{prefix}p/>"));
            }
            out.push_str(tag);
            continue;
        }
        let is_closed = tag.ends_with("/>");
        let name = name(tag);
        let local = local(name, prefix);
        let is_table = local == Some("tbl");
        if let Some(parent) = open.last_mut()
            && !matches!(local, Some("tcPr" | "pPr" | "rPr" | "tblPr"))
        {
            if is_table && parent.last == Last::Table && parent.has_gap {
                // Two tables without anything between them would become one.
                out.push_str(&format!("<{prefix}p/>"));
            }
            parent.last = if is_table { Last::Table } else { Last::Other };
            parent.has_gap = false;
        }
        if local == Some("tr")
            && let Some(table) = open
                .iter_mut()
                .rev()
                .find(|own| self::local(own.name, prefix) == Some("tbl"))
        {
            table.has_row = true;
        }
        let parent = open.last().and_then(|own| self::local(own.name, prefix));
        let start = out.len();
        let is_kept = match local {
            Some("bookmarkStart" | "bookmarkEnd") => bookmarks.keeps(tag),
            // Word gives form fields new numbers.
            Some("id") => parent != Some("sdtPr"),
            _ => true,
        };
        if is_kept {
            write_tag(tag, name, prefix, numbers, resolve, &mut out)?;
        }
        if !is_closed {
            open.push(Open {
                name,
                start,
                last: Last::Nothing,
                has_gap: false,
                has_row: false,
            });
        }
    }
    match open.pop() {
        None => Ok(out),
        Some(own) => Err(format!("the result has no `</{}>`", own.name)),
    }
}

/// Bookmarks that are open, and the names of all.
#[derive(Default)]
struct Bookmarks<'t> {
    names: HashSet<&'t str>,
    open: HashSet<&'t str>,
}

impl<'t> Bookmarks<'t> {
    /// Whether this is the start or the end of the first bookmark of its name.
    fn keeps(&mut self, tag: &'t str) -> bool {
        let value = |name: &str| {
            let mut all = attributes(tag);
            let (_, value) = all.find(|(own, _)| local_name(&tag[own.clone()]) == name)?;
            Some(&tag[value])
        };
        let id = value("id").unwrap_or_default();
        match value("name") {
            Some(name) => self.names.insert(name) && self.open.insert(id),
            None => self.open.remove(id),
        }
    }
}

/// Writes text, in which ends of lines and tabs are those of values.
fn write_text(text: &str, prefix: &str, open: &mut [Open], out: &mut String) {
    let Some(own) = open.last_mut() else {
        return out.push_str(text);
    };
    let is_text = local(own.name, prefix) == Some("t");
    if text.contains(GAP) {
        own.has_gap = true;
    }
    for c in text.chars() {
        match c {
            GAP | '\r' => {}
            '\n' | '\t' if is_text => {
                let name = if c == '\n' { "br" } else { "tab" };
                let t = own.name;
                out.push_str(&format!(
                    "</{t}><{prefix}{name}/><{t} xml:space=\"preserve\">"
                ));
            }
            c if is_allowed(c) => out.push(c),
            _ => {}
        }
    }
}

/// Whether XML can have this sign.
fn is_allowed(c: char) -> bool {
    !matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
}

/// Writes the start of an element.
fn write_tag(
    tag: &str,
    name: &str,
    prefix: &str,
    numbers: &mut Numbers,
    resolve: &mut Resolve,
    out: &mut String,
) -> Result<(), String> {
    let is_drawing = local_name(name) == "docPr";
    let has_number = matches!(local(name, prefix), Some("p" | "tr"));
    let has_mark = tag.contains(MARKS[0]);
    if !is_drawing && !has_number && !has_mark && !tag.contains(['\n', '\r', '\t']) {
        out.extend(tag.chars().filter(|c| is_allowed(*c)));
        return Ok(());
    }
    let mut at = 0;
    for (own, value) in attributes(tag) {
        let text = &tag[value.clone()];
        let own_name = &tag[own.clone()];
        out.push_str(&tag[at..own.start]);
        at = value.end;
        // These numbers of paragraphs are optional, and must not repeat.
        if has_number && matches!(local_name(own_name), "paraId" | "textId") {
            at += 1;
            continue;
        }
        out.push_str(&tag[own.start..value.start]);
        let mark = text.strip_prefix(MARKS[0]);
        let mark = mark.and_then(|text| text.strip_suffix(MARKS[1]));
        match mark.filter(|_| matches!(local_name(own_name), "id" | "embed" | "cx" | "cy")) {
            Some(mark) => out.push_str(&resolve(&unescaped(mark))?),
            None if is_drawing && own_name == "id" => {
                numbers.drawing += 1;
                out.push_str(&numbers.drawing.to_string());
            }
            None => out.extend(text.chars().filter(|c| is_allowed(*c)).map(|c| match c {
                '\n' | '\r' | '\t' => ' ',
                c => c,
            })),
        }
    }
    out.push_str(&tag[at..]);
    Ok(())
}

/// Length of the markup at the start of a text; 0 at its end.
fn markup(text: &str) -> Option<usize> {
    let after = |end: &str| Some(text.find(end)? + end.len());
    if text.is_empty() {
        return Some(0);
    }
    if text.starts_with("<!--") {
        return after("-->");
    }
    if text.starts_with("<![CDATA[") {
        return after("]]>");
    }
    if text.starts_with("<?") {
        return after("?>");
    }
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match quote {
            Some(own) if byte == own => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None if byte == b'>' => return Some(at + 1),
            None => {}
        }
    }
    None
}

/// The name of the element that a tag starts.
fn name(tag: &str) -> &str {
    let inner = &tag[1..];
    let is_end = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>');
    &inner[..inner.find(is_end).unwrap_or(inner.len())]
}

/// A name without its prefix.
fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

/// The name of an element of Word without its prefix.
fn local<'t>(name: &'t str, prefix: &str) -> Option<&'t str> {
    let local = name.strip_prefix(prefix)?;
    (!local.contains(':')).then_some(local)
}

/// Places of the names and the values of attributes, the latter without quotes.
fn attributes(tag: &str) -> impl Iterator<Item = (Range<usize>, Range<usize>)> {
    let bytes = tag.as_bytes();
    let mut at = 1 + name(tag).len();
    std::iter::from_fn(move || {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let start = at;
        let sign = at + tag[at..].find('=')?;
        let quote = sign + 1 + tag[sign + 1..].find(['"', '\''])?;
        let end = quote + 1 + tag[quote + 1..].find(char::from(bytes[quote]))?;
        at = end + 1;
        Some((
            start..start + tag[start..sign].trim_end().len(),
            quote + 1..end,
        ))
    })
}

/// Text of an attribute without its entities.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let Some((name, after)) = after.split_once(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        rest = after;
        let number = || {
            name.strip_prefix('#')?
                .parse()
                .ok()
                .and_then(char::from_u32)
        };
        match name {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => out.extend(number()),
        }
    }
    out.push_str(rest);
    out
}
