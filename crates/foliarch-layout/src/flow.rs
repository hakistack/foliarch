//! Turns blocks into strips: horizontal bands that pagination stacks.
//!
//! The space between paragraphs follows `SwFlowFrame::CalcUpperSpace` in
//! LibreOffice's `sw/source/core/layout/flowfrm.cxx` (MPL-2.0).

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use foliarch_core::drawing::{Fill, Placement};
use foliarch_core::word::{
    Alignment, BaseLines, Block, Border, Borders, BreakKind, Color, EdgeTab, FieldKind, Inline,
    LabelSuffix, LineAlign, LineSpacing, NoteKind, Numbering, Paragraph, ParagraphProps,
    ParagraphSpace, Rgb, Run, RunProps, StyleKind, WordDocument,
};
use foliarch_core::{Diagnostics, Error, Result, Twips};

use crate::borders::{border_items, box_items};
use crate::changes;
use crate::display::{Area, Item, is_tagged, untag};
use crate::drawing::{Float, Object, Site, Top};
use crate::fonts::FontSet;
use crate::halo::PIXEL_BUDGET;
use crate::insert::Insert;
use crate::lines::{Line, LineFormat, Turn, break_lines};
use crate::numbering::{Counters, Label};
use crate::ruby::RubyFormat;
use crate::shape::{Cells, FieldValues, Shaper, TextFlow};
use crate::table::{Cut, Division, Row};

/// A place that links and the outline can refer to.
#[derive(Clone, Debug)]
pub(crate) enum Mark {
    Bookmark(String),
    Heading(u8, String),
}

/// Lines drawn below a strip unless the next strip continues it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Closing {
    pub height: i32,
    /// Shared by the rows of a table.
    pub items: Rc<Vec<Item>>,
}

impl Closing {
    pub fn take_items(self) -> Vec<Item> {
        Rc::unwrap_or_clone(self.items)
    }

