//! Arranges the shapes of diagrams that have no finished drawing.
//!
//! The rules are those of ECMA-376 Part 1, 21.4. The standard leaves much open;
//! how sizes shrink, where rows and circles stand and which size text gets
//! follows the drawings that Office stores in its files.

mod connect;
mod solve;

use foliarch_core::diagram::{Diagram, DiagramText, NOMINAL_SIZE, TextLevel, TextTurn};
use foliarch_core::drawing::{
    Drawing, DrawingContent, GroupItem, PathCommand, Shape, TextBox, TextFit,
};
use foliarch_core::geometry::{Geometry, WHOLE, preset, rectangle};
use foliarch_core::word::{
    Alignment, Block, BreakKind, CellAlign, Inline, ParagraphSpace, TabStop, TabStops,
};
use foliarch_core::{DiagnosticKind, Result, Twips};

use crate::flow::{Column, Flow};
use crate::shape::FieldValues;
use solve::{MARGINS, Solver};

/// Twips in a millimetre.
const MILLIMETRE: f64 = 1440.0 / 25.4;
/// Twips in a point.
const POINT: f64 = 20.0;

fn twips(millimetres: f64) -> Twips {
    Twips((millimetres * MILLIMETRE).round().clamp(-1e8, 1e8) as i32)
}

/// Font sizes of a text in points: of titles and of list items.
type FontSizes = [i32; 2];

impl Flow<'_, '_> {
    /// Arranges a diagram for a width and height.
    pub(crate) fn diagram(
        &mut self,
        diagram: &Diagram,
        width: Twips,
        height: Twips,
        fields: FieldValues,
    ) -> Result<Vec<GroupItem>> {
        if diagram.nodes.is_empty() || width <= Twips::ZERO || height <= Twips::ZERO {
            return Ok(Vec::new());
        }
        let size = [width, height].map(|side| f64::from(side.0) / MILLIMETRE);
        let mut solver = Solver::new(self, &diagram.nodes, size, fields);
        solver.solve()?;
        if !solver.is_sound()? {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "docx.diagram",
                "a SmartArt diagram was dropped because its layout could not be arranged",
            );
            return Ok(Vec::new());
        }
        let items = solver.drawn();
        self.diagnostics.report(
            DiagnosticKind::Approximated,
            "docx.diagram-layout",
            "a SmartArt diagram without a stored drawing was arranged anew; sizes of shapes and text can differ from those of Office",
        );
        Ok(items)
    }

    /// Height of a text of a diagram in lines of this length in twips, and the
    /// length of its longest word.
    fn diagram_text_size(
        &mut self,
        text: &DiagramText,
        sizes: FontSizes,
        length: i32,
        fields: FieldValues,
    ) -> Result<[i32; 2]> {
        let mut column = Column::new(length, fields);
        let (_, height) = self.stack(&sized(text, sizes), &mut column)?;
        let below = column.previous.as_ref().map_or(0, |p| p.space_below());
        let mut words = sized(text, sizes);
        let mut indent = 0;
        for block in &mut words {
            if let Block::Paragraph(paragraph) = block {
                let start = paragraph.props.indent_start.take();
                indent = indent.max(start.unwrap_or_default().0);
                paragraph.props.first_line = None;
                for run in &mut paragraph.runs {
                    let content = std::mem::take(&mut run.content);
                    run.content = content.into_iter().flat_map(divided).collect();
                }
            }
        }
        let mut column = Column::new(1_000_000, fields);
        self.stack(&words, &mut column)?;
        Ok([height - below, column.extent + indent])
    }
}

/// Text with a line for each word.
fn divided(item: Inline) -> Vec<Inline> {
    let text = match item {
        Inline::Text(text) => text,
        Inline::Tab | Inline::EdgeTab(_) => return vec![Inline::Break(BreakKind::Line)],
        item => return vec![item],
    };
    let mut out = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        // Ideographs and syllables stand alone.
        let is_alone = c >= '\u{2E80}';
        if (c.is_whitespace() || is_alone) && !word.is_empty() {
            out.push(Inline::Text(std::mem::take(&mut word)));
            out.push(Inline::Break(BreakKind::Line));
        }
        if !c.is_whitespace() {
            word.push(c);
        } else {
            out.push(Inline::Break(BreakKind::Line));
        }
    }
    if !word.is_empty() {
        out.push(Inline::Text(word));
    }
    out
}

/// How far the items of a list are indented for each level, in twips. Office
/// stores multiples of 57150 English Metric Units.
fn indent(size: i32) -> i32 {
    let steps = match size {
        ..12 => 1,
        12..16 => 2,
        16..21 => 3,
        21..31 => 4,
        _ => 5,
    };
    steps * 90
}

