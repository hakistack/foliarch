use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Args, Subcommand};
use foliarch::html::{self, Page};
use foliarch::template::{Model, Sources, Template, Templates, WordTemplate};
use foliarch::{
    ConvertOptions, Diagnostics, Engine, Error, Format, Moment, Result, Standards, write_atomically,
};
use serde_json::{Value, json};

use crate::convert::{parse_format, parse_moment};
use crate::{
    EngineArgs, complain, diagnostics_json, folder_of, local_time, print_diagnostics, put, say,
};

/// Millimetres in points.
const MILLIMETRE: f32 = 72.0 / 25.4;

#[derive(Args)]
pub(crate) struct Render {
    /// The template, in HTML or a Word document (.docx or .dotx).
    template: PathBuf,
    /// JSON file with the data of the template, or - for the standard input. If there are
    /// several, each one makes a document in --outdir with the name of its file.
    #[arg(long, value_name = "FILE")]
    data: Vec<PathBuf>,
    /// Output format: pdf, html, or docx for a Word document [default: that of --output, or
    /// pdf].
    #[arg(long, value_parser = parse_format)]
    to: Option<Format>,
    /// Output file. Without it, HTML goes to the standard output and a PDF file next to the
    /// template.
    #[arg(short, long, value_name = "FILE", conflicts_with = "outdir")]
    output: Option<PathBuf>,
    /// Output directory.
    #[arg(long, value_name = "DIR")]
    outdir: Option<PathBuf>,
    /// Size of the pages, such as A4, "letter landscape" or "80mm 200mm", unless a style
    /// sheet says it [default: letter]. Word documents have their own.
    #[arg(long, value_name = "SIZE", value_parser = parse_page)]
    page_size: Option<Page>,
    /// Margins of the pages in millimetres, unless a style sheet says them [default: 10].
    #[arg(long, value_name = "MM", value_parser = parse_margin)]
    margin: Option<f32>,
    #[command(flatten)]
    templates: TemplateArgs,
    /// Replace existing output files.
    #[arg(long)]
    overwrite: bool,
    /// Fail when the pages would differ from what the document asks for in a known way.
    #[arg(long)]
    strict: bool,
    /// Standards that PDF files follow: a-2b, a-2u or a-2a for archives, ua-1 for people who
    /// cannot see the pages, or one of the first with the last, such as a-2a,ua-1. Fails for
    /// documents that cannot follow them.
    #[arg(long, value_name = "NAMES")]
    pdf_standard: Option<Standards>,
    /// Print one JSON object per document.
    #[arg(long)]
    json: bool,
    /// Print errors only.
    #[arg(short, long, conflicts_with = "json")]
    quiet: bool,
    #[command(flatten)]
    engine: EngineArgs,
}

#[derive(Args)]
pub(crate) struct TemplateArgs {
    /// Folder with the templates, images, fonts and style sheets that the template can use
    /// [default: the folder of the template].
    #[arg(long, value_name = "DIR")]
    assets: Option<PathBuf>,
    /// Write nothing for names that the data does not have, instead of failing.
    #[arg(long)]
    allow_missing: bool,
    /// Let `sb-html` and `sb-raw` write values without escaping them. The data can then
    /// change the document.
    #[arg(long)]
    allow_raw_html: bool,
    /// What the template takes for the present, such as 2026-12-23T11:04 [default: the local
    /// time].
    #[arg(long, value_name = "TIME", value_parser = parse_moment)]
    now: Option<Moment>,
}

#[derive(Subcommand)]
pub(crate) enum TemplateCommand {
    /// Look for mistakes in templates and the files that they include.
    Check {
        #[arg(required = true)]
        templates: Vec<PathBuf>,
        /// JSON file with data, or - for the standard input, to also look for names that it
        /// does not have.
        #[arg(long, value_name = "FILE")]
        data: Option<PathBuf>,
        #[command(flatten)]
        args: TemplateArgs,
        /// Print one JSON object per template.
        #[arg(long)]
        json: bool,
    },
}

