//! The index as bytes.
//!
//! They hold the documents and not the lists that make the search quick, which
//! are built again. So damaged data cannot make these lists contradict each other,
//! and a change to the search does not change the format.
//!
//! All numbers are little-endian. A length of 32 bits is before each list. That of the
//! time is 0 or 1:
//!
//! ```text
//! MAGIC, version, model, dimensions, fields [name], labels [name, value], documents [
//!     id, time [seconds], labels [number], sections [
//!         place, scale, text, areas [left, top, right, bottom],
//!         passages [start], vectors: passages x dimensions]], checksum
//! ```

use foliarch_core::{Error, Result};

use crate::index::{Index, MAX_FIELDS, Place, breaks};

const MAGIC: &[u8] = b"foliarch-search";
/// What the same format starts with in files that Oficrab wrote, the old name of Foliarch.
const OLD_MAGIC: &[u8] = b"oficrab-search";
/// Changes with the format.
const VERSION: u32 = 3;
/// Set in the number of a page and not in that of a field.
const PAGE: u32 = 1 << 31;

impl Index {
    /// Writes the index as bytes for [`Self::load`].
    pub fn save(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.text.len() + 8 * self.areas.len());
        out.extend(MAGIC);
        put(&mut out, VERSION);
        put_text(&mut out, &self.meaning.model);
        put(&mut out, self.meaning.dimensions as u32);
        put(&mut out, self.fields.len() as u32);
        for name in &self.fields {
            put_text(&mut out, name);
        }
        // Only the labels that a document still has, with numbers of their own.
        let mut numbers = vec![None; self.labels.all.len()];
        let mut labels = Vec::new();
        for number in (0..self.documents.len() as u32).filter(|&number| self.is_current(number)) {
            for &label in self.labels_of(number) {
                numbers[label as usize].get_or_insert_with(|| {
                    labels.push(&self.labels.all[label as usize]);
                    labels.len() as u32 - 1
                });
            }
        }
        put(&mut out, labels.len() as u32);
        for text in labels.into_iter().flatten() {
            put_text(&mut out, text);
        }
        put(&mut out, self.len() as u32);
        for (number, document) in self.documents.iter().enumerate() {
            if !self.is_current(number as u32) {
                continue;
            }
            put_text(&mut out, &document.id);
            put(&mut out, u32::from(document.time.is_some()));
            out.extend(document.time.iter().flat_map(|time| time.to_le_bytes()));
            let labels = self.labels_of(number as u32);
            put(&mut out, labels.len() as u32);
            for label in labels.iter().filter_map(|&label| numbers[label as usize]) {
                put(&mut out, label);
            }
            let sections = self.sections_of(number as u32);
            put(&mut out, sections.len() as u32);
            for section in sections {
                let (text, areas) = self.content(section);
                let passages = self.passages_in(section);
                let section = &self.sections[section];
                put(
                    &mut out,
                    match section.place {
                        Place::Field(field) => u32::from(field),
                        Place::Page(page) => PAGE | page,
                    },
                );
                put(&mut out, section.scale.to_bits());
                put_text(&mut out, text);
                put(&mut out, areas.len() as u32);
                out.extend(areas.iter().flatten().flat_map(|edge| edge.to_le_bytes()));
                put(&mut out, passages.len() as u32);
                for passage in passages.clone() {
                    put(&mut out, self.meaning.passages[passage].text);
                }
                let vectors = passages.flat_map(|passage| self.meaning.vector(passage));
                out.extend(vectors.map(|&value| value as u8));
            }
        }
        let checksum = checksum(&out);
        out.extend(checksum.to_le_bytes());
        out
    }

    /// Reads the bytes of [`Self::save`].
    ///
    /// # Errors
    ///
    /// Fails when the bytes are damaged, or from a version of Foliarch with another
    /// format. Bytes made to do harm cannot do more than fill the index with
    /// strange documents, whose size is in proportion to that of the bytes.
    pub fn load(bytes: &[u8]) -> Result<Self> {
        let rest = [MAGIC, OLD_MAGIC]
            .iter()
            .find_map(|magic| bytes.strip_prefix(*magic));
        let mut input = Input(rest.ok_or_else(|| invalid("it is not one"))?);
        let version = input.number()?;
        if version != VERSION {
            return Err(invalid(format!("version {version} is not supported")));
        }
        let end = input.0.len().checked_sub(8).ok_or_else(cut_off)?;
        let (rest, sum) = input.0.split_at(end);
        if sum != checksum(&bytes[..bytes.len() - 8]).to_le_bytes() {
            return Err(invalid("the checksum is wrong"));
        }
        input.0 = rest;

        let mut index = Self::default();
        index.meaning.model = input.text()?.into();
        index.meaning.dimensions = input.number()? as usize;
        // More would not fit into the sums of the products.
        if index.meaning.dimensions > 1 << 16 {
            return Err(invalid("its vectors are too long"));
        }
        for _ in 0..input.number()? {
            index.fields.push(input.text()?.into());
        }
        if index.fields.len() > MAX_FIELDS {
            return Err(invalid("it has too many fields"));
        }
        let mut labels = Vec::new();
        for _ in 0..input.number()? {
            labels.push([input.text()?, input.text()?]);
        }
        for _ in 0..input.number()? {
            let id = input.text()?;
            if index.ids.contains_key(id) {
                return Err(invalid("two documents have the same id"));
            }
            index.reserve(0)?;
            let time = match input.number()? {
                0 => None,
                1 => Some(input.time()?),
                _ => return Err(invalid("a document has two times")),
            };
            index.start(id, time);
            for _ in 0..input.number()? {
                let label = labels.get(input.number()? as usize);
                let [name, value] = label.ok_or_else(|| invalid("a label has no name"))?;
                index.reserve(1)?;
                index.label(name, value);
            }
            let mut last = None;
            for _ in 0..input.number()? {
                let place = match input.number()? {
                    page if page >= PAGE => Place::Page(page - PAGE),
                    field if (field as usize) < index.fields.len() => Place::Field(field as u8),
                    _ => return Err(invalid("a field has no name")),
                };
                if last > Some(place) {
                    return Err(invalid("fields and pages are not in order"));
                }
                last = Some(place);
                let scale = f32::from_bits(input.number()?);
                let text = input.text()?;
                index.reserve(text.len())?;
                let count = input.number()? as usize;
                let areas = input.take(count.checked_mul(8).ok_or_else(cut_off)?)?;
                let (areas, _) = areas.as_chunks::<8>();
                let areas = areas.iter().map(|&[a, b, c, d, e, f, g, h]| {
                    [[a, b], [c, d], [e, f], [g, h]].map(u16::from_le_bytes)
                });
                let areas: Vec<_> = areas.collect();
                if !areas.is_empty() && areas.len() != breaks(text) + 1 {
                    return Err(invalid("a page has more words than areas, or fewer"));
                }
                index.push(place, text, &areas, scale);
                let count = input.number()? as usize;
                let mut starts = Vec::new();
                for _ in 0..count {
                    let start = input.number()? as usize;
                    let is_after = starts.last().is_none_or(|&last| last < start);
                    if !is_after || start >= text.len() || !text.is_char_boundary(start) {
                        return Err(invalid("a passage starts at a wrong place"));
                    }
                    starts.push(start);
                }
                let length = count.checked_mul(index.meaning.dimensions);
                let vectors = input.take(length.ok_or_else(cut_off)?)?;
                index.push_passages(&starts, vectors.iter().map(|&value| value as i8));
            }
        }
        index.finish();
        match input.0 {
            [] => Ok(index),
            _ => Err(invalid("something follows the documents")),
        }
    }
}

