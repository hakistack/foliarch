//! Reader for tables in text documents.

use foliarch_core::word::{
    Block, Border, BreakKind, CellAlign, CellProps, Paragraph, ParagraphSpace, RowHeight, Table,
    TableCell, TableRow, TextDirection, VerticalMerge,
};
use foliarch_core::{Error, Result, Twips};
use roxmltree::Node;

use crate::body::{Out, Reader};
use crate::paragraph::{background, sides};
use crate::style::Chain;
use crate::xml::{get, length, local, number, percent};

const TABLE: &str = "style:table-properties";
const ROW: &str = "style:table-row-properties";
const CELL: &str = "style:table-cell-properties";
const COLUMN: &str = "style:table-column-properties";
/// Most columns, and most rows that one element stands for.
const MAX_COLUMNS: usize = 1024;
const MAX_REPEATED: usize = 4096;
/// Most cells of all tables in a document.
const MAX_CELLS: usize = 2_000_000;

/// A row in the document with the parts of the table that it is in.
struct Source<'d, 'x> {
    row: Node<'d, 'x>,
    is_header: bool,
}

/// A cell that goes on in the rows below.
#[derive(Clone, Copy)]
struct Tall {
    rows: usize,
    span: usize,
}

impl<'a, 'd: 'a, 'x: 'd> Reader<'a, '_, 'd, 'x> {
    pub fn table(&mut self, n: Node<'d, 'x>, out: &mut Out) -> Result<()> {
        let chain = self.styles.chain("table", get(n, "table:style-name"));
        let own = |name| chain.get(TABLE, name);
        if own("table:display") == Some("false") {
            return Ok(());
        }
        if out.is_body
            && let Some(master) = chain.attribute("style:master-page-name")
            && !master.is_empty()
        {
            let number = own("style:page-number").and_then(|number| number.parse().ok());
            self.start_page(master, number, out)?;
        }
        let share = |name| {
            let value = own(name).or_else(|| own("fo:margin"))?;
            let whole = f64::from(self.available);
            length(value).or_else(|| Some(Twips((percent(value)? * whole) as i32)))
        };
        let side = |name| share(name).unwrap_or_default();
        let [left, right] = [side("fo:margin-left"), side("fo:margin-right")];
        let [above, below] = [side("fo:margin-top"), side("fo:margin-bottom")];
        let align = own("table:align").unwrap_or("margins");
        let relative = own("style:rel-width").and_then(percent);
        let width = match (relative, own("style:width").and_then(length)) {
            (Some(share), _) => Some((f64::from(self.available) * share) as i32),
            (_, width) => width.map(|width| width.0),
        };
        let room = self.available.saturating_sub(left.0);
        let room = room.saturating_sub(right.0).max(20);
        let width = match (align, width) {
            ("margins", _) | (_, None) => room,
            (_, Some(width)) => width,
        }
        .max(20);

        let mut columns = Vec::new();
        collect_columns(n, &mut columns);
        let mut rows = Vec::new();
        collect_rows(n, false, &mut rows);
        // Some programs leave out columns. The table has no width for them and
        // no style, as its own has another kind.
        let count = rows.iter().map(|source| cell_count(source.row)).max();
        let last = columns.last().copied().unwrap_or(n);
        columns.resize(columns.len().max(count.unwrap_or(0)), last);
        let mut table = Table::default();
        let shares: Vec<f64> = columns.iter().map(|n| self.column_share(*n)).collect();
        let all: f64 = shares.iter().sum();
        let mut at = 0.0;
        for share in &shares {
            // Edges are rounded and not widths, so that nothing adds up.
            let edge = |at: f64| (f64::from(width) * at / all).round() as i32;
            table.grid.push(Twips(edge(at + share) - edge(at)));
            at += share;
        }
        if rows.is_empty() || columns.is_empty() {
            return Ok(());
        }

        let fill = background(&chain, TABLE).flatten();
        let keeps = own("fo:keep-with-next") == Some("always");
        let divides = own("style:may-break-between-rows") != Some("false");
        let available = self.available;
        let inset = std::mem::take(&mut self.inset);
        let mut tall: Vec<Option<Tall>> = vec![None; columns.len()];
        for source in rows {
            let repeated: usize = number(source.row, "table:number-rows-repeated").unwrap_or(1);
            let repeated = repeated.clamp(1, MAX_REPEATED);
            if repeated > 1 {
                self.charge(source.row, repeated - 1)?;
            }
            for _ in 0..repeated {
                let row = self.row(&source, &columns, &table.grid, &mut tall, fill)?;
                table.rows.push(row);
            }
        }
        self.available = available;
        self.inset = inset;

        // Whether a row stays with the next one is a matter of the table here,
        // and of the first paragraph of the row in the model.
        let last = table.rows.len() - 1;
        for (i, row) in table.rows.iter_mut().enumerate() {
            row.cant_split |= !divides;
            let first = row
                .cells
                .first_mut()
                .and_then(|cell| cell.blocks.first_mut());
            if let Some(Block::Paragraph(first)) = first {
                let own = first.props.keep_next == Some(true) && self.rules.rows_keep;
                let stays = if i == last { keeps } else { !divides };
                first.props.keep_next = Some(own || stays);
            }
        }
        let first = table.rows[0].cells.first();
        let margin = first.and_then(|cell| cell.props.margins.start);
        let border = first.and_then(|cell| cell.props.borders.start);
        let half = border.map_or(0, |border| border.width.0 / 2);
        let free = self.available - width;
        let start = match align {
            "center" => free / 2,
            "right" => free - right.0,
            _ => left.0,
        } + self.inset[0].0;
        // The model counts from the text of the first cell, but not in cells.
        let more = if self.in_cell {
            0
        } else {
            margin.unwrap_or_default().0.max(half)
        };
        table.props.indent = Some(Twips(start + more));
        table.props.rtl = Some(match own("style:writing-mode") {
            Some("rl-tb") => true,
            Some("page") | None => self.page_rtl,
            Some(_) => false,
        });

        let breaks = |name| match own(name) {
            Some("page" | "even-page" | "odd-page") => Some(BreakKind::Page),
            Some("column") => Some(BreakKind::Column),
            _ => None,
        };
        let before = breaks("fo:break-before").or(out.pending.take());
        if out.is_body
            && before == Some(BreakKind::Page)
            && let Some(cell) = table.rows[0].cells.first_mut()
        {
            if !matches!(cell.blocks.first(), Some(Block::Paragraph(_))) {
                cell.blocks
                    .insert(0, Block::Paragraph(Paragraph::default()));
            }
            if let Some(Block::Paragraph(first)) = cell.blocks.first_mut() {
                first.props.page_break_before = Some(true);
            }
        }
        let more = above + std::mem::take(&mut out.space);
        if more > Twips::ZERO
            && let Some(Block::Paragraph(previous)) = out.blocks.last_mut()
        {
            let own = match previous.props.space_after {
                Some(ParagraphSpace::Fixed(own)) => own,
                _ => Twips::ZERO,
            };
            previous.props.space_after = Some(ParagraphSpace::Fixed(own + more));
        }
        out.space = below;
        out.blocks.push(Block::Table(table));
        if out.is_body {
            out.pending = breaks("fo:break-after");
        }
        Ok(())
    }

    fn column_share(&self, n: Node<'d, 'x>) -> f64 {
        let chain = self
            .styles
            .chain("table-column", get(n, "table:style-name"));
        let relative = chain.get(COLUMN, "style:rel-column-width");
        let relative = relative.and_then(|v| v.trim_end_matches('*').parse::<f64>().ok());
        let fixed = chain.get(COLUMN, "style:column-width").and_then(length);
        let share = fixed.map(|v| f64::from(v.0)).or(relative);
        share.filter(|v| v.is_finite()).unwrap_or(1.0).max(1.0)
    }

    fn row(
        &mut self,
        source: &Source<'d, 'x>,
        columns: &[Node<'d, 'x>],
        grid: &[Twips],
        tall: &mut [Option<Tall>],
        table_fill: Option<foliarch_core::word::Rgb>,
    ) -> Result<TableRow> {
        let chain = self
            .styles
            .chain("table-row", get(source.row, "table:style-name"));
        let own = |name| chain.get(ROW, name);
        let fixed = own("style:row-height").and_then(length);
        let least = own("style:min-row-height").and_then(length);
        let fill = background(&chain, ROW).flatten().or(table_fill);
        let mut out = TableRow {
            height: fixed
                .map(RowHeight::Exact)
                .or(least.map(RowHeight::AtLeast)),
            cant_split: own("fo:keep-together") == Some("always"),
            header: source.is_header,
            ..Default::default()
        };
        let usual = get(source.row, "table:default-cell-style-name");
        let cells = source
            .row
            .children()
            .filter(|n| matches!(local(*n, "table"), "table-cell" | "covered-table-cell"));
        let cells = cells.flat_map(|n| {
            let count: usize = number(n, "table:number-columns-repeated").unwrap_or(1);
            std::iter::repeat_n(n, count.clamp(1, MAX_COLUMNS))
        });
        let mut cells = cells.take(columns.len());
        let mut at = 0;
        self.cells += columns.len();
        if self.cells > MAX_CELLS {
            return Err(Error::LimitExceeded {
                limit: "cells of tables",
                max: MAX_CELLS as u64,
            });
        }
        while at < columns.len() {
            let n = cells.next();
            if let Some(above) = tall[at] {
                tall[at] = (above.rows > 1).then_some(Tall {
                    rows: above.rows - 1,
                    ..above
                });
                out.cells.push(TableCell {
                    grid_span: above.span,
                    vertical_merge: VerticalMerge::Continue,
                    blocks: vec![Block::Paragraph(Paragraph::default())],
                    ..Default::default()
                });
                at += above.span;
                (1..above.span).for_each(|_| _ = cells.next());
                continue;
            }
            let own = n.filter(|n| local(*n, "table") == "table-cell");
            let span: usize = own
                .and_then(|n| number(n, "table:number-columns-spanned"))
                .unwrap_or(1);
            let free = tall[at..].iter().take_while(|tall| tall.is_none()).count();
            let span = span.clamp(1, free.max(1));
            let mut cell = TableCell {
                grid_span: span,
                ..Default::default()
            };
            if let Some(n) = own {
                let name = get(n, "table:style-name").or(usual);
                let name = name.or_else(|| get(columns[at], "table:default-cell-style-name"));
                let chain = self.styles.chain("table-cell", name);
                cell.props = cell_props(&chain).into();
                if cell.props.background.flatten().is_none() {
                    cell.props.background = Some(fill);
                }
                let rows: usize = number(n, "table:number-rows-spanned").unwrap_or(1);
                if rows > 1 {
                    cell.vertical_merge = VerticalMerge::Start;
                    tall[at] = Some(Tall {
                        rows: rows - 1,
                        span,
                    });
                }
                let width: Twips = grid[at..at + span].iter().copied().sum();
                let margins = &cell.props.margins;
                let margins = [margins.start, margins.end].map(Option::unwrap_or_default);
                self.available = (width - margins[0] - margins[1]).0.max(20);
                cell.blocks = self.cell(n)?;
            }
            if cell.blocks.is_empty() {
                cell.blocks.push(Block::Paragraph(Paragraph::default()));
            }
            out.cells.push(cell);
            at += span;
            (1..span).for_each(|_| _ = cells.next());
        }
        Ok(out)
    }

    fn cell(&mut self, n: Node<'d, 'x>) -> Result<Vec<Block>> {
        let mut out = Out::default();
        let was_in_cell = std::mem::replace(&mut self.in_cell, true);
        let waiting = std::mem::take(&mut self.waiting);
        self.blocks(n.children(), None, &mut out)?;
        self.waiting = waiting;
        self.in_cell = was_in_cell;
        if let Some(Block::Paragraph(last)) = out.blocks.last_mut()
            && !self.rules.space_in_cells
        {
            last.props.space_after = Some(ParagraphSpace::Fixed(Twips::ZERO));
        }
        Ok(out.blocks)
    }
}

