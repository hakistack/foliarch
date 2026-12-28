//! Reader for the frames and drawings in text documents and their places.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::drawing::{
    Drawing, DrawingContent, HorizontalAnchor, Offset, PathCommand, Placement, Shape, ShapeOutline,
    Stroke, TextBox, TextFit, VerticalAnchor, Wrap, WrapSide,
};
use foliarch_core::geometry::{WHOLE, rectangle, scaled};
use foliarch_core::word::{
    Block, Border, CellAlign, Inline, PageObject, ParagraphProps, ParagraphSpace, TextDirection,
};
use foliarch_core::{Result, Twips};
use roxmltree::Node;

use crate::body::{Out, Reader, columns_of, text_width};
use crate::graphic::{GRAPHIC, Look};
use crate::object::{FILL, Objects};
use crate::page::ALL;
use crate::paragraph::sides;
use crate::source::Source;
use crate::text::Facts;
use crate::xml::{child, get, is, length, number, percent};

/// The place of a large initial: at the start of its paragraph, with text beside
/// it.
pub(crate) fn beside() -> Placement {
    Placement {
        horizontal: (HorizontalAnchor::Column, Offset::Start),
        vertical: (VerticalAnchor::Paragraph, Offset::Fixed(Twips::ZERO)),
        relative_width: None,
        relative_height: None,
        wrap: Wrap::Square(WrapSide::Both),
        distance: [Twips::ZERO; 4],
        behind_text: false,
        order: 0,
    }
}

