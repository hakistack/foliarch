//! Readers for formatting elements (`rPr`, `pPr`, `tblPr`).

use std::collections::{BTreeMap, HashMap};

use folio_core::word::{
    Alignment, Border, BorderGap, BorderStyle, Borders, CellAlign, CellMargins, CellProps, Color,
    Emphasis, FontHint, LineAlign, LineHeight, LineRule, Numbering, ParagraphProps, ParagraphSpace,
    Relief, Rgb, RunProps, TabAlign, TabStop, TableLook, TableProps, TextDirection, Underline,
    UnderlinePattern, VerticalAlign, Width,
};
use folio_core::{DiagnosticKind, Diagnostics, Twips};
use roxmltree::{Document, Node};

use super::color::{self, mix};
use super::math::MathSettings;
use super::xml::{attr, children, find, flag, integer, is_on, length, limited, unqualified, val};

/// Word's extension for effects of letters.
const WORD_2010: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

/// Font families and colours of a document theme.
#[derive(Clone, Debug, Default)]
pub(crate) struct Theme {
    major: ThemeFonts,
    minor: ThemeFonts,
    colors: HashMap<String, Rgb>,
    /// Colours of the theme that names in drawings stand for, where a slide
    /// master does not have the usual ones.
    pub names: HashMap<String, String>,
    /// Widths of the line styles that shapes refer to.
    pub lines: Vec<Twips>,
    /// An XML document whose root has the fill styles that shapes refer to.
    pub fills: String,
    /// The same for the fill styles of backgrounds.
    pub backgrounds: String,
    /// The same for the effect styles.
    pub effects: String,
}

#[derive(Clone, Debug, Default)]
struct ThemeFonts {
    latin: Option<String>,
    east_asia: Option<String>,
    complex: Option<String>,
}

/// Longest source of a list of styles that is kept; Office's have 3 KB.
const MAX_STYLES: usize = 32 << 10;

/// Copies an element with its namespaces, so that it can be read again for every
/// shape that refers to it.
fn own_document(node: Node) -> String {
    let source = node.document().input_text().get(node.range());
    let Some(source) = source.filter(|source| source.len() <= MAX_STYLES) else {
        return String::new();
    };
    let mut names = String::new();
    for space in node.namespaces() {
        let uri = space.uri();
        match space.name() {
            _ if uri.contains(['"', '&', '<']) => {}
            Some("xml") => {}
            Some(prefix) => names.push_str(&format!(" xmlns:{prefix}=\"{uri}\"")),
            None => names.push_str(&format!(" xmlns=\"{uri}\"")),
        }
    }
    format!("<styles{names}>{source}</styles>")
}

impl Theme {
    pub fn read(root: Node) -> Self {
        let fonts = |name| {
            let Some(node) = find(root, name) else {
                return ThemeFonts::default();
            };
            let face = |script| {
                let face = find(node, script)?.attribute("typeface")?;
                (!face.is_empty()).then(|| face.to_owned())
            };
            ThemeFonts {
                latin: face("latin"),
                east_asia: face("ea"),
                complex: face("cs"),
            }
        };
        let styles = |list| {
            let list = find(root, list).into_iter();
            list.flat_map(|n| n.children()).filter(Node::is_element)
        };
        let width = |line: Node| {
            let width = line.attribute("w").and_then(|w| w.parse().ok());
            limited(Twips::from_emu(width.unwrap_or(9525)))
        };
        Self {
            lines: styles("lnStyleLst").map(width).collect(),
            fills: find(root, "fillStyleLst").map_or_else(String::new, own_document),
            backgrounds: find(root, "bgFillStyleLst").map_or_else(String::new, own_document),
            effects: find(root, "effectStyleLst").map_or_else(String::new, own_document),
            names: HashMap::new(),
            major: fonts("majorFont"),
            minor: fonts("minorFont"),
            colors: find(root, "clrScheme")
                .into_iter()
                .flat_map(|scheme| scheme.children())
                .filter_map(|n| {
                    let name = n.tag_name().name().to_owned();
                    Some((name, super::color::read(n, &Self::default())?))
                })
                .collect(),
        }
    }

