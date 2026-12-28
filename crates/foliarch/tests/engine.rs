//! Promises of the engine that hold for every document.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::io::ErrorKind;
use std::time::Duration;

use common::{Docx, p, words, zip};
use foliarch::{ConvertOptions, DiagnosticKind, Engine, Error, Format, Limits};

fn engine() -> Engine {
    Engine::builder().build()
}

fn with_limits(limits: Limits) -> Engine {
    Engine::builder().limits(limits).build()
}

fn to(format: Format) -> ConvertOptions {
    ConvertOptions::new(format)
}

/// Uses a feature that the engine reports as approximated.
fn imperfect() -> Vec<u8> {
    let missing = r#"<w:p><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape style="width:20pt;height:20pt">
        <v:imagedata r:id="absent"/></v:shape></w:pict></w:r></w:p>"#;
    Docx::new(p("", "text") + missing).build()
}

#[test]
fn converts_to_pdf_and_text() {
    let body = p("", "Grüße, 世界") + &p("<w:pageBreakBefore/>", "second");
    let input = Docx::new(body).build();
    let (pdf, report) = engine().convert(&input, &to(Format::Pdf)).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!((report.from, report.pages), (Format::Docx, Some(2)));
    assert_eq!(report.output_bytes, pdf.len());

    let (text, report) = engine().convert(&input, &to(Format::Txt)).unwrap();
    assert_eq!(
        String::from_utf8(text).unwrap().trim(),
        "Grüße, 世界\nsecond"
    );
    assert_eq!(report.pages, None);
}

#[test]
fn characters_of_symbol_fonts_are_extracted_as_unicode() {
    let body = r#"<w:p><w:r><w:sym w:font="Symbol" w:char="F061"/><w:sym w:font="Wingdings" w:char="F0FC"/></w:r><w:r><w:rPr><w:rFonts w:ascii="Wingdings" w:hAnsi="Wingdings"/></w:rPr><w:t>J</w:t></w:r><w:r><w:t>J</w:t></w:r></w:p>"#;
    let input = Docx::new(body).build();
    let (text, _) = engine().convert(&input, &to(Format::Txt)).unwrap();
    assert_eq!(
        String::from_utf8(text).unwrap().trim(),
        "\u{3b1}\u{2714}\u{263a}J"
    );
}

