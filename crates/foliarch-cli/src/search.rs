//! Finding words in many documents.

use std::io::IsTerminal;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use clap::Args;
use foliarch::search::{Answer, Document, Filter, Index, Page, Results, Source};
use foliarch::{ConvertOptions, Embedder, Engine, Error, Format, Result, scan::Scan};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::json;

use crate::convert::{find_documents, parse_format};
use crate::{EngineArgs, folder_of, processors};

/// Fields of a document, the most important first.
const NAME: &str = "name";
const TEXT: &str = "text";
/// Names of labels.
const KIND: &str = "kind";
const FOLDER: &str = "folder";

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
    /// File with the model that tells what texts are about, for `search --ask`;
    /// tools/meaning_model.py downloads it. An index needs it from the start.
    #[arg(long, value_name = "FILE")]
    meaning_model: Option<PathBuf>,
    #[command(flatten)]
    engine: EngineArgs,
}

#[derive(Args)]
pub(crate) struct Search {
    /// File that `foliarch index` wrote.
    index: PathBuf,
    /// Words, "phrases in quotation marks" and -excluded words.
    #[arg(allow_hyphen_values = true)]
    query: String,
    /// Take the query as a question and show the passages that fit it best, also
    /// without any of its words. Needs --meaning-model.
    #[arg(long, requires = "meaning_model")]
    ask: bool,
    /// File with the model that the index was made with.
    #[arg(long, value_name = "FILE", requires = "ask")]
    meaning_model: Option<PathBuf>,
    /// Only documents of this kind, such as pdf or docx; may be repeated.
    #[arg(long, value_name = "FORMAT", value_parser = parse_format, value_delimiter = ',')]
    kind: Vec<Format>,
    /// Only documents in this directory or below it, written as it was for `index`;
    /// may be repeated.
    #[arg(long, value_name = "DIR")]
    folder: Vec<PathBuf>,
    /// Only files that were changed on this day or later, such as 2026-01-31.
    #[arg(long, value_name = "DATE")]
    since: Option<Date>,
    /// Only files that were changed on this day or earlier.
    #[arg(long, value_name = "DATE")]
    until: Option<Date>,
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
struct Reading {
    format: Format,
    /// When the file was changed, in seconds since 1970.
    changed: Option<i64>,
    content: Content,
}

enum Content {
    Pages(Scan),
    Text(String),
}

impl AddToIndex {
    pub(crate) fn run(&self) -> Result<ExitCode> {
        let embedder = self.meaning_model.as_deref().map(embedder).transpose()?;
        let mut index = match (self.index.exists(), &embedder) {
            (true, _) => load(&self.index)?,
            (false, None) => Index::new(&[NAME, TEXT]),
            (false, Some(embedder)) => {
                Index::with_vectors(&[NAME, TEXT], embedder.name(), embedder.dimensions())
            }
        };
        check(&index, embedder.as_ref())?;
        let files = self.files()?;
        let engine = self.engine.build();
        let threads = self.jobs.or(processors());
        let threads = threads.map_or(1, NonZeroUsize::get).min(files.len());
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let shared = Mutex::new(&mut index);
        let work = || {
            while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                let result = read(&engine, file)
                    .and_then(|reading| add(&shared, embedder.as_ref(), file, &reading));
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
        foliarch::write_atomically(&self.index, &index.save(), true)?;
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

fn embedder(path: &Path) -> Result<Embedder> {
    Embedder::open(path, processors().map_or(1, NonZeroUsize::get))
}

/// Fails if the vectors of the index are not from this model.
fn check(index: &Index, embedder: Option<&Embedder>) -> Result<()> {
    let problem = match (index.model(), embedder.map(Embedder::name)) {
        (own, other) if own == other => return Ok(()),
        (Some(own), None) => format!("it needs --meaning-model with {own}"),
        (Some(own), Some(other)) => format!("it was made with {own}, not with {other}"),
        (None, _) => "it was made without --meaning-model; make it anew".to_owned(),
    };
    Err(Error::invalid("search index", problem))
}

fn read(engine: &Engine, file: &Path) -> Result<Reading> {
    // Not every file system knows it.
    let changed = std::fs::metadata(file)?.modified().ok();
    let changed = changed.and_then(|time| jiff::Timestamp::try_from(time).ok());
    let input = engine.read(file)?;
    let mut options = ConvertOptions::new(Format::Txt);
    options.from = Format::from_path(file);
    options.assets = Some(folder_of(file).to_owned());
    let format = Format::detect_or(&input, options.from, engine.limits())?;
    let content = if format == Format::Pdf || format.is_picture() {
        Content::Pages(engine.read_scan(&input, &options)?.0)
    } else {
        let (text, _) = engine.convert(&input, &options)?;
        Content::Text(String::from_utf8_lossy(&text).into_owned())
    };
    Ok(Reading {
        format,
        changed: changed.map(|time| time.as_second()),
        content,
    })
}

fn add(
    index: &Mutex<&mut Index>,
    embedder: Option<&Embedder>,
    file: &Path,
    reading: &Reading,
) -> Result<()> {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let mut fields = vec![(NAME, &*name)];
    let mut pages = Vec::new();
    match &reading.content {
        Content::Pages(scan) => pages.extend(scan.pages.iter().map(Page::from)),
        Content::Text(text) => fields.push((TEXT, text)),
    }
    let path = plain(file);
    // The last one of a relative path is empty and stands for `.`.
    let folders = path.ancestors().skip(1);
    let folders: Vec<_> = folders.map(Path::to_string_lossy).collect();
    let mut labels = vec![(KIND, reading.format.extension())];
    labels.extend(folders.iter().map(|folder| (FOLDER, &**folder)));
    let mut document = Document {
        id: &path.to_string_lossy(),
        fields,
        pages,
        labels,
        time: reading.changed,
        ..Default::default()
    };
    if let Some(embedder) = embedder {
        document.vectors = embedder.passages(&document.passages());
    }
    let mut index = index.lock().unwrap_or_else(|error| error.into_inner());
    index.add(&document)
}

/// A path without `.` and repeated separators, so that `./a//b` is `a/b`.
fn plain(path: &Path) -> PathBuf {
    let parts = path.components();
    parts.filter(|part| *part != Component::CurDir).collect()
}

/// The second in which a day starts here.
fn start(day: Date) -> Option<i64> {
    let start = day.to_zoned_datetime(TimeZone::system()).ok()?;
    Some(start.timestamp().as_second())
}

impl Search {
    pub(crate) fn run(&self) -> Result<()> {
        let folders: Vec<_> = self.folder.iter().map(|folder| plain(folder)).collect();
        let folders: Vec<_> = folders.iter().map(|f| f.to_string_lossy()).collect();
        let kinds = self.kind.iter().map(|kind| kind.extension()).collect();
        let labels = [
            (KIND, kinds),
            (FOLDER, folders.iter().map(|folder| &**folder).collect()),
        ];
        let labels = labels.into_iter();
        let since = self.since.and_then(start);
        let until = self.until.and_then(|day| start(day.tomorrow().ok()?));
        let has_times = self.since.is_some() || self.until.is_some();
        let filter = Filter {
            labels: labels
                .filter(|(_, values)| !Vec::is_empty(values))
                .collect(),
            times: has_times.then(|| since.unwrap_or(i64::MIN)..until.unwrap_or(i64::MAX)),
        };
        let index = load(&self.index)?;
        if let Some(model) = &self.meaning_model {
            let embedder = embedder(model)?;
            check(&index, Some(&embedder))?;
            let vector = embedder.question(&self.query);
            let answers = index.answers(&self.query, &vector, &filter, self.limit, self.offset)?;
            match self.json {
                true => print_answers_json(&answers),
                false => print_answers(&answers, self.offset),
            }
            return Ok(());
        }
        let results = index.search_filtered(&self.query, &filter, self.limit, self.offset);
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

fn print_answers_json(answers: &[Answer]) {
    let answers = answers.iter().map(|answer| {
        let page = match answer.source {
            Source::Page(page) => Some(page + 1),
            Source::Field(_) => None,
        };
        // From twips.
        let areas = answer.areas.iter().map(|area| area.map(|edge| edge / 20.0));
        let highlights = answer.highlights.iter();
        let highlights = highlights.map(|range| [range.start, range.end]);
        json!({
            "file": answer.id,
            "score": answer.score,
            "page": page,
            "text": answer.text,
            "highlights": highlights.collect::<Vec<_>>(),
            "areas": areas.collect::<Vec<_>>(),
        })
    });
    println!("{:#}", json!({ "answers": answers.collect::<Vec<_>>() }));
}

fn print_answers(answers: &[Answer], offset: usize) {
    for (number, answer) in answers.iter().enumerate() {
        let number = offset + number + 1;
        print_text(
            number,
            &answer.id,
            &answer.source,
            &answer.text,
            &answer.highlights,
        );
    }
}

/// Prints where a text is and the text, with some words in bold on a terminal.
fn print_text(number: usize, id: &str, source: &Source, text: &str, words: &[Range<usize>]) {
    let [bold, plain] = match std::io::stdout().is_terminal() {
        true => ["\u{1b}[1m", "\u{1b}[0m"],
        false => [""; 2],
    };
    let place = match source {
        Source::Page(page) => format!(", page {}", page + 1),
        Source::Field(_) => String::new(),
    };
    let mut out = String::new();
    let mut at = 0;
    for range in words {
        out += &shown(&text[at..range.start]);
        out += &format!("{bold}{}{plain}", shown(&text[range.clone()]));
        at = range.end;
    }
    out += &shown(&text[at..]);
    println!("{number}. {id}{place}");
    println!("   {}", out.trim());
}

fn print(results: &Results, offset: usize) {
    for (number, hit) in results.hits.iter().enumerate() {
        let number = offset + number + 1;
        print_text(number, &hit.id, &hit.source, &hit.snippet, &hit.highlights);
    }
    println!(
        "{} documents, {} with all words",
        results.total, results.complete
    );
}
