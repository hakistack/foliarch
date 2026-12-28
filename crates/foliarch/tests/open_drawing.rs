//! What OpenDocument drawings show, and where.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::{Word, close, codes, find_words, flatten_pages, word, zip};
use foliarch::layout::{FontLibrary, Item, Layout, layout_presentation};
use foliarch::{ConvertOptions, Diagnostics, Engine, Format, Limits};
use foliarch_core::drawing::PathCommand;
use foliarch_core::word::Rgb;

/// Twips in a centimetre.
const CM: f32 = 566.929;
const MIME: &str = "application/vnd.oasis.opendocument.graphics";

/// A drawing in a single XML file on pages of 20 by 10 cm.
#[derive(Default)]
struct Drawing {
    /// Styles and page layouts.
    styles: &'static str,
    /// Master pages, and the layers before them.
    masters: &'static str,
    body: String,
}

impl Drawing {
    /// One page with these objects.
    fn page(styles: &'static str, content: impl AsRef<str>) -> Self {
        Self {
            styles,
            masters: "",
            body: format!(
                r#"<draw:page draw:master-page-name="Default">{}</draw:page>"#,
                content.as_ref()
            ),
        }
    }

    fn build(&self) -> String {
        let names: String = [
            ("office", "office"),
            ("style", "style"),
            ("text", "text"),
            ("draw", "drawing"),
            ("dr3d", "dr3d"),
            ("fo", "xsl-fo-compatible"),
            ("svg", "svg-compatible"),
            ("table", "table"),
        ]
        .iter()
        .map(|(name, uri)| {
            format!(r#" xmlns:{name}="urn:oasis:names:tc:opendocument:xmlns:{uri}:1.0""#)
        })
        .collect();
        let Self {
            styles,
            masters,
            body,
        } = self;
        format!(
            r#"<office:document{names} office:mimetype="{MIME}" office:version="1.3">
<office:styles><style:default-style style:family="graphic"><style:graphic-properties fo:wrap-option="no-wrap"/><style:text-properties fo:font-family="Liberation Sans" fo:font-size="12pt"/></style:default-style><draw:marker draw:name="Notched" svg:viewBox="0 0 20 30" svg:d="M10 0l10 30-10-10-10 10z"/></office:styles>
<office:automatic-styles><style:page-layout style:name="P"><style:page-layout-properties fo:page-width="20cm" fo:page-height="10cm" fo:margin="1cm"/></style:page-layout>{styles}</office:automatic-styles>
<office:master-styles>{masters}<style:master-page style:name="Default" style:page-layout-name="P"/></office:master-styles>
<office:body><office:drawing>{body}</office:drawing></office:body></office:document>"#
        )
    }

    fn layout(&self) -> (Layout<'static>, Diagnostics) {
        layout(&self.build())
    }

    fn outlines(&self) -> Vec<Outline> {
        let (layout, _) = self.layout();
        let mut out = Vec::new();
        for page in &layout.pages {
            outlines(&page.items, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &mut out);
        }
        out
    }

    fn words(&self) -> Vec<Word> {
        let (mut layout, _) = self.layout();
        flatten_pages(&mut layout);
        find_words(&layout)
    }
}

fn layout(document: &str) -> (Layout<'static>, Diagnostics) {
    static LIBRARY: LazyLock<FontLibrary> =
        LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf);
    let (drawing, found) = engine
        .read_presentation(document.as_bytes(), &options)
        .unwrap();
    let (layout, _) = layout_presentation(&drawing, &LIBRARY, engine.limits(), false).unwrap();
    (layout, found)
}

/// Corners of an outline in centimetres from the corner of the page.
#[derive(Debug)]
struct Outline {
    corners: Vec<[f32; 2]>,
    fill: Option<Rgb>,
    is_line: bool,
    /// Colour of the line.
    line: Option<Rgb>,
}

fn outlines(items: &[Item], [a, b, c, d, e, f]: [f32; 6], out: &mut Vec<Outline>) {
    let place = |[x, y]: [f32; 2]| [a * x + c * y + e, b * x + d * y + f];
    for item in items {
        match item {
            Item::Group(group) => {
                let [p, q, r, s, x, y] = group.transform;
                let [x, y] = place([x, y]);
                let inner = [
                    a * p + c * q,
                    b * p + d * q,
                    a * r + c * s,
                    b * r + d * s,
                    x,
                    y,
                ];
                outlines(&group.items, inner, out);
            }
            Item::Path(area, own) => {
                let corners = own.path.iter().filter_map(|step| match *step {
                    PathCommand::Move(at)
                    | PathCommand::Line(at)
                    | PathCommand::Curve(_, _, at) => Some(at),
                    PathCommand::Close => None,
                });
                let corners = corners.map(|[x, y]| {
                    let at = [area.x + x * area.width, area.y + y * area.height];
                    place(at).map(|v| (v / CM * 1000.0).round() / 1000.0)
                });
                out.push(Outline {
                    corners: corners.collect(),
                    fill: own.fill.as_ref().and_then(|fill| fill.color()),
                    is_line: own.stroke.is_some(),
                    line: own.stroke.as_ref().map(|stroke| stroke.color),
                });
            }
            _ => {}
        }
    }
}

