//! The model of spreadsheets.
//!
//! Rows and columns count from zero. Only cells that exist in the document
//! are stored, so that a sheet with one cell far away stays small.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::Twips;
use crate::drawing::Drawing;
use crate::word::{Border, FontInfo, LinkTarget, Metadata, Paragraph, Rgb, RunProps};

/// Number of columns in a sheet.
pub const MAX_COLUMNS: u32 = 16_384;

/// Number of rows in a sheet.
pub const MAX_ROWS: u32 = 1_048_576;

/// A workbook.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workbook {
    /// Metadata.
    pub metadata: Metadata,
    /// Whether day 0 is 1904-01-01 instead of 1899-12-30.
    pub date_1904: bool,
    /// Font of cells without a format, whose digits are the unit of column
    /// widths.
    pub default_font: RunProps,
    /// Descriptions of fonts by name.
    pub fonts: HashMap<String, FontInfo>,
    /// Formats that cells, rows and columns refer to. The first one is that of
    /// everything that names none.
    pub formats: Vec<CellFormat>,
    /// Sheets in order.
    pub sheets: Vec<Sheet>,
}

/// A sheet with cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    /// Name.
    pub name: String,
    /// Whether the sheet is hidden, and so is not printed.
    pub hidden: bool,
    /// Whether the first column is at the right.
    pub rtl: bool,
    /// Cells by row and column.
    pub cells: BTreeMap<(u32, u32), Cell>,
    /// Columns that differ from the default, in order and without overlaps.
    pub columns: Vec<ColumnSpan>,
    /// Width of all other columns.
    pub default_width: ColumnWidth,
    /// Rows that differ from the default.
    pub rows: BTreeMap<u32, Row>,
    /// Height and visibility of all other rows.
    pub default_row: Row,
    /// Merged areas, which do not overlap.
    pub merges: Vec<CellRange>,
    /// Links by the area that they cover.
    pub links: Vec<(CellRange, Arc<LinkTarget>)>,
    /// Pictures, shapes and charts in drawing order.
    pub objects: Vec<Anchored>,
    /// How the sheet is printed.
    pub print: PrintSetup,
}

/// A rectangle of cells, including its last column and row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(missing_docs, reason = "the names say it")]
pub struct CellRange {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl CellRange {
    /// Whether a cell is inside.
    pub fn contains(&self, row: u32, column: u32) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&column)
    }

    /// Whether both areas have a cell in common.
    pub fn intersects(&self, other: &Self) -> bool {
        self.left <= other.right
            && other.left <= self.right
            && self.top <= other.bottom
            && other.top <= self.bottom
    }
}

/// A cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    /// What the cell contains, or the last result of its formula.
    pub value: CellValue,
    /// The formula as the document writes it.
    pub formula: Option<String>,
    /// Index in [`Workbook::formats`].
    pub format: usize,
}

/// Content of a cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum CellValue {
    /// Nothing.
    #[default]
    Empty,
    /// A number, or a date as a number of days.
    Number(f64),
    /// A truth value.
    Bool(bool),
    /// An error, such as `#DIV/0!`.
    Error(String),
    /// Text in the format of the cell. Lines end with a line feed.
    Text(Arc<str>),
    /// Text with formatting of its own on top of that of the cell.
    Rich(Arc<[(RunProps, String)]>),
}

impl CellValue {
    /// Whether nothing is shown.
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Text(text) => text.is_empty(),
            Self::Rich(runs) => runs.iter().all(|(_, text)| text.is_empty()),
            _ => false,
        }
    }

    /// Whether the content is text.
    pub fn is_text(&self) -> bool {
        matches!(self, Self::Text(_) | Self::Rich(_))
    }
}

/// How a cell looks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellFormat {
    /// Font.
    pub font: RunProps,
    /// Number format code, such as `0.00`; empty for the general format.
    pub number: String,
    /// Background.
    pub fill: Option<Rgb>,
    /// Left, top, right and bottom border.
    pub borders: [Option<Border>; 4],
    /// Line from the top left to the bottom right, and from the bottom left to
    /// the top right.
    pub diagonals: [Option<Border>; 2],
    /// Horizontal alignment.
    pub horizontal: HorizontalAlign,
    /// Vertical alignment.
    pub vertical: VerticalPlace,
    /// Whether text continues on further lines.
    pub wrap: bool,
    /// Whether text that is too wide becomes smaller.
    pub shrink: bool,
    /// Distance from the edge, in widths of three spaces.
    pub indent: u32,
    /// Counterclockwise rotation of the text in degrees, from -90 to 90.
    pub rotation: i32,
    /// Whether the letters stand below each other.
    pub stacked: bool,
    /// Direction of the text, if it does not depend on the content.
    pub rtl: Option<bool>,
}

impl CellFormat {
    /// Whether an empty cell with this format shows something.
    pub fn is_visible(&self) -> bool {
        self.fill.is_some() || self.has_lines()
    }

    /// Whether text continues on further lines, which some alignments include.
    pub fn wraps(&self) -> bool {
        use HorizontalAlign::*;
        self.wrap || matches!(self.horizontal, Justify | Distributed)
    }

    /// Whether the cell has lines around it or in it.
    pub fn has_lines(&self) -> bool {
        self.has_edges() || self.diagonals.iter().any(Option::is_some)
    }

    /// Whether the cell has lines around it.
    pub fn has_edges(&self) -> bool {
        self.borders.iter().any(Option::is_some)
    }
}

