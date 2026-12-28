//! The documents and where their words are.

use std::collections::HashMap;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use foliarch_core::{Error, Result};

use crate::document::{Document, Page};
use crate::filter::Labels;
use crate::meaning::{Meaning, divide, scaled};
use crate::text::{SOFT_HYPHEN, lower, words};
use crate::vocabulary::Vocabulary;

/// Most text that an index holds, so that positions fit in 32 bits.
const MAX_TEXT: usize = u32::MAX as usize;
/// Most documents that an index holds, with removed ones.
const MAX_DOCUMENTS: usize = 1 << (32 - WEIGHT_BITS);
/// Bits for the weight of a field or page.
const WEIGHT_BITS: u32 = 3;
/// Most fields that an index has, so that pages have a weight, too.
pub(crate) const MAX_FIELDS: usize = (1 << WEIGHT_BITS) - 1;
/// Tokens from here on are not words. They start a field or page and say, in
/// their other bits, how much it weighs: the first field 0, the next 1, and pages
/// most.
pub const BOUNDARY: u32 = 1 << 31;
/// An area that is not known. Its right edge is left of the left one.
pub const NO_AREA: [u16; 4] = [u16::MAX, 0, 0, 0];

/// Documents that can be searched.
///
/// Everything is in a few long lists that only get longer. A removed document
/// stays there until more than half of the text is of such documents, and then the
/// index is built again. That costs no more than adding the documents did.
#[derive(Default)]
pub struct Index {
    pub(crate) fields: Vec<Box<str>>,
    /// Which document has an id now.
    pub(crate) ids: HashMap<Arc<str>, u32>,
    pub(crate) documents: Vec<Stored>,
    pub(crate) labels: Labels,
    /// Numbers of the labels of all documents.
    label_list: Vec<u32>,
    pub(crate) sections: Vec<Section>,
    /// Text of all sections.
    pub(crate) text: String,
    /// All words by their number, with a boundary before each section.
    pub(crate) tokens: Vec<u32>,
    /// For each 32nd token where it is in the text and the areas, so that nobody has
    /// to read a long text from its start.
    marks: Vec<Mark>,
    /// Areas of the words of pages, in 65,535ths or so.
    pub(crate) areas: Vec<[u16; 4]>,
    pub(crate) vocabulary: Vocabulary,
    /// For each word of the vocabulary the documents that have it, in order.
    pub(crate) postings: Vec<Postings>,
    pub(crate) meaning: Meaning,
    /// Documents that were removed or replaced.
    pub(crate) removed: Vec<u32>,
    removed_text: usize,
}

impl fmt::Debug for Index {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Index")
            .field("fields", &self.fields)
            .field("documents", &self.ids.len())
            .finish_non_exhaustive()
    }
}

/// A document that has a word, and the lowest weight of a field or page where it is.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Posting(u32);

impl Posting {
    fn new(document: u32, weight: u32) -> Self {
        Self(document << WEIGHT_BITS | weight)
    }

    pub fn document(self) -> u32 {
        self.0 >> WEIGHT_BITS
    }

    pub fn weight(self) -> u8 {
        (self.0 % (1 << WEIGHT_BITS)) as u8
    }
}

/// The documents that have a word, in order. Most words are only in one, which needs
/// no memory of its own.
pub(crate) struct Postings {
    first: Posting,
    others: Vec<Posting>,
}

impl Postings {
    pub fn len(&self) -> usize {
        1 + self.others.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = Posting> {
        std::iter::once(self.first).chain(self.others.iter().copied())
    }
}

/// A document.
pub(crate) struct Stored {
    pub id: Arc<str>,
    pub time: Option<i64>,
    /// Its first section. The last one is before the first of the next document.
    section: u32,
    /// The same for its labels.
    label: u32,
    /// The same for its passages.
    passage: u32,
}

/// Text of a field or page.
#[derive(Clone, Copy)]
pub(crate) struct Section {
    /// Where the text starts. It ends where that of the next section starts.
    pub text: u32,
    /// The same for the areas.
    pub area: u32,
    /// The boundary before the words.
    pub token: u32,
    /// What one unit of the areas is in the numbers of the caller.
    pub scale: f32,
    pub place: Place,
}

#[derive(Clone, Copy)]
struct Mark {
    text: u32,
    area: u32,
}

/// Tokens from one mark to the next.
const MARK: usize = 32;

/// Where text is in a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    /// In the field with this index in the list of the index.
    Field(u8),
    /// On the page with this number, counted from zero.
    Page(u32),
}

