//! Sizes and places of the parts of a diagram.

use std::cell::Cell;
use std::collections::HashMap;

use foliarch_core::Result;
use foliarch_core::diagram::{
    Algorithm, Constraint, DiagramNode, DiagramText, Direction, Relation, Size, TextLevel,
};
use foliarch_core::word::{Block, Inline, TextDirection};

use super::connect::Connection;
use super::{FontSizes, MILLIMETRE, POINT};
use crate::flow::Flow;
use crate::shape::FieldValues;

/// The largest and the smallest font size that Office gives a text by itself, in
/// points.
const LARGEST: i32 = 65;
const SMALLEST: i32 = 5;
/// Size of list items compared with that of titles.
const ITEMS: f64 = 0.78;
/// Differences below this do not count, in millimetres.
const SLACK: f64 = 0.05;
/// How often sizes that depend on each other are computed.
const ROUNDS: usize = 3;
/// Most steps of work for a diagram. Parts in each other are arranged several
/// times, which multiplies with every level.
const MAX_WORK: usize = 20_000_000;
/// Steps that a letter counts for each time its text is laid out.
const WORK_FOR_LETTER: usize = 20;

const SIDES: [Size; 2] = [Size::Width, Size::Height];

pub(super) const MARGINS: [Size; 4] = [
    Size::LeftMargin,
    Size::TopMargin,
    Size::RightMargin,
    Size::BottomMargin,
];

/// How the names of the edges and their shifts are called on both axes.
const STARTS: [[Size; 2]; 2] = [[Size::Left, Size::LeftShift], [Size::Top, Size::TopShift]];
const MIDDLES: [[Size; 2]; 2] = [
    [Size::MiddleX, Size::MiddleXShift],
    [Size::MiddleY, Size::MiddleYShift],
];
const ENDS: [[Size; 2]; 2] = [
    [Size::Right, Size::RightShift],
    [Size::Bottom, Size::BottomShift],
];

/// A value and the part whose constraint set it.
type Value = Option<(f64, usize)>;

/// What is known about the parts of a diagram while they are arranged.
pub(super) struct Solver<'s, 'f, 'a, 'b> {
    flow: &'f mut Flow<'a, 'b>,
    pub nodes: &'s [DiagramNode],
    fields: FieldValues,
    size: [f64; 2],
    values: Vec<[Value; Size::COUNT]>,
    /// Whether an algorithm has decided the width and height.
    fixed: Vec<[bool; 2]>,
    /// Least height, because of the text or of parts that are as high.
    least: Vec<f64>,
    /// Heights without the limits that text may exceed.
    unlimited: Vec<f64>,
    /// How much the sizes shrink that a part gives to those far below it.
    shares: Vec<[f64; 2]>,
    /// Whether rows get the size of their content instead of shrinking it.
    is_open: bool,
    /// Places in the part around them.
    places: Vec<[f64; 2]>,
    /// Where the middle of the root of a branch is, across the branch.
    middles: Vec<f64>,
    /// Texts with the same size: for each part the group of titles and that of
    /// list items.
    groups: Vec<[usize; 2]>,
    /// Largest font size of each group.
    largest: Vec<i32>,
    /// Groups whose text is too large.
    failed: Vec<bool>,
    /// Heights and widths of texts that were laid out.
    measured: HashMap<(usize, FontSizes, i32), [i32; 2]>,
    /// Steps of work that are left.
    work: Cell<usize>,
    /// Final places and sizes: left, top, width, height.
    pub areas: Vec<[f64; 4]>,
    /// Angles by which parts turn with their place.
    pub turns: Vec<f32>,
    pub connections: Vec<Option<Connection>>,
    /// How far the sides of steps of a pyramid lean, in parts of the shorter
    /// side, as the adjustment of a trapezoid.
    pub slants: Vec<Option<f64>>,
}

impl<'s, 'f, 'a, 'b> Solver<'s, 'f, 'a, 'b> {
    pub fn new(
        flow: &'f mut Flow<'a, 'b>,
        nodes: &'s [DiagramNode],
        size: [f64; 2],
        fields: FieldValues,
    ) -> Self {
        let count = nodes.len();
        Self {
            flow,
            nodes,
            fields,
            size,
            values: vec![[None; Size::COUNT]; count],
            fixed: vec![[false; 2]; count],
            least: vec![0.0; count],
            unlimited: vec![0.0; count],
            shares: vec![[1.0; 2]; count],
            is_open: false,
            places: vec![[0.0; 2]; count],
            middles: vec![0.0; count],
            groups: groups(nodes),
            largest: vec![LARGEST; 2 * count],
            failed: vec![false; 2 * count],
            measured: HashMap::new(),
            work: Cell::new(MAX_WORK),
            areas: vec![[0.0; 4]; count],
            turns: vec![0.0; count],
            connections: nodes.iter().map(|_| None).collect(),
            slants: vec![None; count],
        }
    }

    /// Counts work. Returns whether too much was done.
    fn is_exhausted(&self, steps: usize) -> bool {
        self.work.set(self.work.get().saturating_sub(steps));
        self.work.get() == 0
    }

    /// Finds the largest font sizes with which everything fits.
    pub fn solve(&mut self) -> Result<()> {
        self.arrange()?;
        let mut open = self.failed.clone();
        let count = open.len();
        let (mut low, mut high) = (vec![SMALLEST; count], vec![LARGEST - 1; count]);
        while (0..count).any(|i| open[i] && low[i] < high[i]) && !self.is_exhausted(count) {
            for i in (0..count).filter(|i| open[*i]) {
                self.largest[i] = (low[i] + high[i] + 1) / 2;
            }
            self.arrange()?;
            for i in 0..count {
                if open[i] && low[i] < high[i] {
                    match self.failed[i] {
                        true => high[i] = self.largest[i] - 1,
                        false => low[i] = self.largest[i],
                    }
                } else if self.failed[i] && !open[i] {
                    // Another text got smaller and left this one less room.
                    open[i] = true;
                }
            }
        }
        for i in (0..count).filter(|i| open[*i]) {
            self.largest[i] = low[i];
        }
        self.arrange()?;
        self.connect();
        Ok(())
    }

    /// Computes all sizes and places for the present font sizes.
    fn arrange(&mut self) -> Result<()> {
        // Clearing all values takes time, too.
        self.is_exhausted(Size::COUNT * self.nodes.len());
        self.least.fill(0.0);
        for round in 0..ROUNDS {
            self.values.fill([None; Size::COUNT]);
            self.fixed.fill([false; 2]);
            self.failed.fill(false);
            self.shares.fill([1.0; 2]);
            for (axis, side) in SIDES.into_iter().enumerate() {
                self.values[0][side as usize] = Some((self.size[axis], usize::MAX));
            }
            self.visit(0)?;
            if round + 1 == ROUNDS || !self.equalize() {
                break;
            }
        }
        self.settle();
        for index in 0..self.nodes.len() {
            self.check_text(index)?;
        }
        Ok(())
    }

