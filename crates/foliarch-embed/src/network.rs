//! The network: that of BERT, which looks at a whole text at once.
//!
//! Each token starts as a row of a table, to which the row of its position is added. Every
//! layer lets it look at all tokens and then works on it alone. The mean of all rows
//! stands for the text.

use foliarch_net::{Matrix, math};

/// Keeps norms of equal numbers finite.
const LEAST: f32 = 1e-12;

/// How many numbers there are.
#[derive(Clone, Copy)]
pub struct Sizes {
    /// Of a token between layers. The heads divide it.
    pub width: usize,
    pub layers: usize,
    /// How often a layer looks at the tokens.
    pub heads: usize,
    /// Of a token where a layer works on it alone.
    pub inner: usize,
    /// Tokens that a text can have.
    pub positions: usize,
}

pub struct Network {
    pub sizes: Sizes,
    /// What tokens are at first: a factor for each, and its numbers.
    pub factors: Vec<f32>,
    pub table: Vec<i8>,
    pub positions: Vec<f32>,
    pub norm: Norm,
    pub layers: Vec<Layer>,
}

pub struct Layer {
    /// Queries, keys and values, next to each other.
    pub looks: Dense,
    pub out: Dense,
    pub norm: Norm,
    pub up: Dense,
    pub down: Dense,
    pub inner_norm: Norm,
}

/// A matrix, and what is added to its results.
pub struct Dense {
    pub matrix: Matrix,
    pub bias: Vec<f32>,
}

/// Gives each row a mean of 0 and a variance of 1, and then its numbers a factor and
/// something added.
pub struct Norm {
    pub factors: Vec<f32>,
    pub bias: Vec<f32>,
}

impl Network {
    /// The direction of a text, with a length of 1. There has to be a token, and no more
    /// than there are positions.
    pub fn read(&self, tokens: &[u32]) -> Vec<f32> {
        let width = self.sizes.width;
        let mut rows = Vec::with_capacity(tokens.len() * width);
        for (&token, position) in tokens.iter().zip(self.positions.chunks_exact(width)) {
            let factor = self.factors[token as usize];
            let values = self.table[token as usize * width..][..width].iter();
            let sums = values.zip(position);
            rows.extend(sums.map(|(&value, position)| f32::from(value) * factor + position));
        }
        self.norm.apply(&mut rows);
        for layer in &self.layers {
            let looks = self.look(layer, &rows);
            math::pairs(&mut rows, &looks, |a, b| a + b);
            layer.norm.apply(&mut rows);
            let mut inner = layer.up.apply(&rows);
            math::each(&mut inner, math::gelu);
            math::pairs(&mut rows, &layer.down.apply(&inner), |a, b| a + b);
            layer.inner_norm.apply(&mut rows);
        }
        let mut sum = vec![0.0; width];
        for row in rows.chunks_exact(width) {
            math::pairs(&mut sum, row, |a, b| a + b);
        }
        let length = sum.iter().map(|value| value * value).sum::<f32>().sqrt();
        math::each(&mut sum, |value| value / length.max(LEAST));
        sum
    }

    /// Sums the values of all tokens for each one, by how well their keys fit its query.
    fn look(&self, layer: &Layer, rows: &[f32]) -> Vec<f32> {
        let Sizes { width, heads, .. } = self.sizes;
        let head = width / heads;
        let count = rows.len() / width;
        let looks = layer.looks.apply(rows);
        // The number of a token in a head: 0 for queries, 1 for keys and 2 for values.
        let place = |kind: usize, token: usize, index: usize| (token * 3 + kind) * width + index;
        let scale = (head as f32).sqrt().recip();
        let mut out = vec![0.0; rows.len()];
        for first in (0..width).step_by(head) {
            let keys = Matrix::new(count, head, |token, at| {
                looks[place(1, token, first + at)] * scale
            });
            let mut queries = Vec::with_capacity(count * head);
            for token in 0..count {
                queries.extend(&looks[place(0, token, first)..][..head]);
            }
            let mut shares = keys.apply(&queries);
            math::softmax(&mut shares, count);
            let values = Matrix::new(head, count, |at, token| looks[place(2, token, first + at)]);
            let sums = values.apply(&shares);
            for (out, sums) in out.chunks_exact_mut(width).zip(sums.chunks_exact(head)) {
                out[first..first + head].copy_from_slice(sums);
            }
        }
        layer.out.apply(&out)
    }
}

impl Dense {
    fn apply(&self, rows: &[f32]) -> Vec<f32> {
        let mut out = self.matrix.apply(rows);
        math::pairs(&mut out, &self.bias, |a, b| a + b);
        out
    }
}

impl Norm {
    fn apply(&self, rows: &mut [f32]) {
        for row in rows.chunks_exact_mut(self.factors.len()) {
            let count = row.len() as f32;
            let mean = sum(row, |value| value) / count;
            let variance = sum(row, |value| (value - mean) * (value - mean)) / count;
            let factor = (variance + LEAST).sqrt().recip();
            let own = self.factors.iter().zip(&self.bias);
            for (value, (scale, bias)) in row.iter_mut().zip(own) {
                *value = (*value - mean) * factor * scale + bias;
            }
        }
    }
}

/// Adds up something for each number, several at once.
fn sum(row: &[f32], term: impl Fn(f32) -> f32) -> f32 {
    let mut sums = [0.0; 16];
    let (chunks, rest) = row.as_chunks::<16>();
    for chunk in chunks {
        for (sum, &value) in sums.iter_mut().zip(chunk) {
            *sum += term(value);
        }
    }
    sums.iter().sum::<f32>() + rest.iter().map(|&value| term(value)).sum::<f32>()
}
