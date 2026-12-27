//! Counters of style sheets and the forms of their numbers.

use std::collections::HashMap;

use crate::css::style::ListStyle;

/// Numbers that elements count. An element that starts a counter is seen by what is inside
/// of it and by what follows it in the same parent.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Counters {
    values: HashMap<String, Vec<Counter>>,
    /// Names of the counters that each open element has inside.
    open: Vec<Vec<String>>,
}

#[derive(Clone, PartialEq)]
struct Counter {
    depth: usize,
    value: i32,
    step: i32,
}

impl Counters {
    /// Goes into an element.
    pub fn open(&mut self) {
        self.open.push(Vec::new());
    }

    /// Goes out of it, where its counters are not seen.
    pub fn close(&mut self) {
        for name in self.open.pop().into_iter().flatten() {
            if let Some(all) = self.values.get_mut(&name) {
                all.pop();
            }
        }
    }

    pub fn reset(&mut self, name: &str, value: i32) {
        let depth = self.open.len();
        let all = self.values.entry(name.to_owned()).or_default();
        let counter = Counter {
            depth,
            value,
            step: 1,
        };
        match all.last_mut() {
            Some(last) if last.depth == depth => *last = counter,
            _ => {
                all.push(counter);
                if let Some(names) = self.open.last_mut() {
                    names.push(name.to_owned());
                }
            }
        }
    }

    fn last(&mut self, name: &str) -> &mut Counter {
        if self.values.get(name).is_none_or(Vec::is_empty) {
            self.reset(name, 0);
        }
        let all = self.values.entry(name.to_owned()).or_default();
        if all.is_empty() {
            // Outside of all elements.
            all.push(Counter {
                depth: 0,
                value: 0,
                step: 1,
            });
        }
        let end = all.len() - 1;
        &mut all[end]
    }

    pub fn increment(&mut self, name: &str, by: i32) {
        let own = self.last(name);
        own.value = own.value.saturating_add(by);
    }

    pub fn set(&mut self, name: &str, value: i32) {
        self.last(name).value = value;
    }

    /// Says how the numbers of a list go on.
    pub fn step(&mut self, step: i32) {
        self.last("list-item").step = step;
    }

    /// Counts the next item of a list, which can have a number of its own.
    pub fn item(&mut self, value: Option<i32>) {
        let own = self.last("list-item");
        own.value = value.unwrap_or(own.value.saturating_add(own.step));
    }

    pub fn get(&self, name: &str) -> i32 {
        let all = self.values.get(name);
        all.and_then(|all| all.last()).map_or(0, |own| own.value)
    }

    /// The values of all counters with a name, the outermost first.
    pub fn all(&self, name: &str) -> Vec<i32> {
        match self.values.get(name) {
            Some(all) if !all.is_empty() => all.iter().map(|own| own.value).collect(),
            _ => vec![0],
        }
    }
}

pub(crate) fn format_number(value: i32, form: &ListStyle) -> String {
    let letters = |first: char, count: u32| {
        let mut rest = u32::try_from(value).ok().filter(|value| *value > 0)?;
        let mut out = Vec::new();
        while rest > 0 {
            rest -= 1;
            out.push(char::from_u32(first as u32 + rest % count)?);
            rest /= count;
        }
        Some(out.iter().rev().collect::<String>())
    };
    let special = match form {
        ListStyle::None => return String::new(),
        ListStyle::Disc => return "•".to_owned(),
        ListStyle::Circle => return "◦".to_owned(),
        ListStyle::Square => return "▪".to_owned(),
        ListStyle::Text(text) => return text.clone(),
        ListStyle::Decimal => None,
        ListStyle::DecimalZero => return format!("{value:02}"),
        ListStyle::LowerAlpha => letters('a', 26),
        ListStyle::UpperAlpha => letters('A', 26),
        ListStyle::LowerGreek => greek(value),
        ListStyle::LowerRoman => roman(value).map(|text| text.to_lowercase()),
        ListStyle::UpperRoman => roman(value),
    };
    special.unwrap_or_else(|| value.to_string())
}

fn greek(value: i32) -> Option<String> {
    const LETTERS: [char; 24] = [
        'α', 'β', 'γ', 'δ', 'ε', 'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ',
        'τ', 'υ', 'φ', 'χ', 'ψ', 'ω',
    ];
    let mut rest = usize::try_from(value).ok().filter(|value| *value > 0)?;
    let mut out = Vec::new();
    while rest > 0 {
        rest -= 1;
        out.push(LETTERS[rest % 24]);
        rest /= 24;
    }
    Some(out.iter().rev().collect())
}

fn roman(value: i32) -> Option<String> {
    const PARTS: [(i32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if !(1..4000).contains(&value) {
        return None;
    }
    let mut rest = value;
    let mut out = String::new();
    for (own, text) in PARTS {
        while rest >= own {
            out.push_str(text);
            rest -= own;
        }
    }
    Some(out)
}
