//! Reader for SmartArt. Office stores the finished drawing of a diagram next to
//! its data. Where it is missing, the parts of the diagram are read with the rules
//! by which the layout arranges them.

mod definition;

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::diagram::{
    Algorithm, Diagram, DiagramNode, DiagramShape, DiagramText, NOMINAL_SIZE, TextLevel, TextTurn,
};
use foliarch_core::drawing::{
    Drawing, DrawingContent, Fill, GroupItem, PathCommand, Shape, ShapeOutline, TextBox,
};
use foliarch_core::word::{
    Alignment, Block, Color, EdgeTab, Inline, LineHeight, LineSpacing, Paragraph, ParagraphSpace,
    Rgb, Run, RunProps, TabAlign, TabStop, TabStops,
};
use foliarch_core::{Result, Twips};
use roxmltree::{Document, Node};

use super::body::BodyReader;
use super::color;
use super::drawing::{child, emu, turn};
use super::geometry::{WHOLE, fraction};
use super::paint::style_reference;
use super::plain_text::TextLook;
use super::xml::{find, integer, is_on, qualified_attr};
use crate::package::{Relationships, parse_xml};
use definition::{Definition, Part, Points, properties};

/// Which colour of a list a shape gets.
const REPEATS: &str = "repeat";
/// Most colours of a list, which is read for every shape.
const MAX_COLORS: usize = 100;

