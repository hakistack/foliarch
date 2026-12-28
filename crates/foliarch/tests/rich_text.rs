//! What RTF documents show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Word, close, codes, find_words, flatten_pages, word};
use foliarch::layout::{FontLibrary, Item, Layout, layout_word};
use foliarch::{ConvertOptions, Engine, Format, Limits};
use foliarch_core::word::Rgb;

/// Left margin and right edge of the text area, and the top margin.
const LEFT: f32 = 1440.0;
const RIGHT: f32 = 7200.0;
const TOP: f32 = 1440.0;
/// Height of a line of text in Liberation Serif of 12 points.
const LINE: f32 = 276.0;

/// A document with pages of 6 by 4 inches and margins of one inch.
fn document(body: &str) -> String {
    format!(
        r"{{\rtf1\ansi\ansicpg1252\deff0{{\fonttbl{{\f0\froman Liberation Serif;}}{{\f1\fmodern Liberation Mono;}}{{\flomajor\f31500\fmodern Liberation Mono;}}}}{{\colortbl;\red255\green0\blue0;}}\paperw8640\paperh5760\margl1440\margr1440\margt1440\margb1440\plain {body}}}"
    )
}

fn pages(body: &str) -> Layout<'static> {
    static LIBRARY: LazyLock<FontLibrary> =
        LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
    let engine = Engine::builder().build();
    let (document, _) = engine.read_word(document(body).as_bytes()).unwrap();
    let limits = engine.limits();
    let mut layout = layout_word(&document, &LIBRARY, limits).unwrap().0;
    flatten_pages(&mut layout);
    layout
}

fn words(body: &str) -> Vec<Word> {
    find_words(&pages(body))
}

fn text(body: &str) -> String {
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Txt);
    let (text, _) = engine.convert(document(body).as_bytes(), &options).unwrap();
    String::from_utf8(text).unwrap().trim_end().to_owned()
}

#[test]
fn characters_come_from_numbers_code_pages_and_symbols() {
    assert_eq!(text(r"\u269\'e8a\'e9\~b\emdash c"), "čaé\u{A0}b—c");
    // An escaped line end is a paragraph mark, unless it only repeats the
    // character before it.
    assert_eq!(text(r"one\'0dtwo"), "one\ntwo");
    assert_eq!(text(r"one\u269\'0dtwo"), "onečtwo");
    // A control word or symbol is the whole replacement.
    assert_eq!(text(r"it\u8217\rquote s A\u160\~x"), "it’s A\u{A0}x");
    // Only the start of a group can say that it may be left out.
    assert_eq!(
        text(r"{\b0\*\cs7 kept}{\*\cs7 too}{\*\other not}"),
        "kepttoo"
    );
    let format = Format::detect(document("a").as_bytes(), &Limits::default());
    assert_eq!(format.unwrap(), Format::Rtf);
}

#[test]
fn fonts_of_a_theme_have_their_number_after_another_word() {
    let words = words(r"\f31500 iiii mmmm");
    let width = |text| {
        let word = word(&words, text);
        word.end - word.x
    };
    assert!(close(width("iiii"), width("mmmm")), "{words:?}");
}

#[test]
fn a_group_formats_a_paragraph_that_ends_after_it() {
    let words = words(r"\pard {\pard\qr right}\par {\pard\qr gone\par}left\par");
    assert!(close(word(&words, "right").end, RIGHT));
    assert!(close(word(&words, "gone").end, RIGHT));
    assert!(close(word(&words, "left").x, LEFT));
}

#[test]
fn cells_follow_their_edges_or_the_indent_of_the_table() {
    let row = |start: &str, a: &str, b: &str| {
        format!(r"\trowd{start}\cellx2000\cellx4000\pard\intbl {a}\cell {b}\cell\row\pard ")
    };
    let body = [
        row(r"\trgaph108\trleft-108", "a", "b"),
        r"\par ".into(),
        // The indent is where text starts, and counts more than the edge.
        row(r"\trgaph108\trleft-108\tblind500\tblindtype3", "c", "d"),
        r"\par ".into(),
        // A size of zero needs no unit.
        row(r"\trgaph600\trpaddl0\trpaddfr3", "e", "f"),
    ];
    let words = words(&body.concat());
    let expected = [
        ("a", 0.0),
        ("b", 2108.0),
        ("c", 500.0),
        ("d", 2608.0),
        ("e", 0.0),
        ("f", 2000.0),
    ];
    for (text, x) in expected {
        assert!(close(word(&words, text).x, LEFT + x), "{text}: {words:?}");
    }
}

