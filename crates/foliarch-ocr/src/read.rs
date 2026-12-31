//! Reads lines of text.

use std::ops::Range;

use foliarch_core::Error;
use foliarch_core::scan::{TextLine, TextWord};
use foliarch_net::math::largest;
use rayon::prelude::*;

use crate::detect::Region;
use crate::view::{Grid, View};
use crate::{Reader, Recognizer, failure};

/// Height of the lines that the network reads.
const HEIGHT: usize = 48;
/// Widest line; longer ones are squeezed.
const MAX_WIDTH: usize = 3200;
/// The next network reads a word again if one of its letters is less sure.
const SURE_LETTER: f32 = 0.9;
/// Words may be handwriting if a letter is less sure, and all are on average.
const SURE_PRINT: f32 = 0.97;
/// How much less sure the reader of handwriting may be than the others and still be right
/// more often.
const TRUST: f32 = 0.03;
/// Words on each side of a doubtful one that are read again with it.
const CONTEXT: usize = 1;
/// How likely a space must be between two letters. The network often prefers
/// "nothing" where words are close.
const SPACE: f32 = 0.3;
/// Widths are multiples of this.
const STEP: usize = 8;

/// A word with how sure its letters are.
#[derive(Clone, Debug)]
struct Word {
    text: String,
    /// Where it starts and ends in the line.
    span: [f32; 2],
    /// How sure the least sure letter is where it is surest.
    least: f32,
    /// Sum of how sure each letter is where it begins. Dirt, handwriting and lines that are
    /// upside down waver there, so this tells them from print.
    sum: f32,
    letters: usize,
    /// What another network read there, if one did.
    other: Option<Other>,
}

/// What another network made of a word.
#[derive(Clone, Copy, Debug)]
struct Other {
    is_same: bool,
    /// How sure its least sure letter is.
    least: f32,
}

impl Reader {
    pub(crate) fn recognize(
        &self,
        view: &View,
        regions: &[Region],
    ) -> Result<Vec<TextLine>, Error> {
        let lines = regions
            .par_iter()
            .map(|region| self.read_line(view, region));
        lines.collect()
    }

    /// Reads a line with the first network, and what is doubtful with the next.
    fn read_line(&self, view: &View, region: &Region) -> Result<TextLine, Error> {
        let mut words = Vec::new();
        for recognizer in &self.recognizers {
            for (range, part) in doubtful(&words, region.width, SURE_LETTER)
                .into_iter()
                .rev()
            {
                let read = recognizer.read_part(view, region, part)?;
                if words.is_empty() {
                    words = read;
                } else {
                    replace(&mut words, range, read);
                }
            }
        }
        // What is still doubtful may be handwriting.
        for (range, part) in doubtful(&words, region.width, SURE_PRINT).into_iter().rev() {
            let old = &words[range.clone()];
            if let Some(hand) = self.hand.as_ref().filter(|hand| hand.knows(old))
                && sureness(old) < SURE_PRINT
            {
                let read = hand.read_part(view, region, part)?;
                if is_better(&read, old) {
                    replace(&mut words, range, read);
                } else {
                    let old = &mut words[range];
                    old.iter_mut().for_each(|word| word.compare(&read));
                }
            }
        }
        let confidence = sureness(&words);
        let words = words.into_iter().map(|word| TextWord {
            confidence: word.chance(),
            text: word.text,
            span: word.span,
        });
        Ok(TextLine {
            words: words.collect(),
            confidence,
            ..region.line()
        })
    }
}

impl Word {
    /// How likely the word is right. Each number says how much something counts for it. They
    /// were fitted to 140 pages of print with known text, 40 of which look like poor photos.
    fn chance(&self) -> f32 {
        let odds = |chance: f32| {
            let chance = chance.clamp(1e-4, 1.0 - 1e-4);
            (chance / (1.0 - chance)).ln()
        };
        let mut sum = 1.795 + 0.594 * odds(self.least);
        if let Some(Other { is_same, least }) = self.other {
            sum += match is_same {
                true => -0.790 + 0.342 * odds(least),
                false => -1.632 - 0.025 * odds(least),
            };
        }
        if self.text.contains(|c: char| c.is_numeric()) {
            sum -= 0.992;
        }
        if self.text.chars().filter(|c| c.is_alphanumeric()).count() == 1 {
            sum -= 0.993;
        }
        1.0 / (1.0 + (-sum).exp())
    }

    /// Remembers what another network read in the same place.
    fn compare(&mut self, others: &[Word]) {
        let [from, to] = self.span;
        let is_here = |other: &&Word| {
            let shared = to.min(other.span[1]) - from.max(other.span[0]);
            shared > 0.5 * (to - from).min(other.span[1] - other.span[0])
        };
        let others: Vec<_> = others.iter().filter(is_here).collect();
        let least = others.iter().map(|other| other.least);
        self.other = Some(Other {
            is_same: others
                .iter()
                .map(|other| &other.text[..])
                .collect::<String>()
                == self.text,
            least: least.reduce(f32::min).unwrap_or(0.5),
        });
    }
}

