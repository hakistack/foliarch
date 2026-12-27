//! What documents described in code look like.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed setup fails the test"
)]

use std::sync::LazyLock;

use foliarch_core::drawing::PathCommand;
use foliarch_core::word::Metadata;
use foliarch_layout::{GlyphRun, Item};
use foliarch_pdf::document::{
    Cell, Chart, Code, Column, Contents, Correction, Document, Element, Figure, FontLibrary, Image,
    Layer, Limits, List, Page, Panel, Part, Rgb, Row, Shadow, Span, Table, Text, Wrap,
};
use foliarch_pdf::{Standards, export_pdf};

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
    // More rows than are laid out together.
    let rows = (1..=430).map(|number| [format!("row{number}"), number.to_string()]);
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
    let expected: Vec<_> = (1..=430).map(|number| format!("row{number}")).collect();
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
fn rows_leave_room_for_the_footer_of_their_table_beside_what_no_page_holds() {
    let page = Page::new(400.0, 300.0).margins(50.0, 50.0);
    let lines = (0..40).map(|line| format!("n{line}."));
    let long = Panel::new().keep_together().with_all(lines);
    // Images with lines below them, which another page can have.
    let below = (60..160).step_by(2).map(|height| (height, 4));
    for (height, more) in (140..190).step_by(2).map(|height| (height, 0)).chain(below) {
        let picture = Panel::new()
            .with(Image::new(image(4, 80)).height(height as f32))
            .with_all((0..more).map(|line| format!("m{line}")));
        let table = Table::new([Column::fill(), Column::fill()])
            .row([Cell::new(picture).rows(2), "b0".into()])
            .row(["b1"])
            .rows([["c0", "c1"], ["d0", "d1"]])
            .footer(["foot", ""])
            .grid(3.0, Rgb(0, 0, 0));
        let row = Row::new().fill(Row::new().fill(long.clone())).fill(table);
        let document = Document::new().page(page).with(row);
        let pages = pages(&document);
        for (page, areas) in pages.iter().zip(heights(&document)) {
            for (text, _, y) in page {
                assert!(*y < 250.0, "{height}: {text} at {y}");
            }
            let feet = page.iter().filter(|(text, ..)| text == "foot");
            let foot = feet.map(|foot| foot.2).next().unwrap_or(260.0);
            for [top, bottom] in areas {
                assert!(
                    top > 49.0 && bottom < foot - 9.0,
                    "{height}: {top} to {bottom}"
                );
            }
        }
        // It gives way to an image that needs its place: of 200 points, it takes 11.5 for
        // the text, 6 inside and 6 for lines, and the image 6 and 3 besides its height.
        let feet = pages.iter().flatten().filter(|(text, ..)| text == "foot");
        assert_eq!(feet.count() == 1, height > 167, "{height}");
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
    // It starts only where the page has ended.
    let middle = Panel::new().height(90.0).middle().with("middle");
    let table = Table::new([Column::fill(), Column::fill(), Column::fill()])
        .row([
            Cell::new(middle).rows(2),
            Panel::new().with_all(lines("t")).into(),
            Panel::new().bottom().with("low").into(),
        ])
        .row(["last", ""]);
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
fn a_box_beside_several_rows_goes_on_after_the_end_of_the_page() {
    let page = Page::new(400.0, 300.0).margins(50.0, 50.0);
    let lines = || (0..50).map(|line| format!("n{line}."));
    let boxed = Panel::new().padding(5.0, 5.0).round(8.0).with_all(lines());
    // One that no page has room for does not take what follows it along.
    let huge = Panel::new().with(Text::new("A").size(400.0)).with("after.");
    for (content, expected) in [
        (boxed, lines().collect()),
        (huge.round(8.0), vec!["after.".to_owned()]),
    ] {
        let mut table = Table::new([Column::fill(), Column::fill()]);
        table = table.row([Cell::new(content).rows(3), "b0".into()]);
        table = table.rows([["b1"], ["b2"]]).row(["c0", "c1"]);
        let pages = pages(&Document::new().page(page).with(table));
        let words = pages.iter().flatten().filter(|(text, ..)| text != "A");
        let words = words.inspect(|(text, _, y)| assert!(*y < 250.0, "{text} at {y}"));
        let words: Vec<_> = words.map(|(text, ..)| text.clone()).collect();
        let (boxed, beside): (Vec<_>, Vec<_>) = words.into_iter().partition(|w| w.ends_with('.'));
        assert_eq!(boxed, expected);
        assert_eq!(beside, ["b0", "b1", "b2", "c0", "c1"]);
    }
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

/// Items with those inside of groups, in drawing order.
fn all(items: &[Item]) -> Vec<&Item> {
    let inner = items.iter().flat_map(|item| match item {
        Item::Group(group) => all(&group.items),
        item => vec![item],
    });
    inner.collect()
}

/// Places of all points of a page, also of those in groups: corners of filled areas, and
/// text with the length of a letter of size 1 there.
fn placed(items: &[Item], outer: [f32; 6], out: &mut Vec<Word>) {
    for item in items {
        match item {
            Item::Text(run) => {
                let [a, b, c, d, e, f] = outer;
                let x = a * run.x + c * run.y + e;
                let y = b * run.x + d * run.y + f;
                out.push((written(run), x / 20.0, y / 20.0));
            }
            Item::Group(group) => {
                let ([a, b, c, d, e, f], [g, h, i, j, k, l]) = (outer, group.transform);
                let inner = [
                    a * g + c * h,
                    b * g + d * h,
                    a * i + c * j,
                    b * i + d * j,
                    a * k + c * l + e,
                    b * k + d * l + f,
                ];
                placed(&group.items, inner, out);
            }
            _ => {}
        }
    }
}

/// Text on each page with its place on the page, also inside of figures.
fn everywhere(document: &Document) -> Vec<Vec<Word>> {
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let page = |items: &[Item]| {
        let mut out = Vec::new();
        placed(items, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &mut out);
        out.retain(|(text, ..)| !text.is_empty());
        out
    };
    layout.pages.iter().map(|own| page(&own.items)).collect()
}

/// What each page says, in drawing order.
fn drawn(document: &Document) -> Vec<Vec<String>> {
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let page = |items: &[Item]| {
        let texts = all(items).into_iter().filter_map(|item| match item {
            Item::Text(run) => Some(written(run)),
            _ => None,
        });
        texts.filter(|text| !text.is_empty()).collect()
    };
    layout.pages.iter().map(|own| page(&own.items)).collect()
}

/// Which squares are dark in a code that is `count` squares wide, in a line
/// `part` of the way down.
fn squares(code: Code, count: usize, part: f32) -> String {
    let document = Document::new().with(code.width(count as f32 * 2.0));
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let outline = all(&layout.pages[0].items).into_iter().find_map(|item| {
        let Item::Path(_, outline) = item else {
            return None;
        };
        Some(outline.path.clone())
    });
    let outline = outline.unwrap();
    // Four corners and the end.
    let bars = outline.chunks(5).map(|bar| match bar {
        [PathCommand::Move(from), _, PathCommand::Line(to), ..] => (*from, *to),
        _ => panic!("{bar:?} is no rectangle"),
    });
    let bars: Vec<_> = bars.collect();
    let bottom = bars.iter().map(|(_, to)| to[1]).fold(0.0, f32::max);
    let y = bottom * part;
    let is_dark = |i: usize| {
        let x = i as f32 * 2.0 + 1.0;
        let has = |(from, to): &([f32; 2], [f32; 2])| {
            (from[0]..to[0]).contains(&x) && (from[1]..to[1]).contains(&y)
        };
        bars.iter().any(has)
    };
    (0..count)
        .map(|i| if is_dark(i) { '1' } else { '0' })
        .collect()
}

#[test]
fn barcodes_have_the_bars_of_another_encoder() {
    // The bars are those that zxing-cpp 3 writes.
    let cases = [
        (
            Code::ean_13("401234512345"),
            [11, 7],
            "10100011010110011001001101111010011101011100101010110011011011001000010101110010011101\
             010000101",
        ),
        (
            Code::upc_a("036000291452"),
            [9, 9],
            "10100011010111101010111100011010001101000110101010110110011101001100110101110010011101\
             101100101",
        ),
        (
            Code::ean_8("9638507"),
            [7, 7],
            "1010001011010111101111010110111010101001110111001010001001011100101",
        ),
        (
            Code::code_128("1234abcd567890"),
            [10, 10],
            "11010011100101100111001000101100010111101110100101100001001000011010000101100100\
             0010011010111011110111000101101100001010011011110110110000100101100011101011",
        ),
    ];
    for (code, [before, after], bars) in cases {
        let expected = format!("{}{bars}{}", "0".repeat(before), "0".repeat(after));
        assert_eq!(squares(code, expected.len(), 0.5), expected);
    }
}

#[test]
fn a_qr_code_has_its_marks_in_three_corners_and_an_empty_edge() {
    // 21 squares and four on each side.
    let row = |y: usize| {
        let part = (y as f32 + 0.5) / 25.0;
        squares(Code::qr("HELLO").correction(Correction::Low), 29, part)
    };
    let mark = ["1111111", "1000001", "1011101", "1011101", "1011101"];
    for (y, expected) in mark.into_iter().enumerate() {
        let row = row(y + 4);
        assert_eq!(&row[..12], format!("0000{expected}0"));
        assert_eq!(&row[17..], format!("0{expected}0000"));
    }
    let lowest = row(24);
    assert_eq!(&lowest[..12], "000011111110");
    assert_eq!(row(3), "0".repeat(29));
}

#[test]
fn codes_that_nobody_can_read_are_errors() {
    assert!(error(Code::ean_13("4012345123457")).contains("has to be 6"));
    assert!(error(Code::ean_13("12345")).contains("12 digits, or 13"));
    assert!(error(Code::upc_a("03600029145x")).contains("11 digits"));
    assert!(error(Code::code_128("piña")).contains("without accents"));
    assert!(error(Code::code_128("")).contains("Code 128"));
    assert!(error(Code::code_128("A".repeat(200))).contains("width of"));
    assert!(error(Code::qr("a").width(8.0)).contains("width of 12 points"));
    assert!(error(Code::qr("a".repeat(5000))).contains("too much text"));
    assert!(error(Code::ean_8("9638507").height(6.0)).contains("too low"));
}

#[test]
fn charts_show_names_and_numbers() {
    let chart = Chart::columns(["North", "South"])
        .title("Orders")
        .series("2025", [1200.0, 900.0])
        .series("2026", [Some(1500.0), None])
        .labels();
    let text = drawn(&Document::new().with(chart.clone())).concat();
    for expected in [
        "Orders", "North", "South", "2025", "2026", "1,200", "900", "1,500",
    ] {
        assert!(
            text.iter().any(|own| own == expected),
            "{expected}: {text:?}"
        );
    }
    let text = drawn(&Document::new().with(chart.without_legend().format("$0.0"))).concat();
    assert!(!text.iter().any(|own| own == "2026"));
    assert!(text.iter().any(|own| own == "$1500.0"), "{text:?}");
    for (code, expected) in [
        ("$0.0 M", "$2.5 M"),
        ("0.0 \"MW\" d", "2.5 MW d"),
        ("[Red]0.00E+00", "2.50E+00"),
        ("General km/h", "2.5 km/h"),
    ] {
        let chart = Chart::columns(["a"]).series("s", [2.5]).labels();
        let text = drawn(&Document::new().with(chart.format(code))).concat();
        assert!(text.iter().any(|own| own == expected), "{code}: {text:?}");
    }
    let pie = Chart::pie(["a", "b"]).series("", [1.0, 3.0]).labels();
    let text = drawn(&Document::new().with(pie.clone())).concat();
    assert!(text.iter().any(|own| own == "75%"), "{text:?}");

    assert!(error(pie.series("", [1.0, 2.0])).contains("one series"));
    let short = Chart::lines(["a", "b"]).series("s", [1.0]);
    assert!(error(short).contains("1 values for 2 categories"));
    assert!(error(Chart::bars(["a"]).height(5.0)).contains("no room"));
}

#[test]
fn layers_are_behind_and_in_front_of_every_page() {
    let document = Document::new()
        .behind(Layer::new(Text::new("below")).turn(-45.0))
        .in_front("above")
        .header("header")
        .first_header("first")
        .footer("footer")
        .with("one")
        .with(Element::PageBreak)
        .with("two");
    let expected = [
        ["below", "first", "footer", "one", "above"],
        ["below", "header", "footer", "two", "above"],
    ];
    assert_eq!(drawn(&document), expected);
    let without = document.first_header(Panel::new());
    assert_eq!(drawn(&without)[0], ["below", "footer", "one", "above"]);
}

#[test]
fn boxes_are_as_high_as_asked() {
    let boxed = |panel: Panel| panel.border(2.0, Rgb(0, 0, 0)).padding(10.0, 10.0);
    let panels = [
        boxed(Panel::new().height(100.0)).with("a"),
        boxed(Panel::new().height(100.0).round(5.0)).with("a"),
        // It has no room for less.
        boxed(Panel::new().height(1.0)).padding(47.0, 0.0),
    ];
    for panel in panels {
        let document = Document::new().gap(0.0).with(panel.clone()).with("below");
        let single = Document::new().with("below");
        let moved = place(&pages(&document)[0], "below")[1] - place(&pages(&single)[0], "below")[1];
        assert!((moved - 100.0).abs() < 13.0, "{moved} for {panel:?}");
    }
    let table = Table::new([Column::fill(), Column::fill()])
        .row([Cell::new(Panel::new().height(60.0)), "a".into()])
        .row(["b", "c"]);
    let page = pages(&Document::new().with(table)).remove(0);
    assert!((place(&page, "b")[1] - place(&page, "a")[1] - 60.0).abs() < 0.5);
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
            .with(table.row(["d", "e"]))
            .with(Panel::new().round(number).height(number).with("f"))
            .with(Chart::lines(["a"]).series("b", [f64::from(number)]))
            .in_front(Layer::new("g").turn(number));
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
    let write = || document.pdf(&FONTS, &Limits::default()).unwrap().bytes;
    let pdf = write();
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(pdf, write());
}

#[test]
fn pages_written_one_by_one_are_the_same_as_all_at_once() {
    let mut damaged = image(20, 20);
    let data = damaged.windows(4).position(|own| own == b"IDAT").unwrap();
    damaged[data + 8] ^= 0x55;
    let rows = (0..430).map(|row| [format!("row{row}"), "text".to_owned()]);
    let table = Table::new([Column::fill(), Column::fill()]).header(["Name", "Text"]);
    let count = Text::new(Span::page_number()).span(Span::page_count());
    let plain = Document::new()
        .title("Title")
        .footer(count)
        .with(Text::new("First").heading(1).anchor("first"))
        .with(table.rows(rows));
    let site = Span::new("site").link("https://example.com");
    let back = Span::new("back").link_to("first");
    let documents = [
        plain.clone(),
        plain.clone().with(Text::new(site)),
        // These two are only complete once all pages are known.
        plain.clone().with(Text::new(back)),
        plain.with(Image::new(damaged)),
    ];
    let limits = Limits::default();
    for (index, document) in documents.iter().enumerate() {
        let (layout, mut diagnostics) = document.layout(&FONTS, &limits).unwrap();
        let metadata = Metadata {
            title: Some("Title".into()),
            ..Metadata::default()
        };
        let expected = export_pdf(
            &layout,
            &metadata,
            Standards::new(),
            &limits,
            &mut diagnostics,
        )
        .unwrap();
        let pdf = document.pdf(&FONTS, &limits).unwrap();
        assert!(pdf.bytes == expected, "document {index}");
        assert_eq!(pdf.pages, layout.pages.len());
        assert!(pdf.diagnostics.iter().eq(&diagnostics), "document {index}");
    }
}

/// Pages of 500 by 300 points, with 400 by 200 between the margins.
fn small() -> Document {
    Document::new()
        .page(Page::new(500.0, 300.0).margins(50.0, 50.0))
        .gap(0.0)
}

fn near(own: [f32; 2], expected: [f32; 2]) {
    let far = (own[0] - expected[0])
        .abs()
        .max((own[1] - expected[1]).abs());
    assert!(far < 0.3, "{own:?} instead of {expected:?}");
}

#[test]
fn parts_have_pages_of_their_own_and_the_rest_from_the_document() {
    let number = || Text::new(Span::page_number());
    let document = Document::new()
        .page(Page::a4())
        .header("usual")
        .first_header("start")
        .footer(number())
        .with(Contents::new())
        .with(Text::new("One").heading(1))
        .with(Element::PageBreak)
        .with(Text::new("Two").heading(1))
        .part(
            Part::new()
                .page(Page::a4().landscape())
                .header("own")
                .in_front("stamp")
                .number_from(20)
                .with(Text::new("Three").heading(1))
                .with(Element::PageBreak)
                .with(Text::new("Four").heading(1)),
        )
        .part(Part::new().first_footer(Panel::new()).with("last"));
    let found = drawn(&document);
    let contents = ["One", "1", "Two", "2", "Three", "20", "Four", "21"];
    let first: Vec<_> = found[0].iter().map(|text| text.trim_matches('.')).collect();
    let first: Vec<_> = first.into_iter().filter(|text| !text.is_empty()).collect();
    assert_eq!(first, [&["start", "1"], &contents[..], &["One"]].concat());
    assert_eq!(
        found[1..],
        [
            vec!["usual", "2", "Two"],
            vec!["own", "20", "Three", "stamp"],
            vec!["own", "21", "Four", "stamp"],
            vec!["usual", "last"],
        ]
    );
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let is_wide = layout.pages.iter().map(|page| page.width > page.height);
    let is_wide: Vec<_> = is_wide.collect();
    assert_eq!(is_wide, [false, false, true, true, false]);
}

#[test]
fn a_continuous_page_ends_below_its_content() {
    let receipt = |lines: usize| {
        Document::new()
            .page(Page::continuous(200.0).margins(20.0, 10.0))
            .footer("thanks")
            .with(Contents::new())
            .with(Text::new("top").heading(1))
            .with_all((0..lines).map(|line| format!("line{line}")))
    };
    let mut heights = Vec::new();
    for lines in [1, 2, 200] {
        let document = receipt(lines);
        let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
        let [page] = &layout.pages[..] else {
            panic!("{} pages", layout.pages.len());
        };
        heights.push(page.height.0 as f32 / 20.0);
        let words = pages(&document).remove(0);
        let order = texts(&words);
        assert_eq!(
            order[order.len() - 2..],
            [&*format!("line{}", lines - 1), "thanks"]
        );
        // The footer ends in the middle of the margin.
        let end = heights[heights.len() - 1] - place(&words, "thanks")[1];
        assert!((10.0..13.0).contains(&end), "{end}");
    }
    let line = heights[1] - heights[0];
    assert!(
        (heights[2] - heights[0] - 199.0 * line).abs() < 2.0,
        "{heights:?}"
    );
    // More than PDF viewers show.
    let (layout, _) = receipt(900).layout(&FONTS, &Limits::default()).unwrap();
    assert_eq!(layout.pages.len(), 2);
}

#[test]
fn the_footer_of_a_table_ends_it_on_every_page() {
    let table = |name: &str, rows: usize| {
        Table::new([Column::fill(), Column::fill()])
            .header([Cell::new(format!("{name}-head")).columns(2)])
            .rows((0..rows).map(|row| [format!("{name}{row}"), "x".into()]))
            .footer([format!("{name}-foot"), "y".into()])
            .grid(1.0, Rgb(0, 0, 0))
    };
    let document = small()
        .with(table("a", 40))
        .with(
            Panel::new()
                .padding(7.0, 7.0)
                .with("above")
                .with(table("b", 41)),
        )
        .with(table("c", 0))
        .with("end");
    let pages = pages(&document);
    for (name, count) in [("a", 40), ("b", 41)] {
        let mut found = Vec::new();
        for page in &pages {
            let own = page.iter().filter(|(text, ..)| {
                let row = text.strip_prefix(name);
                row.is_some_and(|row| row.parse::<u32>().is_ok())
            });
            let own: Vec<_> = own.collect();
            let feet = page
                .iter()
                .filter(|(text, ..)| *text == format!("{name}-foot"));
            let feet: Vec<_> = feet.collect();
            assert_eq!(feet.len(), usize::from(!own.is_empty()), "{name}: {page:?}");
            let (Some(last), Some(foot)) = (own.last(), feet.first()) else {
                continue;
            };
            // Directly below the last row, and above the margin.
            let row = 11.5 + 6.0 + 1.0;
            assert!(
                (foot.2 - last.2 - row).abs() < 0.4,
                "{} to {}",
                last.2,
                foot.2
            );
            assert!(foot.2 < 250.0, "{}", foot.2);
            found.extend(own.into_iter().map(|(text, ..)| text.clone()));
        }
        let expected: Vec<_> = (0..count).map(|row| format!("{name}{row}")).collect();
        assert_eq!(found, expected);
    }
    let last = pages.last().unwrap();
    let last: Vec<_> = texts(last).into_iter().rev().take(4).collect();
    assert_eq!(last, ["end", "y", "c-foot", "c-head"]);

    // One that would take too much of every page is only at the end.
    let high = Cell::new(Panel::new().height(80.0).with("foot"));
    let table = Table::new([Column::fill()]).rows((0..30).map(|row| [row.to_string()]));
    let found = drawn(&small().with(table.footer([high]))).concat();
    assert_eq!(found.iter().filter(|text| *text == "foot").count(), 1);
    assert_eq!(found.last().unwrap(), "foot");
}

#[test]
fn figures_are_turned_and_scaled_and_make_room() {
    let bare = |text: &str| place(&pages(&small().with(text))[0], text);
    let [left, base] = bare("Word");
    let below = |figure: Figure| {
        let words = everywhere(&small().with(figure).with("below")).remove(0);
        (place(&words, "Word"), place(&words, "below")[1] - base)
    };
    // 60 points high boxes, whose text starts 10 points below the top.
    let boxed = || Panel::new().padding(10.0, 20.0).height(60.0).with("Word");
    let ascent = base - 50.0;
    let (at, moved) = below(Figure::new(boxed()));
    near(at, [left + 20.0, base + 10.0]);
    assert!((moved - 60.0).abs() < 0.3, "{moved}");
    let (at, moved) = below(Figure::new(boxed()).scale(0.5));
    near(at, [left + 10.0, 50.0 + (10.0 + ascent) / 2.0]);
    assert!((moved - 30.0).abs() < 0.3, "{moved}");

    // Clockwise: the top is at the right, and the text goes down.
    let (at, moved) = below(Figure::new(boxed()).width(100.0).turn(90.0));
    near(at, [left + 60.0 - 10.0 - ascent, 50.0 + 20.0]);
    assert!((moved - 100.0).abs() < 0.3, "{moved}");
    let (at, _) = below(Figure::new(boxed()).width(100.0).turn(-90.0).right());
    near(at, [450.0 - 60.0 + 10.0 + ascent, 50.0 + 80.0]);
    let (at, moved) = below(Figure::new(boxed()).width(100.0).turn(180.0));
    near(at, [left + 80.0, 50.0 + 60.0 - 10.0 - ascent]);
    assert!((moved - 60.0).abs() < 0.3, "{moved}");
    let (at, _) = below(Figure::new(boxed()).width(100.0).mirror().shift(5.0, -7.0));
    near(at, [left + 85.0, base + 10.0 - 7.0]);

    // Without a width it is as wide as its text.
    let (_, short) = below(Figure::new("Word").turn(90.0));
    let (_, long) = below(Figure::new(Panel::new().padding(0.0, 30.0).with("Word")).turn(90.0));
    assert!((long - short - 60.0).abs() < 0.3, "{short} {long}");
}

#[test]
fn figures_get_smaller_until_they_fit() {
    let words: Vec<_> = (0..120).map(|word| format!("w{word}")).collect();
    let long = Figure::new(words.join(" ")).height(30.0);
    let found = |figure: Figure| {
        let page = everywhere(&small().with(figure).with("below")).remove(0);
        let [_, below] = place(&page, "below");
        let text: Vec<_> = page.iter().filter(|(text, ..)| text != "below").collect();
        let right = text.iter().map(|word| word.1).fold(0.0, f32::max);
        let count = text.iter().map(|(text, ..)| text.split(' ').count());
        (count.sum::<usize>(), below, right)
    };
    let (_, end, _) = found(long.clone());
    let (count, below, right) = found(long.clone().fit());
    assert_eq!(count, 120);
    assert!(below <= end + 0.1 && below > end - 12.0, "{below} {end}");
    // The lines are as long as the place, although the letters are smaller, and so is a box.
    assert!(right <= 450.0);
    let boxed = Panel::new().padding(4.0, 4.0).border(1.0, Rgb(0, 0, 0));
    let boxed = Figure::new(boxed.with(words.join(" "))).height(30.0).fit();
    // It ends where the figure does.
    let mark = Layer::new(Text::new("I").right());
    let page = everywhere(&small().with(boxed.in_front(mark))).remove(0);
    assert!((440.0..450.0).contains(&place(&page, "I")[0]), "{page:?}");
    let (_, below, _) = found(Figure::new("short").fit());
    let (_, usual, _) = found(Figure::new("short"));
    assert_eq!(below, usual);

    // A table that is wider than the page.
    let wide = Table::new((0..10).map(|_| Column::fixed(80.0)));
    let wide = wide.row((0..10).map(|cell| format!("c{cell}")));
    let page = everywhere(&small().with(Figure::new(wide).width(800.0).fit())).remove(0);
    near(
        place(&page, "c9"),
        [50.0 + (720.0 + 5.0) / 2.0, place(&page, "c0")[1]],
    );
}

#[test]
fn links_and_headings_inside_of_figures_are_found() {
    let inner = Panel::new()
        .with(Text::new("Inner").heading(1).anchor("there"))
        .with(Table::new([Column::fill()]).row([Text::new("cell").anchor("cell")]));
    let document = small()
        .with(Contents::new())
        .with(Text::new(Span::new("go").link_to("cell")))
        .with(Element::PageBreak)
        .with(
            Figure::new(inner)
                .turn(90.0)
                .in_front("top")
                .behind("bottom"),
        );
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    assert_eq!(layout.bookmarks["there"].page, 1);
    assert_eq!(layout.bookmarks["cell"].page, 1);
    assert_eq!(layout.headings.len(), 1);
    let found = drawn(&document);
    assert!(found[0].iter().any(|text| text == "2"));
    assert_eq!(found[1], ["bottom", "Inner", "cell", "top"]);
}

#[test]
fn boxes_go_on_in_another_line_where_one_is_full() {
    let item = |name: &str| Panel::new().width(100.0).height(20.0).with(name);
    // Three with their gaps are exactly as wide as the place.
    let wrap = |gap: f32| {
        let names = ["a", "b", "c", "d"];
        Wrap::new().gap(gap, 15.0).items(names.map(item))
    };
    let page = pages(&small().with(wrap(50.0)).with("below")).remove(0);
    let [x, y] = place(&page, "a");
    near(place(&page, "b"), [x + 150.0, y]);
    near(place(&page, "c"), [x + 300.0, y]);
    near(place(&page, "d"), [x, y + 35.0]);
    assert!(
        (place(&page, "below")[1] - y - 55.0).abs() < 1.5,
        "{page:?}"
    );
    let page = pages(&small().with(wrap(51.0).center())).remove(0);
    near(place(&page, "a"), [x + 74.5, y]);
    near(place(&page, "c"), [x + 74.5, y + 35.0]);

    // As wide as the text and the space beside it.
    let tag = |text: &str| Panel::new().padding(0.0, 7.0).with(text);
    let tags = |first: &str| Wrap::new().gap(10.0, 0.0).item(tag(first)).item(tag("b"));
    let places = ["i", "iiii"].map(|first| {
        let page = pages(&small().with(tags(first))).remove(0);
        place(&page, "b")[0]
    });
    // An `i` in this font is 0.222 as wide as its size of 10.
    near(
        [places[0], 0.0],
        [50.0 + 7.0 + 2.22 + 7.0 + 10.0 + 7.0, 0.0],
    );
    near([places[1] - places[0], 0.0], [3.0 * 2.22, 0.0]);
}

#[test]
fn a_page_ends_only_if_less_than_the_asked_height_is_left() {
    let after = |used: f32, element: Element| {
        let document = small()
            .with(Panel::new().height(used).with("above"))
            .with(Element::PageBreakUnless(80.0))
            .with(element);
        pages(&document).len()
    };
    // 200 points are between the margins.
    let table = || Element::from(Table::new([Column::fill()]).row(["b"]));
    for (used, expected) in [(119.0, 1), (121.0, 2)] {
        assert_eq!(after(used, "b".into()), expected, "{used}");
        assert_eq!(after(used, table()), expected, "{used}");
    }
    // Nothing is gained on an empty page.
    let start = small().with(Element::PageBreakUnless(900.0)).with("a");
    assert_eq!(pages(&start).len(), 1);
    let inside = Panel::new()
        .padding(1.0, 1.0)
        .with(Element::PageBreakUnless(9.0));
    assert!(error(inside).contains("page break"));
}

#[test]
fn boxes_have_the_asked_width_and_ratio() {
    let boxed = || Panel::new().width(100.0).ratio(2.0).with("box");
    for (panel, left) in [
        (boxed(), 50.0),
        (boxed().center(), 200.0),
        (boxed().right(), 350.0),
        (boxed().right().shadow(Shadow::new()), 350.0),
    ] {
        let page = pages(&small().with(panel.clone()).with("below")).remove(0);
        let [x, y] = place(&page, "box");
        assert!((x - left).abs() < 0.2, "{x}");
        assert!((place(&page, "below")[1] - y - 50.0).abs() < 0.2);
        // In a cell and in a part of a row it stays as wide.
        let table = Table::new([Column::fill()])
            .padding(0.0, 0.0)
            .row([panel.clone()]);
        for own in [small().with(table), small().with(Row::new().fill(panel))] {
            near(place(&pages(&own)[0], "box"), [x, y]);
        }
    }
    let cut = Panel::new().width(9000.0).right().with("a");
    near(
        place(&pages(&small().with(cut))[0], "a"),
        place(&pages(&small().with("a"))[0], "a"),
    );
}

#[test]
fn content_from_right_to_left_starts_at_the_right() {
    let table = || {
        Table::new([
            Column::fixed(100.0),
            Column::fixed(60.0).right(),
            Column::fill(),
        ])
        .padding(0.0, 5.0)
        .row(["a", "b", "c"])
    };
    let end = |page: &[Word], text: &str| place(page, text)[0];
    let document = small()
        .right_to_left()
        .with(table())
        .with(Text::new("left").left())
        .with(Row::new().gap(0.0).fixed(70.0, "d").fill("e"))
        .with(
            Panel::new()
                .left_to_right()
                .with(Row::new().gap(0.0).fixed(70.0, "f").fill("g")),
        );
    let page = pages(&document).remove(0);
    // `a` ends 5 points before the right margin; the letters are about 5 points wide.
    assert!((438.0..441.0).contains(&end(&page, "a")), "{page:?}");
    // `b` is at the right of its column, as asked, and not where its text starts.
    assert!((338.0..341.0).contains(&end(&page, "b")), "{page:?}");
    assert!((278.0..281.0).contains(&end(&page, "c")), "{page:?}");
    assert!((end(&page, "left") - 50.0).abs() < 0.2);
    assert!(end(&page, "d") > 440.0 && end(&page, "e") > 370.0 && end(&page, "e") < 380.0);
    assert!((end(&page, "f") - 50.0).abs() < 0.2);
    assert!((end(&page, "g") - 120.0).abs() < 0.2);
}

fn svg(content: &str) -> Image {
    let file = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         width='80' height='40'>{content}</svg>"
    );
    Image::new(file.into_bytes())
}

/// Sizes in points of the vector images on the first page.
fn vectors(document: &Document) -> Vec<[f32; 2]> {
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let items = layout.pages[0].items.iter();
    let sizes = items.filter_map(|item| match item {
        Item::PdfPage(area, ..) => Some([area.width / 20.0, area.height / 20.0].map(f32::round)),
        _ => None,
    });
    sizes.collect()
}

#[test]
fn svg_images_stay_vectors_and_open_no_files() {
    let path = std::env::temp_dir().join(format!("foliarch-{}.png", std::process::id()));
    std::fs::write(&path, image(9, 9)).unwrap();
    let usual = svg("<rect width='80' height='40' fill='red'/><text y='20'>Text</text>");
    let file = format!(
        "<image width='9' height='9' xlink:href='{}'/>",
        path.display()
    );
    let document = small()
        .with(usual.clone())
        .with(usual.height(20.0))
        .with(svg(&file));
    assert_eq!(
        vectors(&document),
        [[60.0, 30.0], [40.0, 20.0], [60.0, 30.0]]
    );
    let size = |image: Image| {
        let document = small().with(image);
        document
            .pdf(&FONTS, &Limits::default())
            .unwrap()
            .bytes
            .len()
    };
    let (empty, with_file) = (size(svg("")), size(svg(&file)));
    std::fs::remove_file(&path).unwrap();
    assert!(with_file < empty + 40, "{empty} {with_file}");

    let blurred = "<filter id='f'><feGaussianBlur stdDeviation='2'/></filter>\
                   <rect width='9' height='9' filter='url(#f)'/>";
    let (_, diagnostics) = small()
        .with(svg(blurred))
        .layout(&FONTS, &Limits::default())
        .unwrap();
    assert!(diagnostics.iter().any(|own| own.code == "document.svg"));
    assert!(error(svg("<g>")).contains("SVG image cannot be read"));
}

#[test]
fn svg_images_that_repeat_shapes_without_end_are_errors() {
    // Each uses the one before three times, so that `depth` gives 3 to its power.
    let nested = |depth: usize, by_class: bool| {
        let rect = |above: usize| match by_class {
            true => format!("<rect width='9' height='9' class='x m{above}'/>"),
            false => format!("<rect width='9' height='9' mask='url(#m{above})'/>"),
        };
        let classes = (0..depth).map(|own| format!(".m{own} {{ mask: url(#m{own}) }}"));
        let masks = (1..depth).map(|own| {
            let rects = rect(own - 1).repeat(3);
            format!("<mask id='m{own}'>{rects}</mask>")
        });
        svg(&format!(
            "<style>{}</style><mask id='m0'><rect width='9' height='9'/></mask>{}{}",
            classes.collect::<String>(),
            masks.collect::<String>(),
            rect(depth - 1)
        ))
    };
    for by_class in [false, true] {
        assert_eq!(vectors(&small().with(nested(5, by_class))).len(), 1);
        assert!(error(nested(30, by_class)).contains("too many shapes"));
    }
    let deep = |count: usize| svg(&format!("{}{}", "<g>".repeat(count), "</g>".repeat(count)));
    assert_eq!(vectors(&small().with(deep(150))).len(), 1);
    assert!(error(deep(5000)).contains("SVG image cannot be read"));
}

#[test]
fn a_shadow_fades_away_outside_of_its_box() {
    let shadow = Shadow::new()
        .blur(10.0)
        .offset(3.0, 4.0)
        .color(Rgb(1, 2, 3), 0.5);
    let panel = Panel::new().width(100.0).height(50.0).shadow(shadow);
    let document = small().with(panel.background(Rgb(255, 255, 255)));
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    let shadow = layout.pages[0].items.iter().find_map(|item| match item {
        Item::Group(group) => Some(group),
        _ => None,
    });
    let shadow = shadow.unwrap();
    // Left and right edge, and what shows through at the end.
    let mut boxes = Vec::new();
    let mut through = 1.0;
    for item in &shadow.items {
        let Item::Path(_, outline) = item else {
            panic!("{item:?}");
        };
        through *= 1.0 - outline.fill.as_ref().unwrap().opacity;
        let x = outline.path.iter().filter_map(|step| match step {
            PathCommand::Move([x, _]) | PathCommand::Line([x, _]) => Some(*x / 20.0),
            _ => None,
        });
        let (left, right) = x.fold((f32::MAX, 0.0_f32), |(l, r), x| (l.min(x), r.max(x)));
        boxes.push(right - left);
    }
    assert!(boxes.windows(2).all(|pair| pair[0] >= pair[1]));
    assert!(
        boxes[0] > 108.0 && boxes[boxes.len() - 1] < 92.0,
        "{boxes:?}"
    );
    assert!((through - 0.5).abs() < 0.01, "{through}");
}
