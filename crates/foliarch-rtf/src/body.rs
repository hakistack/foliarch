//! Reader for the text.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use foliarch_art::Painter;
use foliarch_core::changes::reformat;
use foliarch_core::drawing::{Drawing, Fill};
use foliarch_core::field::{Fields, Gate};
use foliarch_core::flow::{Flow, FrameProps, Row};
use foliarch_core::word::{
    Block, BreakKind, Change, ChangeKind, FieldKind, HeaderFooter, Inline, List, Metadata, Note,
    NoteKind, Paragraph, ParagraphProps, Run, RunProps, Section, Style, StyleKind, Styles,
    TableProps, WordDocument,
};
use foliarch_core::{Diagnostics, Limits, Result};

use crate::font::{Coding, Tables};
use crate::format::{ParagraphState, RunState};
use crate::lex::{Arena, Lexer, Node, Token, groups, words};
use crate::list::OldList;
use crate::section::{DocumentState, NoteRule, Restart, SectionState};
use crate::shape::Drawings;
use crate::table::RowState;
use crate::text::{Decoder, plain, sign, symbol};

/// Groups inside of others that are read.
const MAX_GROUPS: usize = 2000;
/// Texts inside of others, such as a shape in a header, that are read.
const MAX_STORIES: usize = 12;
const MAX_NESTED: usize = 16;

/// Where text goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Text,
    /// To the instruction of a field.
    Instruction,
    /// Nowhere, since a group with the same in Unicode follows.
    Alternative,
}

/// What the words for lines are about.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Nothing,
    Characters,
    Paragraph(Range<usize>),
    Page,
    Row,
}

/// What a group changes, up to its end.
#[derive(Clone, Debug)]
struct State {
    run: RunState,
    paragraph: ParagraphState,
    place: Place,
    target: Target,
    /// Characters that repeat one with a number.
    uc: u32,
    ends_field: bool,
}

/// A text that is not part of the text around it.
#[derive(Default)]
pub(crate) struct Story {
    flow: Flow,
    /// Content of the paragraph that has not ended.
    pub runs: Vec<Run>,
    /// Its formatting, if a group with some of its text said that.
    grouped: Option<ParagraphState>,
    /// Label of that paragraph as the program that wrote it saw it.
    label: Vec<Run>,
    /// How many paragraphs had numbers by the old description of a list.
    counted: Option<(OldList, u32)>,
    pub fields: Fields,
    /// What the current field of a form shows.
    pub choice: Option<String>,
    bookmarks: Vec<String>,
    /// Change of the last paragraph mark.
    mark_above: Option<ChangeKind>,
    row: RowState,
    /// What was said before the last start of a row.
    row_before: RowState,
    /// Whether cells came after the last end of a row, and the frame of the
    /// first one.
    has_cells: bool,
    frame: FrameProps,
}

pub(crate) struct Reader<'a> {
    pub lexer: Lexer<'a>,
    pub tables: Tables,
    pub drawings: Drawings<'a>,
    pub diagnostics: Diagnostics,
    pub story: Story,
    pub limits: &'a Limits,
    accept_changes: bool,
    states: Vec<State>,
    decoder: Decoder,
    /// Stories around this one.
    depth: usize,
    /// Groups in this story that are read on their own, inside of each other.
    nested: usize,
    /// Whether the next word can be left out with its group if it is not known.
    is_optional: bool,
    document: DocumentState,
    section: SectionState,
    sections: Vec<Section>,
    headers: [HeaderFooter; 2],
    metadata: Metadata,
    background: Option<Fill>,
    styles: HashMap<String, Style>,
    definitions: HashMap<i32, List>,
    lists: HashMap<u32, List>,
    bullets: HashMap<u32, Arc<Drawing>>,
    notes: Vec<Note>,
    note_counts: [u32; 2],
    /// Formatting of the number of a note that has not come yet.
    note_mark: Option<RunState>,
    /// Number of the note that is being read.
    note_label: Option<Option<Inline>>,
    /// Names of all who changed the document, and the number that the model
    /// has for each.
    authors: Vec<String>,
    author_numbers: HashMap<i32, usize>,
    change_authors: Vec<String>,
}

