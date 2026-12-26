//! What documents described in code look like.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed setup fails the test"
)]

use std::sync::LazyLock;

use oficrab_layout::{GlyphRun, Item};
use oficrab_pdf::document::{
    Cell, Column, Contents, Document, Element, FontLibrary, Image, Limits, List, Page, Panel, Rgb,
    Row, Span, Table, Text,
};

static FONTS: LazyLock<FontLibrary> = LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());

/// Text on a page with the place where it starts, in points.
type Word = (String, f32, f32);

fn written(run: &GlyphRun) -> String {
    let starts = run.glyphs.iter().map(|glyph| glyph.text.start);
    let ends = run.glyphs.iter().map(|glyph| glyph.text.end);
    let range = starts.min().unwrap_or(0)..ends.max().unwrap_or(0);
    run.text[range].trim().to_owned()
}

/// Pieces of text on each page, from top to bottom and from left to right.
fn pages(document: &Document) -> Vec<Vec<Word>> {
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let page = |items: &[Item]| {
        let runs = items.iter().filter_map(|item| match item {
            Item::Text(run) => Some((written(run), run.x / 20.0, run.y / 20.0)),
            _ => None,
        });
        let mut runs: Vec<_> = runs.filter(|(text, ..)| !text.is_empty()).collect();
        runs.sort_by(|a, b| (a.2, a.1).partial_cmp(&(b.2, b.1)).unwrap());
        runs
    };
    layout.pages.iter().map(|own| page(&own.items)).collect()
}

fn texts(page: &[Word]) -> Vec<&str> {
    page.iter().map(|(text, ..)| text.as_str()).collect()
}

fn place(page: &[Word], text: &str) -> [f32; 2] {
    let word = page.iter().find(|(own, ..)| own == text);
    let (_, x, y) = word.unwrap_or_else(|| panic!("`{text}` is not in {page:?}"));
    [*x, *y]
}

fn error(element: impl Into<Element>) -> String {
    let document = Document::new().with(element);
    let result = document.layout(&FONTS, &Limits::default());
    result.err().map(|error| error.to_string()).unwrap()
}

#[test]
fn the_header_of_a_table_is_on_every_page_with_the_number_of_pages() {
    let rows = (1..=130).map(|number| [format!("row{number}"), number.to_string()]);
    let table = Table::new([Column::fill(), Column::fixed(60.0).right()]);
    let count = Text::new(Span::page_number())
        .span("/")
        .span(Span::page_count());
    let document = Document::new()
        .footer(count)
        .with(table.header(["Name", "Number"]).rows(rows));
    let pages = pages(&document);
    assert!(pages.len() > 2);
    let mut found = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        assert_eq!(texts(page)[..2], ["Name", "Number"]);
        let footer: String = texts(page).concat();
        let count = format!("{}/{}", index + 1, pages.len());
        assert!(footer.ends_with(&count), "{footer} on page {index}");
        let rows = page.iter().filter(|(text, ..)| text.starts_with("row"));
        found.extend(rows.map(|(text, ..)| text.clone()));
    }
    let expected: Vec<_> = (1..=130).map(|number| format!("row{number}")).collect();
    assert_eq!(found, expected);
}

#[test]
fn tables_inside_of_other_content_repeat_their_header() {
    let page = Page::new(500.0, 400.0).margins(50.0, 50.0);
    let table = |name: &str| {
        let rows = (0..60).map(|row| [format!("{name}{row}"), "text".to_owned()]);
        Table::new([Column::fill(), Column::fill()])
            .header([Cell::new(Text::new(format!("{name}-top")).anchor(name)).columns(2)])
            .header([format!("{name}-left"), format!("{name}-right")])
            .rows(rows)
    };
    let boxed = |name| {
        Panel::new()
            .padding(9.0, 9.0)
            .with("Above")
            .with(table(name))
    };
    let outer = Table::new([Column::fill(), Column::fill()])
        .header(["o-left", "o-right"])
        .row([
            Cell::new(boxed("c")),
            Cell::new(Panel::new().with(boxed("d"))),
        ]);
    let document = Document::new()
        .page(page)
        .with(boxed("a"))
        .with(Row::new().fill("Beside").fill(boxed("b")))
        .with(outer)
        .with(List::numbers().item(boxed("e")))
        .with(Text::new(Span::new("back").link_to("a")));
    let pages = pages(&document);
    for name in ["a", "b", "c", "d", "e"] {
        let is_row = |text: &str| {
            let number = text.strip_prefix(name);
            number.is_some_and(|number| number.parse::<u32>().is_ok())
        };
        let mut found = Vec::new();
        let mut count = 0;
        for page in &pages {
            let rows: Vec<_> = page.iter().filter(|(text, ..)| is_row(text)).collect();
            let top = format!("{name}-top");
            let headers = page.iter().filter(|(text, ..)| *text == top).count();
            assert_eq!(headers, usize::from(!rows.is_empty()), "{name}: {page:?}");
            let Some((_, x, y)) = rows.first() else {
                continue;
            };
            // Directly above the first row, at the same place from the left.
            let [left, second] = place(page, &format!("{name}-left"));
            let [_, first] = place(page, &top);
            assert!((left - x).abs() < 0.1);
            assert!(
                (y - second - (second - first)).abs() < 0.2,
                "{first} {second} {y}"
            );
            assert!(page.iter().all(|(.., y)| *y < 350.0));
            found.extend(rows.into_iter().map(|(text, ..)| text.clone()));
            count += 1;
        }
        assert!(count > 2);
        let expected: Vec<_> = (0..60).map(|row| format!("{name}{row}")).collect();
        assert_eq!(found, expected);
    }
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    assert_eq!(layout.bookmarks["a"].page, 0);
}

