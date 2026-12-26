//! What the workbooks of Excel have in common, whatever their format.
//!
//! Colours, line widths and the shades that stand for fill patterns follow
//! LibreOffice's `sc/source/filter/oox/stylesbuffer.cxx`, and the number
//! formats that files refer to by number are those of
//! `numberformatsbuffer.cxx` for English (MPL-2.0).

mod control;
mod header;
mod reference;
mod source;

pub use control::{Control, ControlKind};
pub use header::{HEADER_SIDES, HeaderFacts, margin_text};
pub use reference::{apply_name, areas, is_before_sheet, range, reference, usual_size};
pub use source::{CellData, Cells, Point, Source};

use crate::Twips;
use crate::word::{Border, BorderStyle, Rgb};

/// Colours that files refer to by number. The first eight occur twice.
const PALETTE: [u32; 56] = [
    0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0x800000,
    0x008000, 0x000080, 0x808000, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0x9999FF, 0x993366,
    0xFFFFCC, 0xCCFFFF, 0x660066, 0xFF8080, 0x0066CC, 0xCCCCFF, 0x000080, 0xFF00FF, 0xFFFF00,
    0x00FFFF, 0x800080, 0x800000, 0x008080, 0x0000FF, 0x00CCFF, 0xCCFFFF, 0xCCFFCC, 0xFFFF99,
    0x99CCFF, 0xFF99CC, 0xCC99FF, 0xFFCC99, 0x3366FF, 0x33CCCC, 0x99CC00, 0xFFCC00, 0xFF9900,
    0xFF6600, 0x666699, 0x969696, 0x003366, 0x339966, 0x003300, 0x333300, 0x993300, 0x993366,
    0x333399, 0x333333,
];

