//! Formatting of tables, which the mark at the end of each row has.

use oficrab_core::Twips;
use oficrab_core::word::{
    Alignment, Border, CellAlign, CellMargins, CellProps, RowHeight, TableLook, TableProps,
    VerticalMerge, Width,
};

use crate::bytes::{i16_at, u8_at, u16_at};
use crate::format::{
    Context, border, color, direction, old_border, old_shading, shading, style_id, turned,
};
use crate::sprm::{DEFINE_TABLE, Sprm, Target, sprms};

/// Most cells of a row in Word.
const MAX_CELLS: usize = 63;
/// Cells that one modifier with their backgrounds describes.
const SHADED: usize = 22;

/// A cell before cells are merged.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CellPlan {
    pub props: CellProps,
    pub width: Option<Width>,
    /// Whether it belongs to the cell before it.
    pub continues: bool,
    pub vertical_merge: VerticalMerge,
    /// Whether its paragraph mark takes no room.
    pub hides_mark: bool,
}

/// Position of a table outside of the text, in the units of the file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TablePosition {
    /// What the position counts from.
    pub anchors: u8,
    pub x: i32,
    pub y: i32,
    /// Space to the text: left, top, right, bottom.
    pub distance: [i32; 4],
}

/// What the mark of a row says about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RowPlan {
    /// Edges of the cells from the margin of the text; one more than cells.
    pub edges: Vec<i32>,
    pub cells: Vec<CellPlan>,
    pub height: Option<RowHeight>,
    pub cant_split: bool,
    pub header: bool,
    /// What the row says about its table.
    pub table: TableProps,
    pub position: Option<TablePosition>,
}

impl RowPlan {
    /// Reads the modifiers of a row.
    pub fn read(lists: [&[u8]; 2], ctx: &mut Context) -> Self {
        let mut out = Self::default();
        let all = || {
            let all = lists.into_iter().flat_map(sprms);
            all.filter(|sprm| sprm.target() == Some(Target::Table))
        };
        // The other modifiers refer to cells, which must be known before.
        let (mut left, mut gap) = (None, None);
        for sprm in all() {
            match sprm.code {
                DEFINE_TABLE => out.define(sprm.operand),
                0x7621 => out.insert(&sprm),
                0x5622 => out.delete(&sprm),
                0x7623 => out.resize(&sprm),
                0x9601 => left = Some(sprm.short()),
                0x9602 => gap = Some(sprm.short()),
                _ => {}
            }
        }
        if let (Some(left), Some(first)) = (left, out.edges.first()) {
            let shift = left - gap.unwrap_or(0) - first;
            for edge in &mut out.edges {
                *edge += shift;
            }
        }
        if let Some(gap) = gap {
            let gap = Some(Twips(gap.max(0)));
            out.table.cell_margins.start = gap;
            out.table.cell_margins.end = gap;
        }
        let mut position = TablePosition::default();
        for sprm in all() {
            match sprm.code {
                0x360D => position.anchors = sprm.byte(),
                0x940E => position.x = sprm.short(),
                0x940F => position.y = sprm.short(),
                0x9410 => position.distance[0] = sprm.short(),
                0x9411 => position.distance[1] = sprm.short(),
                0x941E => position.distance[2] = sprm.short(),
                0x941F => position.distance[3] = sprm.short(),
                _ => out.apply(&sprm, ctx),
            }
        }
        out.position = (position != TablePosition::default()).then_some(position);
        // The old modifier names a side, the new one the start or the end.
        let is_sided = |sprm: Sprm| match sprm.code {
            0x5400 => Some(true),
            0x548A => Some(false),
            _ => None,
        };
        if out.table.rtl == Some(true) && all().filter_map(is_sided).last() == Some(true) {
            out.table.alignment = out.table.alignment.map(turned);
        }
        out
    }

    /// Edges and cells (`TDefTableOperand` in MS-DOC 2.9.315).
    fn define(&mut self, operand: &[u8]) {
        /// Size of the description of a cell.
        const CELL: usize = 20;
        let count = usize::from(u8_at(operand, 0).unwrap_or(0)).min(MAX_CELLS);
        let edge = |i| i16_at(operand, 1 + 2 * i).map(i32::from);
        let edges: Vec<i32> = (0..=count).map_while(edge).collect();
        if edges.len() <= count {
            return;
        }
        let cells = operand.get(1 + 2 * edges.len()..).unwrap_or_default();
        let cell = |i: usize| {
            cells
                .get(i * CELL..)
                .map_or_else(CellPlan::default, old_cell)
        };
        self.cells = (0..count).map(cell).collect();
        self.edges = edges;
    }

