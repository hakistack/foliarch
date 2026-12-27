//! Reads style sheets: rules, conditions, kinds of pages and fonts.

use std::rc::Rc;

use cssparser::{Delimiter, ParseError, Parser, Token, UnicodeRange};
use foliarch_core::{DiagnosticKind, Diagnostics};
use html5ever::LocalName;
use selectors::parser::{Selector, SelectorList};

use super::property::{self, Problem};
use super::selector::{self, Key, Kinds};
use super::style::Style;
use super::value::{self, Parsed, Units, wrong};

/// A property with its value as it is in the source. Only an element gives most values a
/// meaning: its font size, its variables and its parent.
#[derive(Clone, Debug)]
pub(crate) struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

impl Declaration {
    pub fn is_variable(&self) -> bool {
        self.name.starts_with("--")
    }

    /// Whether the value refers to variables.
    pub fn has_variables(&self) -> bool {
        self.value.to_ascii_lowercase().contains("var(")
    }
}

/// How strong a rule is compared with others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Strength {
    /// Whether an author wrote it, and not this engine.
    pub is_author: bool,
    /// Layer; rules outside of layers are in the last one.
    pub layer: u32,
    pub specificity: u32,
    pub order: u32,
}

pub(crate) struct Rule {
    pub selector: Selector<Kinds>,
    pub strength: Strength,
    pub declarations: Rc<[Declaration]>,
}

/// Pages that a rule is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageKind {
    First,
    Left,
    Right,
    Blank,
}

/// A box in the margin of a page: which edge, and its place there from 0 to 2, or a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarginBox {
    Top(u8),
    Right(u8),
    Bottom(u8),
    Left(u8),
    /// From the top left one clockwise.
    Corner(u8),
}

pub(crate) struct PageRule {
    pub name: Option<String>,
    pub kinds: Vec<PageKind>,
    pub declarations: Vec<Declaration>,
    pub boxes: Vec<(MarginBox, Vec<Declaration>)>,
}

/// A font that a style sheet brings.
pub(crate) struct FontFace {
    pub family: String,
    /// Range of weights.
    pub weight: [u16; 2],
    pub italic: bool,
    pub sources: Vec<FontSource>,
    /// Characters that it is for, as first and last code; all of them if it is empty.
    pub ranges: Vec<[u32; 2]>,
}

impl FontFace {
    pub fn is_for(&self, c: char) -> bool {
        let is_in = |[first, last]: &[u32; 2]| (*first..=*last).contains(&u32::from(c));
        self.ranges.is_empty() || self.ranges.iter().any(is_in)
    }
}

pub(crate) enum FontSource {
    /// Name of an installed font.
    Local(String),
    Address(String),
}

/// What happens when a style sheet names another one.
pub(crate) trait Import {
    /// Loads the text of a style sheet, or reports why it is missing.
    fn load(&mut self, address: &str) -> Option<String>;
}

/// All rules of a document.
#[derive(Default)]
pub(crate) struct Sheets {
    pub rules: Vec<Rule>,
    pub pages: Vec<PageRule>,
    pub fonts: Vec<FontFace>,
    by_id: std::collections::HashMap<LocalName, Vec<usize>>,
    by_class: std::collections::HashMap<LocalName, Vec<usize>>,
    by_element: std::collections::HashMap<LocalName, Vec<usize>>,
    others: Vec<usize>,
    layers: Vec<String>,
}

/// Depth of style sheets inside of others and of rules inside of conditions.
const MAX_DEPTH: usize = 16;

/// Most selectors that the ones of a rule inside of others stand for.
const MAX_NESTED: usize = 2000;

/// Most rules of a document.
const MAX_RULES: usize = 200_000;

