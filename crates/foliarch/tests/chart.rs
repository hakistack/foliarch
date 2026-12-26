//! What charts look like on the page.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::zip;
use foliarch::layout::{FontLibrary, Item, layout_word};
use foliarch::{Diagnostics, Engine};
use foliarch_core::drawing::PathCommand;
use foliarch_core::word::Rgb;

const RED: Rgb = Rgb(255, 0, 0);
const GREEN: Rgb = Rgb(0, 255, 0);
const BLUE: Rgb = Rgb(0, 0, 255);

/// Size of the charts in twips.
const SIZE: [f32; 2] = [5760.0, 2880.0];

static FONTS: LazyLock<FontLibrary> = LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());

/// A filled shape: colour, and left, top, right and bottom edge.
type Shape = (Rgb, [f32; 4]);

/// What a chart consists of, in the coordinates of the page.
#[derive(Default)]
struct Drawn {
    shapes: Vec<Shape>,
    /// Texts with the middle of their baseline.
    texts: Vec<(String, [f32; 2])>,
    /// Edges of the images.
    images: Vec<[f32; 4]>,
}

impl Drawn {
    /// Edges of all shapes with this colour, in drawing order.
    fn shapes(&self, color: Rgb) -> Vec<[f32; 4]> {
        let same = self.shapes.iter().filter(|(own, _)| *own == color);
        same.map(|(_, edges)| *edges).collect()
    }

    fn text(&self, text: &str) -> [f32; 2] {
        let found: Vec<_> = self.texts.iter().filter(|(own, _)| own == text).collect();
        assert_eq!(found.len(), 1, "{text:?} in {:?}", self.texts);
        found[0].1
    }

    fn collect(&mut self, items: &[Item], outer: [f32; 6]) {
        let place =
            |[a, b, c, d, e, f]: [f32; 6], [x, y]: [f32; 2]| [a * x + c * y + e, b * x + d * y + f];
        for item in items {
            match item {
                Item::Group(group) => {
                    let [a, b, c, d, e, f] = group.transform;
                    let turn = |x, y| {
                        let [x0, y0] = place(outer, [0.0; 2]);
                        let [x, y] = place(outer, [x, y]);
                        [x - x0, y - y0]
                    };
                    let ([a, b], [c, d]) = (turn(a, b), turn(c, d));
                    let [e, f] = place(outer, [e, f]);
                    self.collect(&group.items, [a, b, c, d, e, f]);
                }
                Item::Path(area, outline) => {
                    let ends = outline.path.iter().filter_map(|command| match command {
                        PathCommand::Move(end)
                        | PathCommand::Line(end)
                        | PathCommand::Curve(_, _, end) => Some(*end),
                        PathCommand::Close => None,
                    });
                    let mut edges = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                    for [x, y] in ends {
                        let at = [area.x + x * area.width, area.y + y * area.height];
                        let [x, y] = place(outer, at);
                        assert!(x.is_finite() && y.is_finite());
                        edges = [
                            edges[0].min(x),
                            edges[1].min(y),
                            edges[2].max(x),
                            edges[3].max(y),
                        ];
                    }
                    if let Some(color) = outline.fill.as_ref().and_then(|fill| fill.color()) {
                        self.shapes.push((color, edges));
                    }
                }
                Item::Text(run) => {
                    let width: f32 = run.glyphs.iter().map(|g| g.advance * run.size).sum();
                    let at = place(outer, [run.x + width / 2.0, run.y]);
                    assert!(at.iter().all(|v| v.is_finite()));
                    self.texts.push((run.text.to_string(), at));
                }
                Item::Image(area, _) => {
                    let [left, top] = place(outer, [area.x, area.y]);
                    let end = [area.x + area.width, area.y + area.height];
                    let [right, bottom] = place(outer, end);
                    self.images.push([left, top, right, bottom]);
                }
                _ => {}
            }
        }
    }
}

/// A document with an object that can refer to a chart as `rId1`, and shapes on
/// top of that chart.
fn document(object: &str, chart: &str, shapes: &str) -> Vec<u8> {
    let open = "http://schemas.openxmlformats.org";
    let part = format!(
        r#"<c:chartSpace xmlns:c="{open}/drawingml/2006/chart" xmlns:a="{open}/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/>{chart}</c:chart><c:userShapes xmlns:r="{open}/officeDocument/2006/relationships" r:id="rId1"/></c:chartSpace>"#
    );
    document_with(object, part, shapes)
}

