//! Sheets and slides inside of documents that are described in code.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed setup fails the test"
)]

mod common;

use std::sync::{Arc, LazyLock};

use common::{Word, close, codes, find_words, flatten_pages, outline, word};
use foliarch::Twips;
use foliarch::document::{Document, Element, Page, Panel, Presentation, Sheet, Slide, Workbook};
use foliarch::layout::{FontLibrary, Item, Layout};
use foliarch::sheet::CellRange;
use foliarch::word::{Block, CellAlign, Inline, Paragraph, Run, TextDirection};
use foliarch::{Archive, ConvertOptions, Diagnostics, Engine, Format, Limits, Moment, Standards};
use foliarch_core::drawing::{Drawing, DrawingContent, Shape, TextBox, TextFit};
use foliarch_core::geometry::WHOLE;
use foliarch_core::slide::{Purpose, Slide as Model, SlideObject};

static FONTS: LazyLock<FontLibrary> = LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());

fn book(csv: &str) -> Workbook {
    let mut options = ConvertOptions::new(Format::Pdf);
    options.from = Some(Format::Csv);
    let engine = Engine::builder().build();
    engine.read_workbook(csv.as_bytes(), &options).unwrap().0
}

fn range(top: u32, left: u32, bottom: u32, right: u32) -> CellRange {
    CellRange {
        left,
        top,
        right,
        bottom,
    }
}

/// Pages of 400 by 300 points with 200 for the content.
fn page(document: Document) -> (Layout<'static>, Diagnostics) {
    let document = document.page(Page::new(400.0, 300.0).margins(50.0, 50.0));
    document.layout(&FONTS, &Limits::default()).unwrap()
}

fn words(element: impl Into<Element>) -> Vec<Word> {
    let (mut layout, _) = page(Document::new().with(element));
    flatten_pages(&mut layout);
    find_words(&layout)
}

fn error(element: impl Into<Element>) -> String {
    let document = Document::new().with(element);
    let result = document.layout(&FONTS, &Limits::default());
    result.err().map(|error| error.to_string()).unwrap()
}

#[test]
fn a_sheet_goes_on_over_the_pages_with_the_header_of_its_table() {
    // A title, a table with a header, and a note below it.
    let rows: String = (0..60).map(|row| format!("a{row},b{row}\n")).collect();
    let mut book = book(&format!("title,\n,\nhead,value\n{rows},\nnote,\n"));
    book.sheets[0].filters = vec![range(2, 0, 62, 1)];
    // Every two rows of the table belong together.
    let merges = (0..30).map(|pair| range(3 + 2 * pair, 2, 4 + 2 * pair, 2));
    book.sheets[0].merges = merges.collect();
    let words = words(Sheet::new(book));

    let on = |text: &str| -> Vec<usize> {
        let found = words.iter().filter(|word| word.text == text);
        found.map(|word| word.page).collect()
    };
    let last = word(&words, "a59").page;
    assert!(last >= 3, "{last}");
    assert_eq!(on("head"), (0..=last).collect::<Vec<_>>());
    assert_eq!((on("title"), on("note").len()), (vec![0], 1));
    for row in 0..60 {
        let [first, second] = ["a", "b"].map(|column| word(&words, &format!("{column}{row}")));
        assert_eq!((first.page, first.y), (second.page, second.y));
        let pair = word(&words, &format!("a{}", row ^ 1));
        assert_eq!(first.page, pair.page, "row {row}");
        if row > 0 {
            let above = word(&words, &format!("a{}", row - 1));
            assert!((above.page, above.y) < (first.page, first.y), "row {row}");
        }
    }
    // The first row of a page is right below the header, as on the first page.
    let gap = |page: usize| {
        let mut own: Vec<_> = words.iter().filter(|word| word.page == page).collect();
        own.retain(|word| word.text == "head" || word.text.starts_with('a'));
        own[1].y - own[0].y
    };
    assert!((1..=last).all(|page| close(gap(page), gap(0))));
}

#[test]
fn a_sheet_shows_the_cells_it_is_asked_for() {
    let mut book = book("a1,b1,c1\na2,b2,c2\na3,b3,c3\n");
    book.sheets[0].name = "Data".into();
    let mut second = book.sheets[0].clone();
    (second.name, second.hidden) = ("Hidden".into(), true);
    second.cells.retain(|(row, _), _| *row == 0);
    book.sheets.push(second);
    let name = |text: &str| (None, text.to_owned());
    book.names.insert(name("corner"), "=Data!$B$2:$C$3".into());
    let book = Arc::new(book);
    let shown =
        |sheet: Sheet| -> Vec<String> { words(sheet).into_iter().map(|word| word.text).collect() };
    let new = || Sheet::new(book.clone());
    assert_eq!(shown(new()).len(), 9);
    assert_eq!(shown(new().range("B1:B2")), ["b1", "b2"]);
    assert_eq!(shown(new().range("$c:$C")), ["c1", "c2", "c3"]);
    assert_eq!(shown(new().range("Corner")), ["b2", "c2", "b3", "c3"]);
    assert_eq!(shown(new().name("hidden")), ["a1", "b1", "c1"]);
    assert_eq!(shown(new().range("E5:F6")).len(), 0);

    assert!(error(new().name("Datos")).contains("no sheet `Datos`, only `Data`, `Hidden`"));
    assert!(error(new().range("nowhere")).contains("`nowhere`"));
    assert!(error(new().name("Hidden").range("corner")).contains("`corner`"));
}

