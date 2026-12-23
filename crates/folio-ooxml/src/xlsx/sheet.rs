//! Reader for worksheets.

use std::collections::HashMap;
use std::sync::Arc;

use folio_calc::Missing;
use folio_core::calendar::{EPOCH_1904, first_of_month};
use folio_core::sheet::{
    Cell, CellRange, CellValue, ColumnSpan, ColumnWidth, MAX_COLUMNS, MAX_ROWS, PageMargins,
    PrintScale, PrintSetup, Row, Sheet, Surroundings,
};
use folio_core::word::{LinkTarget, RunProps};
use folio_core::{DiagnosticKind, Twips};
use roxmltree::Node;

use super::styles::{Colors, Styles, font, items};
use super::{condition, header};
use crate::docx::drawing::child;
use crate::docx::props::Context;
use crate::docx::xml::{integer, is_on, limited, measure, qualified_attr};
use crate::package::Relationships;

/// Highest row in points that Excel allows.
const MAX_ROW_HEIGHT: f64 = 409.5;

/// Widest column in digits that Excel allows.
const MAX_COLUMN_WIDTH: f64 = 255.0;

/// What worksheets refer to.
pub(super) struct Book<'a> {
    pub styles: &'a Styles,
    pub strings: &'a [CellValue],
    pub date_1904: bool,
    /// Whether Microsoft Excel wrote the file.
    pub is_excel: bool,
    pub around: &'a Surroundings<'a>,
}

/// Reads a number, but neither infinity nor NaN.
pub(super) fn number(value: &str) -> Option<f64> {
    let number: f64 = value.trim().parse().ok()?;
    number.is_finite().then_some(number)
}

pub(super) fn flag(node: Node, name: &str) -> bool {
    node.attribute(name).is_some_and(|v| is_on(Some(v)))
}

/// Reads a reference such as `B7`, `$B$7`, `B` or `7` into row and column.
pub(super) fn reference(text: &str) -> Option<(Option<u32>, Option<u32>)> {
    let text = text.trim();
    let (mut row, mut column) = (0u32, 0u32);
    let mut digits = false;
    for c in text.chars().filter(|c| *c != '$') {
        match c {
            'A'..='Z' | 'a'..='z' if !digits => {
                let letter = u32::from(c.to_ascii_uppercase()) - u32::from('A') + 1;
                column = column.checked_mul(26)?.checked_add(letter)?;
            }
            '0'..='9' => {
                digits = true;
                row = row.checked_mul(10)?.checked_add(u32::from(c) - 48)?;
            }
            _ => return None,
        }
    }
    if digits && row == 0 || row > MAX_ROWS || column > MAX_COLUMNS || row + column == 0 {
        return None;
    }
    Some((row.checked_sub(1), column.checked_sub(1)))
}

/// Reads an area such as `A1:C5`, `A:C` or `B2`.
pub(super) fn range(text: &str) -> Option<CellRange> {
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    let (first, last) = (reference(first)?, reference(last)?);
    let (top, bottom) = (first.0.unwrap_or(0), last.0.unwrap_or(MAX_ROWS - 1));
    let (left, right) = (first.1.unwrap_or(0), last.1.unwrap_or(MAX_COLUMNS - 1));
    Some(CellRange {
        left: left.min(right),
        top: top.min(bottom),
        right: left.max(right),
        bottom: top.max(bottom),
    })
}

/// Characters in a cell. Excel has the same limit.
const MAX_TEXT: usize = 32_767;

/// Text in which files write characters that XML does not allow as `_x000D_`.
pub(super) fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        let code = rest
            .get(at + 2..at + 6)
            .filter(|_| rest.as_bytes().get(at + 6) == Some(&b'_'));
        let c = code.and_then(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?));
        out.push_str(&rest[..at]);
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[at + 7..];
            }
            None => {
                out.push_str("_x");
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    // Only line feeds divide lines.
    out.replace("\r\n", "\n").replace('\r', "")
}