/// The same with the whole part of the chart.
fn document_with(object: &str, part: String, shapes: &str) -> Vec<u8> {
    let open = "http://schemas.openxmlformats.org";
    let office = format!("{open}/officeDocument/2006/relationships");
    let package = format!("{open}/package/2006");
    let kind = "application/vnd.openxmlformats-officedocument";
    let [width, height] = SIZE.map(|v| v * 635.0);
    let effects = [100, 200, 300].map(|distance| {
        let shadow = shadow(&format!(r#"dist="{}""#, distance * 635));
        format!("<a:effectStyle>{shadow}</a:effectStyle>")
    });
    let effects = effects.concat();
    zip(vec![
        (
            "[Content_Types].xml".into(),
            format!(
                r#"<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{kind}.wordprocessingml.document.main+xml"/><Override PartName="/word/chart.xml" ContentType="{kind}.drawingml.chart+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels".into(),
            format!(
                r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels".into(),
            format!(
                r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/chart" Target="chart.xml"/><Relationship Id="rId2" Type="{office}/theme" Target="theme.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml".into(),
            format!(
                r#"<w:document xmlns:w="{open}/wordprocessingml/2006/main" xmlns:r="{office}" xmlns:wp="{open}/drawingml/2006/wordprocessingDrawing" xmlns:a="{open}/drawingml/2006/main" xmlns:c="{open}/drawingml/2006/chart" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><w:body><w:p><w:r><w:drawing><wp:inline><wp:extent cx="{width}" cy="{height}"/><a:graphic><a:graphicData>{object}</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
            ),
        ),
        ("word/chart.xml".into(), part),
        (
            "word/theme.xml".into(),
            format!(
                r#"<a:theme xmlns:a="{open}/drawingml/2006/main"><a:themeElements><a:clrScheme><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:accent1><a:srgbClr val="FF0000"/></a:accent1><a:accent2><a:srgbClr val="00FF00"/></a:accent2></a:clrScheme><a:fmtScheme><a:effectStyleLst>{effects}</a:effectStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
            ),
        ),
        (
            "word/_rels/chart.xml.rels".into(),
            format!(
                r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/chartUserShapes" Target="shapes.xml"/></Relationships>"#
            ),
        ),
        (
            "word/shapes.xml".into(),
            format!(
                r#"<c:userShapes xmlns:c="{open}/drawingml/2006/chart" xmlns:a="{open}/drawingml/2006/main" xmlns:cdr="{open}/drawingml/2006/chartDrawing">{shapes}</c:userShapes>"#
            ),
        ),
    ])
}

fn draw_object(object: &str, chart: &str) -> (Drawn, Diagnostics) {
    draw_document(&document(object, chart, ""))
}

fn draw_document(document: &[u8]) -> (Drawn, Diagnostics) {
    let engine = Engine::builder().build();
    let (doc, mut diagnostics) = engine.read_word(document).unwrap();
    let (layout, more) = layout_word(&doc, &FONTS, engine.limits()).unwrap();
    diagnostics.extend(more);
    let mut drawn = Drawn::default();
    for page in &layout.pages {
        drawn.collect(&page.items, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }
    (drawn, diagnostics)
}

fn draw(chart: &str) -> Drawn {
    draw_object(r#"<c:chart r:id="rId1"/>"#, chart).0
}

fn points(values: &[&str]) -> String {
    let points = values.iter().enumerate();
    let points = points.map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#));
    let count = values.len();
    format!(
        r#"<c:ptCount val="{count}"/>{}"#,
        points.collect::<String>()
    )
}

fn fill(Rgb(r, g, b): Rgb) -> String {
    format!(
        r#"<c:spPr><a:solidFill><a:srgbClr val="{r:02X}{g:02X}{b:02X}"/></a:solidFill></c:spPr>"#
    )
}

fn series(index: usize, color: Rgb, values: &[&str]) -> String {
    let (fill, values) = (fill(color), points(values));
    let names = points(&["One", "Two", "Three"]);
    format!(
        r#"<c:ser><c:idx val="{index}"/>{fill}<c:cat><c:strLit>{names}</c:strLit></c:cat><c:val><c:numLit>{values}</c:numLit></c:val></c:ser>"#
    )
}

/// A blue shadow.
fn shadow(attributes: &str) -> String {
    format!(
        r#"<a:effectLst><a:outerShdw {attributes}><a:srgbClr val="0000FF"/></a:outerShdw></a:effectLst>"#
    )
}

const AXES: &str = r#"<c:catAx><c:axId val="1"/><c:axPos val="b"/></c:catAx><c:valAx><c:axId val="2"/><c:axPos val="l"/></c:valAx>"#;

/// A chart whose axes have the ids 1 and 2.
fn plot(kind: &str, content: &str) -> String {
    format!(
        r#"<c:plotArea><c:{kind}>{content}<c:axId val="1"/><c:axId val="2"/></c:{kind}>{AXES}</c:plotArea>"#
    )
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 2.0
}

#[test]
fn bars_are_as_high_as_their_values() {
    let content = format!(
        r#"<c:barDir val="col"/>{}"#,
        series(0, RED, &["10", "20", "40"])
    );
    let drawn = draw(&plot("barChart", &content));
    let bars = drawn.shapes(RED);
    assert_eq!(bars.len(), 3);
    let height = |[_, top, _, bottom]: [f32; 4]| bottom - top;
    assert!(height(bars[0]) > 100.0);
    assert!(close(height(bars[1]), 2.0 * height(bars[0])));
    assert!(close(height(bars[2]), 4.0 * height(bars[0])));
    for (bar, name) in bars.iter().zip(["One", "Two", "Three"]) {
        assert!(close(bar[3], bars[0][3]));
        // The name is centred below the bar.
        let [x, y] = drawn.text(name);
        assert!(close(x, (bar[0] + bar[2]) / 2.0), "{name}");
        assert!(y > bar[3], "{name}");
    }
}

#[test]
fn a_shadow_leans_away_from_the_foot_of_its_bar() {
    let shadow = shadow(r#"sy="50000" kx="-2700000" algn="bl""#);
    let series = series(0, RED, &["10", "20", "15"]);
    let content = format!(
        r#"<c:barDir val="col"/>{}"#,
        series.replace("</c:spPr>", &format!("{shadow}</c:spPr>"))
    );
    let chart = plot("barChart", &content);
    let (drawn, diagnostics) = draw_object(r#"<c:chart r:id="rId1"/>"#, &chart);
    let colors: Vec<Rgb> = drawn.shapes.iter().map(|(color, _)| *color).collect();
    // It never falls on another bar.
    assert!(colors.ends_with(&[BLUE, BLUE, BLUE, RED, RED, RED]));
    for (shadow, bar) in drawn.shapes(BLUE).iter().zip(drawn.shapes(RED)) {
        let height = bar[3] - bar[1];
        assert!(close(shadow[0], bar[0]) && close(shadow[3], bar[3]));
        assert!(close(shadow[3] - shadow[1], height / 2.0));
        // It leans by 45 degrees before it is made lower.
        assert!(close(shadow[2], bar[2] + height));
    }
    let is_reported = |diagnostics: &Diagnostics| {
        let mut all = diagnostics.iter();
        all.any(|diagnostic| diagnostic.code == "docx.chart-effects")
    };
    assert!(!is_reported(&diagnostics));

    // Lines have none, which is reported.
    let grid = format!("<c:majorGridlines><c:spPr>{shadow}</c:spPr></c:majorGridlines></c:valAx>");
    let chart = chart.replace("</c:valAx>", &grid);
    let (_, diagnostics) = draw_object(r#"<c:chart r:id="rId1"/>"#, &chart);
    assert!(is_reported(&diagnostics));
}

#[test]
fn blanks_stay_between_the_parts_of_a_label() {
    let run = |text: &str| format!("<a:r><a:t>{text}</a:t></a:r>");
    let title = |runs: &str| {
        let title = format!("<c:title><c:tx><c:rich><a:p>{runs}</a:p></c:rich></c:tx></c:title>");
        let series = series(0, RED, &["10"]);
        let drawn = draw(&format!(
            "{title}{}",
            plot("barChart", &format!(r#"<c:barDir val="col"/>{series}"#))
        ));
        drawn.text("Bars")[0] - drawn.text("4.3")[0]
    };
    let apart = title(&(run("4.3") + &run(" ") + &run("Bars")));
    let together = title(&(run("4.3") + &run("Bars")));
    assert!(apart > together + 20.0, "{apart} {together}");
}

#[test]
fn the_shadow_of_a_title_is_not_text() {
    let shadow = shadow(r#"blurRad="12700" dist="127000" dir="5400000""#);
    let title = format!(
        r#"<c:title><c:tx><c:rich><a:p><a:pPr><a:defRPr>{shadow}</a:defRPr></a:pPr><a:r><a:t>Sales</a:t></a:r></a:p></c:rich></c:tx></c:title>"#
    );
    let content = format!(r#"<c:barDir val="col"/>{}"#, series(0, RED, &["10"]));
    let drawn = draw(&(title + &plot("barChart", &content)));
    let [x, baseline] = drawn.text("Sales");
    let [[left, top, right, bottom]] = drawn.images[..] else {
        panic!("{:?}", drawn.images);
    };
    assert!((x - (left + right) / 2.0).abs() < 20.0);
    // Ten points below the letters, and blurred by one.
    let feet = baseline + 200.0;
    assert!(top < feet - 100.0 && (feet..feet + 40.0).contains(&bottom));
}

#[test]
fn the_style_of_a_chart_gives_bars_a_shadow_of_the_theme() {
    let shift = |style: u8, effects: &str| {
        let bar = series(0, RED, &["10"]).replace("</c:spPr>", &format!("{effects}</c:spPr>"));
        let content = format!(r#"<c:barDir val="col"/>{bar}"#);
        let chart = plot("barChart", &content);
        let part = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:style val="{style}"/><c:chart><c:autoTitleDeleted val="1"/>{chart}</c:chart></c:chartSpace>"#
        );
        let (drawn, _) = draw_document(&document_with(r#"<c:chart r:id="rId1"/>"#, part, ""));
        let shadow = drawn.shapes(BLUE).first().copied()?;
        Some((shadow[0] - drawn.shapes(RED)[0][0]).round())
    };
    let styles = [8, 9, 16, 17, 24, 25, 32, 33, 40, 41, 48];
    let (none, subtle, moderate, intense) = (None, Some(100.0), Some(200.0), Some(300.0));
    let expected = [
        none, subtle, subtle, moderate, moderate, intense, intense, none, none, intense, intense,
    ];
    assert_eq!(styles.map(|style| shift(style, "")), expected);
    assert_eq!(shift(26, "<a:effectLst/>"), None);
}

#[test]
fn horizontal_bars_start_at_the_bottom() {
    let content = format!(
        r#"<c:barDir val="bar"/>{}"#,
        series(0, RED, &["10", "20", "40"])
    );
    let drawn = draw(&plot("barChart", &content));
    let bars = drawn.shapes(RED);
    assert!(bars[0][1] > bars[1][1] && bars[1][1] > bars[2][1]);
    assert!(close(
        bars[2][2] - bars[2][0],
        4.0 * (bars[0][2] - bars[0][0])
    ));
}

#[test]
fn stacked_bars_start_where_the_previous_ends() {
    for (grouping, highest) in [("stacked", "30"), ("percentStacked", "100%")] {
        let content = format!(
            r#"<c:barDir val="col"/><c:grouping val="{grouping}"/>{}{}<c:overlap val="100"/>"#,
            series(0, RED, &["10", "5"]),
            series(1, GREEN, &["15", "15"]),
        );
        let drawn = draw(&plot("barChart", &content));
        let (lower, upper) = (drawn.shapes(RED), drawn.shapes(GREEN));
        assert_eq!((lower.len(), upper.len()), (2, 2));
        for (lower, upper) in lower.iter().zip(&upper) {
            assert!(close(lower[1], upper[3]), "{grouping}");
            assert!(close(lower[0], upper[0]), "{grouping}");
        }
        drawn.text(highest);
    }
}

#[test]
fn sectors_have_angles_in_proportion_to_their_values() {
    let color = |index, color| {
        let fill = fill(color);
        format!(r#"<c:dPt><c:idx val="{index}"/>{fill}</c:dPt>"#)
    };
    let values = points(&["1", "1", "2"]);
    let points = [RED, GREEN, BLUE]
        .iter()
        .enumerate()
        .map(|(index, own)| color(index, *own))
        .collect::<String>();
    let chart = format!(
        r#"<c:plotArea><c:pieChart><c:ser><c:idx val="0"/>{points}<c:val><c:numLit>{values}</c:numLit></c:val></c:ser></c:pieChart></c:plotArea>"#
    );
    let drawn = draw(&chart);
    let [first] = drawn.shapes(RED)[..] else {
        panic!("one sector")
    };
    let [second] = drawn.shapes(GREEN)[..] else {
        panic!("one sector")
    };
    let [third] = drawn.shapes(BLUE)[..] else {
        panic!("one sector")
    };
    // Clockwise from the top: two quarters on the right, a half on the left.
    let [x, y] = [first[0], first[3]];
    let radius = first[2] - x;
    assert!(radius > 500.0);
    let expected = [
        (first, [x, y - radius, x + radius, y]),
        (second, [x, y, x + radius, y + radius]),
        (third, [x - radius, y - radius, x, y + radius]),
    ];
    for (edges, expected) in expected {
        let same = edges.iter().zip(expected).all(|(a, b)| close(*a, b));
        assert!(same, "{edges:?} {expected:?}");
    }
}

#[test]
fn a_data_table_has_the_values_below_their_bars() {
    let content = format!(
        r#"<c:barDir val="col"/>{}{}"#,
        series(0, RED, &["11", "22", "33"]),
        series(1, GREEN, &["14", "25", "36"])
    );
    let table = r#"<c:dTable><c:showHorzBorder val="1"/><c:showVertBorder val="1"/><c:showOutline val="1"/><c:showKeys val="1"/></c:dTable></c:plotArea>"#;
    let drawn = draw(&plot("barChart", &content).replace("</c:plotArea>", table));
    let bars = drawn.shapes(RED).into_iter().zip(drawn.shapes(GREEN));
    let columns = [
        ["One", "11", "14"],
        ["Two", "22", "25"],
        ["Three", "33", "36"],
    ];
    for ((first, second), column) in bars.zip(columns) {
        let places = column.map(|text| drawn.text(text));
        for [x, _] in places {
            assert!(close(x, (first[0] + second[2]) / 2.0), "{column:?}");
        }
        let [name, upper, lower] = places.map(|[_, y]| y);
        assert!(
            first[3] < name && name < upper && upper < lower,
            "{column:?}"
        );
    }
}

/// A fill in the light of a three-dimensional chart, in the order of drawing.
fn shades(drawn: &Drawn) -> Vec<Shape> {
    let red = drawn.shapes.iter();
    red.filter(|(Rgb(r, g, b), _)| *r > 50 && (*g, *b) == (0, 0))
        .copied()
        .collect()
}

#[test]
fn solid_bars_have_a_front_a_side_and_a_top() {
    let content = format!(
        r#"<c:barDir val="col"/>{}"#,
        series(0, RED, &["10", "20", "40"])
    );
    let view = r#"<c:view3D><c:rotX val="15"/><c:rotY val="20"/><c:rAngAx val="1"/></c:view3D>"#;
    let drawn = draw(&(view.to_owned() + &plot("bar3DChart", &content)));
    let shades = shades(&drawn);
    let brightest = shades.iter().map(|(color, _)| color.0).max().unwrap();
    let mut fronts: Vec<_> = shades
        .iter()
        .filter(|(color, _)| color.0 == brightest)
        .map(|(_, edges)| *edges)
        .collect();
    // Below the sides of a bar is its whole outline.
    let sizes = fronts.clone();
    fronts.retain(|a| {
        let is_smaller = |b: &[f32; 4]| b[2] < a[2] - 1.0 && close(b[0], a[0]);
        !sizes.iter().any(is_smaller)
    });
    assert_eq!(fronts.len(), 3);
    let height = |[_, top, _, bottom]: [f32; 4]| bottom - top;
    assert!(close(height(fronts[1]), 2.0 * height(fronts[0])));
    assert!(close(height(fronts[2]), 4.0 * height(fronts[0])));
    for front in fronts {
        let is_beside = |edges: &[f32; 4]| close(edges[0], front[2]) && edges[2] > front[2];
        let is_above = |edges: &[f32; 4]| close(edges[3], front[1]) && edges[1] < front[1];
        assert!(shades.iter().any(|(_, edges)| is_beside(edges)));
        assert!(shades.iter().any(|(_, edges)| is_above(edges)));
    }
}

#[test]
fn a_solid_pie_is_a_tilted_disc_with_an_edge() {
    let values = points(&["1"]);
    let fill = fill(RED);
    let chart = format!(
        r#"<c:view3D><c:rotX val="30"/></c:view3D><c:plotArea><c:pie3DChart><c:ser><c:idx val="0"/><c:dPt><c:idx val="0"/>{fill}</c:dPt><c:val><c:numLit>{values}</c:numLit></c:val></c:ser></c:pie3DChart></c:plotArea>"#
    );
    let shades = shades(&draw(&chart));
    // The upper side is on top of the edge.
    let (_, [left, top, right, bottom]) = *shades.last().unwrap();
    let ratio = (bottom - top) / (right - left);
    assert!((0.4..0.6).contains(&ratio), "{ratio}");
    let lowest = shades.iter().map(|(_, edges)| edges[3]).fold(0.0, f32::max);
    assert!(lowest > bottom + 50.0);
}

#[test]
fn the_last_points_of_a_divided_pie_are_in_a_second_plot() {
    let fills = [Rgb(255, 1, 0), RED, GREEN, BLUE];
    let points_of = |(index, color): (usize, &Rgb)| {
        let fill = fill(*color);
        format!(r#"<c:dPt><c:idx val="{index}"/>{fill}</c:dPt>"#)
    };
    let colors: String = fills.iter().enumerate().map(points_of).collect();
    let values = points(&["4", "2", "1", "3"]);
    let chart = format!(
        r#"<c:plotArea><c:ofPieChart><c:ofPieType val="bar"/><c:ser><c:idx val="0"/>{colors}<c:val><c:numLit>{values}</c:numLit></c:val></c:ser><c:splitPos val="2"/></c:ofPieChart></c:plotArea>"#
    );
    let drawn = draw(&chart);
    let [first, second, third, last] = fills.map(|color| drawn.shapes(color)[0]);
    let right = first[2].max(second[2]);
    assert!(right < third[0] && right < last[0]);
    let height = |[_, top, _, bottom]: [f32; 4]| bottom - top;
    assert!(close(height(last), 3.0 * height(third)));
}

#[test]
fn a_trend_line_shows_its_equation() {
    let line = r#"<c:trendline><c:trendlineType val="linear"/><c:dispRSqr val="1"/><c:dispEq val="1"/></c:trendline><c:cat>"#;
    let content = series(0, RED, &["1", "3", "5"]).replace("<c:cat>", line);
    let drawn = draw(&plot("lineChart", &content));
    let (formula, fit) = (drawn.text("f(x) = 2 x \u{2212} 1"), drawn.text("R² = 1"));
    assert!(formula[1] < fit[1]);
}

#[test]
fn shapes_on_a_chart_are_drawn_on_top_of_it() {
    let green = r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>"#;
    let anchor = |tag: &str, end: &str| {
        format!(
            r#"<cdr:{tag}><cdr:from><cdr:x>0.25</cdr:x><cdr:y>0.5</cdr:y></cdr:from>{end}<cdr:sp><cdr:nvSpPr><cdr:cNvPr id="2" name="Box"/><cdr:cNvSpPr/></cdr:nvSpPr><cdr:spPr><a:prstGeom prst="rect"/>{green}</cdr:spPr><cdr:txBody><a:bodyPr/><a:p><a:r><a:t>Note</a:t></a:r></a:p></cdr:txBody></cdr:sp></cdr:{tag}>"#
        )
    };
    let [width, height] = SIZE.map(|size| size / 4.0 * 635.0);
    let shapes = [
        anchor(
            "relSizeAnchor",
            "<cdr:to><cdr:x>0.5</cdr:x><cdr:y>0.75</cdr:y></cdr:to>",
        ),
        anchor(
            "absSizeAnchor",
            &format!(r#"<cdr:ext cx="{width}" cy="{height}"/>"#),
        ),
    ];
    let content = format!(r#"<c:barDir val="col"/>{}"#, series(0, RED, &["1"]));
    let chart = plot("barChart", &content);
    for shape in shapes {
        let object = r#"<c:chart r:id="rId1"/>"#;
        let (drawn, _) = draw_document(&document(object, &chart, &shape));
        let page = drawn.shapes(Rgb(255, 255, 255))[0];
        let [box_] = drawn.shapes(GREEN)[..] else {
            panic!("one shape")
        };
        let [left, top] = [page[0] + SIZE[0] * 0.25, page[1] + SIZE[1] * 0.5];
        let expected = [left, top, left + SIZE[0] * 0.25, top + SIZE[1] * 0.25];
        let same = box_.iter().zip(expected).all(|(a, b)| close(*a, b));
        assert!(same, "{box_:?} {expected:?}");
        assert_eq!(drawn.shapes.last().unwrap().0, GREEN);
        let [x, y] = drawn.text("Note");
        assert!(left < x && x < box_[2] && top < y && y < box_[3]);
    }
}

#[test]
fn a_chart_in_a_group_is_drawn() {
    let object = r#"<wpg:wgp><wpg:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="200" cy="100"/><a:chOff x="0" y="0"/><a:chExt cx="200" cy="100"/></a:xfrm></wpg:grpSpPr><wpg:graphicFrame><wpg:xfrm><a:off x="100" y="0"/><a:ext cx="100" cy="100"/></wpg:xfrm><a:graphic><a:graphicData><c:chart r:id="rId1"/></a:graphicData></a:graphic></wpg:graphicFrame></wpg:wgp>"#;
    let content = format!(r#"<c:barDir val="col"/>{}"#, series(0, RED, &["1", "2"]));
    let (drawn, _) = draw_object(object, &plot("barChart", &content));
    let bars = drawn.shapes(RED);
    assert_eq!(bars.len(), 2);
    let names = [drawn.text("One")[0], drawn.text("Two")[0]];
    assert!(names[0] < names[1] && names[1] - names[0] < SIZE[0] / 2.0);
}

#[test]
fn unknown_types_are_reported() {
    let content = series(0, RED, &["1", "2"]);
    let chart = r#"<c:chart r:id="rId1"/>"#;
    let (_, diagnostics) = draw_object(chart, &plot("surfaceChart", &content));
    let mut codes = diagnostics.iter().map(|diagnostic| diagnostic.code);
    assert!(codes.any(|code| code == "docx.chart-type"));
}

#[test]
fn hostile_data_is_drawn_without_failure() {
    let values = [
        &["NaN", "inf", "-inf"][..],
        &["1e308", "-1e308", "1e308"],
        &["5e-324", "0", "-0"],
        &["", "x", "1e999"],
        &[],
    ];
    let scalings = [
        "",
        r#"<c:min val="1e308"/><c:max val="-1e308"/>"#,
        r#"<c:logBase val="10"/><c:min val="-5"/><c:max val="NaN"/>"#,
    ];
    let kinds = [
        "barChart",
        "lineChart",
        "areaChart",
        "pieChart",
        "doughnutChart",
        "scatterChart",
        "bubbleChart",
        "radarChart",
        "stockChart",
        "bar3DChart",
        "pie3DChart",
        "ofPieChart",
    ];
    let views = [
        "",
        r#"<c:view3D><c:rotX val="1e300"/><c:rotY val="-1e300"/><c:rAngAx val="0"/><c:perspective val="1e300"/></c:view3D>"#,
        r#"<c:view3D><c:rotX val="90"/><c:rotY val="90"/><c:rAngAx val="1"/></c:view3D>"#,
    ];
    let extras = r#"<c:shape val="cone"/><c:splitPos val="2147483647"/><c:grouping val="percentStacked"/><c:gapWidth val="1e300"/><c:firstSliceAng val="-1e300"/><c:holeSize val="-7"/><c:hiLowLines/><c:upDownBars/>"#;
    for kind in kinds {
        for values in values {
            for (scaling, view) in scalings.iter().zip(views) {
                let cache = format!(
                    r#"<c:numLit>{}<c:formatCode>[&gt;=1e999]0E+0;;"</c:formatCode><c:pt idx="-1"><c:v>1</c:v></c:pt></c:numLit>"#,
                    points(values)
                );
                let series = format!(
                    r#"<c:ser><c:idx val="-1"/><c:explosion val="1e300"/><c:dLbls><c:showVal val="1"/><c:showPercent val="1"/></c:dLbls><c:trendline><c:trendlineType val="poly"/><c:order val="6"/><c:forward val="1e308"/><c:dispRSqr val="1"/><c:dispEq val="1"/></c:trendline><c:errBars><c:errValType val="stdDev"/><c:val val="1e308"/></c:errBars><c:xVal>{cache}</c:xVal><c:cat>{cache}</c:cat><c:val>{cache}</c:val><c:yVal>{cache}</c:yVal><c:bubbleSize>{cache}</c:bubbleSize></c:ser>"#
                );
                let axis = |id: u8, tag: &str| {
                    format!(
                        r#"<c:{tag}><c:axId val="{id}"/><c:scaling>{scaling}</c:scaling><c:majorGridlines/><c:minorGridlines/><c:majorUnit val="5e-324"/><c:minorUnit val="5e-324"/><c:crossesAt val="1e308"/><c:tickLblSkip val="2147483647"/></c:{tag}>"#
                    )
                };
                for tag in ["catAx", "dateAx", "valAx"] {
                    let axes = axis(1, tag) + &axis(2, "valAx");
                    draw(&format!(
                        r#"{view}<c:plotArea><c:{kind}>{extras}{series}{series}<c:axId val="1"/><c:axId val="2"/></c:{kind}>{axes}<c:dTable><c:showKeys val="1"/></c:dTable></c:plotArea><c:legend/>"#
                    ));
                }
            }
        }
    }
}

#[test]
fn the_number_of_points_is_bounded() {
    let cache = r#"<c:numLit><c:ptCount val="2147483647"/><c:pt idx="2147483646"><c:v>1</c:v></c:pt><c:pt idx="0"><c:v>2</c:v></c:pt></c:numLit>"#;
    let series = format!(r#"<c:ser>{}<c:val>{cache}</c:val></c:ser>"#, fill(RED));
    let chart = r#"<c:chart r:id="rId1"/>"#;
    let (drawn, diagnostics) = draw_object(chart, &plot("barChart", &series));
    assert!(drawn.shapes(RED).len() <= 32_000);
    let mut codes = diagnostics.iter().map(|diagnostic| diagnostic.code);
    assert!(codes.any(|code| code == "docx.chart-data"));
}

/// A chart of the types that came with Office 2016, given its data and what is
/// in its plot area.
fn draw_extended(data: &str, plot: &str) -> Drawn {
    let object = r#"<x:chart xmlns:x="http://schemas.microsoft.com/office/drawing/2014/chartex" r:id="rId1"/>"#;
    let part = format!(
        r#"<c:chartSpace xmlns:c="http://schemas.microsoft.com/office/drawing/2014/chartex" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chartData>{data}</c:chartData><c:chart><c:plotArea>{plot}</c:plotArea></c:chart></c:chartSpace>"#
    );
    draw_document(&document_with(object, part, "")).0
}

/// Data with the id 0. Names are in levels, the innermost first.
fn extended_data(kind: &str, names: &[&[&str]], values: &[&str]) -> String {
    let level = |values: &[&str]| {
        let points = values.iter().enumerate().filter(|(_, v)| !v.is_empty());
        let points = points.map(|(i, v)| format!(r#"<c:pt idx="{i}">{v}</c:pt>"#));
        let count = values.len();
        format!(
            r#"<c:lvl ptCount="{count}">{}</c:lvl>"#,
            points.collect::<String>()
        )
    };
    let names: String = names.iter().map(|names| level(names)).collect();
    let values = level(values);
    format!(
        r#"<c:data id="0"><c:strDim type="cat">{names}</c:strDim><c:numDim type="{kind}">{values}</c:numDim></c:data>"#
    )
}

fn extended_series(kind: &str, layout: &str, colors: &[Rgb]) -> String {
    let points = colors.iter().enumerate();
    let points = points.map(|(i, c)| format!(r#"<c:dataPt idx="{i}">{}</c:dataPt>"#, fill(*c)));
    let points: String = points.collect();
    format!(
        r#"<c:plotAreaRegion><c:series layoutId="{kind}">{points}<c:dataId val="0"/><c:layoutPr>{layout}</c:layoutPr></c:series></c:plotAreaRegion>"#
    )
}

const EXTENDED_AXES: &str = r#"<c:axis id="0"><c:catScaling gapWidth="0.5"/><c:tickLabels/></c:axis><c:axis id="1"><c:valScaling/><c:tickLabels/></c:axis>"#;

#[test]
fn a_waterfall_goes_on_where_the_last_bar_ended() {
    let names = ["Something long at the start", "A loss", "What is left"];
    let data = extended_data("val", &[&names], &["40", "-10", "30"]);
    let totals = r#"<c:subtotals><c:idx val="2"/></c:subtotals>"#;
    let series = extended_series("waterfall", totals, &[RED, GREEN, BLUE]);
    let drawn = draw_extended(&data, &(series + EXTENDED_AXES));
    let [start, loss, total] = [RED, GREEN, BLUE].map(|color| drawn.shapes(color)[0]);
    assert!(close(loss[1], start[1]) && close(loss[3], total[1]));
    assert!(close(total[3], start[3]));
    let height = |[_, top, _, bottom]: [f32; 4]| bottom - top;
    assert!(close(height(start), 4.0 * height(loss)));
    assert!(start[2] < loss[0] && loss[2] < total[0]);
}

#[test]
fn columns_of_a_pareto_chart_are_sorted_sums() {
    let names = ["ones", "twos", "ones", "fours"];
    let data = extended_data("val", &[&names], &["1", "3", "1", "4"]);
    let series = extended_series("clusteredColumn", "<c:aggregation/>", &[]);
    let line = r#"<c:series layoutId="paretoLine" ownerIdx="0"><c:axisId val="2"/></c:series></c:plotAreaRegion>"#;
    let series = series.replace("</c:plotAreaRegion>", line);
    let series = series.replace("</c:layoutPr>", &format!("</c:layoutPr>{}", fill(RED)));
    let axis = r#"<c:axis id="2"><c:valScaling min="0" max="1"/><c:units unit="percentage"/><c:tickLabels/></c:axis>"#;
    let drawn = draw_extended(&data, &(series + EXTENDED_AXES + axis));
    let bars = drawn.shapes(RED);
    assert_eq!(bars.len(), 3, "{bars:?}");
    let height = |[_, top, _, bottom]: [f32; 4]| bottom - top;
    for ((bar, name), sum) in bars
        .iter()
        .zip(["fours", "twos", "ones"])
        .zip([4.0, 3.0, 2.0])
    {
        assert!(close(height(*bar), height(bars[0]) * sum / 4.0), "{bars:?}");
        assert!(close(drawn.text(name)[0], (bar[0] + bar[2]) / 2.0));
    }
    assert!(drawn.text("0%")[0] > bars[2][2] && drawn.text("100%")[1] < bars[0][1]);
}

#[test]
fn boxes_reach_from_the_first_to_the_third_quartile() {
    let values = ["7", "1", "6", "2", "5", "3", "4"];
    let data = extended_data("val", &[&["a"; 7]], &values);
    // The quartiles of QUARTILE.EXC are 2 and 6, and those of QUARTILE.INC 2.5
    // and 5.5.
    let height = |method: &str| {
        let layout = format!(r#"<c:statistics quartileMethod="{method}"/>"#);
        let series = extended_series("boxWhisker", &layout, &[]);
        let series = series.replace("</c:layoutPr>", &format!("</c:layoutPr>{}", fill(RED)));
        let drawn = draw_extended(&data, &(series + EXTENDED_AXES));
        let [_, top, _, bottom] = drawn.shapes(RED)[0];
        let unit = (drawn.text("0")[1] - drawn.text("8")[1]) / 8.0;
        (bottom - top) / unit
    };
    let [exclusive, inclusive] = ["exclusive", "inclusive"].map(height);
    assert!((exclusive - 4.0).abs() < 0.01, "{exclusive}");
    assert!((inclusive - 3.0).abs() < 0.01, "{inclusive}");
}

#[test]
fn rectangles_of_a_treemap_share_the_colour_of_their_group() {
    // Only the first row of a group has its name.
    let leaves: &[&str] = &["p", "q", "r", "s"];
    let data = extended_data(
        "size",
        &[leaves, &["A", "", "B", ""]],
        &["1", "3", "5", "7"],
    );
    let drawn = draw_extended(&data, &extended_series("treemap", "", &[]));
    let groups = [GREEN, RED].map(|color| drawn.shapes(color));
    let area = |[left, top, right, bottom]: &[f32; 4]| (right - left) * (bottom - top);
    let areas = groups.map(|group| group.iter().map(area).collect::<Vec<_>>());
    let unit = areas.iter().flatten().sum::<f32>() / 16.0;
    // The largest come first.
    for (own, values) in areas.iter().zip([[7.0, 5.0], [3.0, 1.0]]) {
        assert_eq!(own.len(), 2);
        for (own, value) in own.iter().zip(values) {
            assert!((own / unit - value).abs() < 0.05, "{areas:?}");
        }
    }
}

#[test]
fn hostile_data_of_extended_charts_is_drawn_without_failure() {
    let values = [
        &["NaN", "inf", "-inf", "1"][..],
        &["1e308", "-1e308", "1e308", "1e308"],
        &["5e-324", "0", "-0", "5e-324"],
        &["", "x", "1e999", "3"],
        &["-1", "-2", "-3"],
        &[],
    ];
    let layouts = [
        "",
        r#"<c:binning underflow="1e308" overflow="-1e308"><c:binSize val="5e-324"/></c:binning><c:subtotals><c:idx val="4294967295"/><c:idx val="-1"/></c:subtotals><c:visibility nonoutliers="1" meanLine="1"/>"#,
        r#"<c:binning underflow="auto" overflow="auto"><c:binCount val="4294967295"/></c:binning><c:parentLabelLayout val="banner"/><c:statistics quartileMethod="inclusive"/>"#,
        "<c:aggregation/>",
    ];
    let axes = r#"<c:axis id="0"><c:catScaling gapWidth="1e300"/><c:tickLabels/></c:axis><c:axis id="1"><c:valScaling min="1e308" max="-1e308" majorUnit="5e-324"/><c:tickLabels/></c:axis>"#;
    let labels = r#"<c:dataLabels pos="outEnd"><c:visibility seriesName="1" categoryName="1" value="1"/></c:dataLabels><c:dataId"#;
    let kinds = [
        "clusteredColumn",
        "paretoLine",
        "waterfall",
        "funnel",
        "boxWhisker",
        "treemap",
        "sunburst",
        "regionMap",
        "other",
    ];
    for kind in kinds {
        for values in values {
            for layout in layouts {
                for (axes, size) in [(EXTENDED_AXES, "val"), (axes, "size")] {
                    let names: &[&str] = &["", "b", "b", ""];
                    let data = extended_data(size, &[names, names, &[]], values);
                    let series = extended_series(kind, layout, &[RED]);
                    let series = series.replace("<c:dataId", labels);
                    draw_extended(&data, &(series + axes));
                }
            }
        }
    }
}
