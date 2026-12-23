//! Reader for DrawingML and VML objects in a document.

use std::collections::HashMap;
use std::sync::Arc;

use folio_core::drawing::{
    Drawing, DrawingContent, Fill, GroupItem, HorizontalAnchor, Offset, Paint, PathCommand,
    Placement, Shape, ShapeOutline, Stroke, TextBox, VerticalAnchor, Warp, Wrap, WrapSide,
};
use folio_core::word::{
    Alignment, Block, CellAlign, Inline, Paragraph, ParagraphProps, Rgb, Run, RunProps,
    TextDirection,
};
use folio_core::{Result, Twips};
use folio_image::Recolor;
use roxmltree::{Document, Node};

use super::body::BodyReader;
use super::color;
use super::effects::vml_shadow;
use super::geometry::{self, Geometry, flip, vector};
use super::image::{StoredImage, cropped, vml_effects};
use super::linked::{INSETS, SharedText};
use super::paint::{LineStyle, shade, style_reference, vml_line};
use super::plain_text::TextLook;
use super::vml_path;
use super::xml::{find, integer, is_on, limited, qualified_attr, unqualified};
use crate::package::{parse_xml, part_of_kind};

/// Deepest nesting of groups that is read.
const MAX_GROUPS: usize = 16;

/// First child with this local name in any namespace.
pub(crate) fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.tag_name().name() == name)
}

/// A number in English Metric Units.
pub(crate) fn emu(node: Node, name: &str) -> Option<Twips> {
    let value: i64 = node.attribute(name)?.trim().parse().ok()?;
    Some(limited(Twips::from_emu(value)))
}

/// Whether an element says how it is painted.
pub(super) fn has_paint(node: &Node) -> bool {
    let is_paint = |n: Node| {
        matches!(
            n.tag_name().name(),
            "noFill" | "solidFill" | "gradFill" | "pattFill" | "blipFill" | "grpFill"
        )
    };
    node.children().any(is_paint)
}

/// The form of `mc:AlternateContent` that is read: the first one that asks for
/// nothing unknown.
pub(crate) fn alternative<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let is_known = |name: &str| {
        name.starts_with("cx")
            || matches!(name, "a14" | "a16" | "p14" | "p15" | "p159")
            || matches!(name, "wps" | "wpg" | "wpc")
    };
    let mut choices = node.children().filter(|n| n.tag_name().name() == "Choice");
    let choice = choices.find(|n| {
        let needs = n.attribute("Requires").unwrap_or_default();
        let ink = n.first_element_child();
        needs.split_whitespace().all(is_known)
            && ink.is_some_and(|n| n.tag_name().name() != "contentPart")
    });
    choice.or_else(|| child(node, "Fallback"))
}

/// The coordinate system of a group: maps child coordinates to the group.
struct GroupSpace {
    offset: [f64; 2],
    scale: [f64; 2],
}

impl GroupSpace {
    fn place(&self, x: f64, y: f64, width: f64, height: f64) -> [Twips; 4] {
        let twips = |v: f64| Twips((v.clamp(-1e9, 1e9)) as i32);
        [
            twips((x - self.offset[0]) * self.scale[0]),
            twips((y - self.offset[1]) * self.scale[1]),
            twips(width * self.scale[0]),
            twips(height * self.scale[1]),
        ]
    }
}

