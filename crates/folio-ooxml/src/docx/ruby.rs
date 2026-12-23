//! Small text above other text, such as the reading of Japanese characters.
//!
//! Word stores it as `w:ruby` or, like its combined characters, as a field
//! with the instruction `EQ \* jc2 \* hps10 \o\ad(\s\up 9(reading),text)`.

use std::ops::Range;
use std::sync::Arc;

use folio_core::word::{Inline, LinkTarget, Paragraph, Ruby, RubyAlign, Run, RunProps};
use folio_core::{Result, Twips};
use roxmltree::Node;

use super::body::BodyReader;
use super::xml::{child, integer, val};

impl BodyReader<'_, '_, '_> {
    pub fn ruby(
        &mut self,
        node: Node,
        link: Option<&Arc<LinkTarget>>,
        out: &mut Vec<Run>,
    ) -> Result<()> {
        let mut parts = [Paragraph::default(), Paragraph::default()];
        for (part, name) in parts.iter_mut().zip(["rubyBase", "rt"]) {
            if let Some(n) = child(node, name) {
                self.inlines(n, link, part)?;
            }
        }
        for part in &mut parts {
            self.pending_bookmarks.append(&mut part.bookmarks);
        }
        let [base, mut text] = parts.map(|part| part.runs);
        let props = child(node, "rubyPr");
        let size = props
            .and_then(|n| child(n, "hps"))
            .and_then(val)
            .and_then(integer);
        if let Some(size) = size.filter(|size| (1..=3276).contains(size)) {
            resize(&mut text, size);
        }
        let align = match props.and_then(|n| child(n, "rubyAlign")).and_then(val) {
            Some("left") => RubyAlign::Start,
            Some("right") => RubyAlign::End,
            Some("distributeLetter") => RubyAlign::DistributeLetters,
            Some("distributeSpace") => RubyAlign::DistributeSpace,
            Some("rightVertical") => {
                self.ctx.approximated(
                    "docx.ruby-vertical",
                    "ruby at the side of vertical text is above it",
                );
                RubyAlign::Center
            }
            _ => RubyAlign::Center,
        };
        self.push_ruby(Ruby { base, text, align }, link, out);
        Ok(())
    }

    fn push_ruby(&mut self, ruby: Ruby, link: Option<&Arc<LinkTarget>>, out: &mut Vec<Run>) {
        let mut items = ruby.base.iter().chain(&ruby.text).flat_map(|r| &r.content);
        if !items.all(|item| matches!(item, Inline::Text(_))) {
            self.ctx.unsupported(
                "docx.ruby-content",
                "ruby with more than text is shown without the text above it",
            );
            out.extend(ruby.base);
            return;
        }
        if ruby.text.is_empty() {
            out.extend(ruby.base);
            return;
        }
        let Some(props) = ruby.base.first().or(ruby.text.first()).map(|r| &r.props) else {
            return;
        };
        let props = props.clone();
        out.push(self.new_run(&props, link, Inline::Ruby(Arc::new(ruby))));
    }

    /// Shows an `EQ` field. Word calculates it from the instruction, whose
    /// pieces keep their formatting.
    pub fn equation_field(
        &mut self,
        pieces: &[(String, RunProps)],
        link: Option<&Arc<LinkTarget>>,
        out: &mut Vec<Run>,
    ) {
        let command: String = pieces.iter().map(|(text, _)| text.as_str()).collect();
        let runs = |range: Range<usize>, raise: i32| {
            let mut start = 0;
            let mut runs = Vec::new();
            for (text, props) in pieces {
                let from = range.start.clamp(start, start + text.len());
                let to = range.end.clamp(start, start + text.len());
                if from < to {
                    let mut props = props.clone();
                    if raise != 0 {
                        props.raise = Some(Twips(raise));
                    }
                    let text = Inline::Text(text[from - start..to - start].to_owned());
                    runs.push(self.new_run(&props, None, text));
                }
                start += text.len();
            }
            runs
        };
        match EquationField::parse(&command) {
            Some(EquationField::Raised(part)) => {
                let mut runs = runs(part.text, part.raise);
                runs.iter_mut().for_each(|run| run.link = link.cloned());
                out.append(&mut runs);
            }
            Some(EquationField::Over {
                above,
                below,
                align,
                size,
            }) => {
                let mut text = runs(above.text, 0);
                let base = runs(below.text, below.raise);
                if let Some(size) = size {
                    resize(&mut text, size);
                }
                self.push_ruby(Ruby { base, text, align }, link, out);
            }
            None => self.ctx.unsupported(
                "docx.equation-field",
                "an EQ field was dropped, except for raised, lowered and combined text",
            ),
        }
    }
}

