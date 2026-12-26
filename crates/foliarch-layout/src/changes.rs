//! The look of tracked changes.
//!
//! Colours and attributes are the defaults of LibreOffice Writer (MPL-2.0):
//! `modcfg.cxx` and `swmodul1.cxx` in `sw/source/uibase`, `colorcfg.cxx` in
//! `svtools/source/config` and `SwRedlineItr::Seek` in
//! `sw/source/core/text/redlnitr.cxx`.

use foliarch_core::word::{Change, ChangeKind, Color, Rgb, RunProps, Underline, UnderlinePattern};

use crate::display::Item;
use crate::flow::rect;

/// Colours of the authors, in turn.
const AUTHORS: [Rgb; 9] = [
    Rgb(0xC6, 0x92, 0x00),
    Rgb(0x06, 0x46, 0xA2),
    Rgb(0x57, 0x9D, 0x1C),
    Rgb(0x69, 0x2B, 0x9D),
    Rgb(0xC5, 0x00, 0x0B),
    Rgb(0x00, 0x80, 0x80),
    Rgb(0x8C, 0x84, 0x00),
    Rgb(0x35, 0x55, 0x6B),
    Rgb(0xD1, 0x76, 0x00),
];

/// Colour of moved text.
const MOVED: Rgb = Rgb(0x00, 0x80, 0x00);

/// Colour of a list label that shows its old number too.
pub(crate) const RENUMBERED: Rgb = Rgb(0x26, 0x8B, 0xD2);

/// Left edge of the bar beside changed lines, from that of the column.
pub(crate) const BAR: i32 = -(567 / 4);

/// Width of the bar, which LibreOffice draws as thin as possible.
const BAR_WIDTH: i32 = 5;

pub(crate) fn author_color(author: usize) -> Rgb {
    AUTHORS[author % AUTHORS.len()]
}

/// Background of a new or deleted row or cell.
pub(crate) fn background(kind: ChangeKind) -> Rgb {
    match kind.removes() {
        true => Rgb(0xFC, 0xE6, 0xF4),
        false => Rgb(0xE1, 0xF2, 0xFA),
    }
}

/// Makes the formatting of text show its changes.
pub(crate) fn mark<'c>(props: &mut RunProps, changes: impl IntoIterator<Item = &'c Change>) {
    for change in changes {
        let mut color = author_color(change.author);
        let mut underline = |pattern| {
            props.underline = Some(Some(Underline {
                pattern,
                ..Default::default()
            }));
        };
        match change.kind {
            ChangeKind::Inserted => underline(UnderlinePattern::Single),
            ChangeKind::MovedHere => {
                underline(UnderlinePattern::Double);
                color = MOVED;
            }
            ChangeKind::Deleted => {
                props.strike = Some(true);
                props.double_strike = Some(false);
            }
            ChangeKind::MovedAway => {
                props.double_strike = Some(true);
                color = MOVED;
            }
            ChangeKind::Formatted => {
                props.bold = Some(true);
                props.bold_complex = Some(true);
            }
        }
        props.color = Some(Color::Rgb(color));
    }
}

/// The bar beside a line of this height.
pub(crate) fn bar(x: i32, height: i32) -> Item {
    rect(x, 0, BAR_WIDTH, height, Rgb(0, 0, 0))
}
