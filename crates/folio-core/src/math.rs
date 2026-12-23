//! Mathematical equations.
//!
//! The model describes structure, not appearance: layout chooses glyphs, sizes
//! and distances. The [`Display`](fmt::Display) form of an equation is a linear
//! notation for plain text, such as `(a+b)/c` or `x_i^2`.

use std::fmt;
use std::sync::Arc;

use crate::Twips;
use crate::drawing::Drawing;
use crate::word::RunProps;

/// An equation in a line of text or on lines of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Equation {
    /// How it is placed on lines of its own; `None` for one inside text.
    pub display: Option<MathDisplay>,
    /// Lines that the author separated.
    pub lines: Vec<MathLine>,
}

/// Placement of an equation that stands between paragraphs of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MathDisplay {
    /// Horizontal position.
    pub justification: MathJustification,
    /// Indent of lines that continue one that was too long.
    pub wrap_indent: Twips,
}

/// Horizontal position of an equation between the margins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathJustification {
    /// Lines keep their common left edge; the longest is centred.
    #[default]
    CenterGroup,
    /// Every line is centred.
    Center,
    /// At the left margin.
    Left,
    /// At the right margin.
    Right,
}

/// A line of an equation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MathLine {
    /// Content.
    pub content: MathRow,
    /// Operator of the first line, counted from one, that this line starts
    /// below.
    pub below_operator: Option<u8>,
}

/// Items that follow each other on one baseline.
pub type MathRow = Vec<MathNode>;

/// An item with its character formatting, which for a structure applies to
/// the signs it draws itself, such as a fraction bar.
#[derive(Clone, Debug, PartialEq)]
pub struct MathNode {
    /// Direct formatting.
    pub props: RunProps,
    /// The item.
    pub kind: MathKind,
}

/// What a [`MathNode`] is.
#[derive(Clone, Debug, PartialEq)]
pub enum MathKind {
    /// Variables, numbers and operators.
    Symbols(MathSymbols),
    /// Words in ordinary type, without the spacing of formulas.
    Text(String),
    /// Point where the lines of an [`EquationArray`](Self::EquationArray) or of
    /// the whole equation line up.
    AlignmentPoint,
    /// Fraction.
    Fraction {
        /// How the parts are separated.
        style: FractionStyle,
        /// Upper or first part.
        numerator: MathRow,
        /// Lower or second part.
        denominator: MathRow,
    },
    /// Subscript and superscript.
    Scripts {
        /// What they belong to.
        base: MathRow,
        /// Subscript.
        sub: Option<MathRow>,
        /// Superscript.
        sup: Option<MathRow>,
        /// Whether they come before the base.
        before: bool,
    },
    /// Root.
    Radical {
        /// Degree; `None` for a square root.
        degree: Option<MathRow>,
        /// Content below the sign.
        radicand: MathRow,
    },
    /// Large operator with its operand, such as a sum or an integral.
    Nary {
        /// The sign.
        operator: char,
        /// Whether the sign is as high as the operand.
        grow: bool,
        /// Whether limits go below and above the sign instead of beside it.
        /// This has an effect only in an equation on its own lines.
        limits_over: bool,
        /// Lower limit.
        sub: Option<MathRow>,
        /// Upper limit.
        sup: Option<MathRow>,
        /// Operand.
        body: MathRow,
    },
    /// Content between brackets.
    Delimiters {
        /// Opening bracket.
        open: Option<char>,
        /// Closing bracket.
        close: Option<char>,
        /// Sign between the parts.
        separator: Option<char>,
        /// Whether the brackets are as high as the content.
        grow: bool,
        /// Whether brackets extend equally above and below the middle of a
        /// line even when the content does not.
        centered: bool,
        /// Content.
        parts: Vec<MathRow>,
    },
    /// Accent over its base.
    Accent {
        /// The accent, normally as a combining character.
        accent: char,
        /// What it belongs to.
        base: MathRow,
    },
    /// Line above or below.
    Bar {
        /// Whether it is above.
        above: bool,
        /// Content.
        base: MathRow,
    },
    /// Horizontal brace or arrow that is as wide as the content.
    GroupSign {
        /// The sign.
        sign: char,
        /// Whether it is above.
        above: bool,
        /// Whether the sign, and not the content, is on the baseline.
        sign_on_baseline: bool,
        /// Content.
        base: MathRow,
    },
    /// Small content centred above or below, as in `lim`.
    Limit {
        /// Whether it is above.
        above: bool,
        /// What it belongs to.
        base: MathRow,
        /// The limit.
        limit: MathRow,
    },
    /// Function applied to an argument.
    Function {
        /// Name.
        name: MathRow,
        /// Argument.
        argument: MathRow,
    },
    /// Matrix without brackets.
    Matrix {
        /// Alignment of each column; others are centred.
        columns: Vec<ColumnAlign>,
        /// What is level with the text around it.
        anchor: MathAnchor,
        /// Space between rows, in addition to that of ordinary lines.
        row_gap: MathGap,
        /// Space between columns.
        column_gap: MathGap,
        /// Cells by row.
        rows: Vec<Vec<MathRow>>,
    },
    /// Lines below each other that line up at their alignment points.
    EquationArray {
        /// What is level with the text around it.
        anchor: MathAnchor,
        /// Space between lines, in addition to that of ordinary lines.
        row_gap: MathGap,
        /// Lines.
        rows: Vec<MathRow>,
    },
    /// Content that is treated as a unit.
    Group {
        /// Whether it is spaced like an operator.
        operator: bool,
        /// Whether it is a differential, which has a small space before it.
        differential: bool,
        /// Content.
        body: MathRow,
    },
    /// Content with lines around and across it.
    Framed {
        /// Lines at the top, left, bottom and right.
        edges: [bool; 4],
        /// Lines across: horizontal, vertical, rising and falling.
        strikes: [bool; 4],
        /// Content.
        body: MathRow,
    },
    /// Content that takes space without being shown, or the reverse.
    Phantom {
        /// Whether it is drawn.
        visible: bool,
        /// Which of width, ascent and descent count as zero.
        zero: [bool; 3],
        /// Content.
        body: MathRow,
    },
    /// Picture or shape.
    Drawing(Arc<Drawing>),
}