    fn insert(&mut self, sprm: &Sprm) {
        let first = usize::from(sprm.byte());
        let count = usize::from(u8_at(sprm.operand, 1).unwrap_or(0));
        let width = i16_at(sprm.operand, 2).map_or(0, i32::from).max(0);
        if self.edges.is_empty() {
            self.edges.push(0);
        }
        for i in first..first + count {
            if i > self.cells.len() || self.cells.len() >= MAX_CELLS {
                break;
            }
            self.cells.insert(i, CellPlan::default());
            self.edges.insert(i + 1, self.edges[i]);
            for edge in &mut self.edges[i + 1..] {
                *edge += width;
            }
        }
    }

    fn delete(&mut self, sprm: &Sprm) {
        let range = self.range(sprm.operand);
        if range.is_empty() {
            return;
        }
        self.edges.drain(range.clone());
        self.cells.drain(range);
    }

    fn resize(&mut self, sprm: &Sprm) {
        let width = i16_at(sprm.operand, 2).map_or(0, i32::from).max(0);
        for i in self.range(sprm.operand) {
            let change = width - (self.edges[i + 1] - self.edges[i]);
            for edge in &mut self.edges[i + 1..] {
                *edge += change;
            }
        }
    }

    /// The cells that an operand starts with: the first and the one after the
    /// last.
    fn range(&self, operand: &[u8]) -> std::ops::Range<usize> {
        let end = usize::from(u8_at(operand, 1).unwrap_or(0)).min(self.cells.len());
        let start = usize::from(u8_at(operand, 0).unwrap_or(0)).min(end);
        start..end
    }

