//! PDF documents described in code, without a browser and without files of an
//! office suite.
//!
//! A [`Document`] has content one below the other: [`Text`], [`Table`], [`Row`]
//! with parts side by side, [`Panel`], [`List`], [`Image`], [`Chart`], [`Code`],
//! [`Line`] and [`Contents`]. They can be inside of each other. The engine that also lays
//! out the documents of Foliarch divides them into pages.
//!
//! ```no_run
//! use foliarch_pdf::document::{Column, FontLibrary, Limits, Document, Span, Table, Text};
//!
//! let invoice = Document::new()
//!     .title("Invoice 42")
//!     .footer(Text::new("Page ").span(Span::page_number()).center())
//!     .with(Text::new("Invoice 42").heading(1))
//!     .with(
//!         Table::new([Column::fill(), Column::fixed(80.0).right()])
//!             .header(["Item", "Price"])
//!             .row(["Paper", "$4.00"]),
//!     );
//!
//! // Looking for the installed fonts takes a moment, so keep them for the
//! // next document.
//! let fonts = FontLibrary::new(true, &[""; 0])?;
//! let pdf = invoice.pdf(&fonts, &Limits::default())?;
//! std::fs::write("invoice.pdf", &pdf.bytes)?;
//! for problem in &pdf.diagnostics {
//!     eprintln!("{}: {}", problem.code, problem.message);
//! }
//! # Ok::<(), foliarch_pdf::document::Error>(())
//! ```
//!
//! All lengths are in points, of which an inch has 72. The same document gives
//! the same bytes with the same fonts.

mod build;
mod chart;
mod code;
mod element;
mod table;
mod text;

use foliarch_core::DiagnosticKind;
use foliarch_core::word::{Metadata, PageGeometry};

pub use chart::{Chart, Side};
pub use code::{Code, Correction};
pub use element::{Contents, Element, Image, Layer, Line, List, Panel, Row};
pub use foliarch_core::word::Rgb;
pub use foliarch_core::{Diagnostic, Diagnostics, Error, Limits, Result};
use foliarch_layout::Item;
pub use foliarch_layout::{FontLibrary, Layout};
pub use table::{Cell, Column, Table};
pub use text::{Span, Style, Text};

use build::{Heading, build, length};

/// The page number of a heading can change the table of contents, which can
/// move the heading. After this many attempts the last one counts.
const MAX_ATTEMPTS: usize = 5;

/// A finished PDF file.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Pdf {
    /// Its content.
    pub bytes: Vec<u8>,
    /// Number of its pages.
    pub pages: usize,
    /// What looks different from what was asked for.
    pub diagnostics: Diagnostics,
}

/// Size and margins of the pages, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    width: f32,
    height: f32,
    /// Above and below, and at the sides.
    margins: [f32; 2],
}

impl Page {
    /// Pages of a size in points, with margins of 54 points.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            margins: [54.0; 2],
        }
    }

    /// US Letter: 8.5 by 11 inches.
    pub fn letter() -> Self {
        Self::new(612.0, 792.0)
    }

    /// A4: 210 by 297 millimetres.
    pub fn a4() -> Self {
        Self::new(595.3, 841.9)
    }

    /// Exchanges width and height.
    #[must_use]
    pub fn landscape(mut self) -> Self {
        std::mem::swap(&mut self.width, &mut self.height);
        self
    }

    /// Margins above and below, and at the sides. The header and the footer
    /// are in the outer half of the first, and move the content if they need
    /// more.
    #[must_use]
    pub fn margins(mut self, vertical: f32, horizontal: f32) -> Self {
        self.margins = [vertical, horizontal];
        self
    }

    fn geometry(&self) -> PageGeometry {
        let [vertical, horizontal] = self.margins.map(length);
        PageGeometry {
            width: length(self.width),
            height: length(self.height),
            top: vertical,
            bottom: vertical,
            left: horizontal,
            right: horizontal,
            header: length(self.margins[0] / 2.0),
            footer: length(self.margins[0] / 2.0),
            ..PageGeometry::default()
        }
    }
}

