//! Reader for the text.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use foliarch_core::changes::reformat;
use foliarch_core::equation::Equation;
use foliarch_core::field::{Field, Fields, Gate};
use foliarch_core::flow::{Flow, FrameProps, Row};
use foliarch_core::word::{
    Block, BreakKind, Change, ChangeKind, FieldKind, HeaderFooter, Inline, Note, NoteKind,
    Paragraph, ParagraphProps, Run, RunProps, Section, StyleKind,
};

use crate::bytes::{Plc, strings, utf16};
use crate::file::{DocFile, Part};
use crate::form::{FormField, form_field};
use crate::format::{Context, ParagraphMarks, RunMarks, style_id};
use crate::section::{SectionPlan, header_stories};
use crate::settings::{NoteRule, Restart};
use crate::shape::Drawings;
use crate::style::StyleSheet;
use crate::table;

/// Characters that stand for something else.
const PICTURE: u16 = 0x01;
const NOTE_NUMBER: u16 = 0x02;
const COMMENT: u16 = 0x05;
const CELL_END: u16 = 0x07;
const SHAPE: u16 = 0x08;
const TAB: u16 = 0x09;
const LINE_BREAK: u16 = 0x0B;
const PAGE_BREAK: u16 = 0x0C;
const PARAGRAPH_END: u16 = 0x0D;
const COLUMN_BREAK: u16 = 0x0E;
const FIELD_START: u16 = 0x13;
const FIELD_RESULT: u16 = 0x14;
const FIELD_END: u16 = 0x15;
const FIXED_HYPHEN: u16 = 0x1E;
const SOFT_HYPHEN: u16 = 0x1F;
/// Bytes of formatting that a document can apply. Many paragraphs and runs can share a
/// long list of it.
const MAX_FORMATTING: usize = 256 << 20;
/// Separators of notes before the headers of the sections.
const SEPARATORS: usize = 6;

/// What a place in the text takes from the text before it.
#[derive(Default)]
struct Surroundings {
    fields: Fields,
    /// Runs of paragraphs whose end was deleted; they continue in the next.
    unfinished: Vec<Run>,
    /// Bookmarks of paragraphs that are gone.
    bookmarks: Vec<String>,
    /// Whether the last paragraph goes on in the next one.
    join_next: bool,
    /// Change of the last paragraph mark.
    mark_above: Option<ChangeKind>,
}

/// Formatting of characters that share it.
struct Look {
    props: RunProps,
    marks: RunMarks,
    changes: Vec<Change>,
}

pub(crate) struct Reader<'a> {
    pub file: &'a DocFile,
    pub ctx: Context,
    pub sheet: StyleSheet,
    pub drawings: Drawings<'a>,
    /// Bytes of formatting that may still be applied.
    formatting: usize,
    accept_changes: bool,
    around: Surroundings,
    /// Kind and number of the notes by the position that refers to them.
    references: HashMap<u32, (usize, usize)>,
    /// English names of the fields by the position where they start.
    field_names: HashMap<u32, &'static str>,
    note_texts: [Vec<Range<u32>>; 2],
    note_rules: [NoteRule; 2],
    note_counts: [u32; 2],
    /// Number of the note that is being read.
    note_label: Option<Option<Inline>>,
    pub notes: Vec<Note>,
    /// Bookmarks by their start, in order.
    bookmarks: Vec<(u32, String)>,
    /// Names of all who changed the document, and the number that the model
    /// has for each.
    authors: Vec<String>,
    author_numbers: HashMap<u16, usize>,
    pub change_authors: Vec<String>,
}

