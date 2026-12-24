//! Reads lines of text.

use folio_core::Error;
use folio_core::scan::{TextLine, TextWord};
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

use crate::detect::Region;
use crate::view::{Grid, View};
use crate::{Pool, Reader, Recognizer, failure, options};

/// Height of the lines that the network reads.
const HEIGHT: usize = 48;
/// Widest line; longer ones are squeezed.
const MAX_WIDTH: usize = 3200;
/// The next network reads a line again if one of its letters is less sure.
const SURE_LETTER: f32 = 0.8;
/// How likely a space must be between two letters. The network often prefers
/// "nothing" where words are close.
const SPACE: f32 = 0.3;
/// Widths are multiples of this.
const STEP: usize = 8;
/// Most pixels in a row of lines that are read together.
const BATCH_WIDTH: usize = 4800;

impl Reader {
    pub(crate) fn recognize(
        &self,
        view: &View,
        regions: &[Region],
        pool: &Pool,
    ) -> Result<Vec<TextLine>, Error> {
        let mut out: Vec<_> = regions.iter().map(Region::line).collect();
        let mut waiting: Vec<_> = (0..regions.len()).collect();
        for recognizer in &self.recognizers {
            let sureness = recognizer.read(view, regions, &waiting, pool, &mut out)?;
            waiting.retain(|index| sureness[*index] < SURE_LETTER);
        }
        Ok(out)
    }
}

impl Recognizer {
    /// Reads some lines and returns how sure the least sure letter of each is.
    fn read(
        &self,
        view: &View,
        regions: &[Region],
        lines: &[usize],
        pool: &Pool,
        out: &mut [TextLine],
    ) -> Result<Vec<f32>, Error> {
        let mut sureness = vec![1.0; regions.len()];
        let width = |region: &Region| {
            let width = (HEIGHT as f32 * region.width / region.height).ceil() as usize;
            width.next_multiple_of(STEP).clamp(HEIGHT, MAX_WIDTH)
        };
        let mut order: Vec<_> = lines.iter().map(|i| (*i, width(&regions[*i]))).collect();
        order.sort_by_key(|(_, width)| *width);
        let mut rest = &order[..];
        while let Some((_, first)) = rest.first() {
            // Lines of nearly the same width waste little.
            let fits = |(count, (_, width)): &(usize, &(usize, usize))| {
                *count == 0 || (count + 1) * width <= BATCH_WIDTH && *width <= first * 5 / 4 + 32
            };
            let count = rest.iter().enumerate().take_while(fits).count();
            let (batch, others) = rest.split_at(count);
            rest = others;
            self.read_batch(view, regions, batch, pool, out, &mut sureness)?;
        }
        Ok(sureness)
    }

    fn read_batch(
        &self,
        view: &View,
        regions: &[Region],
        batch: &[(usize, usize)],
        pool: &Pool,
        out: &mut [TextLine],
        sureness: &mut [f32],
    ) -> Result<(), Error> {
        let columns = batch.iter().map(|(_, width)| *width).max().unwrap_or(STEP);
        let mut input = NdTensor::zeros([batch.len(), 3, HEIGHT, columns]);
        let data = input.data_mut().unwrap_or_default();
        for ((index, width), planes) in batch
            .iter()
            .zip(data.chunks_exact_mut(3 * HEIGHT * columns))
        {
            let pixels = view.sample(&grid(&regions[*index], *width));
            for (y, row) in pixels.chunks_exact(*width).enumerate() {
                for (x, pixel) in row.iter().enumerate() {
                    for channel in 0..3 {
                        planes[(channel * HEIGHT + y) * columns + x] =
                            pixel[2 - channel] / 127.5 - 1.0;
                    }
                }
            }
        }
        let output = self.model.run_one(input.view().into(), options(pool));
        let output: NdTensor<f32, 3> = output
            .map_err(failure)?
            .try_into()
            .map_err(|_| failure("the reader has no table as its result"))?;
        let [lines, steps, classes] = output.shape();
        if lines != batch.len() || classes != self.characters.len() + 1 {
            return Err(failure(format!(
                "the reader knows {classes} characters, but characters.txt has {}",
                self.characters.len()
            )));
        }
        let output = output.to_vec();
        for ((index, width), rows) in batch.iter().zip(output.chunks_exact(steps * classes)) {
            let line = &mut out[*index];
            // Pixels of the picture in one step.
            let step = columns as f32 / steps as f32 * line.length / *width as f32;
            line.words.clear();
            sureness[*index] = decode_line(&self.characters, rows, step, line);
        }
        Ok(())
    }
}

/// Takes the most likely character of every step. The same one twice is one
/// character, unless the network says "nothing" in between. Returns how sure
/// the least sure one is.
fn decode_line(characters: &[String], rows: &[f32], step: f32, line: &mut TextLine) -> f32 {
    let classes = characters.len() + 1;
    let mut least: f32 = 1.0;
    let (mut before, mut sum, mut count) = (0, 0.0, 0);
    let blank = classes - 1;
    let mut blank_chance: f32 = 0.0;
    let mut is_open = false;
    for (at, row) in rows.chunks_exact(classes).enumerate() {
        let best = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1));
        let Some((class, chance)) = best else {
            continue;
        };
        let span = [at as f32 * step, (at + 1) as f32 * step];
        blank_chance = blank_chance.max(row[blank]);
        if class == before {
            if class > 0
                && is_open
                && let Some(word) = line.words.last_mut()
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
        least = least.min(*chance);
        sum += chance;
        count += 1;
        is_open &= blank_chance < SPACE;
        blank_chance = 0.0;
        match line.words.last_mut().filter(|_| is_open) {
            Some(word) => {
                word.text += character;
                word.span[1] = span[1];
            }
            None => line.words.push(TextWord {
                text: character.clone(),
                span,
            }),
        }
        is_open = true;
    }
    for word in &mut line.words {
        word.span = word.span.map(|v| v.clamp(0.0, line.length));
    }
    line.confidence = sum / count.max(1) as f32;
    if count == 0 { 0.0 } else { least }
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

    /// The text for likely classes, from 0 for nothing to 4 for a space, with
    /// the likelihood of a space at each step.
    fn decode(steps: &[(usize, f32)]) -> TextLine {
        let mut rows = Vec::new();
        for (class, space) in steps {
            let mut row = [0.0, 0.0, 0.0, 0.0, *space];
            row[*class] = 0.95;
            rows.extend(row);
        }
        let mut line = Region {
            width: 100.0,
            ..Region::default()
        }
        .line();
        decode_line(&LETTERS.map(String::from), &rows, 10.0, &mut line);
        line
    }

    fn words(line: &TextLine) -> Vec<&str> {
        line.words.iter().map(|word| word.text.as_str()).collect()
    }

    #[test]
    fn letters_count_twice_only_with_nothing_between_them() {
        let line = decode(&[(1, 0.0), (1, 0.0), (0, 0.0), (1, 0.0), (3, 0.0)]);
        assert_eq!(words(&line), ["aañ"]);
        assert_eq!(line.words[0].span, [0.0, 50.0]);
    }

    #[test]
    fn a_likely_space_divides_words_even_if_nothing_is_likelier() {
        let near = decode(&[(1, 0.0), (0, 0.1), (2, 0.0)]);
        assert_eq!(words(&near), ["ab"]);
        let apart = decode(&[(1, 0.0), (0, 0.4), (2, 0.0), (4, 0.95), (3, 0.0)]);
        assert_eq!(words(&apart), ["a", "b", "ñ"]);
        assert_eq!(apart.words[1].span, [20.0, 30.0]);
    }
}
