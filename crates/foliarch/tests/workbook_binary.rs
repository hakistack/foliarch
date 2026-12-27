//! What the pages of Excel 97 to 2003 workbooks show, and where. The workbooks
//! are built from the records of MS-XLS.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::io::{Cursor, Write};
use std::sync::LazyLock;

use common::{Word, close, codes, find_words, flatten_pages, word};
use foliarch::layout::{FontLibrary, Layout, layout_workbook};
use foliarch::{ConvertOptions, Engine, Error, Format};

/// Margins of one inch on paper of the size A4.
const LEFT: f32 = 1440.0;
const PAPER: [f32; 2] = [11906.0, 16838.0];
/// Width of a column of 10 digits in Liberation Sans of 10 points.
const COLUMN: f32 = 1112.0;

/// Kinds of records, by their names in MS-XLS.
const FORMULA: u16 = 0x06;
const EOF: u16 = 0x0A;
const HEADER: u16 = 0x14;
const ROW_BREAKS: u16 = 0x1B;
const CONTINUE: u16 = 0x3C;
const OBJ: u16 = 0x5D;
const COL_INFO: u16 = 0x7D;
const SETUP: u16 = 0xA1;
const MSO_DRAWING: u16 = 0xEC;
const LABEL_SST: u16 = 0xFD;
const TXO: u16 = 0x1B6;
const VIEW_BEGIN: u16 = 0x1AA;
const VIEW_END: u16 = 0x1AB;
const NUMBER: u16 = 0x203;
const BOOL_ERR: u16 = 0x205;
const STRING: u16 = 0x207;
const RK: u16 = 0x27E;
const SHARED_FORMULA: u16 = 0x4BC;
const HEADER_FOOTER: u16 = 0x89C;

/// Numbers one after the other with two bytes each.
fn shorts(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn record(kind: u16, content: impl AsRef<[u8]>) -> Vec<u8> {
    let content = content.as_ref();
    [&shorts(&[kind, content.len() as u16]), content].concat()
}

/// Text with a length of two bytes and one byte for each character.
fn long_text(text: &str) -> Vec<u8> {
    [&shorts(&[text.len() as u16])[..], &[0], text.as_bytes()].concat()
}

/// Text with a length of one byte.
fn short_text(text: &str) -> Vec<u8> {
    [&[text.len() as u8, 0], text.as_bytes()].concat()
}

fn number([row, column]: [u16; 2], format: u16, value: f64) -> Vec<u8> {
    let content = [shorts(&[row, column, format]), value.to_le_bytes().into()];
    record(NUMBER, content.concat())
}

/// A cell with one of the shared texts.
fn text([row, column]: [u16; 2], index: u16) -> Vec<u8> {
    record(LABEL_SST, shorts(&[row, column, 0, index, 0]))
}

fn formula([row, column]: [u16; 2], result: [u8; 8], tokens: &[u8]) -> Vec<u8> {
    let start = shorts(&[row, column, 0]);
    let end = shorts(&[0, 0, 0, tokens.len() as u16]);
    record(FORMULA, [&start, &result[..], &end, tokens].concat())
}

/// The start of a part of the stream.
fn start(kind: u16) -> Vec<u8> {
    record(0x809, shorts(&[0x600, kind, 0, 0, 0, 0, 0, 0]))
}

/// Margins of an inch, half an inch before headers, and the size of the paper.
fn page() -> Vec<u8> {
    let inch = 1f64.to_le_bytes();
    let half = 0.5f64.to_le_bytes();
    let margins = (0x26..=0x29).flat_map(|kind| record(kind, inch));
    let paper = shorts(&[9, 100, 1, 1, 1, 2, 300, 300]);
    let setup = [&paper, &half[..], &half, &shorts(&[1])].concat();
    margins.chain(record(SETUP, setup)).collect()
}

#[derive(Default)]
struct Xls {
    /// Records of the sheets, and whether a sheet is a chart.
    sheets: Vec<(Vec<u8>, bool)>,
    texts: &'static [&'static str],
    /// Codes of the cell formats from number 1 on.
    formats: &'static [&'static str],
    /// Records for the whole workbook.
    globals: Vec<u8>,
}

impl Xls {
    /// A workbook with one sheet, whose columns are 10 digits wide.
    fn new(records: impl IntoIterator<Item = Vec<u8>>) -> Self {
        let mut sheet = page();
        sheet.extend(record(COL_INFO, shorts(&[0, 255, 2560, 0, 0, 0])));
        sheet.extend(records.into_iter().flatten());
        Self {
            sheets: vec![(sheet, false)],
            ..Default::default()
        }
    }

