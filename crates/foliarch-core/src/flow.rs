//! Puts the paragraphs of a document of Word together to tables and frames.
//!
//! The binary format and RTF store the content of tables as paragraphs, where
//! marks end the cells and the rows. What a row looks like follows its content.

use std::collections::BTreeSet;

use crate::Twips;
use crate::changes::agrees;
use crate::drawing::{HorizontalAnchor, Offset, Placement, VerticalAnchor, Wrap, WrapSide};
use crate::word::{
    Block, CellProps, ChangeKind, Frame, Paragraph, RowHeight, Table, TableCell, TableProps,
    TableRow, TextDirection, VerticalMerge, Width,
};

/// Tables inside of others that are kept. Deeper ones become text.
const MAX_DEPTH: usize = 16;
/// Tables with more different edges have no common grid.
const MAX_COLUMNS: usize = 512;

/// Position and size of a paragraph outside of the text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameProps {
    /// Left edge, where some values stand for an alignment.
    pub x: Option<i32>,
    /// Top edge, which is alike.
    pub y: Option<i32>,
    /// Width.
    pub width: Option<i32>,
    /// Height, whose highest bit marks a least height.
    pub height: Option<u16>,
    /// Horizontal and vertical space to the text.
    pub space: [Option<i32>; 2],
    /// What the position counts from.
    pub anchors: Option<u8>,
    /// How text flows around it (`sprmPWr` in MS-DOC 2.6.2).
    pub wrap: Option<u8>,
    /// Kind of an initial in the lowest bits and its lines above them.
    pub drop_cap: Option<u16>,
    /// Direction of its lines.
    pub direction: Option<TextDirection>,
}

impl FrameProps {
    /// Completes the properties with those of the paragraph's style.
    #[must_use]
    pub fn or(self, style: Self) -> Self {
        Self {
            x: self.x.or(style.x),
            y: self.y.or(style.y),
            width: self.width.or(style.width),
            height: self.height.or(style.height),
            space: [0, 1].map(|i| self.space[i].or(style.space[i])),
            anchors: self.anchors.or(style.anchors),
            wrap: self.wrap.or(style.wrap),
            drop_cap: self.drop_cap.or(style.drop_cap),
            direction: self.direction.or(style.direction),
        }
    }
}

/// A cell before cells are merged.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellPlan {
    /// Formatting.
    pub props: CellProps,
    /// Preferred width.
    pub width: Option<Width>,
    /// Whether it belongs to the cell before it.
    pub continues: bool,
    /// Whether it belongs to the cell above.
    pub vertical_merge: VerticalMerge,
    /// Whether its paragraph mark takes no room.
    pub hides_mark: bool,
}

/// Position of a table outside of the text, in the units of the file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TablePosition {
    /// What the position counts from.
    pub anchors: u8,
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Space to the text: left, top, right, bottom.
    pub distance: [i32; 4],
}

/// What the mark of a row says about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowPlan {
    /// Edges of the cells from the margin of the text; one more than cells.
    pub edges: Vec<i32>,
    /// The cells before they are merged.
    pub cells: Vec<CellPlan>,
    /// Height rule.
    pub height: Option<RowHeight>,
    /// Do not split across pages.
    pub cant_split: bool,
    /// Repeat at the top of each page.
    pub header: bool,
    /// What the row says about its table.
    pub table: TableProps,
    /// Place of the table, if it is outside of the text.
    pub position: Option<TablePosition>,
}

/// A row with its content.
#[derive(Debug, Default)]
pub struct Row {
    /// What it looks like.
    pub plan: RowPlan,
    /// Tracked change of the whole row.
    pub change: Option<ChangeKind>,
    /// Content of the cells.
    pub cells: Vec<Vec<Block>>,
}

/// A table whose end has not been reached.
#[derive(Debug, Default)]
struct OpenTable {
    rows: Vec<Row>,
    /// Cells of the last row, and the content of the last cell.
    cells: Vec<Vec<Block>>,
    cell: Vec<Block>,
    /// Frame around the table.
    frame: FrameProps,
}

/// Collects blocks in the order of the text.
#[derive(Debug, Default)]
pub struct Flow {
    /// Blocks outside of open tables with the frames around them.
    blocks: Vec<(FrameProps, Block)>,
    /// Open tables, outermost first.
    tables: Vec<OpenTable>,
}