/// Names of the theme colours by number.
pub const THEME_COLORS: [&str; 12] = [
    "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

/// A colour that files refer to by number, unless they have a palette of their
/// own.
pub fn indexed_color(index: usize) -> Option<Rgb> {
    match index {
        // System colours for the text and the background of windows.
        64 => Some(Rgb(0, 0, 0)),
        65 => Some(Rgb(255, 255, 255)),
        _ => {
            let index = if index < 8 { index } else { index - 8 };
            let rgb = *PALETTE.get(index)?;
            Some(Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
        }
    }
}

/// Makes a colour darker with a negative tint, down to black at -1, or lighter
/// with a positive one, up to white at 1.
pub fn tinted(color: Rgb, tint: f32) -> Rgb {
    let tint = tint.clamp(-1.0, 1.0);
    match tint {
        0.0 => color,
        ..0.0 => color.map_hsl(|[h, s, l]| [h, s, l * (1.0 + tint)]),
        _ => color.map_hsl(|[h, s, l]| [h, s, l * (1.0 - tint) + tint]),
    }
}

/// Names of lines in XLSX files, from number 1 on.
pub const LINES: [&str; 13] = [
    "thin",
    "medium",
    "dashed",
    "dotted",
    "thick",
    "double",
    "hair",
    "mediumDashed",
    "dashDot",
    "mediumDashDot",
    "dashDotDot",
    "mediumDashDotDot",
    "slantDashDot",
];

/// Names of fill patterns in XLSX files, from number 1 on.
pub const PATTERNS: [&str; 18] = [
    "solid",
    "mediumGray",
    "darkGray",
    "lightGray",
    "darkHorizontal",
    "darkVertical",
    "darkDown",
    "darkUp",
    "darkGrid",
    "darkTrellis",
    "lightHorizontal",
    "lightVertical",
    "lightDown",
    "lightUp",
    "lightGrid",
    "lightTrellis",
    "gray125",
    "gray0625",
];

/// Share in 128ths of the pattern colour in what LibreOffice fills cells with
/// instead of a pattern.
pub fn pattern_share(name: &str) -> i32 {
    match name {
        "darkDown" | "darkGrid" | "darkHorizontal" | "darkUp" | "darkVertical" | "mediumGray" => {
            0x40
        }
        "darkGray" | "darkTrellis" => 0x60,
        "gray0625" => 0x08,
        "gray125" => 0x10,
        "lightDown" | "lightGray" | "lightHorizontal" | "lightUp" | "lightVertical" => 0x20,
        "lightGrid" => 0x38,
        "lightTrellis" => 0x30,
        _ => 0x80,
    }
}

/// Mixes two colours, with the share of the first one in 128ths.
pub fn mixed(Rgb(r, g, b): Rgb, Rgb(x, y, z): Rgb, share: i32) -> Rgb {
    let part = |a: u8, b: u8| {
        let (a, b) = (i32::from(a), i32::from(b));
        ((a - b) * share / 0x80 + b) as u8
    };
    Rgb(part(r, x), part(g, y), part(b, z))
}

/// A border with one of the styles that have a name.
pub fn line_of(style: &str, color: Rgb) -> Option<Border> {
    // In twips (`API_LINE_THIN` and others).
    const HAIR: i32 = 1;
    const THIN: i32 = 15;
    const MEDIUM: i32 = 35;
    const THICK: i32 = 50;
    let (width, style) = match style {
        "hair" => (HAIR, BorderStyle::Single),
        "thin" => (THIN, BorderStyle::Single),
        "medium" => (MEDIUM, BorderStyle::Single),
        "thick" => (THICK, BorderStyle::Single),
        "double" => (MEDIUM, BorderStyle::Double),
        "dotted" => (THIN, BorderStyle::Dotted),
        "dashed" => (THIN, BorderStyle::FineDashed),
        "dashDot" => (THIN, BorderStyle::DotDash),
        "dashDotDot" => (THIN, BorderStyle::DotDotDash),
        "mediumDashed" => (MEDIUM, BorderStyle::Dashed),
        "mediumDashDot" => (MEDIUM, BorderStyle::DotDash),
        "mediumDashDotDot" => (MEDIUM, BorderStyle::DotDotDash),
        "slantDashDot" => (MEDIUM, BorderStyle::FineDashed),
        _ => return None,
    };
    Some(Border {
        style,
        width: Twips(width),
        color,
        space: Twips::ZERO,
    })
}

/// Codes of the formats that files refer to only by number, for American
/// English as in LibreOffice.
pub fn built_in(id: i32) -> &'static str {
    match id {
        1 | 59 => "0",
        2 | 60 => "0.00",
        3 | 61 => "#,##0",
        4 | 62 => "#,##0.00",
        5 | 63 => "\"$\"#,##0_);\\(\"$\"#,##0\\)",
        6 | 64 => "\"$\"#,##0_);[Red]\\(\"$\"#,##0\\)",
        7 | 65 => "\"$\"#,##0.00_);\\(\"$\"#,##0.00\\)",
        8 | 66 => "\"$\"#,##0.00_);[Red]\\(\"$\"#,##0.00\\)",
        9 | 67 => "0%",
        10 | 68 => "0.00%",
        11 => "0.00E+00",
        12 | 69 => "# ?/?",
        13 | 70 => "# ??/??",
        14 | 27..=31 | 36 | 50..=58 | 71 | 72 => "m/d/yyyy",
        15 | 73 => "d-mmm-yy",
        16 | 74 => "d-mmm",
        17 | 75 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 | 76 => "h:mm",
        21 | 32..=35 | 77 => "h:mm:ss",
        22 | 78 => "m/d/yyyy h:mm",
        37 => "#,##0_);\\(#,##0\\)",
        38 => "#,##0_);[Red]\\(#,##0\\)",
        39 => "#,##0.00_);\\(#,##0.00\\)",
        40 => "#,##0.00_);[Red]\\(#,##0.00\\)",
        41 => "_(* #,##0_);_(* \\(#,##0\\);_(* \"-\"_);_(@_)",
        42 => "_(\"$\"* #,##0_);_(\"$\"* \\(#,##0\\);_(\"$\"* \"-\"_);_(@_)",
        43 => "_(* #,##0.00_);_(* \\(#,##0.00\\);_(* \"-\"??_);_(@_)",
        44 => "_(\"$\"* #,##0.00_);_(\"$\"* \\(#,##0.00\\);_(\"$\"* \"-\"??_);_(@_)",
        45 | 79 => "mm:ss",
        46 | 80 => "[h]:mm:ss",
        47 | 81 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => "",
    }
}

/// Width and height of a paper by its number in Windows
/// (`filter/source/msfilter/util.cxx` in LibreOffice).
pub fn paper(number: i32) -> Option<[Twips; 2]> {
    let inches = |w: f64, h: f64| [w, h].map(|v| Twips((v * 1440.0).round() as i32));
    let mm = |w: f64, h: f64| [w, h].map(|v| Twips((v * 1440.0 / 25.4).round() as i32));
    Some(match number {
        1 | 2 | 18 | 54 => inches(8.5, 11.0),
        3 | 17 => inches(11.0, 17.0),
        4 => inches(17.0, 11.0),
        5 => inches(8.5, 14.0),
        6 => inches(5.5, 8.5),
        7 => inches(7.25, 10.5),
        8 | 67 => mm(297.0, 420.0),
        9 | 10 | 55 => mm(210.0, 297.0),
        11 | 61 => mm(148.0, 210.0),
        12 => mm(257.0, 364.0),
        13 | 62 => mm(182.0, 257.0),
        14 | 41 => inches(8.5, 13.0),
        15 => mm(215.0, 275.0),
        16 => inches(10.0, 14.0),
        19 => inches(3.875, 8.875),
        20 => inches(4.125, 9.5),
        21 => inches(4.5, 10.375),
        22 => inches(4.75, 11.0),
        23 => inches(5.0, 11.5),
        24 => inches(17.0, 22.0),
        25 => inches(22.0, 34.0),
        26 => inches(34.0, 44.0),
        27 => mm(110.0, 220.0),
        28 => mm(162.0, 229.0),
        29 => mm(324.0, 458.0),
        30 => mm(229.0, 324.0),
        31 => mm(114.0, 162.0),
        32 => mm(114.0, 229.0),
        33 | 42 => mm(250.0, 353.0),
        34 => mm(176.0, 250.0),
        35 => mm(176.0, 125.0),
        36 => mm(110.0, 230.0),
        37 => inches(3.875, 7.5),
        38 => inches(3.625, 6.5),
        39 => inches(14.875, 11.0),
        40 => inches(8.5, 12.0),
        43 | 69 => mm(200.0, 148.0),
        44 => inches(9.0, 11.0),
        45 => inches(10.0, 11.0),
        46 => inches(15.0, 11.0),
        47 => mm(220.0, 220.0),
        50 | 56 => inches(9.5, 12.0),
        51 => inches(9.5, 15.0),
        52 => inches(11.69, 18.0),
        53 => mm(235.0, 322.0),
        57 => mm(227.0, 356.0),
        58 => mm(305.0, 487.0),
        59 => inches(8.5, 12.69),
        60 => mm(210.0, 330.0),
        63 | 68 => mm(322.0, 445.0),
        64 => mm(174.0, 235.0),
        65 => mm(201.0, 276.0),
        66 => mm(420.0, 594.0),
        70 => mm(105.0, 148.0),
        75 => inches(11.0, 8.5),
        76 => mm(420.0, 297.0),
        77 => mm(297.0, 210.0),
        78 => mm(210.0, 148.0),
        79 => mm(364.0, 257.0),
        80 => mm(257.0, 182.0),
        81 => mm(148.0, 100.0),
        82 => mm(148.0, 200.0),
        83 => mm(148.0, 105.0),
        88 => mm(128.0, 182.0),
        89 => mm(182.0, 128.0),
        90 => inches(12.0, 11.0),
        _ => return None,
    })
}