#[test]
fn text_that_word_offers_instead_of_something_newer_is_shown() {
    let choice = |other: &str, text: &str| {
        format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="w16se">{other}</mc:Choice><mc:Fallback>{text}</mc:Fallback></mc:AlternateContent>"#
        )
    };
    let run = choice("<w:tab/>", "<w:t>:-)</w:t>");
    let paragraph = choice("", "<w:r><w:t>whole</w:t></w:r>");
    // What a prefix stands for decides, not the prefix.
    let shape = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
    let newer = choice("<w:r><w:t>newer</w:t></w:r>", "<w:r><w:t>older</w:t></w:r>");
    let known = format!(r#"<w:p xmlns:w16se="{shape}">{newer}</w:p>"#);
    let unknown = newer.replace(r#"Requires="w16se""#, r#"xmlns:wps="urn:x" Requires="wps""#);
    let body = format!(
        "<w:p><w:r><w:t>Hi</w:t>{run}</w:r></w:p><w:p>{paragraph}</w:p>{known}<w:p>{unknown}</w:p>"
    );
    let text = engine().convert(&Docx::new(body).build(), &to(Format::Txt));
    assert_eq!(
        String::from_utf8(text.unwrap().0).unwrap(),
        "Hi:-)\nwhole\nnewer\nolder\n"
    );
}

#[test]
fn embedded_documents_join_the_text_with_their_own_lists_and_notes() {
    let numbering = |text: &str, format: &str| {
        format!(
            r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#
        )
    };
    let note = |text: &str| format!(r#"<w:footnote w:id="1">{}</w:footnote>"#, p("", text));
    let reference = r#"<w:p><w:r><w:t>note</w:t><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let item = |text: &str| p(r#"<w:numPr><w:numId w:val="1"/></w:numPr>"#, text);

    let inner = Docx::new(item("inner") + reference + &item("inner"))
        .part("numbering", numbering("%1)", "lowerLetter"))
        .part("footnotes", note("inner note"));
    let chunk = |name: &str| format!(r#"<w:altChunk r:id="{name}"/>"#);
    let names = ["inner.docx", "page.html", "plain.txt"];
    let body = item("outer") + reference + &names.map(chunk).concat() + &item("outer");
    let input = Docx::new(body)
        .part("numbering", numbering("%1.", "decimal"))
        .part("footnotes", note("outer note"))
        .target("aFChunk", "word/inner.docx", inner.build())
        .target("aFChunk", "word/page.html", "<p>web &amp; page</p>")
        .target("aFChunk", "word/plain.txt", "plain\ntext");
    let (text, _) = engine().convert(&input.build(), &to(Format::Txt)).unwrap();
    let lines = [
        "1. outer",
        "note1",
        "a) inner",
        "note1",
        "b) inner",
        "web & page",
        "plain",
        "text",
        "2. outer",
        "outer note",
        "inner note",
    ];
    assert_eq!(String::from_utf8(text).unwrap().trim(), lines.join("\n"));
}

#[test]
fn a_document_inside_itself_ends() {
    // Each level holds the next one twice.
    let mut document = Docx::new(p("", "deepest")).build();
    for _ in 0..12 {
        let chunk = r#"<w:altChunk r:id="chunk.docx"/>"#;
        document = Docx::new(chunk.repeat(2))
            .target("aFChunk", "word/chunk.docx", document)
            .build();
    }
    let (_, report) = engine().convert(&document, &to(Format::Txt)).unwrap();
    let mut diagnostics = report.diagnostics.iter();
    assert!(
        diagnostics.any(|d| d.code == "docx.alt-chunk" && d.kind == DiagnosticKind::Unsupported)
    );
}

#[test]
fn accepted_changes_leave_the_final_text() {
    let list = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#;
    let gone = r#"<w:del w:id="1" w:author="A"/>"#;
    let row = |props: &str, text: &str| {
        let text = p("", text);
        format!("<w:tr><w:trPr>{props}</w:trPr><w:tc>{text}</w:tc></w:tr>")
    };
    let body = p(list, "one")
        + &format!(
            r#"<w:p><w:pPr>{list}<w:rPr>{gone}</w:rPr></w:pPr><w:del w:id="2" w:author="A"><w:r><w:delText>old</w:delText></w:r></w:del></w:p>"#
        )
        + &format!(
            r#"<w:p><w:pPr>{list}</w:pPr><w:ins w:id="3" w:author="B"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#
        )
        + &format!(
            "<w:tbl><w:tblPr/>{}{}</w:tbl>",
            row(gone, "lost"),
            row("", "kept")
        );
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let docx = || Docx::new(body.clone()).part("numbering", numbering);
    let input = docx().build();
    let convert = |input: &[u8], options| engine().convert(input, &options).unwrap().0;
    let text = convert(&input, to(Format::Txt));
    assert_eq!(String::from_utf8(text).unwrap(), "1. one\n2. new\nkept\n");

    // Only a paragraph takes the text of one whose mark is gone, and no cell or table.
    let mark = format!("<w:rPr>{gone}</w:rPr>");
    let cells = |mark: &str| {
        let [first, second] = [p(mark, "a"), p("", "b")].map(|text| format!("<w:tc>{text}</w:tc>"));
        format!("<w:tbl><w:tblPr/><w:tr>{first}{second}</w:tr></w:tbl>")
    };
    let body = cells(&mark) + &p(&mark, "c") + &cells("") + &p(&mark, "d") + &p("", "e");
    let text = convert(&Docx::new(body).build(), to(Format::Txt));
    assert_eq!(String::from_utf8(text).unwrap(), "a\nb\nc\na\nb\nde\n");

    // Pages show the changes, unless the caller or the document says no.
    let shown = convert(&input, to(Format::Pdf));
    let accepted = convert(&input, to(Format::Pdf).accept_changes(true));
    let hidden = docx().part("settings", r#"<w:revisionView w:markup="0"/>"#);
    assert!(shown != accepted);
    assert!(convert(&hidden.build(), to(Format::Pdf)) == accepted);
}

#[test]
fn output_does_not_depend_on_the_run_or_the_thread() {
    let input = Docx::new(p("", &words("w", 300))).build();
    let shared = engine();
    let convert = |engine: &Engine| engine.convert(&input, &to(Format::Pdf)).unwrap().0;
    let expected = convert(&engine());
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4).map(|_| scope.spawn(|| convert(&shared))).collect();
        for thread in threads {
            assert!(thread.join().unwrap() == expected);
        }
    });
}

#[test]
fn formats_are_detected_by_content() {
    let limits = Limits::default();
    let detect = |bytes: &[u8]| Format::detect(bytes, &limits);
    let mut template = Docx::new("");
    template.kind = ".template.main+xml";
    assert_eq!(detect(&template.build()).unwrap(), Format::Dotx);

    let odg = "application/vnd.oasis.opendocument.graphics";
    let odg = zip(vec![("mimetype".into(), odg)]);
    assert_eq!(detect(&odg).unwrap(), Format::Odg);
    let result = engine().convert(&odg, &to(Format::Docx));
    assert!(matches!(result, Err(Error::UnsupportedConversion { .. })));

    // The main part of a binary workbook is not XML, which its type shows.
    let xlsb = zip(vec![
        (
            "[Content_Types].xml".into(),
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="bin" ContentType="application/vnd.ms-excel.sheet.binary.macroEnabled.main"/></Types>"#,
        ),
        (
            "_rels/.rels".into(),
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.bin"/></Relationships>"#,
        ),
        ("xl/workbook.bin".into(), ""),
    ]);
    assert_eq!(detect(&xlsb).unwrap(), Format::Xlsb);

    let archive = zip(vec![("readme.txt".into(), "hello")]);
    for unknown in [&b""[..], b"hello", &archive] {
        assert!(matches!(detect(unknown), Err(Error::UnknownFormat(_))));
    }
}

#[test]
fn strict_mode_refuses_known_differences() {
    let input = imperfect();
    let (_, report) = engine().convert(&input, &to(Format::Pdf)).unwrap();
    let is_layout = |kind| kind != DiagnosticKind::FontSubstitution;
    assert!(report.diagnostics.iter().any(|d| is_layout(d.kind)));

    let result = engine().convert(&input, &to(Format::Pdf).strict(true));
    let Err(Error::Strict(found)) = result else {
        panic!("strict mode accepted an approximation");
    };
    assert_eq!(found, report.diagnostics);
}

#[test]
fn files_are_replaced_only_on_request_and_only_by_complete_output() {
    let directory = tempfile::tempdir().unwrap();
    let (input, output) = (
        directory.path().join("a.docx"),
        directory.path().join("a.pdf"),
    );
    std::fs::write(&input, imperfect()).unwrap();
    std::fs::write(&output, "old").unwrap();
    let is_old = || std::fs::read(&output).unwrap() == b"old";

    let result = engine().convert_file(&input, &output, &to(Format::Pdf));
    assert!(matches!(result, Err(Error::Io(e)) if e.kind() == ErrorKind::AlreadyExists));
    assert!(is_old());

    let options = to(Format::Pdf).overwrite(true);
    let result = engine().convert_file(&input, &output, &options.clone().strict(true));
    assert!(matches!(result, Err(Error::Strict(_))));
    assert!(is_old());

    engine().convert_file(&input, &output, &options).unwrap();
    assert!(std::fs::read(&output).unwrap().starts_with(b"%PDF-"));
    // No temporary file is left behind.
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2);
}

