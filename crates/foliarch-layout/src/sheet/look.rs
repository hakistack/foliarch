//! What cells look like with the styles of tables and the conditions that
//! their content meets.
//!
//! Limits, scales, bars and pictures follow
//! `sc/source/core/data/colorscale.cxx` in LibreOffice (MPL-2.0). Which of
//! several conditions wins follows Excel: every property comes from the most
//! important condition that has it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Deref;
use std::rc::Rc;

use foliarch_calc::{Calculator, Formula, Place, Unsupported, Value};
use foliarch_core::sheet::{
    BarAxis, CellFormat, CellRange, Comparison, Condition, DataBar, FormatChange, Icon, IconRule,
    Limit, PivotTable, Rule, Sheet, Table, TablePart, Test, Workbook,
};
use foliarch_core::word::{Rgb, RunProps};
use foliarch_core::{DiagnosticKind, Diagnostics};

/// Changed looks that are kept until others need the space.
const MAX_LOOKS: usize = 20_000;

/// A bar in a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Bar {
    /// Where bars start, as a share of the width.
    pub zero: f32,
    /// Length as a share of the space on its side, negative to the left.
    pub length: f32,
    pub color: Rgb,
    pub axis_color: Rgb,
    pub fades: bool,
}

/// The look of a cell that differs from its format.
#[derive(Debug, Default)]
pub(super) struct Look {
    format: CellFormat,
    /// Changes of the font that also cover parts of the text with a format of
    /// their own.
    pub font: Option<RunProps>,
    pub bar: Option<Bar>,
    pub icon: Option<Icon>,
    /// Whether a bar or a picture stands for the value.
    pub hides_value: bool,
}

/// The format of a cell on the page.
pub(super) enum Shown<'b> {
    Plain(&'b CellFormat),
    Changed(Rc<Look>),
}

impl Deref for Shown<'_> {
    type Target = CellFormat;

    fn deref(&self) -> &CellFormat {
        match self {
            Self::Plain(format) => format,
            Self::Changed(look) => &look.format,
        }
    }
}

impl Shown<'_> {
    /// What the cell shows besides its format.
    pub fn look(&self) -> Option<&Look> {
        match self {
            Self::Plain(_) => None,
            Self::Changed(look) => Some(look),
        }
    }
}

/// The numbers and texts in the cells of a condition.
struct Content {
    /// In ascending order.
    numbers: Vec<f64>,
    sum: f64,
    /// How often each value occurs, in lower case.
    counts: HashMap<String, u32>,
}

/// Changes the look of the cells of a sheet.
pub(super) struct Looks<'b> {
    book: &'b Workbook,
    sheet: &'b Sheet,
    /// Hidden rows in order, which do not count in stripes.
    hidden: Vec<u32>,
    state: RefCell<State<'b>>,
}

struct State<'b> {
    calculator: Calculator<'b>,
    /// Formulas of the conditions that have been read.
    formulas: HashMap<&'b str, Result<Rc<Formula>, Unsupported>>,
    /// Content by the position of the condition.
    content: HashMap<usize, Rc<Content>>,
    looks: HashMap<(u32, u32), Option<Rc<Look>>>,
    /// The last row with a cell that was asked for, and the conditions with
    /// cells in it.
    row: Option<(u32, Rc<Vec<usize>>)>,
    diagnostics: Diagnostics,
}

impl<'b> Looks<'b> {
    pub fn new(book: &'b Workbook, sheet: &'b Sheet) -> Self {
        let hidden = sheet.rows.iter().filter(|(_, row)| row.hidden);
        Self {
            book,
            sheet,
            hidden: hidden.map(|(index, _)| *index).collect(),
            state: RefCell::new(State {
                calculator: Calculator::new(book, sheet),
                formulas: HashMap::new(),
                content: HashMap::new(),
                looks: HashMap::new(),
                row: None,
                diagnostics: Diagnostics::default(),
            }),
        }
    }

