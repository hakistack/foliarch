//! Reader for the pictures, shapes and charts on a sheet.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::drawing::{
    Drawing, DrawingContent, GroupItem, PathCommand, Shape, ShapeOutline, Stroke, TextBox, TextFit,
    Warp,
};
use foliarch_core::geometry::{
    Geometry, GeometryPath, WHOLE, arc, contours, preset, rectangle, scaled,
};
use foliarch_core::sheet::{
    Anchored, CellPoint, ColumnWidth, MAX_COLUMNS, MAX_ROWS, ObjectPlace, Sheet,
};
use foliarch_core::word::{Alignment, Block, CellAlign, Inline, Rgb, RunProps, TextDirection};
use foliarch_core::{DiagnosticKind, Diagnostics, Error, Result, Twips};
use foliarch_package::{normalize, parse_xml};
use roxmltree::Node;

use crate::chart;
use crate::connector::{Edge, away, curve, route};
use crate::control;
use crate::formula;
use crate::geometry::{plain, read, way};
use crate::graphic::{Files, GRAPHIC, Look};
use crate::marker::with_marks;
use crate::math;
use crate::measure::measure;
use crate::page::Shows;
use crate::shape_text::ShapeText;
use crate::source::Source;
use crate::style::{Chain, Styles, degrees};
use crate::text::Facts;
use crate::xml::{child, children, get, is, is_true, local, number, points};

/// Deepest nesting of groups.
const MAX_DEPTH: usize = 32;
/// Most cells that are counted to find where an object starts.
const MAX_STEPS: usize = 10_000;
/// Interior of shapes for which the document gives none.
pub(crate) const FILL: Rgb = Rgb(0x72, 0x9F, 0xCF);
/// Space between the edges of a shape and its text: left, top, right, bottom.
const PADDING: [Twips; 4] = [Twips(142), Twips(71), Twips(142), Twips(71)];
/// Most columns of text in a shape.
const MAX_TEXT_COLUMNS: u32 = 16;
/// Twips in a point, and in 1/100 mm.
const POINT: f64 = 20.0;
const HUNDREDTH: f64 = 1440.0 / 2540.0;

/// Space around the text of a frame in documents without a style for frames.
const FRAME_PADDING: Twips = Twips(85);

/// Reads the drawings of a sheet.
pub(crate) struct Objects<'a, 'f, 'd, 'x> {
    pub styles: &'a Styles<'d, 'x>,
    pub source: Source<'a>,
    /// Index of the sheet.
    pub sheet: usize,
    pub facts: Facts<'a>,
    pub shows: Shows,
    /// Whether they are in a text document, where shapes have no common styles
    /// and no usual space around their text.
    pub in_text: bool,
    /// Distance between the usual tab stops, if the document sets one.
    pub default_tab: Option<Twips>,
    /// Whether space between paragraphs adds up.
    pub adds_spacing: bool,
    /// Colour of the page behind the objects.
    pub back: Option<Rgb>,
    /// Name of the master page of a slide.
    pub master: &'a str,
    /// Shapes by the names that connectors use, if some store no way.
    pub shapes: HashMap<&'d str, Node<'d, 'x>>,
    pub files: &'a mut Files<'f>,
    pub diagnostics: &'a mut Diagnostics,
}

/// An object with its place. Lengths are in twips and count from the cell or
/// the sheet that it belongs to.
pub(crate) struct Placed {
    /// Left, top, width and height without the rotation.
    pub area: [f64; 4],
    /// Degrees, clockwise around the middle.
    rotation: f64,
    content: DrawingContent,
    description: Option<String>,
}

impl Placed {
    pub fn drawing(self) -> Drawing {
        let [_, _, width, height] = self.area.map(twips);
        let mut out = Drawing::new(self.content, width, height);
        out.rotation = self.rotation as f32;
        out.description = self.description;
        out
    }

    /// The area whose width and height a turned object has at least about.
    pub fn outer(&self) -> [f64; 4] {
        let [x, y, width, height] = self.area;
        match (45.0..135.0).contains(&self.rotation.rem_euclid(180.0)) {
            true => {
                let shift = (width - height) / 2.0;
                [x + shift, y - shift, height, width]
            }
            false => self.area,
        }
    }
}

pub(crate) fn twips(value: f64) -> Twips {
    Twips(value.round().clamp(-1e8, 1e8) as i32)
}

/// Maps a point: `x' = a x + c y + e` and `y' = b x + d y + f`.
type Matrix = [f64; 6];

fn apply([a, b, c, d, e, f]: Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    [a * x + c * y + e, b * x + d * y + f]
}

