//! What the pages of workbooks show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use common::{Word, close, find_words, flatten_pages, outline, word, zip};
use foliarch::layout::{
    Destination, FontLibrary, FontSet, Item, Layout, Page, PageSink, layout_workbook,
    layout_workbook_to,
};
use foliarch::{ConvertOptions, Engine, Error, Format, Moment};
use foliarch_core::sheet::CellRange;
use foliarch_core::word::{LinkTarget, Rgb};
use foliarch_core::{Diagnostics, Limits};
use foliarch_pdf::{Standards, export_pdf};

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
    /// `dxf` elements and what follows them in the styles.
    changes: &'static str,
    /// What follows the sheets in the workbook.
    names: &'static str,
    /// Types and content of parts that the first sheet refers to, which are its
    /// `p0`, `p1` and so on. They can refer to each other by the same names.
    parts: &'static [(&'static str, &'static str)],
    /// Whether the first sheet has no cells, but a chart.
    is_chart: bool,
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
            let kind = match self.is_chart && i == 0 {
                true => "chartsheet",
                false => "worksheet",
            };
            types += &format!(
                r#"<Override PartName="/xl/s{i}.xml" ContentType="{office}.{kind}+xml"/>"#
            );
            relationships += &format!(
                r#"<Relationship Id="s{i}" Type="{RELATIONSHIPS}/{kind}" Target="s{i}.xml"/>"#
            );
            list += &format!(
                r#"<sheet name="Sheet{0}" sheetId="{0}" {attributes} r:id="s{i}"/>"#,
                i + 1
            );
            files.push((
                format!("xl/s{i}.xml"),
                format!(r#"<{kind} xmlns="{MAIN}" xmlns:r="{RELATIONSHIPS}">{content}</{kind}>"#),
            ));
        }
        let Self {
            fonts,
            fills,
            borders,
            numbers,
            formats,
            changes,
            names,
            ..
        } = self;
        let mut parts = String::new();
        for (i, (kind, content)) in self.parts.iter().enumerate() {
            parts += &format!(
                r#"<Relationship Id="p{i}" Type="{RELATIONSHIPS}/{kind}" Target="p{i}.xml"/>"#
            );
            files.push((format!("xl/p{i}.xml"), (*content).into()));
        }
        let parts =
            format!(r#"<Relationships xmlns="{package}/relationships">{parts}</Relationships>"#);
        for i in 0..self.parts.len() {
            files.push((format!("xl/_rels/p{i}.xml.rels"), parts.clone()));
        }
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
                format!(r#"<styleSheet xmlns="{MAIN}"><numFmts>{numbers}</numFmts><fonts><font><sz val="10"/><name val="Liberation Sans"/></font>{fonts}</fonts><fills><fill/>{fills}</fills><borders><border/>{borders}</borders><cellXfs><xf/>{formats}</cellXfs>{changes}</styleSheet>"#),
            ),
            ("xl/_rels/s0.xml.rels".into(), parts),
        ]);
        zip(files)
    }

    /// Pages as printed on 2026-12-23.
    fn pages(&self) -> Layout<'static> {
        let now = Moment::parse("2026-12-23T00:05").unwrap();
        self.pages_with(&ConvertOptions::new(Format::Pdf).now(now))
    }

    fn pages_with(&self, options: &ConvertOptions) -> Layout<'static> {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        let (book, _) = engine.read_workbook(&self.build(), options).unwrap();
        let (mut layout, _) = layout_workbook(&book, &LIBRARY, engine.limits(), false).unwrap();
        flatten_pages(&mut layout);
        layout
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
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

    // A number without room for its integer part shows signs instead. In the
    // general format it gets an exponent, and loses the decimals for which 626
    // or 1125 twips have no room.
    let narrow =
        r#"<cols><col min="1" max="2" width="6"/><col min="3" max="3" width="10"/></cols>"#;
    let numbers = number(1, "1234567") + &number(0, "3.14159265") + &number(0, "123456789012");
    let rows = row("", &numbers);
    let words = Xlsx {
        formats: r#"<xf numFmtId="3"/>"#,
        ..Xlsx::new(narrow, &rows, SETUP)
    }
    .words();
    let shown: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(shown, ["###", "3.1416", "1.235E+11"]);

    // Spaces fill the cell between two others at its end.
    let book = Xlsx {
        numbers: r#"<numFmt numFmtId="170" formatCode="0_-* _-"/>"#,
        formats: r#"<xf numFmtId="170"/>"#,
        ..Xlsx::new("", &row("", &number(1, "5")), SETUP)
    };
    // What is left at its start is narrower than one of them.
    let start = word(&book.words(), "5").x - LEFT - 20.0;
    assert!((0.0..56.0).contains(&start), "{start}");

    // Signs for a number without room are not filled.
    let narrow = r#"<cols><col min="1" max="1" width="8"/></cols>"#;
    let book = Xlsx {
        numbers: r#"<numFmt numFmtId="170" formatCode="&quot;amount&quot;* 0"/>"#,
        formats: r#"<xf numFmtId="170"/>"#,
        ..Xlsx::new(narrow, &row("", &number(1, "1234567")), SETUP)
    };
    assert_eq!(book.words()[0].text, "###");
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

    // Pages without content are not printed, and so do not count.
    let gap = [
        row("", &(text(0, "first") + &text(0, "b"))),
        row(r#"r="60""#, &text(0, "last")),
    ];
    let two = fitted.replace(r#"fitToHeight="0""#, r#"fitToHeight="2""#);
    let words = Xlsx::new(&format!("{fit}{widths}"), &gap.concat(), &two).words();
    assert_eq!(word(&words, "last").page, 1);
    let step = word(&words, "b").x - word(&words, "first").x;
    assert!(close(step, 1110.0), "{step}");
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

    // Before Excel 2007 headers kept their distance from the sides.
    let old = margins.replace("<headerFooter>", r#"<headerFooter alignWithMargins="0">"#);
    let words = Xlsx::new("", &row("", &text(0, "a")), &format!("{SETUP}{old}")).words();
    assert!(close(word(&words, "Sheet1").x, 1080.0));
    assert!(close(word(&words, "top").end, 8640.0 - 1080.0));
}

#[test]
fn headers_show_where_and_when_the_workbook_is_printed() {
    let header = "<oddHeader>&amp;L&amp;Z&amp;F&amp;R&amp;D|&amp;T</oddHeader>";
    let after = format!("{SETUP}<headerFooter>{header}</headerFooter>");
    let book = Xlsx::new("", &row("", &text(0, "a")), &after);
    let options = ConvertOptions::new(Format::Pdf)
        .file_name("a.xlsx")
        .folder("/books/");
    for (time, shown) in [
        ("2026-12-23T00:05", ["12/23/2026|12:05", "AM"]),
        ("2027-01-02T12:00:59", ["1/2/2027|12:00", "PM"]),
        ("2027-01-02T23:59", ["1/2/2027|11:59", "PM"]),
    ] {
        let now = Moment::parse(time).unwrap();
        let words = find_words(&book.pages_with(&options.clone().now(now)));
        assert!(close(word(&words, "/books/a.xlsx").x, LEFT));
        for text in shown {
            word(&words, text);
        }
    }

    // None of it is made up when it is not known.
    let input = book.build();
    let codes = |options: &ConvertOptions| {
        let found = Engine::builder().build().inspect(&input, options).unwrap();
        common::codes(found.diagnostics.iter())
    };
    let all = [
        "excel.header-file-path",
        "excel.header-file-name",
        "excel.header-date",
    ];
    assert_eq!(codes(&ConvertOptions::new(Format::Pdf)), all);
    assert_eq!(codes(&options), all[2..]);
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

/// Filled areas of the first page: left edge, row counted from 0, width and
/// colour. Rows are 255 twips high.
fn fills(layout: &Layout) -> Vec<(f32, i32, f32, Rgb)> {
    let items = layout.pages[0].items.iter();
    let fills = items.filter_map(|item| {
        let (area, color) = match item {
            Item::Rect(area, color) => (area, *color),
            Item::Path(area, outline) => (area, outline.fill.as_ref()?.color()?),
            _ => return None,
        };
        let middle = area.y + area.height / 2.0 - 1440.0;
        Some((area.x, (middle / 255.0).floor() as i32, area.width, color))
    });
    fills.collect()
}

const RED: Rgb = Rgb(255, 0, 0);
const GREEN: Rgb = Rgb(0, 255, 0);
const BLUE: Rgb = Rgb(0, 0, 255);

/// Changes with a red, a green and a blue background.
const CHANGES: &str = r#"<dxfs><dxf><fill><patternFill><bgColor rgb="FFFF0000"/></patternFill></fill></dxf><dxf><fill><patternFill><bgColor rgb="FF00FF00"/></patternFill></fill></dxf><dxf><font><color rgb="FFFFFF00"/></font><fill><patternFill><bgColor rgb="FF0000FF"/></patternFill></fill></dxf></dxfs>"#;

const WIDTHS: &str = r#"<cols><col min="1" max="3" width="10"/></cols>"#;
const ROW: &str = r#"ht="12.75" customHeight="1""#;

#[test]
fn conditions_change_the_cells_that_meet_them() {
    let rows: String = [1, 2, 3, 4, 5]
        .map(|value| row(ROW, &number(0, &value.to_string())))
        .concat();
    let color = |rules: &str| {
        let after = format!(
            r#"<conditionalFormatting sqref="A1:A5">{rules}</conditionalFormatting>{SETUP}<tableParts><tablePart r:id="p0"/></tableParts>"#
        );
        let book = Xlsx {
            changes: CHANGES,
            names: r#"<definedNames><definedName name="Own">Numbers[Of it]</definedName></definedNames>"#,
            parts: &[(
                "table",
                r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" ref="A1:A5" displayName="Numbers" totalsRowCount="1"><tableColumns><tableColumn name="Of it"/></tableColumns></table>"#,
            )],
            ..Xlsx::new(WIDTHS, &rows, &after)
        };
        let fills = fills(&book.pages());
        let mut out = [None; 5];
        for (_, row, _, color) in fills {
            out[row as usize] = Some(color);
        }
        out
    };
    // The rule with the lowest priority number wins, wherever it stands, and
    // relative references move with the cell.
    let above = r#"<cfRule type="cellIs" dxfId="0" priority="2" operator="greaterThan"><formula>2</formula></cfRule>"#;
    let even = r#"<cfRule type="expression" dxfId="1" priority="1"><formula>MOD(A1,2)=0</formula></cfRule>"#;
    assert_eq!(
        color(&format!("{above}{even}")),
        [None, Some(GREEN), Some(RED), Some(GREEN), Some(RED)]
    );
    // A rule without a colour can still end the search.
    let stop = r#"<cfRule type="cellIs" priority="1" stopIfTrue="1" operator="equal"><formula>4</formula></cfRule>"#;
    assert_eq!(
        color(&format!("{above}{stop}")),
        [None, None, Some(RED), None, Some(RED)]
    );
    let rank = r#"<cfRule type="top10" dxfId="2" priority="1" bottom="1" rank="2"/>"#;
    assert_eq!(color(rank), [Some(BLUE), Some(BLUE), None, None, None]);
    // The name of a column of the table, without its header and its total.
    let named = r#"<cfRule type="cellIs" dxfId="2" priority="1" operator="equal"><formula>MAX(own)</formula></cfRule>"#;
    assert_eq!(color(named), [None, None, None, Some(BLUE), None]);
    // Rules about dates take the day of printing, the 23rd, for today.
    let today = r#"<cfRule type="timePeriod" dxfId="0" priority="1" timePeriod="today"><formula>FLOOR(A1+20,1)=DAY(TODAY())</formula></cfRule>"#;
    assert_eq!(color(today), [None, None, Some(RED), None, None]);
    let scale = r#"<cfRule type="colorScale" priority="1"><colorScale><cfvo type="min"/><cfvo type="num" val="2"/><cfvo type="max"/><color rgb="FFFF0000"/><color rgb="FF00FF00"/><color rgb="FF0000FF"/></colorScale></cfRule>"#;
    let shown = color(scale);
    assert_eq!([shown[0], shown[1], shown[4]], [RED, GREEN, BLUE].map(Some));
    // A third of the way from green to blue.
    assert_eq!(shown[2], Some(Rgb(0, 170, 85)));
}

#[test]
fn data_bars_take_the_limits_that_their_extension_leaves_out() {
    let rows = [0, 5, 10, 20]
        .map(|value| row(ROW, &number(0, &value.to_string())))
        .concat();
    let after = format!(
        r#"<conditionalFormatting sqref="A1:A4"><cfRule type="dataBar" priority="1"><dataBar><cfvo type="num" val="0"/><cfvo type="num" val="10"/><color rgb="FF0000FF"/></dataBar><extLst><ext><x:id xmlns:x="urn:x">{{A}}</x:id></ext></extLst></cfRule></conditionalFormatting>{SETUP}<extLst><ext><x:conditionalFormattings xmlns:x="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x:conditionalFormatting><x:cfRule type="dataBar" id="{{A}}"><x:dataBar minLength="0" maxLength="100" gradient="0"><x:cfvo type="num"/><x:cfvo type="num"/></x:dataBar></x:cfRule></x:conditionalFormatting></x:conditionalFormattings></ext></extLst>"#
    );
    let bars = fills(&Xlsx::new(WIDTHS, &rows, &after).pages());
    let width = |row: i32| {
        let mut bars = bars.iter().filter(|bar| bar.1 == row && bar.2 > 0.0);
        bars.next().map_or(0.0, |bar| bar.2)
    };
    assert_eq!(width(0), 0.0);
    let whole = width(2);
    assert!((1000.0..=1110.0).contains(&whole), "{bars:?}");
    assert!(close(width(1), whole / 2.0), "{bars:?}");
    // Values past the limit have the longest bar.
    assert!(close(width(3), whole), "{bars:?}");
}

#[test]
fn table_styles_are_behind_the_format_of_the_cells() {
    let cells = |style: u32| text(style, "x") + &text(0, "y");
    let rows = [0, 0, 0, 1, 0]
        .map(|style| row(ROW, &cells(style)))
        .concat();
    let after = format!(r#"{SETUP}<tableParts><tablePart r:id="p0"/></tableParts>"#);
    let book = Xlsx {
        fills: r#"<fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill>"#,
        formats: r#"<xf fillId="1"/>"#,
        changes: r#"<dxfs><dxf><fill><patternFill><bgColor rgb="FFFF0000"/></patternFill></fill></dxf><dxf><fill><patternFill><bgColor rgb="FF00FF00"/></patternFill></fill></dxf><dxf><font><color rgb="FFFFFF00"/></font><fill><patternFill><bgColor rgb="FF0000FF"/></patternFill></fill></dxf></dxfs><tableStyles><tableStyle name="Own"><tableStyleElement type="wholeTable" dxfId="0"/><tableStyleElement type="headerRow" dxfId="2"/><tableStyleElement type="firstRowStripe" dxfId="1"/></tableStyle></tableStyles>"#,
        parts: &[(
            "table",
            r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" ref="A1:B4"><tableStyleInfo name="Own" showRowStripes="1"/></table>"#,
        )],
        ..Xlsx::new(WIDTHS, &rows, &after)
    };
    let layout = book.pages();
    let fills = fills(&layout);
    // The colour of a cell on top of all fills.
    let color = |row: i32, column: usize| {
        let x = LEFT + 1110.0 * (column as f32 + 0.5);
        let mut own = fills
            .iter()
            .filter(|(left, own, width, _)| *own == row && *left < x && x < left + width);
        own.next_back().map(|fill| fill.3)
    };
    let shown: Vec<_> = (0..5).map(|row| [color(row, 0), color(row, 1)]).collect();
    let yellow = Rgb(255, 255, 0);
    assert_eq!(
        shown,
        [
            [Some(BLUE); 2],
            [Some(GREEN); 2],
            [Some(RED); 2],
            [Some(yellow), Some(GREEN)],
            [None; 2],
        ]
    );
    // The header changes the colour of its letters. Others are black on any
    // background.
    let letters = layout.pages[0].items.iter().filter_map(|item| match item {
        Item::Text(run) => Some((run.y < 1440.0 + 255.0, run.color)),
        _ => None,
    });
    let (header, others): (Vec<_>, Vec<_>) = letters.partition(|(is_header, _)| *is_header);
    assert_eq!(header, [(true, yellow); 2]);
    assert_eq!(others, [(false, Rgb(0, 0, 0)); 8]);
}

/// The names of the parts of the style `Own` in pivot tables, each with the
/// letter that stands for its fill.
const PIVOT_PARTS: [(char, &str); 18] = [
    ('w', "wholeTable"),
    ('n', "pageFieldLabels"),
    ('v', "pageFieldValues"),
    ('c', "firstColumnStripe"),
    ('C', "secondColumnStripe"),
    ('r', "firstRowStripe"),
    ('R', "secondRowStripe"),
    ('f', "firstColumn"),
    ('h', "headerRow"),
    ('k', "firstHeaderCell"),
    ('s', "firstSubtotalColumn"),
    ('b', "blankRow"),
    ('t', "firstSubtotalRow"),
    ('p', "firstColumnSubheading"),
    ('q', "secondColumnSubheading"),
    ('u', "firstRowSubheading"),
    ('g', "lastColumn"),
    ('G', "totalRow"),
];

/// A sheet with a pivot table in A1:E11: a page field, an empty row, three rows
/// of headers for two fields, the item `a` with two others, its total, a blank
/// row and the grand total. The columns are the labels, two items, their total
/// and the grand total.
fn pivot(style: &str) -> Xlsx {
    let color = |letter: char| format!("FF0000{:02X}", letter as u32);
    let changes = PIVOT_PARTS.map(|(letter, _)| {
        let color = color(letter);
        format!(r#"<dxf><fill><patternFill><bgColor rgb="{color}"/></patternFill></fill></dxf>"#)
    });
    let names = PIVOT_PARTS.iter().enumerate();
    let elements =
        names.map(|(i, (_, name))| format!(r#"<tableStyleElement type="{name}" dxfId="{i}"/>"#));
    let elements: String = elements.collect();
    let changes = format!(
        r#"<dxfs>{}</dxfs><tableStyles><tableStyle name="Own">{elements}</tableStyle></tableStyles>"#,
        changes.concat()
    );
    let table = format!(
        r#"<pivotTableDefinition xmlns="{MAIN}">
        <location ref="A3:E11" firstHeaderRow="1" firstDataRow="3" firstDataCol="1" rowPageCount="1" colPageCount="1"/>
        <rowFields><field x="0"/><field x="1"/></rowFields>
        <rowItems><i><x/></i><i r="1"><x/></i><i r="1"><x v="1"/></i><i t="default"><x/></i><i t="blank"><x/></i><i t="grand"><x/></i></rowItems>
        <colFields><field x="2"/><field x="3"/></colFields>
        <colItems><i><x/><x/></i><i r="1"><x v="1"/></i><i t="default"><x/></i><i t="grand"><x/></i></colItems>
        <pageFields><pageField fld="4"/></pageFields>
        <pivotTableStyleInfo {style}/></pivotTableDefinition>"#
    );
    Xlsx {
        changes: changes.leak(),
        parts: vec![("pivotTable", &*table.leak())].leak(),
        ..Xlsx::new(
            r#"<cols><col min="1" max="5" width="10"/></cols>"#,
            &row(ROW, &text(0, "x").repeat(5)).repeat(11),
            SETUP,
        )
    }
}

/// The fill on top in every cell of the first rows and five columns.
fn fill_grid(book: &Xlsx) -> Vec<[Option<Rgb>; 5]> {
    let fills = fills(&book.pages());
    let color = |row: i32, column: usize| {
        let x = LEFT + 1110.0 * (column as f32 + 0.5);
        let mut own = fills
            .iter()
            .filter(|(left, own, width, _)| *own == row && *left < x && x < left + width);
        own.next_back().map(|fill| fill.3)
    };
    let columns = [0, 1, 2, 3, 4];
    (0..11).map(|row| columns.map(|i| color(row, i))).collect()
}

#[test]
fn parts_of_pivot_tables_cover_each_other_in_the_order_of_the_standard() {
    let shown = |style: &str| {
        let rows = fill_grid(&pivot(style)).into_iter();
        let letters = rows.map(|row| {
            let letters = row.map(|fill| fill.map_or('.', |color| char::from(color.2)));
            letters.iter().collect::<String>()
        });
        letters.collect::<Vec<_>>()
    };
    let all = r#"name="Own" showRowHeaders="1" showColHeaders="1" showRowStripes="1" showColStripes="1" showLastColumn="1""#;
    assert_eq!(
        shown(all),
        [
            "nv...", ".....", "khhhg", "kpppg", "hqqpg", "uuuug", "fRRsg", "frrsg", "ttttg",
            "bbbbg", "GGGGG",
        ]
    );
    let columns = r#"name="Own" showColStripes="1""#;
    assert_eq!(
        shown(columns),
        [
            "nv...", ".....", "wwwww", "wwwsw", "wwwsw", "wcCsC", "wcCsC", "wcCsC", "ttttt",
            "bbbbb", "GGGGG",
        ]
    );
}

#[test]
fn pivot_tables_have_the_styles_that_every_workbook_knows() {
    let flags = r#"showRowHeaders="1" showColHeaders="1""#;
    let grid = fill_grid(&pivot(&format!(r#"name="PivotStyleMedium15" {flags}"#)));
    let grey = |value| Some(Rgb(value, value, value));
    // The headers and the grand total are black, the others 5 % darker than
    // white and the total of a level 25 %.
    assert_eq!([grid[2], grid[10]], [[grey(0); 5]; 2]);
    let [light, dark] = [grey(242), grey(191)];
    assert_eq!(grid[6], [light, light, light, dark, light]);

    let codes = |style: &str| {
        let options = ConvertOptions::new(Format::Pdf);
        let engine = Engine::builder().build();
        let (_, report) = engine.convert(&pivot(style).build(), &options).unwrap();
        common::codes(report.diagnostics.iter())
    };
    assert_eq!(codes(r#"name="PivotStyleMedium15""#), [""; 0]);
    assert_eq!(codes(r#"name="Other""#), ["xlsx.pivot-table-style"]);
}

#[test]
fn borders_and_merged_cells_at_page_ends() {
    // Five columns of 1110 twips fit on a page. The border between the fifth
    // and the sixth belongs to the sixth.
    let widths = r#"<cols><col min="1" max="12" width="10"/></cols>"#;
    let cells = text(0, "a") + &"<c/>".repeat(4) + &text(1, "f");
    let after = format!(
        r#"<mergeCells><mergeCell ref="A2:F2"/></mergeCells>{SETUP}<rowBreaks><brk id="1" man="1"/></rowBreaks>"#
    );
    let book = Xlsx {
        borders: r#"<border><left style="thick"><color rgb="FFFF0000"/></left></border>"#,
        formats: r#"<xf borderId="1"/>"#,
        ..Xlsx::new(widths, &(row("", &cells) + &row("", &text(0, "m"))), &after)
    };
    let layout = book.pages();
    let has_line = |page: usize| {
        let mut items = layout.pages[page].items.iter();
        // Thick lines are 2.5 points wide.
        items.any(
            |item| matches!(item, Item::Rect(area, color) if *color == RED && area.width == 50.0),
        )
    };
    // Down, then over: the merged cell goes on on a page of its own.
    assert_eq!(layout.pages.len(), 4);
    assert_eq!([0, 1, 2, 3].map(has_line), [false, false, true, false]);
}

#[test]
fn objects_keep_their_size_or_follow_the_cells() {
    const DRAWING: &str = r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
<d:twoCellAnchor><d:from><d:col>0</d:col><d:colOff>0</d:colOff><d:row>0</d:row><d:rowOff>0</d:rowOff></d:from><d:to><d:col>1</d:col><d:colOff>0</d:colOff><d:row>1</d:row><d:rowOff>0</d:rowOff></d:to><d:sp><d:nvSpPr><d:cNvPr id="1" name="a"/></d:nvSpPr><d:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="635000" cy="127000"/></a:xfrm><a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></d:spPr></d:sp><d:clientData/></d:twoCellAnchor>
<mc:AlternateContent><mc:Choice Requires="x"><d:twoCellAnchor editAs="oneCell"><d:from><d:col>1</d:col><d:colOff>0</d:colOff><d:row>1</d:row><d:rowOff>0</d:rowOff></d:from><d:to><d:col>2</d:col><d:colOff>0</d:colOff><d:row>2</d:row><d:rowOff>0</d:rowOff></d:to><d:sp><d:nvSpPr><d:cNvPr id="2" name="b"/></d:nvSpPr><d:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="317500" cy="127000"/></a:xfrm><a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></d:spPr></d:sp><d:clientData/></d:twoCellAnchor></mc:Choice><mc:Fallback/></mc:AlternateContent>
<d:oneCellAnchor><d:from><d:col>0</d:col><d:colOff>-9000</d:colOff><d:row>0</d:row><d:rowOff>0</d:rowOff></d:from><d:ext cx="635000" cy="635000"/><d:sp><d:nvSpPr><d:cNvPr id="3" name="c"/></d:nvSpPr><d:spPr><a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></d:spPr></d:sp><d:clientData/></d:oneCellAnchor></d:wsDr>"#;
    let rows = row(ROW, &text(0, "x")).repeat(3);
    let book = Xlsx {
        parts: &[("drawing", DRAWING)],
        ..Xlsx::new(WIDTHS, &rows, &format!(r#"{SETUP}<drawing r:id="p0"/>"#))
    };
    // The first object is as wide as its column, and the second keeps its 500
    // twips.
    let shown = fills(&book.pages());
    let expected = [(LEFT, 0, 1110.0, RED), (LEFT + 1110.0, 1, 500.0, BLUE)];
    assert_eq!(shown.len(), 2, "{shown:?}");
    for (own, other) in shown.iter().zip(expected) {
        assert_eq!((own.1, own.3), (other.1, other.3), "{shown:?}");
        assert!(close(own.0, other.0) && close(own.2, other.2), "{shown:?}");
    }
    // One before the first cell is left out and reported.
    let options = ConvertOptions::new(Format::Pdf);
    let (_, report) = Engine::builder()
        .build()
        .convert(&book.build(), &options)
        .unwrap();
    let mut codes = report.diagnostics.iter().map(|d| d.code);
    assert!(codes.any(|code| code == "xlsx.object-outside-sheet"));
}

#[test]
fn charts_show_the_visible_cells_that_they_refer_to() {
    const DRAWING: &str = r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><d:oneCellAnchor><d:from><d:col>0</d:col><d:colOff>0</d:colOff><d:row>5</d:row><d:rowOff>0</d:rowOff></d:from><d:ext cx="3000000" cy="1000000"/><d:graphicFrame><d:nvGraphicFramePr><d:cNvPr id="1" name="c"/></d:nvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="p1"/></a:graphicData></a:graphic></d:graphicFrame><d:clientData/></d:oneCellAnchor></d:wsDr>"#;
    // The copies are old, and the last row of the table has its total.
    const CHART: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:order val="0"/><c:dLbls><c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/></c:dLbls><c:cat><c:strRef><c:f>Sheet1!$A$1:$A$4</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>old</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Values</c:f><c:numCache><c:ptCount val="1"/><c:pt idx="0"><c:v>99</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:delete val="1"/><c:crossAx val="1"/></c:valAx></c:plotArea><c:plotVisOnly val="1"/></c:chart></c:chartSpace>"#;
    let cells = |name: &str, value: &str| text(0, name) + &number(0, value);
    let rows = [
        row(ROW, &cells("north", "11")),
        row(r#"hidden="1""#, &cells("east", "12")),
        row(ROW, &cells("south", "13")),
        row(ROW, &cells("total", "36")),
    ];
    let after =
        format!(r#"{SETUP}<drawing r:id="p0"/><tableParts><tablePart r:id="p2"/></tableParts>"#);
    let book = Xlsx {
        names: "<definedNames><definedName name=\"Values\">Sheet1!$B$1:$B$4</definedName></definedNames>",
        parts: &[
            ("drawing", DRAWING),
            ("chart", CHART),
            (
                "table",
                r#"<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" ref="A1:B4" headerRowCount="0" totalsRowCount="1"/>"#,
            ),
        ],
        ..Xlsx::new(WIDTHS, &rows.concat(), &after)
    };
    let words = book.words();
    // The first six words are in the cells.
    let mut shown: Vec<_> = words[6..].iter().map(|word| word.text.as_str()).collect();
    shown.sort_unstable();
    assert_eq!(shown, ["11", "13", "north", "south"]);
}

#[test]
fn a_histogram_counts_the_cells_that_it_refers_to() {
    const DRAWING: &str = r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:cx1="http://schemas.microsoft.com/office/drawing/2015/9/8/chartex"><d:oneCellAnchor><d:from><d:col>1</d:col><d:colOff>0</d:colOff><d:row>0</d:row><d:rowOff>0</d:rowOff></d:from><d:ext cx="3000000" cy="1200000"/><mc:AlternateContent><mc:Choice Requires="cx1"><d:graphicFrame><d:nvGraphicFramePr><d:cNvPr id="1" name="c"/></d:nvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2014/chartex"><c:chart xmlns:c="http://schemas.microsoft.com/office/drawing/2014/chartex" r:id="p1"/></a:graphicData></a:graphic></d:graphicFrame></mc:Choice></mc:AlternateContent><d:clientData/></d:oneCellAnchor></d:wsDr>"#;
    // The copies are old.
    const CHART: &str = r#"<c:chartSpace xmlns:c="http://schemas.microsoft.com/office/drawing/2014/chartex"><c:chartData><c:data id="0"><c:numDim type="val"><c:f>Sheet1!$A$1:$A$8</c:f><c:lvl ptCount="1"><c:pt idx="0">99</c:pt></c:lvl></c:numDim></c:data></c:chartData><c:chart><c:plotArea><c:plotAreaRegion><c:series layoutId="clusteredColumn"><c:dataLabels pos="outEnd"><c:visibility value="1"/></c:dataLabels><c:dataId val="0"/><c:layoutPr><c:binning intervalClosed="r"><c:binSize val="2"/></c:binning></c:layoutPr></c:series></c:plotAreaRegion><c:axis id="0"><c:catScaling gapWidth="0"/><c:tickLabels/></c:axis><c:axis id="1" hidden="1"><c:valScaling/></c:axis></c:plotArea></c:chart></c:chartSpace>"#;
    let values = ["5", "1", "3", "9", "2", "5", "3", "5"];
    let rows = values.map(|value| row(ROW, &number(0, value)));
    let book = Xlsx {
        parts: &[("drawing", DRAWING), ("chart", CHART)],
        ..Xlsx::new(
            WIDTHS,
            &rows.concat(),
            &format!(r#"{SETUP}<drawing r:id="p0"/>"#),
        )
    };
    let words = book.words();
    let mut beside: Vec<_> = words.iter().filter(|w| w.x > LEFT + 1110.0).collect();
    let bottom = beside.iter().map(|word| word.y).fold(0.0, f32::max);
    beside.sort_by(|a, b| a.x.total_cmp(&b.x));
    let line = |is_name: bool| {
        let line = beside.iter().filter(|w| close(w.y, bottom) == is_name);
        line.map(|w| w.text.as_str()).collect::<Vec<_>>()
    };
    // An edge belongs to the bin that it ends, and the first one to its own.
    assert_eq!(line(true).join(" "), "[1, 3] (3, 5] (5, 7] (7, 9]");
    assert_eq!(line(false), ["4", "3", "0", "1"]);
}

#[test]
fn a_chart_can_be_a_whole_sheet() {
    const DRAWING: &str = r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><d:absoluteAnchor><d:pos x="0" y="0"/><d:ext cx="900000" cy="600000"/><d:graphicFrame><d:nvGraphicFramePr><d:cNvPr id="1" name="c"/></d:nvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="p1"/></a:graphicData></a:graphic></d:graphicFrame><d:clientData/></d:absoluteAnchor></d:wsDr>"#;
    const CHART: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:order val="0"/><c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>west</c:v></c:pt><c:pt idx="1"><c:v>east</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:delete val="1"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#;
    let margins = r#"<pageMargins left="1" top="1" right="1" bottom="1" header="0.5" footer="0.5"/><drawing r:id="p0"/>"#;
    let book = Xlsx {
        sheets: vec![(margins.into(), "")],
        parts: &[("drawing", DRAWING), ("chart", CHART)],
        is_chart: true,
        ..Default::default()
    };
    let layout = book.pages();
    let [page] = &layout.pages[..] else {
        panic!("{} pages", layout.pages.len());
    };
    assert!(page.width > page.height);
    // The chart is as wide as the page, not as its anchor says.
    let words = find_words(&layout);
    let middle = |text| (word(&words, text).x + word(&words, text).end) / 2.0;
    let half = (page.width.0 as f32 - 2.0 * 1440.0) / 2.0;
    let step = middle("east") - middle("west");
    assert!(step > half * 0.8 && step < half, "{step} of {half}");
}

#[test]
fn text_in_the_middle_of_a_low_shape_goes_past_both_edges() {
    const DRAWING: &str = r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><d:oneCellAnchor><d:from><d:col>0</d:col><d:colOff>0</d:colOff><d:row>0</d:row><d:rowOff>635000</d:rowOff></d:from><d:ext cx="1270000" cy="63500"/><d:sp><d:nvSpPr><d:cNvPr id="1" name="a"/></d:nvSpPr><d:spPr><a:prstGeom prst="rect"/></d:spPr><d:txBody><a:bodyPr anchor="ctr"/><a:p><a:r><a:rPr sz="1000"/><a:t>low</a:t></a:r></a:p></d:txBody></d:sp><d:clientData/></d:oneCellAnchor></d:wsDr>"#;
    let after = format!(r#"{SETUP}<drawing r:id="p0"/>"#);
    let book = Xlsx {
        parts: &[("drawing", DRAWING)],
        ..Xlsx::new(WIDTHS, &row(r#"ht="100" customHeight="1""#, ""), &after)
    };
    // The shape is 100 twips high, and its middle is 1050 below the margin.
    // Letters of 200 twips stand about 70 below the middle of their line.
    let baseline = word(&book.words(), "low").y - 1440.0;
    assert!((1100.0..1140.0).contains(&baseline), "{baseline}");
}

#[test]
fn turned_shapes_can_keep_their_text_upright() {
    const DRAWING: &str = r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><d:twoCellAnchor><d:from><d:col>0</d:col><d:colOff>0</d:colOff><d:row>1</d:row><d:rowOff>0</d:rowOff></d:from><d:to><d:col>1</d:col><d:colOff>0</d:colOff><d:row>3</d:row><d:rowOff>0</d:rowOff></d:to><d:sp><d:nvSpPr><d:cNvPr id="1" name="a"/></d:nvSpPr><d:spPr><a:xfrm rot="5400000"><a:off x="0" y="0"/><a:ext cx="323850" cy="704850"/></a:xfrm><a:prstGeom prst="rect"/></d:spPr><d:txBody><a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0" upright="1"/><a:p><a:r><a:rPr sz="1000"/><a:t>up</a:t></a:r></a:p></d:txBody></d:sp><d:clientData/></d:twoCellAnchor></d:wsDr>"#;
    let book = Xlsx {
        parts: &[("drawing", DRAWING)],
        ..Xlsx::new(
            WIDTHS,
            &row(ROW, "").repeat(4),
            &format!(r#"{SETUP}<drawing r:id="p0"/>"#),
        )
    };
    let words = book.words();
    assert_eq!(words.len(), 1, "{words:?}");
    // The first line starts at the top left corner that the shape has on the
    // sheet.
    assert!(close(words[0].x, LEFT), "{words:?}");
    let top = 1440.0 + 255.0;
    assert!((top..top + 240.0).contains(&words[0].y), "{words:?}");
}

#[test]
fn controls_show_their_state() {
    const CONTROLS: &str = r#"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:x="urn:schemas-microsoft-com:office:excel">
<v:shape><v:textbox><div style="text-align:left"><font face="Arial" size="160">Check
   me<br></font></div></v:textbox><x:ClientData ObjectType="Checkbox"><x:Anchor>1, 0, 0, 0, 3, 0, 1, 0</x:Anchor><x:TextVAlign>Center</x:TextVAlign><x:Checked>1</x:Checked></x:ClientData></v:shape>
<v:shape><x:ClientData ObjectType="Drop"><x:Anchor>1, 0, 1, 0, 3, 0, 2, 0</x:Anchor><x:FmlaRange>$A$1:$A$3</x:FmlaRange><x:Sel>2</x:Sel></x:ClientData></v:shape>
<v:shape><v:textbox><div>Run</div></v:textbox><x:ClientData ObjectType="Button"><x:Anchor>1, 0, 2, 0, 3, 0, 3, 0</x:Anchor><x:PrintObject>False</x:PrintObject></x:ClientData></v:shape>
<v:shape><v:textbox><div>Remark</div></v:textbox><x:ClientData ObjectType="Note"><x:Anchor>1, 0, 2, 0, 3, 0, 3, 0</x:Anchor></x:ClientData></v:shape></xml>"#;
    let rows = ["one", "two", "three"].map(|name| row(ROW, &text(0, name)));
    let book = Xlsx {
        parts: &[("vmlDrawing", CONTROLS)],
        ..Xlsx::new(
            WIDTHS,
            &rows.concat(),
            &format!(r#"{SETUP}<legacyDrawing r:id="p0"/>"#),
        )
    };
    let layout = book.pages();
    let words = find_words(&layout);
    let beside = words.iter().filter(|word| word.x > LEFT + 1110.0);
    let shown: Vec<_> = beside.map(|word| word.text.as_str()).collect();
    assert_eq!(shown, ["Check", "me", "two"]);
    // Only a box that is checked has a tick, which is a line without a fill.
    let ticks = |layout: &Layout| {
        let items = layout.pages[0].items.iter();
        let ticks = items.filter(|item| {
            matches!(item, Item::Path(_, outline) if outline.fill.is_none() && outline.stroke.is_some())
        });
        ticks.count()
    };
    assert_eq!(ticks(&layout), 1);
}

#[test]
fn small_charts_can_share_their_limits() {
    let rows = [[2, -1], [4, -1]].map(|values| {
        let cells = values.map(|value| number(0, &value.to_string()));
        row(ROW, &cells.concat())
    });
    let after = format!(
        r#"{SETUP}<colBreaks><brk id="4" man="1"/></colBreaks><extLst><ext><x:sparklineGroups xmlns:x="urn:x" xmlns:m="urn:m"><x:sparklineGroup type="column" negative="1" minAxisType="group" maxAxisType="group"><x:colorSeries rgb="FF0000FF"/><x:colorNegative rgb="FFFF0000"/><x:sparklines><x:sparkline><m:f>Sheet1!A1:B1</m:f><m:sqref>E1</m:sqref></x:sparkline><x:sparkline><m:f>Sheet1!A2:B2</m:f><m:sqref>E2</m:sqref></x:sparkline></x:sparklines></x:sparklineGroup></x:sparklineGroups></ext></extLst>"#
    );
    // Charts are content that makes a page of its own.
    let mut layout = Xlsx::new(WIDTHS, &rows.concat(), &after).pages();
    assert_eq!(layout.pages.len(), 2);
    let items = layout.pages.remove(1).items.into_iter();
    let bars: Vec<_> = items
        .filter_map(|item| match item {
            Item::Rect(area, color) => Some((area, color)),
            _ => None,
        })
        .collect();
    let colors: Vec<_> = bars.iter().map(|bar| bar.1).collect();
    assert_eq!(colors, [BLUE, RED, BLUE, RED]);
    let unit = bars[1].0.height;
    assert!(unit > 20.0, "{bars:?}");
    for (bar, value) in bars.iter().zip([2.0, 1.0, 4.0, 1.0]) {
        assert!(close(bar.0.height, value * unit), "{bars:?}");
    }
    // Bars go up and down from the same line.
    assert!(close(bars[0].0.y + bars[0].0.height, bars[1].0.y));
}

#[test]
fn lines_only_end_in_cells_that_wrap() {
    let rows = row("", &text(0, "one\ntwo")) + &row("", &text(1, "one\ntwo"));
    let book = Xlsx {
        formats: r#"<xf><alignment wrapText="1"/></xf>"#,
        ..Xlsx::new(WIDTHS, &rows, SETUP)
    };
    let words = book.words();
    let shown: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(shown, ["onetwo", "one", "two"]);
    assert_eq!(to_text(&book), "one two\none two\n");
}

#[test]
fn an_empty_workbook_has_a_page_with_its_header() {
    let after = format!("{SETUP}<headerFooter><oddHeader>&amp;A</oddHeader></headerFooter>");
    let words = Xlsx::new("", "", &after).words();
    assert_eq!(words.len(), 1);
    assert_eq!((words[0].page, words[0].text.as_str()), (0, "Sheet1"));
}

#[test]
fn formulas_show_their_last_result_or_are_calculated() {
    // The first result is not the right one, but that of the file.
    let first = concat!(
        r#"<c><f>1+1</f><v>3</v></c><c><f>SUM(A2:B2)*2</f></c>"#,
        r#"<c t="str"><f>""</f><v></v></c><c><f>MADEUP(1)</f></c>"#,
    );
    let second = concat!(
        r#"<c><f t="shared" ref="A2:B2" si="0">A1+1</f></c>"#,
        r#"<c><f t="shared" si="0"/><v>5</v></c>"#,
        r#"<c><f t="array" ref="C2:D2">{1,2}*A2</f></c>"#,
    );
    let rows = row("", first) + &row("", second);
    let input = Xlsx::new("", &rows, SETUP).build();
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Txt);
    let (text, report) = engine.convert(&input, &options).unwrap();
    let text = String::from_utf8(text).unwrap();
    let words: Vec<_> = text.lines().map(str::trim_end).collect();
    assert_eq!(words, ["3\t18", "4\t5\t4\t8"]);
    let codes: Vec<_> = report.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, ["xlsx.uncalculated-formula"]);
    let mut messages = report.diagnostics.iter().map(|d| &d.message);
    assert!(messages.all(|message| message.contains("MADEUP")));
    let strict = engine.convert(&input, &options.strict(true));
    assert!(matches!(strict, Err(Error::Strict(_))), "{strict:?}");
}

#[test]
fn subtotals_leave_out_rows_that_a_filter_hides_but_not_those_hidden_by_hand() {
    let own = |number: u32| format!("<c><v>{number}</v></c>");
    let hidden = r#"hidden="1""#;
    let totals = concat!(
        "<c><f>SUBTOTAL(9,A1:A4)</f></c><c><f>SUBTOTAL(109,A1:A4)</f></c>",
        "<c><f>_xlfn.AGGREGATE(9,4,A1:A4)</f></c><c><f>_xlfn.AGGREGATE(9,5,A1:A4)</f></c>",
    );
    let rows = row("", &own(1)) + &row("", &own(2)) + &row(hidden, &own(4));
    let rows = rows + &row(hidden, &own(8)) + &row("", totals);
    let shown = |filter: &str| {
        let input = Xlsx::new("", &rows, &format!("{filter}{SETUP}")).build();
        let engine = Engine::builder().build();
        let (text, _) = engine
            .convert(&input, &ConvertOptions::new(Format::Txt))
            .unwrap();
        let text = String::from_utf8(text).unwrap();
        text.lines().last().unwrap().trim_end().to_owned()
    };
    let filter = |inner: &str| format!(r#"<autoFilter ref="A1:A3">{inner}</autoFilter>"#);
    let used =
        filter(r#"<filterColumn colId="0"><filters><filter val="2"/></filters></filterColumn>"#);
    assert_eq!(shown(&used), "11\t3\t11\t3");
    assert_eq!(shown(&filter("")), "15\t3\t15\t3");
}

/// Words of a table in a text file, without those in the header and footer.
fn table_words(content: &str) -> Vec<Word> {
    let engine = Engine::builder().build();
    let input = content.as_bytes();
    let options = ConvertOptions::new(Format::Pdf).from(Format::Csv);
    let (book, _) = engine.read_workbook(input, &options).unwrap();
    let library = FontLibrary::new(true, &[""; 0]).unwrap();
    let (layout, _) = layout_workbook(&book, &library, engine.limits(), false).unwrap();
    let mut words = find_words(&layout);
    let margins: Vec<_> = words.drain(..3).map(|word| word.text).collect();
    assert_eq!(margins, ["Sheet1", "Page", "1"]);
    words
}

#[test]
fn values_of_text_tables_stay_as_written_with_numbers_at_the_right() {
    let words = table_words("Item;Price;Day\npear;1,50;2024-01-05\nfig;007;soon\nyam;1.000;5\n");
    let shown: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    let expected = "Item Price Day pear 1,50 2024-01-05 fig 007 soon yam 1.000 5";
    assert_eq!(shown.join(" "), expected);
    let ends = ["1,50", "007", "1.000"].map(|text| word(&words, text).end);
    assert!(close(ends[0], ends[1]) && close(ends[0], ends[2]));
    assert!(close(word(&words, "2024-01-05").end, word(&words, "5").end));
    assert!(close(word(&words, "Day").x, word(&words, "soon").x));
    // The first column starts at the margin of 2 cm.
    assert!((1134.0..1160.0).contains(&word(&words, "Item").x));
}

#[test]
fn columns_of_text_tables_have_room_for_every_value() {
    // The text with the most letters is not the widest one.
    let words = table_words("iiiiiiiiiiii,a\nWWWWWWWWWWW,b\n\"one\ntwo\",c\nend,d\n");
    let wide = word(&words, "WWWWWWWWWWW");
    let next = ["a", "b", "c", "d"].map(|text| word(&words, text).x);
    assert!(next.iter().all(|x| close(*x, next[0]) && *x > wide.end));
    // Lines in a value make its row higher.
    let height = |first: &str, second: &str| word(&words, second).y - word(&words, first).y;
    let line = height("one", "two");
    assert!(line > 150.0);
    assert!(close(height("two", "end"), height("a", "b")));
}

#[test]
fn cells_are_read_once_and_as_a_whole() {
    let text =
        |at: &str, text: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#);
    // The fourth column is on a page of its own, and so is the last row.
    let mut rows = [
        "<row r=\"1\">".to_owned(),
        text("A1", "Item"),
        text("C1", "Sum"),
        text("D1", "Note"),
        "</row><row r=\"3\">".into(),
        text("A3", "tall"),
        text("C3", "goes on over the edge of the page"),
        "</row><row r=\"4\">".into(),
        r#"<c r="C4" s="1"><v>123456789</v></c>"#.into(),
        text("D4", "seen"),
        "</row>".into(),
    ]
    .concat();
    rows += &format!("<row r=\"30\">{}</row>", text("A30", "last"));
    let after = format!(r#"<mergeCells count="1"><mergeCell ref="A3:B4"/></mergeCells>{SETUP}"#);
    let columns = r#"<cols><col min="1" max="2" width="9" customWidth="1"/><col min="3" max="3" width="6" customWidth="1"/><col min="4" max="4" width="30" customWidth="1"/></cols>"#;
    let mut book = Xlsx::new(columns, &rows, &after);
    book.names = r#"<definedNames><definedName name="_xlnm.Print_Titles" localSheetId="0">Sheet1!$1:$1</definedName></definedNames>"#;
    book.formats = r#"<xf numFmtId="2" applyNumberFormat="1"/>"#;

    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf);
    let (mut book, _) = engine.read_workbook(&book.build(), &options).unwrap();
    let target = Arc::new(LinkTarget::Uri("https://example.com".into()));
    book.sheets[0].links.push((
        CellRange {
            left: 0,
            top: 29,
            right: 1,
            bottom: 29,
        },
        target,
    ));
    let library = FontLibrary::new(true, &[""; 0]).unwrap();
    let (layout, _) = layout_workbook(&book, &library, engine.limits(), true).unwrap();
    assert_eq!(layout.pages.len(), 3);
    // Empty rows and columns are left out. The number shows as signs, but is read.
    assert_eq!(
        outline(&layout),
        "Section(Table[Sheet1](Head(TR(THColumn(Item)THColumn(Sum)THColumn(Note)))\
         Rows(TR(TD1x2(tall)TD1x1(goes on over the edge of the page)TD1x1())\
         TR(TD1x1(123456789.00)TD1x1(seen))TR(TD1x1(Link(last))TD2x1()))))"
    );
}

#[test]
fn pages_written_one_by_one_are_the_same_as_all_at_once() {
    #[derive(Default)]
    struct Count(usize);

    impl PageSink for Count {
        fn page(&mut self, _: Page, _: &FontSet, _: &HashMap<String, Destination>) {
            self.0 += 1;
        }

        fn restart(&mut self) {
            self.0 = 0;
        }
    }

    let after =
        format!("{SETUP}<headerFooter><oddFooter>&amp;P of &amp;N</oddFooter></headerFooter>");
    let rows: String = (0..60)
        .map(|i| row("", &number(0, &i.to_string())))
        .collect();
    let mut book = Xlsx::new("", &rows, &after);
    book.sheets.push(book.sheets[0].clone());
    let file = book.build();

    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf);
    let (book, _) = engine.read_workbook(&file, &options).unwrap();
    let library = FontLibrary::new(true, &[""; 0]).unwrap();
    let limits = Limits::default();
    let (layout, _) = layout_workbook(&book, &library, &limits, false).unwrap();
    assert!(layout.pages.len() > 4);
    let mut found = Diagnostics::default();
    let standards = Standards::new();
    let expected = export_pdf(&layout, &book.metadata, standards, &limits, &mut found).unwrap();
    let (pdf, report) = engine.convert(&file, &options).unwrap();
    assert!(pdf == expected);
    assert_eq!(report.pages, Some(layout.pages.len()));

    // None of them stays in memory.
    let mut count = Count::default();
    let (rest, _) = layout_workbook_to(&book, &library, &limits, false, Some(&mut count)).unwrap();
    assert_eq!((count.0, rest.pages.len()), (layout.pages.len(), 0));
    assert_eq!(
        rest.headings.last().unwrap().target,
        layout.headings.last().unwrap().target
    );
}
