//! Table geometry, borders and rows.
//!
//! Table position, cell padding and row heights follow LibreOffice (MPL-2.0):
//! `DomainMapperTableHandler.cxx` in `sw/source/writerfilter/dmapper` and
//! `tabfrm.cxx` in `sw/source/core/layout`.

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use foliarch_core::drawing::{PathCommand, Stroke, WrapSide};
use foliarch_core::word::{
    Alignment, Block, Border, Borders, BreakKind, CellAlign, CellProps, ParagraphProps, Rgb,
    RoundBox, RowHeight, RunProps, StyleKind, Table, TableFormat, TableProps, TableRegion,
    TableRow, TextDirection, VerticalMerge, Width,
};
use foliarch_core::{Result, Twips};

use crate::borders::border_items;
use crate::canvas::UNIT;
use crate::changes;
use crate::display::{Area, Group, Item, Outline};
use crate::drawing::{RECTANGLE, Site, sideways};
use crate::flow::{
    Closing, Column, Content, Flow, Mark, Placed, Previous, Strip, paragraph_props, place_frames,
    rect, visible,
};
use crate::lines::Obstacle;
use crate::numbering::Counters;

/// With more header rows than this LibreOffice repeats none
/// (`HEADER_ROW_LIMIT_FOR_MSO_WORKAROUND`).
const MAX_HEADER_ROWS: usize = 10;
/// Rows of a long table that are laid out together. More than [`MAX_HEADER_ROWS`].
pub(crate) const PART: usize = 200;
/// Tables with a footer and more rows than this are laid out in parts, which takes them more
/// time, because the footer comes first.
const LONG_WITH_FOOTER: usize = 10_000;

/// Start and end padding of cells in tables that set none, if the document has
/// a default table style. Without one Word gives them none.
const DEFAULT_PADDING: i32 = 108;

/// How often the heights of rows are found again because lines of merged cells
/// join more of them than a page has room for.
const MAX_PASSES: usize = 32;

/// Longest line of turned text that gives its row a height.
const MAX_TURNED_LINE: i32 = 5760;

/// A horizontal border segment.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rule {
    from: i32,
    to: i32,
    border: Border,
}

impl Rule {
    fn items(&self) -> Vec<Item> {
        // Reach the outer edge of vertical borders, which are centred.
        let half = self.border.width.0 / 2;
        let width = self.to - self.from + 2 * half;
        let height = self.border.width.0;
        border_items(self.from - half, 0, width, height, self.border)
    }
}

fn thickness(rules: &[Rule]) -> i32 {
    rules.iter().map(|r| r.border.width.0).max().unwrap_or(0)
}

#[derive(Clone, Debug)]
struct RowCell {
    from: i32,
    to: i32,
    background: Option<Rgb>,
    round: Option<RoundBox>,
    /// Whether the box starts and ends in this row, unless a page divides it.
    is_whole: [bool; 2],
    start: Option<Border>,
    end: Option<Border>,
    /// Top border of the row and cell margin.
    top: i32,
    /// Bottom cell margin.
    bottom: i32,
    /// Content, positioned from the top of the row.
    lines: Vec<Placed>,
    /// How many of the lines are the repeated header of a table.
    repeated: usize,
    /// Space below the last line.
    below: i32,
    /// How the content stands in the room that the row leaves it, and how far
    /// that has moved it down. Merged cells have no such place in one row.
    align: CellAlign,
    offset: i32,
    /// Diagonal lines.
    diagonals: Vec<Item>,
}

impl RowCell {
    fn face(&self, round: RoundBox) -> BoxFace {
        BoxFace {
            edges: [self.from, self.to],
            background: self.background,
            round,
            is_whole: self.is_whole,
        }
    }
}

/// A box with round corners, or a part of one.
pub(crate) struct BoxFace {
    /// Left and right edge.
    pub edges: [i32; 2],
    pub background: Option<Rgb>,
    pub round: RoundBox,
    /// Whether it starts and ends here, unless a page divides it.
    pub is_whole: [bool; 2],
}

impl BoxFace {
    /// The shadow of its box in a row of this height. It consists of boxes one above
    /// the other, so that it stays sharp at every size.
    pub fn shadow(&self, height: i32) -> Option<Item> {
        /// Most boxes, and their distance in twips.
        const STEPS: i32 = 24;
        const STEP: i32 = 10;
        let shadow = self.round.shadow?;
        let blur = shadow.blur.0.max(0) as f32;
        let steps = (blur as i32 / STEP).clamp(1, STEPS);
        let most = f32::from(shadow.opacity.min(100)) / 100.0;
        let mut shown: f32 = 0.0;
        let mut boxes = Vec::new();
        for step in 0..steps {
            // From the outside, where it starts, to where it is as dark as it gets.
            let part = (step as f32 + 0.5) / steps as f32;
            let grow = (blur * (0.5 - part)) as i32;
            let part = (step + 1) as f32 / steps as f32;
            let wanted = most * part * part * (3.0 - 2.0 * part);
            // What shows through the boxes before it counts, too.
            let opacity = 1.0 - (1.0 - wanted) / (1.0 - shown).max(1e-3);
            shown = wanted;
            let own = Self {
                edges: [self.edges[0] - grow, self.edges[1] + grow],
                background: Some(shadow.color),
                round: RoundBox {
                    radius: Twips((self.round.radius.0 + grow).max(0)),
                    line: None,
                    shadow: None,
                },
                is_whole: self.is_whole,
            };
            let [above, below] = self.is_whole.map(|is| if is { grow } else { 0 });
            let mut item = own.draw((height + above + below).max(0));
            if let Item::Path(_, outline) = &mut item
                && let Some(fill) = &mut outline.fill
            {
                fill.opacity = opacity.clamp(0.0, 1.0);
            }
            item.translate(0.0, -above as f32);
            boxes.push(item);
        }
        let [x, y] = shadow.offset.map(|offset| offset.0 as f32);
        Some(Item::Group(Group {
            transform: [1.0, 0.0, 0.0, 1.0, x, y],
            clip: None,
            opacity: 1.0,
            items: boxes,
        }))
    }

    /// Its background and line in a row of this height.
    pub fn draw(&self, height: i32) -> Item {
        let round = self.round;
        let width = round.line.map_or(0, |(width, _)| width.0) as f32;
        let half = width / 2.0;
        let [left, right] = [self.edges[0] as f32 + half, self.edges[1] as f32 - half];
        // The line does not close where the box goes on.
        let [top, bottom] = [0.0, height as f32];
        let edge = |is_whole: bool| if is_whole { half } else { 0.0 };
        let (top, bottom) = (
            top + edge(self.is_whole[0]),
            bottom - edge(self.is_whole[1]),
        );
        let most = (right - left).min(bottom - top) / 2.0;
        let radius = (round.radius.0 as f32 - half).min(most).max(0.0);
        let [upper, lower] = self.is_whole.map(|is| if is { radius } else { 0.0 });

        use PathCommand::{Close, Curve, Line, Move};
        // Distance of the control points of a quarter of a circle from its ends.
        let bow = |radius: f32| radius * (1.0 - 0.552_285);
        let (up, low) = (bow(upper), bow(lower));
        // From the lower left over the top to the lower right, and back.
        let over = [
            Move([left, bottom - lower]),
            Line([left, top + upper]),
            Curve([left, top + up], [left + up, top], [left + upper, top]),
            Line([right - upper, top]),
            Curve([right - up, top], [right, top + up], [right, top + upper]),
            Line([right, bottom - lower]),
        ];
        let back = [
            Curve(
                [right, bottom - low],
                [right - low, bottom],
                [right - lower, bottom],
            ),
            Line([left + lower, bottom]),
            Curve(
                [left + low, bottom],
                [left, bottom - low],
                [left, bottom - lower],
            ),
            Close,
        ];
        let whole = [&over[..], &back[..]].concat();
        let stroke = round
            .line
            .map(|(width, color)| Stroke::solid(color, width.0 as f32));
        let fill = self.background.map(Into::into);
        let path = |path: &[PathCommand], fill, stroke| {
            Item::Path(
                UNIT,
                Box::new(Outline {
                    path: path.into(),
                    fill,
                    stroke,
                }),
            )
        };
        if self.is_whole == [true; 2] || stroke.is_none() {
            return path(&whole, fill, stroke);
        }
        let mut line = Vec::new();
        if self.is_whole[0] {
            line.extend(over);
        } else {
            line.extend([
                Move([left, top]),
                Line([left, bottom - lower]),
                Move([right, top]),
                Line([right, bottom - lower]),
            ]);
        }
        if self.is_whole[1] {
            line.extend(&back[..3]);
        }
        Item::Group(Group {
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            clip: None,
            opacity: 1.0,
            items: vec![path(&whole, fill, None), path(&line, None, stroke)],
        })
    }
}

