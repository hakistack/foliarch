use std::borrow::Cow;
use std::io::{Read, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use foliarch_core::calendar::Moment;
use foliarch_core::scan::{PagePicture, Reading, Scan, ScanPage};
use foliarch_core::sheet::{Surroundings, Workbook};
use foliarch_core::slide::Presentation;
use foliarch_core::word::{Metadata, WordDocument};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result};
use foliarch_layout::{
    FontLibrary, Layout, layout_presentation, layout_scan, layout_word, layout_word_to,
    layout_workbook, layout_workbook_to, presentation_text, read_structure, scan_html, scan_text,
    slides_language, structure::Structure, word_text, workbook_text,
};
use foliarch_ocr::Reader;
use foliarch_pdf::{Standards, document::Pdf};

use crate::Format;

/// Configures an [`Engine`].
#[derive(Clone, Debug)]
pub struct EngineBuilder {
    limits: Limits,
    system_fonts: bool,
    font_directories: Vec<PathBuf>,
    reading_models: Option<PathBuf>,
    reading_threads: Option<NonZeroUsize>,
}

impl EngineBuilder {
    /// Resource limits for every document.
    #[must_use]
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Whether to use the fonts of the operating system; on by default. Turn
    /// it off and add directories for the same result on every machine.
    #[must_use]
    pub fn system_fonts(mut self, enabled: bool) -> Self {
        self.system_fonts = enabled;
        self
    }

    /// Adds a directory with fonts, which is searched recursively.
    #[must_use]
    pub fn font_directory(mut self, path: impl Into<PathBuf>) -> Self {
        self.font_directories.push(path.into());
        self
    }

    /// Directory with the models that read text in pictures, as
    /// `tools/ocr_models.py` writes them. Without it, the text of pictures and of
    /// scanned pages stays unread, which is reported.
    #[must_use]
    pub fn reading_models(mut self, path: impl Into<PathBuf>) -> Self {
        self.reading_models = Some(path.into());
        self
    }

    /// Threads that read pictures, for all conversions together; by default as
    /// many as there are processors.
    #[must_use]
    pub fn reading_threads(mut self, threads: NonZeroUsize) -> Self {
        self.reading_threads = Some(threads);
        self
    }

    /// Creates the engine. Fonts are listed and models are loaded when a
    /// conversion first needs them.
    pub fn build(self) -> Engine {
        Engine {
            config: self,
            fonts: OnceLock::new(),
            reader: OnceLock::new(),
            loading: Mutex::new(()),
        }
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// Converts documents. One engine can serve many threads at once and shares
/// loaded fonts between them.
pub struct Engine {
    config: EngineBuilder,
    fonts: OnceLock<FontLibrary>,
    reader: OnceLock<Reader>,
    /// Held while the models are loaded.
    loading: Mutex<()>,
}

/// What to convert to, and how.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ConvertOptions {
    /// Output format.
    pub to: Format,
    /// Format of the input if its content does not show it, which is so for
    /// CSV and TSV. [`Engine::convert_file`] takes it from the name of the file
    /// without this option.
    pub from: Option<Format>,
    /// Fail with [`Error::Strict`] instead of producing output that differs
    /// from the source in any way the engine knows of.
    pub strict: bool,
    /// Whether [`Engine::convert_file`] may replace an existing file.
    pub overwrite: bool,
    /// Apply tracked changes instead of showing them. Plain text always has
    /// them applied.
    pub accept_changes: bool,
    /// Name of the input without its folder, which headers of workbooks and
    /// tables can show. [`Engine::convert_file`] knows it without this option.
    pub file_name: Option<String>,
    /// Folder of the input with a separator at the end, such as `C:\Reports\`,
    /// which headers of workbooks can show. The engine never finds it out on
    /// its own, so that a document cannot reveal where it is converted.
    pub folder: Option<String>,
    /// Date and time that headers and conditions of workbooks and fields of slides
    /// take for the present. The engine never reads the clock, so that the same input
    /// always gives the same output.
    pub now: Option<Moment>,
    /// Folder with the images, fonts and style sheets that an HTML document can use.
    /// Without it, the document has only what it brings itself, and what is missing is
    /// reported.
    pub assets: Option<PathBuf>,
    /// Standards that a PDF file follows, such as PDF/A; none by default. A document that
    /// cannot follow them is an error. The file has the date [`now`](Self::now) if they have
    /// none. Text output ignores them.
    pub standards: Standards,
    /// Title in the properties of a PDF file instead of that of the document.
    pub title: Option<String>,
    /// Language tag in the properties of a PDF file, such as `es-PR`, instead of that of the
    /// document.
    pub language: Option<String>,
}

impl ConvertOptions {
    /// Best-effort conversion that does not replace existing files.
    pub fn new(to: Format) -> Self {
        Self {
            to,
            from: None,
            strict: false,
            overwrite: false,
            accept_changes: false,
            file_name: None,
            folder: None,
            now: None,
            assets: None,
            standards: Standards::new(),
            title: None,
            language: None,
        }
    }

