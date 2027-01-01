//! Reads text in pictures with neural networks. One finds the lines, a small
//! one reads them, and a larger one reads those again that were doubtful. Foliarch
//! turns and cuts out the lines, decodes what the networks say and finds the
//! order of reading.
//!
//! Where a network hesitates between letters, those before them can decide, by how often
//! letters follow others in the language of the line.
//!
//! Another small network says where tables, headers and footers are. Foliarch finds their rows,
//! columns and joined cells in the drawn lines and in the gaps between words, and looks once
//! more for text where a cell seems empty but has ink.
//!
//! The networks are those of PP-OCRv6 and PP-DocLayout. They are not part of Foliarch;
//! `tools/ocr_models.py` downloads them, with the letters that `tools/ocr_context.py` counted.

mod areas;
mod context;
mod detect;
mod frame;
mod margins;
mod order;
mod read;
mod rules;
mod table;
mod tables;
mod view;

use std::f32::consts::{FRAC_1_SQRT_2, PI};
use std::path::Path;
use std::{fmt, fs};

use foliarch_core::Error;
use foliarch_core::scan::{ScanTable, TextLine};
use foliarch_image::Raster;
use foliarch_net::Network;
use rayon::{ThreadPool, ThreadPoolBuilder};

pub use order::arrange;

use crate::areas::{Areas, Kind};
use crate::context::{Context, Letter};
use crate::detect::Region;
use crate::frame::Straight;
use crate::margins::take_margins;
use crate::order::arrange_around;
use crate::view::View;

/// Lines that are less sure are pictures, dirt or decoration.
const MIN_CONFIDENCE: f32 = 0.5;
/// Lines that are surer than this together are not upside down.
const SURE: f32 = 0.85;

/// Finds and reads text. One reader can serve many threads at once.
pub struct Reader {
    detector: Network,
    /// The quick one first, if there is one.
    recognizers: Vec<Recognizer>,
    /// Knows Latin letters and has learned from handwriting.
    hand: Option<Recognizer>,
    /// Knows which letters follow others, if its file is there.
    context: Option<Context>,
    /// Finds tables, headers and footers, if its file is there.
    areas: Option<Areas>,
    /// Works on all pictures that are read at the same time.
    pool: ThreadPool,
}

impl fmt::Debug for Reader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reader")
            .field("threads", &self.threads())
            .finish_non_exhaustive()
    }
}

/// What was read on a page.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    /// Lines in the order of reading.
    pub lines: Vec<TextLine>,
    /// Number of lines at the start that are the header of the page.
    pub header: usize,
    /// Number of lines at the end that are its footer.
    pub footer: usize,
    /// Tables, whose cells say which lines are theirs.
    pub tables: Vec<ScanTable>,
}

/// A network that reads lines.
struct Recognizer {
    network: Network,
    /// What each output after the first one stands for.
    characters: Vec<String>,
    /// What the context knows of each output. Empty without one.
    known: Vec<Letter>,
}

impl Reader {
    /// Loads the models from a directory: `detect.onnx`, `read.onnx` with
    /// `characters.txt`, and, if they are there, `quick.onnx` with `quick.txt`,
    /// `hand.onnx` with `hand.txt`, `context.bin`, which helps with doubtful letters, and
    /// `layout.onnx`, without which tables are only rows of text, and headers and footers are
    /// not told from it. All pictures share the threads.
    ///
    /// # Errors
    ///
    /// Fails when a file is missing or is not what it should be.
    pub fn open(directory: &Path, threads: usize) -> Result<Self, Error> {
        let file = |name: &str| {
            let path = directory.join(name);
            fs::read(&path).map_err(|error| failure(format!("{}: {error}", path.display())))
        };
        let network = |name: &str| {
            Network::read(&file(name)?).map_err(|error| failure(format!("{name}: {error}")))
        };
        let context = directory.join("context.bin").exists().then(|| {
            Context::read(&file("context.bin")?)
                .map_err(|error| failure(format!("context.bin: {error}")))
        });
        let context = context.transpose()?;
        let recognizer = |name: &str, characters: &str| {
            let list = String::from_utf8(file(characters)?)
                .map_err(|error| failure(format!("{characters}: {error}")))?;
            let mut characters: Vec<_> = list.lines().map(str::to_owned).collect();
            characters.push(" ".into());
            Ok::<_, Error>(Recognizer {
                network: network(name)?,
                known: context.as_ref().map_or_else(Vec::new, |context| {
                    let characters = characters.iter().map(|text| context.find(text));
                    std::iter::once(Letter::default())
                        .chain(characters)
                        .collect()
                }),
                characters,
            })
        };
        let mut recognizers = Vec::new();
        if directory.join("quick.onnx").exists() {
            recognizers.push(recognizer("quick.onnx", "quick.txt")?);
        }
        recognizers.push(recognizer("read.onnx", "characters.txt")?);
        let has_hand = directory.join("hand.onnx").exists();
        let hand = has_hand.then(|| recognizer("hand.onnx", "hand.txt"));
        let areas = directory.join("layout.onnx").exists().then(|| {
            Areas::read(&file("layout.onnx")?)
                .map_err(|error| failure(format!("layout.onnx: {error}")))
        });
        let pool = ThreadPoolBuilder::new().num_threads(threads.max(1));
        Ok(Self {
            detector: network("detect.onnx")?,
            recognizers,
            hand: hand.transpose()?,
            context,
            areas: areas.transpose()?,
            pool: pool.build().map_err(failure)?,
        })
    }

