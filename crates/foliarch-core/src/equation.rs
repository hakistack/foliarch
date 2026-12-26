//! The `EQ` field, as far as it raises, lowers or combines text.
//!
//! Word writes combined characters and, in its binary format, all ruby this way:
//! `EQ \* jc2 \* hps10 \o\ad(\s\up 9(reading),text)`.

use std::ops::Range;

use crate::units::Twips;
use crate::word::{Inline, Ruby, RubyAlign, Run, RunProps};

/// What an `EQ` field shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Equation {
    /// Raised or lowered text.
    Raised(Vec<Run>),
    /// Text above other text.
    Ruby(Ruby),
}

impl Equation {
    /// Works out the field from its instruction, whose pieces keep their
    /// formatting. `new_run` makes the runs. Other forms give `None`.
    pub fn new(
        pieces: &[(String, RunProps)],
        new_run: impl Fn(&RunProps, Inline) -> Run,
    ) -> Option<Self> {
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
                    runs.push(new_run(&props, text));
                }
                start += text.len();
            }
            runs
        };
        Some(match EquationField::parse(&command)? {
            EquationField::Raised(part) => Self::Raised(runs(part.text, part.raise)),
            EquationField::Over {
                above,
                below,
                align,
                size,
            } => {
                let mut text = runs(above.text, 0);
                let base = runs(below.text, below.raise);
                if let Some(size) = size {
                    resize(&mut text, size);
                }
                Self::Ruby(Ruby { base, text, align })
            }
        })
    }
}

/// Sets the size of text in half points.
pub fn resize(runs: &mut [Run], size: i32) {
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
