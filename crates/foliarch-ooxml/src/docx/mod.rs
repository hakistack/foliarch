//! DOCX import.

pub(crate) mod body;
mod changes;
pub(crate) mod chart;
mod color;
mod diagram;
pub(crate) mod drawing;
mod drawing_table;
mod effects;
mod embedded;
mod geometry;
mod image;
mod linked;
mod math;
mod notes;
mod paint;
mod pattern;
pub(crate) mod plain_text;
pub(crate) mod props;
mod ruby;
mod tables;
mod vml_path;
pub(crate) mod xml;

use foliarch_core::word::{EmbeddedFont, List, Metadata, Run, WordDocument};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Limits, Result};
use roxmltree::Node;

use self::body::BodyReader;
use self::notes::{NotePart, NoteRules};
use self::props::{Context, Theme};
use crate::package::{Package, Relationships, main_part, parse_xml, part_of_kind};

/// Reads a DOCX file into the document model.
///
/// With `accept_changes`, tracked changes are applied while reading. The same
/// happens in a document that hides them; otherwise the model keeps them.
///
/// Content that the model or the importer cannot represent is listed in the
/// returned diagnostics.
///
/// # Errors
///
/// Fails if the file is damaged, is encrypted or exceeds one of the limits.
pub fn import_docx(
    bytes: &[u8],
    limits: &Limits,
    accept_changes: bool,
) -> Result<(WordDocument, Diagnostics)> {
    let mut embedded_left = embedded::MAX_EMBEDDED;
    let mut package = Package::open(bytes, limits)?;
    read_document(&mut package, accept_changes, &mut embedded_left)
}

/// Reads an equation that is not in a package: an `oMath` or `oMathPara` element
/// of Office Math Markup.
///
/// # Errors
///
/// Fails if the markup is damaged or exceeds a limit.
pub fn equation(markup: &str, limits: &Limits) -> Result<(Vec<Run>, Diagnostics)> {
    /// An archive without files.
    const EMPTY: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
    let mut package = Package::open(EMPTY, limits)?;
    let document = parse_xml("equation", markup, limits)?;
    let mut reader = BodyReader::new(&mut package, limits, Context::default());
    let mut runs = Vec::new();
    reader.equation(document.root_element(), None, &mut runs)?;
    Ok((runs, reader.ctx.diagnostics))
}

