//! Reader for the layout definition of a diagram (ECMA-376 Part 1, 21.4). The
//! data of a diagram name the parts that its last program made from the
//! definition; this finds each of them there, with its algorithm, constraints
//! and shape.

use std::cell::Cell;
use std::collections::HashMap;

use foliarch_core::diagram::{
    Algorithm, Connector, ConnectorPoint, Constraint, DiagramNode, Direction, Relation, Route,
    Rule, Size,
};
use roxmltree::Node;

use super::super::drawing::child;
use super::super::xml::integer;

/// Most parts of a diagram that is arranged, and most links between them by
/// constraints.
const MAX_PARTS: usize = 2_000;
const MAX_LINKS: usize = 200_000;
/// Most points and elements that are looked at, and how many of them a letter
/// of a text that is shown counts for.
const MAX_WORK: usize = 50_000_000;
const WORK_FOR_LETTER: usize = 10;
/// Deepest nesting of points and of elements that is followed.
const MAX_DEPTH: usize = 64;

/// The points of a diagram, both its data and the parts made from them.
pub(super) struct Points<'n> {
    pub nodes: Vec<Node<'n, 'n>>,
    indexes: HashMap<&'n str, usize>,
    /// For each point those below it: the transition from it, the node itself
    /// and the transition to the next one.
    sequences: Vec<Vec<usize>>,
    parents: Vec<Option<usize>>,
    /// The parts below each part.
    parts: Vec<Vec<usize>>,
    /// The data that each part shows.
    pub shown: Vec<Vec<usize>>,
    /// Position of each data point when the whole tree is read.
    order: Vec<usize>,
    /// Depth of each data point.
    pub depths: Vec<usize>,
    /// Steps of work that are left.
    work: Cell<usize>,
}

fn name<'n>(n: Node<'n, 'n>) -> &'n str {
    n.tag_name().name()
}

pub(super) fn properties<'n>(point: Node<'n, 'n>) -> Option<Node<'n, 'n>> {
    child(point, "prSet")
}

impl<'n> Points<'n> {
    pub fn read(model: Node<'n, 'n>) -> Option<Self> {
        let list = child(model, "ptLst")?;
        let nodes: Vec<_> = list.children().filter(|n| name(*n) == "pt").collect();
        let identifiers = nodes.iter().enumerate();
        let indexes = identifiers.filter_map(|(i, n)| Some((n.attribute("modelId")?, i)));
        let indexes: HashMap<_, _> = indexes.collect();
        let count = nodes.len();
        let connections = child(model, "cxnLst").into_iter();
        let connections = connections.flat_map(|n| n.children());
        let mut connections: Vec<_> = connections.filter(|n| name(*n) == "cxn").collect();
        connections.sort_by_key(|n| n.attribute("srcOrd").and_then(integer).unwrap_or(0));
        let mut out = Self {
            nodes,
            sequences: vec![Vec::new(); count],
            parents: vec![None; count],
            parts: vec![Vec::new(); count],
            shown: vec![Vec::new(); count],
            order: vec![usize::MAX; count],
            depths: vec![0; count],
            work: Cell::new(MAX_WORK),
            indexes,
        };
        for n in connections {
            let point = |key| out.point(n.attribute(key)?);
            let (Some(from), Some(to)) = (point("srcId"), point("destId")) else {
                continue;
            };
            match n.attribute("type").unwrap_or("parOf") {
                "parOf" => {
                    let sequence = [point("parTransId"), Some(to), point("sibTransId")];
                    for point in sequence.into_iter().flatten() {
                        if out.parents[point].is_none() {
                            out.parents[point] = Some(from);
                            out.sequences[from].push(point);
                        }
                    }
                }
                "presParOf" => out.parts[from].push(to),
                "presOf" => out.shown[to].push(from),
                _ => {}
            }
        }
        let mut position = 0;
        let mut open: Vec<_> = out.document().into_iter().map(|root| (root, 0)).collect();
        while let Some((point, depth)) = open.pop() {
            if out.order[point] != usize::MAX {
                continue;
            }
            (out.order[point], out.depths[point]) = (position, depth);
            position += 1;
            open.extend(out.sequences[point].iter().rev().map(|n| (*n, depth + 1)));
        }
        for shown in &mut out.shown {
            shown.sort_by_key(|point| out.order[*point]);
            shown.dedup();
        }
        Some(out)
    }