    /// Makes parts as high as others that have to be. Returns whether some were
    /// not.
    fn equalize(&mut self) -> bool {
        let mut has_changed = false;
        for constraint in self.nodes.iter().flat_map(|node| &node.constraints) {
            if (constraint.relation, constraint.size) != (Relation::Same, Size::Height) {
                continue;
            }
            let targets = constraint.targets.iter().copied();
            let grown = targets.clone().map(|i| self.least[i]);
            let highest = grown.fold(0.0, f64::max);
            for target in targets {
                if self.least[target] + SLACK < highest {
                    self.least[target] = highest;
                    has_changed = true;
                }
            }
        }
        has_changed
    }

    /// Computes the final place of every part from those of the parts around it.
    fn settle(&mut self) {
        for (index, node) in self.nodes.iter().enumerate() {
            let size = [0, 1].map(|axis| self.length(index, axis));
            let [x, y] = match index {
                // A whole with fixed proportions is in the middle.
                0 => [0, 1].map(|axis| (self.size[axis] - size[axis]) / 2.0),
                _ => [0, 1].map(|axis| self.places[index][axis] + self.areas[node.parent][axis]),
            };
            self.areas[index] = [x, y, size[0], size[1]];
        }
        // What the user moved stays inside of the diagram.
        let mut moves = vec![[0.0; 2]; self.nodes.len()];
        for (index, node) in self.nodes.iter().enumerate() {
            if (node.shift, node.neighbor_shift) == ([0.0; 2], [0.0; 2]) {
                continue;
            }
            let parent = &self.nodes[node.parent];
            for axis in [0, 1] {
                let [start, side] = [axis, axis + 2].map(|i| self.areas[index][i]);
                let own = side / f64::from(node.scale[axis]).max(0.01);
                // The next part in a row is the measure for its direction.
                let next = match parent.algorithm {
                    Algorithm::Linear { direction, .. } if direction.axis() == axis => {
                        let mut siblings = parent.children.iter().skip_while(|n| **n != index);
                        siblings.nth(1).map(|next| self.length(*next, axis))
                    }
                    _ => None,
                };
                let next = next.filter(|side| *side > SLACK).unwrap_or(own);
                let moved = start
                    + f64::from(node.shift[axis]) * own
                    + f64::from(node.neighbor_shift[axis]) * next;
                moves[index][axis] = moved.min(self.size[axis] - side).max(0.0) - start;
            }
        }
        for (index, node) in self.nodes.iter().enumerate() {
            for axis in [0, 1] {
                self.areas[index][axis] += moves[node.leader.unwrap_or(index)][axis];
            }
        }
    }

    // Values

    /// A size, position or distance, without a default.
    pub fn value(&self, index: usize, size: Size) -> Option<f64> {
        self.values[index][size as usize].map(|(value, _)| value)
    }

    fn put(&mut self, index: usize, size: Size, value: f64, setter: usize) {
        self.values[index][size as usize] = Some((value, setter));
    }

    /// The distance between the edges of a part, if both are given.
    fn between(&self, index: usize, axis: usize) -> Option<f64> {
        let [start, end] = [STARTS, ENDS].map(|names| self.edge(index, names[axis]));
        Some((end? - start?).max(0.0))
    }

    /// The room that a part gets along an axis.
    fn slot(&self, index: usize, axis: usize) -> f64 {
        let change = [Size::WidthChange, Size::HeightChange][axis];
        let own = self.value(index, SIDES[axis]);
        let own = own.map(|side| side + self.value(index, change).unwrap_or(0.0));
        let own = own.or_else(|| self.between(index, axis));
        own.unwrap_or_else(|| self.usual(index, axis))
    }

    /// Width or height without the change that the user made.
    fn natural(&self, index: usize, axis: usize) -> f64 {
        // Sizes can depend on those of all parts around, in two ways each.
        if self.is_exhausted(1) {
            return 0.0;
        }
        match self.nodes[index].algorithm {
            Algorithm::Composite {
                ratio: Some(ratio), ..
            } => {
                let ratio = f64::from(ratio);
                let width = self.slot(index, 0).min(self.slot(index, 1) * ratio);
                if axis == 0 { width } else { width / ratio }
            }
            _ => self.slot(index, axis),
        }
    }

    /// The size of a part without any constraint for it.
    fn usual(&self, index: usize, axis: usize) -> f64 {
        let node = &self.nodes[index];
        let is_space = node.algorithm == Algorithm::Space && node.text.is_none();
        let is_empty = node.shape.as_ref().is_none_or(|shape| shape.hidden);
        match index == 0 || (is_space && is_empty) {
            true => 0.0,
            false => self.length(node.parent, axis),
        }
    }

    /// Width or height as it is drawn.
    pub fn length(&self, index: usize, axis: usize) -> f64 {
        self.natural(index, axis) * f64::from(self.nodes[index].scale[axis])
    }

    fn edge(&self, index: usize, [size, shift]: [Size; 2]) -> Option<f64> {
        Some(self.value(index, size)? + self.value(index, shift).unwrap_or(0.0))
    }

    /// Where a part starts according to its constraints.
    fn start(&self, index: usize, axis: usize) -> f64 {
        self.start_of(index, axis, self.natural(index, axis))
    }

    /// Where a part of this size starts according to its constraints.
    fn start_of(&self, index: usize, axis: usize, side: f64) -> f64 {
        self.edge(index, STARTS[axis])
            .or_else(|| Some(self.edge(index, ENDS[axis])? - side))
            .or_else(|| Some(self.edge(index, MIDDLES[axis])? - side / 2.0))
            .unwrap_or(0.0)
    }

    /// The value that a constraint refers to.
    fn source(&self, index: usize, size: Size, is_around: bool) -> Option<f64> {
        for axis in [0, 1] {
            let side = || self.natural(index, axis);
            if size == SIDES[axis] {
                // What is added to one part does not count for others.
                let change = [Size::WidthChange, Size::HeightChange][axis];
                return Some(match is_around {
                    true => self.length(index, axis),
                    false => side() - self.value(index, change).unwrap_or(0.0),
                });
            }
            if size == STARTS[axis][0] {
                return Some(self.start(index, axis));
            }
            if size == MIDDLES[axis][0] {
                return Some(self.start(index, axis) + side() / 2.0);
            }
            if size == ENDS[axis][0] {
                return Some(self.start(index, axis) + side());
            }
        }
        match size {
            Size::PrimaryFont => Some(f64::from(self.sizes(index)[0])),
            Size::SecondaryFont => Some(f64::from(self.sizes(index)[1])),
            _ => self.value(index, size),
        }
    }

    /// Font sizes of a part.
    pub fn sizes(&self, index: usize) -> FontSizes {
        let most = self.groups[index].map(|group| f64::from(self.largest[group]));
        let title = self.value(index, Size::PrimaryFont);
        let item = self.value(index, Size::SecondaryFont);
        let title = title.unwrap_or(most[0]).min(most[0]);
        let item = item.unwrap_or(title * ITEMS).min(most[1]);
        // Not 24 for a value just below 25.
        [title, item].map(|size| ((size + 0.001).floor() as i32).max(1))
    }

    /// The font size that the user gave the text of a part, in points.
    pub fn fixed_size(&self, index: usize) -> Option<f64> {
        let text = self.nodes[index].text.as_ref()?;
        let blocks = text.blocks.iter().zip(&text.levels);
        let runs = blocks.filter_map(|(block, level)| match block {
            Block::Paragraph(paragraph) if *level == TextLevel::Fixed => Some(&paragraph.runs),
            _ => None,
        });
        let sizes = runs.flatten().filter_map(|run| run.props.size);
        Some(f64::from(sizes.max()?.0) / POINT)
    }

