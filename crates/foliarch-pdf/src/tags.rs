//! Writes the structure of a document as the tags of a PDF file.

use std::num::{NonZeroU16, NonZeroU32, NonZeroU64};

use foliarch_layout::structure::{
    ContentId, Element, Numbering, Part, Role, Scope, Span, Structure,
};
use krilla::tagging::{
    Identifier, ListNumbering, Node, TableHeaderScope, Tag, TagGroup, TagKind, TagTree,
};

/// The tags of a file, and what is known about them.
#[derive(Default)]
pub(crate) struct Tags {
    pub tree: TagTree,
    /// Names of the images, which errors count from one.
    pub figures: Vec<String>,
    /// Levels and texts of the headings that are on the pages.
    pub headings: Vec<(u16, String)>,
}

/// Content on a page, or the area of a link in it.
pub(crate) struct Piece {
    pub id: ContentId,
    /// Its place in the content with this name.
    pub at: u32,
    pub identifier: Identifier,
    pub is_link: bool,
}

/// Pieces sorted by their names, and whether an element has them.
struct Contents {
    pieces: Vec<(Piece, bool)>,
    /// Areas of the links that are open.
    links: Vec<Vec<Node>>,
}

impl Contents {
    fn take(&mut self, id: ContentId, out: &mut Vec<Node>) {
        let start = self.pieces.partition_point(|(own, _)| own.id < id);
        let own = self.pieces[start..].iter_mut();
        for (piece, is_taken) in own.take_while(|(own, _)| own.id == id) {
            if std::mem::replace(is_taken, true) {
                continue;
            }
            // The area of a link has to be right in its element, not in what is inside of it.
            match self.links.last_mut().filter(|_| piece.is_link) {
                Some(areas) => areas.push(piece.identifier.into()),
                None => out.push(piece.identifier.into()),
            }
        }
    }
}

impl Tags {
    /// Puts content, which is in the order in which it is drawn, where the structure has it.
    pub fn new(structure: &Structure, pieces: Vec<Piece>) -> Self {
        let mut contents = Contents {
            pieces: pieces.into_iter().map(|own| (own, false)).collect(),
            links: Vec::new(),
        };
        contents.pieces.sort_by_key(|(own, _)| (own.id, own.at));
        let mut out = Self::default();
        let children = out.parts(&structure.parts, &mut contents);
        out.tree.children = children;
        // Nobody should miss content because its element is not in the structure.
        let rest = contents.pieces.iter().filter(|(_, is_taken)| !is_taken);
        let rest: Vec<_> = rest.map(|(own, _)| Node::from(own.identifier)).collect();
        debug_assert!(rest.is_empty(), "content without an element");
        if !rest.is_empty() {
            out.tree.push(TagGroup::with_children(Tag::P, rest));
        }
        out
    }

    fn parts(&mut self, parts: &[Part], contents: &mut Contents) -> Vec<Node> {
        let mut out = Vec::new();
        for part in parts {
            match part {
                Part::Content(id) => contents.take(*id, &mut out),
                Part::Element(own) => out.extend(self.element(own, contents).map(Node::from)),
            }
        }
        out
    }

    fn element(&mut self, own: &Element, contents: &mut Contents) -> Option<TagGroup> {
        let before = [self.figures.len(), self.headings.len()];
        let is_link = own.role == Role::Link;
        let is_table = matches!(own.role, Role::Table(_));
        if is_link {
            contents.links.push(Vec::new());
        }
        let mut children = self.parts(&own.parts, contents);
        if is_link {
            children.extend(contents.links.pop().into_iter().flatten());
        }
        if matches!(
            own.role,
            Role::TableHead | Role::TableBody | Role::TableFoot
        ) {
            drop_covered_rows(&mut children);
        }
        let is_kept = matches!(own.role, Role::Row | Role::Cell(_) | Role::HeaderCell(..));
        if children.is_empty() && !is_kept {
            return None;
        }
        // A table whose cells are all empty is nothing to read.
        if is_table && !children.iter().any(has_content) {
            self.figures.truncate(before[0]);
            self.headings.truncate(before[1]);
            return None;
        }
        if is_table {
            has_body(&mut children);
        }
        let mut kind = self.kind(&own.role);
        if let Some(language) = &own.language {
            kind.as_any_mut().set_lang(Some(language.clone()));
        }
        Some(TagGroup::with_children(kind, children))
    }

