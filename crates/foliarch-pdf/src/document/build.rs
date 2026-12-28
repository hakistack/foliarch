//! Turns a described document into the model that the layout takes.
//!
//! Widths are worked out here, from the page down to the innermost part, so
//! that content without room is an error instead of a page that looks wrong.
//! Heights and pages are up to the layout. Boxes and rows with parts side by
//! side become tables, whose rows the layout can divide between pages.

use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::ptr;
use std::sync::Arc;

use foliarch_core::drawing::{
    Drawing, DrawingContent, HorizontalAnchor, Offset, Picture, Placement, Shape, Stage,
    StageLayer, Stroke, TextBox, TextFit, VerticalAnchor, Wrap as TextWrap,
};
use foliarch_core::geometry::{WHOLE, rectangle, turned_inside};
use foliarch_core::word::{
    Alignment, Block, Border, BorderStyle, Borders, BoxShadow, CellAlign, CellMargins, CellProps,
    CellText, EdgeTab, Inline, LabelSuffix, LineSpacing, LinkTarget, List as Numbers, ListLevel,
    NumberFormat, PageGeometry, Paragraph, ParagraphProps, ParagraphSpace, Rgb, RoundBox,
    RowHeight, Run, RunProps, Section, Shared, Table as Grid, TableCell, TableProps, TableRow,
    TextDirection, VerticalMerge, Width, WordDocument,
};
use foliarch_core::{Diagnostics, Error, Limits, Result, Twips};
use foliarch_layout::{Destination, FontLibrary, Inserts, SheetPart, SheetView};

use super::chart::Chart;
use super::code::Code;
use super::element::{Contents, Element, Image, Layer, Line, List, Panel, Row, Track};
use super::figure::{Figure, Wrap};
use super::insert::{Sheet, Slide};
use super::table::{Cell, Table};
use super::text::Text;
use super::{Document, Page, Part};
use crate::svg;

/// Longest length in twips.
const MAX_LENGTH: f32 = MAX_PAGE * 20.0;
/// Highest page that PDF viewers show, in points: 200 inches.
pub(crate) const MAX_PAGE: f32 = 14_400.0;
/// Least height of a footer in the layout.
const MIN_FOOTER: i32 = 57;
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
    /// Number that its page shows, once it is known.
    pub page: u32,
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
    rtl: bool,
}

impl Place {
    /// The formatting that all paragraphs have here.
    fn props(&self, alignment: Option<Alignment>) -> ParagraphProps {
        ParagraphProps {
            alignment: self.side(alignment).or(self.alignment),
            indent_start: Some(Twips(self.indent)),
            rtl: self.rtl.then_some(true),
            ..ParagraphProps::default()
        }
    }

    /// The side of the page that was asked for. Paragraphs count from where their text
    /// starts.
    fn side(&self, alignment: Option<Alignment>) -> Option<Alignment> {
        alignment.map(|own| match own {
            Alignment::Start if self.rtl => Alignment::End,
            Alignment::End if self.rtl => Alignment::Start,
            own => own,
        })
    }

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

/// What only the layout of a document tells, for the next attempt.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Known {
    /// Headings that tables of contents show.
    pub headings: Vec<Heading>,
    /// Height of the continuous page of each section.
    heights: Vec<Option<Twips>>,
}

/// A document with what the next attempt needs to know.
pub(crate) struct Built {
    pub doc: WordDocument,
    pub known: Known,
    /// Whether it shows the pages of its headings.
    pub shows_pages: bool,
}

impl Built {
    /// Finds the heights of continuous pages that were not known. Returns whether there
    /// were any, as the document has to be built again then.
    pub fn measure(&mut self, bookmarks: &HashMap<String, Destination>) -> bool {
        let mut found = false;
        for (index, section) in self.doc.sections.iter().enumerate() {
            let place = |edge| bookmarks.get(&edge_of(index, edge));
            // Only those that wait for their height have these places.
            let Some((end, below)) = place("end").zip(place("below")) else {
                continue;
            };
            let page = &section.page;
            let footer = section
                .footers
                .default
                .as_ref()
                .or(section.footers.first.as_ref());
            let footer = footer.map_or(0, |_| {
                let height = (below.y - end.y) as i32 - 1;
                page.footer.0 + height.max(MIN_FOOTER) + section.margin_room.footer_gap.0
            });
            let is_one = place("start").is_none_or(|start| start.page == end.page);
            // A twip for what is rounded.
            let height = Twips(end.y.ceil() as i32 + 2 + footer.max(page.bottom.0));
            self.known.heights[index] = Some(match is_one {
                true => height.min(page.height),
                false => page.height,
            });
            found = true;
        }
        found
    }
}

/// Bookmark of an edge of the content of a section, by its number.
fn edge_of(section: usize, edge: &str) -> String {
    format!("_{edge}{section}")
}

