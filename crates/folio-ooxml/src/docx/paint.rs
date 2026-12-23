//! Fills and lines of DrawingML and VML shapes.

use folio_core::drawing::{
    DrawingContent, Fill, Gradient, GradientShape, GradientStop, LineCap, LineEnd, LineEndKind,
    Paint, Pattern, Stroke, Tiling,
};
use folio_core::word::Rgb;
use folio_core::{Result, Twips};
use folio_image::Recolor;
use roxmltree::{Document, Node};

use super::body::BodyReader;
use super::color::{self, blend};
use super::drawing::{child, emu, vml_fraction, vml_length};
use super::effects::origin;
use super::geometry::{fraction, vector};
use super::pattern;
use super::props::{Theme, hex};
use super::xml::{attr, integer, qualified_attr};
use crate::package::Relationships;

/// A line and what is at its start and end.
pub(super) type LineStyle = (Option<Stroke>, [Option<LineEnd>; 2]);

/// Lengths of dashes and gaps. DrawingML and VML use the same names, apart
/// from their case.
pub(super) fn dashes(name: &str) -> &'static [f32] {
    match name.to_ascii_lowercase().as_str() {
        "solid" => &[],
        "sysdot" | "shortdot" | "1 1" => &[1.0, 1.0],
        "sysdash" | "shortdash" | "3 1" => &[3.0, 1.0],
        "dot" => &[1.0, 3.0],
        "lgdash" | "longdash" => &[8.0, 3.0],
        "dashdot" => &[4.0, 3.0, 1.0, 3.0],
        "lgdashdot" | "longdashdot" => &[8.0, 3.0, 1.0, 3.0],
        "lgdashdotdot" | "longdashdotdot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
        "sysdashdot" | "shortdashdot" | "3 1 1 1" => &[3.0, 1.0, 1.0, 1.0],
        "sysdashdotdot" | "shortdashdotdot" | "3 1 1 1 1 1" => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        _ => Stroke::DASHED,
    }
}

/// Reads the form of line ends. Without one they are flat in Office, whatever
/// the specification says.
fn line_cap(name: Option<&str>) -> LineCap {
    match name {
        Some("rnd" | "round") => LineCap::Round,
        Some("sq" | "square") => LineCap::Square,
        _ => LineCap::Flat,
    }
}

/// Reads the kind and size of an arrowhead; both formats use similar names.
fn line_end(kind: &str, width: Option<&str>, length: Option<&str>) -> Option<LineEnd> {
    let kind = match kind {
        "triangle" | "block" => LineEndKind::Triangle,
        "stealth" | "classic" => LineEndKind::Stealth,
        "arrow" | "open" => LineEndKind::Open,
        "diamond" => LineEndKind::Diamond,
        "oval" => LineEndKind::Oval,
        _ => return None,
    };
    let more = if kind == LineEndKind::Open { 0.5 } else { 0.0 };
    let size = |name: Option<&str>| {
        more + match name {
            Some("sm" | "narrow" | "short") => 2.0,
            Some("lg" | "wide" | "long") => 5.0,
            _ => 3.0,
        }
    };
    Some(LineEnd {
        kind,
        width: size(width),
        length: size(length),
    })
}

/// The colour of a gradient at one position.
fn stop(position: f32, (color, opacity): (Rgb, f32)) -> GradientStop {
    GradientStop {
        position: position.clamp(0.0, 1.0),
        color,
        opacity,
    }
}

pub(super) fn gradient(node: Node, theme: &Theme) -> Option<Gradient> {
    let list = child(node, "gsLst")?;
    let stops = list.children().filter_map(|n| {
        let position = n.attribute("pos").and_then(fraction)?;
        Some(stop(position, color::read_transparent(n, theme)?))
    });
    let mut stops: Vec<_> = stops.collect();
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    let shape = match child(node, "path") {
        Some(path) => {
            // The colours run outwards from this rectangle.
            let edge = |name| {
                let edge = child(path, "fillToRect").and_then(|n| n.attribute(name));
                edge.and_then(fraction).unwrap_or(0.0)
            };
            let center = |from: f32, to: f32| (from + 1.0 - to) / 2.0;
            GradientShape::Radial([center(edge("l"), edge("r")), center(edge("t"), edge("b"))])
        }
        None => {
            let angle = child(node, "lin").and_then(|n| n.attribute("ang"));
            let angle: Option<f32> = angle.and_then(|v| v.parse().ok());
            GradientShape::Linear(angle.unwrap_or(0.0) / 60_000.0)
        }
    };
    (!stops.is_empty()).then_some(Gradient { stops, shape })
}