    /// Sets [`from`](Self::from).
    #[must_use]
    pub fn from(mut self, format: Format) -> Self {
        self.from = Some(format);
        self
    }

    /// Sets [`strict`](Self::strict).
    #[must_use]
    pub fn strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    /// Sets [`overwrite`](Self::overwrite).
    #[must_use]
    pub fn overwrite(mut self, overwrite: bool) -> Self {
        self.overwrite = overwrite;
        self
    }

    /// Sets [`accept_changes`](Self::accept_changes).
    #[must_use]
    pub fn accept_changes(mut self, accept: bool) -> Self {
        self.accept_changes = accept;
        self
    }

    /// Sets [`file_name`](Self::file_name).
    #[must_use]
    pub fn file_name(mut self, name: impl Into<String>) -> Self {
        self.file_name = Some(name.into());
        self
    }

    /// Sets [`folder`](Self::folder).
    #[must_use]
    pub fn folder(mut self, folder: impl Into<String>) -> Self {
        self.folder = Some(folder.into());
        self
    }

    /// Sets [`now`](Self::now).
    #[must_use]
    pub fn now(mut self, now: Moment) -> Self {
        self.now = Some(now);
        self
    }

    /// Sets [`assets`](Self::assets).
    #[must_use]
    pub fn assets(mut self, folder: impl Into<PathBuf>) -> Self {
        self.assets = Some(folder.into());
        self
    }

    /// Sets [`standards`](Self::standards).
    #[must_use]
    pub fn standards(mut self, standards: Standards) -> Self {
        self.standards = standards;
        self
    }

    /// Sets [`title`](Self::title).
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets [`language`](Self::language).
    #[must_use]
    pub fn language(mut self, tag: impl Into<String>) -> Self {
        self.language = Some(tag.into());
        self
    }

    /// Puts the title and the language into the properties of a document.
    fn describe(&self, metadata: &mut Metadata) {
        let own = [
            (&self.title, &mut metadata.title),
            (&self.language, &mut metadata.language),
        ];
        for (own, to) in own {
            if own.is_some() {
                to.clone_from(own);
            }
        }
    }

    /// The standards with a date, if there is one.
    fn dated_standards(&self) -> Standards {
        match self.now {
            Some(now) if !self.standards.has_date() => self.standards.date(now),
            _ => self.standards,
        }
    }

    fn surroundings(&self) -> Surroundings<'_> {
        Surroundings {
            file_name: self.file_name.as_deref(),
            folder: self.folder.as_deref(),
            now: self.now,
        }
    }
}

/// What a conversion did.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Report {
    /// Format found in the input.
    pub from: Format,
    /// Output format.
    pub to: Format,
    /// Size of the input.
    pub input_bytes: usize,
    /// Size of the output.
    pub output_bytes: usize,
    /// Pages, for paginated output.
    pub pages: Option<usize>,
    /// Time taken, without reading or writing files.
    pub duration: Duration,
    /// Known differences between input and output.
    pub diagnostics: Diagnostics,
    /// How well the text of pictures was read, if there was some to read.
    pub reading: Option<Reading>,
}

/// Facts about a document.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Inspection {
    /// Format.
    pub format: Format,
    /// Title, author and so on.
    pub metadata: Metadata,
    /// Pages, as laid out by this engine.
    pub pages: usize,
    /// Content that a conversion to PDF would drop or approximate.
    pub diagnostics: Diagnostics,
}