/// Cuts text that is longer than any that Excel writes, as one cell after the
/// other could show it.
fn shortened(value: CellValue, ctx: &mut Context) -> CellValue {
    let mut left = MAX_TEXT;
    let mut is_cut = false;
    let mut cut = |text: &str| {
        let end = text.char_indices().nth(left).map(|(end, _)| end);
        is_cut |= end.is_some();
        let own = &text[..end.unwrap_or(text.len())];
        left -= own.chars().count();
        own.to_owned()
    };
    let out = match &value {
        CellValue::Text(text) if text.len() > MAX_TEXT => CellValue::Text(cut(text).into()),
        CellValue::Rich(runs) if runs.iter().map(|run| run.1.len()).sum::<usize>() > MAX_TEXT => {
            let runs = runs.iter().map(|(props, text)| (props.clone(), cut(text)));
            CellValue::Rich(runs.collect())
        }
        _ => value,
    };
    if is_cut {
        ctx.unsupported(
            "xlsx.long-text",
            format!("text in a cell was cut after {MAX_TEXT} characters"),
        );
    }
    out
}

/// Reads a shared string or the text of a cell.
pub(super) fn text(node: Node, colors: &Colors, ctx: &mut Context) -> CellValue {
    shortened(whole_text(node, colors), ctx)
}

fn whole_text(node: Node, colors: &Colors) -> CellValue {
    let own = |n: Node| {
        let parts = n.children().filter_map(|n| n.text());
        unescaped(&parts.collect::<String>())
    };
    let runs: Vec<_> = items(Some(node), "r")
        .map(|run| {
            let props = child(run, "rPr").map(|n| font(n, colors));
            let text = child(run, "t").map(own).unwrap_or_default();
            (props.unwrap_or_default(), text)
        })
        .collect();
    let plain = child(node, "t").map(own).unwrap_or_default();
    if runs.iter().all(|(props, _)| *props == RunProps::default()) {
        let joined = plain + &runs.into_iter().map(|(_, text)| text).collect::<String>();
        return CellValue::Text(joined.into());
    }
    CellValue::Rich(runs.into())
}

/// Reads a date such as `2024-02-29T12:30:00` into a number of days.
fn iso_date(text: &str, date_1904: bool) -> Option<f64> {
    let (date, time) = text.trim().split_once('T').unwrap_or((text.trim(), ""));
    let mut parts = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = first_of_month(year, month as u32) + day - 1;
    let days = days - if date_1904 { EPOCH_1904 } else { 0 };
    let time = time.trim_end_matches('Z');
    let mut seconds = 0.0;
    for (part, unit) in time.split(':').zip([3600.0, 60.0, 1.0]) {
        if !part.is_empty() {
            seconds += number(part)? * unit;
        }
    }
    Some(days as f64 + seconds / 86_400.0)
}

/// Reads a worksheet. The formulas without a stored result are returned as if
/// the sheet were the first one.
pub(super) fn read(
    root: Node,
    sheet: &mut Sheet,
    book: &Book,
    relationships: &Relationships,
    ctx: &mut Context,
) -> Vec<Missing> {
    let mut fit = false;
    if let Some(n) = child(root, "sheetPr").and_then(|n| child(n, "pageSetUpPr")) {
        fit = flag(n, "fitToPage");
    }
    let view = child(root, "sheetViews").and_then(|n| child(n, "sheetView"));
    sheet.rtl = view.is_some_and(|n| flag(n, "rightToLeft"));
    if view.is_some_and(|n| flag(n, "showFormulas")) {
        ctx.approximated(
            "xlsx.show-formulas",
            "a sheet that shows formulas is printed with their results",
        );
    }
    sizes(root, sheet, book);
    let missing = cells(root, sheet, book, ctx);
    for n in items(child(root, "mergeCells"), "mergeCell") {
        if let Some(area) = n.attribute("ref").and_then(range) {
            sheet.merges.push(area);
        }
    }
    keep_separate(&mut sheet.merges);
    sheet.filters.extend(filter(root));
    for n in items(child(root, "hyperlinks"), "hyperlink") {
        let Some(area) = n.attribute("ref").and_then(range) else {
            continue;
        };
        let target = qualified_attr(n, "id").and_then(|id| relationships.get(id));
        if let Some(target) = target.filter(|r| r.external) {
            let target = match n.attribute("location") {
                Some(place) => format!("{}#{place}", target.target),
                None => target.target.clone(),
            };
            sheet.links.push((area, Arc::new(LinkTarget::Uri(target))));
        }
    }
    sheet.conditions = condition::read(root, book.styles, ctx);
    print_setup(root, sheet, book, fit, ctx);
    report(root, ctx);
    missing
}

