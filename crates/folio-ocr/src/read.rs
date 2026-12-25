//! Reads lines of text.

use std::ops::Range;

use folio_core::Error;
use folio_core::scan::{TextLine, TextWord};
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
    /// How sure the least sure letter is, and the sum over all letters.
    least: f32,
    sum: f32,
    letters: usize,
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
            for (range, [from, to]) in doubtful(&words, region.width).into_iter().rev() {
                let mut read = recognizer.read(view, &region.part(from, to))?;
                for span in read.iter_mut().map(|word| &mut word.span) {
                    *span = span.map(|v| v + from);
                }
                words.splice(range, read);
            }
        }
        let letters: usize = words.iter().map(|word| word.letters).sum();
        let sum: f32 = words.iter().map(|word| word.sum).sum();
        let words = words
            .into_iter()
            .map(|Word { text, span, .. }| TextWord { text, span });
        Ok(TextLine {
            words: words.collect(),
            confidence: sum / letters.max(1) as f32,
            ..region.line()
        })
    }
}

/// Words that have to be read again, and the parts of the line where they are.
/// Neighbours come along, because words are easier to read together.
fn doubtful(words: &[Word], length: f32) -> Vec<(Range<usize>, [f32; 2])> {
    if words.is_empty() {
        return vec![(0..0, [0.0, length])];
    }
    let mut groups: Vec<Range<usize>> = Vec::new();
    for (index, _) in words
        .iter()
        .enumerate()
        .filter(|(_, word)| word.least < SURE_LETTER)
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

/// Takes the most likely character of every step. The same one twice is one
/// character, unless the network says "nothing" in between.
fn decode(characters: &[String], rows: &[f32], step: f32) -> Vec<Word> {
    let classes = characters.len() + 1;
    let mut words: Vec<Word> = Vec::new();
    let mut before = 0;
    let blank = classes - 1;
    let mut blank_chance: f32 = 0.0;
    let mut is_open = false;
    for (at, row) in rows.chunks_exact(classes).enumerate() {
        let chance = row
            .iter()
            .fold(0.0, |a: f32, b| if *b > a { *b } else { a });
        let Some(class) = row.iter().position(|value| *value == chance) else {
            continue;
        };
        let span = [at as f32 * step, (at + 1) as f32 * step];
        blank_chance = blank_chance.max(row[blank]);
        if class == before {
            if class > 0
                && is_open
                && let Some(word) = words.last_mut()
            {
                word.span[1] = span[1];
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
        is_open &= blank_chance < SPACE;
        blank_chance = 0.0;
        match words.last_mut().filter(|_| is_open) {
            Some(word) => {
                word.text += character;
                word.span[1] = span[1];
                word.least = word.least.min(chance);
                word.sum += chance;
                word.letters += 1;
            }
            None => words.push(Word {
                text: character.clone(),
                span,
                least: chance,
                sum: chance,
                letters: 1,
            }),
        }
        is_open = true;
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
        };
        let words = |sure: &[f32]| sure.iter().enumerate().map(word).collect::<Vec<_>>();
        assert_eq!(doubtful(&[], 50.0), [(0..0, [0.0, 50.0])]);
        assert_eq!(doubtful(&words(&[0.9, 0.9]), 20.0), []);
        let found = doubtful(&words(&[0.5, 0.9, 0.9, 0.9, 0.9, 0.7, 0.9, 0.9]), 81.0);
        assert_eq!(found, [(0..2, [0.0, 20.0]), (4..7, [40.0, 70.0])]);
        let found = doubtful(&words(&[0.9, 0.9, 0.5, 0.9, 0.6]), 51.0);
        assert_eq!(found, [(1..5, [10.0, 51.0])]);
    }
}