    /// The same for the end of a page inside of the table, where it is not read.
    pub fn unread(&self) -> Self {
        let mut out = self.clone();
        if self.items.iter().any(is_tagged) {
            untag(Rc::make_mut(&mut out.items));
        }
        out
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Content {
    Items(Vec<Item>),
    Row(Box<Row>),
}

/// A text line or table row across the column. Item positions are relative to
/// the column and the top of the strip.
#[derive(Clone, Debug)]
pub(crate) struct Strip {
    /// Space above, unless the strip starts a page.
    pub before: i32,
    /// Space above when the document itself starts a page here.
    pub top_before: i32,
    /// Space above at the top of the second part of a divided table row.
    pub cell_before: i32,
    /// More space above, also at the top of a page, that keeps a table below
    /// floating objects.
    pub pushed: i32,
    pub height: i32,
    /// Height that has to be left in the column, if it is more.
    pub room: i32,
    /// Part of the height above the line that objects leave free.
    pub skipped: i32,
    /// Part of the height that disappears at the top of a page.
    pub leading: i32,
    pub content: Content,
    pub marks: Vec<Mark>,
    /// Footnotes that the strip refers to.
    pub notes: Vec<usize>,
    /// Distance from the top to the baseline, for a line that gets a number.
    pub baseline: Option<i32>,
    /// The same, for a line that stands on the base lines of the page.
    pub based: Option<i32>,
    /// Objects anchored to the strip.
    pub floats: Vec<Float>,
    /// Whether an automatic page break may come before the strip.
    pub can_break: bool,
    /// Break that the document asks for before the strip.
    pub force_break: Option<BreakKind>,
    /// Whether the strip belongs to the same table or bordered box as the
    /// strip above it, which then leaves out its closing lines.
    pub continues: bool,
    /// Whether the first item is the background of the space above.
    pub fills: bool,
    pub closing: Closing,
    /// Table header to repeat when the strip starts a page.
    pub header: Option<Rc<Vec<Strip>>>,
    /// Number of the line in its block, if it ends with an automatic hyphen.
    pub hyphen: Option<usize>,
}

/// What the next block needs to know about the block above it.
#[derive(Clone, Default)]
pub(crate) struct Previous {
    after: i32,
    /// Space that proportional line spacing adds after the last line.
    trailing: i32,
    style: Option<String>,
    contextual: bool,
    keep_next: bool,
    /// Page or column break at the end of the block.
    pub page_break: Option<BreakKind>,
    boxed: Option<(Borders, [i32; 2])>,
    /// Its background and the edges of it, if it has no borders.
    shade: Option<(Rgb, [i32; 2])>,
    /// Definition of the list the block belongs to.
    list: Option<u32>,
    /// The same, if its space below is automatic.
    auto_after: Option<Option<u32>>,
    is_table: bool,
}

impl Strip {
    /// A strip that takes no space.
    pub fn empty() -> Self {
        Self {
            before: 0,
            top_before: 0,
            cell_before: 0,
            pushed: 0,
            height: 0,
            room: 0,
            skipped: 0,
            leading: 0,
            content: Content::Items(Vec::new()),
            marks: Vec::new(),
            notes: Vec::new(),
            baseline: None,
            based: None,
            floats: Vec::new(),
            can_break: false,
            force_break: None,
            continues: false,
            fills: false,
            closing: Closing::default(),
            header: None,
            hyphen: None,
        }
    }

    /// Whether there is anything to cover.
    pub fn is_visible(&self) -> bool {
        match &self.content {
            Content::Items(items) => !items.is_empty(),
            Content::Row(_) => true,
        }
    }

    /// Adapts the strip to another column, where only its own objects are still
    /// in its way.
    pub fn leave_objects(&mut self) {
        if self.floats.is_empty() {
            self.pushed = 0;
        }
    }

    /// The same for other pages, where it is not read again.
    pub fn repeated(&self) -> Self {
        let mut out = self.clone();
        out.closing = self.closing.unread();
        match &mut out.content {
            Content::Items(items) => untag(items),
            Content::Row(row) => row.untag(),
        }
        out
    }

    /// Takes over the bookmarks, headings and footnotes in its objects.
    pub fn take_references(&mut self) {
        for float in &mut self.floats {
            self.marks.append(&mut float.object.marks);
            self.notes.append(&mut float.object.notes);
        }
    }

    /// Adapts the strip to being the first on a page.
    pub fn trim_top(&mut self) {
        if std::mem::take(&mut self.fills)
            && let Content::Items(items) = &mut self.content
        {
            items.remove(0);
        }
        let leading = std::mem::take(&mut self.leading);
        if leading > 0
            && let Content::Items(items) = &mut self.content
        {
            self.height -= leading;
            for item in items {
                item.translate(0.0, -leading as f32);
            }
        }
    }
}

impl Previous {
    pub fn table() -> Self {
        Self {
            is_table: true,
            ..Default::default()
        }
    }

    /// Space between this block and a table below it, or the end of a cell.
    pub fn space_below(&self) -> i32 {
        self.after + self.trailing
    }

    pub fn allows_break(&self) -> bool {
        !self.keep_next
    }
}

/// A column that blocks are laid out in.
#[derive(Clone)]
pub(crate) struct Column {
    pub width: i32,
    /// Formatting a table style gives the content of its cells.
    pub paragraph: ParagraphProps,
    pub run: RunProps,
    pub background: Option<Rgb>,
    pub in_table: bool,
    /// Distance between the lines of the document grid, if it has one.
    pub grid: Option<i32>,
    /// Character positions of the grid.
    pub cells: Option<Cells>,
    /// Whether the lines are vertical, with upright East Asian characters and
    /// objects.
    pub upright: bool,
    /// Whether the column is a frame, whose position replaces table indents.
    pub floating: bool,
    /// Whether the borders of the paragraphs are drawn around the frame.
    pub bordered: bool,
    /// Position of the bar beside lines with tracked changes.
    pub bar: i32,
    /// Whether page breaks have an effect, as they do only in the body.
    pub allows_breaks: bool,
    /// Whether no block of the section has been laid out yet.
    pub section_start: bool,
    /// Whether the column is in a table that names a style.
    pub has_table_style: bool,
    pub fields: FieldValues,
    pub previous: Option<Previous>,
    pub site: Site,
    /// Frames that wait for the paragraph they are anchored to.
    pub frames: Vec<(Object, Placement)>,
    /// Break before the next paragraph.
    pub pending_break: Option<BreakKind>,
    /// Whether an object displaced lines of the last block, which are wrong
    /// if the block ends up elsewhere.
    pub displaced: bool,
    /// Lines of the block that never end with an automatic hyphen.
    pub barred: Vec<usize>,
    /// Lines of the block that have been laid out.
    pub lines: usize,
    /// Width that the content needs.
    pub extent: i32,
    /// How far a floating table starts to the left of its position.
    pub outdent: i32,
    /// Height that a page has for the content, if it is in the body.
    pub room: Option<i32>,
}

impl Column {
    pub fn new(width: i32, fields: FieldValues) -> Self {
        Self {
            width: width.max(1),
            paragraph: ParagraphProps::default(),
            run: RunProps::default(),
            background: None,
            in_table: false,
            grid: None,
            cells: None,
            upright: false,
            floating: false,
            bordered: false,
            bar: changes::BAR,
            allows_breaks: false,
            section_start: false,
            has_table_style: false,
            fields,
            previous: None,
            site: Site::default(),
            frames: Vec::new(),
            pending_break: None,
            displaced: false,
            barred: Vec::new(),
            lines: 0,
            extent: 0,
            outdent: 0,
            room: None,
        }
    }
}

/// A strip at its position in a cell, header or footer.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub y: i32,
    pub height: i32,
    /// Space above it at the top of a cell, for a table row or the first line
    /// of a paragraph.
    pub starts: Option<i32>,
    /// Whether an automatic page break may come before the line.
    pub can_break: bool,
    /// Whether it is a row of a floating table, with other lines beside it.
    pub beside: bool,
    /// The row, if it is one of a table. It is not among the items.
    pub row: Option<Box<NestedRow>>,
    pub items: Vec<Item>,
    pub marks: Vec<Mark>,
    pub notes: Vec<usize>,
}

/// A row of a table that is part of other content.
#[derive(Clone, Debug)]
pub(crate) struct NestedRow {
    pub row: Row,
    /// Distance from the left edge.
    pub left: f32,
    /// Whether another row of the table is above.
    pub continues: bool,
    /// Lines below the row if the table ends there.
    pub closing: Closing,
    /// Header of the table to repeat when the row starts a page.
    pub header: Option<Rc<Vec<Strip>>>,
}

impl NestedRow {
    /// The header above the row on a new page, and its height.
    pub fn repeated(&self) -> (Vec<Placed>, i32) {
        let mut y = 0;
        let mut lines = Vec::new();
        for strip in self.header.iter().flat_map(|header| header.iter()) {
            let Content::Row(row) = &strip.content else {
                continue;
            };
            let mut row = Row::clone(row);
            row.take_marks();
            lines.push(Placed {
                y,
                height: strip.height,
                starts: Some(0),
                can_break: false,
                beside: false,
                row: Some(Box::new(Self {
                    row,
                    left: self.left,
                    continues: !lines.is_empty(),
                    closing: strip.closing.clone(),
                    header: None,
                })),
                items: Vec::new(),
                marks: Vec::new(),
                notes: Vec::new(),
            });
            y += strip.height;
        }
        (lines, y)
    }
}

impl Placed {
    pub fn move_right(&mut self, distance: f32) {
        for item in &mut self.items {
            item.translate(distance, 0.0);
        }
        if let Some(nested) = &mut self.row {
            nested.left += distance;
        }
    }

    /// Everything to draw, relative to the top of the line.
    pub fn draw(self) -> (Vec<Item>, Vec<Mark>) {
        let (mut items, mut marks) = (self.items, self.marks);
        if let Some(nested) = self.row {
            let (row, mut own, _) = nested.row.render(self.height);
            items.extend(row.into_iter().map(|mut item| {
                item.translate(nested.left, 0.0);
                item
            }));
            marks.append(&mut own);
        }
        (items, marks)
    }

    /// Its bookmarks and headings, also those in a row.
    pub fn take_marks(&mut self) -> Vec<Mark> {
        let mut marks = std::mem::take(&mut self.marks);
        if let Some(nested) = &mut self.row {
            marks.append(&mut nested.row.take_marks());
        }
        marks
    }

    /// Makes it decoration.
    pub fn untag(&mut self) {
        untag(&mut self.items);
        if let Some(nested) = &mut self.row {
            nested.row.untag();
        }
    }

    /// Draws the end of the table below a row, where a page divides it.
    pub fn close(&mut self) {
        let Some(nested) = &mut self.row else {
            return;
        };
        let closing = std::mem::take(&mut nested.closing).unread();
        self.items
            .extend(closing.take_items().into_iter().map(|mut item| {
                item.translate(nested.left, self.height as f32);
                item
            }));
    }

    /// Whether it is a row that a line of a merged cell joins to the one above.
    pub fn is_joined(&self) -> bool {
        self.row.as_ref().is_some_and(|nested| nested.row.joined)
    }

