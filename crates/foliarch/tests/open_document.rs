//! What the pages of OpenDocument spreadsheets show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Word, close, find_words, flatten_pages, word, zip};
use foliarch::layout::{FontLibrary, Item, Layout, layout_workbook};
use foliarch::{ConvertOptions, Engine, Format, Limits, Moment};
use foliarch_core::word::Rgb;

/// Margins of one inch around a page of 6 by 4 inches.
const LEFT: f32 = 1440.0;
const TOP: f32 = 1440.0;
const RED: Rgb = Rgb(0xFF, 0, 0);
const GREEN: Rgb = Rgb(0, 0xFF, 0);

/// A spreadsheet in Liberation Sans of 10 points. The column style `c` is one
/// inch wide and the row style `r` half an inch high.
#[derive(Default)]
struct Ods {
    /// Automatic styles besides `c` and `r`.
    styles: &'static str,
    /// What follows the properties in the page layout, and what the master
    /// page contains.
    page: (&'static str, &'static str),
    /// Attributes of the page.
    print: &'static str,
    /// Content of `office:spreadsheet`.
    tables: String,
}

impl Ods {
    /// A spreadsheet with a table, given its attributes and content.
    fn new(attributes: &str, content: &str) -> Self {
        Self {
            tables: table(attributes, content),
            ..Default::default()
        }
    }

    /// The document in a single XML file.
    fn build(&self) -> String {
        let Self {
            styles,
            page: (margins, master),
            print,
            tables,
        } = self;
        let names: String = [
            ("office", "urn:oasis:names:tc:opendocument:xmlns:office:1.0"),
            ("style", "urn:oasis:names:tc:opendocument:xmlns:style:1.0"),
            ("text", "urn:oasis:names:tc:opendocument:xmlns:text:1.0"),
            ("table", "urn:oasis:names:tc:opendocument:xmlns:table:1.0"),
            ("draw", "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"),
            (
                "number",
                "urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0",
            ),
            ("chart", "urn:oasis:names:tc:opendocument:xmlns:chart:1.0"),
            (
                "fo",
                "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0",
            ),
            (
                "svg",
                "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0",
            ),
            ("xlink", "http://www.w3.org/1999/xlink"),
            ("of", "urn:oasis:names:tc:opendocument:xmlns:of:1.2"),
            (
                "calcext",
                "urn:org:documentfoundation:names:experimental:calc:xmlns:calcext:1.0",
            ),
        ]
        .iter()
        .map(|(name, uri)| format!(r#" xmlns:{name}="{uri}""#))
        .collect();
        format!(
            r##"<office:document{names} office:mimetype="application/vnd.oasis.opendocument.spreadsheet" office:version="1.3">
<office:styles><style:default-style style:family="table-cell"><style:text-properties style:font-name="Liberation Sans" fo:font-family="Liberation Sans" fo:font-size="10pt"/></style:default-style><style:style style:name="Default" style:family="table-cell"/><style:style style:name="Good" style:family="table-cell" style:parent-style-name="Default"><style:table-cell-properties fo:background-color="#00ff00"/></style:style></office:styles>
<office:automatic-styles><style:style style:name="t" style:family="table" style:master-page-name="M"><style:table-properties table:display="true"/></style:style><style:style style:name="off" style:family="table" style:master-page-name="M"><style:table-properties table:display="false"/></style:style><style:style style:name="c" style:family="table-column"><style:table-column-properties style:column-width="1in"/></style:style><style:style style:name="r" style:family="table-row"><style:table-row-properties style:row-height="0.5in" style:use-optimal-row-height="false"/></style:style>{styles}
<style:page-layout style:name="P"><style:page-layout-properties fo:page-width="6in" fo:page-height="4in" fo:margin="1in" fo:margin-top="1in" fo:margin-bottom="1in" fo:margin-left="1in" fo:margin-right="1in" {print}/>{margins}</style:page-layout></office:automatic-styles>
<office:master-styles><style:master-page style:name="M" style:page-layout-name="P">{master}</style:master-page></office:master-styles>
<office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body></office:document>"##
        )
    }

    /// Pages as printed on 2026-12-23.
    fn pages(&self) -> Layout<'static> {
        pages(self.build().as_bytes())
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
    }

    fn text(&self) -> String {
        let options = ConvertOptions::new(Format::Txt);
        let engine = Engine::builder().build();
        let (text, _) = engine.convert(self.build().as_bytes(), &options).unwrap();
        String::from_utf8(text).unwrap().trim_end().to_owned()
    }
}

fn pages(document: &[u8]) -> Layout<'static> {
    static LIBRARY: LazyLock<FontLibrary> =
        LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
    let engine = Engine::builder().build();
    let now = Moment::parse("2026-12-23T00:05").unwrap();
    let options = ConvertOptions::new(Format::Pdf).now(now);
    let (book, _) = engine.read_workbook(document, &options).unwrap();
    let (mut layout, _) = layout_workbook(&book, &LIBRARY, engine.limits(), false).unwrap();
    flatten_pages(&mut layout);
    layout
}