impl<'a> Reader<'a> {
    pub fn new(
        input: &'a [u8],
        arena: &'a Arena,
        limits: &'a Limits,
        accept_changes: bool,
    ) -> Self {
        let tables = Tables::default();
        let state = State {
            run: RunState::plain(&tables),
            paragraph: ParagraphState::default(),
            place: Place::Text,
            target: Target::Nothing,
            uc: 1,
            ends_field: false,
        };
        let painter = Painter::new(Vec::new(), &[], limits);
        Self {
            lexer: Lexer::new(input),
            tables,
            drawings: Drawings::new(painter, arena),
            diagnostics: Diagnostics::default(),
            story: Story::default(),
            limits,
            accept_changes,
            states: vec![state],
            decoder: Decoder::default(),
            depth: 0,
            nested: 0,
            is_optional: false,
            document: DocumentState::default(),
            section: SectionState::default(),
            sections: Vec::new(),
            headers: Default::default(),
            metadata: Metadata::default(),
            background: None,
            styles: HashMap::new(),
            definitions: HashMap::new(),
            lists: HashMap::new(),
            bullets: HashMap::new(),
            notes: Vec::new(),
            note_counts: [0; 2],
            note_mark: None,
            note_label: None,
            authors: Vec::new(),
            author_numbers: HashMap::new(),
            change_authors: Vec::new(),
        }
    }

    pub fn document(mut self) -> Result<(WordDocument, Diagnostics)> {
        self.lexer.next();
        self.open();
        if let Some(state) = self.read() {
            self.states.push(state);
        }
        self.end_section(true);
        let found = std::mem::take(&mut self.drawings.painter.diagnostics);
        self.diagnostics.extend(found);
        let default_run = RunState::plain(&self.tables).props(&self.tables);
        let document = WordDocument {
            metadata: self.metadata,
            settings: self.document.settings(),
            background: self.background,
            styles: Styles {
                default_run,
                default_paragraph_style: Some("0".into()),
                by_id: self.styles,
                ..Default::default()
            },
            fonts: self.tables.infos,
            lists: self.lists,
            bullets: self.bullets,
            notes: self.notes,
            change_authors: self.change_authors,
            sections: self.sections,
            ..Default::default()
        };
        Ok((document, self.diagnostics))
    }

    fn state(&mut self) -> &mut State {
        // The first one is never removed.
        let last = self.states.len() - 1;
        &mut self.states[last]
    }

    pub fn approximated(&mut self, code: &'static str, message: &str) {
        crate::approximated(&mut self.diagnostics, code, message);
    }

    /// Starts a group.
    fn open(&mut self) {
        self.decoder.stop_skipping();
        let mut state = self.state().clone();
        state.ends_field = false;
        self.states.push(state);
    }

    /// Ends a group.
    fn close(&mut self) {
        self.flush();
        self.decoder.stop_skipping();
        if self.states.len() < 2 {
            return;
        }
        let Some(state) = self.states.pop() else {
            return;
        };
        if !self.story.runs.is_empty() && state.paragraph != self.state().paragraph {
            self.story.grouped = Some(state.paragraph);
        }
        if state.ends_field {
            let look = self.state().run.clone();
            self.end_field(&look);
        }
    }

    /// Drops the rest of the group.
    fn drop_group(&mut self) {
        self.lexer.skip_group();
        self.close();
    }

