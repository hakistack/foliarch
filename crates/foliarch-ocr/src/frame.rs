//! Rectangles on a page that is turned so that most of its text is level.

use foliarch_core::scan::TextLine;

use crate::view::{Grid, View};

pub const X: usize = 0;
pub const Y: usize = 1;

/// A rectangle along the edges of the straightened page.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub low: [f32; 2],
    pub high: [f32; 2],
}

impl Frame {
    pub fn width(&self) -> f32 {
        self.high[X] - self.low[X]
    }

    pub fn height(&self) -> f32 {
        self.high[Y] - self.low[Y]
    }

    pub fn join(&mut self, other: &Self) {
        for axis in [X, Y] {
            self.low[axis] = self.low[axis].min(other.low[axis]);
            self.high[axis] = self.high[axis].max(other.high[axis]);
        }
    }

    /// How much two frames share of the smaller one, along an axis.
    pub fn overlap(&self, other: &Self, axis: usize) -> f32 {
        let shared = self.high[axis].min(other.high[axis]) - self.low[axis].max(other.low[axis]);
        let size = |frame: &Self| frame.high[axis] - frame.low[axis];
        shared / size(self).min(size(other)).max(1.0)
    }

    /// How much two frames share of the area of the smaller one.
    pub fn shares(&self, other: &Self) -> f32 {
        self.common(other) / self.area().min(other.area()).max(1.0)
    }

    pub fn area(&self) -> f32 {
        self.width().max(0.0) * self.height().max(0.0)
    }

    /// The area that two frames share.
    pub fn common(&self, other: &Self) -> f32 {
        let both = Self {
            low: [X, Y].map(|axis| self.low[axis].max(other.low[axis])),
            high: [X, Y].map(|axis| self.high[axis].min(other.high[axis])),
        };
        both.area()
    }

    pub fn is_above(&self, other: &Self) -> bool {
        self.low[Y] + self.high[Y] < other.low[Y] + other.high[Y]
    }
}

/// Turns places of a picture into those of the straightened page and back.
#[derive(Clone, Copy, Debug)]
pub struct Straight {
    /// Clockwise angle of the text in the picture, in degrees.
    pub angle: f32,
    sin: f32,
    cos: f32,
}

impl Straight {
    /// Takes the direction in which most of the text goes.
    pub fn new(lines: &[TextLine]) -> Self {
        let mut angles: Vec<_> = lines.iter().map(|line| (line.angle, line.length)).collect();
        angles.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut half = lines.iter().map(|line| line.length).sum::<f32>() / 2.0;
        let middle = angles.iter().find(|(_, length)| {
            half -= length;
            half <= 0.0
        });
        let angle = middle.map_or(0.0, |(angle, _)| *angle);
        let (sin, cos) = angle.to_radians().sin_cos();
        Self { angle, sin, cos }
    }

    pub fn place(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [x * self.cos + y * self.sin, y * self.cos - x * self.sin]
    }

    pub fn back(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [x * self.cos - y * self.sin, x * self.sin + y * self.cos]
    }

    /// The smallest rectangle around a whole picture.
    pub fn page(&self, view: &View) -> Frame {
        let [width, height] = [view.width as f32, view.height as f32];
        let corners = [[width, 0.0], [0.0, height], [width, height]];
        let mut page = Frame {
            low: [0.0; 2],
            high: [0.0; 2],
        };
        for corner in corners {
            let place = self.place(corner);
            page.join(&Frame {
                low: place,
                high: place,
            });
        }
        page
    }

    /// Squares of the straightened page, from a corner on.
    pub fn grid(&self, low: [f32; 2], step: [f32; 2], size: [usize; 2]) -> Grid {
        Grid {
            origin: self.back(low),
            right: [self.cos * step[X], self.sin * step[X]],
            down: [-self.sin * step[Y], self.cos * step[Y]],
            size,
        }
    }
}