fn gradient_fill(gradient: Gradient) -> Fill {
    Fill {
        paint: Paint::Gradient(gradient),
        opacity: 1.0,
        even_odd: false,
    }
}

fn solid((color, opacity): (Rgb, f32)) -> Fill {
    Fill {
        opacity,
        ..color.into()
    }
}

/// A fill style of the theme for a colour. `None` if it is a picture.
pub(super) fn style_fill(style: Node, color: Rgb, theme: &Theme) -> Option<Fill> {
    let theme = theme.with_placeholder(color);
    match style.tag_name().name() {
        "solidFill" => color::read_transparent(style, &theme).map(solid),
        "gradFill" => gradient(style, &theme).map(gradient_fill),
        "pattFill" => Some(pattern_fill(style, &theme)),
        _ => None,
    }
}

/// Reads `a:pattFill`.
pub(super) fn pattern_fill(node: Node, theme: &Theme) -> Fill {
    let color = |name| color::read_transparent(child(node, name)?, theme);
    let (front, opacity) = color("fgClr").unwrap_or((Rgb(0, 0, 0), 1.0));
    let back = color("bgClr").map_or(Rgb(255, 255, 255), |(color, _)| color);
    let rows = pattern::preset(node.attribute("prst").unwrap_or_default());
    Fill {
        paint: match rows {
            Some(rows) => Paint::Pattern(Pattern { rows, front, back }),
            None => Paint::Solid(front),
        },
        opacity,
        even_odd: false,
    }
}

/// Fractions of an image outside a shape that it fills, at the left, top,
/// right and bottom: those that `a:srcRect` cuts off and those where
/// `a:fillRect` lets the image reach beyond the shape.
fn visible_part(fill: Node) -> [f32; 4] {
    let edges = |node: Option<Node>| {
        ["l", "t", "r", "b"].map(|name| {
            let value = node.and_then(|n| n.attribute(name)).and_then(fraction);
            value.unwrap_or(0.0)
        })
    };
    let source = edges(child(fill, "srcRect")).map(|v| v.clamp(0.0, 1.0));
    let stretch = child(fill, "stretch").and_then(|n| child(n, "fillRect"));
    let beyond = edges(stretch).map(|v| (-v).clamp(0.0, 100.0));
    [0, 1, 2, 3].map(|side: usize| {
        let other = (side + 2) % 4;
        let kept = (1.0 - source[side] - source[other]).max(0.0);
        source[side] + kept * beyond[side] / (1.0 + beyond[side] + beyond[other])
    })
}

/// Reads `a:tile` for an image of this natural size.
pub(super) fn tiling(node: Node, size: [f32; 2]) -> Option<Tiling> {
    let scale = |name| node.attribute(name).and_then(fraction).unwrap_or(1.0);
    let offset = |name| emu(node, name).map_or(0.0, |v| v.0 as f32);
    let flip = node.attribute("flip").unwrap_or("none");
    Some(Tiling {
        size: [size[0] * scale("sx"), size[1] * scale("sy")],
        align: origin(node.attribute("algn").unwrap_or("tl")),
        offset: [offset("tx"), offset("ty")],
        mirror: [flip.contains('x'), flip.contains('y')],
    })
}

/// The fill with a changed brightness, from -1 for black to 1 for white.
pub(super) fn shade(fill: &Fill, change: f32) -> Fill {
    let grey = if change > 0.0 { 255 } else { 0 };
    let shaded = |color| blend(color, grey, 1.0 - change.abs());
    let mut fill = fill.clone();
    match &mut fill.paint {
        _ if change == 0.0 => {}
        Paint::Solid(color) => *color = shaded(*color),
        Paint::Gradient(gradient) => {
            for stop in &mut gradient.stops {
                stop.color = shaded(stop.color);
            }
        }
        Paint::Pattern(pattern) => {
            pattern.front = shaded(pattern.front);
            pattern.back = shaded(pattern.back);
        }
        Paint::Picture(..) => {}
    }
    fill
}