/// How far a page may go to divide a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Division {
    /// Only where rows and paragraphs allow it.
    Usual,
    /// Between any lines, for a row higher than a page.
    Anywhere,
    /// Also below a line that is itself higher than the page, which cuts it off
    /// but not what follows it.
    Forced,
}

/// Where a page divides the content of a cell.
pub(crate) struct Cut {
    /// Number of lines, and of rows of floating tables, that stay whole above.
    lines: usize,
    rows: usize,
    /// Where it divides the one after them, if that is a table row.
    through_line: Option<Vec<Cut>>,
    through_row: Option<Vec<Cut>>,
}

/// A cell with turned text, which waits for the height of its row.
struct Turned {
    row: usize,
    cell: usize,
    /// Left edge and width of its content.
    from: i32,
    width: i32,
    direction: TextDirection,
    column: Column,
}

/// A laid-out table row, which can be divided between pages.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    cells: Vec<RowCell>,
    rules: Vec<Rule>,
    /// Height the document asks for.
    minimum: i32,
    /// Whether a line of a merged cell comes from the row above, so that no page
    /// ends there.
    pub joined: bool,
    pub cant_split: bool,
    /// Whether its cells are boxes, as in documents that code describes.
    are_boxes: bool,
    /// Whether a thin line shows where they are.
    shows_boxes: bool,
    /// Whether its text avoids widows and orphans where a page divides it, as
    /// since Word 2013 and in floating tables.
    avoids_widows: bool,
    /// How far the row moves to the right, beside a floating object.
    shift: i32,
}

impl Row {
    /// Finds where to divide the row so that the first part is at most
    /// `available` high. Every cell with content must keep at least one line in
    /// the first part. As measured in Word, a row keeps its least height in one
    /// piece, and avoids widows, only in the usual `division`.
    pub fn cuts(&self, available: i32, division: Division) -> Option<Vec<Cut>> {
        use Division::{Anywhere, Forced, Usual};
        if division == Usual && self.minimum > available {
            return None;
        }
        // One box that is hard to divide is no reason to divide the others anywhere.
        let divisions: &[Division] = match division {
            Anywhere if self.are_boxes => &[Usual, Anywhere],
            Forced if self.are_boxes => &[Usual, Anywhere, Forced],
            Anywhere => &[Anywhere],
            Forced => &[Forced],
            Usual => &[Usual],
        };
        let cuts = self.cells.iter().map(|cell| {
            let mut divisions = divisions.iter();
            divisions.find_map(|division| self.cut(cell, available, *division))
        });
        let cuts: Vec<_> = cuts.collect::<Option<_>>()?;
        let count = |cut: &Cut| cut.lines + cut.rows;
        let mut both = self.cells.iter().zip(&cuts);
        let remains = both.any(|(cell, cut)| count(cut) < cell.lines.len());
        remains.then_some(cuts)
    }

    /// The same for one of its cells.
    fn cut(&self, cell: &RowCell, available: i32, division: Division) -> Option<Cut> {
        let anywhere = division != Division::Usual;
        // Each part aligns its content on its own.
        let bottom = available - cell.bottom + cell.offset;
        let fits = |line: &&Placed| line.y + line.height <= bottom;
        // Floating tables come after the text and are divided on their own.
        let (text, rows) = cell.lines.split_at(first_beside(&cell.lines));
        let ends = |i: usize| match text.get(i + 1) {
            Some(next) if next.continues_table() => text[i].end(),
            _ => 0,
        };
        let mut lines_above = text.iter().take_while(fits).count();
        while let Some(last) = lines_above.checked_sub(1)
            && ends(last) > 0
            && text[last].y + text[last].height + ends(last) > bottom
        {
            lines_above -= 1;
        }
        let rows_above = rows.iter().take_while(fits).count();
        // The last line stays with the space below it.
        if lines_above == text.len()
            && !anywhere
            && rows.is_empty()
            && let Some(last) = text.last()
            && last.y + last.height + cell.below > bottom
        {
            lines_above -= 1;
        }
        while self.avoids_widows
            && !anywhere
            && lines_above > 0
            && let Some(next) = text.get(lines_above)
            && (next.starts.is_none() && !next.can_break || next.is_joined())
        {
            lines_above -= 1;
        }
        // Nothing is gained by a header alone.
        let first = cell.repeated;
        let through = |lines: &[Placed], at: usize, first: usize| {
            let line = lines.get(at).filter(|_| at >= first)?;
            line.cuts(bottom, division, at == first)
        };
        let through_line = through(text, lines_above, first);
        let through_row = through(rows, rows_above, 0);
        let parts = through_line.is_some() || through_row.is_some();
        if lines_above <= first && through_line.is_none() {
            lines_above = 0;
        }
        let mut cut = Cut {
            lines: lines_above,
            rows: rows_above,
            through_line,
            through_row,
        };
        if lines_above < text.len() || rows_above < rows.len() {
            // The middle of a merged cell can be below the cut.
            let is_lower = |line: &Placed| line.y > cell.top + line.starts.unwrap_or(0);
            let waits = anywhere && cell.lines.first().is_some_and(is_lower);
            if lines_above == 0 && rows_above == 0 && !parts && !waits {
                if division != Division::Forced {
                    return None;
                }
                cut.lines = (first + 1).min(text.len());
                // The line that ends a table stays with its last row.
                let is_row = text.get(first).is_some_and(|line| line.row.is_some());
                let next = text.get(first + 1).filter(|_| is_row);
                let ends = next.is_some_and(|next| next.row.is_none() && next.starts.is_none());
                cut.lines += usize::from(ends);
            }
        }
        Some(cut)
    }

    /// Height of the smallest part that can be at the top of a page with this
    /// much room, as `cuts` finds it with [`Division::Anywhere`].
    pub fn least(&self, room: i32) -> i32 {
        let cells = self.cells.iter().map(|cell| {
            let around = cell.top + cell.bottom;
            let Some(line) = cell.lines.get(cell.repeated) else {
                return around;
            };
            let least = line.least(room - around);
            line.y - cell.offset + least + cell.bottom
        });
        cells.max().unwrap_or(0)
    }

    /// Height of the highest part that no page can divide, if one has this much
    /// room.
    pub fn piece(&self, room: i32) -> i32 {
        let cells = self.cells.iter().flat_map(|cell| {
            let around = cell.top + cell.bottom;
            let lines = cell.lines.iter();
            lines.map(move |line| line.piece(room - around) + around)
        });
        cells.max().unwrap_or(0)
    }

    /// Removes the bookmarks and headings in it, which a copy does not have.
    pub fn take_marks(&mut self) -> Vec<Mark> {
        let lines = self.cells.iter_mut().flat_map(|cell| &mut cell.lines);
        lines.flat_map(Placed::take_marks).collect()
    }

    /// Makes its content decoration, for a copy.
    pub fn untag(&mut self) {
        let lines = self.cells.iter_mut().flat_map(|cell| &mut cell.lines);
        lines.for_each(Placed::untag);
    }

    /// Divides the row, and gives both parts with their heights. It moves the
    /// lines, as a row can go on over many pages. The second part goes to a page
    /// with this much `room`, and the first one has `available`.
    pub fn divide(self, cuts: Vec<Cut>, [available, room]: [i32; 2]) -> ((Self, i32), (Self, i32)) {
        let mut tail = self;
        let mut head = Self {
            cells: Vec::with_capacity(tail.cells.len()),
            rules: tail.rules.clone(),
            ..tail
        };
        for (cell, cut) in tail.cells.iter_mut().zip(cuts) {
            cell.lines.iter_mut().for_each(|line| line.y -= cell.offset);
            cell.offset = 0;
            let room = room - cell.top - cell.bottom;
            let mut rest = cell.lines.split_off(first_beside(&cell.lines));
            let mut above: Vec<_> = cell.lines.drain(..cut.lines).collect();
            let header = cell.lines.first().and_then(|line| line.row.as_ref());
            let header = header.map_or((Vec::new(), 0), |nested| nested.repeated());
            end_above(
                &mut above,
                &mut cell.lines,
                cut.through_line,
                room - header.1,
            );
            // One that is still there waits for its rows.
            if cut.lines > 0 || cell.repeated == 0 {
                cell.repeated = repeat(header, &mut cell.lines, room);
            }
            let mut rows: Vec<_> = rest.drain(..cut.rows).collect();
            end_above(&mut rows, &mut rest, cut.through_row, room);
            above.append(&mut rows);
            let mut upper = RowCell {
                is_whole: [cell.is_whole[0], false],
                lines: above,
                diagonals: std::mem::take(&mut cell.diagonals),
                ..*cell
            };
            cell.is_whole[0] = false;
            let firsts = cell.lines.first().into_iter().chain(rest.first());
            let shift = firsts.map(|line| line.y - cell.top - line.starts.unwrap_or(0));
            if let Some(shift) = shift.min() {
                cell.lines.append(&mut rest);
                cell.lines.iter_mut().for_each(|line| line.y -= shift);
                upper.below = 0;
            } else {
                cell.below = 0;
            }
            head.cells.push(upper);
        }
        let mut head_height = head.content_height();
        if head.cells.iter().all(|cell| cell.lines.is_empty()) && tail.minimum > available {
            // An empty part of a tall row fills the page.
            head_height = head_height.max(available);
        }
        tail.minimum = (tail.minimum - head_height).max(0);
        let tail_height = tail.content_height().max(tail.minimum);
        head.align(head_height);
        tail.align(tail_height);
        ((head, head_height), (tail, tail_height))
    }

