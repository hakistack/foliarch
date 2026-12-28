//! Reader for Open Packaging Convention containers.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};

use foliarch_core::{Limits, Result};
pub(crate) use foliarch_package::parse_xml;
use foliarch_package::{decode_xml, normalize};
use roxmltree::Node;

use crate::xlsx::binary::{self, Facts};

const REL_TRANSITIONAL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const REL_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/";
const REL_PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships/";

/// A link from one part to another part or to an external resource.
#[derive(Clone, Debug)]
pub(crate) struct Relationship {
    /// Last segment of the relationship type, such as `styles`.
    pub kind: String,
    /// Absolute part name, or the address when `external`.
    pub target: String,
    pub external: bool,
}

pub(crate) type Relationships = HashMap<String, Relationship>;

/// A container whose parts refer to each other.
pub(crate) struct Package<'a> {
    parts: foliarch_package::Package<'a>,
    /// What the binary parts of XLSB files need to know about others.
    pub facts: Facts,
}

impl<'a> Deref for Package<'a> {
    type Target = foliarch_package::Package<'a>;

    fn deref(&self) -> &Self::Target {
        &self.parts
    }
}

impl DerefMut for Package<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.parts
    }
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8], limits: &'a Limits) -> Result<Self> {
        Ok(Self {
            parts: foliarch_package::Package::open(bytes, limits)?,
            facts: Facts::default(),
        })
    }

    /// Reads a part as XML text, into which those of XLSB files are translated.
    pub fn read_xml(&mut self, part: &str) -> Result<Option<String>> {
        let bytes = self.read(part)?;
        bytes.map(|bytes| self.decode(part, bytes)).transpose()
    }

    /// Makes XML text of the content of a part.
    pub fn decode(&mut self, part: &str, bytes: Vec<u8>) -> Result<String> {
        match binary::is_binary(&bytes) {
            true => {
                let limits = self.limits();
                self.facts.translate(part, &bytes, limits)
            }
            false => decode_xml(part, bytes),
        }
    }

    /// Reads the relationships of `part`; the empty name means the package.
    pub fn relationships(&mut self, part: &str) -> Result<Relationships> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels_part = normalize(&format!("{dir}/_rels/{file}.rels"));
        let Some(xml) = self.read_xml(&rels_part)? else {
            return Ok(Relationships::new());
        };
        let doc = parse_xml(&rels_part, &xml, self.limits())?;
        let parse = |node: Node| {
            let target = node.attribute("Target")?;
            let external = node.attribute("TargetMode") == Some("External");
            let kind = node.attribute("Type")?;
            let kind = [REL_TRANSITIONAL, REL_STRICT, REL_PACKAGE]
                .iter()
                .find_map(|prefix| kind.strip_prefix(prefix))
                .unwrap_or(kind);
            let relationship = Relationship {
                kind: kind.rsplit('/').next().unwrap_or(kind).to_owned(),
                target: match external {
                    true => target.to_owned(),
                    false if target.starts_with('/') => normalize(target),
                    false => normalize(&format!("{dir}/{target}")),
                },
                external,
            };
            Some((node.attribute("Id")?.to_owned(), relationship))
        };
        Ok(doc.root_element().children().filter_map(parse).collect())
    }
}

/// The MIME type a ZIP-based document declares: the content type of the main
/// part in OOXML, or the `mimetype` entry in OpenDocument.
///
/// # Errors
///
/// Fails if the container is damaged or exceeds one of the limits.
pub fn declared_type(bytes: &[u8], limits: &Limits) -> Result<Option<String>> {
    let mut package = Package::open(bytes, limits)?;
    if let Some(mime) = package.read("mimetype")? {
        return Ok(Some(String::from_utf8_lossy(&mime).trim().to_owned()));
    }
    let root = package.relationships("")?;
    let Some(main) = main_part(&root) else {
        return Ok(None);
    };
    let name = "[Content_Types].xml";
    let Some(xml) = package.read_xml(name)? else {
        return Ok(None);
    };
    let doc = parse_xml(name, &xml, limits)?;
    let extension = main.rsplit('.').next().unwrap_or_default();
    let find = |element: &str, key: &str, value: &str| {
        let mut nodes = doc.root_element().children();
        let matches = |node: &Node| {
            node.tag_name().name() == element
                && node
                    .attribute(key)
                    .is_some_and(|found| found.trim_start_matches('/').eq_ignore_ascii_case(value))
        };
        Some(nodes.find(matches)?.attribute("ContentType")?.to_owned())
    };
    Ok(find("Override", "PartName", &main).or_else(|| find("Default", "Extension", extension)))
}

/// The part that holds the document itself.
pub(crate) fn main_part(root: &Relationships) -> Option<String> {
    part_of_kind(root, "officeDocument")
}

pub(crate) fn part_of_kind(relationships: &Relationships, kind: &str) -> Option<String> {
    relationships
        .values()
        .filter(|r| r.kind == kind && !r.external)
        .map(|r| r.target.clone())
        .min()
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in parts {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn relationship_targets_resolve_inside_the_package() {
        let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/a.png"/>
            <Relationship Id="r2" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/styles" Target="/word/styles.xml"/>
            <Relationship Id="r3" Type="x/hyperlink" Target="../../../etc/passwd" />
            <Relationship Id="r4" Type="x/hyperlink" Target="https://example.com/a/../b" TargetMode="External"/>
        </Relationships>"#;
        let bytes = package(&[("word/_rels/document.xml.rels", rels)]);
        let limits = Limits::default();
        let mut package = Package::open(&bytes, &limits).unwrap();
        let rels = package.relationships("word/document.xml").unwrap();
        assert_eq!(rels["r1"].target, "media/a.png");
        assert_eq!(rels["r1"].kind, "image");
        assert_eq!(rels["r2"].target, "word/styles.xml");
        assert_eq!(rels["r2"].kind, "styles");
        assert_eq!(rels["r3"].target, "etc/passwd");
        assert_eq!(rels["r4"].target, "https://example.com/a/../b");
        assert!(rels["r4"].external);
    }
}
