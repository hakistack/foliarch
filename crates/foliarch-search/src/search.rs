//! Finds documents, puts the best first and shows where their words are.

use std::ops::Range;

use crate::filter::Filter;
use crate::index::{BOUNDARY, Index, NO_AREA, Place};
use crate::query::{MAX_WORDS, Part, Query};
use crate::vocabulary::{MAX_ERRORS, Match, Pattern};

/// Words that are this far apart are not near each other.
const FAR: u32 = 16;
/// Words among which a snippet should have as many of the query as possible.
const SNIPPET_WORDS: usize = 24;
/// Bytes of a snippet before the first word of the query, and in all.
const SNIPPET_BEFORE: usize = 60;
const SNIPPET: usize = 240;
/// Places on pages that a hit names.
const MAX_PLACES: usize = 100;

/// What a query found.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Results {
    /// Documents with at least one of the words.
    pub total: usize,
    /// Documents with all of them. They come first.
    pub complete: usize,
    /// The documents that were asked for, the best first.
    pub hits: Vec<Hit>,
}

/// A document that was found.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Hit {
    /// Its id.
    pub id: String,
    /// How many words and phrases of the query it has.
    pub found: usize,
    /// Errors in these words: 1 for characters that look alike, 2 for others.
    pub errors: usize,
    /// Text around the words, from the place where most of them are together.
    pub snippet: String,
    /// The words in the snippet, in bytes.
    pub highlights: Vec<Range<usize>>,
    /// Where the snippet is from.
    pub source: Source,
    /// The pages with the words, in order. They name up to 100 places: those on the
    /// page of the snippet, and then the first ones in the document.
    pub pages: Vec<PageHit>,
}

/// A part of a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The field with this name.
    Field(String),
    /// The page with this index, counted from zero.
    Page(usize),
}

/// Where the words of a query are on a page.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PageHit {
    /// Which page, counted from zero.
    pub page: usize,
    /// Left, top, right and bottom edges of the words that have an area. A word
    /// divided at the end of a line has two.
    pub areas: Vec<[f32; 4]>,
}

/// A word or phrase of the query in a document.
#[derive(Clone, Copy)]
struct Occurrence {
    /// Which part of the query.
    part: usize,
    errors: u8,
    section: usize,
    /// Its words in the list of all tokens.
    start: usize,
    end: usize,
}

impl Index {
    /// Finds documents. The best `limit` after the first `offset` are returned.
    ///
    /// The crate says what a query can ask for and which documents are best. Of a
    /// very long query, the first 1,000 characters and 16 words are read.
    pub fn search(&self, query: &str, limit: usize, offset: usize) -> Results {
        self.search_filtered(query, &Filter::default(), limit, offset)
    }

    /// The same among the documents that meet some conditions. The others do not count
    /// in the results either.
    pub fn search_filtered(
        &self,
        query: &str,
        filter: &Filter,
        limit: usize,
        offset: usize,
    ) -> Results {
        let Query { wanted, excluded } = Query::read(query);
        if wanted.is_empty() {
            return Results::default();
        }
        let matches: Vec<_> = wanted.iter().map(|part| self.matches(part)).collect();
        let mut board = Board::new(self.documents.len(), wanted.len());
        for &document in &self.removed {
            board.refuse(document as usize);
        }
        for part in &excluded {
            self.each(part, &self.matches(part), |document, _, _| {
                board.refuse(document as usize);
            });
        }
        // Each part is a round. Phrases come first, as documents must have them.
        let mut round = 0;
        let parts = || wanted.iter().zip(&matches);
        for (part, matches) in parts().filter(|(part, _)| part.is_phrase) {
            self.each(part, matches, |document, price, weight| {
                board.add(document as usize, [round, round + 1], price, weight);
            });
            round += 1;
            for document in 0..self.documents.len() {
                if board.cells[document].round < round {
                    board.refuse(document);
                }
            }
        }
        for (part, matches) in parts().filter(|(part, _)| !part.is_phrase) {
            self.each(part, matches, |document, price, weight| {
                board.add(document as usize, [0, round + 1], price, weight);
            });
            round += 1;
        }

        if *filter != Filter::default() {
            // Last, because most documents have none of the words.
            let meets = self.meets(filter);
            for document in 0..self.documents.len() {
                if board.scores[document] > 0 && !meets(document) {
                    board.refuse(document);
                }
            }
        }

        let counts = board.counts();
        let total = counts[1..].iter().sum();
        let all_but_one = usize::from(board.found) * (wanted.len() - 1);
        // Documents with the same score are ranked by where the words are in them.
        // That is only done for those that can be among the wanted ones.
        let finder = Finder::new(self, &wanted, &matches);
        let end = offset.saturating_add(limit).min(total);
        let mut better = 0;
        let mut hits = Vec::new();
        for (score, &count) in counts.iter().enumerate().skip(1).rev() {
            if better >= end {
                break;
            }
            if count > 0 && better + count > offset {
                let same = board.with_score(score as u16, count);
                let ranked = finder.rank(&same, &board.cells, end - better);
                let ranked = ranked.into_iter().skip(offset.saturating_sub(better));
                hits.extend(ranked.map(|document| finder.hit(document)));
            }
            better += count;
        }
        Results {
            total,
            complete: counts[all_but_one + 1..].iter().sum(),
            hits,
        }
    }