    /// The theme with a colour for the placeholder in its styles.
    pub fn with_placeholder(&self, color: Rgb) -> Self {
        let mut colors = self.colors.clone();
        colors.insert("phClr".into(), color);
        Self {
            colors,
            names: self.names.clone(),
            ..Self::default()
        }
    }

    /// A colour by its name in drawings.
    pub fn color(&self, name: &str) -> Option<Rgb> {
        let name = match (self.names.get(name), name) {
            (Some(name), _) => name,
            (None, "tx1") => "dk1",
            (None, "tx2") => "dk2",
            (None, "bg1") => "lt1",
            (None, "bg2") => "lt2",
            (None, name) => name,
        };
        self.colors.get(name).copied().or(match name {
            "dk1" => Some(Rgb(0, 0, 0)),
            "lt1" => Some(Rgb(255, 255, 255)),
            _ => None,
        })
    }

    /// A font by its name in drawings, such as `mn-lt`.
    pub fn drawing_font(&self, name: &str) -> Option<String> {
        let (set, script) = name.split_once('-')?;
        let fonts = if set == "mj" {
            &self.major
        } else {
            &self.minor
        };
        match script {
            "ea" => fonts.east_asia.clone(),
            "cs" => fonts.complex.clone(),
            _ => fonts.latin.clone(),
        }
    }

    pub fn font(&self, reference: &str) -> Option<String> {
        let fonts = match reference.starts_with("major") {
            true => &self.major,
            false => &self.minor,
        };
        if reference.ends_with("EastAsia") {
            fonts.east_asia.clone()
        } else if reference.ends_with("Bidi") {
            fonts.complex.clone()
        } else {
            fonts.latin.clone()
        }
    }
}

/// State every formatting reader needs.
#[derive(Default)]
pub(crate) struct Context {
    pub theme: Theme,
    pub diagnostics: Diagnostics,
    pub math: MathSettings,
    /// Whether the text that is read follows a warp, which draws the fill and
    /// the outline of its letters.
    pub bends_text: bool,
    /// Whether the binding margin is at the top of pages.
    pub gutter_at_top: bool,
    /// Whether Word 2007 or older wrote the document.
    pub before_word_2010: bool,
    /// Whether the document has the layout of Word 2013 and later.
    pub since_word_2013: bool,
    /// Whether tracked changes are applied instead of kept.
    pub accept_changes: bool,
    /// Whether the text is in English unless it says otherwise.
    pub is_english: bool,
    /// Attributes of `w:framePr` in paragraph styles, and the parent style.
    pub frame_styles: HashMap<String, (Option<String>, FrameAttributes)>,
}

/// Attributes of `w:framePr` by name.
pub(crate) type FrameAttributes = BTreeMap<String, String>;

/// Completes attributes of a frame with inherited ones. A position replaces an
/// inherited alignment.
pub(super) fn merge_frames(mut base: FrameAttributes, own: FrameAttributes) -> FrameAttributes {
    for (position, alignment) in [("x", "xAlign"), ("y", "yAlign")] {
        if own.contains_key(position) {
            base.remove(alignment);
        }
    }
    base.extend(own);
    base
}

impl Context {
    /// Attributes of `w:framePr` in a style and its ancestors.
    pub fn frame_style(&self, id: Option<&str>) -> FrameAttributes {
        let mut out = FrameAttributes::new();
        let mut next = id;
        for _ in 0..self.frame_styles.len() {
            let Some((parent, own)) = next.and_then(|id| self.frame_styles.get(id)) else {
                break;
            };
            out = merge_frames(own.clone(), out);
            next = parent.as_deref();
        }
        out
    }

