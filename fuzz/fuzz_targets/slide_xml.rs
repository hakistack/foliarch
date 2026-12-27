//! Converts a valid presentation whose slide is arbitrary, up to the first zero
//! byte. What comes after it is the layout, after a second zero byte the master,
//! after a third one the presentation itself, after a fourth one the table
//! styles, and after a fifth one the drawing of a diagram, which the slide shows
//! with `<dgm:relIds r:dm="rId2" r:lo="rId4" r:qs="rId5" r:cs="rId6"/>`. Its data,
//! layout, style and colours follow; without data, those that refer to the
//! drawing are used. The slide is also put into a report.
#![no_main]

use std::io::{Cursor, Write};
use std::sync::LazyLock;
use std::time::Duration;

use foliarch::document::{Document, Slide, Standards};
use foliarch::{ConvertOptions, Engine, Format, Limits, Moment};
use libfuzzer_sys::fuzz_target;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/p.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/></Types>"#;
const DATA: &str = r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"><dgm:extLst><dsp:dataModelExt xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram" relId="rId3"/></dgm:extLst></dgm:dataModel>"#;

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let limits = Limits {
        max_pages: 100,
        max_duration: Some(Duration::from_secs(5)),
        ..Limits::default()
    };
    Engine::builder().limits(limits).build()
});

/// Relationships with the numbers 1 and so on.
fn related(targets: &[(&str, &str)]) -> String {
    let mut out = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (index, (kind, target)) in targets.iter().enumerate() {
        out += &format!(
            r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/>"#,
            index + 1
        );
    }
    out + "</Relationships>"
}

fuzz_target!(|data: &[u8]| {
    let mut parts = data.splitn(10, |byte| *byte == 0);
    let mut part = || parts.next().unwrap_or_default().to_vec();
    let mut package = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let slide = [
        ("slideLayout", "l.xml"),
        ("diagramData", "d.xml"),
        ("diagramDrawing", "g.xml"),
        ("diagramLayout", "r.xml"),
        ("diagramQuickStyle", "q.xml"),
        ("diagramColors", "c.xml"),
    ];
    for (name, content) in [
        ("[Content_Types].xml", TYPES.into()),
        (
            "_rels/.rels",
            related(&[("officeDocument", "p.xml")]).into_bytes(),
        ),
        (
            "_rels/p.xml.rels",
            related(&[("slide", "s.xml"), ("tableStyles", "t.xml")]).into_bytes(),
        ),
        ("_rels/s.xml.rels", related(&slide).into_bytes()),
        (
            "_rels/l.xml.rels",
            related(&[("slideMaster", "m.xml")]).into_bytes(),
        ),
        ("s.xml", part()),
        ("l.xml", part()),
        ("m.xml", part()),
        ("p.xml", part()),
        ("t.xml", part()),
        ("g.xml", part()),
        (
            "d.xml",
            Some(part())
                .filter(|data| !data.is_empty())
                .unwrap_or(DATA.into()),
        ),
        ("r.xml", part()),
        ("q.xml", part()),
        ("c.xml", part()),
    ] {
        package.start_file(name, options).expect("writes to memory");
        package.write_all(&content).expect("writes to memory");
    }
    let package = package.finish().expect("writes to memory").into_inner();
    for format in [Format::Pdf, Format::Txt] {
        let mut options = ConvertOptions::new(format);
        options.now = Moment::parse("2026-12-23T11:04");
        let _ = ENGINE.convert(&package, &options);
    }
    let options = ConvertOptions::new(Format::Pdf);
    if let Ok((deck, _)) = ENGINE.read_presentation(&package, &options) {
        let report = Document::new().language("en").title("S").with(Slide::new(deck, 1));
        let _ = ENGINE.write_document(&report.standards(Standards::new().accessible()));
    }
});
