//! Samples a picture on grids of other sizes and directions.

use std::sync::OnceLock;

use foliarch_image::Raster;
use rayon::prelude::*;

/// A picture on white paper.
pub struct View {
    pub width: usize,
    pub height: usize,
    pixels: Pixels,
    /// The same picture at half the size, when somebody needs it.
    half: OnceLock<Box<View>>,
}

/// Grey pictures need less work.
enum Pixels {
    Grey(Vec<[u8; 1]>),
    Colored(Vec<[u8; 3]>),
}

/// Squares of a grid over a picture: where its corner is and how far it is to
/// the next column and row, in pixels.
pub struct Grid {
    pub origin: [f32; 2],
    pub right: [f32; 2],
    pub down: [f32; 2],
    pub size: [usize; 2],
}

/// Share of pixels that differ a lot from the next one from which a picture is
/// noisy. That of pages with small print is half as big.
const NOISE: f32 = 0.08;
/// Difference of brightness between two such pixels.
const CONTRAST: u8 = 64;

/// Pixels across a square of a grid from which half of the picture is enough.
const COARSE: f32 = 4.0;

impl View {
    pub fn new(picture: &Raster) -> Self {
        let on_white = |[r, g, b, a]: &[u8; 4]| {
            let paper = 255 - u32::from(*a);
            [r, g, b].map(|v| (u32::from(*v) * u32::from(*a) / 255 + paper) as u8)
        };
        let (width, height) = (picture.width as usize, picture.height as usize);
        let mut pixels: Vec<_> = picture.pixels.par_iter().map(on_white).collect();
        if noise(&pixels, width) > NOISE {
            pixels = smooth(&pixels, width, height);
        }
        let is_grey = pixels.par_iter().all(|[r, g, b]| r == g && g == b);
        Self {
            width,
            height,
            pixels: match is_grey {
                true => Pixels::Grey(pixels.par_iter().map(|[grey, ..]| [*grey]).collect()),
                false => Pixels::Colored(pixels),
            },
            half: OnceLock::new(),
        }
    }

    fn half(&self) -> &View {
        self.half.get_or_init(|| {
            let (width, height) = (self.width, self.height);
            Box::new(View {
                width: width.div_ceil(2),
                height: height.div_ceil(2),
                pixels: match &self.pixels {
                    Pixels::Grey(pixels) => Pixels::Grey(halved(pixels, width, height)),
                    Pixels::Colored(pixels) => Pixels::Colored(halved(pixels, width, height)),
                },
                half: OnceLock::new(),
            })
        })
    }

    /// The mean colour of every square, row by row. What is outside of the
    /// picture has the colour of its edge.
    pub fn sample(&self, grid: &Grid) -> Vec<[f32; 3]> {
        if [grid.right, grid.down]
            .iter()
            .all(|[x, y]| x.hypot(*y) >= COARSE)
        {
            let [origin, right, down] =
                [grid.origin, grid.right, grid.down].map(|place| place.map(|v| v / 2.0));
            let size = grid.size;
            return self.half().sample(&Grid {
                origin,
                right,
                down,
                size,
            });
        }
        match &self.pixels {
            Pixels::Grey(pixels) => self.sample_from(pixels, grid, |[grey]| [grey; 3]),
            Pixels::Colored(pixels) => self.sample_from(pixels, grid, |color| color),
        }
    }

    fn sample_from<const N: usize>(
        &self,
        pixels: &[[u8; N]],
        grid: &Grid,
        color: impl Fn([f32; N]) -> [f32; 3] + Sync,
    ) -> Vec<[f32; 3]> {
        let step = |[x, y]: [f32; 2]| (x.hypot(y).round() as usize).max(1);
        let (across, along) = (step(grid.right), step(grid.down));
        let share = 1.0 / (across * along) as f32;
        let [columns, rows] = grid.size;
        let mut out = vec![[0.0; 3]; columns * rows];
        let lines = out.par_chunks_mut(columns.max(1)).enumerate();
        lines.for_each(|(row, line)| {
            let mut sums = vec![[0.0; N]; columns];
            for j in 0..along {
                let v = row as f32 + (j as f32 + 0.5) / along as f32;
                let start = [0, 1].map(|axis| grid.origin[axis] + v * grid.down[axis] - 0.5);
                for i in 0..across {
                    let shift = (i as f32 + 0.5) / across as f32;
                    self.add_samples(pixels, start, grid.right, shift, &mut sums);
                }
            }
            for (out, sum) in line.iter_mut().zip(sums) {
                *out = color(sum.map(|v| v * share));
            }
        });
        out
    }

