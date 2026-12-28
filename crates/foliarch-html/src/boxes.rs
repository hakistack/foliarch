//! Turns elements into boxes: blocks, lines of text, tables and images.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::{DiagnosticKind, Diagnostics};

use crate::assets::{Assets, Loaded};
use crate::counters::{Counters, format_number};
use crate::css::cascade::{Added, Cascade};
use crate::css::style::{
    BreakAround, ContentPart, Display, ListStyle, Position, Size, Stored, Style, TextTransform,
    WhiteSpace,
};
use crate::css::value::{Color, Length};
use crate::dom::{Content, Document, NodeId, ROOT};
use crate::paint::plain_text;
use crate::reading::{MOST_SPAN, Origin, Slot};
use crate::table::{
    Before, CellBorders, CellStyle, LONG, MAX_COLUMNS, Source, Table, TableCell, TableRow,
};

/// Position of a box in [`Boxes`].
pub(crate) type BoxId = usize;

/// Stands for a box in the text of its line.
pub(crate) const OBJECT: char = '\u{fffc}';

pub(crate) struct Boxed {
    /// Element that the box belongs to.
    pub element: Option<NodeId>,
    pub style: Rc<Style>,
    pub kind: Kind,
    pub children: Vec<BoxId>,
    /// Sign or number of an item of a list.
    pub marker: Option<Box<Marker>>,
}

pub(crate) enum Kind {
    /// Boxes one below the other.
    Block,
    Flex,
    Grid,
    Table(Box<Table>),
    /// One block whose content is in columns, with the style of the box around it.
    Columns(Rc<Style>),
    Inline(Box<Inline>),
    Image(Rc<Loaded>),
    Code(Box<foliarch_pdf::document::Code>),
}

/// What stands before an item of a list.
pub(crate) enum Marker {
    /// A disc, circle or square with the style of its colour and size.
    Sign(ListStyle, Rc<Style>),
    /// A box with a line of text or an image.
    Box(BoxId),
}

/// Lines of text with the boxes in them.
pub(crate) struct Inline {
    /// All text; an [`OBJECT`] stands for each box and a line feed for each forced end of
    /// a line.
    pub text: Arc<str>,
    /// Elements in the lines. The first one is the block around them.
    pub spans: Vec<Span>,
    pub pieces: Vec<(usize, Piece)>,
    /// Whether its first line is the first one of the block.
    pub is_first: bool,
}

/// An element whose content is in lines.
pub(crate) struct Span {
    pub style: Rc<Style>,
    pub element: Option<NodeId>,
    pub parent: usize,
    /// Whether it starts and ends here, or a block divides it.
    pub starts: bool,
    pub ends: bool,
}

/// Something that starts at a byte of the text.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Piece {
    /// Text of a span up to the next piece; the second value tells smaller capitals.
    Text(usize, bool, Origin),
    Open(usize),
    Close(usize),
    Box(BoxId, usize),
    /// A box at the side that lines go around.
    Float(BoxId),
    /// A box with a place of its own.
    Absolute(BoxId),
    /// Text of a span whose copies fill the rest of the line.
    Leader(usize),
}

/// What the pages of an earlier attempt say.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Known {
    /// Number of pages.
    pub pages: usize,
    /// Pages of elements, counted from one.
    pub places: HashMap<NodeId, usize>,
    /// The page that the boxes are for, if they are on every page.
    pub current: Option<usize>,
    /// What elements have stored for that page.
    pub strings: Vec<((String, Stored), String)>,
}

/// Boxes of a document or of a part of it.
pub(crate) struct Boxes {
    pub all: Vec<Boxed>,
    pub root: BoxId,
    /// Elements that are on every page, with the style of the one around each.
    pub fixed: Vec<(NodeId, Rc<Style>)>,
    /// The header and footer of the body that are in the margins of every page, with the style
    /// of the body.
    pub bands: [Option<(NodeId, Rc<Style>)>; 2],
    /// Elements whose page the content asks for.
    pub wanted: Vec<NodeId>,
    /// Names and texts that elements store.
    pub strings: Vec<(NodeId, String, String)>,
    /// Rows, cells and other parts of tables that style sheets hide.
    pub unseen: Vec<NodeId>,
    /// Whether the content differs from page to page.
    pub has_page_number: bool,
    /// Whether the content tells how many pages there are.
    pub has_total: bool,
}

pub(crate) struct Builder<'a, 'c> {
    pub document: &'a Document,
    pub cascade: &'c mut Cascade<'a>,
    pub assets: &'c mut Assets<'a>,
    pub diagnostics: &'c mut Diagnostics,
    pub known: &'c Known,
    pub counters: Counters,
    pub boxes: Boxes,
    quotes: usize,
    /// Where the next text comes from.
    origin: Origin,
    /// Styles of the boxes around lines, by the address of the style of the block that they are
    /// in, which is kept so that the address stays its own. Thousands of cells share one.
    around_lines: HashMap<*const Style, [Rc<Style>; 2]>,
    /// Whether long tables keep no boxes for the rows of their body.
    in_parts: bool,
    /// Boxes with columns that are open.
    in_columns: usize,
    /// Styles of the elements in the next row, if they are known already.
    known_styles: Option<Rc<[CellStyle]>>,
    /// Those of the row that is read, if it is one of a long table.
    row_styles: Option<Vec<CellStyle>>,
}

/// Content of a block while it is collected.
struct Flow {
    style: Rc<Style>,
    children: Vec<BoxId>,
    line: Inline,
    /// Text of the line.
    text: String,
    /// Spans that are open.
    open: Vec<usize>,
    /// Whether the text ends with a blank that swallows others.
    after_blank: bool,
    /// Whether every child is a box of its own, as in flex containers.
    is_apart: bool,
}

impl Span {
    /// Whether it can have a background and a border. One that only passes on its style
    /// has none.
    pub fn has_box(&self) -> bool {
        self.style.display != Display::Contents
    }
}

impl Inline {
    fn new(style: Rc<Style>) -> Self {
        Self {
            text: Arc::default(),
            spans: vec![Span {
                style,
                element: None,
                parent: 0,
                starts: false,
                ends: false,
            }],
            pieces: Vec::new(),
            is_first: false,
        }
    }

    /// Whether nothing would show with this text.
    fn is_empty(&self, text: &str) -> bool {
        self.pieces.iter().all(|(at, piece)| match piece {
            Piece::Text(span, ..) => {
                let space = self.spans[*span].style.text.white_space;
                space.collapses() && text[*at..].trim_matches(' ').is_empty()
            }
            Piece::Open(span) | Piece::Close(span) => {
                let style = &self.spans[*span].style;
                let sides = [1, 3].map(|side| {
                    style.padding[side].fixed() == Some(0.0)
                        && style.border[side].used() == 0.0
                        && style.margin[side].is_none_or(|own| own.fixed() == Some(0.0))
                });
                sides == [true; 2]
            }
            Piece::Box(..) | Piece::Float(_) | Piece::Absolute(_) | Piece::Leader(_) => false,
        })
    }
}

impl Flow {
    fn new(style: Rc<Style>, is_apart: bool) -> Self {
        Self {
            line: Inline::new(style.clone()),
            text: String::new(),
            style,
            children: Vec::new(),
            open: vec![0],
            after_blank: true,
            is_apart,
        }
    }

    fn span(&self) -> usize {
        self.open.last().copied().unwrap_or(0)
    }
}