impl Engine {
    /// Starts configuring an engine.
    pub fn builder() -> EngineBuilder {
        EngineBuilder {
            limits: Limits::default(),
            system_fonts: true,
            font_directories: Vec::new(),
            reading_models: None,
            reading_threads: None,
        }
    }

    /// Resource limits of the engine.
    pub fn limits(&self) -> &Limits {
        &self.config.limits
    }

    fn fonts(&self) -> Result<&FontLibrary> {
        if let Some(fonts) = self.fonts.get() {
            return Ok(fonts);
        }
        let config = &self.config;
        let fonts = FontLibrary::new(config.system_fonts, &config.font_directories)?;
        // Another thread may have been faster; its fonts are the same.
        Ok(self.fonts.get_or_init(|| fonts))
    }

    fn reader(&self) -> Result<Option<&Reader>> {
        let Some(directory) = &self.config.reading_models else {
            return Ok(None);
        };
        if let Some(reader) = self.reader.get() {
            return Ok(Some(reader));
        }
        // Other threads wait while one loads the models.
        let _loading = self.loading.lock().unwrap_or_else(PoisonError::into_inner);
        if self.reader.get().is_none() {
            let threads = self.config.reading_threads;
            let threads = threads.or_else(|| std::thread::available_parallelism().ok());
            let reader = Reader::open(directory, threads.map_or(1, NonZeroUsize::get))?;
            let _ = self.reader.set(reader);
        }
        Ok(self.reader.get())
    }

    /// Converts a document in memory.
    ///
    /// # Errors
    ///
    /// Fails if the format is not known or cannot become the other one, the document is damaged, is
    /// encrypted or exceeds one of the limits, or strict mode refuses what would be lost.
    pub fn convert(&self, input: &[u8], options: &ConvertOptions) -> Result<(Vec<u8>, Report)> {
        let started = Instant::now();
        let from = Format::detect_or(input, options.from, self.limits())?;
        let to = options.to;
        if !Format::conversions().any(|c| c.from == from && c.to == to) {
            return Err(Error::UnsupportedConversion {
                from: from.to_string(),
                to: to.to_string(),
            });
        }
        let accept_changes = options.accept_changes || to == Format::Txt;
        let (mut doc, mut diagnostics) = self.import(input, from, accept_changes, options)?;
        let reading = match &doc {
            Document::Scan(scan) => scan.reading(),
            _ => None,
        };
        let standards = options.dated_standards();
        if to != Format::Pdf && doc.is_unread() {
            let message = "the document is a picture, and there are no models to read it";
            return Err(Error::Recognition(message.into()));
        }
        let (output, pages) = match to {
            Format::Txt => {
                let (text, found) = self.text(&doc)?;
                diagnostics.extend(found);
                (text.into_bytes(), None)
            }
            Format::Html if let Document::Scan(scan) = &mut doc => {
                options.describe(&mut scan.metadata);
                (scan_html(scan).into_bytes(), None)
            }
            _ if let Some(pages) = doc.finished_pages() => {
                if !standards.is_empty() {
                    let message = format!("a finished PDF file cannot be changed to {standards}");
                    return Err(Error::Export {
                        format: "pdf",
                        message,
                    });
                }
                if options.title.is_some() || options.language.is_some() {
                    diagnostics.report(
                        DiagnosticKind::Unsupported,
                        "pdf.properties",
                        "a finished PDF file keeps its title and language",
                    );
                }
                (input.to_vec(), Some(pages))
            }
            _ if let Document::Word(doc) = &mut doc => {
                options.describe(&mut doc.metadata);
                let pdf = self.write_word(doc, standards)?;
                diagnostics.extend(pdf.diagnostics);
                (pdf.bytes, Some(pdf.pages))
            }
            _ if let Document::Workbook(book) = &mut doc => {
                options.describe(&mut book.metadata);
                let is_read = standards.needs_structure();
                let (fonts, limits) = (self.fonts()?, self.limits());
                let pdf = foliarch_pdf::write_pdf(standards, limits, |sink| {
                    let (layout, found) = layout_workbook_to(book, fonts, limits, is_read, sink)?;
                    Ok((layout, book.metadata.clone(), found))
                })?;
                diagnostics.extend(pdf.diagnostics);
                (pdf.bytes, Some(pdf.pages))
            }
            _ => {
                if let Some(metadata) = doc.metadata_mut() {
                    options.describe(metadata);
                }
                let is_read = standards.needs_structure();
                if let Document::Presentation(show) = &mut doc
                    && is_read
                    && show.metadata.language.is_none()
                {
                    show.metadata.language = slides_language(&show.slides);
                }
                let (layout, metadata) = self.layout(&doc, is_read, &mut diagnostics)?;
                let mut metadata = metadata.into_owned();
                options.describe(&mut metadata);
                let pdf = foliarch_pdf::export_pdf(
                    &layout,
                    &metadata,
                    standards,
                    self.limits(),
                    &mut diagnostics,
                )?;
                (pdf, Some(layout.pages.len()))
            }
        };
        if options.strict && !diagnostics.is_empty() {
            return Err(Error::Strict(diagnostics));
        }
        let report = Report {
            from,
            to,
            input_bytes: input.len(),
            output_bytes: output.len(),
            pages,
            duration: started.elapsed(),
            diagnostics,
            reading,
        };
        Ok((output, report))
    }