    /// Counts work. Returns whether too much was done.
    fn is_exhausted(&self, steps: usize) -> bool {
        self.work.set(self.work.get().saturating_sub(steps));
        self.work.get() == 0
    }

    fn point(&self, id: &str) -> Option<usize> {
        self.indexes.get(id).copied()
    }

    fn kind(&self, point: usize) -> &'n str {
        self.nodes[point].attribute("type").unwrap_or("node")
    }

    fn document(&self) -> Option<usize> {
        (0..self.nodes.len()).find(|i| self.kind(*i) == "doc")
    }

    pub fn is_node(&self, point: usize) -> bool {
        matches!(self.kind(point), "node" | "asst")
    }

    /// Whether the diagram has any content.
    pub fn is_empty(&self) -> bool {
        !(0..self.nodes.len()).any(|i| self.is_node(i))
    }

    /// The data point that a part belongs to.
    fn origin(&self, part: usize) -> Option<usize> {
        self.point(properties(self.nodes[part])?.attribute("presAssocID")?)
    }

    fn part_name(&self, part: usize) -> &'n str {
        let properties = properties(self.nodes[part]);
        let name = properties.and_then(|n| n.attribute("presName"));
        name.unwrap_or_default()
    }

    /// Whether a part or one in it has content.
    fn shows(&self, part: usize) -> bool {
        !self.shown[part].is_empty() || !self.parts[part].is_empty()
    }

    /// The part that holds all others.
    fn root(&self) -> Option<usize> {
        let mut is_inside = vec![false; self.nodes.len()];
        for part in self.parts.iter().flatten() {
            is_inside[*part] = true;
        }
        let mut parts = (0..self.nodes.len()).filter(|i| self.kind(*i) == "pres" && !is_inside[*i]);
        parts.next().filter(|_| parts.next().is_none())
    }

    fn descendants(&self, point: usize, out: &mut Vec<usize>, depth: usize) {
        for next in &self.sequences[point] {
            out.push(*next);
            if depth < MAX_DEPTH {
                self.descendants(*next, out, depth + 1);
            }
        }
    }

    /// The points on an axis from another one, the nearest first.
    fn along(&self, point: usize, axis: &str) -> Vec<usize> {
        let mut out = Vec::new();
        if self.is_exhausted(1) {
            return out;
        }
        let siblings = || {
            let all = self.parents[point].map(|parent| &self.sequences[parent][..]);
            let all = all.unwrap_or_default();
            self.is_exhausted(all.len());
            all.split_at(all.iter().position(|p| *p == point).unwrap_or(all.len()))
        };
        match axis {
            "self" => out.push(point),
            "ch" => out.clone_from(&self.sequences[point]),
            "des" | "desOrSelf" => {
                if axis == "desOrSelf" {
                    out.push(point);
                }
                self.descendants(point, &mut out, 0);
            }
            "par" => out.extend(self.parents[point]),
            "ancst" | "ancstOrSelf" => {
                if axis == "ancstOrSelf" {
                    out.push(point);
                }
                let above = std::iter::successors(self.parents[point], |p| self.parents[*p]);
                out.extend(above.take(MAX_DEPTH));
            }
            "followSib" => out.extend(siblings().1.iter().skip(1)),
            "precedSib" => out.extend(siblings().0.iter().rev()),
            "root" => out.extend(self.document()),
            _ => {}
        }
        self.is_exhausted(out.len());
        out
    }

    fn is_of_kind(&self, point: usize, kind: &str) -> bool {
        let own = self.kind(point);
        match kind {
            "all" => true,
            "node" => matches!(own, "node" | "asst"),
            "norm" | "nonAsst" => own == "node",
            "nonNorm" => own != "node",
            _ => own == kind,
        }
    }

    /// The points that the attributes of `AG_IteratorAttributes` select.
    fn selected(&self, from: usize, n: Node<'n, 'n>) -> Vec<usize> {
        let list = |name| {
            let words = n.attribute(name).unwrap_or_default();
            words.split_whitespace().collect::<Vec<_>>()
        };
        let (kinds, starts, counts, steps) =
            (list("ptType"), list("st"), list("cnt"), list("step"));
        // Lists that are too short go on with the usual value.
        let number =
            |list: &[&str], i: usize, usual| list.get(i).and_then(|v| integer(v)).unwrap_or(usual);
        let mut points = vec![from];
        for (i, axis) in list("axis").into_iter().enumerate() {
            let kind = kinds.get(i).copied().unwrap_or("all");
            let (start, count) = (number(&starts, i, 1), number(&counts, i, 0));
            let step = number(&steps, i, 1).max(1) as usize;
            let mut next = Vec::new();
            for point in points {
                let mut found = self.along(point, axis);
                found.retain(|point| self.is_of_kind(*point, kind));
                let skipped = match start {
                    1.. => start as usize - 1,
                    // Counted from the end.
                    _ => found.len().saturating_sub(start.unsigned_abs() as usize),
                };
                let count = if count > 0 {
                    count as usize
                } else {
                    usize::MAX
                };
                next.extend(found.into_iter().skip(skipped).step_by(step).take(count));
                if next.len() > MAX_LINKS {
                    return next;
                }
            }
            points = next;
        }
        points
    }

    /// Position of a point among its siblings, and their number.
    fn position(&self, point: usize) -> (usize, usize) {
        let kind = self.kind(point);
        let siblings = self.parents[point].map(|parent| &self.sequences[parent][..]);
        let siblings = siblings.unwrap_or_default().iter();
        self.is_exhausted(siblings.len());
        let alike: Vec<_> = siblings.filter(|p| self.is_of_kind(**p, kind)).collect();
        let at = alike.iter().position(|p| **p == point).unwrap_or(0);
        (at + 1, alike.len().max(1))
    }
}

