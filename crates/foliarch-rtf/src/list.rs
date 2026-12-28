//! Lists.

use std::collections::HashMap;

use foliarch_core::Diagnostics;
use foliarch_core::word::{
    Alignment, LabelSuffix, List, ListLevel, NumberFormat, ParagraphProps, RunProps, TabStop,
};

use crate::font::Tables;
use crate::format::{RunState, length};
use crate::lex::{Node, Token, destination, groups, words};
use crate::text::{Decoder, plain, sign, symbol};

/// Reads the definitions of lists by their number.
pub(crate) fn definitions(
    nodes: &[Node],
    tables: &Tables,
    diagnostics: &mut Diagnostics,
) -> HashMap<i32, List> {
    let mut out = HashMap::new();
    let lists = groups(nodes).filter(|group| destination(group) == Some("list"));
    for (i, list) in lists.enumerate() {
        let id = words(list).find(|(name, _)| *name == "listid");
        let Some((_, Some(id))) = id else {
            continue;
        };
        let own = groups(list).filter(|group| destination(group) == Some("listlevel"));
        let levels = own.take(9).map(|nodes| level(nodes, tables, diagnostics));
        let definition = List {
            abstract_id: i as u32,
            levels: levels.collect(),
            restarts: Vec::new(),
        };
        out.insert(id, definition);
    }
    out
}

/// Reads the lists that paragraphs refer to, which can change levels of their
/// definitions.
pub(crate) fn instances(
    nodes: &[Node],
    definitions: &HashMap<i32, List>,
    tables: &Tables,
    diagnostics: &mut Diagnostics,
) -> HashMap<u32, List> {
    let mut out = HashMap::new();
    for entry in groups(nodes) {
        let mut number = None;
        let mut list = None;
        for (name, value) in words(entry) {
            match name {
                "ls" => number = value.and_then(|v| u32::try_from(v).ok()),
                "listid" => list = value.and_then(|id| definitions.get(&id)).cloned(),
                _ => {}
            }
        }
        let (Some(number), Some(mut list)) = (number.filter(|n| *n > 0), list) else {
            continue;
        };
        let changes = groups(entry).filter(|group| destination(group) == Some("lfolevel"));
        for (i, change) in changes.take(list.levels.len()).enumerate() {
            let has = |word| words(change).any(|(name, _)| name == word);
            let own = groups(change).find(|group| destination(group) == Some("listlevel"));
            if has("listoverrideformat")
                && let Some(own) = own
            {
                list.levels[i] = level(own, tables, diagnostics);
            }
            if has("listoverridestartat") {
                let all = own.into_iter().flat_map(words).chain(words(change));
                let start = all.into_iter().find(|(name, _)| *name == "levelstartat");
                if let Some((_, Some(start))) = start {
                    list.levels[i].start = start.max(0) as u32;
                }
                list.restarts.push(i as u8);
            }
        }
        out.insert(number, list);
    }
    out
}

fn level(nodes: &[Node], tables: &Tables, diagnostics: &mut Diagnostics) -> ListLevel {
    let mut run = RunState::empty(tables);
    let mut out = ListLevel {
        start: 1,
        format: NumberFormat::Decimal,
        text: String::new(),
        suffix: LabelSuffix::Tab,
        alignment: Alignment::Start,
        decimal: false,
        restart: None,
        paragraph: ParagraphProps::default(),
        run: RunProps::default(),
        picture: None,
    };
    let mut format = 0;
    for (name, value) in words(nodes) {
        let number = value.unwrap_or(0);
        match name {
            // The newer word has formats that the older one cannot name.
            "levelnfc" | "levelnfcn" => format = number,
            "leveljc" | "leveljcn" => {
                out.alignment = match number {
                    1 => Alignment::Center,
                    2 => Alignment::End,
                    _ => Alignment::Start,
                }
            }
            "levelstartat" => out.start = number.max(0) as u32,
            "levelfollow" => {
                out.suffix = match number {
                    1 => LabelSuffix::Space,
                    2 => LabelSuffix::Nothing,
                    _ => LabelSuffix::Tab,
                }
            }
            "levellegal" => out.decimal = number == 1,
            "levelnorestart" if number == 1 => out.restart = Some(0),
            "levelpicture" => out.picture = u32::try_from(number).ok(),
            "li" => out.paragraph.indent_start = Some(length(number)),
            "fi" => out.paragraph.first_line = Some(length(number)),
            "tx" => out.paragraph.tabs.set(TabStop {
                position: length(number),
                align: foliarch_core::word::TabAlign::Start,
                leader: None,
            }),
            _ => _ = run.word(name, value, tables),
        }
    }
    let own = u16::try_from(format).ok().and_then(NumberFormat::of_word);
    out.format = own.unwrap_or_else(|| {
        crate::approximated(
            diagnostics,
            "rtf.number-format",
            format!("number format {format} is written as decimal"),
        );
        NumberFormat::Decimal
    });
    let places = nodes.iter().find_map(|node| node.part("levelnumbers"));
    let places: Vec<u8> = places
        .unwrap_or_default()
        .iter()
        .filter_map(|node| match node {
            Node::Token(Token::Hex(place)) => Some(*place),
            _ => None,
        })
        .collect();
    let text = nodes.iter().find_map(|node| node.part("leveltext"));
    out.text = label(text.unwrap_or_default(), &places, &run);
    out.run = run.props(tables);
    out
}

