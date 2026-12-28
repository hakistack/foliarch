//! OpenDocument import.

mod anchor;
mod body;
mod cell;
mod chart;
mod condition;
mod connector;
mod control;
mod document;
mod formula;
mod geometry;
mod graphic;
mod list;
mod marker;
mod master;
mod math;
mod measure;
mod number;
mod object;
mod page;
mod paragraph;
mod presentation;
mod shape_text;
mod sheet;
mod slide_table;
mod source;
mod style;
mod table;
mod text;
mod xml;

use std::collections::HashMap;

use foliarch_core::sheet::{Surroundings, Workbook};
use foliarch_core::word::Metadata;
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result};
use foliarch_package::{Package, decode_xml, parse_xml};
use roxmltree::{Document, Node};

use self::cell::{Formats, USUAL};
use self::graphic::Files;
use self::object::Objects;
use self::sheet::{Reader, uncalculated};
use self::source::Source;
use self::style::{Styles, lists};
use self::text::Facts;
use self::xml::{child, children, get, is, local, number};

pub use self::document::import_odt;
pub use self::presentation::import_odp;

const CONTENT: &str = "content.xml";
const STYLES: &str = "styles.xml";
const META: &str = "meta.xml";

/// The parts of a document that text and tables need.
struct Parts<'a> {
    /// There is none for a document in a single XML file.
    package: Option<Package<'a>>,
    content: String,
    styles: Option<String>,
    meta: Option<String>,
}

/// Whether bytes are a document in a single XML file, and its type.
pub fn flat_type(bytes: &[u8]) -> Option<String> {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(8192)]);
    let start = start.trim_start_matches('\u{FEFF}').trim_start();
    if !start.starts_with('<') {
        return None;
    }
    let root = &start[start.find("<office:document")?..];
    let root = &root[..root.find('>').unwrap_or(root.len())];
    let (_, value) = root.split_once("office:mimetype=")?;
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    Some(value[1..].split(quote).next()?.to_owned())
}

fn open<'a>(bytes: &'a [u8], limits: &'a Limits) -> Result<Parts<'a>> {
    if !bytes.starts_with(b"PK") {
        if bytes.len() as u64 > limits.max_input_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_input_bytes",
                max: limits.max_input_bytes,
            });
        }
        return Ok(Parts {
            package: None,
            content: decode_xml(CONTENT, bytes.to_vec())?,
            styles: None,
            meta: None,
        });
    }
    let mut package = Package::open(bytes, limits)?;
    let manifest = package.read("META-INF/manifest.xml")?.unwrap_or_default();
    let mark = b"encryption-data";
    if manifest.windows(mark.len()).any(|part| part == mark) {
        return Err(Error::Encrypted);
    }
    let content = package.read_xml(CONTENT)?;
    Ok(Parts {
        content: content.ok_or_else(|| Error::invalid(CONTENT, "the part is missing"))?,
        styles: package.read_xml(STYLES)?,
        // Damaged metadata does not matter.
        meta: package.read_xml(META).ok().flatten(),
        package: Some(package),
    })
}

