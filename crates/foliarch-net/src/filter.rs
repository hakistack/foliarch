//! Convolutions and products of matrices, the work that takes most time.
//!
//! Pictures lie in memory row by row, and the channels of a pixel are next to
//! each other. An output is then a sum over runs of numbers that lie together,
//! and several outputs of several pixels can be summed in registers.

use std::ops::Range;

use pulp::{Arch, Simd, WithSimd};
use rayon::prelude::*;

/// Size of the pictures of a batch: how many, height, width and channels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub count: usize,
    pub height: usize,
    pub width: usize,
    pub channels: usize,
}

impl Size {
    pub fn len(self) -> usize {
        self.count * self.height * self.width * self.channels
    }
}

/// A convolution.
#[derive(Debug)]
pub struct Filter {
    /// Height and width of what an output sees.
    pub kernel: [usize; 2],
    pub strides: [usize; 2],
    /// Zeros around the picture: above, to the left, below and to the right.
    pub pads: [usize; 4],
    pub inputs: usize,
    pub outputs: usize,
    /// Each output sees only the input channel of the same number.
    pub is_deep: bool,
    /// For deep filters by row, column and channel. Otherwise in panels of
    /// one or two registers of outputs, in each by row, column and input.
    weights: Vec<f32>,
    /// One for each output, and zeros up to the next whole register.
    bias: Vec<f32>,
}

/// Work with fewer multiplications than this stays on one thread.
const SMALL: usize = 200_000;
/// Numbers of the padded input that are worked on at once, so that they stay
/// in the cache.
const BAND: usize = 64 * 1024;
/// Inputs whose weights for two registers of outputs fit well into the
/// smallest cache.
const BLOCK: usize = 128;

/// How many numbers a register has.
struct Lanes;

impl WithSimd for Lanes {
    type Output = usize;

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) -> usize {
        S::F32_LANES
    }
}

/// Where the panels of outputs start, and how many registers each has.
fn panels(outputs: usize, lanes: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..outputs)
        .step_by(2 * lanes)
        .map(move |from| (from, if outputs - from > lanes { 2 } else { 1 }))
}

/// Puts the weights of outputs into panels. `weight` gives that of an output
/// and an input, which counts the columns and rows of the kernel, too.
fn pack(outputs: usize, inputs: usize, weight: impl Fn(usize, usize) -> f32) -> Vec<f32> {
    let lanes = Arch::new().dispatch(Lanes);
    let mut out = Vec::with_capacity(outputs.next_multiple_of(lanes) * inputs);
    for (from, registers) in panels(outputs, lanes) {
        for input in 0..inputs {
            for output in from..from + registers * lanes {
                let is_there = output < outputs;
                out.push(if is_there { weight(output, input) } else { 0.0 });
            }
        }
    }
    out
}

impl Filter {
    /// Takes the weights by output, input, row and column, as ONNX has them.
    pub fn new(
        [outputs, inputs, height, width]: [usize; 4],
        strides: [usize; 2],
        pads: [usize; 4],
        is_deep: bool,
        weights: &[f32],
        bias: &[f32],
    ) -> Self {
        let lanes = Arch::new().dispatch(Lanes);
        let mut bias = bias.to_vec();
        bias.resize(outputs.next_multiple_of(lanes), 0.0);
        let taps = height * width;
        let weights = if is_deep {
            let places = (0..taps).flat_map(|tap| (0..outputs).map(move |c| c * taps + tap));
            places.map(|place| weights[place]).collect()
        } else {
            pack(outputs, taps * inputs, |output, at| {
                let (tap, input) = (at / inputs, at % inputs);
                weights[(output * inputs + input) * taps + tap]
            })
        };
        Self {
            kernel: [height, width],
            strides,
            pads,
            inputs: if is_deep { outputs } else { inputs },
            outputs,
            is_deep,
            weights,
            bias,
        }
    }

    /// Multiplies rows of numbers with a matrix, given by its rows.
    pub fn matrix(b: &[f32], columns: usize) -> Self {
        let inputs = b.len() / columns.max(1);
        Self::points(columns, inputs, |column, row| b[row * columns + column])
    }