impl BodyReader<'_, '_, '_> {
    /// Reads `w:drawing`.
    pub fn drawing(&mut self, node: Node) -> Result<Option<Inline>> {
        let Some(frame) = node.children().find(Node::is_element) else {
            return Ok(None);
        };
        let properties = child(frame, "docPr");
        let hidden = properties.and_then(|n| n.attribute("hidden"));
        if hidden.is_some_and(|v| is_on(Some(v))) {
            return Ok(None);
        }
        let size = |name| child(frame, "extent").and_then(|n| emu(n, name));
        let width = size("cx").unwrap_or_default();
        let height = size("cy").unwrap_or_default();
        let Some(data) = find(frame, "graphicData") else {
            return Ok(None);
        };
        let Some(object) = data.children().find(Node::is_element) else {
            return Ok(None);
        };
        let content = self.graphic(object, width, height, 0)?;
        let mut drawing = Drawing::new(content, width, height);
        turn(&mut drawing, object);
        let placed = frame.tag_name().name() == "anchor";
        let outside = |name| child(frame, "effectExtent").and_then(|n| emu(n, name));
        // As in LibreOffice, text next to a diagram or canvas ignores it.
        let ignored = placed && matches!(object.tag_name().name(), "relIds" | "wpc");
        if !ignored {
            drawing.overflow = ["l", "t", "r", "b"].map(|name| outside(name).unwrap_or_default());
        }
        if self.ctx.before_word_2010
            && object.tag_name().name() == "pic"
            && (45.0..135.0).contains(&drawing.rotation.rem_euclid(180.0))
        {
            // Older versions count the space around the box before its turn.
            let more = Twips((width - height).0 / 2);
            for (side, more) in drawing.overflow.iter_mut().zip([more, -more, more, -more]) {
                *side += more;
            }
        }
        let placement = placed.then(|| self.anchor(frame));
        let description = properties.and_then(|n| n.attribute("descr"));
        Ok(Some(Inline::Drawing(Arc::new(Drawing {
            description: description.filter(|d| !d.is_empty()).map(Into::into),
            placement,
            wrap_outline: placed.then(|| wrap_outline(frame)).flatten(),
            ..drawing
        }))))
    }

    /// Something that cannot be drawn keeps its place, so that the text
    /// around it does not move.
    pub fn blank(&mut self, code: &'static str, message: &str) -> DrawingContent {
        self.ctx.unsupported(code, message);
        DrawingContent::Shape(Shape::default())
    }

    /// Reads the content of a drawing object; `depth` counts the groups around
    /// it.
    pub fn graphic(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
        depth: usize,
    ) -> Result<DrawingContent> {
        match node.tag_name().name() {
            "AlternateContent" => match alternative(node).and_then(|n| n.first_element_child()) {
                Some(n) if n.tag_name().name() != "AlternateContent" => {
                    self.graphic(n, width, height, depth)
                }
                _ => Ok(self.blank("docx.shape", "a drawing object was dropped")),
            },
            "pic" => self.filled_picture(node, width, height),
            "wsp" | "sp" | "cxnSp" => self.shape(node, width, height),
            "wgp" | "grpSp" | "wpc" | "lockedCanvas" if depth < MAX_GROUPS => {
                self.group(node, width, height, depth)
            }
            "chart" => self.chart(node, width, height),
            "tbl" => self.drawing_table(node),
            "oleObj" => {
                if let Some(picture) = child(node, "pic") {
                    return self.filled_picture(picture, width, height);
                }
                let name = node.attribute("spid").unwrap_or_default();
                Ok(match self.legacy_picture(name)? {
                    Some(picture) => picture,
                    None => self.blank(
                        "docx.object",
                        "an embedded object without a picture was dropped",
                    ),
                })
            }
            "relIds" => Ok(match self.diagram(node, width, height)? {
                Some(content) => content,
                None => self.blank("docx.diagram", "a SmartArt diagram was dropped"),
            }),
            _ => Ok(self.blank("docx.shape", "a drawing object was dropped")),
        }
    }

    /// The picture of an object, which Office 2007 stores in a VML shape.
    fn legacy_picture(&mut self, name: &str) -> Result<Option<DrawingContent>> {
        let Some(part) = part_of_kind(&self.relationships, "vmlDrawing") else {
            return Ok(None);
        };
        let Some(xml) = self.package.read_xml(&part)? else {
            return Ok(None);
        };
        let doc = parse_xml(&part, &xml, self.limits)?;
        let mut nodes = doc.descendants();
        let shape = nodes.find(|n| n.attribute("id") == Some(name));
        let image = shape.and_then(|n| child(n, "imagedata"));
        let Some(id) = image.and_then(|n| qualified_attr(n, "relid")) else {
            return Ok(None);
        };
        let relationships = self.package.relationships(&part)?;
        let outer = std::mem::replace(&mut self.relationships, relationships);
        let image = self.related_image(id, &[]);
        self.relationships = outer;
        Ok(image?.map(|image| image.content([0.0; 4])))
    }

    /// A picture with the fill that is visible through it.
    fn filled_picture(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
    ) -> Result<DrawingContent> {
        let picture = self.picture(node, width, height)?;
        let properties = child(node, "spPr");
        self.flattened(&[properties]);
        let fill = match properties {
            Some(n) => self.fill(n)?.flatten(),
            None => None,
        };
        let Some(fill) = fill else {
            return Ok(picture);
        };
        let geometry = properties.and_then(|n| geometry::read(n, [width.0, height.0]));
        let geometry = geometry.unwrap_or_else(geometry::rectangle);
        let ground = DrawingContent::Shape(Shape {
            outlines: outlines(geometry, Some(&fill), (None, [None; 2])),
            ..Shape::default()
        });
        Ok(layered([ground, picture], width, height))
    }

    fn picture(&mut self, node: Node, width: Twips, height: Twips) -> Result<DrawingContent> {
        let Some(blip) = find(node, "blip") else {
            return Ok(self.missing_image());
        };
        let effects = self.effects(blip);
        let data = match qualified_attr(blip, "embed") {
            Some(id) => self.related_image(id, &effects.colors)?,
            None => None,
        };
        let Some(data) = data else {
            return Ok(self.missing_image());
        };
        let edge = |name| {
            let value = find(node, "srcRect").and_then(|n| n.attribute(name));
            let value = value.and_then(geometry::fraction).unwrap_or(0.0);
            value.clamp(0.0, 1.0)
        };
        let content = data.content(["l", "t", "r", "b"].map(edge));
        let properties = child(node, "spPr");
        let line = self.line(properties.and_then(|n| child(n, "ln")), None)?;
        let preset = properties.and_then(|n| child(n, "prstGeom")?.attribute("prst"));
        let cut = !matches!(preset, None | Some("rect"))
            || properties.is_some_and(|n| child(n, "custGeom").is_some());
        // Without a line of its own, `line` returns a default one.
        let has_line = properties.is_some_and(|n| child(n, "ln").is_some());
        let is_faint = effects.opacity < 1.0;
        let halos = self.halos(properties, None);
        if !cut && !is_faint && halos.is_empty() && (!has_line || line.0.is_none()) {
            return Ok(content);
        }
        let geometry = properties.and_then(|n| geometry::read(n, [width.0, height.0]));
        let geometry = geometry.unwrap_or_else(geometry::rectangle);
        let line = if has_line { line } else { (None, [None; 2]) };
        let DrawingContent::Picture(picture) = content else {
            if cut {
                self.ctx.approximated(
                    "docx.image-shape",
                    "a vector image is not cut to the shape around it",
                );
            }
            if is_faint {
                self.ctx.approximated(
                    "docx.image-effect",
                    "a transparent vector image is drawn opaque",
                );
            }
            let border = DrawingContent::Shape(Shape {
                outlines: outlines(geometry, None, line),
                ..Shape::default()
            });
            return Ok(layered([content, border], width, height));
        };
        let fill = Fill {
            paint: Paint::Picture(picture, None),
            opacity: effects.opacity,
            even_odd: false,
        };
        Ok(DrawingContent::Shape(Shape {
            outlines: outlines(geometry, Some(&fill), line),
            text: None,
            halos,
        }))
    }

    fn flattened(&mut self, properties: &[Option<Node>]) {
        if properties.iter().flatten().any(|n| is_solid(*n)) {
            self.ctx.approximated(
                "docx.shape-3d",
                "an object with depth or seen from a side is drawn flat",
            );
        }
    }

    fn straightened_text(&mut self) {
        self.ctx.approximated(
            "docx.word-art",
            "text that follows a shape is drawn on straight lines",
        );
    }

    fn missing_image(&mut self) -> DrawingContent {
        self.blank(
            "docx.missing-image",
            "an image that is external or absent from the file was dropped",
        )
    }

    /// The image a relationship refers to, with changed colours.
    pub fn related_image(&mut self, id: &str, colors: &[Recolor]) -> Result<Option<StoredImage>> {
        let relationship = self.relationships.get(id).filter(|r| !r.external);
        let Some(part) = relationship.map(|r| r.target.clone()) else {
            return Ok(None);
        };
        let known = self.images.get(&part).cloned();
        let image = match known {
            Some(image) => image,
            None => {
                let Some(data) = self.package.read(&part)? else {
                    return Ok(None);
                };
                let image = StoredImage::new(data, self.limits, &mut self.ctx.diagnostics);
                let image = image.unwrap_or_else(|error| {
                    let message = format!("an image was left out: {error}");
                    self.ctx.unsupported("docx.image", message);
                    StoredImage::Canvas(Arc::default(), 0)
                });
                self.images.insert(part.clone(), image.clone());
                image
            }
        };
        let image = match colors {
            [] => image,
            _ => self.recolored(part, image, colors),
        };
        match self.image_items.checked_sub(image.weight()) {
            Some(rest) => {
                self.image_items = rest;
                Ok(Some(image))
            }
            None => {
                self.ctx.unsupported(
                    "docx.image",
                    "the vector images of a document are too complex; some were left out",
                );
                Ok(Some(StoredImage::Canvas(Arc::default(), 0)))
            }
        }
    }

    /// Changes the colours of the image in `part`, once for all its uses.
    fn recolored(&mut self, part: String, image: StoredImage, colors: &[Recolor]) -> StoredImage {
        let key = format!("{part} {colors:?}");
        if let Some(known) = self.images.get(&key) {
            return known.clone();
        }
        let changed = match &image {
            StoredImage::File(data) => {
                folio_image::recolor(data, colors, self.limits, &mut self.recolor_pixels)
            }
            StoredImage::Canvas(..) => Err("it is a vector image".into()),
        };
        let image = match changed {
            Ok(data) => StoredImage::File(data.into()),
            Err(error) => {
                let message = format!("an image keeps its own colours: {error}");
                self.ctx.approximated("docx.image-effect", message);
                image
            }
        };
        self.images.insert(key, image.clone());
        image
    }

    /// Finds a property in the placeholders that a shape on a slide follows.
    fn followed<T>(
        &mut self,
        read: impl Fn(&mut Self, Node) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        let placeholders = match &self.slide {
            Some(slide) => slide.placeholders.clone(),
            None => return Ok(None),
        };
        for (node, relationships) in placeholders {
            // Pictures belong to the part with the placeholder.
            let outer = std::mem::replace(&mut self.relationships, relationships.clone());
            let found = read(self, node);
            self.relationships = outer;
            if let Some(found) = found? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// The fill that a shape or its style sets.
    fn own_fill(&mut self, node: Node) -> Result<Option<Option<Fill>>> {
        if let Some(n) = child(node, "spPr")
            && let Some(fill) = self.fill(n)?
        {
            return Ok(Some(fill));
        }
        Ok(
            style_reference(child(node, "style"), "fillRef").and_then(|(n, index)| {
                let color = color::read(n, &self.ctx.theme)?;
                Some(Some(self.theme_fill(color, index as usize - 1)))
            }),
        )
    }

    pub fn shape(&mut self, node: Node, width: Twips, height: Twips) -> Result<DrawingContent> {
        // The shape, and the placeholders that it follows on a slide.
        let mut nodes = vec![node];
        if let Some(slide) = &self.slide {
            nodes.extend(slide.placeholders.iter().map(|(n, _)| *n));
        }
        let nodes = &nodes[..];
        // The first properties in some of them that have something, or its own.
        fn first<'a, 'i>(
            nodes: &[Node<'a, 'i>],
            has: &dyn Fn(Node) -> bool,
        ) -> Option<Node<'a, 'i>> {
            let mut all = nodes.iter().filter_map(|n| child(*n, "spPr"));
            all.find(|n| has(*n))
                .or_else(|| child(*nodes.first()?, "spPr"))
        }
        let property = |has: &dyn Fn(Node) -> bool| first(nodes, has);
        let style = nodes.iter().find_map(|n| child(*n, "style"));
        // The style of a shape ranks above what it follows.
        let properties = child(node, "spPr");
        let own_style = child(node, "style");
        let before = |name| match style_reference(own_style, name) {
            Some(_) => &nodes[..1],
            None => nodes,
        };
        let mut fill = self.own_fill(node)?;
        if fill.is_none() {
            fill = self.followed(Self::own_fill)?;
        }
        let fill = fill.flatten();
        let line = first(before("lnRef"), &|n| {
            child(n, "ln").as_ref().is_some_and(has_paint)
        });
        let line = line.and_then(|n| child(n, "ln"));
        let line = self.line(line, style_reference(style, "lnRef"))?;
        let geometry = property(&|n| {
            child(n, "prstGeom")
                .or_else(|| child(n, "custGeom"))
                .is_some()
        });
        let geometry = match geometry {
            Some(n) => geometry::read(n, [width.0, height.0]),
            None => Some(geometry::rectangle()),
        };
        let geometry = geometry.unwrap_or_else(|| {
            self.ctx.approximated(
                "docx.shape-geometry",
                "a shape of an unknown type is drawn as a rectangle",
            );
            geometry::rectangle()
        });
        let area = geometry.text;
        self.flattened(&[properties]);
        let effects = first(before("effectRef"), &|n| child(n, "effectLst").is_some());
        let mut out = Shape {
            outlines: outlines(geometry, fill.as_ref(), line),
            text: None,
            halos: self.halos(effects, style),
        };

        // Text of Word, or that of other programs in a locked canvas.
        let content = child(node, "txbx").and_then(|n| child(n, "txbxContent"));
        let plain = child(node, "txBody").or_else(|| child(child(node, "txSp")?, "txBody"));
        let plain = plain.filter(|_| content.is_none());
        let mut bodies = vec![plain.unwrap_or(node)];
        bodies.extend(nodes[1..].iter().filter_map(|n| child(*n, "txBody")));
        let bodies: Vec<_> = bodies.iter().filter_map(|n| child(*n, "bodyPr")).collect();
        let attribute = |name| bodies.iter().find_map(|n| n.attribute(name));
        let is_set = |name| attribute(name).is_some_and(|v| is_on(Some(v)));
        let warp = bodies.iter().find_map(|n| child(*n, "prstTxWarp"));
        let warp = warp.filter(|n| n.attribute("prst") != Some("textNoShape"));

        self.ctx.bends_text = warp.is_some();
        let font = style.and_then(|n| child(n, "fontRef"));
        let color = font.and_then(|n| color::read(n, &self.ctx.theme));
        let color = self.diagram_color.or(color);
        let shared = match plain {
            Some(plain) => {
                let mut look = TextLook::default();
                if self.slide.is_some() {
                    look.color = color.map(|color| (color, 1.0));
                    let is_major = font.and_then(|n| n.attribute("idx")) == Some("major");
                    look.font = is_major.then(|| "+mj-lt".into());
                }
                Some(SharedText {
                    blocks: self.plain_text(plain, look)?.into(),
                    before: Vec::new(),
                    continues: false,
                })
            }
            None => self.box_text(node, content)?,
        };
        self.ctx.bends_text = false;
        if let Some(shared) = shared {
            let vertical = attribute("vert").unwrap_or("horz");
            let direction = self.text_direction(vertical);
            let warp = match warp {
                Some(warp) => {
                    let text = plain.or(content);
                    self.warp(warp, vertical, text, [width.0, height.0])?
                }
                None => None,
            };
            // The usual distances turn with the lines, those of the file do not.
            let mut insets = INSETS;
            if direction != TextDirection::Horizontal {
                insets.rotate_left(1);
            }
            for (inset, name) in insets.iter_mut().zip(["lIns", "tIns", "rIns", "bIns"]) {
                let own = bodies.iter().find_map(|n| emu(*n, name));
                *inset = own.unwrap_or(*inset);
            }
            let centered = is_set("anchorCtr");
            // Nothing would fit into a box without a width.
            let is_line = width == Twips::ZERO && self.slide.is_some();
            if attribute("wrap") == Some("none") || is_line {
                unwrap(&mut insets, &shared.blocks, direction, centered);
            }
            let angle = attribute("rot").and_then(integer).unwrap_or(0) % 21_600_000;
            let view = bodies.iter().find_map(|n| camera_turn(*n));
            self.flattened(&[bodies.first().copied()]);
            let columns = attribute("numCol").and_then(integer).unwrap_or(1);
            let gap = bodies.iter().find_map(|n| emu(*n, "spcCol"));
            let fits = |name| move |n: &&Node| child(**n, name).is_some();
            let fit = ["spAutoFit", "normAutofit", "noAutofit"].map(|name| {
                let found = bodies.iter().position(|n| fits(name)(&n));
                found.unwrap_or(usize::MAX)
            });
            out.text = Some(TextBox {
                area,
                direction,
                insets,
                stays_upright: is_set("upright"),
                rotation: match plain {
                    Some(_) => angle as f32 / 60_000.0 + view.unwrap_or(0.0),
                    None => 0.0,
                },
                clips: attribute("vertOverflow") == Some("clip") && self.slide.is_some(),
                align: match attribute("anchor") {
                    Some("ctr") => CellAlign::Center,
                    Some("b") => CellAlign::Bottom,
                    _ => CellAlign::Top,
                },
                centered,
                columns: (columns > 1).then(|| {
                    (
                        columns.min(16) as u32,
                        gap.unwrap_or_default().max(Twips::ZERO),
                    )
                }),
                fit_height: fit[0] < fit[1].min(fit[2]),
                color,
                blocks: shared.blocks,
                before: shared.before,
                continues: shared.continues,
                warp,
            });
        }
        Ok(DrawingContent::Shape(out))
    }

    /// Reads how text is bent. It has the colours of its first run, as in
    /// LibreOffice.
    fn warp(
        &mut self,
        node: Node,
        direction: &str,
        text: Option<Node>,
        size: [i32; 2],
    ) -> Result<Option<Box<Warp>>> {
        let guides = match direction {
            "horz" => geometry::text_guides(node, size),
            _ => None,
        };
        let Some(guides) = guides else {
            self.straightened_text();
            return Ok(None);
        };
        let mut warp = Warp {
            guides,
            keeps_size: matches!(
                node.attribute("prst"),
                Some("textArchUp" | "textArchDown" | "textCircle" | "textButton")
            ),
            ..Warp::default()
        };
        let run = text.and_then(|text| text.descendants().find(|n| n.tag_name().name() == "r"));
        if let Some(props) = run.and_then(|run| child(run, "rPr")) {
            (warp.fill, warp.stroke) = self.text_paint(props)?;
        }
        Ok(Some(warp.into()))
    }

    /// Reads the fill and the outline of letters. DrawingML has them among the
    /// other properties of a run, Word in elements of its own.
    fn text_paint(&mut self, props: Node) -> Result<(Option<Option<Fill>>, Option<Stroke>)> {
        let own = |name| child(props, name).map(unqualified);
        let (fill, line) = (own("textFill"), own("textOutline"));
        let fill = match fill.as_deref().map(Document::parse) {
            Some(Ok(document)) => self.fill(document.root_element())?,
            _ => self.fill(props)?,
        };
        let line = match line.as_deref().map(Document::parse) {
            Some(Ok(document)) => self.line(Some(document.root_element()), None)?,
            _ => self.line(child(props, "ln"), None)?,
        };
        Ok((fill, line.0))
    }

    /// Reads the background of a drawing canvas or diagram.
    pub fn canvas_background(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
    ) -> Result<GroupItem> {
        let fill = match child(node, "bg") {
            Some(background) => self.fill(background)?.flatten(),
            None => None,
        };
        let line = match child(node, "whole").and_then(|n| child(n, "ln")) {
            Some(line) => self.line(Some(line), None)?,
            None => (None, [None; 2]),
        };
        let background = DrawingContent::Shape(Shape {
            outlines: outlines(geometry::rectangle(), fill.as_ref(), line),
            ..Shape::default()
        });
        Ok(GroupItem {
            x: Twips::ZERO,
            y: Twips::ZERO,
            drawing: Drawing::new(background, width, height),
        })
    }

    fn group(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
        depth: usize,
    ) -> Result<DrawingContent> {
        let transform = child(node, "grpSpPr").and_then(|n| child(n, "xfrm"));
        let pair = |name, x, y| {
            let n = transform.and_then(|n| child(n, name))?;
            let number = |name| n.attribute(name)?.trim().parse::<f64>().ok();
            Some([number(x)?, number(y)?])
        };
        // Without a transformation, children use the units of the page.
        let scale = |size: Twips, inner: f64| match inner > 0.0 {
            true => f64::from(size.0) / inner,
            false => 1.0 / 635.0,
        };
        let space = match (pair("chOff", "x", "y"), pair("chExt", "cx", "cy")) {
            (Some(offset), Some([cx, cy])) => GroupSpace {
                offset,
                scale: [scale(width, cx), scale(height, cy)],
            },
            _ => GroupSpace {
                offset: [0.0; 2],
                scale: [1.0 / 635.0; 2],
            },
        };
        let mut items = Vec::new();
        if node.tag_name().name() == "wpc" {
            items.push(self.canvas_background(node, width, height)?);
        }
        let fill = match child(node, "grpSpPr") {
            Some(n) => self.fill(n)?,
            None => None,
        };
        let outer_fill = self.group_fill.clone();
        if let Some(fill) = fill {
            self.group_fill = fill;
        }
        for n in node.children().filter(Node::is_element) {
            // Newer objects come with a second form for older programs.
            let n = match n.tag_name().name() {
                "AlternateContent" => match alternative(n).and_then(|n| n.first_element_child()) {
                    Some(n) => n,
                    None => continue,
                },
                _ => n,
            };
            let name = n.tag_name().name();
            if !matches!(
                name,
                "pic" | "wsp" | "sp" | "cxnSp" | "wgp" | "grpSp" | "graphicFrame"
            ) {
                if name == "contentPart" {
                    self.ctx
                        .unsupported("docx.shape", "an object inside a group was dropped");
                }
                continue;
            }
            let transform = ["spPr", "grpSpPr"]
                .iter()
                .find_map(|name| child(child(n, name)?, "xfrm"))
                .or_else(|| child(n, "xfrm"));
            let number = |element, name| {
                let value = transform.and_then(|t| child(t, element)?.attribute(name));
                value.and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
            };
            let [x, y, width, height] = space.place(
                number("off", "x"),
                number("off", "y"),
                number("ext", "cx"),
                number("ext", "cy"),
            );
            let object = match name {
                "graphicFrame" => {
                    find(n, "graphicData").and_then(|n| n.children().find(Node::is_element))
                }
                _ => Some(n),
            };
            let Some(object) = object else { continue };
            let content = self.graphic(object, width, height, depth + 1)?;
            let mut drawing = Drawing::new(content, width, height);
            turn(&mut drawing, n);
            items.push(GroupItem { x, y, drawing });
        }
        self.group_fill = outer_fill;
        Ok(DrawingContent::Group(items))
    }

    /// Reads the position of `wp:anchor`.
    fn anchor(&mut self, node: Node) -> Placement {
        let offset = |axis: Option<Node>| {
            let axis = axis?;
            let text = |name| child(axis, name)?.text().map(str::trim);
            if let Some(emu) = text("posOffset").and_then(|v| v.parse().ok()) {
                return Some(Offset::Fixed(limited(Twips::from_emu(emu))));
            }
            if let Some(fraction) = percent(axis, &["pctPosHOffset", "pctPosVOffset"]) {
                return Some(Offset::Fraction(fraction));
            }
            Some(match text("align")? {
                "center" => Offset::Center,
                "right" | "bottom" | "outside" => Offset::End,
                _ => Offset::Start,
            })
        };
        let (horizontal, vertical) = (child(node, "positionH"), child(node, "positionV"));
        let base = [horizontal, vertical].map(|axis| {
            let base = axis.and_then(|n| n.attribute("relativeFrom"));
            base.unwrap_or_default().to_owned()
        });
        let offsets = [offset(horizontal), offset(vertical)];
        let relative_size = |name, percentage| {
            let n = child(node, name)?;
            let fraction = percent(n, &[percentage]).filter(|v| *v > 0.0)?;
            let from = n.attribute("relativeFrom").unwrap_or_default();
            // Inside and outside depend on the page; the fixed size, which
            // the producer computed, is closer than a guess.
            (!matches!(from, "insideMargin" | "outsideMargin")).then_some((from, fraction))
        };

        let wrap = node.children().find_map(|n| {
            Some(match n.tag_name().name() {
                "wrapNone" => Wrap::None,
                "wrapSquare" | "wrapTight" | "wrapThrough" => {
                    Wrap::Square(match n.attribute("wrapText") {
                        Some("left") => WrapSide::Left,
                        Some("right") => WrapSide::Right,
                        Some("largest") => WrapSide::Largest,
                        _ => WrapSide::Both,
                    })
                }
                "wrapTopAndBottom" => Wrap::TopAndBottom,
                _ => return None,
            })
        });
        let distance = ["distL", "distT", "distR", "distB"];
        Placement {
            horizontal: (
                horizontal_anchor(&base[0]),
                offsets[0].unwrap_or(Offset::Start),
            ),
            vertical: (
                vertical_anchor(&base[1]),
                offsets[1].unwrap_or(Offset::Start),
            ),
            relative_width: relative_size("sizeRelH", "pctWidth")
                .map(|(from, size)| (horizontal_anchor(from), size)),
            relative_height: relative_size("sizeRelV", "pctHeight")
                .map(|(from, size)| (vertical_anchor(from), size)),
            wrap: wrap.unwrap_or_default(),
            distance: distance.map(|name| emu(node, name).unwrap_or_default()),
            behind_text: node.attribute("behindDoc").is_some_and(|v| is_on(Some(v))),
            order: node
                .attribute("relativeHeight")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        }
    }

    /// Reads `w:pict` or `w:object`.
    pub fn vml(&mut self, node: Node) -> Result<Vec<Inline>> {
        let mut out = Vec::new();
        for n in node.children().filter(Node::is_element) {
            let name = n.tag_name().name();
            if !is_vml_object(name) {
                continue;
            }
            let style = css(n.attribute("style").unwrap_or_default());
            let length = |name: &str| style.get(name).and_then(|v| vml_length(v));
            let mut width = length("width").unwrap_or_default();
            let mut height = length("height").unwrap_or_default();
            let mut placement = style
                .get("position")
                .is_some_and(|v| *v == "absolute")
                .then(|| vml_placement(n, &style));
            if let Some(points) = vml_points(n, &|v| f64::from(vml_length(v).unwrap_or_default().0))
            {
                let [x, y, w, h] = bounds(&points).map(|v| Twips(v as i32));
                (width, height) = (w, h);
                if let Some(placement) = &mut placement {
                    let offsets = [&mut placement.horizontal.1, &mut placement.vertical.1];
                    for (offset, by) in offsets.into_iter().zip([x, y]) {
                        if let Offset::Fixed(distance) = offset {
                            *distance += by;
                        }
                    }
                }
            }
            let hidden = style.get("visibility").is_some_and(|v| *v == "hidden");
            let is_rule = n.attributes().any(|a| a.name() == "hr");
            if hidden || (width <= Twips::ZERO && height <= Twips::ZERO && !is_rule) {
                continue;
            }
            let mut drawing = match is_rule {
                true => Drawing::new(rule(n), Twips::ZERO, height.max(Twips(30))),
                false => self.vml_drawing(n, width, height, 0)?,
            };
            drawing.description = n.attribute("alt").filter(|v| !v.is_empty()).map(Into::into);
            drawing.placement = placement;
            let wrap = child(n, "wrap").and_then(|n| n.attribute("type"));
            if matches!(wrap, Some("tight" | "through"))
                && let Some(points) = n.attribute("wrapcoords")
            {
                let numbers = points.split([',', ' ']).filter_map(|v| v.parse().ok());
                let numbers: Vec<f64> = numbers.filter(|v: &f64| v.is_finite()).collect();
                drawing.wrap_outline = outline_of(numbers.as_chunks::<2>().0);
            }
            out.push(Inline::Drawing(Arc::new(drawing)));
        }
        Ok(out)
    }

    /// Reads an object with its flips and rotation.
    fn vml_drawing(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
        depth: usize,
    ) -> Result<Drawing> {
        let content = self.vml_object(node, width, height, depth)?;
        let mut drawing = Drawing::new(content, width, height);
        let style = css(node.attribute("style").unwrap_or_default());
        let flip = style.get("flip").copied().unwrap_or_default();
        mirror(
            &mut drawing,
            ["x", "y"].map(|axis| flip.contains(axis)),
            false,
        );
        let rotation = style.get("rotation").copied().unwrap_or_default();
        let rotation = match rotation.strip_suffix("fd") {
            Some(parts) => parts.parse().map(|parts: f32| parts / 65536.0),
            None => rotation.parse(),
        };
        let rotation = rotation.ok().filter(|v| v.is_finite()).unwrap_or(0.0) % 360.0;
        // Text in a turned VML shape stays upright.
        let text = match &mut drawing.content {
            DrawingContent::Shape(shape) if rotation != 0.0 => {
                shape.text.take_if(|text| text.warp.is_none())
            }
            _ => None,
        };
        drawing.rotation = rotation;
        if text.is_none() {
            return Ok(drawing);
        }
        let label = DrawingContent::Shape(Shape {
            outlines: Vec::new(),
            text,
            halos: Vec::new(),
        });
        let items = [drawing, Drawing::new(label, width, height)].map(|drawing| GroupItem {
            x: Twips::ZERO,
            y: Twips::ZERO,
            drawing,
        });
        Ok(Drawing::new(
            DrawingContent::Group(items.into()),
            width,
            height,
        ))
    }

    /// The `v:shapetype` that a shape refers to.
    fn shape_type<'a, 'i>(&mut self, node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
        let name = node.attribute("type")?;
        // LibreOffice leaves out the sign for a reference.
        let name = name.strip_prefix('#').unwrap_or(name);
        let document = node.document();
        let part = document.input_text();
        let part = (part.as_ptr().addr(), part.len());
        let types = self.shape_types.entry(part).or_insert_with(|| {
            let types = document.descendants();
            let types = types.filter(|n| n.tag_name().name() == "shapetype");
            types
                .filter_map(|n| Some((n.attribute("id")?.to_owned(), n.id())))
                .collect()
        });
        let node = document.get_node(*types.get(name)?)?;
        // A part that is gone can have been at the same address.
        (node.attribute("id") == Some(name)).then_some(node)
    }

    fn vml_object(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
        depth: usize,
    ) -> Result<DrawingContent> {
        let name = node.tag_name().name();
        if name == "group" && depth < MAX_GROUPS {
            return self.vml_group(node, width, height, depth);
        }
        if let Some(image) = child(node, "imagedata") {
            let id = qualified_attr(image, "id").or_else(|| qualified_attr(image, "pict"));
            let data = match id {
                Some(id) => self.related_image(id, &vml_effects(image))?,
                None => None,
            };
            let Some(data) = data else {
                return Ok(self.missing_image());
            };
            let edge = |name| {
                let value: Option<&str> = image.attribute(name);
                value.and_then(vml_fraction).unwrap_or(0.0).clamp(0.0, 1.0)
            };
            let crop = ["cropleft", "croptop", "cropright", "cropbottom"].map(edge);
            return Ok(data.content(crop));
        }
        let kind = self.shape_type(node);
        let nodes: Vec<_> = [Some(node), kind].into_iter().flatten().collect();
        if let Some(text) = child(node, "textpath")
            && let Some(string) = text.attribute("string").filter(|s| !s.trim().is_empty())
        {
            let geometry = vml_path::read(node, kind);
            let guides = geometry.map(geometry::contours).unwrap_or_default();
            // The built-in type for straight text need not be in the file.
            let is_straight = node
                .attribute("type")
                .is_some_and(|v| v.ends_with("_t136") || v == "shapetype_136");
            if guides.is_empty() && !is_straight {
                self.straightened_text();
            }
            let warp = Warp {
                // The top and bottom of the box.
                guides: match guides.is_empty() {
                    true => [0.0, 1.0]
                        .map(|y| vec![PathCommand::Move([0.0, y]), PathCommand::Line([1.0, y])])
                        .into(),
                    false => guides,
                },
                keeps_size: false,
                fill: Some(self.vml_fill(&nodes)?),
                stroke: vml_line(&nodes).0,
            };
            return Ok(DrawingContent::Shape(Shape {
                outlines: Vec::new(),
                text: Some(word_art(string, text, warp)),
                halos: vml_shadow(&nodes).into_iter().collect(),
            }));
        }

        let line = vml_line(&nodes);
        let points = vml_points(node, &|v| match vml_length(v) {
            Some(length) if depth == 0 => f64::from(length.0),
            _ => v
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite())
                .unwrap_or(0.0),
        });
        if let Some(points) = points {
            let fill = match name {
                "line" => None,
                _ => self.vml_fill(&nodes)?,
            };
            let geometry = polyline(&points);
            return Ok(DrawingContent::Shape(Shape {
                outlines: outlines(geometry, fill.as_ref(), line),
                text: None,
                halos: vml_shadow(&nodes).into_iter().collect(),
            }));
        }
        let fill = self.vml_fill(&nodes)?;
        let size = [width.0, height.0];
        let number = node.attribute("type").unwrap_or_default();
        // Built-in shape types have the number of the binary Word format.
        let number = number.rsplit("_t").next().unwrap_or_default();
        let geometry = match name {
            "rect" => Some(geometry::rectangle()),
            "roundrect" => {
                let radius = node
                    .attribute("arcsize")
                    .and_then(vml_fraction)
                    .unwrap_or(0.2);
                let radius = format!("val {}", (radius.clamp(0.0, 1.0) * 50_000.0) as i32);
                geometry::preset("roundRect", size, vec![("adj", &radius)])
            }
            "oval" => geometry::preset("ellipse", size, Vec::new()),
            _ => vml_path::read(node, kind).or_else(|| {
                let name = match number {
                    "1" | "75" | "202" | "" => return Some(geometry::rectangle()),
                    "2" => "roundRect",
                    "3" => "ellipse",
                    "4" => "diamond",
                    "5" => "triangle",
                    "6" => "rtTriangle",
                    "7" => "parallelogram",
                    "9" => "hexagon",
                    "11" => "plus",
                    "12" => "star5",
                    "13" => "rightArrow",
                    "15" => "homePlate",
                    "20" | "32" => "line",
                    "55" => "chevron",
                    "66" => "leftArrow",
                    "67" => "downArrow",
                    "68" => "upArrow",
                    _ => return None,
                };
                geometry::preset(name, size, Vec::new())
            }),
        };
        let geometry = geometry.unwrap_or_else(|| {
            self.ctx.approximated(
                "docx.shape-geometry",
                "a VML shape of an unknown type is drawn as a rectangle",
            );
            geometry::rectangle()
        });
        let area = geometry.text;

        let mut text = None;
        if let Some(n) = child(node, "textbox")
            && let Some(shared) = self.box_text(node, child(n, "txbxContent"))?
        {
            let mut insets = INSETS;
            let values = n.attribute("inset").unwrap_or_default();
            for (inset, value) in insets.iter_mut().zip(values.split(',')) {
                *inset = vml_length(value).unwrap_or(*inset);
            }
            let style = css(n.attribute("style").unwrap_or_default());
            let flow = style.get("layout-flow").copied().unwrap_or_default();
            let upwards = style.get("mso-layout-flow-alt") == Some(&"bottom-to-top");
            let outer = css(node.attribute("style").unwrap_or_default());
            text = Some(TextBox {
                area,
                direction: match flow {
                    _ if !flow.starts_with("vertical") => TextDirection::Horizontal,
                    _ if upwards => TextDirection::Up,
                    "vertical-ideographic" => TextDirection::Upright,
                    _ => TextDirection::Down,
                },
                insets,
                stays_upright: false,
                rotation: 0.0,
                clips: false,
                align: match outer.get("v-text-anchor") {
                    Some(v) if v.starts_with("middle") => CellAlign::Center,
                    Some(v) if v.starts_with("bottom") => CellAlign::Bottom,
                    _ => CellAlign::Top,
                },
                centered: false,
                columns: None,
                fit_height: style
                    .get("mso-fit-shape-to-text")
                    .is_some_and(|v| *v == "t"),
                color: None,
                blocks: shared.blocks,
                before: shared.before,
                continues: shared.continues,
                warp: None,
            });
        }
        Ok(DrawingContent::Shape(Shape {
            outlines: outlines(geometry, fill.as_ref(), line),
            text,
            halos: vml_shadow(&nodes).into_iter().collect(),
        }))
    }

    fn vml_group(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
        depth: usize,
    ) -> Result<DrawingContent> {
        let pair = |name, default: f64| {
            let mut numbers = node
                .attribute(name)
                .unwrap_or_default()
                .split(',')
                .map(|v| v.trim().parse().unwrap_or(default));
            [
                numbers.next().unwrap_or(default),
                numbers.next().unwrap_or(default),
            ]
        };
        let size = pair("coordsize", 1000.0).map(|v| if v > 0.0 { v } else { 1000.0 });
        let space = GroupSpace {
            offset: pair("coordorigin", 0.0),
            scale: [f64::from(width.0) / size[0], f64::from(height.0) / size[1]],
        };
        let mut items = Vec::new();
        for n in node.children().filter(Node::is_element) {
            if !is_vml_object(n.tag_name().name()) {
                continue;
            }
            let style = css(n.attribute("style").unwrap_or_default());
            // Inside a group, lengths are plain numbers in its own units.
            let number = |name: &str| -> f64 {
                let value = style.get(name).and_then(|v| v.parse().ok());
                value.unwrap_or(0.0)
            };
            let points = vml_points(n, &|v| v.parse().unwrap_or(0.0));
            let [x, y, width, height] = match points {
                Some(points) => bounds(&points),
                None => ["left", "top", "width", "height"].map(number),
            };
            let [x, y, width, height] = space.place(x, y, width, height);
            let drawing = self.vml_drawing(n, width, height, depth + 1)?;
            items.push(GroupItem { x, y, drawing });
        }
        Ok(DrawingContent::Group(items))
    }
}