impl<'a> Reader<'a> {
    pub fn new(
        file: &'a DocFile,
        ctx: Context,
        sheet: StyleSheet,
        accept_changes: bool,
        note_rules: [NoteRule; 2],
    ) -> Self {
        let mut references = HashMap::new();
        let mut texts = |kind: usize, places, parts, story: &Range<u32>| -> Vec<Range<u32>> {
            let places = Plc::new(file.part(places), 2);
            for i in 0..places.len() {
                if let Some(position) = places.position(i) {
                    references.insert(position, (kind, i));
                }
            }
            shifted(Plc::new(file.part(parts), 0), story)
        };
        let note_texts = [
            texts(
                0,
                Part::FootnoteReferences,
                Part::FootnoteTexts,
                &file.stories.footnotes,
            ),
            texts(
                1,
                Part::EndnoteReferences,
                Part::EndnoteTexts,
                &file.stories.endnotes,
            ),
        ];
        let names = strings(file.part(Part::ChangeAuthors)).into_iter();
        let authors = names.map(|(name, _)| utf16(name)).collect();
        let starts = Plc::new(file.part(Part::BookmarkStarts), 4);
        let names = strings(file.part(Part::BookmarkNames))
            .into_iter()
            .enumerate();
        let mut bookmarks: Vec<_> = names
            .filter_map(|(i, (name, _))| Some((starts.position(i)?, utf16(name))))
            .filter(|_| starts.len() > 0)
            .collect();
        bookmarks.sort_by_key(|(start, _)| *start);
        Self {
            file,
            ctx,
            sheet,
            drawings: Drawings::new(file),
            formatting: MAX_FORMATTING,
            accept_changes,
            around: Surroundings::default(),
            references,
            field_names: field_names(file),
            note_texts,
            note_rules,
            note_counts: [0; 2],
            note_label: None,
            notes: Vec::new(),
            bookmarks,
            authors,
            author_numbers: HashMap::new(),
            change_authors: Vec::new(),
        }
    }

    /// Reads the body with its headers and footers.
    pub fn sections(&mut self, plans: Vec<SectionPlan>) -> Vec<Section> {
        let body = self.file.stories.body.clone();
        let headers = header_stories(self.file);
        let mut sections: Vec<Section> = Vec::new();
        let mut start = body.start;
        let count = plans.len();
        for (i, plan) in plans.into_iter().enumerate() {
            let is_last = i + 1 == count;
            let end = match is_last {
                true => body.end,
                false => plan.end.clamp(start, body.end),
            };
            self.note_rules = plan.notes;
            for (count, rule) in self.note_counts.iter_mut().zip(&self.note_rules) {
                if rule.restart == Restart::Section {
                    *count = 0;
                }
            }
            let mut section = plan.model;
            if let Some(previous) = sections.last() {
                section.headers = previous.headers.clone();
                section.footers = previous.footers.clone();
            }
            // The stories of even pages, of the others and of the first page.
            let stories = |numbers: [usize; 3]| {
                let story = |n| headers.get(SEPARATORS + 6 * i + n).cloned();
                numbers.map(|n| story(n).unwrap_or_default())
            };
            self.header_footer(stories([0, 1, 4]), &mut section.headers);
            self.header_footer(stories([2, 3, 5]), &mut section.footers);
            section.blocks = self.blocks(start..end, !is_last);
            if is_last && !self.around.unfinished.is_empty() {
                section.blocks.push(Block::Paragraph(Paragraph {
                    runs: std::mem::take(&mut self.around.unfinished),
                    ..Default::default()
                }));
            }
            start = end;
            sections.push(section);
        }
        sections
    }

    /// Reads the headers or footers of a section. An empty one is that of the
    /// section before.
    fn header_footer(&mut self, stories: [Range<u32>; 3], out: &mut HeaderFooter) {
        let variants = [&mut out.even, &mut out.default, &mut out.first];
        for (story, variant) in stories.into_iter().zip(variants) {
            if !story.is_empty() {
                *variant = Some(Arc::new(self.separate(without_guard(story))));
            }
        }
    }

    /// Reads text that is not part of the text around it.
    pub fn separate(&mut self, story: Range<u32>) -> Vec<Block> {
        let around = std::mem::take(&mut self.around);
        let blocks = self.blocks(story, false);
        self.around = around;
        blocks
    }

