//! Turns a described document into the model that the layout takes.
//!
//! Widths are worked out here, from the page down to the innermost part, so
//! that content without room is an error instead of a page that looks wrong.
//! Heights and pages are up to the layout. Boxes and rows with parts side by
//! side become tables, whose rows the layout can divide between pages.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use foliarch_core::drawing::{
    Drawing, DrawingContent, HorizontalAnchor, Offset, Picture, Placement, Shape, Stroke, TextBox,
    TextFit, VerticalAnchor, Wrap,
};
use foliarch_core::geometry::{WHOLE, rectangle};
use foliarch_core::word::{
    Alignment, Block, Border, BorderStyle, Borders, CellMargins, CellProps, EdgeTab, Inline,
    LabelSuffix, LineSpacing, LinkTarget, List as Numbers, ListLevel, NumberFormat, PageGeometry,
    PageObject, Paragraph, ParagraphProps, ParagraphSpace, Rgb, RoundBox, RowHeight, Run, RunProps,
    Section, Table as Grid, TableCell, TableProps, TableRow, TextDirection, VerticalMerge, Width,
    WordDocument,
};
use foliarch_core::{Error, Result, Twips};

use super::Document;
use super::chart::Chart;
use super::code::Code;
use super::element::{Contents, Element, Image, Layer, Line, List, Panel, Row, Track};
use super::table::{Cell, Table};
use super::text::Text;

/// Longest length: 91 inches, as in the readers of documents.
const MAX_LENGTH: f32 = 131_040.0;
/// Content inside of content, at most.
const MAX_DEPTH: usize = 30;
/// Indent of each level in a table of contents.
const LEVEL_INDENT: i32 = 280;
/// Smallest width and height for content.
const MIN_SIDE: i32 = 20;
/// Smallest width and height of a chart.
const MIN_CHART: i32 = 800;

/// A length in points, which has to be positive.
pub(crate) fn length(points: f32) -> Twips {
    Twips((points * 20.0).round().clamp(0.0, MAX_LENGTH) as i32)
}

/// Size of letters in points.
pub(crate) fn size(points: f32) -> Twips {
    length(points).max(Twips(20))
}

fn wrong<T>(message: impl ToString) -> Result<T> {
    Err(Error::invalid("document", message))
}

/// A heading as a table of contents shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Heading {
    level: u8,
    text: String,
    /// Number of its page, once it is known.
    pub page: usize,
}

impl Heading {
    /// Bookmark of a heading, by its number in the document.
    pub fn bookmark(index: usize) -> String {
        format!("_heading{index}")
    }
}

/// What content takes from the place where it stands.
#[derive(Clone)]
struct Place {
    width: i32,
    /// Most that fits on one page.
    height: i32,
    /// Distance from the left edge, for content of lists.
    indent: i32,
    run: RunProps,
    alignment: Option<Alignment>,
    gap: i32,
    depth: usize,
    /// Number of lists with dots around it.
    bullets: usize,
    /// Whether it is directly in the document, where pages can end.
    is_body: bool,
    is_margin: bool,
}

impl Place {
    fn inside(&self, width: i32, height: i32) -> Result<Self> {
        if self.depth == MAX_DEPTH {
            return wrong(format!("content is nested more than {MAX_DEPTH} times"));
        }
        if width.min(height) < MIN_SIDE {
            return wrong("a box or cell has no room for its content");
        }
        Ok(Self {
            width,
            height,
            indent: 0,
            depth: self.depth + 1,
            is_body: false,
            ..self.clone()
        })
    }
}

/// A document with what the next attempt needs to know.
pub(crate) struct Built {
    pub doc: WordDocument,
    pub headings: Vec<Heading>,
    /// Whether it shows the pages of its headings.
    pub shows_pages: bool,
}

struct Builder<'r> {
    document: &'r Document,
    /// Headings that tables of contents show.
    known: &'r [Heading],
    headings: Vec<Heading>,
    shows_pages: bool,
    lists: HashMap<u32, Numbers>,
    anchors: HashSet<&'r str>,
    targets: Vec<&'r str>,
}