fn cell_props(chain: &Chain) -> CellProps {
    let own = |name| chain.get(CELL, name);
    let mut borders = [None; 4];
    let mut padding = [Twips::ZERO; 4];
    for n in chain.properties(CELL).rev() {
        sides(n, &mut borders, &mut padding);
    }
    // Half of a border is outside of its cell in the model.
    let margin = |i: usize| {
        let border: Option<Border> = borders[i];
        let half = border.map_or(0, |border| border.width.0 / 2);
        // Those above and below take their own room.
        let half = if i.is_multiple_of(2) { 0 } else { half };
        Some(padding[i] + Twips(half))
    };
    let mut out = CellProps::default();
    let to = &mut out.borders;
    [to.top, to.end, to.bottom, to.start] = borders;
    let to = &mut out.margins;
    [to.top, to.end, to.bottom, to.start] = std::array::from_fn(margin);
    out.background = background(chain, CELL);
    out.align = match own("style:vertical-align") {
        Some("middle") => Some(CellAlign::Center),
        Some("bottom") => Some(CellAlign::Bottom),
        _ => None,
    };
    out.direction = match own("style:writing-mode") {
        Some("tb-rl" | "tb") => Some(TextDirection::Upright),
        Some("tb-lr") => Some(TextDirection::UprightFromLeft),
        Some("bt-lr") => Some(TextDirection::Up),
        Some("tb-rl90") => Some(TextDirection::Down),
        _ => None,
    };
    let diagonal = |name| own(name).and_then(crate::style::border);
    out.falling = diagonal("style:diagonal-tl-br");
    out.rising = diagonal("style:diagonal-bl-tr");
    out
}