impl Boxes {
    pub fn new() -> Self {
        Self {
            all: Vec::new(),
            root: 0,
            fixed: Vec::new(),
            bands: [None, None],
            wanted: Vec::new(),
            strings: Vec::new(),
            unseen: Vec::new(),
            has_page_number: false,
            has_total: false,
        }
    }

    fn add(&mut self, element: Option<NodeId>, style: Rc<Style>, kind: Kind) -> BoxId {
        self.all.push(Boxed {
            element,
            style,
            kind,
            children: Vec::new(),
            marker: None,
        });
        self.all.len() - 1
    }
}

/// Puts boxes into one with a width and height.
fn within(mut boxes: Boxes, parent: &Style, width: f32, height: Size) -> Boxes {
    let mut around = Style::inside(parent);
    around.display = Display::Block;
    around.position = Position::Relative;
    around.width = Size::Length(Length::px(width));
    around.height = height;
    let inner = boxes.root;
    boxes.root = boxes.add(None, Rc::new(around), Kind::Block);
    boxes.all[boxes.root].children = vec![inner];
    boxes
}

/// The style of a box that belongs to no element, inside of one that does.
pub(crate) fn anonymous(parent: &Style, display: Display) -> Rc<Style> {
    let mut style = Style::inside(parent);
    style.display = display;
    Rc::new(style)
}

impl<'a, 'c> Builder<'a, 'c> {
    pub fn new(
        document: &'a Document,
        cascade: &'c mut Cascade<'a>,
        assets: &'c mut Assets<'a>,
        diagnostics: &'c mut Diagnostics,
        known: &'c Known,
    ) -> Self {
        Self {
            document,
            cascade,
            assets,
            diagnostics,
            known,
            counters: Counters::default(),
            boxes: Boxes::new(),
            quotes: 0,
            origin: Origin::new(ROOT, Slot::Own),
            around_lines: HashMap::new(),
            in_parts: false,
            in_columns: 0,
            known_styles: None,
            row_styles: None,
        }
    }

    /// Lets long tables make the boxes of their rows only when they are needed.
    pub fn in_parts(mut self) -> Self {
        self.in_parts = true;
        self
    }

    /// Makes the boxes of rows of a long table again, after others. Returns their cells, too.
    pub fn rows(mut self, rows: Vec<(usize, TableRow)>, boxes: Boxes) -> (Boxes, Vec<TableCell>) {
        self.boxes = boxes;
        // These are known since the rows were made for the first time.
        let known = [self.boxes.wanted.len(), self.boxes.strings.len()];
        let mut all = Vec::new();
        for (index, row) in rows {
            let (Some(source), Some(id)) = (row.source, row.element) else {
                continue;
            };
            self.counters = source.before.counters.clone();
            self.quotes = source.before.quotes;
            self.known_styles = source.styles;
            let mut own = Table::default();
            let children = &self.document.nodes[id].children;
            self.row(
                Some(id),
                row.style,
                children,
                None,
                &mut own,
                &mut Vec::new(),
            );
            all.extend(
                own.cells
                    .into_iter()
                    .map(|cell| TableCell { row: index, ..cell }),
            );
        }
        self.boxes.wanted.truncate(known[0]);
        self.boxes.strings.truncate(known[1]);
        (self.boxes, all)
    }

    /// Makes the boxes of an element and all that is inside of it.
    pub fn element(mut self, id: NodeId, parent: &Rc<Style>) -> Boxes {
        let (style, added) = self
            .cascade
            .styles(id, parent, self.assets, self.diagnostics);
        self.counters.open();
        self.count(id, &style);
        self.boxes.root = self.block(id, style, &added);
        self.counters.close();
        self.boxes.all.shrink_to_fit();
        self.boxes
    }

    /// Makes the boxes of an element that is on every page, in one of the size of the area
    /// inside of the margins.
    pub fn fixed(self, id: NodeId, parent: &Rc<Style>, area: [f32; 2]) -> Boxes {
        let boxes = self.element(id, parent);
        within(boxes, parent, area[0], Size::Length(Length::px(area[1])))
    }

    /// Makes the boxes of a header or footer that is in the margin of every page. It takes the
    /// whole width.
    pub fn band(self, id: NodeId, parent: &Rc<Style>, width: f32) -> Boxes {
        let mut boxes = self.element(id, parent);
        let own = &mut boxes.all[boxes.root].style;
        let mut style = Style::clone(own);
        style.margin = [Some(Length::px(0.0)); 4];
        style.width = Size::Length(Length::px(width));
        style.border_box = true;
        style.position = Position::Static;
        style.float = taffy::Float::None;
        *own = Rc::new(style);
        within(boxes, parent, width, Size::Auto)
    }

    /// Makes a box with the text that a style adds to a page.
    pub fn content(mut self, style: Rc<Style>) -> Boxes {
        self.counters.open();
        let mut flow = Flow::new(style.clone(), false);
        self.parts(&style, None, &mut flow);
        let children = self.finish(flow);
        self.boxes.root = self.boxes.add(None, style, Kind::Block);
        self.boxes.all[self.boxes.root].children = children;
        self.boxes
    }

    fn count(&mut self, id: NodeId, style: &Style) {
        let name = self.document.html_name(id).map(|name| &**name);
        if matches!(name, Some("ol" | "ul" | "menu" | "dir")) {
            let get = |name: &str| self.document.attribute(id, name);
            let is_reversed = get("reversed").is_some();
            let start = get("start").and_then(|start| start.trim().parse::<i32>().ok());
            let start = start.unwrap_or_else(|| match is_reversed {
                true => {
                    let children = self.document.nodes[id].children.iter();
                    let is_item = |id: &&NodeId| {
                        let name = self.document.html_name(**id);
                        name.is_some_and(|name| &**name == "li")
                    };
                    i32::try_from(children.filter(is_item).count()).unwrap_or(i32::MAX)
                }
                false => 1,
            });
            let step = if is_reversed { -1 } else { 1 };
            self.counters.reset("list-item", start.saturating_sub(step));
            self.counters.step(step);
        }
        for (name, value) in &style.counter_reset {
            self.counters.reset(name, *value);
        }
        if style.display == Display::ListItem && name != Some("summary") {
            let value = self.document.attribute(id, "value");
            let value = value.and_then(|value| value.trim().parse().ok());
            let changes = |all: &[(String, i32)]| all.iter().any(|(name, _)| name == "list-item");
            if !changes(&style.counter_increment) && !changes(&style.counter_set) {
                self.counters.item(value);
            }
        }
        for (name, value) in &style.counter_increment {
            self.counters.increment(name, *value);
        }
        for (name, value) in &style.counter_set {
            self.counters.set(name, *value);
        }
        for (name, parts) in &style.string_set {
            let parts = parts.iter().map(|part| self.part(part, style, Some(id)));
            let text = parts.collect();
            self.boxes.strings.push((id, name.clone(), text));
        }
    }

