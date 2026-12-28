//! Where content ends up on the page.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Docx, SECTION, Word, find_words, p, word, words};
use foliarch::layout::{FontLibrary, Item, Layout, layout_word};
use foliarch::word::Rgb;
use foliarch::{ConvertOptions, Engine, Format};
use foliarch_core::drawing::{Fill, Paint, PathCommand};

/// Left margin, and right edge and bottom of the text area.
const LEFT: f32 = 1440.0;
const RIGHT: f32 = 7200.0;
const BOTTOM: f32 = 4320.0;

fn lay_out(docx: &Docx) -> Vec<Word> {
    find_words(&pages(docx))
}

fn pages(docx: &Docx) -> Layout<'static> {
    static LIBRARY: LazyLock<FontLibrary> =
        LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
    let engine = Engine::builder().build();
    let (doc, _) = engine.read_word(&docx.build()).unwrap();
    layout_word(&doc, &LIBRARY, engine.limits()).unwrap().0
}

/// Settings of a document with the layout of a version of Word.
fn mode(version: u32) -> String {
    format!(
        r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{version}"/></w:compat>"#
    )
}

fn cell(props: &str, text: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
        p(props, text)
    )
}

fn table(rows: &str) -> String {
    let grid = r#"<w:gridCol w:w="2400"/>"#.repeat(2);
    format!("<w:tbl><w:tblPr/><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>")
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 2.0
}

