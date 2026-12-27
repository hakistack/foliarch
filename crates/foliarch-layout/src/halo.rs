//! Shadows and glows: copies of an object in one colour behind it. Sharp ones
//! stay vectors; the others become images, as in LibreOffice.

use foliarch_core::drawing::{Fill, Halo, Paint, PathCommand, Picture};
use foliarch_core::word::Rgb;
use tiny_skia::{
    FillRule, FilterQuality, LineJoin, Paint as Ink, Path, PathBuilder, Pattern, Pixmap,
    PremultipliedColorU8, Rect, SpreadMode, Stroke as Pen, Transform,
};

use crate::display::{Area, GlyphRun, Group, Item, Outline, TextMode};
use crate::fonts::FontSet;
use crate::warp::letters;

/// Most pixels of one image, as in LibreOffice's `ShadowPrimitive2D`.
const MAX_PIXELS: f32 = 250_000.0;
/// Most times that a halo is as large as its object. Office offers up to 2.
const MAX_SCALE: f32 = 10.0;
/// Pixels per twip of small images: 150 per inch.
const RESOLUTION: f32 = 150.0 / 1440.0;
/// Pixels of all such images in a document. Later ones have sharp edges.
pub const PIXEL_BUDGET: u64 = 50_000_000;

/// Puts halos behind the items of an object, whose area is the one that the
/// items cover if it is not given. Text only has a halo when `with_text` is
/// set.
pub fn add_halos(
    items: &mut Vec<Item>,
    area: Option<Area>,
    halos: &[Halo],
    with_text: bool,
    fonts: &FontSet,
    budget: &mut u64,
) {
    let covered = || {
        let [left, top, right, bottom] = bounds(&parts(items, fonts))?;
        // The bar of a point without a value covers nothing.
        (right > left && bottom > top).then_some(Area {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    };
    let Some(area) = area.or_else(covered) else {
        return;
    };
    // As in LibreOffice and Word, a shadow includes the glow before it.
    for source in halos.iter().filter(|halo| is_visible(halo)) {
        let halo = halo(items, area, source, with_text, fonts, budget);
        items.insert(0, halo);
    }
}

/// Whether a halo has an area that is neither empty nor endless, which PDF
/// needs, too.
fn is_visible(halo: &Halo) -> bool {
    let ([scale_x, scale_y], [skew_x, skew_y]) = (halo.scale, halo.skew);
    let area = (scale_x * scale_y - skew_x * skew_y).abs();
    let all = [scale_x, scale_y, skew_x, skew_y];
    all.iter().all(|part| part.abs() <= MAX_SCALE) && area > 1e-4
}

fn halo(
    items: &[Item],
    area: Area,
    halo: &Halo,
    with_text: bool,
    fonts: &FontSet,
    budget: &mut u64,
) -> Item {
    let mut copy = silhouette(items, halo.color, with_text, budget);
    let mut opacity = halo.opacity;
    if halo.blur.0 > 0 || halo.spread.0 > 0 {
        let [spread, blur] = [halo.spread, halo.blur].map(|v| v.0.max(0) as f32);
        if let Some(image) = blurred(&parts(&copy, fonts), halo.color, spread, blur, budget) {
            copy = vec![image];
        } else if halo.offset.iter().all(|v| v.0 == 0) && halo.scale == [1.0; 2] {
            // Only the soft edge would show around the object.
            opacity = 0.0;
        }
    }
    let kept = [
        area.x + halo.origin[0] * area.width,
        area.y + halo.origin[1] * area.height,
    ];
    let [x, y] = [0, 1].map(|axis: usize| {
        let other = 1 - axis;
        kept[axis] * (1.0 - halo.scale[axis]) - kept[other] * halo.skew[axis]
            + halo.offset[axis].0 as f32
    });
    let ([scale_x, scale_y], [skew_x, skew_y]) = (halo.scale, halo.skew);
    Item::Group(Group {
        transform: [scale_x, skew_y, skew_x, scale_y, x, y],
        clip: None,
        opacity,
        items: copy,
    })
}

/// Everything that is painted, in one colour.
fn silhouette(items: &[Item], color: Rgb, with_text: bool, budget: &mut u64) -> Vec<Item> {
    let fill = |opacity| Fill {
        opacity,
        ..color.into()
    };
    let copy = |item: &Item| {
        Some(match item {
            Item::Path(area, outline) => {
                let interior = outline.fill.as_ref();
                let outline = Outline {
                    path: outline.path.clone(),
                    fill: interior.map(|interior| {
                        let solid = fill(interior.opacity);
                        let paint = match &interior.paint {
                            Paint::Picture(picture, None) => shadow_picture(picture, color, budget)
                                .map(|picture| Paint::Picture(picture, None)),
                            _ => None,
                        };
                        Fill {
                            even_odd: interior.even_odd,
                            paint: paint.unwrap_or(solid.paint),
                            ..solid
                        }
                    }),
                    stroke: outline.stroke.map(|mut stroke| {
                        stroke.color = color;
                        stroke
                    }),
                };
                Item::Path(*area, Box::new(outline))
            }
            Item::Image(area, picture) => match shadow_picture(picture, color, budget) {
                Some(picture) => Item::Image(*area, picture),
                None => Item::Rect(*area, color),
            },
            Item::Rect(area, _) if with_text => Item::Rect(*area, color),
            Item::Text(run) if with_text => {
                let mut run = run.clone();
                run.color = color;
                run.mode = TextMode::Decoration;
                Item::Text(run)
            }
            Item::Group(group) => Item::Group(Group {
                items: silhouette(&group.items, color, with_text, budget),
                ..group.clone()
            }),
            Item::Tagged(own) => Item::Group(Group {
                items: silhouette(&own.items, color, with_text, budget),
                ..Group::plain()
            }),
            Item::Rect(..) | Item::Text(_) | Item::PdfPage(..) | Item::Link(..) => return None,
        })
    };
    items.iter().filter_map(copy).collect()
}

/// The visible pixels of an image in one colour, unless all are visible.
fn shadow_picture(picture: &Picture, Rgb(r, g, b): Rgb, budget: &mut u64) -> Option<Picture> {
    let mut image = foliarch_image::pixels(&picture.data, *budget).ok()?;
    *budget -= image.pixels.len() as u64;
    if image.pixels.iter().all(|[_, _, _, alpha]| *alpha == 255) {
        return None;
    }
    image.map(|[_, _, _, alpha]| [r, g, b, alpha]);
    Some(Picture {
        data: image.to_png().ok()?.into(),
        ..picture.clone()
    })
}

/// Something to paint.
struct Part {
    path: Path,
    fill: Option<Interior>,
    /// Width and opacity of the line.
    line: Option<(f32, f32)>,
}

struct Interior {
    rule: FillRule,
    opacity: f32,
    /// An image whose visible pixels count, and where it lies.
    image: Option<(Pixmap, Transform)>,
}

/// Draws a silhouette, extends it by `spread` and blurs it. As in
/// LibreOffice's `ProcessAndBlurAlphaMask`, all that is visible is opaque if
/// it is extended.
fn blurred(parts: &[Part], color: Rgb, spread: f32, blur: f32, budget: &mut u64) -> Option<Item> {
    let margin = spread + blur;
    let [left, top, right, bottom] = bounds(parts)?;
    let [left, top] = [left - margin, top - margin];
    let [width, height] = [right + margin - left, bottom + margin - top];
    let scale = (MAX_PIXELS / (width * height)).sqrt().min(RESOLUTION);
    let [columns, rows] = [width, height].map(|side| (side * scale).ceil().max(1.0) as u32);
    *budget = budget.checked_sub(u64::from(columns) * u64::from(rows))?;

    let mut image = Pixmap::new(columns, rows)?;
    let place = Transform::from_row(scale, 0.0, 0.0, scale, -left * scale, -top * scale);
    let ink = |opacity: f32| {
        let mut ink = Ink::default();
        ink.set_color_rgba8(0, 0, 0, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8);
        ink
    };
    for part in parts {
        if let Some((width, opacity)) = part.line {
            let pen = Pen {
                width,
                line_join: LineJoin::Round,
                ..Pen::default()
            };
            image.stroke_path(&part.path, &ink(opacity), &pen, place, None);
        }
        if let Some(fill) = &part.fill {
            let mut ink = ink(fill.opacity);
            if let Some((picture, at)) = &fill.image {
                let (picture, quality) = (picture.as_ref(), FilterQuality::Bilinear);
                ink.shader = Pattern::new(picture, SpreadMode::Pad, quality, fill.opacity, *at);
            }
            image.fill_path(&part.path, &ink, fill.rule, place, None);
        }
    }

    let mut alpha: Vec<f32> = image
        .pixels()
        .iter()
        .map(|p| f32::from(p.alpha()))
        .collect();
    let (columns, rows) = (columns as usize, rows as usize);
    if spread > 0.0 {
        extend(&mut alpha, columns, spread * scale);
    }
    // Two equal averages, one after the other, make a kernel in the shape of
    // a triangle, which is LibreOffice's stack blur.
    let reach = blur * scale / 2.0;
    for _ in 0..2 {
        average(&mut alpha, columns, 1, rows, columns, reach);
        average(&mut alpha, rows, columns, columns, 1, reach);
    }
    let Rgb(r, g, b) = color;
    let pixels = alpha
        .iter()
        .flat_map(|alpha| [r, g, b, alpha.round() as u8]);
    let data = png(columns as u32, rows as u32, &pixels.collect::<Vec<_>>())?;
    let area = Area {
        x: left,
        y: top,
        width: columns as f32 / scale,
        height: rows as f32 / scale,
    };
    let picture = Picture {
        data: data.into(),
        crop: [0.0; 4],
        mirror: [false; 2],
    };
    Some(Item::Image(area, picture))
}

/// Makes everything opaque that is at most `reach` away from something
/// visible, in rows of `columns` values.
fn extend(values: &mut [f32], columns: usize, reach: f32) {
    // Distances within the columns.
    let mut distances = vec![f32::INFINITY; values.len()];
    for x in 0..columns {
        let mut scan = |indices: &mut dyn Iterator<Item = usize>| {
            let mut distance = f32::INFINITY;
            for index in indices {
                distance = if values[index] > 0.0 {
                    0.0
                } else {
                    distance + 1.0
                };
                distances[index] = distances[index].min(distance);
            }
        };
        scan(&mut (x..values.len()).step_by(columns));
        scan(&mut (x..values.len()).step_by(columns).rev());
    }
    // The visible value nearest in a column covers its neighbours in the row
    // as far as the circle around it does: first those to the right, then
    // those to the left.
    for (row, distances) in values.chunks_mut(columns).zip(distances.chunks(columns)) {
        let mut cover = |positions: &mut dyn Iterator<Item = usize>| {
            let mut left = -1.0_f32;
            for x in positions {
                let distance = distances[x];
                left -= 1.0;
                if distance <= reach {
                    left = left.max((reach * reach - distance * distance).sqrt());
                }
                if left >= 0.0 {
                    row[x] = 255.0;
                }
            }
        };
        cover(&mut (0..columns));
        cover(&mut (0..columns).rev());
    }
}

/// Replaces every value by the mean of those at most `reach` away in its
/// line. There are `lines` lines, `next_line` apart, of `length` values that
/// are `step` apart.
fn average(
    values: &mut [f32],
    length: usize,
    step: usize,
    lines: usize,
    next_line: usize,
    reach: f32,
) {
    let whole = reach as usize;
    // The outermost values count in part.
    let part = reach - whole as f32;
    let total = 2.0 * reach + 1.0;
    let mut sums = vec![0.0_f32; length + 1];
    for line in 0..lines {
        let start = line * next_line;
        let at = |index: usize| start + index * step;
        for index in 0..length {
            sums[index + 1] = sums[index] + values[at(index)];
        }
        // The sum of the values before a position, which can be outside.
        let before = |index: isize| sums[index.clamp(0, length as isize) as usize];
        for index in 0..length {
            let (from, to) = (
                index as isize - whole as isize,
                (index + whole) as isize + 1,
            );
            let inner = before(to) - before(from);
            let outer = before(to + 1) - before(from - 1);
            values[at(index)] = (inner + part * (outer - inner)).max(0.0) / total;
        }
    }
}

/// Left, top, right and bottom edge of parts with their lines.
fn bounds(parts: &[Part]) -> Option<[f32; 4]> {
    let edges = parts.iter().filter_map(|part| {
        let reach = part.line.map_or(0.0, |(width, _)| width / 2.0);
        let path = part.path.compute_tight_bounds()?;
        Some([
            path.left() - reach,
            path.top() - reach,
            path.right() + reach,
            path.bottom() + reach,
        ])
    });
    edges.reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

fn parts(items: &[Item], fonts: &FontSet) -> Vec<Part> {
    let mut out = Vec::new();
    collect(items, fonts, Transform::identity(), &mut out);
    out
}

fn collect(items: &[Item], fonts: &FontSet, transform: Transform, out: &mut Vec<Part>) {
    for item in items {
        match item {
            Item::Path(area, outline) => {
                let Some(path) = path(*area, &outline.path) else {
                    continue;
                };
                let whole = path.bounds();
                let Some(path) = path.transform(transform) else {
                    continue;
                };
                out.push(Part {
                    path,
                    fill: outline.fill.as_ref().map(|fill| Interior {
                        rule: match fill.even_odd {
                            true => FillRule::EvenOdd,
                            false => FillRule::Winding,
                        },
                        opacity: fill.opacity,
                        image: match &fill.paint {
                            Paint::Picture(picture, _) => placed(picture, whole, transform),
                            _ => None,
                        },
                    }),
                    line: outline.stroke.map(|line| (line.width, line.opacity)),
                });
            }
            Item::Rect(area, _) => out.extend(rectangle(*area, None, transform)),
            Item::Image(area, picture) => out.extend(rectangle(*area, Some(picture), transform)),
            Item::Group(group) => {
                let [a, b, c, d, e, f] = group.transform;
                let inner = Transform::from_row(a, b, c, d, e, f);
                collect(&group.items, fonts, transform.pre_concat(inner), out);
            }
            Item::Text(run) => out.extend(text(run, fonts, transform)),
            Item::Tagged(own) => collect(&own.items, fonts, transform, out),
            Item::PdfPage(..) | Item::Link(..) => {}
        }
    }
}

/// The outlines of letters.
fn text(run: &GlyphRun, fonts: &FontSet, transform: Transform) -> Option<Part> {
    let letters = letters(run, fonts);
    let mut path = PathBuilder::new();
    for contour in letters.iter().flat_map(|letter| &letter.contours) {
        for (index, [x, y]) in contour.iter().enumerate() {
            match index {
                0 => path.move_to(*x, *y),
                _ => path.line_to(*x, *y),
            }
        }
        path.close();
    }
    Some(Part {
        path: path.finish()?.transform(transform)?,
        fill: Some(Interior {
            rule: FillRule::Winding,
            opacity: 1.0,
            image: None,
        }),
        line: letters
            .iter()
            .find_map(|l| l.weight)
            .map(|weight| (weight, 1.0)),
    })
}

fn rectangle(area: Area, picture: Option<&Picture>, transform: Transform) -> Option<Part> {
    let whole = Rect::from_xywh(area.x, area.y, area.width, area.height)?;
    Some(Part {
        path: PathBuilder::from_rect(whole).transform(transform)?,
        fill: Some(Interior {
            rule: FillRule::Winding,
            opacity: 1.0,
            image: picture.and_then(|picture| placed(picture, whole, transform)),
        }),
        line: None,
    })
}

/// The pixels of an image, and how they get to its place in `whole`.
fn placed(picture: &Picture, whole: Rect, transform: Transform) -> Option<(Pixmap, Transform)> {
    let image = foliarch_image::pixels(&picture.data, PIXEL_BUDGET).ok()?;
    let mut pixels = Pixmap::new(image.width, image.height)?;
    for (to, [_, _, _, alpha]) in pixels.pixels_mut().iter_mut().zip(image.pixels) {
        *to = PremultipliedColorU8::from_rgba(0, 0, 0, alpha)?;
    }
    let [left, top, right, bottom] = picture.crop;
    // Factor and summand from pixels to positions along one axis.
    let axis = |count: u32, before: f32, after: f32, from: f32, to: f32, mirror: bool| {
        let (from, to) = if mirror { (to, from) } else { (from, to) };
        let size = (to - from) / (1.0 - before - after).max(0.001);
        (size / count as f32, from - before * size)
    };
    let (x, y) = (picture.mirror[0], picture.mirror[1]);
    let (scale_x, x) = axis(image.width, left, right, whole.left(), whole.right(), x);
    let (scale_y, y) = axis(image.height, top, bottom, whole.top(), whole.bottom(), y);
    let place = Transform::from_row(scale_x, 0.0, 0.0, scale_y, x, y);
    Some((pixels, transform.pre_concat(place)))
}

fn path(area: Area, steps: &[PathCommand]) -> Option<Path> {
    let at = |[x, y]: [f32; 2]| (area.x + x * area.width, area.y + y * area.height);
    let mut path = PathBuilder::new();
    for step in steps {
        match *step {
            PathCommand::Move(to) => {
                let (x, y) = at(to);
                path.move_to(x, y);
            }
            PathCommand::Line(to) => {
                let (x, y) = at(to);
                path.line_to(x, y);
            }
            PathCommand::Curve(a, b, to) => {
                let ((x1, y1), (x2, y2), (x, y)) = (at(a), at(b), at(to));
                path.cubic_to(x1, y1, x2, y2, x, y);
            }
            PathCommand::Close => path.close(),
        }
    }
    path.finish()
}

fn png(width: u32, height: u32, pixels: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(pixels).ok()?;
    writer.finish().ok()?;
    Some(out)
}
