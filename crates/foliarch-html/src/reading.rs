//! What the elements of a document mean, in the order in which they are read.

use std::collections::HashSet;

use foliarch_core::{DiagnosticKind, Diagnostics};
use foliarch_layout::structure::{
    ContentId, Element, Numbering, Part, Role, Scope, Span, Structure,
};

use crate::dom::{Content, Document, NodeId, ROOT};
use crate::paint::plain_text;

/// Most columns and rows that a cell can take, as in browsers.
pub(crate) const MOST_SPAN: [u32; 2] = [1000, 65_534];
/// Letters of an address that a message shows.
const SHOWN: usize = 60;

/// Where content comes from: a node, and which part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Origin(u32);

/// Content that an element can have besides that of the nodes inside of it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Slot {
    /// An image, a link or the text of a form.
    Own,
    Before,
    After,
    /// The number of an item of a list.
    Marker,
}

impl Origin {
    pub fn new(id: NodeId, slot: Slot) -> Self {
        // Documents never have so many nodes that this is too small.
        Self((id as u32) << 2 | slot as u32)
    }

    fn part(self) -> Part {
        Part::Content(ContentId(self.0))
    }
}

/// Finds out what is read of a document.
pub(crate) struct Reading<'d> {
    document: &'d Document,
    /// Whether nobody reads a node with all that is in it.
    is_silent: Vec<bool>,
}

/// Something inside of an element, and whether it is a part of a line.
type Piece = (Part, bool);

impl<'d> Reading<'d> {
    pub fn new(document: &'d Document) -> Self {
        let mut is_silent = vec![false; document.nodes.len()];
        // Nodes around others are before them.
        for id in document.descendants(ROOT) {
            let around = document.nodes[id].parent.is_some_and(|id| is_silent[id]);
            let get = |name: &str| document.attribute(id, name).map(str::trim);
            is_silent[id] = around
                || get("aria-hidden").is_some_and(|own| own.eq_ignore_ascii_case("true"))
                || is_image(document, id) && (get("alt") == Some("") || is_plain(document, id))
                || is_blank_between(document, id);
        }
        Self {
            document,
            is_silent,
        }
    }

    /// The name of content on the pages. `None` for decoration.
    pub fn id(&self, origin: Origin) -> Option<ContentId> {
        let is_silent = self.is_silent.get((origin.0 >> 2) as usize);
        (is_silent == Some(&false)).then_some(ContentId(origin.0))
    }

    /// What a link says to people who do not see it.
    pub fn link_text(&self, id: NodeId) -> Option<String> {
        let address = || self.document.attribute(id, "href").map(str::to_owned);
        self.text(id).or_else(address)
    }

    /// The text of an element, or of an image in it if it has none.
    fn text(&self, id: NodeId) -> Option<String> {
        let own = label(self.document, id).or_else(|| Some(plain_text(self.document, id)));
        own.filter(|text| !text.is_empty()).or_else(|| {
            let mut inner = self.document.descendants(id);
            inner.find_map(|id| self.description(id))
        })
    }

    /// The whole document. `unseen` has the parts of tables that style sheets hide.
    pub fn structure(&self, unseen: &HashSet<NodeId>, diagnostics: &mut Diagnostics) -> Structure {
        let mut walk = Walk {
            reading: self,
            document: self.document,
            unseen,
            diagnostics,
        };
        let parts = match self.document.root_element() {
            Some(root) => walk.inside(root),
            None => Vec::new(),
        };
        Structure {
            parts: in_paragraphs(parts),
        }
    }

    /// Text that describes an image.
    fn description(&self, id: NodeId) -> Option<String> {
        if !is_image(self.document, id) {
            return None;
        }
        let get = |name: &str| self.document.attribute(id, name).map(str::trim);
        let alt = get("alt").filter(|text| !text.is_empty());
        let own = alt.map(str::to_owned).or_else(|| label(self.document, id));
        own.or_else(|| match self.document.html_name(id) {
            // What a code says is all that there is to know about it.
            Some(name) if &**name != "img" => {
                let value = get("value").map(str::to_owned);
                value.or_else(|| Some(plain_text(self.document, id)))
            }
            Some(_) => None,
            None => {
                let mut children = self.document.nodes[id].children.iter();
                let title = children.find(|id| {
                    let own = self.document.element(**id);
                    own.is_some_and(|own| &*own.name.local == "title")
                });
                title.map(|id| plain_text(self.document, *id))
            }
        })
        .filter(|text| !text.is_empty())
    }
}

