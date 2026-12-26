//! Reader for fills, lines, shadows and pictures.

use std::collections::HashMap;
use std::sync::Arc;

use oficrab_core::drawing::{
    Canvas, CanvasItem, DrawingContent, Fill, Gradient, GradientShape, GradientStop, Halo, LineCap,
    LineEnd, LineEndKind, Paint, Pattern, Picture, Stroke, Tiling,
};
use oficrab_core::word::Rgb;
use oficrab_core::{DiagnosticKind, Diagnostics, Limits, Result, Twips};
use oficrab_image::Image;
use oficrab_package::{Package, normalize};
use roxmltree::Node;

use crate::geometry::view_box;
use crate::style::{Chain, Styles, degrees};
use crate::xml::{child, color, get, length, number, percent, points};

pub(crate) const GRAPHIC: &str = "style:graphic-properties";
/// Most parts of vector pictures in a document, which every use repeats.
const MAX_PARTS: usize = 1_000_000;
/// Widest line in twips.
const MAX_WIDTH: f64 = 20_000.0;
/// Width of the end of a line in points where a document gives none.
const END_WIDTH: f64 = 8.5;

/// The files in a document that drawings refer to.
pub(crate) struct Files<'a> {
    /// There is none for a document in a single XML file.
    pub package: Option<Package<'a>>,
    pub limits: &'a Limits,
    known: HashMap<String, Option<Stored>>,
    parts: usize,
}

#[derive(Clone)]
enum Stored {
    File(Arc<[u8]>),
    Canvas(Arc<Canvas>, usize),
}

impl<'a> Files<'a> {
    pub fn new(package: Option<Package<'a>>, limits: &'a Limits) -> Self {
        Self {
            package,
            limits,
            known: HashMap::new(),
            parts: 0,
        }
    }

    /// The picture that an element such as `draw:image` refers to or contains.
    /// References count from the folder `base`.
    fn stored(
        &mut self,
        n: Node,
        base: &str,
        diagnostics: &mut Diagnostics,
    ) -> Result<Option<Stored>> {
        let href = get(n, "xlink:href").unwrap_or_default();
        let part = match href.is_empty() {
            true => format!("#{:?}", n.id()),
            false => normalize(&format!("{base}/{href}")),
        };
        if let Some(known) = self.known.get(&part) {
            return Ok(known.clone());
        }
        let data = match (child(n, "office:binary-data"), &mut self.package) {
            (Some(data), _) => decode(data.text().unwrap_or_default()),
            // Whatever has a colon is somewhere else.
            (None, Some(package)) if !href.is_empty() && !href.contains(':') => {
                package.read(&part)?
            }
            _ => None,
        };
        let mut drop = |reason: String| {
            let message = format!("a picture was dropped: {reason}");
            diagnostics.report(DiagnosticKind::Unsupported, "odf.picture", message);
        };
        let stored = match data {
            None if href.contains(':') => {
                drop("it is not in the document".to_owned());
                None
            }
            None => {
                drop("the document does not have it".to_owned());
                None
            }
            Some(data) => {
                let mut found = Diagnostics::default();
                match oficrab_image::read(&data, self.limits, &mut found) {
                    Ok(Some(Image::Canvas(canvas))) => {
                        diagnostics.extend(found);
                        let count = count(&canvas.items);
                        Some(Stored::Canvas(canvas.into(), count))
                    }
                    Ok(Some(Image::File(data))) => Some(Stored::File(data.into())),
                    Ok(None) if oficrab_image::natural_size(&data).is_some() => {
                        Some(Stored::File(data.into()))
                    }
                    Ok(None) => {
                        drop("its format is not known".to_owned());
                        None
                    }
                    Err(error) => {
                        drop(error);
                        None
                    }
                }
            }
        };
        self.known.insert(part, stored.clone());
        Ok(stored)
    }

