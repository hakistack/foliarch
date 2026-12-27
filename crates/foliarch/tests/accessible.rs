//! What people who do not see the pages get to read, and in which order.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed setup fails the test"
)]

mod common;

use std::collections::BTreeMap;
use std::sync::LazyLock;

use common::{Docx, SECTION, p};
use foliarch::document::{
    Cell, Chart, Column, Document, Figure, Image, Layer, List, Panel, Row, Span, Table, Text,
};
use foliarch::layout::structure::{ContentId, Element, Part, Role};
use foliarch::layout::{FontLibrary, Item, Layout, layout_word, read_structure};
use foliarch::{Archive, ConvertOptions, Engine, Error, Format, Limits, Moment, Standards};

static FONTS: LazyLock<FontLibrary> = LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());

const DOT: &str =
    "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><path d='M0 0h9v9z'/></svg>";

fn standards() -> Standards {
    let now = Moment::parse("2026-12-27T10:00").unwrap();
    Standards::new()
        .archive(Archive::A2a)
        .accessible()
        .date(now)
}

type Pieces = BTreeMap<(ContentId, u32, usize), String>;

/// Collects the text of the named content, with `*` for what is no text.
fn collect(items: &[Item], name: Option<(ContentId, u32)>, out: &mut Pieces) {
    for item in items {
        let text = match item {
            Item::Tagged(own) => {
                collect(&own.items, Some((own.id, own.at)), out);
                continue;
            }
            Item::Group(group) => {
                collect(&group.items, name, out);
                continue;
            }
            Item::Text(run) => {
                let starts = run.glyphs.iter().map(|glyph| glyph.text.start);
                let ends = run.glyphs.iter().map(|glyph| glyph.text.end);
                run.text[starts.min().unwrap_or(0)..ends.max().unwrap_or(0)].to_owned()
            }
            Item::Link(..) => continue,
            _ => "*".into(),
        };
        if let Some((id, at)) = name {
            out.insert((id, at, out.len()), text);
        }
    }
}

/// The structure in one line, such as `P(See Link(this))`.
fn outline(layout: &Layout) -> String {
    let mut pieces = Pieces::new();
    for page in &layout.pages {
        collect(&page.items, None, &mut pieces);
    }
    let parts = &layout.structure.as_ref().unwrap().parts;
    parts.iter().map(|part| write(part, &pieces)).collect()
}

fn write(part: &Part, pieces: &Pieces) -> String {
    let Element {
        role,
        language,
        parts,
    } = match part {
        Part::Content(id) => {
            let own = pieces.range((*id, 0, 0)..(ContentId(id.0 + 1), 0, 0));
            return own.map(|(_, text)| text.as_str()).collect();
        }
        Part::Element(own) => own,
    };
    let name = match role {
        Role::Heading(level, _) => format!("H{level}"),
        Role::Paragraph => "P".into(),
        Role::List(_) => "L".into(),
        Role::Item => "LI".into(),
        Role::Label => "Lbl".into(),
        Role::Body => "Body".into(),
        Role::TableHead => "Head".into(),
        Role::TableBody => "Rows".into(),
        Role::TableFoot => "Foot".into(),
        Role::Row => "TR".into(),
        Role::Cell(span) => format!("TD{}x{}", span.columns, span.rows),
        Role::HeaderCell(scope, _) => format!("TH{scope:?}"),
        Role::Figure { description, .. } => {
            format!("Figure[{}]", description.as_deref().unwrap_or("?"))
        }
        other => format!("{other:?}"),
    };
    let language = language.as_ref().map(|own| format!("@{own}"));
    let inside: String = parts.iter().map(|part| write(part, pieces)).collect();
    if inside.is_empty() && !name.starts_with('T') {
        return inside;
    }
    format!("{name}{}({inside})", language.unwrap_or_default())
}