/// The paragraphs of a text with their sizes.
fn sized(text: &DiagramText, sizes: FontSizes) -> Vec<Block> {
    let blocks = text.blocks.iter().zip(&text.levels).map(|(block, level)| {
        let Block::Paragraph(paragraph) = block else {
            return block.clone();
        };
        let mut paragraph = paragraph.clone();
        let (size, depth) = match level {
            TextLevel::Fixed => return Block::Paragraph(paragraph),
            TextLevel::Primary => (sizes[0], 0),
            TextLevel::Secondary(depth) => (sizes[1], i32::from(*depth)),
        };
        let own = Some(Twips(size * 20));
        let runs = paragraph.runs.iter_mut().map(|run| &mut run.props);
        for props in runs.chain([&mut paragraph.mark]) {
            (props.size, props.size_complex) = (own, own);
        }
        let props = &mut *paragraph.props;
        for space in [&mut props.space_before, &mut props.space_after] {
            if let Some(ParagraphSpace::Fixed(space)) = space {
                space.0 = space.0 * size / NOMINAL_SIZE;
            }
        }
        if props.first_line.is_some_and(|first| first < Twips::ZERO) {
            let step = indent(size);
            let start = Twips(step * depth.max(1));
            props.indent_start = Some(start);
            props.first_line = Some(Twips(-step));
            let stop = props.tabs.active().next().copied();
            if let Some(stop) = stop {
                props.tabs = TabStops::default();
                props.tabs.set(TabStop {
                    position: start,
                    ..stop
                });
            }
        }
        Block::Paragraph(paragraph)
    });
    blocks.collect()
}

/// An object at a place in millimetres.
fn item(content: DrawingContent, [x, y, width, height]: [f64; 4], rotation: f32) -> GroupItem {
    let mut drawing = Drawing::new(content, twips(width), twips(height));
    drawing.rotation = rotation;
    GroupItem {
        x: twips(x),
        y: twips(y),
        drawing,
    }
}

/// Mirrors a path inside its box.
fn mirrored(path: &mut [PathCommand], mirror: [bool; 2]) {
    let turn = |point: &mut [f32; 2]| {
        for (value, is_mirrored) in point.iter_mut().zip(mirror) {
            if is_mirrored {
                *value = 1.0 - *value;
            }
        }
    };
    for step in path {
        match step {
            PathCommand::Move(p) | PathCommand::Line(p) => turn(p),
            PathCommand::Curve(a, b, c) => [a, b, c].into_iter().for_each(turn),
            PathCommand::Close => {}
        }
    }
}

impl Solver<'_, '_, '_, '_> {
    /// Everything to draw, the lowest first.
    fn drawn(&self) -> Vec<GroupItem> {
        let mut order = Vec::new();
        let mut open = vec![0];
        while let Some(index) = open.pop() {
            order.push(index);
            let node = &self.nodes[index];
            let children = node.children.iter().copied();
            match node.first_on_top {
                true => open.extend(children),
                false => open.extend(children.rev()),
            }
        }
        let mut out = Vec::new();
        for index in order {
            let node = &self.nodes[index];
            let mut items = match &self.connections[index] {
                Some(connection) => connection.draw(node),
                None => self.body(index),
            };
            items.extend(self.label(index));
            // Parts without a visible shape count as well.
            let shift = node.shape.as_ref().map_or(0, |shape| shape.order);
            out.push((i64::from(shift), items));
        }
        // One after the other moves past as many others as it says.
        let mut stack: Vec<_> = out.into_iter().enumerate().collect();
        let shifts: Vec<_> = stack.iter().map(|(_, (shift, _))| *shift).collect();
        for (number, shift) in shifts.into_iter().enumerate() {
            let at = stack.iter().position(|(own, _)| *own == number);
            if let Some(at) = at.filter(|_| shift != 0) {
                let shape = stack.remove(at);
                let to = (at as i64 + shift).clamp(0, stack.len() as i64);
                stack.insert(to as usize, shape);
            }
        }
        stack
            .into_iter()
            .flat_map(|(_, (_, items))| items)
            .collect()
    }