    pub fn unsupported(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Unsupported, code, message);
    }

    pub fn approximated(&mut self, code: &'static str, message: impl Into<String>) {
        self.diagnostics
            .report(DiagnosticKind::Approximated, code, message);
    }

    /// Reports a formatting element that is not applied.
    pub fn ignored(&mut self, node: Node) {
        let name = node.tag_name().name();
        self.approximated("docx.property", format!("formatting w:{name} is ignored"));
    }

    pub fn run_props(&mut self, node: Node) -> RunProps {
        let mut out = RunProps::default();
        for n in children(node) {
            match n.tag_name().name() {
                "rStyle" => out.style = val(n).map(Into::into),
                "rFonts" => self.fonts(n, &mut out),
                "lang" => {
                    out.language_east_asia = attr(n, "eastAsia").map(Into::into);
                    out.language = val(n).map(Into::into);
                }
                "sz" => {
                    let half_points = val(n).and_then(integer).filter(|v| *v > 0);
                    out.size = half_points.map(|v| Twips(v.min(3276) * 10));
                }
                "szCs" => {
                    let half_points = val(n).and_then(integer).filter(|v| *v > 0);
                    out.size_complex = half_points.map(|v| Twips(v.min(3276) * 10));
                }
                "b" => out.bold = Some(flag(n)),
                "bCs" => out.bold_complex = Some(flag(n)),
                "i" => out.italic = Some(flag(n)),
                "iCs" => out.italic_complex = Some(flag(n)),
                "position" => {
                    let half_points = val(n).and_then(integer);
                    out.raise = half_points.map(|v| Twips(v.clamp(-3276, 3276) * 10));
                }
                "u" => out.underline = val(n).map(|_| underline(n)),
                "strike" => out.strike = Some(flag(n)),
                "dstrike" => out.double_strike = Some(flag(n)),
                "outline" => out.outline = Some(flag(n)),
                "shadow" => out.shadow = Some(flag(n)),
                "emboss" | "imprint" => {
                    out.relief = Some(match n.tag_name().name() {
                        _ if !flag(n) => out.relief.unwrap_or(Relief::None),
                        "emboss" => Relief::Embossed,
                        _ => Relief::Engraved,
                    });
                }
                "em" => {
                    out.emphasis = Some(match val(n) {
                        Some("dot") => Emphasis::Dot,
                        Some("comma") => Emphasis::Comma,
                        Some("circle") => Emphasis::Circle,
                        Some("underDot") => Emphasis::DotBelow,
                        _ => Emphasis::None,
                    });
                }
                "w" => {
                    let percent = val(n).and_then(|v| integer(v.trim_end_matches('%')));
                    // Word ignores a scale that is out of range.
                    let legal = percent.filter(|v| (1..=600).contains(v));
                    out.scale = Some(legal.unwrap_or(100) as u16);
                }
                "bdr" => out.border = self.border(n),
                "color" => {
                    out.color = match val(n) {
                        Some("auto") => Some(Color::Auto),
                        v => v.and_then(hex).map(Color::Rgb),
                    }
                }
                "highlight" => out.background = val(n).map(highlight),
                // A highlight wins over shading in either order.
                "shd" => out.background = out.background.or(Some(shading(n))),
                "vertAlign" => {
                    out.vertical_align = Some(match val(n) {
                        Some("superscript") => VerticalAlign::Superscript,
                        Some("subscript") => VerticalAlign::Subscript,
                        _ => VerticalAlign::Baseline,
                    });
                }
                "caps" => out.caps = Some(flag(n)),
                "smallCaps" => out.small_caps = Some(flag(n)),
                "vanish" => out.hidden = Some(flag(n)),
                "spacing" => out.spacing = length(n, "val"),
                "kern" => out.kerning = val(n).and_then(integer).map(|v| v != 0),
                "fitText" | "eastAsianLayout" if val(n) != Some("none") => {
                    self.ignored(n);
                }
                // No visible effect, or handled by the caller.
                _ => {}
            }
        }
        self.text_effects(node, &mut out);
        out
    }

    /// Reads the formatting of letters from Word's own extension, which wins
    /// over `w:color`.
    fn text_effects(&mut self, node: Node, out: &mut RunProps) {
        let effects = node
            .children()
            .filter(|n| n.tag_name().namespace() == Some(WORD_2010));
        for n in effects {
            let is_visible =
                n.has_children() && !n.children().any(|n| n.tag_name().name() == "noFill");
            let effect = match n.tag_name().name() {
                "textFill" => {
                    let source = unqualified(n);
                    let document = Document::parse(&source).ok();
                    let solid = document.as_ref().and_then(|document| {
                        let mut parts = document.root_element().children();
                        let fill = parts.find(|n| n.tag_name().name() == "solidFill")?;
                        color::read_transparent(fill, &self.theme)
                    });
                    if let Some((color, opacity)) = solid {
                        out.color = Some(Color::Rgb(color));
                        out.transparency = Some(100 - (opacity * 100.0).round() as u8);
                        continue;
                    }
                    "gradients"
                }
                "textOutline" => "outlines",
                "shadow" => "shadows",
                "glow" => "glows",
                "reflection" => "reflections",
                "props3d" => "solid edges",
                _ => continue,
            };
            let is_drawn = self.bends_text && matches!(effect, "gradients" | "outlines");
            if is_visible && !is_drawn {
                let message = format!("{effect} of letters are left out");
                self.approximated("docx.text-effect", message);
            }
        }
    }

    fn fonts(&mut self, n: Node, out: &mut RunProps) {
        let font = |theme: &str, names: &[&str]| {
            attr(n, theme)
                .and_then(|reference| self.theme.font(reference))
                .or_else(|| names.iter().find_map(|name| attr(n, name)).map(Into::into))
        };
        out.font = font("asciiTheme", &["ascii", "hAnsi"]);
        if out.font.is_none() {
            out.font = font("hAnsiTheme", &[]);
        }
        out.font_east_asia = font("eastAsiaTheme", &["eastAsia"]);
        out.font_complex = font("cstheme", &["cs"]);
        out.font_hint = attr(n, "hint").map(|hint| match hint {
            "eastAsia" => FontHint::EastAsian,
            "cs" => FontHint::Complex,
            _ => FontHint::None,
        });
    }

    pub fn paragraph_props(&mut self, node: Node) -> ParagraphProps {
        let mut out = ParagraphProps::default();
        for n in children(node) {
            match n.tag_name().name() {
                "pStyle" => out.style = val(n).map(Into::into),
                "jc" => out.alignment = val(n).map(alignment),
                "ind" => {
                    out.indent_start = length(n, "start").or_else(|| length(n, "left"));
                    out.indent_end = length(n, "end").or_else(|| length(n, "right"));
                    out.first_line = length(n, "hanging")
                        .map(|v| -v)
                        .or_else(|| length(n, "firstLine"));
                }
                "spacing" => {
                    let space = |auto, name| match attr(n, auto) {
                        Some(v) if is_on(Some(v)) => Some(ParagraphSpace::Auto),
                        _ => length(n, name).map(|v| ParagraphSpace::Fixed(v.max(Twips::ZERO))),
                    };
                    out.space_before = space("beforeAutospacing", "before");
                    out.space_after = space("afterAutospacing", "after");
                    out.line_height = line_height(n);
                }
                "contextualSpacing" => out.contextual_spacing = Some(flag(n)),
                "keepNext" => out.keep_next = Some(flag(n)),
                "keepLines" => out.keep_lines = Some(flag(n)),
                "pageBreakBefore" => out.page_break_before = Some(flag(n)),
                "widowControl" => out.widow_control = Some(flag(n)),
                "snapToGrid" => out.snap_to_grid = Some(flag(n)),
                "suppressAutoHyphens" => out.no_hyphens = Some(flag(n)),
                "wordWrap" => out.break_words = Some(!flag(n)),
                "overflowPunct" => out.hang_punctuation = Some(flag(n)),
                "autoSpaceDE" => out.space_letters = Some(flag(n)),
                "autoSpaceDN" => out.space_digits = Some(flag(n)),
                "numPr" => {
                    let number = |name| {
                        super::xml::child(n, name)
                            .and_then(val)
                            .and_then(integer)
                            .and_then(|v| u32::try_from(v).ok())
                    };
                    out.numbering = Numbering {
                        num_id: number("numId"),
                        // LibreOffice reads an impossible level as the first.
                        level: number("ilvl").map(|level| if level > 8 { 0 } else { level as u8 }),
                    };
                }
                "tabs" => children(n).for_each(|tab| {
                    if let Some(position) = length(tab, "pos") {
                        out.tabs.set(tab_stop(tab, position));
                    }
                }),
                "outlineLvl" => {
                    let level = val(n).and_then(integer);
                    out.outline_level = level.and_then(|v| u8::try_from(v).ok());
                }
                "pBdr" => out.borders = self.borders(n),
                "shd" => out.background = Some(shading(n)),
                "bidi" => out.rtl = Some(flag(n)),
                "textAlignment" => {
                    out.line_align = Some(match val(n) {
                        Some("top") => LineAlign::Top,
                        Some("center") => LineAlign::Center,
                        Some("bottom") => LineAlign::Bottom,
                        _ => LineAlign::Baseline,
                    });
                }
                "suppressLineNumbers" => out.no_line_numbers = Some(flag(n)),
                "mirrorIndents" if flag(n) => self.ignored(n),
                // No visible effect, or handled by the caller.
                _ => {}
            }
        }
        out
    }

    pub fn borders(&mut self, node: Node) -> Borders {
        let mut out = Borders::default();
        for n in children(node) {
            let border = self.border(n);
            match n.tag_name().name() {
                "top" => out.top = border,
                "left" | "start" => out.start = border,
                "bottom" => out.bottom = border,
                "right" | "end" => out.end = border,
                "insideH" | "between" => out.inside_h = border,
                "insideV" => out.inside_v = border,
                // `cell_props` reads the diagonals.
                "tl2br" | "tr2bl" => {}
                _ if border.is_some_and(|b| b.width > Twips::ZERO) => self.ignored(n),
                _ => {}
            }
        }
        out
    }

    fn border(&mut self, n: Node) -> Option<Border> {
        let style = val(n)?;
        let visible = !matches!(style, "none" | "nil");
        // Line pattern, and total width per eighth of a point plus a constant,
        // as in `ConvertBorderWidthFromWord` in LibreOffice's
        // `editeng/source/items/borderline.cxx` (MPL-2.0), which has no triple
        // and wavy lines.
        use BorderGap::{Large, Medium, Small};
        let (kind, factor, extra) = match style {
            "single" | "none" | "nil" => (BorderStyle::Single, 1, 0),
            "thick" => (BorderStyle::Single, 2, 0),
            "double" => (BorderStyle::Double, 3, 0),
            "triple" => (BorderStyle::Triple, 5, 0),
            "dotted" => (BorderStyle::Dotted, 1, 0),
            "dashed" => (BorderStyle::Dashed, 1, 0),
            "dashSmallGap" => (BorderStyle::FineDashed, 1, 0),
            "dotDash" => (BorderStyle::DotDash, 1, 0),
            "dotDotDash" => (BorderStyle::DotDotDash, 1, 0),
            // The names list the lines from the bottom or right.
            "thinThickSmallGap" => (BorderStyle::ThickThin(Small), 1, 30),
            "thickThinSmallGap" => (BorderStyle::ThinThick(Small), 1, 30),
            "thinThickThinSmallGap" => (BorderStyle::ThinThickThin(Small), 1, 60),
            "thinThickMediumGap" => (BorderStyle::ThickThin(Medium), 2, 0),
            "thickThinMediumGap" => (BorderStyle::ThinThick(Medium), 2, 0),
            "thinThickThinMediumGap" => (BorderStyle::ThinThickThin(Medium), 3, 0),
            "thinThickLargeGap" => (BorderStyle::ThickThin(Large), 1, 45),
            "thickThinLargeGap" => (BorderStyle::ThinThick(Large), 1, 45),
            "thinThickThinLargeGap" => (BorderStyle::ThinThickThin(Large), 2, 60),
            "threeDEmboss" => (BorderStyle::Embossed, 2, 0),
            "threeDEngrave" => (BorderStyle::Engraved, 2, 0),
            "outset" => (BorderStyle::Outset, 2, 15),
            "inset" => (BorderStyle::Inset, 2, 15),
            "wave" => (BorderStyle::Wave, 3, 0),
            "doubleWave" => (BorderStyle::DoubleWave, 6, 0),
            other => {
                self.approximated(
                    "docx.border",
                    format!("border style {other} is drawn in a simpler style"),
                );
                match other {
                    "dashDotStroked" => (BorderStyle::DotDash, 3, 0),
                    _ => (BorderStyle::Single, 1, 0),
                }
            }
        };
        // Eighths of a point.
        let size = match attr(n, "sz").and_then(integer).unwrap_or(0) {
            size if size <= 0 => 6,
            size => size.min(255),
        };
        let least = if kind == BorderStyle::FineDashed {
            20
        } else {
            1
        };
        let points = attr(n, "space").and_then(integer).unwrap_or(0);
        Some(Border {
            style: kind,
            width: match visible {
                true => Twips(((size * factor * 5 + 1) / 2 + extra).max(least)),
                false => Twips::ZERO,
            },
            color: attr(n, "color").and_then(hex).unwrap_or(Rgb(0, 0, 0)),
            space: Twips(points.clamp(0, 31) * 20),
        })
    }

    /// Reads the formatting in `w:tcPr`.
    pub fn cell_props(&mut self, node: Node) -> CellProps {
        let mut out = CellProps::default();
        for n in children(node) {
            match n.tag_name().name() {
                "tcBorders" => {
                    out.borders = self.borders(n);
                    let mut diagonal =
                        |name| super::xml::child(n, name).and_then(|n| self.border(n));
                    out.falling = diagonal("tl2br");
                    out.rising = diagonal("tr2bl");
                }
                "tcMar" => out.margins = cell_margins(n),
                "shd" => out.background = Some(shading(n)),
                "vAlign" => {
                    out.align = Some(match val(n) {
                        Some("center" | "both") => CellAlign::Center,
                        Some("bottom") => CellAlign::Bottom,
                        _ => CellAlign::Top,
                    })
                }
                "textDirection" => out.direction = Some(self.text_direction(n)),
                "tcFitText" => self.ignored(n),
                _ => {}
            }
        }
        out
    }

    /// Reads `w:textDirection`.
    pub fn text_direction(&mut self, n: Node) -> TextDirection {
        match val(n) {
            Some("btLr" | "lr") => TextDirection::Up,
            Some("tbRl" | "rl") => TextDirection::Upright,
            Some("tbRlV" | "rlV") => TextDirection::Down,
            Some("tbLrV" | "lrV") => TextDirection::UprightFromLeft,
            Some("lrTbV" | "tbV") => {
                self.approximated(
                    "docx.vertical-text",
                    "East Asian characters lying on their side in horizontal lines are upright",
                );
                TextDirection::Horizontal
            }
            _ => TextDirection::Horizontal,
        }
    }

    pub fn table_props(&mut self, node: Node) -> TableProps {
        let mut out = TableProps::default();
        for n in children(node) {
            match n.tag_name().name() {
                "tblStyle" => out.style = val(n).map(Into::into),
                "tblW" => out.width = width(n),
                "tblInd" => out.indent = length(n, "w"),
                "jc" => out.alignment = val(n).map(alignment),
                "tblBorders" => out.borders = self.borders(n),
                "tblCellMar" => out.cell_margins = cell_margins(n),
                "tblLook" => out.look = Some(table_look(n)),
                "tblStyleRowBandSize" => out.row_band = band_size(n),
                "tblStyleColBandSize" => out.column_band = band_size(n),
                "bidiVisual" => out.rtl = Some(flag(n)),
                "tblCellSpacing" => self.ignored(n),
                // Word does not paint the shading of a whole table (`w:shd`).
                _ => {}
            }
        }
        out
    }
}

