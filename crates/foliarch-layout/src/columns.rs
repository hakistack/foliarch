//! Text columns on a page and the footnotes below them.

use foliarch_core::word::{BreakKind, Rgb};

use crate::display::Item;
use crate::drawing::Float;
use crate::flow::{Content, Placed, Strip, rect};
use crate::lines::Obstacle;
use crate::table::Division;

/// An object may reach this far into the text above, about a point, before
/// the text gives way.
const MIN_COVERED: f32 = 20.0;

/// Horizontal extent of a column on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Area {
    pub x: i32,
    pub width: i32,
}

/// Footnotes of one strip, or the rest of one from the column before.
#[derive(Clone)]
pub(crate) struct Note {
    strip: Option<usize>,
    pub lines: Vec<Placed>,
}

impl Note {
    pub fn height(&self) -> i32 {
        self.lines.last().map_or(0, |line| line.y + line.height)
    }
}

/// Content of one column.
#[derive(Clone, Default)]
pub(crate) struct Slot {
    /// Strips with their vertical positions.
    pub strips: Vec<(i32, Strip)>,
    /// How many of the strips are a repeated table header.
    pub repeated: usize,
    pub notes: Vec<Note>,
    /// Lines of footnotes that did not fit.
    pub overflow: Vec<Placed>,
}

impl Slot {
    pub fn is_empty(&self) -> bool {
        self.strips.is_empty()
    }

    /// Where `strip` would start below the strips already in the column.
    pub fn position(&self, strip: &Strip, region: &Region) -> i32 {
        let y = self.below(strip, region);
        match (strip.based, region.base_lines) {
            (Some(baseline), Some([first, pitch])) => {
                y + (region.page_top + first - y - baseline).rem_euclid(pitch)
            }
            _ => y,
        }
    }

    /// The same without the way to the next base line.
    fn below(&self, strip: &Strip, region: &Region) -> i32 {
        let y = match self.strips.last() {
            Some((y, last)) => {
                let closing = if strip.continues {
                    0
                } else {
                    last.closing.height
                };
                y + last.height + closing + strip.before
            }
            None if region.follows && region.is_first_slot() => region.top + strip.before,
            None if region.explicit && region.is_first_slot() => region.top + strip.top_before,
            None => region.top,
        };
        y + strip.pushed
    }

    pub fn add_notes(&mut self, strip: Option<usize>, lines: Vec<Placed>) {
        if !lines.is_empty() {
            self.notes.push(Note { strip, lines });
        }
    }

    /// Height of the notes with the space above them.
    pub fn notes_height(&self, separator: i32) -> i32 {
        match self.notes.is_empty() {
            true => 0,
            false => separator + self.notes.iter().map(Note::height).sum::<i32>(),
        }
    }

    /// Removes the strips from `from` on, with their notes.
    pub fn take_from(&mut self, from: usize) -> Vec<Strip> {
        self.notes
            .retain(|note| note.strip.is_none_or(|strip| strip < from));
        let moved = self.strips.split_off(from);
        let strip = |(_, mut strip): (i32, Strip)| {
            strip.leave_objects();
            strip
        };
        moved.into_iter().map(strip).collect()
    }

    /// Position below the last strip.
    pub fn end(&self, top: i32) -> i32 {
        let end = |(y, strip): &(i32, Strip)| y + strip.height + strip.closing.height;
        self.strips.last().map_or(top, end)
    }
}

/// Columns side by side, which take up a page or a part of it.
#[derive(Clone)]
pub(crate) struct Region {
    pub areas: Vec<Area>,
    pub slots: Vec<Slot>,
    current: usize,
    /// Whether a line separates the columns.
    line: bool,
    pub top: i32,
    pub bottom: i32,
    /// First base line below the top of the text of the page, and the distance
    /// between them.
    pub base_lines: Option<[i32; 2]>,
    pub page_top: i32,
    /// Whether the document, not overflow, started the page.
    pub explicit: bool,
    /// Whether other text is above on the same page.
    pub follows: bool,
    /// Whether the document itself ends one of the columns.
    pub has_column_break: bool,
    /// Parts of floating tables that go on on other pages.
    pub table_parts: Vec<TablePart>,
}

/// The rows of a divided floating table on one page.
#[derive(Clone)]
pub(crate) struct TablePart {
    pub region: Region,
    /// The area they take up.
    pub float: Float,
}

impl Region {
    pub fn new(areas: Vec<Area>, line: bool, top: i32, bottom: i32) -> Self {
        Self {
            slots: areas.iter().map(|_| Slot::default()).collect(),
            areas,
            current: 0,
            line,
            top,
            bottom,
            base_lines: None,
            page_top: top,
            explicit: false,
            follows: false,
            has_column_break: false,
            table_parts: Vec::new(),
        }
    }

