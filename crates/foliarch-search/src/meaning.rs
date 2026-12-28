//! Finds passages by what they are about.
//!
//! A network turns passages and questions into vectors, and those that belong together
//! point in similar directions. This crate does not know the network. It divides
//! documents into passages, keeps their vectors and compares all of them with that of a
//! question. That is quick enough for some hundred thousand passages.

use std::cmp::Ordering;
use std::ops::Range;

use foliarch_core::{Error, Result};

use crate::document::Document;
use crate::filter::Filter;
use crate::index::{Index, NO_AREA, Place, breaks, write_page};
use crate::query::{MAX_WORDS, Query};
use crate::search::{Finder, Source};
use crate::text::{SOFT_HYPHEN, words};

/// Fields and pages with fewer words, such as the number of a page, are about nothing.
const MIN_TEXT: usize = 5;
/// Words of a passage from which on it ends with a sentence, and at which it ends.
const SHORT: usize = 80;
const LONG: usize = 160;
/// How much it counts that a passage has the words of the question, when the
/// directions count 1.
const WORDS_SHARE: f32 = 0.07;

/// A passage that may answer a question.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Answer {
    /// Id of its document.
    pub id: String,
    /// How well it fits. Scores are only good for comparing the answers to one question:
    /// even the best passage may have nothing to do with it.
    pub score: f32,
    /// Where it is.
    pub source: Source,
    /// The passage.
    pub text: String,
    /// The rarer words of the question in the text, in bytes.
    pub highlights: Vec<Range<usize>>,
    /// Left, top, right and bottom edges of its lines, if it is on a page whose words
    /// have areas.
    pub areas: Vec<[f32; 4]>,
}

/// The passages of all documents.
#[derive(Default)]
pub(crate) struct Meaning {
    /// Name of the model that made the vectors.
    pub model: Box<str>,
    /// Numbers of a vector. Zero if there are none.
    pub dimensions: usize,
    pub passages: Vec<Passage>,
    /// Vectors of all passages, scaled so that the largest number of each is 127.
    pub vectors: Vec<i8>,
}

#[derive(Clone, Copy)]
pub(crate) struct Passage {
    pub section: u32,
    /// Where it starts in the text of the section. It ends where the next one starts.
    pub text: u32,
    /// Its first word in the list of all tokens.
    pub token: u32,
    /// Makes the length of the vector 1.
    factor: f32,
}

impl Document<'_> {
    /// The parts of the text for which an index with vectors needs one each, in the
    /// order of [`Self::vectors`]. They have about 100 words. Fields and pages with
    /// fewer than 5 words have none.
    pub fn passages(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut add = |text: &str| {
            let starts = divide(text);
            let ends = starts.iter().skip(1).copied().chain([text.len()]);
            let parts = starts.iter().zip(ends).map(|(&start, end)| {
                let text = text[start..end].trim_end();
                text.replace(SOFT_HYPHEN, "")
            });
            out.extend(parts);
        };
        for (_, text) in &self.fields {
            add(text);
        }
        let (mut text, mut areas) = (String::new(), Vec::new());
        for page in &self.pages {
            write_page(page, &mut text, &mut areas);
            add(&text);
        }
        out
    }
}

/// Where the passages of a text start.
pub(crate) fn divide(text: &str) -> Vec<usize> {
    let mut left = text.split_whitespace().count();
    let mut starts = Vec::new();
    if left < MIN_TEXT {
        return starts;
    }
    let mut count = 0;
    let mut end = 0;
    let mut is_ended = true;
    for word in text.split_whitespace() {
        // `split_whitespace` gives parts of the text itself.
        let start = end + text[end..].find(word).unwrap_or_default();
        is_ended |= text[end..start].contains('\n');
        let is_enough = count >= SHORT && is_ended || count >= LONG;
        if starts.is_empty() || is_enough && left >= SHORT / 2 {
            starts.push(start);
            count = 0;
        }
        count += 1;
        left -= 1;
        end = start + word.len();
        let word = word.trim_end_matches(['"', '\'', '”', '’', '»', ')', ']']);
        is_ended = word.ends_with(['.', '!', '?', '…', ':', ';']);
    }
    starts
}

