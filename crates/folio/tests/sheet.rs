//! What the pages of workbooks show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Word, find_words, word, zip};
use folio::layout::{FontLibrary, Item, Layout, layout_workbook};
use folio::{ConvertOptions, Engine, Error, Format};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Margins of one inch around a page of 6 by 4 inches.
const SETUP: &str = r#"<pageMargins left="1" top="1" right="1" bottom="1" header="0.5" footer="0.5"/><pageSetup paperWidth="6in" paperHeight="4in"/>"#;
const LEFT: f32 = 1440.0;

/// A workbook in Liberation Sans of 10 points, whose digits are 111 twips
/// wide.
#[derive(Default)]
struct Xlsx {
    /// Content of `worksheet` and attributes of `sheet`, by sheet.
    sheets: Vec<(String, &'static str)>,
    /// `font`, `fill`, `border`, `numFmt` and `xf` elements after the first
    /// of each.
    fonts: &'static str,
    fills: &'static str,
    borders: &'static str,
    numbers: &'static str,
    formats: &'static str,
    /// What follows the sheets in the workbook.
    names: &'static str,
}

impl Xlsx {
    /// A workbook with one sheet, given what is before and in `sheetData` and
    /// what comes after it.
    fn new(before: &str, rows: &str, after: &str) -> Self {
        let sheet = format!("{before}<sheetData>{rows}</sheetData>{after}");
        Self {
            sheets: vec![(sheet, "")],
            ..Default::default()
        }
    }