pub(crate) fn build<'r>(document: &'r Document, known: &'r [Heading]) -> Result<Built> {
    let mut builder = Builder {
        document,
        known,
        headings: Vec::new(),
        shows_pages: false,
        lists: HashMap::new(),
        anchors: HashSet::new(),
        targets: Vec::new(),
    };
    let geometry = document.page.geometry();
    let width = geometry.width - geometry.left - geometry.right;
    let height = geometry.height - geometry.top - geometry.bottom;
    let gap = length(document.gap);
    let body = Place {
        width: width.0,
        height: height.0,
        indent: 0,
        run: RunProps::default(),
        alignment: None,
        gap: gap.0,
        depth: 0,
        bullets: 0,
        is_body: true,
        is_margin: false,
    };
    if body.width.min(body.height) < MIN_SIDE {
        return wrong("the margins leave no room on the page");
    }
    let margin = Place {
        is_body: false,
        is_margin: true,
        ..body.clone()
    };
    let mut section = Section {
        page: geometry,
        ..Section::default()
    };
    section.margin_room.header_gap = gap;
    section.margin_room.footer_gap = gap;
    // It belongs to a paragraph without height in the header, which is drawn first.
    let behind = match &document.behind {
        Some(layer) => {
            let drawing = builder.layer(layer, true, &geometry, &margin)?;
            let mut block = thin(Twips(1), |_| {});
            if let Block::Paragraph(paragraph) = &mut block {
                paragraph.runs = vec![object(drawing)];
            }
            vec![block]
        }
        None => Vec::new(),
    };
    let at_edge =
        |builder: &mut Builder<'r>, panel: Option<&'r Panel>, above: &[Block]| -> Result<_> {
            let mut blocks = above.to_vec();
            if let Some(panel) = panel {
                blocks.append(&mut builder.panel(panel, &margin)?);
            }
            Ok((!blocks.is_empty()).then(|| Arc::new(blocks)))
        };
    let [first_header, first_footer] = &document.first;
    section.title_page = document.first.iter().any(Option::is_some);
    let headers = &mut section.headers;
    headers.default = at_edge(&mut builder, document.header.as_ref(), &behind)?;
    headers.first = match first_header {
        Some(own) => at_edge(&mut builder, Some(own), &behind)?,
        None => headers.default.clone(),
    };
    section.blocks = builder.stack(&document.content, &body)?;
    let footers = &mut section.footers;
    footers.default = at_edge(&mut builder, document.footer.as_ref(), &[])?;
    footers.first = match first_footer {
        Some(own) => at_edge(&mut builder, Some(own), &[])?,
        None => footers.default.clone(),
    };
    let mut page_objects = Vec::new();
    if let Some(layer) = &document.in_front {
        let drawing = Arc::new(builder.layer(layer, false, &geometry, &margin)?);
        page_objects.push(PageObject {
            page: None,
            drawing,
        });
    }
    if let Some(target) = builder
        .targets
        .iter()
        .find(|t| !builder.anchors.contains(*t))
    {
        return wrong(format!(
            "a link goes to the anchor `{target}`, which no text has"
        ));
    }

    let mut doc = WordDocument {
        lists: builder.lists,
        sections: vec![section],
        page_objects,
        ..WordDocument::default()
    };
    doc.metadata = document.metadata();
    // The layout of Word 2013 and later: tables start at the margin.
    doc.settings.compatibility_mode = 15;
    doc.settings.cells_are_boxes = true;
    doc.styles.default_run = document.style.run.clone();
    doc.styles.default_run.language = document.language.clone();
    Ok(Built {
        doc,
        headings: builder.headings,
        shows_pages: builder.shows_pages,
    })
}

