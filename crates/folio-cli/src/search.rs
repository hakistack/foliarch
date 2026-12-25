//! Finding words in many documents.

use std::io::IsTerminal;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use clap::Args;
use folio::search::{Document, Index, Page, Results, Source};
use folio::{ConvertOptions, Engine, Format, Result, scan::Scan};
use serde_json::json;

use crate::convert::find_documents;
use crate::{EngineArgs, processors};

/// Fields of a document, the most important first.
const NAME: &str = "name";
const TEXT: &str = "text";

#[derive(Args)]
pub(crate) struct AddToIndex {
    /// File with the index. It is made if it does not exist.
    index: PathBuf,
    /// Documents, scanned pages, pictures or directories. A document that is in the
    /// index already is read again.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Read directories including their subdirectories.
    #[arg(short, long)]
    recursive: bool,
    /// Documents to read at the same time [default: number of processors].
    #[arg(short, long, value_name = "N")]
    jobs: Option<NonZeroUsize>,
    #[command(flatten)]
    engine: EngineArgs,
}

#[derive(Args)]
pub(crate) struct Search {
    /// File that `folio index` wrote.
    index: PathBuf,
    /// Words, "phrases in quotation marks" and -excluded words.
    #[arg(allow_hyphen_values = true)]
    query: String,
    /// Documents to show.
    #[arg(short, long, default_value_t = 10, value_name = "N")]
    limit: usize,
    /// Documents to leave out before them.
    #[arg(long, default_value_t = 0, value_name = "N")]
    offset: usize,
    /// Print JSON, with the places of the words on scanned pages.
    #[arg(long)]
    json: bool,
}

/// What was read of a document.
enum Content {
    Pages(Scan),
    Text(String),
}

impl AddToIndex {
    pub(crate) fn run(&self) -> Result<ExitCode> {
        let mut index = match self.index.exists() {
            true => load(&self.index)?,
            false => Index::new(&[NAME, TEXT]),
        };
        let files = self.files()?;
        let engine = self.engine.build();
        let threads = self.jobs.or(processors());
        let threads = threads.map_or(1, NonZeroUsize::get).min(files.len());
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let shared = Mutex::new(&mut index);
        let work = || {
            while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                let result = read(&engine, file).and_then(|content| {
                    let mut index = shared.lock().unwrap_or_else(|error| error.into_inner());
                    add(&mut index, file, &content)
                });
                if let Err(error) = result {
                    failed.store(true, Ordering::Relaxed);
                    eprintln!("{}: {error}", file.display());
                }
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..threads {
                scope.spawn(work);
            }
            work();
        });
        folio::write_atomically(&self.index, &index.save(), true)?;
        println!("{} documents in {}", index.len(), self.index.display());
        Ok(match failed.into_inner() {
            true => ExitCode::FAILURE,
            false => ExitCode::SUCCESS,
        })
    }

    fn files(&self) -> Result<Vec<PathBuf>> {
        let is_wanted = |format: Format| {
            Format::conversions().any(|c| (c.from, c.to) == (format, Format::Txt))
                && (!format.is_picture() || self.engine.ocr_models.is_some())
        };
        let mut files = Vec::new();
        for input in &self.inputs {
            if input.is_dir() {
                let mut found = Vec::new();
                find_documents(input, self.recursive, &is_wanted, &mut found)?;
                found.sort();
                files.append(&mut found);
            } else {
                files.push(input.clone());
            }
        }
        Ok(files)
    }
}

fn load(path: &Path) -> Result<Index> {
    Index::load(&std::fs::read(path)?)
}

fn read(engine: &Engine, file: &Path) -> Result<Content> {
    let input = engine.read(file)?;
    let mut options = ConvertOptions::new(Format::Txt);
    options.from = Format::from_path(file);
    let format = Format::detect_or(&input, options.from, engine.limits())?;
    if format == Format::Pdf || format.is_picture() {
        return Ok(Content::Pages(engine.read_scan(&input, &options)?.0));
    }
    let (text, _) = engine.convert(&input, &options)?;
    Ok(Content::Text(String::from_utf8_lossy(&text).into_owned()))
}

fn add(index: &mut Index, file: &Path, content: &Content) -> Result<()> {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let mut fields = vec![(NAME, &*name)];
    let mut pages = Vec::new();
    match content {
        Content::Pages(scan) => pages.extend(scan.pages.iter().map(Page::from)),
        Content::Text(text) => fields.push((TEXT, text)),
    }
    index.add(&Document {
        id: &file.to_string_lossy(),
        fields,
        pages,
    })
}

impl Search {
    pub(crate) fn run(&self) -> Result<()> {
        let results = load(&self.index)?.search(&self.query, self.limit, self.offset);
        match self.json {
            true => print_json(&results),
            false => print(&results, self.offset),
        }
        Ok(())
    }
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

/// Pages are counted from one, as people do. Areas are in points.
fn print_json(results: &Results) {
    let hits = results.hits.iter().map(|hit| {
        let pages = hit.pages.iter();
        let pages = pages.map(|page| {
            // From twips.
            let areas = page.areas.iter().map(|area| area.map(|edge| edge / 20.0));
            json!({ "page": page.page + 1, "areas": areas.collect::<Vec<_>>() })
        });
        let highlights = hit.highlights.iter().map(|range| [range.start, range.end]);
        json!({
            "file": hit.id,
            "words_found": hit.found,
            "errors": hit.errors,
            "snippet": hit.snippet,
            "highlights": highlights.collect::<Vec<_>>(),
            "pages": pages.collect::<Vec<_>>(),
        })
    });
    let value = json!({
        "total": results.total,
        "complete": results.complete,
        "hits": hits.collect::<Vec<_>>(),
    });
    println!("{value:#}");
}

fn print(results: &Results, offset: usize) {
    let [bold, plain] = match std::io::stdout().is_terminal() {
        true => ["\u{1b}[1m", "\u{1b}[0m"],
        false => [""; 2],
    };
    for (number, hit) in results.hits.iter().enumerate() {
        let place = match hit.source {
            Source::Page(page) => format!(", page {}", page + 1),
            Source::Field(_) => String::new(),
        };
        let mut text = String::new();
        let mut at = 0;
        for range in &hit.highlights {
            text += &shown(&hit.snippet[at..range.start]);
            text += &format!("{bold}{}{plain}", shown(&hit.snippet[range.clone()]));
            at = range.end;
        }
        text += &shown(&hit.snippet[at..]);
        println!("{}. {}{place}", offset + number + 1, hit.id);
        println!("   {}", text.trim());
    }
    println!(
        "{} documents, {} with all words",
        results.total, results.complete
    );
}
