//! Pages that are finished: PDF files and pictures.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use common::{Docx, close, codes, find_words, flatten_pages, p, word};
use foliarch::layout::{FontLibrary, layout_scan, scan_html, scan_text};
use foliarch::scan::{
    LineGap, PagePicture, Scan, ScanCell, ScanPage, ScanTable, TextLine, TextWord,
};
use foliarch::{ConvertOptions, Engine, Error, Format, Limits, Twips};
use foliarch_pdf::{Standards, export_pdf};

fn engine() -> Engine {
    Engine::builder().build()
}

fn convert(input: &[u8], to: Format) -> foliarch::Result<(Vec<u8>, foliarch::Report)> {
    engine().convert(input, &ConvertOptions::new(to))
}

fn text(input: &[u8]) -> String {
    String::from_utf8(convert(input, Format::Txt).unwrap().0).unwrap()
}

/// A TIFF file with a gray page for each width, height and orientation, at 100
/// dots per inch. Only the first pixel of a page is black.
fn tiff(pages: &[(u32, u32, u16)]) -> Vec<u8> {
    let mut out = b"II*\0".to_vec();
    let mut link = 4;
    out.extend([0; 4]);
    for (width, height, orientation) in pages {
        let pixels = out.len() as u32;
        let size = width * height;
        out.push(0);
        out.extend(vec![255; size as usize - 1]);
        out.resize(out.len().next_multiple_of(2), 0);
        let density = out.len() as u32;
        out.extend([100_u32, 1].map(u32::to_le_bytes).concat());
        let start = out.len() as u32;
        out[link..link + 4].copy_from_slice(&start.to_le_bytes());
        let (short, long, fraction) = (3_u16, 4_u16, 5_u16);
        let entries = [
            (256_u16, long, *width),
            (257, long, *height),
            (258, short, 8),
            (259, short, 1),
            (262, short, 1),
            (273, long, pixels),
            (274, short, u32::from(*orientation)),
            (277, short, 1),
            (278, long, *height),
            (279, long, size),
            (282, fraction, density),
            (283, fraction, density),
            (296, short, 2),
        ];
        out.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, value) in entries {
            out.extend(tag.to_le_bytes());
            out.extend(kind.to_le_bytes());
            out.extend(1_u32.to_le_bytes());
            out.extend(value.to_le_bytes());
        }
        link = out.len();
        out.extend([0; 4]);
    }
    out
}

#[test]
fn the_text_of_a_pdf_file_is_read_in_order() {
    let cell = |text| format!("<w:tc>{}</w:tc>", p("", text));
    let row = |a, b| format!("<w:tr>{}{}</w:tr>", cell(a), cell(b));
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{}{}</w:tbl>"#,
        row("Enero", "1200"),
        row("Febrero", "1350")
    );
    let body = p("", "Año de la señal, “así”") + &table + &p("", "Fin");
    let (pdf, _) = convert(&Docx::new(body).build(), Format::Pdf).unwrap();
    let lines = text(&pdf);
    let lines: Vec<_> = lines.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(
        lines,
        [
            "Año de la señal, “así”",
            "Enero\t1200",
            "Febrero\t1350",
            "Fin"
        ]
    );
}

#[test]
fn a_pdf_file_with_text_stays_as_it_is() {
    let (pdf, _) = convert(&Docx::new(p("", "Text")).build(), Format::Pdf).unwrap();
    let (again, report) = convert(&pdf, Format::Pdf).unwrap();
    assert!(again == pdf);
    assert_eq!(report.pages, Some(1));
    assert!(report.diagnostics.is_empty());
}

#[test]
fn every_page_of_a_picture_becomes_a_page_of_its_size() {
    // The second page lies on its side.
    let (pdf, report) = convert(&tiff(&[(200, 100, 1), (200, 100, 6)]), Format::Pdf).unwrap();
    assert_eq!(report.pages, Some(2));
    let (scan, _) = engine()
        .read_scan(&pdf, &ConvertOptions::new(Format::Txt))
        .unwrap();
    let sizes: Vec<_> = scan.pages.iter().map(|page| page.size).collect();
    let (long, short) = (Twips(2880), Twips(1440));
    assert_eq!(sizes, [[long, short], [short, long]]);
}

