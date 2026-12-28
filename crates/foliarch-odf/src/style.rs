//! Styles and the properties that they inherit from each other.

use std::collections::{HashMap, HashSet};

use foliarch_core::Twips;
use foliarch_core::word::{
    Border, BorderStyle, Color, Emphasis, FontClass, FontInfo, Relief, Rgb, RunProps, Underline,
    UnderlinePattern, VerticalAlign,
};
use roxmltree::Node;

use crate::cell::USUAL;
use crate::graphic::GRAPHIC;
use crate::xml::{
    child, children, color, font_name, get, is, is_true, length, local, number, percent, points,
};

/// Layer of the notes that people draw during a show, whose properties
/// LibreOffice 6.2 to 6.4 wrote wrongly.
pub(crate) const SHOW_LAYER: &str = "DrawnInSlideshow";
/// Longest chain of styles that is followed.
const MAX_CHAIN: usize = 64;

/// The styles that a part of a document can refer to.
#[derive(Default)]
pub(crate) struct Styles<'d, 'x> {
    /// Styles by family and name.
    named: HashMap<(&'d str, &'d str), Node<'d, 'x>>,
    /// Default styles by family.
    defaults: HashMap<&'d str, Node<'d, 'x>>,
    data: HashMap<&'d str, Node<'d, 'x>>,
    fonts: HashMap<&'d str, String>,
    /// Gradients, images and the like by their names.
    drawn: HashMap<&'d str, Node<'d, 'x>>,
    pub layouts: HashMap<&'d str, Node<'d, 'x>>,
    /// Designs of the tables on slides.
    pub templates: HashMap<&'d str, Node<'d, 'x>>,
    pub masters: Vec<Node<'d, 'x>>,
    /// Layers of drawings whose objects are not printed.
    pub hidden_layers: HashSet<&'d str>,
    /// Styles of lists, and that of headings.
    pub lists: HashMap<&'d str, Node<'d, 'x>>,
    pub outline: Option<Node<'d, 'x>>,
    /// How notes are numbered.
    pub notes: Vec<Node<'d, 'x>>,
    /// The start of a line is its left side in old documents.
    pub start_is_left: bool,
    /// Whether angles of gradients without a unit are in tenths of a degree.
    pub angles_in_tenths: bool,
}

/// A style with those that it inherits from, the nearest first.
#[derive(Clone, Default)]
pub(crate) struct Chain<'d, 'x> {
    pub styles: Vec<Node<'d, 'x>>,
    /// Whether the last one is the default of the family.
    has_default: bool,
}

impl<'d, 'x: 'd> Chain<'d, 'x> {
    /// A chain of styles without a default.
    pub fn of(styles: Vec<Node<'d, 'x>>) -> Self {
        Self {
            styles,
            has_default: false,
        }
    }

    /// The elements with properties of a kind, the nearest first.
    pub fn properties(&self, kind: &'static str) -> impl DoubleEndedIterator<Item = Node<'d, 'x>> {
        let all = self.styles.iter().filter_map(move |n| {
            // Cells in documents of newer programs have them there.
            let is_cell = || get(*n, "style:family") == Some("table-cell");
            child(*n, kind).or_else(|| match kind {
                GRAPHIC if is_cell() => child(*n, "loext:graphic-properties"),
                _ => None,
            })
        });
        all.collect::<Vec<_>>().into_iter()
    }

    /// The nearest value of a property.
    pub fn get(&self, kind: &'static str, name: &str) -> Option<&'d str> {
        self.properties(kind).find_map(|n| get(n, name))
    }

    /// The nearest value of an attribute of the styles themselves.
    pub fn attribute(&self, name: &str) -> Option<&'d str> {
        self.styles.iter().find_map(|n| get(*n, name))
    }

    /// The same without the default style of the family.
    pub fn without_default(&self) -> Self {
        let count = self.styles.len() - usize::from(self.has_default);
        Self {
            styles: self.styles[..count].to_vec(),
            has_default: false,
        }
    }
}