/// Sets the size of text in half points.
fn resize(runs: &mut [Run], size: i32) {
    let size = Some(Twips(size * 10));
    for run in runs {
        (run.props.size, run.props.size_complex) = (size, size);
    }
}

/// A part of the instruction and how far it is above the baseline.
#[derive(Debug, PartialEq)]
struct Part {
    text: Range<usize>,
    raise: i32,
}

/// The forms of the `EQ` field that place text above or below other text.
#[derive(Debug, PartialEq)]
enum EquationField {
    Raised(Part),
    Over {
        above: Part,
        below: Part,
        align: RubyAlign,
        size: Option<i32>,
    },
}

impl EquationField {
    fn parse(command: &str) -> Option<Self> {
        let rest = command.trim_start();
        let name = rest.get(..2).filter(|name| name.eq_ignore_ascii_case("eq"));
        let mut rest = rest[name?.len()..].trim_start();
        let mut align = None;
        let mut size = None;
        while let Some(switch) = rest.strip_prefix("\\*") {
            let switch = switch.trim_start();
            let end = match switch.strip_prefix('"') {
                Some(quoted) => quoted.find('"')? + 2,
                None => switch.find([' ', '\\']).unwrap_or(switch.len()),
            };
            let value = &switch[..end];
            if let Some(value) = value.strip_prefix("jc") {
                align = Some(match value {
                    "1" => RubyAlign::DistributeLetters,
                    "2" => RubyAlign::DistributeSpace,
                    "3" => RubyAlign::Start,
                    "4" => RubyAlign::End,
                    _ => RubyAlign::Center,
                });
            } else if let Some(value) = value.strip_prefix("hps") {
                size = value.parse().ok().filter(|size| (1..=3276).contains(size));
            }
            rest = switch[end..].trim_start();
        }
        let at = |part: &str| part.as_ptr() as usize - command.as_ptr() as usize;
        let part = |text: &str, raise| Part {
            text: at(text)..at(text) + text.len(),
            raise,
        };
        if let Some((text, raise)) = moved(rest.trim_end()) {
            return Some(Self::Raised(part(text, raise)));
        }
        let mut rest = rest.strip_prefix("\\o")?.trim_start();
        while let Some(option) = rest.strip_prefix("\\a") {
            align = align.or(match option.chars().next()? {
                'l' => Some(RubyAlign::Start),
                'r' => Some(RubyAlign::End),
                'd' => Some(RubyAlign::DistributeLetters),
                _ => None,
            });
            rest = option.get(1..)?.trim_start();
        }
        let arguments = rest.trim_end().strip_prefix('(')?.strip_suffix(')')?;
        let comma = separator(arguments)?;
        let (above, below) = (&arguments[..comma], &arguments[comma + 1..]);
        if separator(below).is_some() {
            return None;
        }
        let (above, raise) = moved(above.trim()).filter(|(_, raise)| *raise > 0)?;
        let (below, lower) = match moved(below.trim()) {
            Some(below) => below,
            None if below.contains('\\') => return None,
            None => (below, 0),
        };
        Some(Self::Over {
            above: part(above, raise),
            below: part(below, lower),
            align: align.unwrap_or(RubyAlign::Center),
            size,
        })
    }
}

/// The text and distance of `\s\up 9(text)` or `\s\do 9(text)`.
fn moved(argument: &str) -> Option<(&str, i32)> {
    let rest = argument.strip_prefix("\\s")?.trim_start();
    let (rest, sign) = match rest.strip_prefix("\\up") {
        Some(rest) => (rest, 1),
        None => (rest.strip_prefix("\\do")?, -1),
    };
    let (distance, text) = rest.split_once('(')?;
    let distance = distance.trim();
    let points: i32 = match distance {
        "" => 2,
        distance => distance.parse().ok()?,
    };
    let text = text.strip_suffix(')')?;
    let is_plain = !text.contains(['\\', '(', ')']);
    (is_plain && (0..=1638).contains(&points)).then_some((text, sign * points * 20))
}

/// The first separator outside brackets.
fn separator(arguments: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in arguments.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' | ';' if depth == 0 => return Some(at),
            _ => {}
        }
    }
    None
}