    /// Reads a picture, of which `clip` cuts off a part at every side.
    pub fn picture(
        &mut self,
        n: Node,
        base: &str,
        clip: Option<[f64; 4]>,
        diagnostics: &mut Diagnostics,
    ) -> Result<Option<DrawingContent>> {
        let Some(stored) = self.stored(n, base, diagnostics)? else {
            return Ok(None);
        };
        Ok(Some(match stored {
            Stored::File(data) => {
                let size = oficrab_image::natural_size(&data).unwrap_or([1.0; 2]);
                let clip = clip.unwrap_or_default();
                // Both cut off sides together leave something.
                let part = |i: usize| (clip[i] * 20.0) as f32 / size[i % 2].max(1.0);
                let crop: [f32; 4] = std::array::from_fn(|i| part(i).clamp(-10.0, 1.0));
                let is_whole = crop[0] + crop[2] >= 1.0 || crop[1] + crop[3] >= 1.0;
                DrawingContent::Picture(Picture {
                    data,
                    crop: if is_whole { [0.0; 4] } else { crop },
                    mirror: [false; 2],
                })
            }
            Stored::Canvas(canvas, count) => {
                self.parts += count;
                if self.parts > MAX_PARTS {
                    let message = "the document has too many vector pictures, some were dropped";
                    diagnostics.report(DiagnosticKind::Unsupported, "odf.picture", message);
                    return Ok(None);
                }
                if clip.is_some() {
                    let message = "a vector picture shows as a whole, without being cropped";
                    diagnostics.report(DiagnosticKind::Approximated, "odf.picture", message);
                }
                DrawingContent::Canvas(canvas)
            }
        }))
    }
}

fn count(items: &[CanvasItem]) -> usize {
    let own = items.iter().map(|item| match item {
        CanvasItem::Path { path, .. } => 1 + path.len(),
        CanvasItem::Group { items, .. } | CanvasItem::Halos { items, .. } => 1 + count(items),
        _ => 1,
    });
    own.sum()
}

/// Decodes base64, in which space counts nothing.
fn decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// What a style says about the fill and the line of something.
pub(crate) struct Look<'s, 'd, 'x> {
    pub styles: &'s Styles<'d, 'x>,
    pub chain: Chain<'d, 'x>,
    /// Elements of the styles that have the properties.
    pub kind: &'static str,
    /// Folder of the pictures.
    pub base: &'s str,
}

