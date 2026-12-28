//! Turns a part of a Word file into one text that Scribra can fill.
//!
//! The text is the XML of the part with `{{ … }}` at places where the result is XML again,
//! whatever is repeated or left out. Word divides text into pieces as it likes, so tags are
//! looked for in the text of whole paragraphs.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;

use foliarch_core::TemplateProblem;
use roxmltree::{Attribute, Node, NodeId};
use scribra::syntax::ast::{ExprKind, Stmt, StmtKind};

use super::{GAP, MARKS, is_math, is_word};
use crate::scan::{codes, end_of_code};

/// Letters of a paragraph that a message shows.
const MAX_CONTEXT: usize = 60;

/// Where a tag is, for messages.
struct Place {
    /// Number of the paragraph, counted from 1.
    paragraph: usize,
    /// Its first letter in the paragraph, counted from 1.
    column: usize,
    /// The text around it.
    context: String,
}

/// A part of a file as a template.
#[derive(Default)]
pub(super) struct Composed {
    pub text: String,
    /// Where each tag starts in the text, and its place in the file.
    pieces: Vec<(usize, Place)>,
}

impl Composed {
    /// Tells what is wrong at a place in the text.
    pub fn problem(&self, file: &str, at: usize, code: &str, message: &str) -> TemplateProblem {
        let next = self.pieces.partition_point(|(start, _)| *start <= at);
        let Some((start, place)) = self.pieces.get(next.saturating_sub(1)) else {
            return problem(file, None, 0, code, message);
        };
        let inside = self.text.get(*start..at).unwrap_or_default();
        problem(file, Some(place), inside.chars().count(), code, message)
    }
}

fn problem(
    file: &str,
    place: Option<&Place>,
    inside: usize,
    code: &str,
    message: &str,
) -> TemplateProblem {
    TemplateProblem {
        file: file.to_owned(),
        line: place.map_or(1, |place| place.paragraph),
        column: place.map_or(1, |place| place.column + inside),
        code: code.to_owned(),
        message: match place {
            Some(place) => format!("{message}, in the paragraph `{}`", place.context),
            None => message.to_owned(),
        },
    }
}

/// What a tag does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// Writes something.
    Value,
    /// Writes nothing, such as `total = 0`.
    Silent,
    /// Starts what is repeated or can be left out.
    Open,
    /// `else` or `when`.
    Middle,
    End,
}

/// What the cells of a row have. One with nothing but a whole block stays, as it repeats or
/// leaves out itself: lines to fill in by hand.
#[derive(Default)]
struct Row {
    has_content: bool,
    has_tags: bool,
    has_block: bool,
    /// Blocks that started in the row and have not ended.
    open: usize,
    /// Whether a block ends in it that started before.
    ends_other: bool,
}

/// What a block repeats or leaves out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    /// Part of a paragraph.
    Runs,
    /// Paragraphs or rows; this is the one with the tag.
    Unit(NodeId),
}

struct Tag {
    /// Index of the paragraph, and the tag in its text.
    paragraph: usize,
    range: Range<usize>,
    code: String,
    kind: Kind,
    /// Index of the piece of text in which it starts.
    leaf: usize,
    level: Option<Level>,
}

/// A piece of the text of a paragraph.
struct Leaf<'a, 'x> {
    node: Node<'a, 'x>,
    start: usize,
    end: usize,
    /// Whether it has letters, and is not a tab or the end of a line.
    is_text: bool,
}

struct Paragraph<'a, 'x> {
    node: Node<'a, 'x>,
    text: String,
    leaves: Vec<Leaf<'a, 'x>>,
    /// What shows and is no text, such as pictures.
    content: Vec<NodeId>,
    tags: Vec<usize>,
}

/// What stands in the text instead of a range of the source.
struct Edit {
    range: Range<usize>,
    /// Order of the edits at one place.
    order: u8,
    out: Vec<Piece>,
}

enum Piece {
    /// XML that is ready.
    Xml(String),
    /// A tag of a paragraph.
    Tag(usize),
    /// Code that belongs to the text of an attribute.
    Code(String, Place),
}

/// What composing needs besides the part.
pub(super) struct Surroundings<'s> {
    pub engine: &'s scribra::Engine,
    /// Name of the file and the part for messages.
    pub file: &'s str,
    /// Addresses of links by their identifiers.
    pub links: &'s HashMap<String, String>,
}

/// Composes a part. Without tags or comments it can stay as it is, and the result is none.
pub(super) fn compose(
    source: &str,
    root: Node,
    around: &Surroundings,
    problems: &mut Vec<TemplateProblem>,
) -> Option<Composed> {
    let mut composer = Composer {
        source,
        around,
        problems,
        paragraphs: Vec::new(),
        tags: Vec::new(),
        edits: Vec::new(),
        removed: HashSet::new(),
    };
    let before = composer.problems.len();
    composer.read(root);
    composer.tags();
    composer.blocks(root);
    if composer.problems.len() > before {
        return None;
    }
    composer.remove();
    composer.check_units();
    composer.write_tags();
    composer.attributes(root);
    composer.properties(root);
    if composer.problems.len() > before || composer.edits.is_empty() {
        return None;
    }
    Some(composer.finish())
}

struct Composer<'s, 'a, 'x> {
    source: &'s str,
    around: &'s Surroundings<'s>,
    problems: &'s mut Vec<TemplateProblem>,
    paragraphs: Vec<Paragraph<'a, 'x>>,
    /// In the order of the document.
    tags: Vec<Tag>,
    edits: Vec<Edit>,
    /// Paragraphs and rows that have nothing but tags.
    removed: HashSet<NodeId>,
}