    /// Reads paragraphs and tables. `ends_section` tells that the last
    /// character is the mark of a section.
    fn blocks(&mut self, range: Range<u32>, ends_section: bool) -> Vec<Block> {
        let mut flow = Flow::default();
        let mut start = range.start;
        while start < range.end {
            let text = &self.file.text[start as usize..range.end as usize];
            let is_end = |c: &u16| matches!(*c, PARAGRAPH_END | CELL_END);
            let len = text.iter().position(is_end);
            // The section ends with a character that otherwise breaks pages.
            let len = len.unwrap_or(text.len() - 1);
            let mark = start + len as u32;
            let character = text[len];
            let is_mark = character != PAGE_BREAK && is_end(&character)
                || character == PAGE_BREAK && ends_section;
            let content = start..if is_mark { mark } else { mark + 1 };
            self.paragraph(content, mark, &mut flow);
            start = mark + 1;
        }
        let mut blocks = flow.finish();
        if ends_section {
            self.end_section(&mut blocks);
        }
        blocks
    }

    /// Removes what only the mark of a section makes.
    fn end_section(&mut self, blocks: &mut Vec<Block>) {
        // A paragraph that only holds the mark is not visible, unless it is all
        // there is.
        if blocks.len() > 1
            && let Some(Block::Paragraph(paragraph)) =
                blocks.pop_if(|b| matches!(b, Block::Paragraph(p) if p.runs.is_empty()))
        {
            self.around.bookmarks.extend(paragraph.bookmarks);
        }
        // Neither is the last line break.
        if let Some(Block::Paragraph(paragraph)) = blocks.last_mut()
            && let Some(run) = paragraph.runs.last_mut()
        {
            let is_line = |item: &mut Inline| matches!(item, Inline::Break(BreakKind::Line));
            run.content.pop_if(is_line);
        }
    }

    /// Reads the paragraph with its mark at a position, or the end of a row.
    fn paragraph(&mut self, content: Range<u32>, mark: u32, flow: &mut Flow) {
        let (style, lists) = self.file.paragraph(mark);
        let lists = self.affordable(lists);
        let mut props = ParagraphProps::default();
        let mut marks = ParagraphMarks::default();
        for list in lists {
            self.ctx.paragraph(list, &mut props, &mut marks);
        }
        let style = marks.style.unwrap_or(style);
        if props.rtl.unwrap_or_else(|| self.sheet.is_rtl(style)) {
            marks.turn(&mut props);
        }
        props.style = Some(style_id(style));
        let character = self.file.text[mark as usize];
        let is_cell_end = character == CELL_END;
        let depth = match marks.in_table || marks.ends_row || is_cell_end {
            true => marks.depth.unwrap_or(1).max(1),
            false => 0,
        };
        let frame = marks.frame.or(self.frame_of_style(style));
        let base = {
            let styles = &self.sheet.styles;
            styles.paragraph_run_props(&styles.default_run, &props)
        };
        let end = self.look(mark, &base);
        let mark_change = end
            .changes
            .iter()
            .rev()
            .find(|c| c.kind != ChangeKind::Formatted);
        let mark_change = mark_change.copied();

        if marks.ends_row || marks.ends_inner_row {
            let is_gone = self.accept_changes && end.marks.deleted.is_some();
            let row = Row {
                plan: table::row(lists, &mut self.ctx),
                change: mark_change.map(|change| change.kind),
                ..Default::default()
            };
            self.around.mark_above = None;
            flow.end_row(depth, (!is_gone).then_some(row), frame);
            return;
        }

        let mut out = Paragraph {
            props: props.into(),
            mark: end.props.into(),
            mark_change,
            start_change: self.around.mark_above.take(),
            bookmarks: std::mem::take(&mut self.around.bookmarks),
            ..Default::default()
        };
        out.bookmarks
            .extend(self.bookmarks_in(content.start..mark + 1));
        self.runs(content, &base, &mut out.runs);
        if !self.around.unfinished.is_empty() {
            let runs = std::mem::take(&mut self.around.unfinished);
            out.runs.splice(0..0, runs);
        }
        let ends_cell = is_cell_end || marks.ends_inner_cell;
        if self.accept_changes {
            // Its text goes on in the next paragraph.
            if end.marks.deleted.is_some() && !ends_cell {
                self.around.unfinished = out.runs;
                self.around.bookmarks.append(&mut out.bookmarks);
                return;
            }
        } else {
            self.around.mark_above = out.mark_change.map(|change| change.kind);
            if let Some(author) = marks.formatted {
                let author = self.author(author);
                let kind = ChangeKind::Formatted;
                reformat(&mut out, Change { kind, author });
            }
        }
        let join = std::mem::replace(&mut self.around.join_next, end.marks.joins);
        if join
            && !ends_cell
            && let Some(first) = flow.last_paragraph(depth)
        {
            for run in &mut out.runs {
                run.paragraph_style.clone_from(&out.props.style);
            }
            first.runs.append(&mut out.runs);
            first.bookmarks.append(&mut out.bookmarks);
            first.mark = out.mark;
            first.mark_change = out.mark_change;
            return;
        }
        flow.push(depth, out, frame);
        if ends_cell {
            self.around.mark_above = None;
            flow.end_cell(depth);
        }
    }

