//! PDF documents described in code, without a browser and without files of an
//! office suite.
//!
//! A [`Document`] has content one below the other: [`Text`], [`Table`], [`Row`]
//! with parts side by side, [`Panel`], [`List`], [`Image`], [`Chart`], [`Code`],
//! [`Line`] and [`Contents`]. A [`Sheet`] of a workbook and a [`Slide`] of a presentation
//! are content as well. They can be inside of each other. The engine that also lays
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
mod figure;
mod insert;
mod table;
mod text;

use std::collections::HashMap;

use foliarch_core::DiagnosticKind;
use foliarch_core::word::{Metadata, PageGeometry};

pub use chart::{Chart, Side};
pub use code::{Code, Correction};
pub use element::{Contents, Element, Image, Layer, Line, List, Panel, Row, Shadow};
pub use figure::{Figure, Wrap};
pub use foliarch_core::sheet::Workbook;
pub use foliarch_core::slide::Presentation;
pub use foliarch_core::word::Rgb;
pub use foliarch_core::{Diagnostic, Diagnostics, Error, Limits, Result};
use foliarch_layout::{
    Destination, FontSet, Inserts, Item, PageSink, layout_word_to, read_structure,
};
pub use foliarch_layout::{FontLibrary, Layout};
pub use insert::{Sheet, Slide};
pub use table::{Cell, Column, Table};
pub use text::{Span, Style, Text};

pub use crate::standard::{Archive, Standards};
use build::{Drawings, Heading, Known, MAX_PAGE, Placed, build, length};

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
    is_continuous: bool,
}