/// The line below text, or `None` to remove an inherited one.
fn underline(n: Node) -> Option<Underline> {
    let (pattern, heavy) = match val(n)? {
        "none" => return None,
        "double" => (UnderlinePattern::Double, false),
        "thick" => (UnderlinePattern::Single, true),
        "dotted" => (UnderlinePattern::Dotted, false),
        "dottedHeavy" => (UnderlinePattern::Dotted, true),
        "dash" => (UnderlinePattern::Dashed, false),
        "dashedHeavy" => (UnderlinePattern::Dashed, true),
        "dashLong" => (UnderlinePattern::LongDashed, false),
        "dashLongHeavy" => (UnderlinePattern::LongDashed, true),
        "dotDash" => (UnderlinePattern::DotDash, false),
        "dashDotHeavy" => (UnderlinePattern::DotDash, true),
        "dotDotDash" => (UnderlinePattern::DotDotDash, false),
        "dashDotDotHeavy" => (UnderlinePattern::DotDotDash, true),
        "wave" => (UnderlinePattern::Wave, false),
        "wavyHeavy" => (UnderlinePattern::Wave, true),
        "wavyDouble" => (UnderlinePattern::DoubleWave, false),
        _ => (UnderlinePattern::Single, false),
    };
    Some(Underline {
        pattern,
        heavy,
        words: val(n) == Some("words"),
        color: attr(n, "color").and_then(hex),
    })
}

