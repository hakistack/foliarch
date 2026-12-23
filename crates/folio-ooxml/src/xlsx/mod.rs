//! XLSX import.

mod condition;
mod control;
mod drawing;
mod header;
mod pivot;
mod sheet;
mod source;
mod sparkline;
mod styles;
mod table;

use std::collections::HashMap;
use std::rc::Rc;

use folio_calc::Missing;
use folio_core::sheet::{
    CellRange, CellValue, MAX_COLUMNS, MAX_ROWS, Sheet, Surroundings, Workbook,
};
use folio_core::{Diagnostics, Error, Limits, Result};

use self::sheet::{Book, range};
use self::source::Source;
use self::styles::{Styles, items};
use crate::docx::body::BodyReader;
use crate::docx::drawing::child;
use crate::docx::props::{Context, Theme};
use crate::docx::xml::{find, integer, is_on, qualified_attr};
use crate::docx::{damaged_part, metadata, read_optional};
use crate::package::{Package, main_part, parse_xml};

/// Reads an XLSX file into the model of spreadsheets.
///
/// Formulas keep the results that the document stores. Those without one are
/// calculated.
/// Content that the model or the importer cannot represent is listed in the
/// returned diagnostics.
pub fn import_xlsx(
    bytes: &[u8],
    around: &Surroundings,
    limits: &Limits,
) -> Result<(Workbook, Diagnostics)> {
    let mut package = Package::open(bytes, limits)?;
    let root = package.relationships("")?;
    let main = main_part(&root).ok_or_else(|| Error::invalid("_rels/.rels", "no workbook"))?;
    let xml = package
        .read_xml(&main)?
        .ok_or_else(|| Error::invalid(&main, "the part is missing"))?;
    let doc = parse_xml(&main, &xml, limits)?;
    let workbook = doc.root_element();
    let list = child(workbook, "sheets")
        .ok_or_else(|| Error::invalid(&main, "not a SpreadsheetML workbook"))?;
    let relationships = package.relationships(&main)?;

    let properties = child(workbook, "workbookPr");
    let mut out = Workbook {
        date_1904: properties
            .and_then(|n| n.attribute("date1904"))
            .is_some_and(|v| is_on(Some(v))),
        now: around.now,
        ..Default::default()
    };
    let mut ctx = Context::default();
    let mut styles = Styles::default();
    let mut strings: Vec<CellValue> = Vec::new();
    let mut is_excel = false;
    let mut part = |rels, kind, read: &mut dyn FnMut(roxmltree::Node, &mut Context)| {
        read_optional(&mut package, limits, rels, kind, &mut ctx, read)
    };
    part(&root, "core-properties", &mut |n, _| {
        out.metadata = metadata(n);
    })?;
    part(&root, "extended-properties", &mut |n, _| {
        let name = find(n, "Application").and_then(|n| n.text());
        is_excel = name.is_some_and(|name| name.starts_with("Microsoft"));
    })?;
    part(&relationships, "theme", &mut |n, ctx| {
        ctx.theme = Theme::read(n);
        styles.colors.theme = ctx.theme.clone();
    })?;
    part(&relationships, "styles", &mut |n, _| styles.read(n))?;
    styles.complete();
    part(&relationships, "sharedStrings", &mut |n, ctx| {
        let texts = items(Some(n), "si").map(|n| sheet::text(n, &styles.colors, ctx));
        strings = texts.collect();
    })?;

    let book = Book {
        styles: &styles,
        strings: &strings,
        date_1904: out.date_1904,
        is_excel,
        around,
    };
    let mut reader = BodyReader::new(&mut package, limits, ctx);
    // Names that belong to one sheet refer to it by its position.
    let mut positions = Vec::new();
    let mut rests = Vec::new();
    for (position, n) in items(Some(list), "sheet").enumerate() {
        let target = qualified_attr(n, "id").and_then(|id| relationships.get(id));
        let Some(target) = target.filter(|r| !r.external) else {
            continue;
        };
        let mut sheet = Sheet {
            name: n.attribute("name").unwrap_or_default().to_owned(),
            hidden: matches!(n.attribute("state"), Some("hidden" | "veryHidden")),
            is_chart: target.kind == "chartsheet",
            ..Default::default()
        };
        if target.kind != "worksheet" && !sheet.is_chart {
            if !sheet.hidden {
                reader.ctx.unsupported(
                    "xlsx.sheet-kind",
                    format!("a sheet of the type {} was dropped", target.kind),
                );
            }
            continue;
        }
        match read_sheet(&mut reader, &target.target, &mut sheet, &book) {
            Err(error) => damaged_part(error, &mut reader.ctx)?,
            Ok(rest) => {
                positions.push(position as i32);
                rests.push(rest);
                out.sheets.push(sheet);
            }
        }
    }
    let mut names = HashMap::new();
    for n in items(child(workbook, "definedNames"), "definedName") {
        let position = n.attribute("localSheetId").and_then(integer);
        let index = positions.iter().position(|p| Some(*p) == position);
        if let (Some(index), Some(text)) = (index, n.text()) {
            define(n.attribute("name"), text, &mut out.sheets[index]);
        }
        if let (Some(name), Some(text)) = (n.attribute("name"), n.text()) {
            names.insert((index, name.to_lowercase()), text.to_owned());
        }
    }
    out.names = names.clone();
    let mut missing = Vec::new();
    for (index, rest) in rests.iter_mut().enumerate() {
        for mut formula in rest.missing.drain(..) {
            formula.cell.0 = index;
            missing.push(formula);
        }
    }
    for ((index, row, column), result) in folio_calc::calculate(&out, &missing) {
        let sheet = &mut out.sheets[index];
        match (result, sheet.cells.get_mut(&(row, column))) {
            (Ok(value), Some(cell)) => cell.value = value.into_cell(),
            (Err(reason), _) if !sheet.hidden => sheet::uncalculated(&reason.0, &mut reader.ctx),
            _ => {}
        }
    }
    // Charts can refer to the cells of any sheet.
    let sheets = Rc::new(std::mem::take(&mut out.sheets));
    let numbers = styles.formats.iter().map(|format| format.number.clone());
    let source = Source {
        sheets: sheets.clone(),
        numbers: numbers.collect(),
        names,
    };
    let mut sparklines = Vec::new();
    for rest in &rests {
        sparklines.push(sparkline::resolve(
            &rest.sparklines,
            &source,
            &mut reader.ctx,
        ));
    }
    reader.charts.cells = Some(Box::new(move |formula, visible_only| {
        source.read(formula, visible_only)
    }));
    let mut objects = Vec::new();
    for (sheet, rest) in sheets.iter().zip(rests) {
        let mut own = match rest.drawing {
            Some(part) => drawing::read(&mut reader, &part, sheet)?,
            None => Vec::new(),
        };
        if let Some(part) = rest.legacy {
            own.extend(control::read(&mut reader, &part, sheet)?);
        }
        objects.push(own);
    }
    reader.charts.cells = None;
    out.sheets = Rc::unwrap_or_clone(sheets);
    let all = objects.into_iter().zip(sparklines);
    for (sheet, (objects, sparklines)) in out.sheets.iter_mut().zip(all) {
        (sheet.objects, sheet.sparklines) = (objects, sparklines);
    }
    let diagnostics = reader.ctx.diagnostics;
    out.default_font = styles.default_font;
    out.formats = styles.formats;
    out.fonts = styles.fonts;
    Ok((out, diagnostics))
}

