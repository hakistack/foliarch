//! Reader for tables.
//!
//! Which part of a cell counts follows `ScXMLTableRowCellContext` in
//! LibreOffice's `sc/source/filter/xml/xmlcelli.cxx` (MPL-2.0).

use std::collections::BTreeMap;
use std::sync::Arc;

use foliarch_calc::Missing;
use foliarch_calc::value_format::is_general;
use foliarch_core::calendar::{EPOCH_1904, first_of_month};
use foliarch_core::sheet::{
    Cell, CellRange, CellValue, ColumnSpan, ColumnWidth, MAX_COLUMNS, MAX_ROWS, PrintSetup, Row,
    Sheet, Surroundings,
};
use foliarch_core::word::{Color, LinkTarget, Rgb, RunProps, Underline, UnderlinePattern};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result, Twips};
use roxmltree::Node;

use crate::cell::{Formats, Kind};
use crate::condition;
use crate::formula;
use crate::page::{self, is_left_out, is_shown, repeated};
use crate::style::Styles;
use crate::text::{Content, Facts, pieces};
use crate::xml::{child, get, is, is_true, length, local};

/// Last row whose height is measured again, as `ScXMLTableRowContext` in
/// `sc/source/filter/xml/xmlrowi.cxx` decides. Later ones keep what is stored.
const MEASURED_ROWS: u32 = 200;
/// Width of a column of a new sheet.
const COLUMN_WIDTH: Twips = Twips(1280);
/// Memory that a cell and a row take besides their text, for the limit.
const CELL_BYTES: u64 = 100;
const ROW_BYTES: u64 = 50;
/// Empty rows behind the content that are kept, as none after them can show.
const EMPTY_ROWS: u32 = 2000;
/// An empty cell that is repeated more often gives its style to its row.
const MANY_CELLS: u32 = 200;
/// Longest text in a cell in characters.
const MAX_TEXT: usize = 32_767;
/// Colour of links in cells.
const LINK: Rgb = Rgb(0, 0, 0x80);

/// Reads the tables of a document.
pub(crate) struct Reader<'s, 'd, 'x> {
    pub styles: &'s Styles<'d, 'x>,
    /// Styles of headers and footers.
    pub master_styles: &'s Styles<'d, 'x>,
    pub formats: Formats<'s, 'd, 'x>,
    pub font: RunProps,
    pub title: Option<String>,
    pub around: &'s Surroundings<'s>,
    pub date_1904: bool,
    /// Whether the document has conditions outside of styles, which then do
    /// not count.
    pub has_conditions: bool,
    pub limits: &'s Limits,
    pub memory: u64,
    pub diagnostics: Diagnostics,
}

/// A sheet with what is left to do.
pub(crate) struct Table<'d, 'x> {
    pub sheet: Sheet,
    /// Formulas without a stored result, as if the sheet were the first one.
    pub missing: Vec<Missing>,
    /// Drawings with the cell that they belong to.
    pub drawings: Vec<(Option<[u32; 2]>, Node<'d, 'x>)>,
    pub shows: page::Shows,
    /// Styles that columns give to their cells: first and last column.
    column_styles: Vec<(u32, u32, Option<&'d str>)>,
    /// Cells of styles with conditions.
    styled: BTreeMap<&'d str, Vec<CellRange>>,
}

/// Cells beside each other that are alike.
struct Cells {
    first: u32,
    last: u32,
    cell: Cell,
}

impl<'d, 'x: 'd> Reader<'_, 'd, 'x> {
    fn facts<'f>(&'f self, sheet: &'f str) -> Facts<'f> {
        Facts {
            sheet,
            slide: None,
            title: self.title.as_deref(),
            around: self.around,
        }
    }

    fn reserve(&mut self, bytes: u64) -> Result<()> {
        self.memory = self.memory.saturating_add(bytes);
        match self.memory > self.limits.max_expanded_bytes {
            true => Err(Error::LimitExceeded {
                limit: "max_expanded_bytes",
                max: self.limits.max_expanded_bytes,
            }),
            false => Ok(()),
        }
    }