/// A layout definition with the points that it is applied to.
pub(super) struct Definition<'p, 'n> {
    root: Node<'n, 'n>,
    points: &'p Points<'n>,
    loops: HashMap<&'n str, Node<'n, 'n>>,
}

/// A part of the diagram that was found in the definition.
pub(super) struct Part<'n> {
    /// Its point.
    pub point: usize,
    /// Its layout node.
    pub definition: Node<'n, 'n>,
    /// Whether its algorithm sets text.
    pub is_text: bool,
    /// Parameters of its algorithm.
    pub parameters: HashMap<&'n str, &'n str>,
    /// Its `dgm:shape`.
    pub shape: Option<Node<'n, 'n>>,
}

impl<'p, 'n> Definition<'p, 'n> {
    pub fn new(root: Node<'n, 'n>, points: &'p Points<'n>) -> Self {
        let loops = root.descendants().filter(|n| name(*n) == "forEach");
        let loops = loops.filter_map(|n| Some((n.attribute("name")?, n)));
        Self {
            root,
            points,
            loops: loops.collect(),
        }
    }

    /// The parts and what the definition says about them. `None` if it does not
    /// match the data or has something unknown.
    pub fn parts(&self) -> Option<(Vec<Part<'n>>, Vec<DiagramNode>)> {
        let root = self.points.root()?;
        let definition = child(self.root, "layoutNode")?;
        // Parts from the root to the one that is read, for variables.
        let mut above: Vec<usize> = Vec::new();
        let (mut parts, mut nodes) = (Vec::new(), Vec::<DiagramNode>::new());
        let mut open = vec![(root, definition, 0, 0)];
        while let Some((point, definition, parent, depth)) = open.pop() {
            let shown = self.points.shown[point].iter();
            let texts = shown.filter_map(|n| child(self.points.nodes[*n], "t"));
            let letters: usize = texts.map(|n| n.range().len()).sum();
            let is_long = self.points.is_exhausted(WORK_FOR_LETTER * letters);
            if is_long || parts.len() >= MAX_PARTS || depth >= MAX_DEPTH {
                return None;
            }
            above.truncate(depth);
            above.push(point);
            let index = parts.len();
            if index > 0 {
                nodes[parent].children.push(index);
            }
            let content = self.content(definition, &above);
            let algorithm = content.iter().find(|n| name(**n) == "alg");
            let parameters = algorithm.into_iter().flat_map(|n| n.children());
            let parameters = parameters
                .filter_map(|n| Some((n.attribute("type")?, n.attribute("val")?)))
                .collect();
            nodes.push(DiagramNode {
                parent,
                name: self.points.part_name(point).to_owned(),
                is_transition: {
                    let origin = self.points.origin(point).map(|p| self.points.kind(p));
                    matches!(origin, Some("sibTrans" | "parTrans"))
                },
                algorithm: match algorithm {
                    // Rows that begin further in are unknown.
                    Some(n) if n.attribute("type") == Some("snake") && shifts(&content) => {
                        return None;
                    }
                    Some(n) => algorithm_of(n.attribute("type")?, &parameters)?,
                    None => Algorithm::Space,
                },
                first_on_top: match definition.attribute("chOrder") {
                    Some(order) => order == "t",
                    None => nodes.get(parent).is_some_and(|n| n.first_on_top),
                },
                ..Default::default()
            });
            let mut below = Vec::new();
            for part in &self.points.parts[point] {
                let wanted = self.points.part_name(*part);
                match self.find(&content, wanted, *part, &above) {
                    Some(found) => below.push((*part, found, index, depth + 1)),
                    // Only space that the definition does not want.
                    None if !self.points.shows(*part) => {}
                    None => return None,
                }
            }
            open.extend(below.into_iter().rev());
            parts.push(Part {
                point,
                definition,
                is_text: algorithm.and_then(|n| n.attribute("type")) == Some("tx"),
                parameters,
                shape: content.iter().copied().find(|n| name(*n) == "shape"),
            });
        }
        self.relate(&parts, &mut nodes)?;
        Some((parts, nodes))
    }