impl<'a, 'd: 'a, 'x: 'd> Reader<'a, '_, 'd, 'x> {
    /// Reads a frame or a drawing. `size` is that of the text around it, and
    /// `props` are those of its paragraph.
    pub fn drawing(
        &mut self,
        n: Node<'d, 'x>,
        size: Option<Twips>,
        props: &ParagraphProps,
    ) -> Result<Option<Inline>> {
        if is(n, "draw:a") {
            let inside = n.children().find(Node::is_element);
            return inside.map_or(Ok(None), |n| self.drawing(n, size, props));
        }
        let anchor = get(n, "text:anchor-type").unwrap_or("paragraph");
        let styles = self.styles;
        let look = Look {
            styles,
            chain: styles.chain("graphic", get(n, "draw:style-name")),
            kind: GRAPHIC,
            base: "",
        };
        // A style without a parent marks an object of the drawing layer
        // (`XMLTextFrameContext`).
        let is_drawn = get(n, "draw:style-name")
            .and_then(|name| styles.named("graphic", name))
            .is_some_and(|n| get(n, "style:parent-style-name").is_none_or(str::is_empty));
        let is_frame = is(n, "draw:frame") && !is_drawn;
        let text_box = child(n, "draw:text-box").filter(|_| is_frame);
        let (mut drawing, [x, y]) = match text_box {
            Some(own) => {
                let at = ["svg:x", "svg:y"].map(|name| get(n, name).and_then(length));
                let Some(drawing) = self.text_frame(n, own, &look)? else {
                    return Ok(None);
                };
                (drawing, at.map(Option::unwrap_or_default))
            }
            None => {
                let facts = Facts {
                    sheet: "",
                    slide: None,
                    title: self.title,
                    around: self.around,
                };
                let mut objects = Objects {
                    styles,
                    source: Source {
                        sheets: &[],
                        formats: &[],
                    },
                    sheet: 0,
                    facts,
                    shows: ALL,
                    in_text: true,
                    default_tab: None,
                    adds_spacing: false,
                    back: None,
                    master: "",
                    shapes: HashMap::new(),
                    files: &mut self.files,
                    diagnostics: self.diagnostics,
                };
                let Some(placed) = objects.object(n, 0)? else {
                    return Ok(None);
                };
                let [x, y, ..] = placed.area;
                let mut drawing = placed.drawing();
                if is(n, "draw:frame")
                    && let Some(share) = get(n, "style:rel-width").and_then(percent)
                {
                    let own = f64::from(drawing.width.0.max(1));
                    let new = (f64::from(self.available) * share).max(1.0);
                    drawing.width = Twips(new as i32);
                    if get(n, "style:rel-height") == Some("scale") {
                        let height = f64::from(drawing.height.0) * new / own;
                        drawing.height = Twips(height as i32);
                    }
                }
                let width = drawing.width;
                self.rich_text(n, &mut drawing, width)?;
                (drawing, [x, y].map(crate::object::twips))
            }
        };
        let margin = |side: &str| {
            let own = look.get(&format!("fo:margin-{side}"));
            let own = own.or_else(|| look.get("fo:margin")).and_then(length);
            Twips(own.unwrap_or_default().0.max(0))
        };
        let distance = ["left", "top", "right", "bottom"].map(margin);
        if anchor == "as-char" {
            drawing.overflow = distance;
            let height = drawing.height + distance[1] + distance[3];
            let y = if text_box.is_some() || is(n, "draw:frame") {
                get(n, "svg:y").and_then(length)
            } else {
                Some(y)
            };
            drawing.raise = raise(&look, height, y, size.unwrap_or_default());
            return Ok(Some(Inline::Drawing(Arc::new(drawing))));
        }
        if look.get("style:wrap-contour") == Some("true") {
            drawing.wrap_outline = contour(n, &drawing);
        }
        drawing.placement = Some(self.place(n, &look, &drawing, [x, y], distance, size, props));
        let page = number::<u32>(n, "text:anchor-page-number").filter(|page| *page > 1);
        if anchor == "page"
            && let Some(page) = page
        {
            let drawing = Arc::new(drawing);
            let page = Some(page);
            self.page_objects.push(PageObject { page, drawing });
            return Ok(None);
        }
        Ok(Some(Inline::Drawing(Arc::new(drawing))))
    }

    /// Reads the text of a shape again if it has objects or tables in it, which
    /// other kinds of documents do not have there.
    fn rich_text(&mut self, n: Node<'d, 'x>, drawing: &mut Drawing, width: Twips) -> Result<()> {
        let DrawingContent::Shape(Shape {
            text: Some(text), ..
        }) = &mut drawing.content
        else {
            return Ok(());
        };
        let source = child(n, "draw:text-box").unwrap_or(n);
        let is_rich = |n: Node| {
            let mut all = n.descendants().filter(Node::is_element);
            all.any(|n| is(n, "table:table") || is(n, "draw:frame") || is(n, "text:note"))
        };
        if source.children().any(is_rich) {
            text.blocks = self.inner(source, width, |n| {
                !crate::xml::local(n, "text").is_empty() || is(n, "table:table")
            })?;
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "a place depends on all of them")]
    fn place(
        &self,
        n: Node<'d, 'x>,
        look: &Look<'_, 'd, 'x>,
        drawing: &Drawing,
        [x, y]: [Twips; 2],
        distance: [Twips; 4],
        size: Option<Twips>,
        props: &ParagraphProps,
    ) -> Placement {
        let on_page = get(n, "text:anchor-type") == Some("page");
        let page = &self.page.page;
        let [start, end] = [props.indent_start, props.indent_end].map(Option::unwrap_or_default);
        // The left edge and the width of what the position counts from.
        let usual = if on_page { "page" } else { "paragraph" };
        let (across, from, width) = match look.get("style:horizontal-rel").unwrap_or(usual) {
            "page" => (HorizontalAnchor::Page, 0, page.width.0),
            "page-content" => (HorizontalAnchor::Margin, 0, text_width(&self.page)),
            "page-start-margin" => (HorizontalAnchor::LeftMargin, 0, page.left.0),
            "page-end-margin" => (HorizontalAnchor::RightMargin, 0, page.right.0),
            "paragraph-content" | "paragraph-start-margin" if !on_page => {
                let width = self.available - (start + end).0;
                (HorizontalAnchor::Column, start.0, width)
            }
            _ if on_page => (HorizontalAnchor::Page, 0, page.width.0),
            _ => (HorizontalAnchor::Column, 0, self.available),
        };
        let own = drawing.width.0;
        let left = match look.get("style:horizontal-pos").unwrap_or("from-left") {
            "left" | "inside" => distance[0].0,
            "center" => width.saturating_sub(own) / 2,
            "right" | "outside" => width.saturating_sub(own).saturating_sub(distance[2].0),
            _ => x.0,
        };
        let horizontal = (across, Offset::Fixed(Twips(from.saturating_add(left))));

        let above = match props.space_before {
            Some(ParagraphSpace::Fixed(above)) => above.0,
            _ => 0,
        };
        let line = size.map_or(0, |size| size.0 * 23 / 20);
        let usual = if on_page { "page" } else { "paragraph" };
        let (down, offset) = match look.get("style:vertical-rel").unwrap_or(usual) {
            "page" => (VerticalAnchor::Page, 0),
            "page-content" => (VerticalAnchor::Margin, 0),
            // The space above the paragraph is part of it.
            "paragraph" if !on_page => (VerticalAnchor::Paragraph, -above),
            _ if on_page => (VerticalAnchor::Page, 0),
            _ => (VerticalAnchor::Paragraph, 0),
        };
        let vertical = match look.get("style:vertical-pos").unwrap_or("from-top") {
            "top" => Offset::Fixed(Twips(offset + distance[1].0)),
            "middle" if down != VerticalAnchor::Paragraph => Offset::Center,
            "bottom" if down != VerticalAnchor::Paragraph => Offset::End,
            "below" => Offset::Fixed(Twips(line + distance[1].0)),
            "middle" | "bottom" => Offset::Fixed(Twips::ZERO),
            _ => Offset::Fixed(Twips(offset + y.0)),
        };
        let wrap = match look.get("style:wrap").unwrap_or("parallel") {
            "none" => Wrap::TopAndBottom,
            "left" => Wrap::Square(WrapSide::Left),
            "right" => Wrap::Square(WrapSide::Right),
            "dynamic" | "biggest" => Wrap::Square(WrapSide::Largest),
            "run-through" => Wrap::None,
            _ => Wrap::Square(WrapSide::Both),
        };
        Placement {
            horizontal,
            vertical: (down, vertical),
            relative_width: None,
            relative_height: None,
            wrap,
            distance,
            behind_text: look.get("style:run-through") == Some("background"),
            order: number(n, "draw:z-index").unwrap_or(0),
        }
    }

    /// Reads the blocks inside of an object of a width, those that `counts`.
    fn inner(
        &mut self,
        n: Node<'d, 'x>,
        width: Twips,
        counts: impl Fn(Node) -> bool,
    ) -> Result<Arc<[Block]>> {
        let available = std::mem::replace(&mut self.available, width.0.max(20));
        let inset = std::mem::take(&mut self.inset);
        let waiting = std::mem::take(&mut self.waiting);
        let in_cell = std::mem::replace(&mut self.in_cell, false);
        let mut out = Out::default();
        let all = n.children().filter(|n| n.is_element() && counts(*n));
        self.blocks(all, None, &mut out)?;
        self.available = available;
        self.inset = inset;
        self.waiting = waiting;
        self.in_cell = in_cell;
        Ok(out.blocks.into())
    }

    /// Reads a frame with text.
    fn text_frame(
        &mut self,
        n: Node<'d, 'x>,
        content: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
    ) -> Result<Option<Drawing>> {
        if look.get("style:print-content") == Some("false") {
            return Ok(None);
        }
        let share = |name| get(n, name).and_then(percent);
        let width = match share("style:rel-width") {
            Some(share) => Some(Twips((f64::from(self.available) * share) as i32)),
            None => get(n, "svg:width").and_then(length),
        };
        let width = width.or_else(|| get(content, "fo:min-width").and_then(length));
        let width = Twips(width.map_or(self.available, |width| width.0.max(20)));
        let fixed = get(n, "svg:height").and_then(length);
        let least = get(content, "fo:min-height").and_then(length);
        let height = fixed.or(least).unwrap_or_default();

        let mut borders = [None; 4];
        let mut padding = [Twips::ZERO; 4];
        for own in look.chain.properties(GRAPHIC).rev() {
            sides(own, &mut borders, &mut padding);
        }
        let inset = |i: usize| {
            let border: Option<Border> = borders[i];
            padding[i] + border.map_or(Twips::ZERO, |border| border.width)
        };
        let insets = [inset(3), inset(0), inset(1), inset(2)];
        let room = (width - insets[0] - insets[2]).0.max(20);

        let blocks = self.inner(content, Twips(room), |_| true)?;

        let has_fill = look.get("draw:fill").is_some_and(|fill| fill != "none");
        let fill = match look.get("fo:background-color").and_then(crate::xml::color) {
            Some(color)
                if look.get("draw:fill") == Some("solid")
                    && look.get("draw:fill-color").is_none() =>
            {
                Some(color.into())
            }
            _ if has_fill => look.fill(FILL, &mut self.files, self.diagnostics)?,
            Some(color) if look.get("draw:fill") != Some("none") => Some(color.into()),
            _ => None,
        };
        let mut outlines = Vec::new();
        if fill.is_some() {
            outlines.extend(rectangle().outlines(fill.as_ref(), (None, [None; 2])));
        }
        outlines.extend(edges(&borders, [width, height.max(Twips(1))]));
        let columns = look.chain.properties(GRAPHIC);
        let columns = columns.filter_map(|n| child(n, "style:columns")).next();
        let columns = columns.map(|n| columns_of(n, room).0).unwrap_or_default();
        let direction = match look.get("style:writing-mode") {
            Some("tb-rl" | "tb") => TextDirection::Upright,
            Some("tb-lr") => TextDirection::UprightFromLeft,
            Some("bt-lr") => TextDirection::Up,
            Some("tb-rl90") => TextDirection::Down,
            _ => TextDirection::Horizontal,
        };
        let is_empty =
            |block: &Block| matches!(block, Block::Paragraph(own) if own.runs.is_empty());
        let text = (!blocks.iter().all(is_empty) || fixed.is_none()).then(|| TextBox {
            blocks,
            before: Vec::new(),
            continues: false,
            area: WHOLE,
            insets,
            direction,
            stays_upright: false,
            rotation: 0.0,
            clips: fixed.is_some(),
            align: match look.get("draw:textarea-vertical-align") {
                Some("middle") => CellAlign::Center,
                Some("bottom") => CellAlign::Bottom,
                _ => CellAlign::Top,
            },
            place: None,
            columns: (columns.len() > 1).then(|| (columns.len() as u32, columns[0].gap)),
            fit: match fixed {
                Some(_) => TextFit::Spill,
                None => TextFit::GrowToLines,
            },
            color: None,
            warp: None,
        });
        let shape = Shape {
            outlines,
            text,
            halos: Vec::new(),
        };
        if look
            .get("style:shadow")
            .is_some_and(|shadow| shadow != "none")
        {
            self.dropped("odt.shadow", "the shadow of a frame was dropped");
        }
        let mut drawing = Drawing::new(DrawingContent::Shape(shape), width, height);
        let title = |name| child(n, name)?.text().map(str::to_owned);
        drawing.description = title("svg:desc").or_else(|| title("svg:title"));
        Ok(Some(drawing))
    }
}