    pub fn read(&mut self, table: Node<'d, 'x>) -> Result<Table<'d, 'x>> {
        let name = get(table, "table:name").unwrap_or_default().to_owned();
        let style = self.styles.chain("table", get(table, "table:style-name"));
        let property = |name| style.get("style:table-properties", name);
        let mut found = Diagnostics::default();
        let facts = self.facts(&name);
        let master = style.attribute("style:master-page-name");
        let page = page::read(master, self.master_styles, &self.font, &facts, &mut found);
        let is_hidden = !is_shown(property("table:display"));
        if !is_hidden {
            self.diagnostics.extend(found);
        }
        let mut print: PrintSetup = page.print;
        print.is_off = is_left_out(table);
        let areas = get(table, "table:print-ranges").unwrap_or_default();
        let areas = formula::list(areas).filter_map(|text| Some(formula::area(text)?.1));
        print.areas = areas.collect();
        let mut out = Table {
            sheet: Sheet {
                keeps_heights: true,
                merges_share_borders: true,
                name,
                hidden: is_hidden,
                rtl: property("style:writing-mode") == Some("rl-tb"),
                default_width: ColumnWidth::Length(COLUMN_WIDTH),
                print,
                ..Default::default()
            },
            missing: Vec::new(),
            drawings: Vec::new(),
            shows: page.shows_objects,
            column_styles: Vec::new(),
            styled: BTreeMap::new(),
        };
        let mut next = 0;
        self.columns(table, false, &mut next, &mut out);
        let mut rows = Vec::new();
        list_rows(table, false, &mut rows);
        self.rows(&rows, &mut out)?;
        out.sheet.separate_merges();
        out.sheet.conditions = match child(table, "loext:conditional-formats") {
            Some(n) => condition::listed(n, self.styles, &mut self.diagnostics),
            None => condition::of_styles(&out.styled, self.styles, &mut self.diagnostics),
        };
        for n in table.children().filter(|n| is(*n, "table:shapes")) {
            out.drawings
                .extend(n.children().filter(Node::is_element).map(|n| (None, n)));
        }
        Ok(out)
    }

    fn columns(
        &mut self,
        n: Node<'d, 'x>,
        is_header: bool,
        next: &mut u32,
        out: &mut Table<'d, 'x>,
    ) {
        for n in n.children() {
            match local(n, "table") {
                "table-column" if *next < MAX_COLUMNS => {
                    let first = *next;
                    let count = repeated(n, "table:number-columns-repeated", MAX_COLUMNS);
                    *next = (first + count).min(MAX_COLUMNS);
                    self.column(n, first, *next - 1, &mut out.sheet);
                    let style = get(n, "table:default-cell-style-name");
                    out.column_styles.push((first, *next - 1, style));
                    if is_header {
                        let print = &mut out.sheet.print;
                        let start = print.repeated_columns.map_or(first, |(start, _)| start);
                        print.repeated_columns = Some((start, *next - 1));
                    }
                }
                "table-columns" | "table-column-group" => self.columns(n, is_header, next, out),
                "table-header-columns" => self.columns(n, true, next, out),
                _ => {}
            }
        }
    }

    fn column(&mut self, n: Node<'d, 'x>, first: u32, last: u32, sheet: &mut Sheet) {
        const PROPERTIES: &str = "style:table-column-properties";
        let style = self
            .styles
            .chain("table-column", get(n, "table:style-name"));
        let width = style.get(PROPERTIES, "style:column-width").and_then(length);
        let name = get(n, "table:default-cell-style-name");
        let format = self.formats.find(name, Kind::Plain, &mut self.diagnostics);
        if style.get(PROPERTIES, "fo:break-before") == Some("page") {
            sheet
                .print
                .column_breaks
                .extend((first..=last).filter(|i| *i > 0));
        }
        let own = ColumnSpan {
            first,
            last,
            width: width.map(|width| ColumnWidth::Length(Twips(width.0.max(0)))),
            hidden: !matches!(get(n, "table:visibility"), None | Some("visible")),
            format,
        };
        match sheet.columns.last_mut() {
            Some(before)
                if (before.width, before.hidden, before.format)
                    == (own.width, own.hidden, own.format) =>
            {
                before.last = last;
            }
            _ => sheet.columns.push(own),
        }
    }