    /// Words of the vocabulary for each word of a part.
    pub(crate) fn matches(&self, part: &Part) -> Vec<Vec<Match>> {
        let words = part.words.iter().map(|word| {
            let pattern = Pattern::new(word.letters.clone(), word.is_prefix, !part.is_phrase);
            let mut found = Vec::new();
            self.vocabulary.find(&pattern, &mut found);
            found
        });
        words.collect()
    }

    pub(crate) fn source(&self, place: Place) -> Source {
        match place {
            Place::Field(field) => Source::Field(self.fields[usize::from(field)].to_string()),
            Place::Page(page) => Source::Page(page as usize),
        }
    }

    /// Calls a function with each document that has a part of a query, the price of
    /// the word there and the weight of its field. A document can come more than
    /// once with different words.
    fn each(&self, part: &Part, matches: &[Vec<Match>], mut call: impl FnMut(u32, Price, u8)) {
        if let ([word], [matches]) = (&*part.words, matches) {
            let exact = self.vocabulary.number(&word.lower);
            for found in matches {
                let price = Price::new(found, exact);
                for posting in self.postings[found.number as usize].iter() {
                    call(posting.document(), price, posting.weight());
                }
            }
            return;
        }
        let postings = |found: &Match| &self.postings[found.number as usize];
        let count = |word: &&Vec<Match>| word.iter().map(|m| postings(m).len()).sum::<usize>();
        let Some(rarest) = matches.iter().min_by_key(count) else {
            return;
        };
        let documents = rarest.iter().flat_map(|found| postings(found).iter());
        let mut documents: Vec<_> = documents.collect();
        if rarest.len() > 1 {
            // The lowest weight of a document comes first.
            documents.sort_unstable();
            documents.dedup_by_key(|posting| posting.document());
        }
        let phrase = Phrase::new(self, part, matches);
        for posting in documents {
            let document = posting.document();
            let found = phrase.find(self.tokens_of(document).1, posting.weight());
            if let Some((price, weight)) = found {
                call(document, price, weight);
            }
        }
    }
}

/// Finds a phrase quickly.
struct Phrase<'a> {
    /// Numbers of each word with their price, in order.
    words: Vec<Vec<(u32, Price)>>,
    /// The word with the fewest numbers, and its place in the phrase.
    key: (usize, &'a [Match]),
}

impl<'a> Phrase<'a> {
    fn new(index: &Index, part: &Part, matches: &'a [Vec<Match>]) -> Self {
        let words = part.words.iter().zip(matches).map(|(word, matches)| {
            let exact = index.vocabulary.number(&word.lower);
            let numbers = matches.iter().map(|m| (m.number, Price::new(m, exact)));
            let mut numbers: Vec<_> = numbers.collect();
            numbers.sort_unstable();
            numbers
        });
        let key = matches.iter().enumerate().min_by_key(|word| word.1.len());
        Self {
            words: words.collect(),
            key: key.map_or((0, &[]), |(at, matches)| (at, matches)),
        }
    }

