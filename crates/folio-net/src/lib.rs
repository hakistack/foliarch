//! Runs neural networks that look at pictures, from ONNX files.
//!
//! It knows the operators of the networks of PP-OCRv6 and of others that are
//! built alike. A network with another operator is refused when it is loaded.

mod filter;
mod math;
mod onnx;
mod plan;
mod tensor;

use std::fmt;

use crate::plan::Step;
use crate::tensor::{Buffers, Tensor};

/// Why a network cannot be loaded or run.
#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// A network with one input, a batch of pictures, and one output.
#[derive(Debug)]
pub struct Network {
    steps: Vec<Step>,
    /// All values by number; only constants are filled.
    values: Vec<Option<Tensor>>,
    input: usize,
    output: usize,
}

/// The result of a network.
#[derive(Debug)]
pub struct Output {
    /// For pictures: how many, channels, height and width.
    pub shape: Vec<usize>,
    /// The numbers, with those of the last axis next to each other.
    pub data: Vec<f32>,
}

impl Network {
    /// Reads an ONNX file.
    ///
    /// # Errors
    ///
    /// Fails when the file is damaged or needs an operator that is not known.
    pub fn read(file: &[u8]) -> Result<Self, Error> {
        onnx::read(file).and_then(plan::plan).map_err(Error)
    }

    /// Runs the network for a number of pictures with a height, a width and
    /// colours. `pictures` has them row by row, with the colours of a pixel
    /// next to each other. Threads are those of the pool of Rayon in which
    /// this is called.
    ///
    /// # Errors
    ///
    /// Fails when the size of the pictures does not fit the network.
    pub fn run(
        &self,
        pictures: Vec<f32>,
        [count, height, width, colors]: [usize; 4],
    ) -> Result<Output, Error> {
        if pictures.len() != count * height * width * colors || pictures.is_empty() {
            return Err(Error("the pictures have not the size that is given".into()));
        }
        let mut values: Vec<Option<Tensor>> = Vec::new();
        values.resize_with(self.values.len(), || None);
        values[self.input] = Some(Tensor {
            shape: vec![count, colors, height, width],
            data: pictures,
            is_picture: true,
        });
        let mut buffers = Buffers::default();
        for step in &self.steps {
            let result = step.run(&mut values, &self.values, &mut buffers);
            let result = result.and_then(|result| match result.data.is_empty() {
                true => Err("it gives nothing".into()),
                false => Ok(result),
            });
            let result = result.map_err(|error| Error(format!("{}: {error}", step.name)))?;
            values[step.output] = Some(result);
            for value in &step.done {
                if let Some(value) = values[*value].take() {
                    buffers.give(value.data);
                }
            }
        }
        let output = values[self.output].take();
        let output = output.ok_or_else(|| Error("the network has no result".into()))?;
        let output = output.into_plain();
        Ok(Output {
            shape: output.shape,
            data: output.data,
        })
    }
}