/// The outline that text beside an object follows.
fn contour(n: Node, drawing: &Drawing) -> Option<Arc<[[f32; 2]]>> {
    const MAX_POINTS: usize = 1000;
    /// Lines that take the place of a curve.
    const STEPS: u8 = 8;
    let own = child(n, "draw:contour-polygon").and_then(|n| {
        let [left, top, width, height] = crate::geometry::view_box(n)?;
        let numbers = get(n, "draw:points")?.split([' ', ',']);
        let numbers: Vec<f64> = numbers.filter_map(|v| v.parse().ok()).collect();
        let points = numbers.as_chunks::<2>().0.iter();
        let points = points.map(|[x, y]| scaled([x - left, y - top], [width, height]));
        Some(points.collect::<Vec<_>>())
    });
    let points = own.or_else(|| {
        let DrawingContent::Shape(shape) = &drawing.content else {
            return None;
        };
        let mut out: Vec<[f32; 2]> = Vec::new();
        for step in shape.outlines.first()?.path.iter() {
            match *step {
                PathCommand::Move(p) | PathCommand::Line(p) => out.push(p),
                PathCommand::Curve(a, b, c) => {
                    let from = *out.last()?;
                    out.extend((1..=STEPS).map(|i| {
                        let t = f32::from(i) / f32::from(STEPS);
                        let s = 1.0 - t;
                        std::array::from_fn(|k| {
                            s * s * s * from[k]
                                + 3.0 * s * t * (s * a[k] + t * b[k])
                                + t * t * t * c[k]
                        })
                    }));
                }
                PathCommand::Close => {}
            }
        }
        Some(out)
    })?;
    (3..=MAX_POINTS)
        .contains(&points.len())
        .then(|| points.into())
}