impl Flow {
    /// Adds a paragraph that is inside of `depth` tables.
    pub fn push(&mut self, depth: u32, paragraph: Paragraph, frame: FrameProps) {
        self.enter(depth, frame);
        let block = Block::Paragraph(paragraph);
        match self.tables.last_mut() {
            Some(table) => table.cell.push(block),
            None => self.blocks.push((frame, block)),
        }
    }

    /// The last paragraph, if a paragraph at `depth` would follow it.
    pub fn last_paragraph(&mut self, depth: u32) -> Option<&mut Paragraph> {
        if depth as usize != self.tables.len() {
            return None;
        }
        let last = match self.tables.last_mut() {
            Some(table) => table.cell.last_mut(),
            None => self.blocks.last_mut().map(|(_, block)| block),
        };
        match last {
            Some(Block::Paragraph(paragraph)) => Some(paragraph),
            _ => None,
        }
    }

    /// Ends a cell of the table at `depth`.
    pub fn end_cell(&mut self, depth: u32) {
        if depth as usize == self.tables.len()
            && let Some(table) = self.tables.last_mut()
        {
            let cell = std::mem::take(&mut table.cell);
            table.cells.push(cell);
        }
    }

    /// Ends a row, which `None` drops.
    pub fn end_row(&mut self, depth: u32, row: Option<Row>, frame: FrameProps) {
        self.enter(depth, frame);
        let Some(table) = self.tables.last_mut() else {
            return;
        };
        // Damaged rows have text after their last cell.
        if !table.cell.is_empty() {
            let cell = std::mem::take(&mut table.cell);
            table.cells.push(cell);
        }
        let cells = std::mem::take(&mut table.cells);
        let Some(mut row) = row.filter(|_| !cells.is_empty()) else {
            return;
        };
        row.cells = cells;
        // Rows that follow each other at different places are of two tables.
        let first = table.rows.first();
        if first.is_some_and(|first| first.plan.position != row.plan.position) {
            let next = OpenTable {
                rows: vec![row],
                frame,
                ..Default::default()
            };
            self.close();
            self.tables.push(next);
            return;
        }
        table.rows.push(row);
    }

    /// Opens and closes tables until `depth` of them are open.
    fn enter(&mut self, depth: u32, frame: FrameProps) {
        let depth = (depth as usize).min(MAX_DEPTH);
        while self.tables.len() > depth {
            self.close();
        }
        // Text of a frame can follow a table without one. A table inside of
        // another can also have a frame of its own.
        let is_other = |own: &FrameProps| match depth {
            0 | 1 => *own != frame,
            _ => is_frame(own) && !is_frame(&frame),
        };
        if let [table] = self.tables.as_slice()
            && is_other(&table.frame)
            && table.cell.is_empty()
            && table.cells.is_empty()
        {
            self.close();
        }
        while self.tables.len() < depth {
            self.tables.push(OpenTable {
                frame,
                ..Default::default()
            });
        }
    }

    /// Ends the innermost table.
    fn close(&mut self) {
        let Some(mut table) = self.tables.pop() else {
            return;
        };
        let mut blocks = Vec::new();
        let position = table.rows.first().and_then(|row| row.plan.position);
        if !table.rows.is_empty() {
            let own = Block::Table(finish(
                std::mem::take(&mut table.rows),
                self.tables.is_empty(),
            ));
            blocks.push(match position {
                Some(position) => Block::Frame(Frame {
                    placement: table_placement(position),
                    width: None,
                    height: None,
                    direction: TextDirection::Horizontal,
                    blocks: vec![own],
                }),
                None => own,
            });
        }
        // Without the end of its row, text is not in a table.
        blocks.extend(table.cells.into_iter().flatten());
        blocks.append(&mut table.cell);
        match self.tables.last_mut() {
            Some(outer) => outer.cell.append(&mut blocks),
            None => {
                // The paragraphs of a table with a position repeat it.
                let frame = match position {
                    Some(_) => FrameProps::default(),
                    None => table.frame,
                };
                self.blocks
                    .extend(blocks.into_iter().map(|block| (frame, block)));
            }
        }
    }

