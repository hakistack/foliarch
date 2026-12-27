//! Builds small DOCX files and reads positions back from their layout.
#![allow(dead_code, reason = "every test binary uses a part of this module")]
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

use std::collections::BTreeMap;
use std::io::{Cursor, Write};

use foliarch::Diagnostic;
use foliarch::layout::structure::{ContentId, Element, Part, Role};
use foliarch::layout::{Item, Layout, Page};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape""#;
const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A page of 6 by 4 inches with margins of one inch.
pub const SECTION: &str = r#"<w:pgSz w:w="8640" w:h="5760"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#;

/// Styles of documents that give none: Calibri 11 without spacing.
const STYLES: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style>"#;

/// A DOCX file. Parts are given without their root element.
pub struct Docx {
    pub body: String,
    /// Content of `w:sectPr` at the end of the body.
    pub section: String,
    /// Other parts of `word/`: name and content of the root element.
    pub parts: Vec<(&'static str, String)>,
    /// Other files: name and content.
    pub files: Vec<(&'static str, Vec<u8>)>,
    /// Files that the document refers to: type of the relationship and name,
    /// which is also its identifier.
    pub targets: Vec<(&'static str, &'static str)>,
    /// Main content type without its prefix.
    pub kind: &'static str,
}

impl Docx {
    pub fn new(body: impl Into<String>) -> Self {
        Self {
            body: body.into(),
            section: SECTION.into(),
            parts: vec![("styles", STYLES.into())],
            files: Vec::new(),
            targets: Vec::new(),
            kind: ".document.main+xml",
        }
    }

    /// Adds a part, or replaces the one with this name.
    pub fn part(mut self, name: &'static str, content: impl Into<String>) -> Self {
        self.parts.retain(|(other, _)| *other != name);
        self.parts.push((name, content.into()));
        self
    }

    pub fn file(mut self, name: &'static str, content: impl Into<Vec<u8>>) -> Self {
        self.files.push((name, content.into()));
        self
    }

    /// Adds a file of `word/` that the document refers to by its name.
    pub fn target(
        mut self,
        kind: &'static str,
        name: &'static str,
        content: impl Into<Vec<u8>>,
    ) -> Self {
        self.targets.push((kind, name.trim_start_matches("word/")));
        self.file(name, content)
    }

    pub fn build(&self) -> Vec<u8> {
        let mut types = String::new();
        let targets = self.targets.iter();
        let mut relationships: String = targets
            .map(|(kind, name)| {
                format!(
                    r#"<Relationship Id="{name}" Type="{RELATIONSHIPS}/{kind}" Target="{name}"/>"#
                )
            })
            .collect();
        let mut files = Vec::new();
        for (name, content) in &self.parts {
            types += &format!(
                r#"<Override PartName="/word/{name}.xml" ContentType="{WORD}.{name}+xml"/>"#
            );
            relationships += &format!(
                r#"<Relationship Id="{name}" Type="{RELATIONSHIPS}/{name}" Target="{name}.xml"/>"#
            );
            files.push((
                format!("word/{name}.xml"),
                format!("<w:{name} {NS}>{content}</w:{name}>"),
            ));
        }
        let package = "http://schemas.openxmlformats.org/package/2006";
        let main = self.kind;
        files.extend([
            (
                "[Content_Types].xml".into(),
                format!(
                    r#"<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{WORD}{main}"/>{types}</Types>"#
                ),
            ),
            (
                "_rels/.rels".into(),
                format!(
                    r#"<Relationships xmlns="{package}/relationships"><Relationship Id="main" Type="{RELATIONSHIPS}/officeDocument" Target="word/document.xml"/></Relationships>"#
                ),
            ),
            (
                "word/_rels/document.xml.rels".into(),
                format!(
                    r#"<Relationships xmlns="{package}/relationships">{relationships}</Relationships>"#
                ),
            ),
            (
                "word/document.xml".into(),
                format!(
                    "<w:document {NS}><w:body>{}<w:sectPr>{}</w:sectPr></w:body></w:document>",
                    self.body, self.section
                ),
            ),
        ]);
        let files = files
            .into_iter()
            .map(|(name, xml)| (name, xml.into_bytes()));
        let others = self.files.iter().cloned();
        zip(files
            .chain(others.map(|(name, content)| (name.into(), content)))
            .collect())
    }
}

pub fn zip(files: Vec<(String, impl AsRef<[u8]>)>) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_ref()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A paragraph with the given properties and text.
pub fn p(props: &str, text: &str) -> String {
    format!(r#"<w:p><w:pPr>{props}</w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// `count` words that can be told apart.
pub fn words(prefix: &str, count: usize) -> String {
    let words: Vec<_> = (0..count).map(|i| format!("{prefix}{i}")).collect();
    words.join(" ")
}

/// Takes the items out of groups on all pages.
pub fn flatten_pages(layout: &mut Layout) {
    for page in &mut layout.pages {
        let mut items = Vec::new();
        flatten(std::mem::take(&mut page.items), &mut items);
        page.items = items;
    }
}

/// Takes the items out of groups. Areas follow only scaling and moving.
fn flatten(items: Vec<Item>, out: &mut Vec<Item>) {
    for item in items {
        let Item::Group(group) = item else {
            out.push(item);
            continue;
        };
        let start = out.len();
        flatten(group.items, out);
        let [scale, b, c, d, left, top] = group.transform;
        for item in &mut out[start..] {
            match item {
                Item::Text(run) => {
                    (run.x, run.y) = (
                        run.x * scale + run.y * c + left,
                        run.x * b + run.y * d + top,
                    );
                    run.size *= scale.hypot(b);
                }
                Item::Rect(area, _) => {
                    for side in [&mut area.x, &mut area.y, &mut area.width, &mut area.height] {
                        *side *= scale;
                    }
                    (area.x, area.y) = (area.x + left, area.y + top);
                }
                _ => {}
            }
        }
    }
}

pub fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 2.0
}

/// A word on a page. Positions are in twips; `y` is the baseline.
#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub end: f32,
}

pub fn find_words(layout: &Layout) -> Vec<Word> {
    let pages = layout.pages.iter().enumerate();
    pages
        .flat_map(|(index, page)| page_words(index, page))
        .collect()
}

fn page_words(index: usize, page: &Page) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut open = false;
    for item in &page.items {
        let Item::Text(run) = item else { continue };
        let mut x = run.x;
        for glyph in &run.glyphs {
            let end = x + glyph.advance * run.size;
            let text = &run.text[glyph.text.clone()];
            let joins = open
                && out
                    .last()
                    .is_some_and(|last| last.y == run.y && (last.end - x).abs() < 1.0);
            if text.trim().is_empty() {
                open = false;
            } else if joins && let Some(last) = out.last_mut() {
                last.text += text;
                last.end = end;
            } else {
                out.push(Word {
                    text: text.into(),
                    page: index,
                    x,
                    y: run.y,
                    end,
                });
                open = true;
            }
            x = end;
        }
    }
    out
}

/// Finds the only word with this text.
pub fn word<'w>(words: &'w [Word], text: &str) -> &'w Word {
    let found: Vec<_> = words.iter().filter(|word| word.text == text).collect();
    assert_eq!(found.len(), 1, "occurrences of {text:?}");
    found[0]
}

