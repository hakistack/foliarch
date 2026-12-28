//! Bounded reader of the ZIP containers and XML parts of documents.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read, Write};

use foliarch_core::{Error, Limits, Result};
use roxmltree::{Document, ParsingOptions};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

/// An open container. Parts are decompressed when read, and all reads share
/// one budget, so many small entries cannot bypass the expansion limit.
pub struct Package<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    /// Entry index by lowercase part name; part names ignore ASCII case.
    entries: HashMap<String, usize>,
    remaining: u64,
    limits: &'a Limits,
}

impl std::fmt::Debug for Package<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Package")
            .field("entries", &self.entries.len())
            .field("remaining", &self.remaining)
            .finish_non_exhaustive()
    }
}

impl<'a> Package<'a> {
    /// Opens a container.
    ///
    /// # Errors
    ///
    /// Fails if the file is no ZIP container, is encrypted or has more entries than the limit.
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

    /// The limits that apply.
    pub fn limits(&self) -> &'a Limits {
        self.limits
    }

    /// Bytes that may still be decompressed.
    pub fn remaining(&self) -> u64 {
        self.remaining
    }

    /// Counts bytes that a container inside of this one had.
    pub fn spend(&mut self, bytes: u64) {
        self.remaining = self.remaining.saturating_sub(bytes);
    }

    /// Reads a part, or returns `None` when the package does not contain it. Its name may be
    /// written as in an address, with `%20` for a blank.
    ///
    /// # Errors
    ///
    /// Fails if the part is damaged or all parts together become larger than the limit.
    pub fn read(&mut self, part: &str) -> Result<Option<Vec<u8>>> {
        let find = |name: &str| self.entries.get(&name.to_ascii_lowercase()).copied();
        let Some(index) = find(part).or_else(|| find(&percent_decoded(part)?)) else {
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
    ///
    /// # Errors
    ///
    /// Fails as [`read`](Self::read) does, and if the part is not text.
    pub fn read_xml(&mut self, part: &str) -> Result<Option<String>> {
        self.read(part)?.map(|b| decode_xml(part, b)).transpose()
    }
}

/// Writes a container again with other content for some of its parts, by their names. Parts that it
/// does not have come at its end, and all others stay as they are.
///
/// # Errors
///
/// Fails if the container is damaged or exceeds one of the limits.
pub fn rewrite(
    bytes: &[u8],
    parts: &BTreeMap<String, Vec<u8>>,
    limits: &Limits,
) -> Result<Vec<u8>> {
    let failed = |error: zip::result::ZipError| Error::invalid("container", error);
    let names = Package::open(bytes, limits)?.entries;
    let changed: HashMap<usize, &str> = parts
        .keys()
        .filter_map(|name| Some((*names.get(&name.to_ascii_lowercase())?, &**name)))
        .collect();
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(failed)?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(bytes.len())));
    let write = |writer: &mut ZipWriter<_>, name: &str, data: &[u8]| {
        writer
            .start_file(name, SimpleFileOptions::default())
            .map_err(failed)?;
        writer.write_all(data).map_err(Error::from)
    };
    let own: HashSet<usize> = names.values().copied().collect();
    for index in 0..archive.len() {
        if let Some(name) = changed.get(&index) {
            write(&mut writer, name, &parts[*name])?;
        } else if own.contains(&index) {
            // Of parts with the same name, only the first one counts.
            let entry = archive.by_index_raw(index).map_err(failed)?;
            writer.raw_copy_file(entry).map_err(failed)?;
        }
    }
    for (name, data) in parts {
        if !names.contains_key(&name.to_ascii_lowercase()) {
            write(&mut writer, name, data)?;
        }
    }
    Ok(writer.finish().map_err(failed)?.into_inner())
}

/// Replaces `%20` and the like, if there are any and the result is text.
fn percent_decoded(name: &str) -> Option<String> {
    let (first, rest) = name.split_once('%')?;
    let mut out = first.as_bytes().to_vec();
    for part in rest.split('%') {
        let code = part.get(..2).filter(|code| !code.starts_with('+'));
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                out.extend(&part.as_bytes()[2..]);
            }
            None => {
                out.push(b'%');
                out.extend(part.as_bytes());
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Resolves `.` and `..`. Names only index the archive, so a target that
/// climbs above the root cannot reach the filesystem.
pub fn normalize(name: &str) -> String {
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

/// Decodes the text of an XML part.
///
/// # Errors
///
/// Fails if the text does not have the encoding that it names.
pub fn decode_xml(part: &str, bytes: Vec<u8>) -> Result<String> {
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

/// Parses XML that defines no entities, which rules out their expansion, and
/// checks the depth so that recursive importers cannot exhaust the stack. Old
/// programs name a DTD in another file, which is never read.
///
/// # Errors
///
/// Fails if the XML is damaged, defines entities, or has more nodes or depth than the limits.
pub fn parse_xml<'x>(part: &str, xml: &'x str, limits: &Limits) -> Result<Document<'x>> {
    let options = ParsingOptions {
        allow_dtd: !xml.contains("<!ENTITY"),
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
    fn hostile_xml_is_rejected() {
        let limits = Limits::default();
        let bomb = r#"<!DOCTYPE a [<!ENTITY x "xxxxxxxx">]><a>&x;</a>"#;
        assert!(parse_xml("p", bomb, &limits).is_err());
        let named = r#"<!DOCTYPE a PUBLIC "-//A//EN" "a.dtd"><a>text</a>"#;
        assert!(parse_xml("p", named, &limits).is_ok());
        assert!(parse_xml("p", &named.replace("text", "&x;"), &limits).is_err());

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