impl<'a, 'd: 'a, 'x: 'd> Objects<'a, '_, 'd, 'x> {
    /// Reads all drawings, each with the cell that it belongs to, if any.
    pub fn read(&mut self, drawings: &[(Option<[u32; 2]>, Node<'d, 'x>)]) -> Result<Vec<Anchored>> {
        let mut out = Vec::new();
        let source = self.source;
        let sheet = &source.sheets[self.sheet];
        for (cell, n) in drawings {
            let mut n = *n;
            // Links around a shape.
            if local(n, "draw") == "a" {
                match n.children().find(Node::is_element) {
                    Some(inside) => n = inside,
                    None => continue,
                }
            }
            let Some(placed) = self.object(n, 0)? else {
                continue;
            };
            let end = get(n, "table:end-cell-address").and_then(formula::area);
            let outer = placed.outer();
            let [x, y, width, height] = outer.map(twips);
            // The coordinates of these are right even if their last cell is not
            // (`ScDrawLayer::InitializeCellAnchoredObj`).
            let is_line = matches!(local(n, "draw"), "line" | "connector" | "measure");
            let stays = is_line || get(n, "draw:transform").is_some();
            let mut drawing = placed.drawing();
            let place = match cell {
                None => {
                    if !matches!(drawing.content, DrawingContent::Group(_)) {
                        [drawing.width, drawing.height] = [width, height];
                    }
                    ObjectPlace::Fixed(x, y)
                }
                Some([row, column]) => {
                    let from = CellPoint {
                        row: *row,
                        column: *column,
                        x,
                        y,
                    };
                    let from = settled(from, sheet);
                    match end.filter(|_| !stays) {
                        Some((_, end)) => {
                            let side = |name| {
                                let side = get(n, name).and_then(points);
                                twips(side.unwrap_or(0.0) * POINT)
                            };
                            let to = CellPoint {
                                row: end.top,
                                column: end.left,
                                x: side("table:end-x"),
                                y: side("table:end-y"),
                            };
                            ObjectPlace::Between(from, settled(to, sheet))
                        }
                        None => ObjectPlace::At(from, [width, height]),
                    }
                }
            };
            let order: i64 = number(n, "draw:z-index").unwrap_or(0);
            let object = Anchored {
                place,
                drawing: Arc::new(drawing),
                is_behind: is_true(get(n, "table:table-background")),
            };
            out.push((order, object));
        }
        out.sort_by_key(|(order, _)| *order);
        Ok(out.into_iter().map(|(_, object)| object).collect())
    }

    pub fn dropped(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Unsupported, code, message);
    }

    fn approximated(&mut self, code: &'static str, message: &str) {
        self.diagnostics
            .report(DiagnosticKind::Approximated, code, message);
    }

    fn look(&self, n: Node<'d, 'x>) -> Look<'a, 'd, 'x> {
        let name = get(n, "draw:style-name");
        let mut chain = self.styles.chain("graphic", name);
        let own = chain.without_default().styles;
        let has_parent = |n: &Node| get(*n, "style:parent-style-name").is_some();
        if !self.master.is_empty() && !own.last().is_some_and(|n| own.len() > 1 || has_parent(n)) {
            // `SdDrawDocument::CreateLayoutTemplates`: objects on slides that
            // name no style have this one.
            let usual = self.styles.chain("graphic", Some("standard"));
            chain = Chain::of([own, usual.styles].concat());
        }
        if let Some(name) = get(n, "presentation:style-name") {
            let named = |name: &str| {
                let own = self.styles.named("presentation", name)?;
                get(own, "style:name")
            };
            let name = named(name).or_else(|| {
                let kind = match get(n, "presentation:class")? {
                    "outline" => "outline1",
                    class => class,
                };
                named(&format!("{}-{kind}", self.master))
            });
            // Placeholders share the usual properties of other shapes.
            let usual = self.styles.chain("graphic", None);
            chain = self.styles.chain("presentation", name);
            chain.styles.extend(usual.styles);
        }
        if self.in_text && !is(n, "draw:frame") {
            let is_own = |n: &Node| get(*n, "style:parent-style-name").is_some();
            if chain.styles.first().is_some_and(is_own) {
                let own = chain.styles[0];
                let usual = chain.styles.last().copied();
                let usual = usual.filter(|n| is(*n, "style:default-style"));
                chain = Chain::of([own].into_iter().chain(usual).collect());
            }
        }
        Look {
            styles: self.styles,
            chain,
            kind: GRAPHIC,
            base: "",
        }
    }

    /// Reads one drawing; `None` if it does not show.
    pub fn object(&mut self, n: Node<'d, 'x>, depth: usize) -> Result<Option<Placed>> {
        let look = self.look(n);
        if is_true(get(n, "presentation:placeholder")) {
            return Ok(None);
        }
        let is_printed = look.get("style:print-content") != Some("false")
            && !matches!(get(n, "draw:display"), Some("none" | "screen"))
            && !get(n, "draw:layer").is_some_and(|own| self.styles.hidden_layers.contains(own));
        if !is_printed {
            return Ok(None);
        }
        let is_comment = is(n, "office:annotation");
        let kind = if is_comment {
            "caption"
        } else {
            local(n, "draw")
        };
        let size = |name| get(n, name).and_then(points).map(|v| v * POINT);
        let side = |name| size(name).unwrap_or(0.0);
        let own = [
            side("svg:x"),
            side("svg:y"),
            side("svg:width").max(0.0),
            side("svg:height").max(0.0),
        ];
        let ends = [
            side("svg:x1"),
            side("svg:y1"),
            side("svg:x2"),
            side("svg:y2"),
        ];
        let has_ends = size("svg:x1").is_some();
        let mut area = own;
        let content = match kind {
            "g" => return self.group(n, depth),
            "frame" => match self.frame(n, &look, own)? {
                Some(content) => content,
                // It still counts for the area that is printed.
                None if self.shows.pictures && own[2] > 0.0 && own[3] > 0.0 => {
                    DrawingContent::Shape(Shape::default())
                }
                None => return Ok(None),
            },
            "control" => {
                let definition = control::definition(n);
                let is_printed =
                    definition.is_none_or(|n| get(n, "form:printable") != Some("false"));
                if !(self.shows.drawings && is_printed) {
                    return Ok(None);
                }
                let shape = definition.and_then(|definition| {
                    control::draw(n, definition, &look, self.styles, [own[2], own[3]])
                });
                let Some(shape) = shape else {
                    self.dropped("odf.control", "a form control was dropped");
                    return Ok(None);
                };
                DrawingContent::Shape(shape)
            }
            _ if !self.shows.drawings => return Ok(None),
            "measure" => return Ok(Some(self.measure(n, &look, ends))),
            "line" if has_text(n) => return Ok(Some(self.labelled_line(n, &look, ends))),
            "line" | "connector" => {
                let (lines, whole) = self.line(n, &look, kind, ends);
                area = whole;
                let text = self.text(n, &look, WHOLE);
                DrawingContent::Shape(Shape {
                    outlines: lines,
                    text,
                    halos: look.halos(),
                })
            }
            _ => match self.shape(n, &look, kind, &mut area)? {
                Some(mut shape) => {
                    if is_comment {
                        // Their style hides it (`ScNoteUtil::CreateNoteFromObjectData`).
                        shape.halos = look.shadow().into_iter().collect();
                    }
                    DrawingContent::Shape(shape)
                }
                None => {
                    let message = format!("a drawing of the type {kind} was dropped");
                    self.dropped("odf.drawing", message);
                    return Ok(None);
                }
            },
        };
        let text = |name| {
            let text = child(n, name)?.text()?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let mut out = Placed {
            area,
            rotation: 0.0,
            content,
            description: text("svg:desc").or_else(|| text("svg:title")),
        };
        if let Some(matrix) = get(n, "draw:transform").and_then(matrix)
            && !has_ends
        {
            self.transform(&mut out, matrix);
            // `SdrObjCustomShape` counts the angle of a mirrored shape the
            // other way round.
            let geometry = child(n, "draw:enhanced-geometry");
            let is_mirrored = |name| geometry.is_some_and(|n| is_true(get(n, name)));
            if is_mirrored("draw:mirror-horizontal") != is_mirrored("draw:mirror-vertical") {
                out.rotation = -out.rotation;
            }
        }
        Ok(Some(out))
    }

    /// Turns and moves an object. What leans gets another outline, as drawings
    /// themselves can only be turned.
    fn transform(&mut self, placed: &mut Placed, matrix: Matrix) {
        let [x, y, width, height] = placed.area;
        let [a, b, c, d, ..] = matrix;
        let across = a.hypot(b);
        let down = c.hypot(d);
        if across < 1e-6 || down < 1e-6 {
            return;
        }
        let leans = ((a * c + b * d) / (across * down)).abs() > 1e-3 || a * d - b * c < 0.0;
        if !leans {
            let middle = apply(matrix, [x + width / 2.0, y + height / 2.0]);
            let (width, height) = (width * across, height * down);
            placed.rotation = b.atan2(a).to_degrees();
            placed.area = [
                middle[0] - width / 2.0,
                middle[1] - height / 2.0,
                width,
                height,
            ];
            return;
        }
        let corners = [
            [x, y],
            [x + width, y],
            [x, y + height],
            [x + width, y + height],
        ];
        let corners = corners.map(|corner| apply(matrix, corner));
        let edge = |axis: usize, end: fn(f64, f64) -> f64| {
            corners
                .iter()
                .map(|corner| corner[axis])
                .reduce(end)
                .unwrap_or(0.0)
        };
        let [left, top] = [edge(0, f64::min), edge(1, f64::min)];
        let size = [edge(0, f64::max) - left, edge(1, f64::max) - top].map(|v| v.max(1.0));
        placed.area = [left, top, size[0], size[1]];
        match &mut placed.content {
            DrawingContent::Shape(shape) => {
                let place = |[u, v]: [f32; 2]| {
                    let at = [x + width * f64::from(u), y + height * f64::from(v)];
                    let [x, y] = apply(matrix, at);
                    scaled([x - left, y - top], size)
                };
                for step in shape.outlines.iter_mut().flat_map(|own| &mut own.path) {
                    *step = mapped(*step, place);
                }
                if shape.text.is_some() {
                    let message = "the text of a shape that leans stands upright";
                    self.approximated("odf.lean", message);
                }
            }
            _ => self.approximated("odf.lean", "a picture that leans stands upright"),
        }
    }

    fn group(&mut self, n: Node<'d, 'x>, depth: usize) -> Result<Option<Placed>> {
        if depth >= MAX_DEPTH {
            self.dropped(
                "odf.drawing",
                "groups inside of too many groups were dropped",
            );
            return Ok(None);
        }
        let mut all = Vec::new();
        for n in n.children() {
            let link = is(n, "draw:a").then(|| n.children().find(Node::is_element));
            let n = link.flatten().unwrap_or(n);
            if n.tag_name().name() == "scene" {
                self.dropped("odf.scene", "a scene with solid bodies was dropped");
            } else if !matches!(local(n, "draw"), "" | "glue-point") {
                all.extend(self.object(n, depth + 1)?);
            }
        }
        let edges = all.iter().map(|placed| {
            let [x, y, width, height] = placed.outer();
            [x, y, x + width, y + height]
        });
        let whole = edges.reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        });
        let Some([left, top, right, bottom]) = whole else {
            return Ok(None);
        };
        let items = all.into_iter().map(|placed| GroupItem {
            x: twips(placed.area[0] - left),
            y: twips(placed.area[1] - top),
            drawing: placed.drawing(),
        });
        Ok(Some(Placed {
            content: DrawingContent::Group(items.collect()),
            area: [left, top, right - left, bottom - top],
            rotation: 0.0,
            description: None,
        }))
    }

    /// What a frame contains: a text, a chart or a picture.
    fn frame(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        area: [f64; 4],
    ) -> Result<Option<DrawingContent>> {
        if let Some(own) = child(n, "draw:text-box") {
            if !self.shows.drawings {
                return Ok(None);
            }
            let line = look.stroke(true);
            let fill = look.fill(FILL, self.files, self.diagnostics)?;
            return Ok(Some(DrawingContent::Shape(Shape {
                outlines: rectangle().outlines(fill.as_ref(), (line, [None; 2])),
                text: self.text(own, look, WHOLE),
                halos: look.halos(),
            })));
        }
        if let Some(own) = child(n, "table:table") {
            let table = self.table(own, area)?;
            return Ok(Some(DrawingContent::Table(table.into())));
        }
        let Some(content) = self.object_or_picture(n, look, area)? else {
            return Ok(None);
        };
        // Pictures can have a text in front of them.
        let text = child(n, "draw:image").and_then(|n| self.text(n, look, WHOLE));
        let text = text.map(|text| {
            DrawingContent::Shape(Shape {
                text: Some(text),
                ..Default::default()
            })
        });
        // They have neither a fill nor a line unless their own style says so
        // (`OleProperties` in LibreOffice).
        let look = &Look {
            chain: Chain::of(look.chain.styles.iter().take(1).copied().collect()),
            ..*look
        };
        let shows = |name| look.get(name).is_some_and(|value| value != "none");
        if self.in_text || !shows("draw:fill") && !shows("draw:stroke") {
            return Ok(Some(layers([None, Some(content), text], area)));
        }
        // The area behind it.
        let fill = match shows("draw:fill") {
            true => look.fill(FILL, self.files, self.diagnostics)?,
            false => None,
        };
        let line = look.stroke(false);
        let back = DrawingContent::Shape(Shape {
            outlines: rectangle().outlines(fill.as_ref(), (line, [None; 2])),
            text: None,
            halos: Vec::new(),
        });
        Ok(Some(layers([Some(back), Some(content), text], area)))
    }

    fn object_or_picture(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        area: [f64; 4],
    ) -> Result<Option<DrawingContent>> {
        let object = child(n, "draw:object");
        if let Some(object) = object
            && let Some(content) = self.chart(object)?
        {
            return Ok(self.shows.charts.then_some(content));
        }
        if let Some(object) = object
            && self.shows.pictures
            && let Some(content) = self.formula(object)?
        {
            return Ok(Some(content));
        }
        if !self.shows.pictures {
            return Ok(None);
        }
        let clip = look.get("fo:clip").and_then(clip);
        // Several files can show the same thing, of which the first one that can
        // be read counts.
        let mut missing = Diagnostics::default();
        for image in children(Some(n), "draw:image") {
            let mut found = Diagnostics::default();
            let picture = self.files.picture(image, "", clip, &mut found)?;
            let Some(mut picture) = picture else {
                missing.extend(found);
                continue;
            };
            self.diagnostics.extend(found);
            if let DrawingContent::Picture(picture) = &mut picture {
                let mirror = look.get("style:mirror").unwrap_or("none");
                picture.mirror = [mirror.contains("horizontal"), mirror.contains("vertical")];
            }
            let is_plain =
                |name, usual: &[&str]| look.get(name).is_none_or(|value| usual.contains(&value));
            if !(is_plain("draw:color-mode", &["standard"])
                && is_plain("draw:image-opacity", &["100%"])
                && is_plain("draw:luminance", &["0%"])
                && is_plain("draw:contrast", &["0%"])
                && is_plain("draw:gamma", &["100%", "1"]))
            {
                let message = "a picture is shown without its changes of colours";
                self.approximated("odf.picture-colors", message);
            }
            return Ok(Some(picture));
        }
        self.diagnostics.extend(missing);
        let has_image = child(n, "draw:image").is_some();
        if !has_image && area[2] > 0.0 {
            let inside = n.children().find(|n| !local(*n, "draw").is_empty());
            let kind = inside.map_or("frame", |n| local(n, "draw"));
            let message = format!("an embedded object of the type {kind} was dropped");
            self.dropped("odf.object", message);
        }
        Ok(None)
    }

    /// The chart that `draw:object` contains or refers to; `None` for other
    /// objects.
    fn chart(&mut self, n: Node) -> Result<Option<DrawingContent>> {
        let context = |objects: &mut Self, base: &str, own: &dyn Fn(chart::Context) -> Found| {
            own(chart::Context {
                base,
                source: objects.source,
                sheet: objects.sheet,
                files: objects.files,
                diagnostics: objects.diagnostics,
            })
        };
        let found = if let Some(root) = child(n, "office:document") {
            context(self, "", &|context| chart::read(root, None, context))
        } else {
            let href = get(n, "xlink:href").unwrap_or_default();
            if href.is_empty() || href.contains(':') {
                return Ok(None);
            }
            let base = normalize(href);
            let Some(package) = &mut self.files.package else {
                return Ok(None);
            };
            let part = format!("{base}/content.xml");
            let styles_part = format!("{base}/styles.xml");
            let content = package.read_xml(&part);
            let styles = package.read_xml(&styles_part);
            let limits = self.files.limits;
            (|| {
                let (Some(content), styles) = (content?, styles?) else {
                    return Ok(None);
                };
                let content = parse_xml(&part, &content, limits)?;
                let styles = match &styles {
                    Some(styles) => Some(parse_xml(&styles_part, styles, limits)?),
                    None => None,
                };
                let styles = styles.as_ref().map(|doc| doc.root_element());
                context(self, &base, &|context| {
                    chart::read(content.root_element(), styles, context)
                })
            })()
        };
        match found {
            Ok(chart) => Ok(chart.map(|chart| DrawingContent::Chart(chart.into()))),
            Err(error @ Error::LimitExceeded { .. }) => Err(error),
            Err(error) => {
                let message = format!("an embedded object was left out: {error}");
                let kind = DiagnosticKind::Malformed;
                self.diagnostics.report(kind, "odf.damaged-part", message);
                Ok(None)
            }
        }
    }

    /// The formula that `draw:object` contains or refers to.
    fn formula(&mut self, n: Node) -> Result<Option<DrawingContent>> {
        /// Size of the letters where the formula gives none, in points.
        const USUAL: f32 = 12.0;
        if let Some(math) = math::find(n) {
            let size = Twips::from_points(USUAL);
            return Ok(Some(math::draw(math, size)));
        }
        let href = get(n, "xlink:href").unwrap_or_default();
        let Some(package) = &mut self.files.package else {
            return Ok(None);
        };
        if href.is_empty() || href.contains(':') {
            return Ok(None);
        }
        let base = normalize(href);
        let part = format!("{base}/content.xml");
        // The chart reader has reported it if it is damaged.
        let Ok(Some(content)) = package.read_xml(&part) else {
            return Ok(None);
        };
        let Ok(content) = parse_xml(&part, &content, self.files.limits) else {
            return Ok(None);
        };
        let Some(math) = math::find(content.root_element()) else {
            return Ok(None);
        };
        let part = format!("{base}/settings.xml");
        let settings = package.read_xml(&part).ok().flatten();
        let settings = settings.as_deref().unwrap_or_default();
        let settings = parse_xml(&part, settings, self.files.limits).ok();
        let size = settings.and_then(|doc| {
            let mut all = doc.descendants();
            let own = all.find(|n| {
                n.attributes()
                    .any(|a| a.name() == "name" && a.value() == "BaseFontHeight")
            })?;
            own.text()?.trim().parse::<f32>().ok()
        });
        let size = size.filter(|size| (1.0..=500.0).contains(size));
        let size = Twips::from_points(size.unwrap_or(USUAL));
        Ok(Some(math::draw(math, size)))
    }

    // Shapes

    /// A line with its area.
    fn line(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        kind: &str,
        [x1, y1, x2, y2]: [f64; 4],
    ) -> (Vec<ShapeOutline>, [f64; 4]) {
        let stroke = look.stroke(true);
        let is_straight = kind == "line" || get(n, "draw:type") == Some("line");
        // Connectors store their way.
        let steps = match way(n).filter(|_| !is_straight) {
            Some(steps) => {
                let start = match steps.first() {
                    Some(PathCommand::Move(at)) => *at,
                    _ => [0.0; 2],
                };
                let place = |[x, y]: [f32; 2]| {
                    [
                        (x1 + f64::from(x - start[0]) * HUNDREDTH) as f32,
                        (y1 + f64::from(y - start[1]) * HUNDREDTH) as f32,
                    ]
                };
                steps.iter().map(|step| mapped(*step, place)).collect()
            }
            None => self.way(n, [[x1, y1], [x2, y2]], is_straight),
        };
        let points = steps.iter().flat_map(|step| match *step {
            PathCommand::Move(at) | PathCommand::Line(at) => vec![at],
            PathCommand::Curve(a, b, at) => vec![a, b, at],
            PathCommand::Close => Vec::new(),
        });
        let points: Vec<_> = points.collect();
        let edge = |axis: usize, end: fn(f32, f32) -> f32| {
            let all = points.iter().map(|at| at[axis]);
            f64::from(all.reduce(end).unwrap_or(0.0))
        };
        let [left, top] = [edge(0, f32::min), edge(1, f32::min)];
        let size = [edge(0, f32::max) - left, edge(1, f32::max) - top].map(|side| side.max(1.0));
        let place = |[x, y]: [f32; 2]| scaled([f64::from(x) - left, f64::from(y) - top], size);
        let line = ShapeOutline {
            path: steps.iter().map(|step| mapped(*step, place)).collect(),
            fill: None,
            stroke,
            ends: [None; 2],
        };
        let outlines = with_marks(line, &look.marks(), size);
        (outlines, [left, top, size[0], size[1]])
    }

    /// The way of a line or connector that stores none.
    fn way(
        &self,
        n: Node<'d, 'x>,
        [from, to]: [[f64; 2]; 2],
        is_straight: bool,
    ) -> Vec<PathCommand> {
        let end = |shape, glue| {
            let shape = get(n, shape).and_then(|name| self.shapes.get(name));
            let edge = number(n, glue).and_then(Edge::of_glue_point);
            (shape.and_then(|n| outer_area(*n)), edge)
        };
        let ends = [
            end("draw:start-shape", "draw:start-glue-point"),
            end("draw:end-shape", "draw:end-glue-point"),
        ];
        let middle = |area: Option<[f64; 4]>, usual: [f64; 2]| match area {
            Some([x, y, width, height]) => [x + width / 2.0, y + height / 2.0],
            None => usual,
        };
        let [first, last] = [middle(ends[0].0, from), middle(ends[1].0, to)];
        let place = |(area, edge): (Option<[f64; 4]>, Option<Edge>), at, own, other| {
            let edge = edge.unwrap_or(Edge::towards(own, other));
            (area.map_or(at, |area| edge.middle(area)), edge)
        };
        let from = place(ends[0], from, first, last);
        let to = place(ends[1], to, last, first);
        let point = |[x, y]: [f64; 2]| [x as f32, y as f32];
        let start = PathCommand::Move(point(from.0));
        let kind = get(n, "draw:type").filter(|_| !is_straight);
        let corners = match kind {
            _ if is_straight => vec![from.0, to.0],
            Some("lines") => vec![from.0, away(from), away(to), to.0],
            _ => route(from, to),
        };
        if kind == Some("curve") {
            return curve(&corners);
        }
        let lines = corners[1..].iter().map(|at| PathCommand::Line(point(*at)));
        std::iter::once(start).chain(lines).collect()
    }

    /// A line whose text turns with it.
    fn labelled_line(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        [x1, y1, x2, y2]: [f64; 4],
    ) -> Placed {
        let stroke = look.stroke(true);
        let length = (x2 - x1).hypot(y2 - y1);
        let line = [[0.0, 0.5], [1.0, 0.5]];
        Placed {
            area: [
                (x1 + x2 - length) / 2.0,
                f64::midpoint(y1, y2) - 0.5,
                length,
                1.0,
            ],
            rotation: (y2 - y1).atan2(x2 - x1).to_degrees(),
            content: DrawingContent::Shape(Shape {
                outlines: with_marks(line_outline(line, stroke), &look.marks(), [length, 1.0]),
                text: self.text(n, look, WHOLE),
                halos: look.halos(),
            }),
            description: None,
        }
    }

    /// A dimension line with the lines to the points that it measures.
    fn measure(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        [x1, y1, x2, y2]: [f64; 4],
    ) -> Placed {
        let stroke = look.stroke(true);
        let marks = look.marks();
        let mut text = self.text(n, look, WHOLE);
        let width = stroke.map_or(0.0, |stroke| f64::from(stroke.width));
        let mark_sizes = [0, 1].map(|i| {
            marks[i]
                .as_ref()
                .map_or([0.0; 2], |own| [own.width, own.length])
        });
        let length = (x2 - x1).hypot(y2 - y1);
        let angle = (y2 - y1).atan2(x2 - x1);
        let own = measure(
            look,
            length,
            angle.to_degrees(),
            width,
            mark_sizes,
            text.as_ref(),
        );
        if own.is_rough {
            let message = "the lines of a dimension leave about the room that its text needs";
            self.approximated("odf.measure", message);
        }
        let edge = |axis: usize, end: fn(f64, f64) -> f64| {
            let all = own.parts.iter().flat_map(|(line, _)| line);
            all.map(|at| at[axis]).reduce(end).unwrap_or(0.0)
        };
        let [left, top] = [edge(0, f64::min), edge(1, f64::min)];
        let size = [edge(0, f64::max) - left, edge(1, f64::max) - top].map(|side| side.max(1.0));
        let outlines = own.parts.iter().flat_map(|(line, has_marks)| {
            let line = line.map(|[x, y]| scaled([x - left, y - top], size));
            let marks = [0, 1].map(|i| marks[i].clone().filter(|_| has_marks[i]));
            with_marks(line_outline(line, stroke), &marks, size)
        });
        let outlines = outlines.collect();
        if let Some(text) = &mut text {
            own.place(text, [left, top], size);
        }
        // Drawings turn around their middle.
        let (sin, cos) = angle.sin_cos();
        let middle = [left + size[0] / 2.0, top + size[1] / 2.0];
        let middle = apply([cos, sin, -sin, cos, x1, y1], middle);
        Placed {
            area: [
                middle[0] - size[0] / 2.0,
                middle[1] - size[1] / 2.0,
                size[0],
                size[1],
            ],
            rotation: angle.to_degrees(),
            content: DrawingContent::Shape(Shape {
                outlines,
                text,
                halos: look.halos(),
            }),
            description: None,
        }
    }

    /// A shape with an interior; `None` if its type is not known.
    fn shape(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        kind: &str,
        area: &mut [f64; 4],
    ) -> Result<Option<Shape>> {
        let size = [area[2], area[3]];
        let whole = size.map(|side| twips(side).0);
        let mut callout = None;
        let geometry = match kind {
            "custom-shape" => {
                let Some(own) = child(n, "draw:enhanced-geometry") else {
                    return Ok(None);
                };
                if is_true(get(own, "draw:extrusion")) {
                    self.approximated("odf.extrusion", "a solid shape is drawn flat");
                }
                let geometry = read(own, size.map(|side| (side / HUNDREDTH).max(1.0)));
                let Some(geometry) = geometry else {
                    return Ok(None);
                };
                if is_true(get(own, "draw:text-path")) && has_text(n) {
                    return self.bent_text(n, look, own, geometry).map(Some);
                }
                geometry
            }
            "rect" | "caption" => {
                let radius = get(n, "draw:corner-radius").or_else(|| get(n, "svg:rx"));
                let radius = radius.and_then(points).unwrap_or(0.0) * POINT;
                let short = size[0].min(size[1]);
                if kind == "caption" {
                    let side = |name| Some(get(n, name).and_then(points)? * POINT);
                    let point = side("draw:caption-point-x").zip(side("draw:caption-point-y"));
                    callout = point.filter(|_| size[0] > 0.0 && size[1] > 0.0);
                }
                match radius > 0.0 && short > 0.0 {
                    true => {
                        let share = format!("val {}", (radius / short * 1e5).min(5e4) as i64);
                        preset("roundRect", whole, vec![("adj", &share)]).unwrap_or_else(rectangle)
                    }
                    false => rectangle(),
                }
            }
            "ellipse" | "circle" => {
                if kind == "circle"
                    && size[0] <= 0.0
                    && let Some(radius) = get(n, "svg:r").and_then(points)
                {
                    area[2] = 2.0 * radius * POINT;
                    area[3] = area[2];
                }
                ellipse(n)
            }
            "polygon" | "polyline" | "path" => {
                let Some(geometry) = plain(n, kind == "polygon") else {
                    return Ok(None);
                };
                geometry
            }
            "regular-polygon" => {
                let count = number(n, "draw:corners").unwrap_or(5_usize).clamp(3, 1000);
                polygon(count)
            }
            _ => return Ok(None),
        };
        let inside = geometry.text;
        let stroke = look.stroke(true);
        let marks = look.marks();
        let mut fill = look.fill(FILL, self.files, self.diagnostics)?;
        if let Some(fill) = &mut fill {
            fill.even_odd = true;
        }
        let mut outlines = geometry.outlines(fill.as_ref(), (stroke, [None; 2]));
        if callout.is_none() {
            let parts = outlines.into_iter();
            outlines = parts
                .flat_map(|part| with_marks(part, &marks, size))
                .collect();
        }
        if let Some((x, y)) = callout {
            // From the point to the nearest edge.
            let near = [x.clamp(0.0, size[0]), y.clamp(0.0, size[1])];
            let place = |x: f64, y: f64| scaled([x, y], size);
            let line = [place(x, y), place(near[0], near[1])];
            outlines.extend(with_marks(line_outline(line, stroke), &marks, size));
        }
        let mut text = self.text(n, look, inside);
        if let (Some(text), Some(own)) = (&mut text, child(n, "draw:enhanced-geometry")) {
            // Positive angles turn counterclockwise, and what is upside down
            // has its text like that, too.
            let angle = degrees(own, "draw:text-rotate-angle").unwrap_or(0.0);
            let half = is_true(get(own, "draw:mirror-vertical"));
            text.rotation = (if half { 180.0 } else { 0.0 } - angle).rem_euclid(360.0) as f32;
        }
        Ok(Some(Shape {
            outlines,
            text,
            halos: look.halos(),
        }))
    }

    /// Text whose letters have the outlines of a shape as their upper and lower
    /// edges, or stand on them.
    fn bent_text(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        own: Node,
        geometry: Geometry,
    ) -> Result<Shape> {
        let guides = contours(geometry);
        let is_line = guides.len() % 2 == 1;
        let warp = Warp {
            keeps_size: is_line && get(own, "draw:text-path-scale") != Some("shape"),
            guides,
            fill: Some(look.fill(FILL, self.files, self.diagnostics)?),
            stroke: look.stroke(true),
        };
        let mut text = self.text(n, look, WHOLE);
        if let Some(text) = &mut text {
            text.insets = [Twips::ZERO; 4];
            text.direction = TextDirection::Horizontal;
            text.warp = Some(warp.into());
        }
        Ok(Shape {
            outlines: Vec::new(),
            text,
            halos: look.halos(),
        })
    }

    /// The text of a shape, unless it is empty.
    fn text(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        area: [f32; 4],
    ) -> Option<TextBox> {
        let mut inside = n.descendants().filter(|n| local(*n, "text") == "p");
        if let Some(only) = inside.next()
            && !only.has_children()
            && inside.next().is_none()
        {
            return None;
        }
        let out = self.text_box(n, look, area);
        let runs = |block: &Block| match block {
            Block::Paragraph(own) => own.runs.iter().all(|run| {
                let mut content = run.content.iter();
                content.all(|part| matches!(part, Inline::Text(text) if text.trim().is_empty()))
            }),
            _ => false,
        };
        (!out.blocks.iter().all(runs)).then_some(out)
    }

    /// The text of a shape or a cell, also if it is empty.
    pub fn text_box(
        &mut self,
        n: Node<'d, 'x>,
        look: &Look<'a, 'd, 'x>,
        area: [f32; 4],
    ) -> TextBox {
        // What a fill looks like does not matter much here.
        let mut found = Diagnostics::default();
        let fill = look.fill(FILL, self.files, &mut found).ok().flatten();
        let reader = ShapeText {
            styles: self.styles,
            chain: &look.chain,
            text_style: get(n, "draw:text-style-name")
                .or_else(|| get(n.parent_element()?, "draw:text-style-name")),
            is_text_style_usual: self.in_text,
            base: RunProps {
                font: Some("Liberation Sans".to_owned()),
                size: Some(Twips(200)),
                ..Default::default()
            },
            default_tab: self.default_tab,
            adds_spacing: self.adds_spacing,
            back: match &fill {
                Some(fill) => fill.color(),
                None => self.back,
            },
            facts: &self.facts,
        };
        let blocks = reader.read(n, self.diagnostics);
        let padding = |look: &Look, side: &str| {
            let own = look.get(&format!("fo:padding-{side}"));
            let own = own.or_else(|| look.get("fo:padding")).and_then(points)?;
            Some(twips(own * POINT))
        };
        // `SdXMLCustomShapeContext`: the text of such a shape is in a frame,
        // which has the usual style of frames.
        let parent = look.chain.attribute("style:parent-style-name");
        let is_framed = self.in_text
            && is(n, "draw:custom-shape")
            && parent.is_some_and(|name| name.starts_with("Frame"));
        let frame = Look {
            styles: self.styles,
            chain: self.styles.chain("graphic", Some("Frame")),
            kind: GRAPHIC,
            base: "",
        };
        let mut sides = PADDING.iter().zip(["left", "top", "right", "bottom"]);
        let insets: [Twips; 4] = std::array::from_fn(|_| {
            let (usual, side) = sides.next().unwrap_or((&PADDING[0], "left"));
            let usual = match self.in_text {
                true if is_framed => padding(&frame, side).unwrap_or(FRAME_PADDING),
                true => Twips::ZERO,
                // Only the style of new shapes has space around the text.
                false if self.facts.slide.is_some() => Twips::ZERO,
                false => *usual,
            };
            padding(look, side).unwrap_or(usual)
        });
        // The nearest style decides, wherever it says so.
        let mode = look.chain.styles.iter().find_map(|n| {
            [GRAPHIC, "style:paragraph-properties"]
                .iter()
                .find_map(|kind| get(child(*n, kind)?, "style:writing-mode"))
        });
        let direction = match mode {
            Some("tb-rl" | "tb") => TextDirection::Upright,
            Some("tb-rl90") => TextDirection::Down,
            Some("bt-lr") => TextDirection::Up,
            _ => TextDirection::Horizontal,
        };
        // Along the lines, and from one line to the next. Lines of vertical text
        // follow each other to the left or to the right.
        let sides = [
            "draw:textarea-horizontal-align",
            "draw:textarea-vertical-align",
        ];
        let [across, down] = sides.map(|name| look.get(name));
        let place = match (direction, across, down) {
            (TextDirection::Horizontal, Some("left"), _)
            | (TextDirection::Down | TextDirection::Upright, _, None | Some("top"))
            | (TextDirection::Up, _, Some("bottom")) => Some(Alignment::Start),
            (TextDirection::Horizontal, Some("center"), _)
            | (
                TextDirection::Down | TextDirection::Upright | TextDirection::Up,
                _,
                Some("middle"),
            ) => Some(Alignment::Center),
            (TextDirection::Horizontal, Some("right"), _)
            | (TextDirection::Down | TextDirection::Upright, _, Some("bottom"))
            | (TextDirection::Up, _, None | Some("top")) => Some(Alignment::End),
            _ => None,
        };
        let align = match (direction, across, down) {
            (TextDirection::Horizontal, _, Some("middle"))
            | (
                TextDirection::Down | TextDirection::Upright | TextDirection::Up,
                Some("center"),
                _,
            ) => CellAlign::Center,
            (TextDirection::Horizontal, _, Some("bottom"))
            | (TextDirection::Down | TextDirection::Upright, None | Some("left" | "justify"), _)
            | (TextDirection::Up, Some("right"), _) => CellAlign::Bottom,
            _ => CellAlign::Top,
        };
        // Lines in cells are as long as the cell.
        let place = place.filter(|_| !is(n, "table:table-cell"));
        let grows = is_true(look.get("draw:auto-grow-width"));
        // Lines in frames for text and in cells always wrap.
        let is_box = is(n, "draw:text-box") || is(n, "table:table-cell");
        let is_in_contour = is_true(look.get("draw:fit-to-contour"));
        // Those along lines and connectors never do, and dimension lines give
        // their text its place.
        let is_unwrapped = match local(n, "draw") {
            "line" | "connector" => true,
            "measure" => false,
            _ if is_in_contour => false,
            _ => look.get("fo:wrap-option") == Some("no-wrap") && !is_box || grows,
        };
        if is_in_contour {
            let message = "text along the contour of a shape has straight sides";
            self.approximated("odf.contour", message);
        }
        if look.get("loext:softedge-radius").and_then(points) > Some(0.0) {
            self.approximated("odf.soft-edge", "the soft edges of a shape are hard");
        }
        let blocks: Vec<_> = blocks.into_iter().map(Block::Paragraph).collect();
        let mut out = TextBox {
            blocks: blocks.into(),
            before: Vec::new(),
            continues: false,
            area,
            insets,
            direction,
            stays_upright: false,
            rotation: 0.0,
            clips: false,
            align,
            place,
            columns: look.chain.properties(GRAPHIC).find_map(|n| {
                let own = child(n, "style:columns")?;
                let count = number::<u32>(own, "fo:column-count").filter(|count| *count > 1)?;
                let gap = get(own, "fo:column-gap").and_then(points).unwrap_or(0.0);
                Some((count.min(MAX_TEXT_COLUMNS), twips(gap * POINT)))
            }),
            fit: fit(look),
            color: None,
            warp: None,
        };
        if is_unwrapped {
            out.unwrap();
        }
        out
    }
}

