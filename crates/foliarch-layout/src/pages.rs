//! Distributes strips over pages and adds headers, footers and notes.
//!
//! The space above notes and the line in it follow `SwFootnoteContFrame` in
//! LibreOffice's `sw/source/core/layout` (MPL-2.0).

mod replay;

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use foliarch_core::drawing::{Drawing, Fill, Offset, PathCommand, Placement, VerticalAnchor};
use foliarch_core::word::{
    Alignment, Block, Border, BorderPages, BreakKind, CellAlign, FieldKind, GridCells,
    HeaderFooter, Inline, LineNumberRestart, LineNumbers, LinkTarget, MarginBox, NoteLine,
    PageEndHyphen, PageGeometry, Paragraph, ParagraphProps, Rgb, Run, RunProps, Section,
    SectionStart, Table, TextColumn, TextDirection, WordDocument,
};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result, Twips};

use crate::borders::box_items;
use crate::columns::{Area, Region, TablePart, split_lines, stack_lines};
use crate::display::{self, Destination, Heading, Item, Layout, Outline, Page, PageSink};
use crate::drawing::{Float, Object, Site, turned, turned_page};
use crate::flow::{
    Column, Content, Flow, Mark, Placed, Previous, Strip, has_page_break, place_frames, rect,
    visible,
};
use crate::fonts::{FontLibrary, FontSet};
use crate::halo::PIXEL_BUDGET;
use crate::insert::Inserts;
use crate::lines::{Obstacle, Turn};
use crate::numbering::Counters;
use crate::shape::{Cells, FieldValues};
use crate::table::{Division, PART, has_parts};
use replay::{Replay, blocks_with_objects};

/// Smallest height of a header or footer: 1 mm, as in LibreOffice.
const MIN_HEADER: i32 = 57;
/// Length and width of the line above notes.
const NOTE_LINE: (i32, i32) = (2880, 10);

/// Paginates a word-processing document.
///
/// The diagnostics describe content that is drawn differently from the
/// source, such as text in a substituted font.
///
/// # Errors
///
/// Fails if the document exceeds one of the limits or no font can be used.
pub fn layout_word<'l>(
    doc: &WordDocument,
    library: &'l FontLibrary,
    limits: &Limits,
) -> Result<(Layout<'l>, Diagnostics)> {
    layout_word_to(doc, library, limits, None, None)
}

/// Paginates a word-processing document as [`layout_word`] does, and gives each page to the
/// sink as soon as nothing can change it. The layout has the other pages: all of them if the
/// document has objects outside of its text, notes or links to its own places. `inserts` has
/// what the document shows of others.
///
/// # Errors
///
/// Fails if the document exceeds one of the limits or no font can be used.
pub fn layout_word_to<'l>(
    doc: &WordDocument,
    library: &'l FontLibrary,
    limits: &Limits,
    inserts: Option<&Inserts<'l>>,
    mut sink: Option<&mut dyn PageSink>,
) -> Result<(Layout<'l>, Diagnostics)> {
    let mut fonts = match inserts {
        Some(own) => own.fonts.shared_with(doc.fonts.clone()),
        None => FontSet::new(library, doc.fonts.clone()),
    };
    let mut diagnostics = None;
    let mut page_count = 0;
    let mut notes_before = HashMap::new();
    let started = Instant::now();
    let has_floats = !doc.page_objects.is_empty()
        || doc
            .sections
            .iter()
            .any(|section| !section.page_objects.is_empty() || blocks_with_objects(section) > 0);
    if has_floats || !doc.notes.is_empty() || has_links(doc) {
        sink = None;
    }
    // The number of pages and the notes on each are known only after layout,
    // and showing them can change the layout, so repeat until it settles.
    for attempt in 0.. {
        let mut paginator = Paginator {
            flow: Flow {
                doc,
                fonts,
                diagnostics: Diagnostics::default(),
                counters: Counters::default(),
                shows_page_count: false,
                notes_before,
                endnotes: Vec::new(),
                halo_pixels: PIXEL_BUDGET,
                text_spills: false,
                inserts: inserts.map_or(&[], |own| &own.all),
                time: limits.max_duration.map(|max| (started, max)),
                measures: false,
            },
            limits,
            page_count,
            pages: Pages {
                count: 0,
                kept: Vec::new(),
                sink: match &mut sink {
                    Some(sink) => Some(&mut **sink),
                    None => None,
                },
            },
            headings: Vec::new(),
            bookmarks: HashMap::new(),
            next_number: 1,
            open: None,
            page_notes: (0, 0),
            notes_before: HashMap::new(),
            separator: 0,
            note_line: None,
            last_note: None,
            kept: Vec::new(),
            carried: Vec::new(),
            next_line: 1,
            divided: None,
            replay: Replay::default(),
            has_floats,
            started,
        };
        paginator.document()?;
        let found = paginator.pages.count as u32;
        // Later passes find the same problems again.
        let diagnostics = diagnostics.get_or_insert(paginator.flow.diagnostics);
        let is_settled = (!paginator.flow.shows_page_count || found == page_count)
            && paginator.notes_before == paginator.flow.notes_before;
        if attempt == 2 || is_settled {
            let layout = Layout {
                pages: paginator.pages.kept,
                fonts: paginator.flow.fonts,
                headings: paginator.headings,
                bookmarks: paginator.bookmarks,
                structure: None,
            };
            return Ok((layout, std::mem::take(diagnostics)));
        }
        page_count = found;
        notes_before = paginator.notes_before;
        fonts = paginator.flow.fonts;
        if let Some(sink) = &mut sink {
            sink.restart();
        }
    }
    unreachable!("the loop returns on its third pass")
}

/// Finished pages.
struct Pages<'s> {
    count: usize,
    /// Those that a sink does not take.
    kept: Vec<Page>,
    sink: Option<&'s mut dyn PageSink>,
}

/// A page that is still being filled.
#[derive(Clone)]
struct OpenPage {
    page: Page,
    number: u32,
    region: Region,
    /// Objects behind and in front of the text of finished regions.
    behind: Vec<(i64, Vec<Item>)>,
    front: Vec<(i64, Vec<Item>)>,
    /// Text of finished regions.
    body: Vec<Item>,
    /// Objects that belong to the page itself.
    objects: Vec<Float>,
    /// Size and margins, which depend on the side of the sheet.
    geometry: PageGeometry,
    align: CellAlign,
    line_numbers: Option<LineNumbers>,
    /// Direction of the lines. If they are vertical, all positions outside of
    /// `page` are on the turned page.
    direction: TextDirection,
}

impl OpenPage {
    /// Where the text starts without columns.
    fn left(&self) -> i32 {
        (self.geometry.left + self.geometry.gutter).0
    }
}

struct Paginator<'d, 'l, 's> {
    flow: Flow<'d, 'l>,
    limits: &'d Limits,
    page_count: u32,
    pages: Pages<'s>,
    headings: Vec<Heading>,
    bookmarks: HashMap<String, Destination>,
    next_number: u32,
    open: Option<OpenPage>,
    /// A page and how many of the notes that count by page are on it so far.
    page_notes: (usize, u32),
    /// For each such note, how many come before it on its page.
    notes_before: HashMap<usize, u32>,
    /// Space between text and footnotes.
    separator: i32,
    /// The line in it, if it is not as in Word.
    note_line: Option<NoteLine>,
    /// The last paragraph of the footnotes that were laid out last.
    last_note: Option<Previous>,
    /// The paragraphs right above that stay with the next one.
    kept: Vec<Repeat<'d>>,
    /// Lines of footnotes that go on in the next column.
    carried: Vec<Placed>,
    /// Number of the next line.
    next_line: u32,
    /// A floating table that goes on on the next page.
    divided: Option<DividedTable>,
    /// Objects that cover text above their anchors.
    replay: Replay,
    /// Whether the document has any objects outside the text flow.
    has_floats: bool,
    started: Instant,
}