impl<'r> Builder<'r> {
    /// Content one below the other.
    fn stack(&mut self, elements: &'r [Element], place: &Place) -> Result<Vec<Block>> {
        let mut blocks: Vec<Block> = Vec::new();
        // Space that the next element needs above it, besides the usual one.
        let mut more = 0;
        let mut breaks = false;
        for element in elements {
            let is_heading = matches!(element, Element::Text(text) if text.heading.is_some());
            let mut own = match element {
                Element::Text(text) => vec![Block::Paragraph(self.text(text, place)?)],
                Element::Panel(panel) => self.panel(panel, place)?,
                Element::Row(row) => self.row(row, place)?,
                Element::Table(table) => self.table(table, place)?,
                Element::List(list) => self.list(list, place)?,
                Element::Image(image) => vec![Block::Paragraph(self.image(image, place)?)],
                Element::Chart(chart) => vec![Block::Paragraph(self.chart(chart, place)?)],
                Element::Code(code) => vec![Block::Paragraph(self.code(code, place)?)],
                Element::Line(line) => vec![Block::Paragraph(horizontal(*line, place))],
                Element::Contents(contents) => self.contents(*contents, place),
                Element::Space(points) => {
                    more += length(*points).0;
                    continue;
                }
                Element::PageBreak if place.is_body => {
                    (more, breaks) = (0, true);
                    continue;
                }
                Element::PageBreak => {
                    return wrong("a page break is inside of other content");
                }
            };
            if own.is_empty() {
                continue;
            }
            if breaks || blocks.is_empty() {
                // Only space that was asked for is at the top.
                if more > 0 {
                    own.insert(0, space(Twips(more)));
                }
            } else {
                let gap = if is_heading { place.gap * 2 } else { place.gap };
                set_apart(&mut blocks, Twips(gap.saturating_add(more)));
            }
            if breaks {
                match own.first_mut().and_then(first_paragraph) {
                    Some(paragraph) => paragraph.props.page_break_before = Some(true),
                    None => own.insert(
                        0,
                        thin(Twips(1), |props| props.page_break_before = Some(true)),
                    ),
                }
            }
            (more, breaks) = (0, false);
            blocks.append(&mut own);
        }
        Ok(blocks)
    }

    fn text(&mut self, text: &'r Text, place: &Place) -> Result<Paragraph> {
        let mut run = place.run.clone();
        if let Some(level) = text.heading {
            let styles = &self.document.headings;
            run.overlay(&styles[usize::from(level - 1).min(styles.len() - 1)].run);
        }
        run.overlay(&text.run);
        let mut paragraph = Paragraph {
            props: ParagraphProps {
                alignment: text.alignment.or(place.alignment),
                indent_start: Some(Twips(place.indent)),
                keep_next: text.keep_next.then_some(true),
                widow_control: Some(true),
                ..ParagraphProps::default()
            },
            mark: run.clone(),
            ..Paragraph::default()
        };
        if let Some(spacing) = text.line_height {
            paragraph.props.line_height = spacing.into();
        }
        // A heading at the edge of the page would be one on every page.
        if let Some(level) = text.heading.filter(|_| !place.is_margin) {
            paragraph.props.outline_level = Some(level - 1);
            paragraph.props.keep_next = Some(true);
            let bookmark = Heading::bookmark(self.headings.len());
            paragraph.bookmarks.push(bookmark);
            self.headings.push(Heading {
                level,
                text: text.plain(),
                page: 0,
            });
        }
        if let Some(anchor) = &text.anchor {
            if !self.anchors.insert(anchor) {
                return wrong(format!("two texts have the anchor `{anchor}`"));
            }
            paragraph.bookmarks.push(anchor.clone());
        }
        for span in &text.spans {
            let mut props = run.clone();
            props.overlay(&span.run);
            if let Some(LinkTarget::Bookmark(target)) = span.link.as_deref() {
                self.targets.push(target);
            }
            paragraph.runs.push(Run {
                props,
                link: span.link.clone(),
                content: span.content.clone(),
                ..Run::default()
            });
        }
        Ok(paragraph)
    }

    fn layer(
        &mut self,
        layer: &'r Layer,
        behind_text: bool,
        page: &PageGeometry,
        place: &Place,
    ) -> Result<Drawing> {
        let turn = if layer.turn.is_finite() {
            layer.turn % 360.0
        } else {
            0.0
        };
        let [across, down] = [page.width, page.height].map(|side| side.0 as f32);
        // Turned content is as wide as the page is along its lines.
        let (sin, cos) = turn.to_radians().sin_cos();
        let (sin, cos) = (sin.abs().max(1e-6), cos.abs().max(1e-6));
        let width = (across / cos).min(down / sin) as i32;
        let height = (across / sin).min(down / cos) as i32;

        let panel = &layer.content;
        let [vertical, horizontal] = panel.padding.unwrap_or_default().map(length);
        let inner = place.inside(width - 2 * horizontal.0, height - 2 * vertical.0)?;
        let inner = Place {
            gap: panel.gap.map_or(place.gap, |gap| length(gap).0),
            ..inner
        };
        let text = TextBox {
            blocks: self.stack(&panel.content, &inner)?.into(),
            before: Vec::new(),
            continues: false,
            area: WHOLE,
            insets: [horizontal, vertical, horizontal, vertical],
            direction: TextDirection::Horizontal,
            stays_upright: false,
            rotation: 0.0,
            clips: false,
            align: panel.align.unwrap_or_default(),
            place: None,
            columns: None,
            fit: TextFit::Spill,
            color: None,
            warp: None,
        };
        let background = panel.background.map(Into::into);
        let line = panel.border.filter(|(width, _)| length(*width).0 > 0);
        let line = line.map(|(width, color)| Stroke::solid(color, length(width).0 as f32));
        let content = DrawingContent::Shape(Shape {
            outlines: rectangle().outlines(background.as_ref(), (line, [None; 2])),
            text: Some(text),
            ..Shape::default()
        });
        Ok(Drawing {
            rotation: turn,
            placement: Some(Placement {
                horizontal: (HorizontalAnchor::Page, Offset::Center),
                vertical: (VerticalAnchor::Page, Offset::Center),
                relative_width: None,
                relative_height: None,
                wrap: Wrap::None,
                distance: [Twips::ZERO; 4],
                behind_text,
                order: i64::from(!behind_text),
            }),
            ..Drawing::new(content, Twips(width), Twips(height))
        })
    }