/// The area of a sheet or table with a filter that is in use.
pub(super) fn filter(root: Node) -> Option<CellRange> {
    let filter = child(root, "autoFilter")?;
    let is_used = items(Some(filter), "filterColumn").any(|n| n.children().any(|n| n.is_element()));
    filter.attribute("ref").filter(|_| is_used).and_then(range)
}

/// Removes merged areas that overlap an earlier one, which Excel calls
/// damage.
fn keep_separate(merges: &mut Vec<CellRange>) {
    let mut ends: Vec<CellRange> = Vec::new();
    merges.sort_by_key(|area| (area.top, area.left));
    merges.retain(|area| {
        ends.retain(|other| other.bottom >= area.top);
        let is_free = !ends.iter().any(|other| other.intersects(area));
        let is_single = area.left == area.right && area.top == area.bottom;
        if is_free && !is_single {
            ends.push(*area);
        }
        is_free && !is_single
    });
}

/// A row height in points.
fn row_height(value: Option<&str>, book: &Book) -> Option<f64> {
    let height = value.and_then(number).filter(|height| *height >= 0.0)?;
    let height = height.min(MAX_ROW_HEIGHT);
    // Excel shows whole pixels.
    Some(match book.is_excel {
        true => height - height % 0.75,
        false => height,
    })
}

fn sizes(root: Node, sheet: &mut Sheet, book: &Book) {
    let twips = |points: f64| Twips((points * 20.0).round() as i32);
    let format = child(root, "sheetFormatPr");
    if let Some(n) = format {
        let width = |name| n.attribute(name).and_then(number);
        sheet.default_width = match width("defaultColWidth").filter(|w| *w > 0.0) {
            Some(width) => ColumnWidth::Digits(width.min(MAX_COLUMN_WIDTH)),
            None => {
                let width = width("baseColWidth").unwrap_or(8.0);
                ColumnWidth::Content(width.clamp(0.0, MAX_COLUMN_WIDTH))
            }
        };
        let height = row_height(n.attribute("defaultRowHeight"), book).unwrap_or(0.0);
        sheet.default_row = Row {
            height: (height > 0.0).then(|| twips(height)),
            is_fixed: flag(n, "customHeight"),
            hidden: flag(n, "zeroHeight"),
            format: None,
        };
    }
    let last_format = book.styles.formats.len().saturating_sub(1);
    let mut next = 0;
    for n in items(child(root, "cols"), "col") {
        let index = |name| n.attribute(name).and_then(integer);
        let (Some(first), Some(last)) = (index("min"), index("max")) else {
            continue;
        };
        let first = (first.max(1) as u32 - 1).max(next);
        let last = (last.max(0) as u32).min(MAX_COLUMNS);
        if first >= last {
            continue;
        }
        next = last;
        let width = n.attribute("width").and_then(number).filter(|w| *w > 0.0);
        sheet.columns.push(ColumnSpan {
            first,
            last: last - 1,
            width: width.map(|w| ColumnWidth::Digits(w.min(MAX_COLUMN_WIDTH))),
            hidden: flag(n, "hidden"),
            format: (index("style").unwrap_or(0).max(0) as usize).min(last_format),
        });
    }
}