/// Content of a sheet that can need the cells of others.
struct Rest {
    /// The part with the drawing.
    drawing: Option<String>,
    /// The part with form controls and embedded objects.
    legacy: Option<String>,
    sparklines: Vec<sparkline::Group>,
    /// Formulas without a stored result.
    missing: Vec<Missing>,
}

/// Reads a sheet, except for what it returns.
fn read_sheet(reader: &mut BodyReader, part: &str, sheet: &mut Sheet, book: &Book) -> Result<Rest> {
    let xml = reader.package.read_xml(part)?;
    let xml = xml.ok_or_else(|| Error::invalid(part, "the part is missing"))?;
    let doc = parse_xml(part, &xml, reader.limits)?;
    let relationships = reader.package.relationships(part)?;
    let root = doc.root_element();
    let missing = sheet::read(root, sheet, book, &relationships, &mut reader.ctx);
    for part in items(child(root, "tableParts"), "tablePart") {
        let target = qualified_attr(part, "id").and_then(|id| relationships.get(id));
        let Some(target) = target.filter(|r| !r.external) else {
            continue;
        };
        let name = &target.target;
        let Some(xml) = reader.package.read_xml(name)? else {
            continue;
        };
        match parse_xml(name, &xml, reader.limits) {
            Err(error) => damaged_part(error, &mut reader.ctx)?,
            Ok(doc) => {
                let root = doc.root_element();
                sheet.tables.extend(table::read(root, book.styles));
                sheet.filters.extend(sheet::filter(root));
            }
        }
    }
    let pivots = relationships.values();
    let mut pivots: Vec<_> = pivots
        .filter(|r| r.kind == "pivotTable" && !r.external)
        .map(|r| r.target.as_str())
        .collect();
    pivots.sort_unstable();
    pivots.dedup();
    for name in pivots {
        let Some(xml) = reader.package.read_xml(name)? else {
            continue;
        };
        match parse_xml(name, &xml, reader.limits) {
            Err(error) => damaged_part(error, &mut reader.ctx)?,
            Ok(doc) => match pivot::read(doc.root_element(), book.styles) {
                Ok(pivot) => sheet.pivots.extend(pivot),
                Err(reason) if !sheet.hidden => {
                    reader.ctx.approximated("xlsx.pivot-table-style", reason);
                }
                Err(_) => {}
            },
        }
    }
    let related = |name| {
        let id = child(root, name).and_then(|n| qualified_attr(n, "id"));
        let target = id.and_then(|id| relationships.get(id));
        let target = target.filter(|r| !r.external);
        target.map(|target| target.target.clone())
    };
    Ok(Rest {
        drawing: related("drawing"),
        legacy: related("legacyDrawing"),
        sparklines: sparkline::read(root, &book.styles.colors),
        missing,
    })
}