    /// Moves the content of its cells to where it stands in a row of this
    /// height.
    fn align(&mut self, height: i32) {
        for cell in &mut self.cells {
            let end = end_of(&cell.lines).unwrap_or(cell.top) + cell.below;
            let free = (height - cell.bottom - end).max(0);
            cell.offset = match cell.align {
                CellAlign::Top => 0,
                CellAlign::Center => free / 2,
                CellAlign::Bottom => free,
            };
            cell.lines.iter_mut().for_each(|line| line.y += cell.offset);
        }
    }

    fn content_height(&self) -> i32 {
        let cells = self.cells.iter();
        let ends = cells
            .clone()
            .filter_map(|cell| Some(end_of(&cell.lines)? + cell.below + cell.bottom));
        let empty = cells.map(|cell| cell.top + cell.bottom);
        ends.max().or(empty.max()).unwrap_or(0)
    }

    /// Footnotes that the row refers to.
    pub fn notes(&self) -> impl Iterator<Item = usize> {
        let lines = self.cells.iter().flat_map(|cell| &cell.lines);
        lines.flat_map(|line| line.notes.iter().copied())
    }

    /// Backgrounds of cells, which are the first items of the drawn row.
    pub fn backgrounds(&self) -> usize {
        self.painted(0).len()
    }

    /// The backgrounds in a row of this height.
    fn painted(&self, height: i32) -> Vec<Item> {
        let shadows = self.cells.iter();
        let shadows = shadows.filter_map(|cell| cell.face(cell.round?).shadow(height));
        let mut items: Vec<_> = shadows.collect();
        let mut cells = self.cells.iter().peekable();
        while let Some(cell) = cells.next() {
            if let Some(round) = cell.round {
                items.push(cell.face(round).draw(height));
            } else if let Some(color) = cell.background {
                let mut to = cell.to;
                // Viewers show a light line between areas that only touch.
                while self.are_boxes
                    && let Some(next) = cells.next_if(|next| {
                        next.from == to && next.background == Some(color) && next.round.is_none()
                    })
                {
                    to = next.to;
                }
                items.push(rect(cell.from, 0, to - cell.from, height, color));
            }
        }
        items
    }

    pub fn render(self, height: i32) -> (Vec<Item>, Vec<Mark>, Vec<usize>) {
        let notes = self.notes().collect();
        let mut items = self.painted(height);
        let mut marks = Vec::new();
        let mut verticals = Vec::new();
        let edges = self.cells.iter().filter(|_| self.shows_boxes).map(|cell| {
            let area = Area {
                x: cell.from as f32,
                y: 0.0,
                width: (cell.to - cell.from) as f32,
                height: height as f32,
            };
            Item::Path(area, Box::new(box_edge()))
        });
        let edges: Vec<_> = edges.collect();
        for (i, cell) in self.cells.iter().enumerate() {
            let neighbour = i.checked_sub(1).and_then(|i| self.cells[i].end);
            verticals.push((cell.from, wider(cell.start, neighbour)));
        }
        if let Some(last) = self.cells.last() {
            verticals.push((last.to, last.end));
        }
        for cell in self.cells {
            items.extend(cell.diagonals);
            for line in cell.lines {
                let y = line.y as f32;
                let (own, mut own_marks) = line.draw();
                items.extend(own.into_iter().map(|mut item| {
                    item.translate(0.0, y);
                    item
                }));
                marks.append(&mut own_marks);
            }
        }
        for (x, border) in verticals {
            if let Some(b) = border {
                items.extend(border_items(x - b.width.0 / 2, 0, b.width.0, height, b));
            }
        }
        items.extend(self.rules.iter().flat_map(Rule::items));
        items.extend(edges);
        for item in &mut items {
            item.translate(self.shift as f32, 0.0);
        }
        (items, marks, notes)
    }
}

/// A thin line around an area, to see where a box is.
fn box_edge() -> Outline {
    Outline {
        path: RECTANGLE.as_slice().into(),
        fill: None,
        stroke: Some(Stroke::solid(Rgb(230, 0, 90), 5.0)),
    }
}

/// How far a table moves to the right and down to keep off floating objects
/// (`SwTabFrame::CalcFlyOffsets`). Its edges are those in the column at the
/// left and right, and on the canvas at the top and bottom.
fn avoid(
    [left, top, right, bottom]: [i32; 4],
    column: &Column,
    obstacles: &[Obstacle],
) -> [i32; 2] {
    let (mut shift, mut down) = (0, 0);
    for area in obstacles {
        let area = area.clone().shifted(-column.site.x as f32, 0.0);
        let [from, _, to, _] = area.own.map(|side| side.round() as i32);
        let is_beside = area.left >= column.width as f32 || area.right <= 0.0;
        if is_beside || area.top >= bottom as f32 || area.bottom <= top as f32 {
            continue;
        }
        let width = right - left;
        let moves_down = match area.side {
            None => true,
            Some(WrapSide::Both) => {
                let fits = area.is_table && to + width <= column.width;
                if fits && width > from {
                    shift = shift.max(area.right.ceil() as i32 - left);
                }
                !fits && from < right && to > left
            }
            Some(_) => false,
        };
        if moves_down {
            down = down.max(area.bottom.ceil() as i32 - top);
        }
    }
    [shift, down]
}

/// Where the rows of floating tables start among the lines of a cell.
fn first_beside(lines: &[Placed]) -> usize {
    let is_text = |line: &&Placed| !line.beside;
    lines.iter().take_while(is_text).count()
}

/// Ends the part of a cell above a cut, with the upper part of the row that the
/// cut goes through or else with the closing lines of its table.
/// The rest goes to a page with this much `room`.
fn end_above(above: &mut Vec<Placed>, below: &mut [Placed], through: Option<Vec<Cut>>, room: i32) {
    let Some(first) = below.first_mut() else {
        return;
    };
    if let Some(cuts) = through {
        above.extend(first.divide(cuts, room));
    } else if first.continues_table()
        && let Some(last) = above.last_mut()
    {
        last.close();
    }
}

/// Puts the header of a table above its rows on a new page, unless it takes half
/// of the room or the first row would not fit any more. Returns the number of
/// its lines.
fn repeat((header, height): (Vec<Placed>, i32), lines: &mut Vec<Placed>, room: i32) -> usize {
    let Some(first) = lines.first() else {
        return 0;
    };
    if height >= room / 2 || height + first.least(room) > room {
        return 0;
    }
    let top = first.y - height;
    let count = header.len();
    let header = header.into_iter().map(|line| Placed {
        y: top + line.y,
        ..line
    });
    lines.splice(0..0, header);
    count
}

fn end_of(lines: &[Placed]) -> Option<i32> {
    lines.iter().map(|line| line.y + line.height).max()
}

/// Regions of a table style with its ancestors, and how the table uses them.
struct Regions {
    formats: BTreeMap<TableRegion, TableFormat>,
    first_row: bool,
    last_row: bool,
    first_column: bool,
    last_column: bool,
    /// Rows and columns per band; zero without bands.
    bands: [usize; 2],
}

impl Regions {
    fn new(formats: BTreeMap<TableRegion, TableFormat>, props: &TableProps) -> Self {
        let look = props.look.unwrap_or_default();
        let has = |region| formats.contains_key(&region);
        let band = |enabled: bool, size: Option<usize>| match enabled {
            true => size.unwrap_or(1),
            false => 0,
        };
        Self {
            // A region that the style leaves out does not shift the bands.
            first_row: look.first_row && has(TableRegion::FirstRow),
            last_row: look.last_row && has(TableRegion::LastRow),
            first_column: look.first_column && has(TableRegion::FirstColumn),
            last_column: look.last_column && has(TableRegion::LastColumn),
            bands: [
                band(look.row_bands, props.row_band),
                band(look.column_bands, props.column_band),
            ],
            formats,
        }
    }