impl Meaning {
    /// Fails if there is not one vector of the right length for each of the passages.
    /// None at all is right, too.
    pub fn check(&self, document: &Document, passages: usize) -> Result<()> {
        let vectors = &document.vectors;
        let problem = if vectors.is_empty() {
            return Ok(());
        } else if self.dimensions == 0 {
            "the index is not for vectors".to_owned()
        } else if vectors.len() != passages {
            format!("{} vectors for {passages} passages", vectors.len())
        } else if vectors.iter().any(|v| v.len() != self.dimensions) {
            format!("not all vectors have {} numbers", self.dimensions)
        } else {
            return Ok(());
        };
        Err(Error::invalid(document.id, problem))
    }

    /// Bytes of the vector of a passage.
    pub fn vector(&self, passage: usize) -> &[i8] {
        &self.vectors[passage * self.dimensions..][..self.dimensions]
    }
}

/// Numbers from -127 to 127 in the same direction.
pub(crate) fn scaled(vector: &[f32]) -> impl Iterator<Item = i8> {
    let largest = vector
        .iter()
        .fold(0.0_f32, |most, value| most.max(value.abs()));
    let factor = 127.0 / largest.max(f32::MIN_POSITIVE);
    vector
        .iter()
        .map(move |value| (value * factor).round() as i8)
}

fn product(a: &[i8], b: &[i8]) -> f32 {
    let products = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| i32::from(i16::from(a) * i16::from(b)));
    products.sum::<i32>() as f32
}

fn factor(vector: &[i8]) -> f32 {
    product(vector, vector).max(1.0).sqrt().recip()
}

/// What a passage has of the words of a question.
#[derive(Clone, Copy)]
struct Look {
    document: u32,
    passage: u32,
    /// Bits of the words, and four bits for the errors of each.
    words: u16,
    errors: u64,
}

impl Index {
    /// An empty index that can also answer questions. The vectors of its documents and
    /// questions have to be from the same model, whose name it keeps.
    ///
    /// # Panics
    ///
    /// With more than 7 fields.
    pub fn with_vectors(fields: &[&str], model: &str, dimensions: usize) -> Self {
        let mut index = Self::new(fields);
        index.meaning.model = model.into();
        index.meaning.dimensions = dimensions;
        index
    }

    /// The model for the vectors, if the index can have some.
    pub fn model(&self) -> Option<&str> {
        (self.meaning.dimensions > 0).then_some(&*self.meaning.model)
    }

    /// Adds passages of the last section, by where they start and with their vectors.
    pub(crate) fn push_passages(&mut self, starts: &[usize], vectors: impl Iterator<Item = i8>) {
        let Some(number) = self.sections.len().checked_sub(1) else {
            return;
        };
        let first = self.meaning.passages.len();
        self.meaning.vectors.extend(vectors);
        let (text, _) = self.content(number);
        let mut words = words(text).peekable();
        let mut token = self.sections[number].token + 1;
        let mut passages = Vec::with_capacity(starts.len());
        for (index, &start) in starts.iter().enumerate() {
            while words.next_if(|word| word.start < start).is_some() {
                token += 1;
            }
            passages.push(Passage {
                section: number as u32,
                text: start as u32,
                token,
                factor: factor(self.meaning.vector(first + index)),
            });
        }
        drop(words);
        self.meaning.passages.append(&mut passages);
    }

