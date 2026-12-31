//! Turns documents into pages of positioned text, lines and images.

mod borders;
mod canvas;
mod changes;
mod chart;
mod columns;
mod diagram;
mod display;
mod drawing;
mod drawing_table;
mod emphasis;
mod flow;
mod fonts;
mod halo;
mod insert;
mod line_ends;
mod lines;
mod math;
mod math_font;
mod math_symbols;
mod numbering;
mod pages;
mod plain;
mod reading;
mod ruby;
mod scan;
mod shape;
mod sheet;
mod slide;
pub mod structure;
mod symbols;
mod table;
mod text;
mod warp;

pub use display::{
    Area, Destination, Glyph, GlyphRun, Group, Heading, Item, Layout, Outline, Page, PageSink,
    Tagged, TextMode,
};
pub use fonts::{DocumentFont, Face, FontId, FontLibrary, FontSet};
pub use halo::{PIXEL_BUDGET, add_halos};
pub use insert::{Inserts, SheetPart, SheetRow, SheetView};
pub use pages::{layout_word, layout_word_to};
pub use plain::{FontMetrics, ShapeStyle};
pub use reading::{read_structure, slides_language};
pub use scan::{layout_scan, scan_html, scan_text};
pub use sheet::{layout_workbook, layout_workbook_to, workbook_text};
pub use slide::layout_presentation;
pub use text::{presentation_text, word_text};