    /// Converts a file. The output appears only when it is complete, so a
    /// failed conversion leaves an existing file as it was.
    ///
    /// # Errors
    ///
    /// Fails as [`Engine::convert`] does, and if a file cannot be read or written.
    pub fn convert_file(
        &self,
        input: impl AsRef<Path>,
        output: impl AsRef<Path>,
        options: &ConvertOptions,
    ) -> Result<Report> {
        let output = output.as_ref();
        if !options.overwrite && output.exists() {
            return Err(already_exists(output));
        }
        let input = input.as_ref();
        let mut options = options.clone();
        options.from = options.from.or_else(|| Format::from_path(input));
        if options.file_name.is_none() {
            let name = input.file_name();
            options.file_name = name.map(|name| name.to_string_lossy().into_owned());
        }
        let (bytes, report) = self.convert(&self.read(input)?, &options)?;
        write_atomically(output, &bytes, options.overwrite)?;
        Ok(report)
    }

    /// Reads a file, up to the input size limit.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read or is larger than the limit.
    pub fn read(&self, path: impl AsRef<Path>) -> Result<Vec<u8>> {
        let max = self.limits().max_input_bytes;
        let file = std::fs::File::open(path)?;
        let mut bytes = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max {
            return Err(Error::LimitExceeded {
                limit: "max_input_bytes",
                max,
            });
        }
        Ok(bytes)
    }

    /// Reads a document into its model, with its tracked changes.
    ///
    /// # Errors
    ///
    /// Fails if the input is no text document, is damaged or encrypted, or exceeds one of the limits.
    pub fn read_word(&self, input: &[u8]) -> Result<(WordDocument, Diagnostics)> {
        let from = Format::detect(input, self.limits())?;
        if from.is_word_ooxml() {
            return foliarch_ooxml::import_docx(input, self.limits(), false);
        }
        if from == Format::Doc {
            return foliarch_doc::import_doc(input, self.limits(), false);
        }
        if from.is_word_odf() {
            return foliarch_odf::import_odt(input, self.limits(), false);
        }
        if from == Format::Rtf {
            return foliarch_rtf::import_rtf(input, self.limits(), false);
        }
        Err(Error::UnsupportedConversion {
            from: from.to_string(),
            to: "a text document".into(),
        })
    }

    /// Reads a workbook or a table into the model of workbooks. Of the options,
    /// those about the input count.
    ///
    /// # Errors
    ///
    /// Fails if the input is no workbook or table, is damaged or encrypted, or exceeds one of the
    /// limits.
    pub fn read_workbook(
        &self,
        input: &[u8],
        options: &ConvertOptions,
    ) -> Result<(Workbook, Diagnostics)> {
        let from = Format::detect_or(input, options.from, self.limits())?;
        match self.import(input, from, false, options)? {
            (Document::Workbook(book), found) => Ok((*book, found)),
            _ => Err(Error::UnsupportedConversion {
                from: from.to_string(),
                to: "a workbook".into(),
            }),
        }
    }