    fn panel(&mut self, panel: &'r Panel, place: &Place) -> Result<Vec<Block>> {
        let is_plain = panel.padding.is_none()
            && panel.radius.is_none()
            && panel.height.is_none()
            && panel.background.is_none()
            && panel.border.is_none()
            && !panel.whole;
        if is_plain {
            if place.depth == MAX_DEPTH {
                return place.inside(place.width, place.height).map(|_| Vec::new());
            }
            let place = Place {
                gap: panel.gap.map_or(place.gap, |gap| length(gap).0),
                depth: place.depth + 1,
                ..place.clone()
            };
            return self.stack(&panel.content, &place);
        }
        let width = place.width - place.indent;
        let cell = self.cell(panel, width, [0.0, 0.0], place)?;
        let cells = vec![cell];
        let row = TableRow {
            height: least_height([panel], &cells),
            cant_split: panel.whole,
            cells,
            ..TableRow::default()
        };
        Ok(vec![grid(vec![width], vec![row], place.indent)])
    }

    /// A cell with the content and the look of a box.
    fn cell(
        &mut self,
        panel: &'r Panel,
        width: i32,
        padding: [f32; 2],
        place: &Place,
    ) -> Result<TableCell> {
        let [vertical, horizontal] = panel.padding.unwrap_or(padding).map(length);
        let border = panel.border.map(|(width, color)| border(width, color));
        let line = border.map_or(0, |border| border.width.0);
        let radius = panel.radius.map_or(Twips::ZERO, length);
        let round = (radius > Twips::ZERO).then(|| RoundBox {
            radius,
            line: border.map(|border| (border.width, border.color)),
        });
        // The line around round corners is inside of the edges. The layout does
        // not know that it takes room.
        let (border, own) = match round {
            Some(_) => (None, line),
            None => (border, 0),
        };
        let vertical = vertical + Twips(own);
        let line = line - own;
        let horizontal = horizontal.max(Twips(own));
        // The text also keeps off the half of a border that is inside. Above and
        // below it keeps off all of it.
        let side = horizontal.0.max(line / 2);
        let height = place.height - 2 * (vertical.0 + line);
        let mut inner = place.inside(width - 2 * side, height)?;
        inner.gap = panel.gap.map_or(place.gap, |gap| length(gap).0);
        Ok(TableCell {
            grid_span: 1,
            props: CellProps {
                borders: Borders {
                    top: border,
                    start: border,
                    bottom: border,
                    end: border,
                    ..Borders::default()
                },
                margins: margins(vertical, horizontal),
                background: panel.background.map(Some),
                align: panel.align,
                round,
                ..CellProps::default()
            },
            blocks: self.stack(&panel.content, &inner)?,
            ..TableCell::default()
        })
    }

    /// A cell of a table around a box, which keeps its own look.
    fn box_inside(
        &mut self,
        panel: &'r Panel,
        width: i32,
        padding: [f32; 2],
        place: &Place,
    ) -> Result<TableCell> {
        let [vertical, horizontal] = padding.map(length);
        let inner = place.inside(width - 2 * horizontal.0, place.height - 2 * vertical.0)?;
        Ok(TableCell {
            props: CellProps {
                margins: margins(vertical, horizontal),
                align: panel.align,
                ..CellProps::default()
            },
            blocks: self.panel(panel, &inner)?,
            ..blank()
        })
    }

