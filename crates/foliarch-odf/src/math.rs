//! Reader for formulas in MathML, which embedded objects store.

use foliarch_core::Twips;
use foliarch_core::drawing::{DrawingContent, Shape, TextBox, TextFit};
use foliarch_core::geometry::WHOLE;
use foliarch_core::math::{
    ColumnAlign, Equation, FractionStyle, MathAlphabet, MathAnchor, MathDisplay, MathGap,
    MathJustification, MathKind, MathLine, MathNode, MathRow, MathStyle, MathSymbols,
};
use foliarch_core::word::{
    Block, CellAlign, Color, Inline, Paragraph, Run, RunProps, TextDirection,
};
use roxmltree::Node;

use crate::xml::color;

const MATHML: &str = "http://www.w3.org/1998/Math/MathML";
/// Deepest nesting of structures that is read.
const MAX_DEPTH: usize = 64;
const MAX_COLUMNS: usize = 64;

/// Name of an element of MathML.
fn tag<'x>(n: Node<'x, '_>) -> &'x str {
    match n.tag_name().namespace() == Some(MATHML) {
        true => n.tag_name().name(),
        false => "",
    }
}

fn attribute<'x>(n: Node<'x, '_>, name: &str) -> Option<&'x str> {
    let mut all = n.attributes();
    all.find(|a| a.name() == name).map(|a| a.value())
}

fn elements<'d, 'x>(n: Node<'d, 'x>) -> Vec<Node<'d, 'x>> {
    n.children().filter(|n| !tag(*n).is_empty()).collect()
}

/// The formula in a document, or nothing if it is of another kind.
pub(crate) fn find<'d, 'x>(root: Node<'d, 'x>) -> Option<Node<'d, 'x>> {
    let is_math = |n: &Node| tag(*n) == "math";
    match is_math(&root) {
        true => Some(root),
        false => root.children().find(is_math),
    }
}

/// Draws a formula as large as its object allows. `size` is that of its
/// letters before.
pub(crate) fn draw(math: Node, size: Twips) -> DrawingContent {
    let content = Reader::default().row(&elements(math), 0);
    let props = RunProps {
        size: Some(size),
        ..Default::default()
    };
    let equation = Equation {
        display: Some(MathDisplay {
            justification: MathJustification::Center,
            wrap_indent: Twips::ZERO,
        }),
        lines: vec![MathLine {
            content,
            below_operator: None,
        }],
    };
    let paragraph = Paragraph {
        runs: vec![Run {
            props: props.into(),
            content: vec![Inline::Equation(equation.into())],
            ..Default::default()
        }],
        ..Default::default()
    };
    DrawingContent::Shape(Shape {
        text: Some(TextBox {
            blocks: vec![Block::Paragraph(paragraph)].into(),
            before: Vec::new(),
            continues: false,
            area: WHOLE,
            insets: [Twips::ZERO; 4],
            direction: TextDirection::Horizontal,
            stays_upright: false,
            rotation: 0.0,
            clips: false,
            align: CellAlign::Center,
            place: None,
            columns: None,
            fit: TextFit::Zoom,
            color: None,
            warp: None,
        }),
        ..Default::default()
    })
}

/// Formatting that elements pass on to those inside.
#[derive(Clone, Default)]
struct Reader {
    props: RunProps,
    variant: Option<MathStyle>,
}

impl Reader {
    fn node(&self, kind: MathKind) -> MathNode {
        MathNode {
            props: self.props.clone(),
            kind,
        }
    }

    /// Reads items that follow each other. A large operator takes the next one
    /// as its operand.
    fn row(&self, all: &[Node], depth: usize) -> MathRow {
        let mut out = MathRow::new();
        if depth > MAX_DEPTH {
            return out;
        }
        let mut rest = all;
        while let [n, after @ ..] = rest {
            rest = after;
            if let Some((operator, limits_over, [sub, sup])) = large_operator(*n) {
                let part = |n: Option<Node>| n.map(|n| self.row(&[n], depth + 1));
                let body = rest.first().copied();
                rest = rest.get(1..).unwrap_or_default();
                out.push(self.node(MathKind::Nary {
                    operator,
                    grow: false,
                    limits_over,
                    sub: part(sub),
                    sup: part(sup),
                    body: part(body).unwrap_or_default(),
                }));
                continue;
            }
            self.item(*n, depth, &mut out);
        }
        out
    }

