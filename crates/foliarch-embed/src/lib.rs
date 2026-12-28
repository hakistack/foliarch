//! Tells what texts are about. Each becomes a vector, and those of a question and of a
//! passage that answers it point in similar directions, also in different languages and
//! without a word in common.
//!
//! The network is multilingual-e5-small. It is not part of Foliarch;
//! `tools/meaning_model.py` downloads it.

mod file;
mod network;
mod tokens;

use std::fmt;
use std::path::Path;

use foliarch_core::Result;
use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};

use crate::file::Model;

/// The network has learned to expect these words before a question and a passage.
const QUESTION: &str = "query:";
const PASSAGE: &str = "passage:";

/// Turns texts into vectors. One can serve many threads at once.
pub struct Embedder {
    model: Model,
    /// Works on all texts that are read at the same time.
    pool: ThreadPool,
}

impl fmt::Debug for Embedder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Embedder")
            .field("name", &self.name())
            .field("dimensions", &self.dimensions())
            .finish_non_exhaustive()
    }
}

impl Embedder {
    /// Loads the file that `tools/meaning_model.py` writes. All texts share the threads.
    ///
    /// # Errors
    ///
    /// Fails when the file is missing or is not what it should be.
    pub fn open(path: &Path, threads: usize) -> Result<Self> {
        Self::load(&std::fs::read(path)?, threads)
    }

    /// The same with the bytes of the file.
    ///
    /// # Errors
    ///
    /// Fails when they are damaged.
    pub fn load(bytes: &[u8], threads: usize) -> Result<Self> {
        let pool = ThreadPoolBuilder::new().num_threads(threads.max(1));
        let pool = pool.build().map_err(std::io::Error::other)?;
        let model = file::read(bytes)?;
        Ok(Self { model, pool })
    }

    /// Name of the model. Vectors of models with different names cannot be compared.
    pub fn name(&self) -> &str {
        &self.model.name
    }

    /// How many numbers a vector has.
    pub fn dimensions(&self) -> usize {
        self.model.network.sizes.width
    }

    /// The vectors of texts in which answers can be. Their length is 1. Of a text, about
    /// the first 350 words count.
    pub fn passages<T: AsRef<str> + Sync>(&self, texts: &[T]) -> Vec<Vec<f32>> {
        let texts = texts.par_iter();
        let read = || {
            texts
                .map(|text| self.read(PASSAGE, text.as_ref()))
                .collect()
        };
        self.pool.install(read)
    }

    /// The vector of a question or of words to look for.
    pub fn question(&self, text: &str) -> Vec<f32> {
        self.pool.install(|| self.read(QUESTION, text))
    }

    fn read(&self, kind: &str, text: &str) -> Vec<f32> {
        let most = self.model.network.sizes.positions - 1;
        let mut tokens = vec![self.model.start];
        self.model.tokenizer.split(kind, most, &mut tokens);
        self.model.tokenizer.split(text, most, &mut tokens);
        tokens.push(self.model.end);
        self.model.network.read(&tokens)
    }
}
