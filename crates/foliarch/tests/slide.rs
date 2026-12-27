//! What the pages of presentations show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Word, find_words, outline, word, zip};
use foliarch::layout::{FontLibrary, Item, Layout, layout_presentation};
use foliarch::{ConvertOptions, Engine, Format, Moment};
use foliarch_core::drawing::Paint;
use foliarch_core::word::{LinkTarget, Rgb};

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
    /// Parts that every slide refers to: type of the relationship, name and
    /// content.
    parts: Vec<(&'static str, &'static str, String)>,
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
            targets.extend(self.parts.iter().map(|(kind, name, _)| (*kind, *name)));
            files.push((name.clone(), part("sld", attributes, objects, rest)));
            files.push((format!("_rels/{name}.rels"), related(&targets)));
            list += &format!(r#"<p:sldId id="{}" r:id="s{}"/>"#, 256 + i, i + 1);
        }
        let targets: Vec<_> = slides.iter().map(|name| ("slide", name.as_str())).collect();
        files.push(("presentation.xml".into(), format!(r#"<p:presentation {names}><p:sldIdLst>{list}</p:sldIdLst><p:sldSz cx="9144000" cy="4572000"/></p:presentation>"#)));
        files.push(("_rels/presentation.xml.rels".into(), related(&targets)));
        let parts = self.parts.iter().cloned();
        files.extend(parts.map(|(_, name, content)| (name.to_owned(), content)));
        zip(files)
    }

    /// Pages as printed on 2026-12-23.
    fn pages(&self) -> Layout<'static> {
        self.lay_out().0
    }

    /// The pages, and the codes of what was not reproduced exactly.
    fn lay_out(&self) -> (Layout<'static>, Vec<&'static str>) {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        let now = Moment::parse("2026-12-23T00:05").unwrap();
        let options = ConvertOptions::new(Format::Pdf).now(now);
        let (slides, read) = engine.read_presentation(&self.build(), &options).unwrap();
        let (layout, placed) =
            layout_presentation(&slides, &LIBRARY, engine.limits(), false).unwrap();
        (layout, common::codes(read.iter().chain(&placed)))
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
    }

    /// What people who do not see the slides get to read.
    fn outline(&self) -> String {
        let engine = Engine::builder().build();
        let options = ConvertOptions::new(Format::Pdf);
        let (slides, _) = engine.read_presentation(&self.build(), &options).unwrap();
        let library = FontLibrary::new(true, &[""; 0]).unwrap();
        let (layout, _) = layout_presentation(&slides, &library, engine.limits(), true).unwrap();
        outline(&layout)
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

/// A slide with a diagram of 10 by 5 inches that has no stored drawing. `tree`
/// has the texts with their depth, `parts` the parts that the layout made: name,
/// index of the part around it, index of the text that it belongs to, and
/// whether it shows that. The text 0 is the whole diagram.
fn diagram(tree: &[(usize, &str)], parts: &[(&str, usize, usize, bool)], layout: &str) -> Deck {
    let names =
        format!(r#"xmlns:d="{OPEN}/drawingml/2006/diagram" xmlns:a="{OPEN}/drawingml/2006/main""#);
    let mut points = r#"<d:pt modelId="0" type="doc"/>"#.to_owned();
    let mut links = String::new();
    // The last text of each depth.
    let mut above = vec![0];
    for (i, (depth, text)) in tree.iter().enumerate() {
        let (id, text) = (i + 1, paragraph("", text));
        points += &format!(r#"<d:pt modelId="{id}"><d:t><a:bodyPr/>{text}</d:t></d:pt>"#);
        points += &format!(r#"<d:pt modelId="t{id}" type="sibTrans"/>"#);
        above.truncate(*depth);
        links += &format!(
            r#"<d:cxn srcId="{}" destId="{id}" srcOrd="{i}" sibTransId="t{id}"/>"#,
            above[depth - 1]
        );
        above.push(id);
    }
    for (i, (name, around, text, shows)) in parts.iter().enumerate() {
        // Space belongs to the way to the next text.
        let of = if *name == "space" { "t" } else { "" };
        points += &format!(
            r#"<d:pt modelId="p{i}" type="pres"><d:prSet presAssocID="{of}{text}" presName="{name}"/></d:pt>"#
        );
        if i > 0 {
            links += &format!(
                r#"<d:cxn type="presParOf" srcId="p{around}" destId="p{i}" srcOrd="{i}"/>"#
            );
        }
        if *shows {
            links += &format!(r#"<d:cxn type="presOf" srcId="{text}" destId="p{i}"/>"#);
        }
    }
    let data = format!(
        "<d:dataModel {names}><d:ptLst>{points}</d:ptLst><d:cxnLst>{links}</d:cxnLst></d:dataModel>"
    );
    let style = r#"<d:styleLbl name="node1"><d:style><a:lnRef idx="0"/><a:fillRef idx="1"/><a:effectRef idx="0"/><a:fontRef idx="minor"/></d:style></d:styleLbl>"#;
    let colors = r#"<d:styleLbl name="node1"><d:fillClrLst meth="repeat"><a:schemeClr val="accent1"/></d:fillClrLst><d:txFillClrLst><a:schemeClr val="accent2"/></d:txFillClrLst></d:styleLbl>"#;
    let frame = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="d"/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="0"/><a:ext cx="9144000" cy="4572000"/></p:xfrm><a:graphic><a:graphicData uri="{OPEN}/drawingml/2006/diagram"><d:relIds {names} r:dm="data" r:lo="rules" r:qs="quick" r:cs="colors"/></a:graphicData></a:graphic></p:graphicFrame>"#
    );
    Deck {
        parts: vec![
            ("diagramData", "data.xml", data),
            (
                "diagramLayout",
                "rules.xml",
                format!("<d:layoutDef {names}>{layout}</d:layoutDef>"),
            ),
            (
                "diagramQuickStyle",
                "quick.xml",
                format!("<d:styleDef {names}>{style}</d:styleDef>"),
            ),
            (
                "diagramColors",
                "colors.xml",
                format!("<d:colorsDef {names}>{colors}</d:colorsDef>"),
            ),
        ],
        ..Deck::new(frame)
    }
}

/// Boxes with text, as wide as the diagram and half as high, and gaps half as
/// wide as a box.
fn row(algorithm: &str) -> Deck {
    let layout = format!(
        r#"<d:layoutNode name="row"><d:alg type="{algorithm}"/><d:constrLst>
        <d:constr type="w" for="ch" forName="box" refType="w"/>
        <d:constr type="h" for="ch" forName="box" refType="h" fact="0.5"/>
        <d:constr type="w" for="ch" forName="space" refType="w" refFor="ch" refForName="box" fact="0.5"/>
        <d:constr type="primFontSz" for="ch" ptType="node" op="equ" val="65"/>
        </d:constrLst><d:forEach axis="ch" ptType="node">
        <d:layoutNode name="box"><d:alg type="tx"/><d:shape type="rect"/><d:presOf axis="self"/></d:layoutNode>
        <d:forEach axis="followSib" ptType="sibTrans" cnt="1"><d:layoutNode name="space"><d:alg type="sp"/></d:layoutNode></d:forEach>
        </d:forEach></d:layoutNode>"#
    );
    let parts = [
        ("row", 0, 0, false),
        ("box", 0, 1, true),
        ("space", 0, 1, false),
        ("box", 0, 2, true),
    ];
    diagram(&[(1, "short"), (1, "considerably")], &parts, &layout)
}

#[test]
fn a_diagram_without_a_drawing_follows_its_layout() {
    let (layout, codes) = row("lin").lay_out();
    assert_eq!(codes, ["docx.diagram-layout"]);
    // Two boxes and the half between them share 14400 twips.
    let boxes = [[0, 1800, 5760, 3600], [8640, 1800, 5760, 3600]];
    assert_eq!(fills(&layout, 0), boxes.map(|area| (RED, area)));
    // The longer text decides the size of both.
    let words = find_words(&layout);
    let long = word(&words, "considerably");
    assert!(long.x > 8640.0 && long.end < 14_400.0, "{long:?}");
    assert!(long.end - long.x > 0.75 * 5760.0, "{long:?}");
    let look = look_of(&layout, "considerably");
    assert_eq!(look.0, GREEN);
    assert_eq!(look_of(&layout, "short"), look);
}

#[test]
fn a_diagram_with_an_unknown_layout_is_reported() {
    let (layout, codes) = row("spiral").lay_out();
    assert_eq!(codes, ["docx.diagram"]);
    assert!(layout.pages[0].items.is_empty());
}

#[test]
fn the_branches_of_a_diagram_are_below_the_middle_of_their_root() {
    let layout = r#"<d:layoutNode name="all"><d:alg type="hierChild"/><d:constrLst>
        <d:constr type="w" for="des" forName="box" val="40"/>
        <d:constr type="h" for="des" forName="box" refType="w" refFor="des" refForName="box" fact="0.5"/>
        <d:constr type="sp" for="des" forName="branch" refType="h" refFor="des" refForName="box"/>
        <d:constr type="sibSp" for="des" forName="below" refType="w" refFor="des" refForName="box" fact="0.5"/>
        </d:constrLst><d:forEach name="again" axis="ch" ptType="node">
        <d:layoutNode name="branch"><d:alg type="hierRoot"/>
        <d:layoutNode name="box"><d:alg type="tx"/><d:shape type="rect"/><d:presOf axis="self"/></d:layoutNode>
        <d:layoutNode name="below"><d:alg type="hierChild"/><d:forEach ref="again"/></d:layoutNode>
        </d:layoutNode></d:forEach></d:layoutNode>"#;
    let parts = [
        ("all", 0, 0, false),
        ("branch", 0, 1, false),
        ("box", 1, 1, true),
        ("below", 1, 1, false),
        ("branch", 3, 2, false),
        ("box", 4, 2, true),
        ("branch", 3, 3, false),
        ("box", 6, 3, true),
        ("branch", 3, 4, false),
        ("box", 8, 4, true),
    ];
    let tree = [(1, "root"), (2, "a"), (2, "b"), (2, "c")];
    let layout = diagram(&tree, &parts, layout).pages();
    let areas: Vec<_> = fills(&layout, 0).iter().map(|(_, area)| *area).collect();
    let [root, a, b, c] = areas[..] else {
        panic!("{areas:?}")
    };
    let is_near = |a: i32, b: i32| (a - b).abs() <= 2;
    // The root is above the second of three branches.
    assert!(is_near(root[0], b[0]), "{areas:?}");
    assert!(is_near(a[1], root[1] + 2 * root[3]), "{areas:?}");
    assert!([b, c].iter().all(|area| area[1] == a[1]), "{areas:?}");
    // A gap of half a box is between them.
    for [left, right] in [[a, b], [b, c]] {
        assert!(is_near(2 * (right[0] - left[0]), 3 * a[2]), "{areas:?}");
    }
    let words = find_words(&layout);
    assert!(word(&words, "a").x > a[0] as f32 && word(&words, "a").end < b[0] as f32);
}

#[test]
fn diagrams_that_need_endless_work_are_reported() {
    // The size of each box depends in two ways on that around it.
    const DEPTH: usize = 60;
    let names: Vec<_> = (0..=DEPTH).map(|i| format!("box{i}")).collect();
    let boxes = names[..DEPTH].iter().rev();
    let text = format!(
        r#"<d:layoutNode name="box{DEPTH}"><d:alg type="tx"/><d:shape type="rect"/></d:layoutNode>"#
    );
    let layout = boxes.fold(text, |inner, name| {
        format!(
            r#"<d:layoutNode name="{name}"><d:alg type="composite"><d:param type="ar" val="1.3"/></d:alg>{inner}</d:layoutNode>"#
        )
    });
    let parts = names.iter().enumerate();
    let parts: Vec<_> = parts
        .map(|(i, name)| (name.as_str(), i.saturating_sub(1), i.min(1), i == DEPTH))
        .collect();
    let (_, codes) = diagram(&[(1, "x")], &parts, &layout).lay_out();
    assert_eq!(codes, ["docx.diagram"]);
}

#[test]
fn a_slide_is_read_from_its_title_through_its_lists_and_tables() {
    let place = Some([0, 0, 30, 10]);
    let item = |level: u8, bullet: &str, text: &str| {
        let props = format!(
            r#"<a:pPr lvl="{level}" marL="{0}" indent="-100000">{bullet}</a:pPr>"#,
            200_000 * (i32::from(level) + 1)
        );
        paragraph(&props, text)
    };
    let sign = r#"<a:buChar char="•"/>"#;
    let number = r#"<a:buAutoNum type="arabicPeriod"/>"#;
    let list = [
        item(0, sign, "one"),
        item(1, number, "deep"),
        item(0, sign, "two"),
    ];
    let cell = |text: &str| {
        format!(
            "<a:tc><a:txBody><a:bodyPr/>{}</a:txBody></a:tc>",
            paragraph("", text)
        )
    };
    let table = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="t"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="2000000"/><a:ext cx="2000000" cy="800000"/></p:xfrm><a:graphic><a:graphicData uri="{OPEN}/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1"/><a:tblGrid><a:gridCol w="1000000"/><a:gridCol w="1000000"/></a:tblGrid><a:tr h="400000">{}{}</a:tr><a:tr h="400000">{}{}</a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        cell("h1"),
        cell("h2"),
        cell("a"),
        cell("b"),
    );
    let link = shape("", place, "", &(PLAIN.to_owned() + &paragraph("", "go"))).replace(
        r#"<p:cNvPr id="2" name="a"/>"#,
        r#"<p:cNvPr id="2" name="a"><a:hlinkClick r:id="s1"/></p:cNvPr>"#,
    );
    let link = link.replace(
        "<a:hlinkClick",
        r#"<a:hlinkClick action="ppaction://hlinksldjump""#,
    );
    let deck = Deck {
        master: shape(
            "",
            place,
            "",
            &(PLAIN.to_owned() + &paragraph("", "on every slide")),
        ),
        ..Deck::new(
            [
                shape("", place, "", &(PLAIN.to_owned() + &list.concat())),
                shape(
                    r#"<p:ph type="title"/>"#,
                    place,
                    "",
                    &(PLAIN.to_owned() + &paragraph("", "Plan")),
                ),
                table,
                shape(
                    r#"<p:ph type="sldNum"/>"#,
                    place,
                    "",
                    &(PLAIN.to_owned() + &paragraph("", "7")),
                ),
                link,
            ]
            .concat(),
        )
    };
    assert_eq!(
        deck.outline(),
        "Section(H1(Plan)L(LI(Lbl(• )Body(P(one)L(LI(Lbl(1. )Body(P(deep))))))LI(Lbl(• )Body(P(two))))\
         Table(Head(TR(THColumn(P(h1))THColumn(P(h2))))Rows(TR(TD1x1(P(a))TD1x1(P(b)))))P(Link(go)))"
    );
}