    /// Whether nothing takes up space in the current column.
    pub fn is_blank(&self) -> bool {
        self.slot().is_empty() && self.table_parts.is_empty()
    }

    pub fn slot(&self) -> &Slot {
        &self.slots[self.current]
    }

    pub fn slot_mut(&mut self) -> &mut Slot {
        &mut self.slots[self.current]
    }

    pub fn area(&self) -> Area {
        self.areas[self.current]
    }

    pub fn is_first_slot(&self) -> bool {
        self.current == 0
    }

    /// Whether a break of this kind has an effect, because something precedes
    /// it.
    pub fn can_end(&self, kind: BreakKind) -> bool {
        let is_start = kind == BreakKind::Column || !self.follows;
        !self.slot().is_empty() || !self.is_first_slot() || !is_start
    }

    /// Whether no other column follows on the page.
    pub fn is_last(&self) -> bool {
        self.current + 1 == self.areas.len()
    }

    /// Moves to the next column, if there is one.
    pub fn advance(&mut self) -> bool {
        let has_next = self.current + 1 < self.areas.len();
        self.current += usize::from(has_next);
        has_next
    }

    /// Leaves the remaining columns empty.
    pub fn skip_columns(&mut self) {
        let overflow = std::mem::take(&mut self.slot_mut().overflow);
        self.current = self.areas.len() - 1;
        stack_lines(&mut self.slot_mut().overflow, overflow);
    }

    pub fn has_overflow(&self) -> bool {
        !self.slot().overflow.is_empty()
    }

    /// Lowest position for text in the current column.
    pub fn text_bottom(&self, separator: i32) -> i32 {
        self.bottom - self.slot().notes_height(separator)
    }

    /// Adds a strip to the current column.
    pub fn push(&mut self, mut strip: Strip, notes: Vec<Placed>) {
        let y = self.slot().position(&strip, self);
        let moved = y - self.slot().below(&strip, self);
        strip.floats.iter_mut().for_each(|float| float.stay(moved));
        let slot = self.slot_mut();
        // The rest of the notes above comes first.
        if slot.overflow.is_empty() {
            slot.add_notes(Some(slot.strips.len()), notes);
        } else {
            stack_lines(&mut slot.overflow, notes);
        }
        slot.strips.push((y, strip));
    }

    /// The height of the header that a strip repeats at the top of a column, if that leaves
    /// room for a part of the strip.
    pub fn repeats_header(&self, strip: &Strip) -> Option<i32> {
        let height = strip.header.iter().flat_map(|header| header.iter());
        let height: i32 = height.map(|strip| strip.height).sum();
        let page = self.bottom - self.top;
        let room = page - height - strip.closing.height;
        let fits = strip.height <= room
            || matches!(&strip.content, Content::Row(row)
                if [Division::Usual, Division::Anywhere]
                    .iter()
                    .any(|division| row.cuts(room, *division).is_some()));
        (strip.header.is_some() && height < page / 2 && fits).then_some(height)
    }

    /// Adds the header that a strip repeats to an empty column.
    pub fn push_header(&mut self, strip: &Strip) {
        for strip in strip.header.iter().flat_map(|header| header.iter()) {
            self.push(strip.clone(), Vec::new());
        }
        self.slot_mut().repeated = self.slot().strips.len();
    }

    /// Moves the text down by this part of the space below it.
    pub fn align(&mut self, part: f32, separator: i32) {
        let free = self
            .slots
            .iter()
            .map(|slot| self.bottom - slot.notes_height(separator) - slot.end(self.top));
        let shift = (free.min().unwrap_or(0).max(0) as f32 * part) as i32;
        for (y, _) in self.slots.iter_mut().flat_map(|slot| &mut slot.strips) {
            *y += shift;
        }
    }

    /// The first of the objects with a place of its own on the page that covers
    /// text above.
    pub fn covers(&self, floats: &[Float], y: i32) -> Option<Obstacle> {
        let covers = |area: &Obstacle| {
            self.areas.iter().zip(&self.slots).any(|(column, slot)| {
                let is_beside =
                    area.left >= (column.x + column.width) as f32 || area.right <= column.x as f32;
                let is_covered = |(y, strip): &(i32, Strip)| {
                    let bottom = (y + strip.height) as f32;
                    strip.is_visible()
                        && area.top + MIN_COVERED < bottom
                        && area.bottom - MIN_COVERED > *y as f32
                };
                !is_beside && slot.strips.iter().any(is_covered)
            })
        };
        let fixed = floats.iter().filter(|float| float.is_fixed());
        let mut areas = fixed.filter_map(|float| float.obstacle(self.area().x, y));
        areas.find(covers)
    }

