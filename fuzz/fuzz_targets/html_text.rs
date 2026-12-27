//! Lays out arbitrary text as HTML, twice: as a document and as a style sheet for elements
//! of many kinds.
#![no_main]

use std::sync::LazyLock;
use std::time::Duration;

use foliarch::html::{FontLibrary, Html, Limits, Sources};
use libfuzzer_sys::fuzz_target;

static FONTS: LazyLock<FontLibrary> =
    LazyLock::new(|| FontLibrary::new(true, &[""; 0]).expect("the system has fonts"));

const BODY: &str = "<section id=a class=b><h1>Title</h1><p>one <b>two <i>three</i></b><br>four \
    <img src='i.svg'> <a href='#a'>five</a></p><ul><li>six<li>seven</ul><table><caption>c</caption>\
    <thead><tr><th>h<th>i</thead><tr><td rowspan=2>j<td>k<tr><td>l</table>\
    <div><div>m</div><div>n</div></div><folio-qr value=o></folio-qr></section>";

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_pages: 50,
        max_duration: Some(Duration::from_secs(5)),
        ..Limits::default()
    };
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 5'><path d='M0 0h9v5z'/></svg>";
    let sources = Sources::new().with("i.svg", svg.as_bytes());
    let _ = Html::from_bytes(data).sources(sources.clone()).pdf(&FONTS, &limits);
    if let Ok(css) = std::str::from_utf8(data) {
        let html = Html::new(format!("<style>{css}</style>{BODY}")).sources(sources);
        let _ = html.pdf(&FONTS, &limits);
        let _ = html.text(&FONTS, &limits);
    }
});