/// Whether an object or its text has depth, or is seen from a side.
fn is_solid(n: Node) -> bool {
    let camera = child(n, "scene3d").and_then(|n| child(n, "camera"));
    let from_side = camera.is_some_and(|camera| {
        let name = camera.attribute("prst").unwrap_or_default();
        match child(camera, "rot") {
            Some(_) => camera_turn(n).is_none(),
            None => !name.ends_with("Front"),
        }
    });
    let depth = child(n, "sp3d").is_some_and(|n| {
        let is_high = emu(n, "extrusionH").is_some_and(|height| height > Twips::ZERO);
        is_high || child(n, "bevelT").or_else(|| child(n, "bevelB")).is_some()
    });
    from_side || depth
}

/// Degrees by which the camera in front of a shape or text turns it clockwise.
fn camera_turn(n: Node) -> Option<f32> {
    let turn = child(child(child(n, "scene3d")?, "camera")?, "rot")?;
    let angle = |name| turn.attribute(name).and_then(integer).unwrap_or(0) % 21_600_000;
    let is_flat = angle("lat") == 0 && angle("lon") == 0;
    is_flat.then(|| -angle("rev") as f32 / 60_000.0)
}

/// Gives text that does not wrap more room on the sides that it can grow to.
fn unwrap(insets: &mut [Twips; 4], blocks: &[Block], direction: TextDirection, centered: bool) {
    const ROOM: Twips = Twips(0x4000);
    let alignment = blocks.iter().find_map(|block| match block {
        Block::Paragraph(paragraph) => paragraph.props.alignment,
        _ => None,
    });
    let (start, end) = match direction {
        TextDirection::Horizontal => (0, 2),
        TextDirection::Up => (3, 1),
        _ => (1, 3),
    };
    let sides = match alignment {
        _ if centered => &[start, end][..],
        Some(Alignment::Center) => &[start, end],
        Some(Alignment::End) => &[start],
        _ => &[end],
    };
    for side in sides {
        insets[*side] -= ROOM;
    }
}