impl<'d, 'x: 'd> Styles<'d, 'x> {
    /// Reads `office:styles`, `office:automatic-styles` and the other lists of
    /// the roots of documents. Later ones win.
    pub fn read(lists: impl IntoIterator<Item = Node<'d, 'x>>) -> Self {
        let mut out = Self::default();
        for n in lists.into_iter().flat_map(|n| n.children()) {
            let name = get(n, "style:name").or_else(|| get(n, "draw:name"));
            let name = name.unwrap_or_default();
            match local(n, "style") {
                "style" => {
                    let family = get(n, "style:family").unwrap_or_default();
                    out.named.insert((family, name), n);
                }
                "default-style" => {
                    let family = get(n, "style:family").unwrap_or_default();
                    out.defaults.insert(family, n);
                }
                "font-face" => {
                    let family = get(n, "svg:font-family").unwrap_or(name);
                    out.fonts
                        .extend(font_name(family).map(|family| (name, family)));
                }
                "page-layout" => drop(out.layouts.insert(name, n)),
                "master-page" => out.masters.push(n),
                _ if is(n, "table:table-template") => {
                    let name = get(n, "table:name").or_else(|| get(n, "text:style-name"));
                    out.templates.insert(name.unwrap_or_default(), n);
                }
                _ if is(n, "draw:layer-set") => {
                    let is_hidden = |n: &Node| {
                        matches!(get(*n, "draw:display"), Some("none" | "screen"))
                            && get(*n, "draw:name") != Some(SHOW_LAYER)
                    };
                    let hidden = children(Some(n), "draw:layer").filter(is_hidden);
                    out.hidden_layers
                        .extend(hidden.filter_map(|n| get(n, "draw:name")));
                }
                _ if is(n, "text:list-style") => drop(out.lists.insert(name, n)),
                _ if is(n, "text:notes-configuration") => out.notes.push(n),
                _ if is(n, "text:outline-style") => {
                    out.outline = Some(n);
                    out.lists.extend((!name.is_empty()).then_some((name, n)));
                }
                _ if local(n, "number").ends_with("-style") => drop(out.data.insert(name, n)),
                _ if !local(n, "draw").is_empty() => drop(out.drawn.insert(name, n)),
                _ => {}
            }
        }
        out
    }

    pub fn chain(&self, family: &'d str, name: Option<&'d str>) -> Chain<'d, 'x> {
        let mut styles = Vec::new();
        let mut next = name;
        while let Some(style) = next.and_then(|name| self.named.get(&(family, name))) {
            if styles.len() >= MAX_CHAIN {
                break;
            }
            styles.push(*style);
            next = get(*style, "style:parent-style-name");
            // `ScStyleSheet::SetParent`: the styles of cells that name none
            // inherit from the usual one.
            let is_known = next.is_some_and(|name| self.has(family, name));
            if family == "table-cell" && !is_known && get(*style, "style:name") != Some(USUAL) {
                next = Some(USUAL);
            }
        }
        let default = self.defaults.get(family);
        styles.extend(default);
        Chain {
            styles,
            has_default: default.is_some(),
        }
    }

    /// All styles of a family by name, with those that they inherit from.
    pub fn all(&self, family: &'d str) -> impl Iterator<Item = (&'d str, Chain<'d, 'x>)> {
        let names = self.named.keys().filter(move |(own, _)| *own == family);
        names.map(move |(_, name)| (*name, self.chain(family, Some(name))))
    }

    pub fn has(&self, family: &'d str, name: &'d str) -> bool {
        self.named.contains_key(&(family, name))
    }

    /// The name of a style that the document can also give by its display name.
    pub fn resolve(&self, family: &'d str, name: &'d str) -> &'d str {
        if self.has(family, name) {
            return name;
        }
        let mut all = self.named.iter();
        let own = all
            .find(|((own, _), n)| *own == family && get(**n, "style:display-name") == Some(name));
        own.map_or(name, |((_, name), _)| name)
    }

    /// A style without those that it inherits from.
    pub fn named(&self, family: &str, name: &str) -> Option<Node<'d, 'x>> {
        self.named.get(&(family, name)).copied()
    }

    /// Takes the formats of numbers that only others have. LibreOffice writes some that cells use
    /// next to those of headers.
    pub fn add_formats(&mut self, other: &Self) {
        for (name, n) in &other.data {
            self.data.entry(name).or_insert(*n);
        }
    }

    pub fn data(&self, name: &str) -> Option<Node<'d, 'x>> {
        self.data.get(name).copied()
    }

    /// A gradient, picture, hatch, marker or dash.
    pub fn drawn(&self, name: &str) -> Option<Node<'d, 'x>> {
        self.drawn.get(name).copied()
    }

    /// Character formatting of a style.
    pub fn run_props(&self, chain: &Chain<'d, 'x>) -> RunProps {
        self.run_props_over(chain, None)
    }

    /// The same for text that has a size without the style.
    pub fn run_props_over(&self, chain: &Chain<'d, 'x>, size: Option<Twips>) -> RunProps {
        let mut out = RunProps::default();
        for n in chain.properties("style:text-properties").rev() {
            out.overlay(&self.text_properties(n, out.size.or(size)));
        }
        out
    }

    /// Reads `style:text-properties`. Sizes in percent refer to `size`.
    fn text_properties(&self, n: Node<'d, 'x>, size: Option<Twips>) -> RunProps {
        let own = |name: &str| -> Option<&'d str> { get(n, name) };
        let font = |face: &str, family: &str| {
            let named = own(face).and_then(|name| self.fonts.get(name).cloned());
            let family = own(family).and_then(font_name);
            family.or(named)
        };
        let font_size = |name: &str| {
            let value = own(name)?;
            let points = match percent(value) {
                Some(share) => size.unwrap_or(Twips(200)).to_points() * share as f32,
                None => points(value)? as f32,
            };
            Some(Twips::from_points(points.clamp(0.0, 1000.0)))
        };
        let weight = |name: &str| {
            let own = own(name)?;
            Some(matches!(own, "bold" | "600" | "700" | "800" | "900"))
        };
        let slant = |name: &str| Some(own(name)? != "normal");
        let language = |language: &str, country: &str| {
            let language = own(language).filter(|v| *v != "none")?;
            let country = own(country).filter(|v| *v != "none");
            Some(match country {
                Some(country) => format!("{language}-{country}"),
                None => language.to_owned(),
            })
        };
        let strike = own("style:text-line-through-style").map(|v| v != "none");
        let is_double = own("style:text-line-through-type") == Some("double");
        let color = match is_true(own("style:use-window-font-color")) {
            true => Some(Color::Auto),
            false => own("fo:color").and_then(color).map(Color::Rgb),
        };
        let position = own("style:text-position");
        RunProps {
            font: font("style:font-name", "fo:font-family"),
            font_east_asia: font("style:font-name-asian", "style:font-family-asian"),
            font_complex: font("style:font-name-complex", "style:font-family-complex"),
            language: language("fo:language", "fo:country"),
            language_east_asia: language("style:language-asian", "style:country-asian"),
            size: font_size("fo:font-size"),
            size_complex: font_size("style:font-size-complex"),
            bold: weight("fo:font-weight"),
            bold_complex: weight("style:font-weight-complex"),
            italic: slant("fo:font-style"),
            italic_complex: slant("style:font-style-complex"),
            underline: underline(n),
            strike: strike.map(|is_set| is_set && !is_double),
            double_strike: strike.map(|is_set| is_set && is_double),
            outline: own("style:text-outline").map(|v| v == "true"),
            shadow: own("fo:text-shadow").map(|v| v != "none"),
            relief: own("style:font-relief").map(|v| match v {
                "embossed" => Relief::Embossed,
                "engraved" => Relief::Engraved,
                _ => Relief::None,
            }),
            // The kind of mark and "above" or "below". Those below are dots.
            emphasis: own("style:text-emphasize").map(|v| match v.split_whitespace().next() {
                None | Some("none") => Emphasis::None,
                _ if v.ends_with("below") => Emphasis::DotBelow,
                Some("accent") => Emphasis::Comma,
                Some("circle") => Emphasis::Circle,
                Some(_) => Emphasis::Dot,
            }),
            color,
            background: own("fo:background-color").map(self::color),
            vertical_align: position.and_then(|v| {
                let place = v.split_whitespace().next()?;
                Some(match (place, percent(place)) {
                    ("super", _) => VerticalAlign::Superscript,
                    ("sub", _) => VerticalAlign::Subscript,
                    (_, Some(share)) if share > 0.0 => VerticalAlign::Superscript,
                    (_, Some(share)) if share < 0.0 => VerticalAlign::Subscript,
                    _ => VerticalAlign::Baseline,
                })
            }),
            caps: own("fo:text-transform").map(|v| v == "uppercase"),
            small_caps: own("fo:font-variant").map(|v| v == "small-caps"),
            hidden: own("text:display").map(|v| v == "none"),
            spacing: own("fo:letter-spacing").map(|v| length(v).unwrap_or_default()),
            scale: own("style:text-scale")
                .and_then(percent)
                .map(|share| (share * 100.0).clamp(1.0, 600.0) as u16),
            kerning: own("style:letter-kerning").map(|v| v == "true"),
            border: box_around(n),
            // It belongs to the colour, and means nothing without one.
            transparency: color.map(|color| match (color, own("loext:opacity")) {
                (Color::Auto, _) | (_, None) => 0,
                (_, Some(share)) => {
                    let share = percent(share).unwrap_or(1.0).clamp(0.0, 1.0);
                    ((1.0 - share) * 100.0).round() as u8
                }
            }),
            ..Default::default()
        }
    }

    /// What the document says about its fonts.
    pub fn font_info(lists: impl IntoIterator<Item = Node<'d, 'x>>) -> HashMap<String, FontInfo> {
        let mut out = HashMap::new();
        let faces = lists.into_iter().flat_map(|n| n.children());
        for n in faces.filter(|n| is(*n, "style:font-face")) {
            let family = get(n, "svg:font-family").or_else(|| get(n, "style:name"));
            let class = match get(n, "style:font-family-generic") {
                // LibreOffice also writes this if it does not know better.
                Some("roman") if family.is_some_and(is_sans) => None,
                Some("roman") => Some(FontClass::Serif),
                Some("swiss") => Some(FontClass::Sans),
                Some("modern") => Some(FontClass::Mono),
                _ if get(n, "style:font-pitch") == Some("fixed") => Some(FontClass::Mono),
                _ => None,
            };
            if let (Some(family), Some(_)) = (family.and_then(font_name), class) {
                let info = FontInfo {
                    class,
                    ..Default::default()
                };
                let known = out.entry(family).or_insert_with(|| info.clone());
                if known.class == Some(FontClass::Serif) {
                    *known = info;
                }
            }
        }
        out
    }
}