    /// The lowest price in a document and the lowest weight, which is not below
    /// `lightest`.
    fn find(&self, tokens: &[u32], lightest: u8) -> Option<(Price, u8)> {
        let mut best = None;
        for found in self.key.1 {
            let mut at = 0;
            // The weight here, and up to where the boundaries were read for it.
            let mut weight = 0;
            let mut read = 0;
            while let Some(next) = position(&tokens[at..], found.number) {
                at += next + 1;
                let Some(price) = (at - 1)
                    .checked_sub(self.key.0)
                    .and_then(|start| self.price(&tokens[start..]))
                else {
                    continue;
                };
                let boundary = tokens[read..at].iter().rfind(|&&token| token >= BOUNDARY);
                weight = boundary.map_or(weight, |boundary| (boundary - BOUNDARY) as u8);
                read = at;
                let (low, light) = best.unwrap_or((price, weight));
                best = Some((low.min(price), light.min(weight)));
                if best == Some((Price::EXACT, lightest)) {
                    return best;
                }
            }
        }
        best
    }

    /// The price of the phrase at the start of some tokens.
    fn price(&self, tokens: &[u32]) -> Option<Price> {
        let mut price = Price::EXACT;
        for (at, word) in self.words.iter().enumerate() {
            let token = tokens.get(at)?;
            let found = word.binary_search_by_key(token, |word| word.0).ok()?;
            price = price.max(word[found].1);
        }
        Some(price)
    }
}

/// The first place of a word.
fn position(tokens: &[u32], number: u32) -> Option<usize> {
    // The compiler compares many at once in blocks of a fixed length.
    let (blocks, _) = tokens.as_chunks::<16>();
    let is_in = |block: &[u32; 16]| {
        block
            .iter()
            .fold(false, |any, &token| any | (token == number))
    };
    let start = 16 * blocks.iter().take_while(|block| !is_in(block)).count();
    let found = tokens[start..].iter().position(|&token| token == number);
    found.map(|at| start + at)
}

/// What a word that is like the wanted one costs: errors times four, and 1 for
/// other accents or 2 for a longer word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Price(u8);

impl Price {
    const EXACT: Self = Self(0);

    /// `exact` is the number of the word that was wanted.
    fn new(found: &Match, exact: Option<u32>) -> Self {
        let looseness = match found {
            Match {
                is_longer: true, ..
            } => 2,
            Match { errors: 0, .. } if Some(found.number) != exact => 1,
            _ => 0,
        };
        Self(found.errors * 4 + looseness)
    }

    fn errors(self) -> u8 {
        self.0 / 4
    }
}

/// What is known of all documents while the parts of a query are looked for.
struct Board {
    /// Higher is better, and zero is no hit. One more part outweighs all errors, and
    /// one error all differences in accents.
    scores: Vec<u16>,
    cells: Vec<Cell>,
    /// What a part without errors adds to a score, and what each error takes away.
    found: u16,
    error: u16,
}

/// What else is known of a document.
#[derive(Clone, Copy, Default)]
struct Cell {
    /// Sum of the weights of the parts.
    weights: u16,
    /// The last part that was found, counted from one.
    round: u8,
    /// Its lowest price, and the weight there.
    price: u8,
    weight: u8,
}

impl Board {
    fn new(documents: usize, parts: usize) -> Self {
        let error = 2 * parts + 1;
        Self {
            scores: vec![0; documents],
            cells: vec![Cell::default(); documents],
            found: ((MAX_ERRORS * parts + 1) * error) as u16,
            error: error as u16,
        }
    }

    /// What a part adds to a score.
    fn gain(&self, price: Price) -> u16 {
        self.found - u16::from(price.errors()) * self.error - u16::from(price.0 % 4)
    }

    /// Makes a document no hit, whatever else it has.
    fn refuse(&mut self, document: usize) {
        self.scores[document] = 0;
        self.cells[document].round = u8::MAX;
    }

    /// Adds a word if the last part was between the first round and this one.
    #[inline]
    fn add(&mut self, document: usize, [first, round]: [u8; 2], price: Price, weight: u8) {
        let gain = self.gain(price);
        let cell = &mut self.cells[document];
        if cell.round < round && cell.round >= first {
            self.scores[document] += gain;
            cell.weights += u16::from(weight);
            cell.round = round;
            cell.price = price.0;
            cell.weight = weight;
        } else if cell.round == round {
            let before = Price(cell.price);
            if price.errors() < before.errors()
                || price.errors() == before.errors() && weight < cell.weight
            {
                cell.weights = cell.weights - u16::from(cell.weight) + u16::from(weight);
                cell.weight = weight;
            }
            if price < before {
                cell.price = price.0;
                self.scores[document] += gain - self.gain(before);
            }
        }
    }