/// Applies the flips and the rotation of an object, in this order.
pub(crate) fn turn(drawing: &mut Drawing, object: Node) {
    let transform = ["spPr", "grpSpPr"]
        .iter()
        .find_map(|name| child(child(object, name)?, "xfrm"));
    let attribute = |name| transform.and_then(|n| n.attribute(name));
    let is_set = |name| attribute(name).is_some_and(|v| is_on(Some(v)));
    // LibreOffice has text of Word in boxes that do not turn over.
    let of_word = |name: &str| name.contains("wordprocessing");
    let turns_text = !object.tag_name().namespace().is_some_and(of_word);
    mirror(drawing, [is_set("flipH"), is_set("flipV")], turns_text);
    let angle: Option<i32> = attribute("rot").and_then(|v| v.parse().ok());
    let view = child(object, "spPr").and_then(camera_turn);
    let angle = (angle.unwrap_or(0) % 21_600_000) as f32 / 60_000.0;
    drawing.rotation = (angle + view.unwrap_or(0.0)) % 360.0;
}

/// Mirrors an object from left to right and from top to bottom. Text stays
/// readable, but can turn over with the top of its shape.
fn mirror(drawing: &mut Drawing, axes: [bool; 2], turns_text: bool) {
    if axes == [false; 2] {
        return;
    }
    if axes[0] != axes[1] {
        drawing.rotation = -drawing.rotation;
    }
    let (width, height) = (drawing.width, drawing.height);
    match &mut drawing.content {
        DrawingContent::Picture(picture) => {
            for (mirror, axis) in picture.mirror.iter_mut().zip(axes) {
                *mirror ^= axis;
            }
        }
        DrawingContent::Shape(shape) => {
            if let Some(text) = shape.text.as_mut().filter(|_| turns_text) {
                let [left, top, right, bottom] = &mut text.area;
                if axes[0] {
                    (*left, *right) = (1.0 - *right, 1.0 - *left);
                }
                if axes[1] {
                    (*top, *bottom) = (1.0 - *bottom, 1.0 - *top);
                    text.rotation = (text.rotation + 180.0) % 360.0;
                }
            }
            let warp = shape.text.as_mut().and_then(|text| text.warp.as_mut());
            for guide in warp.into_iter().flat_map(|warp| &mut warp.guides) {
                flip(guide, axes);
            }
            for outline in &mut shape.outlines {
                flip(&mut outline.path, axes);
                if let Some(fill) = &mut outline.fill
                    && let Paint::Picture(picture, _) = &mut fill.paint
                {
                    for (mirror, axis) in picture.mirror.iter_mut().zip(axes) {
                        *mirror ^= axis;
                    }
                }
            }
        }
        DrawingContent::Group(items) => {
            for item in items {
                if axes[0] {
                    item.x = width - item.x - item.drawing.width;
                }
                if axes[1] {
                    item.y = height - item.y - item.drawing.height;
                }
                mirror(&mut item.drawing, axes, turns_text);
            }
        }
        DrawingContent::Canvas(canvas) => {
            *canvas = cropped(canvas, [0.0; 4], axes).into();
        }
        DrawingContent::Chart(_) | DrawingContent::Table(_) => {}
    }
}