fn parse_page(text: &str) -> Result<Page, String> {
    let message = "expected a size such as A4, \"letter landscape\" or \"80mm 200mm\"";
    html::page(text).ok_or_else(|| message.into())
}

fn parse_margin(text: &str) -> Result<f32, String> {
    let margin = text.parse().ok();
    let margin = margin.filter(|own: &f32| (0.0..=5000.0).contains(own));
    margin.ok_or_else(|| "expected millimetres, such as 12.5".into())
}

/// A compiled template.
enum Source {
    Html(Template),
    Word(WordTemplate),
}

/// Whether a template is a Word document.
fn is_word(template: &Path) -> bool {
    use Format::{Docm, Docx, Dotm, Dotx};
    matches!(Format::from_path(template), Some(Docx | Dotx | Docm | Dotm))
}

impl TemplateArgs {
    fn load(&self, template: &Path, engine: &Engine) -> Result<Source> {
        let folder = self
            .assets
            .as_deref()
            .unwrap_or_else(|| folder_of(template));
        let mut templates = Templates::new()
            .sources(Sources::new().folder(folder))
            .limits(engine.limits().clone())
            .allow_missing(self.allow_missing)
            .allow_raw_html(self.allow_raw_html);
        if let Some(now) = self.now.or_else(local_time) {
            templates = templates.now(now);
        }
        if let Some(max) = engine.limits().max_duration {
            templates = templates.timeout(max);
        }
        // The template itself can be anywhere, as whoever types the command names it.
        let text = engine.read(template)?;
        let name = template.to_string_lossy();
        if is_word(template) {
            return templates.compile_word(&name, &text).map(Source::Word);
        }
        let text = String::from_utf8(text)
            .map_err(|_| Error::invalid(&*name, "it is not text in UTF-8"))?;
        templates.compile_named(&name, &text).map(Source::Html)
    }
}

/// The name of a file with another extension. `invoice.folio.html` becomes `invoice.pdf`.
fn output_name(path: &Path, extension: &str) -> PathBuf {
    let stem = Path::new(path.file_stem().unwrap_or_default());
    let stem = match stem.extension() {
        Some(second) if second == "folio" => stem.file_stem().unwrap_or_default(),
        _ => stem.as_os_str(),
    };
    Path::new(stem).with_added_extension(extension)
}

/// Reads data from a file or the standard input.
fn model(path: &Path, engine: &Engine) -> Result<Model> {
    let bytes = match path == Path::new("-") {
        true => {
            let max = engine.limits().max_input_bytes;
            let mut bytes = Vec::new();
            std::io::stdin()
                .take(max.saturating_add(1))
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > max {
                return Err(Error::LimitExceeded {
                    limit: "max_input_bytes",
                    max,
                });
            }
            bytes
        }
        false => engine.read(path)?,
    };
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::invalid(path.to_string_lossy(), "it is not text in UTF-8"))?;
    Model::from_json(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

/// The data and the output of a document. Without an output it is for the standard output.
type Job<'a> = (Option<&'a Path>, Option<PathBuf>);

/// A document that is done.
struct Done {
    bytes: Vec<u8>,
    pages: Option<usize>,
    diagnostics: Diagnostics,
    milliseconds: f64,
}

impl Render {
    pub(crate) fn run(&self) -> ExitCode {
        let (to, jobs) = match self.plan() {
            Ok(plan) => plan,
            Err(message) => {
                complain(format!("error: {message}"));
                return ExitCode::from(2);
            }
        };
        let engine = self.engine.build();
        let template = match self.templates.load(&self.template, &engine) {
            Ok(template) => template,
            Err(error) => {
                self.print(None, None, to, &Err(error));
                return ExitCode::FAILURE;
            }
        };
        let mut code = ExitCode::SUCCESS;
        for (data, output) in &jobs {
            let result = self
                .document(&engine, &template, *data, to)
                .and_then(|done| {
                    match output {
                        Some(output) => {
                            if let Some(parent) = output.parent() {
                                std::fs::create_dir_all(parent)?;
                            }
                            write_atomically(output, &done.bytes, self.overwrite)?;
                        }
                        None => put(&done.bytes)?,
                    }
                    Ok(done)
                });
            if result.is_err() {
                code = ExitCode::FAILURE;
            }
            self.print(*data, output.as_deref(), to, &result);
        }
        code
    }

