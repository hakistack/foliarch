//! What the pages of presentations show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Word, find_words, word, zip};
use folio::layout::{FontLibrary, Item, Layout, layout_presentation};
use folio::{ConvertOptions, Engine, Format, Moment};
use folio_core::drawing::Paint;
use folio_core::word::{LinkTarget, Rgb};

const OPEN: &str = "http://schemas.openxmlformats.org";
const RED: Rgb = Rgb(0xFF, 0, 0);
const GREEN: Rgb = Rgb(0, 0xFF, 0);
const BLUE: Rgb = Rgb(0, 0, 0xFF);

/// Text in the middle of nowhere without distances around it.
const PLAIN: &str = r#"<a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#;

/// A presentation of 10 by 5 inches, whose theme has red as `accent1`, green as
/// `accent2` and Liberation Sans.
#[derive(Default)]
struct Deck {
    /// Objects of each slide, attributes of `sld` and what follows `cSld`.
    slides: Vec<(String, &'static str, &'static str)>,
    layout: String,
    master: String,
    /// What follows `cSld` in the master after its colour map.
    styles: &'static str,
}

impl Deck {
    fn new(objects: impl Into<String>) -> Self {
        Self {
            slides: vec![(objects.into(), "", "")],
            ..Default::default()
        }
    }

    fn slide(mut self, objects: impl Into<String>, attributes: &'static str) -> Self {
        self.slides.push((objects.into(), attributes, ""));
        self
    }

