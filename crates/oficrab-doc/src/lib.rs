//! Reads the binary documents of Word 97 to 2003 (MS-DOC).
//!
//! The formats of the structures are those of Microsoft's specification. Where
//! it leaves open what Word does, the reader follows LibreOffice's importer in
//! `sw/source/filter/ww8` (MPL-2.0) and craft-libs' `doc-binary` (MIT or
//! Apache-2.0).

mod body;
mod bytes;
mod file;
mod form;
mod format;
mod grid;
mod list;
mod section;
mod settings;
mod shape;
mod sprm;
mod style;
mod table;

use oficrab_core::word::WordDocument;
use oficrab_core::{Diagnostics, Limits, Result};

use crate::body::Reader;
use crate::file::{DocFile, Part};
use crate::format::Context;

/// Reads a document. `accept_changes` shows it as if all tracked changes had
/// been accepted.
///
/// # Errors
///
/// Fails if the document is encrypted, damaged beyond use, of a version before
/// Word 97 or exceeds a limit.
pub fn import_doc(
    input: &[u8],
    limits: &Limits,
    accept_changes: bool,
) -> Result<(WordDocument, Diagnostics)> {
    let file = DocFile::open(input, limits)?;
    let mut ctx = Context::default();
    let (names, fonts) = style::fonts(file.part(Part::Fonts));
    ctx.fonts = names;
    let sheet = style::styles(file.part(Part::Styles), &mut ctx);
    // Levels and changes of lists follow the structures that have a length.
    let from = |part| &file.table[file.offsets(part).start..];
    let lists = match file.part(Part::Lists).is_empty() {
        true => Default::default(),
        false => list::lists(from(Part::Lists), from(Part::ListInstances), &mut ctx),
    };
    let settings = settings::settings(file.part(Part::Settings), &mut ctx);
    let accepts = accept_changes || settings.hides_changes;
    let mut plans = section::sections(&file, &settings, &mut ctx);
    if plans.is_empty() {
        plans.push(section::section(&[], &settings, &mut ctx));
    }
    let mut reader = Reader::new(&file, ctx, sheet, accepts, settings.notes);
    let sections = reader.sections(plans);
    let found = std::mem::take(&mut reader.drawings.painter.diagnostics);
    reader.ctx.diagnostics.extend(found);
    let document = WordDocument {
        metadata: oficrab_art::summary::metadata(&file.summary),
        settings: settings.model,
        styles: reader.sheet.styles,
        fonts,
        lists,
        notes: reader.notes,
        change_authors: reader.change_authors,
        sections,
        ..Default::default()
    };
    Ok((document, reader.ctx.diagnostics))
}
