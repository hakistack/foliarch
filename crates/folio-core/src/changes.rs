//! Tracked changes in text documents.

use crate::word::{Block, Change, ChangeKind, Paragraph, TableCell};

/// Adds a change of the paragraph's formatting to its text. As in LibreOffice
/// (`DomainMapper_Impl::CheckRedline`), text with changes of its own shows it
/// only at the start of the paragraph.
pub fn reformat(paragraph: &mut Paragraph, change: Change) {
    for (i, run) in paragraph.runs.iter_mut().enumerate() {
        if i == 0 || run.changes.is_empty() {
            run.changes.insert(0, change);
        }
    }
}

/// Whether the content of new or deleted cells still agrees with that. The
/// rules are those of `SwTableLine::UpdateTextChangesOnly` in LibreOffice's
/// `sw/source/core/table/swtable.cxx` (MPL-2.0).
pub fn agrees<'c>(kind: ChangeKind, cells: impl IntoIterator<Item = &'c TableCell>) -> bool {
    let blocks = cells.into_iter().flat_map(|cell| &cell.blocks);
    let runs = blocks.flat_map(|block| match block {
        Block::Paragraph(paragraph) => &paragraph.runs[..],
        _ => &[],
    });
    let mut runs = runs.peekable();
    let has = |change: fn(ChangeKind) -> bool| {
        move |run: &crate::word::Run| run.changes.iter().any(|c| change(c.kind))
    };
    runs.peek().is_none()
        || match kind.removes() {
            true => runs.all(has(ChangeKind::removes)),
            false => runs.any(has(ChangeKind::adds)),
        }
}