impl<'a, 'x> Composer<'_, 'a, 'x> {
    /// Collects the text of the paragraphs.
    fn read(&mut self, root: Node<'a, 'x>) {
        for node in root.descendants().filter(|n| is_word(*n, "p")) {
            let mut own = Paragraph {
                node,
                text: String::new(),
                leaves: Vec::new(),
                content: Vec::new(),
                tags: Vec::new(),
            };
            let mut next = node.first_child();
            while let Some(child) = next {
                let goes_inside = !is_word(child, "p") && own.read(child);
                next = goes_inside.then(|| child.first_child()).flatten();
                let mut at = child;
                while next.is_none() && at != node {
                    next = at.next_sibling();
                    match at.parent() {
                        Some(parent) => at = parent,
                        None => break,
                    }
                }
            }
            self.paragraphs.push(own);
        }
    }

    fn place(&self, paragraph: usize, at: usize) -> Place {
        let text = &self.paragraphs[paragraph].text;
        let mut context: String = text.trim().chars().take(MAX_CONTEXT).collect();
        if context.len() < text.trim().len() {
            context.push('…');
        }
        Place {
            paragraph: paragraph + 1,
            column: text[..at].chars().count() + 1,
            context,
        }
    }

    fn report(&mut self, tag: usize, code: &str, message: &str) {
        let own = &self.tags[tag];
        let place = self.place(own.paragraph, own.range.start);
        let problem = problem(self.around.file, Some(&place), 0, code, message);
        self.problems.push(problem);
    }

    /// Finds the tags and what they do.
    fn tags(&mut self) {
        let mut found = Vec::new();
        for (index, own) in self.paragraphs.iter().enumerate() {
            let mut at = 0;
            while let Some(start) = own.text[at..].find("{{").map(|start| at + start) {
                let end = end_of_code(&own.text, start);
                if !own.text[start + 2..end].ends_with("}}") {
                    let place = self.place(index, start);
                    self.problems.push(problem(
                        self.around.file,
                        Some(&place),
                        0,
                        "template.tag",
                        "`{{` has no `}}` in its paragraph",
                    ));
                    break;
                }
                let leaf = own.leaves.partition_point(|leaf| leaf.end <= start);
                found.push((own.leaves[leaf].node.id().get(), start, end, index, leaf));
                at = end;
            }
        }
        // A text box is inside of a paragraph, and so are its tags.
        found.sort_unstable();
        for (_, start, end, paragraph, leaf) in found {
            let code = straight(&self.paragraphs[paragraph].text[start..end]);
            let kind = kind(self.around.engine, &code);
            let is_broken = kind.is_err();
            self.paragraphs[paragraph].tags.push(self.tags.len());
            self.tags.push(Tag {
                paragraph,
                range: start..end,
                code,
                kind: *kind.as_ref().unwrap_or(&Kind::Value),
                leaf,
                level: None,
            });
            if let (true, Err(Wrong { at, code, message })) = (is_broken, kind) {
                let place = self.place(paragraph, start);
                let own = problem(self.around.file, Some(&place), at, &code, &message);
                self.problems.push(own);
            }
        }
    }

    /// Finds what belongs together, and what it repeats or leaves out.
    fn blocks(&mut self, root: Node<'a, 'x>) {
        let mut open: Vec<Vec<usize>> = Vec::new();
        let mut blocks = Vec::new();
        for index in 0..self.tags.len() {
            match self.tags[index].kind {
                Kind::Open => open.push(vec![index]),
                Kind::Middle => match open.last_mut() {
                    Some(block) => block.push(index),
                    None => {
                        let message = "nothing before it is open to which this could belong";
                        self.report(index, "template.block", message);
                    }
                },
                Kind::End => match open.pop() {
                    Some(mut block) => {
                        block.push(index);
                        blocks.push(block);
                    }
                    None => self.report(
                        index,
                        "template.block",
                        "this `end` has nothing that it could end",
                    ),
                },
                Kind::Value | Kind::Silent => {}
            }
        }
        for block in open {
            self.report(block[0], "template.block", "this has no `end`");
        }
        let is_note =
            |n: &Node| is_word(*n, "footnoteReference") || is_word(*n, "endnoteReference");
        let notes = root.descendants().filter(is_note);
        let notes: Vec<usize> = notes.map(|n| n.range().start).collect();
        // Outer ones first.
        blocks.sort_unstable_by_key(|block| block[0]);
        for block in blocks {
            let Some(levels) = self.levels(&block) else {
                continue;
            };
            for (tag, level) in block.iter().zip(levels) {
                self.tags[*tag].level = Some(level);
            }
            let edge = |tag: usize, is_end: bool| {
                let own = &self.tags[tag];
                let leaf = self.paragraphs[own.paragraph].leaves[own.leaf].node;
                let node = match own.level {
                    Some(Level::Unit(id)) => leaf.document().get_node(id),
                    _ => Some(leaf),
                };
                let range = node.unwrap_or(leaf).range();
                if is_end { range.end } else { range.start }
            };
            let range = edge(block[0], false)..edge(block[block.len() - 1], true);
            let is_loop = matches!(control(&self.tags[block[0]].code), "for" | "while");
            if is_loop && notes.iter().any(|note| range.contains(note)) {
                let message = "a footnote or endnote cannot be inside of what is repeated";
                self.report(block[0], "template.place", message);
            }
        }
    }

    /// What the tags of a block repeat or leave out.
    fn levels(&mut self, block: &[usize]) -> Option<Vec<Level>> {
        let nodes: Vec<_> = block
            .iter()
            .map(|tag| self.paragraphs[self.tags[*tag].paragraph].node)
            .collect();
        if nodes.iter().all(|node| *node == nodes[0]) {
            if self.covers(block) {
                return Some(vec![Level::Unit(nodes[0].id()); block.len()]);
            }
            let holder = |tag: &usize| {
                let own = &self.tags[*tag];
                let run = self.paragraphs[own.paragraph].leaves[own.leaf]
                    .node
                    .parent()?;
                Some(run.parent()?.id())
            };
            let first = holder(&block[0]);
            if let Some(other) = block.iter().find(|tag| holder(tag) != first) {
                let message = "one of its tags is inside of a link or a similar element, and the \
                               others are not";
                self.report(*other, "template.block", message);
                return None;
            }
            return Some(vec![Level::Runs; block.len()]);
        }
        let mut shared = nodes[0].ancestors().skip(1);
        let shared = shared.find(|own| {
            let own = own.id();
            nodes
                .iter()
                .all(|node| node.ancestors().skip(1).any(|n| n.id() == own))
        })?;
        let unit = |node: &Node<'a, 'x>| {
            let below = |n: &Node| n.parent().is_some_and(|parent| parent.id() == shared.id());
            node.ancestors().find(below)
        };
        let mut units: Vec<_> = nodes.iter().filter_map(unit).collect();
        let is_cell = |n: &Node| is_word(*n, "tc");
        let is_row = |n: &Node| is_word(*n, "tr");
        if units.iter().any(|n| is_cell(n) || is_row(&shared)) {
            // Cells belong to a row, and rows are repeated.
            let row = shared.ancestors().find(is_row)?;
            units = vec![row; block.len()];
        }
        let is_paragraph = |n: &Node| is_word(*n, "p");
        if units.iter().all(is_paragraph) || units.iter().all(is_row) {
            return Some(units.iter().map(|n| Level::Unit(n.id())).collect());
        }
        let message = "this and its `end` have to be in the same text, the same cell or rows of the \
                       same table; one is in a table, a text box or a form field, and the other is \
                       not";
        self.report(block[0], "template.block", message);
        None
    }

    /// Whether a lone `if` is all that a paragraph has, which goes with it.
    fn covers(&self, block: &[usize]) -> bool {
        let [first, last] = block else { return false };
        let [first_tag, last_tag] = [&self.tags[*first], &self.tags[*last]];
        let own = &self.paragraphs[first_tag.paragraph];
        let [from, to] = [first_tag, last_tag].map(|tag| own.leaves[tag.leaf].node.id().get());
        let is_outside = |tag: &&usize| **tag < *first || **tag > *last;
        let is_unit = |tag: &usize| matches!(self.tags[*tag].level, Some(Level::Unit(_)));
        let mut outside = own.text[..first_tag.range.start].to_owned();
        outside.push_str(&own.text[last_tag.range.end..]);
        for tag in own.tags.iter().filter(is_outside) {
            outside = outside.replacen(&own.text[self.tags[*tag].range.clone()], "", 1);
        }
        word(&first_tag.code) == "if"
            && outside.trim().is_empty()
            && own.tags.iter().filter(is_outside).all(is_unit)
            && own
                .content
                .iter()
                .all(|node| (from..=to).contains(&node.get()))
            && !has_section(own.node)
    }

    /// Finds the paragraphs and rows that have nothing but tags that write nothing.
    fn remove(&mut self) {
        let is_silent = |own: &Paragraph| {
            let mut rest = String::new();
            let mut at = 0;
            for tag in &own.tags {
                rest.push_str(&own.text[at..self.tags[*tag].range.start]);
                at = self.tags[*tag].range.end;
            }
            rest.push_str(&own.text[at..]);
            let is_value = |tag: &usize| self.tags[*tag].kind == Kind::Value;
            rest.trim().is_empty() && own.content.is_empty() && !own.tags.iter().any(is_value)
        };
        let mut rows: HashMap<NodeId, Row> = HashMap::new();
        let mut removed = HashSet::new();
        for own in &self.paragraphs {
            let is_silent = is_silent(own);
            // A cell keeps its last paragraph with its height.
            let is_block = |n: &Node| ["p", "tbl", "sdt"].iter().any(|name| is_word(*n, name));
            let is_alone = own.node.parent_element().is_some_and(|parent| {
                is_word(parent, "tc") && parent.children().filter(is_block).count() == 1
            });
            if is_silent && !own.tags.is_empty() && !is_alone && !has_section(own.node) {
                removed.insert(own.node.id());
            }
            for row in own.node.ancestors().filter(|n| is_word(*n, "tr")) {
                let row = rows.entry(row.id()).or_default();
                row.has_content |= !is_silent;
                row.has_tags |= !own.tags.is_empty();
                for tag in &own.tags {
                    match self.tags[*tag].kind {
                        Kind::Open => (row.open, row.has_block) = (row.open + 1, true),
                        Kind::End if row.open == 0 => row.ends_other = true,
                        Kind::End => row.open -= 1,
                        _ => {}
                    }
                }
            }
        }
        let rows = rows.into_iter().filter(|(_, row)| {
            let is_whole = row.has_block && row.open == 0 && !row.ends_other;
            row.has_tags && !row.has_content && !is_whole
        });
        removed.extend(rows.map(|(id, _)| id));
        self.removed = removed;
    }

    /// Whether nothing stays of the paragraph or row that a tag repeats or leaves out, or of
    /// the one with the tag.
    fn is_removed(&self, tag: usize) -> bool {
        let own = &self.tags[tag];
        let paragraph = self.paragraphs[own.paragraph].node;
        let unit = match own.level {
            Some(Level::Unit(unit)) => unit,
            _ => paragraph.id(),
        };
        let mut above = paragraph.ancestors().skip_while(|n| n.id() != unit);
        above.any(|n| self.removed.contains(&n.id()))
    }

    /// Looks for tags that are in the middle of what they repeat or leave out.
    fn check_units(&mut self) {
        let mut wrong = Vec::new();
        // Units with a tag that ends something.
        let mut ended = HashSet::new();
        for (index, own) in self.tags.iter().enumerate() {
            let Some(Level::Unit(unit)) = own.level else {
                continue;
            };
            if self.is_removed(index) {
                continue;
            }
            let paragraph = &self.paragraphs[own.paragraph];
            let is_paragraph = paragraph.node.id() == unit;
            match own.kind {
                Kind::Middle => {
                    let message = "this has to be alone in its paragraph or its row";
                    wrong.push((index, message));
                }
                Kind::Open if ended.contains(&unit) => {
                    let message = "something else ends in the same paragraph or row; put one of the \
                                   two in its own";
                    wrong.push((index, message));
                }
                Kind::Open if is_paragraph && self.shows(paragraph, 0..own.range.start) => {
                    let message = "this repeats or leaves out whole paragraphs, so no text can be \
                                   before it; put it in its own paragraph";
                    wrong.push((index, message));
                }
                Kind::End => {
                    let after = own.range.end..paragraph.text.len();
                    if is_paragraph && self.shows(paragraph, after) {
                        let message = "this ends whole paragraphs, so no text can be after it; put \
                                       it in its own paragraph";
                        wrong.push((index, message));
                    }
                    ended.insert(unit);
                }
                _ => {}
            }
        }
        for (tag, message) in wrong {
            self.report(tag, "template.block", message);
        }
    }

    /// Whether a part of a paragraph has text besides tags of whole paragraphs.
    fn shows(&self, own: &Paragraph, range: Range<usize>) -> bool {
        let mut at = range.start;
        for tag in &own.tags {
            let tag = &self.tags[*tag];
            if tag.range.start < range.start || tag.range.end > range.end {
                continue;
            }
            if !own.text[at..tag.range.start].trim().is_empty()
                || !matches!(tag.level, Some(Level::Unit(_)))
            {
                return true;
            }
            at = tag.range.end;
        }
        !own.text[at..range.end].trim().is_empty()
    }

    /// Puts the tags of the text where they belong.
    fn write_tags(&mut self) {
        let mut edits = Vec::new();
        for (index, own) in self.tags.iter().enumerate() {
            let Some(Level::Unit(unit)) = own.level else {
                continue;
            };
            if self.is_removed(index) {
                continue;
            }
            let node = self.paragraphs[own.paragraph].node.document();
            let Some(range) = node.get_node(unit).map(|n| n.range()) else {
                continue;
            };
            let (at, order) = match own.kind {
                Kind::End => (range.end, 0),
                _ => (range.start, 1),
            };
            edits.push(Edit {
                range: at..at,
                order,
                out: vec![Piece::Tag(index)],
            });
        }
        for unit in &self.removed {
            let Some(first) = self.paragraphs.first() else {
                continue;
            };
            let Some(node) = first.node.document().get_node(*unit) else {
                continue;
            };
            let is_inside = |tag: &usize| {
                let paragraph = self.paragraphs[self.tags[*tag].paragraph].node;
                paragraph.ancestors().any(|n| n.id() == *unit)
            };
            let mut out = vec![Piece::Xml(GAP.into())];
            // Only rows can have more than their own tags, and they have few.
            let all = match is_word(node, "p") {
                true => {
                    let own = self
                        .paragraphs
                        .binary_search_by_key(&unit.get(), |own| own.node.id().get());
                    own.map_or(Vec::new(), |own| self.paragraphs[own].tags.clone())
                }
                false => {
                    let range = node.range();
                    let start = |tag: &Tag| {
                        let own = &self.paragraphs[tag.paragraph];
                        own.leaves[tag.leaf].node.range().start
                    };
                    let first = self.tags.partition_point(|tag| start(tag) < range.start);
                    let end = self.tags.partition_point(|tag| start(tag) < range.end);
                    (first..end).filter(is_inside).collect()
                }
            };
            let is_own = |tag: &usize| match self.tags[*tag].level {
                Some(Level::Unit(own)) => !is_word(node, "p") || own == *unit,
                _ => true,
            };
            out.extend(all.into_iter().filter(is_own).map(Piece::Tag));
            edits.push(Edit {
                range: node.range(),
                order: 2,
                out,
            });
        }
        for own in &self.paragraphs {
            for (index, leaf) in own.leaves.iter().enumerate() {
                edits.extend(self.leaf(own, index, leaf));
            }
        }
        self.edits = edits;
    }

    /// Writes a piece of text with the tags that start in it.
    fn leaf(&self, own: &Paragraph, index: usize, leaf: &Leaf) -> Option<Edit> {
        let is_here = |tag: &&usize| {
            let range = &self.tags[**tag].range;
            range.start < leaf.end && range.end > leaf.start
        };
        let tags: Vec<usize> = own.tags.iter().filter(is_here).copied().collect();
        let range = leaf.node.range();
        if !leaf.is_text {
            return (!tags.is_empty()).then(|| Edit {
                range,
                order: 2,
                out: Vec::new(),
            });
        }
        let text = &own.text[leaf.start..leaf.end];
        // Ends of lines in the result are those of values.
        if tags.is_empty() && !text.contains(['\n', '\t']) {
            return None;
        }
        let name = self.name(leaf.node);
        let start = format!("<{name} xml:space=\"preserve\">");
        let mut out = vec![Piece::Xml(start.clone())];
        let mut at = leaf.start;
        let literal = |range: Range<usize>| {
            let text = own.text.get(range).unwrap_or_default();
            Piece::Xml(escaped(&text.replace(['\n', '\t'], " ")))
        };
        for tag in tags {
            let own = &self.tags[tag];
            out.push(literal(at..own.range.start));
            at = own.range.end.min(leaf.end);
            if own.leaf != index || matches!(own.level, Some(Level::Unit(_))) {
                continue;
            }
            match own.level.and_then(|_| leaf.node.parent()) {
                // The run ends before the tag, and one like it starts after it.
                Some(run) => {
                    out.push(Piece::Xml(format!("</{name}></{}>", self.name(run))));
                    out.push(Piece::Tag(tag));
                    out.push(Piece::Xml(format!("{}{start}", self.start_of_run(run))));
                }
                None => out.push(Piece::Tag(tag)),
            }
        }
        out.push(literal(at..leaf.end));
        out.push(Piece::Xml(format!("</{name}>")));
        Some(Edit {
            range,
            order: 2,
            out,
        })
    }

    /// The name of an element with its prefix, as the source has it.
    fn name(&self, node: Node) -> &str {
        let start = node.range().start + 1;
        let is_end = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>');
        let rest = &self.source[start..];
        &rest[..rest.find(is_end).unwrap_or(rest.len())]
    }

    /// The start of a run with its properties.
    fn start_of_run(&self, run: Node) -> String {
        let mut out = format!("<{}>", self.name(run));
        for own in run.children().filter(|n| n.tag_name().name() == "rPr") {
            out.push_str(&protected(&self.source[own.range()]));
        }
        out
    }

    /// Reads tags outside of the text: descriptions of pictures and addresses of links.
    /// Comments are for those who write the template, and go.
    fn attributes(&mut self, root: Node<'a, 'x>) {
        let mut paragraph = 0;
        for node in root.descendants().filter(Node::is_element) {
            if is_word(node, "p") {
                paragraph += 1;
            }
            let name = node.tag_name().name();
            let line = paragraph.max(1);
            match name {
                "docPr" | "cNvPr" => self.drawing(node, line),
                "commentRangeStart" | "commentRangeEnd" | "commentReference" => {
                    self.edits.push(Edit {
                        range: node.range(),
                        order: 2,
                        out: Vec::new(),
                    });
                }
                "hyperlink" | "hlinkClick" => self.link(node, line),
                "instrText" | "fldSimple" => {
                    let is_code = |text: &str| !codes_of(text).is_empty();
                    let text = node.text().filter(|_| name == "instrText");
                    let instruction = node.attributes().find(|own| own.name() == "instr");
                    if text.is_some_and(is_code)
                        || instruction.is_some_and(|own| is_code(own.value()))
                    {
                        let message = "a field of Word cannot have `{{ … }}`; put it in the text, or \
                                       in the address of a link";
                        self.report_at(line, text.unwrap_or_default(), message);
                    }
                }
                _ => {}
            }
        }
    }

    /// Fills the texts of a part that is no text of Word, such as the title of the document.
    fn properties(&mut self, root: Node) {
        let first = root.first_element_child();
        if first.is_some_and(|n| n.tag_name().name() != "coreProperties") {
            return;
        }
        for node in root.descendants().filter(Node::is_text) {
            let text = node.text().unwrap_or_default();
            if !codes_of(text).is_empty() {
                let out = self.values(text, 1);
                self.edits.push(Edit {
                    range: node.range(),
                    order: 2,
                    out,
                });
            }
        }
    }

    fn report_at(&mut self, paragraph: usize, context: &str, message: &str) {
        let place = place_of(paragraph, context);
        let own = problem(self.around.file, Some(&place), 0, "template.place", message);
        self.problems.push(own);
    }

    /// The text of an attribute with its tags, each of which writes a value.
    fn values(&mut self, text: &str, paragraph: usize) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut at = 0;
        for range in codes_of(text) {
            let code = straight(&text[range.clone()]);
            out.push(Piece::Xml(escaped(&text[at..range.start])));
            at = range.end;
            let place = place_of(paragraph, text);
            match kind(self.around.engine, &code) {
                Ok(Kind::Value | Kind::Silent) => out.push(Piece::Code(code, place)),
                Ok(_) => {
                    self.report_at(paragraph, text, "only values can stand here, and no blocks");
                }
                Err(Wrong { at, code, message }) => {
                    let own = problem(self.around.file, Some(&place), at, &code, &message);
                    self.problems.push(own);
                }
            }
        }
        out.push(Piece::Xml(escaped(&text[at..])));
        out
    }

    fn replace(&mut self, attribute: &Attribute, out: Vec<Piece>) {
        self.edits.push(Edit {
            range: attribute.range_value(),
            order: 2,
            out,
        });
    }

    /// A link whose address has tags gets an address of its own each time.
    fn link(&mut self, node: Node<'a, 'x>, paragraph: usize) {
        let around = self.around;
        let found = node.attributes().find_map(|own| {
            let is_id = own.name() == "id" && own.namespace().is_some();
            let target = around.links.get(own.value()).filter(|_| is_id)?;
            Some((own, link_text(target)?))
        });
        if let Some((attribute, target)) = found {
            let mut out = vec![Piece::Xml(format!("{}link:", MARKS[0]))];
            out.extend(self.values(&target, paragraph));
            out.push(Piece::Xml(MARKS[1].into()));
            self.replace(&attribute, out);
        }
    }

    /// Fills the description of a drawing. If it starts with `{{ image … }}`, `{{ qr … }}` or
    /// `{{ barcode … }}`, the picture is a sample for another one.
    fn drawing(&mut self, node: Node<'a, 'x>, paragraph: usize) {
        for attribute in node.attributes().filter(|own| own.name() == "title") {
            if !codes_of(attribute.value()).is_empty() {
                let out = self.values(attribute.value(), paragraph);
                self.replace(&attribute, out);
            }
        }
        let Some(attribute) = node.attributes().find(|own| own.name() == "descr") else {
            return;
        };
        let text = attribute.value();
        let ranges = codes_of(text);
        let Some(first) = ranges.first() else { return };
        let code = straight(&text[first.clone()]);
        let inner = code[2..code.len() - 2].trim_matches(['-', '~']).trim();
        let value = match word(&code) {
            "image" => format!("folio_image ({})", inner[5..].trim()),
            "qr" => format!("folio_qr ({})", inner[2..].trim()),
            "barcode" => format!("folio_barcode {}", inner[7..].trim()),
            _ => {
                let out = self.values(text, paragraph);
                self.replace(&attribute, out);
                return;
            }
        };
        // Some programs write the description twice.
        let is_whole = node.tag_name().name() == "docPr";
        let drawing = node.ancestors().find(|n| is_word(*n, "drawing"));
        let is_double = !is_whole
            && drawing.is_some_and(|drawing| {
                let whole = drawing
                    .descendants()
                    .find(|n| n.tag_name().name() == "docPr");
                let text = whole.and_then(|whole| whole.attribute("descr"));
                text.is_some_and(|own| own == text_of(attribute))
            });
        let rest = format!("{}{}", &text[..first.start], &text[first.end..]);
        let description = self.values(rest.trim(), paragraph);
        self.replace(&attribute, description);
        if is_double {
            return;
        }
        let holder = match is_whole {
            true => drawing,
            false => node.ancestors().find(|n| n.tag_name().name() == "pic"),
        };
        let found = holder.and_then(|holder| {
            let mut pictures = holder
                .descendants()
                .filter(|n| n.tag_name().name() == "blip");
            let blip = pictures.next()?;
            let own = blip
                .attributes()
                .find(|own| matches!(own.name(), "embed" | "link"))?;
            Some((holder, blip, own))
        });
        let Some((holder, blip, own)) = found else {
            let message = "this is the description of something else than a picture";
            self.report_at(paragraph, text, message);
            return;
        };
        if let Err(Wrong {
            at: _,
            code,
            message,
        }) = kind(self.around.engine, &format!("{{{{ {value} }}}}"))
        {
            let place = place_of(paragraph, text);
            let own = problem(self.around.file, Some(&place), 0, &code, &message);
            self.problems.push(own);
            return;
        }
        let code = |start: &str, end: &str| {
            Piece::Code(
                format!("{{{{ {start}{value}{end} }}}}"),
                place_of(paragraph, text),
            )
        };
        let range = holder.range();
        for (at, order, piece) in [
            (range.start, 1, code("if (", ")")),
            (
                range.end,
                0,
                Piece::Code("{{ end }}".into(), place_of(paragraph, text)),
            ),
        ] {
            self.edits.push(Edit {
                range: at..at,
                order,
                out: vec![piece],
            });
        }
        let prefix = &self.source[own.range_qname()];
        let prefix = prefix.split_once(':').map_or("r", |(prefix, _)| prefix);
        let start = format!("<{} {prefix}:embed=\"{}picture:", self.name(blip), MARKS[0]);
        self.edits.push(Edit {
            range: blip.range(),
            order: 2,
            out: vec![
                Piece::Xml(start),
                code("", ""),
                Piece::Xml(format!("{}\"/>", MARKS[1])),
            ],
        });
        for own in holder.descendants() {
            let name = own.tag_name().name();
            if name == "srcRect" {
                self.edits.push(Edit {
                    range: own.range(),
                    order: 2,
                    out: Vec::new(),
                });
            }
            let side = |name| own.attributes().find(|own| own.name() == name);
            if !matches!(name, "extent" | "ext") {
                continue;
            }
            let (Some(width), Some(height)) = (side("cx"), side("cy")) else {
                continue;
            };
            let size = [width, height].map(|own| own.value().parse::<u32>().unwrap_or(0));
            for (side, attribute) in [("width", width), ("height", height)] {
                let start = format!("{}{side}:{}:{}:", MARKS[0], size[0], size[1]);
                let out = vec![Piece::Xml(start), code("", ""), Piece::Xml(MARKS[1].into())];
                self.replace(&attribute, out);
            }
        }
    }

    /// Writes the text with all changes.
    fn finish(mut self) -> Composed {
        let mut edits = std::mem::take(&mut self.edits);
        // The order of the tags stays where several are at one place.
        edits.sort_by_key(|edit| (edit.range.start, edit.order));
        let mut out = Composed::default();
        out.text.reserve(self.source.len() + self.source.len() / 8);
        let mut at = 0;
        for edit in edits {
            // It is inside of something that goes.
            if edit.range.start < at {
                continue;
            }
            out.text
                .push_str(&protected(&self.source[at..edit.range.start]));
            at = edit.range.end;
            for piece in edit.out {
                match piece {
                    Piece::Xml(xml) => out.text.push_str(&xml),
                    Piece::Tag(tag) => {
                        let own = &self.tags[tag];
                        let place = self.place(own.paragraph, own.range.start);
                        out.pieces.push((out.text.len(), place));
                        out.text.push_str(&own.code);
                    }
                    Piece::Code(code, place) => {
                        out.pieces.push((out.text.len(), place));
                        out.text.push_str(&code);
                    }
                }
            }
        }
        out.text.push_str(&protected(&self.source[at..]));
        out
    }
}

