//! What OpenDocument texts and presentations show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Word, close, codes, find_words, flatten_pages, word, zip};
use foliarch::layout::{FontLibrary, layout_presentation, layout_word};
use foliarch::{ConvertOptions, Engine, Format, Moment};

/// Left margin and right edge of the text area, and the top margin.
const LEFT: f32 = 1440.0;
const RIGHT: f32 = 7200.0;
const TOP: f32 = 1440.0;

/// A document in a single XML file, in Liberation Serif of 12 points on pages
/// of 6 by 4 inches with margins of one inch.
struct Document {
    kind: &'static str,
    /// Named and automatic styles.
    styles: [&'static str; 2],
    /// What the master page contains.
    master: &'static str,
    /// Items of the settings that belong to the document.
    settings: Option<&'static str>,
    body: String,
}

impl Document {
    fn text(body: impl Into<String>) -> Self {
        Self {
            kind: "text",
            styles: [""; 2],
            master: "",
            settings: None,
            body: body.into(),
        }
    }

    fn slides(body: impl Into<String>) -> Self {
        Self {
            kind: "presentation",
            ..Self::text(body)
        }
    }

    fn build(&self) -> String {
        let names: String = [
            ("office", "urn:oasis:names:tc:opendocument:xmlns:office:1.0"),
            ("style", "urn:oasis:names:tc:opendocument:xmlns:style:1.0"),
            ("text", "urn:oasis:names:tc:opendocument:xmlns:text:1.0"),
            ("table", "urn:oasis:names:tc:opendocument:xmlns:table:1.0"),
            ("draw", "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"),
            (
                "presentation",
                "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0",
            ),
            (
                "number",
                "urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0",
            ),
            (
                "fo",
                "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0",
            ),
            (
                "svg",
                "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0",
            ),
            ("config", "urn:oasis:names:tc:opendocument:xmlns:config:1.0"),
            ("dc", "http://purl.org/dc/elements/1.1/"),
            ("math", "http://www.w3.org/1998/Math/MathML"),
        ]
        .iter()
        .map(|(name, uri)| format!(r#" xmlns:{name}="{uri}""#))
        .collect();
        let Self {
            kind,
            styles: [named, own],
            master,
            settings,
            body,
        } = self;
        let settings = settings.map_or(String::new(), |items| {
            format!(
                r#"<office:settings><config:config-item-set config:name="ooo:configuration-settings">{items}</config:config-item-set></office:settings>"#
            )
        });
        format!(
            r##"<office:document{names} office:mimetype="application/vnd.oasis.opendocument.{kind}" office:version="1.3">{settings}
<office:styles><style:default-style style:family="paragraph"><style:text-properties style:font-name="Liberation Serif" fo:font-family="Liberation Serif" fo:font-size="12pt"/></style:default-style><style:style style:name="Standard" style:family="paragraph"/>{named}</office:styles>
<office:automatic-styles>{own}<style:page-layout style:name="P"><style:page-layout-properties fo:page-width="6in" fo:page-height="4in" fo:margin="1in" fo:margin-top="1in" fo:margin-bottom="1in" fo:margin-left="1in" fo:margin-right="1in"/></style:page-layout></office:automatic-styles>
<office:master-styles><style:master-page style:name="Standard" style:page-layout-name="P">{master}</style:master-page></office:master-styles>
<office:body><office:{kind}>{body}</office:{kind}></office:body></office:document>"##
        )
    }

    fn words(&self) -> Vec<Word> {
        self.words_of(self.build().as_bytes())
    }

    /// The words on the pages of `input` as printed on 2026-12-23.
    fn words_of(&self, input: &[u8]) -> Vec<Word> {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        let limits = engine.limits();
        let mut layout = if self.kind == "text" {
            let (document, _) = engine.read_word(input).unwrap();
            layout_word(&document, &LIBRARY, limits).unwrap().0
        } else {
            let now = Moment::parse("2026-12-23T00:05").unwrap();
            let options = ConvertOptions::new(Format::Pdf).now(now);
            let (slides, _) = engine.read_presentation(input, &options).unwrap();
            layout_presentation(&slides, &LIBRARY, limits, false)
                .unwrap()
                .0
        };
        flatten_pages(&mut layout);
        find_words(&layout)
    }
}

fn texts(words: &[Word]) -> Vec<&str> {
    words.iter().map(|word| word.text.as_str()).collect()
}

#[test]
fn styles_pass_their_properties_on() {
    let words = Document {
        styles: [
            r#"<style:style style:name="Wide" style:family="paragraph"><style:paragraph-properties fo:margin-left="0.5in" fo:text-align="end"/></style:style>"#,
            r#"<style:style style:name="own" style:family="paragraph" style:parent-style-name="Wide"><style:paragraph-properties fo:text-align="start"/></style:style>"#,
        ],
        ..Document::text(
            r#"<text:p text:style-name="Wide">end</text:p><text:p text:style-name="own">start</text:p><text:p>a<text:s text:c="3"/>b<text:tab/>c</text:p>"#,
        )
    }
    .words();
    assert!(close(word(&words, "end").end, RIGHT));
    assert!(close(word(&words, "start").x, LEFT + 720.0));
    // Repeated spaces are 3 points wide each.
    let gap = word(&words, "b").x - word(&words, "a").end;
    assert!(close(gap, 180.0), "{words:?}");
}

#[test]
fn lists_go_on_where_they_are_told_to() {
    const LIST: &str = r#"<text:list-style style:name="L"><text:list-level-style-number text:level="1" style:num-format="1" style:num-suffix="."><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="listtab" fo:text-indent="-0.25in" fo:margin-left="0.5in"/></style:list-level-properties></text:list-level-style-number><text:list-level-style-number text:level="2" style:num-format="a" style:num-suffix=")" text:display-levels="2"><style:list-level-properties text:list-level-position-and-space-mode="label-alignment"><style:list-level-label-alignment text:label-followed-by="space" fo:margin-left="1in"/></style:list-level-properties></text:list-level-style-number></text:list-style>"#;
    let words = Document {
        styles: ["", LIST],
        ..Document::text(
            r#"<text:list xml:id="one" text:style-name="L"><text:list-item><text:p>x</text:p><text:list><text:list-item><text:p>y</text:p></text:list-item></text:list></text:list-item></text:list><text:p>between</text:p><text:list text:continue-list="one" text:style-name="L"><text:list-item><text:p>z</text:p></text:list-item></text:list><text:list text:style-name="L"><text:list-item text:start-value="7"><text:p>w</text:p></text:list-item></text:list>"#,
        )
    }
    .words();
    let expected = ["1.", "x", "1.a)", "y", "between", "2.", "z", "7.", "w"];
    assert_eq!(texts(&words), expected);
    assert!(close(words[0].x, LEFT + 360.0) && close(words[1].x, LEFT + 720.0));
    assert!(close(words[2].x, LEFT + 1440.0));

    // Paragraphs with a number of their own are a list if they name the same one.
    let own = |list: &str| {
        format!(
            r#"<text:numbered-paragraph text:list-id="{list}" text:style-name="L" text:level="1"><text:p>x</text:p></text:numbered-paragraph>"#
        )
    };
    let words = Document {
        styles: ["", LIST],
        ..Document::text(own("a") + &own("a") + &own("b"))
    }
    .words();
    assert_eq!(texts(&words), ["1.", "x", "2.", "x", "1.", "x"]);
}

#[test]
fn lists_have_bullets_without_a_style_and_room_after_old_labels() {
    const LIST: &str = r#"<text:list-style style:name="L"><text:list-level-style-number text:level="1" style:num-format="1"><style:list-level-properties text:min-label-width="0.1in" text:min-label-distance="0.5in"/></text:list-level-style-number></text:list-style>"#;
    let words = Document {
        styles: ["", LIST],
        ..Document::text(
            r#"<text:list><text:list-item><text:p>plain</text:p></text:list-item></text:list><text:list text:style-name="L"><text:list-item><text:p>old</text:p></text:list-item></text:list>"#,
        )
    }
    .words();
    assert_eq!(texts(&words), ["\u{2022}", "plain", "1", "old"]);
    assert!(close(words[0].x, LEFT + 360.0) && close(words[1].x, LEFT + 720.0));
    // The label is six points wide and needs more than its least width.
    assert!(close(words[3].x, words[2].end + 720.0), "{words:?}");
}

#[test]
fn old_documents_leave_out_the_leading_of_fonts() {
    let step = |settings| {
        let words = Document {
            settings,
            ..Document::text("<text:p>one</text:p><text:p>two</text:p>")
        }
        .words();
        word(&words, "two").y - word(&words, "one").y
    };
    const LEADING: &str = r#"<config:config-item config:name="AddExternalLeading" config:type="boolean">true</config:config-item>"#;
    const FORCED: &str = r#"<config:config-item config:name="AddExternalLeading" config:type="boolean">true</config:config-item><config:config-item config:name="UnxForceZeroExtLeading" config:type="boolean">false</config:config-item>"#;
    assert!(close(step(None), 276.0));
    assert!(close(step(Some(FORCED)), 276.0));
    assert!(close(step(Some(LEADING)), 266.0));
}

#[test]
fn tab_stops_past_the_margin_stand_at_it_unless_the_document_lets_them_out() {
    let last = |settings| {
        let document = Document {
            styles: [
                "",
                r#"<style:style style:name="T" style:family="paragraph"><style:paragraph-properties><style:tab-stops><style:tab-stop style:position="4.5in" style:type="right"/></style:tab-stops></style:paragraph-properties></style:style>"#,
            ],
            settings,
            ..Document::text(r#"<text:p text:style-name="T">a<text:tab/>end</text:p>"#)
        };
        word(&document.words(), "end").x
    };
    let out = r#"<config:config-item config:name="TabOverMargin" config:type="boolean">true</config:config-item>"#;
    assert!(last(None) < RIGHT);
    // Half an inch further.
    assert!(close(last(Some(out)), last(None) + 720.0));
}

#[test]
fn headers_page_numbers_and_breaks_follow_the_master_page() {
    let words = Document {
        styles: [
            "",
            r#"<style:style style:name="new" style:family="paragraph" style:master-page-name="Standard"><style:paragraph-properties style:page-number="8"/></style:style><style:style style:name="next" style:family="paragraph"><style:paragraph-properties fo:break-before="page"/></style:style>"#,
        ],
        master: r#"<style:header><text:p>page<text:tab/><text:page-number text:select-page="current">1</text:page-number></text:p></style:header>"#,
        ..Document::text(
            r#"<text:p>a</text:p><text:p text:style-name="next">b</text:p><text:p text:style-name="new">c</text:p>"#,
        )
    }
    .words();
    let on_page = |page: usize| {
        let mut own: Vec<_> = words.iter().filter(|word| word.page == page).collect();
        own.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        own.iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(on_page(0), ["page", "1", "a"]);
    assert_eq!(on_page(1), ["page", "2", "b"]);
    assert_eq!(on_page(2), ["page", "8", "c"]);
}

#[test]
fn cells_take_the_widths_of_their_columns() {
    let words = Document {
        styles: [
            "",
            r#"<style:style style:name="T" style:family="table"><style:table-properties style:width="3in" table:align="left"/></style:style><style:style style:name="A" style:family="table-column"><style:table-column-properties style:column-width="1in"/></style:style><style:style style:name="B" style:family="table-column"><style:table-column-properties style:column-width="2in"/></style:style><style:style style:name="C" style:family="table-cell"><style:table-cell-properties fo:padding="0.1in"/></style:style>"#,
        ],
        ..Document::text(
            r#"<table:table table:style-name="T"><table:table-column table:style-name="A"/><table:table-column table:style-name="B"/><table:table-row><table:table-cell table:style-name="C"><text:p>a</text:p></table:table-cell><table:table-cell table:style-name="C"><text:p>b</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell table:style-name="C" table:number-columns-spanned="2"><text:p>one two</text:p></table:table-cell><table:covered-table-cell/></table:table-row></table:table>"#,
        )
    }
    .words();
    assert!(close(word(&words, "a").x, LEFT + 144.0), "{words:?}");
    assert!(close(word(&words, "b").x, LEFT + 1440.0 + 144.0));
    assert_eq!(word(&words, "one").y, word(&words, "two").y);
}

#[test]
fn tables_show_cells_that_have_no_column() {
    let words = Document::text(
        "<table:table><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table>",
    )
    .words();
    let gap = word(&words, "b").x - word(&words, "a").x;
    assert!(close(gap, (RIGHT - LEFT) / 2.0), "{words:?}");
}

#[test]
fn pictures_take_a_share_of_the_line_and_keep_their_proportions() {
    let words = Document::text(
        r#"<text:p>above</text:p><text:p><draw:frame text:anchor-type="as-char" svg:width="1in" svg:height="0.25in" style:rel-width="50%" style:rel-height="scale"><draw:image><office:binary-data>iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==</office:binary-data></draw:image></draw:frame>beside</text:p>"#,
    )
    .words();
    let beside = word(&words, "beside");
    assert!(close(beside.x, LEFT + 2880.0), "{words:?}");
    let step = beside.y - word(&words, "above").y;
    assert!(step > 720.0 && step < 800.0, "{words:?}");
}

#[test]
fn frames_count_from_the_page_or_from_their_paragraph() {
    let frame = |anchor: &str, style: &str, text: &str| {
        format!(
            r#"<draw:frame draw:style-name="{style}" text:anchor-type="{anchor}" text:anchor-page-number="1" svg:x="0.5in" svg:y="2.5in" svg:width="1in"><draw:text-box fo:min-height="0.2in"><text:p>{text}</text:p></draw:text-box></draw:frame>"#
        )
    };
    let words = Document {
        styles: [
            "",
            r#"<style:style style:name="page" style:family="graphic"><style:graphic-properties style:vertical-pos="from-top" style:vertical-rel="page" style:horizontal-pos="from-left" style:horizontal-rel="page" style:wrap="run-through" fo:padding="0in" fo:border="none"/></style:style><style:style style:name="text" style:family="graphic"><style:graphic-properties style:vertical-pos="top" style:vertical-rel="paragraph" style:horizontal-pos="from-left" style:horizontal-rel="paragraph" style:wrap="run-through" fo:padding="0in" fo:border="none"/></style:style>"#,
        ],
        ..Document::text(format!(
            "{}<text:p>first</text:p><text:p>{}</text:p>",
            frame("page", "page", "fixed"),
            frame("paragraph", "text", "along")
        ))
    }
    .words();
    let fixed = word(&words, "fixed");
    assert!(close(fixed.x, 720.0), "{words:?}");
    assert!(fixed.y > 3600.0 && fixed.y < 3900.0, "{words:?}");
    let along = word(&words, "along");
    assert!(close(along.x, LEFT + 720.0), "{words:?}");
    let below = along.y - word(&words, "first").y;
    assert!(below > 200.0 && below < 350.0, "{words:?}");
}

#[test]
fn notes_and_formulas_are_in_the_text() {
    let words = Document::text(
        r#"<text:p>text<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation><text:note-body><text:p>remark</text:p></text:note-body></text:note></text:p><text:p><draw:frame text:anchor-type="as-char" svg:width="1in" svg:height="0.5in"><draw:object><math:math><math:mfrac><math:mi>over</math:mi><math:mi>under</math:mi></math:mfrac></math:math></draw:object></draw:frame></text:p>"#,
    )
    .words();
    let y = |text| word(&words, text).y;
    assert!(y("1remark") > 3500.0 && y("1remark") < 4320.0, "{words:?}");
    assert!(y("text1") > TOP && y("text1") < 1800.0, "{words:?}");
    assert!(y("over") < y("under"), "{words:?}");
}

#[test]
fn deleted_text_shows_while_the_change_is_open_and_comments_do_not() {
    let body = r#"<text:tracked-changes><text:changed-region text:id="c"><text:deletion><office:change-info><dc:creator>A</dc:creator><dc:date>2026-01-01T00:00:00</dc:date></office:change-info><text:p>gone</text:p></text:deletion></text:changed-region></text:tracked-changes><text:p>a<text:change text:change-id="c"/>b<office:annotation><text:p>note</text:p></office:annotation></text:p>"#;
    let document = Document::text(body);
    assert_eq!(texts(&document.words()), ["agoneb"]);
    let engine = Engine::builder().build();
    let (text, report) = engine
        .convert(
            document.build().as_bytes(),
            &ConvertOptions::new(Format::Txt),
        )
        .unwrap();
    assert_eq!(String::from_utf8(text).unwrap().trim_end(), "ab");
    assert_eq!(codes(report.diagnostics.iter()), ["odt.comment"]);
}

#[test]
fn slides_place_boxes_and_date_fields() {
    let slide = |name: &str, content: &str| {
        format!(
            r#"<draw:page draw:name="{name}" draw:master-page-name="Standard">{content}</draw:page>"#
        )
    };
    let frame = |y: &str, text: &str| {
        format!(
            r#"<draw:frame draw:style-name="plain" svg:x="1in" svg:y="{y}" svg:width="3in" svg:height="0.5in"><draw:text-box><text:p>{text}</text:p></draw:text-box></draw:frame>"#
        )
    };
    let body = slide(
        "One",
        &(frame("1in", "first") + &frame("2in", "<text:page-number/>")),
    ) + &slide(
        "Two",
        &(frame("1in", "<text:page-name/>") + &frame("2in", "<text:page-number/>")),
    );
    let words = Document {
        styles: [
            "",
            r#"<style:style style:name="plain" style:family="graphic"><style:graphic-properties draw:stroke="none" draw:fill="none" fo:padding="0in" draw:textarea-vertical-align="top"/></style:style>"#,
        ],
        master: r#"<draw:frame draw:style-name="plain" svg:x="0in" svg:y="3in" svg:width="3in" svg:height="0.5in"><draw:text-box><text:p>shared</text:p></draw:text-box></draw:frame>"#,
        ..Document::slides(body)
    }
    .words();
    let first = word(&words, "first");
    assert!(first.page == 0 && close(first.x, 1440.0), "{words:?}");
    assert!(first.y > 1440.0 && first.y < 1720.0, "{words:?}");
    let on_page = |page: usize| {
        let mut own: Vec<_> = words.iter().filter(|word| word.page == page).collect();
        own.sort_by(|a, b| a.y.total_cmp(&b.y));
        own.iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(on_page(0), ["first", "1", "shared"]);
    assert_eq!(on_page(1), ["Two", "2", "shared"]);
}

#[test]
fn slides_share_the_usual_style_and_give_their_date_to_the_master() {
    let slides = Document {
        styles: [
            r#"<style:style style:name="standard" style:family="graphic"><style:graphic-properties fo:padding="0in"/><style:paragraph-properties fo:margin-left="0.5in"/></style:style>"#,
            "",
        ],
        master: r#"<draw:frame svg:x="1in" svg:y="3in" svg:width="3in" svg:height="0.5in" presentation:class="date-time"><draw:text-box><text:p><presentation:date-time/></text:p></draw:text-box></draw:frame>"#,
        ..Document::slides("")
    };
    let shared = slides.build();
    let root = &shared[..=shared.find('>').unwrap()];
    let content = format!(
        r#"{root}<office:automatic-styles><number:date-style style:name="D"><number:year number:style="long"/><number:text>/</number:text><number:day/></number:date-style></office:automatic-styles>
<office:body><office:presentation><presentation:date-time-decl presentation:name="now" presentation:source="current-date" style:data-style-name="D"/><draw:page draw:master-page-name="Standard" presentation:use-date-time-name="now"><draw:frame svg:x="1in" svg:y="1in" svg:width="3in" svg:height="0.5in"><draw:text-box><text:p>text</text:p></draw:text-box></draw:frame></draw:page></office:presentation></office:body></office:document>"#
    );
    let kind = "application/vnd.oasis.opendocument.presentation";
    let words = slides.words_of(&zip(vec![
        ("mimetype".into(), kind.to_owned()),
        ("content.xml".into(), content),
        ("styles.xml".into(), shared),
    ]));
    assert_eq!(texts(&words), ["2026/23", "text"]);
    assert!(words.iter().all(|w| close(w.x, 2160.0)), "{words:?}");
}
