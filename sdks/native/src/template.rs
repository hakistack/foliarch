//! HTML and templates in requests.
//!
//! The input of a request starts with the files that it names in `files`, one after the
//! other. The rest is the text of the document or the template.

use std::time::Instant;

use foliarch::html::{Html, Page, Sources, Stop};
use foliarch::template::{Model, Template, Templates};
use foliarch::{Engine, Moment, Standards};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::request::{failed, list, standards, wrong};

/// What a document or a template can use.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Assets {
    folder: Option<String>,
    files: Vec<File>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    name: String,
    length: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageForm {
    width: f32,
    /// None for a page that is as high as its content.
    height: Option<f32>,
    margins: [f32; 2],
}

/// A document in HTML that becomes a PDF file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    #[serde(default)]
    assets: Assets,
    page: Option<PageForm>,
    /// Names of the standards that the file follows.
    standards: Option<String>,
    /// When the file is made, for the standards.
    now: Option<String>,
}

/// A template that is compiled.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    /// Name for messages.
    name: String,
    #[serde(default)]
    assets: Assets,
    #[serde(default)]
    allow_missing: bool,
    #[serde(default)]
    allow_raw_html: bool,
    now: Option<String>,
}

/// How a template is filled. The input is the data in JSON.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filling {
    /// `pdf` or `html`.
    to: String,
    now: Option<String>,
    page: Option<PageForm>,
    /// Names of the standards that the file follows.
    standards: Option<String>,
}

fn read<T: DeserializeOwned>(request: &[u8]) -> Result<T, Value> {
    serde_json::from_slice(request).map_err(|error| wrong(&error.to_string()))
}

fn text(bytes: &[u8]) -> Result<&str, Value> {
    std::str::from_utf8(bytes).map_err(|_| wrong("the text is not UTF-8"))
}

fn moment(text: &str) -> Result<Moment, Value> {
    Moment::parse(text).ok_or_else(|| wrong("now has a wrong value"))
}

impl Assets {
    /// Takes the files from the input and returns what is after them.
    fn sources(self, mut input: &[u8]) -> Result<(Sources, &[u8]), Value> {
        let mut sources = Sources::new();
        for File { name, length } in self.files {
            let split = input.split_at_checked(length);
            let (file, after) =
                split.ok_or_else(|| wrong("the files are shorter than they say"))?;
            sources = sources.with(name, file);
            input = after;
        }
        if let Some(folder) = self.folder {
            sources = sources.folder(folder);
        }
        Ok((sources, input))
    }
}

impl From<PageForm> for Page {
    fn from(own: PageForm) -> Self {
        let page = match own.height {
            Some(height) => Self::new(own.width, height),
            None => Self::continuous(own.width),
        };
        page.margins(own.margins[0], own.margins[1])
    }
}

/// Writes HTML as a PDF file.
fn pdf(
    engine: &Engine,
    html: Html,
    page: Option<PageForm>,
    standards: Standards,
    stop: Option<&Stop>,
    started: Instant,
) -> Result<(Vec<u8>, Value), Value> {
    let html = match page {
        Some(page) => html.page(page.into()),
        None => html,
    };
    let html = html.standards(standards);
    let html = html.stop(stop.cloned().unwrap_or_default());
    let pdf = engine.write_html(&html).map_err(|error| failed(&error))?;
    let report = json!({
        "ok": true,
        "from": "html",
        "to": "pdf",
        "pages": pdf.pages,
        "milliseconds": started.elapsed().as_secs_f64() * 1000.0,
        "diagnostics": list(&pdf.diagnostics),
    });
    Ok((pdf.bytes, report))
}

/// Makes a PDF file of HTML.
pub(crate) fn write_html(
    engine: &Engine,
    stop: Option<&Stop>,
    request: &[u8],
    input: &[u8],
) -> Result<(Vec<u8>, Value), Value> {
    let started = Instant::now();
    let own: Document = read(request)?;
    let standards = standards(own.standards.as_deref(), own.now.as_deref());
    let standards = standards.map_err(|message| wrong(&message))?;
    let (sources, input) = own.assets.sources(input)?;
    let html = Html::from_bytes(input).sources(sources);
    pdf(engine, html, own.page, standards, stop, started)
}

/// Compiles a template.
pub(crate) fn compile(engine: &Engine, request: &[u8], input: &[u8]) -> Result<Template, Value> {
    let source: Source = read(request)?;
    let (sources, input) = source.assets.sources(input)?;
    let mut templates = Templates::new()
        .sources(sources)
        .allow_missing(source.allow_missing)
        .allow_raw_html(source.allow_raw_html);
    if let Some(now) = source.now {
        templates = templates.now(moment(&now)?);
    }
    if let Some(most) = engine.limits().max_duration {
        templates = templates.timeout(most);
    }
    templates
        .compile_named(&source.name, text(input)?)
        .map_err(|error| failed(&error))
}

/// Fills a template with data.
pub(crate) fn render(
    engine: &Engine,
    template: &Template,
    stop: Option<&Stop>,
    request: &[u8],
    input: &[u8],
) -> Result<(Vec<u8>, Value), Value> {
    let started = Instant::now();
    let Filling {
        to,
        now,
        page,
        standards: names,
    } = read(request)?;
    let standards = standards(names.as_deref(), now.as_deref());
    let standards = standards.map_err(|message| wrong(&message))?;
    let mut model = Model::from_json(text(input)?).map_err(|error| failed(&error))?;
    if let Some(now) = now {
        model = model.now(moment(&now)?);
    }
    match &*to {
        "pdf" => {
            let html = template.html(&model).map_err(|error| failed(&error))?;
            pdf(engine, html, page, standards, stop, started)
        }
        "html" => {
            let html = template.render(&model).map_err(|error| failed(&error))?;
            let report = json!({
                "ok": true,
                "to": "html",
                "milliseconds": started.elapsed().as_secs_f64() * 1000.0,
                "diagnostics": [],
            });
            Ok((html.into_bytes(), report))
        }
        _ => Err(wrong("to has a wrong value")),
    }
}
