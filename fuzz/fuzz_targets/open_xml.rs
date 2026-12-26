//! Converts an OpenDocument spreadsheet whose content is arbitrary, up to the
//! first zero byte. What comes after it is the part with the styles, and after a
//! second zero byte an object, which the content shows with
//! `<draw:object xlink:href="./Object 1"/>`.
#![no_main]

use std::io::{Cursor, Write};
use std::sync::LazyLock;
use std::time::Duration;

use foliarch::{ConvertOptions, Engine, Format, Limits, Moment};
use libfuzzer_sys::fuzz_target;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let limits = Limits {
        max_pages: 100,
        max_duration: Some(Duration::from_secs(5)),
        ..Limits::default()
    };
    Engine::builder().limits(limits).build()
});

fuzz_target!(|data: &[u8]| {
    let mut parts = data.splitn(3, |byte| *byte == 0);
    let mut part = || parts.next().unwrap_or_default();
    let mut package = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, content) in [
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet".as_slice(),
        ),
        ("content.xml", part()),
        ("styles.xml", part()),
        ("Object 1/content.xml", part()),
    ] {
        package.start_file(name, options).expect("writes to memory");
        package.write_all(content).expect("writes to memory");
    }
    let package = package.finish().expect("writes to memory").into_inner();
    for format in [Format::Pdf, Format::Txt] {
        let mut options = ConvertOptions::new(format).folder("/");
        options.now = Moment::parse("2026-12-23T11:04");
        let _ = ENGINE.convert(&package, &options);
    }
});
