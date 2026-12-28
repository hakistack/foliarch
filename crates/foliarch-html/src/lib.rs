//! Lays out HTML with CSS on pages and writes them as PDF, without a browser.
//!
//! ```no_run
//! use foliarch_html::{FontLibrary, Html, Limits, Page};
//!
//! # fn main() -> foliarch_html::Result<()> {
//! let fonts = FontLibrary::new(true, &[""; 0])?;
//! let pdf = Html::new("<h1>Invoice 42</h1><p>Thank you.</p>")
//!     .page(Page::a4())
//!     .pdf(&fonts, &Limits::default())?;
//! std::fs::write("invoice.pdf", pdf.bytes)?;
//! # Ok(())
//! # }
//! ```

mod assets;
mod boxes;
mod counters;
mod css;
mod dom;
mod fonts;
mod layout;
mod legacy;
mod line;
mod pages;
mod paint;
mod reading;
mod render;
mod rows;
mod sheets;
mod table;
mod text;
mod watch;

use std::collections::HashMap;

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use foliarch_core::word::Metadata;
use foliarch_layout::{Destination, FontSet, PageSink};

pub use assets::{Loader, Sources};
pub use foliarch_core::{Diagnostic, Diagnostics, Error, Limits, Result};
pub use foliarch_layout::{FontLibrary, Layout};
pub use foliarch_pdf::document::{Archive, Page, Pdf, Standards};
pub use watch::Stop;

use sheets::PageBox;
use watch::Watch;

/// Pixels of style sheets in a point.
const PIXELS: f32 = 96.0 / 72.0;

/// Stack for a layout. Elements can be 256 deep inside of each other, and each one needs
/// several calls. Threads of the caller usually have 2 MB, and a stack that overflows would
/// end the process.
const STACK: usize = 128 << 20;

/// Runs something on a thread with a stack that is large enough.
fn with_stack<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("foliarch-html".into());
        match thread.stack_size(STACK).spawn_scoped(scope, work)?.join() {
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

/// Pages of a size as style sheets write it, such as `A4`, `letter landscape` or
/// `80mm 200mm`, with the margins of one centimetre that documents have without a rule
/// `@page`. `None` if it is no size.
pub fn page(size: &str) -> Option<Page> {
    let usual = Page::letter().size().map(|side| side * PIXELS);
    let [width, height] = sheets::page_size(size, usual).ok()?;
    Some(Page::new(width / PIXELS, height / PIXELS).margins(28.35, 28.35))
}

/// A document in HTML.
#[derive(Clone, Debug)]
pub struct Html {
    text: String,
    sources: Sources,
    page: Page,
    standards: Standards,
    stop: Stop,
}

impl Html {
    /// A document on pages in Letter format with margins of one centimetre, unless its style
    /// sheets have a rule `@page`.
    pub fn new(html: impl Into<String>) -> Self {
        Self {
            text: html.into(),
            sources: Sources::new(),
            page: Page::letter().margins(28.35, 28.35),
            standards: Standards::new(),
            stop: Stop::new(),
        }
    }

    /// A document from a file, whose encoding is found as browsers do: by its first bytes, by
    /// what it says about itself, or else as Windows-1252. Valid UTF-8 is always taken for that.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let named = || {
            let start =
                String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
            let (_, rest) = start.split_once("charset")?;
            let name = rest
                .trim_start()
                .strip_prefix('=')?
                .trim_start_matches(['"', '\'', ' ']);
            let end = name
                .find(['"', '\'', ' ', ';', '>', '/'])
                .unwrap_or(name.len());
            Encoding::for_label(&name.as_bytes()[..end])
        };
        let encoding = match std::str::from_utf8(bytes) {
            Ok(_) => UTF_8,
            Err(_) => named().filter(|own| *own != UTF_8).unwrap_or(WINDOWS_1252),
        };
        // Marks at the start win over the encoding.
        Self::new(encoding.decode(bytes).0)
    }

    /// Sets where images, fonts and style sheets come from.
    #[must_use]
    pub fn sources(mut self, sources: Sources) -> Self {
        self.sources = sources;
        self
    }

    /// Sets size and margins of the pages. A rule `@page` in a style sheet wins over them.
    #[must_use]
    pub fn page(mut self, page: Page) -> Self {
        self.page = page;
        self
    }

    /// Sets the standards that the PDF file follows, such as PDF/A. [`Html::pdf`] fails if the
    /// document cannot follow them.
    #[must_use]
    pub fn standards(mut self, standards: Standards) -> Self {
        self.standards = standards;
        self
    }

    /// Lets another thread end the work on the document.
    #[must_use]
    pub fn stop(mut self, stop: Stop) -> Self {
        self.stop = stop;
        self
    }

    /// Divides the document into pages.
    ///
    /// The diagnostics tell what looks different from what the document asks for.
    ///
    /// # Errors
    ///
    /// Fails if the document exceeds one of the limits, no font can be used, or somebody stopped the
    /// work.
    pub fn layout<'l>(
        &self,
        fonts: &'l FontLibrary,
        limits: &Limits,
    ) -> Result<(Layout<'l>, Metadata, Diagnostics)> {
        with_stack(|| self.layout_to(fonts, limits, None))
    }

    /// Divides the document into pages and gives them to the sink, if there is one.
    fn layout_to<'l>(
        &self,
        fonts: &'l FontLibrary,
        limits: &Limits,
        sink: Option<&mut dyn PageSink>,
    ) -> Result<(Layout<'l>, Metadata, Diagnostics)> {
        let mut kept = Kept(Vec::new());
        let sink = sink.unwrap_or(&mut kept);
        let watch = Watch::new(limits, &self.stop);
        let (mut layout, metadata, diagnostics) =
            render::render(self, fonts, limits, &watch, sink)?;
        layout.pages = kept.0;
        Ok((layout, metadata, diagnostics))
    }

    /// Writes the document as a PDF file. See [`Html::layout`].
    ///
    /// # Errors
    ///
    /// Fails as [`Html::layout`] does, and if the document cannot follow the standards.
    pub fn pdf(&self, fonts: &FontLibrary, limits: &Limits) -> Result<Pdf> {
        with_stack(|| {
            foliarch_pdf::write_pdf(self.standards, limits, |sink| {
                self.layout_to(fonts, limits, sink)
            })
        })
    }

    /// Returns the text of the document, with one line for each block and tabs between cells.
    /// Text that style sheets hide is absent.
    ///
    /// # Errors
    ///
    /// Fails if the document exceeds one of the limits or somebody stopped the work.
    pub fn text(&self, fonts: &FontLibrary, limits: &Limits) -> Result<(String, Diagnostics)> {
        with_stack(|| {
            let watch = Watch::new(limits, &self.stop);
            let area = self.page_box().area();
            text::text(&self.text, &self.sources, area, fonts, limits, &watch)
        })
    }

    fn page_box(&self) -> PageBox {
        let [vertical, horizontal] = self.page.margin_sizes().map(|side| side * PIXELS);
        PageBox {
            size: self.page.size().map(|side| side * PIXELS),
            margins: [vertical, horizontal, vertical, horizontal],
        }
    }
}

/// Pages that stay in memory.
struct Kept(Vec<foliarch_layout::Page>);

impl PageSink for Kept {
    fn page(&mut self, page: foliarch_layout::Page, _: &FontSet, _: &HashMap<String, Destination>) {
        self.0.push(page);
    }

    fn restart(&mut self) {
        self.0.clear();
    }
}