#[test]
fn limits_stop_conversions() {
    let three_pages = p("<w:pageBreakBefore/>", "page").repeat(3);
    let input = Docx::new(three_pages).build();
    let exceeded = |limits: Limits| match with_limits(limits).convert(&input, &to(Format::Pdf)) {
        Err(Error::LimitExceeded { limit, .. }) => limit,
        other => panic!(
            "no limit was exceeded: {:?}",
            other.map(|(_, report)| report)
        ),
    };
    let limits = Limits::default;
    let two_pages = Limits {
        max_pages: 2,
        ..limits()
    };
    assert_eq!(exceeded(two_pages), "max_pages");
    let no_time = Limits {
        max_duration: Some(Duration::ZERO),
        ..limits()
    };
    assert!(exceeded(no_time).starts_with("max_duration"));
    let little_memory = Limits {
        max_expanded_bytes: 100,
        ..limits()
    };
    assert_eq!(exceeded(little_memory), "max_expanded_bytes");

    let three = Limits {
        max_pages: 3,
        ..limits()
    };
    let result = with_limits(three).convert(&input, &to(Format::Pdf));
    assert_eq!(result.unwrap().1.pages, Some(3));
}

/// A picture of a few bytes must not take the memory for the size it claims.
#[test]
fn pictures_with_a_huge_size_are_left_out() {
    // 2,000,000 by 2,000,000 pixels, and 16,777,216 by 16,777,215.
    let png: &[u8] = b"\x89PNG\r\n\x1A\n\0\0\0\rIHDR\0\x1E\x84\x80\0\x1E\x84\x80\x08\x02\0\0\0{%c\x9B\0\0\0\0IDAT5\xAF\x06\x1E";
    let webp: &[u8] =
        b"RIFF\x24\0\0\0WEBPVP8X\x0A\0\0\0\0\0\0\0\xFF\xFF\xFF\xFE\xFF\xFFVP8L\x05\0\0\0\x2F\0\0\0\0\0";
    for (name, data) in [("word/media/a.png", png), ("word/media/a.webp", webp)] {
        let target = name.trim_start_matches("word/");
        let picture = format!(
            r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="{target}"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        );
        let input = Docx::new(picture).target("image", name, data).build();
        let (_, report) = engine().convert(&input, &to(Format::Pdf)).unwrap();
        let mut messages = report.diagnostics.iter().map(|own| own.message.as_ref());
        assert!(messages.any(|own: &str| own.contains("exceeds")), "{name}");
    }
}