/// Paints the paths of a geometry.
/// Two contents of the same size, the lower one first.
fn layered(contents: [DrawingContent; 2], width: Twips, height: Twips) -> DrawingContent {
    let items = contents.map(|content| GroupItem {
        x: Twips::ZERO,
        y: Twips::ZERO,
        drawing: Drawing::new(content, width, height),
    });
    DrawingContent::Group(items.into())
}

fn outlines(
    geometry: Geometry,
    fill: Option<&Fill>,
    (stroke, ends): LineStyle,
) -> Vec<ShapeOutline> {
    let paths = geometry.paths.into_iter().map(|path| ShapeOutline {
        fill: fill
            .zip(path.fill)
            .map(|(fill, change)| shade(fill, change)),
        stroke: stroke.filter(|_| path.stroked),
        // Closed paths have no ends.
        ends: match path.steps.last() {
            Some(PathCommand::Close) => [None; 2],
            _ => ends,
        },
        path: path.steps,
    });
    let visible = |path: &ShapeOutline| path.fill.is_some() || path.stroke.is_some();
    paths.filter(visible).collect()
}

/// Text of VML that is bent to outlines.
fn word_art(text: &str, node: Node, warp: Warp) -> TextBox {
    let style = css(node.attribute("style").unwrap_or_default());
    let is = |name: &str, value: &str| style.get(name).is_some_and(|v| *v == value);
    let font = style
        .get("font-family")
        .map(|v| v.trim_matches(['"', '\'']).to_owned());
    let props = RunProps {
        font: font.clone(),
        font_east_asia: font.clone(),
        font_complex: font,
        bold: Some(is("font-weight", "bold")),
        italic: Some(is("font-style", "italic")),
        ..Default::default()
    };
    let alignment = match style.get("v-text-align").copied() {
        Some("left") => Alignment::Start,
        Some("right") => Alignment::End,
        _ => Alignment::Center,
    };
    let lines = text.trim_end().lines().map(|line| {
        Block::Paragraph(Paragraph {
            props: ParagraphProps {
                alignment: Some(alignment),
                ..Default::default()
            },
            runs: vec![Run {
                props: props.clone(),
                content: vec![Inline::Text(line.trim().to_owned())],
                ..Default::default()
            }],
            ..Default::default()
        })
    });
    TextBox {
        blocks: lines.collect(),
        before: Vec::new(),
        continues: false,
        area: geometry::WHOLE,
        insets: [Twips::ZERO; 4],
        direction: TextDirection::Horizontal,
        stays_upright: false,
        rotation: 0.0,
        clips: false,
        align: CellAlign::Center,
        centered: false,
        columns: None,
        fit_height: false,
        color: None,
        warp: Some(warp.into()),
    }
}

