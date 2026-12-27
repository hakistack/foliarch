//! Reader for equations in Office Math Markup (ECMA-376 part 1, section 22.1).

use std::sync::Arc;

use foliarch_core::math::{
    ColumnAlign, Equation, FractionStyle, MathAlphabet, MathAnchor, MathDisplay, MathGap,
    MathJustification, MathKind, MathLine, MathNode, MathRow, MathStyle, MathSymbols,
};
use foliarch_core::word::{BreakKind, Inline, LinkTarget, Run, RunProps};
use foliarch_core::{Result, Twips};
use roxmltree::Node;

use super::body::BodyReader;
use super::xml::{child as word_child, integer, is_on, limited};

const MATH_NS: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/math",
    "http://purl.oclc.org/ooxml/officeDocument/math",
];

/// Deepest nesting of structures that is read.
const MAX_DEPTH: usize = 32;
/// Most columns of a matrix, as in Word.
const MAX_COLUMNS: usize = 64;

/// Defaults of a document for its equations (`m:mathPr`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct MathSettings {
    justification: MathJustification,
    wrap_indent: Twips,
    /// Whether limits go below and above integrals.
    integral_limits_over: bool,
    /// The same for other large operators.
    limits_over: bool,
    /// Whether the document has settings that are not followed.
    differs: bool,
}

impl Default for MathSettings {
    fn default() -> Self {
        Self {
            justification: MathJustification::CenterGroup,
            wrap_indent: Twips(1440),
            integral_limits_over: false,
            limits_over: true,
            differs: false,
        }
    }
}

impl MathSettings {
    /// Reads the settings of a document.
    pub fn read(settings: Node) -> Self {
        let mut out = Self::default();
        let Some(node) = child(settings, "mathPr") else {
            return out;
        };
        let over = |name| child(node, name).and_then(val).map(|v| v == "undOvr");
        if let Some(value) = child(node, "defJc").and_then(val) {
            out.justification = justification(value);
        }
        let indent = child(node, "wrapIndent").and_then(val).and_then(integer);
        out.wrap_indent = limited(indent.map_or(out.wrap_indent, |v| Twips(v.max(0))));
        out.integral_limits_over = over("intLim").unwrap_or(out.integral_limits_over);
        out.limits_over = over("naryLim").unwrap_or(out.limits_over);
        let distances = [
            "lMargin", "rMargin", "preSp", "postSp", "interSp", "intraSp",
        ];
        out.differs = is_set(Some(node), "smallFrac")
            || text_property(Some(node), "brkBin").is_some_and(|v| v != "before")
            || distances.iter().any(|name| has_distance(Some(node), name));
        out
    }
}

fn justification(value: &str) -> MathJustification {
    match value {
        "left" => MathJustification::Left,
        "right" => MathJustification::Right,
        "center" => MathJustification::Center,
        _ => MathJustification::CenterGroup,
    }
}

/// Whether an element holds an equation.
pub(super) fn is_equation(node: &Node) -> bool {
    is_math(node) && matches!(node.tag_name().name(), "oMath" | "oMathPara")
}

fn is_math(node: &Node) -> bool {
    let ns = node.tag_name().namespace();
    node.is_element() && ns.is_some_and(|ns| MATH_NS.contains(&ns))
}

/// First child in the namespace of equations with this name.
fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|n| is_math(n) && n.tag_name().name() == name)
}

fn children<'a, 'i>(node: Node<'a, 'i>, name: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(move |n| is_math(n) && n.tag_name().name() == name)
}

/// The `m:val` attribute.
fn val<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == "val")
        .map(|a| a.value())
}

/// A property in the `m:*Pr` element of a structure.
fn property<'a, 'i>(props: Option<Node<'a, 'i>>, name: &str) -> Option<Node<'a, 'i>> {
    child(props?, name)
}

fn text_property<'a>(props: Option<Node<'a, '_>>, name: &str) -> Option<&'a str> {
    property(props, name).and_then(val)
}

fn is_set(props: Option<Node>, name: &str) -> bool {
    property(props, name).is_some_and(|n| is_on(val(n)))
}

fn number(props: Option<Node>, name: &str) -> Option<i32> {
    text_property(props, name).and_then(integer)
}

fn has_distance(props: Option<Node>, name: &str) -> bool {
    number(props, name).is_some_and(|distance| distance != 0)
}