    fn stream(&self) -> Vec<u8> {
        let mut out = [start(5), self.globals.clone()].concat();
        let font = [&shorts(&[200, 0, 0x7FFF, 400, 0])[..], &[0; 4]].concat();
        out.extend(record(0x31, [font, short_text("Liberation Sans")].concat()));
        // The style of all cells, then their formats.
        out.extend(record(
            0xE0,
            shorts(&[0, 0, 0xFFF5, 0x20, 0, 0, 0, 0, 0, 0x20C0]),
        ));
        for (number, code) in (170..).zip(self.formats) {
            out.extend(record(0x41E, [shorts(&[number]), long_text(code)].concat()));
            let format = [0, number, 1, 0x20, 0, 0, 0, 0, 0, 0x20C0];
            out.extend(record(0xE0, shorts(&format)));
        }
        // The workbook itself, as what references to sheets go through.
        out.extend(record(0x1AE, shorts(&[1, 0x401])));
        out.extend(record(0x17, shorts(&[1, 0, 0, 0])));
        let count = (self.texts.len() as u32).to_le_bytes();
        let texts = self.texts.iter().flat_map(|text| long_text(text));
        let texts = count.into_iter().chain(count).chain(texts);
        out.extend(record(0xFC, texts.collect::<Vec<_>>()));

        let names = (1..=self.sheets.len()).map(|number| short_text(&format!("Sheet{number}")));
        let names: Vec<_> = names.collect();
        let list: usize = names.iter().map(|name| 4 + 6 + name.len()).sum();
        let mut at = out.len() + list + 4;
        let mut parts = Vec::new();
        for ((records, is_chart), name) in self.sheets.iter().zip(names) {
            let place = (at as u32).to_le_bytes();
            let kind = [0, if *is_chart { 2 } else { 0 }];
            out.extend(record(0x85, [&place[..], &kind, &name].concat()));
            let part = [
                start(if *is_chart { 0x20 } else { 0x10 }),
                records.clone(),
                record(EOF, []),
            ]
            .concat();
            at += part.len();
            parts.push(part);
        }
        out.extend(record(EOF, []));
        out.extend(parts.concat());
        out
    }

    fn build(&self) -> Vec<u8> {
        container("/Workbook", &self.stream())
    }

    fn pages(&self) -> Layout<'static> {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        let options = ConvertOptions::new(Format::Pdf);
        let (book, _) = engine.read_workbook(&self.build(), &options).unwrap();
        let (mut layout, _) = layout_workbook(&book, &LIBRARY, engine.limits(), false).unwrap();
        flatten_pages(&mut layout);
        layout
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
    }

    fn text(&self) -> (String, Vec<&'static str>) {
        let engine = Engine::builder().build();
        let options = ConvertOptions::new(Format::Txt);
        let (text, found) = engine.convert(&self.build(), &options).unwrap();
        let text = String::from_utf8(text).unwrap().trim_end().to_owned();
        (text, codes(found.diagnostics.iter()))
    }
}

fn container(name: &str, stream: &[u8]) -> Vec<u8> {
    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    file.create_stream(name).unwrap().write_all(stream).unwrap();
    file.into_inner().into_inner()
}

#[test]
fn cells_show_their_stored_content_in_their_format() {
    // 12.34 as a whole number that is a hundred times too large, and the
    // result of a formula whose text is in the next record.
    let short = (1234u32 << 2 | 3).to_le_bytes();
    let later = [0, 0, 0, 0, 0, 0, 0xFF, 0xFF];
    let book = Xls {
        texts: &["one", "two"],
        formats: &["0.00%", "0.0"],
        ..Xls::new([
            text([0, 0], 1),
            number([0, 1], 1, 0.125),
            record(RK, [shorts(&[0, 2, 2]), short.into()].concat()),
            record(BOOL_ERR, [&shorts(&[0, 3, 0])[..], &[1, 0]].concat()),
            record(BOOL_ERR, [&shorts(&[0, 4, 0])[..], &[7, 1]].concat()),
            formula([0, 5], later, &[0x17, 1, 0, b'x']),
            record(STRING, long_text("made")),
        ])
    };
    let expected = "two\t12.50%\t12.3\tTRUE\t#DIV/0!\tmade";
    assert_eq!(book.text(), (expected.into(), vec![]));
}

