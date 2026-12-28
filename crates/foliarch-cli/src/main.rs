//! The `foliarch` command.

mod convert;
mod render;
mod search;

use std::fmt::Display;
use std::io::{ErrorKind, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use foliarch::{ConvertOptions, Diagnostics, Engine, Format, Limits, Moment, Result};
use serde_json::{Value, json};

/// Convert documents without an office suite.
#[derive(Parser)]
#[command(name = "foliarch", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Convert documents to another format.
    Convert(convert::Convert),
    /// Fill an HTML or Word template with data and make a PDF file of it.
    Render(render::Render),
    /// Work with templates.
    #[command(subcommand)]
    Template(render::TemplateCommand),
    /// Show format, metadata, page count and unsupported content.
    Inspect {
        file: PathBuf,
        #[command(flatten)]
        engine: EngineArgs,
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print the text of a document.
    ExtractText {
        file: PathBuf,
        #[command(flatten)]
        engine: EngineArgs,
    },
    /// Read documents into an index for `search`.
    Index(search::AddToIndex),
    /// Find words in an index, in spite of typing and reading errors.
    Search(search::Search),
    /// List the implemented conversions and the formats that are recognised.
    #[command(visible_alias = "capabilities")]
    Formats {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct EngineArgs {
    /// Directory with additional fonts; may be repeated.
    #[arg(long, value_name = "DIR")]
    font_dir: Vec<PathBuf>,
    /// Use only the fonts in --font-dir.
    #[arg(long, requires = "font_dir")]
    no_system_fonts: bool,
    /// Directory with the models that read text in pictures and scanned pages;
    /// tools/ocr_models.py downloads them.
    #[arg(long, value_name = "DIR")]
    ocr_models: Option<PathBuf>,
    /// Refuse input files larger than this many bytes.
    #[arg(long, value_name = "BYTES")]
    max_input_bytes: Option<u64>,
    /// Refuse documents that unpack to more than this many bytes.
    #[arg(long, value_name = "BYTES")]
    max_expanded_bytes: Option<u64>,
    /// Refuse documents with more pages.
    #[arg(long, value_name = "N")]
    max_pages: Option<usize>,
    /// Give up when page layout takes longer.
    #[arg(long, value_name = "SECONDS")]
    timeout: Option<u32>,
}

impl EngineArgs {
    fn build(&self) -> Engine {
        let defaults = Limits::default();
        let limits = Limits {
            max_input_bytes: self.max_input_bytes.unwrap_or(defaults.max_input_bytes),
            max_expanded_bytes: self
                .max_expanded_bytes
                .unwrap_or(defaults.max_expanded_bytes),
            max_pages: self.max_pages.unwrap_or(defaults.max_pages),
            max_duration: self.timeout.map(|s| Duration::from_secs(s.into())),
            ..defaults
        };
        let mut builder = Engine::builder()
            .limits(limits)
            .system_fonts(!self.no_system_fonts);
        if let Some(models) = &self.ocr_models {
            builder = builder.reading_models(models);
        }
        let directories = self.font_dir.iter();
        directories
            .fold(builder, |builder, dir| builder.font_directory(dir))
            .build()
    }
}

/// Whether output was lost, for example because the disk is full.
static IS_CUT: AtomicBool = AtomicBool::new(false);

/// Writes to the standard output. When whoever reads it has stopped, as `head` does, the work
/// goes on without it.
fn put(bytes: &[u8]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    match out.write_all(bytes).and_then(|()| out.flush()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error),
        _ => Ok(()),
    }
}

/// Prints a line.
fn say(line: impl Display) {
    if let Err(error) = put(format!("{line}\n").as_bytes())
        && !IS_CUT.swap(true, Ordering::Relaxed)
    {
        complain(format!("error: the output cannot be written: {error}"));
    }
}

/// Prints a line about a problem, which can quote a document.
fn complain(line: impl Display) {
    let is_code = |c: char| c.is_control() && c != '\n';
    let line = line.to_string().replace(is_code, " ");
    // There is nowhere left to tell about an error.
    let _ = writeln!(std::io::stderr(), "{line}");
}

/// Text for one line, without the codes that control a terminal, which documents of
/// strangers can hold.
fn shown(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c.is_whitespace() || c.is_control() {
            true if out.ends_with(' ') => {}
            true => out.push(' '),
            false => out.push(c),
        }
    }
    out
}

fn main() -> ExitCode {
    let code = run();
    match IS_CUT.load(Ordering::Relaxed) {
        true => ExitCode::FAILURE,
        false => code,
    }
}

fn run() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Convert(convert) => return convert.run(),
        Command::Render(render) => return render.run(),
        Command::Template(command) => match command.run() {
            Ok(code) => return code,
            Err(error) => Err(error),
        },
        Command::Inspect { file, engine, json } => inspect(&file, &engine.build(), json),
        Command::ExtractText { file, engine } => extract_text(&file, &engine.build()),
        Command::Index(add) => match add.run() {
            Ok(code) => return code,
            Err(error) => Err(error),
        },
        Command::Search(search) => search.run(),
        Command::Formats { json } => {
            formats(json);
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            complain(format!("error: {error}"));
            ExitCode::FAILURE
        }
    }
}