/// Cells of a sheet that array formulas can fill.
const MAX_SHARED: u64 = 100_000;

/// Reports a formula that was not calculated.
pub(super) fn uncalculated(reason: &str, ctx: &mut Context) {
    ctx.unsupported(
        "xlsx.uncalculated-formula",
        format!("a formula without a stored result was left empty because of {reason}"),
    );
}

fn cells(root: Node, sheet: &mut Sheet, book: &Book, ctx: &mut Context) -> Vec<Missing> {
    let last_format = book.styles.formats.len().saturating_sub(1);
    let style = |n: Node| {
        let index = n.attribute("s").and_then(integer).unwrap_or(0);
        (index.max(0) as usize).min(last_format)
    };
    let mut next_row = 0;
    let mut missing: Vec<Missing> = Vec::new();
    let mut filled = 0;
    // Formulas that many cells share, with the first of them.
    let mut shared: HashMap<&str, (Arc<str>, [u32; 2])> = HashMap::new();
    for row in items(child(root, "sheetData"), "row") {
        let index = row.attribute("r").and_then(reference).and_then(|r| r.0);
        let index = index.unwrap_or(next_row);
        if index >= MAX_ROWS {
            break;
        }
        next_row = index + 1;
        let height = row_height(row.attribute("ht"), book);
        let own = Row {
            height: match height {
                Some(height) => Some(Twips((height * 20.0).round() as i32)),
                None => sheet.default_row.height,
            },
            is_fixed: flag(row, "customHeight"),
            hidden: flag(row, "hidden"),
            format: flag(row, "customFormat").then(|| style(row)),
        };
        sheet.rows.insert(index, own);

        let mut next_column = 0;
        for n in items(Some(row), "c") {
            let place = n.attribute("r").and_then(reference);
            let column = place.and_then(|p| p.1).unwrap_or(next_column);
            if column >= MAX_COLUMNS {
                break;
            }
            next_column = column + 1;
            let mut value = value(n, book, ctx);
            // Office stores an empty text as a value without content.
            let is_empty_text = n.attribute("t") == Some("str") && child(n, "v").is_some();
            let mut formula = None;
            if let Some(n) = child(n, "f") {
                let kind = n.attribute("t").unwrap_or("normal");
                let text: Arc<str> = n.text().unwrap_or_default().into();
                let mut own = (text, [index, column]);
                if let ("shared", Some(name)) = (kind, n.attribute("si")) {
                    match own.0.is_empty() {
                        true => own = shared.get(name).cloned().unwrap_or(own),
                        false => _ = shared.insert(name, own.clone()),
                    }
                }
                let (text, origin) = own;
                let area = n
                    .attribute("ref")
                    .and_then(range)
                    .filter(|_| kind == "array");
                let count = area.map_or(1, |area| {
                    u64::from(area.right - area.left + 1) * u64::from(area.bottom - area.top + 1)
                });
                match kind {
                    // The result is known.
                    _ if value != CellValue::Empty => {}
                    // Without a formula, the cell is just empty.
                    "normal" if text.is_empty() => {}
                    _ if is_empty_text => value = CellValue::Text("".into()),
                    "dataTable" => uncalculated("a data table", ctx),
                    _ if text.is_empty() => uncalculated("a shared formula that is missing", ctx),
                    _ if filled + count > MAX_SHARED && area.is_some() => {
                        uncalculated("the many cells that it fills", ctx);
                    }
                    _ => missing.push(Missing {
                        cell: (0, index, column),
                        text: text.clone(),
                        origin,
                        area,
                    }),
                }
                filled += area.map_or(0, |_| count);
                formula = (kind != "normal" || !text.is_empty()).then_some(text);
            }
            let cell = Cell {
                value,
                formula,
                format: style(n),
            };
            sheet.cells.insert((index, column), cell);
        }
    }
    for area in missing.iter().filter_map(|own| own.area) {
        for row in area.top..=area.bottom {
            for column in area.left..=area.right {
                sheet.cells.entry((row, column)).or_insert_with(|| {
                    let own = sheet.rows.get(&row).and_then(|row| row.format);
                    let mut spans = sheet.columns.iter();
                    let span = spans.find(|span| (span.first..=span.last).contains(&column));
                    Cell {
                        format: own.or(span.map(|span| span.format)).unwrap_or(0),
                        ..Default::default()
                    }
                });
            }
        }
    }
    missing
}

