//! The model of spreadsheets.
//!
//! Rows and columns count from zero. Only cells that exist in the document
//! are stored, so that a sheet with one cell far away stays small.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::Twips;
use crate::calendar::Moment;
use crate::drawing::Drawing;
use crate::word::{
    Border, FieldKind, FontInfo, Inline, LinkTarget, Metadata, Paragraph, Rgb, Run, RunProps,
};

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
    /// Formulas of names in lower case, by the position of the sheet that they
    /// belong to, or `None` for those of the whole workbook.
    pub names: HashMap<(Option<usize>, String), String>,
    /// What formulas take for the present, if it is known.
    pub now: Option<Moment>,
    /// Most decimals of numbers in the general format, unless only the width
    /// of cells limits them.
    pub decimals: Option<u8>,
    /// Whether conditions compare truth values as the numbers 1 and 0.
    pub truth_is_number: bool,
}

/// What a workbook can show although it is not in its file.
#[derive(Clone, Copy, Debug, Default)]
pub struct Surroundings<'a> {
    /// Name of the file without its folder.
    pub file_name: Option<&'a str>,
    /// Folder of the file, with a separator at the end.
    pub folder: Option<&'a str>,
    /// When the workbook is printed.
    pub now: Option<Moment>,
}

/// A sheet with cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    /// Name.
    pub name: String,
    /// Whether the sheet is hidden, and so is not printed.
    pub hidden: bool,
    /// Whether the sheet has no cells, but a chart that fills a page.
    pub is_chart: bool,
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
    /// Whether rows are measured as Calc does when it opens its own files:
    /// those that are not fixed keep their height while their content needs the
    /// same number of whole pixels, and cells with conditions count for it.
    pub keeps_heights: bool,
    /// Merged areas, which do not overlap.
    pub merges: Vec<CellRange>,
    /// Areas with a filter that hides rows. Other hidden rows were hidden by
    /// hand.
    pub filters: Vec<CellRange>,
    /// Tables whose style shows.
    pub tables: Vec<Table>,
    /// Pivot tables whose style shows.
    pub pivots: Vec<PivotTable>,
    /// Whether the first cell of a merged area has the borders of all its
    /// sides, instead of each cell those of its own.
    pub merges_share_borders: bool,
    /// Formats that depend on the content of cells, the most important first.
    pub conditions: Vec<Condition>,
    /// Small charts in cells.
    pub sparklines: Vec<Sparkline>,
    /// Links by the area that they cover.
    pub links: Vec<(CellRange, Arc<LinkTarget>)>,
    /// Pictures, shapes and charts in drawing order.
    pub objects: Vec<Anchored>,
    /// How the sheet is printed.
    pub print: PrintSetup,
}

impl Sheet {
    /// Removes merged areas with a single cell and those that overlap an earlier
    /// one, which only damaged documents have.
    pub fn separate_merges(&mut self) {
        // Those that reach the present row, by their left column. They share no column, so
        // only the next one to the left of a right edge can overlap.
        let mut open: BTreeMap<u32, CellRange> = BTreeMap::new();
        self.merges.sort_by_key(|area| (area.top, area.left));
        self.merges.retain(|area| {
            let mut before = open.range(..=area.right).next_back();
            while let Some((&left, _)) = before.filter(|(_, other)| other.bottom < area.top) {
                open.remove(&left);
                before = open.range(..=area.right).next_back();
            }
            let is_single = area.left == area.right && area.top == area.bottom;
            let is_kept = !is_single && before.is_none_or(|(_, other)| other.right < area.left);
            if is_kept {
                open.insert(area.left, *area);
            }
            is_kept
        });
    }
}

/// A chart that fills a cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Sparkline {
    /// Row of the cell.
    pub row: u32,
    /// Column of the cell.
    pub column: u32,
    /// Whether the values are bars instead of points on a line.
    pub is_bars: bool,
    /// The values in the order of their places. A line has a gap where there is
    /// none.
    pub points: Vec<Option<SparklinePoint>>,
    /// Number of places.
    pub places: f64,
    /// The values at the bottom and at the top of the cell.
    pub range: [f64; 2],
    /// Colour of the line.
    pub color: Rgb,
    /// Width of the line in twips.
    pub width: f32,
    /// Colour of a line at 0.
    pub axis: Option<Rgb>,
}

