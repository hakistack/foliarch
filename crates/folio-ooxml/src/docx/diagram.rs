//! Reader for SmartArt. Word stores the finished drawing of a diagram next to
//! its data, so nothing has to be arranged here.

use std::collections::HashMap;

use folio_core::drawing::{Drawing, DrawingContent, GroupItem, Shape, TextBox};
use folio_core::word::Rgb;
use folio_core::{Result, Twips};
use roxmltree::Node;

use super::body::BodyReader;
use super::color;
use super::drawing::{child, emu, turn};
use super::geometry::WHOLE;
use super::xml::{find, integer, qualified_attr};
use crate::package::parse_xml;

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
        let Some(part) = drawing.and_then(|id| self.target(id)) else {
            return Ok(None);
        };
        let Some(xml) = self.package.read_xml(&part)? else {
            return Ok(None);
        };
        let doc = parse_xml(&part, &xml, self.limits)?;
        // Some programs store a drawing without a shape.
        let tree = child(doc.root_element(), "spTree");
        let Some(tree) = tree.filter(|n| child(*n, "sp").is_some()) else {
            return Ok(None);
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