    /// Conditions that could not be evaluated.
    pub fn take_diagnostics(&self) -> Diagnostics {
        std::mem::take(&mut self.state.borrow_mut().diagnostics)
    }

    /// How a cell with a format looks.
    pub fn show(&self, row: u32, column: u32, format: &'b CellFormat) -> Shown<'b> {
        let sheet = self.sheet;
        if sheet.tables.is_empty() && sheet.pivots.is_empty() && sheet.conditions.is_empty() {
            return Shown::Plain(format);
        }
        let state = &mut *self.state.borrow_mut();
        if state.looks.len() >= MAX_LOOKS {
            state.looks.clear();
        }
        let known = state.looks.get(&(row, column)).cloned();
        let look = known.unwrap_or_else(|| {
            let look = self.look(state, row, column, format).map(Rc::new);
            state.looks.insert((row, column), look.clone());
            look
        });
        look.map_or(Shown::Plain(format), Shown::Changed)
    }

    fn look(
        &self,
        state: &mut State<'b>,
        row: u32,
        column: u32,
        format: &CellFormat,
    ) -> Option<Look> {
        let mut out: Option<Look> = None;
        let mut tables = self.sheet.tables.iter().rev();
        let table = tables.find(|table| table.range.contains(row, column));
        let mut change = table.map(|table| self.in_table(table, row, column));
        for pivot in &self.sheet.pivots {
            if pivot.range.contains(row, column) {
                in_pivot(pivot, row, column, change.get_or_insert_default());
            }
        }
        if let Some(change) = change {
            out = Some(Look {
                format: under(&change, format, &self.book.default_font),
                ..Default::default()
            });
        }
        let known = state.row.as_ref().filter(|(own, _)| *own == row);
        let active = match known {
            Some((_, active)) => active.clone(),
            None => {
                let in_row = |condition: &Condition| {
                    let mut ranges = condition.ranges.iter();
                    ranges.any(|range| (range.top..=range.bottom).contains(&row))
                };
                let all = self.sheet.conditions.iter().enumerate();
                let active = all.filter(|(_, own)| in_row(own)).map(|(i, _)| i);
                let active: Rc<Vec<usize>> = Rc::new(active.collect());
                state.row = Some((row, active.clone()));
                active
            }
        };
        let mut change = FormatChange::default();
        let mut has_change = false;
        for index in active.iter() {
            let condition = &self.sheet.conditions[*index];
            if !condition.ranges.iter().any(|r| r.contains(row, column)) {
                continue;
            }
            let test = Tested {
                looks: self,
                index: *index,
                condition,
                at: [row, column],
            };
            let is_met = match test.apply(state, &mut change, &mut out, format) {
                Ok(is_met) => is_met,
                Err(Unsupported(reason)) => {
                    state.diagnostics.report(
                        DiagnosticKind::Unsupported,
                        "xlsx.conditional-format",
                        format!("a conditional format was left out because of {reason}"),
                    );
                    false
                }
            };
            has_change |= is_met;
            if is_met && condition.stops {
                break;
            }
        }
        if has_change {
            let look = out.get_or_insert_with(|| Look {
                format: format.clone(),
                ..Default::default()
            });
            over(&change, &mut look.format);
            look.font = Some(change.font);
        }
        out
    }

    /// Everything that a table style changes in a cell.
    fn in_table(&self, table: &Table, row: u32, column: u32) -> FormatChange {
        let range = &table.range;
        let has = |part| table.shown.contains(&part);
        let mut data = *range;
        if has(TablePart::HeaderRow) {
            data.top += 1;
        }
        if has(TablePart::TotalRow) {
            data.bottom = data.bottom.saturating_sub(1);
        }
        let style = &table.style;
        // The stripe of a row or column, counted from the first one.
        let stripe = |index: u32, sizes: [u32; 2]| {
            let place = index % (sizes[0] + sizes[1]);
            match place < sizes[0] {
                true => (0, place, sizes[0]),
                false => (1, place - sizes[0], sizes[1]),
            }
        };
        let mut out = FormatChange::default();
        for (part, change) in &style.parts {
            if !has(*part) {
                continue;
            }
            use TablePart::*;
            let whole_row = |row: u32| CellRange {
                top: row,
                bottom: row,
                ..*range
            };
            let whole_column = |column: u32| CellRange {
                left: column,
                right: column,
                ..*range
            };
            let single = |row: u32, column: u32| CellRange {
                left: column,
                right: column,
                top: row,
                bottom: row,
            };
            let area = match part {
                Whole => *range,
                HeaderRow => whole_row(range.top),
                TotalRow => whole_row(range.bottom),
                FirstColumn => whole_column(range.left),
                LastColumn => whole_column(range.right),
                FirstHeaderCell => single(range.top, range.left),
                LastHeaderCell => single(range.top, range.right),
                _ if !data.contains(row, column) => continue,
                FirstRowStripe | SecondRowStripe => {
                    let before = self.hidden.partition_point(|hidden| *hidden < row)
                        - self.hidden.partition_point(|hidden| *hidden < data.top);
                    let index = (row - data.top).saturating_sub(before as u32);
                    let (kind, place, size) = stripe(index, style.row_stripes);
                    if (kind == 0) != (*part == FirstRowStripe) {
                        continue;
                    }
                    CellRange {
                        top: row.saturating_sub(place),
                        bottom: row + (size - 1 - place),
                        ..data
                    }
                }
                FirstColumnStripe | SecondColumnStripe => {
                    let (kind, place, size) = stripe(column - data.left, style.column_stripes);
                    if (kind == 0) != (*part == FirstColumnStripe) {
                        continue;
                    }
                    CellRange {
                        left: column - place,
                        right: (column + (size - 1 - place)).min(data.right),
                        ..data
                    }
                }
            };
            if !area.contains(row, column) {
                continue;
            }
            cover(&mut out, change, &area, row, column);
        }
        out
    }
}

/// Adds everything that a style changes in a cell of a pivot table.
fn in_pivot(pivot: &PivotTable, row: u32, column: u32, out: &mut FormatChange) {
    for part in &pivot.parts {
        if let Some(area) = part.area(row, column) {
            cover(out, &part.change, area, row, column);
        }
    }
}

/// Puts the changes of an area on top of others in one of its cells.
fn cover(out: &mut FormatChange, change: &FormatChange, area: &CellRange, row: u32, column: u32) {
    out.font.overlay(&change.font);
    out.fill = change.fill.or(out.fill);
    let [between_columns, between_rows] = change.inner;
    let sides = [
        (column == area.left, between_columns),
        (row == area.top, between_rows),
        (column == area.right, between_columns),
        (row == area.bottom, between_rows),
    ];
    for (side, (is_edge, inner)) in sides.into_iter().enumerate() {
        let own = if is_edge { change.borders[side] } else { inner };
        out.borders[side] = own.or(out.borders[side]);
    }
}

/// A format on top of the changes of a table. What a font shares with cells
/// without a format does not count as its own.
fn under(change: &FormatChange, format: &CellFormat, usual: &RunProps) -> CellFormat {
    let mut out = format.clone();
    out.fill = format.fill.or(change.fill);
    for (own, other) in out.borders.iter_mut().zip(change.borders) {
        *own = own.or(other);
    }
    let (font, own) = (&change.font, &mut out.font);
    let is_set = |flag: Option<bool>| flag.unwrap_or(false);
    if own.color == usual.color {
        own.color = font.color.or(own.color);
    }
    if is_set(own.bold) == is_set(usual.bold) {
        own.bold = font.bold.or(own.bold);
        own.bold_complex = own.bold;
    }
    if is_set(own.italic) == is_set(usual.italic) {
        own.italic = font.italic.or(own.italic);
        own.italic_complex = own.italic;
    }
    if own.underline == usual.underline {
        own.underline = font.underline.or(own.underline);
    }
    if is_set(own.strike) == is_set(usual.strike) {
        own.strike = font.strike.or(own.strike);
    }
    out
}

/// Puts the changes of conditions on top of a format.
fn over(change: &FormatChange, format: &mut CellFormat) {
    format.font.overlay(&change.font);
    format.fill = change.fill.or(format.fill);
    if let Some(number) = &change.number {
        format.number.clone_from(number);
    }
    for (own, other) in format.borders.iter_mut().zip(change.borders) {
        *own = other.or(*own);
    }
}

/// A condition for one of its cells.
struct Tested<'c, 'b> {
    looks: &'c Looks<'b>,
    index: usize,
    condition: &'b Condition,
    at: [u32; 2],
}

impl<'b> Tested<'_, 'b> {
    /// Adds the effect of a condition to that of more important ones, and says
    /// whether it is met.
    fn apply(
        &self,
        state: &mut State<'b>,
        change: &mut FormatChange,
        out: &mut Option<Look>,
        format: &CellFormat,
    ) -> Result<bool, Unsupported> {
        let [row, column] = self.at;
        let cell = self.looks.sheet.cells.get(&(row, column));
        let (test, own) = match &self.condition.rule {
            Rule::Format(test, own) => (test, own),
            rule => {
                // The others only show numbers.
                let Value::Number(value) = Value::of(cell)? else {
                    return Ok(false);
                };
                let look = || Look {
                    format: format.clone(),
                    ..Default::default()
                };
                match rule {
                    Rule::Scale(stops) => {
                        let fill = self.color(state, stops, value)?;
                        change.fill = change.fill.or(fill);
                        return Ok(fill.is_some());
                    }
                    Rule::Bar(bar) => {
                        let shown = self.bar(state, bar, value)?;
                        let look = out.get_or_insert_with(look);
                        look.bar = look.bar.or(Some(shown));
                        look.hides_value |= !bar.shows_value;
                    }
                    Rule::Icons(rule) => {
                        let shown = self.icon(state, rule, value)?;
                        let look = out.get_or_insert_with(look);
                        look.icon = look.icon.or(shown);
                        look.hides_value |= !rule.shows_value;
                    }
                    Rule::Format(..) => {}
                }
                return Ok(true);
            }
        };
        let value = self.compared(Value::of(cell)?);
        if !self.is_met(state, test, &value)? {
            return Ok(false);
        }
        let mut font = own.font.clone();
        font.overlay(&change.font);
        change.font = font;
        change.fill = change.fill.or(own.fill);
        change.number = change.number.take().or_else(|| own.number.clone());
        for (side, other) in change.borders.iter_mut().zip(own.borders) {
            *side = side.or(other);
        }
        Ok(true)
    }