    fn rows(&mut self, rows: &[(Node<'d, 'x>, bool)], out: &mut Table<'d, 'x>) -> Result<()> {
        // Rows after the last one with content are not all needed.
        let has_content = |n: &Node<'d, 'x>| {
            let mut cells = n.children().filter(Node::is_element);
            cells.any(|n| n.has_children() || get(n, "office:value-type").is_some())
        };
        let used = rows.iter().rposition(|(n, _)| has_content(n));
        let used = used.map_or(0, |last| last + 1);
        let mut next = 0;
        for (i, (n, is_header)) in rows.iter().enumerate() {
            if next >= MAX_ROWS {
                break;
            }
            let count = repeated(*n, "table:number-rows-repeated", MAX_ROWS);
            let end = (next + count).min(MAX_ROWS);
            if *is_header {
                let print = &mut out.sheet.print;
                let start = print.repeated_rows.map_or(next, |(start, _)| start);
                print.repeated_rows = Some((start, end - 1));
            }
            let kept = match i < used {
                true => end,
                false => end.min(next + EMPTY_ROWS),
            };
            self.row(*n, next, kept - 1, out)?;
            next = end;
        }
        Ok(())
    }

    /// Reads a row that stands for all from the first to the last one.
    fn row(
        &mut self,
        n: Node<'d, 'x>,
        first: u32,
        last: u32,
        out: &mut Table<'d, 'x>,
    ) -> Result<()> {
        const PROPERTIES: &str = "style:table-row-properties";
        let style = self.styles.chain("table-row", get(n, "table:style-name"));
        let height = style.get(PROPERTIES, "style:row-height").and_then(length);
        let is_optimal = is_true(style.get(PROPERTIES, "style:use-optimal-row-height"));
        let visibility = get(n, "table:visibility").unwrap_or("visible");
        if visibility == "filter" {
            out.sheet.filters.push(CellRange {
                left: 0,
                top: first,
                right: MAX_COLUMNS - 1,
                bottom: last,
            });
        }
        if style.get(PROPERTIES, "fo:break-before") == Some("page") {
            let breaks = &mut out.sheet.print.row_breaks;
            breaks.extend((first..=last).filter(|i| *i > 0));
        }
        let usual = get(n, "table:default-cell-style-name");
        let mut row = Row {
            height: height.map(|height| Twips(height.0.max(0))),
            is_fixed: height.is_some() && (!is_optimal || last > MEASURED_ROWS),
            hidden: visibility != "visible",
            format: usual.map(|name| {
                self.formats
                    .find(Some(name), Kind::Plain, &mut self.diagnostics)
            }),
        };

        let mut all: Vec<Cells> = Vec::new();
        let mut next = 0;
        for n in n.children() {
            let is_covered = is(n, "table:covered-table-cell");
            if !is_covered && !is(n, "table:table-cell") {
                continue;
            }
            if next >= MAX_COLUMNS {
                break;
            }
            let count = repeated(n, "table:number-columns-repeated", MAX_COLUMNS);
            let end = (next + count).min(MAX_COLUMNS);
            self.cells(n, [first, last], [next, end - 1], usual, &mut all, out)?;
            next = end;
        }
        // Styles of long empty rows belong to the row.
        if let Some(rest) = all.last()
            && row.format.is_none()
            && rest.cell == plain(rest.cell.format)
            && rest.last - rest.first >= MANY_CELLS
            && usual_formats(&out.sheet, rest.first, rest.last)
                .any(|(.., format)| format != rest.cell.format)
        {
            row.format = Some(rest.cell.format);
        }
        let mut stored: Vec<(u32, Cell)> = Vec::new();
        for own in all {
            let is_empty = own.cell == plain(own.cell.format);
            for (from, to, format) in usual_formats(&out.sheet, own.first, own.last) {
                let format = row.format.unwrap_or(format);
                if is_empty && format == own.cell.format {
                    continue;
                }
                self.reserve(u64::from(to - from + 1) * CELL_BYTES)?;
                stored.extend((from..=to).map(|column| (column, own.cell.clone())));
            }
        }
        let more = u64::from(last - first);
        self.reserve(more * stored.len() as u64 * CELL_BYTES + (more + 1) * ROW_BYTES)?;
        for index in first..=last {
            out.sheet.rows.insert(index, row);
            let cells = stored.iter();
            let cells = cells.map(|(column, cell)| ((index, *column), cell.clone()));
            out.sheet.cells.extend(cells);
        }
        Ok(())
    }

