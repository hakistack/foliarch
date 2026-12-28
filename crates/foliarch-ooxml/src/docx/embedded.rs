//! Documents inside a document (`w:altChunk`).
//!
//! As in LibreOffice (`DomainMapper_Impl::HandleAltChunk`), their text joins
//! that of the document around them, whose styles win over those of the same
//! name.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::drawing::{Drawing, DrawingContent};
use foliarch_core::word::{
    Block, BreakKind, Change, FieldKind, Inline, Paragraph, ParagraphProps, Run, SectionStart,
    WordDocument,
};
use foliarch_core::{Error, Limits, Result};
use roxmltree::Node;

use super::body::BodyReader;
use super::xml::qualified_attr;
use super::{damaged_part, read_document};
use crate::package::Package;

/// Most documents inside a document, counting those inside of them.
pub(super) const MAX_EMBEDDED: usize = 32;

/// Styles, lists and pictures of embedded documents, for the document around
/// them.
#[derive(Default)]
pub(crate) struct Definitions {
    parts: Vec<WordDocument>,
    /// List and picture identifiers that have been given out, from the
    /// largest number downwards. Files count upwards.
    used: u32,
}

impl Definitions {
    fn next_id(&mut self) -> u32 {
        self.used += 1;
        u32::MAX - self.used
    }

    /// Adds what the document does not define itself.
    pub fn add_to(self, out: &mut WordDocument) {
        for part in self.parts {
            for (id, style) in part.styles.by_id {
                out.styles.by_id.entry(id).or_insert(style);
            }
            for (name, font) in part.fonts {
                out.fonts.entry(name).or_insert(font);
            }
            out.lists.extend(part.lists);
            out.bullets.extend(part.bullets);
        }
    }
}