/// The box around characters. The model has one line for all sides.
fn box_around(n: Node) -> Option<Border> {
    const SIDES: [&str; 5] = ["", "-top", "-right", "-bottom", "-left"];
    let first = |name: &str| {
        let mut all = SIDES.iter();
        all.find_map(|side| get(n, &format!("{name}{side}")))
    };
    let border = border(first("fo:border")?)?;
    Some(Border {
        space: first("fo:padding").and_then(length).unwrap_or_default(),
        ..border
    })
}

fn underline(n: Node) -> Option<Option<Underline>> {
    let style = get(n, "style:text-underline-style")?;
    let is_double = get(n, "style:text-underline-type") == Some("double");
    let width = get(n, "style:text-underline-width");
    let pattern = match style {
        "none" => return Some(None),
        "dotted" => UnderlinePattern::Dotted,
        "dash" => UnderlinePattern::Dashed,
        "long-dash" => UnderlinePattern::LongDashed,
        "dot-dash" => UnderlinePattern::DotDash,
        "dot-dot-dash" => UnderlinePattern::DotDotDash,
        "wave" if is_double => UnderlinePattern::DoubleWave,
        "wave" => UnderlinePattern::Wave,
        _ if is_double => UnderlinePattern::Double,
        _ => UnderlinePattern::Single,
    };
    Some(Some(Underline {
        pattern,
        heavy: matches!(width, Some("bold" | "thick")),
        words: get(n, "style:text-underline-mode") == Some("skip-white-space"),
        color: get(n, "style:text-underline-color").and_then(color),
    }))
}