/// What it takes to lay out a paragraph again.
struct Repeat<'d> {
    block: &'d Block,
    /// State before the paragraph.
    column: Column,
    counters: Counters,
    /// Number of its strips.
    strips: usize,
}

/// The rest of a floating table that does not fit on its page.
#[derive(Clone)]
struct DividedTable {
    rows: VecDeque<Strip>,
    placement: Placement,
    /// Distance from the left edge of the text, and width.
    left: i32,
    width: i32,
}

impl<'d> Paginator<'d, '_, '_> {
    fn document(&mut self) -> Result<()> {
        let doc = self.flow.doc;
        let mut previous = None;
        let usual_separator = self.flow.empty_line_height()?;
        let mut fills_columns = false;
        for (index, section) in doc.sections.iter().enumerate() {
            let same_page = section.start == SectionStart::Continuous
                && self.open.as_ref().is_some_and(|open| {
                    open.page.width == section.page.width
                        && open.page.height == section.page.height
                        && open.direction == section.direction
                });
            if !same_page {
                self.close_page()?;
                self.next_number = section.page_number_start.unwrap_or(self.next_number);
                let odd = self.next_number % 2 == 1;
                match section.start {
                    SectionStart::EvenPage if odd => {
                        self.next_number = self.next_number.saturating_add(1);
                    }
                    SectionStart::OddPage if !odd => {
                        self.next_number = self.next_number.saturating_add(1);
                    }
                    _ => {}
                }
                self.note_line = section.note_line;
                self.separator = section.note_line.map_or(usual_separator, |line| {
                    (line.before + line.after + line.width).0
                });
                self.open_page(section, true, true)?;
            } else if let Some(open) = &mut self.open {
                let mut geometry = page_geometry(doc, section, open.number);
                if section.direction != TextDirection::Horizontal {
                    geometry = sideways_page(&geometry, section.direction);
                }
                let areas = areas(section, &geometry);
                if areas.len() > 1
                    || open.region.areas != areas
                    || open.line_numbers != section.line_numbers
                {
                    let balance = !doc.settings.no_column_balance && !fills_columns;
                    let (top, bottom) = open.region.balance(balance, self.separator);
                    self.finish_region()?;
                    if let Some(open) = &mut self.open {
                        let page = (open.region.base_lines, open.region.page_top);
                        open.region = Region::new(areas, section.column_line, top, bottom);
                        (open.region.base_lines, open.region.page_top) = page;
                        // Space above the first paragraph stays.
                        open.region.explicit = top == geometry.top.0.abs();
                        open.region.follows = true;
                        open.line_numbers = section.line_numbers;
                    }
                }
            }
            fills_columns = section.fills_columns;
            if let Some(numbers) = &section.line_numbers
                && numbers.restart == LineNumberRestart::Section
            {
                self.next_line = numbers.start;
            }

            // `set_site` gives the column its width.
            let mut column = Column::new(1, self.fields(section, 0));
            column.previous = previous.take();
            column.allows_breaks = true;
            column.grid = section.grid_pitch.map(|pitch| pitch.0);
            column.cells = section.grid_cells.map(|cells| self.cells(cells));
            column.upright = section.direction.is_upright();
            column.section_start = true;
            if !same_page && let Some(previous) = &mut column.previous {
                previous.page_break = None;
            }
            let with_objects = blocks_with_objects(section);
            self.replay.start_section();
            let mut start = None;
            let mut i = 0;
            while let Some(block) = section.blocks.get(i) {
                let page = self.pages.count;
                let waits = !column.frames.is_empty();
                let here = (i < with_objects || waits).then(|| self.checkpoint(i, &column));
                let here = here.map(Rc::new);
                start = start.or_else(|| here.clone());
                if self.replay.moves(i, page)
                    && let Some(open) = self.open.as_mut().filter(|open| !open.region.is_blank())
                {
                    open.region.skip_columns();
                    self.next_column(section, false)?;
                }
                self.replay.start_block(i);
                if !self.floating_table(&section.blocks[i..], &mut column, section)? {
                    self.block(block, &mut column, section)?;
                }
                column.section_start = false;
                if let Some(first) = &start
                    && let Some(from) = self.replay.rewind(page, first)
                {
                    column = self.restore(&from);
                    self.kept.clear();
                    i = from.block;
                    start = Some(from);
                    continue;
                }
                if self.pages.count != page {
                    start = here;
                }
                i += 1;
            }
            while self.divided.is_some() {
                self.next_column(section, false)?;
            }
            self.set_site(&mut column, section);
            let mut strips = Vec::new();
            self.flow.finish(&mut column, &mut strips);
            let is_last = index + 1 == doc.sections.len();
            if is_last || doc.settings.endnotes_after_section {
                self.endnotes(&mut column, section)?;
            }
            for strip in strips {
                self.add(strip, section)?;
            }
            previous = column.previous;
            while is_last && !self.carried.is_empty()
                || self
                    .open
                    .as_ref()
                    .is_some_and(|o| is_last && o.region.has_overflow())
            {
                self.next_column(section, false)?;
            }
        }
        self.close_page()?;
        let pages = self.pages.count as u32;
        if doc.page_objects.iter().any(|own| own.page > Some(pages)) {
            let message = "an object with a place on a page that does not exist was dropped";
            self.flow.diagnostics.report(
                DiagnosticKind::Unsupported,
                "layout.page-object",
                message,
            );
        }
        Ok(())
    }

    fn check_time(&self) -> Result<()> {
        match self.limits.max_duration {
            Some(max) if self.started.elapsed() > max => Err(Error::LimitExceeded {
                limit: "max_duration (milliseconds)",
                max: max.as_millis() as u64,
            }),
            _ => Ok(()),
        }
    }

