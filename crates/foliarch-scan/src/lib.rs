//! Reads documents whose pages are finished: pictures and PDF files.
//!
//! Text that a PDF file has is taken from it. Pages that are only pictures go
//! to the reader of `foliarch-ocr`, several at once.

mod pdf;
mod picture;

pub use pdf::{draw_page, import_pdf};
pub use picture::import_picture;

use std::sync::mpsc::sync_channel;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use foliarch_core::scan::{Scan, TextLine};
use foliarch_core::{Error, Limits, Result};
use foliarch_image::Raster;
use foliarch_ocr::Reader;

/// Reads the text of pages. `picture` gives the picture of a page and how many
/// twips are in one of its pixels.
fn read_pages(
    scan: &mut Scan,
    pages: &[usize],
    reader: &Reader,
    limits: &Limits,
    mut picture: impl FnMut(&Scan, usize) -> Result<(Raster, f32)>,
) -> Result<()> {
    let started = Instant::now();
    let workers = reader.threads().min(pages.len()).max(1);
    let (sender, receiver) = sync_channel::<(usize, Raster, f32)>(1);
    let receiver = Mutex::new(receiver);
    let next = || {
        let receiver = receiver.lock().unwrap_or_else(PoisonError::into_inner);
        receiver.recv().ok()
    };
    let work = || {
        let mut out = Ok(Vec::new());
        // After an error the others still have to be taken, or the sender
        // would wait forever.
        while let Some((page, picture, twips)) = next() {
            if let Ok(done) = &mut out {
                match reader.read(&picture) {
                    Ok(lines) => done.push((page, scaled(lines, twips))),
                    Err(error) => out = Err(error),
                }
            }
        }
        out
    };
    let read = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
        let mut send = || {
            for &page in pages {
                if let Some(max) = limits.max_duration
                    && started.elapsed() > max
                {
                    return Err(Error::LimitExceeded {
                        limit: "max_duration (milliseconds)",
                        max: max.as_millis() as u64,
                    });
                }
                let (picture, twips) = picture(scan, page)?;
                if sender.send((page, picture, twips)).is_err() {
                    break;
                }
            }
            Ok(())
        };
        let sent = send();
        drop(sender);
        let mut read = Vec::new();
        for worker in workers {
            let stopped = |_| Error::Recognition("a thread stopped".into());
            read.extend(worker.join().map_err(stopped)??);
        }
        sent.map(|()| read)
    })?;
    for (page, lines) in read {
        if let Some(page) = scan.pages.get_mut(page) {
            page.lines = lines;
        }
    }
    Ok(())
}

fn scaled(mut lines: Vec<TextLine>, factor: f32) -> Vec<TextLine> {
    for line in &mut lines {
        line.start = line.start.map(|v| v * factor);
        line.length *= factor;
        line.height *= factor;
        for word in &mut line.words {
            word.span = word.span.map(|v| v * factor);
        }
    }
    lines
}

fn too_many_pages(limits: &Limits) -> Error {
    Error::LimitExceeded {
        limit: "max_pages",
        max: limits.max_pages as u64,
    }
}