    /// The elements that apply to a part, without those of conditions that do not
    /// hold.
    fn content(&self, definition: Node<'n, 'n>, above: &[usize]) -> Vec<Node<'n, 'n>> {
        let part = above.last().copied().unwrap_or(0);
        let origin = self.points.origin(part);
        let mut out = Vec::new();
        self.unfold(definition, origin, above, 0, &mut out);
        out
    }

    fn unfold(
        &self,
        node: Node<'n, 'n>,
        origin: Option<usize>,
        above: &[usize],
        depth: usize,
        out: &mut Vec<Node<'n, 'n>>,
    ) {
        for n in node.children().filter(Node::is_element) {
            if self.points.is_exhausted(1) {
                return;
            }
            match name(n) {
                "choose" if depth < MAX_DEPTH => {
                    if let Some(branch) = self.branch(n, origin, above) {
                        self.unfold(branch, origin, above, depth + 1, out);
                    }
                }
                _ => out.push(n),
            }
        }
    }

    /// The branch of `dgm:choose` that applies.
    fn branch(
        &self,
        choose: Node<'n, 'n>,
        origin: Option<usize>,
        above: &[usize],
    ) -> Option<Node<'n, 'n>> {
        let mut branches = choose.children().filter(Node::is_element);
        branches.find(|n| name(*n) == "else" || self.holds(*n, origin, above))
    }