    /// A value as conditions of the workbook compare it.
    fn compared(&self, value: Value) -> Value {
        match value {
            Value::Bool(value) if self.looks.book.truth_is_number => {
                Value::Number(f64::from(u8::from(value)))
            }
            value => value,
        }
    }

    fn evaluate(&self, state: &mut State<'b>, text: &'b str) -> Result<Value, Unsupported> {
        let formula = state
            .formulas
            .entry(text)
            .or_insert_with(|| Formula::parse(text).map(Rc::new));
        let formula = formula.clone()?;
        let ranges = &self.condition.ranges;
        let place = Place {
            origin: self.condition.origin.unwrap_or([
                ranges.iter().map(|range| range.top).min().unwrap_or(0),
                ranges.iter().map(|range| range.left).min().unwrap_or(0),
            ]),
            at: self.at,
        };
        let value = state.calculator.evaluate(&formula, place)?;
        Ok(self.compared(value))
    }

    fn is_met(
        &self,
        state: &mut State<'b>,
        test: &'b Test,
        value: &Value,
    ) -> Result<bool, Unsupported> {
        // A comparison with an error fails.
        Ok(match test {
            Test::Compare(comparison, formula) => {
                let limit = self.evaluate(state, formula)?;
                value.is(*comparison, &limit).unwrap_or(false)
            }
            Test::Between(is_inside, formulas) => {
                let a = self.evaluate(state, &formulas[0])?;
                let b = self.evaluate(state, &formulas[1])?;
                let between = |a: &Value, b: &Value| {
                    Ok::<_, Value>(
                        value.is(Comparison::GreaterOrEqual, a)?
                            && value.is(Comparison::LessOrEqual, b)?,
                    )
                };
                match (between(&a, &b), between(&b, &a)) {
                    (Ok(a), Ok(b)) => (a || b) == *is_inside,
                    _ => false,
                }
            }
            Test::Formula(formula) => {
                let result = self.evaluate(state, formula)?;
                result.truth().unwrap_or(false)
            }
            Test::Duplicate(is_wanted) => {
                let Ok(text) = value.text() else {
                    return Ok(false);
                };
                if *value == Value::Blank {
                    return Ok(false);
                }
                let content = self.content(state)?;
                let count = content.counts.get(&text.to_lowercase());
                (count.is_some_and(|count| *count > 1)) == *is_wanted
            }
            Test::Rank {
                count,
                percent,
                lowest,
            } => {
                let Value::Number(value) = value else {
                    return Ok(false);
                };
                let content = self.content(state)?;
                let numbers = &content.numbers;
                let count = match percent {
                    true => (numbers.len() * (*count).min(100) as usize / 100).max(1),
                    false => *count as usize,
                };
                match count.min(numbers.len()).checked_sub(1) {
                    None => false,
                    Some(last) if *lowest => *value <= numbers[last],
                    Some(last) => *value >= numbers[numbers.len() - 1 - last],
                }
            }
            Test::Average(comparison) => {
                if !matches!(value, Value::Number(_)) {
                    return Ok(false);
                }
                let content = self.content(state)?;
                let average = content.sum / content.numbers.len().max(1) as f64;
                let average = Value::Number(average);
                value.is(*comparison, &average).unwrap_or(false)
            }
        })
    }