    /// Height of the end of its table, if a page divides the table below it.
    pub fn end(&self) -> i32 {
        self.row.as_ref().map_or(0, |nested| nested.closing.height)
    }

    /// Whether another row of the same table is above it.
    pub fn continues_table(&self) -> bool {
        self.row.as_ref().is_some_and(|nested| nested.continues)
    }

    /// Finds where to divide a row so that the first part ends above `bottom`.
    /// One that has to stay whole is not divided in the usual way, and only if no
    /// other line of its cell is above it, so that moving it does not help.
    pub fn cuts(&self, bottom: i32, division: Division, is_first: bool) -> Option<Vec<Cut>> {
        let nested = self.row.as_ref()?;
        if nested.row.cant_split && (division == Division::Usual || !is_first) {
            return None;
        }
        let room = bottom - self.y - nested.closing.height;
        // One that starts below the end of the page has no part above it.
        (room > 0).then(|| nested.row.cuts(room, division))?
    }

    /// Height of the smallest part that can be at the top of a page with this
    /// much room.
    pub fn least(&self, room: i32) -> i32 {
        match &self.row {
            Some(nested) if !nested.row.cant_split || self.height > room => {
                let closing = nested.closing.height;
                nested.row.least(room - closing) + closing
            }
            _ => self.height,
        }
    }

    /// Height of the highest part of it that no page can divide.
    pub fn piece(&self, room: i32) -> i32 {
        match &self.row {
            Some(nested) if !nested.row.cant_split || self.height > room => {
                let closing = nested.closing.height;
                nested.row.piece(room - closing) + closing
            }
            _ => self.height,
        }
    }

    /// Takes the first part off a row. The second part keeps its lower end. It
    /// goes to a page with this much `room`.
    pub fn divide(&mut self, cuts: Vec<Cut>, room: i32) -> Option<Self> {
        let nested = *self.row.take()?;
        let room = room - nested.closing.height;
        let ((head, head_height), (tail, tail_height)) = nested.row.divide(cuts, [i32::MAX, room]);
        let part = |row: Row, height, continues| Self {
            height,
            notes: row.notes().collect(),
            row: Some(Box::new(NestedRow {
                row,
                left: nested.left,
                continues,
                closing: nested.closing.clone(),
                header: nested.header.clone(),
            })),
            items: Vec::new(),
            marks: Vec::new(),
            ..*self
        };
        let mut head = part(head, head_height, nested.continues);
        head.close();
        let mut tail = part(tail, tail_height, true);
        tail.y = self.y + self.height - tail_height;
        tail.starts = Some(0);
        *self = tail;
        Some(head)
    }
}

/// Lays out blocks, without regard to pages.
pub(crate) struct Flow<'d, 'l> {
    pub doc: &'d WordDocument,
    pub fonts: FontSet<'l>,
    pub diagnostics: Diagnostics,
    pub counters: Counters,
    /// Whether the document shows its number of pages.
    pub shows_page_count: bool,
    /// How many notes come before a note on its page, for those that every
    /// page numbers anew. It was found by laying out the document before.
    pub notes_before: HashMap<usize, u32>,
    /// Endnotes referred to so far, in order.
    pub endnotes: Vec<usize>,
    /// Pixels that images of shadows may still take.
    pub halo_pixels: u64,
    /// Whether text that is higher than its shape also goes on above it, as in
    /// workbooks. Otherwise it only does so below.
    pub text_spills: bool,
    /// Content of other documents that this one shows.
    pub inserts: &'d [Insert],
    /// When it started and how long it may take.
    pub time: Option<(Instant, Duration)>,
    /// Whether only the size of the content counts, as it is laid out again.
    pub measures: bool,
}

impl<'d, 'l> Flow<'d, 'l> {
    /// For objects and cells instead of a text with pages.
    pub fn for_objects(
        doc: &'d WordDocument,
        fonts: FontSet<'l>,
        time: Option<(Instant, Duration)>,
    ) -> Self {
        Self {
            doc,
            fonts,
            diagnostics: Diagnostics::default(),
            counters: Counters::default(),
            shows_page_count: false,
            notes_before: HashMap::new(),
            endnotes: Vec::new(),
            halo_pixels: PIXEL_BUDGET,
            text_spills: true,
            inserts: &[],
            time,
            measures: false,
        }
    }
}

impl Flow<'_, '_> {
    pub fn check_time(&self) -> Result<()> {
        match self.time {
            Some((started, max)) if started.elapsed() > max => Err(Error::LimitExceeded {
                limit: "max_duration (milliseconds)",
                max: max.as_millis() as u64,
            }),
            _ => Ok(()),
        }
    }

    pub fn block(
        &mut self,
        block: &Block,
        column: &mut Column,
        out: &mut Vec<Strip>,
    ) -> Result<()> {
        self.check_time()?;
        match block {
            Block::Paragraph(paragraph) if column.allows_breaks && has_page_break(paragraph) => {
                self.divided_paragraph(paragraph, column, out)
            }
            Block::Paragraph(paragraph) => self.paragraph(paragraph, column, out),
            Block::Table(table) => self.table(table, column, out),
            Block::Frame(frame) => {
                // The anchor takes the page break of the frame along.
                if column.allows_breaks
                    && let Some(Block::Paragraph(first)) = frame.blocks.first()
                    && paragraph_props(self.doc, first, &column.paragraph).page_break_before
                        == Some(true)
                {
                    column.pending_break = Some(BreakKind::Page);
                }
                self.frame(frame, column)
            }
        }
    }

    /// Gives frames after the last paragraph a place of their own.
    pub fn finish(&mut self, column: &mut Column, out: &mut Vec<Strip>) {
        if !column.frames.is_empty() {
            let mut strip = Strip::empty();
            let y = column.site.y + column.site.closing;
            strip.floats = place_frames(column, y);
            strip.take_references();
            out.push(strip);
        }
    }

    /// Height of an empty line in the default paragraph style.
    pub fn empty_line_height(&mut self) -> Result<i32> {
        let styles = &self.doc.styles;
        let props = styles.paragraph_run_props(&styles.default_run, &ParagraphProps::default());
        let leading = !self.doc.settings.no_leading;
        let mut shaper = Shaper::new(&mut self.fonts, &mut self.diagnostics, leading, false);
        shaper.word_lines = self.doc.settings.word_lines;
        Ok(shaper.line_height(&props)?.1)
    }