fn value(n: Node, book: &Book, ctx: &mut Context) -> CellValue {
    let kind = n.attribute("t").unwrap_or("n");
    if kind == "inlineStr" {
        return child(n, "is").map_or(CellValue::Empty, |n| text(n, &book.styles.colors, ctx));
    }
    let Some(content) = child(n, "v").and_then(|n| n.text()) else {
        return CellValue::Empty;
    };
    let mut plain = |content: &str| shortened(CellValue::Text(unescaped(content).into()), ctx);
    match kind {
        "s" => {
            let index = integer(content).unwrap_or(-1);
            let string = book.strings.get(index as usize);
            string.cloned().unwrap_or_default()
        }
        "b" => CellValue::Bool(is_on(Some(content.trim()))),
        "e" => CellValue::Error(content.trim().to_owned()),
        "str" => plain(content),
        "d" => match iso_date(content, book.date_1904) {
            Some(days) => CellValue::Number(days),
            None => plain(content),
        },
        _ => match number(content) {
            Some(number) => CellValue::Number(number),
            None => plain(content),
        },
    }
}

fn print_setup(root: Node, sheet: &mut Sheet, book: &Book, fit: bool, ctx: &mut Context) {
    let mut print = PrintSetup::default();
    let inches = |node: Option<Node>, name, usual: f64| {
        let value = node.and_then(|n| n.attribute(name)).and_then(number);
        // LibreOffice converts to 1/100 mm first.
        let mm = (value.unwrap_or(usual).clamp(0.0, 50.0) * 2540.0).round();
        limited(Twips((mm * 1440.0 / 2540.0).round() as i32))
    };
    let margins = child(root, "pageMargins");
    let sides = [
        ("left", 0.748),
        ("top", 0.984),
        ("right", 0.748),
        ("bottom", 0.984),
    ];
    print.margins = sides.map(|(name, usual)| inches(margins, name, usual));
    print.header_margins = ["header", "footer"].map(|name| inches(margins, name, 0.512));

    if let Some(n) = child(root, "printOptions") {
        print.centered = ["horizontalCentered", "verticalCentered"].map(|name| flag(n, name));
        print.grid_lines = flag(n, "gridLines");
        print.headings = flag(n, "headings");
    }

    let setup = child(root, "pageSetup");
    let count = |name, usual| {
        let value = setup.and_then(|n| n.attribute(name)).and_then(integer);
        value.unwrap_or(usual)
    };
    print.scale = match fit {
        true => PrintScale::Fit {
            across: count("fitToWidth", 1).clamp(0, 1000) as u16,
            down: count("fitToHeight", 1).clamp(0, 1000) as u16,
        },
        false => PrintScale::Percent(match count("scale", 100) {
            ..=0 => 100,
            scale => scale.clamp(10, 400) as u16,
        }),
    };
    if let Some(n) = setup {
        let numbered = flag(n, "useFirstPageNumber");
        let first = count("firstPageNumber", 1).clamp(0, 9999) as u32;
        print.first_page = (numbered && first > 0).then_some(first);
        print.across_first = n.attribute("pageOrder") == Some("overThenDown");
        if !matches!(n.attribute("cellComments"), None | Some("none")) {
            ctx.unsupported("xlsx.comments", "comments that are printed were dropped");
        }
    }
    // Without any setup the paper is that of the printer.
    if let Some(n) = setup {
        let side = |name| n.attribute(name).and_then(measure);
        let own = match (side("paperWidth"), side("paperHeight")) {
            (Some(width), Some(height)) if width.0 > 0 && height.0 > 0 => Some([width, height]),
            _ => paper(count("paperSize", 1)),
        };
        print.paper = own.unwrap_or(print.paper);
    }
    // Excel prints charts across the paper, unless told otherwise.
    let usual = if sheet.is_chart {
        "landscape"
    } else {
        "portrait"
    };
    let orientation = setup.and_then(|n| n.attribute("orientation"));
    if orientation.unwrap_or(usual) == "landscape" {
        print.paper.reverse();
    }

    for (name, breaks) in [
        ("rowBreaks", &mut print.row_breaks),
        ("colBreaks", &mut print.column_breaks),
    ] {
        let ids = items(child(root, name), "brk").filter_map(|n| n.attribute("id"));
        breaks.extend(
            ids.filter_map(integer)
                .filter(|id| *id > 0)
                .map(|id| id as u32),
        );
        breaks.sort_unstable();
        breaks.dedup();
    }

    if let Some(n) = child(root, "headerFooter") {
        let mut read = |header, footer| {
            let mut part = |name| {
                let text = child(n, name).and_then(|n| n.text()).unwrap_or_default();
                match text.is_empty() {
                    true => Default::default(),
                    false => header::read(text, &sheet.name, book, ctx),
                }
            };
            PageMargins {
                header: part(header),
                footer: part(footer),
            }
        };
        print.odd = read("oddHeader", "oddFooter");
        if flag(n, "differentOddEven") {
            print.even = Some(read("evenHeader", "evenFooter"));
        }
        if flag(n, "differentFirst") {
            print.first = Some(read("firstHeader", "firstFooter"));
        }
    }
    sheet.print = print;
}

