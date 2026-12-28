//! HTML and Word templates with data.
//!
//! [Scribra](https://crates.io/crates/scribra) fills the templates: `{{ customer.name }}`
//! writes a value, and attributes such as `sb-for` and `sb-if` repeat elements or leave them
//! out. This crate adds what documents need besides: files that include others, layouts with
//! slots, and values in styles.
//!
//! A [`WordTemplate`] is a document that someone wrote in Word, with the same `{{ … }}`.
//!
//! ```
//! use foliarch_template::{Model, Sources, Templates};
//!
//! # fn main() -> foliarch_core::Result<()> {
//! let parts = Sources::new().with("total.html", *b"<b>Total: {{ total }}</b>");
//! let template = Templates::new()
//!     .sources(parts)
//!     .compile(r#"<p sb-for="x in items">{{ x }}</p><folio-include src="total.html"/>"#)?;
//! let data = Model::from_json(r#"{"items": ["<a>", "b"], "total": 42.5}"#)?;
//! assert_eq!(
//!     template.render(&data)?,
//!     "<p>&lt;a&gt;</p><p>b</p><b>Total: 42.5</b>",
//! );
//! # Ok(())
//! # }
//! ```

mod compose;
mod model;
mod scan;
mod word;

use std::cell::Cell;
use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use foliarch_core::calendar::Moment;
use foliarch_core::{Error, Limits, Result, TemplateProblem};
use scribra::syntax::diagnostics::Severity;
use scribra::{Capabilities, HtmlOptions, Options};

use compose::{Composed, MARKS, STYLE, STYLE_FUNCTION, compose};
pub use foliarch_html::{Html, Sources};
pub use model::Model;
/// The engine that fills the templates, for functions that a program adds.
pub use scribra;
pub use word::WordTemplate;

/// Bytes of one file of a template.
const MAX_FILE: u64 = 4 << 20;

/// Bytes of the HTML that a template makes.
const MAX_OUTPUT: usize = 64 << 20;

/// Name of a template that was given as text.
const UNNAMED: &str = "template";

thread_local! {
    /// The present for the template that this thread fills, if its data say it. The clock of
    /// the engine is the same for all data.
    static NOW: Cell<Option<Moment>> = const { Cell::new(None) };
}

type Setup = dyn Fn(scribra::EngineBuilder) -> scribra::EngineBuilder + Send + Sync;

/// Finds templates and compiles them.
///
/// A template can read neither files nor the clock on its own. What it includes comes from
/// the [`Sources`] that the program allows. A name that the data does not have is an error,
/// unless [`allow_missing`](Self::allow_missing) says otherwise.
#[derive(Clone, Default)]
pub struct Templates {
    sources: Sources,
    allows_missing: bool,
    allows_raw_html: bool,
    now: Option<Moment>,
    timeout: Option<Duration>,
    limits: Limits,
    setup: Option<Arc<Setup>>,
    engine: OnceLock<scribra::Engine>,
    word_engine: OnceLock<scribra::Engine>,
}

