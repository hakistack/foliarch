//! Reader for shapes on top of a chart (`c:userShapes`).

use foliarch_core::drawing::{Drawing, DrawingContent, GroupItem};
use foliarch_core::{Result, Twips};
use roxmltree::Node;

use super::number;
use crate::docx::body::BodyReader;
use crate::docx::drawing::{child, emu, turn};
use crate::docx::xml::find;
use crate::package::parse_xml;

impl BodyReader<'_, '_, '_> {
    /// Reads the shapes on top of a chart
    /// (`ChartDrawingFragment` in `chartdrawingfragment.cxx`).
    pub(super) fn chart_shapes(
        &mut self,
        part: &str,
        size: [Twips; 2],
        out: &mut Vec<GroupItem>,
    ) -> Result<()> {
        let Some(xml) = self.package.read_xml(part)? else {
            let message = "the part with the shapes on top of a chart is missing";
            self.ctx.unsupported("docx.chart-shapes", message);
            return Ok(());
        };
        let doc = parse_xml(part, &xml, self.limits)?;
        let relationships = self.package.relationships(part)?;
        let outer = std::mem::replace(&mut self.relationships, relationships);
        let mut anchors = doc.root_element().children().filter(Node::is_element);
        let result = anchors.try_for_each(|anchor| self.chart_shape(anchor, size, out));
        self.relationships = outer;
        result
    }

    fn chart_shape(
        &mut self,
        anchor: Node,
        size: [Twips; 2],
        out: &mut Vec<GroupItem>,
    ) -> Result<()> {
        // A corner in fractions of the chart's size.
        let corner = |name| {
            let n = child(anchor, name)?;
            let part = |name| number(child(n, name)?.text()?);
            let at = |part: f64, size: Twips| (part.clamp(-10.0, 10.0) * f64::from(size.0)) as i32;
            Some([at(part("x")?, size[0]), at(part("y")?, size[1])])
        };
        let object = anchor.children().find(|n| {
            matches!(
                n.tag_name().name(),
                "sp" | "cxnSp" | "pic" | "grpSp" | "graphicFrame"
            )
        });
        let end = match anchor.tag_name().name() {
            "relSizeAnchor" => corner("to"),
            "absSizeAnchor" => corner("from").and_then(|[x, y]| {
                let n = child(anchor, "ext")?;
                Some([x + emu(n, "cx")?.0, y + emu(n, "cy")?.0])
            }),
            _ => return Ok(()),
        };
        let (Some(object), Some(start), Some(end)) = (object, corner("from"), end) else {
            let message = "a shape on top of a chart has no readable position or content";
            self.ctx.unsupported("docx.chart-shapes", message);
            return Ok(());
        };
        let [mut x, mut y] = [start[0].min(end[0]), start[1].min(end[1])];
        let mut extent = [(start[0] - end[0]).abs(), (start[1] - end[1]).abs()];
        let mut place = Drawing::new(DrawingContent::Group(Vec::new()), Twips(0), Twips(0));
        turn(&mut place, object);
        if (45.0..135.0).contains(&place.rotation.rem_euclid(180.0)) {
            // The anchor surrounds the shape after its turn.
            let [width, height] = extent;
            (x, y) = (x + (width - height) / 2, y + (height - width) / 2);
            extent = [height, width];
        }
        let [width, height] = extent.map(Twips);
        let content = match object.tag_name().name() {
            "graphicFrame" => {
                find(object, "graphicData").and_then(|n| n.children().find(Node::is_element))
            }
            _ => Some(object),
        };
        let Some(content) = content else {
            return Ok(());
        };
        let content = self.graphic(content, width, height, 1)?;
        let mut drawing = Drawing::new(content, width, height);
        turn(&mut drawing, object);
        out.push(GroupItem {
            x: Twips(x),
            y: Twips(y),
            drawing,
        });
        Ok(())
    }
}