/// The SVG images of a document, which several attempts share.
pub(crate) struct Drawings<'f> {
    fonts: &'f FontLibrary,
    max_pixels: u64,
    /// Whether the file follows a standard.
    keeps_svg: bool,
    /// By the address of their data.
    pages: HashMap<*const u8, svg::Page>,
    pub diagnostics: Diagnostics,
}

impl<'f> Drawings<'f> {
    pub fn new(fonts: &'f FontLibrary, limits: &Limits, keeps_svg: bool) -> Self {
        Self {
            fonts,
            max_pixels: limits.max_image_pixels,
            keeps_svg,
            pages: HashMap::new(),
            diagnostics: Diagnostics::default(),
        }
    }

    fn page(&mut self, data: &Arc<[u8]>) -> Result<svg::Page> {
        if let Some(page) = self.pages.get(&data.as_ptr()) {
            return Ok(page.clone());
        }
        let read = svg::read(
            data,
            self.fonts,
            self.max_pixels,
            self.keeps_svg,
            &mut self.diagnostics,
        );
        let page = match read {
            Ok(page) => page,
            Err(error) => return wrong(format!("an SVG image cannot be read: {error}")),
        };
        self.pages.insert(data.as_ptr(), page.clone());
        Ok(page)
    }
}

/// The slides and sheets of a document, which several attempts share, by the address of their
/// elements.
pub(crate) struct Placed<'f> {
    pub all: Inserts<'f>,
    /// Number of the insert, and its width and height.
    pub slides: HashMap<*const Slide, (usize, [Twips; 2])>,
    /// Sheets by the width and height that they have, as a header can be on pages of several
    /// sizes.
    pub sheets: HashMap<(*const Sheet, [i32; 2]), Vec<SheetPart>>,
}

/// Formatting used lately, which content that looks the same shares.
struct Recent<S>(Vec<S>);

impl<S: Deref<Target: PartialEq> + Clone> Recent<S> {
    /// More than the columns of most tables.
    const MOST: usize = 24;

    fn share(&mut self, own: S::Target) -> S
    where
        S: From<S::Target>,
        S::Target: Sized,
    {
        if let Some(known) = self.0.iter().find(|known| ***known == own) {
            return known.clone();
        }
        if self.0.len() == Self::MOST {
            self.0.remove(0);
        }
        let own = S::from(own);
        self.0.push(own.clone());
        own
    }
}

struct Builder<'r, 'd, 'f> {
    document: &'r Document,
    known: &'r Known,
    drawings: &'d mut Drawings<'f>,
    inserts: &'d mut Placed<'f>,
    headings: Vec<Heading>,
    shows_pages: bool,
    lists: HashMap<u32, Numbers>,
    anchors: HashSet<&'r str>,
    targets: Vec<&'r str>,
    runs: Recent<Shared<RunProps>>,
    paragraphs: Recent<Shared<ParagraphProps>>,
    cells: Recent<Shared<CellProps>>,
    /// Paragraphs of cells without their text.
    texts: Recent<Arc<Block>>,
}

pub(crate) fn build<'r, 'f>(
    document: &'r Document,
    known: &'r Known,
    drawings: &mut Drawings<'f>,
    inserts: &mut Placed<'f>,
) -> Result<Built> {
    let mut builder = Builder {
        document,
        known,
        drawings,
        inserts,
        headings: Vec::new(),
        shows_pages: false,
        lists: HashMap::new(),
        anchors: HashSet::new(),
        targets: Vec::new(),
        runs: Recent(Vec::new()),
        paragraphs: Recent(Vec::new()),
        cells: Recent(Vec::new()),
        texts: Recent(Vec::new()),
    };
    let is_shown = |own: &&Part| !own.content.is_empty() || document.parts.is_empty();
    let parts = Some(&document.own).filter(is_shown).into_iter();
    let mut sections = Vec::new();
    for part in parts.chain(&document.parts) {
        let section = builder.section(part, sections.len())?;
        sections.push(section);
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
        sections,
        ..WordDocument::default()
    };
    doc.metadata = document.metadata();
    // The layout of Word 2013 and later: tables start at the margin.
    doc.settings.compatibility_mode = 15;
    doc.settings.cells_are_boxes = true;
    doc.settings.shows_boxes = document.shows_boxes;
    doc.styles.default_run = document.style.run.clone();
    doc.styles.default_run.language = document.language.clone();
    let mut heights = known.heights.clone();
    heights.resize(doc.sections.len(), None);
    Ok(Built {
        doc,
        known: Known {
            headings: builder.headings,
            heights,
        },
        shows_pages: builder.shows_pages,
    })
}