impl<'a, 'x> Paragraph<'a, 'x> {
    /// Reads a node, and tells whether to go on inside of it.
    fn read(&mut self, node: Node<'a, 'x>) -> bool {
        if !node.is_element() {
            return false;
        }
        let name = node.tag_name().name();
        let start = self.text.len();
        let leaf = |own: &mut Self, is_text| {
            own.leaves.push(Leaf {
                node,
                start,
                end: own.text.len(),
                is_text,
            });
            false
        };
        match name {
            "t" if is_word(node, "t") || is_math(node) => {
                let is_kept = node.attribute((roxmltree::NS_XML_URI, "space")) == Some("preserve");
                for text in node.children().filter_map(|n| n.text()) {
                    self.text.push_str(text);
                }
                if !is_kept {
                    let is_blank = |c: char| c.is_ascii_whitespace();
                    let text = self.text[start..].trim_matches(is_blank).to_owned();
                    self.text.truncate(start);
                    self.text.push_str(&text);
                }
                leaf(self, true)
            }
            "tab" | "br" | "cr" | "noBreakHyphen"
                if is_word(node, name) && node.parent().is_some_and(|n| is_word(n, "r")) =>
            {
                let kind = node.attributes().find(|own| own.name() == "type");
                if kind.is_some_and(|own| own.value() != "textWrapping") {
                    self.content.push(node.id());
                    return false;
                }
                self.text.push(match name {
                    "tab" => '\t',
                    "noBreakHyphen" => '-',
                    _ => '\n',
                });
                leaf(self, false)
            }
            "drawing" | "pict" | "object" | "sym" | "footnoteReference" | "endnoteReference"
            | "fldChar" | "fldSimple" | "ptab" | "oMath" | "AlternateContent" => {
                self.content.push(node.id());
                true
            }
            "pPr" | "rPr" => false,
            _ => true,
        }
    }
}

