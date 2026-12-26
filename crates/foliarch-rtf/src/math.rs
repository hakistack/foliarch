//! Equations. Their words are those of Office Math Markup with an `m` before
//! them, so they become markup for its reader.

use std::fmt::Write;

use foliarch_core::word::{Color, Inline, Rgb};

use crate::body::Reader;
use crate::format::RunState;
use crate::lex::{Node, Token, destination, words};
use crate::text::plain;

/// Names of the values that RTF counts.
const SCRIPTS: [&str; 6] = [
    "roman",
    "script",
    "fraktur",
    "double-struck",
    "sans-serif",
    "monospace",
];
const STYLES: [&str; 4] = ["p", "b", "i", "bi"];
const PLACES: [&str; 5] = ["centerGroup", "centerGroup", "center", "left", "right"];

impl Reader<'_> {
    /// Adds an equation in the text (`oMath`) or on lines of its own.
    pub fn equation(&mut self, name: &str, nodes: &[Node], look: &RunState) {
        let mut markup = String::new();
        let spaces = " xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" \
             xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
        self.element(name, nodes, look, spaces, &mut markup);
        match foliarch_ooxml::equation(&markup, self.limits) {
            Ok((runs, found)) => {
                self.diagnostics.extend(found);
                for run in runs {
                    for item in run.content {
                        self.push(item, look);
                    }
                }
            }
            Err(error) => {
                let message = format!("an equation is shown as plain text: {error}");
                self.approximated("rtf.equation", &message);
                let text = plain(nodes, self.tables.coding);
                self.push(Inline::Text(text), look);
            }
        }
    }

    /// Writes the element that a group of this name stands for.
    fn element(&self, name: &str, nodes: &[Node], look: &RunState, spaces: &str, out: &mut String) {
        match name {
            "r" => self.run_element(nodes, look, out),
            "ctrlPr" => {}
            _ => {
                _ = write!(out, "<m:{name}{spaces}>");
                self.parts(name, nodes, look, out);
                _ = write!(out, "</m:{name}>");
            }
        }
    }

    /// Writes what is in the element of this name.
    fn parts(&self, name: &str, nodes: &[Node], look: &RunState, out: &mut String) {
        for node in nodes {
            let inner = match node {
                Node::Group(inner) => inner,
                // Values of the group itself, such as its justification.
                Node::Token(Token::Word("mjc", Some(value))) => {
                    let place = usize::try_from(*value).ok();
                    let place = place.and_then(|i| PLACES.get(i)).unwrap_or(&PLACES[0]);
                    _ = write!(out, "<m:jc m:val=\"{place}\"/>");
                    continue;
                }
                Node::Token(_) => continue,
            };
            let own = destination(inner);
            match own.map(|own| (own, own.strip_prefix('m'))) {
                Some((full, own)) if name.ends_with("Pr") && is_value(full, inner) => {
                    let text = plain(inner, self.tables.coding);
                    let number = words(inner).next().and_then(|(_, value)| value);
                    let text = match number {
                        Some(number) if text.is_empty() => number.to_string(),
                        _ => text,
                    };
                    let own = own.unwrap_or(full);
                    _ = write!(out, "<m:{own} m:val=\"{}\"/>", escaped(text.trim()));
                }
                Some((_, Some(own))) => self.element(own, inner, look, "", out),
                // A group that only gives its formatting to the parts in it.
                _ => {
                    let mut look = look.clone();
                    for (word, value) in words(inner) {
                        look.word(word, value, &self.tables);
                    }
                    self.parts(name, inner, &look, out);
                }
            }
        }
    }

    fn run_element(&self, nodes: &[Node], look: &RunState, out: &mut String) {
        let mut look = look.clone();
        let (mut script, mut style) = (0, 2);
        let mut marks = String::new();
        self.run_words(nodes, &mut look, &mut |name, value| match name {
            "mscr" => script = value,
            "msty" => style = value,
            "mnor" if value != 0 => marks.push_str("<m:nor/>"),
            "mlit" if value != 0 => marks.push_str("<m:lit/>"),
            "maln" if value != 0 => marks.push_str("<m:aln/>"),
            "mbrk" => _ = write!(marks, "<m:brk m:alnAt=\"{value}\"/>"),
            _ => {}
        });
        let entry = |names: &[&'static str], number: i32| {
            let index = usize::try_from(number).ok();
            index.and_then(|i| names.get(i)).copied()
        };
        let script = entry(&SCRIPTS, script).unwrap_or(SCRIPTS[0]);
        let style = entry(&STYLES, style).unwrap_or(STYLES[2]);
        let props = look.props(&self.tables);
        _ = write!(
            out,
            "<m:r><m:rPr>{marks}<m:scr m:val=\"{script}\"/><m:sty m:val=\"{style}\"/></m:rPr>\
             <w:rPr>"
        );
        if let Some(font) = &props.font {
            let font = escaped(font);
            _ = write!(out, "<w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\"/>");
        }
        if let Some(Color::Rgb(Rgb(r, g, b))) = props.color {
            _ = write!(out, "<w:color w:val=\"{r:02X}{g:02X}{b:02X}\"/>");
        }
        if let Some(size) = props.size {
            _ = write!(out, "<w:sz w:val=\"{}\"/>", size.0 / 10);
        }
        let text = plain(nodes, look.coding);
        _ = write!(out, "</w:rPr><m:t>{}</m:t></m:r>", escaped(&text));
    }

    /// Goes through the words of a run, also in the groups of its properties.
    fn run_words(&self, nodes: &[Node], look: &mut RunState, found: &mut dyn FnMut(&str, i32)) {
        for node in nodes {
            match node {
                Node::Token(Token::Word(name, value)) => {
                    if !look.word(name, *value, &self.tables) {
                        found(name, value.unwrap_or(1));
                    }
                }
                Node::Group(nodes) => self.run_words(nodes, look, found),
                Node::Token(_) => {}
            }
        }
    }
}

/// Whether a group in properties is one of them, and not more properties.
fn is_value(name: &str, nodes: &[Node]) -> bool {
    !name.ends_with("Pr") && !nodes.iter().any(|node| matches!(node, Node::Group(_)))
}

fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}