/// Objects in front of each other in the same area.
fn layers(all: [Option<DrawingContent>; 3], area: [f64; 4]) -> DrawingContent {
    let [_, _, width, height] = area.map(twips);
    let mut all: Vec<_> = all.into_iter().flatten().collect();
    if all.len() == 1 {
        return all.remove(0);
    }
    let items = all.into_iter().map(|content| GroupItem {
        x: Twips::ZERO,
        y: Twips::ZERO,
        drawing: Drawing::new(content, width, height),
    });
    DrawingContent::Group(items.collect())
}

/// A step with other points.
pub(crate) fn mapped(step: PathCommand, place: impl Fn([f32; 2]) -> [f32; 2]) -> PathCommand {
    match step {
        PathCommand::Move(at) => PathCommand::Move(place(at)),
        PathCommand::Line(at) => PathCommand::Line(place(at)),
        PathCommand::Curve(a, b, at) => PathCommand::Curve(place(a), place(b), place(at)),
        PathCommand::Close => PathCommand::Close,
    }
}

/// Whether there are letters in an element.
fn has_text(n: Node) -> bool {
    let mut texts = n.descendants().filter(|n| local(*n, "text") == "p");
    texts.any(|n| n.descendants().any(|n| n.is_text()))
}

/// Left, top, width and height of a shape in twips, with its rotation.
fn outer_area(n: Node) -> Option<[f64; 4]> {
    let side = |name| Some(get(n, name).and_then(points)? * POINT);
    let [width, height] = [side("svg:width")?, side("svg:height")?];
    let (x, y) = (side("svg:x").unwrap_or(0.0), side("svg:y").unwrap_or(0.0));
    let Some(matrix) = get(n, "draw:transform").and_then(matrix) else {
        return Some([x, y, width, height]);
    };
    let corners = [
        [x, y],
        [x + width, y],
        [x, y + height],
        [x + width, y + height],
    ];
    let corners = corners.map(|corner| apply(matrix, corner));
    let edge = |axis: usize, end: fn(f64, f64) -> f64| {
        let all = corners.iter().map(|corner| corner[axis]);
        all.reduce(end).unwrap_or(0.0)
    };
    let (left, top) = (edge(0, f64::min), edge(1, f64::min));
    Some([left, top, edge(0, f64::max) - left, edge(1, f64::max) - top])
}