/// Applies the names that say what is printed.
fn define(name: Option<&str>, text: &str, sheet: &mut Sheet) {
    let areas = areas(text);
    let print = &mut sheet.print;
    match name {
        Some("_xlnm.Print_Area") => print.areas = areas,
        Some("_xlnm.Print_Titles") => {
            for area in areas {
                if area.right == MAX_COLUMNS - 1 {
                    print.repeated_rows = Some((area.top, area.bottom));
                } else if area.bottom == MAX_ROWS - 1 {
                    print.repeated_columns = Some((area.left, area.right));
                }
            }
        }
        _ => {}
    }
}

/// Reads areas such as `'A, B'!$A$1:$C$5,Sheet2!$A:$B`.
fn areas(text: &str) -> Vec<CellRange> {
    list(text)
        .filter_map(|area| range(area.rsplit('!').next()?))
        .collect()
}

/// Divides a list at its commas, except those in quoted names.
fn list(text: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    text.split(move |c: char| {
        quoted ^= c == '\'';
        c == ',' && !quoted
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_sheets_can_contain_commas() {
        let found = areas("'A, B!'!$A$1:$C$5,Sheet2!$B:$B,#REF!");
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].right, found[0].bottom), (2, 4));
        assert_eq!((found[1].left, found[1].top), (1, 0));
    }
}