    /// Lays out a block and adds it to the page.
    fn block(&mut self, block: &'d Block, column: &mut Column, section: &'d Section) -> Result<()> {
        self.check_time()?;
        if let Block::Table(table) = block
            && !self.has_floats
            && self.flow.doc.notes.is_empty()
            && column.frames.is_empty()
            && has_parts(table)
        {
            return self.long_table(table, column, section);
        }
        let mut strips = Vec::new();
        column.lines = 0;
        let is_paragraph = matches!(block, Block::Paragraph(_));
        let moves_words = is_paragraph
            && self
                .flow
                .doc
                .settings
                .hyphenation
                .is_some_and(|rule| rule.at_page_end != PageEndHyphen::Allowed);
        let widths = |columns: &[TextColumn]| columns.windows(2).any(|c| c[0].width != c[1].width);
        let may_change = is_paragraph && (self.has_floats || widths(&section.columns));
        let own = match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        };
        let shows_page = own.is_some_and(|paragraph| {
            let mut content = paragraph.runs.iter().flat_map(|run| &run.content);
            content.any(|item| matches!(item, Inline::Field(FieldKind::Page(_))))
        });
        let is_divided = own.is_some_and(has_page_break);
        // How many pages after this one the paragraph starts.
        let mut later = 0;
        let mut repeat = None;
        for attempt in 0.. {
            self.set_site(column, section);
            column.fields.page = column.fields.page.saturating_add(later);
            // Objects shape the text only where the text ends up, so a block
            // that moves is laid out again.
            let objects = !column.site.obstacles.is_empty() || !column.frames.is_empty();
            let saved = (attempt == 0 && (objects || shows_page || block.has_floats()))
                .then(|| (column.clone(), self.flow.counters.clone()));
            column.displaced = false;
            let before =
                (moves_words || may_change).then(|| (column.clone(), self.flow.counters.clone()));
            self.flow.block(block, column, &mut strips)?;
            repeat = before
                .filter(|_| may_change || strips.iter().any(|strip| strip.hyphen.is_some()))
                .map(|(column, counters)| Repeat {
                    block,
                    column,
                    counters,
                    strips: strips.len(),
                });
            if let Some((before, counters)) = saved
                && let Some(first) = strips.first()
            {
                let moves = self.moves(first);
                let region = self.open.as_mut().map(|open| &mut open.region);
                let ended = first
                    .force_break
                    .zip(region)
                    .filter(|(kind, region)| region.can_end(*kind));
                if column.displaced && (moves || ended.is_some()) {
                    *column = before;
                    self.flow.counters = counters;
                    strips.clear();
                    let is_forced = ended.is_some();
                    if let Some((BreakKind::Page, region)) = ended {
                        region.skip_columns();
                    }
                    self.next_column(section, is_forced)?;
                    continue;
                }
                let is_last = |open: &OpenPage| open.region.is_last();
                if shows_page
                    && (moves && self.open.as_ref().is_some_and(is_last)
                        || !is_divided && self.breaks(first))
                {
                    *column = before;
                    self.flow.counters = counters;
                    strips.clear();
                    later = 1;
                    continue;
                }
            }
            break;
        }
        self.add_all(strips, &mut repeat, section)?;
        let keeps = |column: &Column| column.previous.as_ref().is_some_and(|p| !p.allows_break());
        match repeat.filter(|_| keeps(column)) {
            Some(repeat) => self.kept.push(repeat),
            None => self.kept.clear(),
        }
        Ok(())
    }

    /// Lays out a table in parts and adds each to the page before the next one.
    fn long_table(
        &mut self,
        table: &'d Table,
        column: &mut Column,
        section: &'d Section,
    ) -> Result<()> {
        column.lines = 0;
        self.set_site(column, section);
        let Some(mut open) = self.flow.open_table(table, column) else {
            return Ok(());
        };
        while !open.is_done() {
            self.check_time()?;
            let mut strips = Vec::new();
            self.flow.table_rows(&mut open, PART, column, &mut strips)?;
            self.add_all(strips, &mut None, section)?;
        }
        self.kept.clear();
        Ok(())
    }

    /// Whether a strip will start a new column.
    fn moves(&self, strip: &Strip) -> bool {
        let Some(open) = &self.open else {
            return false;
        };
        let slot = open.region.slot();
        !open.region.is_blank()
            && strip.force_break.is_none()
            && strip.height.max(strip.room) + strip.closing.height
                > open.region.text_bottom(self.separator) - slot.position(strip, &open.region)
    }

    /// Whether the document asks for a new page before a strip.
    fn breaks(&self, strip: &Strip) -> bool {
        let region = self.open.as_ref().map(|open| &open.region);
        strip.force_break == Some(BreakKind::Page)
            && region.is_some_and(|region| region.can_end(BreakKind::Page))
    }

    /// Tells a column where its next strip goes.
    fn set_site(&self, column: &mut Column, section: &Section) {
        let Some(open) = &self.open else {
            return;
        };
        let region = &open.region;
        let slot = region.slot();
        column.width = region.area().width;
        column.room = Some(region.bottom - region.top);
        column.fields = self.fields(section, open.number);
        let last = slot.strips.last();
        column.site = Site {
            x: region.area().x,
            y: last.map_or(region.top, |(y, strip)| y + strip.height),
            closing: last.map_or(0, |(_, strip)| strip.closing.height),
            top: match last {
                Some(_) => None,
                None => Some(region.explicit && region.is_first_slot()),
            },
            obstacles: region
                .obstacles()
                .into_iter()
                .chain(self.replay.obstacles(self.pages.count))
                .chain(
                    open.objects
                        .iter()
                        .filter_map(|own| own.obstacle(open.left(), 0)),
                )
                .collect(),
            page: Some((open.geometry, [0, 0])),
            cell: None,
            turned: open.direction != TextDirection::Horizontal,
            turns: Vec::new(),
        };
    }

    /// Lays out a floating table, the first of the given blocks, if it does not
    /// fit on the page. The text that it is anchored to then goes on beside the
    /// last part (`SwFlyAtContentFrame`).
    fn floating_table(
        &mut self,
        blocks: &[Block],
        column: &mut Column,
        section: &'d Section,
    ) -> Result<bool> {
        let settings = &self.flow.doc.settings;
        let [Block::Frame(frame), rest @ ..] = blocks else {
            return Ok(false);
        };
        let [table @ Block::Table(_)] = &frame.blocks[..] else {
            return Ok(false);
        };
        let grows_up = frame.placement.vertical == (VerticalAnchor::Margin, Offset::End);
        if settings.keep_floating_tables || section.columns.len() > 1 || grows_up {
            return Ok(false);
        }
        self.set_site(column, section);
        let counters = self.flow.counters.clone();
        let mut inner = Column::new(column.width, column.fields);
        inner.floating = true;
        let mut rows = Vec::new();
        self.flow.block(table, &mut inner, &mut rows)?;

        // The anchor is the next paragraph.
        let anchor = rest.iter().find(|block| !matches!(block, Block::Frame(_)));
        let mut lines = Vec::new();
        if let Some(anchor @ Block::Paragraph(_)) = anchor {
            let mut probe = column.clone();
            probe.frames.clear();
            // A break at its start comes after the table, which is anchored above it.
            probe.section_start = true;
            let counters = self.flow.counters.clone();
            self.flow.block(anchor, &mut probe, &mut lines)?;
            self.flow.counters = counters;
        }
        let mut line = lines.into_iter().next().unwrap_or_else(Strip::empty);
        if let Some(kind) = line.force_break.take()
            && let Some(open) = &mut self.open
            && open.region.can_end(kind)
        {
            if kind != BreakKind::Column {
                open.region.skip_columns();
            }
            self.next_column(section, true)?;
        }

        let height = rows.iter().map(|row| row.height).sum::<i32>()
            + rows.last().map_or(0, |row| row.closing.height);
        let placement = frame.placement.moved_left(inner.outdent);
        let (kind, _) = placement.vertical;
        let (left, y, bottom) = loop {
            self.set_site(column, section);
            let Some(open) = &self.open else {
                return Ok(false);
            };
            let region = &open.region;
            let anchor = region.slot().position(&line, region);
            let object = Object {
                width: inner.extent,
                height: if kind == VerticalAnchor::Paragraph {
                    0
                } else {
                    height
                },
                is_table: true,
                ..Default::default()
            };
            // Tables that wait for the same anchor are also in its way.
            let mut waiting = column.clone();
            let floats = place_frames(&mut waiting, anchor);
            let mut site = waiting.site;
            let obstacles = floats.iter().filter_map(|f| f.obstacle(site.x, anchor));
            site.obstacles.extend(obstacles.collect::<Vec<_>>());
            let mut place = site.place(object, &placement, column.width, anchor);
            place.object.height = height;
            site.avoid_tables(&mut place, column.width, anchor);
            let y = place.y(anchor);
            let mut bottom = region.text_bottom(self.separator);
            if settings.compatibility_mode < 15 && kind == VerticalAnchor::Page {
                // Word 2010 lets such a table reach into the footer.
                let body = region.bottom - region.top;
                bottom = open.geometry.height.0.min(y.max(region.top) + body);
            }
            if y + height <= bottom {
                self.flow.counters = counters;
                return Ok(false);
            }
            // The table moves together with its anchor if not even the first
            // rows fit.
            let moves = kind == VerticalAnchor::Paragraph && !region.is_blank();
            let page = region.bottom - region.top;
            if can_start(&rows, bottom - y, page) {
                break (place.left, y, bottom);
            }
            if !moves {
                // Its place would be below the text area, where nobody sees it.
                let first = rows
                    .first()
                    .map_or(0, |row| row.height + row.closing.height);
                let lowest = (bottom - first).max(region.top);
                break (place.left, y.min(lowest), bottom);
            }
            self.next_column(section, false)?;
        };

        while self.divided.is_some() {
            self.next_column(section, false)?;
        }
        if let Some(open) = self.open.as_mut().filter(|_| !column.frames.is_empty()) {
            // They come before the table, although its parts are placed first.
            let mut strip = Strip::empty();
            let anchor = open.region.slot().position(&strip, &open.region);
            strip.floats = place_frames(column, anchor);
            strip.take_references();
            open.region.push(strip, Vec::new());
        }
        self.divided = Some(DividedTable {
            rows: rows.into(),
            placement,
            left,
            width: inner.extent,
        });
        self.continue_table(Some((y, bottom)), section)?;
        if !self.flow.doc.settings.text_beside_divided_tables {
            while self.divided.is_some() {
                self.next_column(section, false)?;
            }
        }
        // The break has taken effect.
        column.pending_break = None;
        if let Some(previous) = &mut column.previous {
            previous.page_break = None;
        }
        Ok(true)
    }

    /// Puts the next part of a divided table on the page: between the given
    /// positions, or from the top of the text area.
    fn continue_table(&mut self, at: Option<(i32, i32)>, section: &'d Section) -> Result<()> {
        let separator = self.separator;
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        let Some(mut table) = self.divided.take() else {
            return Ok(());
        };
        let page = &open.region;
        let (top, bottom) = at.unwrap_or((page.top, page.text_bottom(separator)));
        let area = Area {
            x: page.area().x + table.left,
            width: table.width,
        };
        let mut part = Region::new(vec![area], false, top, bottom);
        part.explicit = at.is_some();
        let page = std::mem::replace(&mut open.region, part);
        let is_done = self.fill(&mut table.rows, section)?.is_none();
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        let mut region = std::mem::replace(&mut open.region, page);

        // Footnotes go below the text of the page.
        let slot = region.slot_mut();
        let notes = std::mem::take(&mut slot.notes);
        let overflow = std::mem::take(&mut slot.overflow);
        let end = slot.end(top);
        let page = &mut open.region;
        for note in notes {
            page.slot_mut().add_notes(None, note.lines);
        }
        stack_lines(&mut page.slot_mut().overflow, overflow);
        if end > top {
            let object = Object {
                width: table.width,
                height: end - top,
                is_table: true,
                ..Default::default()
            };
            let float = Float::fixed(object, table.left, top, &table.placement);
            page.table_parts.push(TablePart { region, float });
        }
        self.divided = (!is_done).then_some(table);
        Ok(())
    }

    fn cells(&self, cells: GridCells) -> Cells {
        let styles = &self.flow.doc.styles;
        let props = ParagraphProps::default();
        let text = styles.paragraph_run_props(&styles.default_run, &props);
        let size = text.size.map_or(0, |size| size.0);
        Cells {
            width: (size + cells.space.0).max(20) as f32,
            space: cells.space.0 as f32,
            snaps: cells.snaps,
        }
    }

    fn fields(&self, section: &Section, page: u32) -> FieldValues {
        FieldValues {
            page,
            page_format: section.page_number_format,
            page_count: self.page_count,
        }
    }

    /// Adds the endnotes that the text has referred to.
    fn endnotes(&mut self, column: &mut Column, section: &'d Section) -> Result<()> {
        let notes = std::mem::take(&mut self.flow.endnotes);
        if notes.is_empty() {
            return Ok(());
        }
        let mut line = Strip::empty();
        line.before = column.previous.as_ref().map_or(0, |p| p.space_below());
        line.height = self.separator;
        line.content = Content::Items(vec![self.note_line(column.width)]);
        self.add(line, section)?;
        column.previous = None;
        column.grid = None;
        column.cells = None;
        let doc = self.flow.doc;
        for note in notes {
            for block in &doc.notes[note].blocks {
                self.block(block, column, section)?;
            }
        }
        // A note cannot refer to further notes.
        self.flow.endnotes.clear();
        Ok(())
    }

    fn note_line(&self, width: i32) -> Item {
        note_line(self.note_line, width, self.separator)
    }

    /// Lines of the footnotes that a strip refers to, one below the other.
    fn footnotes(&mut self, strip: &Strip, section: &Section) -> Result<Vec<Placed>> {
        let mut notes = strip.notes.clone();
        if let Content::Row(row) = &strip.content {
            notes.extend(row.notes());
        }
        let Some(open) = self.open.as_ref().filter(|_| !notes.is_empty()) else {
            return Ok(Vec::new());
        };
        let fields = self.fields(section, open.number);
        let width = open.region.area().width;
        // Paragraphs of different notes have the space of other neighbours.
        let above = self.last_note.take();
        let mut previous = above.filter(|_| !open.region.slot().notes.is_empty());
        let counters = std::mem::take(&mut self.flow.counters);
        let mut lines = Vec::new();
        let mut height = 0;
        let doc = self.flow.doc;
        for note in notes {
            let mut column = Column::new(width, fields);
            column.upright = open.direction.is_upright();
            column.previous = previous;
            let (mut own, _) = self.flow.stack(&doc.notes[note].blocks, &mut column)?;
            own.iter_mut().for_each(|line| line.y += height);
            height = own.last().map_or(height, |line| line.y + line.height);
            lines.append(&mut own);
            previous = column.previous;
        }
        self.last_note = previous;
        self.flow.counters = counters;
        Ok(lines)
    }

    /// Adds a strip, moving to a new column or page when it does not fit.
    fn add(&mut self, strip: Strip, section: &'d Section) -> Result<()> {
        self.add_all(vec![strip], &mut None, section)
    }

    /// Adds the strips of a block, which `repeat` lays out again.
    fn add_all(
        &mut self,
        strips: Vec<Strip>,
        repeat: &mut Option<Repeat<'d>>,
        section: &'d Section,
    ) -> Result<()> {
        let mut queue = VecDeque::from(strips);
        while let Some(explicit) = self.fill(&mut queue, section)? {
            if !explicit
                && let Some(repeat) = repeat
                && self.move_divided_word(repeat, &mut queue)?
            {
                continue;
            }
            self.next_column(section, explicit)?;
            if !explicit && let Some(repeat) = repeat {
                self.go_on(repeat, &mut queue, section)?;
            }
        }
        Ok(())
    }

    /// Lays out a paragraph again whose rest goes to the current column, if
    /// objects or the width change the lines there.
    fn go_on(
        &mut self,
        repeat: &mut Repeat<'d>,
        queue: &mut VecDeque<Strip>,
        section: &'d Section,
    ) -> Result<()> {
        let Some(kept) = repeat.strips.checked_sub(queue.len()) else {
            return self.go_on_together(repeat, queue, section);
        };
        let Some(top) = self.open.as_ref().map(|open| {
            let region = &open.region;
            region.slot().end(region.top)
        }) else {
            return Ok(());
        };
        let mut next = repeat.column.clone();
        self.set_site(&mut next, section);
        let own = &repeat.column.site;
        let is_same = next.width == repeat.column.width
            && next.site.obstacles.is_empty()
            && own.obstacles.is_empty()
            && own.turns.is_empty()
            && !repeat.block.has_floats();
        if is_same {
            return Ok(());
        }
        if kept == 0 {
            next.site.turns.clear();
            repeat.column = next;
        } else {
            let column = &mut repeat.column;
            let site = &mut column.site;
            let dx = (site.x - next.site.x) as f32;
            let paper = next.site.paper_end();
            let areas = next.site.obstacles.into_iter();
            let mut areas: Vec<_> = areas.map(|area| area.shifted(dx, 0.0)).collect();
            let edge = |width: i32| Obstacle::right_of((site.x + width) as f32);
            if next.width < column.width {
                areas.push(edge(next.width));
            } else if next.width > column.width {
                let before = edge(column.width);
                for turn in &mut site.turns {
                    turn.areas.push(before.clone());
                }
                site.obstacles.push(before);
                column.width = next.width;
            }
            // The first line of a column has no space above.
            let leading = queue.front().map_or(0, |strip| strip.leading);
            site.turns.push(Turn {
                line: kept,
                y: top - leading,
                paper,
                areas,
            });
        }
        let mut strips = self.lay_out_again(repeat)?;
        *queue = strips.split_off(kept.min(strips.len())).into();
        Ok(())
    }

    /// The same for a paragraph that takes along the ones above, which stay with
    /// it.
    fn go_on_together(
        &mut self,
        repeat: &mut Repeat<'d>,
        queue: &mut VecDeque<Strip>,
        section: &'d Section,
    ) -> Result<()> {
        let mut above = queue.len() - repeat.strips;
        let mut from = self.kept.len();
        while above > 0 {
            let Some(own) = from.checked_sub(1).map(|i| &self.kept[i]) else {
                return Ok(());
            };
            from -= 1;
            if own.strips >= above {
                break;
            }
            above -= own.strips;
        }
        let mut moved = self.kept.split_off(from).into_iter();
        let Some(mut first) = moved.next() else {
            return Ok(());
        };
        let mut out: VecDeque<_> = queue.drain(..above).collect();
        self.go_on(&mut first, &mut out, section)?;
        self.kept.push(first);
        for mut own in moved {
            self.follow(&mut own, &mut out, section)?;
            self.kept.push(own);
        }
        self.follow(repeat, &mut out, section)?;
        *queue = out;
        Ok(())
    }

    /// Lays out a paragraph again below strips that wait for the current column.
    fn follow(
        &mut self,
        repeat: &mut Repeat<'d>,
        above: &mut VecDeque<Strip>,
        section: &'d Section,
    ) -> Result<()> {
        self.set_site(&mut repeat.column, section);
        let site = &mut repeat.column.site;
        if let Some(open) = &self.open {
            for strip in above.iter() {
                site.y = match site.top.take() {
                    Some(_) => open.region.slot().position(strip, &open.region),
                    None if strip.continues => site.y,
                    None => site.y + site.closing + strip.before,
                } + strip.height;
                site.closing = strip.closing.height;
            }
        }
        above.extend(self.lay_out_again(repeat)?);
        Ok(())
    }

    /// Lays out a paragraph again after a change to the state before it.
    fn lay_out_again(&mut self, repeat: &mut Repeat) -> Result<Vec<Strip>> {
        let counters = repeat.counters.clone();
        let counters = std::mem::replace(&mut self.flow.counters, counters);
        let mut column = repeat.column.clone();
        let mut strips = Vec::new();
        self.flow.block(repeat.block, &mut column, &mut strips)?;
        self.flow.counters = counters;
        repeat.strips = strips.len();
        Ok(strips)
    }

    /// Avoids a divided word at the end of the column, before the strips in the
    /// queue go to the next one. Returns whether that changed the strips, which
    /// then have to be added again (`WidowsAndOrphans::FindWidows` in
    /// LibreOffice's `sw/source/core/text/widorp.cxx`).
    fn move_divided_word(
        &mut self,
        repeat: &mut Repeat,
        queue: &mut VecDeque<Strip>,
    ) -> Result<bool> {
        let Some(open) = &mut self.open else {
            return Ok(false);
        };
        let slot = open.region.slot_mut();
        let Some((_, last)) = slot.strips.last().filter(|_| slot.overflow.is_empty()) else {
            return Ok(false);
        };
        let (Some(line), true) = (last.hyphen, queue.len() < repeat.strips) else {
            return Ok(false);
        };
        let at = slot.strips.len() - 1;
        let rule = self.flow.doc.settings.hyphenation;
        if rule.is_some_and(|rule| rule.at_page_end == PageEndHyphen::Allowed) {
            return Ok(false);
        }
        if rule.is_some_and(|rule| rule.at_page_end == PageEndHyphen::MovesLine) {
            if last.can_break && at > slot.repeated {
                let moved = slot.take_from(at);
                moved.into_iter().for_each(|strip| queue.push_front(strip));
            }
            return Ok(false);
        }
        if repeat.column.barred.contains(&line) {
            // The word is wider than the column.
            return Ok(false);
        }
        slot.take_from(at);
        repeat.column.barred.push(line);
        let kept = repeat.strips - queue.len() - 1;
        let mut strips = self.lay_out_again(repeat)?;
        *queue = strips.split_off(kept.min(strips.len())).into();
        Ok(true)
    }

    /// Adds strips to the current column. Returns whether the document asks for
    /// a new one when the rest must go there.
    fn fill(&mut self, queue: &mut VecDeque<Strip>, section: &'d Section) -> Result<Option<bool>> {
        let separator = self.separator;
        while let Some(mut strip) = queue.pop_front() {
            let footnotes = self.footnotes(&strip, section)?;
            let Some(open) = &mut self.open else {
                self.open_page(section, false, false)?;
                queue.push_front(strip);
                continue;
            };
            let region = &mut open.region;
            if let Some(kind) = strip.force_break.take()
                && region.can_end(kind)
            {
                match kind {
                    BreakKind::Column => region.has_column_break = true,
                    _ => region.skip_columns(),
                }
                queue.push_front(strip);
                return Ok(Some(true));
            }
            let starts_page =
                region.slot().is_empty() && !(region.explicit && region.is_first_slot());
            if starts_page && region.repeats_header(&strip).is_some() {
                region.push_header(&strip);
            }
            if region.slot().is_empty() {
                strip.trim_top();
            }

            let y = region.slot().position(&strip, region);
            let available = region.text_bottom(separator) - y - strip.closing.height;
            // Notes start below the rest of those above, in a later column.
            let waits = !footnotes.is_empty() && region.has_overflow();
            let extra = footnotes.last().filter(|_| !waits).map_or(0, |last| {
                let space = if region.slot().notes.is_empty() {
                    separator
                } else {
                    0
                };
                last.y + last.height + space
            });
            if !waits && strip.height.max(strip.room) + extra <= available {
                if !strip.floats.is_empty() {
                    self.replay.placed = Some(self.pages.count);
                    let covers = region.covers(&strip.floats, y);
                    self.replay.covers = covers.or(self.replay.covers.take());
                }
                region.push(strip, footnotes);
                continue;
            }

            let is_alone = region.slot().strips.len() == region.slot().repeated
                && region.table_parts.is_empty();
            // Below other text, the next page has more room.
            let is_first = is_alone && !region.follows;
            use Division::{Anywhere, Forced, Usual};
            let divisions: &[Division] = match is_first {
                true => &[Usual, Anywhere, Forced],
                false => &[Usual],
            };
            // A footnote may go on in the next column if it starts in this one.
            if extra > 0 && strip.height <= available {
                let space = if region.slot().notes.is_empty() {
                    separator
                } else {
                    0
                };
                let (head, tail) = split_lines(footnotes.clone(), available - strip.height - space);
                if !head.is_empty() || is_first {
                    region.push(strip, head);
                    region.slot_mut().overflow = tail;
                    return Ok(Some(false));
                }
            } else if let Content::Row(row) = &strip.content
                && (is_first || !row.cant_split)
                && let Some(cuts) = {
                    // With more notes than fit on a page, some of them go on on the next one.
                    let least = footnotes.first().map_or(0, |line| line.height + separator);
                    let rooms = [available - extra, available / 2, available - least];
                    let rooms = match is_first && extra > 0 {
                        true => &rooms[..],
                        false => &rooms[..1],
                    };
                    let cuts = |division: &Division| {
                        let mut rooms = rooms.iter();
                        rooms.find_map(|room| row.cuts(*room, *division))
                    };
                    divisions.iter().find_map(cuts)
                }
                && let Content::Row(row) =
                    std::mem::replace(&mut strip.content, Content::Items(Vec::new()))
            {
                let header = strip.header.iter().flat_map(|header| header.iter());
                let header: i32 = header.map(|strip| strip.height).sum();
                let page = region.bottom - region.top;
                let header = if header < page / 2 { header } else { 0 };
                let room = page - header - strip.closing.height;
                let (head, tail) = row.divide(cuts, [available, room]);
                let part = |(row, height): (_, i32)| Strip {
                    height,
                    content: Content::Row(Box::new(row)),
                    ..strip.clone()
                };
                let mut rest = part(tail);
                rest.can_break = true;
                rest.continues = true;
                rest.floats.clear();
                rest.marks.clear();
                rest.notes.clear();
                rest.pushed = 0;
                let mut head = part(head);
                head.closing = head.closing.unread();
                let mut footnotes = self.footnotes(&head, section)?;
                if let Some(open) = &mut self.open {
                    let mut rest = Vec::new();
                    if !waits && let Some(last) = footnotes.last() {
                        let space = match open.region.slot().notes.is_empty() {
                            true => separator,
                            false => 0,
                        };
                        let room = available - head.height - head.closing.height - space;
                        if last.y + last.height > room {
                            (footnotes, rest) = split_lines(footnotes, room);
                        }
                    }
                    open.region.push(head, footnotes);
                    stack_lines(&mut open.region.slot_mut().overflow, rest);
                }
                queue.push_front(rest);
                return Ok(Some(false));
            }
            if is_first {
                // Nothing would change in another column.
                region.push(strip, footnotes);
                continue;
            }
            if is_alone {
                // The other columns of this part of the page are just as low.
                let slot = region.slot_mut();
                slot.strips.clear();
                slot.repeated = 0;
                region.skip_columns();
                strip.leave_objects();
                queue.push_front(strip);
                return Ok(Some(false));
            }
            // Go back to the last place where the column may end.
            let slot = region.slot_mut();
            let mut from = slot.strips.len();
            if !strip.can_break {
                let allowed = (slot.repeated + 1..from).rev();
                let found = allowed.into_iter().find(|i| slot.strips[*i].1.can_break);
                from = found.unwrap_or(from);
            }
            let moved = slot.take_from(from);
            strip.leave_objects();
            queue.push_front(strip);
            for strip in moved.into_iter().rev() {
                queue.push_front(strip);
            }
            return Ok(Some(false));
        }
        Ok(None)
    }

    /// Moves on to the next column, which may be on a new page.
    fn next_column(&mut self, section: &'d Section, explicit: bool) -> Result<()> {
        if let Some(open) = &mut self.open {
            let overflow = std::mem::take(&mut open.region.slot_mut().overflow);
            stack_lines(&mut self.carried, overflow);
            if open.region.advance() {
                self.place_carried();
                return Ok(());
            }
        }
        self.close_page()?;
        // Word 2013 ignores the space above a paragraph on a new page even
        // after a page break (`SwFrame::IsCollapseUpper`).
        let explicit = explicit && self.flow.doc.settings.compatibility_mode < 15;
        self.open_page(section, false, explicit)
    }

    /// Puts the rest of a divided footnote at the start of a column.
    fn place_carried(&mut self) {
        let carried = std::mem::take(&mut self.carried);
        let Some(open) = self.open.as_mut().filter(|_| !carried.is_empty()) else {
            return;
        };
        let region = &mut open.region;
        // Leave room for some text, so that the text always advances.
        let room = (region.bottom - region.top) * 3 / 4 - self.separator;
        let (mut head, mut tail) = split_lines(carried, room);
        if head.is_empty() && !tail.is_empty() {
            head.push(tail.remove(0));
        }
        region.slot_mut().add_notes(None, head);
        region.slot_mut().overflow = tail;
    }

    fn open_page(&mut self, section: &'d Section, first: bool, explicit: bool) -> Result<()> {
        self.check_time()?;
        if self.pages.count >= self.limits.max_pages {
            return Err(Error::LimitExceeded {
                limit: "max_pages",
                max: self.limits.max_pages as u64,
            });
        }
        let section = match &section.following {
            Some(following) if !first => &**following,
            _ => section,
        };
        let number = self.next_number;
        self.next_number = number.saturating_add(1);
        let pick = |variants: &'d HeaderFooter| {
            let even = self.flow.doc.settings.even_and_odd_headers && number.is_multiple_of(2);
            match (first && section.title_page, even) {
                (true, _) => variants.first.as_ref(),
                (_, true) => variants.even.as_ref(),
                _ => variants.default.as_ref(),
            }
        };
        let (header, footer) = (pick(&section.headers), pick(&section.footers));

        let geometry = &page_geometry(self.flow.doc, section, number);
        if let Some(numbers) = &section.line_numbers
            && (numbers.restart == LineNumberRestart::Page || self.pages.count == 0)
        {
            self.next_line = numbers.start;
        }
        let height = geometry.height.0;
        let left = (geometry.left + geometry.gutter).0;
        let width = geometry.width.0 - left - geometry.right.0;
        let mut items = Vec::new();
        let background = match (&section.background, &self.flow.doc.background) {
            (Some(own), _) => Some((own.fill.clone(), own.insets)),
            (None, usual) => usual.clone().map(|fill| (fill, [Twips::ZERO; 4])),
        };
        items.extend(background.map(|(fill, [top, right, bottom, left])| {
            let is_back = self.flow.doc.settings.mirror_margins && number.is_multiple_of(2);
            let (start, end) = if is_back {
                (right, left)
            } else {
                (left, right)
            };
            let edges = [start.0, top.0, (geometry.width - end).0, height - bottom.0];
            painted(edges, fill)
        }));
        let fields = self.fields(section, number);
        // Lists in headers do not count along with those in the body.
        let counters = std::mem::take(&mut self.flow.counters);
        let boxes = &section.margin_boxes;
        let insets = [0, 1].map(|i: usize| {
            let own = &boxes[i];
            std::array::from_fn::<i32, 4, _>(|side| {
                let border = own.borders[side].map_or(0, |border| border.width.0);
                own.padding[side].0 + border
            })
        });
        let mut stack = |blocks: Option<&'d Arc<Vec<Block>>>, inset: [i32; 4], y| -> Result<_> {
            let mut column = Column::new(width - inset[0] - inset[2], fields);
            column.site.page = Some((*geometry, [left + inset[0], y + inset[1]]));
            let Some(blocks) = blocks else {
                return Ok(None);
            };
            let (strips, used) = self.flow.stack(blocks, &mut column)?;
            Ok(Some((strips, used + inset[1] + inset[3])))
        };
        let header = stack(header, insets[0], geometry.header.0)?;
        // A footer grows upwards, so its position follows from its height.
        let room = section.margin_room;
        let least = room.footer_height.0.max(MIN_HEADER);
        let footer_y = |used: i32| height - geometry.footer.0 - used.max(least);
        let mut laid_footer = stack(footer, insets[1], footer_y(0))?;
        if let Some((_, used)) = laid_footer
            && footer.is_some_and(|blocks| blocks.iter().any(Block::has_floats))
        {
            laid_footer = stack(footer, insets[1], footer_y(used))?;
        }
        self.flow.counters = counters;

        // Headers push the body away unless the margin is negative.
        let mut top = geometry.top.0.abs();
        if let Some((strips, used)) = header {
            let y = geometry.header.0;
            if geometry.top.0 >= 0 {
                top = top.max(y + used.max(MIN_HEADER) + room.header_gap.0);
            }
            let end = top - room.header_gap.0;
            items.extend(margin_box(&boxes[0], [left, y, left + width, end]));
            place(strips, left + insets[0][0], y + insets[0][1], &mut items);
        }
        let mut bottom = height - geometry.bottom.0.abs();
        if let Some((strips, used)) = laid_footer {
            let y = footer_y(used);
            if geometry.bottom.0 >= 0 {
                bottom = bottom.min(y - room.footer_gap.0);
            }
            let end = height - geometry.footer.0;
            items.extend(margin_box(&boxes[1], [left, y, left + width, end]));
            place(strips, left + insets[1][0], y + insets[1][1], &mut items);
        }
        items.extend(page_borders(section, geometry, first));
        let mut body = *geometry;
        if section.direction != TextDirection::Horizontal {
            // Now the header and footer decide where the lines start and end.
            body.top = Twips(top);
            body.bottom = Twips(height - bottom);
            body = sideways_page(&body, section.direction);
            (top, bottom) = (body.top.0, body.height.0 - body.bottom.0);
        }
        let areas = areas(section, &body);
        let objects = self.page_objects(section, &body, number, top)?;
        let mut region = Region::new(areas, section.column_line, top, bottom);
        region.explicit = explicit;
        if let Some(own) = &section.base_lines {
            region.base_lines = Some(self.flow.base_lines(own)?);
        }
        self.open = Some(OpenPage {
            page: Page {
                width: geometry.width,
                height: geometry.height,
                number,
                items,
            },
            number,
            region,
            geometry: body,
            direction: section.direction,
            align: section.align,
            line_numbers: section.line_numbers,
            behind: Vec::new(),
            front: Vec::new(),
            body: Vec::new(),
            objects,
        });
        self.place_carried();
        self.continue_table(None, section)
    }

    /// Lays out the objects that belong to the page that is being opened.
    fn page_objects(
        &mut self,
        section: &Section,
        geometry: &PageGeometry,
        number: u32,
        top: i32,
    ) -> Result<Vec<Float>> {
        let page = self.pages.count as u32 + 1;
        let all = self.flow.doc.page_objects.iter();
        let own = all.filter(|own| own.page.is_none_or(|own| own == page));
        let own = own.map(|own| &own.drawing).chain(&section.page_objects);
        let run = |drawing: &Arc<Drawing>| Run {
            content: vec![Inline::Drawing(drawing.clone())],
            ..Default::default()
        };
        let runs: Vec<_> = own.map(run).collect();
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        let block = Block::Paragraph(Paragraph {
            runs,
            ..Default::default()
        });
        let left = geometry.left + geometry.gutter;
        let width = (geometry.width - left - geometry.right).0;
        let mut column = Column::new(width, self.fields(section, number));
        column.site = Site {
            x: left.0,
            y: top,
            page: Some((*geometry, [0, 0])),
            turned: section.direction != TextDirection::Horizontal,
            ..Default::default()
        };
        let mut strips = Vec::new();
        self.flow.block(&block, &mut column, &mut strips)?;
        Ok(strips.into_iter().flat_map(|strip| strip.floats).collect())
    }

    /// Turns the strips of the current region into items of the page.
    fn finish_region(&mut self) -> Result<()> {
        let index = self.pages.count;
        let separator = self.separator;
        let mode = self.flow.doc.settings.compatibility_mode;
        let style = self.note_line;
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        let from_left = open.direction == TextDirection::UprightFromLeft;
        // Numbers of lines, with their right end and baseline.
        let mut numbers = Vec::new();
        let empty = Region::new(open.region.areas.clone(), false, 0, 0);
        let region = std::mem::replace(&mut open.region, empty);
        (open.region.base_lines, open.region.page_top) = (region.base_lines, region.page_top);
        open.body.extend(region.lines(separator));
        let parts = region.table_parts.into_iter().flat_map(|part| {
            let order = part.float.order();
            let slots = part.region.areas.into_iter().zip(part.region.slots);
            slots.map(move |(area, slot)| (area, slot, Some(order)))
        });
        let columns = region.areas.into_iter().zip(region.slots);
        let columns = columns.map(|(area, slot)| (area, slot, None));
        for (area, slot, order) in parts.chain(columns) {
            let mut text = Vec::new();
            let x = area.x;
            let mut y = region.bottom - slot.notes_height(separator);
            if !slot.notes.is_empty() {
                let mut line = note_line(style, area.width, separator);
                line.translate(x as f32, y as f32);
                text.push(line);
                y += separator;
            }
            for note in slot.notes {
                let height = note.height();
                place(note.lines, x, y, &mut text);
                y += height;
            }
            stack_lines(&mut self.carried, slot.overflow);

            // Where the backgrounds of the rows above end.
            let mut floor = 0;
            let mut strips = slot.strips.into_iter().enumerate().peekable();
            while let Some((i, (y, strip))) = strips.next() {
                let height = strip.height;
                let y = match from_left {
                    true => open.geometry.height.0 - y - height,
                    false => y,
                };
                for float in strip.floats {
                    let layer = if float.is_behind_body(mode) {
                        &mut open.behind
                    } else {
                        &mut open.front
                    };
                    layer.push((float.order(), float.items(x, y)));
                }
                let start = text.len();
                let (items, marks, notes) = match strip.content {
                    Content::Items(items) => (items, strip.marks, strip.notes),
                    Content::Row(row) => {
                        let (mut marks, mut notes) = (strip.marks, strip.notes);
                        if !strip.continues {
                            floor = start;
                        }
                        let count = row.backgrounds();
                        let row = row.render(height);
                        add_items(row.0, x, y, &mut text);
                        // Text of a merged cell can reach into this row.
                        text[floor..start + count].rotate_right(count);
                        floor += count;
                        marks.extend(row.1);
                        notes.extend(row.2);
                        (Vec::new(), marks, notes)
                    }
                };
                add_items(items, x, y, &mut text);
                if !strips.peek().is_some_and(|(_, (_, next))| next.continues) {
                    add_items(strip.closing.take_items(), x, y + height, &mut text);
                }
                if i < slot.repeated {
                    continue;
                }
                for note in notes {
                    if self.flow.doc.notes[note].by_page {
                        if self.page_notes.0 != index {
                            self.page_notes = (index, 0);
                        }
                        self.notes_before.insert(note, self.page_notes.1);
                        self.page_notes.1 += 1;
                    }
                }
                if let (Some(rule), Some(baseline)) = (&open.line_numbers, strip.baseline) {
                    if self.next_line.is_multiple_of(rule.every) {
                        numbers.push((self.next_line, x - rule.distance.0, y + baseline));
                    }
                    self.next_line = self.next_line.saturating_add(1);
                }
                let target = Destination {
                    page: index,
                    y: match open.direction {
                        TextDirection::Horizontal => y as f32,
                        _ => x as f32,
                    },
                };
                for mark in marks {
                    match mark {
                        Mark::Bookmark(name) => {
                            self.bookmarks.entry(name).or_insert(target);
                        }
                        Mark::Heading(level, text) => self.headings.push(Heading {
                            level,
                            text,
                            target,
                        }),
                    }
                }
            }
            match order {
                Some(order) => open.front.push((order, text)),
                None => open.body.append(&mut text),
            }
        }
        if numbers.is_empty() {
            return Ok(());
        }
        let styles = &self.flow.doc.styles;
        let style = styles.by_id.iter();
        let style = style.filter(|(_, style)| style.name.eq_ignore_ascii_case("line number"));
        let props = RunProps {
            style: style.map(|(id, _)| id.clone()).min(),
            ..Default::default()
        };
        let props = styles.resolve_run(&styles.default_run, &props);
        for (number, end, baseline) in numbers {
            let line = self.flow.text_line(&number.to_string(), &props)?;
            if let Some(open) = &mut self.open {
                let x = end - line.width as i32;
                add_items(line.items, x, baseline, &mut open.body);
            }
        }
        Ok(())
    }

    /// Stores the open page.
    fn close_page(&mut self) -> Result<()> {
        if let Some(open) = &mut self.open
            && !open.region.follows
        {
            let part = match open.align {
                CellAlign::Top => 0.0,
                CellAlign::Center => 0.5,
                CellAlign::Bottom => 1.0,
            };
            open.region.align(part, self.separator);
        }
        self.finish_region()?;
        let Some(mut open) = self.open.take() else {
            return Ok(());
        };
        let mode = self.flow.doc.settings.compatibility_mode;
        let left = open.left();
        for float in std::mem::take(&mut open.objects) {
            let layer = match float.is_behind_body(mode) {
                true => &mut open.behind,
                false => &mut open.front,
            };
            layer.push((float.order(), float.items(left, 0)));
        }
        let mut page = open.page;
        // Stable, so that objects of the same order keep the text's order.
        open.behind.sort_by_key(|(order, _)| *order);
        open.front.sort_by_key(|(order, _)| *order);
        let behind = open.behind.into_iter().flat_map(|(_, items)| items);
        let front = open.front.into_iter().flat_map(|(_, items)| items);
        let items = behind.chain(open.body).chain(front);
        match open.direction {
            TextDirection::Horizontal => page.items.extend(items),
            direction => {
                let area = [0.0, 0.0, page.width.0 as f32, page.height.0 as f32];
                page.items.push(turned(items.collect(), direction, area));
            }
        }
        self.pages.count += 1;
        match &mut self.pages.sink {
            // This is not the last pass if the number of pages shows and is not known yet.
            Some(_) if self.flow.shows_page_count && self.page_count == 0 => {}
            Some(sink) => sink.page(page, &self.flow.fonts, &HashMap::new()),
            None => self.pages.kept.push(page),
        }
        Ok(())
    }
}