    /// Applies the constraints of a part to itself and to those in it.
    fn apply(&mut self, index: usize) {
        let nodes = self.nodes;
        // Some refer to values that others set later.
        for _ in 0..2 {
            for constraint in &nodes[index].constraints {
                if self.is_exhausted(1 + constraint.targets.len()) {
                    return;
                }
                let axis = SIDES.iter().position(|side| *side == constraint.size);
                let share = axis.map_or(1.0, |axis| self.shares[index][axis]);
                for target in &constraint.targets {
                    let value = match constraint.source {
                        Some((source, size)) => {
                            let is_around = source == index && *target != index;
                            let share = if is_around { share } else { 1.0 };
                            let is_margin = MARGINS.contains(&constraint.size);
                            let fixed = self.fixed_size(source).filter(|_| {
                                is_margin && matches!(size, Size::PrimaryFont | Size::SecondaryFont)
                            });
                            let value = fixed.or_else(|| self.source(source, size, is_around));
                            value.map(|value| value * constraint.factor * share)
                        }
                        // A line that is level says so with an empty height.
                        None if axis.is_some()
                            && constraint.relation == Relation::Is
                            && nodes[*target].parent == index =>
                        {
                            let is_known = self.values[*target][constraint.size as usize].is_some();
                            constraint.value.or((!is_known).then_some(0.0))
                        }
                        None => constraint.value.or_else(|| nothing(constraint)),
                    };
                    if let Some(value) = value.filter(|v| v.is_finite()) {
                        self.set(*target, constraint, value, index);
                    }
                }
            }
        }
    }

    fn set(&mut self, target: usize, constraint: &Constraint, value: f64, setter: usize) {
        let size = constraint.size;
        let axis = SIDES.iter().position(|side| *side == size);
        if axis.is_some_and(|axis| self.fixed[target][axis]) {
            return;
        }
        let old = self.values[target][size as usize];
        let mut value = match (constraint.relation, old) {
            // A part decides its own size only if no other one does.
            (Relation::Is | Relation::Same, Some((_, other)))
                if axis.is_some() && target == setter && other != setter =>
            {
                return;
            }
            // Two edges say how long a part is without a limit.
            (Relation::AtMost | Relation::AtLeast, None) => {
                let between = axis.and_then(|axis| self.between(target, axis));
                match (between, constraint.relation) {
                    (Some(side), Relation::AtMost) => side.min(value),
                    (Some(side), _) => side.max(value),
                    _ => value,
                }
            }
            (Relation::AtMost, Some((old, _))) => old.min(value),
            (Relation::AtLeast, Some((old, _))) => old.max(value),
            _ => value,
        };
        if axis == Some(1) {
            if constraint.relation != Relation::AtMost {
                self.unlimited[target] = value;
            }
            if self.least[target] > 0.0 {
                value = value.max(self.least[target]);
            }
        }
        // Where the sides of a part are equal, a limit counts for both.
        if constraint.relation == Relation::AtMost
            && axis == Some(1)
            && let Some((width, by)) = self.values[target][Size::Width as usize]
            && width > value
            && !self.fixed[target][0]
            && self.is_square(target)
        {
            self.put(target, Size::Width, value, by);
        }
        let setter = match (constraint.relation, old) {
            (Relation::AtMost | Relation::AtLeast, Some((_, other))) => other,
            _ => setter,
        };
        self.put(target, size, value, setter);
    }

    /// Whether a constraint makes a part as high as it is wide.
    fn is_square(&self, index: usize) -> bool {
        let parent = &self.nodes[self.nodes[index].parent];
        self.is_exhausted(parent.constraints.len());
        parent.constraints.iter().any(|constraint| {
            (constraint.size, constraint.relation) == (Size::Height, Relation::Same)
                && constraint.source == Some((index, Size::Width))
                && constraint.factor == 1.0
        })
    }

    /// Computes what depends on the length of a connector.
    pub fn know_length(&mut self, index: usize, length: f64) {
        self.put(index, Size::ConnectorLength, length, usize::MAX);
        self.apply(index);
    }

    /// Radius of the circle in a part.
    pub fn radius(&self, index: usize) -> f64 {
        self.middles[index]
    }

    /// Decides a width or height.
    fn fix(&mut self, index: usize, axis: usize, value: f64) {
        self.put(index, SIDES[axis], value.max(0.0), usize::MAX);
        self.fixed[index][axis] = true;
    }

    // Algorithms

    fn visit(&mut self, index: usize) -> Result<()> {
        let nodes = self.nodes;
        let node = &nodes[index];
        if self.is_exhausted(1) {
            return Ok(());
        }
        self.apply(index);
        match &node.algorithm {
            Algorithm::Space => self.grow_text(index)?,
            Algorithm::Connector(_) => self.visit_all(index)?,
            Algorithm::Composite { centered, .. } => self.composite(index, *centered)?,
            Algorithm::Linear {
                direction,
                align,
                node_align,
            } => self.linear(index, *direction, *align, *node_align)?,
            Algorithm::Snake { .. } => self.snake(index)?,
            Algorithm::Cycle { .. } => self.cycle(index)?,
            Algorithm::Root { .. } | Algorithm::Branches { .. } => self.tree(index)?,
            Algorithm::Pyramid { upside_down, step } => self.pyramid(index, *upside_down, step)?,
        }
        self.check_room(index);
        Ok(())
    }

    fn visit_all(&mut self, index: usize) -> Result<()> {
        let nodes = self.nodes;
        nodes[index]
            .children
            .iter()
            .try_for_each(|n| self.visit(*n))
    }

    /// Whether a part gets as high as its content.
    fn grows(&self, index: usize) -> bool {
        let mut rules = self.nodes[index].rules.iter();
        rules.any(|r| r.size == Size::Height && r.limit.is_none() && r.targets == [index])
    }

    /// Makes a part high enough for its text, if a rule says so.
    fn grow_text(&mut self, index: usize) -> Result<()> {
        if self.nodes[index].text.is_none() || !self.grows(index) {
            return Ok(());
        }
        let size = [0, 1].map(|axis| self.length(index, axis));
        let (_, area) = self.outline(index, size);
        let around = f64::from(1.0 - (area[3] - area[1])) * size[1];
        let inner = [
            size[0] * f64::from(area[2] - area[0]),
            size[1] * f64::from(area[3] - area[1]),
        ];
        let [_, height] = self.text_needs(index, inner)?;
        let needed = height + around;
        if needed > size[1] + SLACK {
            // Text that needs more than the limit gets all that it would have had
            // without one.
            let needed = needed.max(self.unlimited[index]);
            self.least[index] = self.least[index].max(needed);
            self.put(index, Size::Height, needed, usize::MAX);
        }
        Ok(())
    }

