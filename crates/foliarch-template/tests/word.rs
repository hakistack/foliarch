//! Word documents that are templates, as programs use them.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed setup fails the test"
)]

use std::io::{Cursor, Read, Write};

use foliarch_core::Error;
use foliarch_template::{Model, Sources, Templates};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

const NAMES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
    xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
    xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
    xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
    xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";
const KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A file with a body, and other parts with the last word of their kind.
fn docx(body: &str, relations: &str, others: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut own = relations.to_owned();
    let mut root = String::new();
    for (kind, name, _) in others {
        let own = match *kind {
            "core-properties" => &mut root,
            _ => &mut own,
        };
        *own += &format!("<Relationship Id=\"{kind}\" Type=\"{KIND}/{kind}\" Target=\"{name}\"/>");
    }
    let all = |own: &str| {
        format!(
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{own}</Relationships>"
        )
    };
    let main = "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml";
    let mut parts = vec![
        (
            "[Content_Types].xml".to_owned(),
            format!(
                "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
                 <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
                 <Override PartName=\"/word/document.xml\" ContentType=\"{main}\"/></Types>"
            ),
        ),
        (
            "_rels/.rels".to_owned(),
            all(&format!(
                "<Relationship Id=\"m\" Type=\"{KIND}/officeDocument\" Target=\"word/document.xml\"/>{root}"
            )),
        ),
        (
            "word/document.xml".to_owned(),
            format!("<w:document {NAMES}><w:body>{body}</w:body></w:document>"),
        ),
        ("word/_rels/document.xml.rels".to_owned(), all(&own)),
    ];
    for (_, name, content) in others {
        parts.push((
            format!("word/{name}").replace("word/../", ""),
            content.replace("NAMES", NAMES),
        ));
    }
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn part(file: &[u8], name: &str) -> Vec<u8> {
    let mut archive = ZipArchive::new(Cursor::new(file)).unwrap();
    let mut out = Vec::new();
    let mut entry = archive.by_name(name).unwrap();
    entry.read_to_end(&mut out).unwrap();
    out
}

fn text(file: &[u8], name: &str) -> String {
    String::from_utf8(part(file, name)).unwrap()
}

/// The body of a document filled with data.
fn fill(body: &str, data: &str) -> Result<String, Error> {
    let template = Templates::new().compile_word("a.docx", &docx(body, "", &[]))?;
    let xml = text(
        &template.render(&Model::from_json(data)?)?,
        "word/document.xml",
    );
    let (_, xml) = xml.split_once("<w:body>").unwrap();
    // Which text keeps its blanks is of no interest here.
    let xml = xml.replace(" xml:space=\"preserve\"", "");
    Ok(xml.strip_suffix("</w:body></w:document>").unwrap().into())
}

fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn row(cells: &[&str]) -> String {
    let cell = |text: &&str| format!("<w:tc>{}</w:tc>", p(text));
    format!(
        "<w:tr>{}</w:tr>",
        cells.iter().map(cell).collect::<String>()
    )
}

/// Places and codes of all problems, and their messages.
fn problems(body: &str, data: &str) -> Vec<(String, String)> {
    let Err(Error::Template(all)) = fill(body, data) else {
        panic!("it has no problems");
    };
    let own = |own: foliarch_core::TemplateProblem| {
        let place = format!("{}:{}:{} {}", own.file, own.line, own.column, own.code);
        (place, own.message)
    };
    all.into_iter().map(own).collect()
}

#[test]
fn values_are_text_with_the_format_of_the_tag() {
    // Word divides text as it likes, and makes quotes curly.
    let body = "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>To {{ cust</w:t></w:r><w:proofErr/>\
        <w:r><w:t>omer.name | string.append “!”</w:t></w:r><w:r><w:t> }}, {{ n }}{</w:t></w:r></w:p>";
    let data = r#"{"customer": {"name": "<w:p/> & {{ n }}\nB\tC\u0001"}, "n": 2.50}"#;
    let expected = "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>To &lt;w:p/&gt; &amp; {{ n }}</w:t><w:br/><w:t>B</w:t>\
        <w:tab/><w:t>C!</w:t></w:r><w:proofErr/><w:r><w:t></w:t></w:r><w:r><w:t>, 2.5&#123;</w:t></w:r></w:p>";
    assert_eq!(fill(body, data).unwrap(), expected);
}

#[test]
fn tags_in_a_row_repeat_it() {
    let table = |rows: &str| format!("<w:tbl><w:tblPr/>{rows}</w:tbl>");
    let head = row(&["Name", "Price"]);
    let data = r#"{"lines": [{"n": "a", "p": 1}, {"n": "b", "p": 2}], "none": []}"#;

    let own = row(&["{{ for x in lines }}{{ x.n }}", "{{ x.p }}{{ end }}"]);
    let filled = table(&[&*head, &row(&["a", "1"]), &row(&["b", "2"])].concat());
    assert_eq!(
        fill(&table(&[&*head, &own].concat()), data).unwrap(),
        filled
    );

    // Rows that have only tags go.
    let own = [
        row(&["{{ total = 0; for x in lines }}", ""]),
        row(&["{{ x.n }}{{ total = total + x.p }}", "{{ x.p }}"]),
        row(&["{{ end }}", ""]),
        row(&["", "{{ total }}"]),
    ];
    let rest = [row(&["a", "1"]), row(&["b", "2"]), row(&["", "3"])];
    assert_eq!(
        fill(&table(&own.concat()), data).unwrap(),
        table(&rest.concat())
    );

    // Lines to fill in by hand have nothing but the tags.
    let own = row(&["{{ for i in 1..2 }}", "{{ end }}"]);
    let filled = [row(&["", ""]), row(&["", ""])].concat();
    assert_eq!(fill(&table(&own), data).unwrap(), table(&filled));

    // Without its rows a table would be damaged, and the paragraphs around it stay.
    let own = row(&["{{ for x in none }}{{ x.n }}", "{{ end }}"]);
    let body = [p("1"), table(&own), p("2")].concat();
    assert_eq!(fill(&body, data).unwrap(), [p("1"), p("2")].concat());
}

#[test]
fn tags_in_paragraphs_of_their_own_repeat_what_is_between() {
    let body = [
        p("{{ for x in items }}"),
        p("{{ if x > 1 }}"),
        p("many {{ x }}"),
        p("{{ else }}"),
        p("one"),
        p("{{ end }}"),
        p("{{ end }}"),
        p("end"),
    ];
    let filled = fill(&body.concat(), r#"{"items": [1, 2]}"#).unwrap();
    assert_eq!(filled, [p("one"), p("many 2"), p("end")].concat());

    // Tables that follow each other would become one.
    let table = |text: &str| format!("<w:tbl>{}</w:tbl>", row(&[text]));
    let body = [p("{{ for x in items }}"), table("{{ x }}"), p("{{ end }}")];
    let filled = fill(&body.concat(), r#"{"items": [1, 2]}"#).unwrap();
    assert_eq!(filled, [&*table("1"), "<w:p/>", &table("2")].concat());
}

#[test]
fn tags_inside_of_a_paragraph_repeat_or_leave_out_words() {
    let body = p("{{ for x in items }}{{ x }}{{ if !for.last }}, {{ end }}{{ end }}.");
    let filled = fill(&body, r#"{"items": ["a", "b"]}"#).unwrap();
    let words = filled.replace("</w:t></w:r><w:r><w:t>", "");
    assert_eq!(words, p("a, b."));

    // An `if` around the whole paragraph takes it along, and a cell keeps one.
    let line = p("{{ if note }}Note: {{ note }}{{ end }}");
    let body = format!("{line}<w:tbl><w:tr><w:tc>{line}</w:tc></w:tr></w:tbl>");
    let none = fill(&body, r#"{"note": null}"#).unwrap();
    assert_eq!(none, "<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>");
    let some = fill(&body, r#"{"note": "x"}"#).unwrap();
    assert_eq!(some.matches("Note: x").count(), 2);
}

#[test]
fn repeated_content_has_numbers_of_its_own() {
    let own = "<w:p w14:paraId=\"1\" w:rsidR=\"2\"><w:bookmarkStart w:id=\"7\" w:name=\"b\"/><w:r><w:drawing>\
        <wp:inline><wp:docPr id=\"4\" name=\"a > b\"/></wp:inline></w:drawing><w:t>{{ x }}</w:t></w:r>\
        <w:bookmarkEnd w:id=\"7\"/></w:p>";
    let body = [&*p("{{ for x in items }}"), own, &p("{{ end }}")];
    let filled = fill(&body.concat(), r#"{"items": [1, 2]}"#).unwrap();
    assert!(!filled.contains("paraId") && filled.contains("w:rsidR=\"2\""));
    assert_eq!(filled.matches("<w:bookmarkStart").count(), 1);
    assert_eq!(filled.matches("<w:bookmarkEnd").count(), 1);
    assert!(filled.contains("docPr id=\"1\" name=\"a > b\"") && filled.contains("docPr id=\"2\""));
}

#[test]
fn all_mistakes_are_found_with_their_places() {
    let body = [
        p("Dear {{ name | }}"),
        p("{{ for x in items }}"),
        p("Total: {{ 1 + }} {{ open"),
    ];
    let found = problems(&body.concat(), "{}");
    let places: Vec<_> = found.iter().map(|(place, _)| &**place).collect();
    assert!(
        places[0].starts_with("a.docx:3:18 template.tag"),
        "{found:?}"
    );
    assert!(places[1].starts_with("a.docx:1:"), "{found:?}");
    assert!(places[2].starts_with("a.docx:3:"), "{found:?}");
    assert_eq!(places[3], "a.docx:2:1 template.block", "{found:?}");
    assert!(found[1].1.contains("`Dear {{ name | }}`"), "{found:?}");

    let missing = problems(
        &[p("a"), p("Mr {{ customer.nam }}")].concat(),
        r#"{"customer": {}}"#,
    );
    assert!(missing[0].0.starts_with("a.docx:2:"), "{missing:?}");

    for (body, message) in [
        (
            p("text {{ if a }}") + &p("{{ end }}"),
            "no text can be before it",
        ),
        (
            p("{{ if a }}") + &p("{{ end }} text"),
            "no text can be after it",
        ),
        (
            p("{{ if a }}") + &p("x {{ else }} y") + &p("{{ end }}"),
            "alone in its paragraph",
        ),
        (
            p("{{ if a }}") + &format!("<w:tbl>{}</w:tbl>", row(&["{{ end }}"])),
            "the same cell",
        ),
        (p("{{ end }}"), "nothing that it could end"),
        (p("{{ if a; break; end }}"), "in the middle"),
        (p("{{ capture x }}a{{ end }}"), "`capture`"),
    ] {
        let found = problems(&body, r#"{"a": true}"#);
        assert!(found[0].1.contains(message), "{body}: {found:?}");
    }
}

#[test]
fn headers_and_properties_are_filled_and_comments_go() {
    let header = "<w:hdr NAMES><w:p><w:r><w:t>{{ title }}</w:t></w:r></w:p></w:hdr>";
    let properties =
        "<c:coreProperties xmlns:c=\"c\"><c:title>On {{ title }}</c:title></c:coreProperties>";
    let comments = "<w:comments NAMES><w:comment w:id=\"0\"><w:p/></w:comment></w:comments>";
    let body = "<w:p><w:commentRangeStart w:id=\"0\"/><w:r><w:t>x</w:t></w:r>\
        <w:commentRangeEnd w:id=\"0\"/><w:r><w:commentReference w:id=\"0\"/></w:r></w:p>";
    let parts = [
        ("header", "header1.xml", header),
        ("comments", "comments.xml", comments),
        ("core-properties", "../core.xml", properties),
    ];
    let template = Templates::new()
        .compile_word("a.docx", &docx(body, "", &parts))
        .unwrap();
    let file = template
        .render(&Model::from_json(r#"{"title": "A & B"}"#).unwrap())
        .unwrap();
    assert!(text(&file, "word/header1.xml").contains(">A &amp; B</w:t>"));
    assert!(!text(&file, "word/comments.xml").contains("<w:comment "));
    assert!(!text(&file, "word/document.xml").contains("comment"));
    assert!(text(&file, "core.xml").contains("<c:title>On A &amp; B<"));
    // A template becomes a document.
    assert!(text(&file, "[Content_Types].xml").contains("document.main+xml"));
}

#[test]
fn samples_give_their_place_to_pictures_and_links_get_addresses() {
    let picture = |description: &str| {
        format!(
            "<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"1000\" cy=\"1000\"/>\
             <wp:docPr id=\"1\" name=\"P\" descr=\"{description}\"/><a:graphic><a:graphicData><pic:pic>\
             <pic:nvPicPr><pic:cNvPr id=\"0\" name=\"\"/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"old\"><a:extLst/></a:blip><a:srcRect l=\"10\"/></pic:blipFill>\
             <pic:spPr><a:xfrm><a:ext cx=\"1000\" cy=\"1000\"/></a:xfrm></pic:spPr></pic:pic>\
             </a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"
        )
    };
    let link = "<w:p><w:hyperlink r:id=\"l\"><w:r><w:t>{{ x.id }}</w:t></w:r></w:hyperlink></w:p>";
    let relations = format!(
        "<Relationship Id=\"l\" Type=\"{KIND}/hyperlink\" Target=\"https://a.b/%7B%7B%20x.id%20%7D%7D\" \
         TargetMode=\"External\"/>"
    );
    let body = [
        &*p("{{ for x in items }}"),
        &picture("{{ image x.photo }} Photo of {{ x.id }}"),
        &picture("{{ qr x.id }}"),
        link,
        &p("{{ end }}"),
    ];
    let mut wide = Vec::new();
    let mut encoder = png::Encoder::new(&mut wide, 40, 10);
    encoder.set_color(png::ColorType::Grayscale);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[0; 400]).unwrap();
    writer.finish().unwrap();

    let templates = Templates::new().sources(Sources::new().with("a.png", wide));
    let file = docx(&body.concat(), &relations, &[]);
    let template = templates.compile_word("a.docx", &file).unwrap();
    let data = r#"{"items": [{"id": "n1", "photo": "a.png"}, {"id": "n2", "photo": null}, {"id": "n1", "photo": "a.png"}]}"#;
    let file = template.render(&Model::from_json(data).unwrap()).unwrap();
    let xml = text(&file, "word/document.xml");
    let own = text(&file, "word/_rels/document.xml.rels");
    assert_eq!(xml.matches("descr=\"Photo of n1\"").count(), 2);
    assert!(!xml.contains("Photo of n2") && !xml.contains("srcRect") && !xml.contains("old"));
    // It keeps its shape inside of the sample.
    assert_eq!(xml.matches("cx=\"1000\" cy=\"250\"").count(), 4);
    assert_eq!(xml.matches("cx=\"1000\" cy=\"1000\"").count(), 6);
    assert_eq!(own.matches("Target=\"https://a.b/n1\"").count(), 1);
    assert_eq!(own.matches("Target=\"https://a.b/n2\"").count(), 1);
    assert_eq!(own.matches("Target=\"../word/media/").count(), 3);
    assert!(part(&file, "word/media/folio1.png").starts_with(b"\x89PNG"));
    assert!(text(&file, "[Content_Types].xml").contains("Extension=\"png\""));

    let wrong = data.replace("a.png", "b.png");
    let error = template.render(&Model::from_json(&wrong).unwrap());
    assert!(error.unwrap_err().to_string().contains("`b.png`"));
}