    /// Works on each pixel alone. `weight` gives that of an output and an input.
    pub fn points(outputs: usize, inputs: usize, weight: impl Fn(usize, usize) -> f32) -> Self {
        Self {
            kernel: [1, 1],
            strides: [1, 1],
            pads: [0; 4],
            inputs,
            outputs,
            is_deep: false,
            weights: pack(outputs, inputs, weight),
            bias: vec![0.0; outputs.next_multiple_of(Arch::new().dispatch(Lanes))],
        }
    }

    /// Whether each pixel is worked on alone.
    fn is_point(&self) -> bool {
        self.kernel == [1, 1] && self.strides == [1, 1] && self.pads == [0; 4]
    }

    /// Fills `out` for pixels that do not see each other, wherever they are.
    pub fn run_points(&self, input: &[f32], out: &mut [f32], finish: impl Fn(&mut [f32]) + Sync) {
        // All numbers of pixels that are worked on at once divide it.
        const STEP: usize = 24;
        if self.inputs == 0 || self.outputs == 0 {
            return out.fill(0.0);
        }
        let pixels = out.len() / self.outputs;
        let is_small = pixels * self.weights.len() < SMALL;
        let share = pixels.div_ceil(2 * rayon::current_num_threads());
        let share = share
            .min(BAND / self.inputs)
            .next_multiple_of(STEP)
            .max(STEP);
        let band = |(index, out): (usize, &mut [f32])| {
            let width = out.len() / self.outputs;
            let input = &input[index * share * self.inputs..][..width * self.inputs];
            let band = Band {
                filter: self,
                input,
                row: input.len(),
                out,
                width,
            };
            Arch::new().dispatch(band);
            finish(out);
        };
        if is_small {
            out.chunks_mut(share * self.outputs)
                .enumerate()
                .for_each(band);
        } else {
            out.par_chunks_mut(share * self.outputs)
                .enumerate()
                .for_each(band);
        }
    }

    /// The size of the result, or nothing if the picture does not fit.
    pub fn output_size(&self, size: Size) -> Option<Size> {
        let [top, left, bottom, right] = self.pads;
        let steps = |length: usize, axis: usize| {
            Some(length.checked_sub(self.kernel[axis])? / self.strides[axis] + 1)
        };
        (size.channels == self.inputs).then_some(Size {
            count: size.count,
            height: steps(size.height + top + bottom, 0)?,
            width: steps(size.width + left + right, 1)?,
            channels: self.outputs,
        })
    }

    /// Fills `out`, which has the size that [`Self::output_size`] gives.
    /// `finish` changes parts of it while they are still in the cache.
    pub fn run(
        &self,
        input: &[f32],
        size: Size,
        out: &mut [f32],
        out_size: Size,
        finish: impl Fn(&mut [f32]) + Sync,
    ) {
        if !self.is_deep && self.is_point() {
            return self.run_points(input, out, finish);
        }
        let [top, left, _, right] = self.pads;
        let row = (size.width + left + right) * size.channels;
        let rows = (BAND / (row * self.strides[0]).max(1)).clamp(1, out_size.height);
        let out_row = out_size.width * out_size.channels;
        let work = self.weights.len() * out_size.len() / out_size.channels.max(1);
        let is_padded = self.pads != [0; 4];
        let picture = size.height * size.width * size.channels;
        let band = |image: usize, index: usize, out: &mut [f32]| {
            let input = &input[image * picture..][..picture];
            let from = index * rows * self.strides[0];
            let mut copy = Vec::new();
            let input = if is_padded {
                let count = (out.len() / out_row - 1) * self.strides[0] + self.kernel[0];
                copy.resize(count * row, 0.0);
                for (at, to) in copy.chunks_exact_mut(row).enumerate() {
                    let at = (from + at).wrapping_sub(top);
                    if at < size.height {
                        let count = size.width * size.channels;
                        to[left * size.channels..][..count]
                            .copy_from_slice(&input[at * count..][..count]);
                    }
                }
                &copy[..]
            } else {
                &input[from * row..]
            };
            let band = Band {
                filter: self,
                input,
                row,
                out,
                width: out_size.width,
            };
            Arch::new().dispatch(band);
            finish(out);
        };
        let pictures = out_row * out_size.height;
        if work < SMALL {
            for (image, out) in out.chunks_exact_mut(pictures).enumerate() {
                for (index, out) in out.chunks_mut(rows * out_row).enumerate() {
                    band(image, index, out);
                }
            }
        } else {
            let images = out.par_chunks_exact_mut(pictures).enumerate();
            images.for_each(|(image, out)| {
                let bands = out.par_chunks_mut(rows * out_row).enumerate();
                bands.for_each(|(index, out)| band(image, index, out));
            });
        }
    }
}

