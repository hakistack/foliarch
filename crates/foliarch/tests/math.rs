//! Where the parts of equations end up, with any installed fonts.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use common::{Docx, p};
use foliarch::Engine;
use foliarch::layout::{Area, FontLibrary, Item, layout_word, word_text};

/// Left margin and right edge of the text area.
const LEFT: f32 = 1440.0;
const RIGHT: f32 = 7200.0;

/// A visible character. Positions are in twips; `y` is the baseline.
#[derive(Clone, Debug)]
struct Sign {
    text: String,
    x: f32,
    end: f32,
    y: f32,
    size: f32,
}

/// What a page shows of equations and the text around them.
struct Shown {
    signs: Vec<Sign>,
    rules: Vec<Area>,
}

impl Shown {
    /// Finds the only sign with this text.
    fn sign(&self, text: &str) -> &Sign {
        let found: Vec<_> = self.signs.iter().filter(|s| s.text == text).collect();
        assert_eq!(found.len(), 1, "occurrences of {text:?}");
        found[0]
    }
}

fn math(content: &str) -> String {
    format!(
        r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">{content}</m:oMath>"#
    )
}

fn display(justification: &str, content: &str) -> String {
    format!(
        r#"<w:p><m:oMathPara xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:oMathParaPr><m:jc m:val="{justification}"/></m:oMathParaPr>{}</m:oMathPara></w:p>"#,
        math(content)
    )
}

fn r(text: &str) -> String {
    format!("<m:r><m:t>{text}</m:t></m:r>")
}

/// An equation between the words `P` and `Q`.
fn between(content: &str) -> String {
    let word = |text| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    format!("<w:p>{}{}{}</w:p>", word("P "), math(content), word(" Q"))
}

fn show(body: String) -> Shown {
    let engine = Engine::builder().build();
    let (doc, _) = engine.read_word(&Docx::new(body).build()).unwrap();
    let library = FontLibrary::new(true, &[""; 0]).unwrap();
    let (layout, _) = layout_word(&doc, &library, engine.limits()).unwrap();
    let mut shown = Shown {
        signs: Vec::new(),
        rules: Vec::new(),
    };
    for item in layout.pages.iter().flat_map(|page| &page.items) {
        match item {
            Item::Text(run) => {
                let mut x = run.x;
                for glyph in &run.glyphs {
                    let end = x + glyph.advance * run.size;
                    let text = run.text[glyph.text.clone()].trim();
                    if !text.is_empty() {
                        shown.signs.push(Sign {
                            text: text.into(),
                            x,
                            end,
                            y: run.y - glyph.y_offset * run.size,
                            size: run.size,
                        });
                    }
                    x = end;
                }
            }
            Item::Rect(area, _) => shown.rules.push(*area),
            _ => {}
        }
    }
    shown
}

#[test]
fn a_fraction_has_its_bar_between_numerator_and_denominator() {
    let fraction = format!(
        "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
        r("a"),
        r("b")
    );
    let shown = show(between(&fraction));
    let (a, b) = (shown.sign("a"), shown.sign("b"));
    let baseline = shown.sign("P").y;
    assert!(a.y < baseline && baseline < b.y);
    let bar = shown.rules.first().unwrap();
    assert!(a.y < bar.y && bar.y + bar.height < b.y);
    assert!(bar.x <= a.x.min(b.x) + 1.0 && a.end.max(b.end) <= bar.x + bar.width + 1.0);
}

#[test]
fn scripts_are_smaller_and_away_from_the_baseline() {
    let scripts = format!(
        "<m:sSubSup><m:e>{}</m:e><m:sub>{}</m:sub><m:sup>{}</m:sup></m:sSubSup>",
        r("x"),
        r("i"),
        r("n")
    );
    let shown = show(between(&scripts));
    let (base, sub, sup) = (shown.sign("x"), shown.sign("i"), shown.sign("n"));
    assert!(sup.y < base.y && base.y < sub.y);
    assert!(sup.size < base.size && sub.size == sup.size);
    assert!(base.x < sub.x && base.x < sup.x);
}

#[test]
fn a_radical_covers_its_content() {
    let radical = format!(
        "<m:rad><m:deg>{}</m:deg><m:e>{}</m:e></m:rad>",
        r("n"),
        r("x")
    );
    let shown = show(between(&radical));
    let (degree, sign, content) = (shown.sign("n"), shown.sign("√"), shown.sign("x"));
    assert!(sign.end <= content.x + 1.0);
    assert!(degree.x < content.x && degree.y < content.y);
    let bar = shown.rules.first().unwrap();
    assert!(bar.y < content.y && bar.x + bar.width >= content.end - 1.0);
}