    fn item(&self, n: Node, depth: usize, out: &mut MathRow) {
        let inside = elements(n);
        let part = |i: usize| match inside.get(i) {
            Some(n) => self.row(&[*n], depth + 1),
            None => MathRow::new(),
        };
        let kind = match tag(n) {
            "semantics" | "maction" => {
                out.extend(part(0));
                return;
            }
            "annotation" | "annotation-xml" | "mspace" | "none" => return,
            "mrow" | "math" | "mpadded" | "merror" | "menclose" => match brackets(&inside) {
                Some((open, close, inside)) => MathKind::Delimiters {
                    open,
                    close,
                    separator: None,
                    grow: true,
                    centered: true,
                    parts: vec![self.row(inside, depth + 1)],
                },
                None => {
                    out.extend(self.row(&inside, depth + 1));
                    return;
                }
            },
            "mstyle" => {
                out.extend(self.with(n).row(&inside, depth + 1));
                return;
            }
            "mi" | "mn" | "mo" | "mtext" | "ms" => {
                out.extend(self.with(n).token(n));
                return;
            }
            "mfrac" => MathKind::Fraction {
                style: match attribute(n, "bevelled") {
                    Some("true") => FractionStyle::Skewed,
                    _ if is_zero(attribute(n, "linethickness")) => FractionStyle::NoBar,
                    _ => FractionStyle::Bar,
                },
                numerator: part(0),
                denominator: part(1),
            },
            "msqrt" => MathKind::Radical {
                degree: None,
                radicand: self.row(&inside, depth + 1),
            },
            "mroot" => MathKind::Radical {
                degree: Some(part(1)),
                radicand: part(0),
            },
            "msub" | "msup" | "msubsup" => MathKind::Scripts {
                base: part(0),
                sub: (tag(n) != "msup").then(|| part(1)),
                sup: match tag(n) {
                    "msub" => None,
                    "msup" => Some(part(1)),
                    _ => Some(part(2)),
                },
                before: false,
            },
            "mmultiscripts" => {
                out.extend(self.scripts(&inside, depth));
                return;
            }
            "munder" => self.stacked(part(0), &inside, 1, None, depth),
            "mover" => self.stacked(part(0), &inside, 0, inside.get(1), depth),
            "munderover" => {
                let lower = self.stacked(part(0), &inside, 1, None, depth);
                self.stacked(vec![self.node(lower)], &inside, 0, inside.get(2), depth)
            }
            "mfenced" => {
                let sign = |name, usual| match attribute(n, name) {
                    Some(own) => own.trim().chars().next(),
                    None => Some(usual),
                };
                MathKind::Delimiters {
                    open: sign("open", '('),
                    close: sign("close", ')'),
                    separator: sign("separators", ','),
                    grow: true,
                    centered: true,
                    parts: inside.iter().map(|n| self.row(&[*n], depth + 1)).collect(),
                }
            }
            "mtable" => self.table(n, &inside, depth),
            "mphantom" => MathKind::Phantom {
                visible: false,
                zero: [false; 3],
                body: self.row(&inside, depth + 1),
            },
            _ => {
                out.extend(self.row(&inside, depth + 1));
                return;
            }
        };
        out.push(self.node(kind));
    }

    /// The same with the formatting that an element sets.
    fn with(&self, n: Node) -> Self {
        let mut out = self.clone();
        let own = attribute(n, "mathcolor").or_else(|| attribute(n, "color"));
        if let Some(color) = own.and_then(|own| color(own).or_else(|| named(own))) {
            out.props.color = Some(Color::Rgb(color));
        }
        if let Some(own) = attribute(n, "mathvariant").or_else(|| attribute(n, "fontstyle")) {
            out.variant = Some(variant(own));
        } else if attribute(n, "fontweight") == Some("bold") {
            let mut style = out.variant.unwrap_or_default();
            style.bold = true;
            out.variant = Some(style);
        }
        out
    }

    fn token(&self, n: Node) -> Option<MathNode> {
        let text: String = n.children().filter_map(|n| n.text()).collect();
        let words: Vec<_> = text.split_whitespace().collect();
        let text: String = words.join(" ").chars().map(sign).collect();
        if text.is_empty() || text == "\u{2061}" || text == "\u{2062}" {
            return None;
        }
        Some(self.node(match tag(n) {
            "mtext" | "ms" => MathKind::Text(text),
            kind => MathKind::Symbols(MathSymbols {
                // Only names of one letter lean by themselves.
                style: self.variant.unwrap_or(MathStyle {
                    italic: kind == "mi" && text.chars().count() == 1,
                    ..Default::default()
                }),
                text,
                literal: false,
            }),
        }))
    }

