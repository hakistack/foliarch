//! The way of connectors for which a document does not store one.

use foliarch_core::drawing::PathCommand;

/// Distance that a connector goes straight away from a shape, in twips.
const AWAY: f64 = 283.5;

/// An edge of a shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Top,
    Right,
    Bottom,
    Left,
}

impl Edge {
    /// The edge of the usual glue point with this number.
    pub fn of_glue_point(number: u32) -> Option<Self> {
        Some(match number {
            0 => Self::Top,
            1 => Self::Right,
            2 => Self::Bottom,
            3 => Self::Left,
            _ => return None,
        })
    }

    /// The edge at which a line leaves a point to get to another one.
    pub fn towards([x1, y1]: [f64; 2], [x2, y2]: [f64; 2]) -> Self {
        let (x, y) = (x2 - x1, y2 - y1);
        match x.abs() > y.abs() {
            true if x > 0.0 => Self::Right,
            true => Self::Left,
            false if y > 0.0 => Self::Bottom,
            false => Self::Top,
        }
    }

    /// The middle of the edge of an area: left, top, width and height.
    pub fn middle(self, [x, y, width, height]: [f64; 4]) -> [f64; 2] {
        let [across, down] = self.direction();
        [
            x + width * (1.0 + across) / 2.0,
            y + height * (1.0 + down) / 2.0,
        ]
    }

    /// The direction away from the shape.
    fn direction(self) -> [f64; 2] {
        match self {
            Self::Top => [0.0, -1.0],
            Self::Right => [1.0, 0.0],
            Self::Bottom => [0.0, 1.0],
            Self::Left => [-1.0, 0.0],
        }
    }
}

/// The point near an edge to which a line goes straight from it.
pub(crate) fn away((at, edge): ([f64; 2], Edge)) -> [f64; 2] {
    moved_by(at, edge.direction(), AWAY)
}

fn moved_by([x, y]: [f64; 2], [across, down]: [f64; 2], distance: f64) -> [f64; 2] {
    [x + across * distance, y + down * distance]
}

/// A smooth line that leaves and arrives like one with these corners.
pub(crate) fn curve(corners: &[[f64; 2]]) -> Vec<PathCommand> {
    let point = |[x, y]: [f64; 2]| [x as f32, y as f32];
    // A place between two points; more than 1 is beyond the second one.
    let part = |a: [f64; 2], b: [f64; 2], share: f64| {
        [a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share]
    };
    let (Some(start), Some(end)) = (corners.first(), corners.last()) else {
        return Vec::new();
    };
    let mut out = vec![PathCommand::Move(point(*start))];
    match corners {
        [] | [_] | [_, _] => out.push(PathCommand::Line(point(*end))),
        [_, corner, _] => {
            let [a, b] = [start, end].map(|from| point(part(*from, *corner, 2.0 / 3.0)));
            out.push(PathCommand::Curve(a, b, point(*end)));
        }
        [_, first, last, _] => {
            let (a, b) = (part(*start, *first, 1.5), part(*end, *last, 1.5));
            out.push(PathCommand::Curve(point(a), point(b), point(*end)));
        }
        [_, inside @ .., _] => {
            // Through the middles of the parts between the corners.
            let mut before = part(*start, inside[0], 0.5);
            for pair in inside.windows(2) {
                let middle = part(pair[0], pair[1], 0.5);
                let control = part(pair[0], pair[1], 0.25);
                out.push(PathCommand::Curve(
                    point(before),
                    point(control),
                    point(middle),
                ));
                before = part(pair[0], pair[1], 0.75);
            }
            let last = part(*end, inside[inside.len() - 1], 0.5);
            out.push(PathCommand::Curve(point(before), point(last), point(*end)));
        }
    }
    out
}

/// The corners of a line with only right angles between two points at edges.
pub(crate) fn route(from: ([f64; 2], Edge), to: ([f64; 2], Edge)) -> Vec<[f64; 2]> {
    let ((start, first), (end, last)) = (from, to);
    let (out, back) = (first.direction(), last.direction());
    // How far a point is in the direction of the start.
    let along = |[x, y]: [f64; 2]| x * out[0] + y * out[1];
    let away = |at, direction| moved_by(at, direction, AWAY);
    // The same point at another distance in that direction.
    let moved = |[x, y]: [f64; 2], to: f64| match out[0] == 0.0 {
        true => [x, to * out[1]],
        false => [to * out[0], y],
    };
    let mut way = vec![start];
    match along(back) {
        // The shapes face each other, or turn their backs on each other.
        -1.0 => {
            let (a, b) = (away(start, out), away(end, back));
            if along(end) > along(start) {
                let middle = f64::midpoint(along(start), along(end));
                way.extend([moved(start, middle), moved(end, middle)]);
            } else {
                let middle = [f64::midpoint(a[0], b[0]), f64::midpoint(a[1], b[1])];
                let beside = |[x, y]: [f64; 2]| match out[0] == 0.0 {
                    true => [middle[0], y],
                    false => [x, middle[1]],
                };
                way.extend([a, beside(a), beside(b), b]);
            }
        }
        1.0 => {
            let far = along(start).max(along(end)) + AWAY;
            way.extend([moved(start, far), moved(end, far)]);
        }
        _ => {
            let corner = moved(start, along(end));
            let is_before_end =
                (corner[0] - end[0]) * back[0] + (corner[1] - end[1]) * back[1] >= 0.0;
            if along(end) > along(start) && is_before_end {
                way.push(corner);
            } else {
                // Around the shape at the end, instead of through it.
                let (a, b) = (away(start, out), away(end, back));
                way.extend([a, moved(b, along(a)), b]);
            }
        }
    }
    way.push(end);
    way
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every part is horizontal or vertical, and the line leaves both shapes
    /// on the right side.
    #[test]
    fn lines_have_right_angles_and_leave_from_their_edges() {
        let edges = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];
        let ends = [[4000.0, 1500.0], [-3000.0, 2500.0], [-900.0, -5000.0]];
        for first in edges {
            for last in edges {
                for end in ends {
                    let way = route(([0.0; 2], first), (end, last));
                    let case = format!("{first:?} {last:?} {end:?}: {way:?}");
                    assert_eq!((way[0], way[way.len() - 1]), ([0.0; 2], end), "{case}");
                    for pair in way.windows(2) {
                        let is_straight =
                            |axis: usize| (pair[0][axis] - pair[1][axis]).abs() < 1e-6;
                        assert!(is_straight(0) || is_straight(1), "{case}");
                    }
                    let leaves = |edge: Edge, from: [f64; 2], to: [f64; 2]| {
                        let [x, y] = edge.direction();
                        (to[0] - from[0]) * x + (to[1] - from[1]) * y > 0.0
                    };
                    assert!(leaves(first, way[0], way[1]), "{case}");
                    assert!(leaves(last, end, way[way.len() - 2]), "{case}");
                }
            }
        }
    }
}