    fn holds(&self, n: Node<'n, 'n>, origin: Option<usize>, above: &[usize]) -> bool {
        let points = self.points;
        let expected = n.attribute("val").unwrap_or_default();
        let selected = || match origin {
            Some(origin) if n.attribute("axis").is_some_and(|v| v != "none") => {
                points.selected(origin, n)
            }
            _ => origin.into_iter().collect(),
        };
        let first = || selected().first().copied();
        let number = match n.attribute("func").unwrap_or_default() {
            "var" => {
                let value = self.variable(n.attribute("arg").unwrap_or_default(), above);
                return match n.attribute("op") {
                    Some("neq") => value != expected,
                    _ => value == expected,
                };
            }
            "cnt" => selected().len(),
            "pos" => first().map_or(0, |point| points.position(point).0),
            "revPos" => first().map_or(0, |point| {
                let (at, count) = points.position(point);
                count + 1 - at
            }),
            "posEven" => first().map_or(0, |p| usize::from(points.position(p).0.is_multiple_of(2))),
            "posOdd" => first().map_or(0, |p| usize::from(points.position(p).0 % 2 == 1)),
            "depth" => first().map_or(0, |point| points.depths[point]),
            // How many levels the points are on.
            "maxDepth" => {
                let depths = selected().into_iter().filter(|p| points.is_node(*p));
                let depths: Vec<_> = depths.map(|point| points.depths[point]).collect();
                let range = depths.iter().min().zip(depths.iter().max());
                range.map_or(0, |(low, high)| high - low + 1)
            }
            _ => return false,
        };
        let (number, expected) = (number as i32, integer(expected).unwrap_or(0));
        match n.attribute("op").unwrap_or("equ") {
            "neq" => number != expected,
            "gt" => number > expected,
            "lt" => number < expected,
            "gte" => number >= expected,
            "lte" => number <= expected,
            _ => number == expected,
        }
    }