/// Whether corners are at these places, give or take a twip or two.
fn is_at(own: &[[f32; 2]], places: &[[f32; 2]]) -> bool {
    let is_near = |(a, b): (&[f32; 2], &[f32; 2])| (0..2).all(|i| (a[i] - b[i]).abs() < 0.01);
    own.len() == places.len() && own.iter().zip(places).all(is_near)
}

/// The styles that [`TABLE`] and its design name.
const DESIGN: &str = r##"<style:style style:name="column" style:family="table-column"><style:table-column-properties style:column-width="4cm"/></style:style><style:style style:name="row" style:family="table-row"><style:table-row-properties style:row-height="1cm"/></style:style><style:style style:name="head" style:family="table-cell"><style:graphic-properties draw:fill="solid" draw:fill-color="#000099"/></style:style><style:style style:name="odd" style:family="table-cell"><style:graphic-properties draw:fill="solid" draw:fill-color="#009900"/></style:style><style:style style:name="body" style:family="table-cell"><style:graphic-properties draw:fill="solid" draw:fill-color="#990000"/></style:style><style:style style:name="wide" style:family="table-cell"><style:paragraph-properties fo:border="0.05cm solid #000000"/></style:style><style:style style:name="thin" style:family="table-cell"><style:paragraph-properties fo:border="0.01cm solid #ffffff"/></style:style>"##;

const LINE: &str = r#"<style:style style:name="line" style:family="graphic"><style:graphic-properties draw:stroke="solid" svg:stroke-width="0.05cm" draw:fill="none"/></style:style>"#;

#[test]
fn drawings_are_told_by_both_names_of_their_type() {
    let own = Drawing::page("", "").build();
    let detect = |bytes: &[u8]| Format::detect(bytes, &Limits::default()).unwrap();
    assert_eq!(detect(own.as_bytes()), Format::Odg);
    let template = own.replace(MIME, &format!("{MIME}-template"));
    assert_eq!(detect(template.as_bytes()), Format::Otg);
    let package = |mime: &str| {
        zip(vec![
            ("mimetype".into(), mime.to_owned()),
            ("content.xml".into(), own.clone()),
        ])
    };
    assert_eq!(detect(&package(MIME)), Format::Odg);
    let other = "application/vnd.oasis.opendocument.drawing";
    assert_eq!(detect(&package(other)), Format::Odg);
}

/// Two columns of 4 cm and three rows of 1 cm at 1 cm from the corner of the page. Its cells
/// have a style of their own that says nothing about colours.
const TABLE: &str = r#"<draw:frame svg:x="1cm" svg:y="1cm" svg:width="8cm" svg:height="3cm"><table:table table:template-name="design" table:use-first-row-styles="true" table:use-banding-rows-styles="true"><table:table-column table:style-name="column" table:number-columns-repeated="2"/><table:table-row table:style-name="row" table:number-rows-repeated="3"><table:table-cell table:style-name="wide"/><table:table-cell table:style-name="thin"/></table:table-row></table:table></draw:frame>"#;

#[test]
fn tables_have_the_colours_of_their_design_and_the_wider_of_two_borders() {
    // LibreOffice writes `table:style-name` in templates, and other programs `text:style-name`.
    let styles = [
        r##"<table:table-template table:name="design"><table:first-row table:style-name="head"/><table:odd-rows table:style-name="odd"/><table:body table:style-name="body"/></table:table-template>"##,
        r##"<table:table-template text:style-name="design"><table:first-row text:style-name="head"/><table:odd-rows text:style-name="odd"/><table:body text:style-name="body"/></table:table-template>"##,
    ];
    for template in styles {
        let drawing = Drawing::page(DESIGN, TABLE);
        let own = drawing
            .build()
            .replace("<office:styles>", &format!("<office:styles>{template}"));
        let mut all = Vec::new();
        for page in &layout(&own).0.pages {
            outlines(&page.items, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &mut all);
        }
        let fills: Vec<_> = all.iter().filter_map(|own| own.fill).collect();
        let [head, odd, body] = [Rgb(0, 0, 0x99), Rgb(0, 0x99, 0), Rgb(0x99, 0, 0)];
        assert_eq!(fills, [head, head, odd, odd, body, body], "{template}");
        // The edge between the cells of a row.
        let edge = [[5.0, 1.0], [5.0, 2.0]];
        let between = all
            .iter()
            .filter(|own| own.is_line && is_at(&own.corners, &edge));
        let colors: Vec<_> = between.map(|own| own.line).collect();
        assert_eq!(colors.last(), Some(&Some(Rgb(0, 0, 0))), "{colors:?}");
    }
}

