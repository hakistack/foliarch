//! Samples a picture on grids of other sizes and directions.

use foliarch_image::Raster;
use rayon::prelude::*;

/// A picture on white paper.
pub struct View {
    pub width: usize,
    pub height: usize,
    pixels: Pixels,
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

/// Most samples across a square, which is enough for 1200 dots per inch.
const MAX_SAMPLES: usize = 8;

impl View {
    pub fn new(picture: &Raster) -> Self {
        let on_white = |[r, g, b, a]: &[u8; 4]| {
            let paper = 255 - u32::from(*a);
            [r, g, b].map(|v| (u32::from(*v) * u32::from(*a) / 255 + paper) as u8)
        };
        let (width, height) = (picture.width as usize, picture.height as usize);
        let mut pixels: Vec<_> = picture.pixels.iter().map(on_white).collect();
        if noise(&pixels, width) > NOISE {
            pixels = smooth(&pixels, width, height);
        }
        let is_grey = pixels.iter().all(|[r, g, b]| r == g && g == b);
        Self {
            width,
            height,
            pixels: match is_grey {
                true => Pixels::Grey(pixels.iter().map(|[grey, ..]| [*grey]).collect()),
                false => Pixels::Colored(pixels),
            },
        }
    }

    /// The mean colour of every square, row by row. What is outside of the
    /// picture has the colour of its edge.
    pub fn sample(&self, grid: &Grid) -> Vec<[f32; 3]> {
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
        let step = |[x, y]: [f32; 2]| (x.hypot(y).round() as usize).clamp(1, MAX_SAMPLES);
        let (across, along) = (step(grid.right), step(grid.down));
        let share = 1.0 / (across * along) as f32;
        let [columns, rows] = grid.size;
        let mut out = vec![[0.0; 3]; columns * rows];
        let lines = out.par_chunks_mut(columns.max(1)).enumerate();
        lines.for_each(|(row, line)| {
            for (column, out) in line.iter_mut().enumerate() {
                let mut sum = [0.0; N];
                for j in 0..along {
                    let v = row as f32 + (j as f32 + 0.5) / along as f32;
                    for i in 0..across {
                        let u = column as f32 + (i as f32 + 0.5) / across as f32;
                        let at = |axis: usize| {
                            grid.origin[axis] + u * grid.right[axis] + v * grid.down[axis] - 0.5
                        };
                        let value = self.at(pixels, at(0), at(1));
                        for (sum, value) in sum.iter_mut().zip(value) {
                            *sum += value;
                        }
                    }
                }
                *out = color(sum.map(|v| v * share));
            }
        });
        out
    }

    /// The colour between the middles of four pixels.
    fn at<const N: usize>(&self, pixels: &[[u8; N]], x: f32, y: f32) -> [f32; N] {
        let x = x.clamp(0.0, (self.width - 1) as f32);
        let y = y.clamp(0.0, (self.height - 1) as f32);
        let (left, top) = (x as usize, y as usize);
        let (dx, dy) = (x - left as f32, y - top as f32);
        let right = (left + 1).min(self.width - 1);
        let bottom = (top + 1).min(self.height - 1) * self.width;
        let top = top * self.width;
        let pixel = |index: usize| pixels.get(index).copied().unwrap_or([255; N]);
        let [a, b, c, d] = [top + left, top + right, bottom + left, bottom + right].map(pixel);
        std::array::from_fn(|i| {
            let [a, b, c, d] = [a, b, c, d].map(|pixel| f32::from(pixel[i]));
            (a * (1.0 - dx) + b * dx) * (1.0 - dy) + (c * (1.0 - dx) + d * dx) * dy
        })
    }
}

/// How often the brightness jumps between two pixels of a row, as in the dots
/// with which scanners draw shades in black and white.
fn noise(pixels: &[[u8; 3]], width: usize) -> f32 {
    let bright = |[r, g, b]: [u8; 3]| r / 4 + g / 2 + b / 4;
    let jumps = pixels.chunks_exact(width.max(1)).flat_map(|row| {
        let pairs = row.iter().zip(row.iter().skip(1));
        pairs.filter(|(a, b)| bright(**a).abs_diff(bright(**b)) > CONTRAST)
    });
    jumps.count() as f32 / pixels.len().max(1) as f32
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