/// Whether text changes its size to fit its shape. Two properties say so.
fn fit(look: &Look) -> TextFit {
    for n in look.chain.properties(look.kind) {
        let own = [get(n, "draw:fit-to-size"), get(n, "style:shrink-to-fit")];
        match own {
            [Some("true" | "all"), _] => return TextFit::Stretch,
            [Some("shrink-to-fit"), _] | [_, Some("true")] => return TextFit::Shrink,
            [None, None] => {}
            _ => return TextFit::Spill,
        }
    }
    TextFit::Spill
}

type Found = Result<Option<foliarch_core::chart::Chart>>;

fn line_outline([from, to]: [[f32; 2]; 2], stroke: Option<Stroke>) -> ShapeOutline {
    ShapeOutline {
        path: vec![PathCommand::Move(from), PathCommand::Line(to)],
        fill: None,
        stroke,
        ends: [None; 2],
    }
}

/// The same point with a distance that is not longer than its cell.
fn settled(mut point: CellPoint, sheet: &Sheet) -> CellPoint {
    for _ in 0..MAX_STEPS {
        let next = sheet
            .columns
            .partition_point(|span| span.last < point.column);
        let span = sheet
            .columns
            .get(next)
            .filter(|span| span.first <= point.column);
        let width = match span
            .and_then(|span| span.width)
            .unwrap_or(sheet.default_width)
        {
            _ if span.is_some_and(|span| span.hidden) => Twips::ZERO,
            ColumnWidth::Length(width) => width,
            _ => break,
        };
        if point.x < width || point.column + 1 >= MAX_COLUMNS {
            break;
        }
        point.x -= width;
        point.column += 1;
    }
    for _ in 0..MAX_STEPS {
        let row = sheet.rows.get(&point.row).unwrap_or(&sheet.default_row);
        let height = match row.height {
            _ if row.hidden => Twips::ZERO,
            Some(height) => height,
            None => break,
        };
        if point.y < height || point.row + 1 >= MAX_ROWS {
            break;
        }
        point.y -= height;
        point.row += 1;
    }
    point
}

