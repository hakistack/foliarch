//! CSV and TSV import.
//!
//! The rules for quotes and the search for the separator follow
//! `ScImportExport` in LibreOffice's `sc/source/ui/docshell/impex.cxx` and
//! `SfxObjectShell::DetectCsvSeparators` in `sfx2/source/doc/objstor.cxx`
//! (MPL-2.0).

mod fields;
mod value;

use std::borrow::Cow;
use std::path::Path;

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use folio_core::sheet::{
    Cell, CellFormat, CellValue, ColumnSpan, ColumnWidth, HorizontalAlign, MAX_COLUMNS, MAX_ROWS,
    MarginText, PageMargins, PrintSetup, Sheet, Workbook,
};
use folio_core::word::{FieldKind, Inline, Paragraph, Run, RunProps};
use folio_core::{DiagnosticKind, Diagnostics, Error, Limits, Result, Twips};

use self::fields::{Fields, separator};
use self::value::{Kind, kind};

/// Longest text in a cell in characters, as in Excel.
const MAX_CHARS: usize = 32_767;
/// Memory that a cell takes besides its text, for the limit.
const CELL_BYTES: u64 = 100;

/// Indices of the formats of cells.
const PLAIN: usize = 0;
const RIGHT: usize = 1;
const LINES: usize = 2;

/// Font of a new sheet in Calc.
const FONT: &str = "Liberation Sans";
const FONT_SIZE: Twips = Twips(200);
/// Width of an empty column of a new sheet in Calc, 1280 twips, in digits of
/// its font.
const EMPTY_WIDTH: ColumnWidth = ColumnWidth::Digits(1280.0 / 111.0);
/// Page margins of a new sheet in Calc, 2 cm, and the room for a header or
/// footer with the space next to it, 0.75 cm.
const MARGIN: i32 = 1134;
const HEADER: i32 = 425;
/// The space between header and cells, 0.25 cm.
const HEADER_GAP: i32 = 142;

/// Reads a table in a text file.
///
/// Fields end at the separator, or at the one that fits the content best if
/// there is none. Values stay as they are written, because the file does not
/// say what is a number and in which language. The page looks like that of a new
/// sheet in LibreOffice, with the name of the file above and the number of the
/// page below.
pub fn import_csv(
    bytes: &[u8],
    delimiter: Option<char>,
    file_name: Option<&str>,
    limits: &Limits,
) -> Result<(Workbook, Diagnostics)> {
    let mut diagnostics = Diagnostics::default();
    let text = decode(bytes, &mut diagnostics);
    let (text, delimiter) = match (declared_separator(&text), delimiter) {
        (Some((own, rest)), None) => (rest, own),
        (_, Some(given)) => (&*text, given),
        (None, None) => (&*text, separator(&text)),
    };

    let name = file_name.and_then(|name| Path::new(name).file_stem()?.to_str());
    let mut sheet = Sheet {
        name: name.unwrap_or("Sheet1").to_owned(),
        default_width: EMPTY_WIDTH,
        ..Default::default()
    };
    let mut memory = 0;
    let mut width = 0;
    for field in Fields::new(text, delimiter) {
        if field.text.is_empty() {
            continue;
        }
        if field.row >= MAX_ROWS {
            let message = format!("rows after number {MAX_ROWS} were dropped");
            diagnostics.report(DiagnosticKind::Unsupported, "csv.rows", message);
            break;
        }
        if field.column >= MAX_COLUMNS {
            let message = format!("columns after number {MAX_COLUMNS} were dropped");
            diagnostics.report(DiagnosticKind::Unsupported, "csv.columns", message);
            continue;
        }
        let text = cut(&field.text, &mut diagnostics);
        memory += CELL_BYTES + text.len() as u64;
        if memory > limits.max_expanded_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_expanded_bytes",
                max: limits.max_expanded_bytes,
            });
        }
        let format = match kind(text) {
            Kind::Number => RIGHT,
            Kind::Formula => {
                diagnostics.report(
                    DiagnosticKind::Approximated,
                    "csv.formula",
                    "a formula is shown instead of its result",
                );
                PLAIN
            }
            Kind::Text if text.contains('\n') => {
                // Only listed rows get higher than usual.
                sheet.rows.entry(field.row).or_default();
                LINES
            }
            Kind::Text => PLAIN,
        };
        width = width.max(field.column + 1);
        let cell = Cell {
            value: CellValue::Text(text.into()),
            formula: None,
            format,
        };
        sheet.cells.insert((field.row, field.column), cell);
    }
    let column = |index| ColumnSpan {
        first: index,
        last: index,
        width: Some(ColumnWidth::Fitted),
        hidden: false,
        format: PLAIN,
    };
    sheet.columns = (0..width).map(column).collect();

    let font = RunProps {
        font: Some(FONT.to_owned()),
        font_east_asia: Some(FONT.to_owned()),
        font_complex: Some(FONT.to_owned()),
        size: Some(FONT_SIZE),
        size_complex: Some(FONT_SIZE),
        ..Default::default()
    };
    sheet.print = page(&sheet.name, &font);
    let plain = CellFormat {
        font: font.clone(),
        ..Default::default()
    };
    let right = CellFormat {
        horizontal: HorizontalAlign::Right,
        ..plain.clone()
    };
    let lines = CellFormat {
        wrap: true,
        ..plain.clone()
    };
    let book = Workbook {
        default_font: font,
        formats: vec![plain, right, lines],
        sheets: vec![sheet],
        ..Default::default()
    };
    Ok((book, diagnostics))
}