    /// Width and height that a text with its margins needs in a box of this size:
    /// along the lines for its longest word, and across for all of them.
    fn text_needs(&mut self, index: usize, size: [f64; 2]) -> Result<[f64; 2]> {
        let Some(text) = &self.nodes[index].text else {
            return Ok([0.0; 2]);
        };
        let [left, top, right, bottom] = self.margins(index).map(|v| v * POINT / MILLIMETRE);
        let around = [left + right, top + bottom];
        let axis = usize::from(text.direction != TextDirection::Horizontal);
        let sizes = self.sizes(index);
        let length = ((size[axis] - around[axis]) * MILLIMETRE).max(1.0) as i32;
        let key = (index, sizes, length);
        if self.is_exhausted(1) {
            return Ok([0.0; 2]);
        }
        let [height, word] = match self.measured.get(&key) {
            Some(known) => *known,
            None => {
                self.is_exhausted(WORK_FOR_LETTER * letters(text));
                let new = self
                    .flow
                    .diagram_text_size(text, sizes, length, self.fields)?;
                self.measured.insert(key, new);
                new
            }
        };
        let mut needs = [height; 2];
        needs[axis] = word;
        Ok([0, 1].map(|i| f64::from(needs[i]) / MILLIMETRE + around[i]))
    }

    /// Whether the size of a text can change. Sizes that the user chose stay,
    /// whether they fit or not.
    fn adapts(&self, index: usize) -> bool {
        let mut levels = self.nodes[index].text.iter().flat_map(|text| &text.levels);
        levels.any(|level| *level != TextLevel::Fixed)
    }

    fn check_text(&mut self, index: usize) -> Result<()> {
        if !self.adapts(index) {
            return Ok(());
        }
        let [_, _, width, height] = self.text_area(index);
        let needs = self.text_needs(index, [width, height])?;
        if needs[0] > width + SLACK || needs[1] > height + SLACK {
            for kind in kinds(&self.nodes[index]) {
                self.failed[self.groups[index][kind]] = true;
            }
        }
        Ok(())
    }

