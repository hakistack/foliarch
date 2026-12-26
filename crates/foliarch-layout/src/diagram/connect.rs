//! Arrows and lines between the parts of a diagram.

use foliarch_core::diagram::{Algorithm, Connector, ConnectorPoint, DiagramNode, Route, Size};
use foliarch_core::drawing::{
    DrawingContent, GroupItem, LineEnd, LineEndKind, PathCommand, Shape, ShapeOutline,
};
use foliarch_core::geometry::{Geometry, GeometryPath, WHOLE, preset};

use super::solve::Solver;
use super::{item, twips};

/// Parts of the distance between two shapes that stay free before and after an
/// arrow, as in the drawings that Office stores.
const PADDING: [f64; 2] = [0.22, 0.25];

/// A connector at its place.
pub(super) enum Connection {
    /// An arrow with an area: left, top, width and height before its turn.
    Arrow([f64; 4], f32, [bool; 2]),
    /// A line through these points.
    Line(Vec<PathPoint>, [bool; 2]),
}

/// A corner of a line, or the control points and the end of a curve.
pub(super) enum PathPoint {
    Corner([f64; 2]),
    Curve([[f64; 2]; 3]),
}

impl Solver<'_, '_, '_, '_> {
    /// Finds the place of every connector.
    pub fn connect(&mut self) {
        let nodes = self.nodes;
        for (index, node) in nodes.iter().enumerate() {
            if let Algorithm::Connector(connector) = &node.algorithm {
                self.connections[index] = self.connection(index, connector);
                if let Some(Connection::Arrow([x, y, width, height], turn, _)) =
                    self.connections[index]
                {
                    // Its text is where a right arrow has it.
                    let own = [width, height].map(|side| twips(side).0.max(1));
                    let text = preset("rightArrow", own, arrow_guides());
                    let [left, top, right, bottom] =
                        text.map_or(WHOLE, |shape| shape.text).map(f64::from);
                    let middle = [x + width / 2.0, y + height / 2.0];
                    let size = [(right - left) * width, (bottom - top) * height];
                    let off = [
                        ((left + right) / 2.0 - 0.5) * width,
                        ((top + bottom) / 2.0 - 0.5) * height,
                    ];
                    let (sin, cos) = f64::from(turn).to_radians().sin_cos();
                    let at = [
                        middle[0] + off[0] * cos - off[1] * sin,
                        middle[1] + off[0] * sin + off[1] * cos,
                    ];
                    for child in &node.children {
                        self.areas[*child] = [
                            at[0] - size[0] / 2.0,
                            at[1] - size[1] / 2.0,
                            size[0],
                            size[1],
                        ];
                        self.turns[*child] = turn;
                    }
                }
            }
        }
    }

    /// The first part with this name in another one, or the first with a shape.
    fn anchor(&self, part: usize, name: Option<&str>) -> Option<usize> {
        let mut open = vec![part];
        let mut found = None;
        while let Some(index) = open.pop() {
            let node = &self.nodes[index];
            if name.is_some_and(|name| node.name == name) {
                return Some(index);
            }
            if found.is_none() && node.shape.is_some() && !node.is_transition {
                found = Some(index);
                if name.is_none() {
                    break;
                }
            }
            open.extend(node.children.iter().rev());
        }
        found.or(Some(part))
    }

    /// The parts that a connector joins: its neighbours in a row or circle, or the
    /// root of a tree and the branch that follows it.
    fn joined(&self, index: usize, connector: &Connector) -> Option<[usize; 2]> {
        let parent = self.nodes[index].parent;
        let siblings = &self.nodes[parent].children;
        let at = siblings.iter().position(|n| *n == index)?;
        let is_shape = |n: &&usize| !self.nodes[**n].is_transition;
        let after = siblings[at..].iter().find(is_shape);
        let [from, to] = [&connector.ends[0], &connector.ends[1]].map(|name| name.as_deref());
        if let Algorithm::Branches { .. } = self.nodes[parent].algorithm {
            let root = self.nodes[parent].parent;
            let above = *self.nodes[root].children.first()?;
            return Some([self.anchor(above, from)?, self.anchor(*after?, to)?]);
        }
        let before = siblings[..at].iter().rfind(is_shape)?;
        // The last one of a circle leads to the first.
        let after = match after {
            Some(after) => after,
            None if matches!(self.nodes[parent].algorithm, Algorithm::Cycle { .. }) => {
                siblings.iter().find(is_shape)?
            }
            None => return None,
        };
        Some([self.anchor(*before, from)?, self.anchor(*after, to)?])
    }