impl<'d, 'x: 'd> Look<'_, 'd, 'x> {
    pub fn get(&self, name: &str) -> Option<&'d str> {
        self.chain.get(self.kind, name)
    }

    fn drawn(&self, name: &str) -> Option<Node<'d, 'x>> {
        self.styles.drawn(self.get(name)?)
    }

    /// The fill, which has the colour `usual` where the style gives none.
    pub fn fill(
        &self,
        usual: Rgb,
        files: &mut Files,
        diagnostics: &mut Diagnostics,
    ) -> Result<Option<Fill>> {
        let own = self.get("draw:fill-color").and_then(color);
        let mut fill = Fill::from(own.unwrap_or(usual));
        let opacity = self.get("draw:opacity").and_then(percent).unwrap_or(1.0);
        fill.opacity = opacity.clamp(0.0, 1.0) as f32;
        match self.get("draw:fill").unwrap_or("solid") {
            "none" => return Ok(None),
            "gradient" => {
                if let Some(n) = self.drawn("draw:fill-gradient-name") {
                    fill.paint = Paint::Gradient(gradient(n, diagnostics));
                }
            }
            "hatch" => {
                if let Some(n) = self.drawn("draw:fill-hatch-name") {
                    let is_solid = self.get("draw:fill-hatch-solid") == Some("true");
                    let back = if is_solid { own } else { None };
                    fill.paint = Paint::Pattern(hatch(n, back.unwrap_or(Rgb(255, 255, 255))));
                    let message = "the lines of a hatch have other distances than in the document";
                    diagnostics.report(DiagnosticKind::Approximated, "odf.hatch", message);
                }
            }
            "bitmap" => {
                if let Some(n) = self.drawn("draw:fill-image-name") {
                    let repeat = self.get("style:repeat").unwrap_or("repeat");
                    let place = self.get("draw:fill-image-ref-point").unwrap_or("center");
                    let paint = self.picture(n, repeat, place, files, diagnostics)?;
                    fill.paint = paint.unwrap_or(fill.paint);
                }
            }
            _ => {}
        }
        if let Some(n) = self.drawn("draw:opacity-name") {
            let part = |name| get(n, name).and_then(percent).unwrap_or(1.0) as f32;
            let ends = [part("draw:start"), part("draw:end")];
            match fill.paint {
                Paint::Solid(color) => {
                    let mut own = gradient(n, diagnostics);
                    // The first colour of a gradient is black here, the last white.
                    for stop in &mut own.stops {
                        let share = f32::from(stop.color.0) / 255.0;
                        stop.opacity = ends[0] + (ends[1] - ends[0]) * share;
                        stop.color = color;
                    }
                    fill.paint = Paint::Gradient(own);
                }
                _ => {
                    fill.opacity = f32::midpoint(ends[0], ends[1]);
                    let message = "a fill is equally transparent everywhere";
                    diagnostics.report(DiagnosticKind::Approximated, "odf.opacity", message);
                }
            }
        }
        Ok(Some(fill))
    }

    /// The picture that an element refers to or contains, as a fill.
    pub fn picture(
        &self,
        n: Node,
        repeat: &str,
        place: &str,
        files: &mut Files,
        diagnostics: &mut Diagnostics,
    ) -> Result<Option<Paint>> {
        let data = match files.stored(n, self.base, diagnostics)? {
            Some(Stored::File(data)) => data,
            Some(Stored::Canvas(..)) => {
                let message = "a vector picture that fills a shape was dropped";
                diagnostics.report(DiagnosticKind::Unsupported, "odf.picture", message);
                return Ok(None);
            }
            None => return Ok(None),
        };
        let natural = oficrab_image::natural_size(&data).unwrap_or([1.0; 2]);
        let picture = Picture {
            data,
            crop: [0.0; 4],
            mirror: [false; 2],
        };
        if repeat == "stretch" {
            return Ok(Some(Paint::Picture(picture, None)));
        }
        if repeat == "no-repeat" {
            let message = "a picture that fills a shape is repeated";
            diagnostics.report(DiagnosticKind::Approximated, "odf.picture", message);
        }
        let side = |name, natural: f32| {
            let size = self.get(name).and_then(points).map(|v| (v * 20.0) as f32);
            size.filter(|size| *size > 0.0).unwrap_or(natural)
        };
        let mut tiling = Tiling::new([
            side("draw:fill-image-width", natural[0]),
            side("draw:fill-image-height", natural[1]),
        ]);
        let part = |low, high| match place {
            _ if place.contains(low) => 0.0,
            _ if place.contains(high) => 1.0,
            _ => 0.5,
        };
        tiling.align = [part("left", "right"), part("top", "bottom")];
        Ok(Some(Paint::Picture(picture, Some(tiling))))
    }

    /// The line. Without a word about it, there is one unless `is_drawn` says
    /// otherwise.
    pub fn stroke(&self, is_drawn: bool, diagnostics: &mut Diagnostics) -> Option<Stroke> {
        let usual = if is_drawn { "solid" } else { "none" };
        let kind = self.get("draw:stroke").unwrap_or(usual);
        if kind == "none" {
            return None;
        }
        let width = self.get("svg:stroke-width").and_then(points).unwrap_or(0.0);
        // The thinnest line there is has a width of 0.
        let width = (width * 20.0).clamp(1.0, MAX_WIDTH) as f32;
        let own = self.get("svg:stroke-color").and_then(color);
        let mut stroke = Stroke::solid(own.unwrap_or(Rgb(0, 0, 0)), width);
        let opacity = self.get("svg:stroke-opacity").and_then(percent);
        stroke.opacity = opacity.unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        stroke.cap = match self.get("svg:stroke-linecap") {
            Some("round") => LineCap::Round,
            Some("square") => LineCap::Square,
            _ => LineCap::Flat,
        };
        if kind == "dash"
            && let Some(n) = self.drawn("draw:stroke-dash")
        {
            dash(n, &mut stroke, diagnostics);
        }
        Some(stroke)
    }

    /// What is at the start and the end of a line.
    pub fn ends(&self, stroke: Option<Stroke>) -> [Option<LineEnd>; 2] {
        let Some(stroke) = stroke else {
            return [None; 2];
        };
        let names = [
            ("draw:marker-start", "draw:marker-start-width"),
            ("draw:marker-end", "draw:marker-end-width"),
        ];
        names.map(|(name, width)| {
            let name = self.get(name).filter(|name| !name.is_empty())?;
            let n = self.styles.drawn(name)?;
            let size = self.get(width).and_then(points).unwrap_or(END_WIDTH);
            let width = (size * 20.0) as f32 / stroke.width.max(LineEnd::THINNEST);
            let shape = view_box(n).filter(|own| own[2] > 0.0 && own[3] > 0.0);
            let shape = shape.map_or(1.0, |[_, _, width, height]| (height / width) as f32);
            let name = name.to_lowercase();
            let kind = match () {
                () if name.contains("circle") => LineEndKind::Oval,
                () if name.contains("square") || name.contains("diamond") => LineEndKind::Diamond,
                () if name.contains("concave") => LineEndKind::Stealth,
                () => LineEndKind::Triangle,
            };
            (width > 0.0).then_some(LineEnd {
                kind,
                width,
                length: width * shape.clamp(0.1, 10.0),
            })
        })
    }

    /// The shadow, if it shows.
    pub fn halos(&self) -> Vec<Halo> {
        let shows = self.get("draw:shadow") == Some("visible");
        self.shadow().filter(|_| shows).into_iter().collect()
    }

    /// The shadow, even if it is hidden.
    pub fn shadow(&self) -> Option<Halo> {
        let side = |name| self.get(name).and_then(length);
        let usual = Twips(170);
        let opacity = self.get("draw:shadow-opacity").and_then(percent);
        let blur = side("loext:shadow-blur").or_else(|| side("draw:shadow-blur"));
        Some(Halo {
            color: self
                .get("draw:shadow-color")
                .and_then(color)
                .unwrap_or(Rgb(128, 128, 128)),
            opacity: opacity.unwrap_or(1.0).clamp(0.0, 1.0) as f32,
            offset: [
                side("draw:shadow-offset-x").unwrap_or(usual),
                side("draw:shadow-offset-y").unwrap_or(usual),
            ],
            scale: [1.0; 2],
            skew: [0.0; 2],
            origin: [0.0; 2],
            spread: Twips::ZERO,
            blur: blur.unwrap_or(Twips::ZERO),
        })
    }
}