    /// The data and the output of each document, so that mistakes in the command have no
    /// effect.
    fn plan(&self) -> Result<(Format, Vec<Job<'_>>), String> {
        let named = || Format::from_path(self.output.as_ref()?);
        let to = self.to.or_else(named).unwrap_or(Format::Pdf);
        let (is_word, other) = match is_word(&self.template) {
            true => (true, Format::Docx),
            false => (false, Format::Html),
        };
        if to != Format::Pdf && to != other {
            return Err(format!(
                "this template cannot become {to}, only pdf or {other}"
            ));
        }
        if to != Format::Pdf
            && (self.pdf_standard.is_some() || self.page_size.is_some() || self.margin.is_some())
        {
            return Err(format!(
                "--pdf-standard, --page-size and --margin are for PDF files, not for {to}"
            ));
        }
        if is_word && (self.page_size.is_some() || self.margin.is_some()) {
            return Err("the size and margins of a Word document are those of the template".into());
        }
        let extension = to.extension();
        let output = |data: Option<&Path>| match (&self.output, &self.outdir) {
            (Some(output), _) => Some(output.clone()),
            (None, Some(outdir)) => {
                let data = data.filter(|data| *data != Path::new("-"));
                Some(outdir.join(output_name(data.unwrap_or(&self.template), extension)))
            }
            (None, None) if to == Format::Html => None,
            (None, None) => Some(
                self.template
                    .with_file_name(output_name(&self.template, extension)),
            ),
        };
        let data: Vec<Option<&Path>> = match self.data.is_empty() {
            true => vec![None],
            false => self.data.iter().map(|data| Some(&**data)).collect(),
        };
        if data.len() > 1 && self.outdir.is_none() {
            return Err("several files with data need --outdir".into());
        }
        let jobs: Vec<_> = data.into_iter().map(|data| (data, output(data))).collect();
        for (index, (_, output)) in jobs.iter().enumerate() {
            let Some(output) = output else {
                if self.json {
                    return Err("--json needs --output or --outdir".into());
                }
                continue;
            };
            if *output == self.template {
                return Err("the output would replace the template".into());
            }
            if jobs[..index]
                .iter()
                .any(|(_, other)| other.as_ref() == Some(output))
            {
                return Err(format!("two documents would be {}", output.display()));
            }
        }
        Ok((to, jobs))
    }

