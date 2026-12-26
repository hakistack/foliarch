//! Metafiles: EMF, EMF+ and WMF of Windows and those of StarView.

mod emf;
mod emfplus;
mod gdi;
mod geometry;
mod gradient;
mod image;
mod objects;
mod pen;
mod scene;
mod svm;
mod text;
mod wmf;

use foliarch_core::drawing::{Canvas, CanvasItem};
use foliarch_core::{DiagnosticKind, Diagnostics};

use emf::Kind;
use geometry::{Matrix, Point, Rect, limited};
use scene::{Clip, Scene};

/// Deepest nesting of metafiles in metafiles.
const MAX_DEPTH: usize = 4;

/// Reads a metafile; `None` means that the data is something else.
pub fn read(
    data: &[u8],
    max_pixels: u64,
    diagnostics: &mut Diagnostics,
) -> Option<Result<Canvas, String>> {
    let draw = |kind: Kind| {
        let mut problems = Diagnostics::default();
        let mut scene = Scene::new(max_pixels, &mut problems);
        let size = draw(data, kind, 0, &mut scene)?;
        let items = scene.finish();
        let canvas = size.map(|[width, height]| Canvas {
            size: [width, height].map(limited),
            items: match items.is_empty() {
                true => items,
                false => vec![framed([width, height], Matrix::IDENTITY, items)],
            },
        });
        Some((canvas, problems))
    };
    let dropped = |problems: &Diagnostics| {
        let unsupported = |kind| kind == DiagnosticKind::Unsupported;
        problems.iter().filter(|d| unsupported(d.kind)).count()
    };
    let mut best = draw(Kind::Plus)?;
    // Some files have the same drawing twice.
    if dropped(&best.1) > 0
        && emf::is_dual(data)
        && let Some(plain) = draw(Kind::Plain)
        && plain
            .0
            .as_ref()
            .is_ok_and(|canvas| !canvas.items.is_empty())
        && dropped(&plain.1) < dropped(&best.1)
    {
        best = plain;
    }
    let (canvas, problems) = best;
    diagnostics.extend(problems);
    Some(canvas)
}

/// Draws a metafile and returns its size, or `None` if the data is something
/// else.
fn draw(data: &[u8], kind: Kind, depth: usize, scene: &mut Scene) -> Option<Result<Point, String>> {
    if emf::is_emf(data) {
        Some(emf::read(data, kind, depth, scene))
    } else if wmf::is_wmf(data) {
        Some(wmf::read(data, kind, depth, scene))
    } else if svm::is_svm(data) {
        Some(svm::read(data, depth, scene))
    } else {
        None
    }
}

/// Draws a metafile over the unit square that is mapped by `matrix`.
fn draw_nested(data: &[u8], depth: usize, clip: &Clip, matrix: &Matrix, scene: &mut Scene) {
    if depth >= MAX_DEPTH {
        return scene.dropped("metafiles are nested too deeply; the inner ones were left out");
    }
    /// Bytes that take as much time as one step.
    const BYTES_PER_STEP: usize = 16;
    if !scene.charge(data.len() / BYTES_PER_STEP) {
        return;
    }
    let (size, items) = scene.apart(|scene| draw(data, Kind::Plus, depth + 1, scene));
    let Some(Ok([width, height])) = size else {
        return scene.dropped("a metafile inside another one is damaged");
    };
    let unit = Matrix::scale(1.0 / width, 1.0 / height).then(matrix);
    scene.add(clip, framed([width, height], unit, items));
}

/// Hides what is outside of the frame of a drawing.
fn framed([width, height]: Point, matrix: Matrix, items: Vec<CanvasItem>) -> CanvasItem {
    CanvasItem::Group {
        transform: matrix.to_f32(),
        clip: Some(Rect::new(0.0, 0.0, width, height).path()),
        items,
    }
}