fn band_size(n: Node) -> Option<usize> {
    let size = val(n).and_then(integer)?;
    usize::try_from(size).ok().filter(|size| *size > 0)
}

fn table_look(n: Node) -> TableLook {
    let bits = val(n).and_then(|v| u32::from_str_radix(v, 16).ok());
    let part = |name, bit: u32, default: bool| match attr(n, name) {
        Some(value) => is_on(Some(value)),
        None => bits.map_or(default, |bits| bits & bit != 0),
    };
    TableLook {
        first_row: part("firstRow", 0x20, false),
        last_row: part("lastRow", 0x40, false),
        first_column: part("firstColumn", 0x80, false),
        last_column: part("lastColumn", 0x100, false),
        row_bands: !part("noHBand", 0x200, false),
        column_bands: !part("noVBand", 0x400, false),
    }
}

pub(super) fn alignment(value: &str) -> Alignment {
    match value {
        "center" => Alignment::Center,
        "right" | "end" => Alignment::End,
        "both" | "lowKashida" | "mediumKashida" | "highKashida" => Alignment::Justify,
        "distribute" | "thaiDistribute" => Alignment::Distribute,
        _ => Alignment::Start,
    }
}

fn line_height(n: Node) -> LineHeight {
    LineHeight {
        height: length(n, "line"),
        rule: attr(n, "lineRule").map(|rule| match rule {
            "exact" => LineRule::Exact,
            "atLeast" => LineRule::AtLeast,
            _ => LineRule::Multiple,
        }),
    }
}

