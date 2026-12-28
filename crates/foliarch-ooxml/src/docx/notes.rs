//! Footnotes and endnotes.

use std::collections::HashMap;

use foliarch_core::Result;
use foliarch_core::word::{FieldKind, Inline, Note, NoteKind, NumberFormat};
use roxmltree::Node;

use super::body::BodyReader;
use super::damaged_part;
use super::props::Context;
use super::tables::number_format;
use super::xml::{attr, child, children, integer, is_on, val};
use crate::package::{Package, Relationships, part_of_kind};

/// Most notes one document may have; every reference creates one, even if
/// all refer to the same text.
const MAX_NOTES: usize = 65_536;

/// A part with notes, by kind.
pub(crate) struct NotePart<'x> {
    notes: HashMap<&'x str, Node<'x, 'x>>,
    relationships: &'x Relationships,
}

impl<'x> NotePart<'x> {
    pub fn new(root: Node<'x, 'x>, relationships: &'x Relationships) -> Self {
        let mut notes = HashMap::new();
        for n in children(root) {
            if let Some(id) = attr(n, "id") {
                notes.entry(id).or_insert(n);
            }
        }
        Self {
            notes,
            relationships,
        }
    }
}

/// How the notes of one kind are numbered.
#[derive(Clone, Copy)]
struct Numbering {
    format: NumberFormat,
    start: u32,
    restart: Restart,
}

/// Where numbers start again.
#[derive(Clone, Copy, PartialEq)]
enum Restart {
    Never,
    Section,
    Page,
}

/// How notes are numbered: footnotes, then endnotes.
#[derive(Clone, Copy)]
pub(crate) struct NoteRules([Numbering; 2]);

impl Default for NoteRules {
    fn default() -> Self {
        let rule = |format| Numbering {
            format,
            start: 1,
            restart: Restart::Never,
        };
        Self([rule(NumberFormat::Decimal), rule(NumberFormat::LowerRoman)])
    }
}

impl NoteRules {
    /// Applies the settings of a document or section.
    pub fn read(&mut self, parent: Node, ctx: &mut Context) {
        for (rule, name) in self.0.iter_mut().zip(["footnotePr", "endnotePr"]) {
            for n in child(parent, name).into_iter().flat_map(children) {
                let number = || val(n).and_then(integer).and_then(|v| u32::try_from(v).ok());
                match n.tag_name().name() {
                    "numFmt" => rule.format = number_format(val(n).unwrap_or("decimal"), ctx),
                    "numStart" => rule.start = number().unwrap_or(1),
                    "numRestart" => {
                        rule.restart = match val(n) {
                            Some("eachSect") => Restart::Section,
                            // Endnotes are not on the page that refers to them.
                            Some("eachPage") if name == "footnotePr" => Restart::Page,
                            _ => Restart::Never,
                        };
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Name, text and relationships of a part with notes.
pub(super) type NoteSource = Option<(String, String, Relationships)>;

pub(super) fn read_part(
    package: &mut Package,
    relationships: &Relationships,
    kind: &str,
    ctx: &mut Context,
) -> Result<NoteSource> {
    let Some(part) = part_of_kind(relationships, kind) else {
        return Ok(None);
    };
    let mut attempt = || -> Result<NoteSource> {
        let Some(xml) = package.read_xml(&part)? else {
            return Ok(None);
        };
        let relationships = package.relationships(&part)?;
        Ok(Some((part.clone(), xml, relationships)))
    };
    attempt().or_else(|error| damaged_part(error, ctx).map(|()| None))
}

impl BodyReader<'_, '_, '_> {
    /// Applies the numbering rules of the section that starts.
    pub fn start_note_section(&mut self, section: Option<Node>) {
        self.section_note_rules = self.note_rules;
        if let Some(section) = section {
            self.section_note_rules.read(section, &mut self.ctx);
        }
        for (count, rule) in self.note_counts.iter_mut().zip(&self.section_note_rules.0) {
            if rule.restart == Restart::Section {
                *count = 0;
            }
        }
    }

    /// Reads the note that `reference` points to. Returns its number and the
    /// place where it is attached to the text.
    pub fn note(&mut self, reference: Node) -> Result<Vec<Inline>> {
        let (slot, kind) = match reference.tag_name().name() {
            "footnoteReference" => (0, NoteKind::Footnote),
            _ => (1, NoteKind::Endnote),
        };
        let Some(id) = attr(reference, "id") else {
            return Ok(Vec::new());
        };
        // The note's own text cannot refer to more notes.
        if self.note_label.is_some() || self.notes.len() >= MAX_NOTES {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        let custom = attr(reference, "customMarkFollows").is_some_and(|v| is_on(Some(v)));
        let rule = self.section_note_rules.0[slot];
        let by_page = rule.restart == Restart::Page && !custom;
        let label = (!custom).then(|| {
            let overall = rule.start.saturating_add(self.note_counts[slot]);
            self.note_counts[slot] += 1;
            match by_page {
                true => Inline::Field(FieldKind::Note {
                    note: self.notes.len(),
                    first: rule.start,
                    overall,
                    format: rule.format,
                }),
                false => Inline::Text(rule.format.format(overall)),
            }
        });
        out.extend(label.clone());

        let source = self.note_parts[slot].as_ref();
        let relationships = source.map(|part| part.relationships.clone());
        let content = source.and_then(|part| part.notes.get(id).copied());
        let (Some(content), Some(relationships)) = (content, relationships) else {
            self.ctx
                .unsupported("docx.note", "a note without content was dropped");
            return Ok(out);
        };
        let outer = std::mem::replace(&mut self.relationships, relationships);
        self.note_label = Some(label);
        let blocks = self.separate_blocks(content);
        self.note_label = None;
        self.relationships = outer;
        out.push(Inline::Note(self.notes.len()));
        self.notes.push(Note {
            kind,
            by_page,
            blocks: blocks?,
        });
        Ok(out)
    }

    /// The number of the note that is being read, for its own text.
    pub fn note_number(&self) -> Option<Inline> {
        self.note_label.clone().flatten()
    }
}