    /// Finds the passages that fit a question best, one of each document. `vector` is
    /// that of the question, from the model of the index.
    ///
    /// Passages with the words of the question come before others that fit as well, above
    /// all if the words are rare. The first 16 words count for that, and they can have the
    /// same errors as in [`Self::search`]. Quotation marks and minus signs mean nothing.
    /// The best `limit` after the first `offset` are returned. Documents without vectors
    /// are not found.
    ///
    /// # Errors
    ///
    /// Fails when the vector has another length than those of the index.
    pub fn answers(
        &self,
        question: &str,
        vector: &[f32],
        filter: &Filter,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<Answer>> {
        if vector.len() != self.meaning.dimensions || vector.is_empty() {
            let message = format!(
                "the vector of the question has {} numbers and those of the index {}",
                vector.len(),
                self.meaning.dimensions
            );
            return Err(Error::invalid("question", message));
        }
        let parts = Query::words_of(question);
        let matches: Vec<_> = parts.iter().map(|part| self.matches(part)).collect();
        let finder = Finder::new(self, &parts, &matches);
        let meets = self.meets(filter);
        let mut is_removed = vec![false; self.documents.len()];
        for &document in &self.removed {
            is_removed[document as usize] = true;
        }

        let mut looks = Vec::new();
        let mut counts = [0_u32; MAX_WORDS];
        for (document, is_removed) in is_removed.into_iter().enumerate() {
            if is_removed || !meets(document) {
                continue;
            }
            for look in self.looks(document as u32, &finder) {
                for (word, count) in counts.iter_mut().enumerate() {
                    *count += u32::from(look.words >> word & 1);
                }
                looks.push(look);
            }
        }
        // Rare words count more, as in BM25.
        let all = looks.len() as f32;
        let weights = counts.map(|count| {
            let count = count as f32;
            (1.0 + (all - count + 0.5) / (count + 0.5)).ln()
        });
        let weights = &weights[..parts.len()];
        let sum: f32 = weights.iter().sum();

        let vector: Vec<i8> = scaled(vector).collect();
        let own_factor = factor(&vector);
        let score = |look: &Look| {
            let passage = look.passage as usize;
            let other = self.meaning.vector(passage);
            let factor = own_factor * self.meaning.passages[passage].factor;
            let has = weights.iter().enumerate().map(|(word, weight)| {
                let errors = (look.errors >> (4 * word) & 15) as f32;
                weight * f32::from(look.words >> word & 1) * (1.0 - errors / 8.0)
            });
            product(&vector, other) * factor + WORDS_SHARE * has.sum::<f32>() / sum.max(1e-9)
        };
        let documents = looks.chunk_by(|a, b| a.document == b.document);
        let best = documents.filter_map(|looks| {
            let scored = looks.iter().map(|look| (score(look), look));
            // The first one of those that are equal.
            scored.reduce(|best, next| if next.0 > best.0 { next } else { best })
        });
        let mut best: Vec<_> = best.collect();
        // Newer documents are before others that are as good.
        let order = |a: &(f32, &Look), b: &(f32, &Look)| -> Ordering {
            b.0.total_cmp(&a.0).then(b.1.document.cmp(&a.1.document))
        };
        let end = offset.saturating_add(limit);
        if best.len() > end {
            best.select_nth_unstable_by(end, order);
            best.truncate(end);
        }
        best.sort_unstable_by(order);
        let best = best.into_iter().skip(offset);
        Ok(best
            .map(|(score, look)| self.answer(score, look, &finder, weights))
            .collect())
    }

    /// What each passage of a document has of the words of a question.
    fn looks(&self, document: u32, finder: &Finder) -> impl Iterator<Item = Look> {
        let passages = self.passages_of(document);
        // Fields that are too short for a passage, such as names, belong to all.
        let fields = self.sections_of(document).filter(|&section| {
            matches!(self.sections[section].place, Place::Field(_))
                && self.passages_in(section).is_empty()
        });
        let mut common = (0, 0);
        for section in fields.filter(|_| !passages.is_empty()) {
            let start = self.sections[section].token as usize + 1;
            finder.collect(&self.tokens[start..self.section_end(section)], &mut common);
        }
        passages.map(move |passage| {
            let mut found = common;
            finder.collect(&self.tokens[self.tokens_of_passage(passage)], &mut found);
            Look {
                document,
                passage: passage as u32,
                words: found.0,
                errors: found.1,
            }
        })
    }

    /// Where the next passage of the same section starts.
    fn next_in_section(&self, passage: usize) -> Option<&Passage> {
        let next = self.meaning.passages.get(passage + 1);
        next.filter(|next| next.section == self.meaning.passages[passage].section)
    }

    fn tokens_of_passage(&self, passage: usize) -> Range<usize> {
        let this = &self.meaning.passages[passage];
        let end = match self.next_in_section(passage) {
            Some(next) => next.token as usize,
            None => self.section_end(this.section as usize),
        };
        this.token as usize..end
    }

    /// Text of a passage in that of its section.
    pub(crate) fn text_of_passage(&self, passage: usize) -> Range<usize> {
        let this = &self.meaning.passages[passage];
        let end = match self.next_in_section(passage) {
            Some(next) => next.text as usize,
            None => self.content(this.section as usize).0.len(),
        };
        this.text as usize..end
    }

    fn answer(&self, score: f32, look: &Look, finder: &Finder, weights: &[f32]) -> Answer {
        let passage = look.passage as usize;
        let range = self.text_of_passage(passage);
        let section = self.meaning.passages[passage].section as usize;
        let (all, areas) = self.content(section);
        let section = self.sections[section];
        let text = all[range.clone()].trim_end();

        let bits = |looked: u16| (0..weights.len()).filter(move |word| looked >> word & 1 == 1);
        let heaviest = bits(look.words)
            .map(|word| weights[word])
            .fold(0.0, f32::max);
        let tokens = &self.tokens[self.tokens_of_passage(passage)];
        let highlights = words(text).zip(tokens).filter(|(_, token)| {
            let (words, errors) = finder.look_up(**token);
            // Articles and the like say nothing.
            bits(words).any(|word| {
                let is_best = errors >> (4 * word) & 15 == look.errors >> (4 * word) & 15;
                is_best && weights[word] >= heaviest / 2.0
            })
        });
        let highlights = highlights.map(|(range, _)| range).collect();

        let mut lines: Vec<[f32; 4]> = Vec::new();
        if !areas.is_empty() {
            let first = breaks(&all[..range.start]);
            let own = &areas[first..first + breaks(text) + 1];
            for area in own.iter().filter(|&&area| area != NO_AREA) {
                let [left, top, right, bottom] = area.map(|edge| f32::from(edge) * section.scale);
                let middle = (top + bottom) / 2.0;
                match lines.last_mut() {
                    // Further right at the same height.
                    Some(line) if line[1] < middle && middle < line[3] && left >= line[0] => {
                        line[1] = line[1].min(top);
                        line[2] = line[2].max(right);
                        line[3] = line[3].max(bottom);
                    }
                    _ => lines.push([left, top, right, bottom]),
                }
            }
        }
        Answer {
            id: self.documents[look.document as usize].id.to_string(),
            score,
            source: self.source(section.place),
            text: text.to_owned(),
            highlights,
            areas: lines,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passages_end_with_a_sentence_if_there_is_one() {
        let lengths = |text: &str| -> Vec<usize> {
            let starts = divide(text);
            let ends = starts.iter().skip(1).copied().chain([text.len()]);
            let parts = starts
                .iter()
                .zip(ends)
                .map(|(&start, end)| &text[start..end]);
            parts.map(|part| part.split_whitespace().count()).collect()
        };
        let sentence = |words: usize| format!("{}fin. ", "uno ".repeat(words - 1));
        assert_eq!(lengths("Página 3 de 9"), [0; 0]);
        assert_eq!(lengths("  Un contrato de cinco palabras "), [5]);
        assert_eq!(lengths(&sentence(30).repeat(7)), [90, 120]);
        assert_eq!(lengths(&"uno ".repeat(400)), [160, 160, 80]);
        // Too little would be left.
        assert_eq!(lengths(&"uno ".repeat(199)), [199]);
        assert_eq!(
            lengths(&("uno ".repeat(100) + "\n" + &"dos ".repeat(50))),
            [100, 50]
        );
    }
}