/// A value of a small chart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SparklinePoint {
    /// Place, counted from 0.
    pub place: f64,
    /// Value.
    pub value: f64,
    /// Colour of the bar, or of a mark on the line.
    pub color: Option<Rgb>,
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
    /// The formula as the document writes it. Cells that share one have that of
    /// the first of them.
    pub formula: Option<Arc<str>>,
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
    pub number: Arc<str>,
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
    /// Whether lines end where the text says so even if it does not wrap.
    pub keeps_lines: bool,
    /// Distance from the edge that the text is aligned to.
    pub indent: Indent,
    /// Space between the text and the edges, left, top, right and bottom, if it
    /// is not the usual one.
    pub padding: Option<[Twips; 4]>,
    /// Counterclockwise rotation of the text in degrees, from -90 to 90.
    pub rotation: i32,
    /// Whether the edges of the cell lean like its text if that is turned.
    pub leans: bool,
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

/// Distance of a text from the edge of its cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Indent {
    /// Widths of three spaces of the default font.
    Steps(u32),
    /// A length.
    Length(Twips),
}

impl Default for Indent {
    fn default() -> Self {
        Self::Steps(0)
    }
}

/// What a table style or a condition changes in the look of a cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormatChange {
    /// Properties of the font.
    pub font: RunProps,
    /// Number format code.
    pub number: Option<Arc<str>>,
    /// Background.
    pub fill: Option<Rgb>,
    /// Left, top, right and bottom border, of the whole area in a table.
    pub borders: [Option<Border>; 4],
    /// Lines from top to bottom and from left to right between the cells of an
    /// area in a table.
    pub inner: [Option<Border>; 2],
}

/// An area with a table style.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Name in formulas.
    pub name: String,
    /// Names of the columns.
    pub columns: Vec<String>,
    /// The cells, including headers and totals.
    pub range: CellRange,
    /// How the parts look.
    pub style: Arc<TableStyle>,
    /// Parts that show their own look. [`TablePart::Whole`] always does.
    pub shown: Vec<TablePart>,
}

/// How the parts of a table look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableStyle {
    /// Changes by part.
    pub parts: Vec<(TablePart, FormatChange)>,
    /// Number of rows in the first and second stripe.
    pub row_stripes: [u32; 2],
    /// Number of columns in the first and second stripe.
    pub column_stripes: [u32; 2],
}

/// A part of a table. Later ones cover earlier ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[expect(missing_docs, reason = "the names say it")]
pub enum TablePart {
    Whole,
    FirstColumnStripe,
    SecondColumnStripe,
    FirstRowStripe,
    SecondRowStripe,
    LastColumn,
    FirstColumn,
    TotalRow,
    HeaderRow,
    FirstHeaderCell,
    LastHeaderCell,
}

/// The look that a style gives to a pivot table.
#[derive(Clone, Debug, PartialEq)]
pub struct PivotTable {
    /// The cells, including those of the page fields above the table.
    pub range: CellRange,
    /// How the parts look. Later ones cover earlier ones.
    pub parts: Vec<PivotPart>,
}

/// A part of a pivot table, such as its headers or the totals of a level.
#[derive(Clone, Debug, PartialEq)]
pub struct PivotPart {
    /// Areas in order that are either below or beside each other.
    pub areas: Vec<CellRange>,
    /// How each area looks.
    pub change: FormatChange,
}

impl PivotPart {
    /// The area with a cell.
    pub fn area(&self, row: u32, column: u32) -> Option<&CellRange> {
        let (first, last) = (self.areas.first()?, self.areas.last()?);
        let index = match first.left == last.left {
            true => self.areas.partition_point(|area| area.bottom < row),
            false => self.areas.partition_point(|area| area.right < column),
        };
        let area = self.areas.get(index)?;
        area.contains(row, column).then_some(area)
    }
}

/// A format for the cells whose content meets a condition.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    /// The cells.
    pub ranges: Arc<[CellRange]>,
    /// Row and column of the cell that relative references in formulas are
    /// written for, unless it is the top left corner of all cells.
    pub origin: Option<[u32; 2]>,
    /// Whether less important conditions do not count where this one is met.
    pub stops: bool,
    /// The condition and its effect.
    pub rule: Rule,
}

/// A condition and its effect.
#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    /// A format where a test succeeds.
    Format(Test, Box<FormatChange>),
    /// A background between the colours of two or more limits.
    Scale(Vec<(Limit, Rgb)>),
    /// A bar whose length shows the value.
    Bar(DataBar),
    /// A picture that depends on the value.
    Icons(IconRule),
}

/// A test of the content of a cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Test {
    /// Compares the content with the results of one formula.
    Compare(Comparison, String),
    /// Whether the content is between the results of two formulas, or, with
    /// `false`, not.
    Between(bool, [String; 2]),
    /// Whether the result of a formula is true.
    Formula(String),
    /// Whether the content occurs more than once in the cells of the
    /// condition, or, with `false`, only once.
    Duplicate(bool),
    /// Whether the number is among the highest or lowest.
    Rank {
        /// How many.
        count: u32,
        /// Whether that is a percentage of the numbers.
        percent: bool,
        /// Whether the lowest are meant.
        lowest: bool,
    },
    /// How the number compares with the average.
    Average(Comparison),
}