#[test]
fn a_header_gives_way_to_a_row_that_would_not_fit_below_it() {
    // 300 points between the margins.
    let page = Page::new(400.0, 400.0).margins(50.0, 50.0);
    let tall = || Image::new(image(40, 290)).height(290.0);
    let table = Table::new([Column::fill()])
        .padding(0.0, 0.0)
        .header(["Head"])
        .row(["small"])
        .rows([[tall()], [tall()]])
        .row(["last"]);
    let document = Document::new()
        .page(page)
        .with(Panel::new().padding(1.0, 1.0).with(table));
    let areas = heights(&document);
    assert_eq!(areas.concat().len(), 2);
    assert!(
        areas
            .concat()
            .iter()
            .all(|[top, bottom]| *top > 49.0 && *bottom < 351.0)
    );
    let pages = pages(&document);
    let found: Vec<_> = pages.iter().map(|page| texts(page)).collect();
    assert_eq!(
        found,
        [vec!["Head", "small"], vec![], vec![], vec!["Head", "last"]]
    );
}

#[test]
fn contents_show_the_pages_of_headings_although_they_move_them() {
    // The table of contents alone takes more than one page.
    let mut document = Document::new().with(Contents::new().levels(2));
    for chapter in 0..70 {
        document = document
            .with(Text::new(format!("Chapter{chapter}")).heading(1))
            .with(Text::new(format!("Part{chapter}")).heading(2))
            .with(Text::new(format!("Detail{chapter}")).heading(3))
            .with(Element::Space(chapter as f32 * 3.0))
            .with("Text");
    }
    let pages = pages(&document);
    let all = |text: &str| {
        let on = |page: &&Vec<Word>| page.iter().any(|(own, ..)| own.starts_with(text));
        let at = |(index, page): (usize, &Vec<Word>)| on(&page).then_some(index);
        pages.iter().enumerate().filter_map(at).collect::<Vec<_>>()
    };
    let mut last_page_of_contents = 0;
    for chapter in 0..70 {
        for name in ["Chapter", "Part"] {
            let heading = format!("{name}{chapter}");
            let is_own = |(text, ..): &&Word| {
                let rest = text.strip_prefix(&heading);
                rest.is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
            };
            let mut found = pages.iter().enumerate().flat_map(|(index, page)| {
                page.iter().filter(is_own).map(move |word| (index, word))
            });
            let (first, entry) = found.next().unwrap();
            let (actual, _) = found.next().unwrap();
            assert!(found.next().is_none());
            let line = pages[first].iter().filter(|word| word.2 == entry.2);
            let line: String = line.map(|(text, ..)| text.as_str()).collect();
            let number = line.rsplit(|c: char| !c.is_ascii_digit()).next();
            assert_eq!(number, Some(&*(actual + 1).to_string()), "{line}");
            last_page_of_contents = first;
        }
    }
    assert!(last_page_of_contents > 0);
    // Only the heading itself, as its level is left out.
    assert_eq!(all("Detail69").len(), 1);
}