#[test]
fn a_sheet_gets_the_width_of_its_place() {
    let book = Arc::new(book("left,,,,,,,,,,,,,,right\n"));
    let sheet = || Sheet::new(book.clone());
    let (_, found) = page(Document::new().with(sheet()));
    assert_eq!(codes(found.iter()), ["sheet.scale"]);
    let all = words(sheet());
    let whole = word(&all, "right").x - word(&all, "left").x;
    // The page has room from 1000 to 7000.
    let end = word(&all, "right").end;
    assert!((6800.0..7000.0).contains(&end), "{end}");
    let half = words(sheet().width(150.0).right());
    let [left, right] = ["left", "right"].map(|text| word(&half, text).x);
    assert!(close((right - left) * 2.0, whole));
    assert!((4000.0..4050.0).contains(&left), "{left}");
}

fn deck() -> Presentation {
    let run = Run {
        content: vec![Inline::Text("Text".into())],
        ..Run::default()
    };
    let block = Block::Paragraph(Paragraph {
        runs: vec![run],
        ..Paragraph::default()
    });
    let text = TextBox {
        blocks: vec![block].into(),
        before: Vec::new(),
        continues: false,
        area: WHOLE,
        insets: [Twips::ZERO; 4],
        direction: TextDirection::Horizontal,
        stays_upright: false,
        rotation: 0.0,
        clips: false,
        align: CellAlign::Top,
        place: None,
        columns: None,
        fit: TextFit::Spill,
        color: None,
        warp: None,
    };
    let shape = DrawingContent::Shape(Shape {
        text: Some(text),
        ..Shape::default()
    });
    let slide = Model {
        title: Some("Text".into()),
        objects: vec![SlideObject {
            x: Twips(4000),
            y: Twips(2000),
            drawing: Drawing::new(shape, Twips(4000), Twips(2000)),
            link: None,
            purpose: Purpose::Title,
        }],
        ..Model::default()
    };
    Presentation {
        size: [Twips(12000), Twips(8000)],
        slides: vec![slide],
        first_number: 1,
        ..Presentation::default()
    }
}

#[test]
fn a_slide_keeps_its_proportions() {
    let deck = Arc::new(deck());
    let place = |slide: Slide| {
        let (mut layout, _) = page(Document::new().with(slide));
        flatten_pages(&mut layout);
        let paper = layout.pages[0].items.iter().find_map(|item| match item {
            Item::Rect(area, _) => Some([area.x, area.y, area.width, area.height]),
            _ => None,
        });
        (paper.unwrap(), word(&find_words(&layout), "Text").x)
    };
    let near = |found: ([f32; 4], f32), paper: [f32; 4], x: f32| {
        let is_close = paper.iter().zip(found.0).all(|(a, b)| close(*a, b));
        assert!(is_close && close(found.1, x), "{found:?}");
    };
    let new = || Slide::new(deck.clone(), 1);
    // As wide as the page has room, 6000 by 4000 twips.
    near(place(new()), [1000.0, 1000.0, 6000.0, 4000.0], 3000.0);
    let small = new().width(150.0).height(50.0).center();
    near(place(small), [3250.0, 1000.0, 1500.0, 1000.0], 3750.0);

    assert!(error(Slide::new(deck.clone(), 2)).contains("no slide 2"));
    assert!(error(Slide::new(deck.clone(), 0)).contains("no slide 0"));
}

#[test]
fn sheets_and_slides_are_read_where_they_are() {
    let mut book = book("name,count\none,1\ntwo,2\n");
    book.sheets[0].name = "Data".into();
    book.sheets[0].filters = vec![range(0, 0, 2, 1)];
    let book = Arc::new(book);
    let deck = Arc::new(deck());
    let standards = Standards::new().archive(Archive::A2a).accessible();
    let document = Document::new()
        .title("Report")
        .language("en")
        .standards(standards.date(Moment::parse("2026-12-27T10:00").unwrap()))
        // What is on every page is not read.
        .header(Slide::new(deck.clone(), 1).height(30.0))
        .with("before")
        .with(
            Panel::new()
                .padding(4.0, 4.0)
                .with(Sheet::new(book.clone())),
        )
        .with("between")
        .with(Slide::new(deck, 1).height(100.0))
        .with(Sheet::new(book).range("A2"));
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let table = concat!(
        "Table[Data](Head(TR(THColumn(name)THColumn(count)))",
        "Rows(TR(TD1x1(one)TD1x1(1))TR(TD1x1(two)TD1x1(2))))"
    );
    let expected = format!("P(before)Section({table})P(between)Section(P(Text))Section(P(one))");
    assert_eq!(outline(&layout), expected);
    document.pdf(&FONTS, &Limits::default()).unwrap();
}