impl Index {
    /// An empty index. `fields` names what documents have besides pages, the most
    /// important first.
    ///
    /// # Panics
    ///
    /// With more than 7 fields.
    pub fn new(fields: &[&str]) -> Self {
        assert!(fields.len() <= MAX_FIELDS, "an index has up to 7 fields");
        Self {
            fields: fields.iter().map(|&name| name.into()).collect(),
            ..Default::default()
        }
    }

    /// How many documents there are.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    /// Whether there are no documents.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Adds a document, or replaces the one with the same id.
    ///
    /// # Errors
    ///
    /// Fails when the document has a field that the index does not have or vectors that
    /// do not fit, and when there would be more than 4 GiB of text or 500 million
    /// documents. Then the index stays as it was.
    pub fn add(&mut self, document: &Document) -> Result<()> {
        let mut fields = Vec::with_capacity(document.fields.len());
        for (name, text) in &document.fields {
            let index = self.fields.iter().position(|field| **field == **name);
            let index = index.ok_or_else(|| {
                Error::invalid(document.id, format!("the index has no field '{name}'"))
            })?;
            fields.push((index as u8, *text));
        }
        let mut pages = Vec::with_capacity(document.pages.len());
        for page in &document.pages {
            let (mut text, mut areas) = (String::new(), Vec::new());
            let scale = write_page(page, &mut text, &mut areas);
            pages.push((text, areas, scale));
        }
        // Where passages start, and the number of the first one.
        let mut count = 0;
        let mut passages = |text: &str| {
            let starts = match document.vectors.is_empty() {
                true => Vec::new(),
                false => divide(text),
            };
            count += starts.len();
            (count - starts.len(), starts)
        };
        let of_fields = fields.iter().map(|field| passages(field.1));
        let mut fields: Vec<_> = fields.iter().zip(of_fields.collect::<Vec<_>>()).collect();
        let of_pages: Vec<_> = pages.iter().map(|page| passages(&page.0)).collect();
        self.meaning.check(document, count)?;
        // The most important first, so that postings get the lowest weight.
        fields.sort_by_key(|(field, _)| field.0);
        let words = document.pages.iter().flat_map(|page| &page.words);
        let length = fields
            .iter()
            .map(|(field, _)| field.1.len() + 1)
            .sum::<usize>()
            + words.map(|word| word.text.len() + 2).sum::<usize>()
            + document.pages.len()
            + document.labels.len();
        self.reserve(length)?;
        self.start(document.id, document.time);
        for (name, value) in &document.labels {
            self.label(name, value);
        }
        let vectors = |(first, starts): &(usize, Vec<usize>)| {
            let vectors = document.vectors.iter().skip(*first).take(starts.len());
            vectors.flat_map(|vector| scaled(vector))
        };
        for ((index, text), passages) in &fields {
            self.push(Place::Field(*index), text, &[], 1.0);
            self.push_passages(&passages.1, vectors(passages));
        }
        for (number, ((text, areas, scale), passages)) in pages.iter().zip(&of_pages).enumerate() {
            self.push(Place::Page(number as u32), text, areas, *scale);
            self.push_passages(&passages.1, vectors(passages));
        }
        self.vocabulary.settle();
        self.tidy();
        Ok(())
    }

    /// Removes a document and says whether it was there.
    pub fn remove(&mut self, id: &str) -> bool {
        let was_there = self.forget(id);
        self.tidy();
        was_there
    }

    /// Fails if there is no room for more text or another document.
    pub(crate) fn reserve(&self, length: usize) -> Result<()> {
        // A boundary for each section counts, too, and so do labels.
        let used = self.text.len() + self.sections.len() + self.label_list.len();
        let (limit, max) = if used.saturating_add(length) >= MAX_TEXT {
            ("text of a search index", MAX_TEXT)
        } else if self.documents.len() >= MAX_DOCUMENTS {
            ("documents of a search index", MAX_DOCUMENTS)
        } else {
            return Ok(());
        };
        let max = max as u64;
        Err(Error::LimitExceeded { limit, max })
    }

    /// Starts a document. Its labels follow with [`Self::label`] and its sections with
    /// [`Self::push`], and after them the vocabulary has to settle. There has to be room
    /// for them.
    pub(crate) fn start(&mut self, id: &str, time: Option<i64>) {
        self.forget(id);
        let id: Arc<str> = id.into();
        self.ids.insert(id.clone(), self.documents.len() as u32);
        self.documents.push(Stored {
            id,
            time,
            section: self.sections.len() as u32,
            label: self.label_list.len() as u32,
            passage: self.meaning.passages.len() as u32,
        });
    }

