//! Sheets of workbooks and slides of presentations inside of a document.

use std::sync::Arc;

use foliarch_core::excel;
use foliarch_core::sheet::{CellRange, Workbook};
use foliarch_core::slide::Presentation;
use foliarch_core::word::Alignment;
use foliarch_core::{Error, Result};

/// The cells of a sheet with their formats, charts and pictures, as Excel prints them. They go
/// on over the pages like a [`Table`], and need no copy of the numbers in code.
///
/// A sheet that is wider than its place gets smaller, with all of its letters. A merged cell
/// or an object keeps its rows together as long as a page has room for them. The first row of
/// a table with a header, or the rows that the sheet repeats on each printed page, are
/// repeated here, too. Its own page breaks, headers and footers do not count.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use foliarch_pdf::document::{Document, Sheet, Text, Workbook};
/// # fn read() -> Workbook { Workbook::default() }
/// let budget: Arc<Workbook> = Arc::new(read());
/// let document = Document::new()
///     .with(Text::new("Budget").heading(1))
///     .with(Sheet::new(budget.clone()).name("2026").range("A1:F40"))
///     .with(Sheet::new(budget).name("Summary").width(300.0).center());
/// ```
///
/// [`Table`]: super::Table
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub(crate) book: Arc<Workbook>,
    pub(crate) name: Option<String>,
    pub(crate) range: Option<String>,
    pub(crate) header_rows: Option<u32>,
    pub(crate) width: Option<f32>,
    pub(crate) alignment: Option<Alignment>,
}

impl Sheet {
    /// The first sheet of a workbook that is not hidden. Clones of the [`Arc`] share the
    /// workbook, and its fonts are in the PDF once.
    pub fn new(book: impl Into<Arc<Workbook>>) -> Self {
        Self {
            book: book.into(),
            name: None,
            range: None,
            header_rows: None,
            width: None,
            alignment: None,
        }
    }

    /// The sheet with this name instead, even if it is hidden.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Only these cells, such as `A1:F40` or `A:F`, or those that the name of a table or of
    /// an area stands for. Otherwise it is the area that the sheet prints, which is all of it
    /// if it says nothing else.
    #[must_use]
    pub fn range(mut self, cells: impl Into<String>) -> Self {
        self.range = Some(cells.into());
        self
    }

    /// Repeats this many of the first rows on every page. With 0 there are none.
    #[must_use]
    pub fn header_rows(mut self, count: u32) -> Self {
        self.header_rows = Some(count);
        self
    }

    /// Width in points, which is never more than that of its place. Letters and rows get
    /// larger or smaller with it.
    #[must_use]
    pub fn width(mut self, points: f32) -> Self {
        self.width = Some(points);
        self
    }

    /// In the middle.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.alignment = Some(Alignment::Center);
        self
    }

    /// At the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.alignment = Some(Alignment::End);
        self
    }

    /// Finds the position of the sheet and its cells.
    pub(crate) fn find(&self) -> Result<(usize, Option<CellRange>)> {
        let sheets = &self.book.sheets;
        let by_name = |name: &str| {
            let lower = name.to_lowercase();
            let found = sheets
                .iter()
                .position(|own| own.name.to_lowercase() == lower);
            found.ok_or_else(|| {
                let names: Vec<_> = sheets.iter().map(|own| format!("`{}`", own.name)).collect();
                let names = names.join(", ");
                Error::invalid(
                    "document",
                    format!("the workbook has no sheet `{name}`, only {names}"),
                )
            })
        };
        let named = self.name.as_deref().map(by_name).transpose()?;
        let Some(range) = self.range.as_deref().map(str::trim) else {
            let first = sheets
                .iter()
                .position(|own| !own.hidden)
                .or(match sheets.len() {
                    0 => None,
                    _ => Some(0),
                });
            let empty = || Error::invalid("document", "a workbook has no sheets");
            return Ok((named.or(first).ok_or_else(empty)?, None));
        };
        if let Some(cells) = excel::range(range) {
            let whole = Self {
                range: None,
                ..self.clone()
            };
            return Ok((whole.find()?.0, Some(cells)));
        }
        let is_here = |index: &usize| named.is_none_or(|own| own == *index);
        let lower = range.to_lowercase();
        // Names can hide each other, and those of the sheet come first.
        let name = |sheet: Option<usize>| self.book.names.get(&(sheet, lower.clone()));
        if let Some(formula) = named.and_then(|own| name(Some(own))).or_else(|| name(None))
            && let [cells] = excel::areas(formula)[..]
        {
            let sheet = formula.trim_start_matches('=').rsplit_once('!');
            let sheet = sheet.map(|(sheet, _)| sheet.trim_matches('\'').replace("''", "'"));
            let index = sheet.as_deref().map(by_name).transpose()?.or(named);
            if let Some(index) = index.filter(is_here) {
                return Ok((index, Some(cells)));
            }
        }
        let mut tables = sheets.iter().enumerate().flat_map(|(index, own)| {
            let tables = own.tables.iter();
            tables.map(move |table| (index, table))
        });
        let table =
            tables.find(|(index, table)| is_here(index) && table.name.to_lowercase() == lower);
        match table {
            Some((index, table)) => Ok((index, Some(table.range))),
            None => Err(Error::invalid(
                "document",
                format!("`{range}` is no range of cells, and no table or area has this name"),
            )),
        }
    }
}

/// A slide of a presentation, or a page of a drawing. It keeps its proportions and stays
/// sharp at every size.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use foliarch_pdf::document::{Document, Panel, Presentation, Rgb, Slide};
/// # fn read() -> Presentation { Presentation::default() }
/// let review: Arc<Presentation> = Arc::new(read());
/// let document = Document::new()
///     .with(Slide::new(review.clone(), 1).width(300.0).center())
///     .with(Panel::new().border(1.0, Rgb(200, 200, 200)).with(Slide::new(review, 3)));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    pub(crate) presentation: Arc<Presentation>,
    pub(crate) number: usize,
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
    pub(crate) alignment: Option<Alignment>,
}

impl Slide {
    /// The slide with this number, from 1. Hidden slides count, and can be shown. Clones of
    /// the [`Arc`] share the presentation, and its fonts are in the PDF once.
    pub fn new(presentation: impl Into<Arc<Presentation>>, number: usize) -> Self {
        Self {
            presentation: presentation.into(),
            number,
            width: None,
            height: None,
            alignment: None,
        }
    }

    /// Width in points, instead of that of its place. With a height too, it is the largest
    /// one.
    #[must_use]
    pub fn width(mut self, points: f32) -> Self {
        self.width = Some(points);
        self
    }

    /// Height in points. With a width too, it is the largest one.
    #[must_use]
    pub fn height(mut self, points: f32) -> Self {
        self.height = Some(points);
        self
    }

    /// In the middle.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.alignment = Some(Alignment::Center);
        self
    }

    /// At the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.alignment = Some(Alignment::End);
        self
    }
}
