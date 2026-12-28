//! Cells that charts and lists take their content from.

use foliarch_core::sheet::{
    Cell, CellFormat, CellValue, MAX_COLUMNS, MAX_ROWS, Sheet, column_name,
};
use roxmltree::Node;

use crate::formula;
use crate::page::repeated;
use crate::sheet::date;
use crate::xml::{child, get, local, number};

/// Cells that are read for one reference.
const MAX_CELLS: usize = 100_000;
/// Name of the table in which a chart keeps a copy of its data.
const OWN_TABLE: &str = "local-table";

/// Content of a cell.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Point {
    Empty,
    Number(f64),
    Text(String),
}

/// Content of the cells of a reference.
#[derive(Debug, Default)]
pub(crate) struct Data {
    /// Cells row by row.
    pub points: Vec<Point>,
    /// Number of columns of the first area.
    pub width: usize,
    /// Number format of the first cell with content.
    pub format: Option<String>,
    /// What LibreOffice calls a row or column without a heading.
    pub usual_name: String,
}

impl Data {
    pub fn numbers(&self) -> Vec<Option<f64>> {
        let number = |point: &Point| match point {
            Point::Number(value) => Some(*value),
            _ => None,
        };
        self.points.iter().map(number).collect()
    }

    /// The texts of all cells, with spaces between them.
    pub fn text(&self) -> String {
        let texts = self.points.iter().filter_map(|point| match point {
            Point::Empty => None,
            Point::Number(value) => Some(value.to_string()),
            Point::Text(text) => Some(text.clone()),
        });
        texts.collect::<Vec<_>>().join(" ")
    }
}

/// The cells of a document.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub sheets: &'a [Sheet],
    pub formats: &'a [CellFormat],
}

impl Source<'_> {
    /// The cells of a list of areas such as `Sheet1.A1:Sheet1.A5`, only visible
    /// ones if asked to. Areas without a sheet are in the one with the index
    /// `here`.
    pub fn read(&self, areas: &str, here: usize, visible_only: bool) -> Option<Data> {
        let mut out = Data::default();
        for text in formula::list(areas) {
            let (name, area) = formula::area(text)?;
            let sheet = match name {
                Some(name) => {
                    let mut all = self.sheets.iter();
                    all.find(|sheet| sheet.name == name)?
                }
                None => self.sheets.get(here)?,
            };
            // Nobody means all cells of a whole column or row.
            let last = sheet.cells.last_key_value().map_or(0, |((row, _), _)| *row);
            let bottom = match area.bottom {
                bottom if bottom == MAX_ROWS - 1 => last.max(area.top),
                bottom => bottom,
            };
            let right = match area.right {
                right if right == MAX_COLUMNS - 1 => {
                    let cells = sheet.cells.range((area.top, 0)..=(bottom, MAX_COLUMNS));
                    let last = cells.map(|((_, column), _)| *column).max();
                    last.unwrap_or(0).max(area.left)
                }
                right => right,
            };
            if out.usual_name.is_empty() {
                out.usual_name = match area.left == right || area.top != bottom {
                    true => format!("Column {}", column_name(area.left)),
                    false => format!("Row {}", area.top + 1),
                };
            }
            let is_hidden = |column: u32| {
                let mut spans = sheet.columns.iter();
                spans.any(|span| span.hidden && (span.first..=span.last).contains(&column))
            };
            let columns = area.left..=right;
            let columns = columns.filter(|column| !visible_only || !is_hidden(*column));
            let columns: Vec<_> = columns.collect();
            if out.width == 0 {
                out.width = columns.len();
            }
            for row in area.top..=bottom {
                let own = sheet.rows.get(&row).unwrap_or(&sheet.default_row);
                if visible_only && own.hidden {
                    continue;
                }
                for column in &columns {
                    if out.points.len() >= MAX_CELLS {
                        return Some(out);
                    }
                    let cell = sheet.cells.get(&(row, *column));
                    out.points.push(cell.map_or(Point::Empty, point));
                    if let Some(cell) = cell.filter(|cell| !cell.value.is_empty())
                        && out.format.is_none()
                    {
                        let format = self.formats.get(cell.format);
                        out.format = format.map(|format| format.number.to_string());
                    }
                }
            }
        }
        Some(out)
    }
}

fn point(cell: &Cell) -> Point {
    match &cell.value {
        CellValue::Empty | CellValue::Error(_) => Point::Empty,
        CellValue::Number(value) => Point::Number(*value),
        CellValue::Bool(value) => Point::Number(f64::from(*value)),
        CellValue::Text(text) => Point::Text(text.to_string()),
        CellValue::Rich(runs) => Point::Text(runs.iter().map(|(_, text)| text.as_str()).collect()),
    }
}

/// The copy of its data that a chart keeps. Its first row has the names of the
/// series, and its first column those of the categories.
#[derive(Debug, Default)]
pub(crate) struct OwnTable {
    rows: Vec<Vec<Point>>,
}

impl OwnTable {
    pub fn read(chart: Node) -> Self {
        let mut out = Self::default();
        if let Some(table) = child(chart, "table:table") {
            out.collect(table, &mut 0);
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn collect(&mut self, n: Node, count: &mut usize) {
        for n in n.children() {
            match local(n, "table") {
                "table-header-rows" | "table-rows" => self.collect(n, count),
                "table-row" if *count < MAX_CELLS => {
                    let mut row = Vec::new();
                    for n in n.children() {
                        if !matches!(local(n, "table"), "table-cell" | "covered-table-cell") {
                            continue;
                        }
                        let day = get(n, "office:date-value").and_then(date);
                        let point = match number::<f64>(n, "office:value").or(day) {
                            Some(value) if value.is_finite() => Point::Number(value),
                            Some(_) => Point::Empty,
                            None => {
                                let text = n.descendants().filter(Node::is_text);
                                let text: String = text.filter_map(|n| n.text()).collect();
                                match text.trim() {
                                    "" => Point::Empty,
                                    text => Point::Text(text.to_owned()),
                                }
                            }
                        };
                        let times = repeated(n, "table:number-columns-repeated", 1000) as usize;
                        let times = times.min(MAX_CELLS - *count);
                        *count += times;
                        row.extend(std::iter::repeat_n(point, times));
                    }
                    self.rows.push(row);
                }
                _ => {}
            }
        }
    }

    /// The cells of areas in this table; `None` for areas in others.
    pub fn area(&self, areas: &str) -> Option<Data> {
        let mut out = Data::default();
        for text in formula::list(areas) {
            let (name, area) = formula::area(text)?;
            if name.as_deref() != Some(OWN_TABLE) {
                return None;
            }
            out.width = out.width.max((area.right - area.left + 1) as usize);
            let rows = self.rows.iter().take(area.bottom as usize + 1);
            for row in rows.skip(area.top as usize) {
                let cells = row.iter().take(area.right as usize + 1);
                out.points.extend(cells.skip(area.left as usize).cloned());
            }
        }
        Some(out)
    }

    /// A column without its first cell, and that cell.
    pub fn column(&self, index: usize) -> Option<(Point, Data)> {
        let mut cells = self.rows.iter().map(|row| row.get(index).cloned());
        let name = cells.next()??;
        let points: Vec<_> = cells.map(|cell| cell.unwrap_or(Point::Empty)).collect();
        let data = Data {
            points,
            width: 1,
            ..Default::default()
        };
        Some((name, data))
    }
}

/// The value of an attribute with a list of areas.
pub(crate) fn areas<'x>(n: Node<'x, '_>, name: &str) -> Option<&'x str> {
    get(n, name).filter(|areas| !areas.trim().is_empty())
}