/// An angle of a gradient or a hatch. Without a unit, it is in tenths of a
/// degree, as OpenOffice.org wrote it.
fn turn(n: Node, name: &str) -> f64 {
    let is_plain = number::<f64>(n, name).is_some();
    let angle = degrees(n, name).unwrap_or(0.0);
    let angle = if is_plain { angle / 10.0 } else { angle };
    angle.rem_euclid(360.0)
}

/// Reads `draw:gradient`, also with stops in between.
fn gradient(n: Node, diagnostics: &mut Diagnostics) -> Gradient {
    let shade = |name, intensity| {
        let color = get(n, name).and_then(color);
        let share = get(n, intensity).and_then(percent).unwrap_or(1.0);
        let part = |v: u8| (f64::from(v) * share).round().clamp(0.0, 255.0) as u8;
        color.map(|Rgb(r, g, b)| Rgb(part(r), part(g), part(b)))
    };
    let start = shade("draw:start-color", "draw:start-intensity").unwrap_or(Rgb(0, 0, 0));
    let end = shade("draw:end-color", "draw:end-intensity").unwrap_or(Rgb(255, 255, 255));
    let between = n
        .children()
        .filter(|n| crate::xml::is(*n, "loext:gradient-stop"));
    let mut colors: Vec<(f64, Rgb)> = between
        .filter_map(|n| {
            let offset: f64 = number(n, "svg:offset")?;
            let own = get(n, "loext:color-value").or_else(|| get(n, "svg:stop-color"));
            Some((offset.clamp(0.0, 1.0), color(own?)?))
        })
        .collect();
    colors.sort_by(|a, b| a.0.total_cmp(&b.0));
    if colors.len() < 2 {
        colors = vec![(0.0, start), (1.0, end)];
    }
    let border = get(n, "draw:border").and_then(percent).unwrap_or(0.0);
    let border = border.clamp(0.0, 1.0);
    let style = get(n, "draw:style").unwrap_or("linear");
    let place = |v: f64| border + v * (1.0 - border);
    let stop = |position: f64, color| GradientStop {
        position: position as f32,
        color,
        opacity: 1.0,
    };
    let mut stops = Vec::new();
    match style {
        "linear" => {
            stops.push(stop(0.0, colors[0].1));
            stops.extend(colors.iter().map(|(at, color)| stop(place(*at), *color)));
        }
        "axial" => {
            stops.push(stop(0.0, colors[0].1));
            let half = colors.iter().map(|(at, color)| (place(*at) / 2.0, *color));
            stops.extend(half.clone().map(|(at, color)| stop(at, color)));
            stops.extend(half.rev().map(|(at, color)| stop(1.0 - at, color)));
            stops.push(stop(1.0, colors[0].1));
        }
        // From the middle outwards, the other way round than it is written.
        _ => {
            let all = colors.iter().rev();
            stops.extend(all.map(|(at, color)| stop(1.0 - place(*at), *color)));
            stops.push(stop(1.0, colors[0].1));
        }
    }
    let part = |name| {
        let part = get(n, name).and_then(percent).unwrap_or(0.5);
        part.clamp(0.0, 1.0) as f32
    };
    let shape = match style {
        "linear" | "axial" => GradientShape::Linear((90.0 - turn(n, "draw:angle")) as f32),
        _ => GradientShape::Radial([part("draw:cx"), part("draw:cy")]),
    };
    if !matches!(style, "linear" | "axial" | "radial") {
        let message = "a gradient in the form of a box or an ellipse is round";
        diagnostics.report(DiagnosticKind::Approximated, "odf.gradient", message);
    }
    Gradient { stops, shape }
}