impl BodyReader<'_, '_, '_> {
    /// Reads the drawing of `dgm:relIds`, if the file has one.
    pub fn diagram(
        &mut self,
        ids: Node,
        width: Twips,
        height: Twips,
    ) -> Result<Option<DrawingContent>> {
        let Some(data) = qualified_attr(ids, "dm").and_then(|id| self.target(id)) else {
            return Ok(None);
        };
        let Some(xml) = self.package.read_xml(&data)? else {
            return Ok(None);
        };
        let doc = parse_xml(&data, &xml, self.limits)?;
        let mut items = vec![self.canvas_background(doc.root_element(), width, height)?];
        let colors = self.label_colors(ids)?;
        let points = doc.descendants().filter(|n| n.tag_name().name() == "pt");
        let colors: HashMap<String, Rgb> = points
            .filter_map(|n| {
                let props = child(n, "prSet")?;
                let colors = colors.get(props.attribute("presStyleLbl")?)?;
                let index = props.attribute("presStyleIdx").and_then(integer);
                let index = usize::try_from(index.unwrap_or(0)).unwrap_or(0);
                let color = colors.get(index % colors.len().max(1))?;
                Some((n.attribute("modelId")?.to_owned(), *color))
            })
            .collect();
        let extension = find(doc.root_element(), "dataModelExt");
        let drawing = extension.and_then(|n| n.attribute("relId"));
        let part = drawing.and_then(|id| self.target(id));
        let xml = match &part {
            Some(part) => self.package.read_xml(part)?,
            None => None,
        };
        let (Some(part), Some(xml)) = (part, xml) else {
            return self.arranged(ids, &data, doc.root_element(), items);
        };
        let stored = parse_xml(&part, &xml, self.limits)?;
        // Some programs store a drawing without a shape.
        let tree = child(stored.root_element(), "spTree");
        let Some(tree) = tree.filter(|n| child(*n, "sp").is_some()) else {
            return self.arranged(ids, &data, doc.root_element(), items);
        };
        // A group can change the size of the frame, for which the shapes are made.
        let frame = ids
            .ancestors()
            .find(|n| n.tag_name().name() == "graphicFrame");
        let frame = frame.and_then(|n| child(child(n, "xfrm")?, "ext"));
        let scale = [("cx", width), ("cy", height)].map(|(name, size)| {
            // Workbooks have no size here.
            let own = frame.and_then(|n| emu(n, name));
            let own = own.filter(|own| *own > Twips::ZERO).unwrap_or(size);
            size.0 as f32 / own.0.max(1) as f32
        });
        let relationships = self.package.relationships(&part)?;
        let outer = std::mem::replace(&mut self.relationships, relationships);
        let result = tree
            .children()
            .filter(|n| n.tag_name().name() == "sp")
            .try_for_each(|n| {
                let id = n.attribute("modelId");
                self.diagram_color = id.and_then(|id| colors.get(id)).copied();
                self.diagram_shape(n, scale, &mut items)
            });
        self.diagram_color = None;
        self.relationships = outer;
        result?;
        Ok(Some(DrawingContent::Group(items)))
    }

    /// The colours of text for each kind of shape in a diagram. The stored
    /// drawing only has those of its style, which these replace.
    fn label_colors(&mut self, ids: Node) -> Result<HashMap<String, Vec<Rgb>>> {
        let mut out = HashMap::new();
        let Some(part) = qualified_attr(ids, "cs").and_then(|id| self.target(id)) else {
            return Ok(out);
        };
        let Some(xml) = self.package.read_xml(&part)? else {
            return Ok(out);
        };
        let doc = parse_xml(&part, &xml, self.limits)?;
        for n in doc
            .descendants()
            .filter(|n| n.tag_name().name() == "styleLbl")
        {
            let (Some(name), Some(list)) = (n.attribute("name"), child(n, "txFillClrLst")) else {
                continue;
            };
            let colors = list.children().filter(Node::is_element);
            let colors: Vec<_> = colors
                .filter_map(|n| Some(color::element(n, &self.ctx.theme)?.0))
                .collect();
            if !colors.is_empty() {
                out.insert(name.to_owned(), colors);
            }
        }
        Ok(out)
    }

    fn target(&self, id: &str) -> Option<String> {
        let relationship = self.relationships.get(id)?;
        (!relationship.external).then(|| relationship.target.clone())
    }

    fn diagram_shape(
        &mut self,
        node: Node,
        scale: [f32; 2],
        out: &mut Vec<GroupItem>,
    ) -> Result<()> {
        let place = |transform: Option<Node>| {
            let number = |element, name, scale: f32| {
                let n = transform.and_then(|n| child(n, element));
                let length = n.and_then(|n| emu(n, name)).unwrap_or_default();
                Twips((length.0 as f32 * scale) as i32)
            };
            let [x, y] = scale;
            let position = [number("off", "x", x), number("off", "y", y)];
            (position, [number("ext", "cx", x), number("ext", "cy", y)])
        };
        let transform = child(node, "spPr").and_then(|n| child(n, "xfrm"));
        let ([x, y], [width, height]) = place(transform);
        let content = self.shape(node, width, height)?;
        let mut drawing = Drawing::new(content, width, height);
        // The text can have an area of its own.
        let area = child(node, "txXfrm");
        let text = match &mut drawing.content {
            DrawingContent::Shape(shape) if area.is_some() => shape.text.take(),
            _ => None,
        };
        turn(&mut drawing, node);
        let shape_angle = drawing.rotation;
        out.push(GroupItem { x, y, drawing });

        if let Some(text) = text {
            let ([x, y], [width, height]) = place(area);
            let content = DrawingContent::Shape(Shape {
                outlines: Vec::new(),
                text: Some(TextBox {
                    area: WHOLE,
                    ..text
                }),
                halos: Vec::new(),
            });
            let mut drawing = Drawing::new(content, width, height);
            let angle = area.and_then(|n| n.attribute("rot")).and_then(integer);
            // It comes on top of the rotation of the shape.
            let angle = (angle.unwrap_or(0) % 21_600_000) as f32 / 60_000.0;
            drawing.rotation = (shape_angle + angle) % 360.0;
            out.push(GroupItem { x, y, drawing });
        }
        Ok(())
    }
}

/// The looks of the shapes in a diagram, by the name of their kind.
struct Looks<'d> {
    /// `dgm:style` of the quick style.
    styles: HashMap<&'d str, Node<'d, 'd>>,
    /// Lists of colours.
    colors: HashMap<&'d str, Node<'d, 'd>>,
}