/// Reads `draw:transform`, whose steps follow each other
/// (`SdXMLImExTransform2D::GetFullTransform`).
fn matrix(text: &str) -> Option<Matrix> {
    let mut out: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for step in text.split(')') {
        let Some((name, values)) = step.split_once('(') else {
            continue;
        };
        let values = values.split([' ', ',']).filter(|part| !part.is_empty());
        let values: Vec<&str> = values.collect();
        let number = |i: usize| {
            let value: f64 = values.get(i)?.parse().ok()?;
            value.is_finite().then_some(value)
        };
        let length = |i: usize| Some(points(values.get(i)?)? * POINT);
        let next: Matrix = match name.trim() {
            // Positive angles turn counterclockwise.
            "rotate" => {
                let (sin, cos) = number(0)?.sin_cos();
                [cos, -sin, sin, cos, 0.0, 0.0]
            }
            "translate" => [1.0, 0.0, 0.0, 1.0, length(0)?, length(1).unwrap_or(0.0)],
            "scale" => {
                let across = number(0)?;
                [across, 0.0, 0.0, number(1).unwrap_or(across), 0.0, 0.0]
            }
            "skewX" => [1.0, 0.0, -number(0)?.tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, -number(0)?.tan(), 0.0, 1.0, 0.0, 0.0],
            "matrix" => [
                number(0)?,
                number(1)?,
                number(2)?,
                number(3)?,
                length(4)?,
                length(5)?,
            ],
            _ => return None,
        };
        let [a, b, c, d, e, f] = out;
        let [x, y] = apply(next, [e, f]);
        let turn = |x: f64, y: f64| [next[0] * x + next[2] * y, next[1] * x + next[3] * y];
        let ([a, b], [c, d]) = (turn(a, b), turn(c, d));
        out = [a, b, c, d, x, y];
    }
    out.iter().all(|v| v.abs() < 1e9).then_some(out)
}