fn put(out: &mut Vec<u8>, number: u32) {
    out.extend(number.to_le_bytes());
}

fn put_text(out: &mut Vec<u8>, text: &str) {
    put(out, text.len() as u32);
    out.extend(text.as_bytes());
}

/// Bytes that were not read yet.
struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length).ok_or_else(cut_off)?;
        self.0 = rest;
        Ok(taken)
    }

    fn number(&mut self) -> Result<u32> {
        let bytes = self.take(4)?;
        Ok(bytes
            .iter()
            .rev()
            .fold(0, |all, &byte| all << 8 | u32::from(byte)))
    }

    fn time(&mut self) -> Result<i64> {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(self.take(8)?);
        Ok(i64::from_le_bytes(bytes))
    }

    fn text(&mut self) -> Result<&'a str> {
        let length = self.number()? as usize;
        std::str::from_utf8(self.take(length)?).map_err(invalid)
    }
}

/// A number that always changes with a single byte, and almost always with more.
/// It finds damage and is no protection against intent.
fn checksum(bytes: &[u8]) -> u64 {
    let mut sum = bytes.len() as u64;
    for bytes in bytes.chunks(8) {
        let mut block = [0; 8];
        block[..bytes.len()].copy_from_slice(bytes);
        // Each step can be undone, so different sums stay different.
        sum = (sum ^ u64::from_le_bytes(block)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        sum ^= sum >> 32;
    }
    sum
}

fn cut_off() -> Error {
    invalid("it is cut off")
}

fn invalid(message: impl ToString) -> Error {
    Error::invalid("search index", message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Filter, Page, Word};

    fn saved() -> Vec<u8> {
        let mut index = Index::with_vectors(&["title", "body"], "model", 2);
        for (id, title) in [("a", "Señal"), ("b", "gone"), ("c", "")] {
            let word = |text, area, is_divided| Word {
                text,
                area,
                is_divided,
            };
            let words = vec![
                word("una", Some([1.0, 2.0, 3.0, 4.0]), false),
                word("ca", Some([5.0, 2.0, 6.5, 4.0]), true),
                word("sa", None, false),
            ];
            let document = Document {
                id,
                fields: vec![("title", title), ("body", "una casa más con jardín")],
                pages: vec![Page::default(), Page { words }],
                labels: vec![("kind", "pdf"), ("folder", id)],
                time: (id != "c").then_some(-5),
                vectors: vec![vec![0.5, -1.0]],
            };
            index.add(&document).unwrap();
        }
        index.remove("b");
        index.save()
    }

    #[test]
    fn a_loaded_index_finds_the_same() {
        let bytes = saved();
        let index = Index::load(&bytes).unwrap();
        assert_eq!(index.save(), bytes);
        let results = index.search("casa", 10, 0);
        assert_eq!(results.total, 2);
        assert_eq!(results.hits[1].pages[0].page, 1);
        assert_eq!(results.hits[1].pages[0].areas, [[5.0, 2.0, 6.5, 4.0]]);
        assert_eq!(index.search("gone", 10, 0).total, 0);
        let filter = Filter {
            labels: vec![("kind", vec!["pdf"]), ("folder", vec!["b", "a", "c"])],
            times: Some(-5..-4),
        };
        let results = index.search_filtered("casa", &filter, 10, 0);
        assert_eq!((results.total, &*results.hits[0].id), (1, "a"));
        let answers = index
            .answers("jardín", &[0.5, -1.0], &filter, 10, 0)
            .unwrap();
        assert_eq!(answers.len(), 1);
        // The same direction, and the word.
        assert!(answers[0].score > 1.01, "{answers:?}");
    }

    #[test]
    fn an_index_that_oficrab_saved_becomes_a_new_one() {
        let bytes = saved();
        let mut old = [OLD_MAGIC, &bytes[MAGIC.len()..bytes.len() - 8]].concat();
        old.extend(checksum(&old).to_le_bytes());
        assert_eq!(Index::load(&old).unwrap().save(), bytes);
    }

    #[test]
    fn damaged_bytes_are_refused() {
        let bytes = saved();
        for end in 0..bytes.len() {
            assert!(Index::load(&bytes[..end]).is_err(), "{end}");
        }
        for at in 0..bytes.len() {
            let mut bytes = bytes.clone();
            bytes[at] ^= 0x10;
            assert!(Index::load(&bytes).is_err(), "{at}");
        }
        let mut next = bytes.clone();
        next[MAGIC.len()] += 1;
        let error = Index::load(&next).err().map(|error| error.to_string());
        assert!(error.unwrap_or_default().contains("version 4"));
    }

    #[test]
    fn bytes_made_to_do_harm_do_none() {
        let bytes = saved();
        let end = bytes.len() - 8;
        let mut loaded = 0;
        for at in MAGIC.len()..end - 4 {
            for number in [0, 1, 2, 0x1_0001, 1 << 29, 1 << 31, u32::MAX - 1, u32::MAX] {
                let mut bytes = bytes[..end].to_vec();
                bytes[at..at + 4].copy_from_slice(&number.to_le_bytes());
                bytes.extend(checksum(&bytes).to_le_bytes());
                let Ok(index) = Index::load(&bytes) else {
                    continue;
                };
                loaded += 1;
                for query in ["casa", "una cas", "\"una casa", "senal -mas"] {
                    index.search(query, 10, 0);
                    let _ = index.answers(query, &[1.0, 0.0], &Filter::default(), 10, 0);
                }
                Index::load(&index.save()).unwrap();
            }
        }
        assert!(loaded > 100);
    }
}
