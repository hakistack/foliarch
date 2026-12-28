//! Puts a template together from its files, before Scribra reads it.
//!
//! An element `<folio-include src="…">` stands for another file. That file can have
//! elements `<folio-slot>`, which take what is inside of the `folio-include`. So the same
//! element serves for a small part, such as an address, and for a layout around a document.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::{Error, Result, TemplateProblem};

use crate::scan::{Attribute, Part, Tag, codes, parts};

const INCLUDE: &str = "folio-include";
const SLOT: &str = "folio-slot";

/// Name of the slot for what has no slot of its own.
const REST: &str = "body";

/// Files inside of each other.
const MAX_DEPTH: usize = 32;

/// Bytes of a template with all that it includes.
const MAX_BYTES: usize = 16 << 20;

/// Parts that it is put together from.
const MAX_PIECES: usize = 200_000;

/// These signs, which no document has, are around the number of a value in a style sheet.
pub(crate) const MARKS: [char; 2] = ['\u{fdd0}', '\u{fdd1}'];

/// Function that lets only harmless values into a style.
pub(crate) const STYLE_FUNCTION: &str = "folio_css";

/// Name that the attribute `style` has while Scribra fills it, which would refuse a value there.
/// It ends with a sign that no document has, so that it is found again for certain.
pub(crate) const STYLE: &str = "style\u{fdd2}";

/// A file of a template.
#[derive(Clone, Debug)]
pub(crate) struct File {
    pub name: Arc<str>,
    pub text: Arc<str>,
}

impl File {
    pub fn problem(&self, at: usize, code: &str, message: impl Into<String>) -> TemplateProblem {
        let before = self.text.get(..at).unwrap_or(&self.text);
        let start = before.rfind('\n').map_or(0, |end| end + 1);
        TemplateProblem {
            file: self.name.to_string(),
            line: before.matches('\n').count() + 1,
            column: before[start..].chars().count() + 1,
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

/// A template in one piece.
#[derive(Debug, Default)]
pub(crate) struct Composed {
    pub text: String,
    /// The first one is the template itself.
    pub files: Vec<File>,
    /// Where parts of the text come from, in order.
    pieces: Vec<Piece>,
    /// Values in style sheets: file and place.
    pub values: Vec<(usize, Range<usize>)>,
}

#[derive(Debug)]
struct Piece {
    start: usize,
    file: usize,
    at: usize,
    length: usize,
}

impl Composed {
    /// Tells what is wrong at a place in the text.
    pub fn problem(&self, at: usize, code: &str, message: &str) -> TemplateProblem {
        let (file, at) = self.origin(at);
        file.problem(at, code, message)
    }

    /// The file that a place in the text comes from, and the place in it.
    fn origin(&self, at: usize) -> (&File, usize) {
        let next = self.pieces.partition_point(|piece| piece.start <= at);
        let piece = &self.pieces[next.saturating_sub(1).min(self.pieces.len() - 1)];
        let inside = at.saturating_sub(piece.start).min(piece.length);
        (&self.files[piece.file], piece.at + inside)
    }
}

/// Reads a file by its name, or tells why it cannot.
pub(crate) type Read<'a> = dyn Fn(&str) -> std::result::Result<Arc<str>, String> + 'a;

/// Puts a template together. With `is_raw`, style sheets can have the attribute `sb-raw`.
pub(crate) fn compose(name: &str, text: &str, read: &Read, is_raw: bool) -> Result<Composed> {
    let file = File {
        name: name.into(),
        text: text.into(),
    };
    let mut composer = Composer {
        read,
        is_raw,
        known: HashMap::from([(name.to_owned(), 0)]),
        tags: vec![Rc::new(Tags::new(text))],
        open: vec![0],
        out: Composed {
            files: vec![file],
            ..Composed::default()
        },
    };
    composer.expand(0, 0..text.len(), None)?;
    if composer.out.pieces.is_empty() {
        composer.copy(0, 0..0)?;
    }
    Ok(composer.out)
}

struct Composer<'a> {
    read: &'a Read<'a>,
    is_raw: bool,
    /// Numbers of the files by their names.
    known: HashMap<String, usize>,
    /// The tags of each file.
    tags: Vec<Rc<Tags>>,
    /// Files that are inside of each other here.
    open: Vec<usize>,
    out: Composed,
}

/// What a file gets for its slots.
struct Filling<'a> {
    /// The file with the content.
    file: usize,
    /// Parts of that file by the names of their slots.
    slots: HashMap<String, Vec<Range<usize>>>,
    /// What the slots of that file get themselves.
    outer: Option<&'a Filling<'a>>,
    used: RefCell<HashSet<String>>,
}

impl Composer<'_> {
    fn error(&self, file: usize, at: usize, code: &str, message: impl Into<String>) -> Error {
        Error::Template(vec![self.out.files[file].problem(at, code, message)])
    }