    /// Combines the regions that contain a cell, as in LibreOffice's
    /// `DomainMapperTableHandler::endTableGetCellProperties`.
    /// The formatting of its text is added to `text`.
    fn format(
        &self,
        table: &Table,
        r: usize,
        c: usize,
        mut text: Option<(&mut ParagraphProps, &mut RunProps)>,
    ) -> CellProps {
        let mut out = CellProps::default();
        let row = &table.rows[r];
        let last = [table.rows.len() - 1, row.cells.len() - 1];
        let at = [r, c];
        let is_first_row = row.header && self.formats.contains_key(&TableRegion::FirstRow)
            || r == 0 && self.first_row;
        let is_last_row = !is_first_row && r > 0 && r == last[0] && self.last_row;
        let is_first_column = c == 0 && self.first_column;
        let is_last_column = c > 0 && c == last[1] && self.last_column;
        let skipped = [usize::from(self.first_row), usize::from(self.first_column)];
        // Number and extent of the band along one axis.
        let band = |axis: usize| {
            let size = self.bands[axis];
            let index = at[axis].checked_sub(skipped[axis])?.checked_div(size)?;
            let from = skipped[axis] + index * size;
            Some((index % 2 == 0, (from, from + size - 1)))
        };
        let row_band = band(0).filter(|_| !is_first_row && !is_last_row);
        let column_band = band(1).filter(|_| !is_first_column && !is_last_column);

        for (region, format) in &self.formats {
            let whole = [(0, last[0]), (0, last[1])];
            let rows = |span| [span, whole[1]];
            let columns = |span| [whole[0], span];
            let corner = [(r, r), (c, c)];
            use TableRegion::*;
            let area = match region {
                Whole => Some(whole),
                OddRows => row_band.filter(|b| b.0).map(|b| rows(b.1)),
                EvenRows => row_band.filter(|b| !b.0).map(|b| rows(b.1)),
                OddColumns => column_band.filter(|b| b.0).map(|b| columns(b.1)),
                EvenColumns => column_band.filter(|b| !b.0).map(|b| columns(b.1)),
                FirstRow => is_first_row.then(|| rows((r, r))),
                LastRow => is_last_row.then(|| rows((r, r))),
                FirstColumn => is_first_column.then(|| columns((c, c))),
                LastColumn => is_last_column.then(|| columns((c, c))),
                TopStart => (is_first_row && is_first_column).then_some(corner),
                TopEnd => (is_first_row && is_last_column).then_some(corner),
                BottomStart => (is_last_row && is_first_column).then_some(corner),
                BottomEnd => (is_last_row && is_last_column).then_some(corner),
            };
            let Some([(top, bottom), (start, end)]) = area else {
                continue;
            };
            if let Some((paragraph, run)) = &mut text {
                paragraph.overlay(&format.paragraph);
                run.overlay(&format.run);
            }
            let own = &format.cell.borders;
            let pick = |at_edge, edge, inside| if at_edge { edge } else { inside };
            let mut cell = format.cell.clone();
            cell.borders = Borders {
                top: pick(r == top, own.top, own.inside_h),
                bottom: pick(r >= bottom.min(last[0]), own.bottom, own.inside_h),
                start: pick(c == start, own.start, own.inside_v),
                end: pick(c >= end.min(last[1]), own.end, own.inside_v),
                inside_h: None,
                inside_v: None,
            };
            out.overlay(&cell);
        }
        out.overlay(&row.cells[c].props);
        out
    }
}

/// Adjacent cells share one border: the wider of the two.
fn wider(a: Option<Border>, b: Option<Border>) -> Option<Border> {
    [visible(a), visible(b)]
        .into_iter()
        .flatten()
        .max_by_key(|border| border.width)
}

/// Borders of one cell after applying the table's.
#[derive(Clone, Copy, Default)]
struct Edges {
    top: Option<Border>,
    start: Option<Border>,
    bottom: Option<Border>,
    end: Option<Border>,
}

/// Left and right edge of every cell, by row.
type Geometry = Vec<Vec<(i32, i32)>>;

/// A table whose rows are laid out in parts, so that those of a long one are never in memory
/// together.
pub(crate) struct OpenTable<'t> {
    table: &'t Table,
    props: TableProps,
    regions: Regions,
    edges: Vec<Vec<Edges>>,
    geometry: Geometry,
    /// Column of a cell, as far as it is the same for all.
    inner: Column,
    /// Whether pages divide it, and not only what it is in.
    is_on_page: bool,
    /// Width of the widest line that can end the table.
    ends: i32,
    /// The next row, and the one after the last that is not repeated.
    next: usize,
    end: usize,
    header_rows: usize,
    header: Option<Rc<Vec<Strip>>>,
    /// Lines below a row if the table ends there, for those of the row before.
    closing: Option<(Vec<Rule>, Closing)>,
    /// What is below the last row instead, and below the last one of the other pages.
    footer: Option<[Closing; 2]>,
    /// Whether all rows were laid out before to find out whether the last ones are repeated.
    /// The problems of the table are known then.
    is_measured: bool,
    /// Numbers of lists after the footer, if that was laid out before the rows above it.
    after: Option<Counters>,
    keep_with_next: bool,
    /// How far it is moved to the right.
    right: i32,
}

/// Rows with their heights.
type Rows = Vec<(Row, i32)>;

impl OpenTable<'_> {
    /// Whether all rows are laid out.
    pub(crate) fn is_done(&self) -> bool {
        self.next >= self.end
    }

    /// Rows with the same lines below them share these.
    fn closing(&mut self, r: usize) -> Closing {
        let ends = self.geometry[r].iter().zip(&self.edges[r]);
        let rules: Vec<_> = ends
            .filter_map(|(&(from, to), edges)| {
                let border = visible(edges.bottom)?;
                let (from, to) = (from + self.right, to + self.right);
                Some(Rule { from, to, border })
            })
            .collect();
        if let Some((_, own)) = self.closing.as_ref().filter(|(known, _)| *known == rules) {
            return own.clone();
        }
        let own = Closing {
            height: thickness(&rules),
            items: rules
                .iter()
                .flat_map(Rule::items)
                .collect::<Vec<_>>()
                .into(),
        };
        self.closing = Some((rules, own.clone()));
        own
    }

    /// Finds out how many rows every page repeats at its top.
    fn find_header(&mut self, first: &Rows, column: &Column) {
        let all = &self.table.rows;
        let count = all.iter().take_while(|row| row.header).count();
        let height: i32 = first.iter().take(count).map(|(_, height)| height).sum();
        let page = column.site.page.as_ref();
        let too_high = page.is_some_and(|(page, _)| {
            height > page.height.0 - page.top.0.abs() - page.bottom.0.abs()
        });
        self.header_rows = match count == all.len() || count > MAX_HEADER_ROWS || too_high {
            // Word repeats nothing when every row is a header, or when they
            // take up more than a page.
            true => 0,
            false => count,
        };
    }

    /// Whether the last rows are on every page: if they are neither too high nor leave less
    /// room than the highest `piece` that cannot be divided needs.
    fn repeats_footer(&mut self, height: i32, piece: impl Fn(i32) -> i32) -> bool {
        let body = body_end(self.table);
        let count = self.table.rows.len();
        let last = self.closing(count - 1).height;
        let room = self.inner.room;
        body > self.header_rows
            && body < count
            && repeats(height, room)
            && room.is_none_or(|room| piece(room) <= room - height - last)
    }

    /// Puts rows below the last one of each page.
    fn set_footer(&mut self, rows: Rows) {
        let (mut y, mut items) = (0, Vec::new());
        for (mut row, height) in rows {
            row.shift = self.right;
            for mut item in row.render(height).0 {
                item.translate(0.0, y as f32);
                items.push(item);
            }
            y += height;
        }
        let last = self.closing(self.table.rows.len() - 1);
        let height = y + last.height;
        items.extend(last.take_items().into_iter().map(|mut item| {
            item.translate(0.0, y as f32);
            item
        }));
        let items = items.into();
        let own = Closing { height, items };
        self.footer = Some([own.clone(), own.unread()]);
        self.end = body_end(self.table);
    }
}