    fn kind(&mut self, role: &Role) -> TagKind {
        match role {
            Role::Section => Tag::Section.into(),
            Role::Article => Tag::Article.into(),
            Role::Division => Tag::Div.into(),
            Role::Quote => Tag::BlockQuote.into(),
            Role::Paragraph => Tag::P.into(),
            Role::Heading(level, text) => {
                self.headings.push((*level, text.clone()));
                let level = NonZeroU16::new(*level).unwrap_or(NonZeroU16::MIN);
                Tag::Hn(level, Some(text.clone())).into()
            }
            Role::List(numbering) => Tag::L(match numbering {
                Numbering::None => ListNumbering::None,
                Numbering::Signs => ListNumbering::Disc,
                Numbering::Decimal => ListNumbering::Decimal,
                Numbering::Letters(true) => ListNumbering::UpperAlpha,
                Numbering::Letters(false) => ListNumbering::LowerAlpha,
                Numbering::Roman(true) => ListNumbering::UpperRoman,
                Numbering::Roman(false) => ListNumbering::LowerRoman,
            })
            .into(),
            Role::Item => Tag::LI.into(),
            Role::Label => Tag::Lbl.into(),
            Role::Body => Tag::LBody.into(),
            Role::Table(about) => Tag::Table.with_summary(about.clone()).into(),
            Role::TableHead => Tag::THead.into(),
            Role::TableBody => Tag::TBody.into(),
            Role::TableFoot => Tag::TFoot.into(),
            Role::Row => Tag::TR.into(),
            Role::Cell(Span { columns, rows }) => Tag::TD
                .with_col_span(count(*columns))
                .with_row_span(count(*rows))
                .into(),
            Role::HeaderCell(scope, Span { columns, rows }) => Tag::TH(match scope {
                Scope::Column => TableHeaderScope::Column,
                Scope::Row => TableHeaderScope::Row,
                Scope::Both => TableHeaderScope::Both,
            })
            .with_col_span(count(*columns))
            .with_row_span(count(*rows))
            .into(),
            Role::Caption => Tag::Caption.into(),
            Role::Figure { description, name } => {
                self.figures.push(name.clone());
                let location = NonZeroU64::new(self.figures.len() as u64);
                Tag::Figure(description.clone())
                    .with_location(location)
                    .into()
            }
            Role::Link => Tag::Link.into(),
            Role::Span => Tag::Span.into(),
            Role::Code => Tag::Code.into(),
            Role::Formula(text) => Tag::Formula(Some(text.clone())).into(),
            Role::Note => Tag::Note.into(),
        }
    }

    /// Headings that are more than one level below the one before them, which PDF/UA forbids.
    pub fn skipped_levels(&self) -> impl Iterator<Item = String> {
        let mut last = 0;
        self.headings.iter().filter_map(move |(level, text)| {
            let before = std::mem::replace(&mut last, *level);
            (*level > before + 1).then(|| match before {
                0 => format!("the first heading, {text:?}, has level {level} and not 1"),
                _ => format!("the heading {text:?} of level {level} follows one of level {before}"),
            })
        })
    }
}

/// A number of columns or rows, if it has to be written.
fn count(own: u32) -> Option<NonZeroU32> {
    NonZeroU32::new(own).filter(|own| own.get() > 1)
}

/// Leaves out rows that cells from the rows above take as a whole, as every row needs a cell.
fn drop_covered_rows(rows: &mut Vec<Node>) {
    let is_covered = |row: &Node| matches!(row, Node::Group(own) if own.children.is_empty());
    if !rows.iter().any(is_covered) {
        return;
    }
    // Number of such rows before each one.
    let mut before = vec![0_u32];
    for row in &*rows {
        before.push(before[before.len() - 1] + u32::from(is_covered(row)));
    }
    for (index, row) in rows.iter_mut().enumerate() {
        let Node::Group(row) = row else { continue };
        for cell in &mut row.children {
            let Node::Group(cell) = cell else { continue };
            let Some(span) = cell.tag.row_span() else {
                continue;
            };
            let end = (index + span.get() as usize).min(before.len() - 1);
            let own = count(span.get() - (before[end] - before[index]));
            match &mut cell.tag {
                TagKind::TD(tag) => tag.set_row_span(own),
                TagKind::TH(tag) => tag.set_row_span(own),
                _ => {}
            }
        }
    }
    rows.retain(|row| !is_covered(row));
}

/// Makes the head and the foot of a table that has nothing else its body, as it needs one.
fn has_body(children: &mut [Node]) {
    let is_body =
        |node: &Node| matches!(node, Node::Group(own) if matches!(own.tag, TagKind::TBody(_)));
    if children.iter().any(is_body) {
        return;
    }
    for child in children {
        if let Node::Group(own) = child
            && matches!(own.tag, TagKind::THead(_) | TagKind::TFoot(_))
        {
            own.tag = Tag::TBody.into();
        }
    }
}

fn has_content(node: &Node) -> bool {
    match node {
        Node::Leaf(_) => true,
        Node::Group(own) => own.children.iter().any(has_content),
    }
}