/// The text of `aria-label` or `title`.
fn label(document: &Document, id: NodeId) -> Option<String> {
    let get = |name: &str| document.attribute(id, name).map(str::trim);
    let found = ["aria-label", "title"].into_iter().filter_map(get);
    found
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .next()
}

/// Whether an element is drawn as an image.
fn is_image(document: &Document, id: NodeId) -> bool {
    match document.html_name(id) {
        Some(name) => matches!(&**name, "img" | "folio-qr" | "folio-barcode"),
        None => {
            let own = document.element(id);
            own.is_some_and(|own| &*own.name.local == "svg")
        }
    }
}

/// Whether a node is a blank between the items of a list or the cells of a table, which are
/// apart without it.
fn is_blank_between(document: &Document, id: NodeId) -> bool {
    let name = |id| document.html_name(id).map_or("", |name| &**name);
    let around = document.nodes[id].parent;
    let Content::Text(text) = &document.nodes[id].content else {
        return false;
    };
    around.is_some_and(|around| match name(around) {
        "ul" | "ol" | "menu" | "dir" | "dl" | "table" | "thead" | "tbody" | "tfoot" | "tr" => true,
        "div" => document.nodes[around]
            .parent
            .is_some_and(|id| name(id) == "dl"),
        _ => false,
    }) && text.trim().is_empty()
}

/// Whether an element says that it means nothing.
fn is_plain(document: &Document, id: NodeId) -> bool {
    let role = document.attribute(id, "role").map(str::trim);
    matches!(role, Some("presentation" | "none"))
}

/// Whether an address in a document leads somewhere from a PDF file.
pub(crate) fn leads_somewhere(address: &str) -> bool {
    let scheme = address.split_once(':');
    let scheme = scheme.map(|(scheme, _)| scheme.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("http" | "https" | "mailto" | "tel"))
}

/// Whether an element of HTML is a block of its own.
fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "caption"
            | "center"
            | "dd"
            | "details"
            | "dialog"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "hr"
            | "html"
            | "legend"
            | "li"
            | "main"
            | "menu"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "search"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
    )
}

fn plain(parts: Vec<Piece>) -> Vec<Part> {
    parts.into_iter().map(|(part, _)| part).collect()
}

/// Puts parts of lines that are beside blocks into paragraphs.
fn mixed(parts: Vec<Piece>) -> Vec<Part> {
    match parts.iter().all(|(_, is_line)| *is_line) {
        true => plain(parts),
        false => in_paragraphs(parts),
    }
}

fn in_paragraphs(parts: Vec<Piece>) -> Vec<Part> {
    let mut out = Vec::new();
    let mut line = Vec::new();
    for (part, is_line) in parts {
        if is_line {
            line.push(part);
            continue;
        }
        if !line.is_empty() {
            out.push(element(Role::Paragraph, std::mem::take(&mut line)));
        }
        out.push(part);
    }
    if !line.is_empty() {
        out.push(element(Role::Paragraph, line));
    }
    out
}

fn empty_cell(columns: usize) -> Element {
    Element {
        role: Role::Cell(Span {
            columns: u32::try_from(columns).unwrap_or(1),
            rows: 1,
        }),
        language: None,
        parts: Vec::new(),
    }
}

/// An item of a list without a number.
fn item(parts: Vec<Piece>) -> Part {
    element(Role::Item, vec![element(Role::Body, mixed(parts))])
}

fn element(role: Role, parts: Vec<Part>) -> Part {
    Part::Element(Element {
        role,
        language: None,
        parts,
    })
}

/// A row of a table while its cells are counted.
struct Row {
    id: NodeId,
    cells: Vec<Element>,
    /// Columns up to the last one that is taken, also by cells from rows above.
    width: usize,
}

struct Walk<'w, 'd> {
    reading: &'w Reading<'d>,
    document: &'d Document,
    unseen: &'w HashSet<NodeId>,
    diagnostics: &'w mut Diagnostics,
}

