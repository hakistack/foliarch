//! Reader for the content of text documents.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::drawing::Drawing;
use foliarch_core::sheet::Surroundings;
use foliarch_core::word::{
    Block, BreakKind, Change, ChangeKind, FieldKind, Frame, Inline, LineNumbers, LineSpacing,
    LinkTarget, List, Note, NoteKind, NumberFormat, Numbering, PageObject, Paragraph,
    ParagraphProps, ParagraphSpace, RowHeight, Ruby, RubyAlign, Run, RunProps, Section,
    SectionStart, TextColumn, TextDirection,
};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Result, Twips};
use roxmltree::{Node, NodeId};

use crate::document::Rules;
use crate::graphic::Files;
use crate::list::{Lists, MAX_LEVELS, Place, format};
use crate::paragraph::{ParagraphLook, TextLook, look};
use crate::style::Styles;
use crate::xml::{child, children, get, is, is_true, local, number};

/// Deepest nesting of tables, sections, lists and frames that is read.
const MAX_DEPTH: usize = 48;
/// Most spaces that one element stands for.
const MAX_SPACES: usize = 1000;

/// Blocks that belong together, such as those of a cell.
#[derive(Default)]
pub(crate) struct Out {
    pub blocks: Vec<Block>,
    /// Whether they are the body, where pages can start.
    pub is_body: bool,
    /// Break before the next block.
    pub pending: Option<BreakKind>,
    /// Space below the last table.
    pub space: Twips,
    /// Change of the end of the last paragraph.
    mark_above: Option<ChangeKind>,
}

/// What surrounds text in a paragraph.
#[derive(Clone, Default)]
pub(crate) struct Span {
    look: TextLook,
    link: Option<Arc<LinkTarget>>,
}

/// A paragraph that is being read.
pub(crate) struct Open<'d> {
    pub model: Paragraph,
    pub look: Rc<ParagraphLook<'d>>,
    /// Whether space that follows does not count.
    after_space: bool,
}

/// A tracked change.
/// Most changes that text can be part of; it has a copy of each.
const MAX_ACTIVE: usize = 64;
/// Most deletions inside of each other.
const MAX_DELETIONS: usize = 16;

struct Region<'d, 'x> {
    change: Change,
    /// Text that it removed.
    content: Option<Node<'d, 'x>>,
}

/// How a kind of notes is numbered.
#[derive(Clone, Copy, Default)]
struct NoteRule<'d> {
    prefix: &'d str,
    suffix: &'d str,
    format: Option<NumberFormat>,
    /// Number of the first note.
    first: u32,
    by_page: bool,
    in_text: Option<&'d str>,
    in_note: Option<&'d str>,
}

/// What the reader found besides the text.
pub(crate) struct Found {
    pub lists: HashMap<u32, List>,
    pub bullets: HashMap<u32, Arc<Drawing>>,
    pub notes: Vec<Note>,
    pub change_authors: Vec<String>,
    pub has_even_headers: bool,
    pub mirrors_margins: bool,
    pub page_objects: Vec<PageObject>,
}