    fn apply(&mut self, sprm: &Sprm, ctx: &mut Context) {
        let operand = sprm.operand;
        let range = self.range(operand);
        // What follows the range of cells.
        let rest = operand.get(2..).unwrap_or_default();
        let on = sprm.is_on();
        match sprm.code {
            0x5400 | 0x548A => {
                self.table.alignment = Some(match sprm.word() {
                    1 => Alignment::Center,
                    2 => Alignment::End,
                    _ => Alignment::Start,
                });
            }
            0x3403 | 0x3466 => self.cant_split = on,
            0x3404 => self.header = on,
            0x9407 => {
                let height = Twips(sprm.short().abs());
                self.height = match sprm.short() {
                    0 => None,
                    1.. => Some(RowHeight::AtLeast(height)),
                    _ => Some(RowHeight::Exact(height)),
                };
            }
            0x563A => self.table.style = Some(style_id(sprm.word())),
            0x740A => self.table.look = u16_at(operand, 2).map(look),
            0x560B | 0x5664 => self.table.rtl = Some(on),
            0xF614 => self.table.width = width(operand),
            0xD605 | 0xD613 => {
                let (size, read): (usize, Reader) = match sprm.code {
                    0xD605 => (4, old_border),
                    _ => (8, border),
                };
                let line = |i: usize| operand.get(i * size..).and_then(read);
                let lines = &mut self.table.borders;
                lines.top = line(0).or(lines.top);
                lines.start = line(1).or(lines.start);
                lines.bottom = line(2).or(lines.bottom);
                lines.end = line(3).or(lines.end);
                lines.inside_h = line(4).or(lines.inside_h);
                lines.inside_v = line(5).or(lines.inside_v);
            }
            0xD634 => set_margins(rest, &mut self.table.cell_margins),
            0xD632 => {
                for cell in &mut self.cells[range] {
                    set_margins(rest, &mut cell.props.margins);
                }
            }
            0xD609 => {
                let cells = self.cells.iter_mut().zip(operand.as_chunks().0);
                for (cell, value) in cells {
                    let value = u16::from_le_bytes(*value);
                    // A value with all bits says nothing.
                    if value != 0xFFFF {
                        cell.props.background = Some(old_shading(value));
                    }
                }
            }
            0xD612 | 0xD670 => self.shade(0, operand),
            0xD616 | 0xD671 => self.shade(SHADED, operand),
            0xD60C | 0xD672 => self.shade(2 * SHADED, operand),
            0xD62D | 0xD62E => {
                let step = if sprm.code == 0xD62E { 2 } else { 1 };
                for cell in self.cells[range].iter_mut().step_by(step) {
                    cell.props.background = Some(shading(rest));
                }
            }
            0xD620 | 0xD62F => {
                let sides = u8_at(rest, 0).unwrap_or(0);
                let line = rest.get(1..).unwrap_or_default();
                let line = match sprm.code {
                    0xD620 => old_border(line),
                    _ => border(line),
                };
                for cell in &mut self.cells[range] {
                    let props = &mut cell.props;
                    let edges = [
                        &mut props.borders.top,
                        &mut props.borders.start,
                        &mut props.borders.bottom,
                        &mut props.borders.end,
                        &mut props.falling,
                        &mut props.rising,
                    ];
                    for (i, edge) in edges.into_iter().enumerate() {
                        if sides & 1 << i != 0 {
                            *edge = line.or(*edge);
                        }
                    }
                }
            }
            // Colours of the borders that the description of the cells has.
            0xD61A..=0xD61D => {
                for (cell, value) in self.cells.iter_mut().zip(operand.as_chunks::<4>().0) {
                    let borders = &mut cell.props.borders;
                    let edge = match sprm.code {
                        0xD61A => &mut borders.top,
                        0xD61B => &mut borders.start,
                        0xD61C => &mut borders.bottom,
                        _ => &mut borders.end,
                    };
                    if let (Some(edge), Some(color)) = (edge, color(value)) {
                        edge.color = color;
                    }
                }
            }
            0x5624 => {
                for (i, cell) in self.cells[range].iter_mut().enumerate() {
                    cell.continues = i > 0;
                }
            }
            0x5625 => {
                for cell in &mut self.cells[range] {
                    cell.continues = false;
                }
            }
            0xD62B => {
                if let (Some(cell), Some(kind)) = (
                    self.cells.get_mut(usize::from(sprm.byte())),
                    u8_at(operand, 1),
                ) {
                    cell.vertical_merge = vertical_merge(kind);
                }
            }
            0xD62C => {
                for cell in &mut self.cells[range] {
                    cell.props.align = Some(cell_align(u8_at(rest, 0).unwrap_or(0).into()));
                }
            }
            0x7629 => {
                for cell in &mut self.cells[range] {
                    cell.props.direction = Some(direction(u16_at(rest, 0).unwrap_or(0)));
                }
            }
            0xD635 => {
                for cell in &mut self.cells[range] {
                    cell.width = width(rest);
                }
            }
            0xD642 => {
                for cell in &mut self.cells[range] {
                    cell.hides_mark = u8_at(rest, 0) == Some(1);
                }
            }
            0xD631 | 0xD633 => {
                if u16_at(rest, 2).is_some_and(|space| space > 0) {
                    ctx.approximated(
                        "doc.table",
                        "there is no space between the cells of a table",
                    );
                }
            }
            0xF636 if on => {
                ctx.approximated("doc.table", "text is not fitted into its cell");
            }
            _ => {}
        }
    }

    fn shade(&mut self, first: usize, operand: &[u8]) {
        let cells = self.cells.iter_mut().skip(first).take(SHADED);
        for (cell, value) in cells.zip(operand.as_chunks::<10>().0) {
            // No pattern leaves it to the style.
            if u16_at(value, 8) != Some(0xFFFF) {
                cell.props.background = Some(shading(value));
            }
        }
    }
}

type Reader = fn(&[u8]) -> Option<Border>;

/// Reads the description of a cell (`TC80` in MS-DOC 2.9.327).
fn old_cell(bytes: &[u8]) -> CellPlan {
    let flags = u16_at(bytes, 0).unwrap_or(0);
    let mut out = CellPlan {
        // The standard has these numbers the wrong way round: files of Word
        // give the first of the merged cells 1, and the others 2.
        continues: flags & 3 == 2,
        vertical_merge: vertical_merge((flags >> 5 & 3) as u8),
        hides_mark: flags & 0x4000 != 0,
        ..Default::default()
    };
    let props = &mut out.props;
    if flags >> 2 & 7 != 0 {
        props.direction = Some(direction(flags >> 2 & 7));
    }
    if flags >> 7 & 3 != 0 {
        props.align = Some(cell_align(flags >> 7 & 3));
    }
    let line = |i: usize| cell_border(bytes.get(4 + 4 * i..8 + 4 * i)?);
    props.borders.top = line(0);
    props.borders.start = line(1);
    props.borders.bottom = line(2);
    props.borders.end = line(3);
    out
}

