//! Reader for the styles of a workbook.
//!
//! Colours, line widths and the shades that stand for fill patterns follow
//! LibreOffice's `sc/source/filter/oox/stylesbuffer.cxx`, and the number
//! formats that files refer to by number are those of
//! `numberformatsbuffer.cxx` for English (MPL-2.0).

use std::collections::HashMap;
use std::sync::Arc;

use folio_core::Twips;
use folio_core::sheet::{
    CellFormat, FormatChange, HorizontalAlign, Indent, TableStyle, VerticalPlace,
};
use folio_core::word::{
    Border, BorderStyle, Color, FontClass, FontInfo, Rgb, RunProps, Underline, UnderlinePattern,
    VerticalAlign,
};
use roxmltree::Node;

use super::{pivot, table};
use crate::docx::drawing::child;
use crate::docx::props::{Theme, hex};
use crate::docx::xml::{integer, is_on};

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
pub(super) const THEME_COLORS: [&str; 12] = [
    "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

const BLACK: Rgb = Rgb(0, 0, 0);
const WHITE: Rgb = Rgb(255, 255, 255);

/// Makes a colour darker with a negative tint, down to black at -1, or lighter
/// with a positive one, up to white at 1.
pub(super) fn tinted(color: Rgb, tint: f32) -> Rgb {
    let tint = tint.clamp(-1.0, 1.0);
    match tint {
        0.0 => color,
        ..0.0 => color.map_hsl(|[h, s, l]| [h, s, l * (1.0 + tint)]),
        _ => color.map_hsl(|[h, s, l]| [h, s, l * (1.0 - tint) + tint]),
    }
}

/// Everything that turns colour elements into colours.
#[derive(Default)]
pub(super) struct Colors {
    pub theme: Theme,
    /// Colours of the document that replace [`PALETTE`], from its first entry.
    palette: Vec<Rgb>,
}

impl Colors {
    /// Reads a colour element; `None` for the automatic colour.
    pub fn read(&self, node: Node) -> Option<Rgb> {
        let base = if let Some(index) = node.attribute("theme").and_then(integer) {
            self.theme.color(THEME_COLORS.get(index as usize)?)?
        } else if let Some(rgb) = node.attribute("rgb") {
            // The first two digits are an opacity that Excel ignores.
            hex(rgb.get(rgb.len().checked_sub(6)?..)?)?
        } else {
            let index = node.attribute("indexed").and_then(integer)?;
            self.indexed(index as usize)?
        };
        let tint = node.attribute("tint").and_then(|v| v.trim().parse().ok());
        Some(tinted(base, tint.unwrap_or(0.0)))
    }

    fn indexed(&self, index: usize) -> Option<Rgb> {
        if let Some(color) = self.palette.get(index) {
            return Some(*color);
        }
        match index {
            // System colours for the text and the background of windows.
            64 => Some(BLACK),
            65 => Some(WHITE),
            _ => {
                let index = if index < 8 { index } else { index - 8 };
                let rgb = *PALETTE.get(index)?;
                Some(Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
            }
        }
    }
}

/// Formats of a workbook.
#[derive(Default)]
pub(super) struct Styles {
    pub colors: Colors,
    pub default_font: RunProps,
    pub formats: Vec<CellFormat>,
    /// What the document says about its fonts.
    pub fonts: HashMap<String, FontInfo>,
    /// What conditions and table styles can change.
    pub changes: Vec<FormatChange>,
    /// Table styles of the document by name.
    pub tables: Vec<(String, Arc<TableStyle>)>,
    /// The same styles for pivot tables.
    pub pivots: Vec<(String, pivot::Style)>,
}

impl Styles {
    pub fn read(&mut self, root: Node) {
        let palette = child(root, "colors").and_then(|n| child(n, "indexedColors"));
        self.colors.palette = items(palette, "rgbColor")
            .map(|n| {
                let rgb = n.attribute("rgb").unwrap_or_default();
                let start = rgb.len().saturating_sub(6);
                rgb.get(start..).and_then(hex).unwrap_or(BLACK)
            })
            .collect();
        let colors = &self.colors;
        let list = |name, item| items(child(root, name), item);
        let fonts: Vec<_> = list("fonts", "font").map(|n| font(n, colors)).collect();
        for n in list("fonts", "font") {
            let value = |name| child(n, name).and_then(|n| n.attribute("val"));
            let class = match value("family") {
                Some("1") => FontClass::Serif,
                Some("2") => FontClass::Sans,
                Some("3") => FontClass::Mono,
                _ => continue,
            };
            if let Some(name) = value("name") {
                self.fonts.entry(name.to_owned()).or_default().class = Some(class);
            }
        }
        let fills: Vec<_> = list("fills", "fill").map(|n| fill(n, colors)).collect();
        let borders: Vec<_> = list("borders", "border")
            .map(|n| lines(n, colors))
            .collect();
        let codes: HashMap<i32, &str> = list("numFmts", "numFmt")
            .filter_map(|n| {
                let id = n.attribute("numFmtId").and_then(integer)?;
                Some((id, n.attribute("formatCode")?))
            })
            .collect();
        let format = |n: Node| {
            let index = |name| n.attribute(name).and_then(integer).unwrap_or(0) as usize;
            let number = index("numFmtId") as i32;
            let (borders, diagonals) = borders.get(index("borderId")).copied().unwrap_or_default();
            let mut out = CellFormat {
                font: fonts
                    .get(index("fontId"))
                    .or(fonts.first())
                    .cloned()
                    .unwrap_or_default(),
                number: match codes.get(&number) {
                    Some(code) => (*code).to_owned(),
                    None => built_in(number).to_owned(),
                },
                fill: fills.get(index("fillId")).copied().flatten(),
                borders,
                diagonals,
                ..Default::default()
            };
            out.leans = out.has_edges();
            if let Some(n) = child(n, "alignment") {
                align(n, &mut out);
            }
            out
        };
        self.formats = list("cellXfs", "xf").map(format).collect();
        // The unit of column widths is the font of the style "Normal".
        let styles = items(child(root, "cellStyles"), "cellStyle");
        let mut normal = styles.filter(|n| n.attribute("builtinId") == Some("0"));
        let normal = normal.find_map(|n| n.attribute("xfId").and_then(integer));
        let mut parents = list("cellStyleXfs", "xf");
        let parent = parents.nth(normal.unwrap_or(0) as usize);
        let index = parent.and_then(|n| n.attribute("fontId").and_then(integer));
        self.changes = list("dxfs", "dxf").map(|n| self.change(n)).collect();
        self.tables = list("tableStyles", "tableStyle")
            .filter_map(|n| {
                let name = n.attribute("name")?.to_owned();
                Some((name, table::style(n, &self.changes).into()))
            })
            .collect();
        self.pivots = list("tableStyles", "tableStyle")
            .filter_map(|n| {
                let name = n.attribute("name")?.to_owned();
                Some((name, pivot::style(n, &self.changes)))
            })
            .collect();
        self.default_font = fonts
            .get(index.unwrap_or(0) as usize)
            .cloned()
            .unwrap_or_default();
    }

    /// Reads what a condition or a part of a table style changes.
    pub fn change(&self, node: Node) -> FormatChange {
        let colors = &self.colors;
        let (borders, inner) = match child(node, "border") {
            Some(n) => {
                let line = |name| child(n, name).and_then(|n| line(n, colors));
                (lines(n, colors).0, [line("vertical"), line("horizontal")])
            }
            None => Default::default(),
        };
        let number = child(node, "numFmt").and_then(|n| n.attribute("formatCode"));
        FormatChange {
            font: child(node, "font")
                .map(|n| font(n, colors))
                .unwrap_or_default(),
            number: number.map(str::to_owned),
            fill: child(node, "fill").and_then(|n| {
                // Here the second colour is that of the whole cell, unless
                // there is a pattern.
                let pattern = child(n, "patternFill");
                let kind = pattern.and_then(|n| n.attribute("patternType"));
                let back = pattern.and_then(|n| child(n, "bgColor"));
                match (kind, back) {
                    (None | Some("solid"), Some(back)) => colors.read(back),
                    _ => fill(n, colors),
                }
            }),
            borders,
            inner,
        }
    }

    /// Gives a workbook without readable styles the format of Excel's.
    pub fn complete(&mut self) {
        let usual = RunProps {
            font: Some("Calibri".into()),
            size: Some(Twips(220)),
            ..Default::default()
        };
        let whole = |font: &mut RunProps| {
            let mut own = usual.clone();
            own.overlay(font);
            own.size_complex = own.size;
            *font = own;
        };
        whole(&mut self.default_font);
        if self.formats.is_empty() {
            self.formats.push(CellFormat {
                font: self.default_font.clone(),
                ..Default::default()
            });
        }
        for format in &mut self.formats {
            whole(&mut format.font);
        }
    }
}

/// Child elements with a name in a list that can be absent.
pub(super) fn items<'a, 'i: 'a>(
    list: Option<Node<'a, 'i>>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    let children = list.into_iter().flat_map(|n| n.children());
    children.filter(move |n| n.tag_name().name() == name)
}

/// Reads a font, or the formatting of a part of a text.
pub(super) fn font(node: Node, colors: &Colors) -> RunProps {
    let value = |name| child(node, name).and_then(|n| n.attribute("val"));
    let is_set = |name| child(node, name).map(|n| is_on(n.attribute("val")));
    let name = value("name").or_else(|| value("rFont"));
    let name = name.filter(|name| !name.is_empty()).map(str::to_owned);
    let size: Option<f32> = value("sz").and_then(|v| v.trim().parse().ok());
    // Excel allows 1 to 409 points.
    let size = size.filter(|v| *v > 0.0);
    let size = size.map(|v| Twips::from_points(v.clamp(1.0, 409.0)));
    let (bold, italic) = (is_set("b"), is_set("i"));
    let underline = child(node, "u").map(|n| match n.attribute("val") {
        Some("none") => None,
        Some("double" | "doubleAccounting") => Some(Underline {
            pattern: UnderlinePattern::Double,
            ..Default::default()
        }),
        _ => Some(Underline::default()),
    });
    RunProps {
        font: name.clone(),
        font_east_asia: name.clone(),
        font_complex: name,
        size,
        size_complex: size,
        bold,
        bold_complex: bold,
        italic,
        italic_complex: italic,
        underline,
        strike: is_set("strike"),
        outline: is_set("outline"),
        shadow: is_set("shadow"),
        vertical_align: value("vertAlign").map(|v| match v {
            "superscript" => VerticalAlign::Superscript,
            "subscript" => VerticalAlign::Subscript,
            _ => VerticalAlign::Baseline,
        }),
        color: child(node, "color")
            .and_then(|n| colors.read(n))
            .map(Color::Rgb),
        ..Default::default()
    }
}

/// Share in 128ths of the pattern colour in what LibreOffice fills cells with
/// instead of a pattern.
fn pattern_share(name: &str) -> i32 {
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

fn mixed(Rgb(r, g, b): Rgb, Rgb(x, y, z): Rgb, share: i32) -> Rgb {
    let part = |a: u8, b: u8| {
        let (a, b) = (i32::from(a), i32::from(b));
        ((a - b) * share / 0x80 + b) as u8
    };
    Rgb(part(r, x), part(g, y), part(b, z))
}

fn fill(node: Node, colors: &Colors) -> Option<Rgb> {
    if let Some(pattern) = child(node, "patternFill") {
        let kind = pattern.attribute("patternType").unwrap_or("none");
        if kind == "none" {
            return None;
        }
        let color = |name, other| {
            let color = child(pattern, name).and_then(|n| colors.read(n));
            color.unwrap_or(other)
        };
        let (front, back) = (color("fgColor", BLACK), color("bgColor", WHITE));
        return Some(mixed(front, back, pattern_share(kind)));
    }
    let gradient = child(node, "gradientFill")?;
    let mut stops = items(Some(gradient), "stop")
        .filter_map(|n| child(n, "color"))
        .map(|n| colors.read(n).unwrap_or(WHITE));
    let first = stops.next()?;
    Some(match stops.next() {
        Some(second) => mixed(first, second, 0x40),
        None => first,
    })
}

type Lines = ([Option<Border>; 4], [Option<Border>; 2]);

fn lines(node: Node, colors: &Colors) -> Lines {
    let line = |name| child(node, name).and_then(|n| line(n, colors));
    // Documents written after the first edition of the standard name the sides
    // by the direction of the text.
    let start = line("left").or_else(|| line("start"));
    let end = line("right").or_else(|| line("end"));
    let diagonal = |name| match is_on(Some(node.attribute(name).unwrap_or("0"))) {
        true => line("diagonal"),
        false => None,
    };
    (
        [start, line("top"), end, line("bottom")],
        [diagonal("diagonalDown"), diagonal("diagonalUp")],
    )
}

fn line(node: Node, colors: &Colors) -> Option<Border> {
    let color = child(node, "color").and_then(|n| colors.read(n));
    line_of(node.attribute("style")?, color.unwrap_or(BLACK))
}

/// A border with one of the styles that have a name.
pub(super) fn line_of(style: &str, color: Rgb) -> Option<Border> {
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

fn align(node: Node, out: &mut CellFormat) {
    let is_set = |name| node.attribute(name).is_some_and(|v| is_on(Some(v)));
    let number = |name| node.attribute(name).and_then(integer).unwrap_or(0);
    out.horizontal = match node.attribute("horizontal") {
        Some("left") => HorizontalAlign::Left,
        Some("center") => HorizontalAlign::Center,
        Some("right") => HorizontalAlign::Right,
        Some("fill") => HorizontalAlign::Fill,
        Some("justify") => HorizontalAlign::Justify,
        Some("distributed") => HorizontalAlign::Distributed,
        Some("centerContinuous") => HorizontalAlign::CenterAcross,
        _ => HorizontalAlign::General,
    };
    let vertical = node.attribute("vertical");
    out.vertical = match vertical {
        Some("top") => VerticalPlace::Top,
        Some("center") => VerticalPlace::Center,
        Some("justify" | "distributed") => VerticalPlace::Justify,
        _ => VerticalPlace::Bottom,
    };
    out.wrap = is_set("wrapText") || out.vertical == VerticalPlace::Justify;
    out.shrink = is_set("shrinkToFit");
    out.indent = Indent::Steps(number("indent").clamp(0, 250) as u32);
    match number("textRotation") {
        angle @ 0..=90 => out.rotation = angle,
        angle @ 91..=180 => out.rotation = 90 - angle,
        255 => out.stacked = true,
        _ => {}
    }
    out.rtl = match number("readingOrder") {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    };
}

/// Codes of the formats that files refer to only by number, for American
/// English as in LibreOffice.
fn built_in(id: i32) -> &'static str {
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
