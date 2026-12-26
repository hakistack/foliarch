//! The table with the values below a chart (`DataTableView.cxx`).

use foliarch_core::chart::{Categories, Chart, DataTable, Frame};
use foliarch_core::word::Rgb;
use foliarch_core::{DiagnosticKind, Result};

use super::axis::{Grid, View};
use super::legend::{Key, key, key_width};
use super::text::{Block, Painter};
use super::{MM, name};
use crate::display::Area;
use foliarch_calc::value_format::format_number;

/// Most cells and most columns that are drawn.
const MAX_CELLS: usize = 5000;
const MAX_COLUMNS: usize = 500;

/// Space around text in multiples of the font size, across and along.
/// LibreOffice sets 0.3 along, but its rows are lower than that.
const PAD: [f32; 2] = [0.18, 0.25];

/// Space on either side of the symbols of the legend.
const KEY_GAP: f32 = 100.0 * MM;

/// A table whose cells are measured.
pub(super) struct TableView<'c> {
    table: &'c DataTable,
    /// Top left corner of the first value, below the heading of its column.
    corner: [f32; 2],
    heading_width: f32,
    column_width: f32,
    row_height: f32,
    /// Rows from the top. Each starts with its heading.
    rows: Vec<Vec<Block>>,
    keys: Vec<Option<Key>>,
    key_size: [f32; 2],
    /// Room for the symbols before the names of series.
    indent: f32,
}

impl TableView<'_> {
    pub fn bounds(&self) -> Area {
        Area {
            x: self.corner[0] - self.heading_width,
            y: self.corner[1] - self.row_height,
            width: self.heading_width + self.column_width * self.columns() as f32,
            height: self.row_height * self.rows.len() as f32,
        }
    }

    /// Number of columns with values.
    fn columns(&self) -> usize {
        self.rows.first().map_or(0, |row| row.len() - 1)
    }
}

/// The name of a category with the groups it is in, as in
/// `ExplicitCategoriesProvider::getSimpleCategories`.
fn full_name(categories: &Categories, index: usize, format: &str, date_1904: bool) -> String {
    let own = name(categories, index, format, date_1904);
    let groups = categories.levels.iter().rev().filter_map(|level| {
        let last = level.iter().rfind(|(start, _)| *start <= index)?;
        Some(last.1.clone())
    });
    let parts: Vec<String> = groups
        .chain([own])
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(" ")
}

