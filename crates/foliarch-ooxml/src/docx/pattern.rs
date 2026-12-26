//! Office's preset patterns of 8 by 8 squares.
//!
//! The rules give the images that Word stores next to its patterns, as far as
//! documents in LibreOffice's test suite contain them. The others follow the
//! names and descriptions of `ST_PresetPatternVal` in ECMA-376.

/// Rows of the pattern from the top; the highest bit is the left square.
pub(super) fn preset(name: &str) -> Option<[u8; 8]> {
    let covers = rule(name)?;
    let row = |y| (0..8).fold(0, |row, x| row << 1 | u8::from(covers(x, y)));
    Some([0, 1, 2, 3, 4, 5, 6, 7].map(row))
}

type Rule = fn(i32, i32) -> bool;

/// Whether the square at a column and row has the foreground colour.
fn rule(name: &str) -> Option<Rule> {
    Some(match name {
        "pct5" => |x, y| dots(x, y, 8, 4),
        "pct10" => |x, y| dots(x, y, 8, 2),
        "pct20" => |x, y| dots(x, y, 4, 2),
        "pct25" => |x, y| dots(x, y, 4, 1),
        "pct30" => sparse,
        "pct40" => |x, y| (x + y) % 2 == 0 && !dots(x, y, 8, 4),
        "pct50" => |x, y| (x + y) % 2 == 0,
        "pct60" => |x, y| !sparse(x, y),
        "pct70" => |x, y| !dots(x, y, 4, 1),
        "pct75" => |x, y| !dots(x, y, 4, 2),
        "pct80" => |x, y| !dots(x, y, 8, 2),
        "pct90" => |x, y| !dots(x, y, 8, 4),
        // Word stores the same images for `horz` and `vert`.
        "horz" | "ltHorz" => |_, y| y % 4 == 0,
        "vert" | "ltVert" => |x, _| x % 4 == 0,
        "narHorz" => |_, y| y % 2 == 0,
        "narVert" => |x, _| x % 2 == 0,
        "dkHorz" => |_, y| y % 4 < 2,
        "dkVert" => |x, _| x % 4 < 2,
        "dashHorz" => |x, y| y % 4 == 0 && x / 4 == y / 4,
        "dashVert" => |x, y| x % 4 == 0 && x / 4 == y / 4,
        "upDiag" => |x, y| x + y == 7,
        "dnDiag" => |x, y| x == y,
        "ltUpDiag" => |x, y| (x + y) % 4 == 3,
        "ltDnDiag" => |x, y| (x - y) % 4 == 0,
        "dkUpDiag" => |x, y| (x + y) % 4 >= 2,
        "dkDnDiag" => |x, y| (x - y).rem_euclid(4) < 2,
        "wdUpDiag" => |x, y| (x + y + 2) % 8 < 3,
        "wdDnDiag" => |x, y| (x - y + 1).rem_euclid(8) < 3,
        "dashUpDiag" => |x, y| y < 4 && (x + y) % 4 == 3,
        "dashDnDiag" => |x, y| y < 4 && (x - y) % 4 == 0,
        "diagCross" => |x, y| x == y || x + y == 7,
        "cross" | "lgGrid" => |x, y| x == 0 || y == 0,
        "smGrid" => |x, y| x % 4 == 0 || y % 4 == 0,
        "dotGrid" => |x, y| x == 0 && y % 2 == 0 || y == 0 && x % 2 == 0,
        "smCheck" => |x, y| ((x + 1) / 2 + (y + 1) / 2) % 2 == 0,
        "lgCheck" => |x, y| x / 4 == y / 4,
        "openDmnd" => |x, y| x == y || (x + y) % 8 == 6,
        "dotDmnd" => |x, y| y % 2 == 0 && (x == y || x + y == 8),
        "solidDmnd" => |x, y| (x - 3).abs() + (y - 3).abs() <= 3,
        "zigZag" => |x, y| y % 4 == x.min(7 - x),
        "wave" => |x, y| y % 4 == [1, 0, 0, 1, 2, 3, 3, 2][x as usize & 7],
        "horzBrick" => |x, y| y % 4 == 0 || x % 4 == 0 && x / 4 == y / 4,
        "diagBrick" => |x, y| x + y == 7 || x == y && y >= 4,
        "trellis" => |x, y| y % 2 == 1 || ((x + 1) / 2 + y / 2) % 2 == 0,
        "weave" => |x, y| match x / 4 == y / 4 {
            true => (x + y) % 4 == 3,
            false => (x - y) % 4 == 0,
        },
        "plaid" => |x, y| match y < 4 {
            true => (x + y) % 2 == 0,
            false => x < 4,
        },
        "smConfetti" => |x, y| x == [5, 2, 7, 3, 0, 6, 1, 4][y as usize & 7],
        "lgConfetti" => |x, y| {
            [(0, 0), (4, 1), (2, 3), (6, 4), (0, 5), (4, 6)]
                .iter()
                .any(|(left, top)| (0..2).contains(&(x - left)) && (0..2).contains(&(y - top)))
        },
        "divot" => |x, y| matches!((x, y), (3, 1) | (4, 2) | (3, 3) | (0, 5) | (7, 6) | (0, 7)),
        "shingle" => |x, y| x + y == 7 || y >= 4 && x == 4 + (y - 4) / 2,
        "sphere" => |x, y| {
            let (column, row) = (x % 4, y % 4);
            let corner = column % 3 == 0 && row % 3 == 0;
            x / 4 == y / 4 && !corner && (column, row) != (1, 1)
        },
        _ => return None,
    })
}

/// Single squares, `width` apart in every row that has some. Such rows are
/// `height` apart, and each is shifted by half the width.
fn dots(x: i32, y: i32, width: i32, height: i32) -> bool {
    y % height == 0 && (x + y / height * width / 2) % width == 0
}

/// A chessboard without a quarter of its dark squares.
fn sparse(x: i32, y: i32) -> bool {
    (x + y) % 2 == 0 && !dots(x, y, 4, 2)
}

#[cfg(test)]
mod tests {
    use super::preset;

    /// Images from documents that Word saved.
    #[test]
    fn patterns_match_words_images() {
        let images = [
            ("pct5", [0x80, 0, 0, 0, 0x08, 0, 0, 0]),
            ("ltVert", [0x88; 8]),
            ("dkVert", [0xCC; 8]),
            ("ltHorz", [0xFF, 0, 0, 0, 0xFF, 0, 0, 0]),
            ("ltUpDiag", [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88]),
            ("ltDnDiag", [0x88, 0x44, 0x22, 0x11, 0x88, 0x44, 0x22, 0x11]),
            ("wdUpDiag", [0x83, 0x07, 0x0E, 0x1C, 0x38, 0x70, 0xE0, 0xC1]),
            ("wdDnDiag", [0xC1, 0xE0, 0x70, 0x38, 0x1C, 0x0E, 0x07, 0x83]),
            ("smGrid", [0xFF, 0x88, 0x88, 0x88, 0xFF, 0x88, 0x88, 0x88]),
            ("lgGrid", [0xFF, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80]),
            ("smCheck", [0x99, 0x66, 0x66, 0x99, 0x99, 0x66, 0x66, 0x99]),
            ("openDmnd", [0x82, 0x44, 0x28, 0x10, 0x28, 0x44, 0x82, 0x01]),
        ];
        for (name, rows) in images {
            assert_eq!(preset(name), Some(rows), "{name}");
        }
    }
}
