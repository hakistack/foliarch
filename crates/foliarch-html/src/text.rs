//! The text of a document without its pages.

use std::rc::Rc;

use foliarch_core::{Diagnostics, Limits, Result};
use foliarch_layout::FontLibrary;

use crate::assets::{Assets, Sources};
use crate::boxes::{BoxId, Boxes, Builder, Kind, Known, Marker, OBJECT, Piece};
use crate::css::cascade::Cascade;
use crate::css::style::Style;
use crate::dom::Document;
use crate::render::{read_sheets, sheet_texts};
use crate::watch::Watch;

/// Returns what a document says, with one line for each block and tabs between cells. What
/// style sheets hide is absent, and what they add is there.
pub(crate) fn text(
    html: &str,
    sources: &Sources,
    viewport: [f32; 2],
    fonts: &FontLibrary,
    limits: &Limits,
    watch: &Watch,
) -> Result<(String, Diagnostics)> {
    let document = Document::parse(html, limits)?;
    let mut diagnostics = Diagnostics::default();
    let mut assets = Assets::new(sources, fonts, limits);
    let texts = sheet_texts(&document, html, viewport, &mut assets);
    let sheets = read_sheets(
        &texts,
        document.quirks,
        viewport,
        &mut assets,
        &mut diagnostics,
        watch,
    )?;
    let mut cascade = Cascade::new(&document, &sheets, viewport, watch);
    let mut out = String::new();
    let mut open: Vec<_> = document
        .root_element()
        .map(|root| (root, Rc::new(Style::initial())))
        .into_iter()
        .collect();
    // Elements that are on every page come after the others.
    while let Some((id, parent)) = open.pop() {
        let known = Known::default();
        let builder = Builder::new(
            &document,
            &mut cascade,
            &mut assets,
            &mut diagnostics,
            &known,
        );
        let boxes = builder.element(id, &parent);
        watch.check()?;
        let [header, footer] = boxes.bands.clone();
        // The header is on top of the first page.
        if let Some((id, parent)) = header {
            let builder = Builder::new(
                &document,
                &mut cascade,
                &mut assets,
                &mut diagnostics,
                &known,
            );
            let own = builder.element(id, &parent);
            write(&own, own.root, &mut out);
            end_line(&mut out);
        }
        write(&boxes, boxes.root, &mut out);
        end_line(&mut out);
        open.extend(footer);
        open.extend(boxes.fixed.into_iter().rev());
    }
    diagnostics.extend(assets.found);
    Ok((out, diagnostics))
}

fn end_line(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn write(boxes: &Boxes, id: BoxId, out: &mut String) {
    let own = &boxes.all[id];
    match own.marker.as_deref() {
        Some(Marker::Sign(..)) => out.push_str("• "),
        Some(Marker::Box(marker)) => {
            write(boxes, *marker, out);
            if !out.ends_with([' ', '\n']) {
                out.push(' ');
            }
        }
        None => {}
    }
    match &own.kind {
        Kind::Table(table) => {
            for caption in &table.captions {
                write(boxes, *caption, out);
                end_line(out);
            }
            for row in 0..table.rows.len() {
                let end = table
                    .starts
                    .get(row + 1)
                    .map_or(table.cells.len(), |end| *end);
                let cells = &table.cells[table.starts[row]..end];
                for (index, cell) in cells.iter().enumerate() {
                    let start = out.len();
                    write(boxes, cell.index, out);
                    // A cell can have several lines, but the row goes on after the last one.
                    let end = out[start..].trim_end().len();
                    out.truncate(start + end);
                    if index + 1 < cells.len() {
                        out.push('\t');
                    }
                }
                end_line(out);
            }
        }
        Kind::Inline(line) => {
            let mut apart = Vec::new();
            for (index, (at, piece)) in line.pieces.iter().enumerate() {
                match piece {
                    Piece::Text(..) | Piece::Leader(_) => {
                        let end = line
                            .pieces
                            .get(index + 1)
                            .map_or(line.text.len(), |next| next.0);
                        out.extend(line.text[*at..end].chars().filter(|c| *c != OBJECT));
                    }
                    Piece::Box(id, _) => write(boxes, *id, out),
                    Piece::Float(id) | Piece::Absolute(id) => apart.push(*id),
                    Piece::Open(_) | Piece::Close(_) => {}
                }
            }
            for id in apart {
                end_line(out);
                write(boxes, id, out);
            }
        }
        Kind::Block
        | Kind::Flex
        | Kind::Grid
        | Kind::Columns(_)
        | Kind::Image(_)
        | Kind::Code(_) => {
            for (index, child) in own.children.iter().enumerate() {
                if index > 0 {
                    end_line(out);
                }
                write(boxes, *child, out);
            }
        }
    }
}
