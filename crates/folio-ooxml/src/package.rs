//! Reader for Open Packaging Convention containers.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use folio_core::{Error, Limits, Result};
use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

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

/// An open container. Parts are decompressed when read, and all reads share
/// one budget, so many small entries cannot bypass the expansion limit.
pub(crate) struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    /// Entry index by lowercase part name; part names ignore ASCII case.
    entries: HashMap<String, usize>,
    remaining: u64,
    limits: &'a Limits,
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8], limits: &'a Limits) -> Result<Self> {
        if bytes.len() as u64 > limits.max_input_bytes {
            return Err(Error::LimitExceeded {
                limit: "max_input_bytes",
                max: limits.max_input_bytes,
            });
        }
        let mut archive =
            ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::invalid("container", e))?;
        if archive.len() > limits.max_container_entries {
            return Err(Error::LimitExceeded {
                limit: "max_container_entries",
                max: limits.max_container_entries as u64,
            });
        }
        let mut entries = HashMap::with_capacity(archive.len());
        for index in 0..archive.len() {
            let entry = archive
                .by_index_raw(index)
                .map_err(|e| Error::invalid("container", e))?;
            let name = entry.name().map_err(|e| Error::invalid("container", e))?;
            entries
                .entry(normalize(&name).to_ascii_lowercase())
                .or_insert(index);
        }
        Ok(Self {
            archive,
            entries,
            remaining: limits.max_expanded_bytes,
            limits,
        })
    }

    /// Reads a part, or returns `None` when the package does not contain it.
    pub fn read(&mut self, part: &str) -> Result<Option<Vec<u8>>> {
        let Some(&index) = self.entries.get(&part.to_ascii_lowercase()) else {
            return Ok(None);
        };
        let entry = self
            .archive
            .by_index(index)
            .map_err(|e| Error::invalid(part, e))?;
        // The declared size is untrusted, so the limit is enforced on the
        // bytes actually produced.
        let mut data = Vec::new();
        entry
            .take(self.remaining.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|e| Error::invalid(part, e))?;
        self.remaining =
            self.remaining
                .checked_sub(data.len() as u64)
                .ok_or(Error::LimitExceeded {
                    limit: "max_expanded_bytes",
                    max: self.limits.max_expanded_bytes,
                })?;
        Ok(Some(data))
    }

    /// Reads a part as XML text.
    pub fn read_xml(&mut self, part: &str) -> Result<Option<String>> {
        self.read(part)?.map(|b| decode_xml(part, b)).transpose()
    }

    /// Reads the relationships of `part`; the empty name means the package.
    pub fn relationships(&mut self, part: &str) -> Result<Relationships> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels_part = normalize(&format!("{dir}/_rels/{file}.rels"));
        let Some(xml) = self.read_xml(&rels_part)? else {
            return Ok(Relationships::new());
        };
        let doc = parse_xml(&rels_part, &xml, self.limits)?;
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

/// Resolves `.` and `..`. Names only index the archive, so a target that
/// climbs above the root cannot reach the filesystem.
fn normalize(name: &str) -> String {
    let mut segments = Vec::new();
    for segment in name.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    segments.join("/")
}

fn decode_xml(part: &str, bytes: Vec<u8>) -> Result<String> {
    let utf16 = |decode: fn([u8; 2]) -> u16| {
        let units = bytes[2..].as_chunks().0.iter().map(|unit| decode(*unit));
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|e| Error::invalid(part, e))
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        _ => String::from_utf8(bytes).map_err(|e| Error::invalid(part, e)),
    }
}

/// Parses XML without DTDs, which rules out entity expansion, and checks the
/// depth so that recursive importers cannot exhaust the stack.
pub(crate) fn parse_xml<'x>(part: &str, xml: &'x str, limits: &Limits) -> Result<Document<'x>> {
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: limits.max_xml_nodes,
        entity_resolver: None,
    };
    let doc = Document::parse_with_options(xml, options).map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => Error::LimitExceeded {
            limit: "max_xml_nodes",
            max: u64::from(limits.max_xml_nodes),
        },
        e => Error::invalid(part, e),
    })?;

    let mut node = doc.root();
    let mut depth = 0;
    loop {
        if let Some(child) = node.first_child() {
            node = child;
            depth += 1;
            if depth > limits.max_xml_depth {
                return Err(Error::LimitExceeded {
                    limit: "max_xml_depth",
                    max: limits.max_xml_depth as u64,
                });
            }
            continue;
        }
        while node.next_sibling().is_none() {
            let Some(parent) = node.parent() else {
                return Ok(doc);
            };
            node = parent;
            depth -= 1;
        }
        if let Some(sibling) = node.next_sibling() {
            node = sibling;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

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
    fn expansion_budget_is_shared_between_parts() {
        let zeros = vec![0; 600];
        let bytes = package(&[("a", &zeros), ("b", &zeros)]);
        let limits = Limits {
            max_expanded_bytes: 1000,
            ..Default::default()
        };
        let mut package = Package::open(&bytes, &limits).unwrap();
        assert_eq!(package.read("a").unwrap().unwrap().len(), 600);
        let error = package.read("b").unwrap_err();
        assert!(matches!(
            error,
            Error::LimitExceeded {
                limit: "max_expanded_bytes",
                ..
            }
        ));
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

    #[test]
    fn hostile_xml_is_rejected() {
        let limits = Limits::default();
        let bomb = r#"<!DOCTYPE a [<!ENTITY x "xxxxxxxx">]><a>&x;</a>"#;
        assert!(parse_xml("p", bomb, &limits).is_err());

        let nested = |n: usize| "<a>".repeat(n) + &"</a>".repeat(n);
        assert!(parse_xml("p", &nested(limits.max_xml_depth), &limits).is_ok());
        for depth in [limits.max_xml_depth + 1, 500_000] {
            assert!(matches!(
                parse_xml("p", &nested(depth), &limits),
                Err(Error::LimitExceeded {
                    limit: "max_xml_depth",
                    ..
                })
            ));
        }
    }
}