/// Codes of what was reported, except that the system lacks a font.
pub fn codes<'d>(diagnostics: impl Iterator<Item = &'d Diagnostic>) -> Vec<&'static str> {
    let codes = diagnostics.map(|diagnostic| diagnostic.code);
    codes.filter(|code| *code != "font.substitution").collect()
}

type Pieces = BTreeMap<(ContentId, u32, usize), String>;

/// Collects the text of the named content, with `*` for what is no text.
fn collect(items: &[Item], name: Option<(ContentId, u32)>, out: &mut Pieces) {
    for item in items {
        let text = match item {
            Item::Tagged(own) => {
                let name = (own.id, own.at);
                match &own.text {
                    Some(text) => drop(out.insert((own.id, own.at, out.len()), text.to_string())),
                    None => collect(&own.items, Some(name), out),
                }
                continue;
            }
            Item::Group(group) => {
                collect(&group.items, name, out);
                continue;
            }
            Item::Text(run) => {
                let starts = run.glyphs.iter().map(|glyph| glyph.text.start);
                let ends = run.glyphs.iter().map(|glyph| glyph.text.end);
                run.text[starts.min().unwrap_or(0)..ends.max().unwrap_or(0)].to_owned()
            }
            Item::Link(..) => continue,
            _ => "*".into(),
        };
        if let Some((id, at)) = name {
            out.insert((id, at, out.len()), text);
        }
    }
}

/// The structure in one line, such as `P(See Link(this))`.
pub fn outline(layout: &Layout) -> String {
    let mut pieces = Pieces::new();
    for page in &layout.pages {
        collect(&page.items, None, &mut pieces);
    }
    let parts = &layout.structure.as_ref().unwrap().parts;
    parts.iter().map(|part| write(part, &pieces)).collect()
}

fn write(part: &Part, pieces: &Pieces) -> String {
    let Element {
        role,
        language,
        parts,
    } = match part {
        Part::Content(id) => {
            let own = pieces.range((*id, 0, 0)..(ContentId(id.0 + 1), 0, 0));
            return own.map(|(_, text)| text.as_str()).collect();
        }
        Part::Element(own) => own,
    };
    let name = match role {
        Role::Heading(level, _) => format!("H{level}"),
        Role::Table(None) => "Table".into(),
        Role::Table(Some(about)) => format!("Table[{about}]"),
        Role::Paragraph => "P".into(),
        Role::List(_) => "L".into(),
        Role::Item => "LI".into(),
        Role::Label => "Lbl".into(),
        Role::Body => "Body".into(),
        Role::TableHead => "Head".into(),
        Role::TableBody => "Rows".into(),
        Role::TableFoot => "Foot".into(),
        Role::Row => "TR".into(),
        Role::Cell(span) => format!("TD{}x{}", span.columns, span.rows),
        Role::HeaderCell(scope, _) => format!("TH{scope:?}"),
        Role::Figure { description, .. } => {
            format!("Figure[{}]", description.as_deref().unwrap_or("?"))
        }
        other => format!("{other:?}"),
    };
    let language = language.as_ref().map(|own| format!("@{own}"));
    let inside: String = parts.iter().map(|part| write(part, pieces)).collect();
    if inside.is_empty() && !name.starts_with('T') {
        return inside;
    }
    format!("{name}{}({inside})", language.unwrap_or_default())
}