pub(crate) struct Reader<'a, 'f, 'd, 'x> {
    /// The styles of the body and those of headers and footers.
    pub all_styles: [&'a Styles<'d, 'x>; 2],
    /// Those of the text that is read.
    pub styles: &'a Styles<'d, 'x>,
    base: RunProps,
    pub rules: Rules,
    pub files: Files<'f>,
    pub around: &'a Surroundings<'a>,
    pub title: Option<&'a str>,
    pub diagnostics: &'a mut Diagnostics,
    /// By whether they are in margins and read from right to left, and the name.
    looks: HashMap<(bool, bool, Option<&'d str>), Rc<ParagraphLook<'d>>>,
    /// Formats of master pages that were read, and whether they read from right to left.
    pub page_formats: HashMap<Option<&'d str>, (Section, bool)>,
    /// Bytes that content takes of which there are several copies.
    memory: u64,
    lists: Lists<'d, 'x>,
    pub bullets: HashMap<u32, Arc<Drawing>>,
    note_rules: [NoteRule<'d>; 2],
    note_counts: [u32; 2],
    notes: Vec<Note>,
    changes: HashMap<&'d str, Region<'d, 'x>>,
    /// Starts of fields whose instruction is part of the text.
    instructed: HashSet<NodeId>,
    /// The paragraph that a page has been started for.
    started: Option<NodeId>,
    /// How many instructions the text is in.
    instructions: usize,
    /// Changes that the text is part of.
    active: Vec<(&'d str, Change)>,
    change_authors: Vec<String>,
    /// Width of the text in twips.
    pub available: i32,
    /// Space that sections leave at the left and right.
    pub inset: [Twips; 2],
    pub page_rtl: bool,
    /// Objects that wait for the next paragraph.
    pub waiting: Vec<Inline>,
    sections: Vec<Section>,
    /// Format of the current page, without content.
    pub page: Section,
    pub line_numbers: Option<LineNumbers>,
    pub has_even_headers: bool,
    pub mirrors_margins: bool,
    pub page_objects: Vec<PageObject>,
    depth: usize,
    /// Whether the text is in a cell, and how many cells there were.
    pub in_cell: bool,
    pub cells: usize,
}

impl<'a, 'f, 'd: 'a, 'x: 'd> Reader<'a, 'f, 'd, 'x> {
    pub fn new(
        [body, masters]: [&'a Styles<'d, 'x>; 2],
        base: RunProps,
        rules: Rules,
        files: Files<'f>,
        around: &'a Surroundings<'a>,
        title: Option<&'a str>,
        diagnostics: &'a mut Diagnostics,
    ) -> Self {
        Self {
            all_styles: [body, masters],
            styles: body,
            base,
            rules,
            files,
            around,
            title,
            diagnostics,
            looks: HashMap::new(),
            page_formats: HashMap::new(),
            memory: 0,
            lists: Lists::new(),
            bullets: HashMap::new(),
            note_rules: note_rules(masters),
            note_counts: [0; 2],
            notes: Vec::new(),
            changes: HashMap::new(),
            instructed: HashSet::new(),
            started: None,
            instructions: 0,
            active: Vec::new(),
            change_authors: Vec::new(),
            available: 1,
            inset: [Twips::ZERO; 2],
            page_rtl: false,
            waiting: Vec::new(),
            sections: Vec::new(),
            page: Section::default(),
            line_numbers: None,
            has_even_headers: false,
            mirrors_margins: false,
            page_objects: Vec::new(),
            depth: 0,
            in_cell: false,
            cells: 0,
        }
    }

    pub fn dropped(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Unsupported, code, message);
    }

    pub fn approximated(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Approximated, code, message);
    }

    /// Reads the body, `office:text`.
    pub fn document(&mut self, n: Node<'d, 'x>) -> Result<Vec<Section>> {
        self.read_changes(n);
        self.read_fields(n);
        self.page = self.page_format(None)?;
        self.available = text_width(&self.page);
        self.sections.push(self.page.clone());
        let mut out = Out {
            is_body: true,
            ..Default::default()
        };
        self.blocks(n.children(), None, &mut out)?;
        if !self.waiting.is_empty() {
            let look = self.look(None);
            let mut open = self.open(&look, look.props.clone(), &mut out);
            open.model.runs.extend(self.waiting.drain(..).map(run_of));
            self.close(open, &mut out);
        }
        self.flush(&mut out);
        let is_blank = |section: &Section| {
            section.start == SectionStart::Continuous && section.blocks.is_empty()
        };
        while self.sections.len() > 1 && self.sections.pop_if(|own| is_blank(own)).is_some() {}
        let has_endnotes = self.notes.iter().any(|note| note.kind == NoteKind::Endnote);
        if has_endnotes && !self.rules.continuous_endnotes {
            // They have pages of their own.
            const NAME: &str = "Endnote";
            let own = self.page_format(Some(NAME))?;
            self.sections.push(own);
        }
        Ok(std::mem::take(&mut self.sections))
    }

    pub fn finish(self) -> Found {
        Found {
            lists: self.lists.model,
            bullets: self.bullets,
            notes: self.notes,
            change_authors: self.change_authors,
            has_even_headers: self.has_even_headers,
            mirrors_margins: self.mirrors_margins,
            page_objects: self.page_objects,
        }
    }

    fn flush(&mut self, out: &mut Out) {
        if let Some(section) = self.sections.last_mut() {
            section.blocks.append(&mut out.blocks);
        }
    }

    /// Starts a page with a format.
    pub fn start_page(
        &mut self,
        master: &'d str,
        number: Option<u32>,
        out: &mut Out,
    ) -> Result<()> {
        self.flush(out);
        out.pending = None;
        self.page = self.page_format(Some(master))?;
        self.available = text_width(&self.page);
        let mut section = self.page.clone();
        section.page_number_start = number.filter(|number| *number > 0);
        // The first page has the format of the first paragraph.
        if self.sections.len() == 1 && self.sections[0].blocks.is_empty() {
            self.sections.clear();
        }
        self.sections.push(section);
        Ok(())
    }

    /// Whether the text is in a header or footer, whose styles have names of their own.
    fn in_margin(&self) -> bool {
        std::ptr::eq(self.styles, self.all_styles[1])
    }

    /// Counts what more copies of an element take.
    pub fn charge(&mut self, n: Node, copies: usize) -> Result<()> {
        let sizes = n.descendants().map(|n| match n.is_text() {
            true => n.text().map_or(0, str::len) as u64,
            false => 256,
        });
        let size = sizes.sum::<u64>().saturating_mul(copies as u64);
        self.memory = self.memory.saturating_add(size);
        let max = self.files.limits.max_expanded_bytes;
        match self.memory > max {
            true => Err(Error::LimitExceeded {
                limit: "max_expanded_bytes",
                max,
            }),
            false => Ok(()),
        }
    }

    pub fn look(&mut self, name: Option<&'d str>) -> Rc<ParagraphLook<'d>> {
        let (styles, base, rtl) = (self.styles, &self.base, self.page_rtl);
        let known = self.looks.entry((self.in_margin(), rtl, name));
        known
            .or_insert_with(|| Rc::new(look(styles, base, name, rtl)))
            .clone()
    }

    /// Reads blocks, such as the children of an element.
    pub fn blocks(
        &mut self,
        all: impl IntoIterator<Item = Node<'d, 'x>>,
        mut list: Option<&mut Place<'d>>,
        out: &mut Out,
    ) -> Result<()> {
        if self.depth >= MAX_DEPTH {
            self.dropped("odt.depth", "content in too many levels was dropped");
            return Ok(());
        }
        self.depth += 1;
        for n in all.into_iter().filter(Node::is_element) {
            if is(n, "table:table") {
                self.table(n, out)?;
                continue;
            }
            if !local(n, "draw").is_empty() {
                let object = self.drawing(n, None, &ParagraphProps::default())?;
                self.waiting.extend(object);
                continue;
            }
            match local(n, "text") {
                "p" | "h" => self.paragraph(n, list.as_deref_mut(), out)?,
                "list" => self.list(n, list.as_deref(), out)?,
                "numbered-paragraph" => {
                    let mut place = self.lists.enter(self.styles, self.in_margin(), n, None);
                    let level: usize = number(n, "text:level").unwrap_or(1);
                    place.level = level.clamp(1, MAX_LEVELS) - 1;
                    place.start = number(n, "text:start-value");
                    place.is_item = true;
                    self.blocks(n.children(), Some(&mut place), out)?;
                }
                "section" | "index-title" => self.section(n, n, out)?,
                "table-of-content" | "illustration-index" | "table-index" | "object-index"
                | "user-index" | "alphabetical-index" | "bibliography" => {
                    if let Some(body) = child(n, "text:index-body") {
                        self.section(n, body, out)?;
                    }
                }
                "change-start" => self.start_change(n),
                "change-end" => self.end_change(n),
                "change" => self.deleted_blocks(n, out)?,
                _ => {}
            }
        }
        self.depth -= 1;
        Ok(())
    }

    fn list(&mut self, n: Node<'d, 'x>, outer: Option<&Place<'d>>, out: &mut Out) -> Result<()> {
        let mut place = self.lists.enter(self.styles, self.in_margin(), n, outer);
        for n in n.children() {
            match local(n, "text") {
                "list-item" => {
                    place.start = number(n, "text:start-value");
                    place.is_item = true;
                }
                "list-header" => place.is_item = false,
                _ => continue,
            }
            self.blocks(n.children(), Some(&mut place), out)?;
        }
        Ok(())
    }

    /// Reads a section or an index, whose content is in `body`.
    fn section(&mut self, n: Node<'d, 'x>, body: Node<'d, 'x>, out: &mut Out) -> Result<()> {
        const KIND: &str = "style:section-properties";
        let is_hidden = match get(n, "text:display") {
            Some("none") => true,
            Some("condition") => is_true(get(n, "text:is-hidden")),
            _ => false,
        };
        if is_hidden {
            return Ok(());
        }
        let chain = self.styles.chain("section", get(n, "text:style-name"));
        // A section in another one takes its margins from there or replaces them,
        // but they do not add up (`SwSectionFormat`).
        let before = self.inset;
        let side = |name, around| {
            let side = chain.get(KIND, name).and_then(crate::xml::length);
            side.unwrap_or(around)
        };
        let sides = [
            side("fo:margin-left", before[0]),
            side("fo:margin-right", before[1]),
        ];
        let look = chain.properties(KIND).next();
        if look.is_some_and(|n| child(n, "style:background-image").is_some_and(has_picture))
            || chain
                .get(KIND, "fo:background-color")
                .is_some_and(|v| v != "transparent")
        {
            self.dropped(
                "odt.section-look",
                "the background of a section was dropped",
            );
        }
        let columns = chain
            .properties(KIND)
            .find_map(|n| child(n, "style:columns"));
        let first = body.children().find(Node::is_element);
        let first = first.filter(|n| matches!(local(*n, "text"), "p" | "h"));
        if out.is_body
            && columns.is_some()
            && let Some(first) = first
        {
            let look = self.look(get(first, "text:style-name"));
            if let Some(master) = look.master {
                self.start_page(master, look.page_number, out)?;
                self.started = Some(first.id());
            }
        }
        let room = self.available - sides[0].0 - sides[1].0;
        let columns = columns.map(|n| columns_of(n, room));
        let columns = columns.filter(|(columns, _)| columns.len() > 1);
        self.inset = sides;
        let Some((columns, has_line)) = columns else {
            self.blocks(body.children(), None, out)?;
            self.inset = before;
            return Ok(());
        };
        if !out.is_body || !self.page.columns.is_empty() {
            let message = "the columns of a section inside of something else were joined";
            self.approximated("odt.columns", message);
            self.blocks(body.children(), None, out)?;
            self.inset = before;
            return Ok(());
        }
        self.flush(out);
        let width = std::mem::replace(&mut self.available, columns[0].width.0);
        let mut own = self.page.clone();
        own.start = SectionStart::Continuous;
        own.columns = columns;
        own.column_line = has_line;
        own.fills_columns = is_true(chain.get(KIND, "text:dont-balance-text-columns"));
        if let Some(following) = &mut own.following {
            following.columns.clone_from(&own.columns);
            following.column_line = has_line;
        }
        self.inset = [Twips::ZERO; 2];
        let page = self.page.page;
        self.sections.push(own);
        self.blocks(body.children(), None, out)?;
        self.flush(out);
        self.inset = before;
        if self.page.page == page {
            self.available = width;
        }
        let mut after = self.page.clone();
        after.start = SectionStart::Continuous;
        self.sections.push(after);
        Ok(())
    }

    // Paragraphs

    /// Formatting of a paragraph with the place in its list.
    fn props(
        &mut self,
        n: Node<'d, 'x>,
        look: &ParagraphLook<'d>,
        list: Option<&mut Place<'d>>,
    ) -> ParagraphProps {
        let mut props = look.props.clone();
        let size = look.run.size.unwrap_or_default();
        let styles = self.styles;
        let mut found = None;
        let is_heading = is(n, "text:h");
        let outline: Option<u8> = number(n, "text:outline-level").filter(|_| is_heading);
        if is_heading {
            props.outline_level = Some(outline.unwrap_or(1).clamp(1, 9) - 1);
        }
        if let Some(place) = list {
            let in_margin = self.in_margin();
            let name = Lists::style(place, look.common_list, look.own_list);
            let levels = name
                .and_then(|name| Some((name, self.lists.levels(styles, in_margin, name, size)?)));
            let levels = levels.map(|(name, levels)| (name, levels.clone()));
            if let Some((name, levels)) = levels
                && let Some(level) = levels.get(place.level)
            {
                let is_own = look.own_list.is_some() || name != look.common_list.unwrap_or("");
                let id = place
                    .is_item
                    .then(|| self.lists.instance(place, (in_margin, name, size), &levels));
                found = Some((id, place.level, level.clone(), is_own, place.is_item));
            }
            place.is_item = false;
            place.start = None;
        } else if is_heading
            && look.own_list != Some("")
            && look.common_list.is_none_or(str::is_empty)
        {
            let level = look.outline_level;
            let level = level.or(outline.filter(|_| self.rules.levels_yield_numbers));
            let start = is_true(get(n, "text:restart-numbering"))
                .then(|| number(n, "text:start-value").unwrap_or(1));
            let is_counted = !is_true(get(n, "text:is-list-header"));
            if let Some(level) = level.map(|level| usize::from(level) - 1)
                && let Some((id, own)) = self.lists.heading(styles, size, level, start)
            {
                let id = id.filter(|_| is_counted);
                found = Some((id, level, own, false, is_counted));
            }
        }
        if let Some((id, index, level, is_own, is_item)) = found {
            // `SwTextNode::GetFirstLineOfsWithNum`
            let start = props.indent_start.unwrap_or_default();
            let first = props
                .first_line
                .filter(|_| is_item && !self.rules.lists_set_first_lines);
            let first = first.unwrap_or_default();
            let hanging = if is_item {
                level.indents[1]
            } else {
                Twips::ZERO
            };
            let beats = look.beats_list[usize::from(!is_own)];
            let (start, first) = match level.adds_indents {
                true => (level.indents[0] + start, hanging + first),
                false => (
                    if beats[0] { start } else { level.indents[0] },
                    if beats[1] { first } else { hanging },
                ),
            };
            props.indent_start = Some(start);
            props.first_line = Some(first);
            if let Some(tab) = level.tab.filter(|_| id.is_some()) {
                let from = if self.rules.tabs_from_indent {
                    start
                } else {
                    Twips::ZERO
                };
                props.tabs.set(foliarch_core::word::TabStop {
                    position: tab - from,
                    align: foliarch_core::word::TabAlign::Start,
                    leader: None,
                });
            }
            if let Some(id) = id {
                props.numbering.num_id = Some(id);
                props.numbering.level = Some(index as u8);
                if let Some(picture) = level.picture {
                    self.bullet(id, index, picture);
                }
            }
        }
        let add = |own: &mut Option<Twips>, more: Twips| {
            *own = Some(own.unwrap_or_default() + more);
        };
        add(&mut props.indent_start, self.inset[0] + look.edges[0]);
        add(&mut props.indent_end, self.inset[1] + look.edges[1]);
        props
    }

    /// Replaces the label of a level with a picture.
    fn bullet(&mut self, id: u32, level: usize, picture: Node<'d, 'x>) {
        let list = self.lists.model.get(&id);
        let is_known = list
            .and_then(|list| list.levels.get(level)?.picture)
            .is_some();
        if is_known {
            return;
        }
        let picture = self.list_picture(picture);
        let key = self.bullets.len() as u32 + 1;
        if let Some(picture) = picture
            && let Some(list) = self.lists.model.get_mut(&id)
            && let Some(level) = list.levels.get_mut(level)
        {
            self.bullets.insert(key, picture);
            level.picture = Some(key);
        }
    }

    fn list_picture(&mut self, n: Node<'d, 'x>) -> Option<Arc<Drawing>> {
        let own = child(n, "style:list-level-properties");
        let size = |name| {
            let size = own.and_then(|n| get(n, name)).and_then(crate::xml::length);
            size.filter(|size| *size > Twips::ZERO)
                .unwrap_or(Twips(200))
        };
        let picture = self.files.picture(n, "", None, self.diagnostics).ok()??;
        Some(Arc::new(Drawing::new(
            picture,
            size("fo:width"),
            size("fo:height"),
        )))
    }

    fn open(
        &mut self,
        look: &Rc<ParagraphLook<'d>>,
        mut props: ParagraphProps,
        out: &mut Out,
    ) -> Open<'d> {
        let space = std::mem::take(&mut out.space);
        if space > Twips::ZERO {
            let own = match props.space_before {
                Some(ParagraphSpace::Fixed(own)) => own,
                _ => Twips::ZERO,
            };
            props.space_before = Some(ParagraphSpace::Fixed(own + space));
        }
        let mut open = Open {
            model: Paragraph {
                props: props.into(),
                mark: look.own.clone().into(),
                start_change: out.mark_above.take(),
                ..Default::default()
            },
            look: look.clone(),
            after_space: true,
        };
        let pending = out.pending.take().filter(|_| out.is_body);
        let own_break = look.break_before.filter(|_| out.is_body).or(pending);
        let starts = own_break.is_some()
            || out.blocks.is_empty() && {
                let section = self.sections.last().filter(|_| out.is_body);
                section.is_none_or(|section| {
                    section.blocks.is_empty() && section.start != SectionStart::Continuous
                })
            };
        if starts && !self.rules.space_at_start {
            open.model.props.space_before = Some(ParagraphSpace::Fixed(Twips::ZERO));
        }
        if out.is_body {
            match own_break {
                Some(BreakKind::Page) => open.model.props.page_break_before = Some(true),
                Some(kind) => open.model.runs.push(run_of(Inline::Break(kind))),
                None => {}
            }
        }
        open.model.runs.extend(self.waiting.drain(..).map(run_of));
        open
    }

    fn close(&mut self, mut open: Open<'d>, out: &mut Out) {
        let own = self
            .active
            .iter()
            .rfind(|(_, change)| change.kind.adds() || change.kind.removes());
        open.model.mark_change = own.map(|(_, change)| *change);
        out.mark_above = open.model.mark_change.map(|change| change.kind);
        if let Some(cap) = open.look.drop_cap {
            let frame = self.drop_cap(&mut open, cap);
            out.blocks.extend(frame);
        }
        if out.is_body {
            out.pending = open.look.break_after;
        }
        out.blocks.push(Block::Paragraph(open.model));
    }

    fn paragraph(
        &mut self,
        n: Node<'d, 'x>,
        list: Option<&mut Place<'d>>,
        out: &mut Out,
    ) -> Result<()> {
        let is_hidden =
            |n: Node| is(n, "text:hidden-paragraph") && is_true(get(n, "text:is-hidden"));
        if n.children().any(is_hidden) {
            return Ok(());
        }
        let mut look = self.look(get(n, "text:style-name"));
        if out.is_body
            && let Some(master) = look.master
        {
            // A section with columns on it has started that page already.
            if self.started.take() != Some(n.id()) {
                self.start_page(master, look.page_number, out)?;
                // The page can read in the other direction.
                look = self.look(get(n, "text:style-name"));
            }
        }
        let props = self.props(n, &look, list);
        let mut open = self.open(&look, props, out);
        let span = Span {
            look: TextLook::of(&look),
            link: None,
        };
        self.inline(n, &span, &mut open, out)?;
        self.close(open, out);
        Ok(())
    }

    /// Takes the first letters out of a paragraph and makes them large.
    fn drop_cap(
        &mut self,
        open: &mut Open<'d>,
        (lines, count, distance): (u32, usize, Twips),
    ) -> Option<Block> {
        let run = open
            .model
            .runs
            .iter_mut()
            .find(|run| !run.content.is_empty())?;
        let Some(Inline::Text(text)) = run.content.first_mut() else {
            return None;
        };
        let end = text
            .char_indices()
            .nth(count)
            .map_or(text.len(), |(i, _)| i);
        let rest = text.split_off(end);
        let letters = std::mem::replace(text, rest);
        let mut props = run.props.clone();
        let size = f64::from(props.size.or(open.look.run.size).unwrap_or(Twips(240)).0);
        let line = match open.model.props.line_height.spacing() {
            LineSpacing::Exact(height) => f64::from(height.0),
            LineSpacing::AtLeast(height) => f64::from(height.0).max(size * 1.15),
            LineSpacing::Multiple(part) => size * 1.15 * f64::from(part) / 240.0,
            LineSpacing::Leading(space) => size * 1.15 + f64::from(space.0),
        };
        // Capitals take about two thirds of the size of a font.
        let own = (line * f64::from(lines - 1) + size * 0.66) / 0.66;
        props.size = Some(Twips(own as i32));
        let height = Twips((line * f64::from(lines)) as i32);
        let mut model = Paragraph {
            mark: props.clone(),
            runs: vec![Run {
                props,
                content: vec![Inline::Text(letters)],
                ..Default::default()
            }],
            ..Default::default()
        };
        model.props.line_height = LineSpacing::Exact(height).into();
        model.props.style.clone_from(&open.model.props.style);
        let mut placement = crate::anchor::beside();
        placement.distance[2] = distance;
        Some(Block::Frame(Frame {
            placement,
            width: None,
            height: Some(RowHeight::Exact(height)),
            direction: TextDirection::Horizontal,
            blocks: vec![Block::Paragraph(model)],
        }))
    }

    fn push(&self, span: &Span, open: &mut Open, content: Inline) {
        if self.instructions > 0 {
            return;
        }
        let changes: Vec<_> = self.active.iter().map(|(_, change)| *change).collect();
        if let Some(last) = open.model.runs.last_mut()
            && *last.props == span.look.own
            && last.changes == changes
            && last.link == span.link
        {
            if let (Some(Inline::Text(text)), Inline::Text(more)) =
                (last.content.last_mut(), &content)
            {
                text.push_str(more);
            } else {
                last.content.push(content);
            }
            return;
        }
        open.model.runs.push(Run {
            props: span.look.own.clone().into(),
            changes,
            paragraph_style: None,
            link: span.link.clone(),
            content: vec![content],
            tag: 0,
        });
    }

    fn text(&self, text: &str, span: &Span, open: &mut Open) {
        let mut own = String::with_capacity(text.len());
        for c in text.chars() {
            let is_space = matches!(c, ' ' | '\t' | '\n' | '\r');
            if !is_space {
                own.push(c);
            } else if !open.after_space {
                own.push(' ');
            }
            open.after_space = is_space;
        }
        if !own.is_empty() {
            self.push(span, open, Inline::Text(own));
        }
    }

    /// Reads the content of a paragraph.
    fn inline(
        &mut self,
        parent: Node<'d, 'x>,
        span: &Span,
        open: &mut Open<'d>,
        out: &mut Out,
    ) -> Result<()> {
        for n in parent.children() {
            if n.is_text() {
                self.text(n.text().unwrap_or_default(), span, open);
                continue;
            }
            let kind = local(n, "text");
            if kind.is_empty() {
                if is(n, "draw:a") {
                    let link = get(n, "xlink:href").map(target);
                    for n in n.children().filter(Node::is_element) {
                        self.object(n, span, link.clone(), open)?;
                    }
                } else if !local(n, "draw").is_empty() {
                    self.object(n, span, None, open)?;
                } else if is(n, "loext:content-control") {
                    self.inline(n, span, open, out)?;
                } else if is(n, "office:annotation") {
                    let message = "a comment was dropped";
                    self.diagnostics
                        .report(DiagnosticKind::Unsupported, "odt.comment", message);
                } else {
                    match local(n, "field") {
                        "fieldmark" => self.form_field(n, span, open),
                        "fieldmark-start" if self.instructed.contains(&n.id()) => {
                            self.instructions += 1;
                        }
                        "fieldmark-separator" => {
                            self.instructions = self.instructions.saturating_sub(1);
                        }
                        _ => {}
                    }
                }
                continue;
            }
            let name = get(n, "text:style-name");
            match kind {
                "span" => {
                    let own = Span {
                        look: span.look.with(self.styles, name),
                        link: span.link.clone(),
                    };
                    self.inline(n, &own, open, out)?;
                }
                "a" => {
                    const USUAL: &str = "Internet_20_link";
                    let own = Span {
                        look: span.look.with(self.styles, name.or(Some(USUAL))),
                        link: get(n, "xlink:href").map(target),
                    };
                    self.inline(n, &own, open, out)?;
                }
                "meta" | "meta-field" => self.inline(n, span, open, out)?,
                "s" => {
                    let count = number(n, "text:c").unwrap_or(1).clamp(1, MAX_SPACES);
                    self.push(span, open, Inline::Text(" ".repeat(count)));
                    open.after_space = false;
                }
                "tab" => {
                    self.push(span, open, Inline::Tab);
                    open.after_space = false;
                }
                "line-break" => {
                    let clears = get(n, "loext:clear").is_some_and(|value| value != "none");
                    let kind = if clears {
                        BreakKind::Clear
                    } else {
                        BreakKind::Line
                    };
                    self.push(span, open, Inline::Break(kind));
                    open.after_space = false;
                }
                "bookmark" | "bookmark-start" | "reference-mark" | "reference-mark-start" => {
                    let name = get(n, "text:name").map(str::to_owned);
                    open.model.bookmarks.extend(name);
                }
                "note" => {
                    self.note(n, span, open)?;
                    open.after_space = false;
                }
                "ruby" => self.ruby(n, span, open),
                "change-start" => self.start_change(n),
                "change-end" => self.end_change(n),
                "change" => self.deleted_text(n, span, open, out)?,
                "page-number" => {
                    let is_other = matches!(get(n, "text:select-page"), Some("previous" | "next"))
                        || number::<i32>(n, "text:page-adjust").is_some_and(|by| by != 0);
                    if is_other {
                        let message = "a number of another page is not brought up to date";
                        self.approximated("odt.page-number", message);
                        if !self.in_margin() {
                            self.field(n, kind, span, open);
                            continue;
                        }
                    }
                    let own = get(n, "style:num-format").map(format);
                    self.push(span, open, Inline::Field(FieldKind::Page(own)));
                    open.after_space = false;
                }
                "page-count" => {
                    let own = get(n, "style:num-format").map(format);
                    let own = own.unwrap_or_default();
                    self.push(span, open, Inline::Field(FieldKind::PageCount(own)));
                    open.after_space = false;
                }
                "bookmark-end" | "reference-mark-end" | "soft-page-break" | "number" | "script" => {
                }
                _ => self.field(n, kind, span, open),
            }
        }
        Ok(())
    }

    /// A field with the text that the document stores.
    fn field(&mut self, n: Node<'d, 'x>, kind: &str, span: &Span, open: &mut Open) {
        let is_hidden = get(n, "text:display") == Some("none")
            || kind == "hidden-text" && is_true(get(n, "text:is-hidden"));
        if is_hidden {
            return;
        }
        let texts = n.descendants().filter(Node::is_text);
        // Objects can have titles and more inside of fields.
        let texts = texts.filter_map(|n| n.text());
        let text: String = texts.collect();
        if kind == "chapter" && !std::ptr::eq(self.styles, self.all_styles[0]) {
            let message = "the name of a chapter in a header is the same on all pages";
            self.approximated("odt.chapter", message);
        }
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                self.push(span, open, Inline::Break(BreakKind::Line));
            }
            if !line.is_empty() {
                self.push(span, open, Inline::Text(line.to_owned()));
                open.after_space = false;
            }
        }
    }

    /// Finds the fields that a separator divides into instruction and result.
    fn read_fields(&mut self, n: Node<'d, 'x>) {
        let mut open = Vec::new();
        for n in n.descendants() {
            match local(n, "field") {
                "fieldmark-start" => open.push(n.id()),
                "fieldmark-separator" => self.instructed.extend(open.last()),
                "fieldmark-end" => drop(open.pop()),
                _ => {}
            }
        }
    }

    /// A list to choose from, of which the text shows one entry.
    fn form_field(&mut self, n: Node<'d, 'x>, span: &Span, open: &mut Open) {
        let kind = get(n, "field:type").unwrap_or_default();
        let all = |name: &'static str| {
            let all = children(Some(n), "field:param");
            all.filter(move |n| get(*n, "field:name") == Some(name))
                .filter_map(|n| get(n, "field:value"))
        };
        let text = match kind.rsplit('.').next() {
            Some("FORMDROPDOWN") => {
                let chosen = all("Dropdown_Selected").next();
                let chosen = chosen.and_then(|i| i.parse::<usize>().ok());
                let entry = chosen.and_then(|i| all("Dropdown_ListEntry").nth(i));
                entry.unwrap_or("\u{2002}\u{2002}\u{2002}\u{2002}\u{2002}")
            }
            Some("FORMCHECKBOX") => match all("Checkbox_Checked").next() {
                Some("true") => "\u{2612}",
                _ => "\u{2610}",
            },
            _ => return,
        };
        self.push(span, open, Inline::Text(text.to_owned()));
        open.after_space = false;
    }