    fn row(&mut self, row: &'r Row, place: &Place) -> Result<Vec<Block>> {
        if row.parts.is_empty() {
            return Ok(Vec::new());
        }
        let gap = length(row.gap).0;
        let gaps = gap.saturating_mul(row.parts.len() as i32 - 1);
        let tracks = row.parts.iter().map(|(track, _)| *track);
        let widths = divide(place.width - place.indent, gaps, tracks)?;
        let (mut columns, mut cells) = (Vec::new(), Vec::new());
        for ((_, panel), width) in row.parts.iter().zip(widths) {
            if gap > 0 && !cells.is_empty() {
                columns.push(gap);
                cells.push(blank());
            }
            columns.push(width);
            cells.push(self.cell(panel, width, [0.0, 0.0], place)?);
        }
        let row = TableRow {
            height: least_height(row.parts.iter().map(|(_, panel)| panel), &cells),
            cant_split: row.whole,
            cells,
            ..TableRow::default()
        };
        Ok(vec![grid(columns, vec![row], place.indent)])
    }

    fn table(&mut self, table: &'r Table, place: &Place) -> Result<Vec<Block>> {
        let tracks = table.columns.iter().map(|column| column.track);
        let widths = divide(place.width - place.indent, 0, tracks)?;
        let mut rows = Vec::with_capacity(table.header.len() + table.rows.len());
        let mut styled = place.clone();
        styled.run.overlay(&table.header_style.run);
        // Rows that a cell above still covers, and how many columns it has.
        let mut covered = vec![(0, 0); widths.len()];
        for cells in &table.header {
            let mut row = self.table_row(table, cells, &widths, &mut covered, &styled)?;
            row.header = true;
            paint(&mut row, table.header_background);
            rows.push(row);
        }
        if covered.iter().any(|(rows, _)| *rows > 0) {
            return wrong("a cell in the header of a table covers rows below the header");
        }
        for (i, cells) in table.rows.iter().enumerate() {
            let mut row = self.table_row(table, cells, &widths, &mut covered, place)?;
            paint(&mut row, table.stripes.filter(|_| i % 2 == 1));
            rows.push(row);
        }
        if covered.iter().any(|(rows, _)| *rows > 0) {
            return wrong("a cell covers more rows than the table has");
        }
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = grid(widths, rows, place.indent);
        if let Block::Table(own) = &mut out {
            let line = table.lines.map(|(width, color)| border(width, color));
            let around = table.grid.map(|(width, color)| border(width, color));
            own.props.borders = Borders {
                top: around,
                start: around,
                bottom: around.or(line),
                end: around,
                inside_h: around.or(line),
                inside_v: around,
            };
        }
        Ok(vec![out])
    }

    fn table_row(
        &mut self,
        table: &'r Table,
        cells: &'r [Cell],
        widths: &[i32],
        covered: &mut [(usize, usize)],
        place: &Place,
    ) -> Result<TableRow> {
        let mut out = Vec::with_capacity(cells.len());
        let direct = cells.iter().filter(|cell| !is_box_inside(cell));
        let height = |cells: &[TableCell]| least_height(direct.map(|cell| &cell.panel), cells);
        let mut cells = cells.iter();
        let mut at = 0;
        while at < widths.len() {
            let (rows, columns) = covered[at];
            if rows > 0 {
                covered[at].0 -= 1;
                out.push(TableCell {
                    grid_span: columns,
                    vertical_merge: VerticalMerge::Continue,
                    ..blank()
                });
                at += columns;
                continue;
            }
            let Some(cell) = cells.next() else {
                return wrong(format!(
                    "a row of a table has cells for {at} of its {} columns",
                    widths.len()
                ));
            };
            let end = at + cell.columns;
            let is_free = covered.get(at..end);
            if !is_free.is_some_and(|own| own.iter().all(|(rows, _)| *rows == 0)) {
                return wrong("a cell of a table covers more columns than are free");
            }
            let mut place = place.clone();
            place.alignment = Some(table.columns[at].alignment);
            let width = widths[at..end].iter().sum();
            let own = match is_box_inside(cell) {
                true => self.box_inside(&cell.panel, width, table.padding, &place)?,
                false => self.cell(&cell.panel, width, table.padding, &place)?,
            };
            out.push(TableCell {
                grid_span: cell.columns,
                vertical_merge: match cell.rows {
                    1 => VerticalMerge::None,
                    _ => VerticalMerge::Start,
                },
                ..own
            });
            covered[at] = (cell.rows - 1, cell.columns);
            at = end;
        }
        if cells.next().is_some() {
            return wrong(format!(
                "a row of a table has more cells than its {} columns",
                widths.len()
            ));
        }
        Ok(TableRow {
            height: height(&out),
            cant_split: !table.divides_rows,
            cells: out,
            ..TableRow::default()
        })
    }