    /// Makes the box of an element that is not in a line.
    fn block(&mut self, id: NodeId, style: Rc<Style>, added: &Added) -> BoxId {
        if let Some(kind) = self.replaced(id, &style) {
            return self.boxes.add(Some(id), style, kind);
        }
        if self.is_replaced(id) && !self.is_svg(id) {
            return self.missing(id, &style);
        }
        match style.display {
            Display::Table | Display::InlineTable => {
                return self.table(Some(id), style, &self.document.nodes[id].children, added);
            }
            _ => {}
        }
        let kind = match style.display {
            Display::Flex | Display::InlineFlex => Kind::Flex,
            Display::Grid | Display::InlineGrid => Kind::Grid,
            _ => Kind::Block,
        };
        let is_apart = !matches!(kind, Kind::Block);
        let index = self.boxes.add(Some(id), style.clone(), kind);
        let mut flow = Flow::new(style.clone(), is_apart);
        if style.display == Display::ListItem {
            self.marker(index, &style, added[2].as_ref(), &mut flow);
        }
        let columns = &style.columns;
        let has_columns = !is_apart && (columns.width.is_some() || columns.count.is_some());
        self.in_columns += usize::from(has_columns);
        self.inside(id, added, &mut flow);
        self.in_columns -= usize::from(has_columns);
        let mut children = self.finish(flow);
        if has_columns {
            children = self.columns(&style, &children);
        }
        self.boxes.all[index].children = children;
        index
    }

    /// Puts the content of a block into columns. What goes across all of them is between
    /// others.
    fn columns(&mut self, style: &Rc<Style>, children: &[BoxId]) -> Vec<BoxId> {
        let is_across = |id: &BoxId| {
            let own = &self.boxes.all[*id].style;
            own.spans_columns && !own.is_out_of_flow() && !own.float.is_floated()
        };
        let parts: Vec<_> = children
            .chunk_by(|a, b| !is_across(a) && !is_across(b))
            .map(|part| (part.to_vec(), is_across(&part[0])))
            .collect();
        let mut out = Vec::with_capacity(parts.len());
        for (part, is_across) in parts {
            if is_across {
                out.extend(part);
                continue;
            }
            let mut inner = Style::inside(style);
            inner.display = Display::FlowRoot;
            // Boxes with places of their own go along with the columns.
            inner.position = Position::Relative;
            let content = self.boxes.add(None, Rc::new(inner), Kind::Block);
            self.boxes.all[content].children = part;
            let own = anonymous(style, Display::FlowRoot);
            let index = self.boxes.add(None, own, Kind::Columns(style.clone()));
            self.boxes.all[index].children = vec![content];
            out.push(index);
        }
        out
    }

    /// Adds the content of an element, with what style sheets put before and after it.
    fn inside(&mut self, id: NodeId, added: &Added, flow: &mut Flow) {
        self.counters.open();
        if let Some(style) = &added[0] {
            self.added(id, style, Slot::Before, flow);
        }
        let name = self.document.html_name(id).map(|name| &**name);
        let has = |name: &str| self.document.attribute(id, name).is_some();
        match name {
            Some("progress" | "meter") => self.bar(id, flow),
            Some("details") if !has("open") => {
                // Only its title shows until it is opened.
                let children = self.document.nodes[id].children.iter().copied();
                let is_title = |id: &NodeId| {
                    self.document
                        .html_name(*id)
                        .is_some_and(|name| &**name == "summary")
                };
                let title: Vec<_> = children.filter(is_title).take(1).collect();
                self.children(&title, flow);
            }
            _ => match self
                .own_text(id)
                .inspect(|_| self.origin = Origin::new(id, Slot::Own))
            {
                Some(text) if !has("value") && has("placeholder") => {
                    let parent = flow.span();
                    let mut style = Style::inside(&flow.line.spans[parent].style);
                    style.text.color = Color::opaque(0x75, 0x75, 0x75);
                    self.open(None, Rc::new(style), parent, flow, true);
                    self.text(&text, flow);
                    self.close(flow);
                }
                Some(text) => self.text(&text, flow),
                None => self.children(&self.document.nodes[id].children, flow),
            },
        }
        if let Some(style) = &added[1] {
            self.added(id, style, Slot::After, flow);
        }
        self.counters.close();
    }

    /// The filled part of `progress` and `meter`.
    fn bar(&mut self, id: NodeId, flow: &mut Flow) {
        let get = |name: &str| {
            self.document
                .attribute(id, name)?
                .trim()
                .parse::<f32>()
                .ok()
        };
        let is_meter = self
            .document
            .html_name(id)
            .is_some_and(|name| &**name == "meter");
        let least = get("min").filter(|_| is_meter).unwrap_or(0.0);
        let most = get("max")
            .filter(|most| *most > least)
            .unwrap_or(least + 1.0);
        let Some(value) = get("value") else { return };
        let part = ((value - least) / (most - least)).clamp(0.0, 1.0);
        let mut style = Style::inside(&flow.style);
        style.display = Display::Block;
        style.width = Size::Length(Length::fraction(part));
        style.height = Size::Length(Length::fraction(1.0));
        style.radius = flow.style.radius;
        style.background_color = Some(match is_meter {
            true => Color::opaque(0x10, 0x7c, 0x10),
            false => Color::opaque(0x00, 0x75, 0xff),
        });
        let index = self.boxes.add(None, Rc::new(style), Kind::Block);
        self.flush(flow);
        flow.children.push(index);
    }

    /// Text of an element that is not in the elements inside of it.
    fn own_text(&mut self, id: NodeId) -> Option<String> {
        let get = |name: &str| self.document.attribute(id, name);
        let name = match &**self.document.html_name(id)? {
            // ReportForge writes the numbers of pages like this.
            "span" => match get("data-rf-page")? {
                "number" => "folio-page-number",
                "total" => "folio-total-pages",
                _ => return None,
            },
            name => name,
        };
        Some(match name {
            "input" => {
                let kind = get("type").unwrap_or("text").to_ascii_lowercase();
                let value = get("value");
                match &*kind {
                    "checkbox" | "radio" => String::new(),
                    "submit" => value.unwrap_or("Submit").to_owned(),
                    "reset" => value.unwrap_or("Reset").to_owned(),
                    "password" => "•".repeat(value.unwrap_or("").chars().count()),
                    _ => value.or(get("placeholder")).unwrap_or("").to_owned(),
                }
            }
            "select" => {
                let options: Vec<_> = self
                    .document
                    .descendants(id)
                    .filter(|id| {
                        let name = self.document.html_name(*id);
                        name.is_some_and(|name| &**name == "option")
                    })
                    .collect();
                let is_chosen = |id: &&NodeId| self.document.attribute(**id, "selected").is_some();
                let chosen = options.iter().find(is_chosen).or(options.first());
                chosen.map_or_else(String::new, |id| self.document.text(*id))
            }
            "folio-page-number" => {
                self.boxes.has_page_number = true;
                self.page_of(id)
            }
            "folio-total-pages" => {
                self.boxes.has_total = true;
                self.known.pages.max(1).to_string()
            }
            _ => return None,
        })
    }

    /// Number of the page that an element is on.
    fn page_of(&mut self, id: NodeId) -> String {
        if let Some(page) = self.known.current {
            return page.to_string();
        }
        self.boxes.wanted.push(id);
        self.known.places.get(&id).copied().unwrap_or(1).to_string()
    }

