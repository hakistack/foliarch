//! Formatting of the rows of tables.

use foliarch_core::Twips;
use foliarch_core::flow::{CellPlan, RowPlan, TablePosition};
use foliarch_core::word::{
    Alignment, Border, Borders, CellAlign, CellMargins, RowHeight, TextDirection, VerticalMerge,
    Width,
};

use crate::font::Tables;
use crate::format::{Line, Shade, length};

/// Most cells of a row in Word.
const MAX_CELLS: usize = 63;

/// Something with lines around it: top, left, bottom, right, and for tables
/// between rows and columns, or for cells the two diagonals.
#[derive(Clone, Debug, Default)]
struct Look {
    borders: [Option<Line>; 6],
    /// Space at the four sides, with its unit.
    padding: [(Option<i32>, i32); 4],
    shade: Shade,
}

impl Look {
    fn margins(&self) -> CellMargins {
        // Only twips are known as a unit.
        let [top, start, bottom, end] = self.padding.map(|(size, unit)| {
            match (size, unit) {
                (Some(size), 3) => Some(length(size.max(0))),
                // A unit without a size stands for none.
                (None, 3) | (Some(0), _) => Some(Twips::ZERO),
                _ => None,
            }
        });
        CellMargins {
            top,
            start,
            bottom,
            end,
        }
    }

    fn borders(&self, tables: &Tables) -> [Option<Border>; 6] {
        self.borders.map(|line| line?.border(tables))
    }
}

/// What has been said about a row so far.
#[derive(Clone, Debug, Default)]
pub(crate) struct RowState {
    plan: RowPlan,
    look: Look,
    /// The cell whose right edge has not come yet.
    cell: CellPlan,
    cell_look: Look,
    left: i32,
    /// Where the text of the first cell starts, with its unit. Newer versions
    /// of Word use this instead of `left`.
    indent: (i32, i32),
    gap: Option<i32>,
    position: TablePosition,
    /// Unit of the width of the table and of the cell.
    units: [i32; 2],
    /// Which line the next words are about: that of a cell, and its number.
    line: (bool, usize),
}

impl RowState {
    /// The row with what follows from several words.
    pub fn plan(&self, tables: &Tables) -> RowPlan {
        let mut out = self.plan.clone();
        let [top, start, bottom, end, inside_h, inside_v] = self.look.borders(tables);
        out.table.borders = Borders {
            top,
            start,
            bottom,
            end,
            inside_h,
            inside_v,
        };
        let gap = Some(length(self.gap.unwrap_or(0).max(0)));
        let mut margins = self.look.margins();
        margins.start = margins.start.or(gap);
        margins.end = margins.end.or(gap);
        if !out.edges.is_empty() {
            out.edges.insert(0, self.left);
            if let (indent, 3) = self.indent {
                let own = out.cells.first().and_then(|cell| cell.props.margins.start);
                let margin = own.or(margins.start).unwrap_or_default().0;
                let left = length(indent).0 - margin;
                out.edges
                    .iter_mut()
                    .for_each(|edge| *edge += left - self.left);
            }
        }
        out.table.cell_margins = margins;
        if let Some(color) = self.look.shade.color(tables) {
            for cell in &mut out.cells {
                let own = &mut cell.props.background;
                *own = own.or(Some(Some(color)));
            }
        }
        out.position = (self.position != TablePosition::default()).then_some(self.position);
        out
    }

    /// Whether it says where cells are.
    pub fn has_cells(&self) -> bool {
        !self.plan.cells.is_empty()
    }

    /// Whether the next words for lines are about the row or its cells.
    pub fn border_word(&mut self, name: &str, value: Option<i32>) -> bool {
        let (is_cell, number) = self.line;
        let look = match is_cell {
            true => &mut self.cell_look,
            false => &mut self.look,
        };
        let line = look.borders[number].get_or_insert_default();
        line.word(name, value)
    }

    /// Ends a cell at its right edge.
    fn end_cell(&mut self, edge: i32, tables: &Tables) {
        let mut cell = std::mem::take(&mut self.cell);
        let look = std::mem::take(&mut self.cell_look);
        self.units[1] = 0;
        if self.plan.cells.len() >= MAX_CELLS {
            return;
        }
        let [top, start, bottom, end, falling, rising] = look.borders(tables);
        let props = &mut cell.props;
        props.borders = Borders {
            top,
            start,
            bottom,
            end,
            ..Default::default()
        };
        (props.falling, props.rising) = (falling, rising);
        props.margins = look.margins();
        props.background = look.shade.color(tables).map(Some);
        self.plan.cells.push(cell);
        self.plan.edges.push(length(edge).0);
    }

