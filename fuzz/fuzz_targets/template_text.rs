//! Compiles arbitrary text as a template, which can include itself and another one, and fills
//! it with data.
#![no_main]

use std::sync::LazyLock;
use std::time::Duration;

use foliarch::template::{Model, Sources, Templates};
use libfuzzer_sys::fuzz_target;

static DATA: LazyLock<Model> = LazyLock::new(|| {
    let data = r##"{"name": "<Ana> & \"Bo\"", "total": 12.5, "day": {"$date": "2026-02-28"},
        "color": "#0066cc", "none": null, "lines": [{"text": "a", "price": 1}, {"text": "b", "price": 2.5}]}"##;
    Model::from_json(data).expect("the data are right")
});

fuzz_target!(|text: &str| {
    let part = "<p>{{ name }}<folio-slot name=top>x</folio-slot><folio-slot/></p>";
    let sources = Sources::new()
        .with("own.html", text.as_bytes())
        .with("part.html", part.as_bytes());
    let templates = Templates::new()
        .sources(sources)
        .timeout(Duration::from_secs(2));
    if let Ok(template) = templates.compile_named("own.html", text) {
        let html = template.render(&DATA).unwrap_or_default();
        // The data cannot bring elements of their own.
        assert!(!html.contains("<Ana>") || text.contains("<Ana>"));
    }
});
