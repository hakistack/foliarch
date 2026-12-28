//! Fills a page again after an object with a place of its own on the page
//! turned out to cover text above its anchor.
//!
//! The text then leaves the room free from the start of the page. If that
//! moves the anchor to the next page, the object goes there with it, and the
//! page ends before the anchor.

use std::rc::Rc;

use foliarch_core::Diagnostics;
use foliarch_core::drawing::{Placement, Wrap};
use foliarch_core::word::{Block, Inline, Section};

use super::{DividedTable, OpenPage, Paginator};
use crate::display::Destination;
use crate::flow::{Column, Placed};
use crate::lines::Obstacle;
use crate::numbering::Counters;

/// Pages of a document that may be filled again. Later objects may cover text.
const MAX_REPLAYS: usize = 500;

/// The state before a block.
pub(super) struct Checkpoint {
    pub block: usize,
    column: Column,
    open: Option<OpenPage>,
    counters: Counters,
    diagnostics: Diagnostics,
    halo_pixels: u64,
    endnotes: usize,
    pages: usize,
    headings: usize,
    /// Bookmarks in the finished regions of the open page.
    bookmarks: Vec<(String, Destination)>,
    next_number: u32,
    page_notes: (usize, u32),
    carried: Vec<Placed>,
    next_line: u32,
    divided: Option<DividedTable>,
}

/// Room for the object of a block that has not been reached yet.
struct Reserved {
    block: usize,
    page: usize,
    obstacle: Obstacle,
    /// Whether the page ends before the block instead.
    moves: bool,
    /// The state before the block that started the page.
    start: Rc<Checkpoint>,
}

/// What is known about objects in the current section.
#[derive(Default)]
pub(super) struct Replay {
    reserved: Vec<Reserved>,
    count: usize,
    /// The block that is being laid out.
    block: usize,
    /// The page of its last object, and what that covers.
    pub placed: Option<usize>,
    pub covers: Option<Obstacle>,
}

impl Replay {
    pub fn start_section(&mut self) {
        self.reserved.clear();
    }

    pub fn start_block(&mut self, block: usize) {
        self.block = block;
        self.placed = None;
        self.covers = None;
    }

    /// Areas of a page that text has to leave free for later objects.
    pub fn obstacles(&self, page: usize) -> impl Iterator<Item = Obstacle> {
        let waits = move |r: &&Reserved| r.page == page && r.block > self.block && !r.moves;
        self.reserved
            .iter()
            .filter(waits)
            .map(|r| r.obstacle.clone())
    }

    /// Whether the page ends before a block.
    pub fn moves(&self, block: usize, page: usize) -> bool {
        let is_same = |r: &Reserved| r.block == block && r.page == page && r.moves;
        self.reserved.iter().any(is_same)
    }

    /// Decides whether to go back after a block that began on `page`, which
    /// started with `start`.
    pub fn rewind(&mut self, page: usize, start: &Rc<Checkpoint>) -> Option<Rc<Checkpoint>> {
        if self.count == MAX_REPLAYS {
            return None;
        }
        let block = self.block;
        let known = self.reserved.iter().position(|r| r.block == block);
        let start = if let Some(known) = known {
            let known = &mut self.reserved[known];
            if known.moves || self.placed == Some(known.page) {
                return None;
            }
            known.moves = true;
            known.start.clone()
        } else {
            let obstacle = self.covers.take().filter(|_| self.placed == Some(page))?;
            self.reserved.push(Reserved {
                block,
                page,
                obstacle,
                moves: false,
                start: start.clone(),
            });
            start.clone()
        };
        self.count += 1;
        // What follows is different now.
        self.reserved.retain(|r| r.block <= block);
        Some(start)
    }
}

impl Paginator<'_, '_, '_> {
    pub(super) fn checkpoint(&self, block: usize, column: &Column) -> Checkpoint {
        let own = self.bookmarks.iter();
        let bookmarks = own.filter(|(_, target)| target.page == self.pages.count);
        Checkpoint {
            block,
            column: column.clone(),
            open: self.open.clone(),
            counters: self.flow.counters.clone(),
            diagnostics: self.flow.diagnostics.clone(),
            halo_pixels: self.flow.halo_pixels,
            endnotes: self.flow.endnotes.len(),
            pages: self.pages.count,
            headings: self.headings.len(),
            bookmarks: bookmarks.map(|(name, own)| (name.clone(), *own)).collect(),
            next_number: self.next_number,
            page_notes: self.page_notes,
            carried: self.carried.clone(),
            next_line: self.next_line,
            divided: self.divided.clone(),
        }
    }

    pub(super) fn restore(&mut self, from: &Checkpoint) -> Column {
        self.open = from.open.clone();
        self.flow.counters = from.counters.clone();
        self.flow.diagnostics = from.diagnostics.clone();
        self.flow.halo_pixels = from.halo_pixels;
        self.flow.endnotes.truncate(from.endnotes);
        self.pages.count = from.pages;
        self.pages.kept.truncate(from.pages);
        self.headings.truncate(from.headings);
        self.bookmarks.retain(|_, target| target.page < from.pages);
        self.bookmarks.extend(from.bookmarks.iter().cloned());
        self.next_number = from.next_number;
        self.page_notes = from.page_notes;
        self.carried = from.carried.clone();
        self.next_line = from.next_line;
        self.divided = from.divided.clone();
        from.column.clone()
    }
}

/// How many blocks of a section it takes to reach its last object that text
/// goes around.
pub(super) fn blocks_with_objects(section: &Section) -> usize {
    let goes_around = |placement: &Placement| placement.wrap != Wrap::None;
    let has_object = |block: &Block| match block {
        Block::Paragraph(paragraph) => {
            let mut content = paragraph.runs.iter().flat_map(|run| &run.content);
            content.any(|item| {
                matches!(item, Inline::Drawing(drawing)
                    if drawing.placement.as_ref().is_some_and(goes_around))
            })
        }
        Block::Frame(frame) => goes_around(&frame.placement),
        Block::Table(_) => false,
    };
    let last = section.blocks.iter().rposition(has_object);
    last.map_or(0, |last| last + 1)
}