    /// How many documents have each score.
    fn counts(&self) -> Vec<usize> {
        let parts = self.error / 2;
        // Neighbours have counters of their own, because adding to the same one
        // again and again makes the processor wait.
        let mut counts = vec![[0_u32; 4]; usize::from(self.found * parts) + 1];
        for scores in self.scores.chunks(4) {
            for (at, &score) in scores.iter().enumerate() {
                counts[usize::from(score)][at] += 1;
            }
        }
        counts
            .iter()
            .map(|n| n.iter().sum::<u32>() as usize)
            .collect()
    }

    /// The documents with a score, the newest first.
    fn with_score(&self, score: u16, count: usize) -> Vec<u32> {
        let mut found = vec![0; count + 1];
        let mut at = 0;
        for (block, scores) in self.scores.chunks(32).enumerate().rev() {
            // The compiler compares many at once here.
            if !scores
                .iter()
                .fold(false, |any, &other| any | (other == score))
            {
                continue;
            }
            for (index, &other) in scores.iter().enumerate().rev() {
                // Without a branch, which the processor could not foresee.
                found[at] = (32 * block + index) as u32;
                at += usize::from(other == score);
            }
        }
        found.truncate(count);
        found
    }
}

/// Finds the words of a query in single documents.
pub(crate) struct Finder<'a> {
    index: &'a Index,
    /// For 64 words of the vocabulary each: which were found, and how many before
    /// them. That is the place in `found`.
    bits: Vec<(u64, u32)>,
    found: Vec<Found>,
    /// Bits of the words of the query that start and end a part.
    starts: u16,
    ends: u16,
    /// Which part a word belongs to, and how many words the part has.
    parts: Vec<(usize, usize)>,
    /// How many parts there are.
    count: usize,
}

/// What a word of the vocabulary stands for in a query.
#[derive(Clone, Copy, Default)]
struct Found {
    /// Bits of the words of the query.
    words: u16,
    /// Price of the errors, four bits for each.
    errors: u64,
}

impl<'a> Finder<'a> {
    pub(crate) fn new(index: &'a Index, parts: &[Part], matches: &[Vec<Vec<Match>>]) -> Self {
        let mut finder = Self {
            index,
            bits: vec![(0, 0); index.vocabulary.len() / 64 + 1],
            found: Vec::new(),
            starts: 0,
            ends: 0,
            parts: Vec::with_capacity(MAX_WORDS),
            count: parts.len(),
        };
        for found in matches.iter().flatten().flatten() {
            finder.bits[found.number as usize / 64].0 |= 1 << (found.number % 64);
        }
        let mut before = 0;
        for (bits, count) in &mut finder.bits {
            *count = before;
            before += bits.count_ones();
        }
        finder.found = vec![Found::default(); before as usize];
        for (number, (part, matches)) in parts.iter().zip(matches).enumerate() {
            finder.starts |= 1 << finder.parts.len();
            for matches in matches {
                let bit = finder.parts.len();
                finder.parts.push((number, part.words.len()));
                for found in matches {
                    if let Some(place) = finder.place(found.number) {
                        let own = &mut finder.found[place];
                        own.words |= 1 << bit;
                        own.errors |= u64::from(found.errors) << (4 * bit);
                    }
                }
            }
            finder.ends |= 1 << (finder.parts.len() - 1);
        }
        finder
    }

    /// Where a word of the vocabulary is in `found`.
    #[inline]
    fn place(&self, number: u32) -> Option<usize> {
        let (bits, before) = self.bits[number as usize / 64];
        let bit = 1_u64 << (number % 64);
        (bits & bit != 0).then(|| (before + (bits & (bit - 1)).count_ones()) as usize)
    }

    /// Bits of the words of the query that a token stands for, and four bits for the
    /// errors of each.
    #[inline]
    pub(crate) fn look_up(&self, token: u32) -> (u16, u64) {
        let place = self.place(token);
        place.map_or((0, 0), |place| {
            (self.found[place].words, self.found[place].errors)
        })
    }

    /// Adds the words of the query in some tokens to `all`, with the fewest errors.
    pub(crate) fn collect(&self, tokens: &[u32], all: &mut (u16, u64)) {
        for &token in tokens {
            let (mut words, errors) = self.look_up(token);
            while words != 0 {
                let word = words.trailing_zeros();
                words &= words - 1;
                let (own, before) = (errors >> (4 * word) & 15, all.1 >> (4 * word) & 15);
                if all.0 >> word & 1 == 0 || own < before {
                    all.0 |= 1 << word;
                    all.1 = all.1 & !(15 << (4 * word)) | own << (4 * word);
                }
            }
        }
    }