fn is_vml_object(name: &str) -> bool {
    matches!(
        name,
        "shape" | "rect" | "roundrect" | "oval" | "line" | "polyline" | "group"
    )
}

/// The points of `v:line` and `v:polyline`, which have no box.
fn vml_points(node: Node, read: &dyn Fn(&str) -> f64) -> Option<Vec<[f64; 2]>> {
    let list = match node.tag_name().name() {
        "line" => {
            let point = |name| vector(node.attribute(name).unwrap_or_default(), read);
            return Some(vec![point("from"), point("to")]);
        }
        "polyline" => node.attribute("points")?,
        _ => return None,
    };
    let numbers = list.split([',', ' ']).filter(|v| !v.is_empty());
    let numbers: Vec<_> = numbers.map(read).collect();
    Some(numbers.as_chunks::<2>().0.to_vec())
}

/// Left and top edge, width and height of the box around points.
fn bounds(points: &[[f64; 2]]) -> [f64; 4] {
    let side = |axis: usize| {
        let values = points.iter().map(|p| p[axis]);
        let low = values.clone().fold(f64::MAX, f64::min);
        (low, values.fold(f64::MIN, f64::max) - low)
    };
    let ((x, width), (y, height)) = (side(0), side(1));
    [x, y, width.max(0.0), height.max(0.0)]
}