    fn ruby(&mut self, n: Node<'d, 'x>, span: &Span, open: &mut Open) {
        let text = |name| {
            let own = child(n, name)?;
            let texts = own.descendants().filter_map(|n| match n.is_text() {
                true => n.text(),
                false => None,
            });
            Some((own, texts.collect::<String>()))
        };
        let Some((_, base)) = text("text:ruby-base") else {
            return;
        };
        let Some((own, above)) = text("text:ruby-text") else {
            self.text(&base, span, open);
            return;
        };
        const USUAL: &str = "Rubies";
        let run = |look: &TextLook, text: String| Run {
            props: look.own.clone().into(),
            content: vec![Inline::Text(text)],
            ..Default::default()
        };
        let name = get(own, "text:style-name").or(Some(USUAL));
        let mut look = span.look.with(self.styles, name);
        if look.size == span.look.size {
            look.own.size = Some(Twips(span.look.size.0 / 2));
        }
        let chain = self.styles.chain("ruby", get(n, "text:style-name"));
        let align = match chain.get("style:ruby-properties", "style:ruby-align") {
            Some("center") => RubyAlign::Center,
            Some("right") => RubyAlign::End,
            Some("distribute-letter") => RubyAlign::DistributeLetters,
            Some("distribute-space") => RubyAlign::DistributeSpace,
            _ => RubyAlign::Start,
        };
        let ruby = Ruby {
            base: vec![run(&span.look, base)],
            text: vec![run(&look, above)],
            align,
        };
        self.push(span, open, Inline::Ruby(ruby.into()));
        open.after_space = false;
    }