impl Sheets {
    /// Rules that can match an element.
    pub fn candidates<'a>(
        &'a self,
        name: &LocalName,
        id: Option<&str>,
        classes: &[String],
        quirks: bool,
    ) -> Vec<&'a Rule> {
        // Without the standard's mode, the case of letters does not count.
        if quirks {
            return self.rules.iter().collect();
        }
        let mut found: Vec<usize> = self.others.clone();
        found.extend(self.by_element.get(name).into_iter().flatten());
        if let Some(id) = id {
            found.extend(self.by_id.get(&LocalName::from(id)).into_iter().flatten());
        }
        for class in classes {
            let all = self.by_class.get(&LocalName::from(class.as_str()));
            found.extend(all.into_iter().flatten());
        }
        found.sort_unstable();
        found.dedup();
        found.into_iter().map(|index| &self.rules[index]).collect()
    }

    fn add(&mut self, rule: Rule) {
        let index = self.rules.len();
        match Key::of(&rule.selector) {
            Key::Id(name) => self.by_id.entry(name).or_default().push(index),
            Key::Class(name) => self.by_class.entry(name).or_default().push(index),
            Key::Element(name) => self.by_element.entry(name).or_default().push(index),
            Key::Any => self.others.push(index),
        }
        self.rules.push(rule);
    }

    /// Number of a layer, which counts from its first mention.
    fn layer(&mut self, name: &str) -> u32 {
        let known = self.layers.iter().position(|own| own == name);
        let index = known.unwrap_or_else(|| {
            self.layers.push(name.to_owned());
            self.layers.len() - 1
        });
        u32::try_from(index).unwrap_or(u32::MAX - 1)
    }
}

/// Reads one style sheet into the others.
pub(crate) struct SheetReader<'a> {
    pub sheets: &'a mut Sheets,
    pub import: &'a mut dyn Import,
    pub diagnostics: &'a mut Diagnostics,
    /// Size of the area inside the margins, which conditions ask for.
    pub viewport: [f32; 2],
    pub is_author: bool,
}

/// Where a rule is.
#[derive(Clone)]
struct Place {
    depth: usize,
    layer: Option<String>,
    /// Line of the document at which the style sheet starts.
    line: u32,
    /// Selectors of the rule around this one.
    parent: Option<Rc<Parent>>,
}

struct Parent {
    selectors: SelectorList<Kinds>,
    /// Number of selectors that they stand for, which grows with every `&`.
    cost: usize,
}

