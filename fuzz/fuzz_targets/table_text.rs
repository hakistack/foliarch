//! Converts arbitrary text as a table: short input to pages, and longer input to
//! text, which is much faster.
#![no_main]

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
    let to = match data.len() {
        0..1000 => Format::Pdf,
        _ => Format::Txt,
    };
    let options = ConvertOptions::new(to).from(Format::Csv);
    let _ = ENGINE.convert(data, &options);
});
