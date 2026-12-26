//! Converts a PowerPoint 97 to 2003 presentation whose records are arbitrary.
#![no_main]

use std::io::{Cursor, Write};
use std::sync::LazyLock;
use std::time::Duration;

use foliarch::{ConvertOptions, Engine, Format, Limits};
use libfuzzer_sys::fuzz_target;

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let limits = Limits {
        max_pages: 100,
        max_duration: Some(Duration::from_secs(5)),
        ..Limits::default()
    };
    Engine::builder().limits(limits).build()
});

fuzz_target!(|data: &[u8]| {
    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("writes to memory");
    // Without the other stream, the reader looks for the last version itself.
    let mut stream = file
        .create_stream("/PowerPoint Document")
        .expect("writes to memory");
    stream.write_all(data).expect("writes to memory");
    drop(stream);
    let file = file.into_inner().into_inner();
    for format in [Format::Pdf, Format::Txt] {
        let _ = ENGINE.convert(&file, &ConvertOptions::new(format));
    }
});