impl fmt::Debug for Templates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Templates")
            .field("sources", &self.sources)
            .field("allows_missing", &self.allows_missing)
            .field("allows_raw_html", &self.allows_raw_html)
            .field("now", &self.now)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl Templates {
    /// Templates that include nothing and get nothing but their data.
    pub fn new() -> Self {
        Self::default()
    }

    fn changed(mut self, change: impl FnOnce(&mut Self)) -> Self {
        change(&mut self);
        self.engine = OnceLock::new();
        self.word_engine = OnceLock::new();
        self
    }

    /// Sets where [`load`](Self::load) and `<folio-include>` find files.
    #[must_use]
    pub fn sources(self, sources: Sources) -> Self {
        self.changed(|own| own.sources = sources)
    }

    /// Sets whether a name that the data does not have writes nothing instead of failing.
    #[must_use]
    pub fn allow_missing(self, allow: bool) -> Self {
        self.changed(|own| own.allows_missing = allow)
    }

    /// Sets whether `sb-html` and `sb-raw` may write values without escaping them. Off by
    /// default, because data could then change the document.
    #[must_use]
    pub fn allow_raw_html(self, allow: bool) -> Self {
        self.changed(|own| own.allows_raw_html = allow)
    }

    /// Sets what `date.now` gives. Without it, a template that asks for the present fails, so
    /// that the same data always make the same document.
    #[must_use]
    pub fn now(self, now: Moment) -> Self {
        self.changed(|own| own.now = Some(now))
    }

    /// Sets the longest time that filling a template can take; 10 seconds by default.
    #[must_use]
    pub fn timeout(self, timeout: Duration) -> Self {
        self.changed(|own| own.timeout = Some(timeout))
    }

    /// Sets the limits for Word documents that are templates.
    #[must_use]
    pub fn limits(self, limits: Limits) -> Self {
        self.changed(|own| own.limits = limits)
    }

    /// Changes the engine that fills the templates, such as to add functions.
    ///
    /// ```
    /// # use foliarch_template::{Model, Templates};
    /// # fn main() -> foliarch_core::Result<()> {
    /// let templates = Templates::new()
    ///     .setup(|engine| engine.function("euros", |x: f64| format!("{x:.2} €")));
    /// let data = Model::from_json(r#"{"total": 12.5}"#)?;
    /// let html = templates.compile("<p>{{ total | euros }}</p>")?.render(&data)?;
    /// assert_eq!(html, "<p>12.50 €</p>");
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn setup(
        self,
        setup: impl Fn(scribra::EngineBuilder) -> scribra::EngineBuilder + Send + Sync + 'static,
    ) -> Self {
        self.changed(|own| own.setup = Some(Arc::new(setup)))
    }

    /// Reads and compiles a file by its name in the sources.
    ///
    /// # Errors
    ///
    /// Fails if the file is missing or the template is wrong. The error has all problems with their
    /// places.
    pub fn load(&self, name: &str) -> Result<Template> {
        let text = self
            .read(name)
            .map_err(|message| unreadable(name, &message))?;
        self.compile_named(name, &text)
    }

    /// Compiles a template that is given as text.
    ///
    /// # Errors
    ///
    /// Fails if the template is wrong. The error has all problems with their places.
    pub fn compile(&self, text: &str) -> Result<Template> {
        self.compile_named(UNNAMED, text)
    }

    /// Compiles a template that is given as text, with a name for messages.
    ///
    /// # Errors
    ///
    /// Fails if the template is wrong. The error has all problems with their places.
    pub fn compile_named(&self, name: &str, text: &str) -> Result<Template> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let read = |name: &str| self.read(name);
        let composed = compose(name, text, &read, self.allows_raw_html)?;
        let options = HtmlOptions {
            // Images in `data:` addresses are usual, and nothing here runs scripts.
            url_schemes: ["http", "https", "mailto", "tel", "data"]
                .map(String::from)
                .to_vec(),
            ..HtmlOptions::default()
        };
        let engine = self.engine();
        let main = engine
            .compile_html_named(name, &composed.text, &options)
            .map_err(|error| {
                problems(&error, |at: usize, code: &str, text: &str| {
                    composed.problem(at, code, text)
                })
            })?;
        let mut values = Vec::with_capacity(composed.values.len());
        for (file, range) in &composed.values {
            let file = &composed.files[*file];
            let value = engine
                .compile_named(&file.name, &file.text[range.clone()])
                .map_err(|error| {
                    let place = |at: usize, code: &str, text: &str| {
                        file.problem(range.start + at, code, text)
                    };
                    problems(&error, place)
                })?;
            values.push(value);
        }
        Ok(Template(Arc::new(Compiled {
            sources: self.sources.clone(),
            composed,
            main,
            values,
        })))
    }

    fn read(&self, name: &str) -> std::result::Result<Arc<str>, String> {
        let data = self.sources.read(name, MAX_FILE)?;
        let text = std::str::from_utf8(&data).map_err(|_| "it is not text in UTF-8")?;
        Ok(text.strip_prefix('\u{feff}').unwrap_or(text).into())
    }

    fn engine(&self) -> &scribra::Engine {
        self.engine.get_or_init(|| {
            let capabilities = Capabilities {
                include: false,
                clock: self.now.is_some(),
                raw_html: self.allows_raw_html,
            };
            self.builder(capabilities)
                .pure_function(STYLE_FUNCTION, |text: Option<String>| {
                    style_value(text.unwrap_or_default())
                })
                .build()
        })
    }

    fn options(&self) -> Options {
        Options {
            strict_variables: !self.allows_missing,
            relaxed_member_access: self.allows_missing,
            relaxed_target_access: self.allows_missing,
            ..Options::default()
        }
    }

    /// An engine with the limits and functions that all kinds of templates have.
    fn builder(&self, capabilities: Capabilities) -> scribra::EngineBuilder {
        let limits = scribra::Limits {
            loop_limit: 1_000_000,
            limit_to_string: MAX_OUTPUT,
            output_limit: Some(MAX_OUTPUT),
            max_instructions: Some(100_000_000),
            timeout: Some(self.timeout.unwrap_or(Duration::from_secs(10))),
            max_collection_size: Some(1_000_000),
            ..scribra::Limits::strict()
        };
        let mut builder = scribra::Engine::builder()
            .options(self.options())
            .limits(limits)
            .capabilities(capabilities);
        if let Some(now) = self.now {
            builder = builder.clock(move || model::present(NOW.get().unwrap_or(now)));
        }
        if let Some(setup) = &self.setup {
            builder = setup(builder);
        }
        builder
    }
}

/// A compiled template, which can be filled many times and by many threads at once.
#[derive(Clone, Debug)]
pub struct Template(Arc<Compiled>);

#[derive(Debug)]
struct Compiled {
    sources: Sources,
    composed: Composed,
    main: scribra::Template,
    /// The values in style sheets, which are the same for the whole document.
    values: Vec<scribra::Template>,
}