    /// Adds the colours at places that are one step apart, of which the first is `shift`
    /// steps after the start.
    fn add_samples<const N: usize>(
        &self,
        pixels: &[[u8; N]],
        start: [f32; 2],
        step: [f32; 2],
        shift: f32,
        sums: &mut [[f32; N]],
    ) {
        let last = [self.width - 1, self.height - 1].map(|v| v as f32);
        for (column, sum) in sums.iter_mut().enumerate() {
            let u = column as f32 + shift;
            let [x, y] = [0, 1].map(|axis| (start[axis] + u * step[axis]).clamp(0.0, last[axis]));
            let (left, top) = (x as u32, y as u32);
            let (dx, dy) = (x - left as f32, y - top as f32);
            // Between the middles of four pixels.
            let from = top as usize * self.width + left as usize;
            let right = usize::from(x < last[0]);
            let below = if y < last[1] { self.width } else { 0 };
            let pixel = |index: usize| pixels.get(index).copied().unwrap_or([255; N]);
            let (a, b) = (pixel(from), pixel(from + right));
            let (c, d) = (pixel(from + below), pixel(from + below + right));
            for (i, sum) in sum.iter_mut().enumerate() {
                let [a, b, c, d] = [a[i], b[i], c[i], d[i]].map(f32::from);
                let (upper, lower) = (a + (b - a) * dx, c + (d - c) * dx);
                *sum += upper + (lower - upper) * dy;
            }
        }
    }
}

/// Gives four pixels their mean colour.
fn halved<const N: usize>(pixels: &[[u8; N]], width: usize, height: usize) -> Vec<[u8; N]> {
    let mut out = Vec::with_capacity(width.div_ceil(2) * height.div_ceil(2));
    for y in (0..height).step_by(2) {
        let rows = [y, (y + 1).min(height - 1)].map(|y| &pixels[y * width..][..width]);
        for x in (0..width).step_by(2) {
            let next = (x + 1).min(width - 1);
            let four = [rows[0][x], rows[0][next], rows[1][x], rows[1][next]];
            out.push(std::array::from_fn(|i| {
                let sum: u16 = four.iter().map(|pixel| u16::from(pixel[i])).sum();
                ((sum + 2) / 4) as u8
            }));
        }
    }
    out
}

/// How often the brightness jumps between two pixels of a row, as in the dots
/// with which scanners draw shades in black and white.
fn noise(pixels: &[[u8; 3]], width: usize) -> f32 {
    let bright = |[r, g, b]: [u8; 3]| r / 4 + g / 2 + b / 4;
    let jumps = pixels.par_chunks_exact(width.max(1)).map(|row| {
        let pairs = row.iter().zip(row.iter().skip(1));
        let jumps = pairs.filter(|(a, b)| bright(**a).abs_diff(bright(**b)) > CONTRAST);
        jumps.count()
    });
    jumps.sum::<usize>() as f32 / pixels.len().max(1) as f32
}

/// Gives every pixel the mean colour of the nine around it.
fn smooth(pixels: &[[u8; 3]], width: usize, height: usize) -> Vec<[u8; 3]> {
    let mut out = Vec::with_capacity(pixels.len());
    for y in 0..height {
        let rows = [y.saturating_sub(1), y, (y + 1).min(height - 1)];
        for x in 0..width {
            let columns = [x.saturating_sub(1), x, (x + 1).min(width - 1)];
            let mut sum = [0_u16; 3];
            for row in rows {
                for column in columns {
                    for (sum, value) in sum.iter_mut().zip(pixels[row * width + column]) {
                        *sum += u16::from(value);
                    }
                }
            }
            out.push(sum.map(|sum| (sum / 9) as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ramp from left to right, which has the same mean however it is sampled.
    #[test]
    fn a_coarse_grid_gives_the_mean_of_its_squares() {
        let (width, height) = (160, 96);
        let shade = |x: u32| [x as u8, x as u8, x as u8, 255];
        let picture = Raster {
            width,
            height,
            pixels: (0..width * height).map(|at| shade(at % width)).collect(),
        };
        let view = View::new(&picture);
        for side in [1, 3, 5, 16] {
            let size = [(width as usize) / side, (height as usize) / side];
            let step = side as f32;
            let grid = Grid {
                origin: [0.0; 2],
                right: [step, 0.0],
                down: [0.0, step],
                size,
            };
            for (at, [value, ..]) in view.sample(&grid).iter().enumerate() {
                let expected = ((at % size[0]) as f32 + 0.5) * step - 0.5;
                assert!(
                    (value - expected).abs() < 0.6,
                    "{side}: {value}, not {expected}"
                );
            }
        }
    }
}