/// The sign in a property: `None` if it is missing and `Some(None)` if the
/// document asks for none.
fn sign(props: Option<Node>, name: &str) -> Option<Option<char>> {
    let node = property(props, name)?;
    Some(val(node).and_then(|value| value.chars().next()))
}

fn anchor(props: Option<Node>) -> MathAnchor {
    match text_property(props, "baseJc") {
        Some("top") => MathAnchor::Top,
        Some("bot" | "bottom") => MathAnchor::Bottom,
        _ => MathAnchor::Center,
    }
}

/// Reads a distance from its rule and value; `line` is one step of the rule
/// and `least` the distance of its first value, in font sizes.
fn gap(props: Option<Node>, [rule, value]: [&str; 2], line: f32, least: f32) -> MathGap {
    let amount = number(props, value).unwrap_or(0).max(0);
    match number(props, rule).unwrap_or(0) {
        1 => MathGap::Ems(least + line * 0.5),
        2 => MathGap::Ems(least + line),
        3 => MathGap::Fixed(limited(Twips(amount))),
        // Counts half lines.
        4 => MathGap::Ems((least + line * 0.5 * (amount - 2).clamp(0, 100) as f32).max(0.0)),
        _ => MathGap::Ems(least),
    }
}

/// State while reading one equation.
struct MathReader<'r, 'p, 'a, 'x> {
    body: &'r mut BodyReader<'p, 'a, 'x>,
    /// Lines read so far.
    lines: Vec<MathLine>,
    /// Formatting of the first characters.
    first: Option<RunProps>,
    /// Content that cannot be inside a formula, such as floating objects.
    beside: Vec<Inline>,
    depth: usize,
}

impl BodyReader<'_, '_, '_> {
    /// Reads `m:oMath` or `m:oMathPara`.
    pub(super) fn equation(
        &mut self,
        node: Node,
        link: Option<&Arc<LinkTarget>>,
        out: &mut Vec<Run>,
    ) -> Result<()> {
        if !self.keeps_content() {
            return Ok(());
        }
        let settings = self.ctx.math;
        if settings.differs {
            self.ctx.approximated(
                "docx.equation",
                "settings for margins, small fractions or breaks after operators are ignored",
            );
        }
        let mut reader = MathReader {
            body: self,
            lines: Vec::new(),
            first: None,
            beside: Vec::new(),
            depth: 0,
        };
        let mut display = None;
        if node.tag_name().name() == "oMathPara" {
            let own = text_property(child(node, "oMathParaPr"), "jc").map(justification);
            display = Some(MathDisplay {
                justification: own.unwrap_or(settings.justification),
                wrap_indent: settings.wrap_indent,
            });
            for line in children(node, "oMath") {
                reader.line(line)?;
            }
        } else {
            reader.line(node)?;
        }
        let MathReader {
            lines,
            first,
            beside,
            ..
        } = reader;
        for item in beside {
            out.push(self.new_run(&RunProps::default(), link, item));
        }
        if lines.is_empty() {
            return Ok(());
        }
        // The line is at least as high as one of text in the same font.
        let first = first.unwrap_or_default();
        let props = RunProps {
            font: first.font,
            size: first.size,
            ..Default::default()
        };
        let equation = Inline::Equation(Arc::new(Equation { display, lines }));
        out.push(self.new_run(&props, link, equation));
        Ok(())
    }
}

impl MathReader<'_, '_, '_, '_> {
    /// Reads `m:oMath`, which goes on in the last line unless that ended.
    fn line(&mut self, node: Node) -> Result<()> {
        self.lines.push(MathLine::default());
        let mut row = Vec::new();
        self.items(node, &mut row, true)?;
        self.end_line(&mut row, None);
        // A break at the end only separates this line from the next one.
        self.lines.pop();
        Ok(())
    }

    /// Finishes the last line and opens the next.
    fn end_line(&mut self, row: &mut MathRow, below_operator: Option<u8>) {
        if let Some(line) = self.lines.last_mut() {
            line.content = std::mem::take(row);
            if line.content.is_empty() {
                line.below_operator = below_operator;
                return;
            }
        }
        self.lines.push(MathLine {
            content: Vec::new(),
            below_operator,
        });
    }

    fn row(&mut self, node: Option<Node>) -> Result<MathRow> {
        let mut out = Vec::new();
        if let Some(node) = node {
            self.items(node, &mut out, false)?;
        }
        Ok(out)
    }