    /// Finds all words and phrases of the query in a document, in the order of
    /// their ends.
    fn find(&self, document: u32, out: &mut Vec<Occurrence>) {
        out.clear();
        let (first, tokens) = self.index.tokens_of(document);
        let mut section = self.index.sections_of(document).start;
        // Bits of the words up to which a part was found just before.
        let mut open = 0_u16;
        for (at, &token) in tokens.iter().enumerate() {
            if token >= BOUNDARY {
                section += usize::from(at > 0);
                open = 0;
                continue;
            }
            let Some(place) = self.place(token) else {
                open = 0;
                continue;
            };
            let found = self.found[place];
            open = (open << 1 | self.starts) & found.words;
            let mut ends = open & self.ends;
            while ends != 0 {
                let bit = ends.trailing_zeros() as usize;
                ends &= ends - 1;
                let (part, length) = self.parts[bit];
                out.push(Occurrence {
                    part,
                    errors: (found.errors >> (4 * bit)) as u8 & 15,
                    section,
                    start: first + at + 1 - length,
                    end: first + at + 1,
                });
            }
        }
    }

    /// Keeps only the occurrences with the fewest errors of each part, and
    /// returns these errors.
    fn keep_best(&self, found: &mut Vec<Occurrence>) -> [Option<u8>; MAX_WORDS] {
        let mut best = [None; MAX_WORDS];
        for place in &*found {
            let best = &mut best[place.part];
            *best = Some(best.map_or(place.errors, |errors: u8| errors.min(place.errors)));
        }
        found.retain(|place| best[place.part] == Some(place.errors));
        best
    }

    /// Puts documents with the same score in order and returns the best. Those that
    /// come first in the list are before others that are as good.
    fn rank(&self, documents: &[u32], cells: &[Cell], count: usize) -> Vec<u32> {
        let mut ranked = Vec::new();
        let mut found = Vec::new();
        let mut left = count;
        let weights = || {
            documents
                .iter()
                .map(|&document| cells[document as usize].weights)
        };
        let mut weight = weights().min();
        while let Some(this) = weight.filter(|_| left > 0) {
            for (order, &document) in documents.iter().enumerate() {
                if cells[document as usize].weights != this {
                    continue;
                }
                let gaps = match self.count {
                    1 => 0,
                    _ => {
                        self.find(document, &mut found);
                        self.gaps(&mut found)
                    }
                };
                ranked.push((gaps, this, order));
                if gaps == 0 {
                    // Nothing that follows is better.
                    left -= 1;
                    if left == 0 {
                        break;
                    }
                }
            }
            weight = weights().filter(|&weight| weight > this).min();
        }
        if ranked.len() > count {
            ranked.select_nth_unstable(count);
            ranked.truncate(count);
        }
        ranked.sort_unstable();
        let ranked = ranked.into_iter();
        ranked.map(|(_, _, order)| documents[order]).collect()
    }

    /// How far the parts of the query are from each other. Zero is best.
    fn gaps(&self, found: &mut Vec<Occurrence>) -> u32 {
        let best = self.keep_best(found);
        let parts = || (0..self.count).filter(|&part| best[part].is_some());
        let mut before = [None; MAX_WORDS];
        let mut after = [None; MAX_WORDS];
        for (part, next) in parts().zip(parts().skip(1)) {
            before[next] = Some(part);
            after[part] = Some(next);
        }
        // The section and the end of the last occurrence of each part.
        let mut last: [Option<(usize, usize)>; MAX_WORDS] = [None; MAX_WORDS];
        // How near each part has come to the next one that was found.
        let mut gaps = [FAR; MAX_WORDS];
        for places in found.chunk_by(|a, b| a.end == b.end) {
            for place in places {
                // Words between this place and the last one of another part.
                let gap = |other: usize| match last[other] {
                    Some((section, end)) if section == place.section && end <= place.start => {
                        (place.start - end).min(FAR as usize) as u32
                    }
                    _ => FAR,
                };
                if let Some(before) = before[place.part] {
                    gaps[before] = gaps[before].min(gap(before));
                }
                if let Some(after) = after[place.part] {
                    // The other way round is a little worse.
                    gaps[place.part] = gaps[place.part].min(gap(after) + 1);
                }
            }
            for place in places {
                last[place.part] = Some((place.section, place.end));
            }
        }
        parts()
            .zip(parts().skip(1))
            .map(|(part, _)| gaps[part])
            .sum()
    }