fn collect_columns<'d, 'x: 'd>(n: Node<'d, 'x>, out: &mut Vec<Node<'d, 'x>>) {
    for n in n.children() {
        match local(n, "table") {
            "table-column" => {
                let count: usize = number(n, "table:number-columns-repeated").unwrap_or(1);
                let room = MAX_COLUMNS - out.len();
                out.extend(std::iter::repeat_n(
                    n,
                    count.clamp(1, MAX_COLUMNS).min(room),
                ));
            }
            "table-columns" | "table-header-columns" | "table-column-group" => {
                collect_columns(n, out);
            }
            _ => {}
        }
    }
}

/// Columns that the cells of a row take.
fn cell_count(row: Node) -> usize {
    let cells = row.children().filter(|n| {
        let name = local(*n, "table");
        name == "table-cell" || name == "covered-table-cell"
    });
    let counts = cells.map(|n| {
        number::<usize>(n, "table:number-columns-repeated")
            .unwrap_or(1)
            .max(1)
    });
    counts.fold(0, |all, own| all.saturating_add(own).min(MAX_COLUMNS))
}

fn collect_rows<'d, 'x: 'd>(n: Node<'d, 'x>, is_header: bool, out: &mut Vec<Source<'d, 'x>>) {
    for n in n.children() {
        match local(n, "table") {
            "table-row" => out.push(Source { row: n, is_header }),
            "table-header-rows" => collect_rows(n, true, out),
            "table-rows" | "table-row-group" => collect_rows(n, is_header, out),
            _ => {}
        }
    }
}