impl BodyReader<'_, '_, '_> {
    /// Reads the document that a `w:altChunk` refers to.
    pub fn embedded_document(&mut self, node: Node, out: &mut Vec<Block>) -> Result<()> {
        let relationship = qualified_attr(node, "id").and_then(|id| self.relationships.get(id));
        let part = relationship.filter(|r| !r.external).map(|r| &r.target);
        let data = match part.cloned() {
            Some(part) => self.package.read(&part)?,
            None => None,
        };
        let Some(data) = data else {
            self.ctx.unsupported(
                "docx.alt-chunk",
                "an embedded document that is external or absent from the file was dropped",
            );
            return Ok(());
        };
        if data.starts_with(b"PK") {
            if self.embedded_left == 0 {
                self.ctx.unsupported(
                    "docx.alt-chunk",
                    format!("of the embedded documents, those after the first {MAX_EMBEDDED} were dropped"),
                );
                return Ok(());
            }
            self.embedded_left -= 1;
            // It gets what this document leaves, as both are one in the end.
            let own = self.limits;
            let left = Limits {
                max_expanded_bytes: self.package.remaining(),
                max_xml_depth: own.max_xml_depth.saturating_sub(node.ancestors().count()),
                ..own.clone()
            };
            let accept = self.ctx.accept_changes;
            let result = Package::open(&data, &left).and_then(|mut package| {
                let result = read_document(&mut package, accept, &mut self.embedded_left);
                self.package
                    .spend(left.max_expanded_bytes - package.remaining());
                result
            });
            match result {
                Ok((document, diagnostics)) => {
                    self.ctx.diagnostics.extend(diagnostics);
                    self.join(document, out);
                }
                Err(error @ Error::InvalidDocument { .. }) => damaged_part(error, &mut self.ctx)?,
                Err(Error::LimitExceeded { limit, max }) => {
                    let max = match limit {
                        "max_expanded_bytes" => own.max_expanded_bytes,
                        "max_xml_depth" => own.max_xml_depth as u64,
                        _ => max,
                    };
                    return Err(Error::LimitExceeded { limit, max });
                }
                Err(error) => self.ctx.unsupported(
                    "docx.alt-chunk",
                    format!("an embedded document was dropped: {error}"),
                ),
            }
            return Ok(());
        }
        let text = match String::from_utf8(data) {
            Ok(text) => text,
            // The other encoding of such files in practice, or nearly.
            Err(error) => error.into_bytes().into_iter().map(char::from).collect(),
        };
        let text = text.trim_start_matches('\u{FEFF}');
        let start = text.trim_start();
        let is_page = start.starts_with('<');
        let start = start.get(..5).unwrap_or_default();
        if start == "{\\rtf" || start.eq_ignore_ascii_case("MIME-") || text.contains('\0') {
            self.ctx.unsupported(
                "docx.alt-chunk",
                "an embedded document that is neither DOCX, HTML nor text was dropped",
            );
            return Ok(());
        }
        let lines = match is_page {
            true => {
                self.ctx.approximated(
                    "docx.alt-chunk-html",
                    "the text of an embedded web page has no formatting",
                );
                page_text(text)
            }
            false => text.lines().map(str::to_owned).collect(),
        };
        out.extend(lines.into_iter().map(|line| {
            let line = line.replace(|c: char| c.is_control(), " ");
            plain_paragraph(Inline::Text(line))
        }));
        Ok(())
    }

    /// Adds the text of a document, with its references adapted.
    fn join(&mut self, mut document: WordDocument, out: &mut Vec<Block>) {
        let mut ids = |old: Vec<u32>| -> HashMap<u32, u32> {
            let mut old = old;
            old.sort_unstable();
            let new = old.into_iter().map(|id| (id, self.definitions.next_id()));
            new.collect()
        };
        let mut map = Map {
            lists: ids(document.lists.keys().copied().collect()),
            bullets: ids(document.bullets.keys().copied().collect()),
            notes: self.notes.len(),
            authors: Vec::new(),
        };
        let kinds: HashMap<_, _> = {
            let kinds = document.lists.values().map(|list| list.abstract_id);
            ids(kinds
                .collect::<std::collections::HashSet<_>>()
                .into_iter()
                .collect())
        };
        let authors = document.change_authors.iter();
        map.authors = authors.map(|name| self.changes.author(name)).collect();

        let lists = std::mem::take(&mut document.lists).into_iter();
        let lists = lists.filter_map(|(id, mut list)| {
            list.abstract_id = kinds.get(&list.abstract_id).copied().unwrap_or(0);
            for level in &mut list.levels {
                level.picture = level.picture.and_then(|id| map.bullets.get(&id).copied());
            }
            Some((*map.lists.get(&id)?, list))
        });
        document.lists = lists.collect();
        let bullets = std::mem::take(&mut document.bullets).into_iter();
        let bullets = bullets.filter_map(|(id, picture)| Some((*map.bullets.get(&id)?, picture)));
        document.bullets = bullets.collect();
        for style in document.styles.by_id.values_mut() {
            map.props(&mut style.paragraph);
        }
        for mut note in std::mem::take(&mut document.notes) {
            map.blocks(&mut note.blocks);
            self.notes.push(note);
        }
        let sections = std::mem::take(&mut document.sections);
        if sections.len() > 1 {
            self.ctx.approximated(
                "docx.alt-chunk-section",
                "the sections of an embedded document have the page of the text around them",
            );
        }
        for (i, mut section) in sections.into_iter().enumerate() {
            if i > 0 && section.start != SectionStart::Continuous {
                out.push(plain_paragraph(Inline::Break(BreakKind::Page)));
            }
            map.blocks(&mut section.blocks);
            out.append(&mut section.blocks);
        }
        self.definitions.parts.push(document);
    }
}

fn plain_paragraph(item: Inline) -> Block {
    Block::Paragraph(Paragraph {
        runs: vec![Run {
            content: vec![item],
            ..Default::default()
        }],
        ..Default::default()
    })
}

/// New identifiers for those of an embedded document.
struct Map {
    lists: HashMap<u32, u32>,
    bullets: HashMap<u32, u32>,
    /// Number of notes before those of the document.
    notes: usize,
    authors: Vec<usize>,
}

impl Map {
    fn props(&self, props: &mut ParagraphProps) {
        // Zero stands for no list, and stays.
        if let Some(id) = props.numbering.num_id.filter(|id| *id != 0) {
            props.numbering.num_id = Some(self.lists.get(&id).copied().unwrap_or(0));
        }
    }

    fn change(&self, change: &mut Change) {
        change.author = self.authors.get(change.author).copied().unwrap_or(0);
    }