    /// Reads the content of a row; `top` is set for the row of a line, which
    /// can be divided.
    fn items(&mut self, parent: Node, out: &mut MathRow, top: bool) -> Result<()> {
        for n in parent.children().filter(Node::is_element) {
            let name = n.tag_name().name();
            if !is_math(&n) {
                match name {
                    "r" => self.run(n, out, top)?,
                    "ins" | "moveTo" => {
                        self.tracked_change();
                        self.items(n, out, top)?;
                    }
                    "del" | "moveFrom" => self.tracked_change(),
                    "sdt" => {
                        if let Some(content) = word_child(n, "sdtContent") {
                            self.items(content, out, top)?;
                        }
                    }
                    "smartTag" | "customXml" | "hyperlink" | "fldSimple" | "dir" | "bdo" => {
                        self.items(n, out, top)?;
                    }
                    _ => {}
                }
                continue;
            }
            match name {
                "r" => self.run(n, out, top)?,
                "oMath" => self.items(n, out, top)?,
                "argPr" => {
                    if number(Some(n), "argSz").is_some_and(|size| size != 0) {
                        self.body.ctx.approximated(
                            "docx.equation",
                            "the size of an argument of an equation is ignored",
                        );
                    }
                }
                "ctrlPr" => {}
                _ if name.ends_with("Pr") => {}
                _ => self.structure(n, out, top)?,
            }
        }
        Ok(())
    }

    fn tracked_change(&mut self) {
        if !self.body.ctx.accept_changes {
            self.body.ctx.approximated(
                "docx.tracked-change",
                "tracked changes inside equations are shown as accepted",
            );
        }
    }

    /// Starts a new line where the author put a manual break.
    fn manual_break(&mut self, props: Option<Node>, out: &mut MathRow, top: bool) {
        if let Some(n) = property(props, "brk").filter(|_| top && !out.is_empty()) {
            let at = n.attributes().find(|a| a.name() == "alnAt");
            let at = at.and_then(|a| integer(a.value())).unwrap_or(0);
            self.end_line(out, Some(at.clamp(0, 255) as u8));
        }
        if is_set(props, "aln") {
            out.push(MathNode {
                props: RunProps::default(),
                kind: MathKind::AlignmentPoint,
            });
        }
    }

    /// Reads `m:r`, or `w:r` for text in an equation.
    fn run(&mut self, node: Node, out: &mut MathRow, top: bool) -> Result<()> {
        let math_props = child(node, "rPr");
        let is_drawing = |n: &Node| {
            let space = n.tag_name().namespace();
            n.tag_name().name() == "rPr" && space.is_some_and(|ns| ns.contains("drawingml"))
        };
        let props = match word_child(node, "rPr") {
            Some(n) => self.body.ctx.run_props(n),
            None => match node.children().find(is_drawing) {
                Some(n) => self.body.letter_props(n),
                None => RunProps::default(),
            },
        };
        if is_math(&node) {
            self.manual_break(math_props, out, top);
        }
        let ordinary = !is_math(&node) || is_set(math_props, "nor");
        let mut runs = Vec::new();
        self.body.run_items(node, &props, None, &mut runs)?;
        for run in runs {
            for item in run.content {
                let kind = match item {
                    Inline::Text(text) if ordinary => MathKind::Text(text),
                    Inline::Text(text) => {
                        self.symbols(text, math_props, &run.props, out);
                        continue;
                    }
                    Inline::Tab | Inline::EdgeTab(_) => MathKind::Text(" ".into()),
                    Inline::Break(BreakKind::Line | BreakKind::Clear) if top => {
                        self.end_line(out, None);
                        continue;
                    }
                    Inline::Drawing(drawing) if drawing.placement.is_none() => {
                        MathKind::Drawing(drawing)
                    }
                    Inline::Break(_) => continue,
                    item => {
                        self.beside.push(item);
                        continue;
                    }
                };
                self.first
                    .get_or_insert_with(|| run.props.clone().into_inner());
                out.push(MathNode {
                    props: run.props.clone().into_inner(),
                    kind,
                });
            }
        }
        Ok(())
    }