    /// Reads a presentation into its model. Of the options, those about the
    /// input count.
    ///
    /// # Errors
    ///
    /// Fails if the input is no presentation, is damaged or encrypted, or exceeds one of the limits.
    pub fn read_presentation(
        &self,
        input: &[u8],
        options: &ConvertOptions,
    ) -> Result<(Presentation, Diagnostics)> {
        let from = Format::detect_or(input, options.from, self.limits())?;
        match self.import(input, from, false, options)? {
            (Document::Presentation(slides), found) => Ok((*slides, found)),
            _ => Err(Error::UnsupportedConversion {
                from: from.to_string(),
                to: "a presentation".into(),
            }),
        }
    }

    /// Reads the pages of a picture or a PDF file with the places of all words. Of
    /// the options, those about the input count.
    ///
    /// # Errors
    ///
    /// Fails if the input is no picture or PDF file, is damaged, exceeds one of the limits, or its
    /// text cannot be read.
    pub fn read_scan(&self, input: &[u8], options: &ConvertOptions) -> Result<(Scan, Diagnostics)> {
        let from = Format::detect_or(input, options.from, self.limits())?;
        match self.import(input, from, false, options)? {
            (Document::Scan(scan), found) => Ok((*scan, found)),
            _ => Err(Error::UnsupportedConversion {
                from: from.to_string(),
                to: "finished pages".into(),
            }),
        }
    }

    /// Writes a document as PDF, whether it was read or built in code.
    ///
    /// # Errors
    ///
    /// Fails if the document exceeds one of the limits or no font can be used.
    pub fn write_pdf(&self, doc: &WordDocument) -> Result<(Vec<u8>, Diagnostics)> {
        let pdf = self.write_pages(doc, Standards::new(), None)?;
        Ok((pdf.bytes, pdf.diagnostics))
    }

    /// Writes a document with the structure that the standards need.
    fn write_word(&self, doc: &mut WordDocument, standards: Standards) -> Result<Pdf> {
        if !standards.needs_structure() {
            return self.write_pages(doc, standards, None);
        }
        let (structure, found) = read_structure(doc, true, None);
        let mut pdf = self.write_pages(doc, standards, Some(structure.into()))?;
        pdf.diagnostics.extend(found);
        Ok(pdf)
    }

    fn write_pages(
        &self,
        doc: &WordDocument,
        standards: Standards,
        structure: Option<Arc<Structure>>,
    ) -> Result<Pdf> {
        let (fonts, limits) = (self.fonts()?, self.limits());
        foliarch_pdf::write_pdf(standards, limits, |sink| {
            let (mut layout, found) = layout_word_to(doc, fonts, limits, None, sink)?;
            layout.structure = structure.clone();
            Ok((layout, doc.metadata.clone(), found))
        })
    }

    /// Makes a PDF file of a document that is described in code, with the fonts and
    /// limits of the engine.
    ///
    /// # Errors
    ///
    /// Fails if the document is wrong, exceeds one of the limits or cannot follow the standards.
    pub fn write_document(&self, document: &foliarch_pdf::document::Document) -> Result<Pdf> {
        document.pdf(self.fonts()?, self.limits())
    }

    /// Makes a PDF file of a document in HTML, which can be one that a template filled, with
    /// the fonts and limits of the engine.
    ///
    /// # Errors
    ///
    /// Fails if the document exceeds one of the limits or cannot follow the standards.
    #[cfg(feature = "html")]
    pub fn write_html(&self, html: &foliarch_html::Html) -> Result<Pdf> {
        html.pdf(self.fonts()?, self.limits())
    }

    /// Draws a page of a PDF file, counted from 0, and returns a PNG file. Large pages
    /// get fewer dots per inch if they would exceed `max_image_pixels`.
    ///
    /// # Errors
    ///
    /// Fails if the file is damaged or does not have the page.
    pub fn draw_page(&self, pdf: &[u8], page: usize, dots_per_inch: f32) -> Result<Vec<u8>> {
        foliarch_scan::draw_page(pdf, page, dots_per_inch, self.limits())
    }