/// Reads an ODS file, or one in a single XML file, into the model of
/// spreadsheets.
///
/// Formulas keep the results that the document stores. Those without one are
/// calculated.
///
/// # Errors
///
/// Fails if the file is damaged, is encrypted or exceeds one of the limits.
pub fn import_ods(
    bytes: &[u8],
    around: &Surroundings,
    limits: &Limits,
) -> Result<(Workbook, Diagnostics)> {
    let parts = open(bytes, limits)?;
    let content = parse_xml(CONTENT, &parts.content, limits)?;
    let content = content.root_element();
    let mut diagnostics = Diagnostics::default();
    let styles = optional(STYLES, parts.styles.as_deref(), limits, &mut diagnostics)?;
    let meta = optional(META, parts.meta.as_deref(), limits, &mut diagnostics)?;
    // A single file has everything in one root.
    let common = styles.as_ref().map_or(content, |doc| doc.root_element());
    let meta = meta.as_ref().map_or(content, |doc| doc.root_element());
    let body = child(content, "office:body");
    let book = body.and_then(|n| child(n, "office:spreadsheet"));
    let book = book.ok_or_else(|| Error::invalid(CONTENT, "not a spreadsheet"))?;

    const SHARED: &[&str] = &["office:font-face-decls", "office:styles"];
    const OWN: &[&str] = &["office:font-face-decls", "office:automatic-styles"];
    const MASTERS: &[&str] = &["office:automatic-styles", "office:master-styles"];
    let master_styles = Styles::read(lists(common, SHARED).chain(lists(common, MASTERS)));
    let mut cell_styles = Styles::read(lists(common, SHARED).chain(lists(content, OWN)));
    cell_styles.add_formats(&master_styles);

    let metadata = child(meta, "office:meta").map(metadata).unwrap_or_default();
    let settings = child(book, "table:calculation-settings");
    let start = settings.and_then(|n| child(n, "table:null-date"));
    let start = start.and_then(|n| get(n, "table:date-value"));
    let date_1904 = start == Some("1904-01-01");
    if !matches!(start, None | Some("1899-12-30" | "1904-01-01")) {
        let message = "dates that count from another day than usual can be wrong";
        diagnostics.report(DiagnosticKind::Approximated, "odf.null-date", message);
    }

    let usual = cell_styles.chain("table-cell", Some(USUAL));
    let font = cell::font(&cell_styles, &usual);
    let formats = Formats::new(&cell_styles, &mut diagnostics);
    let mut reader = Reader {
        styles: &cell_styles,
        master_styles: &master_styles,
        formats,
        font: font.clone(),
        title: metadata.title.clone(),
        around,
        date_1904,
        // Older programs only write conditions in styles, newer ones both.
        has_conditions: book
            .descendants()
            .any(|n| is(n, "loext:conditional-formats")),
        limits,
        memory: 0,
        diagnostics,
    };
    let mut out = Workbook {
        metadata,
        date_1904,
        default_font: font,
        fonts: Styles::font_info(lists(common, &OWN[..1]).chain(lists(content, &OWN[..1]))),
        now: around.now,
        truth_is_number: true,
        decimals: usual
            .styles
            .last()
            .and_then(|n| child(*n, "style:table-cell-properties"))
            .and_then(|n| number(n, "style:decimal-places")),
        ..Default::default()
    };
    let mut missing = Vec::new();
    let mut drawings = Vec::new();
    for table in children(Some(book), "table:table") {
        // Copies of the cells of other files, which only formulas need.
        if get(table, "table:name").is_some_and(|name| name.starts_with("'file:")) {
            continue;
        }
        let own = reader.read(table)?;
        let index = out.sheets.len();
        missing.extend(own.missing.into_iter().map(|mut formula| {
            formula.cell.0 = index;
            formula
        }));
        if let Some(n) = child(table, "table:named-expressions") {
            names(n, Some(index), &mut out.names);
        }
        drawings.push((own.drawings, own.shows));
        out.sheets.push(own.sheet);
    }
    if let Some(n) = child(book, "table:named-expressions") {
        names(n, None, &mut out.names);
    }
    // If no sheet at all would be printed, all are.
    let mut shown = out.sheets.iter().filter(|sheet| !sheet.hidden);
    if shown.all(|sheet| sheet.print.is_off) {
        out.sheets
            .iter_mut()
            .for_each(|sheet| sheet.print.is_off = false);
    }
    out.formats = std::mem::take(&mut reader.formats.list);
    let mut diagnostics = reader.diagnostics;
    for ((index, row, column), result) in foliarch_calc::calculate(&out, &missing) {
        let sheet = &mut out.sheets[index];
        match (result, sheet.cells.get_mut(&(row, column))) {
            (Ok(value), Some(cell)) => cell.value = value.into_cell(),
            (Err(reason), _) if !sheet.hidden => uncalculated(&reason.0, &mut diagnostics),
            _ => {}
        }
    }
    // Charts show the results of formulas.
    let mut files = Files::new(parts.package, limits);
    let mut objects = Vec::new();
    for (index, (own, shows)) in drawings.iter().enumerate() {
        let sheet = &out.sheets[index];
        if own.is_empty() || sheet.hidden {
            objects.push(Vec::new());
            continue;
        }
        let mut reader = Objects {
            styles: &cell_styles,
            source: Source {
                sheets: &out.sheets,
                formats: &out.formats,
            },
            sheet: index,
            facts: Facts {
                sheet: &sheet.name,
                slide: None,
                title: out.metadata.title.as_deref(),
                around,
            },
            shows: *shows,
            in_text: false,
            default_tab: None,
            adds_spacing: false,
            back: None,
            master: "",
            shapes: HashMap::new(),
            files: &mut files,
            diagnostics: &mut diagnostics,
        };
        objects.push(reader.read(own)?);
    }
    for (sheet, objects) in out.sheets.iter_mut().zip(objects) {
        sheet.objects = objects;
    }
    Ok((out, diagnostics))
}

/// Parses a part without which the document still makes sense.
fn optional<'x>(
    part: &str,
    xml: Option<&'x str>,
    limits: &Limits,
    diagnostics: &mut Diagnostics,
) -> Result<Option<Document<'x>>> {
    match xml.map(|xml| parse_xml(part, xml, limits)) {
        None => Ok(None),
        Some(Ok(doc)) => Ok(Some(doc)),
        Some(Err(error @ Error::LimitExceeded { .. })) => Err(error),
        Some(Err(error)) => {
            let message = format!("{part} was left out: {error}");
            diagnostics.report(DiagnosticKind::Malformed, "odf.damaged-part", message);
            Ok(None)
        }
    }
}

/// Reads names of areas and formulas.
fn names(n: Node, sheet: Option<usize>, out: &mut HashMap<(Option<usize>, String), String>) {
    for n in n.children() {
        let text = match local(n, "table") {
            "named-range" => get(n, "table:cell-range-address").and_then(formula::named_area),
            "named-expression" => get(n, "table:expression").and_then(formula::translate),
            _ => None,
        };
        if let (Some(name), Some(text)) = (get(n, "table:name"), text) {
            out.insert((sheet, name.to_lowercase()), text);
        }
    }
}

fn metadata(n: Node) -> Metadata {
    let text = |name| {
        let text = child(n, name)?.text()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let words = n.children().filter(|n| is(*n, "meta:keyword"));
    let words: Vec<_> = words.filter_map(|n| n.text()).collect();
    Metadata {
        title: text("dc:title"),
        author: text("meta:initial-creator").or_else(|| text("dc:creator")),
        subject: text("dc:subject"),
        keywords: (!words.is_empty()).then(|| words.join(", ")),
        language: text("dc:language"),
    }
}
