use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use clap::Args;
use foliarch::{ConvertOptions, Engine, Error, Format, Moment, Report, Result, Standards};
use serde_json::json;

use crate::{
    EngineArgs, complain, diagnostics_json, folder_of, local_time, print_diagnostics, processors,
    say,
};

#[derive(Args)]
pub(crate) struct Convert {
    /// Files or directories.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// Output format, such as pdf or txt.
    #[arg(long, value_parser = parse_format)]
    to: Option<Format>,
    /// Output file, for a single input. Its extension sets the format when
    /// --to is absent.
    #[arg(short, long, value_name = "FILE", conflicts_with = "outdir")]
    output: Option<PathBuf>,
    /// Output directory. Without it, output goes next to each input.
    #[arg(long, value_name = "DIR")]
    outdir: Option<PathBuf>,
    /// Convert directories including their subdirectories.
    #[arg(short, long)]
    recursive: bool,
    /// Replace existing output files.
    #[arg(long)]
    overwrite: bool,
    /// Conversions to run at the same time [default: number of processors].
    #[arg(short, long, value_name = "N")]
    jobs: Option<NonZeroUsize>,
    /// Stop starting conversions after the first failure.
    #[arg(long)]
    fail_fast: bool,
    /// Fail when the output would differ from the source in a known way.
    #[arg(long)]
    strict: bool,
    /// Apply tracked changes instead of showing them with colours and bars.
    #[arg(long)]
    accept_changes: bool,
    /// Date and time that headers and conditions of workbooks and fields of slides
    /// take for the present, such as 2026-12-23T11:04 [default: the local time].
    #[arg(long, value_name = "TIME", value_parser = parse_moment)]
    now: Option<Moment>,
    /// Print the folder of a workbook where its header asks for it.
    #[arg(long)]
    show_folder: bool,
    /// Folder with the images, fonts and style sheets that HTML files can use [default: the
    /// folder of each file].
    #[arg(long, value_name = "DIR")]
    assets: Option<PathBuf>,
    /// Standards that PDF files follow: a-2b, a-2u or a-2a for archives, ua-1 for people who
    /// cannot see the pages, or one of the first with the last, such as a-2a,ua-1. Fails for
    /// documents that cannot follow them.
    #[arg(long, value_name = "NAMES")]
    pdf_standard: Option<Standards>,
    /// Title in the properties of PDF files instead of that of the document.
    #[arg(long, value_name = "TEXT")]
    title: Option<String>,
    /// Language in the properties of PDF files, such as es-PR, instead of that of the
    /// document.
    #[arg(long, value_name = "TAG")]
    language: Option<String>,
    /// Print one JSON object per file.
    #[arg(long)]
    json: bool,
    /// Print errors only.
    #[arg(short, long, conflicts_with = "json")]
    quiet: bool,
    #[command(flatten)]
    engine: EngineArgs,
}

pub(crate) fn parse_format(name: &str) -> Result<Format, String> {
    Format::from_extension(name).ok_or_else(|| format!("unknown format {name:?}"))
}

pub(crate) fn parse_moment(text: &str) -> Result<Moment, String> {
    Moment::parse(text).ok_or_else(|| "expected a time such as 2026-12-23T11:04".into())
}

struct Job {
    input: PathBuf,
    output: PathBuf,
}