    /// Whether the result can be right. It is not if visible parts are outside of
    /// the diagram, or too narrow for a word of the smallest size, or if the work
    /// was not finished.
    pub fn is_sound(&mut self) -> Result<bool> {
        /// How far parts may stick out, in parts of the whole.
        const MARGIN: f64 = 0.1;
        if self.is_exhausted(0) {
            return Ok(false);
        }
        for (index, node) in self.nodes.iter().enumerate() {
            let is_visible = node.shape.as_ref().is_some_and(|shape| !shape.hidden);
            let is_connector = matches!(node.algorithm, Algorithm::Connector(_));
            if is_connector || !(is_visible || node.text.is_some()) {
                continue;
            }
            for axis in [0, 1] {
                let [start, side] = [axis, axis + 2].map(|i| self.areas[index][i]);
                let margin = MARGIN * self.size[axis];
                if start < -margin || start + side > self.size[axis] + margin {
                    return Ok(false);
                }
            }
            let [_, _, width, height] = self.text_area(index);
            // Sizes that the user chose can be too large.
            let mut levels = node.text.iter().flat_map(|text| &text.levels);
            let mut sizes = kinds(node).map(|kind| self.largest[self.groups[index][kind]]);
            let is_smallest = sizes.any(|size| size <= SMALLEST)
                && levels.all(|level| *level != TextLevel::Fixed);
            if is_smallest && self.text_needs(index, [width, height])?[0] > width + SLACK {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Lets the text of the parts inside get smaller if they do not fit and a rule
    /// says so.
    fn check_room(&mut self, index: usize) {
        let nodes = self.nodes;
        let mut fonts = font_rules(&nodes[index])
            .filter(|(target, _)| *target != index)
            .peekable();
        if fonts.peek().is_none() {
            return;
        }
        let is_over = [0, 1].into_iter().any(|axis| {
            let children = nodes[index].children.iter();
            let ends = children.map(|n| self.places[*n][axis] + self.length(*n, axis));
            let starts = nodes[index].children.iter().map(|n| self.places[*n][axis]);
            let extent = ends.fold(0.0, f64::max) - starts.fold(0.0, f64::min);
            extent > self.length(index, axis) + SLACK
        });
        if is_over {
            fonts.for_each(|(target, kind)| self.failed[self.groups[target][kind]] = true);
        }
    }

    /// Whether the text in a part can still get smaller because of a rule.
    fn can_shrink_text(&self, index: usize) -> bool {
        let mut fonts = font_rules(&self.nodes[index]).filter(|(_, kind)| *kind == 0);
        fonts.any(|(i, kind)| i != index && self.largest[self.groups[i][kind]] > SMALLEST)
    }

    fn composite(&mut self, index: usize, centered: [bool; 2]) -> Result<()> {
        let nodes = self.nodes;
        let children = &nodes[index].children;
        // Parts with equal sides stay inside.
        for child in children {
            let room = self.length(index, 1);
            if self.natural(*child, 1) > room + SLACK && self.is_square(*child) {
                self.fix(*child, 0, room);
                self.fix(*child, 1, room);
            }
        }
        self.apply(index);
        self.visit_all(index)?;
        // Places can depend on heights that were not known before.
        self.apply(index);
        if children.iter().any(|n| self.least[*n] > 0.0) {
            self.visit_all(index)?;
        }
        let is_changed = children.iter().any(|n| nodes[*n].scale != [1.0; 2]);
        if is_changed && matches!(nodes[nodes[index].parent].algorithm, Algorithm::Root { .. }) {
            self.stretch(index);
            return Ok(());
        }
        for child in children {
            self.places[*child] = [0, 1].map(|axis| {
                let more = self.length(*child, axis) - self.natural(*child, axis);
                self.start(*child, axis) - more / 2.0
            });
        }
        if self.grows(index) {
            let bottoms = children
                .iter()
                .map(|n| self.start(*n, 1) + self.natural(*n, 1));
            let height = bottoms.fold(0.0, f64::max);
            self.put(index, Size::Height, height, usize::MAX);
        }
        // What is too large together shrinks, unless the proportions are fixed.
        let extent = [0, 1].map(|axis| {
            let low = children.iter().map(|n| self.places[*n][axis]);
            let ends = children.iter();
            let high = ends.map(|n| self.places[*n][axis] + self.length(*n, axis));
            high.fold(0.0, f64::max) - low.fold(0.0, f64::min)
        });
        let share = [0, 1].map(|axis| self.length(index, axis) / extent[axis].max(1e-6));
        let share = share[0].min(share[1]);
        let is_fixed = matches!(
            nodes[index].algorithm,
            Algorithm::Composite { ratio: Some(_), .. }
        );
        if share < 0.999 && !self.grows(index) && !is_fixed {
            for child in children {
                for axis in [0, 1] {
                    let side = self.natural(*child, axis);
                    self.fix(*child, axis, side * share);
                    self.places[*child][axis] *= share;
                }
            }
            let places: Vec<_> = children.iter().map(|n| self.places[*n]).collect();
            self.visit_all(index)?;
            for (child, place) in children.iter().zip(places) {
                self.places[*child] = place;
            }
        }
        for axis in [0, 1].into_iter().filter(|axis| centered[*axis]) {
            let low = children.iter().map(|n| self.places[*n][axis]);
            let low = low.fold(f64::MAX, f64::min);
            let ends = children.iter();
            let high = ends.map(|n| self.places[*n][axis] + self.length(*n, axis));
            let high = high.fold(f64::MIN, f64::max);
            let off = (self.length(index, axis) - low - high) / 2.0;
            if low < high {
                children.iter().for_each(|n| self.places[*n][axis] += off);
            }
        }
        Ok(())
    }

    /// Places the parts in a box of a tree, which grows with those that the user
    /// changed.
    fn stretch(&mut self, index: usize) {
        let children = &self.nodes[index].children;
        let own = self.values[index];
        let theirs: Vec<_> = children.iter().map(|n| self.values[*n]).collect();
        for axis in [0, 1] {
            for child in children {
                self.fix(*child, axis, self.natural(*child, axis));
            }
            self.put(index, SIDES[axis], self.extent(index, axis), usize::MAX);
        }
        self.apply(index);
        for (child, values) in children.iter().zip(theirs) {
            self.places[*child] =
                [0, 1].map(|axis| self.start_of(*child, axis, self.length(*child, axis)));
            // They can still shrink with the tree.
            self.values[*child] = values;
            self.fixed[*child] = [false; 2];
        }
        self.values[index] = own;
    }

    /// The children whose size along an axis gives way first, with those whose
    /// size follows from theirs.
    fn yielding(&self, index: usize, axis: usize) -> Vec<usize> {
        let node = &self.nodes[index];
        let rules = node.rules.iter().filter(|rule| rule.size == SIDES[axis]);
        let targets = rules.flat_map(|rule| &rule.targets).copied();
        let mut out: Vec<_> = targets.filter(|i| self.nodes[*i].parent == index).collect();
        for constraint in &node.constraints {
            if constraint.size == SIDES[axis]
                && let Some((source, _)) = constraint.source
                && !self.is_exhausted(out.len())
                && out.contains(&source)
            {
                out.extend(&constraint.targets);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn linear(
        &mut self,
        index: usize,
        direction: Direction,
        align: [f32; 2],
        node_align: [f32; 2],
    ) -> Result<()> {
        let nodes = self.nodes;
        let children = &nodes[index].children;
        let (axis, across) = (direction.axis(), 1 - direction.axis());
        // It looks at everything below.
        self.is_exhausted(nodes.len());
        for child in children {
            let is_row = matches!(nodes[*child].algorithm, Algorithm::Linear { .. });
            match is_row && self.value(*child, SIDES[axis]).is_none() {
                // Only its content says how long it is.
                true => self.visit(*child)?,
                false => self.apply(*child),
            }
        }
        if !self.is_open && self.has_growing_rows(index) {
            // The rows inside show how much room they need. Everything shrinks
            // together, in each direction by itself.
            self.is_open = true;
            self.visit_all(index)?;
            for axis in [0, 1] {
                let sides = children.iter().map(|n| self.length(*n, axis));
                let needed: f64 = match axis == direction.axis() {
                    true => sides.sum(),
                    false => sides.fold(0.0, f64::max),
                };
                self.shares[index][axis] = (self.length(index, axis) / needed.max(1e-6)).min(1.0);
            }
            self.release(index);
            self.apply(index);
        }
        let room = self.length(index, axis);
        let sum = |solver: &Self| -> f64 { children.iter().map(|n| solver.length(*n, axis)).sum() };
        let total = sum(self);
        if total > room + SLACK && !self.is_open {
            let mut yielding = self.yielding(index, axis);
            if yielding.is_empty() && !self.can_shrink_text(index) {
                yielding.clone_from(children);
            }
            // Fixed proportions do not count yet.
            let flexible = yielding.iter();
            let flexible = flexible.map(|n| self.slot(*n, axis) * self.scale(*n, axis));
            let flexible: f64 = flexible.sum();
            let sides = children.iter();
            let sides = sides.map(|n| self.slot(*n, axis) * self.scale(*n, axis));
            let total: f64 = sides.sum();
            if flexible > 0.0 {
                let share = ((room - total + flexible) / flexible).clamp(0.0, 1.0);
                for child in yielding {
                    let side = self.slot(child, axis);
                    // Overlaps shrink as well.
                    self.put(child, SIDES[axis], side * share, usize::MAX);
                    self.fixed[child][axis] = true;
                }
                self.apply(index);
            }
        }
        self.visit_all(index)?;
        if self.is_open && self.shares[index] == [1.0; 2] {
            // Titles can be as wide as what is below them.
            self.apply(index);
        }
        let total = sum(self);
        let sides = children.iter().map(|n| self.length(*n, across));
        let highest = sides.fold(0.0, f64::max);
        let room = self.take_content(index, axis, total);
        let height = self.take_content(index, across, highest);
        if self.shares[index] != [1.0; 2] {
            self.is_open = false;
        }
        let mut at = (room - total) * f64::from(align[axis]);
        let top = (height - highest) * f64::from(align[across]);
        let in_order: Vec<_> = match direction.is_reversed() {
            true => children.iter().rev().copied().collect(),
            false => children.clone(),
        };
        for child in in_order {
            let more = (highest - self.length(child, across)) * f64::from(node_align[across]);
            self.places[child][axis] = at;
            self.places[child][across] = top + more;
            at += self.length(child, axis);
        }
        Ok(())
    }

    fn scale(&self, index: usize, axis: usize) -> f64 {
        f64::from(self.nodes[index].scale[axis])
    }

    /// The length of a row along an axis, which is that of its content unless
    /// something else decides it.
    fn take_content(&mut self, index: usize, axis: usize, content: f64) -> f64 {
        let is_free = self.value(index, SIDES[axis]).is_none() || self.is_open;
        if is_free && index > 0 && !self.fixed[index][axis] {
            self.put(index, SIDES[axis], content, usize::MAX);
        }
        self.length(index, axis)
    }

    /// Whether a row somewhere below a part gets as wide as its content.
    fn has_growing_rows(&self, index: usize) -> bool {
        let below = self.nodes[index].children.iter();
        below.into_iter().any(|n| {
            let node = &self.nodes[*n];
            let is_row = matches!(node.algorithm, Algorithm::Linear { .. });
            let mut rules = node.rules.iter();
            (is_row && rules.any(|r| r.size == Size::Width && r.limit.is_none()))
                || self.has_growing_rows(*n)
        })
    }

    /// Forgets the sizes of everything below a part.
    fn release(&mut self, index: usize) {
        let nodes = self.nodes;
        for child in &nodes[index].children {
            self.values[*child] = [None; Size::COUNT];
            self.fixed[*child] = [false; 2];
            self.release(*child);
        }
    }

    fn snake(&mut self, index: usize) -> Result<()> {
        let nodes = self.nodes;
        let Algorithm::Snake {
            columns,
            from_end,
            turns_back,
            centered,
            per_row,
        } = nodes[index].algorithm
        else {
            return Ok(());
        };
        let children = &nodes[index].children;
        let (axis, across) = (usize::from(columns), usize::from(!columns));
        for child in children {
            self.apply(*child);
        }
        let room = [0, 1].map(|axis| self.length(index, axis));
        let gap = self.value(index, Size::Gap).unwrap_or(0.0);
        // The shapes, each with the space that follows it in its row.
        let mut shapes: Vec<(usize, [f64; 2], f64)> = Vec::new();
        for child in children {
            let size = [0, 1].map(|axis| self.length(*child, axis));
            match (nodes[*child].is_transition, shapes.last_mut()) {
                (true, Some(last)) => last.2 = size[axis],
                _ => shapes.push((*child, size, 0.0)),
            }
        }
        // Rows of shapes with their length and height, if the sizes shrink.
        let rows = |share: f64| {
            let mut rows: Vec<(Vec<usize>, f64, f64)> = Vec::new();
            let mut space = 0.0;
            for (i, (_, size, after)) in shapes.iter().enumerate() {
                let [length, height] = [size[axis] * share, size[across] * share];
                let fits = |row: &(Vec<usize>, f64, f64)| match per_row {
                    Some(most) => row.0.len() < most,
                    None => row.1 + space + length <= room[axis] + SLACK,
                };
                match rows.last_mut().filter(|row| fits(row)) {
                    Some(row) => {
                        row.0.push(i);
                        row.1 += space + length;
                        row.2 = row.2.max(height);
                    }
                    None => rows.push((vec![i], length, height)),
                }
                space = after * share;
            }
            rows
        };
        let extents = |rows: &[(Vec<usize>, f64, f64)], share: f64| {
            let longest = rows.iter().map(|row| row.1).fold(0.0, f64::max);
            let heights: f64 = rows.iter().map(|row| row.2).sum();
            let gaps = gap * share * rows.len().saturating_sub(1) as f64;
            (longest, heights + gaps)
        };
        let fits = |share: f64| {
            let (length, height) = extents(&rows(share), share);
            length <= room[axis] + SLACK && height <= room[across] + SLACK
        };
        let share = largest_share(fits);
        let rows = rows(share);
        for (child, size, _) in &shapes {
            for axis in [0, 1] {
                let scale = f64::from(nodes[*child].scale[axis]).max(0.01);
                self.fix(*child, axis, size[axis] * share / scale);
            }
        }
        self.apply(index);
        self.visit_all(index)?;

        let (longest, height) = extents(&rows, share);
        let mut top = (room[across] - height) / 2.0;
        let left = (room[axis] - longest) / 2.0;
        for (number, (row, length, row_height)) in rows.iter().enumerate() {
            let free = longest - length;
            let mut at = if centered { free / 2.0 } else { 0.0 };
            for i in row {
                let (child, size, after) = &shapes[*i];
                let side = size[axis] * share;
                let is_back = from_end[axis] ^ (turns_back && number % 2 == 1);
                let own = if is_back { longest - at - side } else { at };
                self.places[*child][axis] = left + own;
                let down = top + (row_height - size[across] * share) / 2.0;
                self.places[*child][across] = match from_end[across] {
                    true => room[across] - down - size[across] * share,
                    false => down,
                };
                at += side + after * share;
            }
            top += row_height + gap * share;
        }
        Ok(())
    }

    fn cycle(&mut self, index: usize) -> Result<()> {
        let nodes = self.nodes;
        let Algorithm::Cycle {
            start,
            span,
            turns,
            has_center,
        } = nodes[index].algorithm
        else {
            return Ok(());
        };
        let children = nodes[index].children.iter().copied();
        for child in children.clone() {
            self.apply(child);
        }
        let mut ring: Vec<_> = children.filter(|n| !nodes[*n].is_transition).collect();
        let center = (has_center && !ring.is_empty()).then(|| ring.remove(0));
        let count = ring.len();
        // A whole circle ends where it starts.
        let gaps = match span.abs() < 360.0 {
            true => count.saturating_sub(1),
            false => count,
        };
        let step = f64::from(span) / gaps.max(1) as f64;
        let angle = |i: usize| (f64::from(start) + step * i as f64).to_radians();
        let room = [0, 1].map(|axis| self.length(index, axis));
        let mut origin = [0.0; 2];
        let mut radius: f64 = 0.0;
        // Distances can have limits that do not shrink with the parts.
        for _ in 0..ROUNDS {
            radius = 0.0;
            let sibling_gap = self.value(index, Size::SiblingGap).unwrap_or(0.0);
            for i in 0..gaps.min(if count > 1 { count } else { 0 }) {
                let (a, b) = (angle(i), angle(i + 1));
                let way = [b.sin() - a.sin(), a.cos() - b.cos()];
                let length = way[0].hypot(way[1]);
                if length < 1e-6 {
                    continue;
                }
                let way = way.map(|v| v / length);
                let next = ring[(i + 1) % count];
                let reach = self.reach(ring[i], way) + self.reach(next, way);
                radius = radius.max((reach + sibling_gap) / length);
            }
            if let Some(center) = center {
                let gap = self.value(index, Size::Gap).unwrap_or(0.0);
                for (i, child) in ring.iter().enumerate() {
                    let way = [angle(i).sin(), -angle(i).cos()];
                    let reach = self.reach(center, way) + self.reach(*child, way);
                    radius = radius.max(reach + gap);
                }
            }
            // The box around all of them has to fit.
            let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
            let places = ring.iter().enumerate();
            let places = places.map(|(i, n)| (*n, [angle(i).sin(), -angle(i).cos()]));
            for (child, way) in places.chain(center.map(|n| (n, [0.0; 2]))) {
                for axis in [0, 1] {
                    let half = self.length(child, axis) / 2.0;
                    low[axis] = low[axis].min(way[axis] * radius - half);
                    high[axis] = high[axis].max(way[axis] * radius + half);
                }
            }
            let shares = [0, 1].map(|axis| room[axis] / (high[axis] - low[axis]).max(1e-6));
            let share = shares[0].min(shares[1]).min(1.0);
            origin = [0, 1].map(|axis| (room[axis] - low[axis] - high[axis]) / 2.0);
            if share > 0.999 {
                break;
            }
            for child in ring.iter().copied().chain(center) {
                let size = [0, 1].map(|axis| self.natural(child, axis));
                for axis in [0, 1] {
                    self.fix(child, axis, size[axis] * share);
                }
            }
            self.apply(index);
        }
        self.visit_all(index)?;
        for (i, child) in ring.iter().enumerate() {
            let way = [angle(i).sin(), -angle(i).cos()];
            self.places[*child] = [0, 1]
                .map(|axis| origin[axis] + way[axis] * radius - self.length(*child, axis) / 2.0);
            if turns {
                self.turns[*child] = (angle(i).to_degrees() % 360.0) as f32;
            }
        }
        if let Some(center) = center {
            let half = |axis| self.length(center, axis) / 2.0;
            self.places[center] = [origin[0] - half(0), origin[1] - half(1)];
        }
        // Connectors know the circle by this.
        self.middles[index] = radius;
        Ok(())
    }

    /// Distance from the middle of a part to its edge in a direction.
    pub fn reach(&self, index: usize, way: [f64; 2]) -> f64 {
        let half = [0, 1].map(|axis| self.length(index, axis) / 2.0);
        let shape = self.nodes[index].shape.as_ref();
        if shape.is_some_and(|shape| shape.preset.as_deref() == Some("ellipse")) {
            let parts = [way[0] / half[0].max(1e-6), way[1] / half[1].max(1e-6)];
            return 1.0 / parts[0].hypot(parts[1]).max(1e-6);
        }
        let limits = [0, 1].map(|axis| half[axis] / way[axis].abs().max(1e-6));
        limits[0].min(limits[1])
    }

    /// Arranges a tree in its natural size and then makes it fit.
    fn tree(&mut self, index: usize) -> Result<()> {
        let nodes = self.nodes;
        let room = [0, 1].map(|axis| self.length(index, axis));
        self.branch(index)?;
        let size = [0, 1].map(|axis| self.length(index, axis));
        let share = (room[0] / size[0].max(1e-6)).min(room[1] / size[1].max(1e-6));
        if share < 1.0 {
            // Sizes that refer to the whole shrink; the others follow from them.
            let own = nodes[index].constraints.iter().filter(|constraint| {
                SIDES.contains(&constraint.size)
                    && constraint.source.is_some_and(|(source, _)| source == index)
            });
            let mut targets: Vec<(usize, usize)> = Vec::new();
            for constraint in own {
                let axis = usize::from(constraint.size == Size::Height);
                let others = constraint.targets.iter().filter(|target| **target != index);
                targets.extend(others.map(|target| (*target, axis)));
            }
            targets.sort_unstable();
            targets.dedup();
            for axis in [0, 1] {
                self.fixed[index][axis] = false;
                self.put(index, SIDES[axis], room[axis], usize::MAX);
            }
            self.apply(index);
            for (target, axis) in targets {
                let side = self.natural(target, axis);
                self.fix(target, axis, side * share);
            }
            self.apply(index);
            self.branch(index)?;
        }
        let size = [0, 1].map(|axis| self.length(index, axis));
        for child in &nodes[index].children {
            for axis in [0, 1] {
                self.places[*child][axis] += (room[axis] - size[axis]) / 2.0;
            }
        }
        for axis in [0, 1] {
            self.fix(index, axis, room[axis]);
        }
        Ok(())
    }

    /// Arranges a branch of a tree and gives it the size of its content.
    fn branch(&mut self, index: usize) -> Result<()> {
        let nodes = self.nodes;
        for child in &nodes[index].children {
            self.apply(*child);
            match nodes[*child].algorithm {
                Algorithm::Root { .. } | Algorithm::Branches { .. } => self.branch(*child)?,
                _ => self.visit(*child)?,
            }
        }
        let size = match nodes[index].algorithm {
            Algorithm::Root { below, align } => self.root(index, below, f64::from(align)),
            Algorithm::Branches {
                direction,
                align,
                pairs,
            } => self.branches(index, direction, f64::from(align), pairs),
            _ => return Ok(()),
        };
        for axis in [0, 1] {
            self.fix(index, axis, size[axis]);
        }
        Ok(())
    }

    /// The room that a part of a tree takes: that of what is in a box, which the
    /// user can have changed.
    fn extent(&self, index: usize, axis: usize) -> f64 {
        let node = &self.nodes[index];
        match node.algorithm {
            Algorithm::Composite { .. } => {
                let sides = node.children.iter().map(|n| self.length(*n, axis));
                sides.fold(0.0, f64::max)
            }
            _ => self.length(index, axis),
        }
    }

    /// Places the parts below a root and returns the size of all.
    fn root(&mut self, index: usize, below: Direction, align: f64) -> [f64; 2] {
        let children = &self.nodes[index].children;
        let Some((root, others)) = children.split_first() else {
            return [0.0; 2];
        };
        let (axis, across) = (below.axis(), 1 - below.axis());
        let gap = self.value(index, Size::Gap).unwrap_or(0.0);
        let shift = self.value(index, Size::AlignShift).unwrap_or(0.0);
        let width = self.extent(*root, across);
        // Across, the positions count from the edge of the root.
        let mut at = self.extent(*root, axis);
        let mut placed = vec![(*root, 0.0, 0.0)];
        // Assistants come last but stand directly below the root.
        for child in others.iter().rev() {
            let side = self.length(*child, across);
            if side <= 0.0 || self.length(*child, axis) <= 0.0 {
                self.places[*child] = [0.0; 2];
                continue;
            }
            let start = match align {
                0.0 => width * shift,
                1.0 => width * (1.0 - shift) - side,
                _ => width / 2.0 - self.middles[*child],
            };
            at += gap;
            placed.push((*child, start, at));
            at += self.length(*child, axis);
        }
        let low = placed
            .iter()
            .map(|(_, start, _)| *start)
            .fold(0.0, f64::min);
        let ends = placed
            .iter()
            .map(|(child, start, _)| start + self.extent(*child, across));
        let high = ends.fold(0.0, f64::max);
        for (child, start, top) in placed {
            self.places[child][across] = start - low;
            self.places[child][axis] = match below.is_reversed() {
                true => at - top - self.extent(child, axis),
                false => top,
            };
        }
        self.middles[index] = width / 2.0 - low;
        let mut size = [0.0; 2];
        (size[axis], size[across]) = (at, high - low);
        size
    }

    /// Adds the edges of the boxes of a branch: left, top, right, bottom.
    fn boxes(&self, index: usize, around: [f64; 2], out: &mut Vec<[f64; 4]>) {
        let node = &self.nodes[index];
        let [x, y] = [0, 1].map(|axis| around[axis] + self.places[index][axis]);
        match node.algorithm {
            Algorithm::Root { .. } | Algorithm::Branches { .. } => {
                let children = node.children.iter();
                children.for_each(|child| self.boxes(*child, [x, y], out));
            }
            Algorithm::Composite { .. } | Algorithm::Space if !node.is_transition => {
                let [width, height] = [0, 1].map(|axis| self.extent(index, axis));
                out.push([x, y, x + width, y + height]);
            }
            _ => {}
        }
    }

    /// Places branches beside each other and returns the size of all.
    fn branches(
        &mut self,
        index: usize,
        direction: Direction,
        align: f64,
        pairs: bool,
    ) -> [f64; 2] {
        let nodes = self.nodes;
        let children = nodes[index].children.iter().copied();
        let mut children: Vec<_> = children.filter(|n| !nodes[*n].is_transition).collect();
        let gap = self.value(index, Size::SiblingGap).unwrap_or(0.0);
        if children.is_empty() {
            return [0.0; 2];
        }
        if pairs {
            // Two columns, with the line from the root between them.
            let between = self.value(index, Size::PairGap).unwrap_or(gap);
            let side = |solver: &Self, first: usize| {
                let column = children.iter().skip(first).step_by(2);
                column.map(|n| solver.length(*n, 0)).fold(0.0, f64::max)
            };
            let (left, right) = (side(self, 0), side(self, 1));
            let mut top = 0.0;
            for row in children.chunks(2) {
                let mut height: f64 = 0.0;
                for (i, child) in row.iter().enumerate() {
                    let x = match i {
                        0 => left - self.length(*child, 0),
                        _ => left + between,
                    };
                    self.places[*child] = [x, top];
                    height = height.max(self.length(*child, 1));
                }
                top += height + gap;
            }
            self.middles[index] = left + between / 2.0;
            return [left + between + right, top - gap];
        }
        if direction.is_reversed() {
            children.reverse();
        }
        let (axis, across) = (direction.axis(), 1 - direction.axis());
        let widths = children.iter().map(|n| self.length(*n, across));
        let widest = widths.fold(0.0, f64::max);
        // A branch can reach below its neighbours: only its boxes keep a distance.
        let mut taken: Vec<[f64; 4]> = Vec::new();
        for child in &children {
            let top = (widest - self.length(*child, across)) * align;
            self.places[*child] = [0.0; 2];
            self.places[*child][across] = top;
            let mut boxes = Vec::new();
            self.boxes(*child, [0.0; 2], &mut boxes);
            let mut at: f64 = 0.0;
            if self.is_exhausted(boxes.len() * taken.len()) {
                break;
            }
            for own in &boxes {
                for other in &taken {
                    let is_beside = own[across] < other[across + 2] + gap - SLACK
                        && other[across] < own[across + 2] + gap - SLACK;
                    if is_beside {
                        at = at.max(other[axis + 2] + gap - own[axis]);
                    }
                }
            }
            self.places[*child][axis] = at;
            taken.extend(boxes.into_iter().map(|mut own| {
                own[axis] += at;
                own[axis + 2] += at;
                own
            }));
        }
        let low = taken.iter().map(|own| own[axis]).fold(f64::MAX, f64::min);
        let high = taken.iter().map(|own| own[axis + 2]).fold(low, f64::max);
        let low = low.min(high);
        for child in &children {
            self.places[*child][axis] -= low;
        }
        let (first, last) = (children[0], children[children.len() - 1]);
        let middle = |child: usize| self.places[child][axis] + self.middles[child];
        self.middles[index] = (middle(first) + middle(last)) / 2.0;
        let mut size = [0.0; 2];
        (size[axis], size[across]) = (high - low, widest);
        size
    }

    fn pyramid(&mut self, index: usize, upside_down: bool, step: &str) -> Result<()> {
        let nodes = self.nodes;
        let children = nodes[index].children.iter().copied();
        let levels: Vec<_> = children.filter(|n| !nodes[*n].is_transition).collect();
        let [width, height] = [0, 1].map(|axis| self.length(index, axis));
        let count = levels.len() as f64;
        for (i, level) in levels.iter().enumerate() {
            let own = height / count;
            self.fix(*level, 0, width);
            self.fix(*level, 1, own);
            self.places[*level] = [0.0, own * i as f64];
            let wide = match upside_down {
                true => count - i as f64,
                false => i as f64 + 1.0,
            };
            let wide = width * wide / count;
            let children = nodes[*level].children.iter();
            for child in children.filter(|n| nodes[**n].name == step) {
                self.fix(*child, 0, wide);
                self.fix(*child, 1, own);
                self.slants[*child] = Some(width / count / 2.0 / wide.min(own).max(1e-6));
            }
            self.visit(*level)?;
            let middle = [width / 2.0, own / 2.0];
            for child in &nodes[*level].children {
                self.places[*child] =
                    [0, 1].map(|axis| middle[axis] - self.length(*child, axis) / 2.0);
            }
        }
        Ok(())
    }
}

/// How long a text is, with something for each paragraph.
fn letters(text: &DiagramText) -> usize {
    let paragraphs = text.blocks.iter().filter_map(|block| match block {
        Block::Paragraph(paragraph) => Some(&paragraph.runs),
        _ => None,
    });
    let runs = paragraphs.flatten().flat_map(|run| &run.content);
    let lengths = runs.map(|item| match item {
        Inline::Text(text) => text.len(),
        _ => 1,
    });
    text.blocks.len() + lengths.sum::<usize>()
}

/// The largest part of all sizes, up to 1, for which a condition holds.
fn largest_share(fits: impl Fn(f64) -> bool) -> f64 {
    if fits(1.0) {
        return 1.0;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        match fits(middle) {
            true => low = middle,
            false => high = middle,
        }
    }
    low
}

/// The value of a constraint that says nothing: none for sizes that the
/// algorithm finds.
fn nothing(constraint: &Constraint) -> Option<f64> {
    let is_place = STARTS.as_flattened().contains(&constraint.size)
        || matches!(
            constraint.size,
            Size::LeftMargin
                | Size::TopMargin
                | Size::RightMargin
                | Size::BottomMargin
                | Size::StartPadding
                | Size::EndPadding
                | Size::AlignShift
        );
    is_place.then_some(0.0)
}

/// Whether a size is the font size of titles, 0, or that of list items, 1.
fn font_kind(size: Size) -> Option<usize> {
    match size {
        Size::PrimaryFont => Some(0),
        Size::SecondaryFont => Some(1),
        _ => None,
    }
}

/// Which font sizes the text of a part has that can change.
fn kinds(node: &DiagramNode) -> impl Iterator<Item = usize> {
    let has = |wanted: fn(&TextLevel) -> bool| {
        let mut levels = node.text.iter().flat_map(|text| &text.levels);
        levels.any(wanted)
    };
    let kinds = [
        has(|level| *level == TextLevel::Primary),
        has(|level| matches!(level, TextLevel::Secondary(_))),
    ];
    [0, 1].into_iter().filter(move |kind| kinds[*kind])
}

/// The font sizes that the rules of a part let shrink, as parts with a kind.
fn font_rules(node: &DiagramNode) -> impl Iterator<Item = (usize, usize)> {
    let rules = node.rules.iter();
    rules.flat_map(|rule| {
        let kind = font_kind(rule.size);
        kind.into_iter()
            .flat_map(|kind| rule.targets.iter().map(move |target| (*target, kind)))
    })
}

/// Joins the texts that have to have the same size. Gives each part the numbers
/// of the groups of its titles and of its list items.
fn groups(nodes: &[DiagramNode]) -> Vec<[usize; 2]> {
    fn first(groups: &mut [usize], mut index: usize) -> usize {
        while groups[index] != index {
            groups[index] = groups[groups[index]];
            index = groups[index];
        }
        index
    }
    let mut groups: Vec<_> = (0..2 * nodes.len()).collect();
    let mut join = |a: usize, b: usize| {
        let (a, b) = (first(&mut groups, a), first(&mut groups, b));
        groups[a.max(b)] = a.min(b);
    };
    // Parts whose list items have a size that does not follow from the title.
    let mut is_free = vec![false; nodes.len()];
    for node in nodes {
        for constraint in &node.constraints {
            let Some(kind) = font_kind(constraint.size) else {
                continue;
            };
            // Also what gets its size from the same constraint, unless it is
            // that of another part.
            let is_shared = match constraint.relation {
                Relation::Same => true,
                Relation::Is => constraint.source.is_none(),
                _ => false,
            };
            let Some(start) = constraint.targets.first().filter(|_| is_shared) else {
                continue;
            };
            let source = constraint.source;
            let source = source.and_then(|(part, size)| Some(2 * part + font_kind(size)?));
            let others = constraint.targets.iter().map(|target| 2 * target + kind);
            others
                .chain(source)
                .for_each(|other| join(2 * start + kind, other));
            if kind == 1 && constraint.source.is_none() {
                let targets = constraint.targets.iter();
                targets.for_each(|target| is_free[*target] = true);
            }
        }
        for rule in &node.rules {
            if let (Some(kind), Some(start)) = (font_kind(rule.size), rule.targets.first()) {
                let others = rule.targets.iter();
                others.for_each(|other| join(2 * start + kind, 2 * other + kind));
            }
        }
    }
    for (index, node) in nodes.iter().enumerate() {
        if !is_free[index] || kinds(node).count() == 2 {
            join(2 * index, 2 * index + 1);
        }
    }
    let mut group = |index| first(&mut groups, index);
    (0..nodes.len())
        .map(|i| [group(2 * i), group(2 * i + 1)])
        .collect()
}