/// Whether a document has links to its own places, which are only known at the end.
fn has_links(doc: &WordDocument) -> bool {
    fn any(blocks: &[Block]) -> bool {
        blocks.iter().any(|block| match block {
            Block::Paragraph(paragraph) => paragraph
                .runs
                .iter()
                .any(|run| matches!(run.link.as_deref(), Some(LinkTarget::Bookmark(_)))),
            Block::Table(table) => {
                let mut cells = table.rows.iter().flat_map(|row| &row.cells);
                cells.any(|cell| match &cell.text {
                    Some(own) => any(std::slice::from_ref(&own.like)),
                    None => any(&cell.blocks),
                })
            }
            Block::Frame(frame) => any(&frame.blocks),
        })
    }
    doc.sections.iter().any(|section| {
        let edges = [&section.headers, &section.footers];
        let mut edges = edges
            .into_iter()
            .flat_map(|own| [&own.default, &own.first, &own.even])
            .flatten();
        any(&section.blocks) || edges.any(|blocks| any(blocks))
    })
}

/// Draws the box around a header or footer: left, top, right and bottom.
fn margin_box(own: &MarginBox, edges: [i32; 4]) -> Vec<Item> {
    let [left, top, right, bottom] = edges;
    let fill = own
        .fill
        .clone()
        .map(|fill| painted([left, top, right, bottom], fill));
    let borders = box_items(edges, own.borders);
    fill.into_iter().chain(borders).collect()
}