/// Whether a section of the document ends with a paragraph.
fn has_section(paragraph: Node) -> bool {
    let properties = paragraph.children().find(|n| is_word(*n, "pPr"));
    properties.is_some_and(|own| own.children().any(|n| is_word(n, "sectPr")))
}

fn text_of<'a>(attribute: Attribute<'a, '_>) -> &'a str {
    attribute.value()
}

fn place_of(paragraph: usize, text: &str) -> Place {
    Place {
        paragraph,
        column: 1,
        context: text.chars().take(MAX_CONTEXT).collect(),
    }
}

/// The complete tags of a text.
fn codes_of(text: &str) -> Vec<Range<usize>> {
    let mut all = codes(text, 0..text.len());
    all.retain(|range| range.len() >= 4 && text[range.clone()].ends_with("}}"));
    all
}

/// The address of a link with the signs of its tags, which Word writes as `%7B`.
fn link_text(target: &str) -> Option<String> {
    let mut text = target.replace("%7B", "{").replace("%7b", "{");
    text = text.replace("%7D", "}").replace("%7d", "}");
    let ranges = codes_of(&text);
    for range in ranges.iter().rev() {
        let mut own = text[range.clone()].to_owned();
        for (sign, code) in [(" ", "%20"), ("\"", "%22"), ("|", "%7C"), ("'", "%27")] {
            own = own.replace(code, sign);
        }
        text.replace_range(range.clone(), &own);
    }
    (!ranges.is_empty()).then_some(text)
}