/// Reads the text of a label: its length, then characters, of which those at
/// `places` are numbers of levels.
fn label(nodes: &[Node], places: &[u8], run: &RunState) -> String {
    let mut out = String::new();
    let mut decoder = Decoder::default();
    // Characters so far, once the length is known. A character of an East Asian
    // code page counts once.
    let mut count = None;
    let mut uc = 1;
    let coding = run.coding;
    for node in nodes {
        let Node::Token(token) = node else {
            continue;
        };
        let own = match token {
            Token::Hex(_) if count.is_none() => {
                count = Some(0);
                continue;
            }
            // No character of two codes ends with one of these.
            Token::Hex(level @ 0..=8) => {
                let text = decoder.take(coding);
                out.push_str(&text);
                let place = count.unwrap_or(0) + text.encode_utf16().count() + 1;
                count = Some(place);
                if places.is_empty() || places.iter().any(|own| usize::from(*own) == place) {
                    out.push('%');
                    out.push(char::from(b'1' + level));
                }
                continue;
            }
            Token::Hex(byte) => {
                decoder.bytes(&[*byte]);
                continue;
            }
            Token::Text(text) => {
                // A semicolon ends the label.
                let len = text.iter().rposition(|c| *c == b';').unwrap_or(text.len());
                decoder.bytes(&text[..len]);
                continue;
            }
            Token::Word("u", Some(value)) => {
                decoder.number(*value, uc, coding);
                continue;
            }
            Token::Word("uc", Some(value)) => {
                uc = (*value).max(0) as u32;
                continue;
            }
            Token::Word(name, _) => sign(name),
            Token::Symbol(own) => symbol(*own),
            _ => None,
        };
        if let Some(own) = own {
            let text = decoder.take(coding);
            out.push_str(&text);
            out.push_str(own);
            count = count.map(|count| count + text.encode_utf16().count() + 1);
        }
    }
    out.push_str(&decoder.take(coding));
    out
}

/// The description of a list by the words of Word 95. Word writes the label of
/// every paragraph next to it, but some programs do not.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OldList {
    format: Option<NumberFormat>,
    start: u32,
    before: String,
    after: String,
    font: Option<i32>,
}

/// Longest text before or after a number. Word allows 32 characters.
const MAX_AFFIX: usize = 256;

impl OldList {
    pub fn read(nodes: &[Node], tables: &Tables) -> Option<Self> {
        let font = words(nodes).find(|(name, _)| *name == "pnf");
        let font = font.and_then(|(_, number)| number);
        let coding = font.map_or(tables.coding, |font| tables.coding_of(font));
        let text = |name| {
            let nodes = nodes.iter().find_map(|node| node.part(name));
            let text = nodes.map_or_else(String::new, |nodes| plain(nodes, coding));
            // Every paragraph has a copy.
            text.chars().take(MAX_AFFIX).collect()
        };
        let mut out = Self {
            format: Some(NumberFormat::Decimal),
            start: 1,
            before: text("pntxtb"),
            after: text("pntxta"),
            font,
        };
        let mut has_list = false;
        for (name, value) in words(nodes) {
            match name {
                "pnlvlblt" => out.format = None,
                "pnucrm" => out.format = Some(NumberFormat::UpperRoman),
                "pnlcrm" => out.format = Some(NumberFormat::LowerRoman),
                "pnucltr" => out.format = Some(NumberFormat::UpperLetter),
                "pnlcltr" => out.format = Some(NumberFormat::LowerLetter),
                "pnord" => out.format = Some(NumberFormat::Ordinal),
                "pnstart" => out.start = value.unwrap_or(1).max(0) as u32,
                "pnlvl" | "pnlvlbody" => {}
                _ => continue,
            }
            has_list |= name.starts_with("pnlvl");
        }
        has_list.then_some(out)
    }

    /// The label after `count` others.
    pub fn label(&self, count: u32) -> String {
        let number = self.format.map(|format| {
            let number = self.start.saturating_add(count);
            format.format(number)
        });
        format!(
            "{}{}{}",
            self.before,
            number.unwrap_or_default(),
            self.after
        )
    }

    /// The formatting of the label in a paragraph.
    pub fn look(&self, mark: &RunState, tables: &Tables) -> RunState {
        let mut out = mark.clone();
        if self.font.is_some() {
            out.word("f", self.font, tables);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex::Lexer;

    #[test]
    fn labels_mix_numbers_and_text() {
        let input = b"\\leveltext\\leveltemplateid3\\'06(\\'00.\\'01) ;";
        let nodes = Lexer::new(input).group();
        let run = RunState::empty(&Tables::default());
        assert_eq!(label(&nodes, &[2, 4], &run), "(%1.%2) ");
        let input = b"\\leveltext\\'03\\u8364 ?\\'00.;";
        let nodes = Lexer::new(input).group();
        assert_eq!(label(&nodes, &[2], &run), "\u{20AC}%1.");
        // Two characters of two codes each before the number.
        let input = b"\\leveltext\\'04\\'b2\\'c4\\'b8m\\'00.;";
        let nodes = Lexer::new(input).group();
        let mut run = run;
        run.coding = crate::font::Coding::of_page(950);
        assert!(label(&nodes, &[3], &run).ends_with("%1."));
    }

    #[test]
    fn instances_can_start_at_other_numbers() {
        let tables = Tables::default();
        let mut found = Diagnostics::default();
        let table = b"{\\list{\\listlevel\\levelnfc4\\levelstartat1{\\leveltext\\'01\\'00;}\
            {\\levelnumbers\\'01;}}\\listid7}";
        let known = definitions(&Lexer::new(table).group(), &tables, &mut found);
        let table = b"{\\listoverride\\listid7\\listoverridecount1\
            {\\lfolevel\\listoverridestartat\\levelstartat5}\\ls3}";
        let lists = instances(&Lexer::new(table).group(), &known, &tables, &mut found);
        let level = &lists[&3].levels[0];
        assert_eq!((level.start, level.text.as_str()), (5, "%1"));
        assert_eq!(level.format, NumberFormat::LowerLetter);
        assert_eq!(lists[&3].restarts, [0]);
    }
}