/// Height of an object in the text above the baseline
/// (`SwAsCharAnchoredObjectPosition::GetRelPosToBase`). `y` is the position of
/// its upper edge below the baseline, and `size` that of the text.
fn raise(look: &Look, height: Twips, y: Option<Twips>, size: Twips) -> Twips {
    // About those of the usual fonts.
    let (ascent, descent) = (size.0 * 9 / 10, size.0 * 2 / 10);
    let height = height.0;
    let is_line = matches!(
        look.get("style:vertical-rel"),
        Some("line" | "char" | "text")
    );
    Twips(match look.get("style:vertical-pos") {
        Some("from-top") => y.map_or(0, |y| y.0.saturating_neg().saturating_sub(height)),
        // Without a style, zero is no position.
        None => y
            .filter(|y| y.0 < 0)
            .map_or(0, |y| y.0.saturating_neg().saturating_sub(height)),
        Some("top") if is_line => ascent - height,
        Some("middle") if is_line => (ascent - descent - height) / 2,
        Some("bottom") if is_line => -descent,
        Some("middle") => -height / 2,
        Some("bottom" | "below") => -height,
        Some(_) => 0,
    })
}

/// The lines around a frame: top, right, bottom and left.
fn edges(borders: &[Option<Border>; 4], size: [Twips; 2]) -> Vec<ShapeOutline> {
    let stroke = |border: Border| Stroke::solid(border.color, border.width.0.max(1) as f32);
    let half = |i: usize, size: Twips| {
        let width = borders[i].map_or(0, |border| border.width.0);
        width as f32 / 2.0 / size.0 as f32
    };
    let [width, height] = size;
    let (left, right) = (half(3, width), 1.0 - half(1, width));
    let (top, bottom) = (half(0, height), 1.0 - half(2, height));
    let outline = |path: Vec<PathCommand>, border| ShapeOutline {
        path,
        fill: None,
        stroke: Some(stroke(border)),
        ends: [None; 2],
    };
    let corners = [[left, top], [right, top], [right, bottom], [left, bottom]];
    if let [Some(first), ..] = borders
        && borders.iter().all(|border| *border == Some(*first))
    {
        let mut path: Vec<_> = corners.map(PathCommand::Line).into();
        path[0] = PathCommand::Move(corners[0]);
        path.push(PathCommand::Close);
        return vec![outline(path, *first)];
    }
    let lines = (0..4).filter_map(|i| {
        let border = borders[i]?;
        let ends = [corners[i], corners[(i + 1) % 4]];
        let path = vec![PathCommand::Move(ends[0]), PathCommand::Line(ends[1])];
        Some(outline(path, border))
    });
    lines.collect()
}
