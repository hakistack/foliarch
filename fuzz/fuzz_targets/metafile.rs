//! Reads arbitrary bytes as an image in a format that Foliarch converts, such as
//! a metafile.
#![no_main]

use foliarch_core::drawing::{CanvasItem, PathCommand};
use foliarch_core::{Diagnostics, Limits};
use foliarch_image::Image;
use libfuzzer_sys::fuzz_target;

/// Backends rely on finite numbers.
fn check(items: &[CanvasItem]) {
    let is_finite = |values: &[f32]| assert!(values.iter().all(|value| value.is_finite()));
    let check_path = |path: &[PathCommand]| {
        for step in path {
            match step {
                PathCommand::Move(p) | PathCommand::Line(p) => is_finite(p),
                PathCommand::Curve(a, b, c) => [a, b, c].into_iter().for_each(|p| is_finite(p)),
                PathCommand::Close => {}
            }
        }
    };
    for item in items {
        match item {
            CanvasItem::Path { path, stroke, .. } => {
                check_path(path);
                is_finite(&[stroke.map_or(0.0, |stroke| stroke.width)]);
            }
            CanvasItem::Label(label) => {
                is_finite(&label.position);
                is_finite(&[label.size, label.width.unwrap_or(0.0)]);
            }
            CanvasItem::Picture(place, _) => is_finite(place),
            CanvasItem::Group {
                transform,
                clip,
                items,
            } => {
                is_finite(transform);
                check_path(clip.as_deref().unwrap_or_default());
                check(items);
            }
            CanvasItem::Halos { items, .. } => check(items),
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_input_bytes: 1 << 20,
        max_image_pixels: 1 << 20,
        ..Limits::default()
    };
    if let Ok(Some(Image::Canvas(canvas))) =
        foliarch_image::read(data, &limits, &mut Diagnostics::default())
    {
        is_sized(canvas.size);
        check(&canvas.items);
    }
});

fn is_sized(size: [f32; 2]) {
    assert!(size.iter().all(|value| value.is_finite() && *value > 0.0));
}