    fn children(&mut self, children: &[NodeId], flow: &mut Flow) {
        let mut index = 0;
        while let Some(id) = children.get(index).copied() {
            index += 1;
            match &self.document.nodes[id].content {
                Content::Text(text) => {
                    let text = text.clone();
                    self.origin = Origin::new(id, Slot::Own);
                    self.text(&text, flow);
                }
                Content::Element(_) => {
                    let parent = flow.line.spans[flow.span()].style.clone();
                    let (style, added) =
                        self.cascade
                            .styles(id, &parent, self.assets, self.diagnostics);
                    if style.display.is_table_part() && !flow.is_apart {
                        // Parts without a table are in one of their own.
                        let start = index - 1;
                        while let Some(next) = children.get(index)
                            && self.goes_on(*next, &parent)
                        {
                            index += 1;
                        }
                        let own = anonymous(&parent, Display::Table);
                        self.flush(flow);
                        let parts = &children[start..index];
                        let table = self.table(None, own, parts, &Added::default());
                        flow.children.push(table);
                        continue;
                    }
                    self.child(id, style, &added, flow);
                }
                Content::Other => {}
            }
        }
    }

    /// Whether a node belongs to the same table as the part of one before it.
    fn goes_on(&mut self, id: NodeId, parent: &Rc<Style>) -> bool {
        match &self.document.nodes[id].content {
            Content::Text(text) => text.trim().is_empty(),
            Content::Element(_) => {
                let (style, _) = self
                    .cascade
                    .styles(id, parent, self.assets, self.diagnostics);
                style.display.is_table_part()
            }
            Content::Other => true,
        }
    }