    fn object(
        &mut self,
        n: Node<'d, 'x>,
        span: &Span,
        link: Option<Arc<LinkTarget>>,
        open: &mut Open<'d>,
    ) -> Result<()> {
        let size = span.look.size;
        let props = open.model.props.clone();
        if let Some(object) = self.drawing(n, Some(size), &props)? {
            let span = Span {
                look: span.look.clone(),
                link: link.or(span.link.clone()),
            };
            self.push(&span, open, object);
            open.after_space = false;
        }
        Ok(())
    }

    // Notes

    fn note(&mut self, n: Node<'d, 'x>, span: &Span, open: &mut Open<'d>) -> Result<()> {
        let is_end = get(n, "text:note-class") == Some("endnote");
        let index = usize::from(is_end);
        let rule = self.note_rules[index];
        let citation = child(n, "text:note-citation");
        let own_label = citation.and_then(|n| get(n, "text:label"));
        let label = match own_label {
            Some(label) => Inline::Text(label.to_owned()),
            None => {
                let overall = rule.first.saturating_add(self.note_counts[index]);
                self.note_counts[index] += 1;
                let format = rule.format.unwrap_or_default();
                match rule.by_page && !is_end {
                    true => Inline::Field(FieldKind::Note {
                        note: self.notes.len(),
                        first: rule.first,
                        overall,
                        format,
                    }),
                    false => Inline::Text(format.format(overall)),
                }
            }
        };
        let is_numbered = own_label.is_none();
        let number = self.notes.len();
        // Its place counts before notes inside of it.
        self.notes.push(Note {
            kind: if is_end {
                NoteKind::Endnote
            } else {
                NoteKind::Footnote
            },
            by_page: rule.by_page && is_numbered && !is_end,
            blocks: Vec::new(),
        });
        let own = Span {
            look: span.look.with(self.styles, rule.in_text),
            link: span.link.clone(),
        };
        self.push(&own, open, label.clone());
        self.push(&own, open, Inline::Note(number));

        let mut out = Out::default();
        let (inset, waiting) = (
            std::mem::take(&mut self.inset),
            std::mem::take(&mut self.waiting),
        );
        let active = std::mem::take(&mut self.active);
        let width = self.available;
        if let Some(body) = child(n, "text:note-body") {
            if !is_end {
                self.available = text_width(&self.page);
            }
            self.blocks(body.children(), None, &mut out)?;
        }
        self.available = width;
        (self.inset, self.waiting, self.active) = (inset, waiting, active);
        if let Some(Block::Paragraph(first)) = out
            .blocks
            .iter_mut()
            .find(|block| matches!(block, Block::Paragraph(_)))
        {
            // The number of the note stands in the place of a label.
            first.props.numbering = Numbering::default();
            let around = TextLook {
                own: first.mark.clone().into_inner(),
                size: first.mark.size.unwrap_or(Twips(200)),
            };
            let look = around.with(self.styles, rule.in_note);
            let (prefix, suffix) = match is_numbered {
                true => (rule.prefix, rule.suffix),
                false => ("", ""),
            };
            let mut content = vec![label];
            if !prefix.is_empty() {
                content.insert(0, Inline::Text(prefix.to_owned()));
            }
            if !suffix.is_empty() {
                content.push(Inline::Text(suffix.to_owned()));
            }
            // The text starts at the indent.
            let hangs = first
                .props
                .first_line
                .is_some_and(|indent| indent < Twips::ZERO);
            if hangs && !self.rules.notes_have_no_gap {
                content.push(Inline::Tab);
            }
            first.runs.insert(
                0,
                Run {
                    props: look.own.into(),
                    content,
                    ..Default::default()
                },
            );
        }
        self.notes[number].blocks = out.blocks;
        Ok(())
    }