    /// Reports format, metadata and page count of a document, and what a
    /// conversion to PDF with these options would lose.
    ///
    /// # Errors
    ///
    /// Fails if the format is not known, or the document is damaged, is encrypted or exceeds one of the
    /// limits.
    pub fn inspect(&self, input: &[u8], options: &ConvertOptions) -> Result<Inspection> {
        let format = Format::detect_or(input, options.from, self.limits())?;
        let accept_changes = options.accept_changes;
        let (doc, mut diagnostics) = self.import(input, format, accept_changes, options)?;
        let (layout, metadata) = self.layout(&doc, false, &mut diagnostics)?;
        Ok(Inspection {
            format,
            pages: layout.pages.len(),
            metadata: metadata.into_owned(),
            diagnostics,
        })
    }

    fn import(
        &self,
        input: &[u8],
        from: Format,
        accept_changes: bool,
        options: &ConvertOptions,
    ) -> Result<(Document, Diagnostics)> {
        let limits = self.limits();
        let around = &options.surroundings();
        #[cfg(feature = "html")]
        if from == Format::Html {
            let mut html = foliarch_html::Html::from_bytes(input);
            html = html.standards(options.dated_standards());
            if let Some(assets) = &options.assets {
                html = html.sources(foliarch_html::Sources::new().folder(assets));
            }
            return Ok((Document::Html(html), Diagnostics::default()));
        }
        if from.is_word_ooxml() {
            let (doc, found) = foliarch_ooxml::import_docx(input, limits, accept_changes)?;
            Ok((Document::Word(Box::new(doc)), found))
        } else if from == Format::Doc {
            let (doc, found) = foliarch_doc::import_doc(input, limits, accept_changes)?;
            Ok((Document::Word(Box::new(doc)), found))
        } else if from.is_word_odf() {
            let (doc, found) = foliarch_odf::import_odt(input, limits, accept_changes)?;
            Ok((Document::Word(Box::new(doc)), found))
        } else if from == Format::Rtf {
            let (doc, found) = foliarch_rtf::import_rtf(input, limits, accept_changes)?;
            Ok((Document::Word(Box::new(doc)), found))
        } else if from.is_sheet_ooxml() {
            let (book, found) = foliarch_ooxml::import_xlsx(input, around, limits)?;
            Ok((Document::Workbook(Box::new(book)), found))
        } else if from == Format::Xls {
            let (book, found) = foliarch_xls::import_xls(input, around, limits)?;
            Ok((Document::Workbook(Box::new(book)), found))
        } else if from.is_sheet_odf() {
            let (book, found) = foliarch_odf::import_ods(input, around, limits)?;
            Ok((Document::Workbook(Box::new(book)), found))
        } else if from.is_slide_ooxml() {
            let (slides, found) = foliarch_ooxml::import_pptx(input, around.now, limits)?;
            Ok((Document::Presentation(Box::new(slides)), found))
        } else if from == Format::Ppt {
            let (slides, found) = foliarch_ppt::import_ppt(input, around.now, limits)?;
            Ok((Document::Presentation(Box::new(slides)), found))
        } else if from.is_slide_odf() {
            let (slides, found) = foliarch_odf::import_odp(input, around, limits)?;
            Ok((Document::Presentation(Box::new(slides)), found))
        } else if from.is_table() {
            let separator = (from == Format::Tsv).then_some('\t');
            let name = around.file_name;
            let (book, found) = foliarch_csv::import_csv(input, separator, name, limits)?;
            Ok((Document::Workbook(Box::new(book)), found))
        } else if from == Format::Pdf || from.is_picture() {
            let reader = self.reader()?;
            let scan = match from {
                Format::Pdf => foliarch_scan::import_pdf(input, reader, limits)?,
                _ => foliarch_scan::import_picture(input, reader, limits)?,
            };
            let mut found = Diagnostics::default();
            for _ in scan.pages.iter().filter(|page| page.is_unread) {
                found.report(
                    DiagnosticKind::Unsupported,
                    "scan.unread",
                    "the text of a page is only in its picture, and there are no models to read it",
                );
            }
            Ok((Document::Scan(Box::new(scan)), found))
        } else {
            Err(Error::UnsupportedConversion {
                from: from.to_string(),
                to: "pages".into(),
            })
        }
    }