impl<'r> Builder<'r, '_, '_> {
    /// Pages of a part of the document, by its number.
    fn section(&mut self, part: &'r Part, number: usize) -> Result<Section> {
        let document = &self.document.own;
        let page = part.page.or(document.page).unwrap_or_else(Page::letter);
        let mut geometry = page.geometry();
        let width = geometry.width - geometry.left - geometry.right;
        let height = geometry.height - geometry.top - geometry.bottom;
        let known = self.known.heights.get(number).copied().flatten();
        geometry.height = known.unwrap_or(geometry.height);
        let gap = length(self.document.gap);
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
            rtl: self.document.rtl,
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
            page_number_start: part.first_number,
            ..Section::default()
        };
        section.margin_room.header_gap = gap;
        section.margin_room.footer_gap = gap;
        // It belongs to a paragraph without height in the header, which is drawn first.
        let mut behind = Vec::new();
        if let Some(layer) = part.behind.as_ref().or(document.behind.as_ref()) {
            let drawing = self.layer(layer, true, &geometry, &margin)?;
            let mut block = thin(Twips(1), |_| {});
            if let Block::Paragraph(paragraph) = &mut block {
                paragraph.runs = vec![object(drawing)];
            }
            behind.push(block);
        }
        let [first_header, first_footer] = &part.first;
        section.title_page = part.first.iter().any(Option::is_some);
        let header = part.header.as_ref().or(document.header.as_ref());
        let headers = &mut section.headers;
        headers.default = self.at_edge(header, &behind, &margin)?;
        headers.first = match first_header {
            Some(own) => self.at_edge(Some(own), &behind, &margin)?,
            None => headers.default.clone(),
        };
        section.blocks = self.stack(&part.content, &body)?;
        let footer = part.footer.as_ref().or(document.footer.as_ref());
        let footers = &mut section.footers;
        footers.default = self.at_edge(footer, &[], &margin)?;
        footers.first = match first_footer {
            Some(own) => self.at_edge(Some(own), &[], &margin)?,
            None => footers.default.clone(),
        };
        if page.is_continuous {
            // It has one page.
            section.title_page = false;
            section.headers.default = section.headers.first.take();
            section.footers.default = section.footers.first.take();
        }
        if page.is_continuous && known.is_none() {
            let mark = |edge| {
                let mut block = thin(Twips(1), |_| {});
                if let Block::Paragraph(paragraph) = &mut block {
                    paragraph.bookmarks.push(edge_of(number, edge));
                }
                block
            };
            if let Some(first) = section.blocks.first_mut().and_then(first_paragraph) {
                first.bookmarks.push(edge_of(number, "start"));
            }
            // The footer is also below the content, to know its height.
            let footer = section.footers.default.iter().flat_map(|own| own.iter());
            let below = [mark("end")].into_iter().chain(footer.cloned());
            section.blocks.extend(below.chain([mark("below")]));
        }
        if let Some(layer) = part.in_front.as_ref().or(document.in_front.as_ref()) {
            let drawing = self.layer(layer, false, &geometry, &margin)?;
            section.page_objects.push(Arc::new(drawing));
        }
        Ok(section)
    }

    /// Content of a header or footer below other blocks.
    fn at_edge(
        &mut self,
        panel: Option<&'r Panel>,
        above: &[Block],
        margin: &Place,
    ) -> Result<Option<Arc<Vec<Block>>>> {
        let mut blocks = above.to_vec();
        if let Some(panel) = panel {
            blocks.append(&mut self.panel(panel, margin)?);
        }
        Ok((!blocks.is_empty()).then(|| Arc::new(blocks)))
    }

    /// Content one below the other.
    fn stack(&mut self, elements: &'r [Element], place: &Place) -> Result<Vec<Block>> {
        let mut blocks: Vec<Block> = Vec::new();
        // Space that the next element needs above it, besides the usual one.
        let mut more = 0i32;
        let mut breaks = false;
        // Height that has to be left for the next element.
        let mut room = Twips::ZERO;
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
                Element::Figure(figure) => vec![Block::Paragraph(self.figure(figure, place)?)],
                Element::Wrap(wrap) => self.wrap(wrap, place)?,
                Element::Sheet(sheet) => self.workbook(sheet, place)?,
                Element::Slide(slide) => vec![Block::Paragraph(self.slide(slide, place)?)],
                Element::Space(points) => {
                    more = more.saturating_add(length(*points).0);
                    continue;
                }
                Element::PageBreak if place.is_body => {
                    (more, breaks) = (0, true);
                    continue;
                }
                Element::PageBreakUnless(points) if place.is_body => {
                    // More than a page has would never be left.
                    room = room.max(length(*points).min(Twips(place.height)));
                    continue;
                }
                Element::PageBreak | Element::PageBreakUnless(_) => {
                    return wrong("a page break is inside of other content");
                }
            };
            if own.is_empty() {
                continue;
            }
            if room > Twips::ZERO {
                if !matches!(own.first(), Some(Block::Paragraph(_))) {
                    own.insert(0, thin(Twips(1), |props| props.keep_next = Some(true)));
                }
                if let Some(Block::Paragraph(first)) = own.first_mut() {
                    first.room = room;
                }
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
            (more, breaks, room) = (0, false, Twips::ZERO);
            match blocks.is_empty() {
                true => blocks = own,
                false => blocks.append(&mut own),
            }
        }
        blocks.shrink_to_fit();
        Ok(blocks)
    }

    fn text(&mut self, text: &'r Text, place: &Place) -> Result<Paragraph> {
        let mut run = place.run.clone();
        if let Some(level) = text.heading {
            let styles = &self.document.headings;
            run.overlay(&styles[usize::from(level - 1).min(styles.len() - 1)].run);
        }
        if let Some(own) = &text.run {
            run.overlay(own);
        }
        let props = ParagraphProps {
            keep_next: text.keep_next.then_some(true),
            widow_control: Some(true),
            ..place.props(text.alignment)
        };
        let mut paragraph = Paragraph {
            props: self.paragraphs.share(props),
            mark: self.runs.share(run.clone()),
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
        // One at the edge is on many pages, so that no link could mean it.
        if let Some(anchor) = text.anchor.as_ref().filter(|_| !place.is_margin) {
            if !self.anchors.insert(anchor) {
                return wrong(format!("two texts have the anchor `{anchor}`"));
            }
            paragraph.bookmarks.push(anchor.clone());
        }
        paragraph.runs.reserve_exact(text.spans.len());
        for span in &text.spans {
            let mut props = run.clone();
            if let Some(own) = &span.run {
                props.overlay(own);
            }
            if let Some(LinkTarget::Bookmark(target)) = span.link.as_deref() {
                self.targets.push(target);
            }
            paragraph.runs.push(Run {
                props: self.runs.share(props),
                link: span.link.clone(),
                content: span.content.clone(),
                ..Run::default()
            });
        }
        Ok(paragraph)
    }

    /// The content of a layer of this size, with the look of its box.
    fn sheet(
        &mut self,
        panel: &'r Panel,
        [width, height]: [i32; 2],
        place: &Place,
    ) -> Result<Shape> {
        let [vertical, horizontal] = panel.padding.unwrap_or_default().map(length);
        let inner = place.inside(width - 2 * horizontal.0, height - 2 * vertical.0)?;
        let inner = Place {
            gap: panel.gap.map_or(place.gap, |gap| length(gap).0),
            rtl: panel.rtl.unwrap_or(place.rtl),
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
        Ok(Shape {
            outlines: rectangle().outlines(background.as_ref(), (line, [None; 2])),
            text: Some(text),
            ..Shape::default()
        })
    }

    fn layer(
        &mut self,
        layer: &'r Layer,
        behind_text: bool,
        page: &PageGeometry,
        place: &Place,
    ) -> Result<Drawing> {
        let turn = degrees(layer.turn);
        let across = [page.width, page.height].map(|side| side.0 as f32);
        // Turned content is as wide as the page is along its lines.
        let [width, height] = turned_inside(across, turn).map(|side| side as i32);
        let content = DrawingContent::Shape(self.sheet(&layer.content, [width, height], place)?);
        Ok(Drawing {
            rotation: turn,
            placement: Some(Placement {
                horizontal: (HorizontalAnchor::Page, Offset::Center),
                vertical: (VerticalAnchor::Page, Offset::Center),
                relative_width: None,
                relative_height: None,
                wrap: TextWrap::None,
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
            && panel.width.is_none()
            && panel.ratio.is_none()
            && panel.shadow.is_none()
            && panel.background.is_none()
            && panel.border.is_none()
            && !panel.whole;
        if is_plain {
            if place.depth == MAX_DEPTH {
                return place.inside(place.width, place.height).map(|_| Vec::new());
            }
            let place = Place {
                gap: panel.gap.map_or(place.gap, |gap| length(gap).0),
                rtl: panel.rtl.unwrap_or(place.rtl),
                depth: place.depth + 1,
                ..place.clone()
            };
            return self.stack(&panel.content, &place);
        }
        let room = place.width - place.indent;
        let width = panel.width.map_or(room, |width| length(width).0.min(room));
        let before = match place.side(panel.place.or(Some(Alignment::Start))) {
            Some(Alignment::Center) => (room - width) / 2,
            Some(Alignment::End) => room - width,
            _ => 0,
        };
        let cell = self.cell(panel, width, [0.0, 0.0], place)?;
        let cells = vec![cell];
        let row = TableRow {
            height: least_height(asked_height(panel, width, place), &cells),
            cant_split: panel.whole,
            cells,
            ..TableRow::default()
        };
        let before = place.indent + before;
        Ok(vec![grid(vec![width], vec![row], before, place.rtl)])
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
        let round = (radius > Twips::ZERO || panel.shadow.is_some()).then(|| RoundBox {
            radius,
            line: border.map(|border| (border.width, border.color)),
            shadow: shadow(panel),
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
        inner.rtl = panel.rtl.unwrap_or(place.rtl);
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
            }
            .into(),
            ..self.filled(&panel.content, &inner)?
        })
    }

    /// A cell with content.
    fn filled(&mut self, content: &'r [Element], place: &Place) -> Result<TableCell> {
        let mut blocks = self.stack(content, place)?;
        let mut text = None;
        if let [Block::Paragraph(paragraph)] = &mut blocks[..]
            && let [run] = &mut paragraph.runs[..]
            && let [Inline::Text(own)] = &mut run.content[..]
        {
            let own = std::mem::take(own).into();
            // The list gives its room back, which is more than all of the text.
            let like = std::mem::take(&mut blocks).pop();
            let like = like.map(|block| self.texts.share(block));
            text = like.map(|like| CellText {
                like,
                text: own,
                tag: 0,
            });
        }
        Ok(TableCell {
            blocks,
            text,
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
            }
            .into(),
            blocks: self.panel(panel, &inner)?,
            ..blank()
        })
    }

    fn row(&mut self, row: &'r Row, place: &Place) -> Result<Vec<Block>> {
        if row.parts.is_empty() {
            return Ok(Vec::new());
        }
        let line = row.line.map(|(width, color)| border(width, color));
        // A line needs room of its own.
        let gap = length(row.gap)
            .max(line.map_or(Twips::ZERO, |line| line.width))
            .0;
        let gaps = gap.saturating_mul(row.parts.len() as i32 - 1);
        let tracks = row.parts.iter().map(|(track, _)| *track);
        let widths = divide(place.width - place.indent, gaps, tracks)?;
        let (mut columns, mut cells) = (Vec::new(), Vec::new());
        let mut asked = None;
        for ((_, panel), width) in row.parts.iter().zip(widths) {
            if gap > 0 && !cells.is_empty() {
                let mut between = blank();
                if line.is_some() {
                    columns.push(gap / 2);
                    between.props.borders.end = line;
                    cells.push(std::mem::replace(&mut between, blank()));
                    between.props.borders.start = line;
                    columns.push(gap - gap / 2);
                } else {
                    columns.push(gap);
                }
                cells.push(between);
            }
            columns.push(width);
            cells.push(match panel.width {
                Some(_) => self.box_inside(panel, width, [0.0, 0.0], place)?,
                None => {
                    asked = asked.max(asked_height(panel, width, place));
                    self.cell(panel, width, [0.0, 0.0], place)?
                }
            });
        }
        let row = TableRow {
            height: least_height(asked, &cells),
            cant_split: row.whole,
            cells,
            ..TableRow::default()
        };
        Ok(vec![grid(columns, vec![row], place.indent, place.rtl)])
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
            self.paint(&mut row, table.header_background);
            rows.push(row);
        }
        if covered.iter().any(|(rows, _)| *rows > 0) {
            return wrong("a cell in the header of a table covers rows below the header");
        }
        for (i, cells) in table.rows.iter().enumerate() {
            let mut row = self.table_row(table, cells, &widths, &mut covered, place)?;
            self.paint(&mut row, table.stripes.filter(|_| i % 2 == 1));
            rows.push(row);
        }
        if covered.iter().any(|(rows, _)| *rows > 0) {
            return wrong("a cell covers more rows than the table has");
        }
        if rows.is_empty() && table.footer.is_empty() {
            return Ok(Vec::new());
        }
        // Links could not tell which of the copies they mean.
        styled.is_margin = true;
        for cells in &table.footer {
            let mut row = self.table_row(table, cells, &widths, &mut covered, &styled)?;
            row.footer = true;
            self.paint(&mut row, table.header_background);
            rows.push(row);
        }
        if covered.iter().any(|(rows, _)| *rows > 0) {
            return wrong("a cell in the footer of a table covers more rows than it has");
        }
        let mut out = grid(widths, rows, place.indent, place.rtl);
        if let Block::Table(own) = &mut out {
            own.is_layout = false;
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
        let mut asked = None;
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
            let end = cell.columns.saturating_add(at);
            let is_free = covered.get(at..end);
            if !is_free.is_some_and(|own| own.iter().all(|(rows, _)| *rows == 0)) {
                return wrong("a cell of a table covers more columns than are free");
            }
            let mut place = place.clone();
            place.alignment = place.side(table.columns[at].alignment);
            let width = widths[at..end].iter().sum();
            if !is_box_inside(cell) {
                asked = asked.max(asked_height(&cell.panel, width, &place));
            }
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
            height: least_height(asked, &out),
            cant_split: !table.divides_rows,
            cells: out,
            ..TableRow::default()
        })
    }

    /// Colours the cells of a row that have no colour of their own.
    fn paint(&mut self, row: &mut TableRow, color: Option<Rgb>) {
        for cell in &mut row.cells {
            let mut props = std::mem::take(&mut cell.props).into_inner();
            props.background = props.background.or(color.map(Some));
            cell.props = self.cells.share(props);
        }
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
                    mark: place.run.clone().into(),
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
        let (content, pixels) = if svg::is_svg(&image.data) {
            let page = self.drawings.page(&image.data)?;
            (DrawingContent::PdfPage(page.file, 0), page.size)
        } else if let Ok(pixels) = imagesize::blob_size(&image.data) {
            let picture = Picture {
                data: image.data.clone(),
                crop: [0.0; 4],
                mirror: [false; 2],
            };
            let size = [pixels.width, pixels.height].map(|side| side.max(1) as f32);
            (DrawingContent::Picture(picture), size)
        } else {
            return wrong("an image is not a PNG, JPEG, GIF, WebP or SVG file");
        };
        let natural = pixels.map(|side| side * 15.0);
        let asked = [image.width, image.height];
        let most = match asked {
            [None, None] => 1.0,
            _ => f32::INFINITY,
        };
        let sides = fitted(natural, asked, most, place);
        let mut drawing = Drawing::new(content, sides[0], sides[1]);
        drawing.description.clone_from(&image.description);
        Ok(alone(drawing, image.alignment, place))
    }

    fn slide(&mut self, slide: &'r Slide, place: &Place) -> Result<Paragraph> {
        let known = self.inserts.slides.get(&ptr::from_ref(slide)).copied();
        let (index, size) = match known {
            Some(known) => known,
            None => {
                let count = slide.presentation.slides.len();
                if !(1..=count).contains(&slide.number) {
                    return wrong(format!(
                        "there is no slide {}, as the presentation has {count}",
                        slide.number
                    ));
                }
                let all = &mut self.inserts.all;
                let own = all.slide(&slide.presentation, slide.number - 1)?;
                self.inserts.slides.insert(slide, own);
                own
            }
        };
        let natural = size.map(|side| side.0.max(1) as f32);
        let sides = fitted(natural, [slide.width, slide.height], f32::INFINITY, place);
        let drawing = Drawing::new(DrawingContent::Insert(index), sides[0], sides[1]);
        Ok(alone(drawing, slide.alignment, place))
    }

    /// Tables that have a piece of the sheet in each row.
    fn workbook(&mut self, sheet: &'r Sheet, place: &Place) -> Result<Vec<Block>> {
        let room = place.width - place.indent;
        let key = (ptr::from_ref(sheet), [room, place.height]);
        if !self.inserts.sheets.contains_key(&key) {
            let (index, range) = sheet.find()?;
            let view = SheetView {
                range,
                header_rows: sheet.header_rows,
                width: sheet.width.map(|width| length(width).max(Twips(MIN_SIDE))),
                room: [Twips(room), Twips(place.height)],
            };
            let parts = self.inserts.all.sheet(&sheet.book, index, &view)?;
            self.inserts.sheets.insert(key, parts);
        }
        let parts = &self.inserts.sheets[&key];
        let blocks = parts.iter().map(|part| {
            let before = match place.props(sheet.alignment).alignment {
                Some(Alignment::Center) => (room - part.width.0) / 2,
                Some(Alignment::End) => room - part.width.0,
                _ => 0,
            };
            let inside = Place {
                indent: 0,
                alignment: None,
                ..place.clone()
            };
            let rows = part.rows.iter().map(|row| {
                let content = DrawingContent::Insert(row.insert);
                let drawing = Drawing::new(content, part.width, row.height);
                TableRow {
                    height: Some(RowHeight::Exact(row.height)),
                    cant_split: true,
                    header: row.is_header,
                    cells: vec![TableCell {
                        blocks: vec![Block::Paragraph(alone(drawing, None, &inside))],
                        ..blank()
                    }],
                    ..TableRow::default()
                }
            });
            let indent = place.indent + before.max(0);
            grid(vec![part.width.0], rows.collect(), indent, place.rtl)
        });
        Ok(blocks.collect())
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
        let mut drawing = Drawing::new(content, Twips(width), Twips(height));
        drawing.description.clone_from(&chart.description);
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
        let known = self.known.headings.iter().enumerate();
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
                props: place.run.clone().into(),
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
                    alignment: None,
                    indent_start: Some(Twips(indent)),
                    ..place.props(None)
                }
                .into(),
                mark: place.run.clone().into(),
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

    /// Content that is as wide as its text, with the look of its box.
    fn hugging(&mut self, panel: &'r Panel, most: i32, place: &Place) -> Result<Stage> {
        let [vertical, horizontal] = panel.padding.unwrap_or_default().map(length);
        let line = panel.border.map(|(width, color)| (length(width), color));
        let line = line.filter(|(width, _)| *width > Twips::ZERO);
        let own = line.map_or(Twips::ZERO, |(width, _)| width);
        let [vertical, horizontal] = [vertical + own, horizontal.max(own)];
        let height = place.height - 2 * vertical.0;
        let mut inner = place.inside(most - 2 * horizontal.0, height)?;
        inner.gap = panel.gap.map_or(place.gap, |gap| length(gap).0);
        inner.rtl = panel.rtl.unwrap_or(place.rtl);
        inner.alignment = None;
        let has_look = panel.background.is_some() || line.is_some() || panel.shadow.is_some();
        let round = RoundBox {
            radius: panel.radius.map_or(Twips::ZERO, length),
            line,
            shadow: shadow(panel),
        };
        Ok(Stage {
            hugs: true,
            insets: [horizontal, vertical, horizontal, vertical],
            look: has_look.then_some((panel.background, round)),
            least: (
                panel.height.map_or(Twips::ZERO, length),
                panel.align.unwrap_or_default(),
            ),
            ..stage(self.stack(&panel.content, &inner)?)
        })
    }

    fn figure(&mut self, figure: &'r Figure, place: &Place) -> Result<Paragraph> {
        let room = [place.width - place.indent, place.height];
        let turn = degrees(figure.turn);
        let scale = match figure.scale.is_finite() {
            true => figure.scale.clamp(0.01, 100.0),
            false => 1.0,
        };
        let turned = turned_inside(room.map(|side| side as f32), turn);
        let [across, down] = turned.map(|side| (side / scale).min(MAX_LENGTH) as i32);
        let width = figure.width.map_or(across, |width| length(width).0);
        // The most that its content can take.
        let around = Place {
            width,
            height: figure.height.map_or(down, |height| length(height).0),
            indent: 0,
            ..place.clone()
        };
        let hugs = turn != 0.0 && figure.width.is_none();
        let reflows = figure.fits && !hugs && figure.width.is_none();
        let mut own = match (hugs || reflows) && figure.content.ratio.is_none() {
            // Its box follows the width of the lines.
            true => Stage {
                hugs,
                ..self.hugging(&figure.content, width, &around)?
            },
            false => {
                let inner = around.inside(width, around.height)?;
                stage(self.panel(&figure.content, &inner)?)
            }
        };
        let height = figure.height.map(length);
        if figure.fits {
            let most = height.map_or(room[1], |height| {
                room[1].min((height.0 as f32 * scale) as i32)
            });
            own.room = Some([room[0], most].map(Twips));
            own.reflows = reflows;
        } else {
            own.height = height;
        }
        for (is_behind, layer) in &figure.layers {
            let turn = degrees(layer.turn);
            let size = turned_inside([width as f32, around.height as f32], turn);
            own.layers.push(StageLayer {
                shape: self.sheet(&layer.content, size.map(|side| side as i32), &around)?,
                is_behind: *is_behind,
                turn,
            });
        }
        let (sin, cos) = match turn {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            turn => turn.to_radians().sin_cos(),
        };
        let across = if figure.is_mirrored { -scale } else { scale };
        own.transform = [cos * across, sin * across, -sin * scale, cos * scale];
        own.shift = figure.shift.map(distance);
        let content = DrawingContent::Stage(Arc::new(own));
        let drawing = Drawing::new(content, Twips(width), Twips::ZERO);
        Ok(alone(drawing, figure.alignment, place))
    }

    fn wrap(&mut self, wrap: &'r Wrap, place: &Place) -> Result<Vec<Block>> {
        let room = place.width - place.indent;
        let [across, down] = wrap.gap.map(length);
        let mut runs = Vec::new();
        for panel in &wrap.items {
            if !runs.is_empty() {
                // Space at the end of a line has no effect. A letter for it is about
                // this wide.
                let mut props = tiny();
                props.spacing = Some((across - Twips(6)).max(Twips::ZERO));
                runs.push(Run {
                    props: props.into(),
                    content: vec![Inline::Text(" ".into())],
                    ..Run::default()
                });
            }
            let (width, own) = match panel.width {
                Some(width) => {
                    let width = length(width).0.min(room);
                    let inner = place.inside(width, place.height)?;
                    (width, stage(self.panel(panel, &inner)?))
                }
                None if panel.ratio.is_some() => {
                    return wrong("a box in lines of boxes has a ratio, but no width");
                }
                None => (room, self.hugging(panel, room, place)?),
            };
            let content = DrawingContent::Stage(Arc::new(own));
            runs.push(object(Drawing::new(content, Twips(width), Twips::ZERO)));
        }
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![Block::Paragraph(Paragraph {
            props: ParagraphProps {
                line_align: Some(wrap.align),
                line_height: LineSpacing::Leading(down).into(),
                ..place.props(wrap.alignment)
            }
            .into(),
            mark: tiny().into(),
            runs,
            ..Paragraph::default()
        })])
    }
}