impl Convert {
    pub(crate) fn run(&self) -> ExitCode {
        let (jobs, to) = match self.plan() {
            Ok(plan) => plan,
            Err(message) => {
                complain(format!("error: {message}"));
                return ExitCode::from(2);
            }
        };
        let mut options = ConvertOptions::new(to)
            .strict(self.strict)
            .overwrite(self.overwrite)
            .accept_changes(self.accept_changes);
        options.now = self.now.or_else(local_time);
        options.standards = self.pdf_standard.unwrap_or_default();
        options.title.clone_from(&self.title);
        options.language.clone_from(&self.language);
        let threads = self.jobs.or(processors());
        let threads = threads.map_or(1, NonZeroUsize::get).min(jobs.len());
        let engine = self.engine.build();
        let next = AtomicUsize::new(0);
        let failed = AtomicBool::new(false);
        let work = || {
            while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                if self.fail_fast && failed.load(Ordering::Relaxed) {
                    break;
                }
                let result = self.convert(&engine, job, options.clone());
                failed.fetch_or(result.is_err(), Ordering::Relaxed);
                self.print(job, &result);
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..threads {
                scope.spawn(work);
            }
            work();
        });
        match failed.into_inner() {
            true => ExitCode::FAILURE,
            false => ExitCode::SUCCESS,
        }
    }

    /// Lists the files to convert before any work starts, so that mistakes
    /// in the command have no effect.
    fn plan(&self) -> Result<(Vec<Job>, Format), String> {
        let to = self
            .to
            .or_else(|| Format::from_path(self.output.as_ref()?))
            .ok_or("no output format; use --to")?;
        let for_pdf =
            self.pdf_standard.is_some() || self.title.is_some() || self.language.is_some();
        if to != Format::Pdf && for_pdf {
            return Err(format!(
                "--pdf-standard, --title and --language are for PDF files, not for {to}"
            ));
        }
        let mut jobs = Vec::new();
        for input in &self.inputs {
            if !input.is_dir() {
                jobs.push(self.job(input, None, to));
                continue;
            }
            let mut files = Vec::new();
            let is_wanted = |format: Format| {
                // Pictures and PDF files in a directory are often no documents,
                // or the results of the last time.
                let is_scan = format == Format::Pdf || format.is_picture();
                Format::conversions().any(|c| (c.from, c.to) == (format, to))
                    && (!is_scan || self.engine.ocr_models.is_some())
                    && (format != to || self.outdir.is_some())
            };
            find_documents(input, self.recursive, &is_wanted, &mut files)
                .map_err(|e| format!("{}: {e}", input.display()))?;
            files.sort();
            if files.is_empty() {
                return Err(format!("{} has no convertible files", input.display()));
            }
            jobs.extend(files.iter().map(|file| self.job(file, Some(input), to)));
        }
        if self.output.is_some() && jobs.len() != 1 {
            return Err("--output needs exactly one input; use --outdir".into());
        }
        let mut outputs = HashSet::new();
        for job in &jobs {
            if !outputs.insert(&job.output) {
                return Err(format!("two inputs would write {}", job.output.display()));
            }
        }
        Ok((jobs, to))
    }

    /// Files found in a directory keep their place below it in --outdir.
    fn job(&self, input: &Path, root: Option<&Path>, to: Format) -> Job {
        let output = match (&self.output, &self.outdir) {
            (Some(output), _) => output.clone(),
            (None, Some(outdir)) => {
                let relative = root.and_then(|root| input.strip_prefix(root).ok());
                let relative = relative.or_else(|| input.file_name().map(Path::new));
                outdir.join(relative.unwrap_or(input))
            }
            (None, None) => input.to_owned(),
        };
        Job {
            input: input.to_owned(),
            output: match self.output {
                Some(_) => output,
                None => output.with_extension(to.extension()),
            },
        }
    }

    fn convert(&self, engine: &Engine, job: &Job, mut options: ConvertOptions) -> Result<Report> {
        if let Some(parent) = job.output.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if self.show_folder {
            let input = std::path::absolute(&job.input)?;
            // Joining nothing adds a separator.
            let folder = input.parent().map(|parent| parent.join(""));
            options.folder = folder.map(|folder| folder.to_string_lossy().into_owned());
        }
        let assets = self.assets.as_deref();
        options.assets = Some(assets.unwrap_or_else(|| folder_of(&job.input)).to_owned());
        engine.convert_file(&job.input, &job.output, &options)
    }

    fn print(&self, job: &Job, result: &Result<Report>) {
        let (input, output) = (job.input.display(), job.output.display());
        if self.json {
            let value = match result {
                Ok(report) => json!({
                    "input": job.input.to_string_lossy(),
                    "output": job.output.to_string_lossy(),
                    "ok": true,
                    "engine": "native",
                    "from": report.from.extension(),
                    "to": report.to.extension(),
                    "pages": report.pages,
                    "input_bytes": report.input_bytes,
                    "output_bytes": report.output_bytes,
                    "milliseconds": report.duration.as_secs_f64() * 1000.0,
                    "diagnostics": diagnostics_json(&report.diagnostics),
                    "reading": report.reading.map(|reading| json!({
                        "words": reading.words,
                        "expected_errors": reading.expected_errors,
                    })),
                }),
                Err(error) => json!({
                    "input": job.input.to_string_lossy(),
                    "ok": false,
                    "error": error.to_string(),
                    "diagnostics": match error {
                        Error::Strict(found) => diagnostics_json(found),
                        _ => json!([]),
                    },
                }),
            };
            say(value);
            return;
        }
        match result {
            Ok(report) if !self.quiet => {
                let mut text = format!("{input} -> {output}");
                if let Some(pages) = report.pages {
                    text += &format!(" ({pages} pages)");
                }
                if let Some(reading) = report.reading {
                    let (words, wrong) = (reading.words, reading.expected_errors.round());
                    text += &format!("\nread {words} words, of which about {wrong} may be wrong");
                }
                print_diagnostics(&report.diagnostics, |line| text += &format!("\n{line}"));
                say(text);
            }
            Ok(_) => {}
            Err(error) => {
                let mut text = format!("{input}: {error}");
                if let Error::Strict(found) = error {
                    print_diagnostics(found, |line| text += &format!("\n{line}"));
                }
                complain(text);
            }
        }
    }
}

/// Finds files whose extension belongs to a wanted format.
pub(crate) fn find_documents(
    directory: &Path,
    recursive: bool,
    is_wanted: &dyn Fn(Format) -> bool,
    out: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        // The entry's own type does not follow links, so cycles are avoided.
        if entry.file_type()?.is_dir() {
            if recursive {
                find_documents(&path, recursive, is_wanted, out)?;
            }
            continue;
        }
        let format = Format::from_path(&path);
        // Word's lock files look like documents.
        let is_lock = entry.file_name().to_string_lossy().starts_with("~$");
        if !is_lock && format.is_some_and(is_wanted) {
            out.push(path);
        }
    }
    Ok(())
}