impl<'d> Looks<'d> {
    fn of(styles: Node<'d, 'd>, colors: Node<'d, 'd>) -> Self {
        let named = |root: Node<'d, 'd>| {
            let labels = root.children();
            let labels = labels.filter(|n| n.tag_name().name() == "styleLbl");
            labels.filter_map(|n| Some((n.attribute("name")?, n)))
        };
        Self {
            styles: named(styles)
                .filter_map(|(name, n)| Some((name, child(n, "style")?)))
                .collect(),
            colors: named(colors).collect(),
        }
    }
}

impl BodyReader<'_, '_, '_> {
    /// Reads a diagram without a finished drawing. `None` if it has something
    /// that cannot be arranged.
    fn arranged(
        &mut self,
        ids: Node,
        data: &str,
        model: Node,
        mut items: Vec<GroupItem>,
    ) -> Result<Option<DrawingContent>> {
        let mut texts = Vec::new();
        for id in ["lo", "qs", "cs"] {
            let part = qualified_attr(ids, id).and_then(|id| self.target(id));
            let Some(part) = part else { return Ok(None) };
            let Some(xml) = self.package.read_xml(&part)? else {
                return Ok(None);
            };
            texts.push((part, xml));
        }
        let mut parsed = Vec::new();
        for (part, xml) in &texts {
            parsed.push(parse_xml(part, xml, self.limits)?);
        }
        let [layout, styles, colors] = &parsed[..] else {
            return Ok(None);
        };
        let Some(points) = Points::read(model) else {
            return Ok(None);
        };
        if points.is_empty() {
            return Ok(Some(DrawingContent::Group(items)));
        }
        let definition = Definition::new(layout.root_element(), &points);
        let Some((parts, mut nodes)) = definition.parts() else {
            return Ok(None);
        };
        let looks = Looks::of(styles.root_element(), colors.root_element());
        // Pictures and links belong to the part with the data.
        let relationships: Relationships = self.package.relationships(data)?;
        let outer = std::mem::replace(&mut self.relationships, relationships);
        let steps = steps(&nodes);
        let mut with_steps = parts.iter().zip(&mut nodes).zip(steps).enumerate();
        let read: Result<()> = with_steps.try_for_each(|(index, ((part, node), step))| {
            let properties = properties(points.nodes[part.point]);
            let get = |name| properties.and_then(|n| n.attribute(name));
            let share = |name| get(name).and_then(fraction);
            node.scale = ["custScaleX", "custScaleY"].map(|name| share(name).unwrap_or(1.0));
            node.shift = ["custLinFactX", "custLinFactY"].map(|name| share(name).unwrap_or(0.0));
            node.neighbor_shift = ["custLinFactNeighborX", "custLinFactNeighborY"]
                .map(|name| share(name).unwrap_or(0.0));
            // The text on a step of a pyramid belongs to that step.
            let styled = &parts[step.filter(|_| part.is_text).unwrap_or(index)];
            let label = self::properties(points.nodes[styled.point]);
            let label = label.and_then(|n| n.attribute("presStyleLbl"));
            let label = label.or_else(|| styled.definition.attribute("styleLbl"));
            let label = label.filter(|label| !label.is_empty()).unwrap_or("node1");
            let style = self.look(&looks, label, &points, styled);
            let style = Document::parse(&style).ok();
            // The user can have chosen another one, for the shape or its data.
            let shown = points.shown[part.point].first();
            let owners = [Some(part.point), shown.copied()].into_iter().flatten();
            let mut own = owners.filter_map(|n| child(self::properties(points.nodes[n])?, "style"));
            let style = own.next().or(style.as_ref().map(|doc| doc.root_element()));
            node.shape = self.part_shape(&points, part, style)?;
            if part.is_text {
                node.text = self.part_text(&points, part, style)?;
            }
            Ok(())
        });
        self.relationships = outer;
        read?;
        // Some parts follow what the user changed in another one beside them.
        for (index, part) in parts.iter().enumerate() {
            let Some(leader) = part.definition.attribute("moveWith") else {
                continue;
            };
            let mut siblings = nodes[nodes[index].parent].children.iter();
            let leader = siblings.find(|n| parts[**n].definition.attribute("name") == Some(leader));
            if let Some(leader) = leader.copied() {
                nodes[index].scale = nodes[leader].scale;
                nodes[index].leader = Some(leader);
            }
        }
        let (width, height) = items
            .first()
            .map_or_else(Default::default, |n| (n.drawing.width, n.drawing.height));
        let content = DrawingContent::Diagram(Arc::new(Diagram { nodes }));
        items.push(GroupItem {
            x: Twips::ZERO,
            y: Twips::ZERO,
            drawing: Drawing::new(content, width, height),
        });
        Ok(Some(DrawingContent::Group(items)))
    }

    /// The style of a shape as `a:style`, with the colours of the diagram.
    fn look(&self, looks: &Looks, label: &str, points: &Points, part: &Part) -> String {
        let theme = &self.ctx.theme;
        let properties = properties(points.nodes[part.point]);
        let number = |name| {
            let value = properties.and_then(|n| n.attribute(name));
            value.and_then(integer).unwrap_or(0).max(0) as usize
        };
        let (index, count) = (number("presStyleIdx"), number("presStyleCnt"));
        let style = looks.styles.get(label);
        let colors = looks.colors.get(label);
        let mut out = String::from("<style>");
        for (name, list) in [
            ("lnRef", "linClrLst"),
            ("fillRef", "fillClrLst"),
            ("effectRef", "effectClrLst"),
            ("fontRef", "txFillClrLst"),
        ] {
            let reference = style.and_then(|n| child(*n, name));
            let list = colors.and_then(|n| child(*n, list));
            let color = list.and_then(|n| {
                let colors = n.children().filter(Node::is_element).take(MAX_COLORS);
                let colors: Vec<_> = colors.filter_map(|n| color::element(n, theme)).collect();
                pick(&colors, n.attribute("meth").unwrap_or("span"), index, count)
            });
            let color = color.or_else(|| color::read_transparent(reference?, theme));
            let number = reference.and_then(|n| n.attribute("idx")).unwrap_or("0");
            out.push_str(&format!("<{name} idx=\"{number}\">"));
            if let Some((Rgb(r, g, b), opacity)) = color {
                let alpha = (opacity * 100_000.0) as i32;
                out.push_str(&format!(
                    "<srgbClr val=\"{r:02X}{g:02X}{b:02X}\"><alpha val=\"{alpha}\"/></srgbClr>"
                ));
            }
            out.push_str(&format!("</{name}>"));
        }
        out + "</style>"
    }

    /// Reads what a part draws, if it is visible or has text.
    fn part_shape(
        &mut self,
        points: &Points,
        part: &Part,
        style: Option<Node>,
    ) -> Result<Option<DiagramShape>> {
        let Some(shape) = part.shape else {
            return Ok(None);
        };
        let is_set = |name| {
            shape
                .attribute(name)
                .is_some_and(|v| matches!(v, "1" | "true"))
        };
        let point = points.nodes[part.point];
        // What the user changed in the shape itself or in its data.
        let mut own: Vec<_> = child(point, "spPr").into_iter().collect();
        let shown = points.shown[part.point].first();
        own.extend(shown.and_then(|data| child(points.nodes[*data], "spPr")));
        let preset = own.iter().find_map(|n| child(*n, "prstGeom"));
        let name = preset.and_then(|n| n.attribute("prst"));
        let name = name.or_else(|| shape.attribute("type")).unwrap_or_default();
        if name.is_empty() || name == "none" {
            return Ok(None);
        }
        let adjustments = match preset.and_then(|n| child(n, "avLst")) {
            Some(list) => {
                let guides = list.children().filter(Node::is_element);
                guides
                    .filter_map(|n| {
                        let guide = |name| n.attribute(name).map(str::to_owned);
                        Some((guide("name")?, guide("fmla")?))
                    })
                    .collect()
            }
            None => {
                let list = child(shape, "adjLst").into_iter();
                let list = list.flat_map(|n| n.children()).filter(Node::is_element);
                list.flat_map(|n| adjustment(name, n)).collect()
            }
        };
        let mut paint = Shape::default();
        let hidden = is_set("hideGeom");
        if !hidden {
            let mut fill = None;
            for n in &own {
                fill = fill.or(self.fill(*n)?);
            }
            let fill = fill.unwrap_or_else(|| {
                let (n, index) = style_reference(style, "fillRef")?;
                let (color, opacity) = color::read_transparent(n, &self.ctx.theme)?;
                let fill = self.theme_fill(color, index as usize - 1);
                Some(Fill {
                    opacity: fill.opacity * opacity,
                    ..fill
                })
            });
            let line = own.iter().find_map(|n| child(*n, "ln"));
            let (stroke, ends) = self.line(line, style_reference(style, "lnRef"))?;
            let effects = own.iter().find(|n| child(**n, "effectLst").is_some());
            paint.halos = self.halos(effects.copied(), style);
            paint.outlines.push(ShapeOutline {
                path: vec![PathCommand::Close],
                fill: fill.filter(|fill| fill.opacity > 0.0),
                stroke,
                ends,
            });
        }
        let changed = properties(point);
        let changed = |name| changed.and_then(|n| n.attribute(name));
        let turn = changed("custAng").and_then(integer).unwrap_or(0);
        let is_yes = |name| changed(name).is_some_and(|v| matches!(v, "1" | "true"));
        let rotation: Option<f32> = shape.attribute("rot").and_then(|v| v.parse().ok());
        Ok(Some(DiagramShape {
            preset: (name != "conn").then(|| name.to_owned()),
            adjustments,
            rotation: (rotation.filter(|v| v.is_finite()).unwrap_or(0.0) + turn as f32 / 60_000.0)
                % 360.0,
            mirror: ["custFlipHor", "custFlipVert"].map(is_yes),
            order: shape.attribute("zOrderOff").and_then(integer).unwrap_or(0),
            hidden,
            paint,
        }))
    }

    /// Reads the text of the data that a part shows. Its paragraphs get the
    /// formatting that Office gives them in the drawings that it stores.
    fn part_text(
        &mut self,
        points: &Points,
        part: &Part,
        style: Option<Node>,
    ) -> Result<Option<DiagramText>> {
        let font = style.and_then(|n| child(n, "fontRef"));
        let color = font.and_then(|n| color::read_transparent(n, &self.ctx.theme));
        let shown = &points.shown[part.point];
        let top = shown.iter().map(|point| points.depths[*point]).min();
        let get = |name| part.parameters.get(name).copied();
        let first_bullet = get("stBulletLvl").and_then(integer).unwrap_or(2).max(1) as usize;
        let (mut paragraphs, mut levels) = (Vec::new(), Vec::new());
        let (mut has_items, mut has_text) = (false, false);
        for point in shown {
            let n = points.nodes[*point];
            let Some(text) = child(n, "t") else { continue };
            let is_fixed = properties(n).and_then(|n| n.attribute("custT")) == Some("1");
            let level = points.depths[*point] - top.unwrap_or(0) + 1;
            let look = TextLook {
                color,
                ..TextLook::default()
            };
            let blocks = self.plain_text(text, look)?;
            let sources = text.children().filter(|n| n.tag_name().name() == "p");
            for (block, source) in blocks.into_iter().zip(sources) {
                let Block::Paragraph(mut paragraph) = block else {
                    continue;
                };
                has_text |= !paragraph.runs.is_empty();
                let depth = (level + 1).saturating_sub(first_bullet).min(9) as u8;
                has_items |= depth > 0;
                arrange_paragraph(
                    &mut paragraph,
                    source,
                    depth,
                    is_fixed,
                    self.slide.is_some(),
                );
                levels.push(match depth {
                    _ if is_fixed => TextLevel::Fixed,
                    0 => TextLevel::Primary,
                    depth => TextLevel::Secondary(depth),
                });
                paragraphs.push(paragraph);
            }
        }
        if !has_text {
            return Ok(None);
        }
        let alignment = |name, usual| match get(name).unwrap_or(usual) {
            "l" => Alignment::Start,
            "r" => Alignment::End,
            _ => Alignment::Center,
        };
        for paragraph in &mut paragraphs {
            let props = &mut paragraph.props;
            let is_rtl = props.rtl == Some(true);
            props.alignment = props.alignment.or(Some(match (has_items, is_rtl) {
                (true, false) => alignment("shpTxLTRAlignCh", "l"),
                // Sides are those of the page, but alignments those of the text.
                (true, true) => match alignment("shpTxRTLAlignCh", "r") {
                    Alignment::End => Alignment::Start,
                    Alignment::Start => Alignment::End,
                    other => other,
                },
                (false, false) => alignment("parTxLTRAlign", "ctr"),
                (false, true) => match alignment("parTxRTLAlign", "ctr") {
                    Alignment::End => Alignment::Start,
                    Alignment::Start => Alignment::End,
                    other => other,
                },
            }));
        }
        // What the user set for the text of the first point counts for all.
        let body = shown.first().and_then(|n| child(points.nodes[*n], "t"));
        let body = body.and_then(|n| child(n, "bodyPr"));
        let own = |name| body.and_then(|n| n.attribute(name));
        let anchor = own("anchor").unwrap_or(match has_items {
            true => get("txAnchorVertCh").unwrap_or("t"),
            false => get("txAnchorVert").unwrap_or("mid"),
        });
        let across = match has_items {
            true => get("txAnchorHorzCh"),
            false => get("txAnchorHorz"),
        };
        Ok(Some(DiagramText {
            blocks: paragraphs.into_iter().map(Block::Paragraph).collect(),
            levels,
            anchor: match anchor {
                "t" => 0.0,
                "b" => 1.0,
                _ => 0.5,
            },
            centered: own("anchorCtr").map_or(across == Some("ctr"), |v| is_on(Some(v))),
            direction: own("vert").map_or_else(Default::default, |v| self.text_direction(v)),
            insets: ["lIns", "tIns", "rIns", "bIns"].map(|name| emu(body?, name)),
            turn: match get("autoTxRot") {
                Some("grav") => TextTurn::Readable,
                Some("none") => TextTurn::Whole,
                _ => TextTurn::Upright,
            },
        }))
    }
}