    fn document(
        &self,
        engine: &Engine,
        template: &Source,
        data: Option<&Path>,
        to: Format,
    ) -> Result<Done> {
        let model = match data {
            Some(data) => model(data, engine)?,
            None => Model::from_json("{}")?,
        };
        let started = Instant::now();
        let now = self.templates.now.or_else(local_time);
        let (bytes, pages, diagnostics) = match (template, to) {
            (Source::Html(template), Format::Html) => (
                template.render(&model)?.into_bytes(),
                None,
                Diagnostics::default(),
            ),
            (Source::Word(template), Format::Docx) => {
                (template.render(&model)?, None, Diagnostics::default())
            }
            (Source::Word(template), _) => {
                let mut options = ConvertOptions::new(Format::Pdf);
                options.now = now;
                options.standards = self.pdf_standard.unwrap_or_default();
                let (pdf, report) = engine.convert(&template.render(&model)?, &options)?;
                (pdf, report.pages, report.diagnostics)
            }
            (Source::Html(template), _) => {
                let mut html = template.html(&model)?;
                let mut page = self.page_size;
                if let Some(margin) = self.margin {
                    let margin = margin * MILLIMETRE;
                    let usual = page.or_else(|| html::page("letter"));
                    page = usual.map(|page| page.margins(margin, margin));
                }
                if let Some(page) = page {
                    html = html.page(page);
                }
                if let Some(mut standards) = self.pdf_standard {
                    if let Some(now) = now {
                        standards = standards.date(now);
                    }
                    html = html.standards(standards);
                }
                let pdf = engine.write_html(&html)?;
                (pdf.bytes, Some(pdf.pages), pdf.diagnostics)
            }
        };
        if self.strict && !diagnostics.is_empty() {
            return Err(Error::Strict(diagnostics));
        }
        Ok(Done {
            bytes,
            pages,
            diagnostics,
            milliseconds: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    fn print(&self, data: Option<&Path>, output: Option<&Path>, to: Format, result: &Result<Done>) {
        if self.json {
            let value = match result {
                Ok(done) => json!({
                    "input": self.template.to_string_lossy(),
                    "data": data.map(Path::to_string_lossy),
                    "output": output.map(Path::to_string_lossy),
                    "ok": true,
                    "to": to.extension(),
                    "pages": done.pages,
                    "output_bytes": done.bytes.len(),
                    "milliseconds": done.milliseconds,
                    "diagnostics": diagnostics_json(&done.diagnostics),
                }),
                Err(error) => failure(&self.template, data, error),
            };
            say(value);
            return;
        }
        match (result, output) {
            (Ok(done), Some(output)) if !self.quiet => {
                let pages = done
                    .pages
                    .map_or(String::new(), |pages| format!(" ({pages} pages)"));
                let template = self.template.display();
                say(format!("{template} -> {}{pages}", output.display()));
                print_diagnostics(&done.diagnostics, say);
            }
            (Ok(_), _) => {}
            (Err(error), _) => {
                match data {
                    Some(data) => complain(format!("{}: {error}", data.display())),
                    None => complain(format!("error: {error}")),
                }
                if let Error::Strict(found) = error {
                    print_diagnostics(found, complain);
                }
            }
        }
    }
}

fn failure(template: &Path, data: Option<&Path>, error: &Error) -> Value {
    let problems: Vec<_> = match error {
        Error::Template(problems) => problems
            .iter()
            .map(|own| {
                json!({
                    "file": own.file,
                    "line": own.line,
                    "column": own.column,
                    "code": own.code,
                    "message": own.message,
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    json!({
        "input": template.to_string_lossy(),
        "data": data.map(Path::to_string_lossy),
        "ok": false,
        "error": error.to_string(),
        "problems": problems,
        "diagnostics": match error {
            Error::Strict(found) => diagnostics_json(found),
            _ => json!([]),
        },
    })
}

impl TemplateCommand {
    pub(crate) fn run(&self) -> Result<ExitCode> {
        let Self::Check {
            templates,
            data,
            args,
            json,
        } = self;
        let engine = Engine::builder().build();
        let data = data.as_ref().map(|data| model(data, &engine)).transpose()?;
        let mut code = ExitCode::SUCCESS;
        for path in templates {
            let result = args.load(path, &engine).and_then(|template| {
                match (&template, &data) {
                    (Source::Html(template), Some(data)) => drop(template.render(data)?),
                    (Source::Word(template), Some(data)) => drop(template.render(data)?),
                    _ => {}
                }
                Ok(template)
            });
            match &result {
                Ok(template) if *json => {
                    let files: Vec<_> = match template {
                        Source::Html(template) => template.files().collect(),
                        Source::Word(template) => vec![template.name()],
                    };
                    let path = path.to_string_lossy();
                    say(json!({ "input": path, "ok": true, "files": files }));
                }
                Ok(_) => say(format!("{}: no mistakes", path.display())),
                Err(error) => {
                    code = ExitCode::FAILURE;
                    match json {
                        true => say(failure(path, None, error)),
                        false => match error {
                            // Every problem says its file.
                            Error::Template(_) => complain(error),
                            _ => complain(format!("{}: {error}", path.display())),
                        },
                    }
                }
            }
        }
        Ok(code)
    }
}