impl<'d> Walk<'_, 'd> {
    fn name(&self, id: NodeId) -> &'d str {
        self.document.html_name(id).map_or("", |name| &**name)
    }

    fn language(&self, id: NodeId) -> Option<String> {
        let own = self.document.attribute(id, "lang")?.trim();
        // That of the root is the one of the whole file.
        let is_root = self.document.root_element() == Some(id);
        (!own.is_empty() && !is_root).then(|| own.to_owned())
    }

    /// Everything in an element.
    fn inside(&mut self, id: NodeId) -> Vec<Piece> {
        let mut out = vec![
            (Origin::new(id, Slot::Marker).part(), true),
            (Origin::new(id, Slot::Before).part(), true),
            (Origin::new(id, Slot::Own).part(), true),
        ];
        for child in &self.document.nodes[id].children {
            self.node(*child, &mut out);
        }
        out.push((Origin::new(id, Slot::After).part(), true));
        out
    }

    fn node(&mut self, id: NodeId, out: &mut Vec<Piece>) {
        if self.reading.is_silent[id] {
            return;
        }
        match &self.document.nodes[id].content {
            Content::Text(_) => out.push((Origin::new(id, Slot::Own).part(), true)),
            Content::Element(_) => self.element(id, out),
            Content::Other => {}
        }
    }

    fn element(&mut self, id: NodeId, out: &mut Vec<Piece>) {
        let document = self.document;
        let get = |name: &str| document.attribute(id, name).map(str::trim);
        if is_image(document, id) {
            let role = Role::Figure {
                description: self.reading.description(id),
                name: self.figure_name(id),
            };
            let parts = vec![Origin::new(id, Slot::Own).part()];
            return self.add(id, role, parts, true, out);
        }
        let is_plain = is_plain(document, id);
        let name = match self.name(id) {
            "table" | "ul" | "ol" | "menu" | "dir" | "dl" | "h1" | "h2" | "h3" | "h4" | "h5"
            | "h6"
                if is_plain =>
            {
                "div"
            }
            name => name,
        };
        self.report_controls(name, id);
        let level = match name.as_bytes() {
            [b'h', level @ b'1'..=b'6'] => Some(u16::from(level - b'0')),
            _ if get("role") == Some("heading") => {
                let level = get("aria-level").and_then(|level| level.parse().ok());
                // The level that browsers take without one.
                Some(level.filter(|level| *level > 0).unwrap_or(2))
            }
            _ => None,
        };
        if let Some(level) = level {
            let parts = plain(self.inside(id));
            let role = match self.reading.text(id) {
                Some(text) => Role::Heading(level, text),
                None => Role::Paragraph,
            };
            return self.add(id, role, parts, false, out);
        }
        let role = match name {
            "table" => return self.table(id, out),
            "ul" | "ol" | "menu" | "dir" => return self.list(id, out),
            "dl" => {
                let parts = self.terms(id);
                return self.add(id, Role::List(Numbering::None), parts, false, out);
            }
            "p" | "address" | "dt" | "summary" | "legend" | "pre" => Role::Paragraph,
            "section" | "nav" | "aside" => Role::Section,
            "article" => Role::Article,
            "blockquote" => Role::Quote,
            "figure" => Role::Division,
            "figcaption" | "caption" => Role::Caption,
            "code" | "kbd" | "samp" => Role::Code,
            "a" => {
                let address = get("href").unwrap_or("");
                match address.starts_with('#') || leads_somewhere(address) {
                    true => Role::Link,
                    false => return self.pass(id, name, out),
                }
            }
            _ => return self.pass(id, name, out),
        };
        let is_line = matches!(role, Role::Code | Role::Link);
        let parts = self.inside(id);
        let has_lines = parts.iter().all(|(_, is_line)| *is_line);
        let parts = match role {
            Role::Section | Role::Article | Role::Quote | Role::Division => in_paragraphs(parts),
            _ => mixed(parts),
        };
        self.add(id, role, parts, is_line && has_lines, out);
    }

    /// Adds the content of an element that means nothing itself.
    fn pass(&mut self, id: NodeId, name: &str, out: &mut Vec<Piece>) {
        let parts = self.inside(id);
        let is_line = !is_block(name) && parts.iter().all(|(_, is_line)| *is_line);
        let is_marked = self.language(id).is_some();
        match (is_line, is_marked) {
            (true, false) => out.extend(parts),
            (true, true) => self.add(id, Role::Span, plain(parts), true, out),
            (false, false) => out.extend(in_paragraphs(parts).into_iter().map(|own| (own, false))),
            (false, true) => self.add(id, Role::Division, in_paragraphs(parts), false, out),
        }
    }

    fn add(&self, id: NodeId, role: Role, parts: Vec<Part>, is_line: bool, out: &mut Vec<Piece>) {
        let language = self.language(id);
        let own = Element {
            role,
            language,
            parts,
        };
        out.push((Part::Element(own), is_line));
    }

    fn figure_name(&self, id: NodeId) -> String {
        match self.document.attribute(id, "src").map(str::trim) {
            Some(source) if !source.starts_with("data:") => {
                let shown: String = source.chars().take(SHOWN).collect();
                format!("the image {shown:?}")
            }
            Some(_) => "an image that is part of the document".into(),
            None => "an `<svg>`".into(),
        }
    }

    /// Reports parts of forms whose state is only drawn.
    fn report_controls(&mut self, name: &str, id: NodeId) {
        let kind = self.document.attribute(id, "type").unwrap_or("");
        let is_box = ["checkbox", "radio"]
            .iter()
            .any(|own| kind.eq_ignore_ascii_case(own));
        if matches!(name, "progress" | "meter") || name == "input" && is_box {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "html.structure",
                "the state of check boxes, `progress` and `meter` is only seen and not read out",
            );
        }
    }

    fn list(&mut self, id: NodeId, out: &mut Vec<Piece>) {
        let kind = self.document.attribute(id, "type").map(str::trim);
        let numbering = match (self.name(id), kind) {
            ("ol", Some("a")) => Numbering::Letters(false),
            ("ol", Some("A")) => Numbering::Letters(true),
            ("ol", Some("i")) => Numbering::Roman(false),
            ("ol", Some("I")) => Numbering::Roman(true),
            ("ol", _) => Numbering::Decimal,
            _ => Numbering::Signs,
        };
        let own = |slot| item(vec![(Origin::new(id, slot).part(), true)]);
        let mut items = vec![own(Slot::Before)];
        for child in self.document.nodes[id].children.iter().copied() {
            if self.reading.is_silent[child] {
                continue;
            }
            let label = element(Role::Label, vec![Origin::new(child, Slot::Marker).part()]);
            if self.name(child) != "li" {
                // What is in no item becomes one.
                let mut own = Vec::new();
                self.node(child, &mut own);
                items.push(item(own));
                continue;
            }
            let mut own = self.inside(child);
            // The number is in the label.
            own.remove(0);
            let body = element(Role::Body, mixed(own));
            items.push(Part::Element(Element {
                role: Role::Item,
                language: self.language(child),
                parts: vec![label, body],
            }));
        }
        items.push(own(Slot::After));
        self.add(id, Role::List(numbering), items, false, out);
    }

    /// Terms with what they mean, as items with a label.
    fn terms(&mut self, id: NodeId) -> Vec<Part> {
        let own = |slot| item(vec![(Origin::new(id, slot).part(), true)]);
        let mut out = vec![own(Slot::Before)];
        let mut open = Vec::new();
        let mut has_body = false;
        for child in self.document.nodes[id].children.iter().copied() {
            if self.reading.is_silent[child] {
                continue;
            }
            let name = self.name(child);
            match name {
                "dt" | "dd" => {
                    let is_term = name == "dt";
                    if is_term && has_body {
                        out.push(element(Role::Item, std::mem::take(&mut open)));
                    }
                    has_body = !is_term;
                    let parts = mixed(self.inside(child));
                    let role = if is_term { Role::Label } else { Role::Body };
                    open.push(Part::Element(Element {
                        role,
                        language: self.language(child),
                        parts,
                    }));
                }
                "div" => out.extend(self.terms(child)),
                _ => {
                    let mut own = Vec::new();
                    self.node(child, &mut own);
                    out.push(item(own));
                }
            }
        }
        if !open.is_empty() {
            out.push(element(Role::Item, open));
        }
        out.push(own(Slot::After));
        out
    }

    fn is_seen(&self, id: NodeId) -> bool {
        !self.reading.is_silent[id] && !self.unseen.contains(&id)
    }

    fn table(&mut self, id: NodeId, out: &mut Vec<Piece>) {
        // What is in no cell is read before the table.
        let mut loose = Vec::new();
        let mut captions = Vec::new();
        let mut groups: Vec<(Role, Option<NodeId>, Vec<Row>)> = Vec::new();
        for child in self.document.nodes[id].children.iter().copied() {
            if !self.is_seen(child) {
                continue;
            }
            let role = match self.name(child) {
                "caption" => {
                    let parts = mixed(self.inside(child));
                    captions.push(element(Role::Caption, parts));
                    continue;
                }
                "thead" => Role::TableHead,
                "tfoot" => Role::TableFoot,
                "tbody" => Role::TableBody,
                _ => {
                    self.node(child, &mut loose);
                    continue;
                }
            };
            let rows = self.children(child, &["tr"], &mut loose);
            let rows = self.rows(&rows, role == Role::TableHead, &mut loose);
            groups.push((role, Some(child), rows));
        }
        for slot in [Slot::Before, Slot::After] {
            loose.push((Origin::new(id, slot).part(), true));
        }
        out.extend(in_paragraphs(loose).into_iter().map(|own| (own, false)));
        // Its foot can be written before the rows that it follows.
        groups.sort_by_key(|(role, ..)| match role {
            Role::TableHead => 0,
            Role::TableFoot => 2,
            _ => 1,
        });
        let rows = groups.iter().flat_map(|(.., rows)| rows);
        let width = rows.map(|row| row.width).max().unwrap_or(0);
        let mut parts = captions;
        for (role, group, rows) in groups {
            let rows = rows.into_iter().map(|mut row| {
                // Every row has as many columns as the others.
                let missing = width - row.width;
                if missing > 0 {
                    row.cells.push(empty_cell(missing));
                }
                Part::Element(Element {
                    role: Role::Row,
                    language: self.language(row.id),
                    parts: row.cells.into_iter().map(Part::Element).collect(),
                })
            });
            let rows = rows.collect();
            parts.push(Part::Element(Element {
                role,
                language: group.and_then(|id| self.language(id)),
                parts: rows,
            }));
        }
        self.add(id, Role::Table(None), parts, false, out);
    }

    /// Children with one of these names that are seen. Other content goes to what is loose.
    fn children(&mut self, id: NodeId, names: &[&str], loose: &mut Vec<Piece>) -> Vec<NodeId> {
        let mut out = Vec::new();
        for child in self.document.nodes[id].children.iter().copied() {
            if !self.is_seen(child) {
                continue;
            }
            match names.contains(&self.name(child)) {
                true => out.push(child),
                false => self.node(child, loose),
            }
        }
        for slot in [Slot::Before, Slot::After] {
            loose.push((Origin::new(id, slot).part(), true));
        }
        out
    }

    /// Rows of a part of a table, which cells do not leave.
    fn rows(&mut self, ids: &[NodeId], is_head: bool, loose: &mut Vec<Piece>) -> Vec<Row> {
        // How many more rows each column is taken by cells from above.
        let mut taken: Vec<u32> = Vec::new();
        let mut out = Vec::with_capacity(ids.len());
        for (index, id) in ids.iter().copied().enumerate() {
            taken
                .iter_mut()
                .for_each(|own| *own = own.saturating_sub(1));
            let cells = self.children(id, &["td", "th"], loose);
            let has_names_only = cells.iter().all(|id| self.name(*id) == "th");
            let left = u32::try_from(ids.len() - index).unwrap_or(u32::MAX);
            let mut column = 0;
            let mut own = Vec::with_capacity(cells.len());
            for cell in cells {
                let count = |name: &str| {
                    let own = self.document.attribute(cell, name)?.trim();
                    own.parse::<u32>().ok()
                };
                let columns = count("colspan").unwrap_or(1).clamp(1, MOST_SPAN[0]);
                let rows = match count("rowspan") {
                    // Down to the last row.
                    Some(0) => left,
                    rows => rows.unwrap_or(1).min(MOST_SPAN[1]).min(left),
                };
                while taken.get(column).is_some_and(|left| *left > 0) {
                    column += 1;
                }
                // Cells can lie over each other on the page, but not in the structure.
                let free = taken.iter().skip(column).position(|left| *left > 0);
                let columns = free.map_or(columns, |free| columns.min(free as u32));
                let end = column + columns as usize;
                if taken.len() < end {
                    taken.resize(end, 0);
                }
                taken[column..end].fill(rows);
                column = end;
                let span = Span { columns, rows };
                let scope = match self.document.attribute(cell, "scope").map(str::trim) {
                    Some("col" | "colgroup") => Scope::Column,
                    Some("row" | "rowgroup") => Scope::Row,
                    _ if is_head || has_names_only => Scope::Column,
                    _ => Scope::Row,
                };
                let is_name = self.name(cell) == "th";
                let parts = mixed(self.inside(cell));
                own.push(Element {
                    role: match is_name {
                        true => Role::HeaderCell(scope, span),
                        false => Role::Cell(span),
                    },
                    language: self.language(cell),
                    parts,
                });
            }
            // Columns between those that cells from above take.
            let width = taken.iter().rposition(|left| *left > 0);
            let width = width.map_or(0, |last| last + 1);
            let rest = taken.get(column..width).unwrap_or(&[]);
            let gaps = rest.chunk_by(|a, b| (*a > 0) == (*b > 0));
            let gaps = gaps.filter(|gap| gap[0] == 0);
            own.extend(gaps.map(|gap| empty_cell(gap.len())));
            out.push(Row {
                id,
                cells: own,
                width,
            });
        }
        out
    }
}