    /// The blocks, with frames around those that have one.
    pub fn finish(mut self) -> Vec<Block> {
        while !self.tables.is_empty() {
            self.close();
        }
        let mut out: Vec<Block> = Vec::new();
        let mut open: Option<FrameProps> = None;
        for (props, block) in self.blocks {
            let frame = is_frame(&props).then_some(props);
            match (frame, out.last_mut()) {
                (None, _) => out.push(block),
                (Some(_), Some(Block::Frame(last))) if open == frame => last.blocks.push(block),
                (Some(props), _) => out.push(Block::Frame(text_frame(&props, block))),
            }
            open = frame;
        }
        out
    }
}

/// Builds a table from its rows. `is_outer` tells that no other is around it.
fn finish(mut rows: Vec<Row>, is_outer: bool) -> Table {
    // Damaged rows without edges take those of the last one.
    let mut last: Option<RowPlan> = None;
    for row in &mut rows {
        if row.plan.cells.is_empty()
            && let Some(last) = &last
        {
            row.plan.edges.clone_from(&last.edges);
            row.plan.cells.clone_from(&last.cells);
        }
        // Edges that go back make cells without a width.
        let mut reached = i32::MIN;
        for edge in &mut row.plan.edges {
            reached = reached.max(*edge);
            *edge = reached;
        }
        last = Some(row.plan.clone());
    }
    let edges: BTreeSet<i32> = rows
        .iter()
        .flat_map(|row| &row.plan.edges)
        .copied()
        .collect();
    let edges: Vec<i32> = match edges.len() <= MAX_COLUMNS {
        true => edges.into_iter().collect(),
        false => Vec::new(),
    };
    let first = &rows[0].plan;
    let mut props = first.table.clone();
    if let Some(left) = edges.first() {
        // The model wants the start of the text, not of the cell, except
        // inside of other tables.
        let own = first
            .cells
            .first()
            .and_then(|cell| cell.props.margins.start);
        let margin = own.or(props.cell_margins.start).filter(|_| is_outer);
        props.indent = Some(Twips(*left) + margin.unwrap_or_default());
    }
    let grid = edges
        .windows(2)
        .map(|pair| Twips(pair[1] - pair[0]))
        .collect();
    let rows = rows.into_iter().map(|row| finish_row(row, &edges, &props));
    Table {
        rows: rows.collect(),
        props,
        grid,
        is_layout: false,
    }
}

fn finish_row(row: Row, grid: &[i32], table: &TableProps) -> TableRow {
    let plan = row.plan;
    let column = |edge: i32| grid.binary_search(&edge).ok();
    let mut out = TableRow {
        grid_before: plan
            .edges
            .first()
            .and_then(|edge| column(*edge))
            .unwrap_or(0),
        height: plan.height,
        cant_split: plan.cant_split,
        header: plan.header,
        ..Default::default()
    };
    if plan.table.borders != table.borders {
        out.overrides.borders = plan.table.borders;
    }
    if plan.table.cell_margins != table.cell_margins {
        out.overrides.cell_margins = plan.table.cell_margins;
    }
    // Content of cells without a width that no cell precedes.
    let mut waiting: Vec<Block> = Vec::new();
    let mut plans = plan.cells.into_iter();
    for (i, blocks) in row.cells.into_iter().enumerate() {
        let own = plans.next();
        let has_plan = own.is_some();
        let own = own.unwrap_or_default();
        let edges = plan.edges.get(i).zip(plan.edges.get(i + 1));
        let span = edges.and_then(|(a, b)| Some(column(*b)? - column(*a)?));
        let mut cell = TableCell {
            grid_span: span.unwrap_or(1),
            vertical_merge: own.vertical_merge,
            width: edges.map(|(a, b)| Width::Fixed(Twips(b - a))),
            props: own.props.into(),
            change: None,
            blocks,
            text: None,
        };
        if own.hides_mark {
            // The bookmarks of a paragraph that is gone lead nowhere.
            cell.hide_mark();
        }
        let has_width = span.is_none_or(|span| span > 0);
        match out.cells.last_mut() {
            Some(last) if own.continues || !has_width || !has_plan && !grid.is_empty() => {
                if !has_plan {
                    cell.grid_span = 0;
                }
                last.absorb(cell);
            }
            None if !has_width => waiting.append(&mut cell.blocks),
            _ => {
                if !waiting.is_empty() {
                    cell.blocks.splice(0..0, waiting.drain(..));
                }
                out.cells.push(cell);
            }
        }
    }
    if out.cells.is_empty() {
        out.cells.push(TableCell {
            grid_span: 1,
            blocks: waiting,
            ..Default::default()
        });
    }
    out.change = row.change.filter(|kind| agrees(*kind, &out.cells));
    out
}