    fn symbols(
        &mut self,
        text: String,
        math_props: Option<Node>,
        props: &RunProps,
        out: &mut MathRow,
    ) {
        self.first.get_or_insert_with(|| props.clone());
        let style = text_property(math_props, "sty");
        let style = MathStyle {
            alphabet: match text_property(math_props, "scr") {
                Some("script") => MathAlphabet::Script,
                Some("fraktur") => MathAlphabet::Fraktur,
                Some("double-struck") => MathAlphabet::DoubleStruck,
                Some("sans-serif") => MathAlphabet::SansSerif,
                Some("monospace") => MathAlphabet::Monospace,
                _ => MathAlphabet::Roman,
            },
            bold: match style {
                Some(style) => matches!(style, "b" | "bi"),
                None => props.bold == Some(true),
            },
            italic: !matches!(style, Some("p" | "b")),
        };
        let node = |kind| MathNode {
            props: props.clone(),
            kind,
        };
        let literal = is_set(math_props, "lit");
        // Outside of equation arrays, Word never writes this sign.
        for (i, part) in text.split('&').enumerate() {
            if i > 0 {
                out.push(node(MathKind::AlignmentPoint));
            }
            if !part.is_empty() {
                out.push(node(MathKind::Symbols(MathSymbols {
                    text: part.into(),
                    style,
                    literal,
                })));
            }
        }
    }

    fn structure(&mut self, node: Node, out: &mut MathRow, top: bool) -> Result<()> {
        let name = node.tag_name().name();
        if self.depth >= MAX_DEPTH {
            self.body.ctx.unsupported(
                "docx.equation",
                "a part of an equation that is nested too deeply was dropped",
            );
            return Ok(());
        }
        let own = format!("{name}Pr");
        let props = child(node, &own);
        if name == "box" {
            self.manual_break(props, out, top);
        }
        self.depth += 1;
        let kind = self.kind(node, name, props);
        self.depth -= 1;
        let Some(kind) = kind? else {
            self.body.ctx.unsupported(
                "docx.equation",
                format!("the part m:{name} of an equation was dropped"),
            );
            return Ok(());
        };
        let formatting = property(props, "ctrlPr").and_then(|n| word_child(n, "rPr"));
        out.push(MathNode {
            props: match formatting {
                Some(n) => self.body.ctx.run_props(n),
                None => RunProps::default(),
            },
            kind,
        });
        Ok(())
    }

    fn part(&mut self, node: Node, name: &str) -> Result<MathRow> {
        self.row(child(node, name))
    }