/// A table with columns of one inch.
fn table(attributes: &str, content: &str) -> String {
    format!(
        r#"<table:table table:style-name="t" {attributes}><table:table-column table:style-name="c" table:number-columns-repeated="40"/>{content}</table:table>"#
    )
}

/// A row that is half an inch high.
fn row(attributes: &str, cells: &str) -> String {
    format!(r#"<table:table-row table:style-name="r" {attributes}>{cells}</table:table-row>"#)
}

fn text(attributes: &str, text: &str) -> String {
    format!(
        r#"<table:table-cell office:value-type="string" {attributes}><text:p>{text}</text:p></table:table-cell>"#
    )
}

fn number(attributes: &str, value: &str) -> String {
    format!(
        r#"<table:table-cell office:value-type="float" office:value="{value}" {attributes}><text:p>stored</text:p></table:table-cell>"#
    )
}

/// Filled areas of a page with their colour, from their left top corner on.
fn fills(layout: &Layout, page: usize) -> Vec<([f32; 4], Rgb)> {
    let items = layout.pages[page].items.iter();
    let fills = items.filter_map(|item| {
        let (area, color) = match item {
            Item::Rect(area, color) => (area, *color),
            Item::Path(area, outline) => (area, outline.fill.as_ref()?.color()?),
            _ => return None,
        };
        Some(([area.x, area.y, area.width, area.height], color))
    });
    fills.collect()
}

fn is_at(own: [f32; 4], other: [f32; 4]) -> bool {
    own.iter().zip(other).all(|(a, b)| close(*a, b))
}

#[test]
fn repeated_cells_and_rows_stand_in_columns_and_rows_of_their_own() {
    let cells = text(r#"table:number-columns-repeated="2""#, "a") + &number("", "12");
    let book = Ods::new("", &row(r#"table:number-rows-repeated="2""#, &cells));
    let words = book.words();
    let shown: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(shown, ["a", "a", "12", "a", "a", "12"]);
    // Text has 0.35 mm to the left, and numbers to the right.
    for (index, line) in words.chunks(3).enumerate() {
        assert!(close(line[0].x, LEFT + 20.0), "{line:?}");
        assert!(close(line[1].x, LEFT + 1440.0 + 20.0), "{line:?}");
        assert!(close(line[2].end, LEFT + 3.0 * 1440.0 - 20.0), "{line:?}");
        // Text stands at the bottom of rows of 720 twips.
        let bottom = TOP + 720.0 * (index + 1) as f32;
        assert!(
            (bottom - 80.0..bottom - 40.0).contains(&line[0].y),
            "{line:?}"
        );
    }
}

#[test]
fn values_follow_the_styles_of_their_language() {
    const STYLES: &str = r#"
<number:number-style style:name="n1" number:language="de" number:country="DE"><number:number number:decimal-places="2" number:min-decimal-places="2" number:min-integer-digits="1" number:grouping="true"/></number:number-style>
<number:number-style style:name="n2"><number:number number:decimal-places="2" number:min-decimal-places="0" number:min-integer-digits="1"/></number:number-style>
<number:date-style style:name="n3" number:language="de" number:country="DE"><number:day/><number:text>. </number:text><number:month number:style="long" number:textual="true"/><number:text> </number:text><number:year number:style="long"/></number:date-style>
<number:percentage-style style:name="n4"><number:number number:decimal-places="1" number:min-decimal-places="1" number:min-integer-digits="1"/><number:text>%</number:text></number:percentage-style>
<number:number-style style:name="n5p0" style:volatile="true"><number:number number:decimal-places="0" number:min-integer-digits="1"/></number:number-style>
<number:number-style style:name="n5"><number:text>(</number:text><number:number number:decimal-places="0" number:min-integer-digits="1"/><number:text>)</number:text><style:map style:condition="value()&gt;=0" style:apply-style-name="n5p0"/></number:number-style>
<number:number-style style:name="n6"><number:scientific-number number:decimal-places="0" number:min-integer-digits="1" number:min-exponent-digits="2" number:exponent-interval="3" number:forced-exponent-sign="true"/></number:number-style>
<number:number-style style:name="n7"><number:fraction number:min-integer-digits="2" number:min-numerator-digits="1" number:min-denominator-digits="1"/></number:number-style>
<style:style style:name="s6" style:family="table-cell" style:data-style-name="n6"/><style:style style:name="s7" style:family="table-cell" style:data-style-name="n7"/>
<style:style style:name="s1" style:family="table-cell" style:data-style-name="n1"/><style:style style:name="s2" style:family="table-cell" style:data-style-name="n2"/><style:style style:name="s3" style:family="table-cell" style:data-style-name="n3"/><style:style style:name="s4" style:family="table-cell" style:data-style-name="n4"/><style:style style:name="s5" style:family="table-cell" style:data-style-name="n5"/>"#;
    let styled = |style: u32| format!(r#"table:style-name="s{style}""#);
    let cells = [
        number(&styled(1), "1234.5"),
        number(&styled(2), "3"),
        number(&styled(2), "3.25"),
        format!(
            r#"<table:table-cell {} office:value-type="date" office:date-value="2026-03-04"/>"#,
            styled(3)
        ),
        number(&styled(4), "0.125"),
        number(&styled(5), "7"),
        number(&styled(5), "-7"),
        number(&styled(6), "12000"),
        number(&styled(7), "1.25"),
        r#"<table:table-cell office:value-type="boolean" office:boolean-value="true"/>"#.into(),
    ];
    let book = Ods {
        styles: STYLES,
        ..Ods::new("", &row("", &cells.concat()))
    };
    // Decimals that are not needed go with their sign.
    assert_eq!(
        book.text(),
        "1.234,50\t3\t3.25\t4. März 2026\t12.5%\t7\t(7)\t12E+03\t01 1/4\tTRUE"
    );
}

#[test]
fn pages_follow_print_ranges_breaks_headers_and_hidden_tables() {
    let rows = |from: usize, to: usize| -> String {
        let row = |i| row("", &(text("", &format!("r{i}")) + &text("", "x")));
        (from..to).map(row).collect()
    };
    let head = format!(
        "<table:table-header-rows>{}</table:table-header-rows>",
        row("", &text("", "head"))
    );
    let content = head
        + &rows(1, 3)
        + &rows(3, 4).replace(r#"style-name="r""#, r#"style-name="b""#)
        + &rows(4, 9);
    let hidden = table("", &rows(90, 91)).replace(r#"style-name="t""#, r#"style-name="off""#);
    let mut book = Ods {
        styles: r#"<style:style style:name="b" style:family="table-row"><style:table-row-properties style:row-height="0.5in" style:use-optimal-row-height="false" fo:break-before="page"/></style:style>"#,
        page: (
            r#"<style:header-style><style:header-footer-properties fo:min-height="0.4in" fo:margin-bottom="0.1in"/></style:header-style>"#,
            r#"<style:header><text:p><text:sheet-name>?</text:sheet-name>:<text:page-number>9</text:page-number>/<text:page-count>9</text:page-count></text:p></style:header>"#,
        ),
        ..Ods::new(
            r#"table:name="Main" table:print-ranges="Main.A1:Main.A8""#,
            &content,
        )
    };
    book.tables.insert_str(0, &hidden);
    let words = book.words();
    let on = |page: usize| {
        let words = words.iter().filter(move |word| word.page == page);
        words
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    // Two inches without the header of 0.4 inches have room for three rows.
    assert_eq!(on(0), "Main:1/4 head r1 r2");
    assert_eq!(on(1), "Main:2/4 head r3 r4");
    assert_eq!(on(2), "Main:3/4 head r5 r6");
    assert_eq!(on(3), "Main:4/4 head r7");
    assert_eq!(words.last().unwrap().page, 3);
}

#[test]
fn tables_shrink_to_the_pages_they_should_fit() {
    let cells: String = (0..8).map(|i| text("", &format!("c{i}"))).collect();
    let plain = Ods::new("", &row("", &cells));
    assert_eq!(plain.pages().pages.len(), 2);
    let book = Ods {
        print: r#"style:scale-to-X="1" style:scale-to-Y="1""#,
        ..plain
    };
    let words = book.words();
    assert!(words.iter().all(|word| word.page == 0));
    // Eight inches in four.
    let step = word(&words, "c7").x - word(&words, "c6").x;
    assert!((700.0..=720.0).contains(&step), "{step}");
}

#[test]
fn borders_of_the_first_cell_go_around_a_merged_area() {
    let cells = text(
        r#"table:style-name="s" table:number-columns-spanned="2" table:number-rows-spanned="1""#,
        "wide",
    ) + r#"<table:covered-table-cell/>"#;
    let book = Ods {
        styles: r##"<style:style style:name="s" style:family="table-cell"><style:table-cell-properties fo:border-right="2pt solid #ff0000"/></style:style>"##,
        ..Ods::new("", &row("", &cells))
    };
    let shown = fills(&book.pages(), 0);
    let red: Vec<_> = shown.iter().filter(|(_, color)| *color == RED).collect();
    let [([x, _, width, _], _)] = red[..] else {
        panic!("{shown:?}");
    };
    assert!(close(x + width / 2.0, LEFT + 2.0 * 1440.0), "{shown:?}");
}

#[test]
fn conditions_take_truth_values_as_numbers() {
    let conditions = r#"<calcext:conditional-formats><calcext:conditional-format calcext:target-range-address="S.A1:S.B2"><calcext:condition calcext:apply-style-name="Good" calcext:value="=1" calcext:base-cell-address="S.A1"/></calcext:conditional-format></calcext:conditional-formats>"#;
    let truth = |value| {
        format!(r#"<table:table-cell office:value-type="boolean" office:boolean-value="{value}"/>"#)
    };
    let rows = row("", &(truth("true") + &truth("false")))
        + &row("", &(number("", "2") + &number("", "1")));
    let book = Ods::new(r#"table:name="S""#, &(rows + conditions));
    let shown = fills(&book.pages(), 0);
    let expected = [
        [LEFT, TOP, 1440.0, 720.0],
        [LEFT + 1440.0, TOP + 720.0, 1440.0, 720.0],
    ];
    assert_eq!(shown.len(), 2, "{shown:?}");
    for ((area, color), other) in shown.iter().zip(expected) {
        assert!(*color == GREEN && is_at(*area, other), "{shown:?}");
    }
}

#[test]
fn formulas_without_a_result_are_calculated() {
    let formula = |formula: &str, rest: &str| {
        format!(r#"<table:table-cell table:formula="{formula}" {rest}/>"#)
    };
    let cells = [
        number("", "2"),
        number("", "3"),
        formula("of:=SUM([.A1:.B1];4)", ""),
        formula("of:=[$S.A1]*2", ""),
        // A stored result counts.
        formula("of:=1+1", r#"office:value-type="float" office:value="5""#),
        formula("of:=IFERROR(#DIV/0!;7)", ""),
    ];
    let book = Ods::new(r#"table:name="S""#, &row("", &cells.concat()));
    assert_eq!(book.text(), "2\t3\t9\t4\t5\t7");
}

#[test]
fn shapes_follow_their_cells_or_keep_their_place_on_the_page() {
    const RECTANGLE: &str = r#"<draw:enhanced-geometry svg:viewBox="0 0 100 100" draw:enhanced-path="M 0 0 L 100 0 100 100 0 100 Z N"/>"#;
    let shape = |attributes: &str, style: &str| {
        format!(
            r#"<draw:custom-shape draw:style-name="{style}" {attributes}>{RECTANGLE}</draw:custom-shape>"#
        )
    };
    // The end cell wins against the size that is left from before.
    let anchored = shape(
        r#"table:end-cell-address="S.B2" table:end-x="0.5in" table:end-y="0.25in" svg:x="0.25in" svg:y="0in" svg:width="9in" svg:height="9in""#,
        "red",
    );
    let free = shape(
        r#"svg:x="2in" svg:y="1in" svg:width="1in" svg:height="0.5in""#,
        "green",
    );
    let first = format!("<table:table-cell>{anchored}</table:table-cell>");
    let content = format!("<table:shapes>{free}</table:shapes>")
        + &row("", &first)
        + &row("", &text("", "x"));
    let mut book = Ods {
        styles: r##"<style:style style:name="red" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#ff0000" draw:stroke="none"/></style:style><style:style style:name="green" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#00ff00" draw:stroke="none"/></style:style>"##,
        ..Default::default()
    };
    // Shapes come before the columns.
    let (shapes, rows) = content.split_once("</table:shapes>").unwrap();
    book.tables = table(r#"table:name="S""#, rows).replacen(
        "<table:table-column",
        &format!("{shapes}</table:shapes><table:table-column"),
        1,
    );
    let shown = fills(&book.pages(), 0);
    let find = |wanted: Rgb| {
        let found = shown.iter().find(|(_, color)| *color == wanted);
        found.unwrap_or_else(|| panic!("{shown:?}")).0
    };
    let red = [LEFT + 360.0, TOP, 1440.0 + 720.0 - 360.0, 720.0 + 360.0];
    assert!(is_at(find(RED), red), "{shown:?}");
    let green = [LEFT + 2880.0, TOP + 1440.0, 1440.0, 720.0];
    assert!(is_at(find(GREEN), green), "{shown:?}");
}

#[test]
fn charts_take_their_values_from_the_cells() {
    // Its copy of the data is old.
    const CHART: &str = r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:chart="urn:oasis:names:tc:opendocument:xmlns:chart:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink">
<office:automatic-styles><style:style style:name="s" style:family="chart"><style:chart-properties chart:data-label-number="value" chart:label-position="outside"/></style:style><style:style style:name="c" style:family="chart"><style:chart-properties chart:display-label="true"/></style:style><style:style style:name="v" style:family="chart"><style:chart-properties chart:display-label="false"/></style:style></office:automatic-styles>
<office:body><office:chart><chart:chart xlink:href=".." chart:class="chart:bar" svg:width="1.9in" svg:height="1.2in"><chart:title><text:p>Harvest</text:p></chart:title><chart:plot-area><chart:axis chart:dimension="x" chart:name="primary-x" chart:style-name="c"><chart:categories table:cell-range-address="S.A1:S.A2"/></chart:axis><chart:axis chart:dimension="y" chart:name="primary-y" chart:style-name="v"/><chart:series chart:style-name="s" chart:class="chart:bar" chart:values-cell-range-address="S.B1:S.B2"/></chart:plot-area>
<table:table table:name="local-table"><table:table-rows><table:table-row><table:table-cell office:value-type="string"><text:p>old</text:p></table:table-cell><table:table-cell office:value-type="float" office:value="99"/></table:table-row></table:table-rows></table:table></chart:chart></office:chart></office:body></office:document-content>"#;
    let frame = r##"<draw:frame svg:x="0in" svg:y="0.5in" svg:width="1.9in" svg:height="1.2in"><draw:object xlink:href="./Object 1" draw:notify-on-update-of-ranges="S.A1:S.B2"/></draw:frame>"##;
    let rows = row(
        "",
        &(text("", "north")
            + &number("", "11")
            + &format!("<table:table-cell>{frame}</table:table-cell>")),
    ) + &row("", &(text("", "south") + &number("", "13")));
    let mimetype = "application/vnd.oasis.opendocument.spreadsheet";
    let manifest = format!(
        r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"><manifest:file-entry manifest:full-path="/" manifest:media-type="{mimetype}"/><manifest:file-entry manifest:full-path="Object 1/" manifest:media-type="application/vnd.oasis.opendocument.chart"/></manifest:manifest>"#
    );
    let content = Ods::new(r#"table:name="S""#, &rows)
        .build()
        .replace("office:document ", "office:document-content ")
        .replace("office:document>", "office:document-content>");
    let document = zip(vec![
        ("mimetype".into(), mimetype.to_owned()),
        ("content.xml".into(), content),
        ("Object 1/content.xml".into(), CHART.into()),
        ("META-INF/manifest.xml".into(), manifest),
    ]);
    assert_eq!(
        Format::detect(&document, &Limits::default()).unwrap(),
        Format::Ods
    );
    let words = find_words(&pages(&document));
    let mut shown: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    shown.sort_unstable();
    // Everything twice, in the cells and in the chart.
    assert_eq!(
        shown,
        [
            "11", "11", "13", "13", "Harvest", "north", "north", "south", "south"
        ]
    );
}

#[test]
fn open_documents_are_told_apart_by_their_type() {
    let book = Ods::new("", &row("", &text("", "x"))).build();
    let detect = |document: &str| Format::detect(document.as_bytes(), &Limits::default());
    assert_eq!(detect(&book).unwrap(), Format::Ods);
    let template = book.replace(
        "opendocument.spreadsheet\"",
        "opendocument.spreadsheet-template\"",
    );
    assert_eq!(detect(&template).unwrap(), Format::Ots);
    let letter = book.replace("opendocument.spreadsheet\"", "opendocument.text\"");
    assert_eq!(detect(&letter).unwrap(), Format::Odt);
    let drawing = book.replace("opendocument.spreadsheet\"", "opendocument.graphics\"");
    assert_eq!(detect(&drawing).unwrap(), Format::Odg);
}

#[test]
fn styles_without_a_parent_inherit_from_the_usual_one() {
    // As Excel writes them.
    let cells = text(r#"table:style-name="own""#, "wide") + &text("", "wide");
    let book = Ods {
        styles: r#"<style:style style:name="Default" style:family="table-cell"><style:text-properties fo:font-size="20pt"/></style:style><style:style style:name="own" style:family="table-cell"/>"#,
        ..Ods::new("", &row("", &cells))
    };
    let words = book.words();
    let width = |i: usize| words[i].end - words[i].x;
    // Cells without a style have the usual one as well.
    assert!(close(width(0), width(1)), "{words:?}");
    let small = Ods::new("", &row("", &text("", "wide"))).words();
    assert!(close(width(0), 2.0 * (small[0].end - small[0].x)));
}

#[test]
fn rows_with_an_optimal_height_are_measured_again() {
    let rows = ["a", "b", "c"].map(|own| {
        let style = if own == "b" { "loose" } else { "r" };
        row("", &text("", own)).replace(
            r#"table:style-name="r""#,
            &format!(r#"table:style-name="{style}""#),
        )
    });
    let book = Ods {
        styles: r#"<style:style style:name="loose" style:family="table-row"><style:table-row-properties style:row-height="0.9in" style:use-optimal-row-height="true"/></style:style>"#,
        ..Ods::new("", &rows.concat())
    };
    let words = book.words();
    // The usual row has 0.45 cm.
    let step = word(&words, "b").y - word(&words, "a").y;
    assert!((250.0..=262.0).contains(&step), "{step}");
}
