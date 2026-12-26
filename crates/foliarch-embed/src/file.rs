//! The model as a file.
//!
//! `tools/meaning_model.py` writes it. All numbers are little-endian, and those without
//! another type have 32 bits. The length of a text or list is before it. Matrices have
//! one byte for each number, and before them a factor for each row, which belongs to an
//! output:
//!
//! ```text
//! MAGIC, version, name,
//! replacements [letters, text], tokens [text, score: f32],
//! start, end, unknown,
//! width, layers, heads, inner, positions,
//! table: matrix tokens x width,
//! positions x width: f32,
//! norm,
//! layers x (looks: dense, out: dense, norm, up: dense, down: dense, norm)
//!
//! dense: matrix outputs x inputs, bias: outputs x f32
//! norm: factors: width x f32, bias: width x f32
//! ```

use std::collections::HashMap;

use foliarch_core::{Error, Result};
use foliarch_net::Matrix;

use crate::network::{Dense, Layer, Network, Norm, Sizes};
use crate::tokens::{Replacements, Tokenizer};

const MAGIC: &[u8] = b"foliarch-embed";
/// What the same format starts with in files made for Oficrab, the old name of Foliarch.
const OLD_MAGIC: &[u8] = b"oficrab-embed";
const VERSION: u32 = 1;
/// Larger sizes are damage, and products of them could overflow.
const MAX_SIZE: usize = 1 << 20;

/// All that the file has.
pub struct Model {
    pub name: String,
    pub tokenizer: Tokenizer,
    /// Tokens before and after each text.
    pub start: u32,
    pub end: u32,
    pub network: Network,
}

pub fn read(bytes: &[u8]) -> Result<Model> {
    let rest = [MAGIC, OLD_MAGIC]
        .iter()
        .find_map(|magic| bytes.strip_prefix(*magic));
    let mut input = Input(rest.ok_or_else(|| invalid("it is not one"))?);
    let version = input.number()?;
    if version != VERSION {
        return Err(invalid(format!("version {version} is not supported")));
    }
    let name = input.text()?;
    let mut replacements = HashMap::new();
    for _ in 0..input.size()? {
        replacements.insert(input.text()?, input.text()?);
    }
    let count = input.size()?;
    let mut tokens = HashMap::new();
    for number in 0..count {
        let text = input.text()?;
        tokens.insert(text, (number as u32, input.floats(1)?[0]));
    }
    let special = [input.number()?, input.number()?, input.number()?];
    if special.iter().any(|&token| token as usize >= count) {
        return Err(invalid("a token is not in the table"));
    }
    let [start, end, unknown] = special;
    let sizes = Sizes {
        width: input.size()?,
        layers: input.size()?,
        heads: input.size()?,
        inner: input.size()?,
        positions: input.size()?,
    };
    let Sizes { width, inner, .. } = sizes;
    // A text has at least one token between the first and the last one.
    if [width, sizes.heads, inner].contains(&0)
        || !width.is_multiple_of(sizes.heads)
        || sizes.positions < 3
    {
        return Err(invalid("a size makes no sense"));
    }
    let (factors, table) = input.matrix(count, width)?;
    let table = table.iter().map(|&value| value as i8).collect();
    let positions = input.floats(sizes.positions * width)?;
    let norm = input.norm(width)?;
    let mut layers = Vec::new();
    for _ in 0..sizes.layers {
        layers.push(Layer {
            looks: input.dense(3 * width, width)?,
            out: input.dense(width, width)?,
            norm: input.norm(width)?,
            up: input.dense(inner, width)?,
            down: input.dense(width, inner)?,
            inner_norm: input.norm(width)?,
        });
    }
    if !input.0.is_empty() {
        return Err(invalid("something follows the network"));
    }
    Ok(Model {
        name,
        tokenizer: Tokenizer::new(Replacements::new(replacements), tokens, unknown),
        start,
        end,
        network: Network {
            sizes,
            factors,
            table,
            positions,
            norm,
            layers,
        },
    })
}

/// Bytes that were not read yet.
struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        let parts = self.0.split_at_checked(length);
        let (taken, rest) = parts.ok_or_else(|| invalid("it is cut off"))?;
        self.0 = rest;
        Ok(taken)
    }

    fn number(&mut self) -> Result<u32> {
        Ok(self.numbers(1)?[0])
    }

    fn size(&mut self) -> Result<usize> {
        let size = self.number()? as usize;
        match size <= MAX_SIZE {
            true => Ok(size),
            false => Err(invalid("a size is too large")),
        }
    }

    fn numbers(&mut self, count: usize) -> Result<Vec<u32>> {
        let (numbers, _) = self.take(4 * count)?.as_chunks::<4>();
        Ok(numbers.iter().map(|&n| u32::from_le_bytes(n)).collect())
    }

    fn floats(&mut self, count: usize) -> Result<Vec<f32>> {
        let numbers = self.numbers(count)?.into_iter().map(f32::from_bits);
        let numbers: Vec<_> = numbers.collect();
        match numbers.iter().all(|number| number.is_finite()) {
            true => Ok(numbers),
            false => Err(invalid("a number is not finite")),
        }
    }

    /// The factor of each row, and all bytes.
    fn matrix(&mut self, outputs: usize, inputs: usize) -> Result<(Vec<f32>, &'a [u8])> {
        Ok((self.floats(outputs)?, self.take(outputs * inputs)?))
    }

    fn dense(&mut self, outputs: usize, inputs: usize) -> Result<Dense> {
        let (factors, values) = self.matrix(outputs, inputs)?;
        let matrix = Matrix::new(outputs, inputs, |output, input| {
            f32::from(values[output * inputs + input] as i8) * factors[output]
        });
        let bias = self.floats(outputs)?;
        Ok(Dense { matrix, bias })
    }

    fn norm(&mut self, width: usize) -> Result<Norm> {
        Ok(Norm {
            factors: self.floats(width)?,
            bias: self.floats(width)?,
        })
    }

    fn text(&mut self) -> Result<String> {
        let length = self.size()?;
        String::from_utf8(self.take(length)?.to_vec()).map_err(invalid)
    }
}

fn invalid(message: impl ToString) -> Error {
    Error::invalid("model for the meaning of texts", message)
}