/// Characters of a formula.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MathSymbols {
    /// The characters, as in ordinary text.
    pub text: String,
    /// Design of letters and digits.
    pub style: MathStyle,
    /// Whether operators and brackets are only signs, without spacing.
    pub literal: bool,
}

/// Design of letters and digits in a formula.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MathStyle {
    /// Alphabet.
    pub alphabet: MathAlphabet,
    /// Bold.
    pub bold: bool,
    /// Slanted letters.
    pub italic: bool,
}

/// Kind of letters in a formula.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathAlphabet {
    /// With serifs.
    #[default]
    Roman,
    /// Handwritten capitals.
    Script,
    /// Blackletter.
    Fraktur,
    /// Blackboard bold.
    DoubleStruck,
    /// Without serifs.
    SansSerif,
    /// Fixed pitch.
    Monospace,
}

/// How the parts of a fraction are separated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FractionStyle {
    /// Horizontal line.
    #[default]
    Bar,
    /// One above the other without a line.
    NoBar,
    /// Slash between a raised and a lowered part.
    Skewed,
    /// Slash on the line.
    Linear,
}

/// Alignment in a matrix column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColumnAlign {
    /// Left.
    Left,
    /// Centred.
    #[default]
    Center,
    /// Right.
    Right,
}

/// Part of a stack that is level with the text around it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MathAnchor {
    /// Baseline of the first row.
    Top,
    /// Middle.
    #[default]
    Center,
    /// Baseline of the last row.
    Bottom,
}

/// Distance between rows or columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MathGap {
    /// Multiple of the font size.
    Ems(f32),
    /// Fixed.
    Fixed(Twips),
}

/// Whether a row consists of primes, which are raised by themselves.
pub fn is_primes(nodes: &[MathNode]) -> bool {
    let prime = |c: char| matches!(c, '\'' | '\u{2032}'..='\u{2037}' | '\u{2057}');
    !nodes.is_empty()
        && nodes.iter().all(|node| match &node.kind {
            MathKind::Symbols(symbols) => symbols.text.chars().all(prime),
            _ => false,
        })
}

