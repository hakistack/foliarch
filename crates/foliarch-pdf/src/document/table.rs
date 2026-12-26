//! Tables.

use foliarch_core::word::{Alignment, Rgb};

use super::element::{Panel, Track};
use super::text::Style;

/// A column of a [`Table`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub(crate) track: Track,
    pub(crate) alignment: Option<Alignment>,
}

impl Column {
    fn new(track: Track) -> Self {
        Self {
            track,
            alignment: None,
        }
    }

    /// Takes the same share of the free width as others.
    pub fn fill() -> Self {
        Self::share(1.0)
    }

    /// Takes a share of the free width: with 2 it is twice as wide as one
    /// with 1.
    pub fn share(share: f32) -> Self {
        Self::new(Track::Share(share))
    }

    /// Has a width in points.
    pub fn fixed(points: f32) -> Self {
        Self::new(Track::Fixed(points))
    }

    /// Centres its text.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.alignment = Some(Alignment::Center);
        self
    }

    /// Puts its text at the right.
    #[must_use]
    pub fn right(mut self) -> Self {
        self.alignment = Some(Alignment::End);
        self
    }
}

/// A cell of a [`Table`].
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub(crate) panel: Panel,
    pub(crate) columns: usize,
    pub(crate) rows: usize,
}

impl Cell {
    /// A cell with this content. The background, the border and the padding of
    /// a [`Panel`] are those of the whole cell.
    pub fn new(content: impl Into<Panel>) -> Self {
        Self {
            panel: content.into(),
            columns: 1,
            rows: 1,
        }
    }

    /// Covers this many columns.
    #[must_use]
    pub fn columns(mut self, count: usize) -> Self {
        self.columns = count.max(1);
        self
    }

    /// Covers this many rows. The rows below leave it out.
    #[must_use]
    pub fn rows(mut self, count: usize) -> Self {
        self.rows = count.max(1);
        self
    }
}

/// A table. Its header appears again on every page, also if the table is inside
/// of something else, unless it is as high as half of the page.
///
/// ```
/// use foliarch_pdf::document::{Cell, Column, Rgb, Table, Text};
///
/// let table = Table::new([Column::fill(), Column::fixed(80.0).right()])
///     .header(["Item", "Price"])
///     .row(["Paper", "$4.00"])
///     .row(["Ink", "$21.00"])
///     .row([Cell::new(Text::new("Total $25.00").bold().right()).columns(2)])
///     .lines(0.5, Rgb(200, 200, 200));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub(crate) columns: Vec<Column>,
    pub(crate) header: Vec<Vec<Cell>>,
    pub(crate) footer: Vec<Vec<Cell>>,
    pub(crate) rows: Vec<Vec<Cell>>,
    pub(crate) header_style: Style,
    pub(crate) header_background: Option<Rgb>,
    pub(crate) stripes: Option<Rgb>,
    pub(crate) lines: Option<(f32, Rgb)>,
    pub(crate) grid: Option<(f32, Rgb)>,
    pub(crate) padding: [f32; 2],
    pub(crate) divides_rows: bool,
}

impl Table {
    /// A table without rows.
    pub fn new(columns: impl IntoIterator<Item = Column>) -> Self {
        Self {
            columns: columns.into_iter().collect(),
            header: Vec::new(),
            footer: Vec::new(),
            rows: Vec::new(),
            header_style: Style::new().bold(),
            header_background: None,
            stripes: None,
            lines: None,
            grid: None,
            padding: [3.0, 5.0],
            divides_rows: false,
        }
    }

    /// Adds a row to the header.
    #[must_use]
    pub fn header<T: Into<Cell>>(mut self, cells: impl IntoIterator<Item = T>) -> Self {
        self.header
            .push(cells.into_iter().map(Into::into).collect());
        self
    }

    /// Adds a row that is below the table on every page where it is. These rows are only
    /// at the end if they take a third of the page, or if something in the table needs their
    /// place, such as an image as high as the page. For a total that is only there, add a
    /// usual row.
    #[must_use]
    pub fn footer<T: Into<Cell>>(mut self, cells: impl IntoIterator<Item = T>) -> Self {
        self.footer
            .push(cells.into_iter().map(Into::into).collect());
        self
    }

    /// Adds a row.
    #[must_use]
    pub fn row<T: Into<Cell>>(mut self, cells: impl IntoIterator<Item = T>) -> Self {
        self.rows.push(cells.into_iter().map(Into::into).collect());
        self
    }

    /// Adds rows.
    #[must_use]
    pub fn rows<T: Into<Cell>, R: IntoIterator<Item = T>>(
        self,
        rows: impl IntoIterator<Item = R>,
    ) -> Self {
        rows.into_iter().fold(self, Self::row)
    }

    /// Formatting of the header, which is bold by default.
    #[must_use]
    pub fn header_style(mut self, style: Style) -> Self {
        self.header_style = style;
        self
    }

    /// Colour behind the header.
    #[must_use]
    pub fn header_background(mut self, color: Rgb) -> Self {
        self.header_background = Some(color);
        self
    }

    /// Colour behind every second row.
    #[must_use]
    pub fn stripes(mut self, color: Rgb) -> Self {
        self.stripes = Some(color);
        self
    }

    /// Lines below the rows, with their width in points.
    #[must_use]
    pub fn lines(mut self, width: f32, color: Rgb) -> Self {
        self.lines = Some((width, color));
        self
    }

    /// Lines around all cells, with their width in points.
    #[must_use]
    pub fn grid(mut self, width: f32, color: Rgb) -> Self {
        self.grid = Some((width, color));
        self
    }

    /// Space between the edges of cells and their content in points: above and
    /// below, 3 by default, and at the sides, 5 by default.
    #[must_use]
    pub fn padding(mut self, vertical: f32, horizontal: f32) -> Self {
        self.padding = [vertical, horizontal];
        self
    }

    /// Lets a page end inside of a row. Otherwise only rows that are higher
    /// than a page are divided.
    #[must_use]
    pub fn divide_rows(mut self) -> Self {
        self.divides_rows = true;
        self
    }
}