    // Tracked changes

    fn read_changes(&mut self, n: Node<'d, 'x>) {
        let regions = child(n, "text:tracked-changes");
        let is_shown = regions.is_none_or(|n| get(n, "text:track-changes") != Some("hidden"));
        if self.rules.accepts_changes || !is_shown {
            return;
        }
        for n in children(regions, "text:changed-region") {
            let id = n.attributes().find(|a| a.name() == "id");
            let own = n.children().filter(|n| !local(*n, "text").is_empty());
            for own in own {
                let kind = match local(own, "text") {
                    "insertion" => ChangeKind::Inserted,
                    "deletion" => ChangeKind::Deleted,
                    "format-change" => ChangeKind::Formatted,
                    _ => continue,
                };
                let info = child(own, "office:change-info");
                let author = info.and_then(|n| child(n, "dc:creator")?.text());
                let author = author.unwrap_or_default();
                let mut all = self.change_authors.iter();
                let author = all.position(|own| own == author).unwrap_or_else(|| {
                    self.change_authors.push(author.to_owned());
                    self.change_authors.len() - 1
                });
                if let Some(id) = id {
                    let region = Region {
                        change: Change { kind, author },
                        content: (kind == ChangeKind::Deleted).then_some(own),
                    };
                    self.changes.insert(id.value(), region);
                }
                // The first one is the last change.
                break;
            }
        }
    }