impl Painter<'_, '_, '_> {
    /// Measures the table for the current place of the axes
    /// (`VCartesianAxis::createDataTableShape`).
    pub fn table_view<'c>(
        &mut self,
        chart: &'c Chart,
        grid: &Grid,
        views: &[View; 2],
    ) -> Result<Option<TableView<'c>>> {
        let (Some(table), Some(axes)) = (&chart.table, chart.axes.first()) else {
            return Ok(None);
        };
        let series = || {
            let groups = chart.groups.iter();
            groups.flat_map(|group| (0..group.series.len()).map(move |index| (group, index)))
        };
        let longest = series()
            .map(|(group, s)| group.series[s].values.len())
            .max();
        let all_columns = longest.unwrap_or(0).max(axes.categories.names.len());
        let all_rows = series().count();
        if all_columns == 0 || all_rows == 0 {
            return Ok(None);
        }
        let columns = all_columns.min(MAX_COLUMNS);
        let rows = all_rows.min(MAX_CELLS / columns);
        if columns < all_columns || rows < all_rows {
            self.flow.diagnostics.report(
                DiagnosticKind::Unsupported,
                "docx.chart-data-table",
                "a data table has too many cells, the last ones were left out",
            );
        }

        // Columns are below the categories that they belong to, or below the
        // labels of values that are along the horizontal axis.
        let [x, y] = views;
        let (left, top, length) = if grid.swapped {
            let labels = y.label_bounds(grid);
            let start = grid.at(0.0, 0.0);
            let low = labels.map_or(start, |area| [area.x.min(start[0]), area.y + area.height]);
            (low[0], low[1].max(start[1]), y.length(grid))
        } else {
            let start = grid.at(0.0, 0.0);
            (start[0], start[1], x.length(grid))
        };
        let column_width = length / all_columns as f32;

        let font = table.text.size.map_or(200.0, |size| size.0 as f32);
        let pad = PAD.map(|part| part * font);
        let keys: Vec<Option<Key>> = match table.keys {
            true => series()
                .map(|(group, index)| key(group, index, None))
                .collect(),
            false => Vec::new(),
        };
        let key_size = [key_width(keys.iter().flatten(), font), font * 0.6];
        let indent = if table.keys {
            key_size[0] + 2.0 * KEY_GAP
        } else {
            0.0
        };
        let limit = Some(column_width - 2.0 * pad[0]);

        let mut cells = Vec::new();
        let mut heading = vec![Block::default()];
        for index in 0..columns {
            // A reversed axis has the first category at its end.
            let index = match grid.x.is_reversed() && !grid.swapped {
                true => all_columns - 1 - index,
                false => index,
            };
            let text = full_name(&axes.categories, index, &axes.x.format, chart.date_1904);
            heading.push(self.plain(&text, &table.text, limit)?);
        }
        cells.push(heading);
        let mut heading_width: f32 = 0.0;
        for (group, s) in series().take(rows) {
            let series = &group.series[s];
            let format = series.labels.as_ref().filter(|labels| labels.value);
            let format = format.map_or(&series.format, |labels| &labels.format);
            let name = super::series_name(series, s);
            let name = self.plain(&name, &table.text, Some(self.size[0] / 3.0))?;
            heading_width = heading_width.max(name.width + indent + 2.0 * pad[0]);
            let mut row = vec![name];
            for index in 0..columns {
                let index = match grid.x.is_reversed() && !grid.swapped {
                    true => all_columns - 1 - index,
                    false => index,
                };
                let value = series.values.get(index).copied().flatten();
                let text = value.filter(|v| v.is_finite());
                let text = text.map(|v| format_number(format, v, chart.date_1904));
                row.push(self.plain(&text.unwrap_or_default(), &table.text, limit)?);
            }
            cells.push(row);
        }
        let highest = cells
            .iter()
            .flatten()
            .map(|cell| cell.height)
            .fold(0.0, f32::max);
        let row_height = highest + 2.0 * pad[1];
        Ok(Some(TableView {
            table,
            corner: [left, top + row_height],
            heading_width,
            column_width,
            row_height,
            rows: cells,
            keys,
            key_size,
            indent,
        }))
    }

    pub fn table(&mut self, view: &TableView) {
        let table = view.table;
        let bounds = view.bounds();
        let (right, bottom) = (bounds.x + bounds.width, bounds.y + bounds.height);
        let [left, top] = view.corner;
        let white = Frame {
            fill: Some(Rgb(255, 255, 255).into()),
            ..Default::default()
        };
        self.frame(bounds, &white);

        let font = table.text.size.map_or(200.0, |size| size.0 as f32);
        let pad = PAD.map(|part| part * font);
        for (r, row) in view.rows.iter().enumerate() {
            let y = bounds.y + view.row_height * r as f32;
            for (c, cell) in row.iter().enumerate() {
                let x = match c {
                    0 => bounds.x + view.indent + pad[0] + cell.width / 2.0,
                    _ => left + view.column_width * (c as f32 - 0.5),
                };
                self.text(cell, [x, y + pad[1] + cell.height / 2.0], 0.0);
            }
            let key = r.checked_sub(1).and_then(|r| view.keys.get(r)?.as_ref());
            if let Some(key) = key {
                let [width, height] = view.key_size;
                let area = Area {
                    x: bounds.x + KEY_GAP,
                    y: y + (view.row_height - height) / 2.0,
                    width,
                    height,
                };
                self.key(key, area);
            }
        }

        // The cell above the names of the series has no lines of its own.
        let mut line = |from, to| self.line(from, to, table.stroke);
        if table.outline {
            line([left, bounds.y], [right, bounds.y]);
            line([bounds.x, top], [right, top]);
            line([bounds.x, bottom], [right, bottom]);
            line([bounds.x, top], [bounds.x, bottom]);
            line([left, bounds.y], [left, bottom]);
            line([right, bounds.y], [right, bottom]);
        }
        if table.rows {
            for r in 1..view.rows.len() - 1 {
                let y = top + view.row_height * r as f32;
                line([bounds.x, y], [right, y]);
            }
        }
        if table.columns {
            for c in 1..view.columns() {
                let x = left + view.column_width * c as f32;
                line([x, bounds.y], [x, bottom]);
            }
        }
    }
}