    /// Reads the rest of the group as a tree.
    fn rest(&mut self) -> Vec<Node<'a>> {
        let nodes = self.lexer.group();
        self.close();
        nodes
    }

    /// Reads up to the end of the group that has been entered, and returns the
    /// formatting there.
    fn read(&mut self) -> Option<State> {
        let level = self.states.len();
        // Whether nothing of the group has been read.
        let mut is_new = true;
        while self.states.len() >= level {
            let Some(token) = self.lexer.next() else {
                self.flush();
                let last = self.state().clone();
                self.states.truncate(level.max(2) - 1);
                return Some(last);
            };
            let is_first = std::mem::replace(&mut is_new, matches!(token, Token::Open));
            match token {
                Token::Open => {
                    self.flush();
                    self.is_optional = false;
                    let is_alternative = self.state().place == Place::Alternative
                        && self.lexer.destination() != Some("ud");
                    if is_alternative || self.states.len() >= MAX_GROUPS {
                        self.lexer.skip_group();
                        self.decoder.stop_skipping();
                    } else {
                        self.open();
                    }
                }
                Token::Close if self.states.len() == level => {
                    self.flush();
                    let last = self.state().clone();
                    self.close();
                    return Some(last);
                }
                Token::Close => self.close(),
                Token::Text(bytes) => self.decoder.bytes(bytes),
                Token::Hex(b'\r' | b'\n') if !self.decoder.is_skipping() => self.word("par", None),
                Token::Hex(byte) => self.decoder.bytes(&[byte]),
                Token::Binary(_) => {}
                Token::Symbol(b'*') => self.is_optional = is_first,
                // A line end after the backslash.
                Token::Symbol(b'\r' | b'\n') => self.word("par", None),
                Token::Symbol(own) => {
                    if let Some(own) = symbol(own)
                        && !self.decoder.skips_one()
                    {
                        self.flush();
                        self.text(own);
                    }
                }
                Token::Word("u", Some(value)) => {
                    let (uc, coding) = (self.state().uc, self.state().run.coding);
                    self.decoder.number(value, uc, coding);
                }
                Token::Word(name, value) => self.word(name, value),
            }
        }
        None
    }

    /// Reads the rest of a group in other groups that are read like that.
    fn read_nested(&mut self) {
        if self.nested >= MAX_NESTED {
            let message = "content in too many levels was dropped";
            crate::unsupported(&mut self.diagnostics, "rtf.depth", message);
            return self.drop_group();
        }
        self.nested += 1;
        self.read();
        self.nested -= 1;
    }

    /// Reads a text in a group of its own, which has been entered.
    fn story(&mut self) -> Vec<Block> {
        if self.depth >= MAX_STORIES {
            self.drop_group();
            return Vec::new();
        }
        self.depth += 1;
        let around = std::mem::take(&mut self.story);
        let plain = RunState::plain(&self.tables);
        let state = self.state();
        state.paragraph = ParagraphState::default();
        state.run = plain;
        state.place = Place::Text;
        if let Some(state) = self.read() {
            self.states.push(state);
            if !self.story.runs.is_empty() {
                let depth = self.table_depth();
                self.end_paragraph(depth);
            }
            self.states.pop();
        }
        self.depth -= 1;
        let story = std::mem::replace(&mut self.story, around);
        story.flow.finish()
    }

    /// The same for a group whose start has been read, but not entered.
    pub fn separate_story(&mut self) -> Vec<Block> {
        self.open();
        self.story()
    }

    /// Ends the text that has been read so far.
    fn flush(&mut self) {
        if self.decoder.is_empty() {
            return;
        }
        let coding = self.state().run.coding;
        let text = self.decoder.take(coding);
        self.text(&text);
    }

    /// Adds text, which can contain tabs.
    fn text(&mut self, text: &str) {
        for (i, part) in text.split('\t').enumerate() {
            if i > 0 {
                self.item(Inline::Tab);
            }
            let part: String = part.chars().filter(|c| !c.is_control()).collect();
            if !part.is_empty() {
                self.item(Inline::Text(part));
            }
        }
    }

    /// Adds an item with the formatting here.
    fn item(&mut self, item: Inline) {
        let look = self.state().run.clone();
        if self.state().place == Place::Instruction {
            let props = look.props(&self.tables);
            let field = self.story.fields.innermost();
            if let (Some(field), Inline::Text(text)) = (field.filter(|f| !f.in_result), item) {
                field.instruction.push((text, props));
            }
            return;
        }
        self.push(item, &look);
    }

    /// Adds an item, if the fields around it show it.
    pub fn push(&mut self, item: Inline, look: &RunState) {
        if self.accept_changes && look.deleted.is_some() {
            return;
        }
        let item = match self.story.fields.gate() {
            Gate::Keep => item,
            Gate::Drop => return,
            Gate::Replace(kind) => Inline::Field(kind),
        };
        if let Some(field) = self.story.fields.innermost() {
            field.emitted |= field.in_result;
        }
        let props = look.props(&self.tables);
        let changes = self.changes(look);
        let link = self.story.fields.link().cloned();
        if let Some(last) = self.story.runs.last_mut()
            && *last.props == props
            && last.changes == changes
            && last.link == link
        {
            match (last.content.last_mut(), item) {
                (Some(Inline::Text(last)), Inline::Text(text)) => last.push_str(&text),
                (_, item) => last.content.push(item),
            }
            return;
        }
        self.story.runs.push(Run {
            props: props.into(),
            changes,
            paragraph_style: None,
            link,
            content: vec![item],
            tag: 0,
        });
    }

    /// The tracked changes of characters.
    pub fn changes(&mut self, look: &RunState) -> Vec<Change> {
        if self.accept_changes {
            return Vec::new();
        }
        // What authors do with text of their own is part of inserting it.
        let formatted = look.formatted.filter(|_| look.formatted != look.inserted);
        let all = [
            (ChangeKind::Inserted, look.inserted),
            (ChangeKind::Deleted, look.deleted),
            (ChangeKind::Formatted, formatted),
        ];
        let all = all.into_iter();
        let known = all.filter_map(|(kind, author)| {
            let author = self.author(author?);
            Some(Change { kind, author })
        });
        known.collect()
    }

    /// The number of an author in the model.
    fn author(&mut self, number: i32) -> usize {
        let next = self.change_authors.len();
        let author = *self.author_numbers.entry(number).or_insert(next);
        if author == next {
            let name = usize::try_from(number)
                .ok()
                .and_then(|i| self.authors.get(i));
            self.change_authors.push(name.cloned().unwrap_or_default());
        }
        author
    }

    /// Tables around the paragraph. Cells before the end of a row are in it even
    /// if the paragraph does not say so.
    fn table_depth(&mut self) -> u32 {
        let has_cells = self.story.has_cells;
        self.state().paragraph.depth().max(has_cells.into())
    }

    /// Ends a paragraph inside of `depth` tables.
    fn end_paragraph(&mut self, depth: u32) {
        self.flush();
        let State { run, paragraph, .. } = self.state().clone();
        let frame = paragraph.frame;
        let paragraph = self.story.grouped.take().unwrap_or(paragraph);
        let is_deleted = run.deleted.is_some();
        if self.accept_changes && is_deleted && depth == 0 {
            // Its text goes on in the next paragraph.
            return;
        }
        let list = paragraph.list.and_then(|list| u32::try_from(list).ok());
        let has_list = list.is_some_and(|list| self.lists.contains_key(&list));
        let props = paragraph.props(&self.tables, self.document.widows, has_list);
        let label = std::mem::take(&mut self.story.label);
        let mut runs = std::mem::take(&mut self.story.runs);
        let is_empty = runs.is_empty();
        let count = match (self.story.counted.take(), &paragraph.old_list) {
            (Some((list, count)), Some(own)) if list == *own => count,
            _ => 0,
        };
        self.story.counted =
            (paragraph.old_list.clone()).map(|list| (list, count + u32::from(!is_empty)));
        let label = match &paragraph.old_list {
            Some(list) if label.is_empty() && !is_empty => {
                let look = list.look(&run, &self.tables);
                let props = look.props(&self.tables);
                let text = Inline::Text(list.label(count));
                vec![Run {
                    props: props.into(),
                    content: vec![text, Inline::Tab],
                    ..Default::default()
                }]
            }
            _ => label,
        };
        if !has_list && !label.is_empty() {
            runs.splice(0..0, label);
        }
        let changes = self.changes(&run);
        let mark_change = changes.into_iter().rev();
        let mark_change = { mark_change }.find(|change| change.kind != ChangeKind::Formatted);
        let mut out = Paragraph {
            props: props.into(),
            mark: run.props(&self.tables).into(),
            mark_change,
            start_change: self.story.mark_above.take(),
            bookmarks: std::mem::take(&mut self.story.bookmarks),
            runs,
            ..Paragraph::default()
        };
        if !self.accept_changes {
            self.story.mark_above = mark_change.map(|change| change.kind);
            if let Some(author) = paragraph.formatted {
                let author = self.author(author);
                let kind = ChangeKind::Formatted;
                reformat(&mut out, Change { kind, author });
            }
        }
        if depth > 0 && !self.story.has_cells {
            self.story.frame = frame;
        }
        self.story.flow.push(depth, out, frame);
    }

    fn end_cell(&mut self, depth: u32) {
        self.end_paragraph(depth);
        self.story.mark_above = None;
        self.story.flow.end_cell(depth);
        self.story.has_cells = true;
    }

    fn end_row(&mut self, depth: u32) {
        self.flush();
        if !self.story.runs.is_empty() {
            self.end_paragraph(depth);
        }
        let look = self.state().run.clone();
        let is_gone = self.accept_changes && look.deleted.is_some();
        // Damaged rows start again right before their end.
        let plan = match self.story.row.has_cells() {
            true => &self.story.row,
            false => &self.story.row_before,
        };
        let row = Row {
            plan: plan.plan(&self.tables),
            ..Default::default()
        };
        self.story.mark_above = None;
        let frame = self.story.frame;
        self.story
            .flow
            .end_row(depth, (!is_gone).then_some(row), frame);
        // The cells of the table around this one go on.
        self.story.has_cells = depth > 1;
    }

    /// Ends a section. The last one ends with the document.
    fn end_section(&mut self, is_last: bool) {
        self.flush();
        if !self.story.runs.is_empty() {
            let depth = self.table_depth();
            self.end_paragraph(depth);
        }
        let mut blocks = std::mem::take(&mut self.story.flow).finish();
        self.story.has_cells = false;
        if blocks.is_empty() {
            // Nothing follows the mark of the last section.
            if is_last && !self.sections.is_empty() {
                return;
            }
            self.end_paragraph(0);
            blocks = std::mem::take(&mut self.story.flow).finish();
        }
        let mut section = self.section.section(&self.document, &self.tables);
        let [headers, footers] = self.headers.clone();
        (section.headers, section.footers) = (headers, footers);
        section.blocks = blocks;
        self.sections.push(section);
        for kind in 0..2 {
            if self.note_rule(kind).restart == Restart::Section {
                self.note_counts[kind] = 0;
            }
        }
    }

    fn note_rule(&self, kind: usize) -> NoteRule {
        self.section.notes[kind].unwrap_or(self.document.notes[kind])
    }

    /// Reads a note, whose group has been entered, and adds its number.
    fn note(&mut self) {
        // Notes in notes do not exist.
        if self.note_label.is_some() {
            return self.drop_group();
        }
        let is_endnote = matches!(self.lexer.peek(), Some(Token::Word("ftnalt", _)));
        let kind = usize::from(is_endnote);
        let rule = self.note_rule(kind);
        let mark = self.note_mark.take();
        // Endnotes are not on the page that refers to them.
        let by_page = rule.restart == Restart::Page && kind == 0 && mark.is_some();
        let label = mark.is_some().then(|| {
            let overall = rule.start.saturating_add(self.note_counts[kind]);
            self.note_counts[kind] += 1;
            match by_page {
                true => Inline::Field(FieldKind::Note {
                    note: self.notes.len(),
                    first: rule.start,
                    overall,
                    format: rule.format,
                }),
                false => Inline::Text(rule.format.format(overall)),
            }
        });
        self.note_label = Some(label.clone());
        let blocks = self.story();
        self.note_label = None;
        let look = mark.unwrap_or_else(|| self.state().run.clone());
        if let Some(label) = label {
            self.push(label, &look);
        }
        self.push(Inline::Note(self.notes.len()), &look);
        self.notes.push(Note {
            kind: [NoteKind::Footnote, NoteKind::Endnote][kind],
            by_page,
            blocks,
        });
    }

    /// Reads a header or footer, whose group has been entered.
    fn header(&mut self, name: &str) {
        if self.depth > 0 {
            return self.drop_group();
        }
        let blocks = Some(Arc::new(self.story()));
        let is_footer = name.starts_with("footer");
        let place = &mut self.headers[usize::from(is_footer)];
        match name.as_bytes().last() {
            Some(b'l') => place.even = blocks,
            Some(b'f') => place.first = blocks,
            _ => place.default = blocks,
        }
    }

    /// Reads the label that a program stored for one that knows no lists.
    fn stored_label(&mut self) {
        let around = std::mem::take(&mut self.story.runs);
        let fields = std::mem::take(&mut self.story.fields);
        let grouped = self.story.grouped.take();
        self.state().place = Place::Text;
        self.read_nested();
        (self.story.fields, self.story.grouped) = (fields, grouped);
        self.story.label = std::mem::replace(&mut self.story.runs, around);
    }

    fn drawing(&mut self, drawing: Option<Drawing>) {
        if let Some(drawing) = drawing {
            self.item(Inline::Drawing(Arc::new(drawing)));
        }
    }

    /// Reads the names of styles. Text repeats their formatting.
    fn read_styles(&mut self, nodes: &[Node]) {
        for entry in groups(nodes) {
            let mut kind = StyleKind::Paragraph;
            let mut number = 0;
            for (name, value) in words(entry) {
                kind = match name {
                    "s" => StyleKind::Paragraph,
                    "cs" => StyleKind::Character,
                    "ts" => StyleKind::Table,
                    _ => continue,
                };
                number = value.unwrap_or(0);
                break;
            }
            if kind != StyleKind::Paragraph {
                continue;
            }
            let name = plain(entry, self.tables.coding);
            let name = name.split(';').next().unwrap_or_default().trim();
            let style = Style {
                kind,
                name: name.to_owned(),
                based_on: None,
                paragraph: ParagraphProps::default(),
                run: RunProps::default(),
                table: TableProps::default(),
                regions: Vec::new(),
            };
            self.styles.insert(number.to_string(), style);
        }
    }

    fn read_information(&mut self, nodes: &[Node]) {
        let text = |name| {
            let nodes = nodes.iter().find_map(|node| node.part(name))?;
            let text = plain(nodes, self.tables.coding).trim().to_owned();
            (!text.is_empty()).then_some(text)
        };
        self.metadata = Metadata {
            title: text("title"),
            subject: text("subject"),
            author: text("author"),
            keywords: text("keywords"),
            language: None,
        };
    }

    /// Sets the formatting of all open groups back, since the default font or
    /// its code page is another one now.
    fn restart(&mut self) {
        let plain = RunState::plain(&self.tables);
        for state in &mut self.states {
            state.run = plain.clone();
        }
    }

    /// Reads a word at the start of a group that tells what the group is for.
    fn destination(&mut self, name: &str) -> bool {
        match name {
            "fonttbl" => {
                let nodes = self.rest();
                self.tables.read_fonts(&nodes);
                self.restart();
            }
            "colortbl" => {
                let nodes = self.rest();
                self.tables.read_colors(&nodes);
            }
            "stylesheet" => {
                let nodes = self.rest();
                self.read_styles(&nodes);
            }
            "listtable" => {
                let nodes = self.rest();
                for group in groups(&nodes) {
                    if crate::lex::destination(group) == Some("listpicture") {
                        self.read_bullets(group);
                    }
                }
                self.definitions =
                    crate::list::definitions(&nodes, &self.tables, &mut self.diagnostics);
            }
            "listoverridetable" => {
                let nodes = self.rest();
                let found = &mut self.diagnostics;
                self.lists = crate::list::instances(&nodes, &self.definitions, &self.tables, found);
            }
            "revtbl" => {
                let nodes = self.rest();
                let coding = self.tables.coding;
                let clean = |group| plain(group, coding).trim_end_matches(';').to_owned();
                self.authors = groups(&nodes).map(clean).collect();
            }
            "info" => {
                let nodes = self.rest();
                self.read_information(&nodes);
            }
            "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr"
            | "footerf" => self.header(name),
            "footnote" => self.note(),
            "field" => {
                self.start_field();
                self.state().ends_field = true;
            }
            "fldinst" => self.state().place = Place::Instruction,
            "fldrslt" => {
                self.start_result();
                self.state().place = Place::Text;
            }
            "formfield" => {
                let nodes = self.rest();
                self.form_field(&nodes);
            }
            "bkmkstart" => {
                let nodes = self.rest();
                let name = plain(&nodes, self.tables.coding);
                self.story.bookmarks.push(name.trim().to_owned());
            }
            "upr" => self.state().place = Place::Alternative,
            "ud" => self.state().place = Place::Text,
            "shppict" | "object" | "result" => {}
            "pict" => {
                let drawing = self.inline_picture();
                self.close();
                self.drawing(drawing);
            }
            "shp" | "shpgrp" => {
                let drawing = self.floating(name == "shpgrp");
                self.close();
                self.drawing(drawing);
            }
            "do" => {
                let drawings = self.old_drawings();
                self.close();
                for drawing in drawings {
                    self.drawing(Some(drawing));
                }
            }
            "background" => {
                self.background = self.background();
                self.close();
            }
            "nesttableprops" => {
                let around = std::mem::take(&mut self.story.row);
                self.read_nested();
                self.story.row = around;
            }
            "moMathPara" | "moMath" => {
                let nodes = self.rest();
                let look = self.state().run.clone();
                self.equation(&name[1..], &nodes, &look);
            }
            "listtext" | "pntext" => self.stored_label(),
            "pn" => {
                let nodes = self.rest();
                self.state().paragraph.old_list = OldList::read(&nodes, &self.tables);
            }
            "annotation" => {
                let message = "a comment was dropped";
                crate::unsupported(&mut self.diagnostics, "rtf.comment", message);
                self.drop_group();
            }
            "nonshppict" | "mmathPict" | "listname" | "pnseclvl" | "xe" | "tc" | "tcn"
            | "objdata" | "objclass" | "objname" | "datafield" | "template" | "filetbl"
            | "comment" | "shprslt" | "ftnsep" | "ftnsepc" | "ftncn" | "aftnsep" | "aftnsepc"
            | "aftncn" | "nonesttables" | "atnid" | "atnauthor" | "atnref" | "atndate"
            | "atntime" | "atnicn" | "atnparent" | "atrfstart" | "atrfend" | "private"
            | "bkmkend" | "docvar" | "rxe" | "txe" => self.drop_group(),
            _ => return false,
        }
        true
    }

    fn read_bullets(&mut self, nodes: &[Node]) {
        let pictures = groups(nodes).map(|group| match crate::lex::destination(group) {
            Some("shppict") => groups(group).next().unwrap_or(group),
            _ => group,
        });
        let pictures = pictures.filter(|group| crate::lex::destination(group) == Some("pict"));
        for (i, picture) in pictures.enumerate() {
            if let Some(drawing) = self.picture(picture) {
                self.bullets.insert(i as u32, Arc::new(drawing));
            }
        }
    }

    fn word(&mut self, name: &str, value: Option<i32>) {
        self.flush();
        let is_optional = std::mem::take(&mut self.is_optional);
        if self.destination(name) {
            return;
        }
        // A character style is no destination in the text.
        if is_optional && name != "cs" {
            return self.drop_group();
        }
        if let Some(sign) = sign(name) {
            if !self.decoder.skips_one() {
                self.text(sign);
            }
            return;
        }
        match name {
            "par" => {
                let depth = self.table_depth();
                self.end_paragraph(depth);
            }
            "sect" if self.depth == 0 => self.end_section(false),
            "cell" => self.end_cell(1),
            "nestcell" => {
                let depth = self.state().paragraph.depth().max(2);
                self.end_cell(depth);
            }
            "row" => self.end_row(1),
            "nestrow" => {
                let depth = self.state().paragraph.depth().max(2);
                self.end_row(depth);
            }
            "tab" => self.item(Inline::Tab),
            "line" => self.item(Inline::Break(BreakKind::Line)),
            "lbr" => self.item(Inline::Break(match value {
                Some(1..) => BreakKind::Clear,
                _ => BreakKind::Line,
            })),
            // Word ignores page breaks in tables.
            "page" if self.table_depth() == 0 => self.item(Inline::Break(BreakKind::Page)),
            "column" => self.item(Inline::Break(BreakKind::Column)),
            "chpgn" => self.item(Inline::Field(FieldKind::Page(None))),
            "sectnum" => {
                let number = self.sections.len() + 1;
                self.item(Inline::Text(number.to_string()));
            }
            "chftn" => match self.note_label.clone() {
                Some(label) => {
                    if let Some(label) = label {
                        self.item(label);
                    }
                }
                None => self.note_mark = Some(self.state().run.clone()),
            },
            "chdate" | "chtime" | "chdpl" | "chdpa" => {
                let message = "the date of printing was dropped";
                crate::unsupported(&mut self.diagnostics, "rtf.date", message);
            }
            "uc" => self.state().uc = value.unwrap_or(1).max(0) as u32,
            "pard" => {
                self.story.grouped = None;
                self.state().paragraph = ParagraphState::default();
                self.state().target = Target::Nothing;
            }
            "plain" => self.state().run = RunState::plain(&self.tables),
            "sectd" if self.depth == 0 => self.section = SectionState::default(),
            "trowd" => self.story.row_before = std::mem::take(&mut self.story.row),
            "deff" => {
                self.tables.default_font = value.unwrap_or(0);
                self.restart();
            }
            "ansicpg" => self.code_page(value.unwrap_or(1252)),
            "mac" => self.code_page(10_000),
            "pc" => self.code_page(437),
            "pca" => self.code_page(850),
            _ => self.format(name, value),
        }
    }

    fn code_page(&mut self, page: i32) {
        // Some programs write 0 for the one of the system.
        self.tables.coding = Coding::of_page(if page > 0 { page } else { 1252 });
        self.restart();
    }

    /// Applies a word for formatting.
    fn format(&mut self, name: &str, value: Option<i32>) {
        let last = self.states.len() - 1;
        let state = &mut self.states[last];
        if name.starts_with("brdr") || name == "brsp" {
            let target = match name {
                "brdrt" => Some(0..1),
                "brdrl" => Some(1..2),
                "brdrb" => Some(2..3),
                "brdrr" => Some(3..4),
                "brdrbtw" => Some(4..5),
                _ => None,
            };
            if let Some(edges) = target {
                state.paragraph.start_borders(edges.clone());
                state.target = Target::Paragraph(edges);
                return;
            }
            match state.target.clone() {
                Target::Nothing => {}
                Target::Characters => _ = state.run.border_word(name, value),
                Target::Paragraph(edges) => _ = state.paragraph.border_word(edges, name, value),
                Target::Page => _ = self.section.border_word(name, value),
                Target::Row => _ = self.story.row.border_word(name, value),
            }
            return;
        }
        match name {
            "box" => {
                state.paragraph.start_borders(0..4);
                state.target = Target::Paragraph(0..4);
                return;
            }
            "chbrdr" => {
                state.run.start_border();
                state.target = Target::Characters;
                return;
            }
            _ => {}
        }
        let mut is_line = false;
        if state.run.word(name, value, &self.tables) {
            return;
        }
        if state.paragraph.word(name, value) {
            self.story.grouped = None;
            return;
        }
        let row = &mut self.story.row;
        if row.word(name, value, &self.tables, &mut is_line) {
            if is_line {
                state.target = Target::Row;
            }
            return;
        }
        // Word repeats some of this after fields in headers and notes, where it
        // says nothing about the page.
        if self.depth > 0 {
            return;
        }
        let section = &mut self.section;
        if section.word(name, value, &self.document, &mut is_line) {
            if is_line {
                state.target = Target::Page;
            }
            return;
        }
        self.document.word(name, value);
    }
}
