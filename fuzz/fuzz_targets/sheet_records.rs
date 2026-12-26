//! Converts a binary workbook (XLSB) whose parts are arbitrary. The input
//! starts with the lengths of the workbook, the styles, the shared strings, the
//! table and the pivot table, with two bytes each. What comes after these parts
//! is the sheet.
#![no_main]

use std::io::{Cursor, Write};
use std::sync::LazyLock;
use std::time::Duration;

use foliarch::{ConvertOptions, Engine, Format, Limits, Moment};
use libfuzzer_sys::fuzz_target;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="bin" ContentType="application/vnd.ms-excel.sheet.binary.macroEnabled.main"/></Types>"#;

/// The parts that a part refers to, each of which has its kind as identifier.
fn list(kinds: &[&str]) -> String {
    const TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let items = kinds.iter().enumerate().map(|(index, kind)| {
        format!(
            r#"<Relationship Id="rId{}" Type="{TYPE}/{kind}" Target="{kind}.bin"/>"#,
            index + 1
        )
    });
    let items: String = items.collect();
    format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{items}</Relationships>"#
    )
}

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let limits = Limits {
        max_pages: 100,
        max_duration: Some(Duration::from_secs(5)),
        ..Limits::default()
    };
    Engine::builder().limits(limits).build()
});

fuzz_target!(|data: &[u8]| {
    let Some((lens, mut rest)) = data.split_first_chunk::<10>() else {
        return;
    };
    let mut package = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut add = |name: &str, content: &[u8]| {
        package.start_file(name, options).expect("writes to memory");
        package.write_all(content).expect("writes to memory");
    };
    add("[Content_Types].xml", TYPES.as_bytes());
    add("_rels/.rels", list(&["officeDocument"]).as_bytes());
    let parts = list(&["worksheet", "styles", "sharedStrings"]);
    add("_rels/officeDocument.bin.rels", parts.as_bytes());
    let parts = list(&["table", "pivotTable"]);
    add("_rels/worksheet.bin.rels", parts.as_bytes());
    let names = [
        "officeDocument",
        "styles",
        "sharedStrings",
        "table",
        "pivotTable",
    ];
    for (name, len) in names.into_iter().zip(lens.as_chunks().0) {
        let len = usize::from(u16::from_le_bytes(*len)).min(rest.len());
        let (part, others) = rest.split_at(len);
        add(&format!("{name}.bin"), part);
        rest = others;
    }
    add("worksheet.bin", rest);
    let package = package.finish().expect("writes to memory").into_inner();
    for format in [Format::Pdf, Format::Txt] {
        let mut options = ConvertOptions::new(format);
        options.now = Moment::parse("2026-12-23T11:04");
        let _ = ENGINE.convert(&package, &options);
    }
});