/// A border of a cell in Word 97. As in LibreOffice, a line without a style
/// leaves it to the table, and one with all bits means that there is none.
fn cell_border(bytes: &[u8]) -> Option<Border> {
    match bytes {
        [_, 0, ..] => None,
        [0xFF, 0xFF, ..] => old_border(&[0; 4]),
        _ => old_border(bytes),
    }
}

fn vertical_merge(kind: u8) -> VerticalMerge {
    match kind {
        1 => VerticalMerge::Continue,
        2 | 3 => VerticalMerge::Start,
        _ => VerticalMerge::None,
    }
}

fn cell_align(number: u16) -> CellAlign {
    match number {
        1 => CellAlign::Center,
        2 => CellAlign::Bottom,
        _ => CellAlign::Top,
    }
}

/// A width after its unit (`FtsWWidth_Table` in MS-DOC 2.9.103).
fn width(bytes: &[u8]) -> Option<Width> {
    let value = i32::from(u16_at(bytes, 1)?);
    match u8_at(bytes, 0)? {
        1 => Some(Width::Auto),
        2 => Some(Width::Percent50(value.min(30_000))),
        3 => Some(Width::Fixed(Twips(value.min(31_680)))),
        _ => None,
    }
}

/// Sides, then a width after its unit.
fn set_margins(bytes: &[u8], out: &mut CellMargins) {
    let sides = u8_at(bytes, 0).unwrap_or(0);
    let value = bytes.get(1..).unwrap_or_default();
    let size = match (u8_at(value, 0), u16_at(value, 1)) {
        (Some(3), Some(size)) => Twips(i32::from(size).min(31_680)),
        // Without a unit there is no margin.
        (Some(0), Some(0)) => Twips::ZERO,
        _ => return,
    };
    let edges = [&mut out.top, &mut out.start, &mut out.bottom, &mut out.end];
    for (i, edge) in edges.into_iter().enumerate() {
        if sides & 1 << i != 0 {
            *edge = Some(size);
        }
    }
}

/// Parts of the style that a table uses (`Fatl` in MS-DOC 2.9.75).
fn look(bits: u16) -> TableLook {
    TableLook {
        first_row: bits & 0x20 != 0,
        last_row: bits & 0x40 != 0,
        first_column: bits & 0x80 != 0,
        last_column: bits & 0x100 != 0,
        row_bands: bits & 0x200 == 0,
        column_bands: bits & 0x400 == 0,
    }
}

/// Applies the modifiers of a table style, or of a part of it.
pub(crate) fn style(list: &[u8], table: &mut TableProps, cell: &mut CellProps) {
    for sprm in sprms(list).filter(|sprm| sprm.target() == Some(Target::Table)) {
        let operand = sprm.operand;
        let line = || border(operand);
        match sprm.code {
            0x5400 | 0x548A => {
                table.alignment = Some(match sprm.word() {
                    1 => Alignment::Center,
                    2 => Alignment::End,
                    _ => Alignment::Start,
                });
            }
            0xF661 => {
                if let Some(Width::Fixed(indent)) = width(operand) {
                    table.indent = Some(indent);
                }
            }
            0xD613 => {
                let line = |i: usize| operand.get(8 * i..).and_then(border);
                table.borders.top = line(0);
                table.borders.start = line(1);
                table.borders.bottom = line(2);
                table.borders.end = line(3);
                table.borders.inside_h = line(4);
                table.borders.inside_v = line(5);
            }
            0xD634 => {
                set_margins(
                    operand.get(2..).unwrap_or_default(),
                    &mut table.cell_margins,
                );
            }
            0xD63E => set_margins(operand.get(2..).unwrap_or_default(), &mut cell.margins),
            0x3488 => table.row_band = Some(sprm.byte().into()).filter(|size| *size > 0),
            0x3489 => table.column_band = Some(sprm.byte().into()).filter(|size| *size > 0),
            0x347C => cell.align = Some(cell_align(sprm.byte().into())),
            0xD47F => cell.borders.top = line(),
            0xD680 => cell.borders.bottom = line(),
            0xD681 => cell.borders.start = line(),
            0xD682 => cell.borders.end = line(),
            0xD683 => cell.borders.inside_h = line(),
            0xD684 => cell.borders.inside_v = line(),
            0xD685 => cell.falling = line(),
            0xD686 => cell.rising = line(),
            0xD687 if u16_at(operand, 8) != Some(0xFFFF) => {
                cell.background = Some(shading(operand));
            }
            _ => {}
        }
    }
}