    /// What is in the cells of the condition.
    fn content(&self, state: &mut State<'b>) -> Result<Rc<Content>, Unsupported> {
        if let Some(content) = state.content.get(&self.index) {
            return Ok(content.clone());
        }
        let mut out = Content {
            numbers: Vec::new(),
            sum: 0.0,
            counts: HashMap::new(),
        };
        let cells = &self.looks.sheet.cells;
        let ranges = &self.condition.ranges;
        for range in ranges.iter() {
            let rows = cells.range((range.top, 0)..=(range.bottom, u32::MAX));
            for ((row, column), cell) in rows {
                if !range.contains(*row, *column) {
                    continue;
                }
                let value = Value::of(Some(cell))?;
                if let Value::Number(number) = value {
                    out.numbers.push(number);
                    out.sum += number;
                }
                if value != Value::Blank
                    && let Ok(text) = value.text()
                {
                    *out.counts.entry(text.to_lowercase()).or_default() += 1;
                }
            }
        }
        out.numbers.sort_by(f64::total_cmp);
        let out = Rc::new(out);
        state.content.insert(self.index, out.clone());
        Ok(out)
    }

    /// The number that a limit stands for, unless there are no numbers.
    fn limit(&self, state: &mut State<'b>, limit: &'b Limit) -> Result<Option<f64>, Unsupported> {
        if let Limit::Formula(formula) = limit {
            let value = self.evaluate(state, formula)?;
            return Ok(match value {
                Value::Number(value) => Some(value),
                _ => None,
            });
        }
        let content = self.content(state)?;
        let numbers = &content.numbers;
        let (Some(low), Some(high)) = (numbers.first(), numbers.last()) else {
            return Ok(None);
        };
        // The difference of two numbers can be too large for a number.
        let between = |low: f64, high: f64, share: f64| low * (1.0 - share) + high * share;
        let out = match limit {
            Limit::Lowest(true) => low.min(0.0),
            Limit::Highest(true) => high.max(0.0),
            Limit::Highest(false) => *high,
            Limit::Percent(share) => between(*low, *high, share / 100.0),
            Limit::Percentile(share) => {
                let place = (share / 100.0).clamp(0.0, 1.0) * (numbers.len() - 1) as f64;
                let index = place.floor() as usize;
                let next = numbers.get(index + 1).unwrap_or(high);
                between(numbers[index], *next, place.fract())
            }
            _ => *low,
        };
        Ok(Some(out).filter(|out| out.is_finite()))
    }