fn tab_stop(tab: Node, position: Twips) -> TabStop {
    TabStop {
        position,
        align: match val(tab) {
            Some("clear") => TabAlign::Clear,
            Some("center") => TabAlign::Center,
            Some("right" | "end") => TabAlign::End,
            Some("decimal") => TabAlign::Decimal,
            _ => TabAlign::Start,
        },
        leader: attr(tab, "leader").and_then(tab_leader),
    }
}

/// The character that fills the space of a tab.
pub(super) fn tab_leader(name: &str) -> Option<char> {
    Some(match name {
        "dot" => '.',
        "hyphen" => '-',
        "underscore" | "heavy" => '_',
        "middleDot" => '\u{B7}',
        _ => return None,
    })
}

pub(super) fn width(n: Node) -> Option<Width> {
    let value = attr(n, "w")?;
    if let Some(percent) = value.trim().strip_suffix('%') {
        let percent: f32 = percent.parse().ok()?;
        return Some(Width::Percent50((percent * 50.0).round() as i32));
    }
    match attr(n, "type") {
        Some("pct") => integer(value).map(Width::Percent50),
        Some("auto" | "nil") => Some(Width::Auto),
        _ => super::xml::measure(value).map(Width::Fixed),
    }
}

fn cell_margins(node: Node) -> CellMargins {
    let mut out = CellMargins::default();
    for n in children(node) {
        let size = length(n, "w").map(|v| v.max(Twips::ZERO));
        match n.tag_name().name() {
            "top" => out.top = size,
            "left" | "start" => out.start = size,
            "bottom" => out.bottom = size,
            "right" | "end" => out.end = size,
            _ => {}
        }
    }
    out
}

