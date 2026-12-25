//! What the binary documents of Microsoft Office have in common: drawings
//! (MS-ODRAW), and titles and authors.
//!
//! Word, Excel and PowerPoint store shapes and pictures in the same way. What
//! differs is where they put them and how they store their text, which is up to
//! the [`Host`].

pub mod bytes;
mod outline;
mod paint;
mod records;
pub mod summary;

pub use paint::{
    Host, MAX_SIDE, PICTURE, PICTURE_FRAME, Painter, insets, is_across, length, object, shadow,
    text_box, text_direction, turned, upright,
};
pub use records::{
    FILL_COLOR, FILL_SWITCHES, LINE_SWITCHES, Page, Properties, Record, Records, Shape, Store,
    inline, picture_file, stored_picture,
};
