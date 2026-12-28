//! What HTML with CSS looks like on pages. Expected places follow from the style sheets, in
//! pixels.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed setup fails the test"
)]

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use foliarch_core::word::LinkTarget;
use foliarch_html::{Error, FontLibrary, Html, Limits, Page, Sources, Stop};
use foliarch_layout::{Area, Item};
use foliarch_pdf::{Standards, export_pdf};

static FONTS: LazyLock<FontLibrary> = LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());

/// Pages of 400 by 300 pixels without margins, and lines of 20 pixels.
const START: &str = "<!DOCTYPE html><style>@page { size: 400px 300px; margin: 0 } \
    body { margin: 0; font: 10px/20px 'Liberation Sans' } p, h1 { margin: 0; font-size: 10px }</style>";

/// Fonts made for these tests. In the first two, the only letter, `A`, is a box and 2 em wide.
const WOFF: &str = "d09GRgABAAAAAAJEAAoAAAAAAmgAAQAAAAAAAAAAAAAAAAAAAAAAAAAAAABPUy8yAAABZAAAACoAAABgRehIT2Nt\
    YXAAAAGYAAAAKQAAADQADACUZ2x5ZgAAAcwAAAAaAAAAGkT+h+doZWFkAAAA9AAAADYAAAA2NZI4FGhoZWEAAAEs\
    AAAAIAAAACQLugdvaG10eAAAAZAAAAAIAAAACAnEAGRsb2NhAAABxAAAAAYAAAAGAA0AAG1heHAAAAFMAAAAFgAA\
    ACAABAAGbmFtZQAAAegAAABKAAAAV0c9cG5wb3N0AAACNAAAAA8AAAAmACgAAAABAAAAAQAAaqWanl8PPPUAAwPo\
    AAAAAOdV+aYAAAAA51X5pgBkAAAHbAPoAAAAAwACAAAAAAAAeJxjYGRgYH7x34KBgf0CQwpDCnsOA1AEBTABAG/S\
    BDl4nGNgZGBgYGJgYQDRIBYaAAABEgALAAB4nGNgZnnEOIGBlYGFgTBgRObYAwGQcmRwZH4B4gPJE2jqFRgYAPpf\
    BcEAAAH0AAAH0ABkeJxjYGBgYmBgYAZiESDJCKZZGBSANAsQgviO//9DyP8HwHwGAFKXBp0AAAAAAAAAAA0AAAAB\
    AGQAAAdsA+gAAwAAMxEhEWQHCAPo/BgAAAB4nC3IMQrAIBBE0b8qJCFgk7vkIDbWgosIVoL3zwYcGHgzQOBF+CNm\
    th2HLY+Ey56Te9sReXKvmrStUSaZTkVJ1sZiUJgfznAJXgAAeJxjYGLAD0DyKgAAngApAA==";
const WOFF2: &str = "d09GMgABAAAAAAEgAAoAAAAAAmgAAADaAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAABmAANAocOAE2AiQDCAsGAAQg\
    BVcHJhvKAUguCmx3NNRFXR9FKY6y88cYD/3fm3fezJaWfrwCh7pA548LFqJwTIIB7u94wvuNYT/jOqYUSRlSGgfS\
    lFs+AOYX8L9Ojk90EP92iTBgz2oBBZjH2OQoz7Ke46Ksj9BIIQO4aoMbnB2yewMAHIKGxIEUOFAOUUrgZlOrEwAa\
    KAQKE0ABohaT5/HQNx0IBE+vL5vz/2lmh9/bQ9UAJuvsSA0E2TcweTeIyRoCAFr8FXMQTQnQAABQzgQIhQDNRElR\
    M2Fqkdls2Z/Q/Iz6g2ohiVTecIdYTZwC";
/// A variable font, also as WOFF2, with a blank and an `A` that is 1 em wide in weight 400 and
/// 2 em in weight 900.
const VARIABLE: &str = "d09GMgABAAAAAAFwAAwAAAAAAxgAAAEiAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAABmAAPC8kChw4MDQBNgIkAwwL\
    CAAEIAWBAQcoG1oCyK4OeCrLixviDGBlqqJoO+pY8uaLEZLMElWrljU9x/P+xoFQGHXCY9/w55EGY1EsHr8Q7bx/\
    duNsWJXM6j+UDKLReSAJO8bBNdr+TgPScjN9naErnOCnxy2CJBAsKaI01RiiLA1P+DCADu6zsuwQRpr8RdW+MjPR\
    FQXwuAou5AI1+AYAuAAaCjuCYEf0AHO6aC7kccRHx5+xAIINKnZg4aX55GRGfUKAAnMIOiaADiB9eX6T0y8AQcCJ\
    ICRWXmOp1xPeAuXV8FaC8HeEqS1UDfBbf0enoT5rQGkg1DBCDaasJgBR+UfOLCjdBZqZmPNMQHQENPO6QJizrKQv\
    igWby82awxRW3D/fNFMlGak/oFmMK9zwbd3VuGWYHoVX2w0AAAA=";

#[derive(Debug)]
struct Word {
    page: usize,
    x: f32,
    /// Baseline.
    y: f32,
    size: f32,
    text: String,
}

/// Page, left, top, width and height.
type Place = (usize, [f32; 4]);