    /// Place of the first of the base lines and the distance between them
    /// (`SwPageFrame::ComputeRegister`).
    pub fn base_lines(&mut self, own: &BaseLines) -> Result<[i32; 2]> {
        let leading = !self.doc.settings.no_leading;
        let mut shaper = Shaper::new(&mut self.fonts, &mut self.diagnostics, leading, false);
        shaper.word_lines = self.doc.settings.word_lines;
        let (ascent, height) = shaper.line_height(&own.run)?;
        let [first, pitch] = match own.spacing {
            LineSpacing::Exact(exact) => [exact.0 / 5 * 4 + exact.0 % 5 * 4 / 5, exact.0],
            LineSpacing::AtLeast(least) => [
                least.0.saturating_sub(height).max(0).saturating_add(ascent),
                height.max(least.0),
            ],
            LineSpacing::Multiple(share) => [ascent, height * share.max(120) / 240],
            LineSpacing::Leading(space) => [ascent, height.saturating_add(space.0)],
        };
        Ok([first, pitch.max(20)])
    }

    /// Stacks blocks without page breaks and returns their total height.
    pub fn stack(&mut self, blocks: &[Block], column: &mut Column) -> Result<(Vec<Placed>, i32)> {
        let mut strips = Vec::new();
        let mut placed: Vec<Placed> = Vec::new();
        let mut y = 0;
        let mut closing: Option<Closing> = None;
        // A cell also contains the objects that its text flows around.
        let mut lowest = 0;
        let mut beside = Vec::new();
        let is_top = column.previous.is_none();
        let are_boxes = self.doc.settings.cells_are_boxes;
        for (i, block) in blocks.iter().enumerate() {
            // A cell must end with a paragraph; after a table it takes no space.
            let after_table = column.previous.as_ref().is_some_and(|p| p.is_table);
            let is_last = i + 1 == blocks.len();
            let skip = matches!(block, Block::Paragraph(p) if p.runs.is_empty())
                && column.in_table
                && after_table
                && is_last;
            if !skip {
                column.site.y = y;
                column.site.closing = closing.as_ref().map_or(0, |c| c.height);
                column.site.top = (is_top && placed.is_empty()).then_some(true);
                self.block(block, column, &mut strips)?;
            }
            if is_last {
                self.finish(column, &mut strips);
            }
            for mut strip in strips.drain(..) {
                if let Some(closing) = closing.take().filter(|_| !strip.continues) {
                    y += place_closing(closing, y, &mut placed, !are_boxes);
                }
                y += match is_top && placed.is_empty() {
                    true => strip.top_before,
                    false => strip.before,
                };
                // The space that moves a line below a table does not keep the
                // table on the page.
                let skipped = strip.skipped;
                let height = strip.height - skipped;
                let mut notes = strip.notes;
                let is_start = !strip.continues || matches!(strip.content, Content::Row(_));
                let starts = is_start.then_some(strip.cell_before);
                let can_break = strip.can_break;
                let below = strip.closing;
                let (mut row, mut items) = (None, Vec::new());
                match strip.content {
                    Content::Items(own) => {
                        items = own;
                        for item in &mut items {
                            item.translate(0.0, -skipped as f32);
                        }
                    }
                    Content::Row(own) => {
                        notes.extend(own.notes());
                        row = Some(Box::new(NestedRow {
                            row: *own,
                            left: 0.0,
                            continues: strip.continues,
                            closing: below.clone(),
                            header: strip.header.filter(|_| are_boxes),
                        }));
                    }
                }
                closing = Some(below);
                strip.floats.sort_by_key(Float::order);
                let mut behind = Vec::new();
                for mut float in strip.floats {
                    if let Some(area) = float.obstacle(column.site.x, y) {
                        if column.in_table && matches!(float.top, Top::Strip(_)) {
                            lowest = lowest.max(area.bottom as i32);
                        }
                        column.site.obstacles.push(area);
                    }
                    // The rows of a table can go to different pages.
                    let (left, top) = (float.left as f32, float.y(y));
                    for mut row in float.object.rows.drain(..) {
                        row.move_right(left);
                        row.y += top;
                        row.beside = true;
                        beside.push(row);
                    }
                    let layer = match float.is_behind() {
                        true => &mut behind,
                        false => &mut items,
                    };
                    let start = layer.len();
                    layer.append(&mut float.items(0, y));
                    for item in &mut layer[start..] {
                        item.translate(0.0, (-y - skipped) as f32);
                    }
                }
                items.splice(0..0, behind);
                y += skipped;
                placed.push(Placed {
                    y,
                    height,
                    starts,
                    can_break,
                    beside: false,
                    row,
                    items,
                    marks: strip.marks,
                    notes,
                });
                y += height;
            }
        }
        if let Some(closing) = closing {
            y += place_closing(closing, y, &mut placed, !are_boxes);
        }
        if let Some(previous) = &column.previous {
            // Automatic space disappears at the end of a cell, but not after
            // a list item.
            y += match column.in_table && previous.auto_after == Some(None) {
                true => previous.trailing,
                false => previous.space_below(),
            };
        }
        placed.append(&mut beside);
        placed.shrink_to_fit();
        Ok((placed, y.max(lowest)))
    }