/// Puts another reading of some words in their place.
fn replace(words: &mut Vec<Word>, range: Range<usize>, mut read: Vec<Word>) {
    let old = &words[range.clone()];
    read.iter_mut().for_each(|word| word.compare(old));
    words.splice(range, read);
}

/// How sure the letters of words are on average.
fn sureness(words: &[Word]) -> f32 {
    let sum: f32 = words.iter().map(|word| word.sum).sum();
    sum / letters(words).max(1) as f32
}

/// Whether the reading of the network for handwriting counts. Letters that it leaves out are
/// not sure at all.
fn is_better(read: &[Word], old: &[Word]) -> bool {
    let sum: f32 = read.iter().map(|word| word.sum).sum();
    sum / letters(read).max(letters(old)).max(1) as f32 > sureness(old) - TRUST
}

fn letters(words: &[Word]) -> usize {
    words.iter().map(|word| word.letters).sum()
}

/// Words with a letter that is less sure than `sure`, and the parts of the line where they are.
/// Neighbours come along, because words are easier to read together.
fn doubtful(words: &[Word], length: f32, sure: f32) -> Vec<(Range<usize>, [f32; 2])> {
    if words.is_empty() {
        return vec![(0..0, [0.0, length])];
    }
    let mut groups: Vec<Range<usize>> = Vec::new();
    for (index, _) in words
        .iter()
        .enumerate()
        .filter(|(_, word)| word.least < sure)
    {
        let (from, to) = (
            index.saturating_sub(CONTEXT),
            (index + 1 + CONTEXT).min(words.len()),
        );
        match groups.last_mut().filter(|group| group.end >= from) {
            Some(group) => group.end = to,
            None => groups.push(from..to),
        }
    }
    let gap = |index: usize| (words[index - 1].span[1] + words[index].span[0]) / 2.0;
    let part = |group: Range<usize>| {
        let from = if group.start == 0 {
            0.0
        } else {
            gap(group.start)
        };
        let to = if group.end == words.len() {
            length
        } else {
            gap(group.end)
        };
        (group, [from, to])
    };
    groups.into_iter().map(part).collect()
}

impl Recognizer {
    /// Whether it knows most letters of some words.
    fn knows(&self, words: &[Word]) -> bool {
        let mut buffer = [0; 4];
        let characters = words.iter().flat_map(|word| word.text.chars());
        let known = characters.filter(|letter| {
            let letter = letter.encode_utf8(&mut buffer);
            self.characters.iter().any(|known| known == letter)
        });
        2 * known.count() >= letters(words)
    }

    /// Reads what lies between two distances from the start of a line.
    fn read_part(
        &self,
        view: &View,
        line: &Region,
        [from, to]: [f32; 2],
    ) -> Result<Vec<Word>, Error> {
        let mut words = self.read(view, &line.part(from, to))?;
        for word in &mut words {
            word.span = word.span.map(|v| v + from);
        }
        Ok(words)
    }

    /// Reads the words of a line.
    fn read(&self, view: &View, region: &Region) -> Result<Vec<Word>, Error> {
        let width = (HEIGHT as f32 * region.width / region.height).ceil() as usize;
        let width = width.next_multiple_of(STEP).clamp(HEIGHT, MAX_WIDTH);
        let pixels = view.sample(&grid(region, width));
        // The network expects blue, green and red.
        let input = pixels
            .iter()
            .flat_map(|[r, g, b]| [*b, *g, *r].map(|v| v / 127.5 - 1.0));
        let output = self.network.run(input.collect(), [1, HEIGHT, width, 3]);
        let output = output.map_err(failure)?;
        let &[1, steps, classes] = &output.shape[..] else {
            return Err(failure("the reader has no table as its result"));
        };
        if classes != self.characters.len() + 1 {
            return Err(failure(format!(
                "the reader knows {classes} characters, but its list has {}",
                self.characters.len()
            )));
        }
        // Pixels of the picture in one step.
        let step = region.width / steps as f32;
        Ok(decode(&self.characters, &output.data, step))
    }
}

/// A character on a line.
struct Letter<'a> {
    text: &'a str,
    span: [f32; 2],
    /// How sure the network is where the letter begins, and where it is surest.
    first: f32,
    chance: f32,
    starts_word: bool,
}