    /// The value of a variable in the nearest part that sets it.
    fn variable(&self, wanted: &str, above: &[usize]) -> &'n str {
        let mut set = above.iter().rev().filter_map(|part| {
            let variables = child(properties(self.points.nodes[*part])?, "presLayoutVars")?;
            child(variables, wanted)
        });
        let value = set.next().and_then(|n| n.attribute("val"));
        value.unwrap_or(match wanted {
            "dir" => "norm",
            "hierBranch" => "std",
            "animLvl" | "animOne" => "none",
            "resizeHandles" => "rel",
            "chMax" | "chPref" => "-1",
            _ => "0",
        })
    }

    /// Looks for the layout node of a part among the content of the one that
    /// holds it.
    fn find(
        &self,
        content: &[Node<'n, 'n>],
        wanted: &str,
        part: usize,
        above: &[usize],
    ) -> Option<Node<'n, 'n>> {
        let origin = self.points.origin(part);
        // Conditions depend on the point that a loop has reached, which is that
        // of the part or one near it. If none holds, any will do.
        [true, false].into_iter().find_map(|is_strict| {
            let mut seen = Vec::new();
            let mut search = Search {
                definition: self,
                wanted,
                origin,
                above,
                is_strict,
                seen: &mut seen,
            };
            content.iter().find_map(|n| search.look(*n))
        })
    }

    /// Reads the constraints and rules of all parts.
    fn relate(&self, parts: &[Part<'n>], nodes: &mut [DiagramNode]) -> Option<()> {
        // The parts come in the order of the tree, so that those below one follow
        // it.
        let mut ends = vec![0; parts.len()];
        for index in (0..parts.len()).rev() {
            let last = nodes[index].children.last();
            ends[index] = last.map_or(index + 1, |last| ends[*last]);
        }
        let mut names = HashMap::<&str, Vec<usize>>::new();
        for (index, part) in parts.iter().enumerate() {
            let name = part.definition.attribute("name").unwrap_or_default();
            names.entry(name).or_default().push(index);
        }
        let mut links = 0;
        let mut above = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            while above
                .last()
                .is_some_and(|last: &usize| ends[*last] <= index)
            {
                above.pop();
            }
            above.push(index);
            let points: Vec<_> = above.iter().map(|i| parts[*i].point).collect();
            let content = self.content(part.definition, &points);
            let children = nodes[index].children.clone();
            let mut targets = |scope: &str, name: Option<&str>, kind: Option<&str>| {
                self.points.is_exhausted(children.len());
                let kind = kind.filter(|kind| *kind != "all");
                let is_wanted = |i: &usize| {
                    let origin = self.points.origin(parts[*i].point);
                    kind.is_none_or(|kind| origin.is_some_and(|p| self.points.is_of_kind(p, kind)))
                };
                let found: Vec<usize> = match (scope, name.filter(|name| !name.is_empty())) {
                    ("ch", Some(name)) => {
                        let is_named =
                            |i: &usize| parts[*i].definition.attribute("name") == Some(name);
                        children.iter().copied().filter(is_named).collect()
                    }
                    ("ch", None) => children.clone(),
                    ("des", Some(name)) => {
                        let all = names.get(name).map(|all| &all[..]).unwrap_or_default();
                        let is_below = |i: &usize| (index + 1..ends[index]).contains(i);
                        all.iter().copied().filter(is_below).collect()
                    }
                    ("des", None) => (index + 1..ends[index]).collect(),
                    _ => vec![index],
                };
                let found: Vec<_> = found.into_iter().filter(is_wanted).collect();
                links += found.len() + 1;
                found
            };
            let lists = |wanted: &'static str| {
                let lists = content.iter().filter(move |n| name(**n) == wanted);
                let items = lists.flat_map(|n| n.children());
                items.filter(Node::is_element).collect::<Vec<_>>()
            };
            let mut constraints: Vec<Constraint> = Vec::new();
            // Sizes of parts that this diagram does not have, which others follow.
            let mut absent = HashMap::new();
            for n in lists("constrLst") {
                let Some(size) = n.attribute("type").and_then(Size::from_name) else {
                    continue;
                };
                let of = targets(
                    n.attribute("for").unwrap_or("self"),
                    n.attribute("forName"),
                    n.attribute("ptType"),
                );
                let number = |name| {
                    let value: Option<f64> = n.attribute(name)?.parse().ok();
                    value.filter(|v| !v.is_nan())
                };
                let mut factor = number("fact").unwrap_or(1.0);
                let source = n.attribute("refType").filter(|v| *v != "none");
                let source = match source {
                    Some(size) => {
                        let from = targets(
                            n.attribute("refFor").unwrap_or("self"),
                            n.attribute("refForName"),
                            n.attribute("refPtType"),
                        );
                        let Some(size) = Size::from_name(size) else {
                            continue;
                        };
                        let other = n.attribute("refForName");
                        match (from.first(), absent.get(&(other, size))) {
                            (Some(from), _) => Some((*from, size)),
                            (None, Some((from, share))) => {
                                factor *= share;
                                Some(*from)
                            }
                            _ => continue,
                        }
                    }
                    None => None,
                };
                if of.is_empty() {
                    if let (Some(from), Some(own)) = (source, n.attribute("forName")) {
                        absent.insert((Some(own), size), (from, factor));
                    }
                    continue;
                }
                constraints.push(Constraint {
                    targets: of,
                    size,
                    relation: match n.attribute("op") {
                        Some("equ") => Relation::Same,
                        Some("lte") => Relation::AtMost,
                        Some("gte") => Relation::AtLeast,
                        _ => Relation::Is,
                    },
                    source,
                    factor,
                    value: number("val"),
                });
            }
            drop_contradictions(&mut constraints);
            let mut rules = Vec::new();
            for n in lists("ruleLst") {
                let Some(size) = n.attribute("type").and_then(Size::from_name) else {
                    continue;
                };
                let of = targets(
                    n.attribute("for").unwrap_or("self"),
                    n.attribute("forName"),
                    n.attribute("ptType"),
                );
                let limit = n.attribute("val").and_then(|v| v.parse().ok());
                rules.push(Rule {
                    targets: of,
                    size,
                    limit: limit.filter(|v: &f64| v.is_finite()),
                });
            }
            (nodes[index].constraints, nodes[index].rules) = (constraints, rules);
            if links > MAX_LINKS || self.points.is_exhausted(0) {
                return None;
            }
        }
        Some(())
    }
}

