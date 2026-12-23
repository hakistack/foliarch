//! Reader for DrawingML and VML objects in a document.

use std::collections::HashMap;
use std::sync::Arc;

use folio_core::drawing::{
    Drawing, DrawingContent, Fill, GroupItem, HorizontalAnchor, Offset, Placement, Shape, Stroke,
    TextBox, VerticalAnchor, Wrap,
};
use folio_core::word::{CellAlign, Inline, Rgb};
use folio_core::{Result, Twips};
use roxmltree::Node;

use super::body::BodyReader;
use super::color;
use super::geometry::{self, flip};
use super::image::StoredImage;
use super::xml::{find, integer, is_on, limited, qualified_attr};

/// Deepest nesting of groups that is read.
const MAX_GROUPS: usize = 16;

/// First child with this local name in any namespace.
fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.tag_name().name() == name)
}

/// A number in English Metric Units.
fn emu(node: Node, name: &str) -> Option<Twips> {
    let value: i64 = node.attribute(name)?.trim().parse().ok()?;
    Some(limited(Twips::from_emu(value)))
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
        let placement = (frame.tag_name().name() == "anchor").then(|| self.anchor(frame));
        let description = properties.and_then(|n| n.attribute("descr"));
        Ok(Some(Inline::Drawing(Arc::new(Drawing {
            content,
            width,
            height,
            rotation: 0.0,
            description: description.filter(|d| !d.is_empty()).map(Into::into),
            placement,
        }))))
    }

    /// Something that cannot be drawn keeps its place, so that the text
    /// around it does not move.
    fn blank(&mut self, code: &'static str, message: &str) -> DrawingContent {
        self.ctx.unsupported(code, message);
        DrawingContent::Shape(Shape::default())
    }

    fn graphic(
        &mut self,
        node: Node,
        width: Twips,
        height: Twips,
        depth: usize,
    ) -> Result<DrawingContent> {
        match node.tag_name().name() {
            "pic" => self.picture(node),
            "wsp" => self.shape(node, width, height),
            "wgp" | "grpSp" | "wpc" | "lockedCanvas" if depth < MAX_GROUPS => {
                self.group(node, width, height, depth)
            }
            "chart" => Ok(self.blank("docx.chart", "a chart was dropped")),
            "relIds" => Ok(self.blank("docx.diagram", "a SmartArt diagram was dropped")),
            _ => Ok(self.blank("docx.shape", "a drawing object was dropped")),
        }
    }

    fn picture(&mut self, node: Node) -> Result<DrawingContent> {
        let Some(blip) = find(node, "blip") else {
            return Ok(self.missing_image());
        };
        let data = match qualified_attr(blip, "embed") {
            Some(id) => self.related_image(id)?,
            None => None,
        };
        let Some(data) = data else {
            return Ok(self.missing_image());
        };
        let transform = find(node, "xfrm");
        let mirror = ["flipH", "flipV"].map(|name| {
            let value = transform.and_then(|n| n.attribute(name));
            value.is_some_and(|value| is_on(Some(value)))
        });
        if transform.is_some_and(|n| n.attribute("rot").is_some_and(|value| value != "0")) {
            self.ctx.approximated(
                "docx.image-transform",
                "the rotation of an image is ignored",
            );
        }
        let effect = blip
            .children()
            .find(|n: &Node| n.is_element() && n.tag_name().name() != "extLst");
        if let Some(effect) = effect {
            self.ctx.approximated(
                "docx.image-effect",
                format!("the image effect {} is ignored", effect.tag_name().name()),
            );
        }
        let edge = |name| {
            let value = find(node, "srcRect").and_then(|n| n.attribute(name));
            let value = value.and_then(geometry::fraction).unwrap_or(0.0);
            value.clamp(0.0, 1.0)
        };
        Ok(data.content(["l", "t", "r", "b"].map(edge), mirror))
    }

    fn missing_image(&mut self) -> DrawingContent {
        self.blank(
            "docx.missing-image",
            "an image that is external or absent from the file was dropped",
        )
    }

    /// The image a relationship refers to.
    fn related_image(&mut self, id: &str) -> Result<Option<StoredImage>> {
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
                self.images.insert(part, image.clone());
                image
            }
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

    fn shape(&mut self, node: Node, width: Twips, height: Twips) -> Result<DrawingContent> {
        let mut out = Shape::default();
        let properties = child(node, "spPr");
        let style = child(node, "style");
        let reference = |name| {
            let n = style.and_then(|n| child(n, name))?;
            let index = n.attribute("idx").and_then(integer).unwrap_or(0);
            (index > 0).then_some((n, index))
        };

        let theme = &self.ctx.theme;
        let default_fill = reference("fillRef").and_then(|(n, _)| color::read(n, theme));
        let fill = properties.and_then(|n| {
            n.children().find(|n| {
                matches!(
                    n.tag_name().name(),
                    "noFill" | "solidFill" | "gradFill" | "pattFill" | "blipFill" | "grpFill"
                )
            })
        });
        out.fill = match fill {
            None => default_fill,
            Some(fill) if fill.tag_name().name() == "noFill" => None,
            Some(fill) if fill.tag_name().name() == "solidFill" => color::read(fill, theme),
            Some(fill) => {
                // The first colour stands for a gradient or pattern.
                let first = fill.descendants().find_map(|n| color::read(n, theme));
                self.ctx.approximated(
                    "docx.shape-fill",
                    "a gradient, pattern or picture fill is drawn in one colour",
                );
                first
            }
        }
        .map(Fill::from);

        let theme = &self.ctx.theme;
        let line = properties.and_then(|n| child(n, "ln"));
        let default_line = reference("lnRef");
        let line_color = match line {
            Some(line) if child(line, "noFill").is_some() => None,
            Some(line) => child(line, "solidFill")
                .and_then(|n| color::read(n, theme))
                .or_else(|| default_line.and_then(|(n, _)| color::read(n, theme))),
            None => default_line.and_then(|(n, _)| color::read(n, theme)),
        };
        let arrow = |name| {
            let kind = line.and_then(|n| child(n, name)?.attribute("type"));
            kind.is_some_and(|kind| kind != "none")
        };
        if arrow("headEnd") || arrow("tailEnd") {
            self.ctx
                .approximated("docx.arrow", "a line is drawn without its arrowheads");
        }
        out.stroke = line_color.map(|color| {
            // Widths of the three line styles in Office themes.
            let default = match default_line {
                Some((_, index)) => Twips(10 * index.clamp(1, 3)),
                None => Twips(15),
            };
            let dash = line.and_then(|n| child(n, "prstDash")?.attribute("val"));
            let width = line.and_then(|n| emu(n, "w")).unwrap_or(default);
            Stroke {
                dash: match dash {
                    None | Some("solid") => &[],
                    Some(_) => Stroke::DASHED,
                },
                ..Stroke::solid(color, width.0 as f32)
            }
        });

        let ratio = height.0.max(1) as f32 / width.0.max(1) as f32;
        let path = properties.and_then(|n| geometry::path(n, ratio));
        out.path = path.unwrap_or_else(|| {
            let name = properties
                .and_then(|n| child(n, "prstGeom")?.attribute("prst"))
                .unwrap_or("custom");
            self.ctx.approximated(
                "docx.shape-geometry",
                format!("a shape of type {name} is drawn as a rectangle"),
            );
            geometry::rectangle()
        });
        if let Some(transform) = properties.and_then(|n| child(n, "xfrm")) {
            let is_set = |name| transform.attribute(name).is_some_and(|v| is_on(Some(v)));
            flip(&mut out.path, is_set("flipH"), is_set("flipV"));
            if transform.attribute("rot").is_some_and(|v| v != "0") {
                self.ctx.approximated(
                    "docx.shape-rotation",
                    "the rotation of a shape or text box is ignored",
                );
            }
        }

        if let Some(content) = child(node, "txbx").and_then(|n| child(n, "txbxContent")) {
            let body = child(node, "bodyPr");
            let inset = |name, default| {
                let value = body.and_then(|n| emu(n, name));
                value.unwrap_or(Twips(default))
            };
            let vertical = body.and_then(|n| n.attribute("vert"));
            if vertical.is_some_and(|v| v != "horz") {
                self.vertical_text();
            }
            let font = style.and_then(|n| child(n, "fontRef"));
            out.text = Some(TextBox {
                insets: [
                    inset("lIns", 144),
                    inset("tIns", 72),
                    inset("rIns", 144),
                    inset("bIns", 72),
                ],
                align: match body.and_then(|n| n.attribute("anchor")) {
                    Some("ctr") => CellAlign::Center,
                    Some("b") => CellAlign::Bottom,
                    _ => CellAlign::Top,
                },
                fit_height: body.is_some_and(|n| child(n, "spAutoFit").is_some()),
                color: font.and_then(|n| color::read(n, &self.ctx.theme)),
                blocks: self.separate_blocks(content)?,
            });
        } else if child(node, "linkedTxbx").is_some() {
            self.ctx.approximated(
                "docx.linked-text-box",
                "text that continues in a linked text box stays in the first one",
            );
        }
        Ok(DrawingContent::Shape(out))
    }

    fn vertical_text(&mut self) {
        self.ctx.approximated(
            "docx.vertical-text",
            "vertical text in a text box is drawn horizontally",
        );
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
        let space = match (pair("chOff", "x", "y"), pair("chExt", "cx", "cy")) {
            (Some(offset), Some([cx, cy])) if cx > 0.0 && cy > 0.0 => GroupSpace {
                offset,
                scale: [f64::from(width.0) / cx, f64::from(height.0) / cy],
            },
            _ => GroupSpace {
                offset: [0.0; 2],
                scale: [1.0 / 635.0; 2],
            },
        };
        let mut items = Vec::new();
        for n in node.children().filter(Node::is_element) {
            if !matches!(n.tag_name().name(), "pic" | "wsp" | "wgp" | "grpSp") {
                continue;
            }
            let transform = ["spPr", "grpSpPr"]
                .iter()
                .find_map(|name| child(child(n, name)?, "xfrm"));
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
            let content = self.graphic(n, width, height, depth + 1)?;
            items.push(GroupItem {
                x,
                y,
                drawing: Drawing {
                    content,
                    width,
                    height,
                    rotation: 0.0,
                    description: None,
                    placement: None,
                },
            });
        }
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
                "wrapNone" => (Wrap::None, n),
                "wrapSquare" | "wrapTight" | "wrapThrough" => (Wrap::Square, n),
                "wrapTopAndBottom" => (Wrap::TopAndBottom, n),
                _ => return None,
            })
        });
        let (wrap, element) = wrap.unwrap_or((Wrap::None, node));
        if matches!(element.tag_name().name(), "wrapTight" | "wrapThrough") {
            self.ctx.approximated(
                "docx.tight-wrap",
                "text flows around the bounding box of an object, not its outline",
            );
        }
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
            wrap,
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
            if !matches!(
                n.tag_name().name(),
                "shape" | "rect" | "roundrect" | "oval" | "line" | "group"
            ) {
                continue;
            }
            let style = css(n.attribute("style").unwrap_or_default());
            let length = |name: &str| style.get(name).and_then(|v| vml_length(v));
            let width = length("width").unwrap_or_default();
            let height = length("height").unwrap_or_default();
            let hidden = style.get("visibility").is_some_and(|v| *v == "hidden");
            let is_rule = n.attributes().any(|a| a.name() == "hr");
            if hidden || (width <= Twips::ZERO && height <= Twips::ZERO && !is_rule) {
                continue;
            }
            let (content, width, height) = match is_rule {
                true => (rule(n), Twips::ZERO, height.max(Twips(30))),
                false => (self.vml_object(n, width, height, 0)?, width, height),
            };
            let placement = style
                .get("position")
                .is_some_and(|v| *v == "absolute")
                .then(|| vml_placement(n, &style));
            out.push(Inline::Drawing(Arc::new(Drawing {
                content,
                width,
                height,
                rotation: 0.0,
                description: n.attribute("alt").filter(|v| !v.is_empty()).map(Into::into),
                placement,
            })));
        }
        Ok(out)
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
                Some(id) => self.related_image(id)?,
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
            return Ok(data.content(crop, [false; 2]));
        }
        if child(node, "textpath").is_some() {
            return Ok(self.blank("docx.word-art", "WordArt text was dropped"));
        }

        let is_off = |name| {
            node.attribute(name)
                .is_some_and(|v| matches!(v, "f" | "false"))
        };
        let is_line = name == "line";
        let color = |name, default| match node.attribute(name) {
            Some(value) => color::vml(value).unwrap_or(default),
            None => default,
        };
        let fill = (!is_line && !is_off("filled")).then(|| color("fillcolor", Rgb(255, 255, 255)));
        let width_of_line = node.attribute("strokeweight").and_then(vml_length);
        let stroke = (!is_off("stroked")).then(|| Stroke {
            dash: match child(node, "stroke").and_then(|n| n.attribute("dashstyle")) {
                None | Some("solid") => &[],
                Some(_) => Stroke::DASHED,
            },
            ..Stroke::solid(
                color("strokecolor", Rgb(0, 0, 0)),
                width_of_line.unwrap_or(Twips(15)).0 as f32,
            )
        });
        let ratio = height.0.max(1) as f32 / width.0.max(1) as f32;
        let kind = node.attribute("type").unwrap_or_default();
        // Built-in shape types have the number of the binary Word format.
        let kind = kind.rsplit("_t").next().unwrap_or_default();
        let path = match (name, kind) {
            ("rect", _) | ("shape", "202" | "75" | "1" | "") => geometry::rectangle(),
            ("roundrect", _) | ("shape", "2") => geometry::round_rectangle(ratio, 1.0 / 6.0),
            ("oval", _) | ("shape", "3") => geometry::ellipse(),
            ("line", _) | ("shape", "20" | "32") => geometry::line(),
            _ => {
                self.ctx.approximated(
                    "docx.shape-geometry",
                    "a VML shape with its own outline is drawn as a rectangle",
                );
                geometry::rectangle()
            }
        };

        let mut text = None;
        if let Some(n) = child(node, "textbox")
            && let Some(content) = child(n, "txbxContent")
        {
            let mut insets = [Twips(144), Twips(72), Twips(144), Twips(72)];
            let values = n.attribute("inset").unwrap_or_default();
            for (inset, value) in insets.iter_mut().zip(values.split(',')) {
                *inset = vml_length(value).unwrap_or(*inset);
            }
            let style = css(n.attribute("style").unwrap_or_default());
            if style
                .get("layout-flow")
                .is_some_and(|v| v.starts_with("vertical"))
            {
                self.vertical_text();
            }
            let outer = css(node.attribute("style").unwrap_or_default());
            text = Some(TextBox {
                insets,
                align: match outer.get("v-text-anchor") {
                    Some(v) if v.starts_with("middle") => CellAlign::Center,
                    Some(v) if v.starts_with("bottom") => CellAlign::Bottom,
                    _ => CellAlign::Top,
                },
                fit_height: style
                    .get("mso-fit-shape-to-text")
                    .is_some_and(|v| *v == "t"),
                color: None,
                blocks: self.separate_blocks(content)?,
            });
        }
        Ok(DrawingContent::Shape(Shape {
            path,
            fill: fill.map(Fill::from),
            stroke,
            text,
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
            if !matches!(
                n.tag_name().name(),
                "shape" | "rect" | "roundrect" | "oval" | "group"
            ) {
                continue;
            }
            let style = css(n.attribute("style").unwrap_or_default());
            // Inside a group, lengths are plain numbers in its own units.
            let number = |name: &str| -> f64 {
                let value = style.get(name).and_then(|v| v.parse().ok());
                value.unwrap_or(0.0)
            };
            let [x, y, width, height] = space.place(
                number("left"),
                number("top"),
                number("width"),
                number("height"),
            );
            items.push(GroupItem {
                x,
                y,
                drawing: Drawing {
                    content: self.vml_object(n, width, height, depth + 1)?,
                    width,
                    height,
                    rotation: 0.0,
                    description: None,
                    placement: None,
                },
            });
        }
        Ok(DrawingContent::Group(items))
    }
}

/// A horizontal rule; layout stretches objects without width to the column.
fn rule(node: Node) -> DrawingContent {
    let color = node.attribute("fillcolor").and_then(color::vml);
    DrawingContent::Shape(Shape {
        path: geometry::rectangle(),
        fill: Some(color.unwrap_or(Rgb(160, 160, 160)).into()),
        ..Default::default()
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
fn css(style: &str) -> HashMap<&str, &str> {
    style
        .split(';')
        .filter_map(|property| property.split_once(':'))
        .map(|(name, value)| (name.trim(), value.trim()))
        .collect()
}

/// A VML length; numbers without a unit are pixels of 1/96 inch.
fn vml_length(value: &str) -> Option<Twips> {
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

/// A fraction, or a number of 65536ths with the suffix `f`.
fn vml_fraction(value: &str) -> Option<f32> {
    match value.strip_suffix('f') {
        Some(fixed) => Some(fixed.parse::<f32>().ok()? / 65536.0),
        None => value.parse().ok(),
    }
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
    let wrap = child(node, "wrap").and_then(|n| n.attribute("type"));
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
            Some("square" | "tight" | "through") => Wrap::Square,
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