#[test]
fn a_word_document_is_read_like_it_is_written() {
    let run = |props: &str, text: &str| {
        format!(r#"<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let item = |level: u8, text: &str| {
        let numbering = format!(
            r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr><w:ind w:left="{}" w:hanging="300"/>"#,
            400 * (u32::from(level) + 1)
        );
        p(&numbering, text)
    };
    let cell = |props: &str, text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="1200" w:type="dxa"/>{props}</w:tcPr>{}</w:tc>"#,
            p("", text)
        )
    };
    let table = [
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1200"/><w:gridCol w:w="1200"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr>"#,
        &cell("", "h1"),
        &cell("", "h2"),
        "</w:tr><w:tr>",
        &cell(r#"<w:vMerge w:val="restart"/>"#, "tall"),
        &cell("", "b"),
        "</w:tr><w:tr>",
        &cell("<w:vMerge/>", ""),
        &cell("", "c"),
        "</w:tr></w:tbl>",
    ]
    .concat();
    let body = [
        p(r#"<w:outlineLvl w:val="0"/>"#, "Title"),
        format!(
            r#"<w:p>{}<w:hyperlink w:anchor="x">{}</w:hyperlink>{}<w:r><w:footnoteReference w:id="2"/></w:r></w:p>"#,
            run("", "see "),
            run(r#"<w:lang w:val="fr-FR"/>"#, "ici"),
            run("", " now"),
        ),
        item(0, "one"),
        item(1, "deep"),
        item(0, "two"),
        table,
        p("", "end"),
    ]
    .concat();
    let level = |level: u8| {
        format!(
            r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%{}."/></w:lvl>"#,
            level + 1
        )
    };
    let numbering = format!(
        r#"<w:abstractNum w:abstractNumId="0">{}{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#,
        level(0),
        level(1)
    );
    let mut docx = Docx::new(body)
        .part("numbering", numbering)
        .part("header", p("", "on every page"))
        .part(
            "footnotes",
            format!(r#"<w:footnote w:id="2">{}</w:footnote>"#, p("", "remark")),
        );
    docx.section = format!(r#"<w:headerReference w:type="default" r:id="header"/>{SECTION}"#);

    let engine = Engine::builder().build();
    let (mut doc, _) = engine.read_word(&docx.build()).unwrap();
    let (structure, _) = read_structure(&mut doc);
    let (mut layout, _) = layout_word(&doc, &FONTS, engine.limits()).unwrap();
    layout.structure = Some(structure.into());
    assert_eq!(
        outline(&layout),
        "H1(Title)\
         P(see Link(Span@fr-FR(ici)) now1)Note(P(remark))\
         L(LI(Lbl(1. )Body(P(one)L(LI(Lbl(1. )Body(P(deep))))))LI(Lbl(2. )Body(P(two))))\
         Table(Head(TR(THColumn(P(h1))THColumn(P(h2))))\
         Rows(TR(TD1x2(P(tall))TD1x1(P(b)))TR(TD1x1(P(c)))))\
         P(end)"
    );
    // A language and a title are missing until somebody names them.
    let options = ConvertOptions::new(Format::Pdf).standards(standards());
    let error = engine.convert(&docx.build(), &options).unwrap_err();
    assert!(error.to_string().contains("no title"), "{error}");
    let options = options.title("Title").language("en");
    let (pdf, _) = engine.convert(&docx.build(), &options).unwrap();
    let pdf = String::from_utf8_lossy(&pdf);
    assert!(pdf.contains("<pdfuaid:part>1<") && pdf.contains("<pdfaid:conformance>A<"));
}

#[test]
fn a_document_from_code_is_read_without_its_boxes() {
    let table = Table::new([Column::fill(), Column::fill()])
        .header(["Name", "Sum"])
        .rows((1..=90).map(|number| [format!("n{number}"), String::from("x")]))
        .footer([Cell::new("all").columns(2)]);
    let document = Document::new()
        .title("Report")
        .language("en")
        .standards(standards())
        .header("top")
        .behind(Layer::new("mark"))
        .with(Text::new("Report").heading(1))
        .with(
            Row::new()
                .share(1.0, "left")
                .share(1.0, Panel::new().with("right").padding(4.0, 4.0)),
        )
        .with(List::bullets().item("dot"))
        .with(Text::new("go ").span(Span::new("there").link("https://example.com")))
        .with(Image::new(DOT.as_bytes()).description("a dot"))
        .with(Image::new(DOT.as_bytes()).decoration())
        .with(Figure::new("turned").turn(90.0))
        .with(table);
    let (layout, _) = document.layout(&FONTS, &Limits::default()).unwrap();
    assert!(layout.pages.len() > 1);
    let outline = outline(&layout);
    let (before, table) = outline.split_once("Table(").unwrap();
    assert_eq!(
        before,
        "H1(Report)P(left)P(right)L(LI(Lbl(• )Body(P(dot))))P(go Link(there))\
         Figure[a dot](*)P(turned)"
    );
    // Heads that are repeated on other pages are read once.
    assert!(table.starts_with("Head(TR(THColumn(Name)THColumn(Sum)))Rows(TR(TD1x1(n1)TD1x1(x))"));
    assert!(
        table.ends_with("TR(TD1x1(n90)TD1x1(x)))Foot(TR(TD2x1(all))))"),
        "{table}"
    );
    document.pdf(&FONTS, &Limits::default()).unwrap();

    let chart = Chart::columns(["a"]).series("s", [1.0]);
    let wrong = document.with(Text::new("Deep").heading(3)).with(chart);
    let Err(Error::Export { message, .. }) = wrong.pdf(&FONTS, &Limits::default()) else {
        panic!("it does not follow the standards");
    };
    assert_eq!(
        message,
        "the document cannot follow PDF/A-2a and PDF/UA-1: \
         the heading \"Deep\" of level 3 follows one of level 1; \
         the chart that is number 2 of all images has no text that describes it"
    );
}

#[cfg(feature = "html")]
#[test]
fn html_is_read_as_its_elements_say() {
    let html = format!(
        "<!DOCTYPE html><html lang=en><title>T</title>\
         <style>@page {{ size: 300px 200px; margin: 0 }} h2::before {{ content: '# ' }}</style>\
         <h1>Top</h1><p>some <b>bold</b> <i lang=es>texto</i>\n and <a href='https://x.example'>a <em>link</em></a></p>\
         <ol><li>one<li>two<ul><li>deep</ul></ol>\
         <img alt='a dot' src=\"data:image/svg+xml,{DOT}\"><img alt='' src=\"data:image/svg+xml,{DOT}\">\
         <a href='https://y.example' style='display: block'><h2>Card</h2></a>\
         <table><caption>Sums</caption><thead><tr><th>A<th>B</thead>\
         <tr><th scope=row>r<td rowspan=2>v<tr><td>w</table>\
         <table><tr><td>1<td rowspan=2>2<td>3<td rowspan=2>4<td>5<tr></table>\
         <style>.line li, .line dt, .line dd {{ display: inline }} .line::after {{ content: '!' }}</style>\
         <ul class=line><li>x</li> <li>y</li></ul>\
         <dl class=line><dt>t</dt> <dd>d</dd></dl>\
         <table class=line style='display: block'><thead><tr><th>only</table>\
         <h2><img alt='a logo' src=\"data:image/svg+xml,{DOT}\"></h2>\
         <p aria-hidden=true>nothing</p>"
    );
    let html = foliarch::html::Html::new(html).standards(standards());
    let (layout, _, _) = html.layout(&FONTS, &Limits::default()).unwrap();
    assert_eq!(
        outline(&layout),
        "H1(Top)P(some bold Span@es(texto) and Link(a link))\
         L(LI(Lbl(1.\u{a0})Body(one))LI(Lbl(2.\u{a0})Body(P(two)L(LI(Body(deep))))))\
         P(Figure[a dot](*))Link(H2(# Card))\
         Table(Caption(Sums)Head(TR(THColumn(A)THColumn(B)))\
         Rows(TR(THRow(r)TD1x2(v))TR(TD1x1(w))))\
         Table(Rows(TR(TD1x1(1)TD1x2(2)TD1x1(3)TD1x2(4)TD1x1(5))TR(TD1x1()TD1x1()TD1x1())))\
         L(LI(Body(x))LI(Body(y))LI(Body(!)))L(LI(Lbl(t)Body(d))LI(Body(!)))\
         P(!)Table(Head(TR(THColumn(only))))H2(# Figure[a logo](*))"
    );
    html.pdf(&FONTS, &Limits::default()).unwrap();
}

#[test]
fn what_has_no_structure_only_follows_the_other_standards() {
    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf).from(Format::Csv);
    let archive = |level| {
        let standards = Standards::new().archive(level);
        let now = Moment::parse("2026-12-27T10:00").unwrap();
        engine.convert(b"a,b", &options.clone().standards(standards).now(now))
    };
    let (pdf, _) = archive(Archive::A2u).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("<pdfaid:conformance>U<"));
    let error = archive(Archive::A2a).unwrap_err().to_string();
    assert!(
        error.contains("the structure of the document is not known"),
        "{error}"
    );
    // The clock is never read.
    let options = options.standards(Standards::new().archive(Archive::A2b));
    let error = engine.convert(b"a,b", &options).unwrap_err().to_string();
    assert!(error.contains("the date of the file is not set"), "{error}");
}

#[cfg(feature = "html")]
#[test]
fn a_standard_does_not_change_how_pages_look() {
    let engine = Engine::builder().build();
    let pixels = |standards: Standards| {
        let logo = "<svg width=60 height=60 aria-label=logo><rect width=60 height=60 fill='teal'/>\
             <path d='M10 10h40v40' stroke='white' stroke-width=9 fill='none'/></svg>";
        let html = format!(
            "<!DOCTYPE html><html lang=en><title>T</title>\
             <style>@page {{ size: 300px 300px; margin: 10px }} div {{ background: navy; color: white }}\
             svg {{ display: block }} td {{ background: silver; border: 2px solid red }} table {{ border-collapse: collapse }}\
             section {{ background: linear-gradient(red, blue); height: 30px; opacity: .5 }}</style>\
             {logo}<div>words</div><table><tr><td>cell<td>{logo}</table><section></section>\
             <p style='transform: rotate(9deg)'>turned</p>"
        );
        let html = foliarch::html::Html::new(html).standards(standards);
        let pdf = engine.write_html(&html).unwrap();
        let png = engine.draw_page(&pdf.bytes, 0, 96.0).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut out).unwrap();
        out
    };
    let (usual, own) = (pixels(Standards::new()), pixels(standards()));
    assert_eq!(usual.len(), own.len());
    let far = usual.iter().zip(&own).filter(|(a, b)| a.abs_diff(**b) > 12);
    assert_eq!(far.count(), 0);
}