/// An angle from 0 to 360 degrees.
fn degrees(turn: f32) -> f32 {
    match turn.is_finite() {
        true => turn.rem_euclid(360.0),
        false => 0.0,
    }
}

/// A distance in points, which can be negative.
fn distance(points: f32) -> Twips {
    match points < 0.0 {
        true => Twips(-length(-points).0),
        false => length(points),
    }
}

/// A stage without a look, as large as this content.
fn stage(blocks: Vec<Block>) -> Stage {
    Stage {
        blocks: blocks.into(),
        insets: [Twips::ZERO; 4],
        hugs: false,
        look: None,
        least: (Twips::ZERO, CellAlign::Top),
        height: None,
        layers: Vec::new(),
        transform: [1.0, 0.0, 0.0, 1.0],
        shift: [Twips::ZERO; 2],
        room: None,
        reflows: false,
    }
}

fn shadow(panel: &Panel) -> Option<BoxShadow> {
    panel.shadow.map(|shadow| BoxShadow {
        offset: shadow.offset.map(distance),
        blur: length(shadow.blur),
        color: shadow.color,
        opacity: (shadow.opacity * 100.0).clamp(0.0, 100.0) as u8,
    })
}

/// Whether a cell of a table holds the box of its panel instead of being it: one
/// with round corners, a shadow or a width, as the row can have a background, and one of
/// its own height over several rows.
fn is_box_inside(cell: &Cell) -> bool {
    let panel = &cell.panel;
    let has_height = panel.height.is_some() || panel.ratio.is_some();
    panel.radius.is_some()
        || panel.shadow.is_some()
        || panel.width.is_some()
        || has_height && cell.rows > 1
}