impl SheetReader<'_> {
    /// Reads a style sheet that starts at a line of the document.
    pub fn read(&mut self, text: &str, line: u32) {
        let place = Place {
            depth: 0,
            layer: None,
            line,
            parent: None,
        };
        self.rules(&mut Parser::new(text), &place);
    }

    fn rules(&mut self, input: &mut Parser, place: &Place) {
        loop {
            let start = input.state();
            let token = match input.next_including_whitespace_and_comments() {
                Ok(token) => token.clone(),
                Err(_) => return,
            };
            match token {
                Token::WhiteSpace(_) | Token::Comment(_) | Token::CDO | Token::CDC => {}
                Token::Semicolon => {}
                Token::AtKeyword(name) => {
                    self.at_rule(&name.to_ascii_lowercase(), input, place);
                }
                _ => {
                    input.reset(&start);
                    self.style_rule(input, place);
                }
            }
        }
    }

    fn style_rule(&mut self, input: &mut Parser, place: &Place) {
        let line = place.line + input.current_source_location().line;
        let from = input.position();
        let outer = place.parent.as_deref();
        let selectors = input.parse_until_before(Delimiter::CurlyBracketBlock, |input| {
            selector::parse(input, outer.map(|own| &own.selectors))
        });
        let text = input.slice_from(from).trim().to_owned();
        if input.expect_curly_bracket_block().is_err() {
            return;
        }
        let Ok(selectors) = selectors else {
            self.report(line, &format!("the selector `{}`", short(&text)));
            let _ = input.parse_nested_block(|_| Parsed::Ok(()));
            return;
        };
        let signs = text.matches('&').count().max(1);
        let cost =
            outer.map_or(1, |own| own.cost.saturating_mul(signs)) + text.matches(',').count();
        if cost > MAX_NESTED || place.depth > MAX_DEPTH {
            self.report(line, "a rule inside of so many others");
            let _ = input.parse_nested_block(|_| Parsed::Ok(()));
            return;
        }
        let inner = Place {
            depth: place.depth + 1,
            parent: Some(Rc::new(Parent { selectors, cost })),
            ..place.clone()
        };
        let _ = input.parse_nested_block(|input| {
            self.body(input, &inner);
            Parsed::Ok(())
        });
    }

    /// Reads the declarations and rules inside of a rule.
    fn body(&mut self, input: &mut Parser, place: &Place) {
        let mut all = Vec::new();
        while let Some((line, item)) = next_declaration(input) {
            let line = place.line + line;
            let text = match item {
                Item::Declaration(own) => {
                    if self.is_usable(&own, line) {
                        all.push(own);
                    }
                    continue;
                }
                Item::Other(text) => text,
            };
            // What comes later wins, so the order has to stay.
            self.add(std::mem::take(&mut all), place);
            let inner = Place {
                line,
                ..place.clone()
            };
            self.rules(&mut Parser::new(&text), &inner);
        }
        self.add(all, place);
    }

    /// Adds declarations for the selectors around them.
    fn add(&mut self, declarations: Vec<Declaration>, place: &Place) {
        let Some(parent) = &place.parent else { return };
        if declarations.is_empty() {
            return;
        }
        let declarations: Rc<[Declaration]> = declarations.into();
        if self.sheets.rules.len() >= MAX_RULES {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "html.css-limit",
                format!("style rules after the first {MAX_RULES} were left out"),
            );
            return;
        }
        let layer = match &place.layer {
            Some(name) => self.sheets.layer(name),
            None => u32::MAX,
        };
        for selector in parent.selectors.slice() {
            let order = u32::try_from(self.sheets.rules.len()).unwrap_or(u32::MAX);
            self.sheets.add(Rule {
                strength: Strength {
                    is_author: self.is_author,
                    layer,
                    specificity: selector.specificity(),
                    order,
                },
                selector: selector.clone(),
                declarations: declarations.clone(),
            });
        }
    }

    /// Reads the declarations of a block and leaves out those that mean nothing.
    fn declarations(&mut self, input: &mut Parser, place: &Place) -> Vec<Declaration> {
        let mut all = Vec::new();
        while let Some((line, item)) = next_declaration(input) {
            let line = place.line + line;
            match item {
                Item::Declaration(own) => {
                    if self.is_usable(&own, line) {
                        all.push(own);
                    }
                }
                Item::Other(text) => {
                    self.report(line, &format!("`{}` inside of a rule", short(&text)));
                }
            }
        }
        all
    }

    /// Whether a declaration has a meaning. It is reported if not.
    fn is_usable(&mut self, own: &Declaration, line: u32) -> bool {
        // What variables make of it is only known at an element.
        if own.is_variable() || own.has_variables() {
            return true;
        }
        let style = Style::initial();
        let units = Units {
            em: 16.0,
            rem: 16.0,
            viewport: self.viewport,
        };
        let mut target = style.clone();
        match property::apply(&own.name, &own.value, &mut target, &style, &units) {
            Ok(()) => true,
            // Authors name features of single browsers beside the standard ones.
            Err(_) if own.name.starts_with('-') || own.value.trim().starts_with("-") => false,
            Err(problem) => {
                report_problem(self.diagnostics, problem, own, Some(line));
                false
            }
        }
    }

    fn report(&mut self, line: u32, what: &str) {
        if self.is_author {
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "html.css-rule",
                format!("line {line}: {what} is not supported and has no effect"),
            );
        }
    }

    fn at_rule(&mut self, name: &str, input: &mut Parser, place: &Place) {
        let line = place.line + input.current_source_location().line;
        let from = input.position();
        let ends = Delimiter::CurlyBracketBlock | Delimiter::Semicolon;
        let _ = input.parse_until_before(ends, |input| {
            while input.next().is_ok() {}
            Parsed::Ok(())
        });
        let prelude = input.slice_from(from).trim().to_owned();
        let has_block = matches!(input.next(), Ok(Token::CurlyBracketBlock));
        if !has_block {
            match name {
                "import" => self.import(&prelude, place),
                "layer" => prelude.split(',').for_each(|own| {
                    let name = layer_name(place, own);
                    self.sheets.layer(&name);
                }),
                "charset" | "namespace" => {}
                _ => self.report(line, &format!("`@{name}`")),
            }
            return;
        }
        let mut inner = Place {
            depth: place.depth + 1,
            ..place.clone()
        };
        let _ = input.parse_nested_block(|input| {
            if inner.depth > MAX_DEPTH {
                return Parsed::Ok(());
            }
            match name {
                "media" if self.matches_media(&prelude) => self.conditional(input, &inner),
                "supports" if supports(&prelude) => self.conditional(input, &inner),
                "media" | "supports" => {}
                "layer" => {
                    inner.layer = Some(layer_name(place, &prelude));
                    self.conditional(input, &inner);
                }
                "page" => self.page(&prelude, input, &inner, line),
                "font-face" => self.font_face(input),
                // Nothing moves on paper.
                "keyframes" | "-webkit-keyframes" | "-moz-keyframes" => {}
                _ => self.report(line, &format!("`@{name}`")),
            }
            Ok(())
        });
    }

    /// Reads a block with rules, or also with declarations if it is inside of a rule.
    fn conditional(&mut self, input: &mut Parser, place: &Place) {
        match place.parent {
            Some(_) => self.body(input, place),
            None => self.rules(input, place),
        }
    }

    fn import(&mut self, prelude: &str, place: &Place) {
        let mut input = Parser::new(prelude);
        let Ok(address) = input.expect_url_or_string() else {
            return;
        };
        let mut inner = Place {
            depth: place.depth + 1,
            line: 1,
            ..place.clone()
        };
        let layer = input.try_parse(|input| -> Parsed<String> {
            input.expect_function_matching("layer")?;
            input.parse_nested_block(|input| Ok(input.expect_ident()?.to_string()))
        });
        if let Ok(name) = layer {
            inner.layer = Some(layer_name(place, &name));
        } else if value::word(&mut input, "layer") {
            inner.layer = Some(layer_name(place, ""));
        }
        let start = input.position();
        while input.next().is_ok() {}
        let media = input.slice_from(start).trim().to_owned();
        if inner.depth > MAX_DEPTH || !self.matches_media(&media) {
            return;
        }
        if let Some(text) = self.import.load(&address) {
            self.rules(&mut Parser::new(&text), &inner);
        }
    }

    fn matches_media(&self, query: &str) -> bool {
        matches_media(query, self.viewport)
    }

    fn page(&mut self, prelude: &str, input: &mut Parser, place: &Place, line: u32) {
        let mut rules = Vec::new();
        for own in prelude.split(',') {
            let mut parts = own.trim().split(':');
            let name = parts.next().filter(|name| !name.is_empty());
            let mut kinds = Vec::new();
            for part in parts {
                kinds.push(match &*part.trim().to_ascii_lowercase() {
                    "first" => PageKind::First,
                    "left" => PageKind::Left,
                    "right" => PageKind::Right,
                    "blank" => PageKind::Blank,
                    _ => {
                        self.report(line, &format!("`@page {}`", short(prelude)));
                        return;
                    }
                });
            }
            rules.push((name.map(|name| name.trim().to_owned()), kinds));
        }
        let mut declarations = Vec::new();
        let mut boxes = Vec::new();
        while let Some((line, item)) = next_declaration(input) {
            match item {
                Item::Declaration(own) => declarations.push(own),
                Item::Other(text) => {
                    let line = place.line + line;
                    let Some((name, body)) = text.split_once('{') else {
                        continue;
                    };
                    let Some(place_of) = margin_box(name.trim()) else {
                        self.report(line, &format!("`{}` in `@page`", short(name)));
                        continue;
                    };
                    let body = body.trim_end().strip_suffix('}').unwrap_or(body);
                    let inner = Place {
                        line,
                        ..place.clone()
                    };
                    let own = self.declarations(&mut Parser::new(body), &inner);
                    boxes.push((place_of, own));
                }
            }
        }
        for (name, kinds) in rules {
            self.sheets.pages.push(PageRule {
                name,
                kinds,
                declarations: declarations.clone(),
                boxes: boxes.clone(),
            });
        }
    }

    fn font_face(&mut self, input: &mut Parser) {
        let mut face = FontFace {
            family: String::new(),
            weight: [400; 2],
            italic: false,
            sources: Vec::new(),
            ranges: Vec::new(),
        };
        while let Some((_, item)) = next_declaration(input) {
            let Item::Declaration(own) = item else {
                continue;
            };
            let mut value = Parser::new(&own.value);
            match &*own.name {
                "font-family" => {
                    let start = value.position();
                    while value.next().is_ok() {}
                    let name = value.slice_from(start).trim();
                    face.family = name.trim_matches(['"', '\'']).to_owned();
                }
                "font-weight" => {
                    let one = |value: &mut Parser| -> Parsed<u16> {
                        let words = [("normal", 400), ("bold", 700)];
                        match value.try_parse(|value| value::keyword(value, &words)) {
                            Ok(weight) => Ok(weight),
                            Err(_) => Ok(value.expect_number()? as u16),
                        }
                    };
                    let first = one(&mut value).unwrap_or(400);
                    face.weight = [first, value.try_parse(one).unwrap_or(first)];
                }
                "font-style" => {
                    let word = value.expect_ident().is_ok_and(|word| {
                        word.eq_ignore_ascii_case("italic") || word.eq_ignore_ascii_case("oblique")
                    });
                    face.italic = word;
                }
                "src" => face.sources = font_sources(&mut value),
                "unicode-range" => {
                    face.ranges =
                        value.parse_comma_separated_ignoring_errors(|value| -> Parsed<[u32; 2]> {
                            let own = UnicodeRange::parse(value)?;
                            Ok([own.start, own.end])
                        });
                }
                _ => {}
            }
        }
        if !face.family.is_empty() {
            self.sheets.fonts.push(face);
        }
    }
}