/// Width and height of a paper by its number in Windows
/// (`filter/source/msfilter/util.cxx` in LibreOffice).
fn paper(number: i32) -> Option<[Twips; 2]> {
    let inches = |w: f64, h: f64| [w, h].map(|v| Twips((v * 1440.0).round() as i32));
    let mm = |w: f64, h: f64| [w, h].map(|v| Twips((v * 1440.0 / 25.4).round() as i32));
    Some(match number {
        1 | 2 | 18 | 54 => inches(8.5, 11.0),
        3 | 17 => inches(11.0, 17.0),
        4 => inches(17.0, 11.0),
        5 => inches(8.5, 14.0),
        6 => inches(5.5, 8.5),
        7 => inches(7.25, 10.5),
        8 | 67 => mm(297.0, 420.0),
        9 | 10 | 55 => mm(210.0, 297.0),
        11 | 61 => mm(148.0, 210.0),
        12 => mm(257.0, 364.0),
        13 | 62 => mm(182.0, 257.0),
        14 | 41 => inches(8.5, 13.0),
        15 => mm(215.0, 275.0),
        16 => inches(10.0, 14.0),
        19 => inches(3.875, 8.875),
        20 => inches(4.125, 9.5),
        21 => inches(4.5, 10.375),
        22 => inches(4.75, 11.0),
        23 => inches(5.0, 11.5),
        24 => inches(17.0, 22.0),
        25 => inches(22.0, 34.0),
        26 => inches(34.0, 44.0),
        27 => mm(110.0, 220.0),
        28 => mm(162.0, 229.0),
        29 => mm(324.0, 458.0),
        30 => mm(229.0, 324.0),
        31 => mm(114.0, 162.0),
        32 => mm(114.0, 229.0),
        33 | 42 => mm(250.0, 353.0),
        34 => mm(176.0, 250.0),
        35 => mm(176.0, 125.0),
        36 => mm(110.0, 230.0),
        37 => inches(3.875, 7.5),
        38 => inches(3.625, 6.5),
        39 => inches(14.875, 11.0),
        40 => inches(8.5, 12.0),
        43 | 69 => mm(200.0, 148.0),
        44 => inches(9.0, 11.0),
        45 => inches(10.0, 11.0),
        46 => inches(15.0, 11.0),
        47 => mm(220.0, 220.0),
        50 | 56 => inches(9.5, 12.0),
        51 => inches(9.5, 15.0),
        52 => inches(11.69, 18.0),
        53 => mm(235.0, 322.0),
        57 => mm(227.0, 356.0),
        58 => mm(305.0, 487.0),
        59 => inches(8.5, 12.69),
        60 => mm(210.0, 330.0),
        63 | 68 => mm(322.0, 445.0),
        64 => mm(174.0, 235.0),
        65 => mm(201.0, 276.0),
        66 => mm(420.0, 594.0),
        70 => mm(105.0, 148.0),
        75 => inches(11.0, 8.5),
        76 => mm(420.0, 297.0),
        77 => mm(297.0, 210.0),
        78 => mm(210.0, 148.0),
        79 => mm(364.0, 257.0),
        80 => mm(257.0, 182.0),
        81 => mm(148.0, 100.0),
        82 => mm(148.0, 200.0),
        83 => mm(148.0, 105.0),
        88 => mm(128.0, 182.0),
        89 => mm(182.0, 128.0),
        90 => inches(12.0, 11.0),
        _ => return None,
    })
}

