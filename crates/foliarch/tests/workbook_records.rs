//! What the pages of binary workbooks of newer versions (XLSB) show. The parts
//! are built from the records of MS-XLSB.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use common::{codes, zip};
use foliarch::layout::{FontLibrary, Item, layout_workbook};
use foliarch::{ConvertOptions, Engine, Format};
use foliarch_core::word::Rgb;

const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";

/// Kinds of records, by their names in MS-XLSB.
const ROW: u16 = 0;
const RK: u16 = 2;
const BOOL: u16 = 4;
const REAL: u16 = 5;
const TEXT: u16 = 6;
const SHARED_TEXT: u16 = 7;
const FORMULA_TEXT: u16 = 8;
const FORMULA_NUMBER: u16 = 9;
const FORMULA_ERROR: u16 = 11;
const TABLE_PART: u16 = 661;

/// Where a formula says that it is always calculated.
const ALWAYS: u16 = 2;

fn shorts(values: &[u16]) -> Vec<u8> {
    let bytes = values.iter().flat_map(|value| value.to_le_bytes());
    bytes.collect()
}

fn longs(values: &[u32]) -> Vec<u8> {
    let bytes = values.iter().flat_map(|value| value.to_le_bytes());
    bytes.collect()
}

/// Text after its length.
fn text(text: &str) -> Vec<u8> {
    let units: Vec<_> = text.encode_utf16().collect();
    [longs(&[units.len() as u32]), shorts(&units)].concat()
}

fn record(kind: u16, content: impl AsRef<[u8]>) -> Vec<u8> {
    let content = content.as_ref();
    let mut out = match kind {
        0..0x80 => vec![kind as u8],
        _ => vec![kind as u8 | 0x80, (kind >> 7) as u8],
    };
    let mut len = content.len();
    while len >= 0x80 {
        out.push(len as u8 | 0x80);
        len >>= 7;
    }
    out.push(len as u8);
    out.extend(content);
    out
}

fn row(number: u32) -> Vec<u8> {
    record(ROW, [longs(&[number, 0]), vec![0; 5]].concat())
}

fn cell(kind: u16, column: u32, format: u32, content: impl AsRef<[u8]>) -> Vec<u8> {
    record(kind, [&longs(&[column, format]), content.as_ref()].concat())
}

fn number(column: u32, value: f64) -> Vec<u8> {
    cell(REAL, column, 0, value.to_le_bytes())
}

/// What follows the result of a formula.
fn formula(flags: u16, tokens: &[u8]) -> Vec<u8> {
    let len = longs(&[tokens.len() as u32]);
    [&shorts(&[flags])[..], &len, tokens, &[0; 4]].concat()
}

#[derive(Default)]
struct Xlsb {
    /// Records with cells.
    cells: Vec<u8>,
    /// Records after the cells.
    after: Vec<u8>,
    texts: &'static [&'static str],
    /// Records of a table, which is the part `table` of the sheet.
    table: Option<Vec<u8>>,
}

impl Xlsb {
    fn new(records: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self {
            cells: records.into_iter().flatten().collect(),
            ..Default::default()
        }
    }

