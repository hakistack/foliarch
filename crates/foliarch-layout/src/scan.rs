//! Pages that are finished pictures.

use std::collections::HashMap;

use foliarch_core::drawing::Picture;
use foliarch_core::scan::{LineGap, Orientation, PagePicture, Scan, TextLine, TextWord};
use foliarch_core::word::Rgb;
use foliarch_core::{DiagnosticKind, Diagnostics, Result};

use crate::display::{Area, GlyphRun, Group, Item, Layout, Page, TextMode};
use crate::fonts::{FontLibrary, FontSet};

/// Font size compared with the height of a line.
const FONT_SIZE: f32 = 0.8;
/// How far the baseline is below the middle of the letters, in font sizes.
const BASELINE: f32 = 0.3;

/// Puts the text of pages where it is in their pictures, invisible, so that it
/// can be found and copied.
///
/// # Errors
///
/// Fails if no font can be used.
pub fn layout_scan<'l>(scan: &Scan, library: &'l FontLibrary) -> Result<(Layout<'l>, Diagnostics)> {
    let mut diagnostics = Diagnostics::default();
    if scan.has_extras {
        diagnostics.report(
            DiagnosticKind::Unsupported,
            "pdf.extras",
            "what the PDF file has beside its pages was left out: links, comments, forms, bookmarks or protection",
        );
    }
    let mut fonts = FontSet::new(library, HashMap::new());
    let mut pages = Vec::new();
    for page in &scan.pages {
        let [width, height] = page.size;
        let area = Area {
            x: 0.0,
            y: 0.0,
            width: width.0 as f32,
            height: height.0 as f32,
        };
        let (picture, has_text) = match &page.picture {
            PagePicture::File(file, orientation) => {
                let picture = Picture {
                    data: file.clone(),
                    crop: [0.0; 4],
                    mirror: [false; 2],
                };
                (turned(area, picture, *orientation), false)
            }
            PagePicture::Pdf {
                file,
                index,
                has_text,
            } => (Item::PdfPage(area, file.clone(), *index), *has_text),
        };
        let mut items = vec![picture];
        if !has_text {
            items.extend(page.lines.iter().map(|line| hidden(line, &mut fonts)));
        }
        pages.push(Page {
            number: pages.len() as u32 + 1,
            width,
            height,
            items,
        });
    }
    let layout = Layout {
        pages,
        fonts,
        headings: Vec::new(),
        bookmarks: HashMap::new(),
        structure: None,
    };
    Ok((layout, diagnostics))
}

/// A picture that is upright when it fills the area.
fn turned(area: Area, mut picture: Picture, orientation: Orientation) -> Item {
    picture.mirror[0] ^= orientation.is_mirrored;
    let quarters = orientation.quarters % 4;
    if quarters == 0 {
        return Item::Image(area, picture);
    }
    let (width, height) = match quarters {
        2 => (area.width, area.height),
        _ => (area.height, area.width),
    };
    let middle = [area.width / 2.0, area.height / 2.0];
    let lying = Area {
        x: middle[0] - width / 2.0,
        y: middle[1] - height / 2.0,
        width,
        height,
    };
    let items = vec![Item::Image(lying, picture)];
    Item::Group(Group::turned(items, f32::from(quarters) * 90.0, middle))
}

/// The words of a line, each as wide as in the picture.
fn hidden(line: &TextLine, fonts: &mut FontSet) -> Item {
    let [x, y] = line.start;
    let size = line.height * FONT_SIZE;
    let mut items = Vec::new();
    for word in &line.words {
        word_runs(
            word,
            size,
            &mut |start, mut run| {
                run.x = x + start;
                run.y = y + BASELINE * size;
                items.push(Item::Text(run));
            },
            fonts,
        );
    }
    Item::Group(Group::turned(items, line.angle, line.start))
}

/// Runs of letters of a word that are in the same font, with their distance
/// from the start of the line.
fn word_runs(word: &TextWord, size: f32, add: &mut impl FnMut(f32, GlyphRun), fonts: &mut FontSet) {
    // Programs that copy text need the space.
    let text = format!("{} ", word.text);
    let mut runs: Vec<GlyphRun> = Vec::new();
    for (at, c) in text.char_indices() {
        let current = runs.last().map(|run| run.font);
        let has_glyph = |font: &_| fonts.get(*font).face.has_glyph(c);
        let font = current
            .filter(has_glyph)
            .or_else(|| fonts.fallback(c, false, false));
        let Some((font, mut glyph)) = font.or(current).and_then(|font| {
            let face = &fonts.get(font).face;
            Some((font, face.glyph(c).or_else(|| face.glyph('?'))?))
        }) else {
            continue;
        };
        glyph.text = at..at + c.len_utf8();
        if current != Some(font) {
            runs.push(GlyphRun {
                font,
                size,
                color: Rgb(0, 0, 0),
                x: 0.0,
                y: 0.0,
                text: text.as_str().into(),
                glyphs: Vec::new(),
                upright: false,
                stretch: 1.0,
                mode: TextMode::Hidden,
            });
        }
        if let Some(run) = runs.last_mut() {
            run.glyphs.push(glyph);
        }
    }
    let natural = |run: &GlyphRun| {
        let letters = run
            .glyphs
            .iter()
            .filter(|glyph| glyph.text.end < text.len());
        letters.map(|glyph| glyph.advance).sum::<f32>() * size
    };
    let whole: f32 = runs.iter().map(natural).sum();
    let [mut start, end] = word.span;
    let stretch = ((end - start) / whole.max(1.0)).clamp(0.05, 20.0);
    for mut run in runs {
        let width = natural(&run) * stretch;
        run.stretch = stretch;
        for glyph in &mut run.glyphs {
            glyph.advance *= stretch;
        }
        add(start, run);
        start += width;
    }
}

/// The text of the pages in reading order. Parts of a row are separated by
/// tabs, paragraphs by empty lines and pages by form feeds.
pub fn scan_text(scan: &Scan) -> String {
    let mut out = String::new();
    for (index, page) in scan.pages.iter().enumerate() {
        if index > 0 {
            out.push('\u{C}');
        }
        for (index, line) in page.lines.iter().enumerate() {
            out.push_str(match line.gap {
                _ if index == 0 => "",
                LineGap::Row => "\t",
                LineGap::Line => "\n",
                LineGap::Block => "\n\n",
            });
            for (index, word) in line.words.iter().enumerate() {
                if index > 0 {
                    out.push(' ');
                }
                out.push_str(&word.text);
            }
        }
        if !page.lines.is_empty() {
            out.push('\n');
        }
    }
    out
}