/// Whether the constraints among some elements move one row against the other.
fn shifts(content: &[Node]) -> bool {
    let lists = content.iter().filter(|n| name(**n) == "constrLst");
    let mut constraints = lists.flat_map(|n| n.children());
    constraints.any(|n| n.attribute("type") == Some("alignOff"))
}

/// Removes limits that leave only one value for a size which also has a value
/// of its own: Office keeps that one.
fn drop_contradictions(constraints: &mut Vec<Constraint>) {
    let is_pair = |a: &Constraint, b: &Constraint| {
        (a.relation, b.relation) == (Relation::AtMost, Relation::AtLeast)
            && (a.size, a.source, a.factor, &a.targets) == (b.size, b.source, b.factor, &b.targets)
    };
    let mut at = 1;
    while at + 1 < constraints.len() {
        let [own, most, least] = [at - 1, at, at + 1].map(|i| &constraints[i]);
        let has_value =
            own.relation == Relation::Is && (own.size, &own.targets) == (most.size, &most.targets);
        match has_value && is_pair(most, least) {
            true => drop(constraints.drain(at..at + 2)),
            false => at += 1,
        }
    }
}

/// A search for a layout node.
struct Search<'s, 'p, 'n> {
    definition: &'s Definition<'p, 'n>,
    wanted: &'s str,
    origin: Option<usize>,
    above: &'s [usize],
    /// Whether conditions count.
    is_strict: bool,
    /// Loops that were entered, which can refer to each other.
    seen: &'s mut Vec<Node<'n, 'n>>,
}

impl<'n> Search<'_, '_, 'n> {
    fn look(&mut self, n: Node<'n, 'n>) -> Option<Node<'n, 'n>> {
        if self.definition.points.is_exhausted(1) {
            return None;
        }
        match name(n) {
            "layoutNode" => (n.attribute("name") == Some(self.wanted)).then_some(n),
            "forEach" => {
                let other = n.attribute("ref").filter(|name| !name.is_empty());
                let n = match other {
                    Some(name) => *self.definition.loops.get(name)?,
                    None => n,
                };
                if self.seen.contains(&n) || self.seen.len() >= MAX_DEPTH {
                    return None;
                }
                self.seen.push(n);
                n.children().find_map(|n| self.look(n))
            }
            "choose" if self.is_strict => {
                let branch = self.definition.branch(n, self.origin, self.above)?;
                branch.children().find_map(|n| self.look(n))
            }
            "choose" | "if" | "else" => n.children().find_map(|n| self.look(n)),
            _ => None,
        }
    }
}

fn direction(value: Option<&str>) -> Direction {
    match value {
        Some("fromR") => Direction::Left,
        Some("fromT") => Direction::Down,
        Some("fromB") => Direction::Up,
        _ => Direction::Right,
    }
}

/// A position from 0 for left and top to 1 for right and bottom.
fn position(value: Option<&str>) -> f32 {
    match value {
        Some("l" | "t") => 0.0,
        Some("r" | "b") => 1.0,
        _ => 0.5,
    }
}

