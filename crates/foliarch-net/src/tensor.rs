//! Numbers with a shape.

use crate::filter::Size;

#[derive(Clone, Debug, Default)]
pub struct Tensor {
    /// As ONNX has it. For pictures: how many, channels, height and width.
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
    /// The channels of a pixel are next to each other, although `shape` says
    /// that its columns are.
    pub is_picture: bool,
}

impl Tensor {
    pub fn plain(shape: Vec<usize>, data: Vec<f32>) -> Self {
        Self {
            shape,
            data,
            is_picture: false,
        }
    }

    pub fn picture(size: Size, data: Vec<f32>) -> Self {
        Self {
            shape: vec![size.count, size.channels, size.height, size.width],
            data,
            is_picture: true,
        }
    }

    /// The size of a batch of pictures.
    pub fn size(&self) -> Result<Size, String> {
        match (self.is_picture, &self.shape[..]) {
            (true, &[count, channels, height, width]) => Ok(Size {
                count,
                height,
                width,
                channels,
            }),
            _ => Err("needs pictures".into()),
        }
    }

    /// The lengths of the axes in the order of the numbers.
    pub fn axes(&self) -> Vec<usize> {
        match (self.is_picture, &self.shape[..]) {
            (true, &[n, c, h, w]) => vec![n, h, w, c],
            _ => self.shape.clone(),
        }
    }

    /// With the numbers of the last axis next to each other.
    pub fn into_plain(self) -> Self {
        if !self.is_picture {
            return self;
        }
        Self::plain(
            self.shape.clone(),
            permute(&self.data, &self.axes(), &[0, 3, 1, 2]),
        )
    }

    /// Four axes as pictures.
    pub fn to_picture(&self) -> Self {
        let data = match self.is_picture || self.shape[1..].iter().filter(|n| **n > 1).count() < 2 {
            true => self.data.clone(),
            false => permute(&self.data, &self.shape, &[0, 2, 3, 1]),
        };
        Self {
            shape: self.shape.clone(),
            data,
            is_picture: true,
        }
    }
}

/// Distances between the neighbours of each axis.
pub fn strides(shape: &[usize]) -> Vec<usize> {
    let mut out = vec![1; shape.len()];
    for axis in (1..shape.len()).rev() {
        out[axis - 1] = out[axis] * shape[axis];
    }
    out
}

/// Changes the order of the axes: the new axis `i` is the old one `order[i]`.
pub fn permute(data: &[f32], shape: &[usize], order: &[usize]) -> Vec<f32> {
    let old = strides(shape);
    let axes: Vec<_> = order
        .iter()
        .map(|axis| (shape[*axis], old[*axis]))
        .collect();
    let mut out = Vec::with_capacity(data.len());
    let Some((&(length, step), outer)) = axes.split_last() else {
        return data.to_vec();
    };
    walk(outer, 0, &mut |from| {
        out.extend((0..length).map(|i| data[from + i * step]));
    });
    out
}

/// Visits the start of every row, given lengths and distances of the axes.
pub fn walk(axes: &[(usize, usize)], from: usize, visit: &mut impl FnMut(usize)) {
    match axes.split_first() {
        None => visit(from),
        Some((&(length, step), inner)) => {
            for i in 0..length {
                walk(inner, from + i * step, visit);
            }
        }
    }
}

/// Memory that is used again.
#[derive(Default)]
pub struct Buffers(Vec<Vec<f32>>);

impl Buffers {
    /// Memory for some numbers, which still has old ones.
    pub fn take(&mut self, count: usize) -> Vec<f32> {
        let fits = self.0.iter().enumerate();
        let fits = fits.filter(|(_, buffer)| buffer.capacity() >= count);
        let best = fits.min_by_key(|(_, buffer)| buffer.capacity());
        match best.map(|(index, _)| index) {
            Some(index) => {
                let mut out = self.0.swap_remove(index);
                out.resize(count, 0.0);
                out
            }
            None => vec![0.0; count],
        }
    }

    pub fn give(&mut self, buffer: Vec<f32>) {
        self.0.push(buffer);
    }
}
