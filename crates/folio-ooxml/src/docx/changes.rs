//! Tracked changes.

use std::collections::HashMap;

use folio_core::word::{Block, Change, ChangeKind, Paragraph, TableCell};
use roxmltree::Node;

use super::body::BodyReader;
use super::xml::{attr, child, children, is_word};

/// Changes around the current position.
#[derive(Default)]
pub(crate) struct Changes {
    /// Number of each author.
    authors: HashMap<String, usize>,
    /// Changes that the content being read belongs to, outermost first.
    pub open: Vec<Change>,
    /// Change of the last paragraph mark, if the next paragraph follows it.
    pub mark_above: Option<ChangeKind>,
}

impl Changes {
    /// The number of an author.
    pub fn author(&mut self, name: &str) -> usize {
        if let Some(author) = self.authors.get(name) {
            return *author;
        }
        let next = self.authors.len();
        self.authors.insert(name.to_owned(), next);
        next
    }

    /// The authors by number.
    pub fn into_authors(self) -> Vec<String> {
        let mut authors: Vec<_> = self.authors.into_iter().collect();
        authors.sort_by_key(|(_, number)| *number);
        authors.into_iter().map(|(name, _)| name).collect()
    }
}

/// The kind of change that an element around content or in the properties of a
/// paragraph mark describes.
pub(super) fn change_kind(node: Node) -> Option<ChangeKind> {
    Some(match node.tag_name().name() {
        "ins" => ChangeKind::Inserted,
        "del" => ChangeKind::Deleted,
        "moveTo" => ChangeKind::MovedHere,
        "moveFrom" => ChangeKind::MovedAway,
        _ => return None,
    })
}

impl BodyReader<'_, '_, '_> {
    pub fn change(&mut self, node: Node, kind: ChangeKind) -> Change {
        let name = attr(node, "author").unwrap_or_default();
        let author = self.changes.author(name);
        Change { kind, author }
    }

    /// Change of the paragraph mark with these properties. A mark that was
    /// inserted and then deleted counts as deleted.
    pub fn mark_change(&mut self, mark: Node) -> Option<Change> {
        let node = ["del", "moveFrom", "ins", "moveTo"]
            .into_iter()
            .find_map(|name| child(mark, name))?;
        let kind = change_kind(node)?;
        Some(self.change(node, kind))
    }
}

/// Change of a whole table row. Nothing marks a moved row but the paragraph
/// marks in it.
pub(super) fn row_change(row: Node) -> Option<ChangeKind> {
    let own = child(row, "trPr").and_then(|n| children(n).find_map(change_kind));
    let moved = |name| {
        let mut paragraphs = row
            .descendants()
            .filter(|n| n.tag_name().name() == "p" && is_word(n))
            .peekable();
        let mark = |n| child(n, "pPr").and_then(|n| child(n, "rPr"));
        paragraphs.peek().is_some()
            && paragraphs.all(|n| mark(n).is_some_and(|n| child(n, name).is_some()))
    };
    own.or_else(|| moved("moveFrom").then_some(ChangeKind::MovedAway))
        .or_else(|| moved("moveTo").then_some(ChangeKind::MovedHere))
}

/// Forgets that an author also formatted the start of the text they inserted,
/// or that anyone formatted the start of moved text, as LibreOffice does
/// (`DocumentRedlineManager::PreAppendFormatRedline`).
pub(super) fn drop_own_formatting(paragraph: &mut Paragraph) {
    let mut before: Vec<Change> = Vec::new();
    let mut continues = paragraph.start_change;
    for run in &mut paragraph.runs {
        let kept = run.changes.clone();
        if let [.., under, top] = kept[..]
            && top.kind == ChangeKind::Formatted
            && !before.contains(&under)
            && continues != Some(under.kind)
        {
            let own = under.kind == ChangeKind::Inserted && under.author == top.author;
            if own || matches!(under.kind, ChangeKind::MovedHere | ChangeKind::MovedAway) {
                run.changes.pop();
            }
        }
        before = kept;
        continues = None;
    }
}

/// Adds a change of the paragraph's formatting to its text. As in LibreOffice
/// (`DomainMapper_Impl::CheckRedline`), text with changes of its own shows it
/// only at the start of the paragraph.
pub(super) fn reformat(paragraph: &mut Paragraph, change: Change) {
    for (i, run) in paragraph.runs.iter_mut().enumerate() {
        if i == 0 || run.changes.is_empty() {
            run.changes.insert(0, change);
        }
    }
}

/// Whether the content of new or deleted cells still agrees with that. The
/// rules are those of `SwTableLine::UpdateTextChangesOnly` in LibreOffice's
/// `sw/source/core/table/swtable.cxx` (MPL-2.0).
pub(super) fn agrees<'c>(kind: ChangeKind, cells: impl IntoIterator<Item = &'c TableCell>) -> bool {
    let blocks = cells.into_iter().flat_map(|cell| &cell.blocks);
    let runs = blocks.flat_map(|block| match block {
        Block::Paragraph(paragraph) => &paragraph.runs[..],
        _ => &[],
    });
    let mut runs = runs.peekable();
    let has = |change: fn(ChangeKind) -> bool| {
        move |run: &folio_core::word::Run| run.changes.iter().any(|c| change(c.kind))
    };
    runs.peek().is_none()
        || match kind.removes() {
            true => runs.all(has(ChangeKind::removes)),
            false => runs.any(has(ChangeKind::adds)),
        }
}
