//! Finds tables, headers and footers of a page with a neural network, PP-DocLayout-S.

use foliarch_core::Error;
use foliarch_net::Network;

use crate::failure;
use crate::frame::{Frame, Straight, X, Y};
use crate::view::View;

/// Width and height of the picture that the network sees.
const SIDE: usize = 480;
/// Pixels of that picture between two places where the network looks, for each of its
/// sizes of things.
const STRIDES: [usize; 4] = [8, 16, 32, 64];
/// How sure each kind of thing is at each place, and how far its edges are from there.
/// The file goes on with choosing among them, which happens here.
const RESULTS: [&str; 2] = ["p2o.pd_op.concat.4.0", "p2o.pd_op.concat.5.0"];
/// Things that are less sure are none. This is low, because tables without rows and columns
/// and headers in the middle of a page are left out later.
const MIN_CONFIDENCE: f32 = 0.2;
/// Share of the smaller one of two areas from which they are the same thing.
const SHARED: f32 = 0.3;
/// Mean and spread of red, green and blue in the pictures of the training.
const COLORS: [(f32, f32); 3] = [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)];

/// A kind of thing, by its number in the results.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Heading = 0,
    Text = 2,
    PageNumber = 3,
    Caption = 6,
    Table = 8,
    Title = 11,
    Footnote = 12,
    Header = 13,
    Footer = 15,
}

/// Finds things on pages.
#[derive(Debug)]
pub struct Areas(Network);

/// What the network says about a page.
#[derive(Debug)]
pub struct Seen {
    /// How sure each kind is at each place, kind by kind.
    sure: Vec<f32>,
    /// How far the edges are from each place, in strides.
    edges: Vec<[f32; 4]>,
    page: Frame,
}

impl Areas {
    pub fn read(file: &[u8]) -> Result<Self, foliarch_net::Error> {
        Network::read_until(file, &RESULTS).map(Self)
    }

    /// Looks at the straightened page.
    pub fn look(&self, view: &View, straight: &Straight) -> Result<Seen, Error> {
        let page = straight.page(view);
        let pixels = view.sample(&straight.grid(page.low, step(&page), [SIDE, SIDE]));
        let input = pixels.iter().flat_map(|pixel| {
            let colors = pixel.iter().zip(COLORS);
            colors.map(|(value, (mean, spread))| (value / 255.0 - mean) / spread)
        });
        let results = self.0.run_all(input.collect(), [1, SIDE, SIDE, 3]);
        let results = results.map_err(failure)?;
        let count = places().count();
        match <[_; 2]>::try_from(results) {
            Ok([sure, edges])
                if sure.data.len() > (Kind::Footer as usize + 1) * count
                    && edges.data.len() == 4 * count =>
            {
                Ok(Seen {
                    sure: sure.data,
                    edges: edges.data.as_chunks().0.to_vec(),
                    page,
                })
            }
            _ => Err(failure(
                "the finder of tables has other results than expected",
            )),
        }
    }
}

/// Pixels of the page in one of the picture that the network sees.
fn step(page: &Frame) -> [f32; 2] {
    [page.width(), page.height()].map(|size| size / SIDE as f32)
}

/// Column, row and stride of each place where the network looks.
fn places() -> impl Iterator<Item = ([usize; 2], f32)> {
    STRIDES.iter().flat_map(|stride| {
        let count = SIDE.div_ceil(*stride);
        let place = move |i| ([i % count, i / count], *stride as f32);
        (0..count * count).map(place)
    })
}

impl Kind {
    /// What is at the edge of a page and not part of its text.
    pub const MARGINS: [Self; 3] = [Self::Header, Self::Footer, Self::PageNumber];
    /// What is part of the text and can be at the edge of a page, too.
    pub const TEXTS: [Self; 5] = [
        Self::Heading,
        Self::Text,
        Self::Caption,
        Self::Title,
        Self::Footnote,
    ];
}

impl Seen {
    /// The straightened page.
    pub fn page(&self) -> &Frame {
        &self.page
    }

    /// Where things of some kinds are and how sure that is.
    pub fn find_all(&self, kinds: &[Kind]) -> Vec<(f32, Frame)> {
        kinds.iter().flat_map(|kind| self.find(*kind)).collect()
    }

    /// Where things of a kind are on the straightened page and how sure that is, the surest
    /// first.
    pub fn find(&self, kind: Kind) -> Vec<(f32, Frame)> {
        let (page, step) = (&self.page, step(&self.page));
        let kind = kind as usize * self.edges.len();
        let mut found: Vec<_> = places()
            .zip(&self.sure[kind..])
            .zip(&self.edges)
            .filter(|((_, sure), _)| **sure >= MIN_CONFIDENCE)
            .map(|((([column, row], stride), sure), edges)| {
                let middle = [column as f32 + 0.5, row as f32 + 0.5];
                let edge = |axis: usize, at: f32| {
                    let at = (at * stride).clamp(0.0, SIDE as f32);
                    page.low[axis] + at * step[axis]
                };
                let frame = Frame {
                    low: [X, Y].map(|axis| edge(axis, middle[axis] - edges[axis])),
                    high: [X, Y].map(|axis| edge(axis, middle[axis] + edges[axis + 2])),
                };
                (*sure, frame)
            })
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<(f32, Frame)> = Vec::new();
        for (sure, frame) in found {
            if out.iter().all(|(_, other)| frame.shares(other) < SHARED) {
                out.push((sure, frame));
            }
        }
        out
    }
}