    /// Reads a structure, or returns `None` for an unknown one.
    fn kind(&mut self, node: Node, name: &str, props: Option<Node>) -> Result<Option<MathKind>> {
        Ok(Some(match name {
            "f" => MathKind::Fraction {
                style: match text_property(props, "type") {
                    Some("noBar") => FractionStyle::NoBar,
                    Some("skw") => FractionStyle::Skewed,
                    Some("lin") => FractionStyle::Linear,
                    _ => FractionStyle::Bar,
                },
                numerator: self.part(node, "num")?,
                denominator: self.part(node, "den")?,
            },
            "sSub" | "sSup" | "sSubSup" | "sPre" => MathKind::Scripts {
                base: self.part(node, "e")?,
                sub: match name {
                    "sSup" => None,
                    _ => Some(self.part(node, "sub")?),
                },
                sup: match name {
                    "sSub" => None,
                    _ => Some(self.part(node, "sup")?),
                },
                before: name == "sPre",
            },
            "rad" => MathKind::Radical {
                degree: match is_set(props, "degHide") {
                    true => None,
                    false => Some(self.part(node, "deg")?).filter(|degree| !degree.is_empty()),
                },
                radicand: self.part(node, "e")?,
            },
            "nary" => {
                let operator = sign(props, "chr").flatten().unwrap_or('∫');
                let settings = self.body.ctx.math;
                let default = match operator {
                    '\u{222B}'..='\u{2233}' | '\u{2A0B}'..='\u{2A1C}' => {
                        settings.integral_limits_over
                    }
                    _ => settings.limits_over,
                };
                MathKind::Nary {
                    operator,
                    grow: is_set(props, "grow"),
                    limits_over: match text_property(props, "limLoc") {
                        Some("undOvr") => true,
                        Some("subSup") => false,
                        _ => default,
                    },
                    sub: match is_set(props, "subHide") {
                        true => None,
                        false => Some(self.part(node, "sub")?),
                    },
                    sup: match is_set(props, "supHide") {
                        true => None,
                        false => Some(self.part(node, "sup")?),
                    },
                    body: self.part(node, "e")?,
                }
            }
            "d" => {
                let mut parts = Vec::new();
                for part in children(node, "e") {
                    parts.push(self.row(Some(part))?);
                }
                MathKind::Delimiters {
                    open: sign(props, "begChr").unwrap_or(Some('(')),
                    close: sign(props, "endChr").unwrap_or(Some(')')),
                    separator: sign(props, "sepChr").unwrap_or(Some('|')),
                    grow: property(props, "grow").is_none_or(|n| is_on(val(n))),
                    centered: text_property(props, "shp") != Some("match"),
                    parts,
                }
            }
            "acc" => MathKind::Accent {
                accent: sign(props, "chr").flatten().unwrap_or('\u{302}'),
                base: self.part(node, "e")?,
            },
            "bar" => MathKind::Bar {
                above: text_property(props, "pos") == Some("top"),
                base: self.part(node, "e")?,
            },
            "groupChr" => {
                let above = text_property(props, "pos") == Some("top");
                MathKind::GroupSign {
                    sign: sign(props, "chr").flatten().unwrap_or('\u{23DF}'),
                    above,
                    // The edge of the whole on the baseline is that of the
                    // sign if both are on the same side.
                    sign_on_baseline: above == (text_property(props, "vertJc") != Some("bot")),
                    base: self.part(node, "e")?,
                }
            }
            "limLow" | "limUpp" => MathKind::Limit {
                above: name == "limUpp",
                base: self.part(node, "e")?,
                limit: self.part(node, "lim")?,
            },
            "func" => MathKind::Function {
                name: self.part(node, "fName")?,
                argument: self.part(node, "e")?,
            },
            "m" => self.matrix(node, props)?,
            "eqArr" => {
                if is_set(props, "maxDist") || is_set(props, "objDist") {
                    self.body.ctx.approximated(
                        "docx.equation",
                        "an equation array is not spread over the whole width",
                    );
                }
                let mut rows = Vec::new();
                for row in children(node, "e") {
                    rows.push(self.row(Some(row))?);
                }
                MathKind::EquationArray {
                    anchor: anchor(props),
                    row_gap: gap(props, ["rSpRule", "rSp"], 1.2, 0.0),
                    rows,
                }
            }
            "box" => MathKind::Group {
                operator: is_set(props, "opEmu"),
                differential: is_set(props, "diff"),
                body: self.part(node, "e")?,
            },
            "borderBox" => {
                let shown = |name| !is_set(props, name);
                let across = |name| is_set(props, name);
                MathKind::Framed {
                    edges: ["hideTop", "hideLeft", "hideBot", "hideRight"].map(shown),
                    strikes: ["strikeH", "strikeV", "strikeBLTR", "strikeTLBR"].map(across),
                    body: self.part(node, "e")?,
                }
            }
            "phant" => MathKind::Phantom {
                visible: property(props, "show").is_none_or(|n| is_on(val(n))),
                zero: ["zeroWid", "zeroAsc", "zeroDesc"].map(|name| is_set(props, name)),
                body: self.part(node, "e")?,
            },
            _ => return Ok(None),
        }))
    }

    fn matrix(&mut self, node: Node, props: Option<Node>) -> Result<MathKind> {
        let mut columns = Vec::new();
        let groups = property(props, "mcs").into_iter();
        for group in groups.flat_map(|n| children(n, "mc").collect::<Vec<_>>()) {
            let props = child(group, "mcPr");
            let align = match text_property(props, "mcJc") {
                Some("left") => ColumnAlign::Left,
                Some("right") => ColumnAlign::Right,
                _ => ColumnAlign::Center,
            };
            let count = number(props, "count").unwrap_or(1).clamp(1, 64) as usize;
            columns.extend(std::iter::repeat_n(align, count));
            columns.truncate(MAX_COLUMNS);
        }
        let mut rows = Vec::new();
        for row in children(node, "mr") {
            let mut cells = Vec::new();
            for (i, cell) in children(row, "e").enumerate() {
                if i == MAX_COLUMNS {
                    self.body.ctx.unsupported(
                        "docx.equation",
                        "columns of a matrix after the 64th were dropped",
                    );
                    break;
                }
                cells.push(self.row(Some(cell))?);
            }
            rows.push(cells);
        }
        Ok(MathKind::Matrix {
            columns,
            anchor: anchor(props),
            row_gap: gap(props, ["rSpRule", "rSp"], 1.2, 0.0),
            column_gap: gap(props, ["cGpRule", "cGp"], 1.0, 1.0),
            rows,
        })
    }
}