/// The squares that are most like a hatch.
fn hatch(n: Node, back: Rgb) -> Pattern {
    let front = get(n, "draw:color").and_then(color);
    let distance = get(n, "draw:distance").and_then(points).unwrap_or(3.0);
    // Squares are 3/4 pt wide, and the pattern has eight of them.
    let step = if distance < 4.5 { 4 } else { 8 };
    let turn = (turn(n, "draw:rotation") / 45.0).round() as i64;
    let lines = |turn: i64, row: i64, column: i64| match turn.rem_euclid(4) {
        0 => row % step == 0,
        1 => (row + column) % step == 0,
        2 => column % step == 0,
        _ => (row - column) % step == 0,
    };
    let count = match get(n, "draw:style") {
        Some("double") => 2,
        Some("triple") => 3,
        _ => 1,
    };
    let turns = [turn, turn + 2, turn + 1];
    let is_set = |row, column| {
        let mut own = turns.iter().take(count);
        own.any(|turn| lines(*turn, row, column))
    };
    let row = |row: usize| {
        let bits = (0..8).filter(|column| is_set(row as i64, i64::from(*column)));
        bits.fold(0, |bits, column| bits | 0x80u8 >> column)
    };
    Pattern {
        rows: std::array::from_fn(row),
        front: front.unwrap_or(Rgb(0, 0, 0)),
        back,
    }
}