/// Whether a paragraph is in a frame. Word writes the properties of frames
/// also with values that describe none.
fn is_frame(props: &FrameProps) -> bool {
    let is_set = |value: Option<i32>| value.is_some_and(|value| value != 0);
    props.anchors.is_some()
        && (is_set(props.x)
            || is_set(props.y)
            || is_set(props.width)
            || props.height.is_some_and(|height| height & 0x7FFF != 0)
            || props.space.into_iter().any(is_set)
            || props.anchors.is_some_and(|anchors| anchors & 0xF0 != 0)
            || props.wrap.is_some_and(|wrap| wrap != 0 && wrap != 2))
}

/// A horizontal position, of which some values stand for an alignment.
fn horizontal(anchors: u8, x: i32) -> (HorizontalAnchor, Offset) {
    let anchor = match anchors >> 6 {
        1 => HorizontalAnchor::Margin,
        2 => HorizontalAnchor::Page,
        _ => HorizontalAnchor::Column,
    };
    let offset = match x {
        -4 => Offset::Center,
        -8 | -16 => Offset::End,
        -12 => Offset::Start,
        _ => Offset::Fixed(Twips(x)),
    };
    (anchor, offset)
}

fn vertical(anchors: u8, y: i32) -> (VerticalAnchor, Offset) {
    let anchor = match anchors >> 4 & 3 {
        // Without a position the object is where its text is.
        _ if y == 0 => VerticalAnchor::Paragraph,
        0 => VerticalAnchor::Margin,
        1 => VerticalAnchor::Page,
        _ => VerticalAnchor::Paragraph,
    };
    let offset = match y {
        -4 | -16 => Offset::Start,
        -8 => Offset::Center,
        -12 | -20 => Offset::End,
        _ => Offset::Fixed(Twips(y)),
    };
    (anchor, offset)
}

fn table_placement(position: TablePosition) -> Placement {
    Placement {
        horizontal: horizontal(position.anchors, position.x),
        vertical: vertical(position.anchors, position.y),
        relative_width: None,
        relative_height: None,
        wrap: Wrap::Square(WrapSide::Both),
        distance: position.distance.map(|space| Twips(space.max(0))),
        behind_text: false,
        order: 0,
    }
}

/// A frame around a block. The rules are those of `WW8SwFlyPara` in
/// LibreOffice's `ww8par6.cxx` (MPL-2.0).
fn text_frame(props: &FrameProps, block: Block) -> Frame {
    let anchors = props.anchors.unwrap_or(0);
    let horizontal = horizontal(anchors, props.x.unwrap_or(0));
    let vertical = vertical(anchors, props.y.unwrap_or(0));
    let [dx, dy] = props.space.map(|space| Twips(space.unwrap_or(0).max(0)));
    let edge = |distance, at_edge: bool| if at_edge { Twips::ZERO } else { distance };
    let height = props.height.unwrap_or(0);
    let least = Twips(i32::from(height & 0x7FFF));
    Frame {
        placement: Placement {
            horizontal,
            vertical,
            relative_width: None,
            relative_height: None,
            wrap: match props.wrap {
                Some(0 | 5) => Wrap::Square(WrapSide::Largest),
                Some(1) => Wrap::TopAndBottom,
                Some(3) => Wrap::None,
                _ => Wrap::Square(WrapSide::Both),
            },
            distance: [
                edge(dx, horizontal.1 == Offset::Start),
                edge(dy, vertical.1 == Offset::Start),
                edge(dx, horizontal.1 == Offset::End),
                edge(dy, vertical.1 == Offset::End),
            ],
            behind_text: false,
            order: 0,
        },
        width: props.width.filter(|width| *width > 10).map(Twips),
        height: (least > Twips::ZERO).then_some(match height & 0x8000 {
            0 => RowHeight::Exact(least),
            _ => RowHeight::AtLeast(least),
        }),
        direction: props.direction.unwrap_or_default(),
        blocks: vec![block],
    }
}