#[test]
fn unread_pictures_are_reported() {
    let picture = tiff(&[(200, 100, 1)]);
    let (pdf, report) = convert(&picture, Format::Pdf).unwrap();
    assert_eq!(codes(report.diagnostics.iter()), ["scan.unread"]);
    let without_models = convert(&picture, Format::Txt);
    assert!(matches!(without_models, Err(Error::Recognition(_))));
    let without_models = convert(&picture, Format::Html);
    assert!(matches!(without_models, Err(Error::Recognition(_))));
    // The same goes for the picture on the page of the PDF file.
    let (again, report) = convert(&pdf, Format::Pdf).unwrap();
    assert!(again == pdf);
    assert_eq!(codes(report.diagnostics.iter()), ["scan.unread"]);
}

#[test]
fn words_that_were_read_lie_over_their_picture() {
    let word_at = |text: &str, span| TextWord {
        text: text.into(),
        span,
        confidence: 1.0,
    };
    let line = |start, angle, words| TextLine {
        start,
        length: 3000.0,
        height: 300.0,
        angle,
        words,
        confidence: 1.0,
        gap: LineGap::Block,
    };
    let file = Engine::builder()
        .build()
        .read_scan(&tiff(&[(600, 800, 1)]), &ConvertOptions::new(Format::Txt));
    let PagePicture::File(..) = &file.as_ref().unwrap().0.pages[0].picture else {
        panic!("a picture is a file");
    };
    let scan = Scan {
        pages: vec![ScanPage {
            header: 0,
            footer: 0,
            lines: vec![
                line(
                    [1000.0, 2000.0],
                    0.0,
                    vec![
                        word_at("one", [0.0, 900.0]),
                        word_at("two", [1500.0, 3000.0]),
                    ],
                ),
                // Read from top to bottom.
                line(
                    [7000.0, 3000.0],
                    90.0,
                    vec![word_at("down", [500.0, 1500.0])],
                ),
            ],
            ..file.unwrap().0.pages.remove(0)
        }],
        ..Scan::default()
    };
    let library = FontLibrary::new(true, &[] as &[&str]).unwrap();
    let (mut layout, _) = layout_scan(&scan, &library).unwrap();
    flatten_pages(&mut layout);
    let words = find_words(&layout);
    let (one, two, down) = (
        word(&words, "one"),
        word(&words, "two"),
        word(&words, "down"),
    );
    assert!(close(one.x, 1000.0) && close(two.x, 2500.0));
    assert!(one.y > 2000.0 && one.y < 2150.0);
    assert!(down.x < 7000.0 && down.x > 6850.0 && close(down.y, 3500.0));
}

#[test]
fn pages_of_a_pdf_2_file_get_text_too() {
    let (pdf, _) = convert(&tiff(&[(200, 100, 1)]), Format::Pdf).unwrap();
    let mut newer = pdf;
    assert!(newer.starts_with(b"%PDF-1.7"));
    newer[..8].copy_from_slice(b"%PDF-2.0");
    let options = ConvertOptions::new(Format::Txt);
    let (mut scan, _) = engine().read_scan(&newer, &options).unwrap();
    scan.pages[0].lines = vec![TextLine {
        start: [200.0, 500.0],
        length: 1500.0,
        height: 300.0,
        angle: 0.0,
        words: vec![TextWord {
            text: "found".into(),
            span: [0.0, 1500.0],
            confidence: 1.0,
        }],
        confidence: 1.0,
        gap: LineGap::Block,
    }];
    let library = FontLibrary::new(true, &[] as &[&str]).unwrap();
    let (layout, mut found) = layout_scan(&scan, &library).unwrap();
    let out = export_pdf(
        &layout,
        &scan.metadata,
        Standards::new(),
        &Limits::default(),
        &mut found,
    )
    .unwrap();
    assert!(out.starts_with(b"%PDF-2.0"));
    assert_eq!(text(&out), "found\n");
}