/// Reads a border such as `0.74pt solid #000000`.
pub(crate) fn border(value: &str) -> Option<Border> {
    let mut out = Border {
        style: BorderStyle::Single,
        width: Twips::ZERO,
        color: Rgb(0, 0, 0),
        space: Twips::ZERO,
    };
    for word in value.split_whitespace() {
        out.style = match word {
            "none" | "hidden" => return None,
            "solid" => BorderStyle::Single,
            "double" | "double-thin" => BorderStyle::Double,
            "dotted" => BorderStyle::Dotted,
            "dashed" => BorderStyle::Dashed,
            "fine-dashed" => BorderStyle::FineDashed,
            "dash-dot" => BorderStyle::DotDash,
            "dash-dot-dot" => BorderStyle::DotDotDash,
            "groove" => BorderStyle::Engraved,
            "ridge" => BorderStyle::Embossed,
            "inset" => BorderStyle::Inset,
            "outset" => BorderStyle::Outset,
            "thin" | "medium" | "thick" => {
                out.width = Twips(match word {
                    "thin" => 15,
                    "medium" => 35,
                    _ => 50,
                });
                continue;
            }
            _ => {
                if let Some(width) = length(word) {
                    out.width = Twips(width.0.clamp(1, 200));
                }
                if let Some(color) = color(word) {
                    out.color = color;
                }
                continue;
            }
        };
    }
    (out.width > Twips::ZERO).then_some(out)
}

/// A number of degrees such as `90` or `1.57rad`.
pub(crate) fn degrees(n: Node, name: &str) -> Option<f64> {
    if let Some(value) = number::<f64>(n, name) {
        return Some(value).filter(|v| v.is_finite());
    }
    let value = get(n, name)?.trim();
    let scaled = |unit: &str, scale: f64| {
        let number: f64 = value.strip_suffix(unit)?.trim().parse().ok()?;
        number.is_finite().then_some(number * scale)
    };
    scaled("deg", 1.0)
        .or_else(|| scaled("grad", 0.9))
        .or_else(|| scaled("rad", 180.0 / std::f64::consts::PI))
}

/// Whether the name of a font says that it has no serifs.
fn is_sans(family: &str) -> bool {
    family.to_lowercase().contains("sans")
}

/// Lists with styles among the children of a root.
pub(crate) fn lists<'d, 'x: 'd>(
    root: Node<'d, 'x>,
    names: &'static [&'static str],
) -> impl Iterator<Item = Node<'d, 'x>> {
    names
        .iter()
        .flat_map(move |name| children(Some(root), name))
}