/// Undoes what Word does to quotes and blanks while someone types.
fn straight(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    // The sign that ends a text, and whether it was a curly one.
    let mut quote: Option<(char, bool)> = None;
    let mut is_escaped = false;
    for c in code.chars() {
        let double = matches!(c, '“' | '”' | '„' | '«' | '»');
        let single = matches!(c, '‘' | '’' | '‚');
        out.push(match quote {
            Some((end, true)) if (end == '"' && double) || (end == '\'' && single) => {
                quote = None;
                end
            }
            Some((end, false)) => {
                if c == end && !is_escaped {
                    quote = None;
                }
                is_escaped = c == '\\' && !is_escaped && end != '`';
                c
            }
            Some(_) => c,
            None if double || single => {
                let own = if double { '"' } else { '\'' };
                quote = Some((own, true));
                own
            }
            None if matches!(c, '"' | '\'' | '`') => {
                quote = Some((c, false));
                c
            }
            // Blanks that do not break, and the ends of lines.
            None if c.is_whitespace() => ' ',
            None => c,
        });
    }
    out
}

/// The first word of a tag.
fn word(code: &str) -> &str {
    let inner = code.trim_start_matches('{').trim_start_matches(['-', '~']);
    let inner = inner.trim_start();
    let end = inner.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    &inner[..end.unwrap_or(inner.len())]
}