/// Horizontal alignment in a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HorizontalAlign {
    /// Text at the start and numbers at the end.
    #[default]
    General,
    /// Left.
    Left,
    /// Centred.
    Center,
    /// Right.
    Right,
    /// Repeated as often as it fits.
    Fill,
    /// Both edges, except in the last line.
    Justify,
    /// Both edges.
    Distributed,
    /// Centred over the empty cells that follow with the same alignment.
    CenterAcross,
}

/// Vertical alignment in a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VerticalPlace {
    /// Top.
    Top,
    /// Middle.
    Center,
    /// Bottom.
    #[default]
    Bottom,
    /// Lines spread over the height.
    Justify,
}

/// Width of a column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColumnWidth {
    /// Width in digits of the default font, with the space around the content.
    Digits(f64),
    /// Width in digits of the default font, without that space.
    Content(f64),
}

impl Default for ColumnWidth {
    fn default() -> Self {
        Self::Digits(8.5)
    }
}

/// Columns that follow each other with the same properties.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnSpan {
    /// First column.
    pub first: u32,
    /// Last column.
    pub last: u32,
    /// Width, unless it is the default one.
    pub width: Option<ColumnWidth>,
    /// Whether the columns are hidden.
    pub hidden: bool,
    /// Format of cells that do not exist, as an index in
    /// [`Workbook::formats`].
    pub format: usize,
}

/// Properties of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Row {
    /// Height, unless the content alone decides it.
    pub height: Option<Twips>,
    /// Whether the height stays as it is whatever the content needs.
    pub is_fixed: bool,
    /// Whether the row is hidden.
    pub hidden: bool,
    /// Format of cells that do not exist, as an index in
    /// [`Workbook::formats`].
    pub format: Option<usize>,
}

/// A position in a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellPoint {
    /// Row.
    pub row: u32,
    /// Column.
    pub column: u32,
    /// Distance from the left edge of the cell.
    pub x: Twips,
    /// Distance from the top edge of the cell.
    pub y: Twips,
}

/// Where an object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectPlace {
    /// Between two positions, so that it has the size of the cells there.
    Between(CellPoint, CellPoint),
    /// At a position, with the size of the drawing.
    At(CellPoint),
    /// At a distance from the left and top edge of the sheet, with the size of
    /// the drawing.
    Fixed(Twips, Twips),
}

/// An object on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchored {
    /// Where it is.
    pub place: ObjectPlace,
    /// What it shows.
    pub drawing: Arc<Drawing>,
}

/// How large a sheet is printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintScale {
    /// In percent.
    Percent(u16),
    /// As large as fits on this many pages across and down, up to its natural
    /// size. 0 stands for any number.
    Fit {
        /// Pages across.
        across: u16,
        /// Pages down.
        down: u16,
    },
}

/// How a sheet is printed.
#[derive(Clone, Debug, PartialEq)]
pub struct PrintSetup {
    /// Width and height of the paper, already turned for landscape pages.
    pub paper: [Twips; 2],
    /// Distances of the cells from the edges of the paper: left, top, right
    /// and bottom.
    pub margins: [Twips; 4],
    /// Distance of the header from the top and of the footer from the bottom.
    pub header_margins: [Twips; 2],
    /// Scale.
    pub scale: PrintScale,
    /// Number of the first page, unless pages are counted from the sheet
    /// before.
    pub first_page: Option<u32>,
    /// Whether pages follow each other across before down.
    pub across_first: bool,
    /// Whether the cells are centred across and down on the page.
    pub centered: [bool; 2],
    /// Whether lines between cells are printed.
    pub grid_lines: bool,
    /// Whether the letters of columns and numbers of rows are printed.
    pub headings: bool,
    /// Areas to print, each on pages of its own; empty for the whole sheet.
    pub areas: Vec<CellRange>,
    /// Rows that every page starts with, first and last.
    pub repeated_rows: Option<(u32, u32)>,
    /// Columns that every page starts with, first and last.
    pub repeated_columns: Option<(u32, u32)>,
    /// Rows that start a page.
    pub row_breaks: Vec<u32>,
    /// Columns that start a page.
    pub column_breaks: Vec<u32>,
    /// Headers and footers of pages with an odd number, and of all pages
    /// without their own.
    pub odd: PageMargins,
    /// Those of pages with an even number, if they differ.
    pub even: Option<PageMargins>,
    /// Those of the first page, if they differ.
    pub first: Option<PageMargins>,
}

impl Default for PrintSetup {
    fn default() -> Self {
        Self {
            paper: [Twips(11_906), Twips(16_838)],
            margins: [Twips(1077), Twips(1417), Twips(1077), Twips(1417)],
            header_margins: [Twips(737), Twips(737)],
            scale: PrintScale::Percent(100),
            first_page: None,
            across_first: false,
            centered: [false; 2],
            grid_lines: false,
            headings: false,
            areas: Vec::new(),
            repeated_rows: None,
            repeated_columns: None,
            row_breaks: Vec::new(),
            column_breaks: Vec::new(),
            odd: PageMargins::default(),
            even: None,
            first: None,
        }
    }
}

/// The header and the footer of a page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageMargins {
    /// Header.
    pub header: MarginText,
    /// Footer.
    pub footer: MarginText,
}

/// Text at the left, in the middle and at the right of a header or footer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarginText {
    /// The three parts.
    pub parts: [Vec<Paragraph>; 3],
    /// Height that the program that wrote the document counts for it.
    pub height: Twips,
}

impl MarginText {
    /// Whether the document has no such header or footer.
    pub fn is_empty(&self) -> bool {
        self.parts.iter().all(Vec::is_empty)
    }
}