/// Says that a declaration has no effect.
pub(crate) fn report_problem(
    diagnostics: &mut Diagnostics,
    problem: Problem,
    own: &Declaration,
    line: Option<u32>,
) {
    let (name, value) = (&own.name, short(&own.value));
    let place = line.map_or_else(String::new, |line| format!("line {line}: "));
    match problem {
        Problem::Unknown => diagnostics.report(
            DiagnosticKind::Unsupported,
            "html.css-property",
            format!("the CSS property `{name}` is not supported and has no effect"),
        ),
        Problem::Invalid => diagnostics.report(
            DiagnosticKind::Unsupported,
            "html.css-value",
            format!("{place}`{name}: {value}` is not supported and has no effect"),
        ),
    }
}

/// The start of a text, for messages.
fn short(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    match text.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

fn layer_name(place: &Place, own: &str) -> String {
    match &place.layer {
        Some(outer) => format!("{outer}.{}", own.trim()),
        None => own.trim().to_owned(),
    }
}

enum Item {
    Declaration(Declaration),
    /// A rule inside of the block, or something that is none.
    Other(String),
}

/// Reads up to the end of the next declaration, and says on which line it starts.
fn next_declaration(input: &mut Parser) -> Option<(u32, Item)> {
    loop {
        input.skip_whitespace();
        let start = input.state();
        let line = start.source_location().line;
        match input.next().ok()?.clone() {
            Token::Semicolon => {}
            Token::Ident(name) => {
                if input.expect_colon().is_err() {
                    return Some((line, other(input, &start)));
                }
                let from = input.position();
                let mut nests = false;
                let _ = input.parse_until_before(Delimiter::Semicolon, |input| {
                    while let Ok(token) = input.next() {
                        nests |= matches!(token, Token::CurlyBracketBlock);
                    }
                    Parsed::Ok(())
                });
                if nests && !name.starts_with("--") {
                    input.reset(&start);
                    return Some((line, other(input, &start)));
                }
                let value = input.slice_from(from).trim();
                let (value, important) = without_important(value);
                let name = match name.starts_with("--") {
                    true => name.to_string(),
                    false => name.to_ascii_lowercase(),
                };
                let own = Declaration {
                    name,
                    value: value.to_owned(),
                    important,
                };
                return Some((line, Item::Declaration(own)));
            }
            _ => return Some((line, other(input, &start))),
        }
    }
}

/// Skips a rule inside of a block.
fn other(input: &mut Parser, start: &cssparser::ParserState) -> Item {
    input.reset(start);
    loop {
        match input.next() {
            Ok(Token::Semicolon) | Err(_) => break,
            Ok(Token::CurlyBracketBlock) => {
                let _ = input.parse_nested_block(|_| Parsed::Ok(()));
                break;
            }
            Ok(_) => {}
        }
    }
    Item::Other(input.slice_from(start.position()).to_owned())
}

/// The value without `!important` at its end, and whether it had it.
fn without_important(value: &str) -> (&str, bool) {
    let end = value.len().checked_sub("important".len());
    let Some((before, word)) = end.and_then(|end| value.split_at_checked(end)) else {
        return (value, false);
    };
    match before.trim_end().strip_suffix('!') {
        Some(before) if word.eq_ignore_ascii_case("important") => (before.trim_end(), true),
        _ => (value, false),
    }
}

/// Reads the attribute `style`.
pub(crate) fn inline_declarations(text: &str) -> Vec<Declaration> {
    let mut input = Parser::new(text);
    let mut all = Vec::new();
    while let Some((_, item)) = next_declaration(&mut input) {
        if let Item::Declaration(own) = item {
            all.push(own);
        }
    }
    all
}

fn font_sources(input: &mut Parser) -> Vec<FontSource> {
    input.parse_comma_separated_ignoring_errors(|input| -> Parsed<FontSource> {
        let local = input.try_parse(|input| -> Parsed<String> {
            input.expect_function_matching("local")?;
            input.parse_nested_block(|input| {
                if let Ok(name) = input.try_parse(Parser::expect_string_cloned) {
                    return Ok(name.to_string());
                }
                let start = input.position();
                while input.next().is_ok() {}
                Ok(input.slice_from(start).trim().to_owned())
            })
        });
        let source = match local {
            Ok(name) => FontSource::Local(name),
            Err(_) => FontSource::Address(input.expect_url()?.to_string()),
        };
        // Its format shows in the file.
        while input.next().is_ok() {}
        Ok(source)
    })
}

fn margin_box(name: &str) -> Option<MarginBox> {
    Some(match &*name.to_ascii_lowercase() {
        "@top-left" => MarginBox::Top(0),
        "@top-center" => MarginBox::Top(1),
        "@top-right" => MarginBox::Top(2),
        "@bottom-left" => MarginBox::Bottom(0),
        "@bottom-center" => MarginBox::Bottom(1),
        "@bottom-right" => MarginBox::Bottom(2),
        "@left-top" => MarginBox::Left(0),
        "@left-middle" => MarginBox::Left(1),
        "@left-bottom" => MarginBox::Left(2),
        "@right-top" => MarginBox::Right(0),
        "@right-middle" => MarginBox::Right(1),
        "@right-bottom" => MarginBox::Right(2),
        "@top-left-corner" => MarginBox::Corner(0),
        "@top-right-corner" => MarginBox::Corner(1),
        "@bottom-right-corner" => MarginBox::Corner(2),
        "@bottom-left-corner" => MarginBox::Corner(3),
        _ => return None,
    })
}

/// Whether a condition is met on paper.
pub(crate) fn matches_media(query: &str, viewport: [f32; 2]) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let mut input = Parser::new(query);
    let all = input.parse_comma_separated_ignoring_errors(|input| media_query(input, viewport));
    all.into_iter().any(|matches| matches)
}