/// The word that says which block a tag starts, goes on with or ends. Other statements can be
/// before it, as in `{{ total = 0; for line in lines }}`.
fn control(code: &str) -> &str {
    const BLOCKS: [&str; 8] = ["if", "for", "while", "with", "case", "else", "when", "end"];
    let first = word(code);
    let mut quote = None;
    let mut last = None;
    for (at, c) in code.char_indices() {
        match quote {
            Some(own) if own == c => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'' | '`') => quote = Some(c),
            None if c == ';' => last = Some(at + 1),
            None => {}
        }
    }
    let last = last.map(|at| word(&code[at..]));
    last.filter(|own| !BLOCKS.contains(&first) && BLOCKS.contains(own))
        .unwrap_or(first)
}

/// A mistake in a tag, counted from its start.
struct Wrong {
    at: usize,
    code: String,
    message: String,
}

/// Finds out what a tag does.
fn kind(engine: &scribra::Engine, code: &str) -> Result<Kind, Wrong> {
    let refused = |message: String| {
        Err(Wrong {
            at: 0,
            code: "template.tag".into(),
            message,
        })
    };
    let first = control(code);
    match engine.compile(code) {
        Ok(template) => {
            let all = &template.page().body.stmts;
            if all.iter().any(jumps) {
                return refused(
                    "`break`, `continue` and `ret` would end the document in the middle; use `if`"
                        .into(),
                );
            }
            Ok(match all.iter().all(is_silent) {
                true => Kind::Silent,
                false => Kind::Value,
            })
        }
        Err(error) => match first {
            "if" | "for" | "while" | "with" | "case" => Ok(Kind::Open),
            "else" | "when" => Ok(Kind::Middle),
            "end" => Ok(Kind::End),
            "capture" | "wrap" | "tablerow" | "func" => refused(format!(
                "`{first}` cannot go over several tags in a Word document"
            )),
            _ => {
                let own = error.to_diagnostic();
                let at = own.location.map_or(0, |place| place.span.start as usize);
                Err(Wrong {
                    at: code.get(..at).map_or(0, |before| before.chars().count()),
                    code: own.code.to_string(),
                    message: own.message,
                })
            }
        },
    }
}