    /// Something below or above a base: an accent, a line, a brace or a limit.
    fn stacked(
        &self,
        base: MathRow,
        all: &[Node],
        below: usize,
        above: Option<&Node>,
        depth: usize,
    ) -> MathKind {
        let n = above.or_else(|| all.get(below));
        let is_above = above.is_some();
        let text = n.filter(|n| tag(**n) == "mo").and_then(|n| n.text());
        let mut signs = text.unwrap_or_default().trim().chars();
        let only = signs.next().filter(|_| signs.next().is_none()).map(sign);
        match only {
            Some('\u{AF}' | '\u{203E}' | '_' | '\u{332}' | '\u{305}' | '\u{2015}') => {
                MathKind::Bar {
                    above: is_above,
                    base,
                }
            }
            Some(sign @ ('\u{23DC}'..='\u{23E1}')) => MathKind::GroupSign {
                sign,
                above: is_above,
                sign_on_baseline: false,
                base,
            },
            Some(sign) if is_above && accent(sign).is_some() => MathKind::Accent {
                accent: accent(sign).unwrap_or(sign),
                base,
            },
            _ => MathKind::Limit {
                above: is_above,
                base,
                limit: n.map(|n| self.row(&[*n], depth + 1)).unwrap_or_default(),
            },
        }
    }

    /// Scripts on both sides, where those before the base follow a mark.
    fn scripts(&self, all: &[Node], depth: usize) -> MathRow {
        let Some((base, rest)) = all.split_first() else {
            return MathRow::new();
        };
        let middle = rest.iter().position(|n| tag(*n) == "mprescripts");
        let (after, before) = rest.split_at(middle.unwrap_or(rest.len()));
        let part = |all: &[Node], first: usize| {
            let own = all.iter().skip(first).step_by(2).copied();
            let own: Vec<_> = own.filter(|n| tag(*n) != "none").collect();
            (!own.is_empty()).then(|| self.row(&own, depth + 1))
        };
        let mut out = self.row(&[*base], depth + 1);
        let before = before.get(1..).unwrap_or_default();
        for (all, is_before) in [(after, false), (before, true)] {
            let (sub, sup) = (part(all, 0), part(all, 1));
            if sub.is_some() || sup.is_some() {
                out = vec![self.node(MathKind::Scripts {
                    base: out,
                    sub,
                    sup,
                    before: is_before,
                })];
            }
        }
        out
    }

    fn table(&self, n: Node, rows: &[Node], depth: usize) -> MathKind {
        let align = |value: &str| match value {
            "left" => ColumnAlign::Left,
            "right" => ColumnAlign::Right,
            _ => ColumnAlign::Center,
        };
        let rows: Vec<Vec<MathRow>> = rows
            .iter()
            .map(|n| {
                let cells = elements(*n).into_iter().take(MAX_COLUMNS);
                cells.map(|n| self.row(&elements(n), depth + 1)).collect()
            })
            .collect();
        let own = attribute(n, "columnalign").unwrap_or_default();
        MathKind::Matrix {
            columns: own
                .split_whitespace()
                .take(MAX_COLUMNS)
                .map(align)
                .collect(),
            anchor: MathAnchor::Center,
            row_gap: MathGap::Ems(0.0),
            column_gap: MathGap::Ems(1.0),
            rows,
        }
    }
}

/// A sum, an integral or the like with its limits, below and above.
fn large_operator<'d, 'x>(n: Node<'d, 'x>) -> Option<(char, bool, [Option<Node<'d, 'x>>; 2])> {
    let inside = elements(n);
    let get = |i: usize| inside.get(i).copied();
    let (base, limits_over, limits) = match tag(n) {
        "mo" => (n, false, [None; 2]),
        "munder" => (get(0)?, true, [get(1), None]),
        "mover" => (get(0)?, true, [None, get(1)]),
        "munderover" => (get(0)?, true, [get(1), get(2)]),
        "msub" => (get(0)?, false, [get(1), None]),
        "msup" => (get(0)?, false, [None, get(1)]),
        "msubsup" => (get(0)?, false, [get(1), get(2)]),
        _ => return None,
    };
    let mut base = base;
    while let ("mrow" | "mstyle", [only]) = (tag(base), elements(base).as_slice()) {
        base = *only;
    }
    let mut signs = base.text().filter(|_| tag(base) == "mo")?.trim().chars();
    let sign = signs.next().filter(|_| signs.next().is_none())?;
    let is_large = matches!(
        sign,
        '\u{220F}'..='\u{2211}' | '\u{222B}'..='\u{2233}' | '\u{22C0}'..='\u{22C3}'
            | '\u{2A00}'..='\u{2A1C}'
    );
    is_large.then_some((sign, limits_over, limits))
}