/// The step of a pyramid beside each part.
fn steps(nodes: &[DiagramNode]) -> Vec<Option<usize>> {
    let of = nodes.iter().map(|node| {
        let level = &nodes[node.parent];
        let Algorithm::Pyramid { step, .. } = &nodes[level.parent].algorithm else {
            return None;
        };
        let mut siblings = level.children.iter().copied();
        siblings.find(|n| nodes[*n].name == *step)
    });
    of.collect()
}

/// The colour of a shape from a list, by `ST_ClrAppMethod`.
fn pick(colors: &[(Rgb, f32)], method: &str, index: usize, count: usize) -> Option<(Rgb, f32)> {
    let (first, last) = (*colors.first()?, colors.len() - 1);
    if method == REPEATS || last == 0 {
        return Some(colors[index % colors.len()]);
    }
    // The other methods go from the first colour to the last one, `cycle` also
    // back.
    let steps = match method {
        "cycle" => count,
        _ => count.saturating_sub(1),
    };
    if steps == 0 {
        return Some(first);
    }
    let mut way = (index % (steps + 1)) as f32 / steps as f32;
    if method == "cycle" {
        way = 1.0 - (2.0 * way - 1.0).abs();
    }
    let at = way * last as f32;
    let before = (at as usize).min(last - 1);
    let ((from, a), (to, b)) = (colors[before], colors[before + 1]);
    let share = at - before as f32;
    Some((color::between(from, to, share), a + (b - a) * share))
}