    /// Copies a part of a file.
    fn copy(&mut self, file: usize, range: Range<usize>) -> Result<()> {
        let text = self.out.files[file].text.clone();
        self.out.pieces.push(Piece {
            start: self.out.text.len(),
            file,
            at: range.start,
            length: range.len(),
        });
        self.out.text.push_str(&text[range.clone()]);
        if self.out.text.len() > MAX_BYTES || self.out.pieces.len() > MAX_PIECES {
            let message = "the template is too large with all that it includes";
            return Err(self.error(file, range.start, "template.limit", message));
        }
        Ok(())
    }

    /// Adds a part of a file with what it includes.
    fn expand(
        &mut self,
        file: usize,
        range: Range<usize>,
        filling: Option<&Filling>,
    ) -> Result<()> {
        let tags = self.tags[file].clone();
        let all = &tags.parts;
        let mut done = range.start;
        let mut index = tags.index_at(range.start);
        while let Some(part) = all.get(index).filter(|part| start_of(part) < range.end) {
            index += 1;
            match part {
                Part::Start(tag) if tag.name == INCLUDE || tag.name == SLOT => {
                    self.copy(file, done..tag.range.start)?;
                    let Some((inside, after)) = tags.end_of(index - 1) else {
                        let message = format!("`<{0}>` has no end tag `</{0}>`", tag.name);
                        return Err(self.error(file, tag.range.start, "template.syntax", message));
                    };
                    match &*tag.name {
                        INCLUDE => self.include(file, tag, inside, filling)?,
                        _ => self.slot(file, tag, inside, filling)?,
                    }
                    done = after;
                    index = tags.index_at(after);
                }
                Part::Start(tag) => {
                    for own in tag.attributes.iter().filter(|own| own.name == "style") {
                        let text = self.out.files[file].text.clone();
                        let codes = codes(&text, own.value.clone());
                        if codes.is_empty() {
                            continue;
                        }
                        self.copy(file, done..own.name_range.start)?;
                        self.out.text.push_str(STYLE);
                        done = own.name_range.end;
                        let is_whole = |code: &Range<usize>| {
                            code.len() > 4 && text[code.clone()].ends_with("}}")
                        };
                        for code in codes.into_iter().filter(is_whole) {
                            // `{{ x }}` becomes `{{ (x) | folio_css }}`.
                            let mut inner = code.start + 2..code.end - 2;
                            // Signs that take the blanks around away stay outside.
                            let is_trim = |at: usize| matches!(text.as_bytes()[at], b'-' | b'~');
                            inner.start += usize::from(is_trim(inner.start));
                            if inner.len() > 1 && is_trim(inner.end - 1) {
                                inner.end -= 1;
                            }
                            self.copy(file, done..inner.start)?;
                            self.out.text.push_str(" (");
                            self.copy(file, inner.clone())?;
                            self.out.text.push_str(&format!(") | {STYLE_FUNCTION} "));
                            done = inner.end;
                        }
                    }
                }
                Part::Sheet(sheet) => {
                    let is_raw = self.is_raw
                        && matches!(all.get(index.wrapping_sub(2)), Some(Part::Start(tag))
                            if directive(tag, "raw").is_some());
                    if is_raw {
                        continue;
                    }
                    let text = self.out.files[file].text.clone();
                    for code in codes(&text, sheet.clone()) {
                        self.copy(file, done..code.start)?;
                        let number = self.out.values.len();
                        let [start, end] = MARKS;
                        self.out.text.push_str(&format!("{start}{number}{end}"));
                        done = code.end;
                        self.out.values.push((file, code));
                    }
                }
                Part::End { .. } => {}
            }
        }
        self.copy(file, done..range.end)
    }