    fn connection(&mut self, index: usize, connector: &Connector) -> Option<Connection> {
        let ends = self.joined(index, connector)?;
        if ends[0] == ends[1] {
            return None;
        }
        let middles = ends.map(|end| {
            let [x, y, width, height] = self.areas[end];
            [x + width / 2.0, y + height / 2.0]
        });
        // The candidates at both ends that are nearest to each other.
        let candidates = [0, 1].map(|side| {
            let points = connector.points[side].iter();
            let points = points.map(|point| self.point(ends[side], *point, middles, side));
            points.collect::<Vec<_>>()
        });
        let distance = |[a, b]: [[f64; 2]; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
        let pairs = candidates[0]
            .iter()
            .flat_map(|a| candidates[1].iter().map(|b| [*a, *b]));
        let [from, to] = pairs.min_by(|a, b| distance(*a).total_cmp(&distance(*b)))?;
        let length = distance([from, to]);
        if length < 1e-3 {
            return None;
        }
        let way = [(to[0] - from[0]) / length, (to[1] - from[1]) / length];
        self.know_length(index, length);
        let padding = [Size::StartPadding, Size::EndPadding].map(|size| self.value(index, size));
        let usual = if connector.is_line { [0.0; 2] } else { PADDING };
        let [before, after] =
            [0, 1].map(|side| padding[side].unwrap_or(usual[side] * length).max(0.0));
        if connector.is_line {
            let from = [from[0] + way[0] * before, from[1] + way[1] * before];
            let to = [to[0] - way[0] * after, to[1] - way[1] * after];
            let parent = self.nodes[index].parent;
            let points = match connector.route {
                Route::Straight => vec![PathPoint::Corner(from), PathPoint::Corner(to)],
                Route::Bent => {
                    let distance = self.value(index, Size::BendDistance);
                    bent(from, to, connector, distance)
                }
                Route::Curved => match self.nodes[parent].algorithm {
                    Algorithm::Cycle { span, .. } => arc(from, to, self.radius(parent), span),
                    _ => wave(from, to),
                },
            };
            return Some(Connection::Line(points, connector.arrows));
        }
        let (width, height) = (length - before - after, self.length(index, 1));
        if width <= 0.0 {
            return None;
        }
        let along = before + width / 2.0;
        let middle = [from[0] + way[0] * along, from[1] + way[1] * along];
        let turn = way[1].atan2(way[0]).to_degrees().rem_euclid(360.0) as f32;
        let area = [
            middle[0] - width / 2.0,
            middle[1] - height / 2.0,
            width,
            height,
        ];
        Some(Connection::Arrow(area, turn, connector.arrows))
    }

    /// A point on the edge of a part, where the way to the other one crosses it
    /// unless it is given.
    fn point(
        &self,
        part: usize,
        point: ConnectorPoint,
        middles: [[f64; 2]; 2],
        side: usize,
    ) -> [f64; 2] {
        let [x, y, width, height] = self.areas[part];
        if let Some([across, down]) = point {
            return [x + f64::from(across) * width, y + f64::from(down) * height];
        }
        let (own, other) = (middles[side], middles[1 - side]);
        let way = [other[0] - own[0], other[1] - own[1]];
        let length = way[0].hypot(way[1]).max(1e-6);
        let way = way.map(|v| v / length);
        let reach = self.reach(part, way);
        [own[0] + way[0] * reach, own[1] + way[1] * reach]
    }
}

fn arrow_guides() -> Vec<(&'static str, &'static str)> {
    vec![("adj1", "val 60000"), ("adj2", "val 50000")]
}

/// A line with right angles that leaves a side of a shape at `from`.
fn bent(
    from: [f64; 2],
    to: [f64; 2],
    connector: &Connector,
    distance: Option<f64>,
) -> Vec<PathPoint> {
    // It starts and ends upright or level, as the sides do where its ends are.
    let is_upright = |points: &[ConnectorPoint]| {
        let first = points.first().copied().flatten();
        first.is_none_or(|[x, _]| x == 0.5)
    };
    let [starts, ends] = [&connector.points[0], &connector.points[1]].map(|p| is_upright(p));
    let axis = usize::from(starts);
    let mut corners = vec![from];
    if starts == ends {
        let whole = to[axis] - from[axis];
        let part = distance.unwrap_or(whole.abs() / 2.0).min(whole.abs()) * whole.signum();
        let at = match connector.bends_late || distance.is_none() {
            true => to[axis] - part,
            false => from[axis] + part,
        };
        for end in [from, to] {
            let mut corner = end;
            corner[axis] = at;
            corners.push(corner);
        }
    } else {
        let mut corner = from;
        corner[axis] = to[axis];
        corners.push(corner);
    }
    corners.push(to);
    corners.into_iter().map(PathPoint::Corner).collect()
}

/// A part of the circle around which two shapes stand.
fn arc(from: [f64; 2], to: [f64; 2], radius: f64, span: f32) -> Vec<PathPoint> {
    let chord = [to[0] - from[0], to[1] - from[1]];
    let length = chord[0].hypot(chord[1]);
    let radius = radius.max(length / 2.0);
    let half = (length / 2.0 / radius).min(1.0).asin();
    // The handles of a cubic curve near an arc, which bulges outwards.
    let handle = 4.0 / 3.0 * (half / 2.0).tan() * radius;
    let way = chord.map(|v| v / length.max(1e-6));
    let side = if span < 0.0 { -1.0 } else { 1.0 };
    let outwards = [way[1] * side, -way[0] * side];
    let (sin, cos) = half.sin_cos();
    let first = [0, 1].map(|i| from[i] + (way[i] * cos + outwards[i] * sin) * handle);
    let second = [0, 1].map(|i| to[i] + (-way[i] * cos + outwards[i] * sin) * handle);
    vec![
        PathPoint::Corner(from),
        PathPoint::Curve([first, second, to]),
    ]
}

/// A curve that leaves and arrives level.
fn wave(from: [f64; 2], to: [f64; 2]) -> Vec<PathPoint> {
    let middle = (from[0] + to[0]) / 2.0;
    let handles = [[middle, from[1]], [middle, to[1]]];
    vec![
        PathPoint::Corner(from),
        PathPoint::Curve([handles[0], handles[1], to]),
    ]
}

/// The box around the points of a line: left, top, width, height.
fn bounds(points: &[PathPoint]) -> [f64; 4] {
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    let mut count = |point: &[f64; 2]| {
        for axis in [0, 1] {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    };
    for point in points {
        match point {
            PathPoint::Corner(point) => count(point),
            PathPoint::Curve(points) => points.iter().for_each(&mut count),
        }
    }
    // A level or upright line has no height or width of its own.
    let size = [0, 1].map(|axis| (high[axis] - low[axis]).max(0.05));
    [low[0], low[1], size[0], size[1]]
}

impl Connection {
    /// The connector with the colours of its part.
    pub fn draw(&self, node: &DiagramNode) -> Vec<GroupItem> {
        let shape = node.shape.as_ref().filter(|shape| !shape.hidden);
        let Some((shape, paint)) =
            shape.and_then(|shape| Some((shape, shape.paint.outlines.first()?)))
        else {
            return Vec::new();
        };
        match self {
            Self::Arrow([x, y, width, height], turn, ends) => {
                let name = match ends {
                    [true, true] => "leftRightArrow",
                    [true, false] => "leftArrow",
                    _ => "rightArrow",
                };
                // Another shape than an arrow can stand across the way.
                let (name, guides) = match &shape.preset {
                    Some(name) => (&**name, shape.guides()),
                    None => (name, arrow_guides()),
                };
                let is_across = (45.0..135.0).contains(&shape.rotation.rem_euclid(180.0));
                let area = match is_across {
                    true => [
                        x + (width - height) / 2.0,
                        y + (height - width) / 2.0,
                        *height,
                        *width,
                    ],
                    false => [*x, *y, *width, *height],
                };
                let own = [area[2], area[3]].map(|side| twips(side).0.max(1));
                let Some(geometry) = preset(name, own, guides) else {
                    return Vec::new();
                };
                let line = (paint.stroke, paint.ends);
                let content = DrawingContent::Shape(Shape {
                    outlines: geometry.outlines(paint.fill.as_ref(), line),
                    text: None,
                    halos: shape.paint.halos.clone(),
                });
                vec![item(content, area, *turn + shape.rotation)]
            }
            Self::Line(points, arrows) => {
                let area = bounds(points);
                let (low, size) = ([area[0], area[1]], [area[2], area[3]]);
                let part = |point: [f64; 2]| {
                    [0, 1].map(|axis| ((point[axis] - low[axis]) / size[axis]) as f32)
                };
                let steps = points.iter().enumerate().map(|(i, point)| match point {
                    PathPoint::Corner(point) if i == 0 => PathCommand::Move(part(*point)),
                    PathPoint::Corner(point) => PathCommand::Line(part(*point)),
                    PathPoint::Curve([a, b, c]) => PathCommand::Curve(part(*a), part(*b), part(*c)),
                });
                let head = LineEnd {
                    kind: LineEndKind::Open,
                    width: 3.0,
                    length: 3.0,
                };
                let ends = [0, 1].map(|i| paint.ends[i].or(arrows[i].then_some(head)));
                let geometry = Geometry {
                    paths: vec![GeometryPath {
                        steps: steps.collect(),
                        fill: None,
                        stroked: true,
                    }],
                    text: WHOLE,
                };
                let outlines: Vec<ShapeOutline> = geometry.outlines(None, (paint.stroke, ends));
                let content = DrawingContent::Shape(Shape {
                    outlines,
                    text: None,
                    halos: shape.paint.halos.clone(),
                });
                vec![item(content, area, 0.0)]
            }
        }
    }
}