    fn color(
        &self,
        state: &mut State<'b>,
        stops: &'b [(Limit, Rgb)],
        value: f64,
    ) -> Result<Option<Rgb>, Unsupported> {
        let mut known: Vec<(f64, Rgb)> = Vec::new();
        for (limit, color) in stops {
            let Some(limit) = self.limit(state, limit)? else {
                return Ok(None);
            };
            known.push((limit, *color));
        }
        let mut pairs = known.windows(2);
        let last = known.len() - 2;
        let found = pairs.position(|pair| value <= pair[1].0).unwrap_or(last);
        // Where all limits up to the last one are equal, the end counts.
        let is_end = known.len() > 2 && known[last + 1].0 == value;
        let (low, high) = match is_end {
            true => (known[last], known[last + 1]),
            false => (known[found], known[found + 1]),
        };
        let share = match high.0 - low.0 {
            _ if is_end || value > high.0 => 1.0,
            _ if value <= low.0 => 0.0,
            length => (value - low.0) / length,
        };
        let part = |a: u8, b: u8| {
            let (a, b) = (f64::from(a), f64::from(b));
            (a + ((b - a) * share).trunc()) as u8
        };
        let (Rgb(r, g, b), Rgb(x, y, z)) = (low.1, high.1);
        Ok(Some(Rgb(part(r, x), part(g, y), part(b, z))))
    }