#[test]
fn parts_of_a_row_share_what_fixed_ones_and_gaps_leave() {
    // 500 points between the margins.
    let page = Page::new(600.0, 400.0).margins(50.0, 50.0);
    let inner = Row::new().gap(0.0).fill("d").fill("e");
    let row = Row::new()
        .gap(10.0)
        .fixed(80.0, "a")
        .share(3.0, "b")
        .share(1.0, Panel::new().padding(4.0, 6.0).with("c").with(inner));
    let pages = pages(&Document::new().page(page).with(row));
    // The shares are 300 and 100 of the 400 points that are left.
    let x = |text| place(&pages[0], text)[0];
    for (text, expected) in [
        ("a", 50.0),
        ("b", 140.0),
        ("c", 456.0),
        ("d", 456.0),
        ("e", 500.0),
    ] {
        assert!((x(text) - expected).abs() < 0.2, "{text}: {}", x(text));
    }
    // The padding moves the text down.
    let y = |text| place(&pages[0], text)[1];
    assert_eq!(y("a"), y("b"));
    assert!((y("c") - y("a") - 4.0).abs() < 0.2);
}

#[test]
fn cells_cover_columns_and_rows() {
    let table = Table::new([
        Column::fixed(100.0),
        Column::fixed(100.0),
        Column::fixed(100.0),
    ])
    .padding(0.0, 0.0)
    .row([Cell::new("tall").rows(2), Cell::new("wide").columns(2)])
    .row(["x", "y"])
    .row(["1", "2", "3"]);
    let page = Page::letter().margins(50.0, 50.0);
    let pages = pages(&Document::new().page(page).with(table));
    let order = ["tall", "wide", "x", "y", "1", "2", "3"];
    assert_eq!(texts(&pages[0]), order);
    let x = order.map(|text| place(&pages[0], text)[0].round());
    assert_eq!(x, [50.0, 150.0, 150.0, 250.0, 50.0, 150.0, 250.0]);
}

#[test]
fn boxes_keep_their_own_padding_side_by_side_and_on_every_page() {
    // In twentieths of a point.
    let end_of = |padding: f32| {
        let tall = Panel::new().padding(padding, 0.0).with("tall");
        let table = Table::new([Column::fill(), Column::fill()])
            .padding(0.0, 0.0)
            .row([Cell::new(tall).rows(2), "a".into()])
            .row(["b"]);
        let pages = pages(&Document::new().gap(0.0).with(table).with("end"));
        let y = |text| (place(&pages[0], text)[1] * 20.0).round();
        let y = |text| y(text) - y("a");
        [y("tall"), y("b"), y("end")]
    };
    // The small cells are as high as their text, and the padding of the high
    // one counts once.
    let [_, line, _] = end_of(0.0);
    assert_eq!(end_of(0.0), [0.0, line, 2.0 * line]);
    assert_eq!(end_of(30.0), [600.0, line, 1200.0 + line]);

    let lines = |name| (0..150).map(move |line| format!("{name}{line}"));
    let boxed = Panel::new().padding(25.0, 0.0).gap(0.0);
    let row = Row::new()
        .fill(Panel::new().gap(0.0).with_all(lines("a")))
        .fill(boxed.with_all(lines("b")));
    let pages = pages(&Document::new().with(row));
    assert!(pages.len() > 2);
    for page in &pages {
        let ends = ["a", "b"].map(|name| {
            let mut own = page.iter().filter(|(text, ..)| text.starts_with(name));
            let first = own.next().unwrap().2;
            [first, own.next_back().map_or(first, |word| word.2)]
        });
        assert_eq!((ends[1][0] - ends[0][0]).round(), 25.0);
        // Down to the margin of 54 points, without the padding.
        assert!(ends[1][1] < 792.0 - 54.0 - 25.0);
    }
    let found = pages
        .iter()
        .flatten()
        .filter(|(text, ..)| text.starts_with('b'));
    let found: Vec<_> = found.map(|(text, ..)| text.clone()).collect();
    assert_eq!(found, lines("b").collect::<Vec<_>>());
}

/// Areas of the images on each page, in points: top and bottom.
fn heights(document: &Document) -> Vec<Vec<[f32; 2]>> {
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let area = |item: &Item| match item {
        Item::Image(area, _) => Some([area.y, area.y + area.height].map(|y| y / 20.0)),
        _ => None,
    };
    let page = |items: &[Item]| items.iter().filter_map(area).collect();
    layout.pages.iter().map(|own| page(&own.items)).collect()
}