/// A rectangle from its left, top, right and bottom edge.
fn painted([left, top, right, bottom]: [i32; 4], fill: Fill) -> Item {
    let area = display::Area {
        x: left as f32,
        y: top as f32,
        width: (right - left) as f32,
        height: (bottom - top) as f32,
    };
    let corners = [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(PathCommand::Line);
    let path = [PathCommand::Move([0.0; 2])].into_iter().chain(corners);
    let outline = Outline {
        path: path.chain([PathCommand::Close]).collect(),
        fill: Some(fill),
        stroke: None,
    };
    Item::Path(area, Box::new(outline))
}

/// Whether the first rows of a table that have to stay together, or a part of
/// the last of them, fit into a height. Only a row that is higher than the page
/// is divided against its settings.
fn can_start(rows: &[Strip], room: i32, page: i32) -> bool {
    let next = rows.iter().skip(1).position(|row| row.can_break);
    let mut count = next.map_or(rows.len(), |next| next + 1);
    if rows[..count].iter().map(|row| row.height).sum::<i32>() > page {
        count = count.min(1);
    }
    let Some((last, above)) = rows[..count].split_last() else {
        return true;
    };
    let room = room - above.iter().map(|row| row.height).sum::<i32>();
    last.height + last.closing.height <= room
        || matches!(&last.content, Content::Row(row)
            if (!row.cant_split || last.height > page) && row.cuts(room, Division::Usual).is_some())
}

/// The line above notes, relative to the space of height `separator` that it is
/// in.
fn note_line(style: Option<NoteLine>, width: i32, separator: i32) -> Item {
    let Some(style) = style else {
        let (length, thickness) = NOTE_LINE;
        let y = separator * 6 / 10;
        return rect(0, y, length.min(width), thickness, Rgb(0, 0, 0));
    };
    let length = width * i32::from(style.length.min(100)) / 100;
    let x = match style.align {
        Alignment::Center => (width - length) / 2,
        Alignment::End => width - length,
        _ => 0,
    };
    rect(x, style.before.0, length, style.width.0, style.color)
}

/// The page as its vertical lines see it. Lines from the left are laid out from
/// the right and mirrored in the end.
fn sideways_page(page: &PageGeometry, direction: TextDirection) -> PageGeometry {
    let mut page = *page;
    if direction == TextDirection::UprightFromLeft {
        let left = page.left + page.gutter;
        (page.left, page.right, page.gutter) = (page.right, left, Twips::ZERO);
    }
    turned_page(&page)
}

/// Size and margins of a page, with its margins exchanged on the back of a
/// sheet if the document asks for it.
fn page_geometry(doc: &WordDocument, section: &Section, number: u32) -> PageGeometry {
    let page = section.page;
    if !doc.settings.mirror_margins || !number.is_multiple_of(2) {
        return page;
    }
    PageGeometry {
        left: page.right,
        right: page.left + page.gutter,
        gutter: Twips::ZERO,
        ..page
    }
}

fn page_borders(section: &Section, page: &PageGeometry, first: bool) -> Vec<Item> {
    let borders = &section.borders;
    let shown = match borders.pages {
        BorderPages::All => true,
        BorderPages::First => first,
        BorderPages::NotFirst => !first,
    };
    if !shown {
        return Vec::new();
    }
    let edges = &borders.edges;
    // Outer edge of a border: its gap counts inwards from the page edge, or
    // outwards from the text.
    let outer = |border: Option<Border>, margin: i32| match visible(border) {
        Some(border) if borders.from_page => border.space.0,
        Some(border) => margin - border.space.0 - border.width.0,
        None => margin,
    };
    let left = outer(edges.start, (page.left + page.gutter).0);
    let right = page.width.0 - outer(edges.end, page.right.0);
    let top = outer(edges.top, page.top.0.abs());
    let bottom = page.height.0 - outer(edges.bottom, page.bottom.0.abs());
    let sides = [edges.start, edges.top, edges.end, edges.bottom];
    box_items([left, top, right, bottom], sides)
}

/// Position of the text columns on the page.
fn areas(section: &Section, geometry: &PageGeometry) -> Vec<Area> {
    let left = (geometry.left + geometry.gutter).0;
    if section.columns.is_empty() {
        let width = geometry.width.0 - left - geometry.right.0;
        return vec![Area {
            x: left,
            width: width.max(1),
        }];
    }
    let mut x = left;
    let area = |column: &foliarch_core::word::TextColumn| {
        let area = Area {
            x,
            width: column.width.0.max(1),
        };
        x += column.width.0 + column.gap.0;
        area
    };
    section.columns.iter().map(area).collect()
}

fn add_items(items: Vec<Item>, x: i32, y: i32, out: &mut Vec<Item>) {
    out.extend(items.into_iter().map(|mut item| {
        item.translate(x as f32, y as f32);
        item
    }));
}

fn place(strips: Vec<Placed>, x: i32, y: i32, out: &mut Vec<Item>) {
    for strip in strips {
        let y = y + strip.y;
        add_items(strip.draw().0, x, y, out);
    }
}