fn polyline(points: &[[f64; 2]]) -> Geometry {
    let [x, y, width, height] = bounds(points);
    let size = [width.max(1.0), height.max(1.0)];
    let mut geometry = geometry::rectangle();
    let steps = points.iter().enumerate().map(|(i, p)| {
        let p = geometry::scaled([p[0] - x, p[1] - y], size);
        match i {
            0 => PathCommand::Move(p),
            _ => PathCommand::Line(p),
        }
    });
    geometry.paths[0].steps = steps.collect();
    geometry
}

/// A horizontal rule; layout stretches objects without width to the column.
fn rule(node: Node) -> DrawingContent {
    let color = node.attribute("fillcolor").and_then(color::vml);
    let fill = color.unwrap_or(Rgb(160, 160, 160)).into();
    DrawingContent::Shape(Shape {
        outlines: outlines(geometry::rectangle(), Some(&fill), (None, [None; 2])),
        ..Shape::default()
    })
}

/// Reads the `wp:wrapPolygon` of a floating object.
fn wrap_outline(anchor: Node) -> Option<Arc<[[f32; 2]]>> {
    let points = find(anchor, "wrapPolygon")?.children().filter_map(|n| {
        let number = |name| n.attribute(name)?.trim().parse::<f64>().ok();
        Some([number("x")?, number("y")?])
    });
    outline_of(&points.collect::<Vec<_>>())
}