    /// Reads a cell that stands for all in some rows and columns.
    fn cells(
        &mut self,
        n: Node<'d, 'x>,
        [top, bottom]: [u32; 2],
        [first, last]: [u32; 2],
        row_style: Option<&'d str>,
        all: &mut Vec<Cells>,
        out: &mut Table<'d, 'x>,
    ) -> Result<()> {
        let span = |name| repeated(n, name, MAX_ROWS);
        let area = |columns: u32, rows: u32| CellRange {
            left: first,
            top,
            right: (first + columns.min(MAX_COLUMNS)).min(MAX_COLUMNS) - 1,
            bottom: (top + rows).min(MAX_ROWS) - 1,
        };
        let merged = area(
            span("table:number-columns-spanned"),
            span("table:number-rows-spanned"),
        );
        if merged.right > merged.left || merged.bottom > merged.top {
            out.sheet.merges.push(merged);
        }
        for n in n.children().filter(Node::is_element) {
            match (local(n, "draw"), local(n, "office")) {
                // Their positions count from the first cell.
                ("", "annotation") if is_true(get(n, "office:display")) => {
                    out.drawings.push((None, n));
                }
                ("", _) => {}
                _ => out.drawings.push((Some([top, first]), n)),
            }
        }
        let content = self.content(n, &out.sheet.name)?;
        if let Some(uri) = content.link {
            let cells = CellRange {
                left: first,
                top,
                right: last,
                bottom,
            };
            let target = Arc::new(LinkTarget::Uri(uri.to_owned()));
            out.sheet.links.push((cells, target));
        }
        let name = get(n, "table:style-name").or(row_style);
        if !self.has_conditions {
            let next = out.column_styles.partition_point(|(_, to, _)| *to < first);
            let near = out.column_styles[next..].iter();
            for (from, to, usual) in near.take_while(|(from, ..)| *from <= last) {
                let (left, right) = (first.max(*from), last.min(*to));
                let Some(style) = name.or(*usual).filter(|_| left <= right) else {
                    continue;
                };
                if condition::has_any(self.styles, style) {
                    let cells = CellRange {
                        left,
                        top,
                        right,
                        bottom,
                    };
                    add_cells(out.styled.entry(style).or_default(), cells);
                }
            }
        }
        let formula = get(n, "table:formula");
        let mut column = first;
        while column <= last {
            // Without a style of its own, the cell has that of its column.
            let (end, format) = match name {
                Some(name) => {
                    let found = &mut self.diagnostics;
                    (last, self.formats.find(Some(name), content.kind, found))
                }
                None => {
                    let end = usual_formats(&out.sheet, column, last).next();
                    let (_, end, format) = end.unwrap_or((column, last, 0));
                    let format = match content.kind {
                        Kind::Plain => format,
                        kind => {
                            let all = &out.column_styles;
                            let next = all.partition_point(|(_, to, _)| *to < column);
                            let own = all.get(next).filter(|(from, ..)| *from <= column);
                            let name = own.and_then(|(.., name)| *name);
                            self.formats.find(name, kind, &mut self.diagnostics)
                        }
                    };
                    (end, format)
                }
            };
            let number = &self.formats.list[format].number;
            let shows_truth = self.formats.is_truth(format);
            let value = match &content.value {
                CellValue::Bool(value) if !shows_truth && !is_general(number) => {
                    CellValue::Number(f64::from(*value))
                }
                CellValue::Number(value) if shows_truth => CellValue::Bool(*value != 0.0),
                value => value.clone(),
            };
            all.push(Cells {
                first: column,
                last: end,
                cell: Cell {
                    value,
                    formula: formula.map(Into::into),
                    format,
                },
            });
            column = end + 1;
        }
        if let (Some(formula), true) = (formula, content.is_missing) {
            let own = area(
                span("table:number-matrix-columns-spanned"),
                span("table:number-matrix-rows-spanned"),
            );
            let is_array = get(n, "table:number-matrix-columns-spanned").is_some();
            match formula::translate(formula) {
                Some(text) => out.missing.push(Missing {
                    cell: (0, top, first),
                    text: text.into(),
                    origin: [top, first],
                    area: is_array.then_some(own),
                }),
                None if !out.sheet.hidden => {
                    uncalculated("a reference or a name in it", &mut self.diagnostics);
                }
                None => {}
            }
        }
        Ok(())
    }

