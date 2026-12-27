//! Converts a valid workbook whose first sheet is arbitrary, up to the first
//! zero byte. What comes after it is the part with the styles, after a
//! second zero byte a table, after a third one a pivot table, and after a
//! fourth one a chart, which the sheet shows with `<drawing r:id="rId3"/>`.
//! The sheet is also put into a report.
#![no_main]

use std::io::{Cursor, Write};
use std::sync::LazyLock;
use std::time::Duration;

use foliarch::document::{Document, Sheet, Standards};
use foliarch::{ConvertOptions, Engine, Format, Limits, Moment};
use libfuzzer_sys::fuzz_target;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/b.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#;
const ROOT: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="b" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="b.xml"/></Relationships>"#;
const BOOK: &str = r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets><definedNames><definedName name="N">S!$A$1:$B$9</definedName><definedName name="F">SUM(N)+F</definedName></definedNames></workbook>"#;
const PARTS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="s.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="y.xml"/></Relationships>"#;
const SHEET_PARTS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="t.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable" Target="v.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="d.xml"/></Relationships>"#;
const DRAWING: &str = r#"<d:wsDr xmlns:d="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><d:oneCellAnchor><d:from><d:col>0</d:col><d:colOff>0</d:colOff><d:row>0</d:row><d:rowOff>0</d:rowOff></d:from><d:ext cx="4000000" cy="2000000"/><d:graphicFrame><d:nvGraphicFramePr><d:cNvPr id="1" name="c"/></d:nvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId1"/></a:graphicData></a:graphic></d:graphicFrame><d:clientData/></d:oneCellAnchor></d:wsDr>"#;
const DRAWING_PARTS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="c.xml"/></Relationships>"#;

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let limits = Limits {
        max_pages: 100,
        max_duration: Some(Duration::from_secs(5)),
        ..Limits::default()
    };
    Engine::builder().limits(limits).build()
});

fuzz_target!(|data: &[u8]| {
    let mut parts = data.splitn(5, |byte| *byte == 0);
    let mut part = || parts.next().unwrap_or_default();
    let mut package = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, content) in [
        ("[Content_Types].xml", TYPES.as_bytes()),
        ("_rels/.rels", ROOT.as_bytes()),
        ("b.xml", BOOK.as_bytes()),
        ("_rels/b.xml.rels", PARTS.as_bytes()),
        ("_rels/s.xml.rels", SHEET_PARTS.as_bytes()),
        ("d.xml", DRAWING.as_bytes()),
        ("_rels/d.xml.rels", DRAWING_PARTS.as_bytes()),
        ("s.xml", part()),
        ("y.xml", part()),
        ("t.xml", part()),
        ("v.xml", part()),
        ("c.xml", part()),
    ] {
        package.start_file(name, options).expect("writes to memory");
        package.write_all(content).expect("writes to memory");
    }
    let package = package.finish().expect("writes to memory").into_inner();
    let mut options = ConvertOptions::new(Format::Pdf).folder("/");
    options.now = Moment::parse("2026-12-23T11:04");
    let _ = ENGINE.convert(&package, &options);
    if let Ok((book, _)) = ENGINE.read_workbook(&package, &options) {
        let report = Document::new().language("en").title("S").with(Sheet::new(book));
        let _ = ENGINE.write_document(&report.standards(Standards::new().accessible()));
    }
});