    fn start_change(&mut self, n: Node<'d, 'x>) {
        if let Some(id) = get(n, "text:change-id")
            && let Some(region) = self.changes.get(id)
            && self.active.len() < MAX_ACTIVE
            && self.active.iter().all(|(own, _)| *own != id)
        {
            self.active.push((id, region.change));
        }
    }

    fn end_change(&mut self, n: Node<'d, 'x>) {
        let id = get(n, "text:change-id");
        self.active.retain(|(own, _)| Some(*own) != id);
    }

    /// The region of a deletion with its text.
    fn deletion(&mut self, n: Node<'d, 'x>) -> Result<Option<(&'d str, Change, Node<'d, 'x>)>> {
        let region = get(n, "text:change-id").and_then(|id| Some((id, self.changes.get(id)?)));
        let Some((id, region)) = region else {
            return Ok(None);
        };
        let (change, content) = (region.change, region.content);
        let around = self.active.iter();
        let around = around.filter(|(_, own)| own.kind == ChangeKind::Deleted);
        let Some(content) = content.filter(|_| around.clone().all(|(own, _)| *own != id)) else {
            return Ok(None);
        };
        if around.count() >= MAX_DELETIONS {
            self.dropped(
                "odt.change",
                "deleted text in too many other deletions was dropped",
            );
            return Ok(None);
        }
        self.charge(content, 1)?;
        Ok(Some((id, change, content)))
    }