    fn bar(&self, state: &mut State<'b>, bar: &'b DataBar, value: f64) -> Result<Bar, Unsupported> {
        let low = self.limit(state, &bar.limits[0])?.unwrap_or(0.0);
        let high = self.limit(state, &bar.limits[1])?.unwrap_or(0.0);
        // Differences of a quarter of them are never too large.
        let [low, high, value] = [low, high, value].map(|own| own / 4.0);
        let [least, most] = bar.lengths.map(|length| length / 100.0);
        let share = |part: f64, all: f64| if all == 0.0 { 1.0 } else { part / all };
        let (zero, length) = match bar.axis {
            BarAxis::Edge => {
                let length = match value {
                    _ if value <= low => least,
                    _ if value >= high => most,
                    _ => least + share(value - low, high - low) * (most - least),
                };
                (0.0, length)
            }
            BarAxis::Zero => {
                let zero = match low < 0.0 {
                    true if high < 0.0 => 1.0,
                    true => share(-low, high - low),
                    false => 0.0,
                };
                let (from, to) = (low.max(0.0), high.min(0.0));
                let length = if value < 0.0 && low < 0.0 {
                    -share(value.max(low) - to, low - to)
                } else if value > high {
                    1.0
                } else if value <= low {
                    0.0
                } else {
                    share(value - from, high - from)
                };
                (zero, length)
            }
            BarAxis::Middle => {
                let all = low.abs().max(high.abs());
                (0.5, most * share(value.clamp(low.min(high), high), all))
            }
        };
        Ok(Bar {
            zero: zero as f32,
            length: length.clamp(-1.0, 1.0) as f32,
            color: bar.colors[usize::from(value < 0.0)],
            axis_color: bar.axis_color,
            fades: bar.fades,
        })
    }

    fn icon(
        &self,
        state: &mut State<'b>,
        rule: &'b IconRule,
        value: f64,
    ) -> Result<Option<Icon>, Unsupported> {
        let mut out = None;
        for (i, (limit, is_included, icon)) in rule.icons.iter().enumerate() {
            let limit = self.limit(state, limit)?;
            let is_met = limit.is_some_and(|limit| match is_included {
                true => value >= limit,
                false => value > limit,
            });
            // The lowest limit has no effect.
            if is_met || i == 0 {
                out = *icon;
            }
        }
        Ok(out)
    }
}