    fn content(&mut self, n: Node<'d, 'x>, sheet: &str) -> Result<Read<'d>> {
        let mut out = Read {
            value: CellValue::Empty,
            kind: Kind::Plain,
            link: None,
            is_missing: false,
        };
        let has_formula = get(n, "table:formula").is_some_and(|formula| !formula.is_empty());
        let kind = get(n, "office:value-type");
        let number = |name| {
            let number = get(n, name)?.trim().parse::<f64>().ok();
            number.filter(|number| number.is_finite())
        };
        let is_error = get(n, "loext:value-type") == Some("error");
        let is_value = matches!(
            kind,
            Some("float" | "percentage" | "currency" | "date" | "time" | "boolean")
        );
        if is_value && !is_error && !has_formula {
            out.value = CellValue::Number(number("office:value").unwrap_or(0.0));
        } else {
            self.text(n, sheet, &mut out)?;
        }
        if is_error {
            out.kind = Kind::Error;
            let text = std::mem::take(&mut out.value);
            out.value = CellValue::Error(plain_text(&text));
            return Ok(out);
        }
        if !is_value {
            if let (Some(text), Some("string")) = (get(n, "office:string-value"), kind)
                && !text.is_empty()
            {
                out.value = CellValue::Text(self.cut(text).into());
                out.kind = Kind::Plain;
                if text.contains('\n') {
                    out.kind = Kind::Lines;
                }
            }
            if has_formula && out.value == CellValue::Empty {
                match kind {
                    Some(_) => out.value = CellValue::Text("".into()),
                    None => out.is_missing = true,
                }
            }
            return Ok(out);
        }
        // Formulas can result in an empty text, which counts as 0.
        let is_blank =
            has_formula && out.value == CellValue::Empty && n.children().any(|n| is(n, "text:p"));
        let value = number("office:value");
        let has_value = match kind {
            Some("date") => get(n, "office:date-value").is_some(),
            Some("time") => get(n, "office:time-value").is_some(),
            Some("boolean") => get(n, "office:boolean-value").is_some(),
            _ => value.is_some(),
        };
        let mut value = value.unwrap_or(0.0);
        out.kind = match kind {
            Some("percentage") => Kind::Percent,
            Some("date") => {
                let text = get(n, "office:date-value").unwrap_or_default();
                let epoch = if self.date_1904 { EPOCH_1904 } else { 0 };
                value = date(text).unwrap_or(0.0) - epoch as f64;
                match value.fract() == 0.0 {
                    true => Kind::Date,
                    false => Kind::Moment,
                }
            }
            Some("time") => {
                let text = get(n, "office:time-value").unwrap_or_default();
                value = duration(text).unwrap_or(0.0);
                Kind::Time
            }
            Some("boolean") => {
                let is_set = matches!(get(n, "office:boolean-value"), Some("true" | "1"));
                value = f64::from(is_set);
                Kind::Truth
            }
            _ => Kind::Plain,
        };
        (out.value, out.link) = match out.kind {
            _ if has_formula && !has_value => {
                out.is_missing = true;
                (CellValue::Empty, None)
            }
            _ if is_blank && value == 0.0 => {
                out.kind = Kind::Plain;
                (CellValue::Text("".into()), None)
            }
            Kind::Truth => (CellValue::Bool(value != 0.0), None),
            _ => (CellValue::Number(value), None),
        };
        Ok(out)
    }