/// Reads a document, and up to `embedded_left` documents inside it.
fn read_document(
    package: &mut Package,
    accept_changes: bool,
    embedded_left: &mut usize,
) -> Result<(WordDocument, Diagnostics)> {
    let limits = package.limits();
    let root = package.relationships("")?;
    let main = main_part(&root).ok_or_else(|| Error::invalid("_rels/.rels", "no main document"))?;
    let xml = package
        .read_xml(&main)?
        .ok_or_else(|| Error::invalid(&main, "the part is missing"))?;
    let doc = parse_xml(&main, &xml, limits)?;
    let body = xml::child(doc.root_element(), "body")
        .ok_or_else(|| Error::invalid(&main, "not a WordprocessingML document"))?;
    let relationships = package.relationships(&main)?;

    let mut out = WordDocument {
        styles: tables::template_styles(),
        ..Default::default()
    };
    let mut ctx = Context {
        accept_changes,
        ..Default::default()
    };
    let mut note_rules = NoteRules::default();
    let mut shows_background = false;
    let mut part = |rels: &Relationships, kind, ctx: &mut Context, read: Reader| {
        read_optional(package, limits, rels, kind, ctx, read)
    };
    part(&root, "core-properties", &mut ctx, &mut |n, _| {
        out.metadata = metadata(n);
    })?;
    part(&relationships, "settings", &mut ctx, &mut |n, ctx| {
        out.settings = tables::settings(n);
        ctx.math = math::MathSettings::read(n);
        ctx.gutter_at_top = xml::child(n, "gutterAtTop").is_some_and(xml::flag);
        ctx.accept_changes |= tables::hides_changes(n);
        ctx.before_word_2010 = out.settings.compatibility_mode < 14;
        ctx.since_word_2013 = out.settings.compatibility_mode >= 15;
        note_rules.read(n, ctx);
        shows_background = xml::child(n, "displayBackgroundShape").is_some_and(xml::flag);
    })?;
    let mut font_files = Vec::new();
    part(&relationships, "fontTable", &mut ctx, &mut |n, _| {
        out.fonts = tables::fonts(n);
        font_files = tables::font_files(n);
    })?;
    // Styles and lists refer to theme fonts, so the theme comes first.
    part(&relationships, "theme", &mut ctx, &mut |n, ctx| {
        ctx.theme = Theme::read(n);
    })?;
    part(&relationships, "styles", &mut ctx, &mut |n, ctx| {
        out.styles = tables::styles(n, ctx);
    })?;
    let language = out.styles.default_run.language.as_deref();
    ctx.is_english = language.is_none_or(|tag| tag.starts_with("en"));
    part(&relationships, "numbering", &mut ctx, &mut |n, ctx| {
        out.lists = tables::numbering(n, &mut out.styles, ctx);
    })?;

    if !font_files.is_empty() {
        let part = part_of_kind(&relationships, "fontTable").unwrap_or_default();
        let targets = package.relationships(&part)?;
        for file in font_files {
            let target = targets.get(&file.id).filter(|r| !r.external);
            let data = target.map(|r| package.read(&r.target)).transpose()?;
            if let Some(mut data) = data.flatten()
                && let Some(font) = out.fonts.get_mut(&file.family)
            {
                file.reveal(&mut data);
                font.embedded.push(EmbeddedFont {
                    bold: file.bold,
                    italic: file.italic,
                    data: data.into(),
                });
            }
        }
    }

    // Notes are read where the text refers to them, so their parts stay open.
    let mut note_xml = [None, None];
    let kinds = ["footnotes", "endnotes"];
    for (xml, kind) in note_xml.iter_mut().zip(kinds) {
        *xml = notes::read_part(package, &relationships, kind, &mut ctx)?;
    }
    let mut note_docs = [None, None];
    for (doc, xml) in note_docs.iter_mut().zip(&note_xml) {
        if let Some((part, xml, relationships)) = xml {
            match parse_xml(part, xml, limits) {
                Ok(parsed) => *doc = Some((parsed, relationships)),
                Err(error) => damaged_part(error, &mut ctx)?,
            }
        }
    }

    let mut reader = BodyReader::new(package, limits, ctx);
    reader.relationships = relationships.clone();
    reader.note_rules = note_rules;
    reader.embedded_left = *embedded_left;
    reader.note_parts = note_docs.each_ref().map(|doc| {
        let (doc, relationships) = doc.as_ref()?;
        Some(NotePart::new(doc.root_element(), relationships))
    });
    if shows_background && let Some(n) = xml::child(doc.root_element(), "background") {
        out.background = reader.page_background(n)?;
    }
    out.sections = reader.sections(body)?;
    if out.lists.values().any(has_picture) {
        let part = part_of_kind(&relationships, "numbering");
        out.bullets = reader.picture_bullets(&part.unwrap_or_default())?;
    }
    *embedded_left = reader.embedded_left;
    out.notes = reader.notes;
    reader.definitions.add_to(&mut out);
    out.change_authors = reader.changes.into_authors();
    Ok((out, reader.ctx.diagnostics))
}

fn has_picture(list: &List) -> bool {
    list.levels.iter().any(|level| level.picture.is_some())
}

pub(crate) type Reader<'r> = &'r mut dyn FnMut(Node, &mut Context);

/// Reads a part the document can do without. A damaged one is reported and
/// skipped, but an exceeded limit still stops the import.
pub(crate) fn read_optional(
    package: &mut Package,
    limits: &Limits,
    relationships: &Relationships,
    kind: &str,
    ctx: &mut Context,
    read: Reader,
) -> Result<()> {
    let Some(part) = part_of_kind(relationships, kind) else {
        return Ok(());
    };
    let mut attempt = || -> Result<()> {
        if let Some(xml) = package.read_xml(&part)? {
            read(parse_xml(&part, &xml, limits)?.root_element(), ctx);
        }
        Ok(())
    };
    match attempt() {
        Err(error) => damaged_part(error, ctx),
        Ok(()) => Ok(()),
    }
}

/// Reports a damaged part and goes on without it. Other errors are final.
pub(crate) fn damaged_part(error: Error, ctx: &mut Context) -> Result<()> {
    let Error::InvalidDocument { .. } = error else {
        return Err(error);
    };
    ctx.diagnostics.report(
        DiagnosticKind::Malformed,
        "docx.damaged-part",
        error.to_string(),
    );
    Ok(())
}

pub(crate) fn metadata(root: Node) -> Metadata {
    let text = |name| {
        let text = xml::find(root, name)?.text()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    Metadata {
        title: text("title"),
        author: text("creator"),
        subject: text("subject"),
        keywords: text("keywords"),
        language: text("language"),
    }
}