    /// Adds an element to the content of another one.
    fn child(&mut self, id: NodeId, style: Rc<Style>, added: &Added, flow: &mut Flow) {
        if style.display == Display::None {
            return;
        }
        let element = self.document.element(id);
        if element.is_some_and(|own| &*own.name.local == "math") {
            self.diagnostics.report(
                DiagnosticKind::Approximated,
                "html.element",
                "`<math>` is shown as plain text",
            );
        }
        if let Some(name @ ("br" | "wbr")) = self.document.html_name(id).map(|name| &**name) {
            let c = if name == "br" { '\n' } else { '\u{200b}' };
            let at = flow.text.len();
            let piece = Piece::Text(flow.span(), false, Origin::new(id, Slot::Own));
            flow.line.pieces.push((at, piece));
            flow.text.push(c);
            flow.after_blank = name == "br" || flow.after_blank;
            return;
        }
        self.count(id, &style);
        if let Some(side) = self.band_side(id) {
            let parent = flow.line.spans[flow.span()].style.clone();
            if self.boxes.bands[side].is_none() {
                self.boxes.bands[side] = Some((id, parent));
                return;
            }
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "html.data-repeat",
                "only the first header and the first footer with `data-repeat` are on every page",
            );
        }
        if style.position == Position::Fixed {
            let parent = flow.line.spans[flow.span()].style.clone();
            self.boxes.fixed.push((id, parent));
            return;
        }
        if style.display == Display::Contents {
            // Only what is inherited counts.
            let parent = flow.span();
            self.open(Some(id), style, parent, flow, false);
            self.inside(id, added, flow);
            flow.open.pop();
            return;
        }
        let is_line = style.display == Display::Inline && !flow.is_apart;
        if is_line && !self.is_replaced(id) {
            let parent = flow.span();
            self.open(Some(id), style.clone(), parent, flow, true);
            self.inside(id, added, flow);
            self.close(flow);
            return;
        }
        let index = self.block(id, style.clone(), added);
        self.place(index, &style, flow);
    }

    /// Whether an element is a header (0) or footer (1) for the margins of all pages: one with
    /// `data-repeat` directly in the body.
    fn band_side(&self, id: NodeId) -> Option<usize> {
        let side = match &**self.document.html_name(id)? {
            "header" => 0,
            "footer" => 1,
            _ => return None,
        };
        self.document.attribute(id, "data-repeat")?;
        let parent = self.document.html_name(self.document.nodes[id].parent?)?;
        (&**parent == "body").then_some(side)
    }

    /// Adds a finished box to the content of a block.
    fn place(&mut self, index: BoxId, style: &Rc<Style>, flow: &mut Flow) {
        let at = flow.text.len();
        let has_line = !flow.is_apart && !flow.line.is_empty(&flow.text);
        if style.is_out_of_flow() {
            match has_line {
                true => flow.line.pieces.push((at, Piece::Absolute(index))),
                false => {
                    self.flush(flow);
                    flow.children.push(index);
                }
            }
        } else if style.float.is_floated() && !flow.is_apart {
            match has_line {
                true => flow.line.pieces.push((at, Piece::Float(index))),
                false => {
                    self.flush(flow);
                    flow.children.push(index);
                }
            }
        } else if style.display.is_inline() && !flow.is_apart {
            flow.line.pieces.push((at, Piece::Box(index, flow.span())));
            flow.text.push(OBJECT);
            flow.after_blank = false;
        } else {
            self.flush(flow);
            flow.children.push(index);
        }
    }

    /// Starts an element in a line. One that only passes on its style has no box.
    fn open(
        &mut self,
        element: Option<NodeId>,
        style: Rc<Style>,
        parent: usize,
        flow: &mut Flow,
        has_box: bool,
    ) -> usize {
        let index = flow.line.spans.len();
        flow.line.spans.push(Span {
            style,
            element,
            parent,
            starts: has_box,
            ends: false,
        });
        if has_box {
            let at = flow.text.len();
            flow.line.pieces.push((at, Piece::Open(index)));
        }
        flow.open.push(index);
        index
    }

    fn close(&mut self, flow: &mut Flow) {
        // A block inside of the element can have started new lines, whose spans have
        // other numbers.
        if flow.open.len() > 1
            && let Some(span) = flow.open.pop()
        {
            flow.line.spans[span].ends = true;
            let at = flow.text.len();
            flow.line.pieces.push((at, Piece::Close(span)));
        }
    }

    /// Ends the lines so far, because a block follows.
    fn flush(&mut self, flow: &mut Flow) {
        let mut next = Inline::new(flow.style.clone());
        // Elements that are still open go on after the block.
        let mut open = vec![0];
        for own in &flow.open[1..] {
            let span = &flow.line.spans[*own];
            let index = next.spans.len();
            next.spans.push(Span {
                style: span.style.clone(),
                element: span.element,
                parent: open.last().copied().unwrap_or(0),
                starts: false,
                ends: false,
            });
            let had_box = flow
                .line
                .pieces
                .iter()
                .any(|(_, piece)| matches!(piece, Piece::Open(span) if span == own));
            if had_box {
                next.pieces.push((0, Piece::Open(index)));
            }
            open.push(index);
        }
        let line = std::mem::replace(&mut flow.line, next);
        flow.open = open;
        flow.after_blank = true;
        let text = std::mem::take(&mut flow.text);
        self.end_line(line, text, flow);
    }

    /// Makes the box of finished lines, if they show anything.
    fn end_line(&mut self, mut line: Inline, text: String, flow: &mut Flow) {
        line.is_first = flow.children.is_empty();
        if line.is_empty(&text) {
            return;
        }
        line.text = text.into();
        line.spans.shrink_to_fit();
        line.pieces.shrink_to_fit();
        let own = self.around_lines.entry(Rc::as_ptr(&flow.style));
        let [_, style] = own.or_insert_with(|| {
            let own = anonymous(&flow.style, Display::Block);
            [flow.style.clone(), own]
        });
        let index = self
            .boxes
            .add(None, style.clone(), Kind::Inline(Box::new(line)));
        flow.children.push(index);
    }

    fn finish(&mut self, mut flow: Flow) -> Vec<BoxId> {
        let line = Inline {
            text: Arc::default(),
            spans: Vec::new(),
            pieces: Vec::new(),
            is_first: false,
        };
        let line = std::mem::replace(&mut flow.line, line);
        let text = std::mem::take(&mut flow.text);
        self.end_line(line, text, &mut flow);
        let mut children = flow.children;
        if flow.is_apart
            && children
                .iter()
                .any(|id| self.boxes.all[*id].style.order != 0)
        {
            children.sort_by_key(|id| self.boxes.all[*id].style.order);
        }
        children.shrink_to_fit();
        children
    }

    /// Adds text, whose blanks become one unless the style keeps them.
    fn text(&mut self, text: &str, flow: &mut Flow) {
        let span = flow.span();
        let style = flow.line.spans[span].style.clone();
        let own = &style.text;
        let space = own.white_space;
        let start = flow.text.len();
        let mut out = String::with_capacity(text.len());
        let mut text = text;
        if flow.is_apart && space.collapses() {
            text = text.trim_matches([' ', '\t', '\n', '\r', '\u{c}']);
        }
        let mut after_blank = flow.after_blank;
        for c in text.chars() {
            match c {
                '\r' | '\u{c}' if space.collapses() => {}
                '\r' => {}
                '\n' if space.keeps_lines() => {
                    if space == WhiteSpace::PreLine && out.ends_with(' ') {
                        out.pop();
                    }
                    out.push('\n');
                    after_blank = true;
                }
                ' ' | '\t' | '\n' if space.collapses() => {
                    if !after_blank {
                        out.push(' ');
                    }
                    after_blank = true;
                }
                // These would end a paragraph or stand for a box.
                '\u{2029}' | '\u{2028}' | '\u{85}' | OBJECT | '\u{b}' => out.push(' '),
                _ => {
                    out.push(c);
                    after_blank = false;
                }
            }
        }
        if out.is_empty() {
            return;
        }
        flow.after_blank = after_blank && space.collapses();
        let before = flow.text.chars().next_back();
        let out = transformed(out, own.transform, before);
        if own.small_caps {
            // Small letters are capital ones of a smaller size.
            let mut at = start;
            for part in out
                .as_str()
                .split_inclusive(|_: char| true)
                .collect::<Vec<_>>()
                .chunk_by(|a, b| is_small(a) == is_small(b))
            {
                let text: String = part.concat();
                let small = is_small(&text);
                flow.line
                    .pieces
                    .push((at, Piece::Text(span, small, self.origin)));
                match small {
                    true => flow.text.push_str(&text.to_uppercase()),
                    false => flow.text.push_str(&text),
                }
                at = flow.text.len();
            }
        } else {
            flow.line
                .pieces
                .push((start, Piece::Text(span, false, self.origin)));
            flow.text.push_str(&out);
        }
        if flow.is_apart {
            // The next element is a box of its own.
            self.flush(flow);
        }
    }

    /// Adds the box that a style sheet puts before or after the content of an element.
    fn added(&mut self, id: NodeId, style: &Rc<Style>, slot: Slot, flow: &mut Flow) {
        if style.content.is_none() || style.display == Display::None {
            return;
        }
        self.origin = Origin::new(id, slot);
        self.count(ROOT_LIKE, style);
        if style.display == Display::Inline && !flow.is_apart {
            let parent = flow.span();
            self.open(None, style.clone(), parent, flow, true);
            self.parts(style, Some(id), flow);
            self.close(flow);
            return;
        }
        let kind = match style.display {
            Display::Flex | Display::InlineFlex => Kind::Flex,
            Display::Grid | Display::InlineGrid => Kind::Grid,
            _ => Kind::Block,
        };
        let index = self.boxes.add(None, style.clone(), kind);
        let mut own = Flow::new(style.clone(), false);
        self.parts(style, Some(id), &mut own);
        let children = self.finish(own);
        self.boxes.all[index].children = children;
        self.place(index, style, flow);
    }

    /// Adds what the property `content` describes.
    fn parts(&mut self, style: &Rc<Style>, id: Option<NodeId>, flow: &mut Flow) {
        for part in style.content.iter().flatten() {
            match part {
                ContentPart::Image(address) => {
                    if let Some(image) = self.assets.image(address) {
                        let own = anonymous(style, Display::InlineBlock);
                        let index = self.boxes.add(None, own.clone(), Kind::Image(image));
                        self.place(index, &own, flow);
                    }
                }
                ContentPart::Leader(text) => {
                    let at = flow.text.len();
                    flow.line.pieces.push((at, Piece::Leader(flow.span())));
                    flow.text.push_str(text);
                    flow.after_blank = false;
                }
                // Line feeds that a style sheet writes only count if it keeps them.
                _ => {
                    let text = self.part(part, style, id);
                    self.text(&text, flow);
                }
            }
        }
    }

    /// Text of a part of `content` or `string-set`.
    fn part(&mut self, part: &ContentPart, style: &Style, id: Option<NodeId>) -> String {
        match part {
            ContentPart::Text(text) => text.clone(),
            ContentPart::Attribute(name) => {
                let value = id.and_then(|id| self.document.attribute(id, name));
                value.unwrap_or("").to_owned()
            }
            ContentPart::Image(_) | ContentPart::Leader(_) => String::new(),
            ContentPart::Counter(name, form) => match &**name {
                "page" => {
                    self.boxes.has_page_number = true;
                    let page = match id {
                        Some(id) => self.page_of(id).parse().unwrap_or(1),
                        None => self.known.current.unwrap_or(1),
                    };
                    format_number(i32::try_from(page).unwrap_or(i32::MAX), form)
                }
                "pages" => {
                    self.boxes.has_total = true;
                    let pages = i32::try_from(self.known.pages.max(1));
                    format_number(pages.unwrap_or(i32::MAX), form)
                }
                name => format_number(self.counters.get(name), form),
            },
            ContentPart::Counters(name, between, form) => {
                let all = self.counters.all(name).into_iter();
                let all: Vec<_> = all.map(|value| format_number(value, form)).collect();
                all.join(between)
            }
            ContentPart::PageOf(target) => match self.target(target, id) {
                Some(target) => {
                    self.boxes.wanted.push(target);
                    let page = self.known.places.get(&target).copied();
                    page.unwrap_or(1).to_string()
                }
                None => String::new(),
            },
            ContentPart::TextOf(target) => {
                let target = self.target(target, id);
                target.map_or_else(String::new, |id| self.document.text(id))
            }
            ContentPart::Own => id.map_or_else(String::new, |id| plain_text(self.document, id)),
            ContentPart::Stored(name, which) => {
                self.boxes.has_page_number = true;
                let known = self.known.strings.iter();
                let mut own = known.filter(|((own, kind), _)| own == name && kind == which);
                own.next()
                    .map_or_else(String::new, |(_, text)| text.clone())
            }
            ContentPart::Quote { opens, shows } => {
                if !opens {
                    self.quotes = self.quotes.saturating_sub(1);
                }
                let mark = quote(style, self.quotes, *opens);
                if *opens {
                    self.quotes += 1;
                }
                if *shows { mark } else { String::new() }
            }
        }
    }

    /// The element that an address such as `#name` means. It can come from an attribute.
    fn target(&mut self, address: &str, id: Option<NodeId>) -> Option<NodeId> {
        let address = match address.strip_prefix('@') {
            Some(attribute) => self.document.attribute(id?, attribute)?,
            None => address,
        };
        let name = address.strip_prefix('#')?;
        self.assets.element_named(self.document, name)
    }

    fn marker(
        &mut self,
        index: BoxId,
        style: &Rc<Style>,
        own: Option<&Rc<Style>>,
        flow: &mut Flow,
    ) {
        let mut own = own.map_or_else(
            || {
                let mut own = Style::inside(style);
                own.text.transform = TextTransform::None;
                own.text.indent = crate::css::value::Length::ZERO;
                own
            },
            |own| Style::clone(own),
        );
        if !own.text.list_inside {
            // A blank at its end is the space before the text of the item.
            own.text.white_space = WhiteSpace::Pre;
        }
        let own = Rc::new(own);
        if let Some(id) = self.boxes.all[index].element {
            self.origin = Origin::new(id, Slot::Marker);
        }
        let form = &own.text.list_style;
        let image = own.text.list_image.clone();
        let image = image.and_then(|address| self.assets.image(&address));
        let mut content = Flow::new(own.clone(), false);
        if own.content.is_some() {
            self.parts(&own, self.boxes.all[index].element, &mut content);
        } else if let Some(image) = image {
            let style = anonymous(&own, Display::InlineBlock);
            let image = self.boxes.add(None, style.clone(), Kind::Image(image));
            self.place(image, &style, &mut content);
            content.after_blank = false;
            self.text("\u{a0}", &mut content);
        } else {
            match form {
                ListStyle::None => return,
                ListStyle::Disc | ListStyle::Circle | ListStyle::Square
                    if !own.text.list_inside =>
                {
                    self.boxes.all[index].marker = Some(Box::new(Marker::Sign(form.clone(), own)));
                    return;
                }
                ListStyle::Disc => self.text("•\u{a0}", &mut content),
                ListStyle::Circle => self.text("◦\u{a0}", &mut content),
                ListStyle::Square => self.text("▪\u{a0}", &mut content),
                ListStyle::Text(text) => self.text(text, &mut content),
                form => {
                    let number = format_number(self.counters.get("list-item"), form);
                    self.text(&format!("{number}.\u{a0}"), &mut content);
                }
            }
        }
        if own.text.list_inside {
            // It is the first text of the item.
            let start = flow.text.len();
            let offset = flow.line.spans.len();
            flow.text.push_str(&content.text);
            let spans = content
                .line
                .spans
                .into_iter()
                .map(|span| Span { parent: 0, ..span });
            flow.line.spans.extend(spans);
            let pieces = content.line.pieces.into_iter().map(|(at, piece)| {
                let piece = match piece {
                    Piece::Text(span, small, origin) => Piece::Text(span + offset, small, origin),
                    Piece::Leader(span) => Piece::Leader(span + offset),
                    Piece::Box(id, span) => Piece::Box(id, span + offset),
                    other => other,
                };
                (at + start, piece)
            });
            flow.line.pieces.extend(pieces);
            flow.after_blank = true;
            return;
        }
        content.line.text = content.text.into();
        let line = Kind::Inline(Box::new(content.line));
        let marker = self.boxes.add(None, own, line);
        self.boxes.all[index].marker = Some(Box::new(Marker::Box(marker)));
    }

    fn is_replaced(&self, id: NodeId) -> bool {
        let name = self.document.html_name(id).map(|name| &**name);
        match name {
            Some("img" | "folio-qr" | "folio-barcode") => true,
            Some("canvas" | "video" | "iframe" | "object" | "embed") => true,
            Some(_) => false,
            None => self.is_svg(id),
        }
    }

    fn is_svg(&self, id: NodeId) -> bool {
        let element = self.document.element(id);
        element.is_some_and(|own| {
            &*own.name.local == "svg" && &*own.name.ns == "http://www.w3.org/2000/svg"
        })
    }

    /// What an element shows instead of its content.
    fn replaced(&mut self, id: NodeId, style: &Rc<Style>) -> Option<Kind> {
        if self.is_svg(id) {
            let xml = self.document.to_xml(id);
            // Its text and lines can have the colour of the text around it.
            let foliarch_core::word::Rgb(r, g, b) = style.text.color.rgb;
            let head = format!("<svg color=\"#{r:02x}{g:02x}{b:02x}\"");
            let xml = match xml.contains(" color=") {
                true => xml,
                false => xml.replacen("<svg", &head, 1),
            };
            return Some(match self.assets.svg(xml.as_bytes()) {
                Some(image) => Kind::Image(image),
                None => Kind::Block,
            });
        }
        let name = self.document.html_name(id)?;
        let get = |name: &str| self.document.attribute(id, name);
        match &**name {
            "img" => {
                let source = get("src").unwrap_or("").trim().to_owned();
                if source.is_empty() {
                    return None;
                }
                self.assets.image(&source).map(Kind::Image)
            }
            "folio-qr" | "folio-barcode" => {
                let value = get("value").map_or_else(|| self.document.text(id), str::to_owned);
                let kind = get("type").unwrap_or("");
                let code = crate::assets::code(name, value.trim(), kind, get("correction"));
                match code {
                    Ok(code) => Some(Kind::Code(Box::new(code.color(style.text.color.rgb)))),
                    Err(message) => {
                        self.diagnostics.report(
                            DiagnosticKind::Unsupported,
                            "html.code",
                            format!("`<{name}>` was left out: {message}"),
                        );
                        Some(Kind::Block)
                    }
                }
            }
            _ => None,
        }
    }

    /// A box of the size of an image that is missing, with the text that stands for it, or of
    /// another element that is not drawn.
    fn missing(&mut self, id: NodeId, style: &Rc<Style>) -> BoxId {
        let name = self.document.html_name(id).filter(|name| &***name != "img");
        if let Some(name) = name {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "html.element",
                format!("`<{name}>` is not drawn and leaves an empty box"),
            );
        }
        let mut style = Style::clone(style);
        if style.display == Display::Inline {
            style.display = Display::InlineBlock;
        }
        let style = Rc::new(style);
        let index = self.boxes.add(Some(id), style.clone(), Kind::Block);
        let mut flow = Flow::new(style, false);
        let text = self.document.attribute(id, "alt").unwrap_or("").to_owned();
        self.origin = Origin::new(id, Slot::Own);
        self.text(&text, &mut flow);
        let children = self.finish(flow);
        self.boxes.all[index].children = children;
        index
    }

    /// Makes a table from its parts.
    fn table(
        &mut self,
        id: Option<NodeId>,
        style: Rc<Style>,
        parts: &[NodeId],
        added: &Added,
    ) -> BoxId {
        let index = self.boxes.add(id, style.clone(), Kind::Block);
        let mut table = match self.long_table(&style, parts) {
            Some(table) => table,
            None => self.parts_of_table(&style, parts, false),
        };
        table.finish();
        if let Some(style) = added[0].as_ref().or(added[1].as_ref())
            && style.content.is_some()
        {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "html.table-content",
                "`::before` and `::after` of a table were left out",
            );
        }
        let cells = table.cells.iter().map(|cell| cell.index);
        self.boxes.all[index].children = cells.chain(table.captions.iter().copied()).collect();
        self.boxes.all[index].kind = Kind::Table(Box::new(table));
        index
    }

    fn parts_of_table(&mut self, style: &Rc<Style>, parts: &[NodeId], is_long: bool) -> Table {
        let mut table = Table {
            is_long,
            ..Table::default()
        };
        self.counters.open();
        self.table_parts(parts, style, None, &mut table, &mut Vec::new());
        self.counters.close();
        table
    }

    /// Makes a table that keeps no boxes for the rows of its body, if it is long and these
    /// have nothing that goes beyond their row.
    fn long_table(&mut self, style: &Rc<Style>, parts: &[NodeId]) -> Option<Table> {
        if !self.in_parts || self.in_columns > 0 || !self.is_long(parts) {
            return None;
        }
        let before = self.before();
        let known = [
            self.boxes.all.len(),
            self.boxes.wanted.len(),
            self.boxes.strings.len(),
            self.boxes.fixed.len(),
        ];
        let reports = std::mem::take(self.diagnostics);
        self.in_parts = false;
        let table = self.parts_of_table(style, parts, true);
        self.in_parts = true;
        let found = std::mem::replace(self.diagnostics, reports);
        if table.is_long {
            self.diagnostics.extend(found);
            return Some(table);
        }
        // Everything is made again.
        self.counters = before.counters;
        self.quotes = before.quotes;
        self.boxes.all.truncate(known[0]);
        self.boxes.wanted.truncate(known[1]);
        self.boxes.strings.truncate(known[2]);
        self.boxes.fixed.truncate(known[3]);
        None
    }

    /// Whether a table has many rows and no images that are drawn from its elements.
    fn is_long(&self, parts: &[NodeId]) -> bool {
        let children = |id: &NodeId| self.document.nodes[*id].children.len();
        // Most often every other child is a blank.
        if parts.len() + parts.iter().map(children).sum::<usize>() < LONG {
            return false;
        }
        let is_row = |id: &NodeId| {
            self.document
                .html_name(*id)
                .is_some_and(|name| &**name == "tr")
        };
        let inside = parts
            .iter()
            .flat_map(|id| &self.document.nodes[*id].children);
        if parts.iter().chain(inside).filter(|id| is_row(id)).count() < LONG {
            return false;
        }
        let mut all = parts.iter().flat_map(|id| self.document.descendants(*id));
        !all.any(|id| {
            let name = self.document.html_name(id).map(|name| &**name);
            matches!(name, Some("folio-qr" | "folio-barcode")) || self.is_svg(id)
        })
    }

    fn before(&self) -> Before {
        Before {
            counters: self.counters.clone(),
            quotes: self.quotes,
        }
    }

    /// Reads a row of a long table and drops its boxes. If they have to stay, the table is not
    /// long any more.
    fn source_row(
        &mut self,
        id: NodeId,
        style: Rc<Style>,
        group: Option<usize>,
        table: &mut Table,
    ) {
        let before = Rc::new(self.before());
        let start = self.boxes.all.len();
        let known = [
            self.boxes.wanted.len(),
            self.boxes.strings.len(),
            self.boxes.fixed.len(),
        ];
        let children = &self.document.nodes[id].children;
        self.row_styles = Some(Vec::new());
        let mut own = Table::default();
        self.row(
            Some(id),
            style.clone(),
            children,
            None,
            &mut own,
            &mut Vec::new(),
        );
        let styles = self.row_styles.take().unwrap_or_default();
        let stays = |own: &Boxed| {
            let style = &own.style;
            let breaks = [style.break_before, style.break_after];
            let breaks = breaks
                .iter()
                .any(|own| !matches!(own, BreakAround::Auto | BreakAround::Avoid));
            let kind = matches!(own.kind, Kind::Table(_) | Kind::Columns(_) | Kind::Code(_));
            breaks || kind || style.is_out_of_flow() || style.page.is_some()
        };
        let boxes = &self.boxes.all[start..];
        if self.boxes.fixed.len() > known[2]
            || own.cells.iter().any(|cell| cell.down > 1)
            || boxes.iter().any(stays)
        {
            table.is_long = false;
            return;
        }
        table.has_floats |= boxes.iter().any(|own| own.style.float.is_floated());
        let is_noted = self.boxes.wanted.len() > known[0]
            || self.boxes.strings.len() > known[1]
            || boxes.iter().any(|own| self.is_noted(own));
        let borders = own
            .cells
            .iter()
            .map(|cell| CellBorders::new(cell, &self.boxes.all[cell.index].style));
        let values = &mut table.values;
        let (borders, _) = values.borders.share(borders.collect(), |a, b| a == b);
        let (before, _) = values.before.share(before, |a, b| a == b);
        // Those of a row like no other one would only keep its styles in memory.
        let (styles, is_known) = values.styles.share(styles.into(), are_same);
        self.boxes.all.truncate(start);
        if self.around_lines.len() > MOST_AROUND {
            self.around_lines.clear();
        }
        self.cascade.trim();
        table.rows.push(TableRow {
            source: Some(Source {
                before,
                borders,
                styles: is_known.then_some(styles),
                is_noted,
            }),
            ..TableRow::new(style, group, Some(id))
        });
    }

    /// Whether the place of a box or of an element in its lines can count, or drawing it can
    /// have something to report.
    fn is_noted(&self, own: &Boxed) -> bool {
        let is_noted = |style: &Style, id: Option<NodeId>| {
            let element = id.is_some_and(|id| {
                let get = |name: &str| self.document.attribute(id, name);
                let name = self.document.html_name(id).map(|name| &**name);
                let is_link = matches!(name, Some("a" | "area"));
                let leads = get("href").is_none_or(|own| {
                    let own = own.trim().to_ascii_lowercase();
                    let known = ["#", "http:", "https:", "mailto:", "tel:"];
                    own.is_empty() || known.iter().any(|start| own.starts_with(start))
                });
                let is_heading = matches!(name, Some("h1" | "h2" | "h3" | "h4" | "h5" | "h6"));
                is_heading || get("id").is_some() || get("name").is_some() || is_link && !leads
            });
            element || style.backgrounds.iter().any(|own| own.image.is_some())
        };
        let spans = match &own.kind {
            Kind::Inline(inline) => &inline.spans[..],
            _ => &[],
        };
        is_noted(&own.style, own.element)
            || spans.iter().any(|own| is_noted(&own.style, own.element))
    }

    /// Adds parts of a table. `group` is the style and kind of the group they are in.
    fn table_parts(
        &mut self,
        parts: &[NodeId],
        parent: &Rc<Style>,
        group: Option<usize>,
        table: &mut Table,
        taken: &mut Vec<usize>,
    ) {
        // Cells and other content without a row are in one of their own.
        let mut loose: Vec<NodeId> = Vec::new();
        let was_long = table.is_long;
        for id in parts.iter().copied() {
            if was_long && !table.is_long {
                // It is made again in one piece.
                return;
            }
            let is_blank = match &self.document.nodes[id].content {
                Content::Text(text) => text.trim().is_empty(),
                Content::Element(_) => false,
                Content::Other => true,
            };
            if is_blank {
                continue;
            }
            let (style, added) = self
                .cascade
                .styles(id, parent, self.assets, self.diagnostics);
            let display = match self.document.element(id) {
                Some(_) => style.display,
                None => Display::Inline,
            };
            let is_row_like = matches!(
                display,
                Display::TableRow
                    | Display::TableHead
                    | Display::TableBody
                    | Display::TableFoot
                    | Display::TableCaption
                    | Display::TableColumn
                    | Display::TableColumnGroup
                    | Display::None
            );
            if !is_row_like {
                loose.push(id);
                continue;
            }
            self.loose_row(&mut loose, parent, group, table, taken);
            let children = &self.document.nodes[id].children;
            match display {
                Display::TableRow => {
                    self.count(id, &style);
                    if table.is_long && !table.is_repeated(group) {
                        self.source_row(id, style, group, table);
                        continue;
                    }
                    self.row(Some(id), style, children, group, table, taken);
                }
                Display::TableHead | Display::TableBody | Display::TableFoot => {
                    self.count(id, &style);
                    let own = table.add_group(display, style.clone(), Some(id));
                    taken.clear();
                    self.table_parts(children, &style, Some(own), table, taken);
                    table.end_group(own);
                    taken.clear();
                }
                Display::TableCaption => {
                    let caption = self.block(id, style, &added);
                    table.captions.push(caption);
                }
                Display::TableColumn => {
                    let count = self.span_of(id, "span");
                    table.columns.extend(vec![style; count]);
                }
                Display::TableColumnGroup => {
                    let before = table.columns.len();
                    self.table_parts(children, &style, group, table, taken);
                    if table.columns.len() == before {
                        let count = self.span_of(id, "span");
                        table.columns.extend(vec![style; count]);
                    }
                }
                Display::None => self.boxes.unseen.push(id),
                _ => {}
            }
        }
        self.loose_row(&mut loose, parent, group, table, taken);
    }

    /// Columns or rows that a cell or column goes over, as far as HTML allows it.
    fn span_of(&self, id: NodeId, name: &str) -> usize {
        let value = self.document.attribute(id, name);
        let value = value.and_then(|value| value.trim().parse::<usize>().ok());
        let [columns, rows] = MOST_SPAN;
        let most = if name == "rowspan" { rows } else { columns };
        value.unwrap_or(1).clamp(1, most as usize)
    }

    fn loose_row(
        &mut self,
        loose: &mut Vec<NodeId>,
        parent: &Rc<Style>,
        group: Option<usize>,
        table: &mut Table,
        taken: &mut Vec<usize>,
    ) {
        if loose.is_empty() {
            return;
        }
        let cells = std::mem::take(loose);
        table.is_long &= table.is_repeated(group);
        let style = anonymous(parent, Display::TableRow);
        self.row(None, style, &cells, group, table, taken);
    }

    fn row(
        &mut self,
        id: Option<NodeId>,
        style: Rc<Style>,
        cells: &[NodeId],
        group: Option<usize>,
        table: &mut Table,
        taken: &mut Vec<usize>,
    ) {
        self.counters.open();
        let known = self.known_styles.take();
        let mut known = known.iter().flat_map(|own| own.iter());
        let row = table.rows.len();
        table.rows.push(TableRow::new(style.clone(), group, id));
        taken
            .iter_mut()
            .for_each(|left| *left = left.saturating_sub(1));
        let mut column = 0;
        let mut others: Vec<NodeId> = Vec::new();
        let mut add = |this: &mut Self, index: BoxId, spans: [usize; 2], taken: &mut Vec<usize>| {
            let [across, down] = spans;
            while taken.get(column).is_some_and(|left| *left > 0) {
                column += 1;
            }
            if column + across > MAX_COLUMNS {
                this.diagnostics.report(
                    DiagnosticKind::Unsupported,
                    "html.table-columns",
                    format!("columns of a table after the first {MAX_COLUMNS} became one"),
                );
                column = column.min(MAX_COLUMNS - 1);
            }
            let across = across.min(MAX_COLUMNS - column);
            if taken.len() < column + across {
                taken.resize(column + across, 0);
            }
            taken[column..column + across].fill(down);
            table
                .cells
                .push(TableCell::new(index, [column, row], [across, down]));
            column += across;
        };
        for id in cells.iter().copied() {
            let is_blank = match &self.document.nodes[id].content {
                Content::Text(text) => text.trim().is_empty(),
                Content::Element(_) => false,
                Content::Other => true,
            };
            if is_blank {
                continue;
            }
            if self.document.element(id).is_some() {
                let (own, added) = match known.next() {
                    Some(known) => known.clone(),
                    None => self
                        .cascade
                        .styles(id, &style, self.assets, self.diagnostics),
                };
                if let Some(all) = &mut self.row_styles {
                    all.push((own.clone(), added.clone()));
                }
                if own.display == Display::TableCell {
                    self.other_cell(&mut others, &style, taken, &mut add);
                    self.count(id, &own);
                    let index = self.block(id, own, &added);
                    let across = self.span_of(id, "colspan");
                    let down = match self.document.attribute(id, "rowspan").map(str::trim) {
                        Some("0") => usize::MAX / 2,
                        _ => self.span_of(id, "rowspan"),
                    };
                    add(self, index, [across, down], taken);
                    continue;
                }
                if own.display == Display::None {
                    self.boxes.unseen.push(id);
                    continue;
                }
            }
            others.push(id);
        }
        self.other_cell(&mut others, &style, taken, &mut add);
        self.counters.close();
    }

    /// Puts content that is in no cell into one.
    fn other_cell(
        &mut self,
        others: &mut Vec<NodeId>,
        style: &Rc<Style>,
        taken: &mut Vec<usize>,
        add: &mut impl FnMut(&mut Self, BoxId, [usize; 2], &mut Vec<usize>),
    ) {
        if others.is_empty() {
            return;
        }
        let own = anonymous(style, Display::TableCell);
        let index = self.boxes.add(None, own.clone(), Kind::Block);
        let mut flow = Flow::new(own, false);
        self.children(&std::mem::take(others), &mut flow);
        let children = self.finish(flow);
        self.boxes.all[index].children = children;
        add(self, index, [1, 1], taken);
    }
}