    /// The outline of a part with this visible size in millimetres, and the area
    /// for text in fractions of it. A turn by a right angle exchanges the sides.
    fn outline(&self, index: usize, size: [f64; 2]) -> (Geometry, [f32; 4]) {
        let Some(shape) = &self.nodes[index].shape else {
            return (rectangle(), WHOLE);
        };
        let quarter = ((shape.rotation / 90.0).round() as i32).rem_euclid(4);
        let mut own = size.map(|side| twips(side).0.max(1));
        if quarter % 2 == 1 {
            own.reverse();
        }
        let name = shape.preset.as_deref().unwrap_or("rect");
        let slant = self.slants[index].filter(|_| name == "trapezoid");
        let slant = slant.map(|slant| format!("val {:.0}", slant * 100_000.0));
        let guides = match &slant {
            Some(slant) => vec![("adj", &**slant)],
            None => shape.guides(),
        };
        let geometry = preset(name, own, guides).unwrap_or_else(rectangle);
        let [left, top, right, bottom] = geometry.text;
        let area = match quarter {
            1 => [1.0 - bottom, left, 1.0 - top, right],
            2 => [1.0 - right, 1.0 - bottom, 1.0 - left, 1.0 - top],
            3 => [top, 1.0 - right, bottom, 1.0 - left],
            _ => geometry.text,
        };
        (geometry, area)
    }

    /// The shape of a part without its text.
    fn body(&self, index: usize) -> Vec<GroupItem> {
        let node = &self.nodes[index];
        let Some(shape) = node.shape.as_ref().filter(|shape| !shape.hidden) else {
            return Vec::new();
        };
        let Some(paint) = shape.paint.outlines.first() else {
            return Vec::new();
        };
        let [x, y, width, height] = self.areas[index];
        let (geometry, _) = self.outline(index, [width, height]);
        let mut outlines = geometry.outlines(paint.fill.as_ref(), (paint.stroke, paint.ends));
        for outline in &mut outlines {
            mirrored(&mut outline.path, shape.mirror);
        }
        if outlines.is_empty() {
            return Vec::new();
        }
        let is_turned = (45.0..135.0).contains(&shape.rotation.rem_euclid(180.0));
        let area = match is_turned {
            true => [
                x + (width - height) / 2.0,
                y + (height - width) / 2.0,
                height,
                width,
            ],
            false => [x, y, width, height],
        };
        let content = DrawingContent::Shape(Shape {
            outlines,
            text: None,
            halos: shape.paint.halos.clone(),
        });
        vec![item(content, area, shape.rotation + self.turns[index])]
    }

    /// The text of a part.
    fn label(&self, index: usize) -> Option<GroupItem> {
        let node = &self.nodes[index];
        let text = node.text.as_ref()?;
        let turn = self.turns[index] + node.shape.as_ref().map_or(0.0, |shape| shape.rotation);
        let rotation = match text.turn {
            TextTurn::Upright => 0.0,
            TextTurn::Whole => turn,
            TextTurn::Readable => {
                let turn = turn.rem_euclid(360.0);
                match turn > 90.0 && turn <= 270.0 {
                    true => turn - 180.0,
                    false => turn,
                }
            }
        };
        let content = DrawingContent::Shape(Shape {
            outlines: Vec::new(),
            text: Some(TextBox {
                blocks: sized(text, self.sizes(index)).into(),
                before: Vec::new(),
                continues: false,
                area: WHOLE,
                insets: self
                    .margins(index)
                    .map(|margin| Twips((margin * POINT) as i32)),
                direction: text.direction,
                stays_upright: false,
                rotation: 0.0,
                clips: false,
                align: match text.anchor {
                    0.0 => CellAlign::Top,
                    1.0 => CellAlign::Bottom,
                    _ => CellAlign::Center,
                },
                place: text.centered.then_some(Alignment::Center),
                columns: None,
                fit: TextFit::Spill,
                color: None,
                warp: None,
            }),
            halos: Vec::new(),
        });
        Some(item(content, self.text_area(index), rotation))
    }

    /// Where the text of a part is.
    fn text_area(&self, index: usize) -> [f64; 4] {
        let [x, y, width, height] = self.areas[index];
        let (_, area) = self.outline(index, [width, height]);
        let [left, top, right, bottom] = area.map(f64::from);
        [
            x + left * width,
            y + top * height,
            (right - left) * width,
            (bottom - top) * height,
        ]
    }

    /// Space around the text of a part in points: left, top, right, bottom.
    fn margins(&self, index: usize) -> [f64; 4] {
        // What Office takes where the definition says nothing.
        const USUAL: f64 = 0.56;
        let size = self.fixed_size(index);
        let usual = size.unwrap_or_else(|| f64::from(self.sizes(index)[0])) * USUAL;
        let own = self.nodes[index].text.as_ref().map(|text| text.insets);
        let own = own
            .unwrap_or_default()
            .map(|inset| Some(f64::from(inset?.0) / POINT));
        std::array::from_fn(|i| {
            let margin = own[i].or_else(|| self.value(index, MARGINS[i]));
            margin.unwrap_or(usual).max(0.0)
        })
    }
}