impl Page {
    /// Pages of a size in points, with margins of 54 points.
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            margins: [54.0; 2],
            is_continuous: false,
        }
    }

    /// One page of this width in points that is as high as its content, such as a
    /// receipt. After 200 inches, the most that PDF viewers show, the content goes on
    /// on another page.
    pub fn continuous(width: f32) -> Self {
        Self {
            is_continuous: true,
            ..Self::new(width, MAX_PAGE)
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

    /// Exchanges width and height, unless the page is continuous.
    #[must_use]
    pub fn landscape(mut self) -> Self {
        if !self.is_continuous {
            std::mem::swap(&mut self.width, &mut self.height);
        }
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

    /// Width and height in points.
    pub fn size(&self) -> [f32; 2] {
        [self.width, self.height]
    }

    /// Margins above and below, and at the sides, in points.
    pub fn margin_sizes(&self) -> [f32; 2] {
        self.margins
    }

    /// Whether the page is as high as its content.
    pub fn is_continuous(&self) -> bool {
        self.is_continuous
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

/// What a document and its parts have in common.
macro_rules! pages {
    ($name:ident $($own:ident)?) => {
        impl $name {
            /// Size and margins of the pages.
            #[must_use]
            pub fn page(mut self, page: Page) -> Self {
                self.$($own.)?page = Some(page);
                self
            }

            /// Content at the top of every page.
            #[must_use]
            pub fn header(mut self, content: impl Into<Panel>) -> Self {
                self.$($own.)?header = Some(content.into());
                self
            }

            /// Content at the bottom of every page.
            #[must_use]
            pub fn footer(mut self, content: impl Into<Panel>) -> Self {
                self.$($own.)?footer = Some(content.into());
                self
            }

            /// Content at the top of the first page instead of [`Self::header`]. With
            /// `Panel::new()` it has none.
            #[must_use]
            pub fn first_header(mut self, content: impl Into<Panel>) -> Self {
                self.$($own.)?first[0] = Some(content.into());
                self
            }

            /// Content at the bottom of the first page instead of [`Self::footer`].
            #[must_use]
            pub fn first_footer(mut self, content: impl Into<Panel>) -> Self {
                self.$($own.)?first[1] = Some(content.into());
                self
            }

            /// Content behind that of every page, such as a watermark or a letterhead.
            #[must_use]
            pub fn behind(mut self, layer: impl Into<Layer>) -> Self {
                self.$($own.)?behind = Some(layer.into());
                self
            }

            /// Content in front of that of every page, such as a stamp.
            #[must_use]
            pub fn in_front(mut self, layer: impl Into<Layer>) -> Self {
                self.$($own.)?in_front = Some(layer.into());
                self
            }

            /// Adds content at the end.
            #[must_use]
            pub fn with(mut self, element: impl Into<Element>) -> Self {
                self.$($own.)?content.push(element.into());
                self
            }

            /// Adds content at the end.
            #[must_use]
            pub fn with_all<T: Into<Element>>(mut self, elements: impl IntoIterator<Item = T>) -> Self {
                self.$($own.)?content.extend(elements.into_iter().map(Into::into));
                self
            }
        }
    };
}

pages!(Document own);
pages!(Part);

/// Pages of a document with a size, margins, header or footer of their own. What a part
/// leaves out is as in the document.
///
/// ```
/// use foliarch_pdf::document::{Document, Page, Part};
///
/// let document = Document::new()
///     .page(Page::a4())
///     .with("Upright")
///     .part(Part::new().page(Page::a4().landscape()).with("A wide table"));
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    page: Option<Page>,
    header: Option<Panel>,
    footer: Option<Panel>,
    /// Those of the first page, if they are others.
    first: [Option<Panel>; 2],
    behind: Option<Layer>,
    in_front: Option<Layer>,
    first_number: Option<u32>,
    content: Vec<Element>,
}

impl Part {
    /// A part without content.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of its first page. Otherwise the numbers go on.
    #[must_use]
    pub fn number_from(mut self, first: u32) -> Self {
        self.first_number = Some(first);
        self
    }
}

/// A document.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    title: Option<String>,
    author: Option<String>,
    language: Option<String>,
    style: Style,
    /// Those of the levels from 1; the last one is also for deeper ones.
    headings: Vec<Style>,
    gap: f32,
    rtl: bool,
    shows_boxes: bool,
    standards: Standards,
    /// Its pages before the other parts.
    own: Part,
    parts: Vec<Part>,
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
            style: Style::new().font("Arial").size(10.0),
            headings: [20.0, 15.0, 12.0, 10.0].map(heading).into(),
            gap: 8.0,
            rtl: false,
            shows_boxes: false,
            standards: Standards::new(),
            own: Part::new(),
            parts: Vec::new(),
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

    /// Text, rows, tables and lists start at the right, as in Arabic and Hebrew. Letters
    /// of other scripts still go from left to right.
    #[must_use]
    pub fn right_to_left(mut self) -> Self {
        self.rtl = true;
        self
    }

    /// Draws a thin line around every box, part of a row and cell, to find out why
    /// something is where it is.
    #[must_use]
    pub fn show_boxes(mut self) -> Self {
        self.shows_boxes = true;
        self
    }

    /// Sets the standards that the PDF file follows, such as PDF/A. [`Document::pdf`] fails if
    /// the document cannot follow them.
    #[must_use]
    pub fn standards(mut self, standards: Standards) -> Self {
        self.standards = standards;
        self
    }

    /// Adds pages that start after those of the document and of the parts before.
    #[must_use]
    pub fn part(mut self, part: Part) -> Self {
        self.parts.push(part);
        self
    }

    /// Divides the document into pages.
    ///
    /// Content without room, a row of a table with the wrong number of cells
    /// and a link without its anchor are errors. The diagnostics tell what
    /// looks different from what was asked for, such as text in another font.
    ///
    /// # Errors
    ///
    /// Fails if content has no room, a row of a table has the wrong number of cells, a link has no
    /// anchor, or the document exceeds one of the limits.
    pub fn layout<'l>(
        &self,
        fonts: &'l FontLibrary,
        limits: &Limits,
    ) -> Result<(Layout<'l>, Diagnostics)> {
        self.layout_to(fonts, limits, None)
    }

    /// Divides the document into pages and gives them to the sink, if there is one, as far as
    /// they do not have to be together.
    fn layout_to<'l>(
        &self,
        fonts: &'l FontLibrary,
        limits: &Limits,
        sink: Option<&mut dyn PageSink>,
    ) -> Result<(Layout<'l>, Diagnostics)> {
        let mut known = Known::default();
        let mut drawings = Drawings::new(fonts, limits, !self.standards.is_empty());
        let is_read = self.standards.needs_structure();
        let mut inserts = Placed {
            all: Inserts::new(fonts, limits, self.language.clone(), is_read),
            slides: HashMap::new(),
            sheets: HashMap::new(),
        };
        let mut structure = None;
        let mut build = |known: &Known, inserts: &mut Placed<'l>| {
            let mut built = build(self, known, &mut drawings, inserts)?;
            if is_read {
                structure = Some(read_structure(&mut built.doc, false, Some(&inserts.all)));
            }
            Ok::<_, Error>(built)
        };
        let mut built = build(&known, &mut inserts)?;
        if built.shows_pages {
            known = built.known;
            built = build(&known, &mut inserts)?;
        }
        // Page numbers in the content and pages without an end need all pages at once.
        let is_known = |part: &Part| part.page.is_none_or(|page| !page.is_continuous);
        let is_final = !built.shows_pages && is_known(&self.own) && self.parts.iter().all(is_known);
        let mut checked = Checked {
            sink: sink.filter(|_| is_final),
            cut_off: 0,
        };
        let mut attempts = 1;
        let (layout, mut diagnostics) = loop {
            let given = checked.sink.is_some();
            let sink = given.then_some(&mut checked as &mut dyn PageSink);
            let (layout, mut diagnostics) =
                layout_word_to(&built.doc, fonts, limits, Some(&inserts.all), sink)?;
            let is_measured = built.measure(&layout.bookmarks);
            if !built.shows_pages && !is_measured {
                break (layout, diagnostics);
            }
            for (index, heading) in built.known.headings.iter_mut().enumerate() {
                let place = layout.bookmarks.get(&Heading::bookmark(index));
                let page = place.and_then(|place| layout.pages.get(place.page));
                heading.page = page.map_or(0, |page| page.number);
            }
            if built.known == known {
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
            known = built.known;
            built = build(&known, &mut inserts)?;
            attempts += 1;
        };
        diagnostics.extend(drawings.diagnostics);
        diagnostics.extend(inserts.all.diagnostics);
        let mut layout = layout;
        if let Some((structure, found)) = structure {
            layout.structure = Some(structure.into());
            diagnostics.extend(found);
        }
        let cut_off = layout.pages.iter().filter(|page| is_cut_off(page)).count();
        for _ in 0..checked.cut_off + cut_off {
            diagnostics.report(
                DiagnosticKind::Unsupported,
                "document.overflow",
                "content that cannot be divided is higher than its page and was cut off",
            );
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
    ///
    /// # Errors
    ///
    /// Fails as [`Document::layout`] does, and if the document cannot follow the standards.
    pub fn pdf(&self, fonts: &FontLibrary, limits: &Limits) -> Result<Pdf> {
        crate::write_pdf(self.standards, limits, |sink| {
            let (layout, diagnostics) = self.layout_to(fonts, limits, sink)?;
            Ok((layout, self.metadata(), diagnostics))
        })
    }
}

/// Looks for content below the end of the pages that it passes on.
struct Checked<'s> {
    sink: Option<&'s mut dyn PageSink>,
    /// Number of pages with such content.
    cut_off: usize,
}

impl PageSink for Checked<'_> {
    fn page(
        &mut self,
        page: foliarch_layout::Page,
        fonts: &FontSet,
        places: &HashMap<String, Destination>,
    ) {
        self.cut_off += usize::from(is_cut_off(&page));
        if let Some(sink) = &mut self.sink {
            sink.page(page, fonts, places);
        }
    }

    fn restart(&mut self) {
        self.cut_off = 0;
        if let Some(sink) = &mut self.sink {
            sink.restart();
        }
    }
}

fn is_cut_off(page: &foliarch_layout::Page) -> bool {
    are_below(&page.items, page.height.0 as f32)
}

/// Whether some of the items are below a place.
fn are_below(items: &[Item], end: f32) -> bool {
    items.iter().any(|item| match item {
        Item::Text(run) => run.y > end,
        Item::Image(area, _) => area.y + area.height > end,
        Item::Tagged(own) => are_below(&own.items, end),
        _ => false,
    })
}