#[test]
fn text_of_a_merged_cell_stays_above_the_background_of_the_next_row() {
    let row = |merge: &str, content: &str| {
        format!(
            r"\trowd\trrh200\{merge}\clcbpat1\cellx2000\cellx4000\pard\intbl {content}\cell \cell\row"
        )
    };
    // The line starts in the first row and is drawn in the second one.
    let body = row("clvmgf", r"\sb300 text") + &row("clvmrg", "") + r"\pard\par";
    let layout = pages(&body);
    let items = &layout.pages[0].items;
    let is_text = |item: &Item| matches!(item, Item::Text(_));
    let is_red = |item: &Item| matches!(item, Item::Rect(_, Rgb(255, 0, 0)));
    assert_eq!(items.iter().filter(|item| is_red(item)).count(), 2);
    let last_background = items.iter().rposition(is_red);
    assert!(last_background < items.iter().position(is_text));
}

#[test]
fn a_page_break_takes_the_paragraph_mark_along_unless_told_otherwise() {
    let y = |settings: &str| {
        let words = words(&format!(r"{settings}one\page\par two\par"));
        let two = word(&words, "two");
        assert_eq!(two.page, 1);
        two.y - TOP
    };
    // The mark takes a line of its own on the new page.
    let (with_mark, without) = (y(""), y(r"\spltpgpar "));
    assert!(close(with_mark - without, LINE), "{with_mark} {without}");
}

#[test]
fn a_shape_with_a_place_on_the_page_does_not_move_with_a_frame() {
    let shape = r"{\shp{\*\shpinst\shpleft4000\shptop3000\shpright7000\shpbottom4000\shpbxpage\shpbypage\shpwr3{\sp{\sn shapeType}{\sv 202}}{\sp{\sn dxTextLeft}{\sv 0}}{\sp{\sn dyTextTop}{\sv 0}}{\shptxt \pard\plain inside\par}}}";
    let frame = r"\pard\pvpg\phpg\posx1500\posy2000\absw2000 ";
    let words = words(&format!(
        r"before\par {frame}frame{shape}\par\pard after\par"
    ));
    let inside = word(&words, "inside");
    assert!(close(inside.x, 4000.0), "{words:?}");
    assert!(inside.y > 3000.0 && inside.y < 3400.0, "{words:?}");
    let framed = word(&words, "frame");
    assert!(close(framed.x, 1500.0) && framed.y < 2400.0, "{words:?}");
}

#[test]
fn lists_have_labels_with_and_without_a_definition() {
    let list = r"{\*\listtable{\list{\listlevel\levelnfc4\levelstartat3{\leveltext\'02\'00);}{\levelnumbers\'01;}\fi-360\li720}\listid7}}{\*\listoverridetable{\listoverride\listid7\ls1}}";
    // The label that the program stored is not needed.
    let item = r"\pard{\listtext x\tab}\ls1\fi-360\li720 ";
    let own = words(&format!(r"{list}{item}one\par{item}two\par"));
    assert_eq!(own[0].text, "c)");
    assert!(close(own[0].x, LEFT + 360.0) && close(own[1].x, LEFT + 720.0));
    assert_eq!(own[2].text, "d)");

    let old = r"\pard\fi-360\li720{\*\pn\pnlvlbody\pndec\pnstart4{\pntxta .}}";
    let old = words(&format!(r"{old}one\par two\par\pard three\par"));
    let texts: Vec<_> = old.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(texts, ["4.", "one", "5.", "two", "three"]);
    // A program stored the label of the first paragraph only.
    let stored = r"\pard{\pntext 1.\tab}{\*\pn\pnlvlbody\pndec{\pntxta .}}one\par two\par";
    assert_eq!(text(stored), "1.\tone\n2.\ttwo");
}