/// Whether a statement writes nothing.
fn is_silent(own: &Stmt) -> bool {
    match &own.kind {
        StmtKind::Expr(own) => matches!(own.kind, ExprKind::Assign(_)),
        StmtKind::Raw { text, .. } => text.start == text.end,
        StmtKind::Escape(_)
        | StmtKind::Function(_)
        | StmtKind::Import(_)
        | StmtKind::ReadOnly(_)
        | StmtKind::End
        | StmtKind::Nop => true,
        _ => false,
    }
}

/// Whether a statement can leave what is around it.
fn jumps(own: &Stmt) -> bool {
    match &own.kind {
        StmtKind::Break | StmtKind::Continue | StmtKind::Return(_) => true,
        StmtKind::If(own) => {
            own.then.stmts.iter().any(jumps) || own.else_branch.as_deref().is_some_and(jumps)
        }
        StmtKind::Else(own) => own.body.stmts.iter().any(jumps),
        StmtKind::Case(own) => own.body.stmts.iter().any(jumps),
        StmtKind::When(own) => {
            own.body.stmts.iter().any(jumps) || own.next.as_deref().is_some_and(jumps)
        }
        StmtKind::With(own) => own.body.stmts.iter().any(jumps),
        StmtKind::Capture(own) => own.body.stmts.iter().any(jumps),
        StmtKind::For(own) => returns(&own.body.stmts),
        StmtKind::While(own) => returns(&own.body.stmts),
        _ => false,
    }
}