#[derive(Default)]
struct Found {
    pages: usize,
    words: Vec<Word>,
    areas: Vec<(u32, Place)>,
    images: Vec<Place>,
    links: Vec<(usize, LinkTarget)>,
    /// Pages of what links can lead to.
    bookmarks: HashMap<String, usize>,
    problems: Vec<(&'static str, String)>,
}

impl Found {
    fn read(&mut self, page: usize, items: &[Item], [sx, sy, dx, dy]: [f32; 4]) {
        // A pixel has 15 twips.
        let place = |own: &Area| {
            let area = [
                own.x * sx + dx,
                own.y * sy + dy,
                own.width * sx,
                own.height * sy,
            ];
            (page, area.map(|side| (side / 15.0 * 10.0).round() / 10.0))
        };
        for item in items {
            match item {
                Item::Text(run) => {
                    let starts = run.glyphs.iter().map(|glyph| glyph.text.start);
                    let ends = run.glyphs.iter().map(|glyph| glyph.text.end);
                    let range = starts.min().unwrap_or(0)..ends.max().unwrap_or(0);
                    let text = run.text[range].trim().to_owned();
                    if !text.is_empty() {
                        self.words.push(Word {
                            page,
                            x: (run.x * sx + dx) / 15.0,
                            y: (run.y * sy + dy) / 15.0,
                            size: run.size * sy / 15.0,
                            text,
                        });
                    }
                }
                Item::Rect(area, color) => {
                    let color = u32::from_be_bytes([0, color.0, color.1, color.2]);
                    self.areas.push((color, place(area)));
                }
                Item::Image(area, _) | Item::PdfPage(area, ..) => self.images.push(place(area)),
                Item::Link(_, target) => self.links.push((page, (**target).clone())),
                Item::Tagged(own) => self.read(page, &own.items, [sx, sy, dx, dy]),
                Item::Group(group) => {
                    let [a, _, _, d, e, f] = group.transform;
                    let inner = [sx * a, sy * d, dx + sx * e, dy + sy * f];
                    let first = self.areas.len();
                    self.read(page, &group.items, inner);
                    if let Some((clip, _)) = &group.clip {
                        let (_, clip) = place(clip);
                        for (_, (_, own)) in &mut self.areas[first..] {
                            *own = common(*own, clip);
                        }
                    }
                }
                Item::Path(..) => {}
            }
        }
    }

    fn word(&self, text: &str) -> &Word {
        let word = self.words.iter().find(|word| word.text == text);
        word.unwrap_or_else(|| panic!("`{text}` is not in {:?}", self.words))
    }