/// A document.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    title: Option<String>,
    author: Option<String>,
    language: Option<String>,
    page: Page,
    style: Style,
    /// Those of the levels from 1; the last one is also for deeper ones.
    headings: Vec<Style>,
    gap: f32,
    header: Option<Panel>,
    footer: Option<Panel>,
    /// Those of the first page, if they are others.
    first: [Option<Panel>; 2],
    behind: Option<Layer>,
    in_front: Option<Layer>,
    content: Vec<Element>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    /// An empty document on US Letter, in Arial with 10 points.
    pub fn new() -> Self {
        let heading = |size| Style::new().size(size).bold();
        Self {
            title: None,
            author: None,
            language: None,
            page: Page::letter(),
            style: Style::new().font("Arial").size(10.0),
            headings: [20.0, 15.0, 12.0, 10.0].map(heading).into(),
            gap: 8.0,
            header: None,
            footer: None,
            first: [None, None],
            behind: None,
            in_front: None,
            content: Vec::new(),
        }
    }

    /// Title in the properties of the PDF.
    #[must_use]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Author in the properties of the PDF.
    #[must_use]
    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.author = Some(author.into());
        self
    }

    /// Language of the text as a tag, such as `es` or `en-US`.
    #[must_use]
    pub fn language(mut self, tag: impl Into<String>) -> Self {
        self.language = Some(tag.into());
        self
    }

    /// Size and margins of the pages.
    #[must_use]
    pub fn page(mut self, page: Page) -> Self {
        self.page = page;
        self
    }

    /// Formatting of all text that sets nothing else. What `style` leaves out
    /// stays as it is.
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style.run.overlay(&style.run);
        self
    }

    /// Formatting of the headings of a level from 1 to 4. Deeper ones look like
    /// those of level 4. What `style` leaves out stays as it is.
    #[must_use]
    pub fn heading_style(mut self, level: u8, style: Style) -> Self {
        let last = self.headings.len() - 1;
        let index = usize::from(level.saturating_sub(1)).min(last);
        self.headings[index].run.overlay(&style.run);
        self
    }

    /// Space between elements in points, 8 by default. Headings have twice as
    /// much above.
    #[must_use]
    pub fn gap(mut self, points: f32) -> Self {
        self.gap = points;
        self
    }

    /// Content at the top of every page.
    #[must_use]
    pub fn header(mut self, content: impl Into<Panel>) -> Self {
        self.header = Some(content.into());
        self
    }

    /// Content at the bottom of every page.
    #[must_use]
    pub fn footer(mut self, content: impl Into<Panel>) -> Self {
        self.footer = Some(content.into());
        self
    }

    /// Content at the top of the first page instead of [`Document::header`]. With
    /// `Panel::new()` it has none.
    #[must_use]
    pub fn first_header(mut self, content: impl Into<Panel>) -> Self {
        self.first[0] = Some(content.into());
        self
    }

    /// Content at the bottom of the first page instead of [`Document::footer`].
    #[must_use]
    pub fn first_footer(mut self, content: impl Into<Panel>) -> Self {
        self.first[1] = Some(content.into());
        self
    }

    /// Content behind that of every page, such as a watermark or a letterhead.
    #[must_use]
    pub fn behind(mut self, layer: impl Into<Layer>) -> Self {
        self.behind = Some(layer.into());
        self
    }

    /// Content in front of that of every page, such as a stamp.
    #[must_use]
    pub fn in_front(mut self, layer: impl Into<Layer>) -> Self {
        self.in_front = Some(layer.into());
        self
    }

    /// Adds content at the end.
    #[must_use]
    pub fn with(mut self, element: impl Into<Element>) -> Self {
        self.content.push(element.into());
        self
    }

    /// Adds content at the end.
    #[must_use]
    pub fn with_all<T: Into<Element>>(mut self, elements: impl IntoIterator<Item = T>) -> Self {
        self.content.extend(elements.into_iter().map(Into::into));
        self
    }

    /// Divides the document into pages.
    ///
    /// Content without room, a row of a table with the wrong number of cells
    /// and a link without its anchor are errors. The diagnostics tell what
    /// looks different from what was asked for, such as text in another font.
    pub fn layout<'l>(
        &self,
        fonts: &'l FontLibrary,
        limits: &Limits,
    ) -> Result<(Layout<'l>, Diagnostics)> {
        let mut known = Vec::new();
        let mut built = build(self, &known)?;
        if built.shows_pages {
            known = built.headings;
            built = build(self, &known)?;
        }
        let mut attempts = 1;
        let (layout, mut diagnostics) = loop {
            let (layout, mut diagnostics) =
                foliarch_layout::layout_word(&built.doc, fonts, limits)?;
            if !built.shows_pages {
                break (layout, diagnostics);
            }
            for (index, heading) in built.headings.iter_mut().enumerate() {
                let place = layout.bookmarks.get(&Heading::bookmark(index));
                heading.page = place.map_or(0, |place| place.page + 1);
            }
            if built.headings == known {
                break (layout, diagnostics);
            }
            if attempts == MAX_ATTEMPTS {
                diagnostics.report(
                    DiagnosticKind::Approximated,
                    "document.contents",
                    "page numbers in the table of contents move the headings they stand for",
                );
                break (layout, diagnostics);
            }
            known = built.headings;
            built = build(self, &known)?;
            attempts += 1;
        };
        let is_below = |page: &foliarch_layout::Page, item: &Item| match item {
            Item::Text(run) => run.y > page.height.0 as f32,
            Item::Image(area, _) => area.y + area.height > page.height.0 as f32,
            _ => false,
        };
        for page in &layout.pages {
            if page.items.iter().any(|item| is_below(page, item)) {
                diagnostics.report(
                    DiagnosticKind::Unsupported,
                    "document.overflow",
                    "content that cannot be divided is higher than its page and was cut off",
                );
            }
        }
        Ok((layout, diagnostics))
    }

    fn metadata(&self) -> Metadata {
        Metadata {
            title: self.title.clone(),
            author: self.author.clone(),
            language: self.language.clone(),
            ..Metadata::default()
        }
    }

    /// Writes the document as a PDF file. See [`Document::layout`].
    pub fn pdf(&self, fonts: &FontLibrary, limits: &Limits) -> Result<Pdf> {
        let (layout, mut diagnostics) = self.layout(fonts, limits)?;
        let bytes = crate::export_pdf(&layout, &self.metadata(), limits, &mut diagnostics)?;
        Ok(Pdf {
            bytes,
            pages: layout.pages.len(),
            diagnostics,
        })
    }
}