#[test]
fn a_page_does_not_end_within_an_image_beside_several_rows() {
    let picture = Image::new(image(40, 80)).height(80.0);
    let page = Page::new(300.0, 300.0).margins(50.0, 50.0);
    // At different distances from the end of the page.
    for before in 0..12 {
        let mut table = Table::new([Column::fill(), Column::fill()]);
        for row in 0..before {
            table = table.row([format!("a{row}"), String::new()]);
        }
        table = table.row([Cell::new(picture.clone()).rows(4), "b0".into()]);
        table = table.rows((1..4).map(|row| [format!("b{row}")]));
        let areas = heights(&Document::new().page(page).with(table));
        let [[top, bottom]] = areas.concat()[..] else {
            panic!("{areas:?}");
        };
        assert!(top > 49.0 && bottom < 251.0, "{before}: {top} to {bottom}");
    }
}

#[test]
fn content_higher_than_a_page_goes_on_even_if_it_should_stay_together() {
    let page = Page::new(400.0, 300.0).margins(50.0, 50.0);
    let lines = |name| (0..60).map(move |line| format!("{name}{line}."));
    let inner = Panel::new().padding(5.0, 5.0).keep_together();
    let nested = Panel::new()
        .padding(5.0, 5.0)
        .with(inner.with_all(lines("n")));
    let middle = Cell::new(Panel::new().with("middle").middle()).rows(2);
    let table = Table::new([Column::fill(), Column::fill()])
        .row([middle, Panel::new().with_all(lines("t")).into()])
        .row(["last"]);
    let document = Document::new().page(page).with(nested).with(table);
    let (_, diagnostics) = document.layout(&FONTS, &Limits::default()).unwrap();
    assert!(diagnostics.iter().all(|d| d.code != "document.overflow"));
    let pages = pages(&document);
    let found = pages.iter().flatten();
    let found: Vec<_> = found
        .inspect(|(text, _, y)| assert!(*y < 250.0, "{text} at {y}"))
        .filter(|(text, ..)| text.ends_with('.'))
        .map(|(text, ..)| text.clone())
        .collect();
    assert_eq!(found, lines("n").chain(lines("t")).collect::<Vec<_>>());
    assert!(pages.iter().flatten().any(|(text, ..)| text == "middle"));
    // A single line cannot be divided.
    let huge = Document::new().page(page).with(Text::new("A").size(900.0));
    let (_, diagnostics) = huge.layout(&FONTS, &Limits::default()).unwrap();
    assert!(diagnostics.iter().any(|d| d.code == "document.overflow"));
}

#[test]
fn space_between_elements_disappears_where_a_page_ends() {
    let page = Page::new(300.0, 300.0).margins(50.0, 50.0);
    let card = |name: String| Panel::new().padding(20.0, 0.0).keep_together().with(name);
    let cards = (0..9).map(|number| card(format!("card{number}")));
    let pages = pages(&Document::new().page(page).gap(15.0).with_all(cards));
    assert!(pages.len() > 2);
    let first = pages[0][0].2;
    assert!(pages.iter().all(|page| page[0].2 == first));
    assert!(pages[0][1].2 - first > 55.0);
}

#[test]
fn space_at_the_top_stays_if_it_was_asked_for() {
    let table = || {
        Table::new([Column::fill()])
            .padding(0.0, 0.0)
            .row(["table"])
    };
    let document = Document::new()
        .with("first")
        .with(Element::PageBreak)
        .with(Element::Space(40.0))
        .with("second")
        .with(Element::Space(500.0))
        .with(Element::PageBreak)
        .with(table())
        .with(Element::PageBreak)
        .with(Element::Space(40.0))
        .with(table());
    let pages = pages(&document);
    let y: Vec<_> = pages.iter().map(|page| page[0].2.round()).collect();
    assert_eq!(y, [y[0], y[0] + 40.0, y[0], y[0] + 40.0]);
    let start = Document::new().with(Element::Space(40.0)).with("first");
    assert_eq!(self::pages(&start)[0][0].2.round(), y[0] + 40.0);
}

#[test]
fn lists_count_on_their_own() {
    let inner = List::numbers_from(7).items(["g", "h"]);
    let list = List::numbers()
        .item("a")
        .item(Panel::new().with("b").with(inner))
        .item(Table::new([Column::fill()]).row(["c"]))
        .item(List::bullets().item("d"));
    let pages = pages(&Document::new().with(list).with(List::numbers().item("z")));
    let expected = [
        "1.", "a", "2.", "b", "7.", "g", "8.", "h", "3.", "c", "4.", "•", "d", "1.", "z",
    ];
    assert_eq!(texts(&pages[0]), expected);
    let x = |text| place(&pages[0], text)[0];
    assert!(x("a") < x("g") && x("7.") >= x("a") && x("z") == x("a"));
}