    fn list(&mut self, list: &'r List, place: &Place) -> Result<Vec<Block>> {
        let letter = self.usual(place).size.unwrap_or(size(10.0)).0 as f32;
        let last = list
            .first
            .map(|first| u64::from(first) + list.items.len() as u64);
        // In sizes of the letters: digits are a bit wider than half of one.
        let label = last.map_or(1.3, |last| 0.9 + 0.6 * last.to_string().len() as f32);
        let label = (letter * label).round() as i32;
        let id = self.lists.len() as u32 + 1;
        self.lists
            .insert(id, numbers(id, list.first, place.bullets));
        let mut inner = place.inside(place.width - place.indent - label, place.height)?;
        inner.width = place.width;
        inner.indent = place.indent + label;
        inner.bullets += usize::from(list.first.is_none());

        let mut blocks = Vec::new();
        for item in &list.items {
            let mut own = self.panel(item, &inner)?;
            let is_free = |p: &Paragraph| p.props.numbering.num_id.is_none();
            // The label is beside the first text or image. Content that cannot
            // have one goes below it.
            let is_empty =
                |block: &Block| matches!(block, Block::Paragraph(p) if p.runs.is_empty());
            let at = own.iter().take_while(|block| is_empty(block)).count();
            if !matches!(own.get(at), Some(Block::Paragraph(p)) if is_free(p)) {
                let empty = Paragraph {
                    mark: place.run.clone(),
                    ..Paragraph::default()
                };
                own.insert(at, Block::Paragraph(empty));
            }
            if let Some(Block::Paragraph(first)) = own.get_mut(at) {
                first.props.numbering.num_id = Some(id);
                first.props.indent_start = Some(Twips(inner.indent));
                first.props.first_line = Some(Twips(-label));
            }
            if !blocks.is_empty() {
                set_apart(&mut blocks, length(list.gap));
            }
            blocks.append(&mut own);
        }
        Ok(blocks)
    }

    fn image(&mut self, image: &Image, place: &Place) -> Result<Paragraph> {
        let Ok(pixels) = imagesize::blob_size(&image.data) else {
            return wrong("an image is not a PNG, JPEG, GIF or WebP file");
        };
        let [width, height] = [pixels.width, pixels.height].map(|side| side.max(1) as f32 * 15.0);
        let room = [place.width - place.indent, place.height].map(|side| side as f32);
        let asked = [image.width, image.height].map(|side| side.map(|side| length(side).0 as f32));
        let natural = match asked {
            [None, None] => 1.0,
            _ => f32::INFINITY,
        };
        let limits = asked
            .into_iter()
            .chain(room.map(Some))
            .zip([width, height, width, height]);
        let scale = limits.filter_map(|(most, side)| Some(most? / side));
        let scale = scale.fold(natural, f32::min);
        let sides = [width, height].map(|side| Twips((side * scale) as i32).max(Twips(1)));
        let content = DrawingContent::Picture(Picture {
            data: image.data.clone(),
            crop: [0.0; 4],
            mirror: [false; 2],
        });
        let drawing = Drawing::new(content, sides[0], sides[1]);
        Ok(alone(drawing, image.alignment, place))
    }

    /// Formatting that text without its own has at a place.
    fn usual(&self, place: &Place) -> RunProps {
        let mut run = self.document.style.run.clone();
        run.overlay(&place.run);
        run
    }

    fn chart(&mut self, chart: &Chart, place: &Place) -> Result<Paragraph> {
        let model = chart.model(&self.usual(place))?;
        let room = place.width - place.indent;
        let width = chart.width.map_or(room, |width| length(width).0.min(room));
        let height = length(chart.height).0.min(place.height);
        if width.min(height) < MIN_CHART {
            return wrong("a chart has no room");
        }
        let content = DrawingContent::Chart(Arc::new(model));
        let drawing = Drawing::new(content, Twips(width), Twips(height));
        Ok(alone(drawing, chart.alignment, place))
    }

