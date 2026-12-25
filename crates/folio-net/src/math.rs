//! Functions of single numbers, for many numbers at once. The compiler turns
//! the loops into the widest instructions that the processor has.

use pulp::{Arch, Simd, WithSimd};
use rayon::prelude::*;

/// Numbers that one thread works on.
const SHARE: usize = 64 * 1024;

/// Fills rows of numbers, on several threads when there are many numbers.
/// `fill` gets the number of the row and the row.
pub fn rows(data: &mut [f32], row: usize, fill: impl Fn(usize, &mut [f32]) + Sync) {
    let row = row.max(1);
    if data.len() > SHARE {
        let rows = data.par_chunks_mut(row).enumerate();
        rows.for_each(|(index, row)| fill(index, row));
    } else {
        let rows = data.chunks_mut(row).enumerate();
        rows.for_each(|(index, row)| fill(index, row));
    }
}

struct Each<'a, F> {
    data: &'a mut [f32],
    function: F,
}

impl<F: Fn(f32) -> f32> WithSimd for Each<'_, F> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) {
        for value in self.data {
            *value = (self.function)(*value);
        }
    }
}

/// Replaces each number.
pub fn each(data: &mut [f32], function: impl Fn(f32) -> f32 + Sync) {
    let run = |data: &mut [f32]| {
        let function = &function;
        Arch::new().dispatch(Each { data, function });
    };
    if data.len() > SHARE {
        data.par_chunks_mut(SHARE).for_each(run);
    } else {
        run(data);
    }
}

struct Pairs<'a, F> {
    data: &'a mut [f32],
    other: &'a [f32],
    function: F,
}

impl<F: Fn(f32, f32) -> f32> WithSimd for Pairs<'_, F> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) {
        for data in self.data.chunks_mut(self.other.len().max(1)) {
            for (value, other) in data.iter_mut().zip(self.other) {
                *value = (self.function)(*value, *other);
            }
        }
    }
}

/// Replaces each number with a function of it and another one. The others
/// start again when there are fewer of them.
pub fn pairs(data: &mut [f32], other: &[f32], function: impl Fn(f32, f32) -> f32 + Sync) {
    let run = |data: &mut [f32], other: &[f32]| {
        let function = &function;
        Arch::new().dispatch(Pairs {
            data,
            other,
            function,
        });
    };
    if data.len() <= SHARE || other.is_empty() {
        run(data, other);
    } else if data.len() == other.len() {
        let shares = data.par_chunks_mut(SHARE).zip(other.par_chunks(SHARE));
        shares.for_each(|(data, other)| run(data, other));
    } else {
        let share = SHARE.next_multiple_of(other.len());
        data.par_chunks_mut(share).for_each(|data| run(data, other));
    }
}

/// e to the power of x.
#[inline(always)]
pub fn exp(x: f32) -> f32 {
    // A number so large that adding it leaves whole numbers in the last bits.
    const ROUND: f32 = 12_582_912.0;
    let x = x.clamp(-87.0, 88.0);
    let shifted = x * std::f32::consts::LOG2_E + ROUND;
    let whole = shifted - ROUND;
    let rest = x - whole * 0.693_359_4 + whole * 2.121_944_4e-4;
    let power = f32::from_bits(shifted.to_bits().wrapping_add(127) << 23);
    let series = [1.0 / 120.0, 1.0 / 24.0, 1.0 / 6.0, 0.5, 1.0, 1.0];
    power * series.iter().fold(1.0 / 720.0, |sum, k| sum * rest + k)
}

/// The error function, by the formula 7.1.26 of Abramowitz and Stegun. It is
/// at most 1.5e-7 off.
#[inline(always)]
pub fn erf(x: f32) -> f32 {
    let size = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * size);
    let series = [-1.453_152_1, 1.421_413_8, -0.284_496_72, 0.254_829_6];
    let sum = series.iter().fold(1.061_405_4, |sum, k| sum * t + k) * t;
    (1.0 - sum * exp(-size * size)).copysign(x)
}

/// A number between 0 and 1 that grows with x.
#[inline(always)]
pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + exp(-x))
}

/// The number times the chance that a normal random number is smaller.
#[inline(always)]
pub fn gelu(x: f32) -> f32 {
    0.5 * x * (1.0 + erf(x * std::f32::consts::FRAC_1_SQRT_2))
}

struct Shares<'a>(&'a mut [f32]);

impl WithSimd for Shares<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _: S) {
        let most = self
            .0
            .iter()
            .fold(f32::MIN, |a, b| if *b > a { *b } else { a });
        for value in &mut *self.0 {
            *value = exp(*value - most);
        }
        let (chunks, rest) = self.0.as_chunks::<16>();
        let mut sums = [0.0; 16];
        for chunk in chunks {
            for (sum, value) in sums.iter_mut().zip(chunk) {
                *sum += value;
            }
        }
        let share = 1.0 / (sums.iter().sum::<f32>() + rest.iter().sum::<f32>());
        for value in self.0 {
            *value *= share;
        }
    }
}

/// Turns each row into chances that are 1 together.
pub fn softmax(data: &mut [f32], row: usize) {
    rows(data, row, |_, row| Arch::new().dispatch(Shares(row)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_are_close_to_their_exact_values() {
        for (x, expected) in [(0.0, 1.0), (1.0, 2.718_281_7), (-20.5, 1.250_152_9e-9)] {
            assert!((exp(x) / expected - 1.0).abs() < 1e-6, "exp {x}");
        }
        for (x, expected) in [(0.0, 0.0), (0.5, 0.520_499_9), (-1.5, -0.966_105_1)] {
            assert!((erf(x) - expected).abs() < 3e-7, "erf {x}");
        }
        let mut row = [1000.0, 1000.0, 999.0, -1000.0];
        softmax(&mut row, 4);
        assert!(
            (row[0] - 0.422_318_8).abs() < 1e-6 && row[3] < 1e-30,
            "{row:?}"
        );
    }
}