#[test]
fn formulas_are_only_calculated_if_the_workbook_has_no_results() {
    // Every cell of column B is twice the one at its left.
    let double = [0x4C, 0, 0, 0xFF, 0xC0, 0x1E, 2, 0, 5];
    let shared = [&shorts(&[0, 1])[..], &[1, 1, 0, 2], &shorts(&[9]), &double].concat();
    let refers = [0x01, 0, 0, 1, 0];
    let rows = |result: f64| {
        Xls::new([
            number([0, 0], 0, 3.0),
            number([1, 0], 0, 4.5),
            formula([0, 1], result.to_le_bytes(), &refers),
            record(SHARED_FORMULA, &shared),
            formula([1, 1], [0; 8], &refers),
        ])
    };
    assert_eq!(rows(0.0).text().0, "3\t6\n4.5\t9");
    assert_eq!(rows(7.0).text().0, "3\t7\n4.5\t0");
}

#[test]
fn settings_of_named_views_do_not_count() {
    let top = |text: &str| record(HEADER, long_text(text));
    let book = Xls {
        texts: &["first", "second"],
        ..Xls::new([
            top("&Lown"),
            text([0, 0], 0),
            text([1, 0], 1),
            record(VIEW_BEGIN, []),
            top("&Lother"),
            record(ROW_BREAKS, shorts(&[1, 1, 0, 255])),
            record(VIEW_END, []),
        ])
    };
    let words = book.words();
    let shown: Vec<_> = words
        .iter()
        .map(|word| (word.page, &word.text[..]))
        .collect();
    assert_eq!(shown, [(0, "own"), (0, "first"), (0, "second")]);
}

#[test]
fn columns_without_a_width_are_a_multiple_of_eight_pixels() {
    let sheet = [
        record(0x55, shorts(&[10])),
        text([0, 0], 0),
        text([0, 1], 0),
    ];
    let book = Xls {
        sheets: vec![(sheet.concat(), false)],
        texts: &["here"],
        ..Default::default()
    };
    let words = book.words();
    // Ten digits of 7 pixels and 5 more are 75, which become 80, or 60 points.
    let width = words[1].x - words[0].x;
    assert!((width - 1200.0).abs() < 1.0, "{width}");
}

#[test]
fn headers_are_as_wide_as_the_cells_only_if_the_workbook_says_so() {
    let book = |more: Vec<u8>| {
        let header = record(HEADER, long_text("&Lstart&Rend"));
        Xls {
            texts: &["cell"],
            ..Xls::new([header, text([0, 0], 0), more])
        }
        .words()
    };
    let words = book(vec![]);
    assert!(close(word(&words, "start").x, 1080.0));
    assert!(close(word(&words, "end").end, PAPER[0] - 1080.0));
    let aligned = [&[0; 28][..], &shorts(&[8, 0, 0, 0, 0])].concat();
    let words = book(record(HEADER_FOOTER, aligned));
    assert!(close(word(&words, "start").x, LEFT));
    assert!(close(word(&words, "end").end, PAPER[0] - LEFT));
}

/// A record of a drawing.
fn art(version: u16, kind: u16, content: &[u8]) -> Vec<u8> {
    let len = (content.len() as u32).to_le_bytes();
    [&shorts(&[version, kind])[..], &len, content].concat()
}

#[test]
fn a_text_box_is_where_its_cells_are() {
    // From cell B2 to the start of D4, with the text in the middle of the top.
    let anchor = shorts(&[2, 1, 0, 1, 0, 3, 0, 3, 0]);
    let shape = [1025u32, 0xA00].map(u32::to_le_bytes).concat();
    let mut inside = art(202 << 4 | 2, 0xF00A, &shape);
    inside.extend(art(0, 0xF010, &anchor));
    inside.extend(art(0, 0xF011, &[]));
    let after = art(0, 0xF00D, &[]);
    // The text comes after the record of the object.
    let whole = [&inside[..], &after].concat();
    let first = [0u32, 5].map(u32::to_le_bytes).concat();
    let first = [art(1, 0xF009, &[0; 16]), art(2, 0xF00A, &first)].concat();
    let shapes = [art(15, 0xF004, &first), art(15, 0xF004, &whole)].concat();
    let page = [
        art(16, 0xF008, &[2, 0, 0, 0, 1, 4, 0, 0]),
        art(15, 0xF003, &shapes),
    ];
    let drawing = art(15, 0xF002, &page.concat());
    let (drawing, rest) = drawing.split_at(drawing.len() - after.len());
    let object = shorts(&[0x15, 18, 6, 1, 0x6011, 0, 0, 0, 0, 0, 0, 0, 0]);
    let book = |align: u16| {
        Xls::new([
            record(0x225, shorts(&[1, 600])),
            record(MSO_DRAWING, drawing),
            record(OBJ, &object),
            record(MSO_DRAWING, rest),
            record(TXO, shorts(&[0x10 | align << 1, 0, 0, 0, 0, 3, 16, 0, 0])),
            record(CONTINUE, b"\0box"),
            record(CONTINUE, shorts(&[0, 0, 0, 0, 3, 0, 0, 0])),
        ])
    };
    let place = |align| word(&book(align).words(), "box").clone();
    let own = place(2);
    let center = (own.x + own.end) / 2.0;
    assert!((center - LEFT - 2.0 * COLUMN).abs() < 8.0, "{own:?}");
    assert!((LEFT + 600.0..LEFT + 1200.0).contains(&own.y), "{own:?}");
    // Excel chooses the space on the left, which is less than in Word.
    let own = place(1);
    assert!((own.x - LEFT - COLUMN - 31.0).abs() < 8.0, "{own:?}");
}