fn media_query(input: &mut Parser, viewport: [f32; 2]) -> Parsed<bool> {
    let negated = value::word(input, "not");
    let _ = value::word(input, "only");
    let kind = input.try_parse(|input| {
        let words = [("all", true), ("print", true), ("screen", false)];
        value::keyword(input, &words)
    });
    let mut matches = match kind {
        Ok(kind) => kind,
        Err(_) => {
            // Other kinds of media are not paper.
            if let Ok(_other) = input.try_parse(Parser::expect_ident_cloned) {
                return Ok(negated);
            }
            media_condition(input, viewport)?
        }
    };
    while value::word(input, "and") {
        matches &= media_condition(input, viewport)?;
    }
    while value::word(input, "or") {
        matches |= media_condition(input, viewport)?;
    }
    input.expect_exhausted()?;
    Ok(matches != negated)
}

fn media_condition(input: &mut Parser, viewport: [f32; 2]) -> Parsed<bool> {
    if value::word(input, "not") {
        return media_condition(input, viewport).map(|matches| !matches);
    }
    input.expect_parenthesis_block()?;
    input.parse_nested_block(|input| {
        let nested = input.try_parse(|input| {
            let mut matches = media_condition(input, viewport)?;
            while value::word(input, "and") {
                matches &= media_condition(input, viewport)?;
            }
            while value::word(input, "or") {
                matches |= media_condition(input, viewport)?;
            }
            Parsed::Ok(matches)
        });
        match nested {
            Ok(matches) => Ok(matches),
            Err(_) => media_feature(input, viewport),
        }
    })
}