    fn paragraph(
        &mut self,
        paragraph: &Paragraph,
        column: &mut Column,
        out: &mut Vec<Strip>,
    ) -> Result<()> {
        let doc = self.doc;
        let mut props = paragraph_props(doc, paragraph, &column.paragraph);
        if column.bordered {
            props.borders = Borders::default();
        }
        let mut base = doc.styles.default_run.clone();
        base.overlay(&column.run);
        let mut base = doc.styles.paragraph_run_props(&base, &paragraph.props);
        // The default paragraph style yields to a table style when it asks
        // for Word's usual sizes or for alignment to the start
        // (`ApplyParagraphPropertiesFromTableStyle`).
        if column.has_table_style
            && !doc.settings.default_style_wins_in_tables
            && props.style == doc.styles.default_paragraph_style
        {
            if matches!(base.size, Some(Twips(220 | 240))) {
                let declared = doc.styles.default_run.size;
                let declared = declared.filter(|_| doc.styles.declares_size);
                base.size = column.run.size.or(declared).or(base.size);
            }
            if paragraph.props.alignment.is_none() && props.alignment == Some(Alignment::Start) {
                props.alignment = column.paragraph.alignment.or(props.alignment);
            }
        }
        let mark = doc.styles.resolve_run(&base, &paragraph.mark);
        let label = props
            .numbering
            .item()
            .and_then(|item| {
                let change = paragraph.start_change;
                self.counters.next(&doc.lists, item, change)
            })
            .filter(|label| !label.text.is_empty() || label.level.suffix == LabelSuffix::Tab);
        let bullet = label.as_ref().and_then(|label| label.level.picture);
        let bullet = bullet.and_then(|id| doc.bullets.get(&id));
        let resolve = |run: &Run, style: &Option<String>| {
            let own_base = style.as_ref().map(|style| {
                let props = ParagraphProps {
                    style: Some(style.clone()),
                    ..Default::default()
                };
                doc.styles
                    .paragraph_run_props(&doc.styles.default_run, &props)
            });
            let base = own_base.as_ref().unwrap_or(&base);
            let mut props = doc.styles.resolve_run(base, &run.props);
            changes::mark(&mut props, &run.changes);
            props
        };
        let runs: Vec<_> = paragraph
            .runs
            .iter()
            .map(|run| (run, resolve(run, &run.paragraph_style)))
            .filter(|(_, props)| props.hidden != Some(true))
            .collect();
        if runs.is_empty() && label.is_none() && mark.hidden == Some(true) {
            return Ok(());
        }

        let mut objects = VecDeque::new();
        if let Some(bullet) = bullet {
            objects.push_back(Rc::new(self.draw(bullet, column)?));
        }
        let mut anchored = std::mem::take(&mut column.frames);
        let content = runs
            .iter()
            .flat_map(|(run, _)| run.content.iter().map(|item| (item, &run.changes)));
        let mut changed_anchor = false;
        let (mut marks_inside, mut notes_inside) = (Vec::new(), Vec::new());
        for (item, changes) in content {
            if let Inline::Drawing(drawing) = item {
                let mut object = self.draw_changed(drawing, changes, column)?;
                marks_inside.append(&mut object.marks);
                notes_inside.append(&mut object.notes);
                match drawing.placement {
                    Some(placement) => {
                        changed_anchor |= !changes.is_empty();
                        anchored.push((object, placement));
                    }
                    None => {
                        let raise = drawing.raise.0;
                        objects.push_back(Rc::new(Object { raise, ..object }));
                    }
                }
            }
        }

        let page = self.doc.background.as_ref().and_then(Fill::color);
        let background = props.background.flatten().or(column.background);
        let background = background.or(page);
        let indents = [props.indent_start, props.indent_end, props.first_line];
        let [start, end, first] = indents.map(|indent| indent.unwrap_or_default().0);
        let room = column.width - start - end - first.max(0);
        let equations = self.equations(&runs, &base, background, room, column)?;

        // Vertical lines have none (`SwFntObj::GetFontLeading`).
        let leading = !doc.settings.no_leading && !column.upright;
        let grid = column.grid.filter(|_| props.snap_to_grid != Some(false));
        let cells = column.cells.filter(|_| props.snap_to_grid != Some(false));
        let ruby_format = RubyFormat {
            upright: column.upright,
            rtl: props.rtl == Some(true),
            leading,
            grid: grid.is_some(),
            background,
        };
        let mut rubies = VecDeque::new();
        for (run, _) in &runs {
            for item in &run.content {
                if let Inline::Ruby(ruby) = item {
                    let resolve = |part: &Run| resolve(part, &run.paragraph_style);
                    rubies.push_back(self.ruby(ruby, ruby_format, resolve)?);
                }
            }
        }
        let mut shaper = Shaper::new(
            &mut self.fonts,
            &mut self.diagnostics,
            leading,
            grid.is_some(),
        );
        shaper.word_lines = doc.settings.word_lines;
        shaper.fixed_lines = props.fixed_lines.unwrap_or(doc.settings.fixed_lines);
        shaper.objects = objects;
        shaper.start_with(&runs);
        shaper.equations = equations;
        shaper.rubies = rubies;
        let mark_height = shaper.line_height(&mark)?;
        let mut label_alignment = None;
        if let Some(label) = &label {
            let Label { level, text, .. } = label;
            let mut props = mark.clone();
            props.overlay(&level.run);
            // Word does not underline labels, whatever the paragraph mark says.
            props.underline = None;
            shaper.tag = paragraph.tag;
            if label.renumbered {
                props.color = Some(Color::Rgb(changes::RENUMBERED));
            }
            changes::mark(&mut props, &paragraph.mark_change);
            let separator = match level.suffix {
                LabelSuffix::Tab if !label.renumbered => Some(Inline::Tab),
                LabelSuffix::Gap(gap) if !label.renumbered => Some(Inline::EdgeTab(EdgeTab {
                    align: Alignment::Start,
                    indented: true,
                    gap: Some(gap),
                    leader: None,
                })),
                LabelSuffix::Tab | LabelSuffix::Space | LabelSuffix::Gap(_) => {
                    Some(Inline::Text(" ".into()))
                }
                LabelSuffix::Nothing => None,
            };
            let text = match bullet {
                Some(bullet) => Inline::Drawing(bullet.clone()),
                None => Inline::Text(text.clone()),
            };
            shaper.push_label(text, separator, &props)?;
            label_alignment = Some(level.alignment);
        }
        for (run, props) in &runs {
            let is_count = |item: &Inline| matches!(item, Inline::Field(FieldKind::PageCount(_)));
            self.shows_page_count |= run.content.iter().any(is_count);
            shaper.changed = !run.changes.is_empty();
            shaper.tag = run.tag;
            let mut content = Cow::Borrowed(&run.content);
            for (index, item) in run.content.iter().enumerate() {
                if let Inline::Field(FieldKind::Note {
                    note,
                    first,
                    overall,
                    format,
                }) = item
                {
                    let before = self.notes_before.get(note);
                    let number = before.map_or(*overall, |before| first.saturating_add(*before));
                    content.to_mut()[index] = Inline::Text(format.format(number));
                }
            }
            shaper.push(&content, props, run.link.as_ref(), column.fields)?;
        }
        let rtl = props.rtl == Some(true);
        let hyphenation = doc.settings.hyphenation;
        let hyphenation = hyphenation.filter(|_| props.no_hyphens != Some(true));
        let shaped = shaper.finish(&TextFlow {
            rtl,
            tabs: &props.tabs,
            break_words: props.break_words == Some(true),
            hyphenation: hyphenation.as_ref(),
            upright: column.upright,
            cells,
            hanging: !column.in_table && props.hang_punctuation != Some(false),
            spaced: match cells.is_some_and(|cells| cells.snaps) {
                true => [false; 2],
                false => [props.space_letters, props.space_digits].map(|on| on != Some(false)),
            },
        })?;

        let twips = |v: Option<foliarch_core::Twips>| v.unwrap_or_default().0;
        let start = twips(props.indent_start);
        let end = twips(props.indent_end);
        let first_line = twips(props.first_line);
        let background = props.background.flatten();
        let mut edges = [start.min(start + first_line), column.width - end];
        if rtl {
            edges = [end, column.width - start.min(start + first_line)];
        }
        let frame = Frame {
            borders: &props.borders,
            background,
            left: edges[0],
            right: edges[1],
        };
        let spacing = self.spacing(&props, &frame, edges, column);
        let site = &column.site;
        let top = match site.top {
            Some(true) => site.y + spacing.top_before,
            Some(false) => site.y,
            None if spacing.joined => site.y,
            None => site.y + site.closing + spacing.before,
        };
        column.frames = anchored;
        let floats = place_frames(column, top);
        let site = &column.site;
        let own = floats
            .iter()
            .filter_map(|float| float.obstacle(site.x, top));
        let first = Turn {
            line: 0,
            y: top + spacing.inset(&frame),
            paper: site.paper_end().filter(|_| site.top.is_some()),
            areas: site.obstacles.iter().cloned().chain(own).collect(),
        };
        let mut turns = vec![first];
        turns.extend(site.turns.iter().cloned());
        for area in turns.iter_mut().flat_map(|turn| &mut turn.areas) {
            *area = area.clone().shifted(-site.x as f32, 0.0);
        }
        let format = LineFormat {
            column: column.width as f32,
            start: start as f32,
            end: end as f32,
            first_line: first_line as f32,
            // Nothing moves away from the grid.
            alignment: match props.alignment.unwrap_or_default() {
                Alignment::Justify if cells.is_some_and(|cells| cells.snaps) => Alignment::Start,
                alignment => alignment,
            },
            label_alignment: label_alignment.unwrap_or_default(),
            align: props.line_align.unwrap_or(match column.upright {
                true => LineAlign::Center,
                false => LineAlign::Baseline,
            }),
            spacing: props.line_height.spacing(),
            tabs: &props.tabs,
            default_tab: props
                .default_tab
                .unwrap_or(doc.settings.default_tab)
                .0
                .max(1) as f32,
            tab_origin: match doc.settings.tabs_from_indent {
                true => start as f32,
                false => 0.0,
            },
            compatibility_mode: doc.settings.compatibility_mode,
            tabs_end_with_line: doc.settings.tabs_end_with_line,
            word_lines: doc.settings.word_lines,
            rtl,
            grid: grid.filter(|_| !column.in_table || doc.settings.grid_in_tables),
            mark: mark_height,
            background: background.or(column.background).or(page),
            in_table: column.in_table,
            decimal_symbol: doc.settings.decimal_symbol,
            no_justify_before_break: doc.settings.no_justify_before_break,
            hyphenation,
            barred: &column.barred,
            number: column.lines,
            partial: None,
            on_slide: doc.settings.fixed_lines,
        };
        let mut lines = break_lines(&shaped, &format, &turns);
        // A changed paragraph mark also counts for the line that follows it.
        if let Some(line) = lines.last_mut() {
            line.changed |= paragraph.mark_change.is_some();
        }
        if let Some(line) = lines.first_mut() {
            line.changed |= paragraph.start_change.is_some() || changed_anchor;
        }
        for line in &mut lines {
            if line.changed {
                line.items.push(changes::bar(column.bar, line.height));
            }
            column.displaced |= line.displaced;
            column.extent = column.extent.max((line.extent + end as f32).ceil() as i32);
        }
        let mut marks: Vec<_> = paragraph
            .bookmarks
            .iter()
            .cloned()
            .map(Mark::Bookmark)
            .collect();
        if let Some(level) = props.outline_level.filter(|level| *level < 9) {
            let prefix = label.map(|label| label.text + " ").unwrap_or_default();
            let title = prefix + &plain_text(paragraph);
            if !title.trim().is_empty() {
                marks.push(Mark::Heading(level, title.trim().to_owned()));
            }
        }
        marks.append(&mut marks_inside);
        let parts = Parts {
            lines,
            marks,
            notes: notes_inside,
            floats,
        };
        let start = out.len();
        self.paragraph_strips(&props, parts, &frame, spacing, column, out);
        if let Some(first) = out.get_mut(start) {
            first.room = paragraph.room.0;
        }
        Ok(())
    }