    fn code(&mut self, code: &Code, place: &Place) -> Result<Paragraph> {
        let room = [place.width - place.indent, place.height].map(|side| side as f32 / 20.0);
        let canvas = code.draw(room, &self.usual(place))?;
        let [width, height] = canvas.size.map(length);
        let mut drawing = Drawing::new(DrawingContent::Canvas(Arc::new(canvas)), width, height);
        drawing.description = Some(code.content.clone());
        Ok(alone(drawing, code.alignment, place))
    }

    fn contents(&mut self, contents: Contents, place: &Place) -> Vec<Block> {
        self.shows_pages = true;
        let known = self.known.iter().enumerate();
        let shown = known.filter(|(_, heading)| heading.level <= contents.levels);
        let mut blocks = Vec::new();
        for (index, heading) in shown {
            let page = EdgeTab {
                align: Alignment::End,
                indented: true,
                gap: None,
                leader: Some('.'),
            };
            let run = Run {
                props: place.run.clone(),
                link: Some(Arc::new(LinkTarget::Bookmark(Heading::bookmark(index)))),
                content: vec![
                    Inline::Text(heading.text.clone()),
                    Inline::EdgeTab(page),
                    Inline::Text(heading.page.to_string()),
                ],
                ..Run::default()
            };
            let indent = place.indent + LEVEL_INDENT * i32::from(heading.level - 1);
            let mut own = vec![Block::Paragraph(Paragraph {
                props: ParagraphProps {
                    indent_start: Some(Twips(indent)),
                    ..ParagraphProps::default()
                },
                mark: place.run.clone(),
                runs: vec![run],
                ..Paragraph::default()
            })];
            if !blocks.is_empty() {
                set_apart(&mut blocks, Twips(60));
            }
            blocks.append(&mut own);
        }
        blocks
    }
}

/// Whether a cell of a table holds the box of its panel instead of being it: one
/// with round corners, as the row can have a background, and one of its own height
/// over several rows.
fn is_box_inside(cell: &Cell) -> bool {
    cell.panel.radius.is_some() || cell.panel.height.is_some() && cell.rows > 1
}

/// Least height of a row with these boxes in its cells, without the space that the
/// layout adds to it.
fn least_height<'p>(
    panels: impl IntoIterator<Item = &'p Panel>,
    cells: &[TableCell],
) -> Option<RowHeight> {
    let asked = panels.into_iter().filter_map(|panel| panel.height);
    let asked = asked.map(length).max()?;
    let most = |side: fn(&CellProps) -> Option<Twips>| {
        let sides = cells.iter().filter_map(|cell| side(&cell.props));
        sides.max().unwrap_or(Twips::ZERO)
    };
    let around = most(|props| props.margins.top)
        + most(|props| props.margins.bottom)
        + most(|props| props.borders.top.map(|border| border.width));
    Some(RowHeight::AtLeast((asked - around).max(Twips(1))))
}

/// A paragraph that is only this object.
fn alone(drawing: Drawing, alignment: Option<Alignment>, place: &Place) -> Paragraph {
    Paragraph {
        props: ParagraphProps {
            alignment: alignment.or(place.alignment),
            indent_start: Some(Twips(place.indent)),
            ..ParagraphProps::default()
        },
        // The line has no text, so nothing else gives it a height.
        mark: tiny(),
        runs: vec![object(drawing)],
        ..Paragraph::default()
    }
}

fn object(drawing: Drawing) -> Run {
    Run {
        props: tiny(),
        content: vec![Inline::Drawing(Arc::new(drawing))],
        ..Run::default()
    }
}

/// Divides a width between parts. The shares get what the fixed ones and the
/// gaps leave.
fn divide(width: i32, gaps: i32, tracks: impl Iterator<Item = Track> + Clone) -> Result<Vec<i32>> {
    let fixed = tracks.clone().map(|track| match track {
        Track::Fixed(points) => i64::from(length(points).0),
        Track::Share(_) => 0,
    });
    let share = |track: &Track| match track {
        Track::Share(share) if share.is_finite() => f64::from(share.max(0.0)),
        _ => 0.0,
    };
    let shares: f64 = tracks.clone().map(|track| share(&track)).sum();
    let free = i64::from(width) - i64::from(gaps) - fixed.sum::<i64>();
    let points = |twips: i64| twips as f64 / 20.0;
    if free < 0 {
        return wrong(format!(
            "parts of a row or columns of a table need {} points, but there are {}",
            points(i64::from(width) - free),
            points(i64::from(width.max(0)))
        ));
    }
    // The ends are rounded, not the widths, so that nothing is left over.
    let mut before = 0.0;
    let mut end = 0;
    let widths = tracks.map(|track| match track {
        Track::Fixed(points) => length(points).0,
        Track::Share(_) => {
            before += share(&track);
            let start = end;
            end = (free as f64 * before / shares.max(f64::MIN_POSITIVE)).round() as i32;
            end - start
        }
    });
    Ok(widths.collect())
}