    /// Pieces of text on a page from top to bottom and from left to right.
    fn page(&self, page: usize) -> Vec<&str> {
        let mut words: Vec<_> = self.words.iter().filter(|word| word.page == page).collect();
        words.sort_by(|a, b| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
        words.iter().map(|word| &*word.text).collect()
    }

    /// Everything that has a colour.
    fn colored(&self, color: u32) -> Vec<Place> {
        let own = self.areas.iter().filter(|(own, _)| *own == color);
        own.map(|(_, place)| *place).collect()
    }
}

/// The common part of two areas.
fn common(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let start = [0, 1].map(|i| a[i].max(b[i]));
    let size = [0, 1].map(|i| (a[i] + a[i + 2]).min(b[i] + b[i + 2]) - start[i]);
    [start[0], start[1], size[0].max(0.0), size[1].max(0.0)]
}

fn found(html: &Html) -> Found {
    let (layout, _, diagnostics) = html.layout(&FONTS, &Limits::default()).unwrap();
    let mut found = Found {
        pages: layout.pages.len(),
        bookmarks: layout
            .bookmarks
            .iter()
            .map(|(name, own)| (name.clone(), own.page))
            .collect(),
        problems: diagnostics
            .iter()
            .map(|own| (own.code, own.message.clone()))
            .collect(),
        ..Found::default()
    };
    for (page, own) in layout.pages.iter().enumerate() {
        found.read(page, &own.items, [1.0, 1.0, 0.0, 0.0]);
    }
    found
}

/// What the content of a body looks like on the small pages. Nothing in it is unsupported.
fn show(body: &str) -> Found {
    let found = found(&Html::new(format!("{START}{body}")));
    assert_eq!(found.problems, [], "{body}");
    found
}

/// Pages of a document that has to end in a short time.
fn quick(html: &str) -> Result<usize, Error> {
    let start = Instant::now();
    let limits = Limits {
        max_duration: Some(Duration::from_secs(2)),
        ..Limits::default()
    };
    let result = Html::new(html)
        .layout(&FONTS, &limits)
        .map(|(layout, ..)| layout.pages.len());
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    result
}

#[test]
fn the_most_specific_rule_counts_and_text_inherits() {
    let page = show(
        "<style>.a { font-size: 12px } p { font-size: 14px } #c { font-size: 16px }
         section > p:nth-child(2) { font-size: 18px } p.late { font-size: 20px !important }
         em { font-style: normal } :root { --big: 22px } .v { font-size: var(--big, 3px) }</style>
         <p class=a>class</p><p>element</p><p id=c class=a>id</p>
         <section><p>first</p><p>second</p></section>
         <p class=late style='font-size: 5px'>important</p><p style='font-size: 24px'>own <em>inner</em></p>
         <p class=v>variable</p>",
    );
    let sizes = [
        ("class", 12.0),
        ("element", 14.0),
        ("id", 16.0),
        ("first", 14.0),
        ("second", 18.0),
        ("important", 20.0),
        ("inner", 24.0),
        ("variable", 22.0),
    ];
    for (word, size) in sizes {
        assert!(
            (page.word(word).size - size).abs() < 0.01,
            "{word}: {:?}",
            page.word(word)
        );
    }
}

#[test]
fn margins_collapse_and_padding_does_not() {
    let page = show(
        "<style>div { height: 10px } .in { margin: 30px 0; background: #010000 }</style>
         <div style='background: #020000; margin-bottom: 20px'></div>
         <section><div class=in></div></section>
         <div style='background: #030000; margin: 10px 5px 0 7px; padding: 3px 4px'></div>
         <div style='background: #040000; box-sizing: border-box; width: 25%; height: 10px; padding: 3px'></div>",
    );
    assert_eq!(page.colored(0x020000), [(0, [0.0, 0.0, 400.0, 10.0])]);
    assert_eq!(page.colored(0x010000), [(0, [0.0, 40.0, 400.0, 10.0])]);
    assert_eq!(page.colored(0x030000), [(0, [7.0, 80.0, 388.0, 16.0])]);
    assert_eq!(page.colored(0x040000), [(0, [0.0, 96.0, 100.0, 10.0])]);
}

#[test]
fn flex_and_grid_share_their_room() {
    let page = show(
        "<style>i { height: 10px; display: block }</style>
         <div style='display: flex; gap: 10px; height: 30px; align-items: flex-end'>
           <i style='flex: 1; background: #010000'></i><i style='flex: 2; background: #020000'></i>
           <i style='width: 80px; background: #030000'></i></div>
         <div style='display: grid; grid-template-columns: 100px repeat(2, 1fr); gap: 10px 20px'>
           <i style='background: #040000'></i><i style='grid-column: span 2; background: #050000'></i>
           <i style='grid-column: 3; background: #060000'></i></div>
         <div style='position: relative; height: 40px'>
           <i style='position: absolute; right: 5px; bottom: 6px; width: 20px; background: #070000'></i></div>",
    );
    assert_eq!(page.colored(0x010000), [(0, [0.0, 20.0, 100.0, 10.0])]);
    assert_eq!(page.colored(0x020000), [(0, [110.0, 20.0, 200.0, 10.0])]);
    assert_eq!(page.colored(0x030000), [(0, [320.0, 20.0, 80.0, 10.0])]);
    assert_eq!(page.colored(0x040000), [(0, [0.0, 30.0, 100.0, 10.0])]);
    assert_eq!(page.colored(0x050000), [(0, [120.0, 30.0, 280.0, 10.0])]);
    assert_eq!(page.colored(0x060000), [(0, [270.0, 50.0, 130.0, 10.0])]);
    assert_eq!(page.colored(0x070000), [(0, [375.0, 84.0, 20.0, 10.0])]);
}

#[test]
fn a_box_only_cuts_off_what_has_its_place_in_it() {
    let found = show(
        "<style>i { width: 30px; height: 10px; position: absolute; left: 40px } \
         .cut { width: 50px; height: 20px; overflow: hidden }</style>\
         <div style='position: relative'><div class=cut>\
         <i style='top: 15px; background: #010101'></i>\
         <i style='position: relative; display: block; z-index: 1; background: #020202'></i>\
         </div></div>\
         <div class=cut style='position: relative'>\
         <i style='top: 15px; background: #030303'></i></div>",
    );
    assert_eq!(found.colored(0x0001_0101), [(0, [40.0, 15.0, 30.0, 10.0])]);
    assert_eq!(found.colored(0x0002_0202), [(0, [40.0, 0.0, 10.0, 10.0])]);
    assert_eq!(found.colored(0x0003_0303), [(0, [40.0, 35.0, 10.0, 5.0])]);
}

#[test]
fn positioned_boxes_inside_of_cells_and_inline_blocks_are_drawn() {
    let found = show(
        "<style>i { position: absolute; left: 100px; width: 10px; height: 10px }</style>\
         <b style='display: inline-block'>x<i style='top: 50px; background: #010101'></i></b>\
         <table><tr><td>y<i style='top: 70px; background: #020202'></i></table>",
    );
    assert_eq!(found.colored(0x0001_0101), [(0, [100.0, 50.0, 10.0, 10.0])]);
    assert_eq!(found.colored(0x0002_0202), [(0, [100.0, 70.0, 10.0, 10.0])]);
}

#[test]
fn a_table_repeats_its_head_and_foot_and_keeps_rows_whole() {
    let rows: String = (1..=20)
        .map(|row| format!("<tr><td>row{row}<br>more</td></tr>"))
        .collect();
    let found = show(&format!(
        "<style>td, th {{ padding: 0; font-weight: 400 }} tr {{ break-inside: avoid }}</style>
         <table style='border-spacing: 0'><thead><tr><th>head</th></tr></thead>
         <tfoot><tr><td>foot</td></tr></tfoot><tbody>{rows}</tbody></table>"
    ));
    // Of 300 pixels, 260 are for rows of 40.
    assert_eq!(found.pages, 4);
    let mut all = Vec::new();
    for page in 0..4 {
        let words = found.page(page);
        assert_eq!(
            (words[0], words[words.len() - 1]),
            ("head", "foot"),
            "page {page}"
        );
        let rows: Vec<_> = words
            .iter()
            .filter(|word| word.starts_with("row"))
            .collect();
        let more = words.iter().filter(|word| **word == "more").count();
        assert_eq!(rows.len(), more, "page {page}");
        all.extend(rows.into_iter().map(|word| (*word).to_owned()));
    }
    let expected: Vec<_> = (1..=20).map(|row| format!("row{row}")).collect();
    assert_eq!(all, expected);
}

#[test]
fn heads_and_feet_have_their_place_on_every_page() {
    // Tops of the lines on each page. Chrome has the same ones.
    let tops = |style: &str, before: &str, rows: usize| {
        let rows: String = (0..rows)
            .map(|row| format!("<tr><td>r{row}</td></tr>"))
            .collect();
        let found = show(&format!(
            "<style>@page {{ size: 400px 240px }} td, th {{ padding: 0; font-weight: 400 }} {style}</style>
             {before}<table><thead><tr><th>head</th></tr></thead><tfoot><tr><td>foot</td></tr></tfoot>
             <tbody>{rows}</tbody></table>"
        ));
        let line = show("<p>x</p>").word("x").y;
        let page = |page: usize| {
            let own = found.words.iter().filter(|word| word.page == page);
            let mut own: Vec<_> = own
                .map(|word| ((word.y - line).round() as i32, word.text.clone()))
                .collect();
            own.sort();
            own
        };
        (0..found.pages).map(page).collect::<Vec<_>>()
    };
    let expected = |pages: &[(i32, std::ops::Range<i32>, i32)], step: i32| -> Vec<Vec<_>> {
        let page = |(head, rows, foot): &(i32, std::ops::Range<i32>, i32)| {
            let own = rows.clone().zip(1..);
            let own = own.map(|(row, at)| (head + at * step, format!("r{row}")));
            let mut all = vec![(*head, "head".to_owned())];
            all.extend(own);
            all.push((*foot, "foot".to_owned()));
            all
        };
        pages.iter().map(page).collect()
    };
    // Half of a shared border is above the head and below the foot of every page.
    assert_eq!(
        tops(
            "table { border-collapse: collapse } td, th { border: 6px solid #00f }",
            "<div style='height: 100px'></div>",
            20
        ),
        expected(
            &[
                (106, 0..3, 210),
                (6, 3..10, 214),
                (6, 10..17, 214),
                (6, 17..20, 110)
            ],
            26
        )
    );
    // The foot keeps its distance from the rows, and nothing is above the head on later pages.
    assert_eq!(
        tops("table { border-spacing: 8px }", "", 14),
        expected(&[(8, 0..6, 204), (0, 6..12, 196), (0, 12..14, 84)], 28)
    );
}

#[test]
fn cells_go_over_columns_and_rows() {
    let page = show(
        "<style>table { border-collapse: collapse; width: 300px; table-layout: fixed }
         td { padding: 0; height: 20px }</style>
         <table><tr><td rowspan=2 style='background: #010000'><!-- <td> --><td colspan=2 style='background: #020000'>
         <tr><td><td style='background: #030000'></table>",
    );
    assert_eq!(page.colored(0x010000), [(0, [0.0, 0.0, 100.0, 40.0])]);
    assert_eq!(page.colored(0x020000), [(0, [100.0, 0.0, 200.0, 20.0])]);
    assert_eq!(page.colored(0x030000), [(0, [200.0, 20.0, 100.0, 20.0])]);
}

#[test]
fn pages_end_where_the_style_sheet_says() {
    let found = show(
        "<style>h1 { break-after: avoid } .new { break-before: page } .whole { break-inside: avoid }</style>
         <div style='height: 270px'></div><h1>title</h1><p>below</p>
         <p class=new>new</p><div style='height: 240px'></div>
         <div class=whole><p>one</p><p>two</p><p>three</p></div>
         <p style='page-break-before: always'>old</p>",
    );
    assert_eq!(found.pages, 5);
    assert_eq!(found.page(0), [""; 0]);
    assert_eq!(found.page(1), ["title", "below"]);
    assert_eq!(found.page(2), ["new"]);
    assert_eq!(found.page(3), ["one", "two", "three"]);
    assert_eq!(found.page(4), ["old"]);
}

#[test]
fn rows_and_blocks_stay_with_the_one_before() {
    let rows: String = (1..=15).map(|row| format!("<tr><td>row{row}")).collect();
    let found = show(&format!(
        "<style>td {{ padding: 0 }} table {{ border-spacing: 0 }} .sum {{ break-before: avoid }}</style>
         <table>{rows}<tr class=sum><td>sum</table>
         <div style='height: 240px'></div><p>last</p><p class=sum>below</p>"
    ));
    assert_eq!(found.page(0).len(), 14);
    assert_eq!(found.page(1), ["row15", "sum"]);
    assert_eq!(found.page(2), ["last", "below"]);

    // More of them than a page has room for fill all pages.
    let rows: String = (1..=40).map(|row| format!("<tr><td>row{row}")).collect();
    let blocks: String = (1..=40)
        .map(|own| format!("<div>block{own}</div>"))
        .collect();
    for content in [format!("<table>{rows}</table>"), blocks] {
        let found = show(&format!(
            "<style>td {{ padding: 0 }} table {{ border-spacing: 0 }} tr, div {{ break-after: avoid }}</style>
             {content}"
        ));
        let lengths: Vec<usize> = (0..found.pages)
            .map(|page| found.page(page).len())
            .collect();
        assert_eq!(lengths, [15, 15, 10]);
    }
}

#[test]
fn columns_share_their_content_and_go_on_after_each_page() {
    let lines = |name: &str, count: usize| -> String {
        let lines = (0..count).map(|line| format!("{name}{line}<br>"));
        lines.collect()
    };
    // Columns of 120 pixels, 20 apart.
    let found = show(&format!(
        "<style>.own {{ columns: 3 120px; column-gap: 20px; column-rule: 2px solid #010000; orphans: 1; widows: 1 }}</style>
         <div class=own>{}</div><p>after</p>
         <div class=own>{}<h1 style='column-span: all'>across</h1>
         <p>first</p><p style='break-before: column'>second</p></div>",
        lines("a", 7),
        lines("b", 2),
    ));
    let at = |word: &str| (found.word(word).x, found.word(word).y);
    let (_, top) = at("a0");
    assert_eq!(at("a2"), (0.0, top + 40.0));
    assert_eq!(at("a3"), (140.0, top));
    assert_eq!(at("a6"), (280.0, top));
    assert_eq!(at("after"), (0.0, top + 60.0));
    assert_eq!(at("b1"), (140.0, top + 80.0));
    assert_eq!(at("across"), (0.0, top + 100.0));
    assert_eq!(at("first"), (0.0, top + 120.0));
    assert_eq!(at("second"), (140.0, top + 120.0));
    let rules = found.colored(0x010000);
    assert_eq!(
        rules[..2],
        [(0, [129.0, 0.0, 2.0, 60.0]), (0, [269.0, 0.0, 2.0, 60.0])]
    );
    // A page has 15 lines, of which the first one is taken: 28 fill it, and 6 are left.
    let found = show(&format!(
        "<p>before</p><div style='columns: 2; column-gap: 0; orphans: 1; widows: 1'>{}</div><p>after</p>",
        lines("c", 34),
    ));
    assert_eq!(found.pages, 2);
    let at = |word: &str| (found.word(word).page, found.word(word).x);
    assert_eq!(at("c13"), (0, 0.0));
    assert_eq!(at("c14"), (0, 200.0));
    assert_eq!(at("c28"), (1, 0.0));
    assert_eq!(at("c31"), (1, 200.0));
    assert_eq!(found.word("after").y, found.word("c28").y + 60.0);
}

#[test]
fn paragraphs_leave_no_single_lines() {
    // Lines of 20 pixels: 14 before the paragraph leave room for one more.
    let lines = |count: usize| vec!["x"; count].join("<br>");
    let found = show(&format!(
        "<div style='height: 280px'></div><p>{}</p>",
        lines(4)
    ));
    assert_eq!((found.page(0).len(), found.page(1).len()), (0, 4));
    // Of three, one would stay alone at the end.
    let found = show(&format!(
        "<div style='height: 240px'></div><p>{}</p>",
        lines(4)
    ));
    assert_eq!((found.page(0).len(), found.page(1).len()), (2, 2));
    let own = format!("<p style='orphans: 1; widows: 1'>{}</p>", lines(4));
    let found = show(&format!("<div style='height: 240px'></div>{own}"));
    assert_eq!((found.page(0).len(), found.page(1).len()), (3, 1));
}

#[test]
fn margins_of_the_page_show_numbers_and_what_is_fixed_is_everywhere() {
    let html = "<style>@page { size: 400px 300px; margin: 40px 50px;
            @bottom-right { content: 'Page ' counter(page) ' of ' counter(pages) }
            @top-left { content: 'always' } }
        @page :first { @top-left { content: none } }
        body { margin: 0; font: 10px/20px 'Liberation Sans' }
        .stamp { position: fixed; top: 0; right: 0; width: 30px; height: 10px; background: #010000 }</style>
        <div class=stamp></div><p>a</p><p style='break-before: page'>b</p><p style='break-before: page'>c</p>";
    let found = found(&Html::new(html));
    assert_eq!(found.problems, []);
    assert_eq!(found.pages, 3);
    for page in 0..3 {
        let text = found.page(page).join(" ");
        assert!(text.ends_with(&format!("Page {} of 3", page + 1)), "{text}");
        assert_eq!(text.starts_with("always"), page > 0, "{text}");
    }
    let place = [320.0, 40.0, 30.0, 10.0];
    assert_eq!(
        found.colored(0x010000),
        [(0, place), (1, place), (2, place)]
    );
}

#[test]
fn a_watermark_is_between_the_background_and_the_text() {
    let found = show(
        "<style>body { background: #040000 } div { height: 50px }
            .fixed { position: fixed; top: 0; width: 100px }</style>
         <div style='background: #020000'></div>
         <div class=fixed style='background: #030000'></div>
         <div class=fixed style='background: #050000; z-index: -1'></div>
         <div class=fixed style='background: #010000; z-index: -2'></div>
         <div style='background: #020000; break-before: page'></div>",
    );
    assert_eq!(found.pages, 2);
    for page in 0..2 {
        let own = found.areas.iter().filter(|(_, own)| own.0 == page);
        let colors: Vec<_> = own.map(|(color, _)| color >> 16).collect();
        assert_eq!(colors, [4, 1, 5, 2, 3], "page {page}");
    }
}

#[test]
fn a_header_and_footer_of_the_document_are_in_the_margins_of_every_page() {
    let body =
        "<style>@page { margin: 10px 30px } div { height: 20px; background: #030000 }</style>
        <header data-repeat style='background: #010000; margin: 5px; padding: 10px'>Company</header>
        <footer data-repeat style='background: #020000'>Page <span data-rf-page=number></span> of
            <span data-rf-page=total></span></footer>
        <div></div><div style='break-before: page'></div>";
    let found = show(body);
    assert_eq!(found.pages, 2);
    // The header is 40 pixels high and 20 away from the edge. 12 more are free below it.
    let both = |area: [f32; 4]| [(0, area), (1, area)];
    assert_eq!(found.colored(0x010000), both([30.0, 20.0, 340.0, 40.0]));
    assert_eq!(found.colored(0x030000), both([30.0, 72.0, 340.0, 20.0]));
    assert_eq!(found.colored(0x020000), both([30.0, 260.0, 340.0, 20.0]));
    for page in 0..2 {
        let text = found.page(page).join(" ");
        assert_eq!(text, format!("Company Page {} of 2", page + 1));
    }
    // Margins that have room for them stay as they are.
    let wide = show(&body.replace("10px 30px", "100px 30px"));
    assert_eq!(wide.colored(0x030000), both([30.0, 100.0, 340.0, 20.0]));
    // Only one of each kind can repeat.
    let twice = Html::new(format!(
        "{START}<header data-repeat>a</header><header data-repeat>b</header><p>c</p>"
    ));
    let problems = self::found(&twice).problems;
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, "html.data-repeat");
}

#[test]
fn units_of_the_font_have_its_sizes() {
    // In Liberation Sans, a zero is 1139 and an `x` 1082 of 2048 units.
    let found = show(
        "<div style='background: #010000; height: 20px; width: 20ch'></div>
         <div style='background: #020000; height: 20px; width: 20ex'></div>",
    );
    assert_eq!(found.colored(0x010000), [(0, [0.0, 0.0, 111.2, 20.0])]);
    assert_eq!(found.colored(0x020000), [(0, [0.0, 20.0, 105.7, 20.0])]);
}

#[test]
fn margins_know_the_last_heading_and_boxes_in_them_have_sizes() {
    let html = "<!DOCTYPE html><style>@page { size: 400px 300px; margin: 40px 50px;
            @top-left { content: ''; width: 50%; height: 10px; background: #010000 }
            @top-right { content: string(title) }
            @bottom-left { content: string(title, last) }
            @bottom-right { content: string(title, first-except) } }
        @page :first { margin: 0; @top-left { content: none } @top-right { content: none }
            @bottom-left { content: none } }
        body { margin: 0; font: 10px/20px 'Liberation Sans' }
        h1 { margin: 0; font-size: 10px; string-set: title 'About ' content() }
        div { background: #020000; height: 20px }</style>
        <div></div><h1 style='break-before: page'>One<b>s</b></h1><h1>Two</h1><div></div>
        <p style='break-before: page'>text</p><h1 style='break-before: page'>Three</h1>";
    let found = found(&Html::new(html));
    assert_eq!(found.problems, []);
    let words = |page: usize| found.page(page).join("|");
    assert_eq!(words(0), "");
    assert_eq!(words(1), "About Ones|One|s|Two|About Two");
    assert_eq!(words(2), "About Two|text|About Two|About Two");
    assert_eq!(words(3), "About Three|Three|About Three");
    // It is as wide as it says and beside the content.
    let lines = found.colored(0x010000);
    assert_eq!(lines[0], (1, [50.0, 30.0, 150.0, 10.0]));
    // The first page is wider than the others.
    let areas = found.colored(0x020000);
    assert_eq!(areas[0], (0, [0.0, 0.0, 400.0, 20.0]));
    assert_eq!(areas[1], (1, [50.0, 80.0, 300.0, 20.0]));
}

#[test]
fn lines_end_after_the_hyphens_of_numbers_but_not_after_a_minus_sign() {
    // All digits are 5.56 pixels wide: `2026-12-` needs 40 pixels, and `=-55555555` never fits.
    let page = show("<p style='width: 45px'>2026-12-31</p><p style='width: 20px'>=-55555555</p>");
    assert_eq!(page.page(0), ["2026-12-", "31", "=-55555555"]);
}

#[test]
fn leaders_fill_their_line() {
    let page = show(
        "<style>i::after { content: leader('.') }</style>
         <p>One<i></i><b>7</b></p><p>Another<i></i><b>12</b></p>",
    );
    // A digit is 5.56 pixels wide and a dot 2.778. The dots of both lines end at the numbers.
    for (name, number, digits) in [("One", "7", 1.0), ("Another", "12", 2.0)] {
        let (name, number) = (page.word(name), page.word(number));
        assert!((number.x - (400.0 - 5.56 * digits)).abs() < 0.1);
        let mut line = page.words.iter().filter(|word| word.y == name.y);
        let dots = line.find(|word| word.text.starts_with('.')).unwrap();
        let count = (number.x - dots.x) / 2.778;
        assert!((count - count.round()).abs() < 0.05, "{count}");
        assert!(dots.x > name.x + 15.0 && dots.x < name.x + 45.0);
    }
}

#[test]
fn links_know_the_page_of_their_target() {
    let found = show(
        "<style>a::after { content: ' on ' target-counter(attr(href url), page) } a { text-decoration: none }</style>
         <p><a href='#end'>end</a></p><p><a href='https://example.com/?a=1&amp;b=2'>out</a></p>
         <h1 id=end style='break-before: page'>End</h1>",
    );
    assert_eq!(found.page(0)[..2].concat(), "endon 2");
    let out = LinkTarget::Uri("https://example.com/?a=1&b=2".into());
    assert!(found.links.contains(&(0, out)), "{:?}", found.links);
    let inside = |(_, target): &(usize, LinkTarget)| match target {
        LinkTarget::Bookmark(name) => Some(found.bookmarks[name]),
        LinkTarget::Uri(_) => None,
    };
    assert_eq!(
        found.links.iter().filter_map(inside).collect::<Vec<_>>(),
        [1]
    );
    let (layout, metadata, _) = Html::new(format!(
        "<html lang=es><title> My  file </title>{START}<h1 id=x>Head</h1>"
    ))
    .layout(&FONTS, &Limits::default())
    .unwrap();
    assert_eq!(layout.headings[0].text, "Head");
    assert_eq!(metadata.title.as_deref(), Some("My file"));
    assert_eq!(metadata.language.as_deref(), Some("es"));
}

#[test]
fn lists_and_counters_number_their_items() {
    let found = show(
        "<style>ol, ul { margin: 0; padding-left: 40px } section { counter-increment: part }
         section::before { content: counter(part, upper-roman) '. ' }</style>
         <ol start=9><li>nine<li>ten</ol><ol type=a><li>letter</ol><section>one</section><section>two</section>",
    );
    let text = found.page(0).join(" ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(text, "9. nine 10. ten a. letter I. one II. two");
}

#[test]
fn rows_of_a_huge_table_are_all_where_they_belong() {
    let row = |row: usize| {
        let class = if row == 1000 { " class=new" } else { "" };
        let lines: String = match row {
            2450 => (1..20).map(|line| format!("<br>line{line}")).collect(),
            _ => String::new(),
        };
        format!("<tr id=r{row}{class}><td>row{row}{lines}<td><a href='#r{row}'>go</a>")
    };
    // Enough of them that the table is laid out in parts.
    let rows: String = (1..=5200).map(row).collect();
    let found = show(&format!(
        "<style>td, th {{ padding: 0; font-weight: 400; vertical-align: top }} table {{ border-spacing: 0 }}
            .new {{ break-before: page }} tbody tr {{ counter-increment: row }}
            td:first-child::before {{ content: counter(row) ': ' }}
            .to::after {{ content: target-counter(attr(href url), page) }}</style>
         <p><a class=to href='#r2400'>to</a></p>
         <table><thead><tr><th>head<th></thead><tbody>{rows}</table>"
    ));
    // Each page has 14 rows below the head, and the first one has a line above it. Row 1000
    // starts page 73, so row 2400 starts page 173. Row 2450 fills the last 6 lines of page 176
    // and all of page 177, and the 2750 rows after it need 197 pages.
    assert_eq!(found.pages, 374);
    assert_eq!(found.page(0)[..3], ["to", "173", "head"]);
    let heads = found.words.iter().filter(|own| own.text == "head");
    assert!(heads.map(|own| own.page).eq(0..374));
    for (text, page) in [
        ("row13", 0),
        ("row14", 1),
        ("row999", 71),
        ("row1000", 72),
        ("row2399", 171),
        ("row2400", 172),
        ("line5", 175),
        ("line6", 176),
        ("line19", 176),
        ("row2451", 177),
    ] {
        assert_eq!(found.word(text).page, page, "{text}");
    }
    let all = |is_own: fn(&str) -> bool| {
        let own = found.words.iter().map(|own| &*own.text);
        own.filter(|text| is_own(text)).collect::<Vec<_>>()
    };
    let expected = |form: fn(usize) -> String| (1..=5200).map(form).collect::<Vec<_>>();
    assert_eq!(
        all(|text| text.starts_with("row")),
        expected(|row| format!("row{row}"))
    );
    assert_eq!(
        all(|text| text.ends_with(':')),
        expected(|row| format!("{row}:"))
    );
    // Links lead to the page of their own row.
    let links = found.links.iter().filter(|(page, _)| *page > 0);
    for (page, target) in links {
        let LinkTarget::Bookmark(name) = target else {
            panic!("{target:?}")
        };
        assert_eq!(found.bookmarks[name], *page);
    }
}

#[test]
fn pages_written_one_by_one_are_the_same_as_all_at_once() {
    // More pages than are drawn together.
    let row = |row: usize| {
        format!(
            "<tr id=r{row}><td>row{row}<td><a href='#r{}'>go</a>",
            699 - row
        )
    };
    let rows: String = (0..700).map(row).collect();
    let html = format!(
        "{START}<style>@page {{ margin: 40px; @top-left {{ content: string(part) }}
            @bottom-right {{ content: counter(page) ' of ' counter(pages) }} }}
        h1 {{ string-set: part content() }} tr:nth-child(even) {{ background: #020000 }}
        .stamp {{ position: fixed; top: 0; width: 30px; height: 10px; background: #010000 }}
        </style><div class=stamp></div><h1>One</h1><p style='opacity: 0.5; height: 900px'>high</p>
        <table><thead><tr><th>Name<th>Link</thead>{rows}</table><h1>Two</h1><a href='x'>no</a>"
    );
    let (html, limits) = (Html::new(html), Limits::default());
    let (layout, metadata, mut diagnostics) = html.layout(&FONTS, &limits).unwrap();
    assert!(layout.pages.len() > 64);
    let expected = export_pdf(
        &layout,
        &metadata,
        Standards::new(),
        &limits,
        &mut diagnostics,
    )
    .unwrap();
    let pdf = html.pdf(&FONTS, &limits).unwrap();
    assert!(pdf.bytes == expected);
    assert!(pdf.diagnostics.iter().eq(&diagnostics));

    // Nothing is lost or drawn twice where the next pages start.
    let found = found(&html);
    let names = found.words.iter().filter(|own| own.text.starts_with("row"));
    let names: Vec<_> = names.map(|own| own.text.clone()).collect();
    let rows: Vec<_> = (0..700).map(|row| format!("row{row}")).collect();
    assert_eq!(names, rows);
    assert_eq!(found.links.len(), 700);
    let stamps: Vec<_> = found.colored(0x010000).iter().map(|own| own.0).collect();
    assert_eq!(stamps, (0..found.pages).collect::<Vec<_>>());
    let codes: Vec<_> = found.problems.iter().map(|(code, _)| *code).collect();
    assert_eq!(codes, ["html.link"]);
    assert_eq!(diagnostics.iter().map(|own| own.count).sum::<usize>(), 1);
}

#[test]
fn a_page_can_be_as_long_as_its_content() {
    let html = "<style>body { margin: 0 } div { height: 500px }</style><div></div><div></div>";
    let page = Page::continuous(150.0).margins(15.0, 15.0);
    let (layout, ..) = Html::new(html)
        .page(page)
        .layout(&FONTS, &Limits::default())
        .unwrap();
    // 1000 pixels are 750 points.
    assert_eq!(layout.pages.len(), 1);
    assert_eq!(layout.pages[0].height.0, 780 * 20);
}

#[test]
fn right_to_left_text_starts_at_the_right() {
    let found = show("<div dir=rtl><p>שלום</p></div><p>left</p>");
    assert!(found.word("שלום").x > 350.0, "{:?}", found.words);
    assert!(found.word("left").x < 1.0);
}

#[test]
fn a_document_uses_only_what_it_may() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("site");
    std::fs::create_dir_all(root.join("css")).unwrap();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='30' height='20'><path d='M0 0h9v9z'/></svg>";
    std::fs::write(root.join("own.svg"), svg).unwrap();
    std::fs::write(directory.path().join("secret.svg"), svg).unwrap();
    std::fs::write(
        root.join("css/a.css"),
        "@import 'b.css'; p { color: #010203 }",
    )
    .unwrap();
    std::fs::write(
        root.join("css/b.css"),
        "div { height: 7px; background: #010000 }",
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(directory.path().join("secret.svg"), root.join("link.svg")).unwrap();

    let html = |address: &str| {
        Html::new(format!(
            "{START}<link rel=stylesheet href='css/a.css'><div></div><img src='{address}'>"
        ))
    };
    let allowed = found(&html("own.svg").sources(Sources::new().folder(&root)));
    assert_eq!(allowed.problems, []);
    assert_eq!(allowed.images[0].1[2..], [30.0, 20.0]);
    assert_eq!(allowed.colored(0x010000)[0].1[3], 7.0);

    let secret = directory.path().join("secret.svg");
    let mut refused = vec![
        "../secret.svg".to_owned(),
        "css/../../secret.svg".into(),
        "..%2fsecret.svg".into(),
        secret.display().to_string(),
        format!("file://{}", secret.display()),
        "http://127.0.0.1/a.png".into(),
        "//127.0.0.1/a.png".into(),
    ];
    if cfg!(unix) {
        refused.push("link.svg".into());
    }
    for address in refused {
        let found = found(&html(&address).sources(Sources::new().folder(&root)));
        assert_eq!(found.images, [], "{address}");
        assert_eq!(found.problems[0].0, "html.resource", "{address}");
    }
    // Without permission, not even files next to it.
    let alone = found(&html("own.svg"));
    assert_eq!(alone.problems.len(), 2, "{:?}", alone.problems);

    let given = Sources::new()
        .with("own.svg", svg.as_bytes())
        .loader(|name| {
            (name == "css/a.css").then(|| b"div { height: 8px; background: #010000 }".to_vec())
        });
    let given = found(&html("own.svg").sources(given));
    assert_eq!(given.problems, []);
    assert_eq!(given.colored(0x010000)[0].1[3], 8.0);
}

#[test]
fn scripts_never_run_and_what_is_unknown_is_reported() {
    let found = found(&Html::new(format!(
        "{START}<script>document.write('bad')</script><noscript><p>plain</p></noscript>\
         <p onclick='x()'>text</p><p style='flot: left; clip-path: circle(5px)'>end</p>\
         <a href='javascript:alert(1)'>link</a>"
    )));
    assert_eq!(found.page(0), ["plain", "text", "end", "link"]);
    assert_eq!(found.links, []);
    let all: Vec<_> = found
        .problems
        .iter()
        .map(|(_, message)| &**message)
        .collect();
    assert!(all.iter().any(|own| own.contains("clip-path")), "{all:?}");
}

#[test]
fn text_has_a_line_for_each_block_and_nothing_hidden() {
    let html = "<title>no</title><style>.no { display: none } b::after { content: '!' }</style>
        <h1>Title</h1><p>one <b>two</b><br>three</p><p class=no>hidden</p>
        <ul><li>item</ul><table><tr><td>a<td><p>b</p><tr><td>c<td>d</table>";
    let (text, _) = Html::new(html).text(&FONTS, &Limits::default()).unwrap();
    assert_eq!(text, "Title\none two!\nthree\n• item\na\tb\nc\td\n");
}

#[test]
fn files_in_old_encodings_are_read() {
    let text = |bytes: &[u8]| {
        Html::from_bytes(bytes)
            .text(&FONTS, &Limits::default())
            .unwrap()
            .0
    };
    assert_eq!(text("<p>año €".as_bytes()), "año €\n");
    assert_eq!(text(b"<p>a\xf1o \x80"), "año €\n");
    assert_eq!(text(b"<META CHARSET='iso-8859-5'><p>\xb0"), "А\n");
    assert_eq!(
        text(b"<meta content='text/html; charset=shift_jis'><p>\x82\xa0"),
        "あ\n"
    );
    assert_eq!(text(b"\xff\xfe<\0p\0>\0\xf1\0"), "ñ\n");
}

#[test]
fn hostile_documents_end() {
    let deep = |tag: &str, count: usize| tag.repeat(count) + "x";
    assert!(
        quick(&deep(
            "<div style='display:flex'><div style='display:grid'>",
            100
        ))
        .is_ok()
    );
    assert!(quick(&deep("<table><tr><td>a<td>", 60)).is_ok());
    assert!(matches!(
        quick(&deep("<div>", 100_000)),
        Err(Error::LimitExceeded { .. })
    ));
    let rules: String = (1..3000)
        .map(|index| format!(".a > p:nth-child({index}n) ~ p {{ color: red }}"))
        .collect();
    let many = "<p>x</p>".repeat(3000);
    let slow = format!("<style>{rules}</style><div class=a>{many}</div>");
    assert!(matches!(quick(&slow), Err(Error::LimitExceeded { .. })));
    let cycle =
        "<style>:root { --a: var(--b)var(--b); --b: var(--a) } p { color: var(--a) }</style><p>x";
    assert_eq!(quick(cycle).ok(), Some(1));
    let mut growing = String::from("<style>:root { --a0: x");
    for index in 1..60 {
        growing.push_str(&format!("; --a{index}: var(--a{0}) var(--a{0})", index - 1));
    }
    let _ = quick(&format!(
        "{growing} }} p {{ font-family: var(--a59) }}</style><p>x"
    ));
    // How these end does not matter.
    let _ =
        quick("<style>div { width: 1e30px; margin: -1e30px; padding: 1e20px }</style><div>x</div>");
    let _ = quick(&format!("<table>{}", "x<b>y</b>".repeat(50_000)));
    let _ = quick(&format!("<p>{}", "<b><i></b>".repeat(20_000)));
    assert!(quick("<div style='height: 9999999px'></div>").is_ok());
    assert!(quick("<table><tr><td colspan=99999999 rowspan=99999999>x</table>").is_ok());
    assert!(quick("<table style='border-collapse: collapse'><tr><tr></table>").is_ok());
    assert!(
        quick("<div style='display: grid; grid-template-columns: repeat(100000000, 1px)'>x</div>")
            .is_ok()
    );
    assert!(
        quick(
            "<div style='display: grid'><i style='grid-column: 30000; grid-row: 30000'>x</i></div>"
        )
        .is_ok()
    );
}

#[test]
fn fonts_for_the_web_are_read_in_every_weight() {
    let face = |name: &str, data: &str, more: &str| {
        format!(
            "@font-face {{ font-family: {name}; src: url(data:font/woff2;base64,{data}); {more} }}"
        )
    };
    // Where the mark behind the letter is tells how wide the letter is.
    let line = |family: &str, weight: u16| {
        format!(
            "<p style='font: {weight} 10px {family}'>A<i style='display: inline-block; width: 1px; \
             height: 1px; background: #010203'></i></p>"
        )
    };
    let page = show(&format!(
        "<style>{}{}{}{}</style>{}{}{}{}{}{}",
        face("one", WOFF, ""),
        face("two", WOFF2, ""),
        face("all", VARIABLE, "font-weight: 100 900"),
        face("light", VARIABLE, "font-weight: 400"),
        line("one", 400),
        line("two", 400),
        line("all", 400),
        line("all", 650),
        line("all", 900),
        line("light", 900),
    ));
    let widths: Vec<_> = page.colored(0x01_0203).iter().map(|own| own.1[0]).collect();
    assert_eq!(widths, [20.0, 20.0, 10.0, 15.0, 20.0, 10.0]);

    // A damaged font gives way to the next one, which is reported.
    let html = format!(
        "{START}<style>{}</style>{}",
        face("bad", "d09GMgAB", ""),
        line("bad", 400)
    );
    let codes: Vec<_> = found(&Html::new(html))
        .problems
        .iter()
        .map(|own| own.0)
        .collect();
    assert_eq!(codes, ["html.font", "font.substitution"]);
}

#[test]
fn a_font_in_several_files_needs_only_those_with_its_letters() {
    let style = format!(
        "<style>
           @font-face {{ font-family: own; src: url(greek.woff2); unicode-range: U+370-3FF }}
           @font-face {{ font-family: own; src: url(data:,{0};base64); unicode-range: U+1F?? }}
           @font-face {{ font-family: own; src: url(data:font/woff2;base64,{0}); unicode-range: U+20, U+41 }}
           p {{ font-family: own, 'Liberation Sans' }}
         </style>",
        VARIABLE
    );
    let page = show(&format!("{style}<p>A B</p>"));
    // The blank and the first letter are from the font, and the other one is not.
    assert_eq!((page.word("A").x, page.word("B").x), (0.0, 15.0));

    let greek = found(&Html::new(format!("{START}{style}<p>A &Omega;</p>")));
    assert_eq!(greek.problems.len(), 1, "{:?}", greek.problems);
    assert!(greek.problems[0].1.contains("greek.woff2"));
}

#[test]
fn elements_that_are_not_drawn_leave_their_room_and_are_reported() {
    let html = format!(
        "{START}<canvas width=50 height=30></canvas><video hidden></video>\
         <p><math><mi>x</mi></math></p>"
    );
    let page = found(&Html::new(html));
    let codes: Vec<_> = page.problems.iter().map(|own| own.0).collect();
    assert_eq!(codes, ["html.element", "html.element"]);
    assert!(page.word("x").y > 30.0);
}

#[test]
fn another_thread_can_stop_the_work() {
    let html = "<p>word word</p>".repeat(300_000);
    let stop = Stop::new();
    let html = Html::new(html).stop(stop.clone());
    let start = Instant::now();
    let result = std::thread::scope(|scope| {
        let work = scope.spawn(|| html.layout(&FONTS, &Limits::default()).map(drop));
        std::thread::sleep(Duration::from_millis(200));
        stop.stop();
        work.join().unwrap()
    });
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(start.elapsed() < Duration::from_secs(20));
}