#[test]
fn fields_and_equations_are_composed() {
    let list = r"{\field{\*\fldinst{\b FORMDROPDOWN}{\*\formfield{\fftype2\ffres1{\*\ffl red}{\*\ffl blue}}}}{\fldrslt old}}";
    assert_eq!(text(&format!("a {list} b")), "a blue b");
    let combined = r"{\field{\*\fldinst EQ \\o(\\s\\up 9(above),below)}{\fldrslt }}";
    let parts = words(combined);
    assert!(word(&parts, "above").y < word(&parts, "below").y);
    let fraction =
        r"{\mmath{\*\moMath{\mf{\mfPr{\mtype bar}}{\mnum{\mr up}}{\mden{\i{\mr low}}}}}}";
    let parts = words(fraction);
    assert!(word(&parts, "up").y < word(&parts, "low").y, "{parts:?}");
    // On the second page.
    let page = r"one\page{\field{\*\fldinst PAGE}{\fldrslt 7}}\par";
    let words = find_words(&pages(page));
    assert!(words.iter().any(|w| w.text == "2"), "{words:?}");
}

#[test]
fn notes_and_headers_are_on_the_page() {
    let body = r"{\header head\par}{\*\ftnsep\chftnsep}text{\super\chftn}{\footnote\pard\plain\chftn  remark}\par";
    let words = words(body);
    let y = |text| word(&words, text).y;
    assert!(y("head") > 720.0 && y("head") < TOP);
    assert!(y("remark") > 3500.0 && y("remark") < 4320.0);
    // The number is raised in the text.
    let mark = words
        .iter()
        .find(|word| word.text == "1" && word.y < 3000.0);
    let mark = mark.unwrap();
    assert!(close(mark.x, word(&words, "text").end) && mark.y < y("text"));
}

#[test]
fn paragraphs_of_different_notes_have_their_space_between_them() {
    let note = |text| format!(r"{{\super\chftn}}{{\footnote\pard\plain\sa200 {text}\par}}");
    let step = |between: &str| {
        let words = words(&format!(r"a{}{between}b{}\par", note("one"), note("two")));
        word(&words, "two").y - word(&words, "one").y
    };
    assert!(close(step(""), LINE + 200.0));
    assert!(close(step(r"\par "), LINE + 200.0));
}

#[test]
fn a_header_does_not_change_the_section() {
    let words = words(r"\sectd\cols2\colsx0{\header\sectd head\par}one\column two");
    assert!(close(word(&words, "two").x, LEFT + 2880.0), "{words:?}");
}

#[test]
fn the_first_line_is_indented_beside_an_object_too() {
    let object = r"{\shp{\*\shpinst\shpleft0\shptop0\shpright2000\shpbottom300\shpbxcolumn\shpbypara\shpwr2\shpwrk0{\sp{\sn shapeType}{\sv 1}}}}";
    let start = |indent: &str| word(&words(&format!("{indent} {object}text")), "text").x;
    assert!(start(r"\fi0") > LEFT + 1990.0);
    assert!(close(start(r"\fi400"), start(r"\fi0") + 400.0));
}

#[test]
fn shaded_paragraphs_leave_no_gap_between_them() {
    let bands = |space: &str| {
        let layout = pages(&format!(
            r"\pard\cbpat1\sa200 one\par \pard{space}\cbpat1 two\par"
        ));
        let red = Rgb(255, 0, 0);
        let items = layout.pages[0].items.iter();
        let mut bands: Vec<_> = items
            .filter_map(|item| match item {
                Item::Rect(area, color) if *color == red => Some([area.y, area.y + area.height]),
                _ => None,
            })
            .collect();
        bands.sort_by(|a, b| a[0].total_cmp(&b[0]));
        bands
    };
    let is_joined = |bands: &[[f32; 2]]| bands.windows(2).all(|pair| close(pair[0][1], pair[1][0]));
    assert!(is_joined(&bands("")));
    // Edges in different places keep the paragraphs apart.
    assert!(!is_joined(&bands(r"\li500")));
}