    /// Reads the paragraphs of a cell.
    fn text(&mut self, n: Node<'d, 'x>, sheet: &str, out: &mut Read<'d>) -> Result<()> {
        let mut runs: Vec<(RunProps, String)> = Vec::new();
        let mut push = |props: RunProps, text: String| match runs.last_mut() {
            Some((last, before)) if *last == props => before.push_str(&text),
            _ => runs.push((props, text)),
        };
        let paragraphs = n.children().filter(|n| is(*n, "text:p"));
        for (index, n) in paragraphs.enumerate() {
            if index > 0 {
                push(RunProps::default(), "\n".to_owned());
            }
            for piece in pieces(n, false) {
                let mut props = RunProps::default();
                if piece.link.is_some() {
                    props.color = Some(Color::Rgb(LINK));
                    props.underline = Some(Some(Underline {
                        pattern: UnderlinePattern::Single,
                        ..Default::default()
                    }));
                    out.link = out.link.or(piece.link);
                }
                if let Some(name) = piece.style {
                    let style = self.styles.chain("text", Some(name)).without_default();
                    props.overlay(&self.styles.run_props(&style));
                }
                let text = match piece.content {
                    Content::Text(text) => text,
                    Content::Tab => "\t".to_owned(),
                    Content::Line => "\n".to_owned(),
                    Content::Field(field) => {
                        let facts = Facts {
                            sheet,
                            slide: None,
                            title: self.title.as_deref(),
                            around: self.around,
                        };
                        let text = facts.field(field, self.styles, None, &mut self.diagnostics);
                        text.unwrap_or_default()
                    }
                };
                if !text.is_empty() {
                    push(props, text);
                }
            }
        }
        let length: usize = runs.iter().map(|(_, text)| text.len()).sum();
        self.reserve(length as u64)?;
        if runs.iter().any(|(_, text)| text.contains('\n')) {
            out.kind = Kind::Lines;
        }
        if runs.iter().all(|(props, _)| *props == RunProps::default()) {
            let text: String = runs.into_iter().map(|(_, text)| text).collect();
            if !text.is_empty() {
                out.value = CellValue::Text(self.cut(&text).into());
            }
            return Ok(());
        }
        let mut left = MAX_TEXT;
        for (_, text) in &mut runs {
            if let Some((end, _)) = text.char_indices().nth(left) {
                self.cut(&"x".repeat(MAX_TEXT + 1));
                text.truncate(end);
            }
            left -= text.chars().count();
        }
        out.link = out.link.filter(|uri| !uri.starts_with('#'));
        out.value = CellValue::Rich(runs.into());
        Ok(())
    }

    fn cut<'t>(&mut self, text: &'t str) -> &'t str {
        let Some((end, _)) = text.char_indices().nth(MAX_TEXT) else {
            return text;
        };
        let message = format!("text in a cell was cut after {MAX_TEXT} characters");
        self.diagnostics
            .report(DiagnosticKind::Unsupported, "ods.long-text", message);
        &text[..end]
    }
}

/// Reports a formula that was not calculated.
pub(crate) fn uncalculated(reason: &str, diagnostics: &mut Diagnostics) {
    diagnostics.report(
        DiagnosticKind::Unsupported,
        "ods.uncalculated-formula",
        format!("a formula without a stored result was left empty because of {reason}"),
    );
}

/// What a cell contains.
struct Read<'d> {
    value: CellValue,
    kind: Kind,
    link: Option<&'d str>,
    is_missing: bool,
}

/// Adds cells to a list, together with those beside or above them.
fn add_cells(list: &mut Vec<CellRange>, cells: CellRange) {
    if let Some(last) = list.last_mut() {
        let is_beside = last.right + 1 == cells.left;
        if is_beside && (last.top, last.bottom) == (cells.top, cells.bottom) {
            last.right = cells.right;
            return;
        }
        let is_below = last.bottom + 1 == cells.top;
        if is_below && (last.left, last.right) == (cells.left, cells.right) {
            last.bottom = cells.bottom;
            return;
        }
    }
    list.push(cells);
}