/// Some rows of the result, and the padded rows of the input that they see.
struct Band<'a> {
    filter: &'a Filter,
    input: &'a [f32],
    /// Numbers in a row of the input.
    row: usize,
    out: &'a mut [f32],
    /// Pixels in a row of the result.
    width: usize,
}

impl WithSimd for Band<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        if self.filter.is_deep {
            self.deep(simd);
        } else if S::F32_LANES == 16 {
            self.dense::<S, 8, 12>(simd);
        } else {
            self.dense::<S, 6, 12>(simd);
        }
    }
}

impl Band<'_> {
    /// Every output is a sum over all channels. Works on P pixels at once, or
    /// on Q when the outputs fit into one register.
    #[inline(always)]
    fn dense<S: Simd, const P: usize, const Q: usize>(self, simd: S) {
        let filter = self.filter;
        let lanes = S::F32_LANES;
        let inputs = filter.kernel[0] * filter.kernel[1] * filter.inputs;
        let line = self.width * filter.outputs;
        let mut weights = &filter.weights[..];
        for (from, registers) in panels(filter.outputs, lanes) {
            let (own, rest) = weights.split_at(inputs * registers * lanes);
            weights = rest;
            for start in (0..inputs).step_by(BLOCK) {
                let panel = Panel {
                    filter,
                    row: self.row,
                    from,
                    terms: start..inputs.min(start + BLOCK),
                    weights: S::as_simd_f32s(own).0,
                    bias: S::as_simd_f32s(&filter.bias[from..]).0,
                };
                for (y, line) in self.out.chunks_exact_mut(line).enumerate() {
                    let input = &self.input[y * filter.strides[0] * self.row..];
                    match registers {
                        1 => panel.run::<Q, 1>(simd, input, line),
                        _ => panel.run::<P, 2>(simd, input, line),
                    }
                }
            }
        }
    }

    /// Every channel is a sum over its own neighbours.
    #[inline(always)]
    fn deep<S: Simd>(self, simd: S) {
        match self.filter.kernel {
            [3, 3] => self.deep_of::<S, 9>(simd),
            [5, 5] => self.deep_of::<S, 25>(simd),
            _ => self.deep_of::<S, 1>(simd),
        }
    }

    /// Takes N neighbours at once, and all that are left one by one.
    #[inline(always)]
    fn deep_of<S: Simd, const N: usize>(self, simd: S) {
        let filter = self.filter;
        let channels = filter.outputs;
        let [height, width] = filter.kernel;
        let places = (0..height * width).map(|tap| tap / width * self.row + tap % width * channels);
        let places: Vec<_> = places.collect();
        for (y, line) in self.out.chunks_exact_mut(self.width * channels).enumerate() {
            for (x, out) in line.chunks_exact_mut(channels).enumerate() {
                let at = y * filter.strides[0] * self.row + x * filter.strides[1] * channels;
                let input = &self.input[at..];
                out.copy_from_slice(&filter.bias[..channels]);
                let weights = filter.weights.chunks_exact(N * channels);
                for (places, weights) in places.as_chunks::<N>().0.iter().zip(weights) {
                    add_products(simd, out, input, places, weights);
                }
            }
        }
    }
}