    /// Lays out the parts of a paragraph between page breaks as if they were
    /// paragraphs of their own, as LibreOffice's `DomainMapper` splits them.
    fn divided_paragraph(
        &mut self,
        paragraph: &Paragraph,
        column: &mut Column,
        out: &mut Vec<Strip>,
    ) -> Result<()> {
        let settings = &self.doc.settings;
        let mut parts = vec![Paragraph {
            runs: Vec::new(),
            ..paragraph.clone()
        }];
        let mut part = 0;
        // The break before each part.
        let mut breaks = vec![None];
        for run in &paragraph.runs {
            let mut kinds = run.content.iter().filter_map(|item| match item {
                Inline::Break(kind @ (BreakKind::Page | BreakKind::Column)) => Some(*kind),
                _ => None,
            });
            let is_break =
                |item: &Inline| matches!(item, Inline::Break(BreakKind::Page | BreakKind::Column));
            for (i, content) in run.content.split(is_break).enumerate() {
                if i > 0 {
                    breaks.push(kinds.next());
                    parts.push(Paragraph {
                        props: ParagraphProps {
                            space_before: Some(ParagraphSpace::Fixed(Twips::ZERO)),
                            first_line: Some(Twips::ZERO),
                            numbering: Numbering {
                                num_id: Some(0),
                                level: None,
                            },
                            ..paragraph.props.clone().into_inner()
                        }
                        .into(),
                        mark: paragraph.mark.clone(),
                        tag: paragraph.tag,
                        ..Default::default()
                    });
                    part += 1;
                }
                if !content.is_empty() {
                    parts[part].runs.push(Run {
                        content: content.to_vec(),
                        ..run.clone()
                    });
                }
            }
        }

        // A break before any content moves the whole paragraph, and one alone
        // moves the paragraph mark on request.
        let has_text = |p: &Paragraph| !p.runs.is_empty();
        if !has_text(&parts[0])
            && (settings.split_page_break_and_mark || parts[1..].iter().any(has_text))
        {
            let first = parts.remove(0);
            breaks.remove(0);
            // A frame above stays on its page.
            if column.section_start || !column.frames.is_empty() {
                self.paragraph(&first, column, out)?;
                column.section_start = false;
            } else {
                let props = &mut parts[0].props;
                props.numbering = first.props.numbering.clone();
                props.first_line = first.props.first_line;
                if settings.compatibility_mode < 15 {
                    props.space_before = first.props.space_before;
                }
                parts[0].bookmarks = first.bookmarks;
            }
        }
        // A break at the end takes the paragraph mark along only on request.
        let ends_with_break = parts.len() > 1 && parts[parts.len() - 1].runs.is_empty();
        let mut last_break = None;
        if ends_with_break && !settings.split_page_break_and_mark {
            parts.pop();
            last_break = breaks.pop().flatten();
        }
        for (part, before) in parts.iter().zip(breaks) {
            column.pending_break = before.or(column.pending_break);
            if before == Some(BreakKind::Page) {
                column.fields.page = column.fields.page.saturating_add(1);
            }
            self.paragraph(part, column, out)?;
        }
        if let Some(previous) = &mut column.previous {
            previous.page_break = last_break.or(previous.page_break);
        }
        Ok(())
    }