impl BodyReader<'_, '_, '_> {
    /// Reads the fill among the children of a node. The outer `None` means
    /// that there is none, the inner one that nothing is painted.
    pub fn fill(&mut self, parent: Node) -> Result<Option<Option<Fill>>> {
        for n in parent.children() {
            if let Some(fill) = self.fill_element(n)? {
                return Ok(Some(fill));
            }
        }
        Ok(None)
    }

    fn fill_element(&mut self, n: Node) -> Result<Option<Option<Fill>>> {
        let theme = &self.ctx.theme;
        Ok(Some(match n.tag_name().name() {
            "noFill" => None,
            "solidFill" => color::read_transparent(n, theme).map(solid),
            "gradFill" => gradient(n, theme).map(gradient_fill),
            "blipFill" => {
                let blip = child(n, "blip");
                let effects = blip.map(|blip| self.effects(blip));
                let (colors, opacity) = match &effects {
                    Some(effects) => (&*effects.colors, effects.opacity),
                    None => (&[][..], 1.0),
                };
                let id = blip.and_then(|n| qualified_attr(n, "embed"));
                let crop = visible_part(n);
                let fill =
                    self.picture_fill(id, colors, crop, |size| tiling(child(n, "tile")?, size))?;
                fill.map(|fill| Fill { opacity, ..fill })
            }
            "pattFill" => Some(pattern_fill(n, theme)),
            "grpFill" => self.group_fill.clone(),
            _ => return Ok(None),
        }))
    }

    /// Reads `p:bgRef`, which names a fill of the theme. `relationships` are those
    /// of the theme.
    pub fn background_style(
        &mut self,
        node: Node,
        relationships: &Relationships,
    ) -> Result<Option<Fill>> {
        let index = node.attribute("idx").and_then(integer).unwrap_or(0);
        let color = color::read(node, &self.ctx.theme);
        // Backgrounds have a list of their own.
        let (source, name, index) = match index {
            1001.. => (&self.ctx.theme.backgrounds, "bgFillStyleLst", index - 1001),
            1..=999 => (&self.ctx.theme.fills, "fillStyleLst", index - 1),
            _ => return Ok(None),
        };
        let source = source.clone();
        let doc = Document::parse(&source).ok();
        let style = doc.as_ref().and_then(|doc| {
            let styles = child(doc.root_element(), name)?.children();
            styles.filter(Node::is_element).nth(index as usize)
        });
        let (Some(style), Some(color)) = (style, color) else {
            return Ok(color.map(Fill::from));
        };
        let colors = self.ctx.theme.with_placeholder(color);
        let theme = std::mem::replace(&mut self.ctx.theme, colors);
        let outer = std::mem::replace(&mut self.relationships, relationships.clone());
        let fill = self.fill_element(style);
        self.ctx.theme = theme;
        self.relationships = outer;
        Ok(fill?.flatten())
    }

    /// An image as a fill. `tiling` gets its natural size.
    fn picture_fill(
        &mut self,
        id: Option<&str>,
        colors: &[Recolor],
        crop: [f32; 4],
        tiling: impl FnOnce([f32; 2]) -> Option<Tiling>,
    ) -> Result<Option<Fill>> {
        let image = match id {
            Some(id) => self.related_image(id, colors)?,
            None => None,
        };
        let Some(image) = image else {
            self.ctx.unsupported(
                "docx.missing-image",
                "a picture that fills a shape is absent from the file",
            );
            return Ok(None);
        };
        let DrawingContent::Picture(picture) = image.content(crop) else {
            self.ctx.unsupported(
                "docx.shape-fill",
                "a vector image that fills a shape is left out",
            );
            return Ok(None);
        };
        let tiling = folio_image::natural_size(&picture.data).and_then(tiling);
        Ok(Some(Fill {
            paint: Paint::Picture(picture, tiling),
            opacity: 1.0,
            even_odd: false,
        }))
    }

    /// Reads `a:ln`. `style` is the reference to a line of the theme.
    pub fn line(&mut self, line: Option<Node>, style: Option<(Node, i32)>) -> Result<LineStyle> {
        let read = self.single_line(line, style)?;
        let kind = line.and_then(|n| n.attribute("cmpd"));
        if read.0.is_some() && !matches!(kind, None | Some("sng")) {
            self.ctx.approximated(
                "docx.shape-line",
                "a line of several parallel ones is drawn as one",
            );
        }
        Ok(read)
    }

    /// The same for a line whose parallel parts, if any, do not matter.
    pub fn single_line(
        &mut self,
        line: Option<Node>,
        style: Option<(Node, i32)>,
    ) -> Result<LineStyle> {
        let theme = &self.ctx.theme;
        let default = style.and_then(|(n, _)| color::read_transparent(n, theme));
        let default_width = match style {
            // Office's own themes have lines of 1/2, 1 and 1 1/2 points.
            Some((_, index)) => {
                let width = theme.lines.get(index.max(1) as usize - 1);
                width.copied().unwrap_or(Twips(10 * index.clamp(1, 3)))
            }
            None => Twips(15),
        };
        let painted = match line {
            Some(line) => self.fill(line)?,
            None => None,
        };
        let color = match painted {
            Some(None) => None,
            Some(Some(fill)) => fill.paint_color().map(|color| (color, fill.opacity)),
            None => default,
        };
        let Some((color, opacity)) = color else {
            return Ok((None, [None; 2]));
        };
        let dash = line.and_then(|n| child(n, "prstDash")?.attribute("val"));
        let width = line.and_then(|n| emu(n, "w")).unwrap_or(default_width);
        let ends = ["headEnd", "tailEnd"].map(|name| {
            let n = child(line?, name)?;
            line_end(n.attribute("type")?, n.attribute("w"), n.attribute("len"))
        });
        let stroke = Stroke {
            opacity,
            dash: dashes(dash.unwrap_or("solid")),
            cap: line_cap(line.and_then(|n| n.attribute("cap"))),
            ..Stroke::solid(color, width.0 as f32)
        };
        Ok((Some(stroke), ends))
    }

    /// The fill style of the theme at `index`, for a colour.
    pub fn theme_fill(&mut self, color: Rgb, index: usize) -> Fill {
        let theme = &self.ctx.theme;
        let style = Document::parse(&theme.fills).ok();
        let style = style.as_ref().and_then(|doc| {
            let mut styles = child(doc.root_element(), "fillStyleLst")?.children();
            styles.by_ref().filter(Node::is_element).nth(index)
        });
        let Some(style) = style else {
            return color.into();
        };
        let fill = style_fill(style, color, theme);
        if style.tag_name().name() == "blipFill" {
            let message = "a picture of the theme that fills a shape is drawn in one colour";
            self.ctx.approximated("docx.shape-fill", message);
        }
        fill.unwrap_or(color.into())
    }

    /// Reads `w:background`. As in LibreOffice, which found Word to do so, the
    /// VML fill inside it only counts when the element has a colour as well.
    pub fn page_background(&mut self, node: Node) -> Result<Option<Fill>> {
        let Some(color) = attr(node, "color").and_then(hex) else {
            return Ok(None);
        };
        let shape = child(node, "background").filter(|n| child(*n, "fill").is_some());
        let fill = match shape {
            Some(shape) => self.vml_fill(&[shape])?,
            None => Some(color.into()),
        };
        Ok(fill.filter(|fill| fill.paint != Paint::Solid(Rgb(255, 255, 255))))
    }

    /// Reads how a VML shape is filled. `nodes` are the shape and its type.
    pub fn vml_fill(&mut self, nodes: &[Node]) -> Result<Option<Fill>> {
        let fill = nodes.iter().find_map(|n| child(*n, "fill"));
        let attribute = |name| fill.and_then(|n| n.attribute(name));
        let own = |name| nodes.iter().find_map(|n| n.attribute(name));
        if [own("filled"), attribute("on")]
            .into_iter()
            .any(|on| matches!(on, Some("f" | "false")))
        {
            return Ok(None);
        }
        let color = own("fillcolor").or_else(|| attribute("color"));
        let color = color.and_then(color::vml).unwrap_or(Rgb(255, 255, 255));
        let number = |name| attribute(name).and_then(vml_fraction);
        let opacity = number("opacity").unwrap_or(1.0).clamp(0.0, 1.0);
        let kind = attribute("type").unwrap_or("solid");
        let id = fill.and_then(|n| qualified_attr(n, "id"));
        if id.is_some() && matches!(kind, "frame" | "tile" | "pattern") {
            let picture = self.picture_fill(id, &[], [0.0; 4], |size| {
                (kind != "frame").then(|| Tiling::new(size))
            })?;
            let Some(mut fill) = picture else {
                return Ok(None);
            };
            // Patterns are images of 8 by 8 pixels, white in the foreground.
            if kind == "pattern"
                && let Paint::Picture(picture, _) = &fill.paint
                && let Some(rows) = folio_image::squares(&picture.data)
            {
                let front = match own("fillcolor").or_else(|| attribute("color")) {
                    Some(_) => color,
                    // As LibreOffice observed in Word.
                    None => Rgb(192, 192, 192),
                };
                let back = attribute("color2").and_then(|v| color::vml_relative(v, front));
                fill.paint = Paint::Pattern(Pattern {
                    rows,
                    front,
                    back: back.unwrap_or(Rgb(255, 255, 255)),
                });
            }
            return Ok(Some(Fill { opacity, ..fill }));
        }
        if !matches!(kind, "gradient" | "gradientRadial") {
            return Ok(Some(solid((color, opacity))));
        }

        let second = match attribute("color2") {
            Some(value) => color::vml_relative(value, color).unwrap_or(Rgb(255, 255, 255)),
            None => Rgb(255, 255, 255),
        };
        let second_opacity = fill.and_then(|n| qualified_attr(n, "opacity2"));
        let second_opacity = second_opacity.and_then(vml_fraction).unwrap_or(1.0);
        let mut stops = vec![stop(0.0, (color, opacity))];
        for part in attribute("colors").unwrap_or_default().split(';') {
            if let Some((position, value)) = part.trim().split_once(' ')
                && let Some(position) = vml_fraction(position)
                && position > 0.0
                && position < 1.0
                && let Some(value) = color::vml_relative(value, color)
            {
                stops.push(stop(position, (value, 1.0)));
            }
        }
        stops.sort_by(|a, b| a.position.total_cmp(&b.position));
        stops.push(stop(1.0, (second, second_opacity.clamp(0.0, 1.0))));
        let reversed = |stops: &[GradientStop]| -> Vec<_> {
            let turned = stops.iter().rev().map(|s| GradientStop {
                position: 1.0 - s.position,
                ..*s
            });
            turned.collect()
        };

        // As in LibreOffice's `FillModel::pushToPropMap`.
        let focus = number("focus").unwrap_or(0.0);
        let shape = if kind == "gradientRadial" {
            if focus.abs() <= 0.5 {
                stops = reversed(&stops);
            }
            let [x, y] = vector(attribute("focusposition").unwrap_or_default(), |v| {
                vml_fraction(v).unwrap_or(0.0)
            });
            GradientShape::Radial([x, y])
        } else {
            let angle = attribute("angle").and_then(|v| v.parse::<f32>().ok());
            let angle = angle.unwrap_or(0.0);
            if (0.25..=0.75).contains(&focus.abs()) {
                if (focus > 0.0) == (angle < 0.0) {
                    stops = reversed(&stops);
                }
                let half = |stop: &GradientStop| GradientStop {
                    position: stop.position / 2.0,
                    ..*stop
                };
                let first: Vec<_> = stops.iter().map(half).collect();
                let second = reversed(&first);
                stops = first.into_iter().chain(second).collect();
            } else if (focus.abs() <= 0.5) == (angle >= 0.0) {
                stops = reversed(&stops);
            }
            GradientShape::Linear(90.0 - angle)
        };
        Ok(Some(gradient_fill(Gradient { stops, shape })))
    }
}