    /// Blocks that were deleted between others.
    fn deleted_blocks(&mut self, n: Node<'d, 'x>, out: &mut Out) -> Result<()> {
        let Some((id, change, content)) = self.deletion(n)? else {
            return Ok(());
        };
        self.active.push((id, change));
        let result = self.blocks(content.children(), None, out);
        self.active.retain(|(own, _)| *own != id);
        result
    }

    /// Text that was deleted here, which can have the ends of paragraphs in it.
    fn deleted_text(
        &mut self,
        n: Node<'d, 'x>,
        span: &Span,
        open: &mut Open<'d>,
        out: &mut Out,
    ) -> Result<()> {
        let Some((id, change, content)) = self.deletion(n)? else {
            return Ok(());
        };
        self.active.push((id, change));
        let is_text = |n: &Node| matches!(local(*n, "text"), "p" | "h");
        let parts = content
            .children()
            .filter(|n| n.is_element() && !is(*n, "office:change-info"));
        let mut is_first = true;
        for n in parts {
            if !is_text(&n) {
                // Tables and lists stand between two halves of the paragraph.
                let half = self.divide(open);
                self.close(half, out);
                self.lone_block(n, out)?;
                is_first = true;
                continue;
            }
            if !is_first {
                let half = self.divide(open);
                self.close(half, out);
            }
            is_first = false;
            let look = self.look(get(n, "text:style-name"));
            let own = Span {
                look: TextLook::of(&look),
                link: span.link.clone(),
            };
            self.inline(n, &own, open, out)?;
        }
        self.active.retain(|(own, _)| *own != id);
        Ok(())
    }

