//! Cells that charts take their data from.

use std::collections::HashMap;
use std::rc::Rc;

use crate::sheet::{Cell, CellRange, CellValue, MAX_COLUMNS, MAX_ROWS, Sheet, Table, TablePart};

use super::reference::{list, range};

/// Finds the cells of a reference, only visible ones if asked to. There are
/// none if the reference is of a kind that is not known.
pub type Cells = dyn Fn(&str, bool) -> Option<CellData>;

/// Content of the cells that a chart refers to.
#[derive(Debug)]
pub struct CellData {
    /// Cells row by row.
    pub points: Vec<Point>,
    /// Number formats of the cells as positions in [`Source::numbers`]; empty
    /// if the content is a copy that knows none.
    pub formats: Vec<usize>,
    /// Number of columns of the first area.
    pub width: usize,
    /// Number format of the first cell with content.
    pub format: Option<String>,
}

/// Content of a cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Point {
    /// Nothing.
    Empty,
    /// A number.
    Number(f64),
    /// Text.
    Text(String),
}

impl Point {
    /// The content as the entry of a list.
    pub fn into_text(self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Number(value) => value.to_string(),
            Self::Text(text) => text,
        }
    }
}

/// Cells that are read for one reference.
const MAX_CELLS: usize = 100_000;
/// Most areas that the names of a source stand for.
const MAX_AREAS: usize = 10_000;

/// The sheets of a workbook with what references to them need.
#[derive(Debug)]
pub struct Source {
    /// The sheets.
    pub sheets: Rc<Vec<Sheet>>,
    /// Number formats by the format of a cell.
    pub numbers: Vec<std::sync::Arc<str>>,
    /// Text of names in lower case, by the sheet that they belong to.
    pub names: HashMap<(Option<usize>, String), String>,
}

impl Source {
    /// The cells that a formula such as `Sheet1!$A$1:$A$5` refers to; `None` if
    /// it is of another kind, or if the document has no result for a cell.
    pub fn read(&self, formula: &str, visible_only: bool) -> Option<CellData> {
        let areas = self.areas(formula, 0)?;
        let mut out = CellData {
            points: Vec::new(),
            formats: Vec::new(),
            width: 0,
            format: None,
        };
        for (index, area) in areas {
            let sheet = &self.sheets[index];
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
            // Like Excel, leave out the total of a table below its values.
            let is_total = |table: &Table| {
                let has_total = table.shown.contains(&TablePart::TotalRow);
                has_total
                    && area.top < bottom
                    && table.range.bottom == bottom
                    && table.range.contains(bottom, area.left)
            };
            let end = bottom + 1 - u32::from(sheet.tables.iter().any(is_total));
            let hidden_column = |column: u32| {
                let mut spans = sheet.columns.iter();
                spans.any(|span| span.hidden && (span.first..=span.last).contains(&column))
            };
            let columns = area.left..=right;
            let columns: Vec<_> = columns
                .filter(|column| !visible_only || !hidden_column(*column))
                .collect();
            if out.width == 0 {
                out.width = columns.len();
            }
            for row in area.top..end {
                let own = sheet.rows.get(&row).unwrap_or(&sheet.default_row);
                if visible_only && own.hidden {
                    continue;
                }
                for column in &columns {
                    if out.points.len() >= MAX_CELLS {
                        return Some(out);
                    }
                    let cell = sheet.cells.get(&(row, *column));
                    out.points.push(point(cell)?);
                    out.formats.push(cell.map_or(0, |cell| cell.format));
                    if let Some(cell) = cell.filter(|cell| !cell.value.is_empty())
                        && out.format.is_none()
                    {
                        out.format = self.numbers.get(cell.format).map(|own| own.to_string());
                    }
                }
            }
        }
        Some(out)
    }

    /// The areas that a formula lists, with their sheets.
    fn areas(&self, formula: &str, depth: usize) -> Option<Vec<(usize, CellRange)>> {
        // Names can refer to each other in a circle.
        if depth > 8 {
            return None;
        }
        let formula = formula.trim().trim_start_matches('=');
        let inside = formula
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'));
        let mut out = Vec::new();
        for text in list(inside.unwrap_or(formula)) {
            let (sheet, own) = match text.rsplit_once('!') {
                Some((sheet, own)) => (Some(sheet.trim().trim_matches('\'')), own),
                None => (None, text),
            };
            // The workbook itself is number 0 among those that it refers to.
            let sheet = sheet.filter(|name| *name != "[0]");
            let index = match sheet {
                Some(name) => {
                    let name = name.replace("''", "'").to_lowercase();
                    let mut sheets = self.sheets.iter();
                    Some(sheets.position(|sheet| sheet.name.to_lowercase() == name)?)
                }
                None => None,
            };
            if let (Some(index), Some(area)) = (index, range(own)) {
                out.push((index, area));
                continue;
            }
            let name = own.trim().to_lowercase();
            let text = self.names.get(&(index, name.clone()));
            let text = text.or_else(|| self.names.get(&(None, name)))?;
            out.extend(self.areas(text, depth + 1)?);
            // Names that list each other multiply.
            if out.len() > MAX_AREAS {
                return None;
            }
        }
        Some(out)
    }
}

/// `None` for a formula without a result.
fn point(cell: Option<&Cell>) -> Option<Point> {
    let Some(cell) = cell else {
        return Some(Point::Empty);
    };
    Some(match &cell.value {
        CellValue::Empty if cell.formula.is_some() => return None,
        CellValue::Empty | CellValue::Error(_) => Point::Empty,
        CellValue::Number(value) => Point::Number(*value),
        CellValue::Bool(value) => Point::Number(f64::from(u8::from(*value))),
        CellValue::Text(text) => Point::Text(text.to_string()),
        CellValue::Rich(runs) => Point::Text(runs.iter().map(|(_, text)| text.as_str()).collect()),
    })
}