impl fmt::Display for Equation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            let mut text = String::new();
            row(&line.content, &mut text);
            f.write_str(&text)?;
        }
        Ok(())
    }
}

fn row(nodes: &[MathNode], out: &mut String) {
    let mut after_script = false;
    for node in nodes {
        let start = out.len();
        linear(&node.kind, out);
        // Keeps names apart: `a_n cos x`.
        let is_name = matches!(node.kind, MathKind::Function { .. });
        let joins = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        if (after_script || is_name)
            && joins(out[..start].chars().next_back())
            && joins(out[start..].chars().next())
        {
            out.insert(start, ' ');
        }
        after_script = matches!(node.kind, MathKind::Scripts { .. } | MathKind::Limit { .. });
    }
}

/// Writes rows with a separator between them.
fn list(rows: &[MathRow], separator: &str, out: &mut String) {
    for (i, nodes) in rows.iter().enumerate() {
        if i > 0 {
            out.push_str(separator);
        }
        row(nodes, out);
    }
}

/// Whether a row reads as one operand without brackets around it.
fn is_operand(nodes: &[MathNode]) -> bool {
    let [node] = nodes else {
        return nodes.is_empty();
    };
    match &node.kind {
        MathKind::Symbols(symbols) => {
            let mut chars = symbols.text.chars();
            chars.clone().count() == 1 || chars.all(|c| c.is_ascii_digit() || c == '.')
        }
        MathKind::Text(text) => text.chars().all(char::is_alphanumeric),
        MathKind::Delimiters { open, close, .. } => open.is_some() && close.is_some(),
        MathKind::Accent { base, .. } => is_operand(base),
        MathKind::Radical { .. } | MathKind::Bar { .. } | MathKind::GroupSign { .. } => true,
        _ => false,
    }
}

fn operand(nodes: &[MathNode], out: &mut String) {
    match is_operand(nodes) {
        true => row(nodes, out),
        false => bracketed(nodes, out),
    }
}

/// Writes a part of a fraction, where scripts need no brackets.
fn factor(nodes: &[MathNode], out: &mut String) {
    match nodes {
        [
            MathNode {
                kind: MathKind::Scripts { before: false, .. },
                ..
            },
        ] => row(nodes, out),
        _ => operand(nodes, out),
    }
}

fn bracketed(nodes: &[MathNode], out: &mut String) {
    out.push('(');
    row(nodes, out);
    out.push(')');
}

fn scripts(sub: Option<&MathRow>, sup: Option<&MathRow>, out: &mut String) {
    for (sign, nodes) in [('_', sub), ('^', sup)] {
        match nodes.map(Vec::as_slice) {
            None | Some([]) => {}
            Some(nodes) if is_primes(nodes) => row(nodes, out),
            Some(nodes) => {
                out.push(sign);
                operand(nodes, out);
            }
        }
    }
}

/// Writes an argument after a name or an operator.
fn argument(nodes: &[MathNode], out: &mut String) {
    let bracket = |node: &MathNode| matches!(node.kind, MathKind::Delimiters { .. });
    if !nodes.is_empty() && !nodes.first().is_some_and(bracket) {
        out.push(' ');
    }
    row(nodes, out);
}

