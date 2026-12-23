//! Reader for SmartArt. Word stores the finished drawing of a diagram next to
//! its data, so nothing has to be arranged here.

use folio_core::drawing::{Drawing, DrawingContent, GroupItem, Shape, TextBox};
use folio_core::word::{
    Alignment, Block, BreakKind, Color, Inline, LineHeight, LineSpacing, Paragraph, ParagraphProps,
    ParagraphSpace, Run, RunProps, TabAlign, TabStop, TabStops, Underline, UnderlinePattern,
    VerticalAlign,
};
use folio_core::{Result, Twips};
use roxmltree::Node;

use super::body::BodyReader;
use super::color;
use super::drawing::{child, emu, turn};
use super::geometry::{WHOLE, fraction};
use super::xml::{find, integer, is_on, limited, qualified_attr};
use crate::package::parse_xml;

/// Height of a line relative to the font size, for spacing in percent.
const LINE: f32 = 1.2;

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
        let extension = find(doc.root_element(), "dataModelExt");
        let drawing = extension.and_then(|n| n.attribute("relId"));
        let Some(part) = drawing.and_then(|id| self.target(id)) else {
            return Ok(None);
        };
        let Some(xml) = self.package.read_xml(&part)? else {
            return Ok(None);
        };
        let doc = parse_xml(&part, &xml, self.limits)?;
        let Some(tree) = child(doc.root_element(), "spTree") else {
            return Ok(None);
        };
        let relationships = self.package.relationships(&part)?;
        let outer = std::mem::replace(&mut self.relationships, relationships);
        let result = tree
            .children()
            .filter(|n| n.tag_name().name() == "sp")
            .try_for_each(|n| self.diagram_shape(n, &mut items));
        self.relationships = outer;
        result?;
        Ok(Some(DrawingContent::Group(items)))
    }

    fn target(&self, id: &str) -> Option<String> {
        let relationship = self.relationships.get(id)?;
        (!relationship.external).then(|| relationship.target.clone())
    }

    fn diagram_shape(&mut self, node: Node, out: &mut Vec<GroupItem>) -> Result<()> {
        let place = |transform: Option<Node>| {
            let number = |element, name| {
                let n = transform.and_then(|n| child(n, element));
                n.and_then(|n| emu(n, name)).unwrap_or_default()
            };
            let position = [number("off", "x"), number("off", "y")];
            (position, [number("ext", "cx"), number("ext", "cy")])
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

    /// Reads `a:txBody`, whose paragraphs are not those of Word.
    pub fn plain_text(&mut self, node: Node) -> Vec<Block> {
        let body = child(node, "bodyPr");
        let fit = body.and_then(|n| child(n, "normAutofit"));
        let share = |name| fit.and_then(|n| n.attribute(name)).and_then(fraction);
        let scale = share("fontScale").unwrap_or(1.0);
        let less = share("lnSpcReduction").unwrap_or(0.0);
        let paragraphs = node.children().filter(|n| n.tag_name().name() == "p");
        let styles = child(node, "lstStyle");
        paragraphs
            .map(|n| self.plain_paragraph(n, styles, scale, less))
            .collect()
    }

    fn plain_paragraph(&self, node: Node, styles: Option<Node>, scale: f32, less: f32) -> Block {
        let theme = &self.ctx.theme;
        let props = child(node, "pPr");
        let level = props.and_then(|n| n.attribute("lvl")).and_then(integer);
        let level = format!("lvl{}pPr", level.unwrap_or(0) + 1);
        let level = styles.and_then(|n| child(n, &level));
        // LibreOffice has 12 pt for shapes on charts, where files often leave
        // the size out, and only a style gives them a font of the theme
        // (`Shape::createAndInsert`).
        let on_chart = self.charts.in_shapes;
        let usual_size = if on_chart { 1200.0 } else { 1800.0 };
        let is_styled = node
            .ancestors()
            .nth(2)
            .is_some_and(|shape| child(shape, "style").is_some());
        let usual_font = match on_chart && !is_styled {
            true => "Times New Roman",
            false => "+mn-lt",
        };
        let run_props = |n: Option<Node>| {
            let sources = [n, level.and_then(|n| child(n, "defRPr"))];
            let attribute = |name| sources.iter().flatten().find_map(|n| n.attribute(name));
            let element = |name| sources.iter().flatten().find_map(|n| child(*n, name));
            let size: Option<f32> = attribute("sz").and_then(|v| v.parse().ok());
            let size =
                limited(Twips((size.unwrap_or(usual_size) / 5.0 * scale) as i32)).max(Twips(2));
            let face = |script| element(script)?.attribute("typeface");
            let font = |script, other: &str| {
                let name = face(script).unwrap_or(other);
                match name.strip_prefix('+') {
                    Some(name) => theme.drawing_font(name),
                    None => Some(name.to_owned()).filter(|v| !v.is_empty()),
                }
            };
            let offset = attribute("baseline").and_then(fraction).unwrap_or(0.0);
            let is_set = |name| Some(attribute(name).is_some_and(|v| is_on(Some(v))));
            RunProps {
                font: font("latin", usual_font),
                font_east_asia: font("ea", "+mn-ea"),
                font_complex: font("cs", "+mn-cs"),
                size: Some(size),
                size_complex: Some(size),
                bold: is_set("b"),
                bold_complex: is_set("b"),
                italic: is_set("i"),
                italic_complex: is_set("i"),
                underline: Some(match attribute("u") {
                    None | Some("none") => None,
                    Some("dbl") => Some(Underline {
                        pattern: UnderlinePattern::Double,
                        ..Default::default()
                    }),
                    Some(_) => Some(Underline::default()),
                }),
                strike: Some(attribute("strike") == Some("sngStrike")),
                double_strike: Some(attribute("strike") == Some("dblStrike")),
                caps: Some(attribute("cap") == Some("all")),
                small_caps: Some(attribute("cap") == Some("small")),
                vertical_align: Some(match offset {
                    v if v > 0.0 => VerticalAlign::Superscript,
                    v if v < 0.0 => VerticalAlign::Subscript,
                    _ => VerticalAlign::Baseline,
                }),
                color: element("solidFill")
                    .and_then(|n| color::read(n, theme))
                    .map(Color::Rgb),
                language: attribute("lang").map(Into::into),
                ..Default::default()
            }
        };

        let mut runs = Vec::new();
        for n in node.children() {
            let content = match n.tag_name().name() {
                "r" | "fld" => {
                    let text = child(n, "t").and_then(|n| n.text());
                    Inline::Text(text.unwrap_or_default().to_owned())
                }
                "br" => Inline::Break(BreakKind::Line),
                _ => continue,
            };
            runs.push(Run {
                props: run_props(child(n, "rPr")),
                content: vec![content],
                ..Default::default()
            });
        }
        let mark = match runs.first() {
            Some(first) => first.props.clone(),
            None => run_props(child(node, "endParaRPr")),
        };
        let size = mark.size.unwrap_or_default().0 as f32;

        let sources = [props, level];
        let attribute = |name| sources.iter().flatten().find_map(|n| n.attribute(name));
        let element = |name| sources.iter().flatten().find_map(|n| child(*n, name));
        let length = |name| {
            let value = sources.iter().flatten().find_map(|n| emu(*n, name));
            value.unwrap_or_default()
        };
        // Distances are in points or in percent of the line height.
        let spacing = |name| {
            let n = element(name)?;
            let value = |name| child(n, name)?.attribute("val");
            match value("spcPts").and_then(integer) {
                Some(points) => Some((None, limited(Twips(points / 5)))),
                None => Some((value("spcPct").and_then(fraction), Twips::ZERO)),
            }
        };
        let space = |name| {
            let (percent, fixed) = spacing(name).unwrap_or_default();
            let twips = percent.map_or(fixed, |part| limited(Twips((part * size * LINE) as i32)));
            Some(ParagraphSpace::Fixed(twips))
        };
        let bullet = element("buChar").and_then(|n| n.attribute("char"));
        let (start, first) = (length("marL"), length("indent"));
        let mut tabs = TabStops::default();
        if let Some(bullet) = bullet {
            tabs.set(TabStop {
                position: start,
                align: TabAlign::Start,
                leader: None,
            });
            let label = Run {
                props: mark.clone(),
                content: vec![Inline::Text(bullet.to_owned()), Inline::Tab],
                ..Default::default()
            };
            runs.insert(0, label);
        }
        Block::Paragraph(Paragraph {
            props: ParagraphProps {
                alignment: Some(match attribute("algn") {
                    Some("ctr") => Alignment::Center,
                    Some("r") => Alignment::End,
                    Some("just") => Alignment::Justify,
                    Some("dist") => Alignment::Distribute,
                    _ => Alignment::Start,
                }),
                indent_start: Some(start),
                indent_end: Some(length("marR")),
                first_line: Some(first),
                space_before: space("spcBef"),
                space_after: space("spcAft"),
                line_height: LineHeight::from(match spacing("lnSpc") {
                    Some((None, exact)) => LineSpacing::Exact(exact.max(Twips(1))),
                    percent => {
                        let part = percent.and_then(|(part, _)| part).unwrap_or(1.0);
                        let part = (part - less).clamp(0.1, 10.0);
                        LineSpacing::Multiple((part * 240.0) as i32)
                    }
                }),
                rtl: Some(attribute("rtl").is_some_and(|v| is_on(Some(v)))),
                tabs,
                ..Default::default()
            },
            mark,
            runs,
            ..Default::default()
        })
    }
}
