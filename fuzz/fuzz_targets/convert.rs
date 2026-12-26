//! Converts arbitrary bytes, such as damaged packages.
#![no_main]

use std::sync::LazyLock;
use std::time::Duration;

use foliarch::{ConvertOptions, Engine, Format, Limits};
use libfuzzer_sys::fuzz_target;

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let limits = Limits {
        max_expanded_bytes: 16 << 20,
        max_pages: 100,
        max_duration: Some(Duration::from_secs(5)),
        ..Limits::default()
    };
    Engine::builder().limits(limits).build()
});

fuzz_target!(|data: &[u8]| {
    let _ = ENGINE.convert(data, &ConvertOptions::new(Format::Pdf));
});