    /// Number of threads that read.
    pub fn threads(&self) -> usize {
        self.pool.current_num_threads()
    }

    /// Reads the text of a picture, in reading order. Lengths are in pixels.
    ///
    /// # Errors
    ///
    /// Fails when a model does not fit its purpose.
    pub fn read(&self, picture: &Raster) -> Result<Reading, Error> {
        self.pool.install(|| self.read_here(picture))
    }

    fn read_here(&self, picture: &Raster) -> Result<Reading, Error> {
        let view = View::new(picture);
        let regions = self.detect(&view)?;
        // Level lines and those along the page, each with its own direction.
        let (level, steep): (Vec<_>, Vec<_>) = regions.into_iter().partition(Region::is_level);
        let mut lines = self.read_upright(&view, level)?;
        lines.extend(self.read_upright(&view, steep)?);
        lines.retain(|line| !line.words.is_empty() && line.confidence >= MIN_CONFIDENCE);
        let straight = Straight::new(&lines);
        let ([header, footer], found) = match &self.areas {
            Some(areas) if !lines.is_empty() => {
                let seen = areas.look(&view, &straight)?;
                let areas =
                    [Kind::MARGINS.as_slice(), &Kind::TEXTS].map(|kinds| seen.find_all(kinds));
                let margins = take_margins(&mut lines, seen.page(), &areas, &straight);
                (
                    margins,
                    self.find_tables(&seen, &view, &straight, &mut lines)?,
                )
            }
            _ => Default::default(),
        };
        let mut out = Reading::default();
        arrange_around(header, Vec::new(), &straight, &mut out.lines);
        out.header = out.lines.len();
        out.tables = arrange_around(lines, found, &straight, &mut out.lines);
        let end = out.lines.len();
        arrange_around(footer, Vec::new(), &straight, &mut out.lines);
        out.footer = out.lines.len() - end;
        Ok(out)
    }

    /// Reads lines, and once more upside down if they make little sense.
    fn read_upright(&self, view: &View, mut regions: Vec<Region>) -> Result<Vec<TextLine>, Error> {
        let mut lines = self.recognize(view, &regions)?;
        if sureness(&lines) < SURE {
            for angle in regions.iter_mut().flat_map(Region::angles) {
                *angle += PI;
            }
            let turned = self.recognize(view, &regions)?;
            if sureness(&turned) > sureness(&lines) {
                lines = turned;
            } else {
                for angle in regions.iter_mut().flat_map(Region::angles) {
                    *angle -= PI;
                }
            }
        }
        // What makes no sense as one line may be several.
        for (index, region) in regions.iter().enumerate() {
            if lines[index].confidence < SURE && !region.parts.is_empty() {
                let mut parts = self.recognize(view, &region.parts)?;
                parts.retain(|part| part.confidence >= SURE);
                if !parts.is_empty() {
                    lines[index].words.clear();
                    lines.append(&mut parts);
                }
            }
        }
        Ok(lines)
    }
}

/// Mean confidence, in which long lines count more.
fn sureness(lines: &[TextLine]) -> f32 {
    let length: f32 = lines.iter().map(|line| line.length).sum();
    let sum: f32 = lines.iter().map(|line| line.confidence * line.length).sum();
    sum / length.max(1.0)
}

fn failure(message: impl ToString) -> Error {
    Error::Recognition(message.to_string())
}

impl Region {
    fn angles(&mut self) -> impl Iterator<Item = &mut f32> {
        let parts = self.parts.iter_mut().map(|part| &mut part.angle);
        std::iter::once(&mut self.angle).chain(parts)
    }

    fn is_level(&self) -> bool {
        self.angle.cos().abs() > FRAC_1_SQRT_2
    }

    /// What lies between two distances from the start of the line.
    fn part(&self, from: f32, to: f32) -> Region {
        let (sin, cos) = self.angle.sin_cos();
        let shift = (from + to - self.width) / 2.0;
        Region {
            center: [self.center[0] + cos * shift, self.center[1] + sin * shift],
            width: to - from,
            height: self.height,
            angle: self.angle,
            parts: Vec::new(),
        }
    }

    fn line(&self) -> TextLine {
        let (sin, cos) = self.angle.sin_cos();
        let [x, y] = self.center;
        TextLine {
            start: [x - cos * self.width / 2.0, y - sin * self.width / 2.0],
            length: self.width,
            height: self.height,
            angle: self.angle.to_degrees(),
            words: Vec::new(),
            confidence: 0.0,
            gap: Default::default(),
        }
    }
}