fn media_feature(input: &mut Parser, viewport: [f32; 2]) -> Parsed<bool> {
    let units = Units {
        em: 16.0,
        rem: 16.0,
        viewport,
    };
    let size_of = |name: &str| match name {
        "width" => Some(viewport[0]),
        "height" => Some(viewport[1]),
        _ => None,
    };
    // The form `400px <= width < 900px`.
    if let Ok(least) = input.try_parse(|input| value::fixed(input, &units)) {
        let (below, equal) = comparison(input)?;
        let Some(size) = size_of(&input.expect_ident()?.to_ascii_lowercase()) else {
            return Ok(false);
        };
        let mut matches = compare(least, size, below, equal);
        if let Ok((below, equal)) = input.try_parse(comparison) {
            matches &= compare(size, value::fixed(input, &units)?, below, equal);
        }
        return Ok(matches);
    }
    let name = input.expect_ident()?.to_ascii_lowercase();
    if input.is_exhausted() {
        return Ok(matches!(&*name, "width" | "height" | "color"));
    }
    if let Ok((below, equal)) = input.try_parse(comparison) {
        let value = value::fixed(input, &units)?;
        return Ok(size_of(&name).is_some_and(|size| compare(size, value, below, equal)));
    }
    input.expect_colon()?;
    if let Some(least) = name.strip_prefix("min-").and_then(size_of) {
        return Ok(least >= value::fixed(input, &units)?);
    }
    if let Some(most) = name.strip_prefix("max-").and_then(size_of) {
        return Ok(most <= value::fixed(input, &units)?);
    }
    let start = input.position();
    while input.next().is_ok() {}
    let value = input.slice_from(start).trim().to_ascii_lowercase();
    Ok(match &*name {
        "orientation" => (value == "landscape") == (viewport[0] > viewport[1]),
        "prefers-color-scheme" => value == "light",
        "prefers-reduced-motion" => value == "reduce",
        "hover" | "any-hover" | "pointer" | "any-pointer" | "update" => value == "none",
        "min-resolution" | "-webkit-min-device-pixel-ratio" => true,
        _ => false,
    })
}