    /// Adds another file.
    fn include(
        &mut self,
        file: usize,
        tag: &Tag,
        inside: Range<usize>,
        outer: Option<&Filling>,
    ) -> Result<()> {
        let at = tag.range.start;
        let text = self.out.files[file].text.clone();
        let mut directives: Vec<&Attribute> = Vec::new();
        for own in &tag.attributes {
            let is_directive = own.name.starts_with("sb-") || own.name.starts_with("data-sb-");
            match &*own.name {
                "src" => {}
                _ if is_directive => directives.push(own),
                "slot" => {}
                name => {
                    let message = format!("`<{INCLUDE}>` has no attribute `{name}`");
                    return Err(self.error(
                        file,
                        own.name_range.start,
                        "template.include",
                        message,
                    ));
                }
            }
        }
        let Some(source) = tag.attribute("src") else {
            let message = format!("`<{INCLUDE}>` needs an attribute `src` with a file");
            return Err(self.error(file, at, "template.include", message));
        };
        let name = text[source.value.clone()].trim();
        if name.contains("{{") {
            let message = "the file that a template includes cannot depend on its data; use \
                           `sb-if` on several elements";
            return Err(self.error(file, source.value.start, "template.include", message));
        }
        let included = self.file(file, source.value.start, name)?;
        if self.open.contains(&included) {
            let names = self
                .open
                .iter()
                .skip_while(|own| **own != included)
                .chain([&included]);
            let names: Vec<_> = names.map(|own| &*self.out.files[*own].name).collect();
            let message = format!("a template cannot include itself: {}", names.join(" → "));
            return Err(self.error(file, at, "template.cycle", message));
        }
        if self.open.len() >= MAX_DEPTH {
            let message = format!("more than {MAX_DEPTH} templates are inside of each other");
            return Err(self.error(file, at, "template.limit", message));
        }

        let filling = self.filling(file, inside, outer);
        if !directives.is_empty() {
            // Scribra shows only the content of a `template` that has directives.
            self.out.text.push_str("<template");
            for own in &directives {
                self.copy(file, own.range.clone())?;
            }
            self.out.text.push('>');
        }
        self.open.push(included);
        let end = self.out.files[included].text.len();
        self.expand(included, 0..end, Some(&filling))?;
        self.open.pop();
        if !directives.is_empty() {
            self.out.text.push_str("</template>");
        }
        let used = filling.used.borrow();
        let mut unused = filling
            .slots
            .iter()
            .filter(|(name, _)| !used.contains(*name));
        if let Some((slot, ranges)) = unused.next() {
            let message = match &**slot {
                REST => format!("`{name}` has no `<{SLOT}>` for this content"),
                slot => format!("`{name}` has no `<{SLOT} name=\"{slot}\">`"),
            };
            let at = ranges.first().map_or(at, |range| range.start);
            return Err(self.error(file, at, "template.slot", message));
        }
        Ok(())
    }

    /// Adds what the file around has for a slot, or else the content of the slot.
    fn slot(
        &mut self,
        file: usize,
        tag: &Tag,
        inside: Range<usize>,
        filling: Option<&Filling>,
    ) -> Result<()> {
        let is_known = |own: &&Attribute| matches!(&*own.name, "name" | "slot");
        if let Some(own) = tag.attributes.iter().find(|own| !is_known(own)) {
            let message = format!("`<{SLOT}>` has no attribute `{}`", own.name);
            return Err(self.error(file, own.name_range.start, "template.slot", message));
        }
        let text = self.out.files[file].text.clone();
        let name = tag
            .attribute("name")
            .map_or(REST, |own| text[own.value.clone()].trim());
        let found = filling.and_then(|own| Some((own, own.slots.get(name)?)));
        let Some((filling, ranges)) = found else {
            return self.expand(file, inside, filling);
        };
        filling.used.borrow_mut().insert(name.to_owned());
        for range in ranges {
            self.expand(filling.file, range.clone(), filling.outer)?;
        }
        Ok(())
    }