    /// Reads a word, and tells whether it is one for rows. `is_line` is set for
    /// one that starts a line.
    pub fn word(
        &mut self,
        name: &str,
        value: Option<i32>,
        tables: &Tables,
        is_line: &mut bool,
    ) -> bool {
        let is_on = value != Some(0);
        let Twips(number) = length(value.unwrap_or(0));
        let line = match name {
            "trbrdrt" => Some((false, 0)),
            "trbrdrl" => Some((false, 1)),
            "trbrdrb" => Some((false, 2)),
            "trbrdrr" => Some((false, 3)),
            "trbrdrh" => Some((false, 4)),
            "trbrdrv" => Some((false, 5)),
            "clbrdrt" => Some((true, 0)),
            "clbrdrl" => Some((true, 1)),
            "clbrdrb" => Some((true, 2)),
            "clbrdrr" => Some((true, 3)),
            "cldglu" => Some((true, 4)),
            "cldgll" => Some((true, 5)),
            _ => None,
        };
        if let Some(line) = line {
            self.line = line;
            let look = match line.0 {
                true => &mut self.cell_look,
                false => &mut self.look,
            };
            look.borders[line.1] = Some(Line::default());
            *is_line = true;
            return true;
        }
        let place = &mut self.position;
        let horizontal = |anchor: u8| place.anchors & 0x3F | anchor << 6;
        let vertical = |anchor: u8| place.anchors & 0xCF | anchor << 4;
        let cell = &mut self.cell;
        match name {
            "cellx" => self.end_cell(number, tables),
            "trleft" => self.left = length(number).0,
            "tblind" => self.indent.0 = number,
            "tblindtype" => self.indent.1 = number,
            "trgaph" => self.gap = Some(number),
            "trql" => self.plan.table.alignment = Some(Alignment::Start),
            "trqc" => self.plan.table.alignment = Some(Alignment::Center),
            "trqr" => self.plan.table.alignment = Some(Alignment::End),
            "trrh" => {
                let height = Twips(length(number).0.abs());
                self.plan.height = match number {
                    0 => None,
                    1.. => Some(RowHeight::AtLeast(height)),
                    _ => Some(RowHeight::Exact(height)),
                };
            }
            "trhdr" => self.plan.header = is_on,
            "trkeep" => self.plan.cant_split = is_on,
            "rtlrow" => self.plan.table.rtl = Some(true),
            "ltrrow" => self.plan.table.rtl = None,
            "trftsWidth" => self.units[0] = number,
            "trwWidth" => self.plan.table.width = width(self.units[0], number),
            "clftsWidth" => self.units[1] = number,
            "clwWidth" => cell.width = width(self.units[1], number),
            "clmgf" => cell.continues = false,
            "clmrg" => cell.continues = true,
            "clvmgf" => cell.vertical_merge = VerticalMerge::Start,
            "clvmrg" => cell.vertical_merge = VerticalMerge::Continue,
            "clvertalt" => cell.props.align = Some(CellAlign::Top),
            "clvertalc" => cell.props.align = Some(CellAlign::Center),
            "clvertalb" => cell.props.align = Some(CellAlign::Bottom),
            "cltxlrtb" => cell.props.direction = Some(TextDirection::Horizontal),
            "cltxtbrl" => cell.props.direction = Some(TextDirection::Down),
            "cltxbtlr" => cell.props.direction = Some(TextDirection::Up),
            "cltxlrtbv" => cell.props.direction = Some(TextDirection::Horizontal),
            "cltxtbrlv" => cell.props.direction = Some(TextDirection::Upright),
            "clhidemark" => cell.hides_mark = is_on,
            "tphcol" => place.anchors = horizontal(0),
            "tphmrg" => place.anchors = horizontal(1),
            "tphpg" => place.anchors = horizontal(2),
            "tpvmrg" => place.anchors = vertical(0),
            "tpvpg" => place.anchors = vertical(1),
            "tpvpara" => place.anchors = vertical(2),
            "tposx" | "tposnegx" => place.x = number,
            "tposy" | "tposnegy" => place.y = number,
            "tposxl" => place.x = 0,
            "tposxc" => place.x = -4,
            "tposxr" => place.x = -8,
            "tposxi" => place.x = -12,
            "tposxo" => place.x = -16,
            "tposyil" => place.y = 0,
            "tposyt" => place.y = -4,
            "tposyc" => place.y = -8,
            "tposyb" => place.y = -12,
            "tposyin" => place.y = -16,
            "tposyout" | "tposyoutv" => place.y = -20,
            "tdfrmtxtLeft" => place.distance[0] = number,
            "tdfrmtxtTop" => place.distance[1] = number,
            "tdfrmtxtRight" => place.distance[2] = number,
            "tdfrmtxtBottom" => place.distance[3] = number,
            _ => {
                return if let Some(part) = name.strip_prefix("clpad") {
                    padding(&mut self.cell_look, part, value, true)
                } else if let Some(part) = name.strip_prefix("trpadd") {
                    padding(&mut self.look, part, value, false)
                } else if let Some(part) = name.strip_prefix("cl") {
                    self.cell_look.shade.word(part, number)
                } else if let Some(part) = name.strip_prefix("tr") {
                    self.look.shade.word(part, number)
                } else {
                    false
                };
            }
        }
        true
    }
}

/// Reads space at a side of a cell, or its unit after an `f`.
fn padding(look: &mut Look, part: &str, value: Option<i32>, is_cell: bool) -> bool {
    let (side, is_unit) = match part.strip_prefix('f') {
        Some(side) => (side, true),
        None => (part, false),
    };
    let side = match side {
        "t" => 0,
        "l" => 1,
        "b" => 2,
        "r" => 3,
        _ => return false,
    };
    // Word exchanges the words for the top and the left side of a cell.
    let side = match side {
        0 | 1 if is_cell => 1 - side,
        side => side,
    };
    match is_unit {
        true => look.padding[side].1 = value.unwrap_or(0),
        false => look.padding[side].0 = value,
    }
    true
}

fn width(unit: i32, value: i32) -> Option<Width> {
    match unit {
        1 => Some(Width::Auto),
        2 => Some(Width::Percent50(value.clamp(0, 30_000))),
        3 => Some(Width::Fixed(length(value.max(0)))),
        _ => None,
    }
}
