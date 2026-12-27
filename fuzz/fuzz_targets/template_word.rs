//! Compiles a Word document with an arbitrary body as a template, fills it with data, and
//! converts the result.
#![no_main]

use std::io::{Cursor, Write};
use std::sync::LazyLock;
use std::time::Duration;

use foliarch::template::{Model, Templates};
use foliarch::{ConvertOptions, Engine, Format, Limits};
use libfuzzer_sys::fuzz_target;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let mut limits = Limits::default();
    limits.max_pages = 50;
    limits.max_expanded_bytes = 20 << 20;
    limits.max_duration = Some(Duration::from_secs(5));
    Engine::builder().limits(limits).build()
});

static DATA: LazyLock<Model> = LazyLock::new(|| {
    let data = r##"{"name": "<Ana> & \"Bo\"\nx\ty", "total": 12.5, "day": {"$date": "2026-02-28"}, "url": "https://x.y/?a=1&b",
        "yes": true, "none": null, "lines": [{"text": "a", "price": 1}, {"text": "b", "price": 2.5}]}"##;
    Model::from_json(data).expect("the data are right")
});

const TYPES: &str = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
    <Override PartName=\"/d.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>";
const RELATIONS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
    <Relationship Id=\"r\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"d.xml\"/></Relationships>";
const LINKS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
    <Relationship Id=\"l\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{{ url }}\" TargetMode=\"External\"/></Relationships>";

fuzz_target!(|body: &str| {
    let document = format!(
        "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
         xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
         xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><w:body>{body}</w:body></w:document>"
    );
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let parts = [
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", RELATIONS),
        ("_rels/d.xml.rels", LINKS),
        ("d.xml", &document),
    ];
    for (name, content) in parts {
        let options = SimpleFileOptions::default();
        writer.start_file(name, options).expect("it fits in memory");
        writer
            .write_all(content.as_bytes())
            .expect("it fits in memory");
    }
    let file = writer.finish().expect("it fits in memory").into_inner();

    let templates = Templates::new().timeout(Duration::from_secs(2));
    let Ok(template) = templates.compile_word("fuzz.docx", &file) else {
        return;
    };
    if let Ok(filled) = template.render(&DATA) {
        // What was a readable document has to be one afterwards.
        let options = ConvertOptions::new(Format::Txt);
        if ENGINE.convert(&file, &options).is_ok() {
            let error = ENGINE.convert(&filled, &options).err();
            assert!(
                !matches!(error, Some(foliarch::Error::InvalidDocument { .. })),
                "{error:?}"
            );
        }
    }
});