/// Puts space below the last block. It is that of a paragraph, because it then
/// disappears where a page ends.
fn set_apart(blocks: &mut Vec<Block>, gap: Twips) {
    if let Some(Block::Paragraph(last)) = blocks.last_mut() {
        last.props.space_after = Some(ParagraphSpace::Fixed(gap));
    } else if gap > Twips::ZERO {
        blocks.push(space(gap));
    }
}

/// Space, nearly all of which is below a paragraph.
fn space(height: Twips) -> Block {
    thin(Twips(1), |props| {
        props.space_after = Some(ParagraphSpace::Fixed(height - Twips(1)));
    })
}

/// An empty paragraph of this height.
fn thin(height: Twips, change: impl FnOnce(&mut ParagraphProps)) -> Block {
    let mut props = ParagraphProps {
        line_height: LineSpacing::Exact(height).into(),
        ..ParagraphProps::default()
    };
    change(&mut props);
    Block::Paragraph(Paragraph {
        props,
        mark: tiny(),
        ..Paragraph::default()
    })
}

fn tiny() -> RunProps {
    RunProps {
        size: Some(Twips(20)),
        ..RunProps::default()
    }
}

fn horizontal(line: Line, place: &Place) -> Paragraph {
    let paragraph = thin(Twips(20), |props| {
        props.indent_start = Some(Twips(place.indent));
        props.borders.bottom = Some(border(line.width, line.color));
    });
    match paragraph {
        Block::Paragraph(paragraph) => paragraph,
        _ => Paragraph::default(),
    }
}

fn border(width: f32, color: Rgb) -> Border {
    Border {
        style: BorderStyle::Single,
        width: length(width),
        color,
        space: Twips::ZERO,
    }
}

/// Gives cells without a background this one.
fn paint(row: &mut TableRow, color: Option<Rgb>) {
    if let Some(color) = color {
        for cell in &mut row.cells {
            cell.props.background.get_or_insert(Some(color));
        }
    }
}

fn margins(vertical: Twips, horizontal: Twips) -> CellMargins {
    CellMargins {
        top: Some(vertical),
        start: Some(horizontal),
        bottom: Some(vertical),
        end: Some(horizontal),
    }
}

/// A cell that takes no height.
fn blank() -> TableCell {
    TableCell {
        grid_span: 1,
        ..TableCell::default()
    }
}

fn grid(columns: Vec<i32>, rows: Vec<TableRow>, indent: i32) -> Block {
    let none = Some(Twips::ZERO);
    Block::Table(Grid {
        props: TableProps {
            width: Some(Width::Fixed(Twips(columns.iter().sum()))),
            indent: Some(Twips(indent)),
            cell_margins: CellMargins {
                top: none,
                start: none,
                bottom: none,
                end: none,
            },
            ..TableProps::default()
        },
        grid: columns.into_iter().map(Twips).collect(),
        rows,
    })
}

fn first_paragraph(block: &mut Block) -> Option<&mut Paragraph> {
    match block {
        Block::Paragraph(paragraph) => Some(paragraph),
        Block::Table(table) => {
            let cell = table.rows.first_mut()?.cells.first_mut()?;
            first_paragraph(cell.blocks.first_mut()?)
        }
        Block::Frame(_) => None,
    }
}

fn numbers(id: u32, first: Option<u32>, bullets: usize) -> Numbers {
    let level = ListLevel {
        start: first.unwrap_or(1),
        text: match first {
            Some(_) => "%1.",
            // Lists inside of others alternate.
            None if bullets.is_multiple_of(2) => "\u{2022}",
            None => "\u{2013}",
        }
        .into(),
        format: NumberFormat::Decimal,
        suffix: LabelSuffix::Tab,
        alignment: Alignment::Start,
        decimal: false,
        restart: None,
        paragraph: ParagraphProps::default(),
        run: RunProps::default(),
        picture: None,
    };
    Numbers {
        abstract_id: id,
        levels: vec![level],
        restarts: Vec::new(),
    }
}