/// The parts that `fo:clip` cuts off in points: left, top, right and bottom.
pub(crate) fn clip(value: &str) -> Option<[f64; 4]> {
    let inside = value.trim().strip_prefix("rect(")?.strip_suffix(')')?;
    let sides = inside.split([' ', ',']).filter(|part| !part.is_empty());
    let mut sides = sides.map(|side| points(side).unwrap_or(0.0));
    let [top, right, bottom, left] = std::array::from_fn(|_| sides.next().unwrap_or(0.0));
    let out = [left, top, right, bottom];
    out.iter().any(|side| *side != 0.0).then_some(out)
}

/// An ellipse, or a part of it between two angles.
fn ellipse(n: Node) -> Geometry {
    let kind = get(n, "draw:kind").unwrap_or("full");
    let angle = |name| degrees(n, name).unwrap_or(0.0).rem_euclid(360.0);
    let (start, end) = (angle("draw:start-angle"), angle("draw:end-angle"));
    let sweep = match (end - start).rem_euclid(360.0) {
        _ if kind == "full" => 360.0,
        0.0 => 360.0,
        sweep => sweep,
    };
    let at = |degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [(0.5 + cos / 2.0) as f32, (0.5 - sin / 2.0) as f32]
    };
    let mut steps = Vec::new();
    match kind {
        "section" => {
            steps.push(PathCommand::Move([0.5; 2]));
            steps.push(PathCommand::Line(at(start)));
        }
        _ => steps.push(PathCommand::Move(at(start))),
    }
    let (from, turn) = (-start.to_radians(), -sweep.to_radians());
    arc([0.5; 2], [0.5; 2], from, turn, [1.0; 2], &mut steps);
    let is_open = kind == "arc";
    if !is_open {
        steps.push(PathCommand::Close);
    }
    // The text is in the largest rectangle inside.
    let edge = (0.5 - 0.5_f64.sqrt() / 2.0) as f32;
    Geometry {
        paths: vec![GeometryPath {
            steps,
            fill: (!is_open).then_some(0.0),
            stroked: true,
        }],
        text: [edge, edge, 1.0 - edge, 1.0 - edge],
    }
}

