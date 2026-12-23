//! Turns documents into pages of positioned text, lines and images.

mod borders;
mod canvas;
mod changes;
mod chart;
mod columns;
mod display;
mod drawing;
mod emphasis;
mod flow;
mod fonts;
mod halo;
mod line_ends;
mod lines;
mod math;
mod math_font;
mod math_symbols;
mod numbering;
mod pages;
mod ruby;
mod shape;
mod sheet;
mod symbols;
mod table;
mod text;
mod value_format;
mod warp;

pub use display::{
    Area, Destination, Glyph, GlyphRun, Group, Heading, Item, Layout, Outline, Page, TextMode,
};
pub use fonts::{DocumentFont, Face, FontId, FontLibrary, FontSet};
pub use pages::layout_word;
pub use sheet::{layout_workbook, workbook_text};
pub use text::word_text;
