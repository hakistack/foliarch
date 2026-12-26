//! Converts a Word 97 to 2003 document whose streams are arbitrary. The input
//! starts with the lengths of the main stream and of the table stream in four
//! bytes each; both streams follow, and the rest is the data stream.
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
    let Some((lengths, mut rest)) = data.split_first_chunk::<8>() else {
        return;
    };
    let mut take = |at: usize| {
        let len = [0, 1, 2, 3].map(|i| lengths[at + i]);
        let len = u32::from_le_bytes(len) as usize;
        let (part, after) = rest.split_at(len.min(rest.len()));
        rest = after;
        part
    };
    let (word, table) = (take(0), take(4));
    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("writes to memory");
    for (name, content) in [
        ("/WordDocument", word),
        ("/0Table", table),
        ("/1Table", table),
        ("/Data", rest),
    ] {
        let mut stream = file.create_stream(name).expect("writes to memory");
        stream.write_all(content).expect("writes to memory");
    }
    let file = file.into_inner().into_inner();
    for format in [Format::Pdf, Format::Txt] {
        let _ = ENGINE.convert(&file, &ConvertOptions::new(format));
    }
});