/// Whether the rows of a table can be laid out in parts: if it is long and no cell goes over
/// several of them.
pub(crate) fn has_parts(table: &Table) -> bool {
    let count = table.rows.len();
    let has_footer = body_end(table) < count;
    let most = if has_footer { LONG_WITH_FOOTER } else { PART };
    let mut cells = table.rows.iter().flat_map(|row| &row.cells);
    count > most && cells.all(|cell| cell.vertical_merge == VerticalMerge::None)
}

impl Flow<'_, '_> {
    pub(crate) fn table(
        &mut self,
        table: &Table,
        column: &mut Column,
        out: &mut Vec<Strip>,
    ) -> Result<()> {
        if let Some(mut open) = self.open_table(table, column) {
            self.table_rows(&mut open, table.rows.len(), column, out)?;
        }
        Ok(())
    }

    /// Starts a table, unless it has no rows.
    pub(crate) fn open_table<'t>(
        &mut self,
        table: &'t Table,
        column: &mut Column,
    ) -> Option<OpenTable<'t>> {
        let styles = &self.doc.styles;
        let mut props = TableProps::default();
        let mut inner = Column::new(column.width, column.fields);
        inner.in_table = true;
        inner.grid = column.grid;
        inner.cells = column.cells;
        inner.upright = column.upright;
        inner.room = column.room;
        let known = |id: &&str| styles.by_id.contains_key(*id);
        let id = table.props.style.as_deref().filter(known);
        inner.has_table_style = id.is_some();
        let mut regions: BTreeMap<TableRegion, TableFormat> = BTreeMap::new();
        for style in styles.chain(id, StyleKind::Table) {
            for (region, format) in &style.regions {
                regions.entry(*region).or_default().overlay(format);
            }
            props.overlay(&style.table);
            inner.paragraph.overlay(&style.paragraph);
            inner.run.overlay(&style.run);
        }
        props.overlay(&table.props);
        if table.rows.is_empty() {
            return None;
        }
        let normal = styles.is_normal_table(id);
        let usual = if normal || styles.default_table_style.is_some() {
            DEFAULT_PADDING
        } else {
            0
        };
        for side in [&mut props.cell_margins.start, &mut props.cell_margins.end] {
            side.get_or_insert(Twips(usual));
        }

        let regions = Regions::new(regions, &props);
        let edges = table_edges(table, &props, &regions);
        let first_edges = edges[0].first().copied().unwrap_or_default();
        let half_border = first_edges.start.map_or(0, |b| b.width.0 / 2);
        let geometry = self.geometry(table, &props, column, half_border, normal);
        // Word 2010 and earlier align the text of a floating table with its
        // position, not the border (`endTableGetTableStyle`).
        if column.floating && self.doc.settings.compatibility_mode < 15 {
            column.outdent = props.cell_margins.start.map_or(DEFAULT_PADDING, |m| m.0);
        }
        let rights = geometry.iter().flatten().map(|cell| cell.1);
        column.extent = rights.fold(column.extent, i32::max);
        let ends = edges.iter().flatten().filter_map(|own| visible(own.bottom));
        let ends = ends.map(|border| border.width.0).max().unwrap_or(0);
        Some(OpenTable {
            table,
            props,
            regions,
            edges,
            geometry,
            inner,
            is_on_page: column.allows_breaks,
            ends,
            next: 0,
            end: table.rows.len(),
            header_rows: 0,
            header: None,
            closing: None,
            footer: None,
            is_measured: false,
            after: None,
            keep_with_next: false,
            right: 0,
        })
    }

    /// Lays out the footer of a table that is laid out in parts, which counts as if it came
    /// after the rows above it.
    fn footer_first(&mut self, open: &mut OpenTable, column: &Column) -> Result<()> {
        let body = body_end(open.table);
        let count = open.table.rows.len();
        if body == count {
            return Ok(());
        }
        open.is_measured = true;
        let counters = self.counters.clone();
        let pixels = self.halo_pixels;
        // The highest piece above it that cannot be divided.
        let mut piece = 0;
        for start in (0..body).step_by(PART) {
            let rows = self.rows(open, start..body.min(start + PART))?;
            if start == 0 {
                open.find_header(&rows, column);
            }
            let room = open.inner.room.unwrap_or(i32::MAX);
            let pieces = rows.iter().map(|(row, _)| row.piece(room));
            piece = pieces.fold(piece, i32::max);
        }
        let rows = self.rows(open, body..count)?;
        let height = rows.iter().map(|(_, height)| height).sum();
        let after = std::mem::replace(&mut self.counters, counters);
        self.halo_pixels = pixels;
        if open.repeats_footer(height, |_| piece) {
            open.set_footer(rows);
            open.after = Some(after);
        }
        Ok(())
    }

    /// Lays out the next part of a table, or all of it if `most` is as many as its rows.
    pub(crate) fn table_rows(
        &mut self,
        open: &mut OpenTable,
        most: usize,
        column: &mut Column,
        out: &mut Vec<Strip>,
    ) -> Result<()> {
        let table = open.table;
        let count = table.rows.len();
        let start = open.next;
        let is_first = start == 0;
        let is_whole = most >= count;
        if is_first && !is_whole {
            self.footer_first(open, column)?;
        }
        let end = open.end.min(start.saturating_add(most));
        let known = open.is_measured.then(|| self.diagnostics.clone());
        let mut rows = self.rows(open, start..end)?;
        if let Some(known) = known {
            self.diagnostics = known;
        }
        open.next = end;

        let (mut page_break, mut before, mut down) = (None, 0, 0);
        let mut floats = Vec::new();
        if is_first {
            open.find_header(&rows, column);
            let previous = column.previous.take().unwrap_or_default();
            let first = first_paragraph_props(self, &table.rows[0], &open.inner);
            let forced = first.is_some_and(|p| p.page_break_before == Some(true));
            page_break = previous
                .page_break
                .or(forced.then_some(BreakKind::Page))
                .or(column.pending_break.take());
            before = previous.space_below();
            let site = &column.site;
            let top = match site.top {
                Some(_) => site.y,
                None => site.y + site.closing + before,
            };
            floats = place_frames(column, top);
            if column.allows_breaks {
                let own = floats.iter().filter_map(|f| f.obstacle(column.site.x, top));
                let obstacles: Vec<_> = column.site.obstacles.iter().cloned().chain(own).collect();
                let edges = open.geometry.iter().flatten();
                let area = [
                    edges.clone().map(|cell| cell.0).min().unwrap_or(0),
                    top,
                    edges.map(|cell| cell.1).max().unwrap_or(0),
                    top + rows.iter().map(|(_, height)| height).sum::<i32>(),
                ];
                [open.right, down] = avoid(area, column, &obstacles);
                // Below an object that reaches past the end of the paper, the first
                // row would be lost.
                let row = rows.first().map_or(0, |(_, height)| *height);
                let site = &column.site;
                let end = site.paper_end().filter(|_| site.top.is_some());
                if end.is_some_and(|end| top + down + row > end) {
                    down = 0;
                }
                for float in &mut floats {
                    float.stay(down);
                }
                // Nothing is in its way on the next page.
                column.displaced |= open.right != 0 || down != 0;
            }
            open.keep_with_next = !previous.allows_break();
        }
        if is_whole {
            let body = body_end(table);
            let height = rows[body..].iter().map(|(_, height)| height).sum();
            let piece = |room| {
                let pieces = rows[..body].iter().map(|(row, _)| row.piece(room));
                pieces.max().unwrap_or(0)
            };
            // It gives way to what would not fit on any page above it.
            if open.repeats_footer(height, piece) {
                open.set_footer(rows.split_off(body));
            }
        }
        let header_rows = open.header_rows;
        let mut header = Vec::new();
        for (r, (mut row, height)) in (start..).zip(rows) {
            row.shift = open.right;
            let joined = row.joined;
            row.avoids_widows = column.floating || self.doc.settings.compatibility_mode >= 15;
            let mut strip = Strip {
                before: if r == 0 { before } else { 0 },
                top_before: 0,
                cell_before: 0,
                pushed: if r == 0 { down } else { 0 },
                height,
                room: 0,
                skipped: 0,
                leading: 0,
                content: Content::Row(Box::new(row)),
                marks: Vec::new(),
                notes: Vec::new(),
                baseline: None,
                based: None,
                floats: Vec::new(),
                can_break: !open.keep_with_next && !joined && (r == 0 || r > header_rows),
                force_break: match r {
                    0 => page_break,
                    _ => None,
                },
                continues: r > 0,
                fills: false,
                closing: match &open.footer {
                    Some(footer) => footer[usize::from(r + 1 < open.end)].clone(),
                    None => open.closing(r),
                },
                header: open.header.clone(),
                hyphen: None,
            };
            if r < header_rows {
                header.push(strip.repeated());
            }
            strip.floats = std::mem::take(&mut floats);
            strip.take_references();
            if r + 1 == header_rows {
                open.header = Some(Rc::new(std::mem::take(&mut header)));
            }
            out.push(strip);
            open.keep_with_next = first_paragraph_props(self, &table.rows[r], &open.inner)
                .is_some_and(|p| p.keep_next == Some(true));
        }
        if open.is_done() {
            if let Some(counters) = open.after.take() {
                self.counters = counters;
            }
            column.previous = Some(Previous::table());
        }
        Ok(())
    }

    fn geometry(
        &self,
        table: &Table,
        props: &TableProps,
        column: &Column,
        half_border: i32,
        normal: bool,
    ) -> Geometry {
        let grid: Vec<i64> = table.grid.iter().map(|w| i64::from(w.0)).collect();
        let sum = |widths: &[i64]| widths.iter().sum::<i64>();
        // Widths of the space before the first cell and of each cell.
        let rows: Vec<Vec<i64>> = table
            .rows
            .iter()
            .map(|row| {
                let spans = row.cells.iter().map(|cell| cell.grid_span);
                let columns = row.grid_before + spans.clone().sum::<usize>();
                if columns <= grid.len() && sum(&grid) > 0 {
                    let mut at = 0;
                    let mut take = |span: usize| {
                        at += span;
                        sum(&grid[at - span..at])
                    };
                    return std::iter::once(row.grid_before)
                        .chain(spans)
                        .map(&mut take)
                        .collect();
                }
                let own = row.cells.iter().map(|cell| match cell.width {
                    Some(Width::Fixed(width)) if width.0 > 0 => i64::from(width.0),
                    _ => 0,
                });
                let mut widths: Vec<i64> = std::iter::once(0).chain(own).collect();
                if widths[1..].contains(&0) {
                    let count = row.cells.len().max(1) as i64;
                    let total = sum(&grid).max(1);
                    let total = if total == 1 {
                        i64::from(column.width)
                    } else {
                        total
                    };
                    widths[1..].fill(total / count);
                }
                widths
            })
            .collect();

        let natural = sum(&grid);
        let widest = rows.iter().map(|row| sum(row)).max().unwrap_or(0);
        let natural = if natural > 0 { natural } else { widest }.max(1);
        let old = self.doc.settings.compatibility_mode < 15;
        // Outer margins of the first row.
        let cells = &table.rows[0].cells;
        let outer = [
            cells
                .first()
                .and_then(|cell| cell.props.margins.start)
                .or(props.cell_margins.start),
            cells
                .last()
                .and_then(|cell| cell.props.margins.end)
                .or(props.cell_margins.end),
        ]
        .map(|margin| i64::from(margin.unwrap_or_default().0));
        let width = match props.width {
            Some(Width::Percent50(p)) if p > 0 => {
                // Up to Word 2010 the text, not the border, takes the share.
                let more = if old && !column.in_table {
                    outer[0] + outer[1]
                } else {
                    0
                };
                (i64::from(column.width) + more) * i64::from(p) / 5000
            }
            Some(Width::Fixed(width)) => natural.max(i64::from(width.0)),
            _ => natural,
        };
        let free = i64::from(column.width) - width;
        let indent = i64::from(props.indent.unwrap_or_default().0);
        let half = i64::from(half_border);
        let left = match props.alignment {
            _ if column.floating => 0,
            Some(Alignment::Center) => free / 2,
            Some(Alignment::End) => free,
            _ if column.in_table => indent.max(0) + half,
            // Word 2010 and earlier align the text, not the border, with the
            // margin, unless the table has no indent and is not based on Normal
            // Table.
            _ if old && (normal || props.indent.is_some()) => indent - outer[0].max(half),
            _ => indent + half,
        };
        let edge = |at: i64| (left + at * width / natural).clamp(-100_000, 100_000) as i32;
        let mut geometry: Geometry = rows
            .iter()
            .map(|row| {
                let mut at = row[0];
                let cells = row[1..].iter().map(|width| {
                    let from = edge(at);
                    at += width;
                    (from, edge(at))
                });
                cells.collect()
            })
            .collect();
        if props.rtl == Some(true) {
            // Mirror the table, a floating one at its place.
            let sum = match column.floating {
                true => edge(0) + edge(widest),
                false => column.width,
            };
            for (from, to) in geometry.iter_mut().flatten() {
                (*from, *to) = (sum - *to, sum - *from);
            }
        }
        geometry
    }

    /// Lays out some of the rows. No cell goes on beyond them.
    fn rows(&mut self, open: &OpenTable, range: Range<usize>) -> Result<Rows> {
        let OpenTable {
            table,
            props,
            regions,
            inner,
            is_on_page,
            ends,
            ..
        } = open;
        // From here on, rows count from the first of these.
        let first = range.start;
        let sources = &table.rows[range.clone()];
        let geometry = &open.geometry[range.clone()];
        let edges = &open.edges[range];
        let mut rows: Vec<Row> = Vec::with_capacity(sources.len());
        // Content of every cell with its height, before it is positioned.
        let mut contents = Vec::with_capacity(sources.len());
        let mut turned = Vec::new();
        let rtl = props.rtl == Some(true);
        let are_boxes = self.doc.settings.cells_are_boxes;
        // From start and end to left and right.
        let sides = |start: i32, end: i32| if rtl { (end, start) } else { (start, end) };
        for (r, source) in sources.iter().enumerate() {
            let rules = top_rules(table, &open.geometry, &open.edges, first + r);
            // Those above the row, and those that end the table where a page ends.
            let lines = thickness(&rules) + ends;
            let (mut top, mut bottom) = (0, 0);
            let mut cells = Vec::with_capacity(source.cells.len());
            let mut content = Vec::with_capacity(source.cells.len());
            for (c, cell) in source.cells.iter().enumerate() {
                let (from, to) = geometry[r][c];
                let (mut paragraph, mut run) = (inner.paragraph.clone(), inner.run.clone());
                let text = Some((&mut paragraph, &mut run));
                let format = regions.format(table, first + r, c, text);
                let background = match source.change.or(cell.change) {
                    Some(change) => Some(changes::background(change)),
                    None => format.background.flatten(),
                };
                let mut margins = props.cell_margins.clone();
                margins.overlay(&source.overrides.cell_margins);
                margins.overlay(&format.margins);
                let size = |m: Option<Twips>, default| m.map_or(default, |m| m.0);
                let own = [margins.top, margins.bottom].map(|m| size(m, 0));
                top = top.max(own[0]);
                bottom = bottom.max(own[1]);
                cells.push(RowCell {
                    from,
                    to,
                    background,
                    round: format.round,
                    is_whole: [true; 2],
                    start: visible(edges[r][c].start),
                    end: visible(edges[r][c].end),
                    top: own[0],
                    bottom: own[1],
                    lines: Vec::new(),
                    repeated: 0,
                    below: 0,
                    align: CellAlign::Top,
                    offset: 0,
                    diagonals: Vec::new(),
                });
                if cell.vertical_merge == VerticalMerge::Continue {
                    content.push((Vec::new(), 0));
                    continue;
                }
                // The text never overlaps the half of a border inside the cell.
                let half = |border: Option<Border>| visible(border).map_or(0, |b| b.width.0 / 2);
                let (left, right) = sides(
                    size(margins.start, DEFAULT_PADDING),
                    size(margins.end, DEFAULT_PADDING),
                );
                let borders = sides(half(edges[r][c].start), half(edges[r][c].end));
                let both = left + right;
                let left = left.max(borders.0);
                let both = (left + borders.1).max(both);
                let mut column = Column {
                    width: (to - from - both).max(20),
                    background,
                    paragraph,
                    run,
                    bar: inner.bar - from - left,
                    room: inner.room.map(|room| room - own[0] - own[1] - lines),
                    site: Site {
                        cell: Some([left, own[0], both - left]),
                        ..Default::default()
                    },
                    ..inner.clone()
                };
                let direction = format.direction.unwrap_or_default();
                if direction != TextDirection::Horizontal {
                    column.upright = direction.is_upright();
                    turned.push(Turned {
                        row: r,
                        cell: c,
                        from: from + left,
                        width: column.width,
                        direction,
                        column,
                    });
                    content.push((Vec::new(), 0));
                    continue;
                }
                let (mut lines, height) = self.stack(&cell.content(), &mut column)?;
                for line in &mut lines {
                    line.move_right((from + left) as f32);
                }
                content.push((lines, height));
            }
            let line = thickness(&rules);
            for cell in &mut cells {
                if !are_boxes {
                    (cell.top, cell.bottom) = (top, bottom);
                }
                cell.top += line;
            }
            let top = top + line;
            rows.push(Row {
                cells,
                rules,
                minimum: match source.height {
                    Some(RowHeight::AtLeast(height)) => height.0 + top + bottom,
                    Some(RowHeight::Exact(height)) => height.0,
                    None => 0,
                },
                joined: false,
                are_boxes,
                shows_boxes: self.doc.settings.shows_boxes,
                avoids_widows: false,
                shift: 0,
                cant_split: source.cant_split || matches!(source.height, Some(RowHeight::Exact(_))),
            });
            contents.push(content);
        }

        let is_exact = |r: usize| matches!(sources[r].height, Some(RowHeight::Exact(_)));
        // Row and place in it of each cell that a merged one covers.
        let covered = |r: usize, c: usize| {
            let is_start = sources[r].cells[c].vertical_merge == VerticalMerge::Start;
            let below = if is_start { sources.len() } else { r + 1 };
            (r + 1..below).map_while(move |row| {
                let at = geometry[row].iter().position(|g| g.0 == geometry[r][c].0)?;
                let merge = sources[row].cells[at].vertical_merge;
                (merge == VerticalMerge::Continue).then_some((row, at))
            })
        };
        let lowest = |r: usize, c: usize| covered(r, c).last().unwrap_or((r, c));
        let last_row = |r: usize, c: usize| lowest(r, c).0;
        let mut heights: Vec<i32> = rows.iter().map(|row| row.minimum).collect();
        for r in 0..rows.len() {
            for (c, (_, height)) in contents[r].iter().enumerate() {
                if last_row(r, c) == r && !is_exact(r) {
                    let cell = &rows[r].cells[c];
                    heights[r] = heights[r].max(cell.top + height + cell.bottom);
                }
            }
        }
        if are_boxes {
            // Those of a merged cell count wherever a page divides it.
            for r in 0..rows.len() {
                for c in 0..rows[r].cells.len() {
                    let RowCell { top, bottom, .. } = rows[r].cells[c];
                    for (row, at) in covered(r, c) {
                        let cell = &mut rows[row].cells[at];
                        (cell.top, cell.bottom) = (top, bottom);
                    }
                }
            }
        }
        // Gives the last row of merged cells the height that their content needs.
        let merge = |heights: &mut [i32]| {
            for r in 0..rows.len() {
                for (c, (_, height)) in contents[r].iter().enumerate() {
                    let (last, at) = lowest(r, c);
                    if last > r && !is_exact(last) {
                        let covered: i32 = heights[r..=last].iter().sum();
                        let margins = rows[r].cells[c].top + rows[last].cells[at].bottom;
                        heights[last] += (margins + height - covered).max(0);
                    }
                }
            }
        };
        // How far the content of a cell moves down in the rows that it covers.
        let place = |rows: &[Row],
                     heights: &[i32],
                     loose: &[bool],
                     r: usize,
                     c: usize,
                     lines: &[Placed],
                     height: i32| {
            let (last, at) = lowest(r, c);
            let total: i32 = heights[r..=last].iter().sum();
            let top = rows[r].cells[c].top;
            let free = (total - top - height - rows[last].cells[at].bottom).max(0);
            let align = match regions
                .format(table, first + r, c, None)
                .align
                .unwrap_or_default()
            {
                // As in `SwCellFrame::Format`.
                _ if first_beside(lines) < lines.len() => CellAlign::Top,
                _ if last > r && loose[r..=last].contains(&true) => CellAlign::Top,
                align => align,
            };
            let moved = match align {
                CellAlign::Top => 0,
                CellAlign::Center => free / 2,
                CellAlign::Bottom => free,
            };
            (align, moved)
        };
        let mut loose = vec![false; rows.len()];
        let mut cells = sources.iter().flat_map(|row| &row.cells);
        let has_merged = cells.any(|cell| cell.vertical_merge != VerticalMerge::None);
        if let Some(room) = inner.room.filter(|_| are_boxes && has_merged) {
            let least = heights.clone();
            let merged: Vec<Merged> = (0..rows.len())
                .flat_map(|r| (0..rows[r].cells.len()).map(move |c| (r, c)))
                .filter_map(|(r, c)| {
                    let (last, at) = lowest(r, c);
                    (last > r).then(|| Merged {
                        rows: [r, last],
                        cell: c,
                        margins: [rows[r].cells[c].top, rows[last].cells[at].bottom],
                        lines: &contents[r][c].0,
                        height: contents[r][c].1,
                    })
                })
                .collect();
            let headers = sources.iter().take_while(|row| row.header).count();
            let body = body_end(table);
            merge(&mut heights);
            // Rows that stay with the one above them.
            let mut kept = vec![false; rows.len()];
            for r in 1..rows.len() {
                kept[r] = first_paragraph_props(self, &sources[r - 1], inner)
                    .is_some_and(|props| props.keep_next == Some(true));
            }
            for _ in 0..MAX_PASSES {
                let mut joined = kept.clone();
                for own in &merged {
                    let [r, last] = own.rows;
                    let (_, moved) =
                        place(&rows, &heights, &loose, r, own.cell, own.lines, own.height);
                    let (mut row, mut above) = (r, moved + own.margins[0]);
                    for line in own.lines {
                        while row < last && line.y + above >= heights[row] {
                            above -= heights[row];
                            row += 1;
                        }
                        let mut end = line.y + above + line.height - heights[row];
                        for below in row + 1..=last {
                            joined[below] |= end > 0;
                            end -= heights[below];
                        }
                    }
                }
                let footer: i32 = heights[body..].iter().sum();
                let footer = if repeats(footer, Some(room)) {
                    footer
                } else {
                    0
                };
                let header: i32 = heights[..headers].iter().sum();
                let room = room - header - footer - ends;
                let mut from = 0;
                let mut changed = false;
                while from < rows.len() {
                    let more = joined[from + 1..].iter().take_while(|joined| **joined);
                    let end = from + 1 + more.count();
                    let is_new = end > from + 1 && loose[from..end].contains(&false);
                    if is_new && heights[from..end].iter().sum::<i32>() > room {
                        loose[from..end].fill(true);
                        changed = true;
                    }
                    from = end;
                }
                if !changed {
                    break;
                }
                heights = loosened(&least, &loose, &merged);
            }
        } else {
            merge(&mut heights);
        }

        for cell in turned {
            let Turned {
                row: r, cell: c, ..
            } = cell;
            let blocks = &sources[r].cells[c].content();
            let (last, at) = lowest(r, c);
            let top = rows[r].cells[c].top;
            let margins = top + rows[last].cells[at].bottom;
            let mut length = heights[r..=last].iter().sum::<i32>() - margins;
            let mut measured = None;
            if length <= 0 && !is_exact(last) {
                // Nothing else gives the row a height, so the text gets one line.
                let counters = self.counters.clone();
                let measures = std::mem::replace(&mut self.measures, true);
                let mut column = Column {
                    width: MAX_TURNED_LINE,
                    ..cell.column.clone()
                };
                let own = self.stack(blocks, &mut column);
                self.measures = measures;
                measured = measures.then_some(own?);
                self.counters = counters;
                heights[last] += column.extent + 1 - length;
                length = column.extent + 1;
            }
            let all = length.max(20);
            // Of rows on several pages, the text only gets what one of them shows.
            let room = inner.room.filter(|_| last > r && *is_on_page);
            let length = room.map_or(all, |room| all.min((room - margins).max(20)));
            let mut column = Column {
                width: length,
                ..cell.column
            };
            // Turned cells in turned cells would take twice as long at each level.
            let (mut lines, needed) = match measured {
                Some(own) => own,
                None => self.stack(blocks, &mut column)?,
            };
            // Lines beside the cell do not show.
            let fitting = lines.partition_point(|line| line.y + line.height <= cell.width);
            lines.truncate(fitting.max(1));
            let free = (cell.width - needed).max(0);
            let offset = match regions
                .format(table, first + r, c, None)
                .align
                .unwrap_or_default()
            {
                CellAlign::Top => 0,
                CellAlign::Center => free / 2,
                CellAlign::Bottom => free,
            };
            let notes = lines.iter().flat_map(|line| line.notes.clone()).collect();
            let marks = lines.iter().flat_map(|line| line.clone().draw().1);
            let marks = marks.collect();
            // The last row covers the others, so it gets the text. On a page, text that reads
            // downwards starts in the first row, which can be on an earlier one.
            let starts = *is_on_page && last > r && cell.direction != TextDirection::Up;
            let target = if starts { r } else { last };
            let above = heights[r..target].iter().sum::<i32>();
            let y = if starts {
                top
            } else {
                top - above + all - length
            };
            let area = [cell.from, 0, cell.width, length].map(|v| v as f32);
            let text = sideways(lines, offset, cell.direction, area);
            rows[target].cant_split = true;
            let from = geometry[r][c].0;
            let shown = if starts { heights[r] - top } else { length };
            let Some(target) = rows[target].cells.iter_mut().find(|cell| cell.from == from) else {
                continue;
            };
            target.lines.push(Placed {
                y,
                height: shown.clamp(0, length),
                starts: Some(0),
                can_break: true,
                beside: false,
                row: None,
                items: vec![text],
                marks,
                notes,
            });
        }
        for r in 0..rows.len() {
            for c in 0..sources[r].cells.len() {
                let CellProps {
                    falling, rising, ..
                } = regions.format(table, first + r, c, None);
                if sources[r].cells[c].vertical_merge == VerticalMerge::Continue {
                    continue;
                }
                let last = last_row(r, c);
                let above: i32 = heights[r..last].iter().sum();
                let (from, to) = geometry[r][c];
                let lines = [(falling, [0.0, 1.0]), (rising, [1.0, 0.0])];
                let lines = lines.into_iter().filter_map(|(border, [start, end])| {
                    let border = visible(border)?;
                    let area = Area {
                        x: from as f32,
                        y: -above as f32,
                        width: (to - from) as f32,
                        height: (above + heights[last]) as f32,
                    };
                    let path = [
                        PathCommand::Move([0.0, start]),
                        PathCommand::Line([1.0, end]),
                    ];
                    let outline = Outline {
                        path: path.as_slice().into(),
                        fill: None,
                        stroke: Some(Stroke::solid(border.color, border.width.0 as f32)),
                    };
                    Some(Item::Path(area, Box::new(outline)))
                });
                let target = rows[last].cells.iter_mut().find(|cell| cell.from == from);
                if let Some(target) = target {
                    target.diagonals.extend(lines);
                }
            }
        }

        for (r, content) in contents.into_iter().enumerate() {
            for (c, (lines, height)) in content.into_iter().enumerate() {
                let last = last_row(r, c);
                let top = rows[r].cells[c].top;
                let (align, moved) = place(&rows, &heights, &loose, r, c, &lines, height);
                let offset = moved + top;
                let end = end_of(&lines).unwrap_or(0);
                let from = geometry[r][c].0;
                let lowest = rows[last].cells.iter_mut().find(|cell| cell.from == from);
                if let Some(cell) = lowest {
                    cell.below = (height - end).max(0);
                    if last == r {
                        (cell.align, cell.offset) = (align, moved);
                        cell.lines.reserve_exact(lines.len());
                    }
                }
                for mut line in lines {
                    // Content of a merged cell goes to the row it lies in, so
                    // a page break between the rows divides it as well.
                    let mut target = r;
                    line.y += offset;
                    while target < last && line.y >= heights[target] {
                        line.y -= heights[target];
                        target += 1;
                    }
                    if line.y >= heights[target] && is_exact(target) {
                        continue;
                    }
                    let mut end = line.y + line.height - heights[target];
                    for row in target + 1..=last {
                        rows[row].joined |= are_boxes && end > 0;
                        end -= heights[row];
                    }
                    let cell = rows[target].cells.iter_mut().find(|cell| cell.from == from);
                    if let Some(cell) = cell {
                        cell.lines.push(line);
                    }
                }
            }
        }
        if rtl {
            // Cells are drawn from left to right.
            for row in &mut rows {
                row.cells.reverse();
                for cell in &mut row.cells {
                    std::mem::swap(&mut cell.start, &mut cell.end);
                }
            }
        }
        Ok(rows.into_iter().zip(heights).collect())
    }
}

