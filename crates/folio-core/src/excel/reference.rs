//! References to cells, and places on a sheet.

use crate::Twips;
use crate::sheet::{CellPoint, CellRange, ColumnWidth, MAX_COLUMNS, MAX_ROWS, ObjectPlace, Sheet};

/// Keeps a length of a damaged file in a range that is safe to calculate with.
fn limited(length: Twips) -> Twips {
    length.clamp(Twips(-0x20000), Twips(0x20000))
}

/// Reads a reference such as `B7`, `$B$7`, `B` or `7` into row and column.
pub fn reference(text: &str) -> Option<(Option<u32>, Option<u32>)> {
    let text = text.trim();
    let (mut row, mut column) = (0u32, 0u32);
    let mut digits = false;
    for c in text.chars().filter(|c| *c != '$') {
        match c {
            'A'..='Z' | 'a'..='z' if !digits => {
                let letter = u32::from(c.to_ascii_uppercase()) - u32::from('A') + 1;
                column = column.checked_mul(26)?.checked_add(letter)?;
            }
            '0'..='9' => {
                digits = true;
                row = row.checked_mul(10)?.checked_add(u32::from(c) - 48)?;
            }
            _ => return None,
        }
    }
    if digits && row == 0 || row > MAX_ROWS || column > MAX_COLUMNS || row + column == 0 {
        return None;
    }
    Some((row.checked_sub(1), column.checked_sub(1)))
}

/// Reads an area such as `A1:C5`, `A:C` or `B2`.
pub fn range(text: &str) -> Option<CellRange> {
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    let (first, last) = (reference(first)?, reference(last)?);
    let (top, bottom) = (first.0.unwrap_or(0), last.0.unwrap_or(MAX_ROWS - 1));
    let (left, right) = (first.1.unwrap_or(0), last.1.unwrap_or(MAX_COLUMNS - 1));
    Some(CellRange {
        left: left.min(right),
        top: top.min(bottom),
        right: left.max(right),
        bottom: top.max(bottom),
    })
}

/// Applies the names that say what is printed.
pub fn apply_name(name: Option<&str>, text: &str, sheet: &mut Sheet) {
    let areas = areas(text);
    let print = &mut sheet.print;
    match name {
        Some("_xlnm.Print_Area") => print.areas = areas,
        Some("_xlnm.Print_Titles") => {
            for area in areas {
                if area.right == MAX_COLUMNS - 1 {
                    print.repeated_rows = Some((area.top, area.bottom));
                } else if area.bottom == MAX_ROWS - 1 {
                    print.repeated_columns = Some((area.left, area.right));
                }
            }
        }
        _ => {}
    }
}

/// Reads areas such as `'A, B'!$A$1:$C$5,Sheet2!$A:$B`.
pub fn areas(text: &str) -> Vec<CellRange> {
    list(text)
        .filter_map(|area| range(area.rsplit('!').next()?))
        .collect()
}

/// Divides a list at its commas, except those in quoted names.
pub(super) fn list(text: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    text.split(move |c: char| {
        quoted ^= c == '\'';
        c == ',' && !quoted
    })
}

/// Whether an object starts to the left of or above the first cell. Calc leaves
/// those out, too.
pub fn is_before_sheet(place: &ObjectPlace) -> bool {
    match place {
        ObjectPlace::Between(from, _) | ObjectPlace::At(from, _) => {
            from.column == 0 && from.x < Twips::ZERO || from.row == 0 && from.y < Twips::ZERO
        }
        ObjectPlace::Shares(..) => false,
        ObjectPlace::Fixed(x, y) => *x < Twips::ZERO || *y < Twips::ZERO,
    }
}

/// About how large the area between two positions is. Only the layout knows
/// the size exactly, because it depends on fonts, but shapes on top of a chart
/// need one now.
pub fn usual_size(sheet: &Sheet, from: CellPoint, to: CellPoint) -> [Twips; 2] {
    // A digit of Calibri with 11 points is seven pixels wide.
    let width = |column| {
        let span = sheet
            .columns
            .iter()
            .find(|c| (c.first..=c.last).contains(&column));
        if span.is_some_and(|span| span.hidden) {
            return 0;
        }
        match span
            .and_then(|span| span.width)
            .unwrap_or(sheet.default_width)
        {
            ColumnWidth::Digits(digits) => (digits * 105.0) as i32,
            ColumnWidth::Content(digits) => (digits * 105.0) as i32 + 75,
            ColumnWidth::Length(length) => length.0,
            ColumnWidth::Fitted => 0,
        }
    };
    let height = |row| {
        let row = sheet.rows.get(&row).unwrap_or(&sheet.default_row);
        if row.hidden {
            0
        } else {
            row.height.unwrap_or(Twips(300)).0
        }
    };
    // No object is larger than this many cells.
    let across = (from.column..to.column).take(1000).map(width).sum::<i32>();
    let down = (from.row..to.row).take(5000).map(height).sum::<i32>();
    [
        limited(Twips(across) - from.x + to.x).max(Twips(1)),
        limited(Twips(down) - from.y + to.y).max(Twips(1)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_have_letters_before_digits() {
        assert_eq!(reference("A1"), Some((Some(0), Some(0))));
        assert_eq!(
            reference("$XFD$1048576"),
            Some((Some(1_048_575), Some(16_383)))
        );
        assert_eq!(reference("AA"), Some((None, Some(26))));
        assert_eq!(reference("12"), Some((Some(11), None)));
        for bad in ["", "A0", "1A", "XFE1", "A1048577", "ZZZZZZZZZZZZ1", "#REF!"] {
            assert_eq!(reference(bad), None, "{bad}");
        }
        let area = |left, top, right, bottom| CellRange {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(range("C5:B2"), Some(area(1, 1, 2, 4)));
        assert_eq!(range("$A:$B"), Some(area(0, 0, 1, MAX_ROWS - 1)));
    }

    #[test]
    fn names_of_sheets_can_contain_commas() {
        let found = areas("'A, B!'!$A$1:$C$5,Sheet2!$B:$B,#REF!");
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].right, found[0].bottom), (2, 4));
        assert_eq!((found[1].left, found[1].top), (1, 0));
    }
}