    /// The formatting itself, or none when the document has applied too much.
    fn affordable<'l>(&mut self, lists: [&'l [u8]; 2]) -> [&'l [u8]; 2] {
        let size = lists[0].len() + lists[1].len();
        if let Some(left) = self.formatting.checked_sub(size) {
            self.formatting = left;
            return lists;
        }
        let message = "a document has too much formatting; the rest only has that of styles";
        self.ctx.unsupported("doc.property", message);
        [&[]; 2]
    }

    /// Frame that the style of a paragraph and its parents describe.
    fn frame_of_style(&self, style: u16) -> FrameProps {
        let mut out = FrameProps::default();
        if self.sheet.frames.is_empty() {
            return out;
        }
        let id = style_id(style);
        let chain = self.sheet.styles.chain(Some(&id), StyleKind::Paragraph);
        let mut parent = Some(style);
        for style in chain.into_iter().rev() {
            if let Some(frame) = parent.and_then(|number| self.sheet.frames.get(&number)) {
                out = out.or(*frame);
            }
            parent = style.based_on.as_deref().and_then(|id| id.parse().ok());
        }
        out
    }

    fn bookmarks_in(&self, range: Range<u32>) -> impl Iterator<Item = String> + '_ {
        let first = self.bookmarks.partition_point(|(at, _)| *at < range.start);
        let rest = self.bookmarks[first..].iter();
        rest.take_while(move |(at, _)| *at < range.end)
            .map(|(_, name)| name.clone())
    }

    /// The number of an author in the model.
    fn author(&mut self, number: u16) -> usize {
        let next = self.change_authors.len();
        let author = *self.author_numbers.entry(number).or_insert(next);
        if author == next {
            let name = self.authors.get(usize::from(number)).cloned();
            self.change_authors.push(name.unwrap_or_default());
        }
        author
    }

    /// Formatting of the character at a position. `base` is what the style of
    /// the paragraph gives.
    fn look(&mut self, position: u32, base: &RunProps) -> Look {
        let lists = self.file.characters(position).lists;
        let lists = self.affordable(lists);
        let mut props = RunProps::default();
        let mut marks = RunMarks::default();
        let styles = &self.sheet.styles;
        let inherited = |own: &RunProps| {
            let style = RunProps {
                style: own.style.clone(),
                ..Default::default()
            };
            styles.resolve_run(base, &style)
        };
        for list in lists {
            self.ctx.run(list, &inherited, &mut props, &mut marks);
        }
        let mut changes = Vec::new();
        if !self.accept_changes {
            // What authors do with text of their own is part of inserting it.
            let formatted = marks
                .formatted
                .filter(|_| marks.formatted != marks.inserted);
            let all = [
                (ChangeKind::Inserted, marks.inserted),
                (ChangeKind::Deleted, marks.deleted),
                (ChangeKind::Formatted, formatted),
            ];
            for (kind, author) in all {
                if let Some(author) = author {
                    let author = self.author(author);
                    changes.push(Change { kind, author });
                }
            }
        }
        Look {
            props,
            marks,
            changes,
        }
    }

    fn runs(&mut self, range: Range<u32>, base: &RunProps, out: &mut Vec<Run>) {
        let mut position = range.start;
        while position < range.end {
            let end = self.file.characters(position).end;
            let end = end.clamp(position + 1, range.end);
            let look = self.look(position, base);
            if !(self.accept_changes && look.marks.deleted.is_some()) {
                self.stretch(position..end, &look, out);
            }
            position = end;
        }
    }

    /// Reads characters that share their formatting.
    fn stretch(&mut self, range: Range<u32>, look: &Look, out: &mut Vec<Run>) {
        // Whether the last run takes more content.
        let mut open = false;
        let mut text: Vec<u16> = Vec::new();
        let file = self.file;
        let units = &file.text[range.start as usize..range.end as usize];
        for (position, unit) in (range.start..).zip(units.iter().copied()) {
            let reference = self.references.get(&position).copied();
            if unit >= 0x20 && reference.is_none() && look.marks.symbol.is_none() {
                text.push(unit);
                continue;
            }
            self.flush(&mut text, look, &mut open, out);
            if let Some((kind, index)) = reference
                && self.note_label.is_none()
            {
                let is_numbered = unit == NOTE_NUMBER;
                if !is_numbered {
                    let own = String::from_utf16_lossy(&[unit]);
                    self.push(Inline::Text(own), look, &mut open, out);
                }
                for item in self.note(kind, index, is_numbered) {
                    self.push(item, look, &mut open, out);
                }
                continue;
            }
            let is_special = look.marks.is_special;
            let item = match unit {
                TAB => Inline::Tab,
                LINE_BREAK => Inline::Break(BreakKind::Line),
                PAGE_BREAK => Inline::Break(BreakKind::Page),
                COLUMN_BREAK => Inline::Break(BreakKind::Column),
                FIXED_HYPHEN => Inline::Text("\u{2011}".into()),
                SOFT_HYPHEN => Inline::Text("\u{AD}".into()),
                FIELD_START => {
                    open = false;
                    let name = self.field_names.get(&position).copied();
                    let field = Field {
                        name,
                        ..Field::default()
                    };
                    if !self.around.fields.begin(field) {
                        let message = "fields inside of too many others show all of their text";
                        self.ctx.unsupported("doc.field", message);
                    }
                    continue;
                }
                FIELD_RESULT => {
                    open = false;
                    self.start_result();
                    continue;
                }
                FIELD_END => {
                    open = false;
                    self.end_field(look, out);
                    continue;
                }
                NOTE_NUMBER if is_special => match self.note_label.clone().flatten() {
                    Some(label) => label,
                    None => continue,
                },
                COMMENT if is_special => {
                    let message = "a comment was dropped";
                    self.ctx.unsupported("doc.comment", message);
                    continue;
                }
                PICTURE if is_special => {
                    open = false;
                    self.picture(look, out);
                    continue;
                }
                SHAPE if is_special => {
                    if !self.around.fields.keep_content() {
                        continue;
                    }
                    let in_line = self.in_shape_field();
                    match self.floating(position, in_line) {
                        Some(drawing) => Inline::Drawing(Arc::new(drawing)),
                        None => continue,
                    }
                }
                _ => match look.marks.symbol {
                    Some((font, code)) if is_special => {
                        let mut props = look.props.clone();
                        props.font = self.ctx.font(font).or(props.font);
                        let text = Inline::Text(String::from_utf16_lossy(&[code]));
                        if self.around.fields.gate() == Gate::Keep {
                            out.push(self.new_run(&props, &look.changes, text));
                            open = false;
                        }
                        continue;
                    }
                    _ if unit >= 0x20 => {
                        text.push(unit);
                        continue;
                    }
                    _ => continue,
                },
            };
            self.push(item, look, &mut open, out);
        }
        self.flush(&mut text, look, &mut open, out);
    }

    /// Ends a piece of plain text.
    fn flush(&mut self, text: &mut Vec<u16>, look: &Look, open: &mut bool, out: &mut Vec<Run>) {
        if text.is_empty() {
            return;
        }
        let plain = String::from_utf16_lossy(text);
        text.clear();
        if let Some(field) = self.around.fields.innermost().filter(|f| !f.in_result) {
            field.instruction.push((plain, look.props.clone()));
            return;
        }
        self.push(Inline::Text(plain), look, open, out);
    }

    /// Adds an item, if the fields around it show it. `open` tells whether the
    /// last run has the same formatting.
    fn push(&mut self, item: Inline, look: &Look, open: &mut bool, out: &mut Vec<Run>) {
        let item = match self.around.fields.gate() {
            Gate::Keep => item,
            Gate::Drop => return,
            Gate::Replace(kind) => Inline::Field(kind),
        };
        match out.last_mut().filter(|_| *open) {
            Some(run) => run.content.push(item),
            None => out.push(self.new_run(&look.props, &look.changes, item)),
        }
        *open = true;
    }

    fn new_run(&self, props: &RunProps, changes: &[Change], item: Inline) -> Run {
        let mut props = props.clone();
        // Word shows the links of an index as plain text.
        if self.around.fields.in_index() {
            props.style = None;
        }
        Run {
            props: props.into(),
            changes: changes.to_vec(),
            paragraph_style: None,
            link: self.around.fields.link().cloned(),
            content: vec![item],
            tag: 0,
        }
    }

    fn start_result(&mut self) {
        if let Some(field) = self.around.fields.innermost() {
            field.start_result(|name| {
                let message = format!("field format {name} is written as decimal");
                self.ctx.approximated("doc.field-format", message);
            });
        }
    }

    fn end_field(&mut self, look: &Look, out: &mut Vec<Run>) {
        let without_result = self.around.fields.innermost().is_some_and(|f| !f.in_result);
        if without_result {
            self.start_result();
        }
        let Some(field) = self.around.fields.end() else {
            return;
        };
        let new_run = |item| self.new_run(&look.props, &look.changes, item);
        if let Some(checked) = field.check_box
            && self.around.fields.keep_content()
        {
            let symbol = if checked { "\u{2612}" } else { "\u{2610}" };
            out.push(new_run(Inline::Text(symbol.into())));
        }
        // A computed field without a stored result still has a value.
        if let Some(kind) = field.computed.filter(|_| !field.emitted)
            && self.around.fields.keep_content()
        {
            out.push(new_run(Inline::Field(kind)));
        }
        if without_result && field.is_equation && self.around.fields.keep_content() {
            let new_run = |props: &RunProps, item| self.new_run(props, &look.changes, item);
            match Equation::new(&field.instruction, new_run) {
                Some(Equation::Raised(mut runs)) => out.append(&mut runs),
                Some(Equation::Ruby(ruby)) if ruby.text.is_empty() => out.extend(ruby.base),
                Some(Equation::Ruby(ruby)) => {
                    let props = ruby.base.first().or(ruby.text.first());
                    let props = props.map(|run| run.props.clone()).unwrap_or_default();
                    out.push(new_run(&props, Inline::Ruby(Arc::new(ruby))));
                }
                None => self.ctx.unsupported(
                    "doc.equation-field",
                    "an EQ field was dropped, except for raised, lowered and combined text",
                ),
            }
        }
    }

    /// Reads what a picture character stands for.
    fn picture(&mut self, look: &Look, out: &mut Vec<Run>) {
        let Some(place) = look.marks.picture else {
            return;
        };
        if look.marks.is_data {
            let data = self.file.data.get(place as usize..).unwrap_or_default();
            match form_field(data) {
                Some(FormField::CheckBox(checked)) => {
                    if let Some(field) = self.around.fields.innermost() {
                        field.check_box = Some(checked);
                    }
                }
                Some(FormField::Choice(text)) => {
                    let mut around = self.around.fields.clone();
                    around.end();
                    if around.keep_content() {
                        let item = Inline::Text(text);
                        out.push(self.new_run(&look.props, &look.changes, item));
                    }
                }
                None => {}
            }
            return;
        }
        // The field of a shape in the text also has an empty picture.
        if !self.around.fields.keep_content() || self.in_shape_field() {
            return;
        }
        let drawing = match look.marks.is_object && self.file.objects.contains_key(&place) {
            true => self.object_picture(place),
            false => self.inline_picture(place),
        };
        if let Some(drawing) = drawing {
            let item = Inline::Drawing(Arc::new(drawing));
            out.push(self.new_run(&look.props, &look.changes, item));
        }
    }

    /// Whether the text is in a field that puts a shape into the line.
    fn in_shape_field(&self) -> bool {
        self.around.fields.iter().any(|field| {
            let start = field.instruction.first();
            field.name == Some("SHAPE")
                || start.is_some_and(|(text, _)| text.trim_start().starts_with("SHAPE "))
        })
    }

    /// Reads a note. Returns its number and the place where it is attached to
    /// the text.
    fn note(&mut self, kind: usize, index: usize, is_numbered: bool) -> Vec<Inline> {
        let rule = self.note_rules[kind];
        // Endnotes are not on the page that refers to them.
        let by_page = rule.restart == Restart::Page && kind == 0 && is_numbered;
        let label = is_numbered.then(|| {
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
        let mut out: Vec<Inline> = label.iter().cloned().collect();
        let Some(story) = self.note_texts[kind].get(index).cloned() else {
            let message = "a note without content was dropped";
            self.ctx.unsupported("doc.note", message);
            return out;
        };
        self.note_label = Some(label);
        let blocks = self.separate(story);
        self.note_label = None;
        out.push(Inline::Note(self.notes.len()));
        self.notes.push(Note {
            kind: [NoteKind::Footnote, NoteKind::Endnote][kind],
            by_page,
            blocks,
        });
        out
    }
}

/// The ranges of a table whose positions count from the start of a story.
/// Finds the names of the fields that are not shown as they are stored (`Plcfld`
/// in MS-DOC 2.8.25). The instructions have them in the language of the author.
fn field_names(file: &DocFile) -> HashMap<u32, &'static str> {
    let stories = &file.stories;
    let tables = [
        (Part::BodyFields, &stories.body),
        (Part::HeaderFields, &stories.headers),
        (Part::FootnoteFields, &stories.footnotes),
        (Part::EndnoteFields, &stories.endnotes),
        (Part::BoxFields, &stories.boxes),
        (Part::HeaderBoxFields, &stories.header_boxes),
    ];
    let mut names = HashMap::new();
    for (part, story) in tables {
        let marks = Plc::new(file.part(part), 2);
        for i in 0..marks.len() {
            let (Some(position), Some(&[mark, kind])) = (marks.position(i), marks.data(i)) else {
                continue;
            };
            let name = match kind {
                4 => "XE",
                6 => "SET",
                8 => "INDEX",
                9 => "TC",
                11 => "RD",
                13 => "TOC",
                26 => "NUMPAGES",
                33 => "PAGE",
                38 => "ASK",
                49 => "EQ",
                74 => "TA",
                77 => "PRIVATE",
                88 => "HYPERLINK",
                95 => "SHAPE",
                96 => "BIBLIOGRAPHY",
                _ => continue,
            };
            if u16::from(mark & 0x1F) == FIELD_START {
                names.insert(story.start.saturating_add(position), name);
            }
        }
    }
    names
}

pub(crate) fn shifted(table: Plc, story: &Range<u32>) -> Vec<Range<u32>> {
    let shift = |v: u32| story.start.saturating_add(v).min(story.end);
    let ranges = table.ranges().into_iter();
    ranges.map(|r| shift(r.start)..shift(r.end)).collect()
}

/// A story without the paragraph mark that Word adds to it.
fn without_guard(story: Range<u32>) -> Range<u32> {
    story.start..(story.end - 1).max(story.start + 1)
}
