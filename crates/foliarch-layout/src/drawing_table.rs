//! Lays out tables that are objects, as on slides.

use foliarch_core::Result;
use foliarch_core::drawing::{
    Fill, PathCommand, Shape, ShapeOutline, Stroke, Table, TableCell, TableLine,
};
use foliarch_core::word::TextDirection;

use crate::display::{Area, Item, Outline};
use crate::drawing::Object;
use crate::flow::{Column, Flow};

/// The four corners of an area.
pub(crate) const RECTANGLE: [PathCommand; 5] = [
    PathCommand::Move([0.0, 0.0]),
    PathCommand::Line([1.0, 0.0]),
    PathCommand::Line([1.0, 1.0]),
    PathCommand::Line([0.0, 1.0]),
    PathCommand::Close,
];

impl Flow<'_, '_> {
    /// Draws a table and gives the object its size. Rows grow with their text.
    pub(crate) fn drawing_table(
        &mut self,
        table: &Table,
        object: &mut Object,
        column: &Column,
    ) -> Result<()> {
        let ends = |sizes: &mut dyn Iterator<Item = i32>| {
            let mut ends = vec![0];
            for size in sizes {
                ends.push(ends[ends.len() - 1] + size);
            }
            ends
        };
        let across = ends(&mut table.columns.iter().map(|width| width.0));
        let last = across.len() - 1;
        let width = |cell: &TableCell| {
            let end = (cell.column + cell.span[0]).min(last);
            across[end] - across[cell.column.min(last)]
        };
        let mut heights: Vec<_> = table.rows.iter().map(|row| row.height.0).collect();
        // Cells of one row come first, so that others only add what is missing.
        for is_single in [true, false] {
            for (index, row) in table.rows.iter().enumerate() {
                for cell in &row.cells {
                    if (cell.span[1] == 1) != is_single {
                        continue;
                    }
                    let end = (index + cell.span[1]).min(heights.len());
                    let own: i32 = heights[index..end].iter().sum();
                    let needed = self.cell_height(cell, width(cell), column)?;
                    if let Some(last) = heights[index..end].last_mut() {
                        *last += (needed - own).max(0);
                    }
                }
            }
        }
        let down = ends(&mut heights.iter().copied());
        (object.width, object.height) = (across[last], down[down.len() - 1]);

        let area = |[x, y, right, bottom]: [i32; 4]| Area {
            x: x as f32,
            y: y as f32,
            width: (right - x) as f32,
            height: (bottom - y) as f32,
        };
        if let Some(fill) = &table.background {
            let whole = area([0, 0, object.width, object.height]);
            object.items.push(filled(whole, fill));
        }
        let mut lines = Vec::new();
        let mut borders = Vec::new();
        for (index, row) in table.rows.iter().enumerate() {
            for cell in &row.cells {
                let (left, top) = (across[cell.column.min(last)], down[index]);
                let bottom = down[(index + cell.span[1]).min(heights.len())];
                let right = left + width(cell);
                let mut own = Object {
                    width: right - left,
                    height: bottom - top,
                    ..Default::default()
                };
                let outline = cell.fill.clone().map(|fill| ShapeOutline {
                    path: RECTANGLE.to_vec(),
                    fill: Some(fill),
                    stroke: None,
                    ends: [None; 2],
                });
                let shape = Shape {
                    outlines: outline.into_iter().collect(),
                    text: Some(cell.text.clone()),
                    halos: Vec::new(),
                };
                self.shape(&shape, &mut own, column)?;
                for mut item in own.items {
                    item.translate(left as f32, top as f32);
                    object.items.push(item);
                }
                let edges = [
                    [left, top, left, bottom],
                    [left, top, right, top],
                    [right, top, right, bottom],
                    [left, bottom, right, bottom],
                ];
                for (edge, stroke) in edges.into_iter().zip(cell.borders) {
                    borders.extend(stroke.map(|line| (area(edge), line)));
                }
                for (rises, stroke) in [false, true].into_iter().zip(cell.diagonals) {
                    let whole = area([left, top, right, bottom]);
                    lines.extend(stroke.map(|stroke| line(whole, stroke, rises)));
                }
            }
        }
        // Of the borders that two cells give to one edge, the wider one shows, or else the later one
        // (`TableLayouter::HasPriority` in LibreOffice's `svx/source/table/tablelayouter.cxx`).
        borders.sort_by(|(_, a), (_, b)| a.stroke.width.total_cmp(&b.stroke.width));
        // Text and fills of other cells never cover a line.
        let borders = borders.into_iter();
        object
            .items
            .extend(borders.flat_map(|(area, line)| border(area, line)));
        object.items.append(&mut lines);
        Ok(())
    }

    /// Height that the text of a cell needs with the space around it.
    fn cell_height(&mut self, cell: &TableCell, width: i32, column: &Column) -> Result<i32> {
        if cell.text.direction != TextDirection::Horizontal {
            return Ok(0);
        }
        let [left, top, right, bottom] = cell.text.insets.map(|inset| inset.0);
        let mut inner = Column::new(width - left - right, column.fields);
        let (_, needed) = self.stack(&cell.text.blocks, &mut inner)?;
        Ok(needed + top + bottom)
    }
}

fn filled(area: Area, fill: &Fill) -> Item {
    let outline = Outline {
        path: RECTANGLE.as_slice().into(),
        fill: Some(fill.clone()),
        stroke: None,
    };
    Item::Path(area, Box::new(outline))
}

/// The one or two lines of a border.
fn border(area: Area, TableLine { stroke, double }: TableLine) -> Vec<Item> {
    if !double {
        return vec![line(area, stroke, false)];
    }
    let part = stroke.width / 3.0;
    let is_upright = area.width == 0.0;
    let lines = [-part, part].map(|shift| {
        let (x, y) = if is_upright {
            (shift, 0.0)
        } else {
            (0.0, shift)
        };
        let area = Area {
            x: area.x + x,
            y: area.y + y,
            ..area
        };
        let stroke = Stroke {
            width: part,
            ..stroke
        };
        line(area, stroke, false)
    });
    lines.into()
}

/// A line from the top left to the bottom right of an area, or one that rises.
fn line(area: Area, stroke: Stroke, rises: bool) -> Item {
    let (from, to) = match rises {
        true => (1.0, 0.0),
        false => (0.0, 1.0),
    };
    let path = [PathCommand::Move([0.0, from]), PathCommand::Line([1.0, to])];
    let outline = Outline {
        path: path.as_slice().into(),
        fill: None,
        stroke: Some(stroke),
    };
    Item::Path(area, Box::new(outline))
}