/// Reads an algorithm with its parameters, unless it is not known.
fn algorithm_of(kind: &str, parameters: &HashMap<&str, &str>) -> Option<Algorithm> {
    let get = |name| parameters.get(name).copied();
    let number = |name| {
        get(name)
            .and_then(|v| v.parse().ok())
            .filter(|v: &f32| v.is_finite())
    };
    Some(match kind {
        "composite" => Algorithm::Composite {
            ratio: number("ar").filter(|v| *v > 0.0),
            centered: ["horzAlign", "vertAlign"].map(|name| get(name) != Some("none")),
        },
        "sp" | "tx" => Algorithm::Space,
        "lin" => Algorithm::Linear {
            direction: direction(get("linDir")),
            align: ["horzAlign", "vertAlign"].map(|name| position(get(name))),
            node_align: ["nodeHorzAlign", "nodeVertAlign"].map(|name| position(get(name))),
        },
        "snake" => {
            let start = get("grDir").unwrap_or("tL");
            Algorithm::Snake {
                columns: get("flowDir") == Some("col"),
                from_end: [start.ends_with('R'), start.starts_with('b')],
                turns_back: get("contDir") == Some("revDir"),
                centered: get("off") == Some("ctr"),
                per_row: match get("bkpt") {
                    Some("fixed") => Some(number("bkPtFixedVal").unwrap_or(2.0).max(1.0) as usize),
                    _ => None,
                },
            }
        }
        "cycle" => Algorithm::Cycle {
            start: number("stAng").unwrap_or(0.0) % 360.0,
            span: number("spanAng").unwrap_or(360.0).clamp(-360.0, 360.0),
            turns: get("rotPath") == Some("alongPath"),
            has_center: get("ctrShpMap") == Some("fNode"),
        },
        "conn" => {
            let is_line = get("dim") == Some("1D");
            if get("connRout") == Some("curve") && !is_line {
                // A round arrow, whose circle no part has.
                return None;
            }
            let arrow = |name, usual| get(name).map_or(usual, |v| v == "arr");
            let end = |name| get(name).map(str::to_owned);
            Algorithm::Connector(Connector {
                ends: [end("srcNode"), end("dstNode")],
                points: ["begPts", "endPts"].map(|name| connector_points(get(name))),
                route: match get("connRout") {
                    Some("bend") => Route::Bent,
                    Some("curve" | "longCurve") => Route::Curved,
                    _ => Route::Straight,
                },
                is_line,
                arrows: [arrow("begSty", false), arrow("endSty", true)],
                bends_late: get("bendPt") == Some("end"),
            })
        }
        "hierRoot" => {
            let align = get("hierAlign").unwrap_or("tCtrCh");
            let (below, rest) = match align.split_at_checked(1)? {
                ("b", rest) => (Direction::Up, rest),
                ("l", rest) => (Direction::Right, rest),
                ("r", rest) => (Direction::Left, rest),
                (_, rest) => (Direction::Down, rest),
            };
            Algorithm::Root {
                below,
                align: match rest {
                    "L" | "T" => 0.0,
                    "R" | "B" => 1.0,
                    _ => 0.5,
                },
            }
        }
        "hierChild" => Algorithm::Branches {
            direction: direction(get("linDir")),
            align: match get("chAlign") {
                Some("r" | "b") => 1.0,
                _ => 0.0,
            },
            pairs: get("secLinDir").is_some_and(|v| v != "none"),
        },
        "pyra" => Algorithm::Pyramid {
            upside_down: get("linDir") == Some("fromT"),
            step: get("pyraLvlNode")?.to_owned(),
        },
        _ => return None,
    })
}

/// Reads `ST_ConnectorPoint`s, the places where a connector may start or end.
fn connector_points(names: Option<&str>) -> Vec<ConnectorPoint> {
    let names = names.unwrap_or("auto").split_whitespace().take(16);
    let points = names.map(|name| {
        Some(match name {
            "bCtr" => [0.5, 1.0],
            "tCtr" => [0.5, 0.0],
            "midL" => [0.0, 0.5],
            "midR" => [1.0, 0.5],
            "ctr" => [0.5, 0.5],
            "bL" => [0.0, 1.0],
            "bR" => [1.0, 1.0],
            "tL" => [0.0, 0.0],
            "tR" => [1.0, 0.0],
            _ => return None,
        })
    });
    points.collect()
}