/// Styles around lines that are kept while the rows of a long table are read.
const MOST_AROUND: usize = 4096;

/// Whether the elements of two rows have the same styles, not only equal ones.
fn are_same(a: &[CellStyle], b: &[CellStyle]) -> bool {
    let address = |own: &Rc<Style>| Rc::as_ptr(own);
    let all = |own: &CellStyle| {
        let added = own.1.each_ref().map(|own| own.as_ref().map(address));
        (address(&own.0), added)
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| all(a) == all(b))
}

/// No element, but a node that every document has.
const ROOT_LIKE: NodeId = crate::dom::ROOT;

fn is_small(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_lowercase)
}

fn transformed(text: String, transform: TextTransform, before: Option<char>) -> String {
    match transform {
        TextTransform::None => text,
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let is_part = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’');
            let mut in_word = before.is_some_and(is_part);
            for c in text.chars() {
                match is_part(c) && !in_word {
                    true => out.extend(c.to_uppercase()),
                    false => out.push(c),
                }
                in_word = is_part(c);
            }
            out
        }
    }
}

/// A quotation mark for the language of a text.
fn quote(style: &Style, depth: usize, opens: bool) -> String {
    if let Some(pairs) = &style.text.quotes {
        let pair = pairs.get(depth).or(pairs.last());
        return pair.map_or_else(String::new, |(open, close)| {
            if opens { open } else { close }.clone()
        });
    }
    let language = style.text.language.as_deref().unwrap_or("en");
    let marks = match language.split('-').next().unwrap_or("") {
        "es" | "it" | "ca" | "gl" | "eu" => ["«", "»", "“", "”"],
        "fr" => ["« ", " »", "‹ ", " ›"],
        "de" => ["„", "“", "‚", "‘"],
        "pl" | "ro" | "hu" => ["„", "”", "«", "»"],
        "ru" | "uk" => ["«", "»", "„", "“"],
        _ => ["“", "”", "‘", "’"],
    };
    let index = 2 * (depth % 2) + usize::from(!opens);
    marks[index].to_owned()
}