impl Template {
    /// Fills the template and returns HTML.
    ///
    /// # Errors
    ///
    /// Fails if the data does not fit the template.
    pub fn render(&self, data: &Model) -> Result<String> {
        with_clock(data, || self.fill(data))
    }

    fn fill(&self, data: &Model) -> Result<String> {
        let Compiled {
            composed,
            main,
            values,
            ..
        } = &*self.0;
        let html = main.render_value(&data.value).map_err(|error| {
            let place = |at: usize, code: &str, text: &str| composed.problem(at, code, text);
            hinted(problems(&error, place), data)
        })?;
        let html = html.replace(STYLE, "style");
        if values.is_empty() {
            return Ok(html);
        }
        let mut texts = Vec::with_capacity(values.len());
        for (value, (file, range)) in values.iter().zip(&composed.values) {
            let file = &composed.files[*file];
            let place =
                |at: usize, code: &str, text: &str| file.problem(range.start + at, code, text);
            let text = value
                .render_value(&data.value)
                .map_err(|error| hinted(problems(&error, place), data))?;
            let text = style_value(text).map_err(|message| {
                Error::Template(vec![file.problem(range.start, "template.style", message)])
            })?;
            texts.push(text);
        }
        let mut out = String::with_capacity(html.len());
        let mut rest = &*html;
        while let Some((before, after)) = rest.split_once(MARKS[0]) {
            out.push_str(before);
            let found = after.split_once(MARKS[1]).and_then(|(number, after)| {
                let text = texts.get(number.parse::<usize>().ok()?)?;
                Some((text, after))
            });
            rest = match found {
                Some((text, after)) => {
                    out.push_str(text);
                    after
                }
                // The data can have this sign, too.
                None => {
                    out.push(MARKS[0]);
                    after
                }
            };
        }
        out.push_str(rest);
        Ok(out)
    }

    /// Fills the template and returns a document that can be laid out. It finds its images,
    /// fonts and style sheets in the sources of the template.
    ///
    /// # Errors
    ///
    /// Fails if the data does not fit the template.
    pub fn html(&self, data: &Model) -> Result<Html> {
        Ok(Html::new(self.render(data)?).sources(self.0.sources.clone()))
    }

    /// Names of the template and of all files that it includes.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.0.composed.files.iter().map(|file| &*file.name)
    }
}

/// Lets a value into a style if it cannot end the declaration or load anything.
fn style_value(text: String) -> std::result::Result<String, String> {
    let is_harmless = |c: char| {
        c.is_alphanumeric()
            || matches!(
                c,
                ' ' | '#' | '.' | ',' | '%' | '+' | '-' | '_' | '(' | ')' | '/' | '*'
            )
    };
    let loads = text.to_ascii_lowercase().contains("url(");
    match text.chars().all(is_harmless) && !text.contains("/*") && !loads {
        true => Ok(text),
        false => Err(format!(
            "a value in a style can only have letters, digits, blanks and the signs # . , % + - _ ( ) / *, \
             and no `url(…)`, but this one is `{}`",
            text.chars().take(80).collect::<String>()
        )),
    }
}

/// Explains errors of templates whose data has a name that functions have, such as `date`.
fn hinted(mut error: Error, data: &Model) -> Error {
    let (Error::Template(problems), scribra::Value::Object(members)) = (&mut error, &data.value)
    else {
        return error;
    };
    for name in [
        "array", "date", "html", "math", "object", "regex", "string", "timespan",
    ] {
        if members.contains_key(name) {
            for own in problems.iter_mut().filter(|own| own.code == "SBR2001") {
                own.message.push_str(&format!(
                    " (the data has a member `{name}`, which hides the functions `{name}.…`)"
                ));
            }
        }
    }
    error
}

/// Tells the templates what the present is for their data.
fn with_clock<T>(data: &Model, fill: impl FnOnce() -> T) -> T {
    let before = NOW.replace(data.now);
    let out = fill();
    NOW.set(before);
    out
}

fn unreadable(name: &str, message: &str) -> Error {
    Error::Template(vec![TemplateProblem {
        file: name.to_owned(),
        line: 1,
        column: 1,
        code: "template.source".into(),
        message: format!("the template cannot be read: {message}"),
    }])
}

/// Turns an error of Scribra into problems. The function knows the places in the files.
fn problems(
    error: &scribra::Error,
    problem: impl Fn(usize, &str, &str) -> TemplateProblem,
) -> Error {
    let one = [error.to_diagnostic()];
    let all = error.diagnostics().map_or(&one[..], |all| &all.0);
    let is_error = |own: &&scribra::Diagnostic| own.severity == Severity::Error;
    let mut found: Vec<TemplateProblem> = Vec::new();
    for own in all.iter().filter(is_error) {
        let mut message = own.message.clone();
        if let Some(help) = &own.help {
            message = format!("{message} ({help})");
        }
        let code = own.code.to_string();
        let start = own
            .location
            .as_ref()
            .map_or(0, |location| location.span.start as usize);
        found.push(problem(start, &code, &message));
    }
    if found.is_empty() {
        found.push(problem(0, "SBR", error.message()));
    }
    Error::Template(found)
}