/// A grey PNG file.
fn image(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    let mut writer = encoder.write_header().unwrap();
    let pixels = vec![90; (width * height) as usize];
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    data
}

/// Width and height of the images on the first page, in points.
fn images(document: &Document) -> Vec<[f32; 2]> {
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let items = layout.pages[0].items.iter();
    let sizes = items.filter_map(|item| match item {
        Item::Image(area, _) => Some([area.width / 20.0, area.height / 20.0].map(f32::round)),
        _ => None,
    });
    sizes.collect()
}

#[test]
fn images_keep_their_proportions_and_stay_in_their_place() {
    let image = Image::new(image(80, 40));
    let document = Document::new()
        .with(image.clone())
        .with(image.clone().height(50.0))
        .with(image.clone().width(30.0).height(50.0))
        .with(Row::new().fixed(24.0, image.clone().width(400.0)));
    let expected = [[60.0, 30.0], [100.0, 50.0], [30.0, 15.0], [24.0, 12.0]];
    assert_eq!(images(&document), expected);
    // Limited by the height of the page.
    let page = Page::new(900.0, 200.0).margins(50.0, 50.0);
    let document = Document::new().page(page).with(image.width(700.0));
    assert_eq!(images(&document), [[200.0, 100.0]]);
    assert!(error(Image::new(*b"no image")).contains("not a PNG"));
}

#[test]
fn links_go_to_anchors() {
    let document = Document::new()
        .with(Text::new(Span::new("there").link_to("end")))
        .with(Element::PageBreak)
        .with(Text::new("End").anchor("end"));
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    assert_eq!(layout.bookmarks["end"].page, 1);
    let is_link = |item: &Item| matches!(item, Item::Link(..));
    assert!(layout.pages[0].items.iter().any(is_link));
}

#[test]
fn what_cannot_be_laid_out_is_an_error() {
    let two = || Table::new([Column::fill(), Column::fill()]);
    assert!(error(two().row(["a"])).contains("cells for 1 of its 2 columns"));
    assert!(error(two().row(["a", "b", "c"])).contains("more cells than its 2"));
    let wide = Cell::new("a").columns(3);
    assert!(error(two().row([wide])).contains("more columns than are free"));
    let tall = Cell::new("a").rows(2);
    assert!(error(two().row([tall, "b".into()])).contains("more rows than the table has"));
    let row = Row::new().fixed(400.0, "a").fixed(300.0, "b");
    assert!(error(row).contains("need 712 points, but there are 504"));
    let narrow = Row::new().fixed(504.0, "a").gap(0.0).fill("b");
    assert!(error(narrow).contains("no room"));
    let link = Text::new(Span::new("a").link_to("nowhere"));
    assert!(error(link).contains("`nowhere`"));
    let twice = [Text::new("a").anchor("x"), Text::new("b").anchor("x")];
    assert!(error(Panel::new().with_all(twice)).contains("two texts"));
    let boxed = Panel::new().padding(1.0, 1.0).with(Element::PageBreak);
    assert!(error(boxed).contains("page break"));
    let nested = (0..60).fold(Panel::new().with("a"), |inner, _| Panel::new().with(inner));
    assert!(error(nested).contains("nested"));
}

#[test]
fn strange_numbers_are_harmless() {
    let numbers = [f32::NAN, f32::INFINITY, -5.0, 0.0, 1e30];
    for number in numbers {
        let table = Table::new([Column::share(number), Column::fill()]);
        let document = Document::new()
            .gap(number)
            .with(Text::new("a").size(number).line_height(number))
            .with(Element::Space(number))
            .with(
                Panel::new()
                    .padding(number, 1.0)
                    .border(number, Rgb(0, 0, 0))
                    .with("b"),
            )
            .with(List::bullets().gap(number).item("c"))
            .with(table.row(["d", "e"]));
        let limits = Limits {
            max_pages: 50,
            ..Limits::default()
        };
        // An error is fine too, such as for a column without a width.
        let _ = document.pdf(&FONTS, &limits);
    }
}

#[test]
fn an_empty_document_has_one_page_and_the_bytes_stay_the_same() {
    let empty = Document::new();
    assert_eq!(pages(&empty).len(), 1);
    let document = empty.title("Title").with("Text").with(Table::new([]));
    let write = || document.pdf(&FONTS, &Limits::default()).unwrap().0;
    let pdf = write();
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(pdf, write());
}