/// Adds the products of N neighbours and their weights to each channel.
#[inline(always)]
fn add_products<S: Simd, const N: usize>(
    simd: S,
    out: &mut [f32],
    input: &[f32],
    places: &[usize; N],
    weights: &[f32],
) {
    /// Registers that are summed at once.
    const R: usize = 4;
    let channels = out.len();
    let from: [&[f32]; N] = std::array::from_fn(|n| &input[places[n]..][..channels]);
    let weights: [&[f32]; N] = std::array::from_fn(|n| &weights[n * channels..][..channels]);
    let from = from.map(S::as_simd_f32s);
    let weights = weights.map(S::as_simd_f32s);
    let (registers, rest) = S::as_mut_simd_f32s(out);
    let count = registers.len();
    let (a, w) = (from.map(|v| &v.0[..count]), weights.map(|v| &v.0[..count]));
    let (blocks, single) = registers.as_chunks_mut::<R>();
    let done = blocks.len() * R;
    for (block, out) in blocks.iter_mut().enumerate() {
        let mut sums = *out;
        for n in 0..N {
            let (a, w) = (&a[n][block * R..][..R], &w[n][block * R..][..R]);
            for r in 0..R {
                sums[r] = simd.mul_add_e_f32s(a[r], w[r], sums[r]);
            }
        }
        *out = sums;
    }
    for (i, out) in single.iter_mut().enumerate() {
        for n in 0..N {
            *out = simd.mul_add_e_f32s(a[n][done + i], w[n][done + i], *out);
        }
    }
    for (i, out) in rest.iter_mut().enumerate() {
        *out += (0..N).map(|n| from[n].1[i] * weights[n].1[i]).sum::<f32>();
    }
}

/// Outputs that fit into one or two registers, for rows of pixels.
struct Panel<'a, S: Simd> {
    filter: &'a Filter,
    /// Numbers in a row of the input.
    row: usize,
    /// The first output.
    from: usize,
    /// The part of the inputs of the kernel that is summed.
    terms: Range<usize>,
    weights: &'a [S::f32s],
    bias: &'a [S::f32s],
}