    fn build(&self) -> Vec<u8> {
        let kinds = format!("{OPEN}/officeDocument/2006/relationships");
        let package = format!("{OPEN}/package/2006");
        let names = format!(
            r#"xmlns:p="{OPEN}/presentationml/2006/main" xmlns:a="{OPEN}/drawingml/2006/main" xmlns:r="{kinds}""#
        );
        let related = |list: &[(&str, &str)]| {
            let list: String = list
                .iter()
                .map(|(kind, target)| {
                    let id = target.trim_end_matches(".xml");
                    format!(r#"<Relationship Id="{id}" Type="{kinds}/{kind}" Target="{target}"/>"#)
                })
                .collect();
            format!(r#"<Relationships xmlns="{package}/relationships">{list}</Relationships>"#)
        };
        let part = |kind: &str, attributes: &str, objects: &str, rest: &str| {
            format!(
                "<p:{kind} {names} {attributes}><p:cSld><p:spTree>{objects}</p:spTree></p:cSld>{rest}</p:{kind}>"
            )
        };
        let office = "application/vnd.openxmlformats-officedocument.presentationml";
        let map = r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;
        let font = r#"<a:latin typeface="Liberation Sans"/><a:ea typeface=""/><a:cs typeface=""/>"#;
        let color =
            |name: &str, value: &str| format!(r#"<a:{name}><a:srgbClr val="{value}"/></a:{name}>"#);
        let colors = color("dk1", "000000")
            + &color("lt1", "FFFFFF")
            + &color("accent1", "FF0000")
            + &color("accent2", "00FF00")
            + &color("hlink", "0000FF");
        let mut files = vec![
            (
                "[Content_Types].xml".to_owned(),
                format!(
                    r#"<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/presentation.xml" ContentType="{office}.presentation.main+xml"/></Types>"#
                ),
            ),
            (
                "_rels/.rels".to_owned(),
                related(&[("officeDocument", "presentation.xml")]),
            ),
            (
                "layout.xml".to_owned(),
                part("sldLayout", "", &self.layout, ""),
            ),
            (
                "_rels/layout.xml.rels".to_owned(),
                related(&[("slideMaster", "master.xml")]),
            ),
            (
                "master.xml".to_owned(),
                part(
                    "sldMaster",
                    "",
                    &self.master,
                    &format!("{map}{}", self.styles),
                ),
            ),
            (
                "_rels/master.xml.rels".to_owned(),
                related(&[("theme", "theme.xml")]),
            ),
            (
                "theme.xml".to_owned(),
                format!(
                    r#"<a:theme {names}><a:themeElements><a:clrScheme>{colors}</a:clrScheme><a:fontScheme><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
                ),
            ),
        ];
        let slides: Vec<_> = (1..=self.slides.len())
            .map(|i| format!("s{i}.xml"))
            .collect();
        let mut list = String::new();
        for (i, (name, (objects, attributes, rest))) in slides.iter().zip(&self.slides).enumerate()
        {
            let mut targets = vec![("slideLayout", "layout.xml")];
            targets.extend(slides.iter().map(|name| ("slide", name.as_str())));
            files.push((name.clone(), part("sld", attributes, objects, rest)));
            files.push((format!("_rels/{name}.rels"), related(&targets)));
            list += &format!(r#"<p:sldId id="{}" r:id="s{}"/>"#, 256 + i, i + 1);
        }
        let targets: Vec<_> = slides.iter().map(|name| ("slide", name.as_str())).collect();
        files.push(("presentation.xml".into(), format!(r#"<p:presentation {names}><p:sldIdLst>{list}</p:sldIdLst><p:sldSz cx="9144000" cy="4572000"/></p:presentation>"#)));
        files.push(("_rels/presentation.xml.rels".into(), related(&targets)));
        zip(files)
    }

    /// Pages as printed on 2026-12-23.
    fn pages(&self) -> Layout<'static> {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        let now = Moment::parse("2026-12-23T00:05").unwrap();
        let options = ConvertOptions::new(Format::Pdf).now(now);
        let (slides, _) = engine.read_presentation(&self.build(), &options).unwrap();
        let (layout, _) = layout_presentation(&slides, &LIBRARY, engine.limits()).unwrap();
        layout
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
    }
}

/// A shape: its placeholder, what `spPr` holds after the place, and its text.
/// The place is in tenths of an inch.
fn shape(placeholder: &str, place: Option<[i32; 4]>, look: &str, text: &str) -> String {
    let place = place.map(|place| {
        let [x, y, width, height] = place.map(|v| v * 91_440);
        format!(r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/></a:xfrm>"#)
    });
    let place = place.unwrap_or_default();
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="a"/><p:cNvSpPr/><p:nvPr>{placeholder}</p:nvPr></p:nvSpPr><p:spPr>{place}{look}</p:spPr><p:txBody>{text}</p:txBody></p:sp>"#
    )
}

fn paragraph(props: &str, text: &str) -> String {
    format!("<a:p>{props}<a:r><a:rPr/><a:t>{text}</a:t></a:r></a:p>")
}

/// Colours and areas of rectangles on a page, from the lowest.
fn fills(layout: &Layout, page: usize) -> Vec<(Rgb, [i32; 4])> {
    let items = layout.pages[page].items.iter();
    items
        .filter_map(|item| match item {
            Item::Path(area, outline) => {
                let Paint::Solid(color) = outline.fill.as_ref()?.paint else {
                    return None;
                };
                let area = [area.x, area.y, area.width, area.height];
                Some((color, area.map(|v| v.round() as i32)))
            }
            _ => None,
        })
        .collect()
}

/// Colour and size of the text that starts with a word.
fn look_of(layout: &Layout, text: &str) -> (Rgb, f32) {
    let mut items = layout.pages.iter().flat_map(|page| &page.items);
    let run = items.find_map(|item| match item {
        Item::Text(run) if run.text.starts_with(text) => Some(run),
        _ => None,
    });
    let run = run.unwrap();
    (run.color, run.size)
}

const RED_FILL: &str = r#"<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>"#;
const GREEN_FILL: &str = r#"<a:solidFill><a:schemeClr val="accent2"/></a:solidFill>"#;

#[test]
fn placeholders_take_what_they_lack_from_the_layout_and_then_the_master() {
    let body = r#"<p:ph type="body" idx="1"/>"#;
    let style = |level: &str| format!("{PLAIN}<a:lstStyle>{level}</a:lstStyle>");
    let deck = Deck {
        master: shape(
            r#"<p:ph type="body" idx="7"/>"#,
            Some([0, 0, 10, 10]),
            RED_FILL,
            &(style(r#"<a:lvl1pPr algn="r"><a:defRPr sz="3000" b="1"/></a:lvl1pPr>"#)
                + &paragraph("", "prompt")),
        ),
        layout: shape(
            body,
            Some([10, 10, 40, 20]),
            "",
            &(style(r#"<a:lvl1pPr><a:defRPr sz="2000"/></a:lvl1pPr>"#) + &paragraph("", "prompt")),
        ),
        styles: r#"<p:txStyles><p:bodyStyle><a:lvl1pPr algn="ctr"><a:defRPr sz="4000"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></a:defRPr></a:lvl1pPr></p:bodyStyle></p:txStyles>"#,
        ..Deck::new(shape(
            r#"<p:ph idx="1"/>"#,
            None,
            "",
            &format!("<a:bodyPr/>{}", paragraph("", "own")),
        ))
    };
    let layout = deck.pages();
    let words = find_words(&layout);
    // The prompts of the placeholders are not printed.
    assert_eq!(words.len(), 1);
    // At the right of the area of the layout.
    assert!((words[0].end - 7200.0).abs() < 2.0, "{:?}", words[0]);
    assert_eq!(look_of(&layout, "own"), (GREEN, 400.0));
    assert_eq!(fills(&layout, 0), [(RED, [1440, 1440, 5760, 2880])]);
}

#[test]
fn the_style_of_a_shape_ranks_above_the_placeholder_it_follows() {
    let title = r#"<p:ph type="title"/>"#;
    let style = r#"</p:spPr><p:style><a:lnRef idx="0"/><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef></p:style><p:spPr>"#;
    let slide = shape(title, None, "", &paragraph("", "x"));
    let deck = Deck {
        master: shape(title, Some([0, 0, 10, 10]), "<a:noFill/>", ""),
        ..Deck::new(slide.replacen("</p:spPr>", &style.replace("<p:spPr>", ""), 1))
    };
    assert_eq!(fills(&deck.pages(), 0), [(RED, [0, 0, 1440, 1440])]);
}

#[test]
fn slides_can_give_other_meanings_to_the_colours_of_the_master() {
    let square = shape("", Some([0, 0, 10, 10]), RED_FILL, "");
    let mut deck = Deck::new(square.clone()).slide(square.clone(), r#"showMasterSp="0""#);
    deck.master = shape("", Some([50, 0, 10, 10]), GREEN_FILL, "");
    deck.slides[1].2 = r#"<p:clrMapOvr><a:overrideClrMapping bg1="dk1" tx1="lt1" bg2="lt2" tx2="dk2" accent1="accent2" accent2="accent1" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/></p:clrMapOvr>"#;
    let layout = deck.pages();
    let area = [0, 0, 1440, 1440];
    assert_eq!(
        fills(&layout, 0),
        [(GREEN, [7200, 0, 1440, 1440]), (RED, area)]
    );
    assert_eq!(fills(&layout, 1), [(GREEN, area)]);
}

#[test]
fn list_items_hang_and_numbers_go_on_after_deeper_levels() {
    let item = |level: usize, bullet: &str, text: &str| {
        let props = format!(
            r#"<a:pPr lvl="{level}" marL="{}" indent="-457200">{bullet}</a:pPr>"#,
            457_200 * (level + 1)
        );
        paragraph(&props, text)
    };
    let number = r#"<a:buAutoNum type="arabicPeriod"/>"#;
    let deck = Deck::new(shape(
        "",
        Some([10, 0, 30, 40]),
        "",
        &(PLAIN.to_owned()
            + &item(0, number, "first and a text that needs another line")
            + &item(1, r#"<a:buChar char="+"/>"#, "deeper")
            + &item(0, number, "second")
            + &item(0, "<a:buNone/>", "plain")),
    ));
    let words = deck.words();
    let at = |text| word(&words, text).x.round() as i32;
    assert_eq!([at("1."), at("first")], [1440, 2160]);
    assert_eq!([at("+"), at("deeper")], [2160, 2880]);
    assert_eq!([at("2."), at("second")], [1440, 2160]);
    // Without a bullet, only the first line starts further to the left.
    assert_eq!(at("plain"), 1440);
    let second_line = words.iter().find(|word| word.y > words[0].y).unwrap();
    assert_eq!(second_line.x.round() as i32, 2160);
}

#[test]
fn text_that_was_shrunk_to_its_shape_has_whole_points() {
    let text = |fit: &str| {
        let body = format!("<a:bodyPr>{fit}</a:bodyPr>");
        let text = r#"<a:p><a:r><a:rPr sz="2500"/><a:t>small</a:t></a:r></a:p>"#;
        Deck::new(shape("", Some([0, 0, 30, 10]), "", &(body + text))).pages()
    };
    let shrunk = text(r#"<a:normAutofit fontScale="90000"/>"#);
    // 90% of 25 points is 22.5 points.
    assert_eq!(look_of(&shrunk, "small").1, 460.0);
    assert_eq!(look_of(&text("<a:normAutofit/>"), "small").1, 500.0);
}

#[test]
fn tables_have_the_styles_of_office() {
    let cell = |props: &str, text: &str| {
        format!(
            "<a:tc><a:txBody><a:bodyPr/>{}</a:txBody>{props}</a:tc>",
            paragraph("", text)
        )
    };
    let own = format!("<a:tcPr>{GREEN_FILL}</a:tcPr>");
    let rows: String = [
        cell("", "head") + &cell("", "right"),
        cell("", "body") + &cell(&own, "own"),
        cell("", "total") + &cell("", "sum"),
    ]
    .iter()
    .map(|cells| format!(r#"<a:tr h="914400">{cells}</a:tr>"#))
    .collect();
    // "Medium Style 1 - Accent 1".
    let table = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="t"/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="1828800" cy="2743200"/></p:xfrm><a:graphic><a:graphicData><a:tbl><a:tblPr firstRow="1" lastRow="1"><a:tableStyleId>{{B301B821-A1FF-4177-AEE7-76D212191A09}}</a:tableStyleId></a:tblPr><a:tblGrid><a:gridCol w="914400"/><a:gridCol w="914400"/></a:tblGrid>{rows}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#
    );
    let layout = Deck::new(table).pages();
    let white = Rgb(0xFF, 0xFF, 0xFF);
    let fills: Vec<_> = fills(&layout, 0)
        .into_iter()
        .map(|(color, _)| color)
        .collect();
    assert_eq!(fills, [RED, RED, white, GREEN, white, white]);
    assert_eq!(look_of(&layout, "head").0, white);
    // The line above the totals is double: two of a third of 4 points each.
    let lines = layout.pages[0].items.iter().filter_map(|item| match item {
        Item::Path(area, outline) => Some((area, outline.stroke?)),
        _ => None,
    });
    let near: Vec<_> = lines
        .filter(|(area, stroke)| {
            area.x == 0.0 && area.height == 0.0 && (stroke.width - 80.0 / 3.0).abs() < 0.1
        })
        .map(|(area, _)| area.y.round() as i32)
        .collect();
    let line = 2880.0;
    let part = 80.0 / 3.0;
    let expected = [line - part, line + part].map(|y: f32| y.round() as i32);
    assert!(near.starts_with(&expected), "{near:?}");
}

#[test]
fn hidden_slides_are_not_printed_but_count() {
    let number =
        format!(r#"{PLAIN}<a:p><a:fld id="{{1}}" type="slidenum"><a:t>9</a:t></a:fld></a:p>"#);
    let number = shape("", Some([0, 0, 10, 10]), "", &number);
    let link = r#"<a:p><a:r><a:rPr><a:hlinkClick r:id="s3" action="ppaction://hlinksldjump"/></a:rPr><a:t>next</a:t></a:r></a:p>"#;
    let link = shape("", Some([0, 0, 10, 10]), "", link);
    let deck = Deck::new(link)
        .slide(
            shape("", Some([0, 0, 10, 10]), "", &paragraph("", "secret")),
            r#"show="0""#,
        )
        .slide(number, "");
    let layout = deck.pages();
    assert_eq!(layout.pages.len(), 2);
    let words = find_words(&layout);
    let words: Vec<_> = words.iter().map(|word| (word.page, &*word.text)).collect();
    assert_eq!(words, [(0, "next"), (1, "3")]);
    assert_eq!(look_of(&layout, "next").0, BLUE);
    let target = layout.pages[0].items.iter().find_map(|item| match item {
        Item::Link(_, target) => Some(&**target),
        _ => None,
    });
    let Some(LinkTarget::Bookmark(name)) = target else {
        panic!("no link to a slide: {target:?}");
    };
    assert_eq!(layout.bookmarks[name].page, 1);
}

#[test]
fn dates_are_those_of_the_conversion_where_their_format_is_known() {
    let date = |language: &str, kind: &str| {
        let text = format!(
            r#"{PLAIN}<a:p><a:fld id="{{1}}" type="{kind}"><a:rPr lang="{language}"/><a:t>stored</a:t></a:fld></a:p>"#
        );
        let words = Deck::new(shape("", Some([0, 0, 50, 10]), "", &text)).words();
        let words: Vec<_> = words.into_iter().map(|word| word.text).collect();
        words.join(" ")
    };
    assert_eq!(date("en-US", "datetime1"), "12/23/2026");
    assert_eq!(date("es-ES", "datetimeFigureOut"), "23/12/2026");
    assert_eq!(date("en-US", "datetime12"), "12:05 AM");
    assert_eq!(date("fi-FI", "datetime1"), "stored");
    assert_eq!(date("es-ES", "datetime3"), "stored");
}

#[test]
fn text_output_has_the_slides_without_what_they_share() {
    let text = |text: &str| shape("", Some([0, 0, 10, 10]), "", &paragraph("", text));
    let mut deck = Deck::new(text("one") + &text("two")).slide(text("three"), "");
    deck.master = text("brand");
    let options = ConvertOptions::new(Format::Txt);
    let engine = Engine::builder().build();
    let (out, _) = engine.convert(&deck.build(), &options).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "one\ntwo\n\nthree\n");
}
