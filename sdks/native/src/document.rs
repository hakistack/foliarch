//! The JSON form of a document that an SDK describes.
//!
//! It mirrors `foliarch::document`, whose types check the content. Members that are left
//! out keep the usual value there, and unknown ones are errors. Colours are numbers like
//! `0xRRGGBB`, and lengths are in points.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use foliarch::document as out;
use foliarch::{ConvertOptions, Diagnostics, Engine, Format, Moment};
use serde::Deserialize;
use serde_json::Value;

use crate::request::{failed, standards, wrong};

/// Changes something if there is a value for it.
fn set<T, V>(value: T, by: Option<V>, change: impl FnOnce(T, V) -> T) -> T {
    match by {
        Some(by) => change(value, by),
        None => value,
    }
}

/// Changes something if a switch is on.
fn when<T>(value: T, on: bool, change: impl FnOnce(T) -> T) -> T {
    if on { change(value) } else { value }
}

/// Aligns an object that is at the left otherwise.
macro_rules! aligned {
    ($value:expr, $align:expr) => {
        match $align {
            Some(Align::Center) => $value.center(),
            Some(Align::Right) => $value.right(),
            _ => $value,
        }
    };
}

#[derive(Clone, Copy, Deserialize)]
struct Color(u32);

impl From<Color> for out::Rgb {
    fn from(Color(color): Color) -> Self {
        let [_, red, green, blue] = color.to_be_bytes();
        Self(red, green, blue)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Document {
    title: Option<String>,
    author: Option<String>,
    language: Option<String>,
    /// Names of the standards that the file follows.
    standards: Option<String>,
    /// When the file is made, for the standards and for the formulas of workbooks.
    now: Option<String>,
    page: Option<Page>,
    style: Option<Style>,
    /// Those of the levels from 1.
    headings: Vec<Option<Style>>,
    gap: Option<f32>,
    header: Option<Panel>,
    footer: Option<Panel>,
    first_header: Option<Panel>,
    first_footer: Option<Panel>,
    behind: Option<Layer>,
    in_front: Option<Layer>,
    content: Vec<Element>,
    parts: Vec<Part>,
    right_to_left: bool,
    show_boxes: bool,
    /// Lengths of the files, which follow each other in the other argument.
    files: Vec<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Part {
    page: Option<Page>,
    header: Option<Panel>,
    footer: Option<Panel>,
    first_header: Option<Panel>,
    first_footer: Option<Panel>,
    behind: Option<Layer>,
    in_front: Option<Layer>,
    content: Vec<Element>,
    first_number: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    width: f32,
    /// None for a page that is as high as its content.
    height: Option<f32>,
    /// Above and below, and at the sides.
    margins: [f32; 2],
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Style {
    font: Option<String>,
    size: Option<f32>,
    /// Neither bold nor italic. The next two count after it.
    regular: bool,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    color: Option<Color>,
    highlight: Option<Color>,
    letter_spacing: Option<f32>,
}

/// Applies a style to a type that has the methods for it.
macro_rules! styled {
    ($value:expr, $style:expr) => {{
        let style: Option<Style> = $style;
        let style = style.unwrap_or_default();
        let value = set($value, style.font, |v, font| v.font(font));
        let value = set(value, style.size, |v, size| v.size(size));
        let value = when(value, style.regular, |v| v.regular());
        let value = when(value, style.bold, |v| v.bold());
        let value = when(value, style.italic, |v| v.italic());
        let value = when(value, style.underline, |v| v.underline());
        let value = when(value, style.strike, |v| v.strike());
        let value = set(value, style.color, |v, color| v.color(color.into()));
        let value = set(value, style.highlight, |v, color| v.highlight(color.into()));
        set(value, style.letter_spacing, |v, points| {
            v.letter_spacing(points)
        })
    }};
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Element {
    Text(Text),
    Panel(Panel),
    Row(Row),
    Table(Table),
    List(List),
    Image(Image),
    Chart(Chart),
    Code(Code),
    Line(Line),
    Contents(Contents),
    Figure(Figure),
    Wrap(Wrap),
    Sheet(Sheet),
    Slide(Slide),
    Space(f32),
    PageBreak,
    PageBreakUnless(f32),
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Text {
    spans: Vec<Span>,
    style: Option<Style>,
    align: Option<Align>,
    line_height: Option<f32>,
    keep_with_next: bool,
    heading: Option<u8>,
    anchor: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Span {
    text: String,
    /// What replaces the text.
    field: Option<Field>,
    style: Option<Style>,
    link: Option<String>,
    link_to: Option<String>,
    superscript: bool,
    subscript: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Field {
    PageNumber,
    PageCount,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Panel {
    content: Vec<Element>,
    padding: Option<[f32; 2]>,
    background: Option<Color>,
    border: Option<Line>,
    round: Option<f32>,
    height: Option<f32>,
    align: Option<Place>,
    gap: Option<f32>,
    keep_together: bool,
    width: Option<f32>,
    /// Where a box with a width is in its place.
    across: Option<Align>,
    ratio: Option<f32>,
    shadow: Option<Shadow>,
    right_to_left: Option<bool>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Shadow {
    /// To the right and down.
    offset: [f32; 2],
    blur: f32,
    color: Color,
    opacity: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Figure {
    content: Panel,
    width: Option<f32>,
    height: Option<f32>,
    turn: Option<f32>,
    scale: Option<f32>,
    #[serde(default)]
    mirror: bool,
    shift: Option<[f32; 2]>,
    #[serde(default)]
    fit: bool,
    #[serde(default)]
    behind: Vec<Layer>,
    #[serde(default)]
    in_front: Vec<Layer>,
    align: Option<Align>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Wrap {
    items: Vec<Panel>,
    /// Between the boxes of a line, and between the lines.
    gap: Option<[f32; 2]>,
    align: Option<Align>,
    /// Where lower boxes are in their line.
    place: Option<Place>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Place {
    Middle,
    Bottom,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    content: Panel,
    #[serde(default)]
    turn: f32,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Track {
    Fixed(f32),
    Share(f32),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    parts: Vec<(Track, Panel)>,
    gap: Option<f32>,
    line: Option<Line>,
    #[serde(default)]
    keep_together: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Column {
    width: Track,
    align: Option<Align>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    content: Panel,
    columns: Option<usize>,
    rows: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Table {
    columns: Vec<Column>,
    header: Vec<Vec<Cell>>,
    rows: Vec<Vec<Cell>>,
    footer: Vec<Vec<Cell>>,
    header_style: Option<Style>,
    header_background: Option<Color>,
    stripes: Option<Color>,
    lines: Option<Line>,
    grid: Option<Line>,
    padding: Option<[f32; 2]>,
    divide_rows: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct List {
    items: Vec<Panel>,
    /// First number; none for dots.
    first: Option<u32>,
    gap: Option<f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Image {
    /// Position in [`Document::files`].
    image: usize,
    /// What it shows. Decoration has an empty one.
    description: Option<String>,
    width: Option<f32>,
    height: Option<f32>,
    align: Option<Align>,
}

/// A workbook or presentation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    /// Position in [`Document::files`].
    file: usize,
    /// File extension, for content that does not show what it is.
    format: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sheet {
    source: Source,
    name: Option<String>,
    range: Option<String>,
    header_rows: Option<u32>,
    width: Option<f32>,
    align: Option<Align>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Slide {
    source: Source,
    /// From 1.
    number: usize,
    width: Option<f32>,
    height: Option<f32>,
    align: Option<Align>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ChartKind {
    Columns,
    Bars,
    Lines,
    Areas,
    Pie,
    Doughnut,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Legend {
    None,
    Left,
    Top,
    Right,
    Bottom,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chart {
    kind: ChartKind,
    categories: Vec<String>,
    #[serde(default)]
    series: Vec<Series>,
    title: Option<String>,
    description: Option<String>,
    category_title: Option<String>,
    value_title: Option<String>,
    legend: Option<Legend>,
    colors: Option<Vec<Color>>,
    #[serde(default)]
    stacked: bool,
    #[serde(default)]
    labels: bool,
    format: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
    style: Option<Style>,
    width: Option<f32>,
    height: Option<f32>,
    align: Option<Align>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Series {
    name: String,
    values: Vec<Option<f64>>,
}

#[derive(Clone, Copy, Deserialize)]
enum CodeKind {
    #[serde(rename = "qr")]
    Qr,
    #[serde(rename = "code_128")]
    Code128,
    #[serde(rename = "ean_13")]
    Ean13,
    #[serde(rename = "ean_8")]
    Ean8,
    #[serde(rename = "upc_a")]
    UpcA,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Correction {
    Low,
    Medium,
    Quartile,
    High,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    kind: CodeKind,
    content: String,
    correction: Option<Correction>,
    width: Option<f32>,
    height: Option<f32>,
    color: Option<Color>,
    #[serde(default)]
    without_text: bool,
    align: Option<Align>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    width: f32,
    color: Color,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contents {
    levels: Option<u8>,
}

/// What was read of files, by their number and the format that was asked for.
type Known<T> = HashMap<(usize, Option<String>), Arc<T>>;

/// Files that every place with the same number shares.
pub(crate) struct Files<'e> {
    engine: &'e Engine,
    now: Option<Moment>,
    all: Vec<Arc<[u8]>>,
    books: RefCell<Known<out::Workbook>>,
    presentations: RefCell<Known<out::Presentation>>,
    found: RefCell<Diagnostics>,
}

impl<'e> Files<'e> {
    /// Divides what follows each other.
    fn new(engine: &'e Engine, lengths: &[usize], mut bytes: &[u8]) -> Result<Self, Value> {
        let mut all = Vec::with_capacity(lengths.len());
        for length in lengths {
            let split = bytes.split_at_checked(*length);
            let short = || wrong("the files are shorter than their lengths say");
            let (file, after) = split.ok_or_else(short)?;
            all.push(file.into());
            bytes = after;
        }
        if !bytes.is_empty() {
            return Err(wrong("the files are longer than their lengths say"));
        }
        Ok(Self {
            engine,
            now: None,
            all,
            books: RefCell::default(),
            presentations: RefCell::default(),
            found: RefCell::default(),
        })
    }

    fn get(&self, number: usize) -> Result<&Arc<[u8]>, Value> {
        let file = self.all.get(number);
        file.ok_or_else(|| wrong("a file is missing"))
    }

    /// Reads a file once. `known` has those that were read before.
    fn read<T>(
        &self,
        own: &Source,
        known: &RefCell<Known<T>>,
        read: impl FnOnce(&Engine, &[u8], &ConvertOptions) -> foliarch::Result<(T, Diagnostics)>,
    ) -> Result<Arc<T>, Value> {
        let key = (own.file, own.format.clone());
        if let Some(known) = known.borrow().get(&key) {
            return Ok(known.clone());
        }
        let mut options = ConvertOptions::new(Format::Pdf);
        options.now = self.now;
        if let Some(format) = &own.format {
            let format = Format::from_extension(format);
            options.from = Some(format.ok_or_else(|| wrong("format has a wrong value"))?);
        }
        let file = self.get(own.file)?;
        let (read, found) = read(self.engine, file, &options).map_err(|error| failed(&error))?;
        self.found.borrow_mut().extend(found);
        let read = Arc::new(read);
        known.borrow_mut().insert(key, read.clone());
        Ok(read)
    }
}

/// Gives a document or a part what both can have.
macro_rules! with_pages {
    ($target:ident, $own:expr, $files:expr) => {{
        if let Some(page) = $own.page {
            $target = $target.page(page.build());
        }
        if let Some(header) = $own.header {
            $target = $target.header(header.build($files)?);
        }
        if let Some(footer) = $own.footer {
            $target = $target.footer(footer.build($files)?);
        }
        if let Some(header) = $own.first_header {
            $target = $target.first_header(header.build($files)?);
        }
        if let Some(footer) = $own.first_footer {
            $target = $target.first_footer(footer.build($files)?);
        }
        if let Some(layer) = $own.behind {
            $target = $target.behind(layer.build($files)?);
        }
        if let Some(layer) = $own.in_front {
            $target = $target.in_front(layer.build($files)?);
        }
        for element in $own.content {
            $target = $target.with(element.build($files)?);
        }
    }};
}

impl Page {
    fn build(self) -> out::Page {
        let [vertical, horizontal] = self.margins;
        let page = match self.height {
            Some(height) => out::Page::new(self.width, height),
            None => out::Page::continuous(self.width),
        };
        page.margins(vertical, horizontal)
    }
}

impl Document {
    /// The document for the engine, and what is lost of the workbooks and presentations in it.
    /// `bytes` has the files.
    pub fn build(
        self,
        engine: &Engine,
        bytes: &[u8],
    ) -> Result<(out::Document, Diagnostics), Value> {
        let mut files = Files::new(engine, &self.files, bytes)?;
        files.now = match &self.now {
            Some(now) => Some(Moment::parse(now).ok_or_else(|| wrong("now has a wrong value"))?),
            None => None,
        };
        let mut document = out::Document::new();
        document = set(document, self.title, out::Document::title);
        document = set(document, self.author, out::Document::author);
        document = set(document, self.language, out::Document::language);
        document = document.standards(
            standards(self.standards.as_deref(), self.now.as_deref()).map_err(|own| wrong(&own))?,
        );
        if self.style.is_some() {
            document = document.style(styled!(out::Style::new(), self.style));
        }
        for (level, style) in (1..=u8::MAX).zip(self.headings) {
            document = document.heading_style(level, styled!(out::Style::new(), style));
        }
        document = set(document, self.gap, out::Document::gap);
        document = when(document, self.right_to_left, out::Document::right_to_left);
        document = when(document, self.show_boxes, out::Document::show_boxes);
        with_pages!(document, self, &files);
        for part in self.parts {
            document = document.part(part.build(&files)?);
        }
        Ok((document, files.found.into_inner()))
    }
}

impl Part {
    fn build(self, files: &Files) -> Result<out::Part, Value> {
        let mut part = out::Part::new();
        with_pages!(part, self, files);
        Ok(set(part, self.first_number, out::Part::number_from))
    }
}

impl Layer {
    fn build(self, files: &Files) -> Result<out::Layer, Value> {
        Ok(out::Layer::new(self.content.build(files)?).turn(self.turn))
    }
}

impl Element {
    fn build(self, files: &Files) -> Result<out::Element, Value> {
        Ok(match self {
            Self::Text(own) => own.build().into(),
            Self::Panel(own) => own.build(files)?.into(),
            Self::Row(own) => own.build(files)?.into(),
            Self::Table(own) => own.build(files)?.into(),
            Self::List(own) => own.build(files)?.into(),
            Self::Image(own) => own.build(files)?.into(),
            Self::Chart(own) => own.build().into(),
            Self::Code(own) => own.build().into(),
            Self::Line(own) => out::Line::new(own.width, own.color.into()).into(),
            Self::Contents(own) => {
                let contents = out::Contents::new();
                set(contents, own.levels, out::Contents::levels).into()
            }
            Self::Figure(own) => own.build(files)?.into(),
            Self::Wrap(own) => own.build(files)?.into(),
            Self::Sheet(own) => own.build(files)?.into(),
            Self::Slide(own) => own.build(files)?.into(),
            Self::Space(points) => out::Element::Space(points),
            Self::PageBreak => out::Element::PageBreak,
            Self::PageBreakUnless(points) => out::Element::PageBreakUnless(points),
        })
    }
}

impl Text {
    fn build(self) -> out::Text {
        let text = self.spans.into_iter().map(Span::build);
        let text = text.fold(out::Text::default(), out::Text::span);
        let text = styled!(text, self.style);
        let text = set(text, self.align, |text, align| match align {
            Align::Left => text.left(),
            Align::Center => text.center(),
            Align::Right => text.right(),
            Align::Justify => text.justify(),
        });
        let text = set(text, self.line_height, out::Text::line_height);
        let text = when(text, self.keep_with_next, out::Text::keep_with_next);
        let text = set(text, self.heading, out::Text::heading);
        set(text, self.anchor, out::Text::anchor)
    }
}

impl Span {
    fn build(self) -> out::Span {
        let span = match self.field {
            None => out::Span::new(self.text),
            Some(Field::PageNumber) => out::Span::page_number(),
            Some(Field::PageCount) => out::Span::page_count(),
        };
        let span = styled!(span, self.style);
        let span = set(span, self.link, out::Span::link);
        let span = set(span, self.link_to, out::Span::link_to);
        let span = when(span, self.superscript, out::Span::superscript);
        when(span, self.subscript, out::Span::subscript)
    }
}

impl Panel {
    fn build(self, files: &Files) -> Result<out::Panel, Value> {
        let mut panel = out::Panel::new();
        for element in self.content {
            panel = panel.with(element.build(files)?);
        }
        let panel = set(panel, self.padding, |panel, [vertical, horizontal]| {
            panel.padding(vertical, horizontal)
        });
        let panel = set(panel, self.background, |panel, color| {
            panel.background(color.into())
        });
        let panel = set(panel, self.border, |panel, line| {
            panel.border(line.width, line.color.into())
        });
        let panel = set(panel, self.round, out::Panel::round);
        let panel = set(panel, self.height, out::Panel::height);
        let panel = set(panel, self.align, |panel, align| match align {
            Place::Middle => panel.middle(),
            Place::Bottom => panel.bottom(),
        });
        let panel = set(panel, self.gap, out::Panel::gap);
        let panel = set(panel, self.width, out::Panel::width);
        let panel = aligned!(panel, self.across);
        let panel = set(panel, self.ratio, out::Panel::ratio);
        let panel = set(panel, self.shadow, |panel, own| {
            let [right, down] = own.offset;
            let shadow = out::Shadow::new().offset(right, down).blur(own.blur);
            panel.shadow(shadow.color(own.color.into(), own.opacity))
        });
        let panel = set(panel, self.right_to_left, |panel, rtl| match rtl {
            true => panel.right_to_left(),
            false => panel.left_to_right(),
        });
        Ok(when(panel, self.keep_together, out::Panel::keep_together))
    }
}

impl Row {
    fn build(self, files: &Files) -> Result<out::Row, Value> {
        let mut row = out::Row::new();
        for (track, panel) in self.parts {
            let panel = panel.build(files)?;
            row = match track {
                Track::Fixed(points) => row.fixed(points, panel),
                Track::Share(share) => row.share(share, panel),
            };
        }
        let row = set(row, self.gap, out::Row::gap);
        let row = set(row, self.line, |row, line| {
            row.line(line.width, line.color.into())
        });
        Ok(when(row, self.keep_together, out::Row::keep_together))
    }
}

impl Table {
    fn build(self, files: &Files) -> Result<out::Table, Value> {
        let columns = self.columns.into_iter().map(|column| {
            let own = match column.width {
                Track::Fixed(points) => out::Column::fixed(points),
                Track::Share(share) => out::Column::share(share),
            };
            match column.align {
                Some(Align::Center) => own.center(),
                Some(Align::Right) => own.right(),
                _ => own,
            }
        });
        let mut table = out::Table::new(columns);
        for row in self.header {
            table = table.header(cells(row, files)?);
        }
        for row in self.rows {
            table = table.row(cells(row, files)?);
        }
        for row in self.footer {
            table = table.footer(cells(row, files)?);
        }
        if self.header_style.is_some() {
            // The usual one is bold.
            table = table.header_style(styled!(out::Style::new().bold(), self.header_style));
        }
        let table = set(table, self.header_background, |table, color| {
            table.header_background(color.into())
        });
        let table = set(table, self.stripes, |table, color| {
            table.stripes(color.into())
        });
        let table = set(table, self.lines, |table, line| {
            table.lines(line.width, line.color.into())
        });
        let table = set(table, self.grid, |table, line| {
            table.grid(line.width, line.color.into())
        });
        let table = set(table, self.padding, |table, [vertical, horizontal]| {
            table.padding(vertical, horizontal)
        });
        Ok(when(table, self.divide_rows, out::Table::divide_rows))
    }
}

fn cells(row: Vec<Cell>, files: &Files) -> Result<Vec<out::Cell>, Value> {
    let cells = row.into_iter().map(|cell| {
        let own = out::Cell::new(cell.content.build(files)?);
        let own = set(own, cell.columns, out::Cell::columns);
        Ok(set(own, cell.rows, out::Cell::rows))
    });
    cells.collect()
}

impl List {
    fn build(self, files: &Files) -> Result<out::List, Value> {
        let mut list = match self.first {
            Some(first) => out::List::numbers_from(first),
            None => out::List::bullets(),
        };
        for item in self.items {
            list = list.item(item.build(files)?);
        }
        Ok(set(list, self.gap, out::List::gap))
    }
}

impl Figure {
    fn build(self, files: &Files) -> Result<out::Figure, Value> {
        let mut figure = out::Figure::new(self.content.build(files)?);
        for layer in self.behind {
            figure = figure.behind(layer.build(files)?);
        }
        for layer in self.in_front {
            figure = figure.in_front(layer.build(files)?);
        }
        let figure = set(figure, self.width, out::Figure::width);
        let figure = set(figure, self.height, out::Figure::height);
        let figure = set(figure, self.turn, out::Figure::turn);
        let figure = set(figure, self.scale, out::Figure::scale);
        let figure = when(figure, self.mirror, out::Figure::mirror);
        let figure = set(figure, self.shift, |figure, [right, down]| {
            figure.shift(right, down)
        });
        let figure = when(figure, self.fit, out::Figure::fit);
        Ok(aligned!(figure, self.align))
    }
}

impl Wrap {
    fn build(self, files: &Files) -> Result<out::Wrap, Value> {
        let mut wrap = out::Wrap::new();
        for item in self.items {
            wrap = wrap.item(item.build(files)?);
        }
        let wrap = set(wrap, self.gap, |wrap, [across, down]| {
            wrap.gap(across, down)
        });
        let wrap = set(wrap, self.place, |wrap, place| match place {
            Place::Middle => wrap.middle(),
            Place::Bottom => wrap.bottom(),
        });
        Ok(aligned!(wrap, self.align))
    }
}

impl Image {
    fn build(self, files: &Files) -> Result<out::Image, Value> {
        let data = files.get(self.image)?;
        let image = out::Image::new(data.clone());
        let image = set(image, self.description, out::Image::description);
        let image = set(image, self.width, out::Image::width);
        let image = set(image, self.height, out::Image::height);
        Ok(aligned!(image, self.align))
    }
}

impl Sheet {
    fn build(self, files: &Files) -> Result<out::Sheet, Value> {
        let book = files.read(&self.source, &files.books, Engine::read_workbook)?;
        let sheet = set(out::Sheet::new(book), self.name, out::Sheet::name);
        let sheet = set(sheet, self.range, out::Sheet::range);
        let sheet = set(sheet, self.header_rows, out::Sheet::header_rows);
        let sheet = set(sheet, self.width, out::Sheet::width);
        Ok(aligned!(sheet, self.align))
    }
}

impl Slide {
    fn build(self, files: &Files) -> Result<out::Slide, Value> {
        let all = files.read(
            &self.source,
            &files.presentations,
            Engine::read_presentation,
        )?;
        let slide = set(
            out::Slide::new(all, self.number),
            self.width,
            out::Slide::width,
        );
        let slide = set(slide, self.height, out::Slide::height);
        Ok(aligned!(slide, self.align))
    }
}

impl Chart {
    fn build(self) -> out::Chart {
        let names = self.categories;
        let chart = match self.kind {
            ChartKind::Columns => out::Chart::columns(names),
            ChartKind::Bars => out::Chart::bars(names),
            ChartKind::Lines => out::Chart::lines(names),
            ChartKind::Areas => out::Chart::areas(names),
            ChartKind::Pie => out::Chart::pie(names),
            ChartKind::Doughnut => out::Chart::doughnut(names),
        };
        let add = |chart: out::Chart, series: Series| chart.series(series.name, series.values);
        let chart = self.series.into_iter().fold(chart, add);
        let chart = set(chart, self.title, out::Chart::title);
        let chart = set(chart, self.description, out::Chart::description);
        let chart = set(chart, self.category_title, out::Chart::category_title);
        let chart = set(chart, self.value_title, out::Chart::value_title);
        let chart = set(chart, self.legend, |chart, legend| match legend {
            Legend::None => chart.without_legend(),
            Legend::Left => chart.legend(out::Side::Left),
            Legend::Top => chart.legend(out::Side::Top),
            Legend::Right => chart.legend(out::Side::Right),
            Legend::Bottom => chart.legend(out::Side::Bottom),
        });
        let chart = set(chart, self.colors, |chart, colors| {
            chart.colors(colors.into_iter().map(Into::into))
        });
        let chart = when(chart, self.stacked, out::Chart::stacked);
        let chart = when(chart, self.labels, out::Chart::labels);
        let chart = set(chart, self.format, out::Chart::format);
        let chart = set(chart, self.min, out::Chart::min);
        let chart = set(chart, self.max, out::Chart::max);
        let chart = when(chart, self.style.is_some(), |chart| {
            chart.style(styled!(out::Style::new(), self.style))
        });
        let chart = set(chart, self.width, out::Chart::width);
        let chart = set(chart, self.height, out::Chart::height);
        aligned!(chart, self.align)
    }
}

impl Code {
    fn build(self) -> out::Code {
        let code = match self.kind {
            CodeKind::Qr => out::Code::qr(self.content),
            CodeKind::Code128 => out::Code::code_128(self.content),
            CodeKind::Ean13 => out::Code::ean_13(self.content),
            CodeKind::Ean8 => out::Code::ean_8(self.content),
            CodeKind::UpcA => out::Code::upc_a(self.content),
        };
        let code = set(code, self.correction, |code, correction| {
            code.correction(match correction {
                Correction::Low => out::Correction::Low,
                Correction::Medium => out::Correction::Medium,
                Correction::Quartile => out::Correction::Quartile,
                Correction::High => out::Correction::High,
            })
        });
        let code = set(code, self.width, out::Code::width);
        let code = set(code, self.height, out::Code::height);
        let code = set(code, self.color, |code, color| code.color(color.into()));
        let code = when(code, self.without_text, out::Code::without_text);
        aligned!(code, self.align)
    }
}