/// Brackets as high as what is between them.
fn brackets<'a, 'd, 'x>(
    all: &'a [Node<'d, 'x>],
) -> Option<(Option<char>, Option<char>, &'a [Node<'d, 'x>])> {
    let [first, inside @ .., last] = all else {
        return None;
    };
    let is_bracket = |n: Node| {
        tag(n) == "mo"
            && attribute(n, "stretchy") != Some("false")
            && (attribute(n, "fence") == Some("true") || attribute(n, "stretchy") == Some("true"))
    };
    if inside.is_empty() || !is_bracket(*first) || !is_bracket(*last) {
        return None;
    }
    let text = |n: Node| {
        n.text()
            .and_then(|text| text.trim().chars().next())
            .map(sign)
    };
    let is_plain = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let (open, close) = (text(*first), text(*last));
    (is_plain(open) && is_plain(close)).then_some((open, close, inside))
}

/// Replaces signs that old versions wrote with their places in the font
/// StarSymbol. The annotations of their formulas name what they are.
fn sign(c: char) -> char {
    match c {
        '\u{E083}' => '+',
        '\u{E085}' => '>',
        '\u{E09E}' => '(',
        '\u{E09F}' => ')',
        '\u{E0C6}' => '\u{3C0}',
        c => c,
    }
}

fn accent(sign: char) -> Option<char> {
    Some(match sign {
        '^' | '\u{2C6}' | '\u{302}' => '\u{302}',
        '~' | '\u{2DC}' | '\u{303}' | '\u{223C}' => '\u{303}',
        '\u{2D9}' | '\u{307}' | '.' => '\u{307}',
        '\u{A8}' | '\u{308}' => '\u{308}',
        '\u{20DB}' => '\u{20DB}',
        '\u{B4}' | '\u{301}' => '\u{301}',
        '`' | '\u{300}' => '\u{300}',
        '\u{2D8}' | '\u{306}' => '\u{306}',
        '\u{2C7}' | '\u{30C}' => '\u{30C}',
        '\u{2DA}' | '\u{30A}' => '\u{30A}',
        '\u{2192}' | '\u{20D7}' => '\u{20D7}',
        _ => return None,
    })
}

fn variant(value: &str) -> MathStyle {
    MathStyle {
        alphabet: match value {
            _ if value.contains("script") => MathAlphabet::Script,
            _ if value.contains("fraktur") => MathAlphabet::Fraktur,
            _ if value.contains("double-struck") => MathAlphabet::DoubleStruck,
            _ if value.contains("sans-serif") => MathAlphabet::SansSerif,
            "monospace" => MathAlphabet::Monospace,
            _ => MathAlphabet::Roman,
        },
        bold: value.contains("bold"),
        italic: value.contains("italic"),
    }
}

/// Colours that StarMath writes by name.
fn named(value: &str) -> Option<foliarch_core::word::Rgb> {
    use foliarch_core::word::Rgb;
    Some(match value {
        "black" => Rgb(0, 0, 0),
        "white" => Rgb(255, 255, 255),
        "red" => Rgb(255, 0, 0),
        "green" => Rgb(0, 128, 0),
        "lime" => Rgb(0, 255, 0),
        "blue" => Rgb(0, 0, 255),
        "aqua" | "cyan" => Rgb(0, 255, 255),
        "fuchsia" | "magenta" => Rgb(255, 0, 255),
        "yellow" => Rgb(255, 255, 0),
        "gray" => Rgb(128, 128, 128),
        "silver" => Rgb(192, 192, 192),
        "maroon" => Rgb(128, 0, 0),
        "olive" => Rgb(128, 128, 0),
        "navy" => Rgb(0, 0, 128),
        "purple" => Rgb(128, 0, 128),
        "teal" => Rgb(0, 128, 128),
        _ => return None,
    })
}

fn is_zero(value: Option<&str>) -> bool {
    let number = value.map(|value| value.trim_end_matches(char::is_alphabetic));
    number.and_then(|number| number.parse::<f64>().ok()) == Some(0.0)
}