/// Least height of a box of this width, which is at most what fits on a page.
fn asked_height(panel: &Panel, width: i32, place: &Place) -> Option<Twips> {
    let ratio = panel.ratio.filter(|ratio| *ratio > 0.0);
    let square = ratio.map(|ratio| length(width as f32 / 20.0 / ratio));
    let asked = panel.height.map(length).max(square)?;
    Some(asked.min(Twips(place.height)))
}

/// Least height of a row with these boxes in its cells, without the space that the
/// layout adds to it.
fn least_height(asked: Option<Twips>, cells: &[TableCell]) -> Option<RowHeight> {
    let asked = asked?;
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
        props: place.props(alignment).into(),
        // The line has no text, so nothing else gives it a height.
        mark: tiny().into(),
        runs: vec![object(drawing)],
        ..Paragraph::default()
    }
}

/// The largest width and height with the proportions of `natural` that a place has room for and
/// that are not more than those asked for in points, or than `most` times the natural ones.
fn fitted(natural: [f32; 2], asked: [Option<f32>; 2], most: f32, place: &Place) -> [Twips; 2] {
    let room = [place.width - place.indent, place.height].map(|side| Some(side as f32));
    let asked = asked.map(|side| side.map(|side| length(side).0 as f32));
    let limits = asked
        .into_iter()
        .zip(natural)
        .chain(room.into_iter().zip(natural));
    let scale = limits.filter_map(|(most, side)| Some(most? / side));
    let scale = scale.fold(most, f32::min);
    natural.map(|side| Twips((side * scale) as i32).max(Twips(1)))
}

fn object(drawing: Drawing) -> Run {
    Run {
        props: tiny().into(),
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
        props: props.into(),
        mark: tiny().into(),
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
        props.rtl = place.rtl.then_some(true);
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

fn grid(columns: Vec<i32>, rows: Vec<TableRow>, indent: i32, rtl: bool) -> Block {
    let none = Some(Twips::ZERO);
    Block::Table(Grid {
        props: TableProps {
            width: Some(Width::Fixed(Twips(columns.iter().sum()))),
            indent: Some(Twips(indent)),
            rtl: rtl.then_some(true),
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
        is_layout: true,
    })
}

fn first_paragraph(block: &mut Block) -> Option<&mut Paragraph> {
    match block {
        Block::Paragraph(paragraph) => Some(paragraph),
        Block::Table(table) => {
            let cell = table.rows.first_mut()?.cells.first_mut()?;
            match &mut cell.text {
                Some(own) => first_paragraph(Arc::make_mut(&mut own.like)),
                None => first_paragraph(cell.blocks.first_mut()?),
            }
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