/// Reports content that is not read.
fn report(root: Node, ctx: &mut Context) {
    let has = |name: &str| root.descendants().any(|n| n.tag_name().name() == name);
    let known = [(
        "picture",
        "xlsx.background-picture",
        "the background picture of a sheet was dropped",
    )];
    for (name, code, message) in known {
        if has(name) {
            ctx.diagnostics
                .report(DiagnosticKind::Unsupported, code, message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_have_letters_before_digits() {
        assert_eq!(reference("A1"), Some((Some(0), Some(0))));
        assert_eq!(
            reference("$XFD$1048576"),
            Some((Some(1_048_575), Some(16_383)))
        );
        assert_eq!(reference("AA"), Some((None, Some(26))));
        assert_eq!(reference("12"), Some((Some(11), None)));
        for bad in ["", "A0", "1A", "XFE1", "A1048577", "ZZZZZZZZZZZZ1", "#REF!"] {
            assert_eq!(reference(bad), None, "{bad}");
        }
        let area = |left, top, right, bottom| CellRange {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(range("C5:B2"), Some(area(1, 1, 2, 4)));
        assert_eq!(range("$A:$B"), Some(area(0, 0, 1, MAX_ROWS - 1)));
    }

    #[test]
    fn escaped_characters_are_restored() {
        assert_eq!(unescaped("a_x0009_b_x000D__x000A_c"), "a\tb\nc");
        assert_eq!(unescaped("_x005F_x0041_"), "_x0041_");
        assert_eq!(unescaped("_x_xé_xZZZZ_"), "_x_xé_xZZZZ_");
    }

    #[test]
    fn long_text_is_cut_and_reported() {
        let long = |count| "é".repeat(count);
        let mut ctx = Context::default();
        let whole = CellValue::Text(long(MAX_TEXT).into());
        assert_eq!(shortened(whole.clone(), &mut ctx), whole);
        assert!(ctx.diagnostics.is_empty());
        let run = |text: String| (RunProps::default(), text);
        let runs = |last| CellValue::Rich([run("a".into()), run(long(last))].into());
        assert_eq!(shortened(runs(MAX_TEXT), &mut ctx), runs(MAX_TEXT - 1));
        assert!(!ctx.diagnostics.is_empty());
    }

    #[test]
    fn dates_become_days() {
        assert_eq!(iso_date("2024-02-29", false), Some(45_351.0));
        assert_eq!(iso_date("1904-01-01T12:00:00Z", true), Some(0.5));
        assert_eq!(iso_date("2024-13-01", false), None);
    }
}