/// Whether a file can be a table in text form, so that it makes sense to
/// believe its name.
pub fn is_text(bytes: &[u8]) -> bool {
    if Encoding::for_bom(bytes).is_some() {
        return true;
    }
    let start = &bytes[..bytes.len().min(8192)];
    let is_control = |byte: &&u8| **byte < 0x20 && !b"\t\n\x0B\x0C\r".contains(byte);
    // Some programs write a few of them, such as zero bytes.
    start.iter().filter(is_control).count() * 10 <= start.len()
}

fn decode<'b>(bytes: &'b [u8], diagnostics: &mut Diagnostics) -> Cow<'b, str> {
    if let Some((encoding, length)) = Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[length..]).0;
    }
    if let Some(text) = UTF_8.decode_without_bom_handling_and_without_replacement(bytes) {
        return text;
    }
    diagnostics.report(
        DiagnosticKind::Approximated,
        "csv.encoding",
        "the file does not say its encoding and is not UTF-8; it was read as Windows-1252",
    );
    WINDOWS_1252.decode_without_bom_handling(bytes).0
}

/// The separator that a first line such as `sep=;` declares, and the text after
/// that line, which Excel does not show either.
fn declared_separator(text: &str) -> Option<(char, &str)> {
    let end = text.find(['\r', '\n']).unwrap_or(text.len());
    let (line, rest) = text.split_at(end);
    let line = line
        .strip_prefix('"')
        .map_or(line, |line| line.strip_suffix('"').unwrap_or(line));
    let (key, value) = line.split_at_checked(4)?;
    let mut chars = value.chars();
    let separator = chars.next().filter(|c| *c != '"')?;
    if !key.eq_ignore_ascii_case("sep=") || chars.next().is_some() {
        return None;
    }
    let rest = rest.strip_prefix('\r').unwrap_or(rest);
    Some((separator, rest.strip_prefix('\n').unwrap_or(rest)))
}

fn cut<'t>(text: &'t str, diagnostics: &mut Diagnostics) -> &'t str {
    let Some((end, _)) = text.char_indices().nth(MAX_CHARS) else {
        return text;
    };
    let message = format!("text in a cell was cut after {MAX_CHARS} characters");
    diagnostics.report(DiagnosticKind::Unsupported, "csv.text-length", message);
    &text[..end]
}

/// The page of a new sheet in Calc (`ScStyleSheetPool::CreateStandardStyles`).
fn page(name: &str, font: &RunProps) -> PrintSetup {
    let text = |content| MarginText {
        parts: [
            Vec::new(),
            vec![Paragraph {
                runs: vec![Run {
                    props: font.clone(),
                    content,
                    ..Default::default()
                }],
                mark: font.clone(),
                ..Default::default()
            }],
            Vec::new(),
        ],
        height: Twips(HEADER - HEADER_GAP),
    };
    let number = vec![
        Inline::Text("Page ".to_owned()),
        Inline::Field(FieldKind::Page(None)),
    ];
    let cells = MARGIN + HEADER;
    PrintSetup {
        margins: [MARGIN, cells, MARGIN, cells].map(Twips),
        header_margins: [Twips(MARGIN); 2],
        odd: PageMargins {
            header: text(vec![Inline::Text(name.to_owned())]),
            footer: text(number),
        },
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_line_can_declare_the_separator() {
        assert_eq!(declared_separator("sep=;\r\na"), Some((';', "a")));
        assert_eq!(declared_separator("\"SEP=|\"\na"), Some(('|', "a")));
        assert_eq!(declared_separator("sep=\t"), Some(('\t', "")));
        for text in ["sep=", "sep=;;\n", "separator\n", "sép=;", ""] {
            assert_eq!(declared_separator(text), None, "{text}");
        }
    }
}