    /// Ends a paragraph, whose formatting goes on in another one.
    fn divide(&mut self, open: &mut Open<'d>) -> Open<'d> {
        let look = open.look.clone();
        let mut props = open.model.props.clone();
        props.page_break_before = None;
        let next = Open {
            model: Paragraph {
                props,
                mark: look.own.clone().into(),
                start_change: self.active.last().map(|(_, change)| change.kind),
                ..Default::default()
            },
            look,
            after_space: true,
        };
        std::mem::replace(open, next)
    }

    fn lone_block(&mut self, n: Node<'d, 'x>, out: &mut Out) -> Result<()> {
        match (is(n, "table:table"), is(n, "text:list")) {
            (true, _) => self.table(n, out),
            (_, true) => self.list(n, None, out),
            _ => Ok(()),
        }
    }
}

fn has_picture(n: Node) -> bool {
    get(n, "xlink:href").is_some() || child(n, "office:binary-data").is_some()
}

fn run_of(content: Inline) -> Run {
    Run {
        content: vec![content],
        ..Default::default()
    }
}

fn target(href: &str) -> Arc<LinkTarget> {
    Arc::new(match href.strip_prefix('#') {
        // The part behind a bar is the kind of the target.
        Some(name) => LinkTarget::Bookmark(name.split('|').next().unwrap_or_default().to_owned()),
        None => LinkTarget::Uri(href.to_owned()),
    })
}

/// Width between the margins, or that of the first column.
pub(crate) fn text_width(section: &Section) -> i32 {
    let page = &section.page;
    let whole = page.width - page.left - page.right;
    section
        .columns
        .first()
        .map_or(whole, |own| own.width)
        .0
        .max(1)
}

/// Reads columns, and whether there is a line between them.
pub(crate) fn columns_of(n: Node, available: i32) -> (Vec<TextColumn>, bool) {
    let has_line =
        child(n, "style:column-sep").is_some_and(|n| get(n, "style:style") != Some("none"));
    let count = number(n, "fo:column-count").unwrap_or(1).clamp(1, 99);
    let gap = get(n, "fo:column-gap").and_then(crate::xml::length);
    let own: Vec<_> = children(Some(n), "style:column")
        .take(99)
        .map(|n| {
            let share = get(n, "style:rel-width").unwrap_or_default();
            let share: f64 = share.trim_end_matches('*').parse().unwrap_or(1.0);
            let side = |name| {
                get(n, name)
                    .and_then(crate::xml::length)
                    .unwrap_or_default()
                    .0
            };
            (
                share.clamp(1.0, 1e6),
                side("fo:start-indent"),
                side("fo:end-indent"),
            )
        })
        .collect();
    if own.len() != count as usize || own.len() < 2 {
        return (
            TextColumn::equal(count, gap.unwrap_or_default(), available),
            has_line,
        );
    }
    let all: f64 = own.iter().map(|(share, ..)| share).sum();
    let columns = own.iter().enumerate().map(|(i, (share, start, end))| {
        let width = f64::from(available) * share / all;
        let next = own.get(i + 1).map_or(0, |(_, start, _)| *start);
        TextColumn {
            width: Twips((width as i32 - start - end).max(1)),
            gap: Twips(end + next),
        }
    });
    (columns.collect(), has_line)
}

/// The rules for footnotes and endnotes.
fn note_rules<'d, 'x: 'd>(styles: &Styles<'d, 'x>) -> [NoteRule<'d>; 2] {
    let mut out = [NoteRule {
        format: Some(NumberFormat::Decimal),
        first: 1,
        ..Default::default()
    }; 2];
    for n in &styles.notes {
        let text = |name| get(*n, name);
        let kind = usize::from(text("text:note-class") == Some("endnote"));
        out[kind] = NoteRule {
            prefix: text("style:num-prefix").unwrap_or_default(),
            suffix: text("style:num-suffix").unwrap_or_default(),
            format: text("style:num-format").map(format),
            // It counts from zero.
            first: number::<u32>(*n, "text:start-value")
                .unwrap_or(0)
                .saturating_add(1),
            by_page: text("text:start-numbering-at") == Some("page"),
            in_text: text("text:citation-body-style-name"),
            in_note: text("text:citation-style-name"),
        };
    }
    out
}