fn linear(kind: &MathKind, out: &mut String) {
    match kind {
        MathKind::Symbols(symbols) => out.push_str(&symbols.text),
        MathKind::Text(text) => out.push_str(text),
        MathKind::AlignmentPoint
        | MathKind::Drawing(_)
        | MathKind::Phantom { visible: false, .. } => {}
        MathKind::Fraction {
            numerator,
            denominator,
            style,
        } => {
            factor(numerator, out);
            // As in UnicodeMath, a stack without a line is not a quotient.
            out.push(match style {
                FractionStyle::NoBar => '¦',
                _ => '/',
            });
            factor(denominator, out);
        }
        MathKind::Scripts {
            base,
            sub,
            sup,
            before,
        } => {
            if *before {
                scripts(sub.as_ref(), sup.as_ref(), out);
                out.push(' ');
            }
            match base.as_slice() {
                // A script belongs to the whole name of a function.
                [
                    MathNode {
                        kind: MathKind::Symbols(symbols),
                        ..
                    },
                ] if symbols.text.chars().all(char::is_alphabetic) => out.push_str(&symbols.text),
                _ => operand(base, out),
            }
            if !*before {
                scripts(sub.as_ref(), sup.as_ref(), out);
            }
        }
        MathKind::Radical { degree, radicand } => {
            out.push('√');
            if let Some(degree) = degree.as_ref().filter(|degree| !degree.is_empty()) {
                out.push('[');
                row(degree, out);
                out.push(']');
            }
            operand(radicand, out);
        }
        MathKind::Nary {
            operator,
            sub,
            sup,
            body,
            ..
        } => {
            out.push(*operator);
            scripts(sub.as_ref(), sup.as_ref(), out);
            argument(body, out);
        }
        MathKind::Delimiters {
            open,
            close,
            separator,
            parts,
            ..
        } => {
            out.extend(*open);
            list(parts, &String::from_iter(*separator), out);
            out.extend(*close);
        }
        MathKind::Accent { accent, base } => {
            operand(base, out);
            out.push(*accent);
        }
        MathKind::Bar { above, base } => {
            out.push_str(if *above { "overline" } else { "underline" });
            bracketed(base, out);
        }
        MathKind::GroupSign { sign, base, .. } => {
            out.push(*sign);
            bracketed(base, out);
        }
        MathKind::Limit { above, base, limit } => {
            row(base, out);
            out.push(if *above { '^' } else { '_' });
            operand(limit, out);
        }
        MathKind::Function {
            name,
            argument: body,
        } => {
            row(name, out);
            argument(body, out);
        }
        MathKind::Matrix { rows, .. } => {
            for (i, cells) in rows.iter().enumerate() {
                if i > 0 {
                    out.push_str("; ");
                }
                list(cells, ", ", out);
            }
        }
        MathKind::EquationArray { rows, .. } => list(rows, "; ", out),
        MathKind::Group { body, .. }
        | MathKind::Framed { body, .. }
        | MathKind::Phantom { body, .. } => row(body, out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: MathKind) -> MathNode {
        MathNode {
            props: RunProps::default(),
            kind,
        }
    }

    fn symbols(text: &str) -> MathRow {
        vec![node(MathKind::Symbols(MathSymbols {
            text: text.into(),
            ..Default::default()
        }))]
    }

    fn written(kinds: Vec<MathKind>) -> String {
        let line = MathLine {
            content: kinds.into_iter().map(node).collect(),
            below_operator: None,
        };
        let equation = Equation {
            display: None,
            lines: vec![line],
        };
        equation.to_string()
    }

    #[test]
    fn the_linear_form_brackets_only_what_would_be_ambiguous() {
        let fraction = |numerator, denominator| MathKind::Fraction {
            style: FractionStyle::Bar,
            numerator,
            denominator,
        };
        let scripts = |base: &str, sub: Option<&str>, sup: Option<&str>| MathKind::Scripts {
            base: symbols(base),
            sub: sub.map(symbols),
            sup: sup.map(symbols),
            before: false,
        };
        assert_eq!(
            written(vec![fraction(symbols("a+b"), symbols("c"))]),
            "(a+b)/c"
        );
        let square = vec![node(scripts("x", None, Some("2")))];
        assert_eq!(written(vec![fraction(square, symbols("10"))]), "x^2/10");
        assert_eq!(
            written(vec![scripts("sin", None, Some("n-1"))]),
            "sin^(n-1)"
        );
        assert_eq!(written(vec![scripts("f", None, Some("′"))]), "f′");
        let cosine = MathKind::Function {
            name: symbols("cos"),
            argument: symbols("x"),
        };
        assert_eq!(
            written(vec![scripts("a", Some("n"), None), cosine]),
            "a_n cos x"
        );
        assert_eq!(
            written(vec![MathKind::Radical {
                degree: Some(symbols("3")),
                radicand: symbols("x+1"),
            }]),
            "√[3](x+1)"
        );
        assert_eq!(
            written(vec![MathKind::Nary {
                operator: '∑',
                grow: false,
                limits_over: true,
                sub: Some(symbols("k=0")),
                sup: Some(symbols("n")),
                body: symbols("k"),
            }]),
            "∑_(k=0)^n k"
        );
    }
}