/// Damages a document in many ways. Errors are fine; panics are not.
#[test]
fn damaged_documents_do_not_panic() {
    let table = "<w:tbl><w:tblGrid><w:gridCol w:w=\"900\"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>";
    let xml = p(
        r#"<w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr><w:ind w:left="720"/>"#,
        "text",
    ) + table
        + r#"<w:p><w:pPr><w:spacing w:line="360"/></w:pPr><w:r><w:rPr><w:sz w:val="3276"/></w:rPr><w:t>large text</w:t></w:r></w:p>"#
        + r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData><wps:wsp><wps:spPr><a:prstGeom prst="rect"/><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill></wps:spPr></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        + r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="media/dot.bmp"/><a:srcRect l="10000" t="20000"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    // One red dot.
    let mut picture = [0; 58];
    let fields = [
        (2, 58),
        (10, 54),
        (14, 40),
        (18, 1),
        (22, 1),
        (26, 1),
        (28, 24),
        (56, 255),
    ];
    fields.iter().for_each(|(at, value)| picture[*at] = *value);
    picture[..2].copy_from_slice(b"BM");
    let with_picture = |xml: &str| Docx::new(xml).target("image", "word/media/dot.bmp", picture);
    let engine = with_limits(Limits {
        max_pages: 50,
        ..Limits::default()
    });
    let options = to(Format::Pdf);

    let package = with_picture(&xml).build();
    for length in (0..package.len()).step_by(7) {
        assert!(engine.convert(&package[..length], &options).is_err());
    }
    // Replacing numbers keeps the XML valid and reaches the layout.
    let numbers: Vec<_> = xml.match_indices("=\"").map(|(at, _)| at + 2).collect();
    for at in numbers {
        let end = at + xml[at..].find('"').unwrap();
        for value in ["", "0", "-1", "-2147483648", "99999999999", "NaN", "é"] {
            let damaged = format!("{}{value}{}", &xml[..at], &xml[end..]);
            let mut docx = with_picture(&damaged);
            let _ = engine.convert(&docx.build(), &options);
            docx.section += r#"<w:docGrid w:type="lines" w:linePitch="31680"/>"#;
            let _ = engine.convert(&docx.build(), &options);
        }
    }
}

#[test]
fn tables_in_text_files_are_recognised_by_their_name() {
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name);
    // This starts like a ZIP archive.
    std::fs::write(path("a.csv"), "PK,name\n1,\"x\ty\"\n").unwrap();
    std::fs::write(path("b.TSV"), "a,b\tc\n").unwrap();
    std::fs::write(path("c.csv"), Docx::new(p("", "text")).build()).unwrap();
    std::fs::write(path("d.csv"), [0, 1, 2, 3]).unwrap();
    let text = |name: &str| {
        let report = engine().convert_file(
            path(name),
            path("out.txt"),
            &to(Format::Txt).overwrite(true),
        )?;
        let text = std::fs::read_to_string(path("out.txt")).unwrap();
        Ok::<_, Error>((report.from, text.trim().to_owned()))
    };
    assert_eq!(
        text("a.csv").unwrap(),
        (Format::Csv, "PK\tname\n1\tx y".into())
    );
    assert_eq!(text("b.TSV").unwrap(), (Format::Tsv, "a,b\tc".into()));
    // The content counts more than the name.
    assert_eq!(text("c.csv").unwrap(), (Format::Docx, "text".into()));
    assert!(matches!(text("d.csv"), Err(Error::UnknownFormat(_))));
    // Without a name, somebody has to say what it is.
    let without = engine().convert(b"a,b", &to(Format::Txt));
    assert!(matches!(without, Err(Error::UnknownFormat(_))));
    let options = to(Format::Txt).from(Format::Csv);
    assert_eq!(engine().convert(b"a,b", &options).unwrap().0, b"a\tb\n");
}

#[test]
fn guesses_about_text_tables_are_reported() {
    let codes = |input: &[u8]| {
        let options = to(Format::Txt).from(Format::Csv);
        let (text, report) = engine().convert(input, &options).unwrap();
        let codes: Vec<_> = report.diagnostics.iter().map(|d| d.code).collect();
        (String::from_utf8(text).unwrap(), codes)
    };
    assert_eq!(codes("ñ,1".as_bytes()), ("ñ\t1\n".into(), vec![]));
    assert_eq!(codes(b"\xFF\xFE\xF1\0,\x001\0"), ("ñ\t1\n".into(), vec![]));
    assert_eq!(codes(b"\xF1,1"), ("ñ\t1\n".into(), vec!["csv.encoding"]));
    assert_eq!(codes(b"=1+1,2"), ("=1+1\t2\n".into(), vec!["csv.formula"]));
}