/// How two values compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(missing_docs, reason = "the names say it")]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

/// A value on the scale of a condition.
#[derive(Clone, Debug, PartialEq)]
pub enum Limit {
    /// The lowest number, or 0 if that is lower where `true`.
    Lowest(bool),
    /// The highest number, or 0 if that is higher where `true`.
    Highest(bool),
    /// A share of the way from the lowest to the highest number in percent.
    Percent(f64),
    /// The number below which this percentage of all numbers is.
    Percentile(f64),
    /// The result of a formula.
    Formula(String),
}

/// Bars in cells.
#[derive(Clone, Debug, PartialEq)]
pub struct DataBar {
    /// Values of the shortest and the longest bar.
    pub limits: [Limit; 2],
    /// Length of those bars in percent of the cell.
    pub lengths: [f64; 2],
    /// Colour of bars for positive and negative numbers.
    pub colors: [Rgb; 2],
    /// Where the bars start.
    pub axis: BarAxis,
    /// Colour of the line there, if there are bars on both sides.
    pub axis_color: Rgb,
    /// Whether the colour fades to white.
    pub fades: bool,
    /// Whether the number shows, too.
    pub shows_value: bool,
}

/// Where the bars in cells start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarAxis {
    /// At the edge, for negative numbers too.
    Edge,
    /// Where the scale has 0.
    Zero,
    /// In the middle of the cell.
    Middle,
}

/// Pictures in cells.
#[derive(Clone, Debug, PartialEq)]
pub struct IconRule {
    /// The pictures from the lowest to the highest value: the limit from which
    /// each counts, whether the limit itself belongs to it, and the picture,
    /// unless the cell shows none.
    pub icons: Vec<(Limit, bool, Option<Icon>)>,
    /// Whether the number shows, too.
    pub shows_value: bool,
}

/// A small picture. Numbers from 0 to 4 say how many quarters are filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(missing_docs, reason = "the names say it")]
pub enum Icon {
    /// An arrow turned clockwise by this many degrees from pointing up.
    Arrow(i16, Tone),
    Flag(Tone),
    Disc(Tone),
    /// A disc in a dark box.
    TrafficLight(Tone),
    Triangle(Tone),
    Diamond(Tone),
    /// A flat triangle that points up.
    Increase,
    /// A dash.
    NoChange,
    /// A flat triangle that points down.
    Decrease,
    Check,
    Exclamation,
    Cross,
    Star(u8),
    Pie(u8),
    Bars(u8),
    Boxes(u8),
}

impl Icon {
    /// A picture of a set such as `3Arrows`, counted from the one for the
    /// lowest values.
    pub fn of_set(set: &str, index: usize) -> Option<Self> {
        use Tone::*;
        const LIGHTS: [Tone; 3] = [Red, Yellow, Green];
        const TURNS: [&[i16]; 3] = [&[180, 90, 0], &[180, 135, 45, 0], &[180, 135, 90, 45, 0]];
        let light = || LIGHTS.get(index).copied();
        let filled = |from: usize, most: usize| {
            let count = from + index;
            (count <= most).then_some(count as u8)
        };
        let arrow = |turns: &[i16], is_gray: bool| {
            let turn = *turns.get(index)?;
            let tone = match turn {
                _ if is_gray => Gray,
                0 => Green,
                180 => Red,
                _ => Yellow,
            };
            Some(Self::Arrow(turn, tone))
        };
        match set {
            "3Arrows" => arrow(TURNS[0], false),
            "4Arrows" => arrow(TURNS[1], false),
            "5Arrows" => arrow(TURNS[2], false),
            "3ArrowsGray" => arrow(TURNS[0], true),
            "4ArrowsGray" => arrow(TURNS[1], true),
            "5ArrowsGray" => arrow(TURNS[2], true),
            "3Flags" => light().map(Self::Flag),
            "3TrafficLights1" => light().map(Self::Disc),
            "3TrafficLights2" => light().map(Self::TrafficLight),
            "4TrafficLights" => {
                let tones = [Gray, Red, Yellow, Green];
                tones.get(index).copied().map(Self::Disc)
            }
            "4RedToBlack" => {
                let tones = [Black, LightGray, Pink, Red];
                tones.get(index).copied().map(Self::Disc)
            }
            "3Signs" => {
                let icons = [
                    Self::Diamond(Red),
                    Self::Triangle(Yellow),
                    Self::Disc(Green),
                ];
                icons.get(index).copied()
            }
            "3Symbols" | "3Symbols2" => [Self::Cross, Self::Exclamation, Self::Check]
                .get(index)
                .copied(),
            "3Triangles" => [Self::Decrease, Self::NoChange, Self::Increase]
                .get(index)
                .copied(),
            "3Stars" => [0, 2, 4].get(index).copied().map(Self::Star),
            "4Rating" => filled(1, 4).map(Self::Bars),
            "5Rating" => filled(0, 4).map(Self::Bars),
            "5Quarters" => filled(0, 4).map(Self::Pie),
            "5Boxes" => filled(0, 4).map(Self::Boxes),
            _ => None,
        }
    }
}