    /// Space around a paragraph, given the block above it.
    fn spacing(
        &self,
        props: &ParagraphProps,
        frame: &Frame,
        edges: [i32; 2],
        column: &Column,
    ) -> Spacing {
        let first_paragraph = column.previous.is_none();
        let none = Previous::default();
        let previous = column.previous.as_ref().unwrap_or(&none);
        let list = props.numbering.item().and_then(|item| {
            let list = self.doc.lists.get(&item.num_id)?;
            Some(list.abstract_id)
        });
        // HTML spacing, as in `DomainMapper_Impl::finishParagraph`.
        let auto = if self.doc.settings.add_paragraph_spacing {
            100
        } else {
            280
        };
        let size = |space| match space {
            Some(ParagraphSpace::Fixed(space)) => space.0,
            Some(ParagraphSpace::Auto) => auto,
            None => 0,
        };
        let is_auto = |space| space == Some(ParagraphSpace::Auto);
        let same_list = list.is_some() && previous.list == list;
        let at_edge = first_paragraph && !self.doc.settings.add_paragraph_spacing;
        let own = match is_auto(props.space_before) && (at_edge || same_list) {
            true => 0,
            false => size(props.space_before),
        };
        let contextual = props.contextual_spacing == Some(true);
        let same_style = previous.style.is_some() && previous.style == props.style;
        let own = if previous.page_break.is_some() {
            0
        } else {
            own
        };
        let own_collapsed = if contextual && same_style { 0 } else { own };
        let previous_after = match previous.contextual && same_style {
            true => 0,
            false if same_list && previous.auto_after.is_some() => 0,
            false => previous.after,
        };
        let add = self.doc.settings.add_paragraph_spacing;
        let before = match add {
            true if contextual && previous.contextual && same_style => 0,
            true => previous_after + own,
            false => previous_after.max(own_collapsed),
        } + previous.trailing;
        let top_before = match add || first_paragraph {
            true => own,
            false => (own_collapsed - previous.after).max(0),
        };
        let boxed = frame.has_borders().then(|| (props.borders.clone(), edges));
        let shade = frame.background.filter(|_| boxed.is_none());
        let shade = shade.map(|color| (color, edges));
        Spacing {
            before,
            top_before,
            cell_before: own,
            joined: boxed.is_some() && boxed == previous.boxed,
            after: size(props.space_after),
            boxed,
            fills: before > 0 && shade.is_some() && shade == previous.shade,
            shade,
            list,
        }
    }