    /// Adds a label to the last document.
    pub(crate) fn label(&mut self, name: &str, value: &str) {
        let number = self.labels.number_or_new(name, value);
        self.label_list.push(number);
    }

    /// Adds a section to the last document. There are no areas, or one for each word
    /// between spaces and soft hyphens.
    pub(crate) fn push(&mut self, place: Place, text: &str, areas: &[[u16; 4]], scale: f32) {
        if text.is_empty() {
            return;
        }
        let section = Section {
            text: self.text.len() as u32,
            area: self.areas.len() as u32,
            token: self.tokens.len() as u32,
            scale,
            place,
        };
        self.sections.push(section);
        self.text.push_str(text);
        self.areas.extend(areas);
        let mut mark = Mark {
            text: section.text,
            area: section.area,
        };
        let weight = match place {
            Place::Field(index) => u32::from(index),
            Place::Page(_) => self.fields.len() as u32,
        };
        if self.tokens.len().is_multiple_of(MARK) {
            self.marks.push(mark);
        }
        self.tokens.push(BOUNDARY | weight);
        let document = self.documents.len() as u32 - 1;
        let mut word = String::new();
        for range in words(text) {
            if self.tokens.len().is_multiple_of(MARK) {
                let start = section.text + range.start as u32;
                let between = &self.text[mark.text as usize..start as usize];
                mark.text = start;
                if !areas.is_empty() {
                    mark.area += breaks(between) as u32;
                }
                self.marks.push(mark);
            }
            lower(&text[range], &mut word);
            let posting = Posting::new(document, weight);
            let (number, is_new) = self.vocabulary.number_or_new(&word);
            if is_new {
                self.postings.push(Postings {
                    first: posting,
                    others: Vec::new(),
                });
            } else {
                let postings = &mut self.postings[number as usize];
                let last = postings.others.last().unwrap_or(&postings.first);
                if last.document() != document {
                    postings.others.push(posting);
                }
            }
            self.tokens.push(number);
        }
    }

    fn forget(&mut self, id: &str) -> bool {
        let Some(number) = self.ids.remove(id) else {
            return false;
        };
        let sections = self.sections_of(number);
        let start = |section: usize| match self.sections.get(section) {
            Some(section) => section.text as usize,
            None => self.text.len(),
        };
        // Documents without text take memory as well.
        self.removed_text += start(sections.end) - start(sections.start) + 1;
        self.removed.push(number);
        true
    }

    /// Builds the index again if most of it is not needed any more.
    fn tidy(&mut self) {
        if self.removed_text <= (self.text.len() + self.documents.len()) / 2 {
            return;
        }
        let mut index = Self {
            fields: std::mem::take(&mut self.fields),
            ..Default::default()
        };
        index.meaning.model = std::mem::take(&mut self.meaning.model);
        index.meaning.dimensions = self.meaning.dimensions;
        for (number, document) in self.documents.iter().enumerate() {
            if !self.is_current(number as u32) {
                continue;
            }
            index.start(&document.id, document.time);
            for &label in self.labels_of(number as u32) {
                let [name, value] = &self.labels.all[label as usize];
                index.label(name, value);
            }
            for section in self.sections_of(number as u32) {
                let (text, areas) = self.content(section);
                let Section { place, scale, .. } = self.sections[section];
                index.push(place, text, areas, scale);
                let passages = self.passages_in(section);
                let starts = passages
                    .clone()
                    .map(|p| self.meaning.passages[p].text as usize);
                let vectors = passages.clone().flat_map(|p| self.meaning.vector(p));
                index.push_passages(&starts.collect::<Vec<_>>(), vectors.copied());
            }
        }
        index.finish();
        *self = index;
    }

    /// Ends the adding of many documents and gives back memory that is not needed.
    pub(crate) fn finish(&mut self) {
        self.vocabulary.settle();
        self.text.shrink_to_fit();
        self.tokens.shrink_to_fit();
        self.areas.shrink_to_fit();
        self.meaning.vectors.shrink_to_fit();
    }

    /// Whether a document was neither removed nor replaced.
    pub(crate) fn is_current(&self, document: u32) -> bool {
        let id = &self.documents[document as usize].id;
        self.ids.get(id) == Some(&document)
    }

    /// Indices of the sections of a document.
    pub(crate) fn sections_of(&self, document: u32) -> Range<usize> {
        let next = self.documents.get(document as usize + 1);
        let end = next.map_or(self.sections.len(), |next| next.section as usize);
        self.documents[document as usize].section as usize..end
    }

    /// Numbers of the labels of a document.
    pub(crate) fn labels_of(&self, document: u32) -> &[u32] {
        let next = self.documents.get(document as usize + 1);
        let end = next.map_or(self.label_list.len(), |next| next.label as usize);
        &self.label_list[self.documents[document as usize].label as usize..end]
    }