#[test]
fn neighbours_of_an_inline_equation_share_its_baseline() {
    let shown = show(between(&r("x=y")));
    let baseline = shown.sign("P").y;
    for text in ["x", "=", "y", "Q"] {
        assert_eq!(shown.sign(text).y, baseline, "{text}");
    }
    assert!(shown.sign("P").end < shown.sign("x").x);
    assert!(shown.sign("y").end < shown.sign("Q").x);
}

#[test]
fn a_display_equation_follows_its_justification() {
    let edges = |justification| {
        let shown = show(display(justification, &r("x=y")));
        (shown.sign("x").x - LEFT, RIGHT - shown.sign("y").end)
    };
    // Italic letters may reach a little beyond their advance.
    let close = |a: f32, b: f32| (a - b).abs() < 40.0;
    let (left, right) = edges("center");
    assert!(close(left, right) && left > 1000.0);
    assert!(close(edges("left").0, 0.0));
    assert!(close(edges("right").1, 0.0));
}

#[test]
fn a_long_display_equation_breaks_before_an_operator() {
    let terms: Vec<_> = (0..60).map(|i| format!("a{i}")).collect();
    let shown = show(display("left", &r(&terms.join("+"))));
    assert!(shown.signs.iter().all(|sign| sign.end <= RIGHT + 1.0));
    let starts: Vec<_> = shown
        .signs
        .windows(2)
        .filter(|pair| pair[1].y > pair[0].y)
        .map(|pair| pair[1].text.as_str())
        .collect();
    assert!(!starts.is_empty());
    assert!(starts.iter().all(|text| *text == "+"), "{starts:?}");
}

#[test]
fn a_tall_equation_makes_room_between_lines() {
    let fraction = format!(
        "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
        r("a"),
        r("b")
    );
    let tall = format!(
        "<m:f><m:num>{fraction}</m:num><m:den>{}</m:den></m:f>",
        r("c")
    );
    let distance = |middle: String| {
        let shown = show(p("", "A") + &middle + &p("", "B"));
        shown.sign("B").y - shown.sign("A").y
    };
    let plain = distance(display("center", &r("x")));
    assert!(distance(display("center", &tall)) > plain + 200.0);
}

#[test]
fn plain_text_writes_equations_on_one_line() {
    let fraction = format!(
        "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
        r("a+b"),
        r("c")
    );
    let square = format!(
        "<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>",
        r("x"),
        r("2")
    );
    let engine = Engine::builder().build();
    let docx = Docx::new(between(&(fraction + &r("=") + &square)));
    let (doc, _) = engine.read_word(&docx.build()).unwrap();
    assert_eq!(word_text(&doc).trim(), "P (a+b)/c=x^2 Q");
}

#[test]
fn hostile_equations_do_not_panic() {
    let nested =
        |open: &str, close: &str, depth| open.repeat(depth) + &r("x") + &close.repeat(depth);
    let cells = format!("<m:e>{}</m:e>", r("x")).repeat(300);
    let bodies = [
        nested("<m:f><m:num>", "</m:num></m:f>", 60),
        nested("<m:rad><m:e>", "</m:e></m:rad>", 60),
        nested("<m:d><m:e>", "</m:e></m:d>", 60),
        format!("<m:m><m:mr>{cells}</m:mr><m:mr/></m:m>"),
        "<m:f/><m:sSup/><m:sSubSup/><m:sPre/><m:rad/><m:nary/><m:d/><m:acc/><m:bar/><m:m/><m:eqArr/><m:func/><m:limLow/><m:box/><m:borderBox/><m:phant/><m:groupChr/>".into(),
        format!(r#"<m:r><w:rPr><w:sz w:val="99999999999"/></w:rPr><m:t>x</m:t></m:r><m:r><m:rPr><m:brk m:alnAt="-7"/></m:rPr><m:t>&amp;&amp;=</m:t></m:r>{}"#, r("")),
    ];
    for body in bodies {
        let shown = show(between(&body) + &display("bogus", &body));
        let finite = |s: &Sign| [s.x, s.end, s.y, s.size].iter().all(|v| v.is_finite());
        assert!(shown.signs.iter().all(finite));
    }
}