/// Number of the rows above the footer of a table.
fn body_end(table: &Table) -> usize {
    let footer = table.rows.iter().rev().take_while(|row| row.footer);
    table.rows.len() - footer.count()
}

/// Whether a footer of this height is on every page. One that takes much of the
/// page is only at the end.
fn repeats(footer: i32, room: Option<i32>) -> bool {
    room.is_none_or(|room| footer < room / 3)
}

/// A cell over several rows.
struct Merged<'p> {
    /// Its first and last row.
    rows: [usize; 2],
    /// Its place in the first row.
    cell: usize,
    /// Its margins at the top and bottom.
    margins: [i32; 2],
    lines: &'p [Placed],
    height: i32,
}

/// Heights of rows, where the loose ones do not end within a line of a merged
/// cell. A page can then end between them. Lines of merged cells join the rows
/// that they lie in, which is no good if those are higher than a page.
fn loosened(least: &[i32], loose: &[bool], merged: &[Merged]) -> Vec<i32> {
    let mut heights = Vec::with_capacity(least.len());
    let mut waiting = merged.iter().peekable();
    // Cells that go on in the row, with the distance of their lines from its top.
    let mut open: Vec<(&Merged, &[Placed], i32)> = Vec::new();
    for (row, least) in least.iter().enumerate() {
        while let Some(own) = waiting.next_if(|own| own.rows[0] == row) {
            open.push((own, own.lines, own.margins[0]));
        }
        let ends = open.iter().filter(|(own, ..)| own.rows[1] == row);
        let ends = ends.map(|(own, _, above)| above + own.height + own.margins[1]);
        let mut height = ends.fold(*least, i32::max);
        open.retain(|(own, ..)| own.rows[1] > row);
        let mut is_within = loose[row];
        while std::mem::take(&mut is_within) {
            for (_, lines, above) in &mut open {
                while let [line, rest @ ..] = *lines
                    && line.y + *above < height
                {
                    let end = line.y + *above + line.height;
                    is_within |= end > height;
                    height = height.max(end);
                    *lines = rest;
                }
            }
        }
        for (_, lines, above) in &mut open {
            *above -= height;
            let passed = lines.iter().take_while(|line| line.y + *above < 0).count();
            *lines = &lines[passed..];
        }
        heights.push(height);
    }
    heights
}

