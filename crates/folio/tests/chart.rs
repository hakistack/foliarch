//! What charts look like on the page.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::sync::LazyLock;

use common::zip;
use folio::layout::{FontLibrary, Item, layout_word};
use folio::{Diagnostics, Engine};
use folio_core::drawing::PathCommand;
use folio_core::word::Rgb;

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
                _ => {}
            }
        }
    }
}

/// A document with an object that can refer to a chart as `rId1`.
fn document(object: &str, chart: &str) -> Vec<u8> {
    let open = "http://schemas.openxmlformats.org";
    let office = format!("{open}/officeDocument/2006/relationships");
    let package = format!("{open}/package/2006");
    let kind = "application/vnd.openxmlformats-officedocument";
    let [width, height] = SIZE.map(|v| v * 635.0);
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
                r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/chart" Target="chart.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml".into(),
            format!(
                r#"<w:document xmlns:w="{open}/wordprocessingml/2006/main" xmlns:r="{office}" xmlns:wp="{open}/drawingml/2006/wordprocessingDrawing" xmlns:a="{open}/drawingml/2006/main" xmlns:c="{open}/drawingml/2006/chart" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><w:body><w:p><w:r><w:drawing><wp:inline><wp:extent cx="{width}" cy="{height}"/><a:graphic><a:graphicData>{object}</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
            ),
        ),
        (
            "word/chart.xml".into(),
            format!(
                r#"<c:chartSpace xmlns:c="{open}/drawingml/2006/chart" xmlns:a="{open}/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/>{chart}</c:chart></c:chartSpace>"#
            ),
        ),
    ])
}

fn draw_object(object: &str, chart: &str) -> (Drawn, Diagnostics) {
    let engine = Engine::builder().build();
    let (doc, mut diagnostics) = engine.read_word(&document(object, chart)).unwrap();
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
    ];
    let extras = r#"<c:grouping val="percentStacked"/><c:gapWidth val="1e300"/><c:firstSliceAng val="-1e300"/><c:holeSize val="-7"/><c:hiLowLines/><c:upDownBars/>"#;
    for kind in kinds {
        for values in values {
            for scaling in scalings {
                let cache = format!(
                    r#"<c:numLit>{}<c:formatCode>[&gt;=1e999]0E+0;;"</c:formatCode><c:pt idx="-1"><c:v>1</c:v></c:pt></c:numLit>"#,
                    points(values)
                );
                let series = format!(
                    r#"<c:ser><c:idx val="-1"/><c:explosion val="1e300"/><c:dLbls><c:showVal val="1"/><c:showPercent val="1"/></c:dLbls><c:trendline><c:trendlineType val="poly"/><c:order val="6"/><c:forward val="1e308"/></c:trendline><c:errBars><c:errValType val="stdDev"/><c:val val="1e308"/></c:errBars><c:xVal>{cache}</c:xVal><c:cat>{cache}</c:cat><c:val>{cache}</c:val><c:yVal>{cache}</c:yVal><c:bubbleSize>{cache}</c:bubbleSize></c:ser>"#
                );
                let axis = |id: u8, tag: &str| {
                    format!(
                        r#"<c:{tag}><c:axId val="{id}"/><c:scaling>{scaling}</c:scaling><c:majorGridlines/><c:minorGridlines/><c:majorUnit val="5e-324"/><c:minorUnit val="5e-324"/><c:crossesAt val="1e308"/><c:tickLblSkip val="2147483647"/></c:{tag}>"#
                    )
                };
                for tag in ["catAx", "dateAx", "valAx"] {
                    let axes = axis(1, tag) + &axis(2, "valAx");
                    draw(&format!(
                        r#"<c:plotArea><c:{kind}>{extras}{series}{series}<c:axId val="1"/><c:axId val="2"/></c:{kind}>{axes}</c:plotArea><c:legend/>"#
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