    fn build(&self) -> Vec<u8> {
        let package = "http://schemas.openxmlformats.org/package/2006";
        let office = "application/vnd.openxmlformats-officedocument.spreadsheetml";
        let mut types = String::new();
        let mut relationships = String::new();
        let mut list = String::new();
        let mut files = Vec::new();
        for (i, (content, attributes)) in self.sheets.iter().enumerate() {
            types += &format!(
                r#"<Override PartName="/xl/s{i}.xml" ContentType="{office}.worksheet+xml"/>"#
            );
            relationships += &format!(
                r#"<Relationship Id="s{i}" Type="{RELATIONSHIPS}/worksheet" Target="s{i}.xml"/>"#
            );
            list += &format!(
                r#"<sheet name="Sheet{0}" sheetId="{0}" {attributes} r:id="s{i}"/>"#,
                i + 1
            );
            files.push((
                format!("xl/s{i}.xml"),
                format!(
                    r#"<worksheet xmlns="{MAIN}" xmlns:r="{RELATIONSHIPS}">{content}</worksheet>"#
                ),
            ));
        }
        let Self {
            fonts,
            fills,
            borders,
            numbers,
            formats,
            names,
            ..
        } = self;
        files.extend([
            (
                "[Content_Types].xml".into(),
                format!(r#"<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="{office}.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="{office}.styles+xml"/>{types}</Types>"#),
            ),
            (
                "_rels/.rels".into(),
                format!(r#"<Relationships xmlns="{package}/relationships"><Relationship Id="main" Type="{RELATIONSHIPS}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ),
            (
                "xl/_rels/workbook.xml.rels".into(),
                format!(r#"<Relationships xmlns="{package}/relationships">{relationships}<Relationship Id="styles" Type="{RELATIONSHIPS}/styles" Target="styles.xml"/></Relationships>"#),
            ),
            (
                "xl/workbook.xml".into(),
                format!(r#"<workbook xmlns="{MAIN}" xmlns:r="{RELATIONSHIPS}"><sheets>{list}</sheets>{names}</workbook>"#),
            ),
            (
                "xl/styles.xml".into(),
                format!(r#"<styleSheet xmlns="{MAIN}"><numFmts>{numbers}</numFmts><fonts><font><sz val="10"/><name val="Liberation Sans"/></font>{fonts}</fonts><fills><fill/>{fills}</fills><borders><border/>{borders}</borders><cellXfs><xf/>{formats}</cellXfs></styleSheet>"#),
            ),
        ]);
        zip(files)
    }

    fn pages(&self) -> Layout<'static> {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        let (book, _) = engine.read_workbook(&self.build()).unwrap();
        let (mut layout, _) = layout_workbook(&book, &LIBRARY, engine.limits()).unwrap();
        for page in &mut layout.pages {
            let mut items = Vec::new();
            flatten(std::mem::take(&mut page.items), &mut items);
            page.items = items;
        }
        layout
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
    }
}

/// Takes the items out of groups that only scale or clip.
fn flatten(items: Vec<Item>, out: &mut Vec<Item>) {
    for item in items {
        let Item::Group(group) = item else {
            out.push(item);
            continue;
        };
        let start = out.len();
        flatten(group.items, out);
        let [scale, ..] = group.transform;
        for item in &mut out[start..] {
            match item {
                Item::Text(run) => {
                    (run.x, run.y, run.size) = (run.x * scale, run.y * scale, run.size * scale);
                }
                Item::Rect(area, _) => {
                    for side in [&mut area.x, &mut area.y, &mut area.width, &mut area.height] {
                        *side *= scale;
                    }
                }
                _ => {}
            }
        }
    }
}

/// A row with cells of the first columns.
fn row(attributes: &str, cells: &str) -> String {
    format!("<row {attributes}>{cells}</row>")
}

fn text(style: u32, text: &str) -> String {
    format!(r#"<c s="{style}" t="inlineStr"><is><t>{text}</t></is></c>"#)
}

fn number(style: u32, value: &str) -> String {
    format!(r#"<c s="{style}"><v>{value}</v></c>"#)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 2.0
}

fn to_text(book: &Xlsx) -> String {
    let options = ConvertOptions::new(Format::Txt);
    let (text, _) = Engine::builder()
        .build()
        .convert(&book.build(), &options)
        .unwrap();
    String::from_utf8(text).unwrap()
}

#[test]
fn cells_align_their_content_and_text_goes_on_over_empty_ones() {
    let widths = r#"<cols><col min="1" max="3" width="10"/></cols>"#;
    let long = "one two three four five six";
    let rows = row(
        r#"ht="30" customHeight="1""#,
        &(text(0, "left") + &number(0, "12") + &text(1, "mid")),
    ) + &row("", &(text(0, long) + &number(0, "7")))
        + &row("", &(text(0, long) + "<c/>" + &number(0, "8")));
    let words = Xlsx {
        formats: r#"<xf><alignment horizontal="center"/></xf>"#,
        ..Xlsx::new(widths, &rows, SETUP)
    }
    .words();
    let width = 1110.0;
    assert!(close(word(&words, "left").x, LEFT + 20.0));
    assert!(close(word(&words, "12").end, LEFT + 2.0 * width - 20.0));
    let middle = word(&words, "mid");
    assert!(close((middle.x + middle.end) / 2.0, LEFT + 2.5 * width));
    // The first row is 30 points high, and text stands at the bottom.
    let baseline = word(&words, "left").y - 1440.0;
    assert!((500.0..600.0).contains(&baseline), "{baseline}");
    // Text ends at a cell with content and goes on over an empty one.
    let last = |y: f32| {
        let on_line = words.iter().filter(|word| close(word.y, y));
        on_line
            .filter(|word| word.text != "7" && word.text != "8")
            .map(|word| word.end)
            .fold(0.0, f32::max)
    };
    let (cut, whole) = (last(word(&words, "7").y), last(word(&words, "8").y));
    assert!(cut < LEFT + width + 120.0, "{cut}");
    assert!(whole > LEFT + 1.5 * width, "{whole}");
}

#[test]
fn numbers_follow_their_format_and_never_lose_digits() {
    let rows = row(
        "",
        &[
            number(1, "1234.5"),
            number(2, "46379.75"),
            number(3, "-3"),
            number(0, "0.1"),
            number(0, "1E+20"),
        ]
        .concat(),
    );
    let book = Xlsx {
        numbers: r#"<numFmt numFmtId="170" formatCode="yyyy\-mm\-dd hh:mm"/><numFmt numFmtId="171" formatCode="0.0;(0.0)"/>"#,
        formats: r#"<xf numFmtId="4"/><xf numFmtId="170"/><xf numFmtId="171"/>"#,
        ..Xlsx::new("", &rows, SETUP)
    };
    assert_eq!(
        to_text(&book).trim_end(),
        "1,234.50\t2026-12-23 18:00\t(3.0)\t0.1\t1E+20"
    );

    // A number without room for its integer part shows signs instead. One in
    // the general format loses the decimals for which 626 twips have no room.
    let narrow = r#"<cols><col min="1" max="2" width="6"/></cols>"#;
    let rows = row("", &(number(1, "1234567") + &number(0, "3.14159265")));
    let words = Xlsx {
        formats: r#"<xf numFmtId="3"/>"#,
        ..Xlsx::new(narrow, &rows, SETUP)
    }
    .words();
    let shown: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(shown, ["###", "3.1416"]);
}

#[test]
fn pages_take_areas_breaks_and_repeated_rows() {
    let rows: String = (0..60)
        .map(|i| row("", &text(0, &format!("r{i}"))))
        .collect();
    let after = format!(r#"{SETUP}<rowBreaks><brk id="5" man="1"/></rowBreaks>"#);
    let names = r#"<definedNames><definedName name="_xlnm.Print_Area" localSheetId="0">Sheet1!$A$1:$B$30</definedName><definedName name="_xlnm.Print_Titles" localSheetId="0">Sheet1!$1:$2</definedName></definedNames>"#;
    let words = Xlsx {
        names,
        ..Xlsx::new("", &rows, &after)
    }
    .words();
    let on = |page: usize| {
        let words = words.iter().filter(move |word| word.page == page);
        words.map(|word| word.text.as_str()).collect::<Vec<_>>()
    };
    assert_eq!(on(0), ["r0", "r1", "r2", "r3", "r4"]);
    // Every later page starts with the first two rows, and each row of the
    // area is on one page.
    let pages = 1 + words.last().unwrap().page;
    let mut next = 5;
    for page in 1..pages {
        let shown = on(page);
        assert_eq!(shown[..2], ["r0", "r1"]);
        for text in &shown[2..] {
            assert_eq!(*text, format!("r{next}"));
            next += 1;
        }
    }
    assert_eq!(next, 30);
}

#[test]
fn sheets_shrink_to_the_pages_they_should_fit() {
    let cells: String = (0..12).map(|i| text(0, &format!("c{i}"))).collect();
    let rows = row("", &cells);
    let fitted = SETUP.replace(
        "<pageSetup ",
        r#"<pageSetup fitToWidth="1" fitToHeight="0" "#,
    );
    let widths = r#"<cols><col min="1" max="12" width="10"/></cols>"#;
    let fit = r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>"#;
    let plain = Xlsx::new(widths, &rows, SETUP).words();
    // Five columns fit on a page.
    assert_eq!(plain.last().unwrap().page, 2);
    let words = Xlsx::new(&format!("{fit}{widths}"), &rows, &fitted).words();
    assert!(words.iter().all(|word| word.page == 0));
    // 12 columns of 1110 twips in 4 inches make 43 percent.
    let step = word(&words, "c11").x - word(&words, "c10").x;
    assert!(close(step, 1110.0 * 0.43), "{step}");
}

#[test]
fn hidden_rows_columns_and_sheets_are_left_out() {
    let columns = r#"<cols><col min="2" max="2" width="10" hidden="1"/></cols>"#;
    let cells = |a: &str, b: &str, c: &str| [a, b, c].map(|t| text(0, t)).concat();
    let rows = row("", &cells("a1", "b1", "c1"))
        + &row(r#"hidden="1""#, &cells("a2", "b2", "c2"))
        + &row("", &cells("a3", "b3", "c3"));
    let mut book = Xlsx::new(columns, &rows, SETUP);
    let other = format!("<sheetData>{}</sheetData>", row("", &text(0, "secret")));
    book.sheets.push((other.clone(), r#"state="hidden""#));
    book.sheets.push((other.replace("secret", "last"), ""));
    let words = book.words();
    let shown: Vec<_> = words
        .iter()
        .map(|word| (word.page, word.text.as_str()))
        .collect();
    assert_eq!(
        shown,
        [(0, "a1"), (0, "c1"), (0, "a3"), (0, "c3"), (1, "last")]
    );
}

#[test]
fn headers_and_footers_count_the_pages_of_the_workbook() {
    let margins = "<headerFooter><oddHeader>&amp;L&amp;A&amp;Rtop</oddHeader><oddFooter>&amp;Cpage&amp;P/&amp;N</oddFooter></headerFooter>";
    let sheet = |name: &str| {
        format!(
            "<sheetData>{}</sheetData>{SETUP}{margins}",
            row("", &text(0, name))
        )
    };
    let book = Xlsx {
        sheets: vec![(sheet("a"), ""), (sheet("b"), "")],
        ..Default::default()
    };
    let words = book.words();
    let right = 8640.0 - LEFT;
    for (page, (sheet, footer)) in [("Sheet1", "page1/2"), ("Sheet2", "page2/2")]
        .into_iter()
        .enumerate()
    {
        let (name, count) = (word(&words, sheet), word(&words, footer));
        assert_eq!((name.page, count.page), (page, page));
        assert!(close(name.x, LEFT), "{name:?}");
        assert!(close((count.x + count.end) / 2.0, 4320.0), "{count:?}");
        assert!(name.y < 1440.0 && count.y > 4320.0);
    }
    let top = words.iter().filter(|word| word.text == "top");
    assert!(top.clone().count() == 2 && top.clone().all(|word| close(word.end, right)));
}

#[test]
fn merged_cells_share_their_fill_and_room() {
    let widths = r#"<cols><col min="1" max="3" width="10"/></cols>"#;
    let rows = row("", &(text(1, "both") + "<c/>" + &text(0, "side"))) + &row("", "<c/><c/>");
    let merge = format!(r#"<mergeCells><mergeCell ref="A1:B2"/></mergeCells>{SETUP}"#);
    let book = Xlsx {
        fills: r#"<fill><patternFill patternType="solid"><fgColor rgb="FF00FF00"/></patternFill></fill>"#,
        formats: r#"<xf fillId="1"><alignment horizontal="right"/></xf>"#,
        ..Xlsx::new(widths, &rows, &merge)
    };
    let layout = book.pages();
    let fills = layout.pages[0].items.iter().filter_map(|item| match item {
        Item::Rect(area, _) => Some(*area),
        _ => None,
    });
    let fills: Vec<_> = fills.collect();
    assert!(!fills.is_empty());
    assert!(fills.iter().all(|area| close(area.width, 2220.0)));
    let words = find_words(&layout);
    assert!(close(word(&words, "both").end, LEFT + 2220.0 - 20.0));
    // The text stands at the bottom of both rows.
    assert!(word(&words, "both").y > word(&words, "side").y + 100.0);
}

#[test]
fn formulas_show_their_last_result_and_say_when_there_is_none() {
    let rows = row("", r#"<c><f>1+1</f><v>2</v></c><c><f>2+2</f></c>"#);
    let input = Xlsx::new("", &rows, SETUP).build();
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Txt);
    let (text, report) = engine.convert(&input, &options).unwrap();
    assert_eq!(text, b"2\n");
    let codes: Vec<_> = report.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["xlsx.uncalculated-formula"]);
    let strict = engine.convert(&input, &options.strict(true));
    assert!(matches!(strict, Err(Error::Strict(_))), "{strict:?}");
}