#[test]
fn every_page_has_the_size_of_its_master() {
    let drawing = Drawing {
        styles: r#"<style:page-layout style:name="Q"><style:page-layout-properties fo:page-width="5cm" fo:page-height="30cm"/></style:page-layout>"#,
        masters: r#"<style:master-page style:name="Tall" style:page-layout-name="Q"/>"#,
        body: ["Default", "Tall"]
            .map(|name| format!(r#"<draw:page draw:master-page-name="{name}"/>"#))
            .concat(),
    };
    let (layout, _) = drawing.layout();
    let sizes: Vec<_> = layout.pages.iter().map(|p| [p.width, p.height]).collect();
    for (own, wanted) in sizes.iter().zip([[20.0, 10.0], [5.0, 30.0]]) {
        assert!(
            (0..2).all(|i| close(own[i].0 as f32, wanted[i] * CM)),
            "{sizes:?}"
        );
    }
    assert_eq!(sizes.len(), 2);
}

#[test]
fn only_layers_for_the_printer_are_printed() {
    let object = |layer: &str| {
        format!(
            r#"<draw:frame draw:layer="{layer}" svg:x="1cm" svg:y="1cm" svg:width="5cm" svg:height="1cm"><draw:text-box><text:p>{layer}</text:p></draw:text-box></draw:frame>"#
        )
    };
    let drawing = Drawing {
        masters: r#"<draw:layer-set><draw:layer draw:name="usual"/><draw:layer draw:name="paper" draw:display="printer"/><draw:layer draw:name="screen" draw:display="screen"/><draw:layer draw:name="hidden" draw:display="none"/></draw:layer-set>"#,
        ..Drawing::page(
            "",
            ["usual", "paper", "screen", "hidden"].map(object).concat(),
        )
    };
    let words = drawing.words();
    let shown: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(shown, ["usual", "paper"]);
}

#[test]
fn marks_have_their_own_outline_and_lines_end_in_them() {
    let drawing = Drawing::page(
        r##"draw:marker draw:name="Notched" svg:viewBox="0 0 20 30" svg:d="M10 0l10 30-10-10-10 10z"/><style:style style:name="arrow" style:family="graphic"><style:graphic-properties svg:stroke-color="#ff0000" svg:stroke-width="0.05cm" draw:marker-end="Notched" draw:marker-end-width="0.6cm"/></style:style>"##,
        r#"<draw:line draw:style-name="arrow" svg:x1="2cm" svg:y1="3cm" svg:x2="7cm" svg:y2="3cm"/>"#,
    );
    let shown = drawing.outlines();
    let [line, head] = &shown[..] else {
        panic!("{shown:?}")
    };
    // The notch is 0.6 cm from the tip, and the line goes on for 0.04 cm.
    assert!(line.is_line && is_at(&line.corners, &[[2.0, 3.0], [6.44, 3.0]]));
    assert_eq!((head.fill, head.is_line), (Some(Rgb(255, 0, 0)), false));
    let places = [[7.0, 3.0], [6.1, 3.3], [6.4, 3.0], [6.1, 2.7]];
    assert!(is_at(&head.corners[..4], &places), "{head:?}");
}

#[test]
fn connectors_without_a_stored_way_leave_from_their_glue_points() {
    let drawing = Drawing::page(
        LINE,
        r#"<draw:rect draw:id="a" draw:style-name="line" svg:x="1cm" svg:y="1cm" svg:width="2cm" svg:height="2cm"/><draw:rect draw:id="b" draw:style-name="line" svg:x="7cm" svg:y="5cm" svg:width="2cm" svg:height="2cm"/><draw:connector draw:style-name="line" svg:x1="3cm" svg:y1="2cm" svg:x2="7cm" svg:y2="6cm" draw:start-shape="a" draw:start-glue-point="1" draw:end-shape="b" draw:end-glue-point="3"/>"#,
    );
    let shown = drawing.outlines();
    let way = &shown.last().unwrap().corners;
    let places = [[3.0, 2.0], [5.0, 2.0], [5.0, 6.0], [7.0, 6.0]];
    assert!(is_at(way, &places), "{way:?}");
}

#[test]
fn dimension_lines_stand_beside_what_they_measure() {
    let drawing = Drawing::page(
        r#"<style:style style:name="size" style:family="graphic"><style:graphic-properties svg:stroke-width="0cm" draw:line-distance="1cm" draw:guide-overhang="0.3cm" draw:guide-distance="0.1cm" fo:padding="0cm"/></style:style>"#,
        r#"<draw:measure draw:style-name="size" svg:x1="2cm" svg:y1="5cm" svg:x2="12cm" svg:y2="5cm"><text:p><text:measure text:kind="value">10</text:measure><text:measure text:kind="unit">cm</text:measure></text:p></draw:measure>"#,
    );
    let shown = drawing.outlines();
    let has = |places: &[[f32; 2]]| shown.iter().any(|own| is_at(&own.corners, places));
    assert!(has(&[[2.0, 4.0], [12.0, 4.0]]), "{shown:?}");
    for x in [2.0, 12.0] {
        assert!(has(&[[x, 4.9], [x, 3.7]]), "{shown:?}");
    }
    let words = drawing.words();
    let size = word(&words, "10cm");
    let middle = f32::midpoint(size.x, size.end) / CM;
    assert!((middle - 7.0).abs() < 0.05, "{words:?}");
    assert!(size.y < 4.0 * CM && size.y > 3.6 * CM, "{words:?}");
}

#[test]
fn empty_lines_are_as_high_as_their_formatting() {
    let page = |style: &str| {
        let text = format!(
            r#"<draw:frame draw:style-name="top" svg:x="1cm" svg:y="1cm" svg:width="9cm" svg:height="5cm"><draw:text-box><text:p><text:span text:style-name="{style}"/></text:p><text:p>below</text:p></draw:text-box></draw:frame>"#
        );
        let drawing = Drawing::page(
            r#"<style:style style:name="top" style:family="graphic"><style:graphic-properties draw:stroke="none" draw:fill="none" fo:padding="0cm" draw:textarea-vertical-align="top"/></style:style><style:style style:name="large" style:family="text"><style:text-properties fo:font-size="36pt"/></style:style>"#,
            text,
        );
        word(&drawing.words(), "below").y
    };
    // Letters of Liberation Sans reach from 0.905 above the line to 0.212 below.
    let more = page("large") - page("");
    assert!((more - 24.0 * 20.0 * 1.117).abs() < 5.0, "{more}");
}

#[test]
fn text_in_columns_shrinks_until_its_box_holds_it() {
    let lines: String = (1..=20)
        .map(|i| format!("<text:p>line{i}</text:p>"))
        .collect();
    let words = Drawing::page(
        r#"<style:style style:name="two" style:family="graphic"><style:graphic-properties draw:stroke="none" draw:fill="none" fo:padding="0cm" draw:textarea-vertical-align="top" draw:fit-to-size="shrink-to-fit"><style:columns fo:column-count="2" fo:column-gap="1cm"/></style:graphic-properties></style:style>"#,
        format!(
            r#"<draw:frame draw:style-name="two" svg:x="1cm" svg:y="1cm" svg:width="11cm" svg:height="4cm"><draw:text-box>{lines}</draw:text-box></draw:frame>"#
        ),
    )
    .words();
    assert_eq!(words.len(), 20);
    // The first lines are in the first column, the last ones in the second.
    assert!(close(word(&words, "line1").x, CM), "{words:?}");
    assert!(close(word(&words, "line20").x, 7.0 * CM), "{words:?}");
    assert!(words.iter().all(|word| word.y < 5.0 * CM), "{words:?}");
}

#[test]
fn scenes_inside_of_groups_are_reported() {
    let drawing = Drawing::page(
        LINE,
        r#"<draw:g><draw:rect draw:style-name="line" svg:x="1cm" svg:y="1cm" svg:width="2cm" svg:height="2cm"/><dr3d:scene svg:x="1cm" svg:y="1cm" svg:width="2cm" svg:height="2cm"/></draw:g>"#,
    );
    let (_, found) = drawing.layout();
    assert_eq!(codes(found.iter()), ["odf.scene"]);
    assert_eq!(drawing.outlines().len(), 1);
}