fn plain(format: usize) -> Cell {
    Cell {
        format,
        ..Default::default()
    }
}

fn plain_text(value: &CellValue) -> String {
    match value {
        CellValue::Text(text) => text.to_string(),
        CellValue::Rich(runs) => runs.iter().map(|(_, text)| text.as_str()).collect(),
        _ => String::new(),
    }
}

/// The formats that columns give to their cells: first and last column of
/// those that are alike, and the format.
fn usual_formats(sheet: &Sheet, first: u32, last: u32) -> impl Iterator<Item = (u32, u32, usize)> {
    let mut index = sheet.columns.partition_point(|span| span.last < first);
    let mut next = first;
    std::iter::from_fn(move || {
        if next > last {
            return None;
        }
        let (end, format) = match sheet.columns.get(index) {
            Some(span) if span.first <= next => {
                index += 1;
                (span.last.min(last), span.format)
            }
            _ => (last, 0),
        };
        let from = std::mem::replace(&mut next, end + 1);
        Some((from, end, format))
    })
}

/// The rows of a table, and whether they repeat on every page.
fn list_rows<'d, 'x: 'd>(n: Node<'d, 'x>, is_header: bool, out: &mut Vec<(Node<'d, 'x>, bool)>) {
    for n in n.children() {
        match local(n, "table") {
            "table-row" => out.push((n, is_header)),
            "table-rows" | "table-row-group" => list_rows(n, is_header, out),
            "table-header-rows" => list_rows(n, true, out),
            _ => {}
        }
    }
}

/// Days since 1899-12-30 of a date such as `2024-02-29T12:30:00`.
pub(crate) fn date(text: &str) -> Option<f64> {
    let (date, time) = text.trim().split_once('T').unwrap_or((text.trim(), ""));
    let (sign, date) = match date.strip_prefix('-') {
        Some(date) => (-1, date),
        None => (1, date),
    };
    let mut parts = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if year > 32_767 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = first_of_month(sign * year, month as u32) + day - 1;
    let mut seconds = 0.0;
    for (part, unit) in time
        .trim_end_matches('Z')
        .split(':')
        .zip([3600.0, 60.0, 1.0])
    {
        if !part.is_empty() {
            seconds += finite(part)? * unit;
        }
    }
    Some(days as f64 + seconds / 86_400.0)
}

/// Days of a duration such as `PT12H30M05.5S`.
fn duration(text: &str) -> Option<f64> {
    let text = text.trim();
    let (sign, text) = match text.strip_prefix('-') {
        Some(text) => (-1.0, text),
        None => (1.0, text),
    };
    let mut rest = text.strip_prefix('P')?;
    let mut is_time = false;
    let mut seconds = 0.0;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('T') {
            (rest, is_time) = (after, true);
            continue;
        }
        let end = rest.find(|c: char| c.is_ascii_alphabetic())?;
        let (number, after) = rest.split_at(end);
        let unit = match (&after[..1], is_time) {
            ("D", false) => 86_400.0,
            ("H", true) => 3600.0,
            ("M", true) => 60.0,
            ("S", true) => 1.0,
            _ => return None,
        };
        seconds += finite(&number.replace(',', "."))? * unit;
        rest = &after[1..];
    }
    Some(sign * seconds / 86_400.0)
}

fn finite(text: &str) -> Option<f64> {
    let number: f64 = text.parse().ok()?;
    number.is_finite().then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_durations_become_days() {
        assert_eq!(date("2024-02-29"), Some(45_351.0));
        assert_eq!(date("1899-12-30T06:00:00"), Some(0.25));
        assert_eq!(date("2024-13-01"), None);
        assert_eq!(duration("PT36H00M00S"), Some(1.5));
        assert_eq!(duration("-P1DT12H"), Some(-1.5));
        assert_eq!(duration("PT00H00M43.2S"), Some(0.0005));
        for text in ["", "P1M", "PT1X", "T1H", "PTNaNS", "PT1é"] {
            assert_eq!(duration(text), None, "{text}");
        }
    }
}