#[test]
fn a_chart_shows_cells_in_their_formats_on_a_wide_page() {
    let block = |head: Vec<u8>, content: Vec<Vec<u8>>| {
        let content = content.concat();
        [head, record(0x1033, []), content, record(0x1034, [])].concat()
    };
    // The areas that a series refers to: rows first, then columns.
    let link = |kind: u8, [top, bottom, left, right]: [u16; 4]| {
        let area = [&[0x3B][..], &shorts(&[0, top, bottom, left, right])].concat();
        let start = [&[kind, 2][..], &shorts(&[0, 0, area.len() as u16])].concat();
        record(0x1051, [start, area].concat())
    };
    let series = block(
        record(0x1003, shorts(&[1, 1, 2, 2, 1, 0])),
        vec![
            link(0, [0, 0, 2, 2]),
            link(1, [1, 2, 2, 2]),
            link(2, [1, 2, 0, 1]),
            record(0x1045, shorts(&[0])),
        ],
    );
    let axis = |number| record(0x101D, shorts(&[number, 0, 0, 0, 0, 0, 0, 0, 0]));
    let bars = block(
        record(0x1014, shorts(&[0; 10])),
        vec![record(0x1017, shorts(&[0, 150, 0]))],
    );
    let axes = block(
        record(0x1041, shorts(&[0; 9])),
        vec![axis(0), axis(1), bars],
    );
    let chart = block(record(0x1002, [0; 16]), vec![series, axes]);
    let mut book = Xls {
        texts: &["a", "b"],
        formats: &["\"MM \"0", "0%", "0.00%"],
        ..Xls::new([
            number([0, 2], 1, 5.0),
            number([1, 0], 2, 0.3),
            text([1, 1], 0),
            text([2, 1], 1),
            number([1, 2], 3, 0.25),
            number([2, 2], 3, 0.5),
        ])
    };
    book.sheets.push((chart, true));
    let layout = book.pages();
    assert!(layout.pages[0].width < layout.pages[0].height);
    assert!(layout.pages[1].width > layout.pages[1].height);
    let words = find_words(&layout);
    let shown: Vec<_> = words.iter().filter(|word| word.page == 1).collect();
    let has = |text: &str| shown.iter().any(|word| word.text == text);
    // The title is the name of the series. Groups of categories and the axis of
    // values look like the cells that they come from.
    for text in ["MM", "5", "a", "b", "30%", "0.00%", "50.00%"] {
        assert!(has(text), "{text} in {shown:?}");
    }
}

#[test]
fn workbooks_that_cannot_be_read_say_why() {
    let convert = |input: &[u8]| {
        let engine = Engine::builder().build();
        engine.convert(input, &ConvertOptions::new(Format::Pdf))
    };
    let book = Xls {
        texts: &["text"],
        ..Xls::new([text([0, 0], 0)])
    };
    // Some programs give the stream the name that it had in Excel 95.
    assert!(convert(&container("/Book", &book.stream())).is_ok());
    let mut old = book.stream();
    old[5] = 5;
    let result = convert(&container("/Book", &old));
    assert!(matches!(result, Err(Error::InvalidDocument { .. })));
    let locked = Xls {
        globals: record(0x2F, shorts(&[0, 1, 1])),
        ..book
    };
    assert!(matches!(convert(&locked.build()), Err(Error::Encrypted)));
}
