//! HTML and templates in requests.
//!
//! The input of a request starts with the files that it names in `files`, one after the
//! other. The rest is the text of the document or the template.

use std::time::Instant;

use foliarch::html::{Html, Page, Sources, Stop};
use foliarch::template::{Model, Templates, WordTemplate};
use foliarch::{ConvertOptions, Engine, Error, Format, Moment, Standards};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::request::{failed, list, standards, success, wrong};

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

/// A compiled template.
#[derive(Debug)]
pub enum Template {
    Html(foliarch::template::Template),
    Word(WordTemplate),
}

/// How a template is filled. The input is the data in JSON.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Filling {
    /// `pdf`, or what the template is: `html` or `docx`.
    to: String,
    now: Option<String>,
    /// Only for HTML, as Word documents have their own.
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

/// Compiles a template, in HTML or a Word document.
pub(crate) fn compile(engine: &Engine, request: &[u8], input: &[u8]) -> Result<Template, Value> {
    let source: Source = read(request)?;
    let (sources, input) = source.assets.sources(input)?;
    let mut templates = Templates::new()
        .sources(sources)
        .limits(engine.limits().clone())
        .allow_missing(source.allow_missing)
        .allow_raw_html(source.allow_raw_html);
    if let Some(now) = source.now {
        templates = templates.now(moment(&now)?);
    }
    if let Some(most) = engine.limits().max_duration {
        templates = templates.timeout(most);
    }
    // Word documents are ZIP files.
    let template = match input.starts_with(b"PK") {
        true => templates
            .compile_word(&source.name, input)
            .map(Template::Word),
        false => templates
            .compile_named(&source.name, text(input)?)
            .map(Template::Html),
    };
    template.map_err(|error| failed(&error))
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
    let now = now.as_deref().map(moment).transpose()?;
    if let Some(now) = now {
        model = model.now(now);
    }
    let made = |to: &str| {
        json!({
            "ok": true,
            "to": to,
            "milliseconds": started.elapsed().as_secs_f64() * 1000.0,
            "diagnostics": [],
        })
    };
    match (template, &*to) {
        (Template::Word(_), _) if page.is_some() => Err(wrong(
            "the size and margins of a Word document are those of the template",
        )),
        (Template::Word(template), "docx") => {
            let docx = template.render(&model).map_err(|error| failed(&error))?;
            Ok((docx, made("docx")))
        }
        (Template::Word(template), "pdf") => {
            let docx = template.render(&model).map_err(|error| failed(&error))?;
            if stop.is_some_and(Stop::is_stopped) {
                return Err(failed(&Error::Cancelled));
            }
            let mut options = ConvertOptions::new(Format::Pdf);
            options.from = Some(Format::Docx);
            options.now = now;
            options.standards = standards;
            let (pdf, report) = engine
                .convert(&docx, &options)
                .map_err(|error| failed(&error))?;
            let mut report = success(&report);
            report["milliseconds"] = json!(started.elapsed().as_secs_f64() * 1000.0);
            Ok((pdf, report))
        }
        (Template::Html(template), "pdf") => {
            let html = template.html(&model).map_err(|error| failed(&error))?;
            pdf(engine, html, page, standards, stop, started)
        }
        (Template::Html(template), "html") => {
            let html = template.render(&model).map_err(|error| failed(&error))?;
            Ok((html.into_bytes(), made("html")))
        }
        (Template::Html(_), "docx") => Err(wrong("only a Word template becomes a Word document")),
        (Template::Word(_), "html") => Err(wrong("a Word template does not become HTML")),
        _ => Err(wrong("to has a wrong value")),
    }
}