/// Takes the most likely character of every step. The same one twice is one
/// character, unless the network says "nothing" in between.
fn decode(characters: &[String], rows: &[f32], step: f32) -> Vec<Word> {
    let classes = characters.len() + 1;
    let mut letters: Vec<Letter> = Vec::new();
    let mut before = 0;
    let blank = classes - 1;
    let mut blank_chance: f32 = 0.0;
    let mut is_open = false;
    for (at, row) in rows.chunks_exact(classes).enumerate() {
        let (class, chance) = largest(row);
        let span = [at as f32 * step, (at + 1) as f32 * step];
        blank_chance = blank_chance.max(row[blank]);
        if class == before {
            if class > 0
                && is_open
                && let Some(letter) = letters.last_mut()
            {
                letter.span[1] = span[1];
                letter.chance = letter.chance.max(chance);
            }
            continue;
        }
        before = class;
        let Some(character) = class.checked_sub(1).and_then(|i| characters.get(i)) else {
            continue;
        };
        if character.trim().is_empty() {
            is_open = false;
            continue;
        }
        letters.push(Letter {
            text: character,
            span,
            first: chance,
            chance,
            starts_word: !is_open || blank_chance >= SPACE,
        });
        blank_chance = 0.0;
        is_open = true;
    }

    let mut words: Vec<Word> = Vec::new();
    for letter in letters {
        match words.last_mut().filter(|_| !letter.starts_word) {
            Some(word) => {
                word.text += letter.text;
                word.span[1] = letter.span[1];
                word.least = word.least.min(letter.chance);
                word.sum += letter.first;
                word.letters += 1;
            }
            None => words.push(Word {
                text: letter.text.to_owned(),
                span: letter.span,
                least: letter.chance,
                sum: letter.first,
                letters: 1,
                other: None,
            }),
        }
    }
    words
}

fn grid(region: &Region, columns: usize) -> Grid {
    let (sin, cos) = region.angle.sin_cos();
    let (width, height) = (region.width, region.height);
    let [x, y] = region.center;
    let (across, along) = (width / columns as f32, height / HEIGHT as f32);
    Grid {
        origin: [
            x - cos * width / 2.0 + sin * height / 2.0,
            y - sin * width / 2.0 - cos * height / 2.0,
        ],
        right: [cos * across, sin * across],
        down: [-sin * along, cos * along],
        size: [columns, HEIGHT],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTERS: [&str; 4] = ["a", "b", "ñ", " "];

    /// The words for likely classes, from 0 for nothing to 4 for a space, with
    /// the likelihood of a space at each step.
    fn read(steps: &[(usize, f32)]) -> Vec<Word> {
        let mut rows = Vec::new();
        for (class, space) in steps {
            let mut row = [0.0, 0.0, 0.0, 0.0, *space];
            row[*class] = 0.95;
            rows.extend(row);
        }
        decode(&LETTERS.map(String::from), &rows, 10.0)
    }

    fn texts(words: &[Word]) -> Vec<&str> {
        words.iter().map(|word| word.text.as_str()).collect()
    }

    #[test]
    fn letters_count_twice_only_with_nothing_between_them() {
        let line = read(&[(1, 0.0), (1, 0.0), (0, 0.0), (1, 0.0), (3, 0.0)]);
        assert_eq!(texts(&line), ["aañ"]);
        assert_eq!(line[0].span, [0.0, 50.0]);
    }

    #[test]
    fn a_likely_space_divides_words_even_if_nothing_is_likelier() {
        let near = read(&[(1, 0.0), (0, 0.1), (2, 0.0)]);
        assert_eq!(texts(&near), ["ab"]);
        let apart = read(&[(1, 0.0), (0, 0.4), (2, 0.0), (4, 0.95), (3, 0.0)]);
        assert_eq!(texts(&apart), ["a", "b", "ñ"]);
        assert_eq!(apart[1].span, [20.0, 30.0]);
    }

    #[test]
    fn only_doubtful_words_and_their_neighbours_are_read_again() {
        let word = |(index, least): (usize, &f32)| Word {
            text: "a".into(),
            span: [index as f32 * 10.0 + 2.0, index as f32 * 10.0 + 8.0],
            least: *least,
            sum: *least,
            letters: 1,
            other: None,
        };
        let words = |sure: &[f32]| sure.iter().enumerate().map(word).collect::<Vec<_>>();
        assert_eq!(doubtful(&[], 50.0, 0.9), [(0..0, [0.0, 50.0])]);
        assert_eq!(doubtful(&words(&[0.9, 0.9]), 20.0, 0.9), []);
        let found = doubtful(&words(&[0.5, 0.9, 0.9, 0.9, 0.9, 0.7, 0.9, 0.9]), 81.0, 0.9);
        assert_eq!(found, [(0..2, [0.0, 20.0]), (4..7, [40.0, 70.0])]);
        let found = doubtful(&words(&[0.9, 0.9, 0.5, 0.9, 0.6]), 51.0, 0.9);
        assert_eq!(found, [(1..5, [10.0, 51.0])]);
    }

    #[test]
    fn a_reading_of_handwriting_wins_if_it_is_about_as_sure_and_leaves_nothing_out() {
        let word = |text: &str, sure: f32| Word {
            text: text.into(),
            span: [0.0, 1.0],
            least: sure,
            sum: sure * text.len() as f32,
            letters: text.len(),
            other: None,
        };
        let old = [word("al", 0.9), word("1", 0.6)];
        assert!(is_better(&[word("al", 0.95), word("7", 0.7)], &old));
        assert!(is_better(&[word("al", 0.9), word("7", 0.55)], &old));
        assert!(!is_better(&[word("al", 0.9), word("7", 0.4)], &old));
        assert!(!is_better(&[word("al", 0.99)], &old));
        assert!(!is_better(&[word("aal", 0.7), word("11", 0.8)], &old));
        assert!(is_better(&[word("x", 0.1)], &[]));
        assert!(!is_better(&[], &old));
    }
}