#[test]
fn alignment_and_indents_position_lines() {
    let body = p("", "start")
        + &p(r#"<w:jc w:val="right"/>"#, "end")
        + &p(r#"<w:jc w:val="center"/>"#, "middle")
        + &p(r#"<w:ind w:left="600" w:hanging="200"/>"#, "hanging")
        + &p(r#"<w:jc w:val="both"/>"#, &words("j", 60));
    let words = lay_out(&Docx::new(body));
    assert!(close(word(&words, "start").x, LEFT));
    assert!(close(word(&words, "end").end, RIGHT));
    let middle = word(&words, "middle");
    assert!(close(middle.x - LEFT, RIGHT - middle.end));
    assert!(close(word(&words, "hanging").x, LEFT + 400.0));
    // The last word of a justified line reaches the margin.
    let first_line = word(&words, "j0").y;
    let last = words.iter().rfind(|w| w.y == first_line).unwrap();
    assert!(close(last.end, RIGHT));
}

#[test]
fn space_between_paragraphs_is_the_larger_one() {
    let spacing = |before, after| format!(r#"<w:spacing w:before="{before}" w:after="{after}"/>"#);
    let body = p(&spacing(0, 0), "a")
        + &p(&spacing(0, 300), "b")
        + &p(&spacing(200, 0), "c")
        + &p(&spacing(0, 0), "d");
    let words = lay_out(&Docx::new(body));
    let y = |text| word(&words, text).y;
    let line = y("b") - y("a");
    assert!(close(y("c") - y("b"), line + 300.0));
    assert!(close(y("d") - y("c"), line));
}

#[test]
fn table_headers_repeat_and_rows_stay_in_order() {
    let mut rows = format!(
        "<w:tr><w:trPr><w:tblHeader/></w:trPr>{}{}</w:tr>",
        cell("", "Name"),
        cell("", "Value")
    );
    for i in 0..40 {
        let (name, value) = (cell("", &format!("n{i}")), cell("", &format!("v{i}")));
        rows += &format!("<w:tr>{name}{value}</w:tr>");
    }
    let words = lay_out(&Docx::new(table(&rows)));
    let pages = words.last().unwrap().page + 1;
    assert!(pages > 1);
    let headers: Vec<_> = words.iter().filter(|w| w.text == "Name").collect();
    assert_eq!(headers.len(), pages);
    let position = |i| {
        let (name, value) = (
            word(&words, &format!("n{i}")),
            word(&words, &format!("v{i}")),
        );
        assert_eq!((name.page, name.y), (value.page, value.y));
        assert!(close(value.x - name.x, 2400.0));
        (name.page, name.y)
    };
    for i in 1..40 {
        assert!(position(i - 1) < position(i));
    }
}

#[test]
fn table_headers_higher_than_a_page_do_not_repeat() {
    let row = |header: &str, name: &str| {
        let height = r#"<w:trHeight w:val="1200" w:hRule="exact"/>"#;
        format!(
            "<w:tr><w:trPr>{height}{header}</w:trPr>{}</w:tr>",
            cell("", name)
        )
    };
    let rows = |headers: usize| -> Vec<_> {
        let names: Vec<_> = (0..headers).map(|i| format!("h{i}")).collect();
        let headers = names.iter().map(|name| row("<w:tblHeader/>", name));
        let rows = headers.chain(["a", "b"].map(|name| row("", name)));
        let body = p("", "above") + &table(&rows.collect::<String>());
        let words = lay_out(&Docx::new(body));
        words.into_iter().map(|w| (w.text, w.page)).collect()
    };
    let expect = |pages: &[(&str, usize)]| -> Vec<_> {
        let own = pages.iter().map(|(text, page)| (text.to_string(), *page));
        own.collect()
    };
    // Two rows fit on a page, and one fills less than half of it.
    let pages = [("above", 0), ("h0", 0), ("a", 0), ("h0", 1), ("b", 1)];
    assert_eq!(rows(1), expect(&pages));
    let pages = [
        ("above", 0),
        ("h0", 0),
        ("h1", 0),
        ("h2", 1),
        ("a", 1),
        ("b", 2),
    ];
    assert_eq!(rows(3), expect(&pages));
}

#[test]
fn a_decimal_tab_stop_aligns_numbers_in_cells_without_tab_characters() {
    let tabs = r#"<w:tabs><w:tab w:val="decimal" w:pos="1500"/></w:tabs>"#;
    let rows: String = ["1,234.5", "9.25", "77"]
        .map(|number| format!("<w:tr>{}{}</w:tr>", cell(tabs, number), cell("", "x")))
        .concat();
    let words = lay_out(&Docx::new(table(&rows)));
    // Digits have the same width, so positions follow from the digit count.
    let digit = {
        let number = word(&words, "77");
        (number.end - number.x) / 2.0
    };
    let stop = word(&words, "77").end;
    let after_stop = |text: &str| word(&words, text).end - stop;
    let point = after_stop("1,234.5") - digit;
    assert!(point > 0.0);
    assert!(close(after_stop("9.25"), point + 2.0 * digit));
}

#[test]
fn a_right_tab_stop_past_the_right_indent_keeps_its_place() {
    let numbers = |position: u32| {
        let props = format!(
            r#"<w:tabs><w:tab w:val="right" w:pos="{position}"/></w:tabs><w:ind w:right="1000"/>"#
        );
        let line = |text: &str| format!("<w:r><w:t>{text}</w:t><w:tab/><w:t>12</w:t></w:r>");
        let body = format!("<w:p><w:pPr>{props}</w:pPr>{}</w:p>", line("entry"));
        let mode = mode(15);
        word(&lay_out(&Docx::new(body).part("settings", mode)), "12").end
    };
    assert!(close(numbers(5700), LEFT + 5700.0));
    // One in the margin of the page counts as the right indent.
    assert!(close(numbers(6000), RIGHT - 1000.0));
}

#[test]
fn tabs_reach_edges_of_the_column_without_tab_stops() {
    let tab = |align: &str, relative: &str, text: &str| {
        format!(
            r#"<w:r><w:ptab w:relativeTo="{relative}" w:alignment="{align}" w:leader="none"/><w:t>{text}</w:t></w:r>"#
        )
    };
    let line = |relative: &str, prefix: &str| {
        let tabs = tab("center", relative, &format!("{prefix}middle"))
            + &tab("right", relative, &format!("{prefix}end"));
        // The tab stop has no effect on these tabs.
        let props = r#"<w:tabs><w:tab w:val="left" w:pos="2000"/></w:tabs><w:ind w:right="1000"/>"#;
        format!("<w:p><w:pPr>{props}</w:pPr><w:r><w:t>{prefix}start</w:t></w:r>{tabs}</w:p>")
    };
    let words = lay_out(&Docx::new(line("margin", "m") + &line("indent", "i")));
    for (prefix, right) in [("m", RIGHT), ("i", RIGHT - 1000.0)] {
        let [start, middle, end] =
            ["start", "middle", "end"].map(|name| word(&words, &format!("{prefix}{name}")));
        assert!(close(start.x, LEFT));
        assert!(close(middle.x + middle.end, LEFT + right), "{middle:?}");
        assert!(close(end.end, right), "{end:?}");
        assert!(start.y == middle.y && middle.y == end.y);
    }
}

#[test]
fn links_look_like_text_in_a_table_of_contents() {
    let styles = r#"<w:style w:type="character" w:styleId="Hyperlink"><w:rPr><w:color w:val="0000FF"/></w:rPr></w:style>"#;
    let field = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let link = |text: &str| {
        format!(
            r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>{text}</w:t></w:r></w:hyperlink></w:p>"#
        )
    };
    let start = format!(
        r#"<w:p>{}<w:r><w:instrText> TOC \h </w:instrText></w:r>{}</w:p>"#,
        field("begin"),
        field("separate")
    );
    let end = format!("<w:p>{}</w:p>", field("end"));
    let body = start + &link("inside") + &end + &link("outside");
    let layout = pages(&Docx::new(body).part("styles", styles));
    let runs = layout.pages[0].items.iter().filter_map(|item| match item {
        Item::Text(run) => Some((run.text.as_ref(), run.color)),
        _ => None,
    });
    let expected = [("inside", Rgb(0, 0, 0)), ("outside", Rgb(0, 0, 255))];
    assert_eq!(runs.collect::<Vec<_>>(), expected);
}

#[test]
fn a_document_grid_spaces_lines_unless_a_paragraph_opts_out() {
    let single = r#"<w:spacing w:before="0" w:after="0"/>"#;
    let off = format!(r#"<w:snapToGrid w:val="0"/>{single}"#);
    let large = r#"<w:r><w:rPr><w:sz w:val="60"/></w:rPr><w:t>large</w:t></w:r>"#;
    let body = p(&off, "four")
        + &p(&off, "five")
        + &p(single, "one")
        + &p(single, "two")
        + &format!("<w:p><w:pPr>{single}</w:pPr>{large}</w:p>")
        + &p(single, "three");
    let lines = |grid: &str| {
        let mut docx = Docx::new(body.clone());
        docx.section = format!(r#"{SECTION}<w:docGrid {grid} w:linePitch="400"/>"#);
        let words = lay_out(&docx);
        move |text| word(&words, text).y
    };
    let y = lines(r#"w:type="lines""#);
    assert!(close(y("two") - y("one"), 400.0));
    // Text of 30 points does not fit into one grid line of 20.
    assert!(close(y("three") - y("two"), 1200.0));
    let natural = y("five") - y("four");
    assert!(natural < 300.0);
    // Without a type, the pitch means nothing.
    let y = lines("");
    assert!(close(y("two") - y("one"), natural));
}

#[test]
fn a_line_can_break_between_a_quotation_mark_and_a_bracket() {
    let (quoted, bracket) = (
        format!("{}\"", "a".repeat(10)),
        format!("({}", "b".repeat(20)),
    );
    let text = format!("start {quoted} {bracket}");
    let words = lay_out(&Docx::new(p(r#"<w:ind w:right="2700"/>"#, &text)));
    assert_eq!(word(&words, "start").y, word(&words, &quoted).y);
    assert!(word(&words, &bracket).y > word(&words, &quoted).y);
}

#[test]
fn words_stay_whole_unless_the_paragraph_divides_them() {
    for (letters, length) in [
        (["가", "나", "다", "라", "마"], 8),
        (["a", "b", "c", "d", "e"], 15),
    ] {
        let text = letters.map(|letter| letter.repeat(length)).join(" ");
        let lines = |props: &str| {
            let words = lay_out(&Docx::new(p(props, &text)));
            words.into_iter().map(|w| w.text).collect::<Vec<_>>()
        };
        assert_eq!(lines("").join(" "), text);
        // A divided word is found as two.
        assert!(lines(r#"<w:wordWrap w:val="0"/>"#).len() > 5);
    }
}

/// A paragraph whose characters are 12 points wide, so that 24 fill a line.
fn east_asian(props: &str, language: &str, text: &str) -> String {
    let run = format!(r#"<w:rPr><w:sz w:val="24"/><w:lang w:eastAsia="{language}"/></w:rPr>"#);
    format!("<w:p><w:pPr>{props}</w:pPr><w:r>{run}<w:t>{text}</w:t></w:r></w:p>")
}

#[test]
fn punctuation_hangs_past_the_end_of_a_line_unless_turned_off() {
    let text = "\u{4E00}".repeat(24) + "\u{3002}" + &"\u{4E01}".repeat(3);
    let first_line = |body: String| {
        let words = lay_out(&Docx::new(body));
        (words[0].text.chars().count(), words[0].end)
    };
    let (count, end) = first_line(east_asian("", "ja-JP", &text));
    assert_eq!(count, 25);
    assert!(close(end, RIGHT + 240.0));
    // The sign must not start a line, so it takes a character along.
    let off = r#"<w:overflowPunct w:val="0"/>"#;
    let (count, end) = first_line(east_asian(off, "ja-JP", &text));
    assert_eq!(count, 23);
    assert!(close(end, RIGHT - 240.0));
}

#[test]
fn letters_with_space_between_them_are_not_joined() {
    let glyphs = |font: &str, props: &str| {
        let body = format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{font}"/>{props}</w:rPr><w:t>fi</w:t></w:r></w:p>"#
        );
        let layout = pages(&Docx::new(body));
        let runs = layout.pages[0].items.iter().filter_map(|item| match item {
            Item::Text(run) => Some(run.glyphs.len()),
            _ => None,
        });
        runs.sum::<usize>()
    };
    // Fonts of Linux, Windows and macOS that join these letters.
    let mut fonts = ["DejaVu Sans", "Calibri", "Cambria", "Helvetica"].into_iter();
    let font = fonts.find(|font| glyphs(font, "") == 1).unwrap();
    assert_eq!(glyphs(font, r#"<w:spacing w:val="20"/>"#), 2);
}

#[test]
fn justified_lines_grow_between_east_asian_characters_except_korean() {
    let text = "\u{4E00}".repeat(24) + "\u{3002}" + &"\u{4E01}".repeat(3);
    let ends = |align: &str, language: &str| {
        let props = format!(r#"<w:overflowPunct w:val="0"/><w:jc w:val="{align}"/>"#);
        let words = lay_out(&Docx::new(east_asian(&props, language, &text)));
        // Characters with space between them still form one run.
        let line = |y: f32| words.iter().rfind(|w| w.y == y).map(|w| w.end);
        let (first, last) = (words[0].y, words.last().map(|w| w.y));
        [line(first), last.and_then(line)].map(|end| end.unwrap_or_default())
    };
    let natural_end = LEFT + 5.0 * 240.0;
    let [first, last] = ends("both", "ja-JP");
    assert!(close(first, RIGHT) && close(last, natural_end));
    let [first, last] = ends("distribute", "ja-JP");
    assert!(close(first, RIGHT) && close(last, RIGHT));
    let [first, _] = ends("both", "ko-KR");
    assert!(close(first, ends("left", "ko-KR")[0]) && first < RIGHT - 200.0);
}

#[test]
fn space_separates_east_asian_characters_from_letters_and_digits() {
    let width = |props: &str| {
        let words = lay_out(&Docx::new(east_asian(props, "ja-JP", "一a一1")));
        words[words.len() - 1].end - words[0].x
    };
    // Around the letter and before the digit, but not at the end.
    let (letters, digits) = (
        r#"<w:autoSpaceDE w:val="0"/>"#,
        r#"<w:autoSpaceDN w:val="0"/>"#,
    );
    let none = width(&format!("{letters}{digits}"));
    assert!(close(width(""), none + 3.0 * 48.0));
    assert!(close(width(letters), none + 48.0));
    assert!(close(width(digits), none + 2.0 * 48.0));
}

#[test]
fn a_character_grid_adds_its_space_to_east_asian_characters() {
    let width = |kind: &str, text: &str| {
        let mut docx = Docx::new(east_asian("", "ja-JP", text));
        docx.section +=
            &format!(r#"<w:docGrid w:type="{kind}" w:linePitch="360" w:charSpace="2048"/>"#);
        let words = lay_out(&docx);
        words[words.len() - 1].end - words[0].x
    };
    let text = "一一一一";
    assert!(close(width("lines", text), 4.0 * 240.0));
    assert!(close(width("linesAndChars", text), 4.0 * 250.0));
    // A cell has the size of ordinary text, 11 points, and the space, so a
    // character of 12 points takes two.
    assert!(close(width("snapToChars", text), 8.0 * 230.0));
    assert!(close(width("lines", "abc"), width("linesAndChars", "abc")));
}

#[test]
fn vertical_lines_start_at_the_top_right() {
    let mut docx = Docx::new(east_asian("", "ja-JP", "縦ab") + &p("", "next"));
    docx.section += r#"<w:textDirection w:val="tbRl"/>"#;
    let layout = pages(&docx);
    let [Item::Group(group)] = &layout.pages[0].items[..] else {
        panic!("one turned group");
    };
    let [a, b, c, d, e, f] = group.transform;
    let runs: Vec<_> = group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text(run) => Some((
                run.upright,
                a * run.x + c * run.y + e,
                b * run.x + d * run.y + f,
            )),
            _ => None,
        })
        .collect();
    let [
        (true, x, y),
        (false, letters_x, letters_y),
        (false, next_x, next_y),
    ] = runs[..]
    else {
        panic!("{runs:?}");
    };
    assert!(x < RIGHT && x > RIGHT - 480.0 && close(y, 1440.0));
    // Letters follow below in the same line, the next paragraph at the left.
    assert!((letters_x - x).abs() < 100.0 && letters_y >= 1440.0 + 240.0);
    assert!(next_x < x - 200.0 && close(next_y, 1440.0));
}

#[test]
fn footnotes_are_below_the_text_of_the_page_that_refers_to_them() {
    let reference = r#"<w:p><w:r><w:t xml:space="preserve">referring </w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#;
    let body = p("", "first") + &p("<w:pageBreakBefore/>", "second") + reference;
    let note = format!(r#"<w:footnote w:id="2">{}</w:footnote>"#, p("", "remark"));
    let words = lay_out(&Docx::new(body).part("footnotes", note));
    let (text, note) = (word(&words, "referring"), word(&words, "remark"));
    assert_eq!((text.page, note.page), (1, 1));
    assert!(note.y > text.y + 500.0 && note.y < BOTTOM);
}

#[test]
fn a_word_can_be_divided_in_a_line_from_right_to_left() {
    // A bracket at the start of a line stands behind the hyphen at its end.
    let text = "(internationalization (characteristically (extraordinary ".repeat(8);
    let settings = "<w:autoHyphenation/>";
    let docx = Docx::new(p("<w:bidi/>", &text)).part("settings", settings);
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf);
    assert!(engine.convert(&docx.build(), &options).is_ok());
    assert!(
        lay_out(&docx)
            .iter()
            .any(|word| word.text.contains('\u{AD}'))
    );
}

#[test]
fn long_footnotes_follow_each_other() {
    let reference = |id: u32| {
        format!(
            r#"<w:p><w:r><w:t>t{id}</w:t></w:r><w:r><w:footnoteReference w:id="{id}"/></w:r></w:p>"#
        )
    };
    let note = |id: u32| {
        let text = p("", &words(["a", "b"][id as usize - 1], 2500));
        format!(r#"<w:footnote w:id="{id}">{text}</w:footnote>"#)
    };
    let docx = Docx::new(reference(1) + &reference(2)).part("footnotes", note(1) + &note(2));
    let found = lay_out(&docx);
    let notes = found.iter().filter(|w| w.y < BOTTOM);
    let notes = notes.map(|w| w.text.as_str());
    let notes: Vec<_> = notes.filter(|w| w.starts_with(['a', 'b'])).collect();
    let expected = words("a", 2500) + " " + &words("b", 2500);
    assert_eq!(notes.join(" "), expected);
}

#[test]
fn notes_of_a_high_row_and_of_what_floats_are_all_shown() {
    let refers = |props: &str, id: usize| {
        format!(
            r#"<w:p><w:pPr>{props}</w:pPr><w:r><w:t>t{id}</w:t></w:r><w:r><w:footnoteReference w:id="{id}"/></w:r></w:p>"#
        )
    };
    let table = |props: &str, content: &str| {
        format!(
            r#"<w:tbl><w:tblPr>{props}</w:tblPr><w:tblGrid><w:gridCol w:w="2400"/></w:tblGrid><w:tr><w:tc><w:tcPr/>{content}</w:tc></w:tr></w:tbl>"#
        )
    };
    let rows: String = (0..30).map(|id| refers("", id)).collect();
    let floats =
        r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="100" w:tblpY="100"/>"#;
    let frame = r#"<w:framePr w:w="2000" w:wrap="around" w:vAnchor="text" w:hAnchor="page" w:x="5000" w:y="200"/>"#;
    let body = table("", &rows) + &p("", "between") + &table(floats, &refers("", 30));
    let body = body + &p("", "anchor") + &refers(frame, 31) + &p("", "end");
    let notes: String = (0..32)
        .map(|id| {
            let text = p("", &format!("n{id}"));
            format!(r#"<w:footnote w:id="{id}">{text}</w:footnote>"#)
        })
        .collect();
    let found = lay_out(&Docx::new(body).part("footnotes", notes));
    for id in 0..32 {
        let note = word(&found, &format!("n{id}"));
        assert!(note.y < BOTTOM + 20.0, "{note:?}");
    }
}

#[test]
fn footnotes_can_be_numbered_anew_on_every_page() {
    let rules =
        r#"<w:footnotePr><w:numStart w:val="4"/><w:numRestart w:val="eachPage"/></w:footnotePr>"#;
    let reference = |id: u32, text: &str| {
        format!(r#"<w:r><w:t>{text}</w:t></w:r><w:r><w:footnoteReference w:id="{id}"/></w:r>"#)
    };
    let body = format!(
        "<w:p>{}{}</w:p><w:p><w:pPr><w:pageBreakBefore/></w:pPr>{}</w:p>",
        reference(1, "a"),
        reference(2, "b"),
        reference(3, "c")
    );
    let notes: String = (1..=3)
        .map(|id| {
            format!(r#"<w:footnote w:id="{id}"><w:p><w:r><w:footnoteRef/><w:t>n{id}</w:t></w:r></w:p></w:footnote>"#)
        })
        .collect();
    let mut docx = Docx::new(body).part("footnotes", notes);
    docx.section.insert_str(0, rules);
    let found = lay_out(&docx);
    let texts: Vec<_> = found.iter().map(|w| (w.page, w.text.as_str())).collect();
    for expected in [(0, "a4b5"), (0, "4n1"), (0, "5n2"), (1, "c4"), (1, "4n3")] {
        assert!(texts.contains(&expected), "{texts:?}");
    }
}

#[test]
fn columns_fill_from_left_to_right() {
    let mut docx = Docx::new(p("", &words("c", 400)));
    docx.section = format!(r#"{SECTION}<w:cols w:num="2" w:space="760"/>"#);
    let words = lay_out(&docx);
    // Column width: (5760 - 760) / 2.
    let second = LEFT + 2500.0 + 760.0;
    let first_page: Vec<_> = words.iter().filter(|w| w.page == 0).collect();
    let split = first_page.iter().position(|w| w.x >= second - 1.0).unwrap();
    let (left, right) = first_page.split_at(split);
    assert!(left.iter().all(|w| w.end <= LEFT + 2502.0));
    assert!(right.iter().all(|w| w.x >= second - 1.0));
    assert_eq!(left[0].y, right[0].y);
}

/// A rectangle of 2000 by 1500 twips at the left margin.
fn anchored_shape() -> String {
    anchored(0, r#"<wp:wrapSquare wrapText="bothSides"/>"#)
}

/// The same `x` twips from the left margin, with other rules for the text.
fn anchored(x: i32, wrap: &str) -> String {
    let x = x * 635;
    format!(
        r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" behindDoc="0" relativeHeight="1"><wp:positionH relativeFrom="margin"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1270000" cy="952500"/>{wrap}<wp:docPr id="1" name="s"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:spPr><a:prstGeom prst="rect"/><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
    )
}

#[test]
fn text_flows_around_a_floating_shape() {
    let text = words("f", 200);
    let body = format!(
        "<w:p>{}<w:r><w:t>{text}</w:t></w:r></w:p>",
        anchored_shape()
    );
    let words = lay_out(&Docx::new(body));
    let top = words[0].y;
    let (beside, below): (Vec<_>, Vec<_>) = words
        .iter()
        .filter(|w| w.page == 0)
        .partition(|w| w.x >= LEFT + 1999.0 || w.y < top + 1200.0);
    assert!(beside.iter().all(|w| w.x >= LEFT + 1999.0));
    assert!(below.iter().any(|w| close(w.x, LEFT)));
    assert!(below.iter().all(|w| w.y > top + 1200.0));
}

#[test]
fn text_goes_on_in_linked_text_boxes() {
    let shape = |x: i32, content: &str| {
        let body = format!("</wps:spPr>{content}<wps:bodyPr/>");
        anchored(x, "<wp:wrapNone/>").replace("</wps:spPr><wps:bodyPr/>", &body)
    };
    let names: Vec<_> = (0..12).map(|i| format!("t{i}")).collect();
    let paragraphs: String = names.iter().map(|name| p("", name)).collect();
    // The second box comes first in the file.
    let body = format!(
        "<w:p>{}{}</w:p>",
        shape(3000, r#"<wps:linkedTxbx id="5" seq="1"/>"#),
        shape(
            0,
            &format!(r#"<wps:txbx id="5"><w:txbxContent>{paragraphs}</w:txbxContent></wps:txbx>"#)
        ),
    );
    let words = lay_out(&Docx::new(body));
    let (first, second): (Vec<_>, Vec<_>) = words.iter().partition(|w| w.x < LEFT + 2000.0);
    let text = |words: &[&Word]| words.iter().map(|w| w.text.clone()).collect::<Vec<_>>();
    assert!(!first.is_empty() && !second.is_empty());
    assert_eq!([text(&first), text(&second)].concat(), names);
    assert!(close(first[0].y, second[0].y));
    // The first box is 1500 twips high.
    assert!(first.iter().all(|w| w.y < first[0].y + 1500.0));
}

#[test]
fn a_shadow_lies_behind_its_object() {
    let shadow = r#"<a:effectLst><a:outerShdw dist="63500" dir="0"><a:srgbClr val="0000FF"><a:alpha val="50000"/></a:srgbClr></a:outerShdw></a:effectLst></wps:spPr>"#;
    let shape = anchored_shape().replace("</wps:spPr>", shadow);
    let layout = pages(&Docx::new(format!("<w:p>{shape}</w:p>")));
    let mut found = Vec::new();
    collect_fills(&layout.pages[0].items, [0.0; 2], 1.0, &mut found);
    let [(shadow, blue, 0.5), (object, green, 1.0)] = found[..] else {
        panic!("{found:?}");
    };
    assert_eq!((blue, green), (Rgb(0, 0, 255), Rgb(0, 255, 0)));
    // Five points to the right.
    assert!(close(shadow[0], object[0] + 100.0) && close(shadow[1], object[1]));
}

/// Position, colour and opacity of the filled paths, in drawing order.
fn collect_fills(items: &[Item], at: [f32; 2], opacity: f32, out: &mut Vec<([f32; 2], Rgb, f32)>) {
    for item in items {
        match item {
            Item::Path(area, outline) => {
                let color = outline.fill.as_ref().and_then(|fill| fill.paint_color());
                out.extend(color.map(|color| ([at[0] + area.x, at[1] + area.y], color, opacity)));
            }
            Item::Group(group) => {
                let [_, _, _, _, x, y] = group.transform;
                let at = [at[0] + x, at[1] + y];
                collect_fills(&group.items, at, opacity * group.opacity, out);
            }
            _ => {}
        }
    }
}

/// The points of the letters of a text with a warp in a shape of 2000 by 1500
/// twips, from the top left corner of the shape, and their fill.
fn bent(warp: &str, text: &str) -> (Vec<[f32; 2]>, Fill) {
    let effects = r#"<w14:textFill><w14:solidFill><w14:srgbClr w14:val="102030"><w14:alpha w14:val="25000"/></w14:srgbClr></w14:solidFill></w14:textFill>"#;
    let content = format!(
        r#"<wps:txbx><w:txbxContent><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:sz w:val="40"/>{effects}</w:rPr><w:t>{text}</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr><a:prstTxWarp prst="{warp}"/></wps:bodyPr>"#
    );
    let shape = anchored(0, "<wp:wrapNone/>")
        .replace(
            r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>"#,
            "",
        )
        .replace("<wps:bodyPr/>", &content);
    let layout = pages(&Docx::new(format!("<w:p>{shape}</w:p>")));
    assert!(find_words(&layout).is_empty());
    let mut found = layout.pages[0].items.iter().filter_map(|item| match item {
        Item::Path(area, outline) => Some((area, outline)),
        _ => None,
    });
    let (area, outline) = found.next().unwrap();
    assert!(found.next().is_none() && close(area.x, LEFT));
    let points = outline.path.iter().filter_map(|step| match step {
        PathCommand::Move([x, y]) | PathCommand::Line([x, y]) => {
            Some([x * area.width, y * area.height])
        }
        _ => None,
    });
    (points.collect(), outline.fill.clone().unwrap())
}

#[test]
fn transparent_letters_show_what_is_behind_them() {
    let run = r#"<w:r><w:rPr><w:color w:val="FF0000"/><w14:textFill><w14:solidFill><w14:srgbClr w14:val="0000FF"><w14:alpha w14:val="70000"/></w14:srgbClr></w14:solidFill></w14:textFill></w:rPr><w:t>faint</w:t></w:r>"#;
    let layout = pages(&Docx::new(format!("<w:p>{run}</w:p>")));
    let mut groups = layout.pages[0].items.iter().filter_map(|item| match item {
        Item::Group(group) => Some(group),
        _ => None,
    });
    let group = groups.next().unwrap();
    assert!((group.opacity - 0.3).abs() < 0.01);
    assert!(
        matches!(&group.items[..], [Item::Text(run)] if run.color == Rgb(0, 0, 255) && &*run.text == "faint")
    );
}

#[test]
fn text_bends_to_its_outlines() {
    let highest = |points: &[[f32; 2]], from: f32, to: f32| {
        let inside = points.iter().filter(|p| p[0] >= from && p[0] <= to);
        inside.fold(f32::MAX, |least, point| least.min(point[1]))
    };
    // The upper edge rises from the middle of the side to the top.
    let (points, fill) = bent("textTriangle", "HHHHH");
    assert!((highest(&points, 0.0, 20.0) - 750.0).abs() < 20.0);
    assert!(highest(&points, 800.0, 1200.0) < 150.0);
    assert!((highest(&points, 1980.0, 2000.0) - 750.0).abs() < 20.0);
    let ends = |axis: usize| {
        let values = points.iter().map(|point| point[axis]);
        values.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)))
    };
    assert!(close(ends(0).0, 0.0) && close(ends(0).1, 2000.0));
    assert!(close(ends(1).1, 1500.0));
    // Word counts transparency.
    assert_eq!(fill.paint, Paint::Solid(Rgb(0x10, 0x20, 0x30)));
    assert!((fill.opacity - 0.75).abs() < 0.01);

    // Text on a curve keeps its size and lies around the middle of the curve.
    let (points, _) = bent("textArchUp", "H");
    let sides = points.iter().map(|point| (point[0] - 1000.0).abs());
    assert!(sides.fold(0.0, f32::max) < 200.0);
    let top = highest(&points, 0.0, 2000.0);
    assert!((-160.0..-100.0).contains(&top), "{top}");
}

#[test]
fn automatic_text_stands_out_from_the_fill_behind_it() {
    let colors = |fill: &str| -> Vec<Rgb> {
        let text = "<wps:txbx><w:txbxContent><w:p><w:r><w:t>text</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/>";
        let shape = anchored_shape()
            .replace(
                r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>"#,
                fill,
            )
            .replace("<wps:bodyPr/>", text);
        let layout = pages(&Docx::new(format!("<w:p>{shape}</w:p>")));
        let runs = layout.pages[0].items.iter().filter_map(|item| match item {
            Item::Text(run) => Some(run.color),
            _ => None,
        });
        runs.collect()
    };
    let solid = |alpha: u32| {
        format!(
            r#"<a:solidFill><a:srgbClr val="000080"><a:alpha val="{alpha}"/></a:srgbClr></a:solidFill>"#
        )
    };
    let gradient = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="000000"/></a:gs><a:gs pos="100000"><a:srgbClr val="FFFFC0"/></a:gs></a:gsLst></a:gradFill>"#;
    let (black, white) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
    assert_eq!(colors(&solid(100_000)), [white]);
    assert_eq!(colors(&solid(20_000)), [black]);
    assert_eq!(colors(gradient), [white]);
    assert_eq!(colors(&gradient.replace("000000", "FFFF00")), [black]);
}

#[test]
fn fonts_inside_a_document_are_used_unless_they_are_damaged() {
    let text = |font: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/></w:rPr><w:t>illicit</w:t></w:r></w:p>"#
        )
    };
    let installed = pages(&Docx::new(text("Liberation Mono")));
    let mut fonts = installed.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text(run) => Some(installed.fonts.get(run.font)),
            _ => None,
        });
    let font = fonts.next().unwrap();
    let mut data = (**font.face.data()).as_ref().to_vec();
    // The key counts from its last byte.
    let key = "{0F0E0D0C-0B0A-0908-0706-050403020100}";
    for (index, byte) in data.iter_mut().take(32).enumerate() {
        *byte ^= (index % 16) as u8;
    }
    let convert = |data: &[u8]| {
        let table = format!(
            r#"<w:font w:name="Private"><w:embedRegular r:id="f" w:fontKey="{key}"/></w:font>"#
        );
        let relationships = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="f" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/font" Target="fonts/f.odttf"/></Relationships>"#;
        let docx = Docx::new(text("Private"))
            .part("fontTable", table)
            .file("word/_rels/fontTable.xml.rels", relationships)
            .file("word/fonts/f.odttf", data);
        let pdf = ConvertOptions::new(Format::Pdf);
        let (_, report) = Engine::builder()
            .build()
            .convert(&docx.build(), &pdf)
            .unwrap();
        let own = report.diagnostics.iter();
        let own = own.filter(|d| d.message.contains("Private"));
        let codes: Vec<_> = own.map(|d| d.code).collect();
        (find_words(&pages(&docx))[0].end, codes)
    };
    let expected = find_words(&installed)[0].end;
    let (end, codes) = convert(&data);
    assert!(close(end, expected) && codes.is_empty(), "{codes:?}");

    // A substitute with narrow letters takes its place.
    let half = data.len() / 2;
    let (end, codes) = convert(&data[..half]);
    assert!(end < expected - 100.0);
    assert_eq!(codes, ["font.embedded", "font.substitution"]);
}

#[test]
fn diagrams_whose_stored_drawing_is_empty_are_reported() {
    let convert = |shapes: &str| {
        let diagram = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
        let body = format!(
            r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData uri="{diagram}"><d:relIds xmlns:d="{diagram}" r:dm="data.xml"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        );
        let data = format!(
            r#"<d:dataModel xmlns:d="{diagram}"><d:extLst><x:dataModelExt xmlns:x="x" relId="drawing.xml"/></d:extLst></d:dataModel>"#
        );
        let drawing = format!(
            r#"<x:drawing xmlns:x="x" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><x:spTree><x:grpSpPr/>{shapes}</x:spTree></x:drawing>"#
        );
        let docx = Docx::new(body)
            .target("diagramData", "word/data.xml", data)
            .target("diagramDrawing", "word/drawing.xml", drawing);
        let engine = Engine::builder().build();
        let (_, diagnostics) = engine.read_word(&docx.build()).unwrap();
        diagnostics.iter().map(|d| d.code).collect::<Vec<_>>()
    };
    let shape = r#"<x:sp><x:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"/></x:spPr></x:sp>"#;
    assert_eq!(convert(""), ["docx.diagram"]);
    assert!(convert(shape).is_empty());
}

#[test]
fn page_numbers_have_the_format_of_their_field() {
    let field = |code: &str| {
        format!(r#"<w:fldSimple w:instr="{code}"><w:r><w:t>stored</w:t></w:r></w:fldSimple>"#)
    };
    let line = format!(
        r#"<w:p>{}<w:r><w:t xml:space="preserve"> </w:t></w:r>{}</w:p>"#,
        field(r"PAGE \* ROMAN"),
        field(r"NUMPAGES \* alphabetic")
    );
    let found = lay_out(&Docx::new(
        p("", "first") + &p("<w:pageBreakBefore/>", "") + &line,
    ));
    let texts: Vec<_> = found.iter().map(|w| w.text.as_str()).collect();
    assert_eq!(texts, ["first", "II", "b"]);
}

#[test]
fn a_page_number_is_that_of_the_page_with_its_line() {
    let field = r#"<w:fldSimple w:instr="PAGE"><w:r><w:t>9</w:t></w:r></w:fldSimple>"#;
    let after = |start: &str| {
        let line = format!("<w:p>{start}{field}</w:p>");
        let found = lay_out(&Docx::new(p("", "first") + &line));
        assert!(found[1].page == 1, "{found:?}");
        found[1].text.clone()
    };
    assert_eq!(after("<w:pPr><w:pageBreakBefore/></w:pPr>"), "2");
    assert_eq!(after(r#"<w:r><w:br w:type="page"/></w:r>"#), "2");
    // Without a break, where the page is full.
    let line = format!("<w:p>{field}</w:p>");
    let found = lay_out(&Docx::new(line.repeat(60)));
    assert!(found.last().unwrap().page > 0);
    for word in found {
        assert_eq!(word.text, (word.page + 1).to_string());
    }
}

#[test]
fn a_line_continues_on_the_other_side_of_an_object() {
    let text = words("s", 200);
    let lines = |side: &str| {
        let wrap = format!(r#"<wp:wrapSquare wrapText="{side}"/>"#);
        let shape = anchored(1800, &wrap);
        let body = format!("<w:p>{shape}<w:r><w:t>{text}</w:t></w:r></w:p>");
        let words = lay_out(&Docx::new(body));
        // Words before and after the object in the first line.
        let line = words.iter().filter(|w| w.page == 0 && w.y == words[0].y);
        let (left, right): (Vec<_>, Vec<_>) = line.cloned().partition(|w| w.x < LEFT + 1800.0);
        assert!(left.iter().all(|w| w.end <= LEFT + 1801.0));
        assert!(right.iter().all(|w| w.x >= LEFT + 3799.0));
        (left, right)
    };
    let (left, right) = lines("bothSides");
    let texts: Vec<_> = left.iter().chain(&right).map(|w| w.text.clone()).collect();
    assert!(!left.is_empty() && !right.is_empty());
    assert_eq!(texts.join(" "), words("s", texts.len()));
    let (left, right) = lines("left");
    assert!(!left.is_empty() && right.is_empty());
    // The object is wider than 1.5 cm, so the smaller side stays empty.
    let (left, right) = lines("largest");
    assert!(left.is_empty() && !right.is_empty());
}

#[test]
fn a_justified_word_too_wide_for_one_side_of_an_object_goes_to_the_other() {
    let shape = anchored(1000, r#"<wp:wrapSquare wrapText="bothSides"/>"#);
    let props = r#"<w:pPr><w:jc w:val="both"/></w:pPr>"#;
    let body = format!("<w:p>{props}{shape}<w:r><w:t>mmmmmmmmm and more</w:t></w:r></w:p>");
    let words = lay_out(&Docx::new(body).part("settings", mode(15)));
    assert!(word(&words, "mmmmmmmmm").x >= LEFT + 2999.0);
}

#[test]
fn a_tab_crosses_an_object() {
    let shape = anchored(1000, r#"<wp:wrapSquare wrapText="bothSides"/>"#);
    let line = |position: u32| {
        let tabs = format!(r#"<w:tabs><w:tab w:val="left" w:pos="{position}"/></w:tabs>"#);
        let body = format!(
            "<w:p><w:pPr>{tabs}</w:pPr>{shape}<w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r></w:p>"
        );
        let words = lay_out(&Docx::new(body));
        let (a, b) = (word(&words, "a"), word(&words, "b"));
        assert!(close(a.x, LEFT) && a.y == b.y, "{a:?} {b:?}");
        b.x
    };
    // The object ends at 3000.
    assert!(close(line(4000), LEFT + 4000.0));
}

#[test]
fn a_tab_stop_at_the_edge_of_the_column_ends_the_line() {
    let tabs = r#"<w:pPr><w:tabs><w:tab w:val="left" w:pos="5760"/></w:tabs></w:pPr>"#;
    let body = format!("<w:p>{tabs}<w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r></w:p>");
    let mode = mode(15);
    let words = lay_out(&Docx::new(body).part("settings", mode));
    let (a, b) = (word(&words, "a"), word(&words, "b"));
    assert!(close(b.x, LEFT) && b.y > a.y, "{a:?} {b:?}");
}

#[test]
fn text_follows_the_outline_of_an_object() {
    // A triangle with a right angle at the top left.
    let points = [(0, 0), (21600, 0), (0, 21600), (0, 0)];
    let points = points.map(|(x, y)| format!(r#"<wp:lineTo x="{x}" y="{y}"/>"#));
    let wrap = format!(
        r#"<wp:wrapTight wrapText="bothSides"><wp:wrapPolygon>{}</wp:wrapPolygon></wp:wrapTight>"#,
        points.concat()
    );
    let shape = anchored(0, &wrap);
    let body = format!(
        "<w:p>{shape}<w:r><w:t>{}</w:t></w:r></w:p>",
        words("t", 200)
    );
    let words = lay_out(&Docx::new(body));
    let mut starts: Vec<_> = words
        .chunk_by(|a, b| (a.page, a.y) == (b.page, b.y))
        .map(|line| line[0].x - LEFT)
        .collect();
    starts.truncate(5);
    assert!(close(starts[0], 2000.0));
    for pair in starts.windows(2) {
        // Each line starts where the slope of 4 to 3 meets its top.
        assert!(pair[1] < pair[0] - 250.0, "{starts:?}");
    }
}

#[test]
fn a_clearing_break_continues_below_floating_shapes() {
    let line = |clear| {
        let shape = anchored_shape();
        let body = format!(
            "<w:p>{shape}<w:r><w:t>one</w:t></w:r><w:r><w:br{clear}/></w:r><w:r><w:t>two</w:t></w:r></w:p>"
        );
        let words = lay_out(&Docx::new(body));
        let (one, two) = (word(&words, "one"), word(&words, "two"));
        (two.x, two.y - one.y)
    };
    let (x, distance) = line("");
    assert!(x > LEFT + 1900.0 && distance < 600.0);
    let (x, distance) = line(r#" w:clear="all""#);
    assert!(close(x, LEFT) && distance >= 1498.0);
}

#[test]
fn lists_count_levels_and_restart_below_a_higher_one() {
    let level = |i: usize, text: &str| {
        format!(
            r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="{text}"/></w:lvl>"#
        )
    };
    let numbering = format!(
        r#"<w:abstractNum w:abstractNumId="0">{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
        level(0, "%1."),
        level(1, "%1.%2)")
    );
    let item = |level: usize| {
        p(
            &format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr>"#),
            "item",
        )
    };
    let body: String = [0, 1, 1, 0, 1].map(item).concat();
    let words = lay_out(&Docx::new(body).part("numbering", numbering));
    let labels: Vec<_> = words
        .iter()
        .filter(|w| w.text != "item")
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(labels, ["1.", "1.1)", "1.2)", "2.", "2.1)"]);
}

#[test]
fn tracked_changes_have_colours_bars_and_both_numbers() {
    let change = |kind: &str, author: &str, text: &str| {
        let element = if kind == "del" { "delText" } else { "t" };
        format!(
            r#"<w:{kind} w:id="1" w:author="{author}"><w:r><w:{element}>{text}</w:{element}></w:r></w:{kind}>"#
        )
    };
    let item = |mark: &str, content: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:rPr>{mark}</w:rPr></w:pPr>{content}</w:p>"#
        )
    };
    let plain = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let body = item("", &plain("kept"))
        + &item(
            r#"<w:del w:id="2" w:author="A"/>"#,
            &change("del", "A", "old"),
        )
        + &item("", &change("ins", "B", "new"))
        + &item("", &change("moveTo", "A", "moved"))
        + &item("", &plain("last"));
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:suff w:val="space"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;

    let engine = Engine::builder().build();
    let docx = Docx::new(body).part("numbering", numbering);
    let (doc, _) = engine.read_word(&docx.build()).unwrap();
    assert_eq!(doc.change_authors, ["A", "B"]);
    let library = FontLibrary::new(true, &[""; 0]).unwrap();
    let (layout, _) = layout_word(&doc, &library, engine.limits()).unwrap();

    // Without the deleted mark, "old" and "new" are one item: number two.
    let found = find_words(&layout);
    let labels = found.iter().filter(|w| w.text.contains('.'));
    let labels: Vec<_> = labels.map(|w| w.text.as_str()).collect();
    assert_eq!(labels, ["1.", "2.", "[3.]", "3.[4.]", "4.[5.]"]);

    let items = &layout.pages[0].items;
    let color = |text: &str| {
        let word = word(&found, text);
        let mut runs = items.iter().filter_map(|item| match item {
            Item::Text(run) => Some(run),
            _ => None,
        });
        let run = runs.find(|run| run.y == word.y && close(run.x, word.x));
        run.unwrap().color
    };
    let black = color("kept");
    let colors = [color("old"), color("new"), color("moved")];
    assert_eq!(color("last"), black);
    assert!(!colors.contains(&black));
    assert!(colors[0] != colors[1] && colors[1] != colors[2] && colors[0] != colors[2]);

    // Bars are in the margin, beside every line but the first and the last.
    let bars = items.iter().filter_map(|item| match item {
        Item::Rect(area, _) if area.x < LEFT && area.height > area.width => Some(*area),
        _ => None,
    });
    let bars: Vec<_> = bars.collect();
    let has_bar = |text: &str| {
        let y = word(&found, text).y;
        bars.iter().any(|bar| bar.y < y && y < bar.y + bar.height)
    };
    let lines = ["kept", "old", "new", "moved", "last"].map(has_bar);
    assert_eq!(lines, [false, true, true, true, false]);
}

#[test]
fn right_to_left_paragraphs_start_at_the_right() {
    let body = p("<w:bidi/>", "שלום") + &p(r#"<w:bidi/><w:jc w:val="end"/>"#, "עולם");
    let words = lay_out(&Docx::new(body));
    assert!(close(words[0].end, RIGHT));
    let last = words.last().unwrap();
    assert!(last.x < RIGHT - 2000.0);
}

#[test]
fn words_are_divided_only_as_the_document_allows() {
    let text = [
        "internationalization of a characteristically extraordinary",
        "representation requires understanding communication",
    ]
    .join(" ");
    let text = [text.as_str(); 12].join(" ");
    // Whether each line ends with a hyphen.
    let line_ends = |settings: &str, props: &str| {
        let props = format!(r#"{props}<w:ind w:right="2300"/>"#);
        let docx = Docx::new(p(&props, &text)).part("settings", settings);
        let words = lay_out(&docx);
        let whole = words.iter().map(|w| w.text.as_str());
        let whole = whole.collect::<Vec<_>>().join(" ").replace("\u{AD} ", "");
        assert_eq!(whole, text);
        let ends = words.chunk_by(|a, b| (a.page, a.y) == (b.page, b.y));
        ends.map(|line| line.last().unwrap().text.ends_with('\u{AD}'))
            .collect::<Vec<_>>()
    };
    let on = r#"<w:autoHyphenation/><w:hyphenationZone w:val="100"/>"#;
    let divided = line_ends(on, "");
    assert!(divided.windows(2).any(|pair| pair == [true, true]));

    let limited = format!(r#"{on}<w:consecutiveHyphenLimit w:val="1"/>"#);
    let limited = line_ends(&limited, "");
    assert!(limited.contains(&true));
    assert!(limited.windows(2).all(|pair| pair != [true, true]));

    let wide_zone = r#"<w:autoHyphenation/><w:hyphenationZone w:val="3000"/>"#;
    for (settings, props) in [("", ""), (wide_zone, ""), (on, "<w:suppressAutoHyphens/>")] {
        assert!(!line_ends(settings, props).contains(&true));
    }
}

#[test]
fn divided_words_stay_away_from_page_ends_unless_allowed() {
    let text = [
        "international organizations communicate extraordinary developments",
        "representation requires understanding communication",
    ]
    .join(" ");
    let text = [text.as_str(); 60].join(" ");
    let setting = |name: &str| {
        format!(
            r#"<w:compatSetting w:name="{name}" w:uri="http://schemas.microsoft.com/office/word" w:val="1"/>"#
        )
    };
    // The page and text of each line.
    let lines = |compat: &str| {
        let settings = format!(
            r#"<w:autoHyphenation/><w:hyphenationZone w:val="100"/><w:compat>{compat}</w:compat>"#
        );
        let mut docx = Docx::new(p("", &text)).part("settings", &settings);
        docx.section = r#"<w:pgSz w:w="6000" w:h="5000"/><w:pgMar w:top="700" w:bottom="700" w:left="900" w:right="900"/>"#.into();
        let words = lay_out(&docx);
        let lines = words.chunk_by(|a, b| (a.page, a.y) == (b.page, b.y));
        let line = |line: &[Word]| {
            let words = line.iter().map(|w| w.text.as_str());
            (line[0].page, words.collect::<Vec<_>>().join(" "))
        };
        let lines: Vec<_> = lines.map(line).collect();
        let whole = lines.iter().map(|(_, line)| line.as_str());
        let whole = whole.collect::<Vec<_>>().join(" ").replace("\u{AD} ", "");
        assert_eq!(whole, text);
        lines
    };
    let divided_ends = |lines: &[(usize, String)]| {
        let ends = lines.windows(2).filter(|pair| pair[0].0 != pair[1].0);
        ends.filter(|pair| pair[0].1.ends_with('\u{AD}')).count()
    };
    let text_of = |lines: &[(usize, String)]| -> Vec<String> {
        lines.iter().map(|(_, line)| line.clone()).collect()
    };

    let allowed = lines(&setting("allowHyphenationAtTrackBottom"));
    assert!(divided_ends(&allowed) > 1);

    let words_move = lines("");
    assert_eq!(divided_ends(&words_move), 0);
    assert!(words_move.iter().any(|(_, line)| line.ends_with('\u{AD}')));
    assert_ne!(text_of(&words_move), text_of(&allowed));

    let lines_move = lines(&setting("useWord2013TrackBottomHyphenation"));
    assert!(divided_ends(&lines_move) < divided_ends(&allowed));
    assert_eq!(text_of(&lines_move), text_of(&allowed));
}

#[test]
fn ruby_is_centred_or_spread_above_its_base() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let ruby = |align: &str, base: &str, text: &str| {
        format!(
            r#"<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="{align}"/><w:hps w:val="10"/></w:rubyPr><w:rt>{}</w:rt><w:rubyBase>{}</w:rubyBase></w:ruby></w:r>"#,
            run(text),
            run(base)
        )
    };
    let body = format!(
        "<w:p>{}{}{}</w:p><w:p>{}</w:p>",
        run("before"),
        ruby("center", "wide", "ab"),
        run("after"),
        ruby("distributeLetter", "wide", "cd"),
    );
    let words = lay_out(&Docx::new(body));
    let [base, small, after] = ["beforewide", "ab", "after"].map(|text| word(&words, text));
    assert!(small.y < base.y);
    assert!(close(after.x, base.end) && close(after.y, base.y));
    let wide = &lay_out(&Docx::new(p("", "wide")))[0];
    let middle = base.end - (wide.end - wide.x) / 2.0;
    assert!(close((small.x + small.end) / 2.0, middle));

    // The letters reach both ends of the base. The space between them also
    // follows the last one.
    let small = r#"<w:p><w:r><w:rPr><w:sz w:val="10"/></w:rPr><w:t>cd</w:t></w:r></w:p>"#;
    let natural = &lay_out(&Docx::new(small.to_string()))[0];
    let spread = word(&words, "cd");
    let base = words.iter().rfind(|w| w.text == "wide").unwrap();
    let space = (base.end - base.x) - (natural.end - natural.x);
    assert!(space > 100.0);
    assert!(close(spread.x, base.x));
    assert!(close(spread.end, base.end + space));
}

#[test]
fn a_character_scale_changes_widths_but_not_heights() {
    let run = |props: &str| {
        format!(
            r#"<w:r><w:rPr>{props}</w:rPr><w:t>scaled</w:t></w:r><w:r><w:t xml:space="preserve"> next</w:t></w:r>"#
        )
    };
    let body = format!(
        r#"<w:p>{}</w:p><w:p>{}</w:p>{}"#,
        run(""),
        run(r#"<w:w w:val="200"/>"#),
        p("", "below")
    );
    let words = lay_out(&Docx::new(body));
    let [plain, next, wide, after_wide, below] = &words[..] else {
        panic!("{words:?}");
    };
    assert!(close(wide.end - wide.x, 2.0 * (plain.end - plain.x)));
    assert!(close(after_wide.x - wide.end, next.x - plain.end));
    assert!(close(below.y - wide.y, wide.y - plain.y));
}

#[test]
fn every_letter_has_an_emphasis_mark_with_room_in_the_line() {
    let line = |kind: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:em w:val="{kind}"/></w:rPr><w:t>two words</w:t></w:r></w:p>"#
        )
    };
    // Position of the second line, and of the marks and baseline of the first.
    let draw = |kind: &str| {
        let layout = pages(&Docx::new(line(kind) + &p("", "next")));
        let items = layout.pages[0].items.iter();
        let marks = items.filter_map(|item| match item {
            Item::Path(area, _) => Some(area.y),
            _ => None,
        });
        let marks: Vec<_> = marks.collect();
        let found = find_words(&layout);
        (word(&found, "next").y, marks, found[0].y)
    };
    let (plain, none, _) = draw("none");
    assert!(none.is_empty());
    for (kind, above) in [
        ("dot", true),
        ("comma", true),
        ("circle", true),
        ("underDot", false),
    ] {
        let (next, marks, baseline) = draw(kind);
        assert!(next > plain + 20.0, "{kind}");
        assert_eq!(marks.len(), "twowords".len(), "{kind}");
        assert!(marks.iter().all(|y| (*y < baseline) == above), "{kind}");
    }
}

#[test]
fn borders_take_the_room_of_all_their_lines() {
    // Height of a paragraph with borders of 3 pt, compared with none.
    let added = |style: &str| {
        let border = |edge| format!(r#"<w:{edge} w:val="{style}" w:sz="24"/>"#);
        let borders = format!("<w:pBdr>{}{}</w:pBdr>", border("top"), border("bottom"));
        let words = lay_out(&Docx::new(p(&borders, "boxed") + &p("", "below")));
        word(&words, "below").y - 1440.0
    };
    let none = added("nil");
    assert!(close(added("single") - none, 2.0 * 60.0));
    assert!(close(added("double") - none, 2.0 * 180.0));
    assert!(close(added("triple") - none, 2.0 * 300.0));
}

#[test]
fn a_line_height_without_a_rule_keeps_the_rule_of_its_style() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="exact"><w:pPr><w:spacing w:line="500" w:lineRule="exact"/></w:pPr></w:style>"#;
    let props = |line| format!(r#"<w:pStyle w:val="exact"/><w:spacing w:line="{line}"/>"#);
    let lines = p(&props(700), "one") + &p(&props(700), "two") + &p(&props(900), "three");
    let words = lay_out(&Docx::new(lines).part("styles", styles));
    let y = |text| word(&words, text).y;
    assert!(close(y("two") - y("one"), 700.0));
    // As a multiple, 900 would be 3.75 lines of about 276.
    assert!((y("three") - y("two") - 900.0).abs() < 150.0);
}

#[test]
fn cells_of_a_right_to_left_table_start_at_the_right() {
    let row = format!("<w:tr>{}{}</w:tr>", cell("", "first"), cell("", "second"));
    let x = |props: &str| {
        let table = table(&row).replace("<w:tblPr/>", &format!("<w:tblPr>{props}</w:tblPr>"));
        let words = lay_out(&Docx::new(table));
        ["first", "second"].map(|text| word(&words, text).x)
    };
    let [first, second] = x("");
    assert!(close(second - first, 2400.0));
    let [first, second] = x("<w:bidiVisual/>");
    assert!(close(first - second, 2400.0));
}

#[test]
fn borders_of_a_frame_surround_its_whole_height() {
    // The frame is 2000 high, so the text beside it is narrow that far down.
    let border = |edge| format!(r#"<w:{edge} w:val="single" w:sz="8" w:space="10"/>"#);
    let borders: String = ["top", "left", "bottom", "right"].map(border).concat();
    let frame = r#"<w:framePr w:w="1000" w:h="2000" w:hRule="exact" w:wrap="around" w:hAnchor="margin" w:vAnchor="margin" w:x="0" w:y="0"/>"#;
    let body = p(&format!("{frame}<w:pBdr>{borders}</w:pBdr>"), "framed");
    let words = lay_out(&Docx::new(body + &p("", &words("w", 150))));
    // Line of 1 pt and gap of 10 pt.
    assert!(close(word(&words, "framed").x, LEFT + 20.0 + 200.0));
    let first = word(&words, "w0");
    // The width of the frame leaves out the gaps at both sides.
    assert!(close(first.x, LEFT + 1000.0 + 2.0 * 200.0));
    let beside = words.iter().filter(|word| close(word.x, first.x));
    let lowest = beside.map(|word| word.y).fold(0.0, f32::max);
    assert!((3200.0..3800.0).contains(&lowest), "{lowest}");
}

#[test]
fn sections_count_lines_and_place_text_vertically() {
    let body =
        p("", "one") + &p("<w:suppressLineNumbers/>", "skipped") + &p("", "two") + &p("", "three");
    let lay_out = |props: &str| {
        let mut docx = Docx::new(body.clone());
        docx.section += props;
        lay_out(&docx)
    };
    let plain = lay_out("");
    let counted = lay_out(r#"<w:lnNumType w:countBy="2" w:distance="300"/>"#);
    assert_eq!(counted.len(), plain.len() + 1);
    let number = word(&counted, "2");
    assert!(close(number.y, word(&counted, "two").y));
    assert!(close(number.end, LEFT - 300.0));

    let y = |words: &[Word], text| word(words, text).y;
    let bottom = lay_out(r#"<w:vAlign w:val="bottom"/>"#);
    let center = lay_out(r#"<w:vAlign w:val="center"/>"#);
    let moved = y(&bottom, "one") - y(&plain, "one");
    let last = y(&bottom, "three");
    assert!(last < BOTTOM && last > BOTTOM - 150.0, "{last}");
    assert!(close(y(&center, "one") - y(&plain, "one"), moved / 2.0));
}

#[test]
fn mirrored_margins_change_sides_on_even_pages() {
    let body = p("", "odd") + &p("<w:pageBreakBefore/>", "even");
    let mut docx = Docx::new(body).part("settings", "<w:mirrorMargins/>");
    docx.section = SECTION
        .replace(r#"w:left="1440""#, r#"w:left="2000""#)
        .replace(r#"w:gutter="0""#, r#"w:gutter="100""#);
    let words = lay_out(&docx);
    assert!(close(word(&words, "odd").x, 2100.0));
    assert!(close(word(&words, "even").x, 1440.0));
}

/// A floating table of ten rows, each 600 high, next to the anchor `text`.
fn floating_rows(settings: &str) -> Vec<Word> {
    let row = |i| {
        let height = r#"<w:trPr><w:trHeight w:val="600" w:hRule="exact"/></w:trPr>"#;
        format!("<w:tr>{height}{}</w:tr>", cell("", &format!("r{i}")))
    };
    let rows: String = (0..10).map(row).collect();
    let position = r#"<w:tblPr><w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="0"/></w:tblPr>"#;
    let table = table(&rows).replace("<w:tblPr/>", position);
    let body = p("", "above") + &table + &p("", "anchor") + &p("", "after");
    lay_out(&Docx::new(body).part("settings", settings))
}

#[test]
fn a_floating_table_continues_on_the_next_page() {
    // A page holds 2880, less one line on the first.
    let words = floating_rows("");
    let page = |text: &str| word(&words, text).page;
    let rows: Vec<_> = (0..10).map(|i| page(&format!("r{i}"))).collect();
    assert_eq!(rows, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2]);
    // The text goes on beside the last part, not the first.
    let (anchor, last) = (word(&words, "anchor"), word(&words, "r8"));
    assert_eq!((anchor.page, page("after")), (2, 2));
    assert!(close(anchor.y, last.y));
    assert!(anchor.x > last.x + 2000.0, "{anchor:?}");
}

#[test]
fn a_document_can_keep_text_beside_the_first_part_of_a_table() {
    let setting = r#"<w:compat><w:compatSetting w:name="allowTextAfterFloatingTableBreak" w:uri="http://schemas.microsoft.com/office/word" w:val="1"/></w:compat>"#;
    let words = floating_rows(setting);
    let pages = ["anchor", "after", "r0", "r9"].map(|text| word(&words, text).page);
    assert_eq!(pages, [0, 0, 0, 2]);

    let words = floating_rows("<w:compat><w:doNotBreakWrappedTables/></w:compat>");
    assert!(words.iter().all(|word| word.page == 0));
}

#[test]
fn a_table_goes_beside_a_floating_table_or_below_it() {
    let row = |cells: String| {
        let height = r#"<w:trPr><w:trHeight w:val="600" w:hRule="exact"/></w:trPr>"#;
        table(&format!("<w:tr>{height}{cells}</w:tr>"))
    };
    let position = r#"<w:tblPr><w:tblpPr w:vertAnchor="text" w:horzAnchor="margin" w:tblpX="0" w:tblpY="0"/></w:tblPr>"#;
    let floating = row(cell("", "floating")).replace("<w:tblPr/>", position);
    let distance = |cells: String| {
        let words = lay_out(&Docx::new(floating.clone() + &row(cells) + &p("", "")));
        let (first, second) = (word(&words, "floating"), word(&words, "own"));
        (second.x - first.x, second.y - first.y)
    };
    let (x, y) = distance(cell("", "own"));
    assert!((2399.0..2700.0).contains(&x) && close(y, 0.0), "{x} {y}");
    // Two cells are too wide for the room beside it.
    let (x, y) = distance(cell("", "own") + &cell("", "other"));
    assert!(x.abs() < 200.0 && (599.0..700.0).contains(&y), "{x} {y}");
}

/// A table of one cell with the given content.
fn around(content: &str) -> String {
    let cell =
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="5760" w:type="dxa"/></w:tcPr>{content}</w:tc>"#);
    let grid = r#"<w:tblGrid><w:gridCol w:w="5760"/></w:tblGrid>"#;
    format!("<w:tbl><w:tblPr/>{grid}<w:tr>{cell}</w:tr></w:tbl>")
}

#[test]
fn a_floating_table_in_a_cell_has_text_beside_it_and_continues_on_the_next_page() {
    let rows: String = (0..10)
        .map(|i| {
            let height = r#"<w:trPr><w:trHeight w:val="600" w:hRule="exact"/></w:trPr>"#;
            format!("<w:tr>{height}{}</w:tr>", cell("", &format!("r{i}")))
        })
        .collect();
    let position =
        r#"<w:tblPr><w:tblpPr w:vertAnchor="text" w:tblpX="100" w:tblpY="0"/></w:tblPr>"#;
    let inner = table(&rows).replace("<w:tblPr/>", position);
    let body = around(&(inner + &p("", "beside"))) + &p("", "after");
    let words = lay_out(&Docx::new(body));
    let (first, beside) = (word(&words, "r0"), word(&words, "beside"));
    assert!(close(beside.y, first.y) && beside.x > first.x + 2000.0);
    let pages: Vec<_> = (0..10)
        .map(|i| word(&words, &format!("r{i}")).page)
        .collect();
    assert_eq!(pages, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2]);
    // The outer table is as high as the inner one.
    let (last, after) = (word(&words, "r9"), word(&words, "after"));
    assert!(after.page == 2 && after.y > last.y + 400.0);
}

#[test]
fn a_row_of_a_table_in_a_cell_continues_on_the_next_page() {
    let lines: String = (0..20).map(|i| p("", &format!("l{i}"))).collect();
    let words = lay_out(&Docx::new(around(&(around(&lines) + &p("", "")))));
    let page = |i| word(&words, &format!("l{i}")).page;
    assert_eq!((page(0), page(19)), (0, 1));
    assert!((1..20).all(|i| page(i) >= page(i - 1)));
    assert!(words.iter().all(|word| word.y < BOTTOM));
}

/// Words of the document and their pages.
fn word_pages(docx: &Docx) -> Vec<(String, usize)> {
    let words = lay_out(docx).into_iter();
    words.map(|word| (word.text, word.page)).collect()
}

#[test]
fn two_floating_tables_continue_on_the_next_page() {
    let height = r#"<w:trPr><w:trHeight w:val="600" w:hRule="exact"/></w:trPr>"#;
    let position = r#"<w:tblPr><w:tblpPr w:vertAnchor="text" w:tblpX="0" w:tblpY="0"/></w:tblPr>"#;
    let floating = |prefix: &str| {
        let row = |i| format!("<w:tr>{height}{}</w:tr>", cell("", &format!("{prefix}{i}")));
        let rows: String = (0..3).map(row).collect();
        table(&rows).replace("<w:tblPr/>", position)
    };
    let body = |between: &str| floating("a") + between + &floating("b") + &p("", "");
    // The second table is below the first one, and a page holds four rows.
    for between in ["", "<w:p/>"] {
        let words = lay_out(&Docx::new(body(between)));
        let at = |name: &str| {
            let word = word(&words, name);
            (word.page, word.y)
        };
        let places = ["a0", "a1", "a2", "b0", "b1", "b2"].map(at);
        assert!(places.is_sorted(), "{places:?}");
        assert_eq!(places.map(|(page, _)| page), [0, 0, 0, 0, 1, 1]);
    }
}

#[test]
fn a_paragraph_with_only_a_page_break_takes_its_mark_along() {
    // Nine lines and a page break, which has no room on the first page.
    let line = |text: &str| {
        p(
            r#"<w:spacing w:line="320" w:lineRule="exact" w:before="0" w:after="0"/>"#,
            text,
        )
    };
    let lines: String = (0..9).map(|i| line(&format!("l{i}"))).collect();
    let page_break = line("mark").replace("<w:t>mark</w:t>", r#"<w:br w:type="page"/>"#);
    let body = lines + &page_break + &line("after");
    let settings = "<w:compat><w:splitPgBreakAndParaMark/></w:compat>";
    let pages = word_pages(&Docx::new(body).part("settings", settings));
    assert_eq!(pages.last(), Some(&("after".to_owned(), 1)));
}

#[test]
fn a_frame_takes_the_page_break_of_its_style_along() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="H"><w:name w:val="H"/><w:pPr><w:pageBreakBefore/></w:pPr></w:style>"#;
    let frame = p(
        r#"<w:pStyle w:val="H"/><w:framePr w:wrap="around"/>"#,
        "frame",
    );
    let body = p("", "before") + &frame + &p("", "after");
    let pages = word_pages(&Docx::new(body).part("styles", styles));
    let page = |name: &str| pages.iter().find(|(text, _)| text == name).unwrap().1;
    assert_eq!(["before", "frame", "after"].map(page), [0, 1, 1]);
}

#[test]
fn the_last_line_break_of_a_section_has_no_effect() {
    let section = |props: &str| format!(r#"<w:pPr><w:sectPr>{SECTION}{props}</w:sectPr></w:pPr>"#);
    let distance = |breaks: usize| {
        let run = format!("<w:r><w:t>a</w:t>{}</w:r>", "<w:br/>".repeat(breaks));
        let body = format!("<w:p>{}{run}</w:p>{}", section(""), p("", "b"));
        let end = format!(r#"{SECTION}<w:type w:val="continuous"/>"#);
        let words = lay_out(&Docx {
            section: end,
            ..Docx::new(body)
        });
        word(&words, "b").y - word(&words, "a").y
    };
    assert!(close(distance(0), distance(1)));
    assert!(close(distance(2) - distance(1), distance(1)));
}

#[test]
fn the_normal_style_is_the_default_without_a_mark() {
    let style = |mark: &str| {
        let styles = format!(
            r#"<w:style w:type="paragraph"{mark} w:styleId="N"><w:name w:val="Normal"/><w:pPr><w:ind w:left="700"/></w:pPr></w:style>"#
        );
        word(&lay_out(&Docx::new(p("", "a")).part("styles", styles)), "a").x
    };
    assert!(close(style(r#" w:default="1""#), LEFT + 700.0));
    assert!(close(style(""), LEFT + 700.0));
}

#[test]
fn text_above_the_anchor_leaves_room_for_an_object_at_the_top_of_the_page() {
    // 1500 twips at the top of the text area.
    let shape = anchored(0, "<wp:wrapTopAndBottom/>").replace(
        r#"<wp:positionV relativeFrom="paragraph">"#,
        r#"<wp:positionV relativeFrom="margin">"#,
    );
    let line = |content: &str| {
        let spacing = r#"<w:spacing w:line="400" w:lineRule="exact" w:before="0" w:after="0"/>"#;
        format!("<w:p><w:pPr>{spacing}</w:pPr>{content}</w:p>")
    };
    let text = |name: &str| format!("<w:r><w:t>{name}</w:t></w:r>");
    let place = |above: usize| {
        let names: Vec<_> = (0..above).map(|i| format!("l{i}")).collect();
        let lines: String = names.iter().map(|name| line(&text(name))).collect();
        let body = lines + &line(&(shape.clone() + &text("anchor"))) + &line(&text("after"));
        let layout = pages(&Docx::new(body));
        let words = find_words(&layout);
        let places = names.iter().map(String::as_str).chain(["anchor", "after"]);
        let places: Vec<_> = places
            .map(|name| (word(&words, name).page, word(&words, name).y))
            .collect();
        assert_eq!(words.len(), above + 2);
        assert!(places.is_sorted());
        (layout.pages.len(), places)
    };
    // Below the object there is room for three lines.
    let (count, places) = place(1);
    assert_eq!(count, 1);
    assert!(places[0].1 > 1440.0 + 1500.0);
    // The anchor does not fit any more and takes the object along, so the
    // lines above stay at the top.
    let (count, places) = place(4);
    assert_eq!(count, 2);
    assert!(places[0].1 < 1440.0 + 400.0 && places[3].0 == 0);
    assert!(places[4].0 == 1 && places[4].1 > 1440.0 + 1500.0);
}

#[test]
fn an_object_without_room_below_its_anchor_does_not_cover_text() {
    let spacing = r#"<w:spacing w:line="400" w:lineRule="exact" w:before="0" w:after="0"/>"#;
    let lines: String = (0..5).map(|i| p(spacing, &format!("l{i}"))).collect();
    let shape = anchored(0, "<wp:wrapTopAndBottom/>");
    let anchor = p(spacing, "anchor").replace("<w:r>", &format!("{shape}<w:r>"));
    let words = lay_out(&Docx::new(lines + &anchor));
    // 880 twips are left on the first page, and the object is 1500 high.
    let (last, anchor) = (word(&words, "l4"), word(&words, "anchor"));
    assert!(last.page == 0 && close(last.y - word(&words, "l0").y, 1600.0));
    assert!(anchor.page == 1 && anchor.y > 1440.0 + 1500.0);
}

/// Distance between the lines of `one` and `two`.
fn pitch(docx: &Docx) -> f32 {
    let words = lay_out(docx);
    word(&words, "two").y - word(&words, "one").y
}

#[test]
fn a_document_without_styles_has_those_of_words_template() {
    let mut bare = Docx::new(p("", "one") + &p("", "two"));
    bare.parts.clear();
    let props = r#"<w:spacing w:after="160" w:line="278" w:lineRule="auto"/>"#;
    let run = r#"<w:rPr><w:rFonts w:ascii="Aptos" w:hAnsi="Aptos"/><w:sz w:val="24"/></w:rPr>"#;
    let body = p(props, "one") + &p(props, "two");
    let explicit = Docx::new(body.replace("<w:r>", &format!("<w:r>{run}")));
    assert!(close(pitch(&bare), pitch(&explicit)));
}

#[test]
fn cells_have_side_margins_only_with_a_default_table_style() {
    let x = |styles: &str| {
        let row = format!("<w:tr>{}</w:tr>", cell("", "one"));
        let docx = Docx::new(table(&row) + &p("", ""));
        let docx = docx.part("settings", mode(15)).part("styles", styles);
        word(&lay_out(&docx), "one").x
    };
    let normal = r#"<w:style w:type="table" w:default="1" w:styleId="T"><w:name w:val="Normal Table"/></w:style>"#;
    assert!(close(x(normal), LEFT + 108.0));
    assert!(close(x(""), LEFT));
}

#[test]
fn a_declared_default_size_wins_over_the_normal_style_in_styled_tables() {
    let height = |defaults: &str| {
        let styles = format!(
            r#"<w:docDefaults><w:rPrDefault><w:rPr>{defaults}</w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="N"><w:name w:val="Normal"/><w:rPr><w:sz w:val="24"/></w:rPr></w:style><w:style w:type="table" w:styleId="G"><w:name w:val="Table Grid"/></w:style>"#
        );
        let lines = p("", "one") + &p("", "two");
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="G"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr/>{lines}</w:tc></w:tr></w:tbl>"#
        );
        pitch(&Docx::new(body + &p("", "")).part("styles", styles))
    };
    let declared = height(r#"<w:sz w:val="16"/>"#);
    let absent = height("");
    assert!((absent / declared - 1.5).abs() < 0.02);
}

#[test]
fn raised_text_needs_room_only_beside_other_text() {
    let docx = |beside: &str, position: i32| {
        let run = r#"<w:r><w:t xml:space="preserve">"#;
        let raised = format!(
            r#"<w:p>{run}{beside}</w:t></w:r><w:r><w:rPr><w:position w:val="{position}"/></w:rPr><w:t>raised</w:t></w:r></w:p>"#
        );
        Docx::new(p("", "one") + &raised + &p("", "two"))
    };
    let y = |docx: &Docx, text: &str| word(&lay_out(docx), text).y;
    // Alone, it takes its room along.
    assert!(close(pitch(&docx("", 4)), pitch(&docx("", 0))));
    let mixed = docx("beside ", 4);
    assert!(close(y(&mixed, "beside") - y(&mixed, "raised"), 40.0));
    assert!(close(pitch(&mixed), pitch(&docx("beside ", 0)) + 40.0));
}

#[test]
fn a_large_list_label_does_not_lower_the_line_below_it() {
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:rPr><w:sz w:val="60"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let docx = |props: &str| {
        let lines = p(props, "one").replace("</w:r>", "<w:br/><w:t>two</w:t></w:r>");
        Docx::new(lines).part("numbering", numbering)
    };
    let list = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#;
    assert!(close(pitch(&docx(list)), pitch(&docx(""))));
}

/// Whether the last word fits on the line of the first one, if the words, each
/// character 120 wide, are `over` too wide for it.
fn squeezes(text: &str, over: i32, version: u32) -> bool {
    let width = text.chars().count() as i32 * 120 - over;
    let props = format!(r#"<w:ind w:right="{}"/><w:jc w:val="both"/>"#, 5760 - width);
    let font = r#"<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/><w:sz w:val="20"/></w:rPr>"#;
    let body = p(&props, &format!("{text} next line")).replace("<w:r>", font);
    let words = lay_out(&Docx::new(body).part("settings", mode(version)));
    close(words[0].y, word(&words, "last").y)
}

#[test]
fn spaces_shrink_for_one_more_word_since_word_2013() {
    // Seven spaces of 120 give up a quarter, which is 210, and the word with
    // its space may be 600 * (0.3337 + 0.215 / 7) = 219 too wide.
    let line = "aaaa bbbb cccc dddd eeee ffff gggg last";
    assert!(squeezes(line, 205, 15));
    assert!(!squeezes(line, 215, 15));
    assert!(!squeezes(line, 20, 14));
    // Nineteen spaces could give up 570, but the word only 207.
    let line = format!("{}last", "a ".repeat(19));
    assert!(squeezes(&line, 200, 15));
    assert!(!squeezes(&line, 214, 15));
    // A no-break space keeps its width, so that six are left with 180.
    let line = "aaaa bbbb cccc dddd eeee ffff\u{A0}gggg last";
    assert!(squeezes(line, 175, 15));
    assert!(!squeezes(line, 185, 15));
}

#[test]
fn lines_break_after_spaces_and_hyphens_but_not_inside_addresses() {
    // The line has room for "one" and the first ten letters of the next word.
    let divides = |word: &str| {
        let font = r#"<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New"/><w:sz w:val="20"/></w:rPr>"#;
        let body = p(r#"<w:ind w:right="3900"/>"#, &format!("one {word}"));
        let layout = pages(&Docx::new(body.replace("<w:r>", font)));
        let runs = layout.pages[0].items.iter().filter_map(|item| match item {
            Item::Text(run) => Some(run),
            _ => None,
        });
        let runs: Vec<_> = runs.collect();
        let first = runs.iter().filter(|run| run.y == runs[0].y);
        first.map(|run| run.glyphs.len()).sum::<usize>() > 4
    };
    assert!(divides("1234-567890"));
    assert!(!divides("either/or/both"));
    assert!(!divides("a.b/c?d=12345"));
    assert!(!divides("[abc][defghi]"));
}

/// How far the second row of a table is below the first one, which has a cell
/// with `text` and an empty paragraph.
fn first_row(hidden: &str, content: &str) -> f32 {
    let first = format!(
        r#"<w:tr>{}<w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/>{hidden}</w:tcPr>{content}</w:tc></w:tr>"#,
        cell("", "one")
    );
    let second = format!("<w:tr>{}{}</w:tr>", cell("", "two"), cell("", ""));
    pitch(&Docx::new(table(&(first + &second)) + &p("", "")))
}

#[test]
fn a_hidden_end_of_cell_mark_has_no_line_of_its_own() {
    let line = first_row("", &p("", "text"));
    let content = p("", "text") + "<w:p/>";
    assert!(close(first_row("", &content), 2.0 * line));
    assert!(close(first_row("<w:hideMark/>", &content), line));
}

#[test]
fn the_end_of_a_section_keeps_a_table_off_the_next_one_since_word_2013() {
    let distance = |version| {
        let row = format!("<w:tr>{}</w:tr>", cell("", "one"));
        let end = format!("<w:p><w:pPr><w:sectPr>{SECTION}</w:sectPr></w:pPr></w:p>");
        let docx = Docx {
            section: format!(r#"<w:type w:val="continuous"/>{SECTION}"#),
            ..Docx::new(table(&row) + &end + &p("", "two"))
        };
        pitch(&docx.part("settings", mode(version)))
    };
    let line = pitch(&Docx::new(p("", "one") + &p("", "two")));
    assert!(close(distance(14), line));
    assert!(close(distance(15), 2.0 * line));
}

#[test]
fn a_row_moves_to_the_next_page_instead_of_losing_its_height_or_leaving_a_widow() {
    // The page has room for 380 below the first paragraph.
    let page = |row: &str, content: &str, version| {
        let above = p(r#"<w:spacing w:line="2500" w:lineRule="exact"/>"#, "above");
        let row = format!("<w:tr>{row}<w:tc><w:tcPr/>{content}</w:tc></w:tr>");
        let docx = Docx::new(above + &table(&row) + &p("", ""));
        word(&lay_out(&docx.part("settings", mode(version))), "one").page
    };
    let height = r#"<w:trPr><w:trHeight w:val="600"/></w:trPr>"#;
    let apart = p("", "one") + &p("", "two");
    assert_eq!(page("", &apart, 15), 0);
    assert_eq!(page(height, &apart, 14), 1);
    let together = p("", "one").replace("</w:r>", "<w:br/><w:t>two</w:t></w:r>");
    assert_eq!(page("", &together, 14), 0);
    assert_eq!(page("", &together, 15), 1);
}