/// Reads `<`, `>`, `=` and their combinations: whether the left side is less, and whether
/// both can be equal.
fn comparison(input: &mut Parser) -> Parsed<(Option<bool>, bool)> {
    let below = match input.next()? {
        Token::Delim('<') => Some(true),
        Token::Delim('>') => Some(false),
        Token::Delim('=') => None,
        _ => return wrong(),
    };
    let equal = below.is_none() || input.try_parse(|input| input.expect_delim('=')).is_ok();
    Ok((below, equal))
}

fn compare(a: f32, b: f32, below: Option<bool>, equal: bool) -> bool {
    equal && a == b
        || match below {
            Some(true) => a < b,
            Some(false) => a > b,
            None => false,
        }
}

/// Whether this engine has all that a condition asks for.
fn supports(condition: &str) -> bool {
    let mut input = Parser::new(condition);
    let result = input.parse_entirely(supports_condition);
    result.unwrap_or(false)
}

fn supports_condition(input: &mut Parser) -> Parsed<bool> {
    let one = |input: &mut Parser| -> Parsed<bool> {
        let negated = value::word(input, "not");
        let own = match input.next()?.clone() {
            Token::ParenthesisBlock => input.parse_nested_block(|input| {
                let nested = input.try_parse(|input| {
                    let own = supports_condition(input)?;
                    input.expect_exhausted()?;
                    Parsed::Ok(own)
                });
                if let Ok(nested) = nested {
                    return Ok(nested);
                }
                let name = input.expect_ident()?.to_ascii_lowercase();
                input.expect_colon()?;
                let start = input.position();
                while input.next().is_ok() {}
                let value = input.slice_from(start);
                let style = Style::initial();
                let units = Units {
                    em: 16.0,
                    rem: 16.0,
                    viewport: [1000.0; 2],
                };
                let mut target = style.clone();
                Ok(property::apply(&name, value, &mut target, &style, &units).is_ok())
            })?,
            Token::Function(name) if name.eq_ignore_ascii_case("selector") => input
                .parse_nested_block(|input| {
                    let own = selector::parse(input, None).is_ok();
                    while input.next().is_ok() {}
                    Ok(own)
                })?,
            _ => return Err(ParseError::unexpected_token()),
        };
        Ok(own != negated)
    };
    let mut matches = one(input)?;
    while value::word(input, "and") {
        matches &= one(input)?;
    }
    while value::word(input, "or") {
        matches |= one(input)?;
    }
    Ok(matches)
}