fn table_edges(table: &Table, props: &TableProps, regions: &Regions) -> Vec<Vec<Edges>> {
    let last_row = table.rows.len() - 1;
    let row_edges = |(r, row): (usize, &TableRow)| {
        let mut defaults = props.borders.clone();
        // Exceptions describe the edges of their row, not those of the table.
        defaults.overlay(&row.overrides.borders);
        let upper = row.overrides.borders.top.or(defaults.inside_h);
        let lower = row.overrides.borders.bottom.or(defaults.inside_h);
        let last_cell = row.cells.len().saturating_sub(1);
        let cell_edges = |c: usize| {
            let pick = |own: Option<Border>, outer: bool, edge, inside| {
                own.or(if outer { edge } else { inside })
            };
            let own = regions.format(table, r, c, None).borders;
            Edges {
                top: pick(own.top, r == 0, defaults.top, upper),
                start: pick(own.start, c == 0, defaults.start, defaults.inside_v),
                bottom: pick(own.bottom, r == last_row, defaults.bottom, lower),
                end: pick(own.end, c == last_cell, defaults.end, defaults.inside_v),
            }
        };
        (0..row.cells.len()).map(cell_edges).collect()
    };
    table.rows.iter().enumerate().map(row_edges).collect()
}

/// Borders between row `r` and the row above it.
fn top_rules(table: &Table, geometry: &Geometry, edges: &[Vec<Edges>], r: usize) -> Vec<Rule> {
    let mut rules = Vec::new();
    for (c, cell) in table.rows[r].cells.iter().enumerate() {
        if cell.vertical_merge == VerticalMerge::Continue {
            continue;
        }
        let (from, to) = geometry[r][c];
        let own = edges[r][c].top;
        let mut add = |from, to, border: Option<Border>| {
            if let Some(border) = visible(border) {
                rules.push(Rule { from, to, border });
            }
        };
        let above = r.checked_sub(1).map(|r| geometry[r].iter().zip(&edges[r]));
        let mut covered = false;
        for (&(above_from, above_to), above) in above.into_iter().flatten() {
            let (from, to) = (from.max(above_from), to.min(above_to));
            if from < to {
                covered = true;
                add(from, to, wider(own, above.bottom));
            }
        }
        if !covered {
            add(from, to, own);
        }
    }
    rules
}

/// Formatting of the paragraph that decides whether a row stays with the next.
fn first_paragraph_props(
    flow: &Flow,
    row: &TableRow,
    inner: &Column,
) -> Option<foliarch_core::word::ParagraphProps> {
    match row.cells.first()?.first()? {
        Block::Paragraph(paragraph) => Some(paragraph_props(flow.doc, paragraph, &inner.paragraph)),
        Block::Table(_) | Block::Frame(_) => None,
    }
}