    /// Divides the content of a `folio-include` among the slots.
    fn filling<'f>(
        &self,
        file: usize,
        inside: Range<usize>,
        outer: Option<&'f Filling<'f>>,
    ) -> Filling<'f> {
        let text = &self.out.files[file].text;
        let tags = &self.tags[file];
        let all = &tags.parts;
        let mut slots: HashMap<String, Vec<Range<usize>>> = HashMap::new();
        let mut rest = Vec::new();
        let mut done = inside.start;
        let mut index = tags.index_at(inside.start);
        while let Some(part) = all.get(index).filter(|part| start_of(part) < inside.end) {
            index += 1;
            let Part::Start(tag) = part else { continue };
            let slot = tag.attribute("slot").filter(|_| tag.name != SLOT);
            let end = tags.end_of(index - 1);
            if let Some(slot) = slot {
                let (content, after) = end.unwrap_or((tag.range.end..tag.range.end, tag.range.end));
                let has_directive = tag.attributes.iter().any(|own| own.name.contains("sb-"));
                let content = match tag.name == "template" && !has_directive {
                    true => content,
                    false => tag.range.start..after,
                };
                rest.push(done..tag.range.start);
                let name = text[slot.value.clone()].trim().to_owned();
                slots.entry(name).or_default().push(content);
                done = after;
                index = tags.index_at(after);
            } else if tag.name == INCLUDE
                && let Some((_, after)) = end
            {
                // What is inside of it is for its own slots.
                index = tags.index_at(after);
            }
        }
        rest.push(done..inside.end);
        let is_blank = |range: &Range<usize>| is_blank(&text[range.clone()]);
        if !rest.iter().all(is_blank) {
            slots.entry(REST.to_owned()).or_default().extend(rest);
        }
        Filling {
            file,
            slots,
            outer,
            used: RefCell::default(),
        }
    }

    /// Reads a file once.
    fn file(&mut self, by: usize, at: usize, name: &str) -> Result<usize> {
        if let Some(known) = self.known.get(name) {
            return Ok(*known);
        }
        let text = (self.read)(name).map_err(|message| {
            let message = format!("`{name}` cannot be included: {message}");
            self.error(by, at, "template.include", message)
        })?;
        let index = self.out.files.len();
        self.tags.push(Rc::new(Tags::new(&text)));
        self.out.files.push(File {
            name: name.into(),
            text,
        });
        self.known.insert(name.to_owned(), index);
        Ok(index)
    }
}

/// The attribute of a directive of Scribra in one of its two forms.
fn directive<'t>(tag: &'t Tag, name: &str) -> Option<&'t Attribute> {
    let mut all = tag.attributes.iter();
    all.find(|own| {
        let own = own.name.strip_prefix("data-").unwrap_or(&own.name);
        own.strip_prefix("sb-") == Some(name)
    })
}

fn start_of(part: &Part) -> usize {
    match part {
        Part::Start(tag) => tag.range.start,
        Part::End { range, .. } | Part::Sheet(range) => range.start,
    }
}

/// The tags of a file, and which belong together.
struct Tags {
    parts: Vec<Part>,
    /// For each part that starts an element, the one that ends it.
    ends: Vec<Option<usize>>,
}

impl Tags {
    fn new(text: &str) -> Self {
        let parts = parts(text);
        let mut ends = vec![None; parts.len()];
        let mut open: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, part) in parts.iter().enumerate() {
            match part {
                Part::Start(tag) if !tag.is_closed => {
                    open.entry(&tag.name).or_default().push(index);
                }
                Part::End { name, .. } => {
                    if let Some(start) = open.get_mut(&**name).and_then(Vec::pop) {
                        ends[start] = Some(index);
                    }
                }
                _ => {}
            }
        }
        Self { parts, ends }
    }

    /// The first part from a place on.
    fn index_at(&self, at: usize) -> usize {
        self.parts.partition_point(|part| start_of(part) < at)
    }

    /// The content of the element that starts with a part, and the place after its end tag.
    fn end_of(&self, index: usize) -> Option<(Range<usize>, usize)> {
        let Part::Start(tag) = &self.parts[index] else {
            return None;
        };
        let start = tag.range.end;
        if tag.is_closed && tag.name.starts_with("folio-") {
            return Some((start..start, start));
        }
        match &self.parts[self.ends[index]?] {
            Part::End { range, .. } => Some((start..range.start, range.end)),
            _ => None,
        }
    }
}

/// Whether there are only blanks and comments.
fn is_blank(text: &str) -> bool {
    let mut rest = text.trim_start();
    while let Some(comment) = rest.strip_prefix("<!--") {
        rest = comment
            .split_once("-->")
            .map_or("", |(_, rest)| rest)
            .trim_start();
    }
    rest.is_empty()
}
