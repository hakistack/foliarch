//! Finds the tables of a page with a neural network, PP-DocLayout-S.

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
/// Number of tables among the kinds of things.
const TABLE: usize = 8;
/// Tables that are less sure are none. This is low, because what has no rows and columns
/// is left out later.
const MIN_CONFIDENCE: f32 = 0.2;
/// Share of the smaller one of two areas from which they are the same table.
const SHARED: f32 = 0.3;
/// Mean and spread of red, green and blue in the pictures of the training.
const COLORS: [(f32, f32); 3] = [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)];

/// Finds tables.
#[derive(Debug)]
pub struct Areas(Network);

impl Areas {
    pub fn read(file: &[u8]) -> Result<Self, foliarch_net::Error> {
        Network::read_until(file, &RESULTS).map(Self)
    }

    /// Where the tables are on the straightened page and how sure that is, the surest first.
    pub fn tables(&self, view: &View, straight: &Straight) -> Result<Vec<(f32, Frame)>, Error> {
        let page = straight.page(view);
        let size = [page.width(), page.height()];
        let step = size.map(|size| size / SIDE as f32);
        let pixels = view.sample(&straight.grid(page.low, step, [SIDE, SIDE]));
        let input = pixels.iter().flat_map(|pixel| {
            let colors = pixel.iter().zip(COLORS);
            colors.map(|(value, (mean, spread))| (value / 255.0 - mean) / spread)
        });
        let results = self.0.run_all(input.collect(), [1, SIDE, SIDE, 3]);
        let results = results.map_err(failure)?;
        let wrong = || failure("the finder of tables has other results than expected");
        let [sure, edges] = &results[..] else {
            return Err(wrong());
        };
        let places = || {
            STRIDES.iter().flat_map(|stride| {
                let count = SIDE.div_ceil(*stride);
                let place = move |i| ([i % count, i / count], *stride as f32);
                (0..count * count).map(place)
            })
        };
        let count = places().count();
        let sure = sure.data.get(TABLE * count..(TABLE + 1) * count);
        let sure = sure.ok_or_else(wrong)?;
        if edges.data.len() != 4 * count {
            return Err(wrong());
        }
        let mut found: Vec<_> = places()
            .zip(sure)
            .zip(edges.data.as_chunks::<4>().0)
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
        Ok(out)
    }
}