fn processors() -> Option<NonZeroUsize> {
    std::thread::available_parallelism().ok()
}

/// What the clock of the system shows, in its time zone.
fn local_time() -> Option<Moment> {
    let now = jiff::ZonedDateTime::now();
    let part = |value: i8| u32::try_from(value).unwrap_or(0);
    Moment::new(
        (now.year().into(), part(now.month()), part(now.day())),
        (part(now.hour()), part(now.minute()), part(now.second())),
    )
}

/// The folder of a file, which has what an HTML document can use.
fn folder_of(file: &Path) -> &Path {
    // That of a name alone is the present one.
    let parent = file.parent().filter(|parent| *parent != Path::new(""));
    parent.unwrap_or(Path::new("."))
}

fn inspect(file: &PathBuf, engine: &Engine, as_json: bool) -> Result<()> {
    let mut options = ConvertOptions::new(Format::Pdf);
    options.from = Format::from_path(file);
    options.file_name = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned());
    options.now = local_time();
    options.assets = Some(folder_of(file).to_owned());
    let found = engine.inspect(&engine.read(file)?, &options)?;
    let metadata = &found.metadata;
    let fields = [
        ("title", &metadata.title),
        ("author", &metadata.author),
        ("subject", &metadata.subject),
        ("keywords", &metadata.keywords),
        ("language", &metadata.language),
    ];
    if as_json {
        let metadata: serde_json::Map<_, _> = fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), json!(value)))
            .collect();
        let value = json!({
            "format": found.format.extension(),
            "mime": found.format.mime(),
            "pages": found.pages,
            "metadata": metadata,
            "diagnostics": diagnostics_json(&found.diagnostics),
        });
        say(format!("{value:#}"));
        return Ok(());
    }
    say(format!("format: {}\npages: {}", found.format, found.pages));
    for (name, value) in fields {
        if let Some(value) = value {
            say(format!("{name}: {}", shown(value)));
        }
    }
    print_diagnostics(&found.diagnostics, say);
    Ok(())
}

fn extract_text(file: &PathBuf, engine: &Engine) -> Result<()> {
    let mut options = ConvertOptions::new(Format::Txt);
    options.from = Format::from_path(file);
    options.assets = Some(folder_of(file).to_owned());
    let (text, _) = engine.convert(&engine.read(file)?, &options)?;
    put(&text)?;
    Ok(())
}

fn formats(as_json: bool) {
    let fidelity = |c: &foliarch::Conversion| format!("{:?}", c.fidelity).to_lowercase();
    if as_json {
        let conversions: Vec<_> = Format::conversions()
            .map(|c| {
                json!({
                    "from": c.from.extension(),
                    "to": c.to.extension(),
                    "fidelity": fidelity(&c),
                })
            })
            .collect();
        let formats: Vec<_> = Format::all()
            .map(|f| json!({ "extension": f.extension(), "mime": f.mime() }))
            .collect();
        let value = json!({ "conversions": conversions, "formats": formats });
        say(format!("{value:#}"));
        return;
    }
    say("Conversions:");
    for conversion in Format::conversions() {
        let (from, to) = (conversion.from, conversion.to);
        say(format!("  {from} -> {to} ({})", fidelity(&conversion)));
    }
    let known: Vec<_> = Format::all().map(Format::extension).collect();
    say(format!("Recognised formats: {}", known.join(", ")));
}

fn diagnostics_json(diagnostics: &Diagnostics) -> Value {
    let items = diagnostics.iter().map(|d| {
        json!({
            "kind": kind_name(d.kind),
            "code": d.code,
            "message": d.message,
            "count": d.count,
        })
    });
    Value::Array(items.collect())
}

fn kind_name(kind: foliarch::DiagnosticKind) -> &'static str {
    use foliarch::DiagnosticKind::*;
    match kind {
        Unsupported => "unsupported",
        Approximated => "approximated",
        FontSubstitution => "font-substitution",
        Malformed => "malformed",
        _ => "other",
    }
}

fn print_diagnostics(diagnostics: &Diagnostics, mut print: impl FnMut(String)) {
    for d in diagnostics {
        let times = match d.count {
            1 => String::new(),
            count => format!(" ({count} times)"),
        };
        let message = shown(&d.message);
        print(format!("  {}: {message}{times}", kind_name(d.kind)));
    }
}