    fn paragraph_strips(
        &mut self,
        props: &ParagraphProps,
        parts: Parts,
        frame: &Frame,
        spacing: Spacing,
        column: &mut Column,
        out: &mut Vec<Strip>,
    ) {
        let Parts {
            lines,
            mut marks,
            mut notes,
            mut floats,
        } = parts;
        let previous = column.previous.take().unwrap_or_default();
        let between = spacing.before;
        let joined = spacing.joined;
        let keep_lines = props.keep_lines == Some(true);
        let widow_control = props.widow_control != Some(false);
        let numbered = column.allows_breaks && props.no_line_numbers != Some(true);
        let is_based = props.on_base_lines == Some(true);
        // Between lines of boxes, it is not also below the last one.
        let ends_with_line = self.doc.settings.cells_are_boxes
            && matches!(props.line_height.spacing(), LineSpacing::Leading(_));
        let trailing = lines.last().filter(|_| !ends_with_line);
        let trailing = trailing.map_or(0, |line| line.trailing);
        let count = lines.len();
        let own_break = props.page_break_before == Some(true);
        let own_break = own_break.then_some(BreakKind::Page);
        let pending = column.pending_break.take();
        let mut force_break = previous.page_break.or(own_break).or(pending);
        for (i, line) in lines.into_iter().enumerate() {
            let first = i == 0;
            let inset = if first { spacing.inset(frame) } else { 0 };
            let height = inset + line.height;
            let top = frame.borders.top.filter(|_| first && !joined);
            let mut items = frame.items(height, [top, None]);
            if first
                && joined
                && let Some(border) = visible(frame.borders.inside_h)
            {
                items.extend(frame.horizontal(between, border));
            }
            items.extend(line.items.into_iter().map(|mut item| {
                item.translate(0.0, inset as f32);
                item
            }));
            let fills = first && spacing.fills;
            if fills && let Some((color, [left, right])) = spacing.shade {
                items.insert(0, rect(left, -between, right - left, between, color));
            }
            items.shrink_to_fit();
            let mut notes = std::mem::take(&mut notes);
            for note in line.notes {
                match self.doc.notes.get(note).map(|note| note.kind) {
                    Some(NoteKind::Footnote) => notes.push(note),
                    // Text that is laid out twice mentions its notes twice.
                    Some(NoteKind::Endnote) if !self.endnotes.contains(&note) => {
                        self.endnotes.push(note);
                    }
                    _ => {}
                }
            }
            let mut strip = Strip {
                before: if first && !joined { between } else { 0 },
                top_before: if first { spacing.top_before } else { 0 },
                cell_before: if first { spacing.cell_before } else { 0 },
                pushed: 0,
                height,
                room: 0,
                skipped: line.skipped,
                leading: line.leading,
                content: Content::Items(items),
                marks: std::mem::take(&mut marks),
                notes,
                baseline: numbered.then_some(inset + line.baseline),
                based: is_based.then_some(inset + line.baseline),
                floats: std::mem::take(&mut floats),
                can_break: match first {
                    true => previous.allows_break(),
                    false => !keep_lines && !(widow_control && (i == 1 || i + 1 == count)),
                },
                force_break: force_break.take(),
                continues: !first || joined,
                fills,
                closing: match i + 1 == count {
                    true => frame.closing(),
                    false => Closing::default(),
                },
                header: None,
                hyphen: line.hyphenated.then_some(column.lines + i),
            };
            strip.take_references();
            out.push(strip);
        }
        column.lines += count;
        column.previous = Some(Previous {
            after: spacing.after,
            trailing,
            style: props.style.clone(),
            contextual: props.contextual_spacing == Some(true),
            keep_next: props.keep_next == Some(true),
            page_break: None,
            boxed: spacing.boxed,
            shade: spacing.shade,
            auto_after: (props.space_after == Some(ParagraphSpace::Auto)).then_some(spacing.list),
            list: spacing.list,
            is_table: false,
        });
    }
}

/// Space around a paragraph.
struct Spacing {
    /// Above, below other content and at the top of a page.
    before: i32,
    top_before: i32,
    cell_before: i32,
    /// Below.
    after: i32,
    /// Whether the paragraph continues the box of the one above.
    joined: bool,
    boxed: Option<(Borders, [i32; 2])>,
    shade: Option<(Rgb, [i32; 2])>,
    /// Whether the background also covers the space above.
    fills: bool,
    list: Option<u32>,
}

impl Spacing {
    /// Height of the borders above the first line, and in a shared box also
    /// of the space between the paragraphs.
    fn inset(&self, frame: &Frame) -> i32 {
        let (space, border) = match self.joined {
            true => (self.before, frame.borders.inside_h),
            false => (0, frame.borders.top),
        };
        space + visible(border).map_or(0, |b| b.width.0 + b.space.0)
    }
}

/// What becomes of a paragraph before it is divided into strips.
struct Parts {
    lines: Vec<Line>,
    marks: Vec<Mark>,
    /// Footnotes in its objects.
    notes: Vec<usize>,
    floats: Vec<Float>,
}

/// Positions the waiting frames of a column for an anchor at `y`.
pub(crate) fn place_frames(column: &mut Column, y: i32) -> Vec<Float> {
    let frames = std::mem::take(&mut column.frames);
    if frames.is_empty() {
        return Vec::new();
    }
    let mut site = column.site.clone();
    let place = |(object, placement)| {
        let float = site.place(object, &placement, column.width, y);
        // The next one must not cover it.
        site.obstacles.extend(float.obstacle(site.x, y));
        float
    };
    frames.into_iter().map(place).collect()
}

/// Final formatting of a paragraph in a table with the given formatting.
pub(crate) fn paragraph_props(
    doc: &WordDocument,
    paragraph: &Paragraph,
    table_style: &ParagraphProps,
) -> ParagraphProps {
    let styles = &doc.styles;
    let id = styles.paragraph_style_id(&paragraph.props);
    let chain = styles.chain(id, StyleKind::Paragraph);
    let layers = || {
        chain
            .iter()
            .map(|s| &s.paragraph)
            .chain([&*paragraph.props])
    };
    let mut out = styles.default_paragraph.clone();
    out.overlay(table_style);
    for layer in layers() {
        // A list level ranks just below the layer that selects the list.
        if layer.numbering.num_id == Some(0) && out.numbering.item().is_some() {
            // The indent of the list ends with the list.
            (out.indent_start, out.first_line) = (None, None);
        }
        out.numbering.overlay(&layer.numbering);
        if layer.numbering != Numbering::default()
            && let Some(own) = out.numbering.item()
            && let Some(list) = doc.lists.get(&own.num_id)
            && let Some(level) = list.levels.get(usize::from(own.level))
        {
            out.overlay(&level.paragraph);
        }
        out.overlay(layer);
    }
    out.style = id.map(Into::into);
    out
}

fn place_closing(closing: Closing, y: i32, out: &mut Vec<Placed>, can_break: bool) -> i32 {
    let height = closing.height;
    if !closing.items.is_empty() {
        out.push(Placed {
            y,
            height,
            starts: None,
            can_break,
            beside: false,
            row: None,
            items: closing.take_items(),
            marks: Vec::new(),
            notes: Vec::new(),
        });
    }
    height
}

pub(crate) fn has_page_break(paragraph: &Paragraph) -> bool {
    let mut content = paragraph.runs.iter().flat_map(|run| &run.content);
    content.any(|item| matches!(item, Inline::Break(BreakKind::Page | BreakKind::Column)))
}

pub(crate) fn plain_text(paragraph: &Paragraph) -> String {
    let removed = |run: &&Run| run.changes.iter().any(|change| change.kind.removes());
    let runs = paragraph.runs.iter().filter(|run| !removed(run));
    let content = runs.flat_map(|run| &run.content);
    content
        .map(|item| match item {
            Inline::Text(text) => text.clone(),
            Inline::Tab | Inline::EdgeTab(_) | Inline::Break(_) => " ".into(),
            Inline::Equation(equation) => equation.to_string().replace('\n', " "),
            Inline::Ruby(ruby) => ruby.base_text(),
            Inline::Field(_) | Inline::Drawing(_) | Inline::Note(_) => String::new(),
        })
        .collect()
}

/// A border that is drawn.
pub(crate) fn visible(border: Option<Border>) -> Option<Border> {
    border.filter(|b| b.width.0 > 0)
}

/// Borders and background around a paragraph.
struct Frame<'a> {
    borders: &'a Borders,
    background: Option<Rgb>,
    left: i32,
    right: i32,
}

impl Frame<'_> {
    fn has_borders(&self) -> bool {
        let b = self.borders;
        [b.top, b.start, b.bottom, b.end, b.inside_h]
            .into_iter()
            .any(|border| visible(border).is_some())
    }

    /// Outer edges, including the borders, which are outside the text.
    fn outer(&self) -> (i32, i32) {
        let extent = |b| visible(b).map_or(0, |b: Border| b.width.0 + b.space.0);
        (
            self.left - extent(self.borders.start),
            self.right + extent(self.borders.end),
        )
    }

    fn horizontal(&self, y: i32, border: Border) -> Vec<Item> {
        let (left, right) = self.outer();
        border_items(left, y, right - left, border.width.0, border)
    }

    /// Everything behind and beside a strip of this height.
    fn items(&self, height: i32, [top, bottom]: [Option<Border>; 2]) -> Vec<Item> {
        let (left, right) = self.outer();
        let mut out = Vec::new();
        if let Some(color) = self.background {
            out.push(rect(left, 0, right - left, height, color));
        }
        let sides = [self.borders.start, top, self.borders.end, bottom];
        out.extend(box_items([left, 0, right, height], sides));
        out
    }

    fn closing(&self) -> Closing {
        let Some(border) = visible(self.borders.bottom) else {
            return Closing::default();
        };
        let height = border.space.0 + border.width.0;
        let items = self.items(height, [None, Some(border)]).into();
        Closing { height, items }
    }
}

pub(crate) fn rect(x: i32, y: i32, width: i32, height: i32, color: Rgb) -> Item {
    let area = Area {
        x: x as f32,
        y: y as f32,
        width: width as f32,
        height: height as f32,
    };
    Item::Rect(area, color)
}