/// Scales points whose unit is 1/21600 of an object's size.
fn outline_of(points: &[[f64; 2]]) -> Option<Arc<[[f32; 2]]>> {
    const MAX_POINTS: usize = 1000;
    (3..=MAX_POINTS).contains(&points.len()).then(|| {
        let points = points.iter().map(|p| geometry::scaled(*p, [21600.0; 2]));
        points.collect()
    })
}

/// Reads a child element that holds thousandths of a percent.
fn percent(node: Node, names: &[&str]) -> Option<f32> {
    let n = names.iter().find_map(|name| child(node, name))?;
    let value: f32 = n.text()?.trim().parse().ok()?;
    Some((value / 100_000.0).clamp(-10.0, 10.0))
}

pub(super) fn horizontal_anchor(name: &str) -> HorizontalAnchor {
    match name {
        "page" => HorizontalAnchor::Page,
        "margin" => HorizontalAnchor::Margin,
        "leftMargin" | "insideMargin" => HorizontalAnchor::LeftMargin,
        "rightMargin" | "outsideMargin" => HorizontalAnchor::RightMargin,
        _ => HorizontalAnchor::Column,
    }
}

pub(super) fn vertical_anchor(name: &str) -> VerticalAnchor {
    match name {
        "page" => VerticalAnchor::Page,
        "margin" => VerticalAnchor::Margin,
        "topMargin" | "insideMargin" => VerticalAnchor::TopMargin,
        "bottomMargin" | "outsideMargin" => VerticalAnchor::BottomMargin,
        _ => VerticalAnchor::Paragraph,
    }
}

/// Splits a style attribute into properties.
pub(super) fn css(style: &str) -> HashMap<&str, &str> {
    style
        .split(';')
        .filter_map(|property| property.split_once(':'))
        .map(|(name, value)| (name.trim(), value.trim()))
        .collect()
}

/// A VML length; numbers without a unit are pixels of 1/96 inch.
pub(super) fn vml_length(value: &str) -> Option<Twips> {
    let value = value.trim();
    if let Ok(pixels) = value.parse::<f32>() {
        return pixels
            .is_finite()
            .then_some(limited(Twips((pixels * 15.0) as i32)));
    }
    if let Some(pixels) = value.strip_suffix("px") {
        let twips = Twips((pixels.parse::<f32>().ok()? * 15.0) as i32);
        return Some(limited(twips));
    }
    super::xml::measure(value)
}

/// A fraction, a percentage, or a number of 65536ths with the suffix `f`.
pub(super) fn vml_fraction(value: &str) -> Option<f32> {
    let (number, whole) = match value.strip_suffix('f') {
        Some(fixed) => (fixed, 65536.0),
        None => match value.strip_suffix('%') {
            Some(percent) => (percent, 100.0),
            None => (value, 1.0),
        },
    };
    let number: f32 = number.trim().parse().ok()?;
    number.is_finite().then_some(number / whole)
}

fn vml_placement(node: Node, style: &HashMap<&str, &str>) -> Placement {
    let length = |name: &str| style.get(name).copied().and_then(vml_length);
    let relative = |name: &str| style.get(name).copied().unwrap_or_default();
    let offset = |align: &str, margin: &str, edge: &str| match relative(align) {
        "center" => Offset::Center,
        "right" | "bottom" | "outside" => Offset::End,
        "left" | "top" | "inside" => Offset::Start,
        _ => Offset::Fixed(length(margin).unwrap_or_default() + length(edge).unwrap_or_default()),
    };
    let anchor = |name: &str| match relative(name) {
        "left-margin-area" => "leftMargin",
        "right-margin-area" => "rightMargin",
        "top-margin-area" => "topMargin",
        "bottom-margin-area" => "bottomMargin",
        other => other,
    };
    let order = relative("z-index").parse().unwrap_or(0);
    let distance = |name: &str, default| length(name).unwrap_or(Twips(default));
    let wrap = child(node, "wrap");
    let side = wrap.and_then(|n| n.attribute("side"));
    let wrap = wrap.and_then(|n| n.attribute("type"));
    Placement {
        horizontal: (
            horizontal_anchor(anchor("mso-position-horizontal-relative")),
            offset("mso-position-horizontal", "margin-left", "left"),
        ),
        vertical: (
            vertical_anchor(anchor("mso-position-vertical-relative")),
            offset("mso-position-vertical", "margin-top", "top"),
        ),
        relative_width: None,
        relative_height: None,
        wrap: match wrap {
            Some("square" | "tight" | "through") => Wrap::Square(match side {
                Some("left") => WrapSide::Left,
                Some("right") => WrapSide::Right,
                Some("largest") => WrapSide::Largest,
                _ => WrapSide::Both,
            }),
            Some("topAndBottom") => Wrap::TopAndBottom,
            _ => Wrap::None,
        },
        distance: [
            distance("mso-wrap-distance-left", 180),
            distance("mso-wrap-distance-top", 0),
            distance("mso-wrap-distance-right", 180),
            distance("mso-wrap-distance-bottom", 0),
        ],
        behind_text: order < 0,
        order,
    }
}