impl<S: Simd> Panel<'_, S> {
    /// `input` starts with the first row that the pixels see.
    #[inline(always)]
    fn run<const P: usize, const R: usize>(&self, simd: S, input: &[f32], line: &mut [f32]) {
        let width = line.len() / self.filter.outputs;
        let mut x = 0;
        while x + P <= width {
            self.pixels::<P, R>(simd, input, line, x);
            x += P;
        }
        while P > 8 && x + 8 <= width {
            self.pixels::<8, R>(simd, input, line, x);
            x += 8;
        }
        while x + 4 <= width {
            self.pixels::<4, R>(simd, input, line, x);
            x += 4;
        }
        while x + 2 <= width {
            self.pixels::<2, R>(simd, input, line, x);
            x += 2;
        }
        if x < width {
            self.pixels::<1, R>(simd, input, line, x);
        }
    }

    /// Adds the terms to the outputs of P pixels from `x` on.
    #[inline(always)]
    fn pixels<const P: usize, const R: usize>(
        &self,
        simd: S,
        input: &[f32],
        line: &mut [f32],
        x: usize,
    ) {
        let filter = self.filter;
        let count = (R * S::F32_LANES).min(filter.outputs - self.from);
        let mut sums = [std::array::from_fn(|r| self.bias[r]); P];
        if self.terms.start > 0 {
            for (p, sums) in sums.iter_mut().enumerate() {
                let out = &line[(x + p) * filter.outputs + self.from..][..count];
                for (sum, out) in sums.iter_mut().zip(out.chunks(S::F32_LANES)) {
                    *sum = match S::as_simd_f32s(out).0 {
                        [sum] => *sum,
                        _ => simd.partial_load_f32s(out),
                    };
                }
            }
        }
        self.add::<P, R>(simd, input, x, &mut sums);
        for (p, sums) in sums.into_iter().enumerate() {
            let out = &mut line[(x + p) * filter.outputs + self.from..][..count];
            for (out, sum) in out.chunks_mut(S::F32_LANES).zip(sums) {
                match S::as_mut_simd_f32s(out).0 {
                    [out] => *out = sum,
                    _ => simd.partial_store_f32s(out, sum),
                }
            }
        }
    }

    #[inline(always)]
    fn add<const P: usize, const R: usize>(
        &self,
        simd: S,
        input: &[f32],
        x: usize,
        sums: &mut [[S::f32s; R]; P],
    ) {
        let filter = self.filter;
        let length = filter.kernel[1] * filter.inputs;
        let step = filter.strides[1] * filter.inputs;
        let (weights, _) = self.weights.as_chunks::<R>();
        let mut own = *sums;
        let mut start = self.terms.start;
        while start < self.terms.end {
            let (row, column) = (start / length, start % length);
            let end = self.terms.end.min((row + 1) * length);
            let weights = &weights[start..end];
            let row = &input[row * self.row + column..];
            let from: [_; P] = std::array::from_fn(|p| &row[(x + p) * step..][..weights.len()]);
            for (k, weights) in weights.iter().enumerate() {
                for p in 0..P {
                    let value = simd.splat_f32s(from[p][k]);
                    for r in 0..R {
                        own[p][r] = simd.mul_add_e_f32s(value, weights[r], own[p][r]);
                    }
                }
            }
            start = end;
        }
        *sums = own;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random, but are always the same.
    fn numbers(count: usize, seed: u32) -> Vec<f32> {
        let mut state = seed;
        let next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as f32 / 65_536.0 - 0.5
        };
        std::iter::repeat_with(next).take(count).collect()
    }

    /// Checks a filter against the sum that defines a convolution.
    fn check(shape: [usize; 4], strides: [usize; 2], pads: [usize; 4], size: Size) {
        let [outputs, inputs, height, width] = shape;
        let is_deep = inputs == 1 && outputs > 1;
        let weights = numbers(shape.iter().product(), 1);
        let bias = numbers(outputs, 2);
        let input = numbers(size.len(), 3);
        let filter = Filter::new(shape, strides, pads, is_deep, &weights, &bias);
        let out_size = filter.output_size(size).expect("the picture fits");
        let mut out = vec![9.0; out_size.len()];
        filter.run(&input, size, &mut out, out_size, |out| {
            out.iter_mut().for_each(|value| *value += 1.0);
        });

        let pixel = |image: usize, y: usize, x: usize, channel: usize| {
            let (y, x) = (y.wrapping_sub(pads[0]), x.wrapping_sub(pads[1]));
            match y < size.height && x < size.width {
                true => {
                    input[((image * size.height + y) * size.width + x) * size.channels + channel]
                }
                false => 0.0,
            }
        };
        for (at, value) in out.iter().enumerate() {
            let (rest, output) = (at / outputs, at % outputs);
            let (rest, x) = (rest / out_size.width, rest % out_size.width);
            let (image, y) = (rest / out_size.height, rest % out_size.height);
            let mut sum = bias[output] + 1.0;
            for tap in 0..height * width {
                for input in 0..inputs {
                    let channel = if is_deep { output } else { input };
                    let (row, column) =
                        (y * strides[0] + tap / width, x * strides[1] + tap % width);
                    let weight = weights[(output * inputs + input) * height * width + tap];
                    sum += weight * pixel(image, row, column, channel);
                }
            }
            assert!(
                (sum - value).abs() < 1e-3,
                "{shape:?} at {at}: {value}, not {sum}"
            );
        }
    }

    #[test]
    fn filters_give_the_sums_of_a_convolution() {
        let size = |count, height, width, channels| Size {
            count,
            height,
            width,
            channels,
        };
        // Outputs that fill registers and that do not, more inputs than are
        // summed at once, and pictures that are worked on in several parts.
        check([37, 300, 1, 1], [1, 1], [0; 4], size(2, 7, 11, 300));
        check([5, 3, 3, 3], [2, 2], [1; 4], size(1, 9, 14, 3));
        check([48, 70, 3, 2], [1, 2], [0, 1, 2, 0], size(2, 8, 23, 70));
        check([16, 8, 2, 2], [1, 1], [0, 0, 1, 1], size(1, 150, 130, 8));
        check([75, 1, 3, 3], [1, 1], [1; 4], size(2, 10, 13, 75));
        check([70, 1, 5, 5], [2, 1], [2; 4], size(1, 60, 40, 70));
        check([9, 1, 1, 7], [1, 1], [0, 3, 0, 3], size(1, 4, 30, 9));
    }

    #[test]
    fn rows_times_a_matrix() {
        let filter = Filter::matrix(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 3);
        let mut out = [0.0; 6];
        filter.run_points(&[1.0, 0.0, 10.0, 1.0], &mut out, |_| {});
        assert_eq!(out, [1.0, 2.0, 3.0, 14.0, 25.0, 36.0]);
    }
}