/// Reads `dgm:adj` for a preset. Its guides have numbers only if there are
/// several.
fn adjustment(preset: &str, n: Node) -> Vec<(String, String)> {
    let index = n.attribute("idx").and_then(integer).unwrap_or(1);
    let value: Option<f64> = n.attribute("val").and_then(|v| v.parse().ok());
    let Some(value) = value.filter(|v| v.is_finite()) else {
        return Vec::new();
    };
    // Some guides are angles.
    let is_angle = match preset {
        "arc" | "chord" | "pie" => true,
        "blockArc" => index < 3,
        "circularArrow" | "leftCircularArrow" | "leftRightCircularArrow" => {
            matches!(index, 2..=4)
        }
        _ => false,
    };
    let unit = if is_angle { 60_000.0 } else { 100_000.0 };
    let formula = format!("val {}", (value * unit).round() as i64);
    let mut out = vec![(format!("adj{index}"), formula.clone())];
    if index == 1 {
        out.push(("adj".to_owned(), formula));
    }
    out
}

/// Gives a paragraph the spacing, the indents and the bullet that Office stores,
/// for text of the nominal size. `depth` is that in a list, or 0.
fn arrange_paragraph(
    paragraph: &mut Paragraph,
    source: Node,
    depth: u8,
    is_fixed: bool,
    on_slide: bool,
) {
    /// The size that text without one gets elsewhere, in twips.
    const NOMINAL: Twips = Twips(NOMINAL_SIZE * 20);
    let own = child(source, "pPr");
    let has = |name| own.is_some_and(|n| child(n, name).is_some());
    let is_set = |name| own.is_some_and(|n| n.attribute(name).is_some());
    if !is_fixed {
        let runs = paragraph.runs.iter_mut().map(|run| &mut run.props);
        for props in runs.chain([&mut paragraph.mark]) {
            (props.size, props.size_complex) = (Some(NOMINAL), Some(NOMINAL));
        }
    }
    let sizes = paragraph.runs.iter().filter_map(|run| run.props.size);
    let size = sizes.max().or(paragraph.mark.size).unwrap_or(NOMINAL);
    let props = &mut paragraph.props;
    if !is_set("algn") {
        props.alignment = None;
    }
    if !has("lnSpc") {
        props.line_height = LineHeight::from(LineSpacing::Multiple(216));
    }
    if !has("spcAft") {
        let share = if depth == 0 { 0.35 } else { 0.15 };
        // Percentages are parts of a line of text in Office.
        let after = size.0 as f32 * share * 1.2;
        props.space_after = Some(ParagraphSpace::Fixed(Twips(after as i32)));
    }
    let has_bullet = ["buNone", "buChar", "buAutoNum", "buBlip"]
        .iter()
        .any(|n| has(n));
    if depth == 0 || has_bullet || paragraph.runs.is_empty() {
        return;
    }
    let indent = Twips(size.0 * i32::from(depth));
    props.indent_start = Some(indent);
    props.first_line = Some(-size);
    let mut content = vec![Inline::Text("\u{2022}".to_owned())];
    if on_slide {
        content.push(Inline::EdgeTab(EdgeTab {
            align: Alignment::Start,
            indented: true,
            gap: None,
            leader: None,
        }));
    } else {
        let mut tabs = TabStops::default();
        tabs.set(TabStop {
            position: indent,
            align: TabAlign::Start,
            leader: None,
        });
        props.tabs = tabs;
        content.push(Inline::Tab);
    }
    let first = &paragraph.runs[0].props;
    let label = Run {
        props: RunProps {
            underline: Some(None),
            strike: Some(false),
            double_strike: Some(false),
            color: first.color.or(Some(Color::Rgb(Rgb(0, 0, 0)))),
            ..first.clone().into_inner()
        }
        .into(),
        content,
        ..Default::default()
    };
    paragraph.runs.insert(0, label);
}