#[test]
fn tables_doubts_and_headers_are_kept_as_html() {
    let line = |gap, words: &[(&str, f32)]| TextLine {
        start: [0.0; 2],
        length: 1000.0,
        height: 200.0,
        angle: 0.0,
        words: words
            .iter()
            .map(|&(text, confidence)| TextWord {
                text: text.into(),
                span: [0.0; 2],
                confidence,
            })
            .collect(),
        confidence: 1.0,
        gap,
    };
    let cell = |rows, columns, line: usize| ScanCell {
        rows,
        columns,
        lines: line..line + 1,
    };
    let page = ScanPage {
        size: [Twips(12_000), Twips(16_000)],
        picture: PagePicture::File([].into(), Default::default()),
        header: 1,
        footer: 1,
        lines: vec![
            line(LineGap::Block, &[("Report", 1.0)]),
            line(LineGap::Block, &[("R&D", 1.0), ("inter-", 1.0)]),
            line(LineGap::Line, &[("national", 1.0), ("well-", 1.0)]),
            line(
                LineGap::Line,
                &[("known.", 1.0), ("A", 1.0), ("well-known", 1.0)],
            ),
            line(LineGap::Block, &[("Sales", 1.0)]),
            line(LineGap::Line, &[("2025", 1.0)]),
            line(LineGap::Row, &[("1<2", 0.625)]),
            line(LineGap::Block, &[("End", 1.0)]),
            line(LineGap::Block, &[("7", 1.0)]),
        ],
        tables: vec![ScanTable {
            lines: 4..7,
            rows: 2,
            columns: 3,
            cells: vec![
                cell(0..1, 0..3, 4),
                cell(1..2, 0..1, 5),
                cell(1..2, 2..3, 6),
            ],
        }],
        is_unread: false,
    };
    let scan = Scan {
        pages: vec![page],
        ..Scan::default()
    };
    // A word keeps its hyphen if it has one elsewhere, too.
    let expected = "Report\n\nR&D international well-\nknown. A well-known\n\n\
        Sales\t\t\n2025\t\t1<2\n\nEnd\n\n7\n";
    assert_eq!(scan_text(&scan), expected);
    let html = scan_html(&scan);
    let (_, body) = html.split_once("<body>\n").unwrap();
    let expected = "<section>\n<header>\n<p>Report</p>\n</header>\n\
        <p>R&amp;D international well-<br>\nknown. A well-known</p>\n\
        <table>\n<tr><td colspan=\"3\">Sales</td></tr>\n\
        <tr><td>2025</td><td></td><td><mark title=\"62%\">1&lt;2</mark></td></tr>\n</table>\n\
        <p>End</p>\n<footer>\n<p>7</p>\n</footer>\n</section>\n</body>\n</html>\n";
    assert_eq!(body, expected);
}

/// Needs the models of `tools/ocr_models.py` in the directory that
/// `FOLIARCH_OCR_MODELS` names.
#[test]
#[ignore = "needs models"]
fn pictures_are_read() {
    let models = std::env::var_os("FOLIARCH_OCR_MODELS").unwrap();
    let engine = Engine::builder().reading_models(models).build();
    let page = include_bytes!("data/page.png");
    let options = ConvertOptions::new(Format::Txt);
    let (read, report) = engine.convert(page, &options).unwrap();
    assert!(report.diagnostics.is_empty());
    let expected = include_str!("data/page.txt");
    assert_eq!(String::from_utf8(read).unwrap(), expected);

    // The PDF file has the same text for everyone else.
    let (pdf, _) = engine
        .convert(page, &ConvertOptions::new(Format::Pdf))
        .unwrap();
    assert_eq!(text(&pdf), expected);
}