/// Reads the line of a VML shape. `nodes` are the shape and its type.
pub(super) fn vml_line(nodes: &[Node]) -> LineStyle {
    let line = nodes.iter().find_map(|n| child(*n, "stroke"));
    let attribute = |name| line.and_then(|n| n.attribute(name));
    let own = |name| nodes.iter().find_map(|n| n.attribute(name));
    if [own("stroked"), attribute("on")]
        .into_iter()
        .any(|on| matches!(on, Some("f" | "false")))
    {
        return (None, [None; 2]);
    }
    let color = own("strokecolor").or_else(|| attribute("color"));
    let color = color.and_then(color::vml).unwrap_or(Rgb(0, 0, 0));
    let width = own("strokeweight").or_else(|| attribute("weight"));
    let width = width.and_then(vml_length).unwrap_or(Twips(15));
    let opacity = attribute("opacity").and_then(vml_fraction).unwrap_or(1.0);
    let ends = ["start", "end"].map(|end| {
        let part = |name| {
            let name = format!("{end}arrow{name}");
            line.and_then(|n| n.attribute(name.as_str()))
        };
        line_end(part("")?, part("width"), part("length"))
    });
    let stroke = Stroke {
        opacity: opacity.clamp(0.0, 1.0),
        dash: dashes(attribute("dashstyle").unwrap_or("solid")),
        cap: line_cap(attribute("endcap")),
        ..Stroke::solid(color, width.0 as f32)
    };
    (Some(stroke), ends)
}

/// The reference to a style of the theme, unless it is empty.
pub(super) fn style_reference<'a, 'i>(
    style: Option<Node<'a, 'i>>,
    name: &str,
) -> Option<(Node<'a, 'i>, i32)> {
    let n = child(style?, name)?;
    let index = n.attribute("idx").and_then(integer).unwrap_or(0);
    (index > 0).then_some((n, index))
}