/// Whether a loop can leave more than itself.
fn returns(all: &[Stmt]) -> bool {
    all.iter().any(|own| match &own.kind {
        StmtKind::Return(_) => true,
        StmtKind::If(own) => {
            returns(&own.then.stmts)
                || own
                    .else_branch
                    .as_deref()
                    .is_some_and(|own| returns(std::slice::from_ref(own)))
        }
        StmtKind::Else(own) => returns(&own.body.stmts),
        StmtKind::Case(own) => returns(&own.body.stmts),
        StmtKind::When(own) => {
            returns(&own.body.stmts)
                || own
                    .next
                    .as_deref()
                    .is_some_and(|own| returns(std::slice::from_ref(own)))
        }
        StmtKind::With(own) => returns(&own.body.stmts),
        StmtKind::For(own) => returns(&own.body.stmts),
        StmtKind::While(own) => returns(&own.body.stmts),
        _ => false,
    })
}

/// Text as XML, in which Scribra finds nothing to fill.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '{' | '\n' | '\r' | '\t' => {
                let _ = write!(out, "&#{};", c as u32);
            }
            _ => out.push(c),
        }
    }
    out
}

/// XML of the source in which Scribra finds nothing to fill.
fn protected(xml: &str) -> std::borrow::Cow<'_, str> {
    match xml.contains('{') {
        true => xml.replace('{', "&#123;").into(),
        false => xml.into(),
    }
}