/// Colour of a small picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[expect(missing_docs, reason = "the names say it")]
pub enum Tone {
    Green,
    Yellow,
    Red,
    Pink,
    LightGray,
    Gray,
    Black,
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
    /// Width in digits of the default font, without that space. Excel makes it
    /// a multiple of 8 pixels (Microsoft KB 214123).
    Content(f64),
    /// A length.
    Length(Twips),
    /// As wide as the text in the column needs. This is for single columns.
    Fitted,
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

/// Name of a column, such as `AA` for the 27th.
pub fn column_name(column: u32) -> String {
    let mut rest = column + 1;
    let mut out = Vec::new();
    while rest > 0 {
        out.push(char::from(b'A' + ((rest - 1) % 26) as u8));
        rest = (rest - 1) / 26;
    }
    out.iter().rev().collect()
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

/// A position in a sheet that moves inside of its cell when that changes its
/// size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CellShare {
    /// Row.
    pub row: u32,
    /// Column.
    pub column: u32,
    /// Distance from the left edge of the cell as a share of its width.
    pub x: f32,
    /// Distance from the top edge of the cell as a share of its height.
    pub y: f32,
}

/// Where an object is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ObjectPlace {
    /// Between two positions, so that it has the size of the cells there.
    Between(CellPoint, CellPoint),
    /// The same with positions that are shares of the cells.
    Shares(CellShare, CellShare),
    /// At a position, with the size of the area around the drawing, which may
    /// be turned.
    At(CellPoint, [Twips; 2]),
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
    /// Whether the cells cover it with their backgrounds and texts.
    pub is_behind: bool,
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
    /// As large as fits on this many pages, up to its natural size.
    Pages(u16),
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
    /// Distance of headers and footers from both sides of the paper, if they are
    /// not as wide as the cells.
    pub header_sides: Option<Twips>,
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
    /// Whether nothing of the sheet is printed.
    pub is_off: bool,
    /// Whether cells with the number 0 stay empty.
    pub hides_zeros: bool,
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
            header_sides: None,
            scale: PrintScale::Percent(100),
            first_page: None,
            across_first: false,
            centered: [false; 2],
            grid_lines: false,
            headings: false,
            is_off: false,
            hides_zeros: false,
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

impl PrintSetup {
    /// The page of a new sheet in LibreOffice, with the name of the sheet above
    /// and the number of the page below
    /// (`ScStyleSheetPool::CreateStandardStyles`).
    pub fn of_new_sheet(name: &str, font: &RunProps) -> Self {
        // 2 cm, the room for a header or footer, 0.75 cm, and its distance from
        // the cells, 0.25 cm.
        const MARGIN: i32 = 1134;
        const HEADER: i32 = 425;
        const GAP: i32 = 142;
        let text = |content| MarginText {
            parts: [
                Vec::new(),
                vec![Paragraph {
                    runs: vec![Run {
                        props: font.clone().into(),
                        content,
                        ..Default::default()
                    }],
                    mark: font.clone().into(),
                    ..Default::default()
                }],
                Vec::new(),
            ],
            height: Twips(HEADER - GAP),
            is_fixed: false,
        };
        let number = vec![
            Inline::Text("Page ".to_owned()),
            Inline::Field(FieldKind::Page(None)),
        ];
        let cells = MARGIN + HEADER;
        Self {
            margins: [MARGIN, cells, MARGIN, cells].map(Twips),
            header_margins: [Twips(MARGIN); 2],
            odd: PageMargins {
                header: text(vec![Inline::Text(name.to_owned())]),
                footer: text(number),
            },
            ..Default::default()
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
    /// Whether it keeps that height whatever the text needs.
    pub is_fixed: bool,
}

impl MarginText {
    /// Whether the document has no such header or footer.
    pub fn is_empty(&self) -> bool {
        self.parts.iter().all(Vec::is_empty)
    }
}