    fn layout<'d>(
        &self,
        doc: &'d Document,
        is_read: bool,
        diagnostics: &mut Diagnostics,
    ) -> Result<(Layout<'_>, Cow<'d, Metadata>)> {
        let (fonts, limits) = (self.fonts()?, self.limits());
        let ((layout, found), metadata) = match doc {
            Document::Word(doc) => (layout_word(doc, fonts, limits)?, &doc.metadata),
            Document::Workbook(book) => (
                layout_workbook(book, fonts, limits, is_read)?,
                &book.metadata,
            ),
            Document::Presentation(slides) => (
                layout_presentation(slides, fonts, limits, is_read)?,
                &slides.metadata,
            ),
            Document::Scan(scan) => (layout_scan(scan, fonts)?, &scan.metadata),
            #[cfg(feature = "html")]
            Document::Html(html) => {
                let (layout, metadata, found) = html.layout(fonts, limits)?;
                diagnostics.extend(found);
                return Ok((layout, Cow::Owned(metadata)));
            }
        };
        diagnostics.extend(found);
        Ok((layout, Cow::Borrowed(metadata)))
    }

    fn text(&self, doc: &Document) -> Result<(String, Diagnostics)> {
        let text = match doc {
            Document::Word(doc) => word_text(doc),
            Document::Workbook(book) => workbook_text(book, self.limits())?,
            Document::Presentation(slides) => presentation_text(slides),
            Document::Scan(scan) => scan_text(scan),
            #[cfg(feature = "html")]
            Document::Html(html) => return html.text(self.fonts()?, self.limits()),
        };
        Ok((text, Diagnostics::default()))
    }
}

/// A document in the model of its kind.
enum Document {
    Word(Box<WordDocument>),
    Workbook(Box<Workbook>),
    Presentation(Box<Presentation>),
    Scan(Box<Scan>),
    #[cfg(feature = "html")]
    Html(foliarch_html::Html),
}

impl Document {
    /// The metadata, if they are known before the pages are.
    fn metadata_mut(&mut self) -> Option<&mut Metadata> {
        Some(match self {
            Self::Word(doc) => &mut doc.metadata,
            Self::Workbook(book) => &mut book.metadata,
            Self::Presentation(show) => &mut show.metadata,
            Self::Scan(scan) => &mut scan.metadata,
            #[cfg(feature = "html")]
            Self::Html(_) => return None,
        })
    }

    /// Whether all text is in pictures that nobody read.
    fn is_unread(&self) -> bool {
        let is_unread = |page: &ScanPage| page.is_unread && page.lines.is_empty();
        matches!(self, Self::Scan(scan) if scan.pages.iter().all(is_unread))
    }

    /// Pages of a PDF file that need no text besides their own.
    fn finished_pages(&self) -> Option<usize> {
        let Self::Scan(scan) = self else { return None };
        let is_finished = |page: &ScanPage| match page.picture {
            PagePicture::Pdf { has_text, .. } => has_text || page.is_unread,
            PagePicture::File(..) => false,
        };
        scan.pages
            .iter()
            .all(is_finished)
            .then_some(scan.pages.len())
    }
}

fn already_exists(path: &Path) -> Error {
    let message = format!("{} already exists", path.display());
    std::io::Error::new(std::io::ErrorKind::AlreadyExists, message).into()
}

/// Writes a file that appears only when it is complete. Without `overwrite`, an
/// existing one stays and this fails. With it, the new content is where a symbolic link leads
/// to, and on Unix the file keeps its permissions.
///
/// # Errors
///
/// Fails if the file cannot be written, or if it exists and `overwrite` is not set.
pub fn write_atomically(path: &Path, bytes: &[u8], overwrite: bool) -> Result<()> {
    let old = overwrite.then(|| path.canonicalize().ok()).flatten();
    let path = old.as_deref().unwrap_or(path);
    let directory = match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    };
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Like any new file; the process's umask still applies.
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut file = builder.prefix(".foliarch-").tempfile_in(directory)?;
    file.write_all(bytes)?;
    #[cfg(unix)]
    if let Some(old) = &old {
        file.as_file()
            .set_permissions(std::fs::metadata(old)?.permissions())?;
    }
    file.as_file().sync_all()?;
    let persisted = match overwrite {
        true => file.persist(path),
        false => file.persist_noclobber(path),
    };
    match persisted {
        Ok(_) => Ok(()),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Err(already_exists(path)),
        Err(e) => Err(e.error.into()),
    }
}