/// Background of a `w:shd` element. A pattern becomes the mean of its colours,
/// as in LibreOffice's `CellColorHandler::getProperties` (MPL-2.0).
fn shading(n: Node) -> Option<Rgb> {
    let fill = attr(n, "fill").and_then(hex);
    let pattern = val(n).unwrap_or("clear");
    // Part of the area that the pattern covers.
    let share = match (pattern, pattern.strip_prefix("pct")) {
        ("clear" | "nil", _) => return fill.filter(|_| pattern == "clear"),
        ("solid", _) => 1.0,
        // Halves of a percent are missing from the names.
        (_, Some("12" | "37" | "62" | "87")) => {
            pattern[3..].parse().map_or(0.0, |v: f32| v + 0.5) / 100.0
        }
        (_, Some(percent)) => percent.parse().unwrap_or(0.0) / 100.0,
        _ => 1.0 / 3.0,
    };
    let color = attr(n, "color").and_then(hex).unwrap_or(Rgb(0, 0, 0));
    Some(mix(color, fill.unwrap_or(Rgb(255, 255, 255)), share))
}

pub(crate) fn hex(value: &str) -> Option<Rgb> {
    let value = value.strip_prefix('#').unwrap_or(value);
    if value.len() != 6 {
        return None;
    }
    let rgb = u32::from_str_radix(value, 16).ok()?;
    Some(Rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

fn highlight(name: &str) -> Option<Rgb> {
    Some(match name {
        "black" => Rgb(0, 0, 0),
        "blue" => Rgb(0, 0, 255),
        "cyan" => Rgb(0, 255, 255),
        "green" => Rgb(0, 255, 0),
        "magenta" => Rgb(255, 0, 255),
        "red" => Rgb(255, 0, 0),
        "yellow" => Rgb(255, 255, 0),
        "white" => Rgb(255, 255, 255),
        "darkBlue" => Rgb(0, 0, 128),
        "darkCyan" => Rgb(0, 128, 128),
        "darkGreen" => Rgb(0, 128, 0),
        "darkMagenta" => Rgb(128, 0, 128),
        "darkRed" => Rgb(128, 0, 0),
        "darkYellow" => Rgb(128, 128, 0),
        "darkGray" => Rgb(128, 128, 128),
        "lightGray" => Rgb(192, 192, 192),
        _ => return None,
    })
}