    fn blocks(&self, blocks: &mut [Block]) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    self.props(&mut paragraph.props);
                    paragraph
                        .mark_change
                        .iter_mut()
                        .for_each(|c| self.change(c));
                    self.runs(&mut paragraph.runs);
                }
                Block::Table(table) => {
                    let cells = table.rows.iter_mut().flat_map(|row| &mut row.cells);
                    cells.for_each(|cell| self.blocks(&mut cell.blocks));
                }
                Block::Frame(frame) => self.blocks(&mut frame.blocks),
            }
        }
    }

    fn runs(&self, runs: &mut [Run]) {
        for run in runs {
            run.changes.iter_mut().for_each(|c| self.change(c));
            for item in &mut run.content {
                match item {
                    Inline::Note(note) | Inline::Field(FieldKind::Note { note, .. }) => {
                        *note += self.notes;
                    }
                    Inline::Drawing(drawing) => self.drawing(Arc::make_mut(drawing)),
                    Inline::Ruby(ruby) => {
                        let ruby = Arc::make_mut(ruby);
                        self.runs(&mut ruby.base);
                        self.runs(&mut ruby.text);
                    }
                    _ => {}
                }
            }
        }
    }

    fn drawing(&self, drawing: &mut Drawing) {
        match &mut drawing.content {
            DrawingContent::Shape(shape) => {
                if let Some(text) = &mut shape.text {
                    self.blocks(Arc::make_mut(&mut text.blocks));
                }
            }
            DrawingContent::Group(items) => {
                items
                    .iter_mut()
                    .for_each(|item| self.drawing(&mut item.drawing));
            }
            _ => {}
        }
    }
}

/// The paragraphs of a web page.
fn page_text(page: &str) -> Vec<String> {
    /// Elements inside a line.
    const INLINE: [&str; 21] = [
        "a", "abbr", "b", "big", "cite", "code", "em", "font", "i", "img", "kbd", "label", "mark",
        "q", "s", "small", "span", "strong", "sub", "sup", "u",
    ];
    /// Elements whose content is not text.
    const HIDDEN: [&str; 4] = ["head", "script", "style", "template"];
    let mut lines = vec![String::new()];
    let mut rest = page;
    while let Some(start) = rest.find('<') {
        add_text(&rest[..start], &mut lines);
        rest = &rest[start..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, rest)| rest);
            continue;
        }
        let Some(end) = rest.find('>') else {
            rest = "";
            break;
        };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let name = tag.trim_start_matches('/');
        let name = name.split(|c: char| !c.is_ascii_alphanumeric()).next();
        let name = name.unwrap_or_default().to_ascii_lowercase();
        if HIDDEN.contains(&name.as_str()) && !tag.starts_with('/') && !tag.ends_with('/') {
            let closing = rest.match_indices("</").find(|(at, _)| {
                let after = &rest.as_bytes()[at + 2..];
                let after = after.get(..name.len());
                after.is_some_and(|after| after.eq_ignore_ascii_case(name.as_bytes()))
            });
            rest = closing.map_or("", |(at, _)| &rest[at..]);
        } else if !INLINE.contains(&name.as_str()) && !name.is_empty() {
            lines.push(String::new());
        }
    }
    add_text(rest, &mut lines);
    let lines = lines.iter().map(|line| line.trim());
    lines
        .filter(|line| !line.is_empty())
        .map(entities)
        .collect()
}

/// Adds text to the last line, with single spaces.
fn add_text(text: &str, lines: &mut [String]) {
    let Some(line) = lines.last_mut() else {
        return;
    };
    for c in text.chars() {
        match c.is_ascii_whitespace() {
            true if line.is_empty() || line.ends_with(' ') => {}
            true => line.push(' '),
            false => line.push(c),
        }
    }
}

/// Replaces the character references of HTML that occur in ordinary text.
fn entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let c = end.and_then(|end| match &rest[1..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{A0}'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "euro" => Some('€'),
            "copy" => Some('©'),
            code => {
                let code = code.strip_prefix('#')?;
                let code = match code.strip_prefix(['x', 'X']) {
                    Some(code) => u32::from_str_radix(code, 16),
                    None => code.parse(),
                };
                char::from_u32(code.ok()?)
            }
        });
        match (c, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_text_keeps_lines_and_characters() {
        let page = "<!DOCTYPE html><html><head><title>No</title></head><body>\n<!-- <p>no</p> -->\
            <h1>One &amp;  <b>two</b></h1><script>if (a < b) {}</script><p>caf&#233; &#xE9;\n x</p>\
            <ul><li>a &unknown; b<li>c</ul>tail";
        let lines = ["One & two", "café é x", "a &unknown; b", "c", "tail"];
        assert_eq!(page_text(page), lines);
        for damaged in [
            "<",
            "a<b",
            "<!--",
            "<script>x",
            "&",
            "&#x110000;",
            "é<é>é&é;",
        ] {
            page_text(damaged);
        }
    }
}
