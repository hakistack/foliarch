//! Calculates cells for which a document stores no result.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::sheet::{CellRange, Workbook};

use crate::matrix::MAX_TEXTS;
use crate::{Calculator, Formula, Place, Unsupported, Value};

/// Position of a sheet, row and column.
pub type Key = (usize, u32, u32);

/// A formula without a stored result.
#[derive(Clone, Debug)]
pub struct Missing {
    /// Position of the sheet, and the cell.
    pub cell: Key,
    /// The formula without the equals sign before it.
    pub text: Arc<str>,
    /// Row and column of the cell that the formula was written for, by which
    /// its relative references move.
    pub origin: [u32; 2],
    /// The cells that share the result of an array formula. All of them must
    /// exist on the sheet.
    pub area: Option<CellRange>,
}

/// Formulas that can wait for others. Hostile workbooks have more.
const MAX_WAITING: usize = 4_000_000;

/// Bytes of the formulas that are kept after they have been read. They take a
/// hundred times as much memory.
const MAX_READ: usize = 1_000_000;

/// Calculates formulas, in the order in which they need each other. Those that
/// share a result give one value for each of their cells that has none.
pub fn calculate(
    book: &Workbook,
    formulas: &[Missing],
) -> BTreeMap<Key, Result<Value, Unsupported>> {
    let Some(first) = book.sheets.first() else {
        return BTreeMap::new();
    };
    let mut calculator = Calculator::new(book, first);
    for (index, formula) in formulas.iter().enumerate() {
        for key in cells(formula) {
            let own = book.sheets[key.0].cells.get(&(key.1, key.2));
            if own.is_none_or(|cell| cell.value == Default::default()) {
                calculator.pending.insert(key, index);
            }
        }
    }
    let mut read: HashMap<Arc<str>, Result<Rc<Formula>, Unsupported>> = HashMap::new();
    let (mut length_read, mut length_made) = (0, 0);
    let mut is_started = vec![false; formulas.len()];
    let mut is_done = vec![false; formulas.len()];
    for index in 0..formulas.len() {
        // A stack of its own, because chains can be as long as a sheet.
        let mut waiting = vec![index];
        while let Some(index) = waiting.last().copied() {
            if is_done[index] {
                waiting.pop();
                continue;
            }
            is_started[index] = true;
            let own = &formulas[index];
            let formula = read.get(&own.text).cloned().unwrap_or_else(|| {
                let formula = Formula::parse(&own.text).map(Rc::new);
                length_read += own.text.len();
                if length_read < MAX_READ {
                    read.insert(own.text.clone(), formula.clone());
                }
                formula
            });
            let mut result = formula.and_then(|formula| calculator.cell_result(&formula, own));
            let needed = std::mem::take(&mut calculator.missing);
            if result.is_err() && !needed.is_empty() {
                let needed = needed.into_iter().map(|key| calculator.pending[&key]);
                let needed: Vec<_> = needed.filter(|other| !is_done[*other]).collect();
                // Whatever has started and is not done waits for this one.
                if needed.iter().any(|other| is_started[*other]) {
                    result = Err(Unsupported("a formula that needs its own result".into()));
                } else if waiting.len() + needed.len() > MAX_WAITING {
                    result = Err(Unsupported("too many cells".into()));
                } else {
                    waiting.extend(needed);
                    continue;
                }
            }
            if let Ok(values) = &result {
                let texts = values.values.iter().map(|value| match value {
                    Value::Text(text) => text.len(),
                    _ => 0,
                });
                length_made += texts.sum::<usize>();
                if length_made > MAX_TEXTS {
                    result = Err(Unsupported("very long texts".into()));
                }
            }
            for key in cells(own) {
                if calculator.pending.get(&key) != Some(&index) {
                    continue;
                }
                let value = match (&result, own.area) {
                    (Err(reason), _) => Err(reason.clone()),
                    (Ok(values), None) => Ok(values.at(0, 0)),
                    (Ok(values), Some(area)) => {
                        Ok(values.at((key.1 - area.top) as usize, (key.2 - area.left) as usize))
                    }
                };
                // A formula never results in nothing.
                let value = value.map(|value| match value {
                    Value::Blank => Value::Number(0.0),
                    value => value,
                });
                calculator.results.insert(key, value);
            }
            is_done[index] = true;
            waiting.pop();
        }
    }
    calculator.results.into_iter().collect()
}

fn cells(formula: &Missing) -> impl Iterator<Item = Key> + use<> {
    let (sheet, row, column) = formula.cell;
    let area = formula.area.unwrap_or(CellRange {
        left: column,
        top: row,
        right: column,
        bottom: row,
    });
    let rows = area.top..=area.bottom;
    rows.flat_map(move |row| (area.left..=area.right).map(move |column| (sheet, row, column)))
}

impl Calculator<'_> {
    fn cell_result(
        &mut self,
        formula: &Formula,
        own: &Missing,
    ) -> Result<crate::matrix::Matrix, Unsupported> {
        self.current = own.cell.0;
        let place = Place {
            origin: own.origin,
            at: [own.cell.1, own.cell.2],
        };
        match own.area {
            Some(_) => self.with_arrays(|own| own.matrix(&formula.0, place)),
            None => Ok(self.value(&formula.0, place)?.into()),
        }
    }
}