    fn build(&self) -> Vec<u8> {
        let list = |items: &[(&str, &str)]| {
            let items = items.iter().map(|(kind, target)| {
                format!(r#"<Relationship Id="{kind}" Type="{RELATIONSHIPS}/{kind}" Target="{target}.bin"/>"#)
            });
            let items: String = items.collect();
            format!(r#"<Relationships xmlns="{PACKAGE}/relationships">{items}</Relationships>"#)
        };
        let sheet = [longs(&[0, 1]), text("worksheet"), text("Data")].concat();
        let book = [record(131, []), record(156, sheet), record(132, [])];
        let part = [
            record(129, []),
            record(145, []),
            self.cells.clone(),
            record(146, []),
            self.after.clone(),
            record(130, []),
        ];
        let texts = self.texts.iter();
        let texts = texts.map(|own| record(19, [vec![0], text(own)].concat()));
        let texts = [record(159, [0; 8])].into_iter().chain(texts);
        let font = [
            shorts(&[200, 0, 400, 0]),
            vec![0; 4 + 8 + 1],
            text("Liberation Sans"),
        ];
        let format = |number| record(47, shorts(&[0, number, 0, 0, 0, 0, 0, 0]));
        let styles = [
            record(278, []),
            record(44, [shorts(&[170]), text("0.0%")].concat()),
            record(43, font.concat()),
            record(45, [0; 68]),
            record(46, [0; 51]),
            record(617, [0; 4]),
            format(0),
            format(170),
            record(618, []),
            record(279, []),
        ];
        let types = format!(
            r#"<Types xmlns="{PACKAGE}/content-types"><Default Extension="bin" ContentType="application/vnd.ms-excel.sheet.binary.macroEnabled.main"/></Types>"#
        );
        let parts = [
            ("worksheet", "sheet"),
            ("sharedStrings", "texts"),
            ("styles", "styles"),
        ];
        let mut files = vec![
            ("[Content_Types].xml".into(), types.into_bytes()),
            (
                "_rels/.rels".into(),
                list(&[("officeDocument", "book")]).into(),
            ),
            ("_rels/book.bin.rels".into(), list(&parts).into()),
            ("book.bin".into(), book.concat()),
            ("sheet.bin".into(), part.concat()),
            ("texts.bin".into(), texts.collect::<Vec<_>>().concat()),
            ("styles.bin".into(), styles.concat()),
        ];
        if let Some(table) = &self.table {
            let parts = list(&[("table", "table")]);
            files.push(("_rels/sheet.bin.rels".into(), parts.into()));
            files.push(("table.bin".into(), table.clone()));
        }
        zip(files)
    }

    fn text(&self) -> (String, Vec<&'static str>) {
        let engine = Engine::builder().build();
        let options = ConvertOptions::new(Format::Txt);
        let (text, found) = engine.convert(&self.build(), &options).unwrap();
        let text = String::from_utf8(text).unwrap().trim_end().to_owned();
        (text, codes(found.diagnostics.iter()))
    }
}

#[test]
fn cells_show_their_stored_content_in_their_format() {
    // 12.34 as a whole number that is a hundred times too large.
    let short = (1234u32 << 2 | 3).to_le_bytes();
    let made = [text("made"), formula(0, &[0x1D, 1])].concat();
    let book = Xlsb {
        texts: &["one", "two"],
        ..Xlsb::new([
            row(0),
            cell(SHARED_TEXT, 0, 0, longs(&[1])),
            cell(REAL, 1, 1, 0.125f64.to_le_bytes()),
            cell(RK, 2, 0, short),
            cell(BOOL, 3, 0, [1]),
            cell(TEXT, 4, 0, text("ñandú")),
            cell(FORMULA_ERROR, 5, 0, [vec![7], formula(0, &[])].concat()),
            cell(FORMULA_TEXT, 6, 0, made),
            // Some programs only write the number of a row.
            record(ROW, longs(&[1])),
            number(1, 5.0),
        ])
    };
    let expected = "two\t12.5%\t12.34\tTRUE\tñandú\t#DIV/0!\tmade\n5";
    assert_eq!(book.text(), (expected.into(), vec![]));
}

/// A table `Sales` in A1:A3 with one column.
fn sales() -> Vec<u8> {
    let head = [
        longs(&[0, 2, 0, 0, 0, 7, 1, 0]),
        vec![0; 32],
        text("Sales"),
        text("Sales"),
    ];
    let column = [vec![0; 24], text("Amount"), text("")];
    let parts = [
        record(343, head.concat()),
        record(347, column.concat()),
        record(344, []),
    ];
    parts.concat()
}

#[test]
fn formulas_are_calculated_only_if_no_result_is_stored() {
    // SUM(Sales[Amount])
    let mut sum = vec![0x18, 0x19];
    sum.extend(shorts(&[0, 0x11, 7, 0, 0, 0]));
    sum.extend([0x42, 1, 4, 0]);
    // IFERROR(B1/0,"none"), whose function older workbooks do not have.
    let mut caught = vec![0x44];
    caught.extend(shorts(&[0, 0, 1, 0x1E, 0]));
    caught.splice(7.., [0x1E, 0, 0, 0x06, 0x17, 4, 0]);
    caught.extend(shorts(&[110, 111, 110, 101]));
    caught.extend([0x42, 2, 0xE0, 1]);
    let book = |result: &str| {
        let head = cell(TEXT, 0, 0, text("Amount"));
        let results = [result, ""].map(text);
        let [first, second] = [(sum.clone(), 0), (caught.clone(), 1)]
            .map(|(tokens, i)| [&results[i][..], &formula(ALWAYS, &tokens)].concat());
        Xlsb {
            table: Some(sales()),
            after: record(TABLE_PART, text("table")),
            ..Xlsb::new([
                row(0),
                head,
                cell(FORMULA_TEXT, 1, 0, first),
                cell(FORMULA_TEXT, 2, 0, second),
                row(1),
                number(0, 3.0),
                row(2),
                number(0, 4.5),
            ])
        }
        .text()
    };
    assert_eq!(book(""), ("Amount\t7.5\tnone\n3\n4.5".into(), vec![]));
    assert_eq!(book("old").0, "Amount\told\n3\n4.5");
}

#[test]
fn damaged_records_are_left_out_and_reported() {
    let cut = cell(TEXT, 1, 0, longs(&[900, 0]));
    let endless = record(FORMULA_NUMBER, longs(&[2, 0, 0, 0]));
    let book = Xlsb::new([row(0), number(0, 1.0), cut, endless, number(3, 4.0)]);
    let expected = ("1\t4".into(), vec!["xlsx.damaged-record"]);
    assert_eq!(book.text(), expected);
    // Merged cells in a column that no sheet has.
    let mut book = Xlsb::new([row(0), number(0, 1.0)]);
    book.after = record(176, longs(&[0, 0, 0, u32::MAX]));
    assert_eq!(book.text(), ("1".into(), vec!["xlsx.damaged-record"]));
    // The file ends within the sheet.
    let mut book = Xlsb::new([row(0), number(0, 1.0), row(1), number(0, 2.0)]);
    book.after = vec![5, 200];
    assert_eq!(book.text().0, "1\n2");
    assert_eq!(book.text().1, ["xlsx.damaged-record"]);
}

#[test]
fn newer_data_bars_add_to_the_colour_of_older_ones() {
    let rgb = |[red, green, blue]: [u8; 3]| vec![5, 0xFF, 0, 0, red, green, blue, 0xFF];
    let id = [7; 16];
    // Cells A1:A2 have a rule of priority 1 with bars from the lowest to the
    // highest value.
    let limit = |kind| [longs(&[kind, 0, 0, 0, 1, 0])].concat();
    let rule = [
        longs(&[4, 3, u32::MAX, 1, 0]),
        vec![0; 22],
        longs(&[u32::MAX]),
    ];
    let older = [
        record(461, longs(&[1, 0, 1, 0, 1, 0, 0])),
        record(463, rule.concat()),
        record(467, [10, 90, 1]),
        record(471, limit(2)),
        record(471, limit(3)),
        record(564, rgb([0, 0, 255])),
        record(468, []),
        record(1146, [&[0; 4][..], &id].concat()),
        record(464, []),
        record(462, []),
    ];
    let rule = [
        longs(&[0, 4, 0, 0, u32::MAX, 0]),
        vec![0; 26],
        id.to_vec(),
        vec![0; 4],
    ];
    let newer_limit = |kind| [longs(&[0, kind, 0, 0, 0, 0, 0])].concat();
    let area = longs(&[2, 1, 2, 1, 0, 1, 0, 0]);
    let newer = [
        record(1046, [area, longs(&[1, 0])].concat()),
        record(1048, rule.concat()),
        // Without a gradient, and with a colour of its own for negative bars.
        record(1051, [&[0; 4][..], &[0, 100, 1, 0, 0, 4, 0]].concat()),
        record(1050, newer_limit(8)),
        record(1050, newer_limit(9)),
        record(1055, [vec![0; 4], rgb([255, 0, 0])].concat()),
        // The colour of the axis.
        record(1055, [vec![0; 4], rgb([0, 255, 0])].concat()),
        record(1156, []),
        record(1049, []),
        record(1047, []),
    ];
    let book = Xlsb {
        after: [older.concat(), newer.concat()].concat(),
        ..Xlsb::new([row(0), number(0, 5.0), row(1), number(0, -5.0)])
    };
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf);
    let (book, _) = engine.read_workbook(&book.build(), &options).unwrap();
    let fonts = FontLibrary::new(true, &[""; 0]).unwrap();
    let (layout, _) = layout_workbook(&book, &fonts, engine.limits(), false).unwrap();
    let items = layout.pages[0].items.iter();
    let bars = items.filter_map(|item| match item {
        Item::Rect(_, color) => Some(*color),
        Item::Path(_, outline) => outline.fill.as_ref()?.color(),
        _ => None,
    });
    let bars: Vec<_> = bars.collect();
    assert_eq!(bars, [Rgb(0, 0, 255), Rgb(255, 0, 0)]);
}