    /// Indices of the passages of a document.
    pub(crate) fn passages_of(&self, document: u32) -> Range<usize> {
        let next = self.documents.get(document as usize + 1);
        let end = next.map_or(self.meaning.passages.len(), |next| next.passage as usize);
        self.documents[document as usize].passage as usize..end
    }

    /// Indices of the passages of a section.
    pub(crate) fn passages_in(&self, section: usize) -> Range<usize> {
        let passages = &self.meaning.passages;
        let start = passages.partition_point(|passage| (passage.section as usize) < section);
        let count = passages[start..].iter();
        let count = count.take_while(|passage| passage.section as usize == section);
        start..start + count.count()
    }

    /// The end of the tokens of a section.
    pub(crate) fn section_end(&self, section: usize) -> usize {
        let next = self.sections.get(section + 1);
        next.map_or(self.tokens.len(), |next| next.token as usize)
    }

    /// Words and boundaries of a document, and the number of the first one.
    pub(crate) fn tokens_of(&self, document: u32) -> (usize, &[u32]) {
        let start = |section: usize| match self.sections.get(section) {
            Some(section) => section.token as usize,
            None => self.tokens.len(),
        };
        let sections = self.sections_of(document);
        let start_and_end = start(sections.start)..start(sections.end);
        (start_and_end.start, &self.tokens[start_and_end])
    }

    /// Where some tokens of a section are in its text and its areas.
    pub(crate) fn locate(&self, section: usize, tokens: &Range<usize>) -> [Range<usize>; 2] {
        let (text, _) = self.content(section);
        let section = self.sections[section];
        let mut token = tokens.start / MARK * MARK;
        let mut mark = self.marks[tokens.start / MARK];
        if token <= section.token as usize {
            token = section.token as usize + 1;
            mark = Mark {
                text: section.text,
                area: section.area,
            };
        }
        let mark = [mark.text - section.text, mark.area - section.area].map(|at| at as usize);
        let mut words = words(&text[mark[0]..]).skip(tokens.start - token);
        let first = words.next().unwrap_or_default();
        let last = match tokens.len() {
            1 => first.clone(),
            length => words.nth(length - 2).unwrap_or_default(),
        };
        let found = mark[0] + first.start..mark[0] + last.end;
        let area = mark[1] + breaks(&text[mark[0]..found.start]);
        let areas = area..area + breaks(&text[found.clone()]) + 1;
        [found, areas]
    }

    /// Text of a section and the areas of its words.
    pub(crate) fn content(&self, section: usize) -> (&str, &[[u16; 4]]) {
        let this = self.sections[section];
        let (text, area) = match self.sections.get(section + 1) {
            Some(next) => (next.text as usize, next.area as usize),
            None => (self.text.len(), self.areas.len()),
        };
        (
            &self.text[this.text as usize..text],
            &self.areas[this.area as usize..area],
        )
    }
}

/// How often the text of a page goes on with the next word.
pub(crate) fn breaks(text: &str) -> usize {
    text.matches([' ', SOFT_HYPHEN]).count()
}

/// Writes the words of a page with a space after each, or a soft hyphen where one
/// is divided, and their areas. Returns the unit of the areas.
pub(crate) fn write_page(page: &Page, text: &mut String, areas: &mut Vec<[u16; 4]>) -> f32 {
    text.clear();
    areas.clear();
    let edges = page.words.iter().filter_map(|word| word.area);
    let largest = edges.flatten().filter(|edge| edge.is_finite());
    let largest = largest.fold(0.0, f32::max);
    // A power of two keeps whole numbers.
    let scale = match largest > 0.0 {
        true => (largest / f32::from(u16::MAX)).log2().ceil().exp2(),
        false => 1.0,
    };
    let has_areas = page.words.iter().any(|word| word.area.is_some());
    for word in &page.words {
        let area = word.area.map_or(NO_AREA, |[left, top, right, bottom]| {
            let [left, right] = [left.min(right), left.max(right)];
            [left, top, right, bottom].map(|edge| (edge / scale).round() as u16)
        });
        for piece in word.text.split_whitespace() {
            // Only the hyphens written here divide words.
            text.extend(piece.chars().filter(|&c| c != SOFT_HYPHEN));
            text.push(' ');
            if has_areas {
                areas.push(area);
            }
        }
        if word.is_divided && text.ends_with(' ') {
            text.pop();
            text.push(SOFT_HYPHEN);
        }
    }
    text.pop();
    scale
}