    /// Areas that text must avoid.
    pub fn obstacles(&self) -> Vec<Obstacle> {
        let slots = self.areas.iter().zip(&self.slots);
        let strips = slots.flat_map(|(area, slot)| slot.strips.iter().map(|s| (area.x, s)));
        let own = strips
            .flat_map(|(x, (y, strip))| strip.floats.iter().filter_map(move |f| f.obstacle(x, *y)));
        let x = self.area().x;
        let parts = self.table_parts.iter();
        own.chain(parts.filter_map(|part| part.float.obstacle(x, 0)))
            .collect()
    }

    /// Ends the region before the end of the page and returns the space that
    /// is left. Balancing gives all columns about the same height.
    pub fn balance(&mut self, balance: bool, separator: i32) -> (i32, i32) {
        let has_notes = self.slots.iter().any(|slot| !slot.notes.is_empty());
        if balance && self.areas.len() > 1 && !has_notes && !self.has_column_break {
            self.distribute();
        }
        let ends = self.slots.iter().map(|slot| slot.end(self.top));
        let top = ends.max().unwrap_or(self.top);
        let notes = self.slots.iter().map(|slot| slot.notes_height(separator));
        (top, self.bottom - notes.max().unwrap_or(0))
    }

    fn distribute(&mut self) {
        // Other columns get the headers of tables again.
        let strips = self
            .slots
            .iter()
            .flat_map(|slot| &slot.strips[slot.repeated..]);
        let strips: Vec<Strip> = strips.map(|(_, strip)| strip.clone()).collect();
        // The smallest height that is enough, to within a twip.
        let (mut low, mut high) = (0, self.bottom - self.top);
        while low < high {
            let middle = (low + high) / 2;
            match self.fill(&strips, middle) {
                Some(_) => high = middle,
                None => low = middle + 1,
            }
        }
        let Some(starts) = self.fill(&strips, high) else {
            // It only fits as it is.
            return;
        };
        for slot in &mut self.slots {
            slot.strips.clear();
            slot.repeated = 0;
        }
        self.current = 0;
        for (i, mut strip) in strips.into_iter().enumerate() {
            while self.current + 1 < self.areas.len() && i >= starts[self.current + 1] {
                self.current += 1;
            }
            if self.slot().is_empty() {
                if self.repeats_header(&strip).is_some() {
                    self.push_header(&strip);
                }
                strip.trim_top();
            }
            self.push(strip, Vec::new());
        }
    }

    /// The first strip of each column when columns are `height` high, or
    /// `None` if there are too many strips.
    fn fill(&self, strips: &[Strip], height: i32) -> Option<Vec<usize>> {
        let mut starts = vec![0];
        let mut y = 0;
        let mut i = 0;
        while i < strips.len() {
            let strip = &strips[i];
            let start = starts[starts.len() - 1];
            if i > start {
                let closing = strips[i - 1].closing.height;
                y += strip.before + strip.pushed + if strip.continues { 0 } else { closing };
            } else {
                y = self.repeats_header(strip).unwrap_or(0);
            }
            if y + strip.height + strip.closing.height > height {
                let next = (start + 1..=i).rev().find(|i| strips[*i].can_break)?;
                if starts.len() == self.areas.len() {
                    return None;
                }
                starts.push(next);
                i = next;
                continue;
            }
            y += strip.height;
            i += 1;
        }
        starts.resize(self.areas.len(), strips.len());
        Some(starts)
    }

    /// Lines between the columns.
    pub fn lines(&self, separator: i32) -> Vec<Item> {
        if !self.line {
            return Vec::new();
        }
        let ends = self.slots.iter().map(|slot| match slot.notes.is_empty() {
            true => slot.end(self.top),
            false => self.bottom.max(separator),
        });
        let height = ends.max().unwrap_or(self.top) - self.top;
        let gaps = self.areas.windows(2);
        gaps.map(|pair| {
            let x = (pair[0].x + pair[0].width + pair[1].x) / 2;
            rect(x, self.top, 5, height, Rgb(0, 0, 0))
        })
        .collect()
    }
}

/// Puts stacked lines below others.
pub(crate) fn stack_lines(lines: &mut Vec<Placed>, below: Vec<Placed>) {
    let end = lines.last().map_or(0, |line| line.y + line.height);
    lines.extend(below.into_iter().map(|line| Placed {
        y: line.y + end,
        ..line
    }));
}

/// Divides stacked lines at a height. Positions in both parts start at zero.
pub(crate) fn split_lines(mut lines: Vec<Placed>, room: i32) -> (Vec<Placed>, Vec<Placed>) {
    let fits = |line: &&Placed| line.y + line.height <= room;
    let count = lines.iter().take_while(fits).count();
    let mut rest = lines.split_off(count);
    if let Some(shift) = rest.first().map(|line| line.y) {
        rest.iter_mut().for_each(|line| line.y -= shift);
    }
    (lines, rest)
}
