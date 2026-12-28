//! What images become, and that damaged ones do no harm.
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed setup fails the test"
)]

use foliarch_core::drawing::{Canvas, CanvasItem, Label, Paint, PathCommand};
use foliarch_core::word::Rgb;
use foliarch_core::{DiagnosticKind, Diagnostics, Limits};
use foliarch_image::{Image, read};

const RED: u32 = 0x0000_00FF;

fn longs(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn shorts(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn record(kind: u32, content: &[u8]) -> Vec<u8> {
    let mut content = content.to_vec();
    content.resize(content.len().next_multiple_of(4), 0);
    let mut out = kind.to_le_bytes().to_vec();
    out.extend((content.len() as u32 + 8).to_le_bytes());
    out.extend(content);
    out
}

/// An enhanced metafile of 100 by 50 mm on a device with 10 pixels per
/// millimetre.
fn emf(records: &[Vec<u8>]) -> Vec<u8> {
    let mut header = longs(&[0, 0, 1000, 500, 0, 0, 10_000, 5000]);
    header.extend(b" EMF");
    header.extend(longs(&[0x10000, 0, 0, 1, 0, 0, 0, 1000, 1000, 100, 100]));
    let mut out = record(1, &header);
    out.extend(records.concat());
    out.extend(record(14, &longs(&[0, 0, 20])));
    out
}

/// Records that make a unit 100 hundredths of a millimetre.
fn mapping() -> Vec<u8> {
    let mode = record(17, &longs(&[8]));
    let window = record(9, &longs(&[100, 50]));
    let viewport = record(11, &longs(&[1000, 500]));
    [mode, window, viewport].concat()
}

fn red_brush() -> Vec<u8> {
    let create = record(39, &longs(&[1, 0, RED as i32, 0]));
    [create, record(37, &longs(&[1]))].concat()
}

fn no_pen() -> Vec<u8> {
    record(37, &0x8000_0008_u32.to_le_bytes())
}

/// A triangle with the corners (10, 10), (50, 10) and (50, 20).
fn triangle() -> Vec<u8> {
    let mut content = longs(&[0, 0, 0, 0, 3]);
    content.extend(shorts(&[10, 10, 50, 10, 50, 20]));
    record(86, &content)
}

fn text(at: [i32; 2], text: &str, distances: &[i32]) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let size = (units.len() * 2).next_multiple_of(4) as i32;
    let mut content = longs(&[0, 0, 0, 0, 2]);
    content.extend(floats(&[1.0, 1.0]));
    content.extend(longs(&at));
    content.extend(longs(&[
        units.len() as i32,
        76,
        0x100,
        0,
        0,
        0,
        0,
        76 + size,
    ]));
    content.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    content.resize(68 + size as usize, 0);
    content.extend(longs(distances));
    record(84, &content)
}

fn drawing() -> Vec<u8> {
    let font = {
        let mut content = longs(&[2, -8, 0, 0, 0, 400, 0, 0]);
        content.extend("Arial".encode_utf16().flat_map(u16::to_le_bytes));
        content.resize(100, 0);
        [record(82, &content), record(37, &longs(&[2]))].concat()
    };
    emf(&[
        mapping(),
        red_brush(),
        no_pen(),
        triangle(),
        font,
        record(22, &longs(&[24])),
        text([20, 30], "abc", &[4, 4, 4]),
    ])
}

fn convert(data: &[u8]) -> (Result<Option<Image>, String>, Diagnostics) {
    let mut diagnostics = Diagnostics::default();
    let image = read(data, &Limits::default(), &mut diagnostics);
    (image, diagnostics)
}

fn canvas(data: &[u8]) -> (Canvas, Diagnostics) {
    match convert(data) {
        (Ok(Some(Image::Canvas(canvas))), diagnostics) => (canvas, diagnostics),
        (other, _) => panic!("not a drawing: {other:?}"),
    }
}

/// All items outside of groups. Their transformations must not matter.
fn flat(items: &[CanvasItem]) -> Vec<&CanvasItem> {
    let flat = items.iter().flat_map(|item| match item {
        CanvasItem::Group {
            transform, items, ..
        } => {
            assert_eq!(*transform, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            flat(items)
        }
        item => vec![item],
    });
    flat.collect()
}

fn assert_finite(items: &[CanvasItem]) {
    let check = |values: &[f32]| assert!(values.iter().all(|value| value.is_finite()));
    let check_path = |path: &[PathCommand]| {
        for step in path {
            match step {
                PathCommand::Move(p) | PathCommand::Line(p) => check(p),
                PathCommand::Curve(a, b, c) => check(&[*a, *b, *c].concat()),
                PathCommand::Close => {}
            }
        }
    };
    for item in items {
        match item {
            CanvasItem::Path { path, stroke, .. } => {
                check_path(path);
                check(&[stroke.map_or(0.0, |stroke| stroke.width)]);
            }
            CanvasItem::Label(label) => {
                check(&label.position);
                check(&[label.size, label.width.unwrap_or(0.0)]);
            }
            CanvasItem::Picture(place, _) => check(place),
            CanvasItem::Group {
                transform,
                clip,
                items,
            } => {
                check(transform);
                check_path(clip.as_deref().unwrap_or_default());
                assert_finite(items);
            }
            CanvasItem::Halos { items, .. } => assert_finite(items),
        }
    }
}

fn corners(item: &CanvasItem) -> Vec<[f32; 2]> {
    let CanvasItem::Path { path, .. } = item else {
        panic!("not a path: {item:?}");
    };
    let ends = path.iter().filter_map(|step| match step {
        PathCommand::Move(p) | PathCommand::Line(p) => Some(*p),
        _ => None,
    });
    ends.collect()
}

fn color(item: &CanvasItem) -> &Paint {
    match item {
        CanvasItem::Path {
            fill: Some(fill), ..
        } => &fill.paint,
        item => panic!("not filled: {item:?}"),
    }
}

fn label(item: &CanvasItem) -> &Label {
    match item {
        CanvasItem::Label(label) => label,
        item => panic!("not text: {item:?}"),
    }
}

/// Pixels of a PNG file with three channels.
fn pixels(image: Result<Option<Image>, String>) -> Vec<u8> {
    let Ok(Some(Image::File(data))) = image else {
        panic!("not a file: {image:?}");
    };
    let decoder = png::Decoder::new(std::io::Cursor::new(data));
    let mut reader = decoder.read_info().unwrap();
    let mut out = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut out).unwrap();
    out.truncate(frame.buffer_size());
    out
}

#[test]
fn window_and_viewport_place_a_filled_polygon_and_text() {
    let (canvas, diagnostics) = canvas(&drawing());
    assert_eq!(canvas.size, [10_000.0, 5000.0]);
    let items = flat(&canvas.items);
    let [polygon, text] = items.as_slice() else {
        panic!("not two items: {items:?}");
    };
    let expected = [[1000.0, 1000.0], [5000.0, 1000.0], [5000.0, 2000.0]];
    assert_eq!(corners(polygon), expected);
    assert_eq!(*color(polygon), Paint::Solid(Rgb(255, 0, 0)));

    let label = label(text);
    assert_eq!((label.text.as_str(), label.size), ("abc", 800.0));
    assert_eq!(label.position, [2000.0, 3000.0]);
    assert_eq!(label.width, Some(1200.0));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn a_restored_state_has_the_old_mapping_and_no_clip() {
    let shift = {
        let mut content = floats(&[1.0, 0.0, 0.0, 1.0, 20.0, 10.0]);
        content.extend(longs(&[2]));
        record(36, &content)
    };
    let (canvas, _) = canvas(&emf(&[
        mapping(),
        red_brush(),
        no_pen(),
        record(33, &[]),
        record(30, &longs(&[0, 0, 31, 21])),
        shift,
        triangle(),
        record(34, &longs(&[-1])),
        triangle(),
    ]));
    let starts: Vec<_> = flat(&canvas.items).into_iter().map(corners).collect();
    assert_eq!(starts[0][0], [3000.0, 2000.0]);
    assert_eq!(starts[1][0], [1000.0, 1000.0]);
    let CanvasItem::Group { items, .. } = &canvas.items[0] else {
        panic!("a drawing hides what is outside of its frame");
    };
    let [CanvasItem::Group { clip, .. }, CanvasItem::Path { .. }] = items.as_slice() else {
        panic!("only the first polygon has a clip: {items:?}");
    };
    let edge = PathCommand::Line([3000.0, 2000.0]);
    assert!(clip.as_ref().unwrap().contains(&edge));
}

#[test]
fn a_placeable_metafile_has_the_size_in_its_header() {
    let record = |function: u16, content: &[i16]| {
        let mut out = (content.len() as u32 + 3).to_le_bytes().to_vec();
        out.extend(function.to_le_bytes());
        out.extend(shorts(content));
        out
    };
    let mut file = vec![0xD7, 0xCD, 0xC6, 0x9A];
    file.extend(shorts(&[0, 0, 0, 1000, 500, 1000, 0, 0, 0]));
    file.extend(shorts(&[1, 9, 0x300, 0, 0, 2, 0, 0, 0]));
    file.extend(record(0x020B, &[0, 0]));
    file.extend(record(0x020C, &[500, 1000]));
    file.extend(record(0x02FC, &[0, 0x00FF, 0, 0]));
    file.extend(record(0x012D, &[0]));
    file.extend(record(0x0324, &[3, 0, 0, 500, 0, 500, 250]));
    file.extend(record(0, &[]));
    let (canvas, diagnostics) = canvas(&file);
    assert_eq!(canvas.size, [2540.0, 1270.0]);
    let items = flat(&canvas.items);
    let expected = [[0.0, 0.0], [1270.0, 0.0], [1270.0, 635.0]];
    assert_eq!(corners(items[0]), expected);
    assert_eq!(*color(items[0]), Paint::Solid(Rgb(255, 0, 0)));
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn emf_plus_records_are_drawn() {
    let plus = |kind: u16, flags: u16, content: &[u8]| {
        let mut out = [kind.to_le_bytes(), flags.to_le_bytes()].concat();
        out.extend((content.len() as u32 + 12).to_le_bytes());
        out.extend((content.len() as u32).to_le_bytes());
        out.extend(content);
        out
    };
    let mut fill = 0xFF00_FF00_u32.to_le_bytes().to_vec();
    fill.extend(longs(&[1]));
    fill.extend(floats(&[10.0, 20.0, 30.0, 40.0]));
    let records = [
        plus(0x4001, 0, &longs(&[0, 0, 254, 254])),
        plus(0x402E, 0, &floats(&[2.0, 2.0])),
        plus(0x400A, 0x8000, &fill),
        plus(0x4002, 0, &[]),
    ]
    .concat();
    let mut comment = longs(&[records.len() as i32 + 4]);
    comment.extend(b"EMF+");
    comment.extend(records);
    let (canvas, _) = canvas(&emf(&[record(70, &comment)]));
    let items = flat(&canvas.items);
    assert_eq!(corners(items[0])[0], [200.0, 400.0]);
    assert_eq!(corners(items[0])[2], [800.0, 1200.0]);
    assert_eq!(*color(items[0]), Paint::Solid(Rgb(0, 255, 0)));
}

/// A StarView metafile of 100 by 50 mm whose unit is a millimetre.
fn svm(records: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let part = |version: u16, content: &[u8]| {
        let mut out = version.to_le_bytes().to_vec();
        out.extend((content.len() as u32).to_le_bytes());
        out.extend(content);
        out
    };
    // Millimetres, without an origin or a scale.
    let mode = [shorts(&[2]), longs(&[0, 0, 1, 1, 1, 1]), vec![1]].concat();
    let mut header = longs(&[0]);
    header.extend(part(1, &mode));
    header.extend(longs(&[100, 50, records.len() as i32]));
    let mut out = b"VCLMTF".to_vec();
    out.extend(part(1, &header));
    for (kind, content) in records {
        out.extend(kind.to_le_bytes());
        out.extend(part(1, content));
    }
    out
}

#[test]
fn starview_metafiles_are_drawn_in_their_unit() {
    // A line colour that is off, blue as the fill, and a rectangle whose fill
    // is black again after the state is restored.
    let rect = (103, longs(&[10, 10, 49, 19]));
    let file = svm(&[
        (132, [vec![0; 4], vec![0]].concat()),
        (133, vec![0, 0, 0, 0, 1]),
        (139, shorts(&[2])),
        (133, vec![255, 0, 0, 0, 1]),
        rect.clone(),
        (140, Vec::new()),
        rect,
    ]);
    let (canvas, diagnostics) = canvas(&file);
    assert_eq!(canvas.size, [10_000.0, 5000.0]);
    let items = flat(&canvas.items);
    let [first, second] = items.as_slice() else {
        panic!("not two items: {items:?}");
    };
    assert_eq!(*color(first), Paint::Solid(Rgb(0, 0, 255)));
    assert_eq!(*color(second), Paint::Solid(Rgb(0, 0, 0)));
    let near =
        |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() <= 100.0 && (a[1] - b[1]).abs() <= 100.0;
    let points = corners(first);
    assert!(near(points[0], [1000.0, 1000.0]), "{points:?}");
    assert!(
        points.iter().any(|p| near(*p, [5000.0, 2000.0])),
        "{points:?}"
    );
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    // Damage never does harm.
    for position in 0..file.len() {
        for value in [0, 1, 0x7F, 0xFF] {
            let mut damaged = file.clone();
            damaged[position] = value;
            if let (Ok(Some(Image::Canvas(canvas))), _) = convert(&damaged) {
                assert_finite(&canvas.items);
            }
        }
        _ = convert(&file[..position]);
    }
}

#[test]
fn records_without_support_are_reported() {
    let (_, diagnostics) = canvas(&emf(&[record(53, &longs(&[0, 0, 0, 0]))]));
    let found: Vec<_> = diagnostics.iter().map(|d| (d.kind, d.code)).collect();
    assert_eq!(found, [(DiagnosticKind::Unsupported, "image.metafile")]);
}

#[test]
fn bitmaps_become_png_files() {
    // Two rows, the lower one first, each padded to four bytes.
    let mut bmp = b"BM".to_vec();
    bmp.extend(longs(&[0, 0, 54, 40, 1, 2]));
    bmp.extend(shorts(&[1, 24]));
    bmp.extend(longs(&[0; 6]));
    bmp.extend([1, 2, 3, 0, 4, 5, 6, 0]);
    assert_eq!(pixels(convert(&bmp).0), [6, 5, 4, 3, 2, 1]);
}

#[test]
fn tiff_images_with_a_palette_become_png_files() {
    let entry = |tag: u16, kind: u16, count: u32, value: u32| {
        let mut out = [tag.to_le_bytes(), kind.to_le_bytes()].concat();
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
        out
    };
    // Header, two pages of 9 entries with a link, palette of two colours, pixels.
    let page = 2 + 9 * 12 + 4;
    let palette = 8 + 2 * page;
    let mut tiff = b"II\x2A\0\x08\0\0\0".to_vec();
    // The first page shows its numbers as shades of gray.
    for (meaning, next) in [(1, 8 + page), (3, 0)] {
        tiff.extend([9, 0]);
        for (tag, kind, count, value) in [
            (256, 3, 1, 2),
            (257, 3, 1, 1),
            (258, 3, 1, 1),
            (259, 3, 1, 1),
            (262, 3, 1, meaning),
            (273, 4, 1, palette + 12),
            (277, 3, 1, 1),
            (279, 4, 1, 1),
            (320, 3, 6, palette),
        ] {
            tiff.extend(entry(tag, kind, count, value));
        }
        tiff.extend(next.to_le_bytes());
    }
    tiff.extend(shorts(&[0x1000, 0x2000, 0x3000, 0x4000, 0x5000, 0x6000]));
    tiff.push(0b0100_0000);
    let expected = [0x10, 0x30, 0x50, 0x20, 0x40, 0x60];
    let last = foliarch_image::page(&tiff, 1, 100).unwrap().unwrap();
    assert_eq!(pixels(Ok(Some(Image::File(last.file)))), expected);
    assert_eq!(pixels(convert(&tiff).0), [0, 255]);
    // The file starts with the second page.
    tiff[4..8].copy_from_slice(&(8 + page).to_le_bytes());
    assert_eq!(pixels(convert(&tiff).0), expected);
}

#[test]
fn images_with_too_many_pixels_are_refused() {
    let mut bmp = b"BM".to_vec();
    bmp.extend(longs(&[0, 0, 54, 40, 40_000, 40_000]));
    bmp.extend(shorts(&[1, 24]));
    bmp.extend(longs(&[0; 6]));
    assert!(convert(&bmp).0.is_err());
}

#[test]
fn other_formats_are_left_alone() {
    for data in [&b""[..], b"\x89PNG\r\n\x1A\n", b"GIF89a", b"text"] {
        assert_eq!(convert(data).0, Ok(None));
    }
}

#[test]
fn a_file_that_is_cut_off_keeps_its_start() {
    let file = drawing();
    for length in 0..file.len() {
        let (image, diagnostics) = convert(&file[..length]);
        if let Ok(Some(Image::Canvas(canvas))) = image {
            assert_finite(&canvas.items);
            // The size of the record at the end does not matter.
            assert!(!diagnostics.is_empty() || length > file.len() - 20);
        }
    }
    let (canvas, _) = canvas(&file[..file.len() - 24]);
    assert_eq!(flat(&canvas.items).len(), 1);
}

#[test]
fn damaged_bytes_do_no_harm() {
    let file = drawing();
    for position in 0..file.len() {
        for value in [0, 1, 0x7F, 0x80, 0xFF] {
            let mut damaged = file.clone();
            damaged[position] = value;
            if let (Ok(Some(Image::Canvas(canvas))), _) = convert(&damaged) {
                assert_finite(&canvas.items);
            }
        }
    }
}