#[test]
fn what_is_left_out_is_reported() {
    let engine = Engine::builder().build();
    let input = document(r"a{\*\annotation a comment}{\pict\macpict 0102}");
    let options = ConvertOptions::new(Format::Pdf);
    let (_, report) = engine.convert(input.as_bytes(), &options).unwrap();
    let found = codes(report.diagnostics.iter());
    assert_eq!(found, ["rtf.comment", "rtf.image"]);
}

/// All letters in the order of the text, with the page of the first one.
fn letters(body: &str) -> (String, usize) {
    let words = words(body);
    let text = words.iter().map(|word| word.text.as_str()).collect();
    (text, words[0].page)
}

#[test]
fn a_paragraph_keeps_all_its_text_in_columns_of_different_widths() {
    // The right indent and the long words count in each column, and double
    // line spacing leaves its space out at the top.
    let text: Vec<_> = (0..70)
        .map(|i| match i % 9 {
            4 => format!("longerthanthecolumn{i}"),
            _ => format!("w{i}"),
        })
        .collect();
    for widths in [[1500, 4060], [4060, 1500]] {
        let body = format!(
            r"\cols2\colno1\colw{}\colsr200\colno2\colw{}\pard\ri500\sl480\slmult1 {}",
            widths[0],
            widths[1],
            text.join(" ")
        );
        assert_eq!(letters(&body).0, text.concat(), "{widths:?}");
    }
}

#[test]
fn paragraphs_that_stay_together_fit_the_column_they_move_to() {
    // Eight lines leave room for the second paragraph, but not for the third.
    let text = |from: usize, count: usize| {
        let words: Vec<_> = (from..from + count).map(|i| format!("w{i}")).collect();
        words.join(" ")
    };
    let body = format!(
        r"\cols2\colno1\colw4060\colsr200\colno2\colw1500 {}\par \pard\keepn {}\par \pard {}\par",
        text(10, 64),
        text(100, 9),
        text(200, 40)
    );
    let found = letters(&body).0;
    let all = [text(10, 64), text(100, 9), text(200, 40)].concat();
    assert_eq!(found, all.replace(' ', ""));
    let words = words(&body);
    assert!(words.iter().all(|word| word.end < RIGHT + 2.0), "{words:?}");
}

#[test]
fn an_object_higher_than_the_paper_hides_no_text() {
    let object = r"{\shp{\*\shpinst\shpleft0\shptop0\shpright2000\shpbottom12000\shpbxcolumn\shpbypara\shpwr1{\sp{\sn shapeType}{\sv 1}}}}";
    let words = words(&format!(r"{object}beside\par below"));
    assert!(close(word(&words, "beside").x, LEFT), "{words:?}");
    assert!(word(&words, "beside").y < TOP + LINE, "{words:?}");
    word(&words, "below");
    // Neither does one in a column that ends within a word.
    let body = r"\cols2\colno2\colw1329 {\shpgrp\shpbottom12384{}}\fs186 a(longerthanthecolumn";
    assert_eq!(letters(body).0, "a(longerthanthecolumn");
}

#[test]
fn a_hyphenated_word_wider_than_the_page_ends() {
    let word = "documentation";
    let found = letters(&format!(r"\hyphauto\lang1033\fs1000 {word}")).0;
    assert_eq!(found.replace('\u{ad}', ""), word);
}

#[test]
fn objects_stay_behind_when_the_document_starts_a_new_page() {
    let object = r"{\shp{\*\shpinst\shpleft0\shptop300\shpright5760\shpbottom2000\shpbxcolumn\shpbypara\shpwr1{\sp{\sn shapeType}{\sv 1}}}}";
    let words = words(&format!(
        r"{object}one\par \pagebb two\par \pard{object}three\par \pagebb \trowd\cellx3000\intbl four\cell\row"
    ));
    for (text, page) in [("two", 1), ("four", 2)] {
        let found = word(&words, text);
        assert!(found.page == page && found.y < TOP + LINE, "{words:?}");
    }
}