fn polygon(count: usize) -> Geometry {
    let corners = (0..count).map(|i| {
        let angle = std::f64::consts::TAU * i as f64 / count as f64;
        let (sin, cos) = angle.sin_cos();
        [(0.5 + sin / 2.0) as f32, (0.5 - cos / 2.0) as f32]
    });
    let mut steps: Vec<_> = corners.map(PathCommand::Line).collect();
    if let Some(PathCommand::Line(at)) = steps.first().copied() {
        steps[0] = PathCommand::Move(at);
    }
    steps.push(PathCommand::Close);
    Geometry {
        paths: vec![GeometryPath {
            steps,
            fill: Some(0.0),
            stroked: true,
        }],
        text: WHOLE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_of_a_transform_follow_each_other() {
        let found = matrix("rotate (1.5707963267949) translate (1in 0.5in)").unwrap();
        // Counterclockwise around the top left corner, which then moves.
        let [x, y] = apply(found, [100.0, 0.0]);
        assert!(
            (x - 1440.0).abs() < 1e-6 && (y - 620.0).abs() < 1e-6,
            "{x} {y}"
        );
        let [x, _] = apply(matrix("skewX (0.785398163397448)").unwrap(), [0.0, 50.0]);
        assert!((x + 50.0).abs() < 1e-6, "{x}");
        assert_eq!(matrix("turn (1)"), None);
    }

    #[test]
    fn pictures_are_cut_at_the_top_first() {
        assert_eq!(clip("rect(1pt, 2pt, 3pt, 4pt)"), Some([4.0, 1.0, 2.0, 3.0]));
        assert_eq!(clip("rect(0cm, 0cm, 0cm, 0cm)"), None);
    }
}