/// Finds the dashes that are most like those of `draw:stroke-dash`.
fn dash(n: Node, stroke: &mut Stroke, diagnostics: &mut Diagnostics) {
    const KNOWN: [&[f32]; 13] = [
        &[1.0, 1.0],
        &[2.0, 1.0],
        &[3.0, 1.0],
        &[4.0, 1.0],
        &[8.0, 1.0],
        &[1.0, 2.0],
        &[1.0, 3.0],
        &[4.0, 3.0],
        &[8.0, 3.0],
        &[1.0, 1.0, 3.0, 1.0],
        &[1.0, 3.0, 8.0, 3.0],
        &[1.0, 1.0, 1.0, 1.0, 3.0, 1.0],
        &[1.0, 3.0, 1.0, 3.0, 8.0, 3.0],
    ];
    let line = f64::from(stroke.width).max(1.0);
    // Without a length, a dash is as long as the line is wide.
    let size = |name| {
        let value = get(n, name)?;
        let size = percent(value).map(|share| share * line);
        size.or_else(|| Some(points(value)? * 20.0))
    };
    let gap = size("draw:distance")
        .filter(|gap| *gap > 0.0)
        .unwrap_or(line);
    let mut parts = Vec::new();
    for (count, length) in [
        ("draw:dots1", "draw:dots1-length"),
        ("draw:dots2", "draw:dots2-length"),
    ] {
        let count = number::<usize>(n, count).unwrap_or(0).min(3);
        let length = size(length).filter(|v| *v > 0.0).unwrap_or(line);
        parts.extend(std::iter::repeat_n((length / gap) as f32, count));
    }
    if parts.is_empty() {
        return;
    }
    if parts.iter().all(|part| *part == parts[0]) {
        parts.truncate(1);
    }
    // The dash in proportion to the gap after it.
    let difference = |known: &[f32]| {
        let own = known
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[dash, gap]| dash / gap);
        let own = own.zip(&parts).map(|(a, b)| (a / b).ln().abs());
        own.fold(0.0, f32::max)
    };
    let same = KNOWN.iter().filter(|known| known.len() == 2 * parts.len());
    let best = same.min_by(|a, b| difference(a).total_cmp(&difference(b)));
    let is_close = best.is_some_and(|known| difference(known) < 0.1);
    let best = best.copied().unwrap_or(Stroke::DASHED);
    stroke.dash = best;
    stroke.dash_unit = Some(gap as f32 / best[1]);
    if !is_close {
        let message = "a line has other dashes than in the document";
        diagnostics.report(DiagnosticKind::Approximated, "odf.dash", message);
    }
}

#[cfg(test)]
mod tests {
    use oficrab_package::parse_xml;

    use super::*;

    fn read<T>(xml: &str, own: impl Fn(Node) -> T) -> T {
        let xml = xml.replace(
            "/>",
            " xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\"/>",
        );
        own(parse_xml("test", &xml, &Default::default())
            .unwrap()
            .root_element())
    }

    #[test]
    fn base64_ignores_line_ends() {
        assert_eq!(decode("Rm9s\n aW8=").as_deref(), Some(&b"Folio"[..]));
        assert_eq!(decode("F!"), None);
    }

    #[test]
    fn gradients_turn_against_the_clock_from_the_top() {
        let found = read(
            "<g draw:style=\"linear\" draw:start-color=\"#ff0000\" draw:end-color=\"#0000ff\" \
             draw:end-intensity=\"50%\" draw:angle=\"300\" draw:border=\"20%\"/>",
            |n| gradient(n, &mut Diagnostics::default()),
        );
        assert_eq!(found.shape, GradientShape::Linear(60.0));
        let stops: Vec<_> = found.stops.iter().map(|s| (s.position, s.color)).collect();
        let (red, blue) = (Rgb(255, 0, 0), Rgb(0, 0, 128));
        assert_eq!(stops, [(0.0, red), (0.2, red), (1.0, blue)]);
    }

    #[test]
    fn dashes_are_the_nearest_ones() {
        let found = read(
            "<g draw:dots1=\"2\" draw:dots1-length=\"0.071cm\" draw:dots2=\"1\" \
             draw:dots2-length=\"0.568cm\" draw:distance=\"0.213cm\"/>",
            |n| {
                let mut stroke = Stroke::solid(Rgb(0, 0, 0), 20.0);
                let mut diagnostics = Diagnostics::default();
                dash(n, &mut stroke, &mut diagnostics);
                (stroke, diagnostics.iter().count())
            },
        );
        assert_eq!(found.0.dash, [1.0, 3.0, 1.0, 3.0, 8.0, 3.0]);
        assert!((found.0.dash_unit.unwrap() - 0.071 * 567.0).abs() < 0.1);
        assert_eq!(found.1, 0);
    }
}