    /// Describes a document that was found.
    fn hit(&self, document: u32) -> Hit {
        let mut found = Vec::new();
        self.find(document, &mut found);
        let best = self.keep_best(&mut found);

        // The place from which most parts follow.
        let mut focus = (0, 0);
        for (index, place) in found.iter().enumerate() {
            let near = found[index..].iter().take_while(|other| {
                other.section == place.section && other.end <= place.start + SNIPPET_WORDS
            });
            let parts = near.fold(0_u16, |parts, place| parts | 1 << place.part);
            focus = focus.max((parts.count_ones(), usize::MAX - index));
            if focus.0 as usize == self.count {
                break;
            }
        }
        let focus = found[usize::MAX - focus.1];
        let locate = |place: &Occurrence| {
            let tokens = place.start..place.end;
            self.index.locate(place.section, &tokens)
        };
        let (text, _) = self.index.content(focus.section);
        let shown = snippet(text, &locate(&focus)[0]);
        let mut highlights: Vec<Range<usize>> = Vec::new();
        // Words before the snippet or after it need not be located.
        let near = found.iter().filter(|place| {
            place.section == focus.section
                && place.end + SNIPPET_BEFORE > focus.start
                && place.start < focus.start + SNIPPET
        });
        for place in near {
            let [range, _] = locate(place);
            let start = range.start.max(shown.start) - shown.start;
            let end = range.end.min(shown.end).saturating_sub(shown.start);
            if start < end {
                highlights.push(start..end);
            }
        }
        highlights.sort_unstable_by_key(|range| range.start);
        highlights.dedup_by(|next, last| {
            let is_joined = next.start < last.end;
            if is_joined {
                last.end = last.end.max(next.end);
            }
            is_joined
        });

        // The places on the page of the snippet come first when there are too many.
        found.retain(|place| matches!(self.index.sections[place.section].place, Place::Page(_)));
        found.sort_by_key(|place| place.section != focus.section);
        found.truncate(MAX_PLACES);
        found.sort_by_key(|place| place.section);
        let pages = found.chunk_by(|a, b| a.section == b.section);
        let pages = pages.filter_map(|places| {
            let section = self.index.sections[places[0].section];
            let Place::Page(page) = section.place else {
                return None;
            };
            let (_, areas) = self.index.content(places[0].section);
            let mut words = Vec::new();
            if !areas.is_empty() {
                words.extend(places.iter().flat_map(|place| locate(place)[1].clone()));
                words.sort_unstable();
                words.dedup();
            }
            let areas = words.into_iter().filter_map(|word| areas.get(word));
            let areas = areas.filter(|&&area| area != NO_AREA);
            Some(PageHit {
                page: page as usize,
                areas: areas
                    .map(|area| area.map(|edge| f32::from(edge) * section.scale))
                    .collect(),
            })
        });
        let errors = best.iter().flatten().map(|&errors| usize::from(errors));
        Hit {
            id: self.index.documents[document as usize].id.to_string(),
            found: best.iter().flatten().count(),
            errors: errors.sum(),
            source: self.index.source(self.index.sections[focus.section].place),
            snippet: text[shown].to_owned(),
            highlights,
            pages: pages.collect(),
        }
    }
}

/// The part of a text that is shown for a word in it. It starts and ends at white
/// space if there is some.
fn snippet(text: &str, word: &Range<usize>) -> Range<usize> {
    let mut start = text.floor_char_boundary(word.start.saturating_sub(SNIPPET_BEFORE));
    if start > 0 {
        let space = text[start..word.start].find(char::is_whitespace);
        start = space.map_or(word.start, |space| start + space);
        start += text[start..].len() - text[start..].trim_start().len();
    }
    let mut end = text.floor_char_boundary(start + SNIPPET);
    if end < text.len()
        && let Some(rest) = text.get(word.end..end)
    {
        end = rest
            .rfind(char::is_whitespace)
            .map_or(end, |space| word.end + space);
    }
    start..end
}
