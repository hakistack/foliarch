//! Finds the style of each element from the rules that match it.

use std::collections::HashMap;
use std::rc::Rc;

use cssparser::{Parser, Token};
use foliarch_core::Diagnostics;

use super::property::{self, Problem};
use super::selector::{Matcher, PseudoElement};
use super::sheet::{Declaration, Rule, Sheets, inline_declarations, report_problem};
use super::style::{Decoration, Display, Family, LineStyle, Position, Style, Text, TextAlign};
use super::value::{Color, Parsed, Units, has_font_units};
use crate::assets::Assets;
use crate::dom::{Document, NodeId};
use crate::legacy;
use crate::watch::Watch;

/// Usual size of letters that all have one width, compared with that of others.
const MONO_SIZE: f32 = 13.0 / 16.0;
/// Largest letters in pixels, as in browsers.
const MAX_SIZE: f32 = 10_000.0;
/// Variables inside of others.
const MAX_DEPTH: usize = 32;
/// Most bytes that variables can make of a value.
const MAX_VALUE: usize = 1 << 16;
/// Most bytes that are read for a value. Variables without text can double at each level.
const MAX_WORK: usize = 1 << 20;

/// Styles for boxes that a rule adds: before, after and the sign of a list.
pub(crate) type Added = [Option<Rc<Style>>; 3];

/// Knows the fonts of texts.
pub(crate) trait Measure {
    /// Width of a zero and height of an `x` as fractions of the font size.
    fn zero_and_x(&self, text: &Text, assets: &mut Assets) -> [f32; 2];
}

pub(crate) struct Cascade<'a> {
    document: &'a Document,
    sheets: &'a Sheets,
    matcher: Matcher<'a>,
    viewport: [f32; 2],
    watch: &'a Watch,
    /// Font size of the element `html`, once it is known.
    root_size: Option<f32>,
    /// Styles by that of the parent and the rules that match, which rows of tables share.
    known: HashMap<(*const Style, Vec<u32>), Vec<Known>>,
    /// Number of styles at which [`Self::trim`] looks for unused ones.
    trim_at: usize,
    measure: Option<&'a dyn Measure>,
}

const LEAST_KNOWN: usize = 4096;

struct Known {
    /// Keeps the address in use.
    parent: Rc<Style>,
    style: Rc<Style>,
}

impl<'a> Cascade<'a> {
    pub fn new(
        document: &'a Document,
        sheets: &'a Sheets,
        viewport: [f32; 2],
        watch: &'a Watch,
    ) -> Self {
        Self {
            document,
            sheets,
            matcher: Matcher::new(document),
            viewport,
            watch,
            root_size: None,
            known: HashMap::new(),
            trim_at: LEAST_KNOWN,
            measure: None,
        }
    }

    /// Takes the units `ch` and `ex` from the fonts.
    pub fn measured(mut self, measure: &'a dyn Measure) -> Self {
        self.measure = Some(measure);
        self
    }

    /// Drops the styles that nobody uses any more, once there are many.
    pub fn trim(&mut self) {
        if self.known.len() < self.trim_at {
            return;
        }
        self.known.retain(|_, all| {
            all.retain(|own| Rc::strong_count(&own.parent) > 1 || Rc::strong_count(&own.style) > 1);
            !all.is_empty()
        });
        self.trim_at = (2 * self.known.len()).max(LEAST_KNOWN);
    }

    /// The styles of an element and of the boxes that rules add to it.
    pub fn styles(
        &mut self,
        id: NodeId,
        parent: &Rc<Style>,
        assets: &mut Assets,
        diagnostics: &mut Diagnostics,
    ) -> (Rc<Style>, Added) {
        let Some(element) = self.document.element(id).filter(|_| !self.watch.is_over()) else {
            return (parent.clone(), Added::default());
        };
        let (name, own_id) = (&element.name.local, element.attribute("id"));
        let sheets = self.sheets;
        let mut own = Vec::new();
        let mut added: [Vec<&Rule>; 3] = Default::default();
        for rule in sheets.candidates(name, own_id, &element.classes, self.document.quirks) {
            if self.matcher.matches(&rule.selector, id) {
                match rule.selector.pseudo_element() {
                    None => own.push(rule),
                    Some(PseudoElement::Before) => added[0].push(rule),
                    Some(PseudoElement::After) => added[1].push(rule),
                    Some(PseudoElement::Marker) => added[2].push(rule),
                }
            }
        }
        let mut attributes = legacy::declarations(self.document, id);
        let inline = element.attribute("style").map(inline_declarations);
        let inline = inline.unwrap_or_default();
        if let Some(language) = element.attribute("lang") {
            attributes.push(Declaration {
                name: "--foliarch-language".into(),
                value: language.to_owned(),
                important: false,
                is_checked: false,
            });
        }
        let is_root = self.document.root_element() == Some(id);
        if is_root {
            self.root_size = None;
        }
        let style = self.style(&own, &attributes, &inline, parent, assets, diagnostics);
        if is_root {
            self.root_size = Some(style.text.size);
        }
        let added = added.map(|rules| {
            let has_rules = !rules.is_empty();
            has_rules.then(|| self.style(&rules, &[], &[], &style, assets, diagnostics))
        });
        (style, added)
    }

    /// The style that rules, old attributes and the attribute `style` make.
    fn style(
        &mut self,
        rules: &[&Rule],
        attributes: &[Declaration],
        inline: &[Declaration],
        parent: &Rc<Style>,
        assets: &mut Assets,
        diagnostics: &mut Diagnostics,
    ) -> Rc<Style> {
        let can_share = attributes.is_empty() && inline.is_empty();
        let key = (
            Rc::as_ptr(parent),
            rules.iter().map(|rule| rule.strength.order).collect(),
        );
        if can_share && let Some(known) = self.known.get(&key) {
            let same = known.iter().find(|own| Rc::ptr_eq(&own.parent, parent));
            if let Some(own) = same {
                return own.style.clone();
            }
        }
        let mut rules = rules.to_vec();
        rules.sort_by_key(|rule| rule.strength);
        let of_author = rules.partition_point(|rule| !rule.strength.is_author);
        let (usual, author) = rules.split_at(of_author);
        let normal = |own: &&Declaration| !own.important;
        let important = |own: &&Declaration| own.important;
        let all = |rules: &[&'_ Rule]| -> Vec<Declaration> {
            let all = rules.iter().flat_map(|rule| rule.declarations.iter());
            all.cloned().collect()
        };
        let (usual, own) = (all(usual), all(author));
        // Important rules of an earlier layer win over those of a later one.
        let mut reversed = author.to_vec();
        reversed.sort_by_key(|rule| (std::cmp::Reverse(rule.strength.layer), rule.strength));
        let reversed = all(&reversed);
        let order: Vec<&Declaration> = usual
            .iter()
            .chain(attributes)
            .chain(own.iter().filter(normal))
            .chain(inline.iter().filter(normal))
            .chain(reversed.iter().filter(important))
            .chain(inline.iter().filter(important))
            .collect();
        let own = self.apply(&order, usual.len(), parent, Some(assets), diagnostics);
        let style = Rc::new(own);
        if can_share {
            self.known.entry(key).or_default().push(Known {
                parent: parent.clone(),
                style: style.clone(),
            });
        }
        style
    }

    /// Applies declarations in their order. The first ones are those of this engine.
    fn apply(
        &self,
        order: &[&Declaration],
        usual: usize,
        parent: &Style,
        mut assets: Option<&mut Assets>,
        diagnostics: &mut Diagnostics,
    ) -> Style {
        let mut style = Style::inside(parent);
        let variables: Vec<_> = order.iter().filter(|own| own.is_variable()).collect();
        if !variables.is_empty() {
            let mut raw = (*style.text.variables).clone();
            for own in variables {
                match &*own.name {
                    "--foliarch-language" => {
                        style.text.language = Some(Rc::from(own.value.as_str()));
                    }
                    _ if ["inherit", "unset", "revert", "revert-layer"]
                        .iter()
                        .any(|word| own.value.eq_ignore_ascii_case(word)) =>
                    {
                        match parent.text.variables.get(&own.name) {
                            Some(value) => raw.insert(own.name.clone(), value.clone()),
                            None => raw.remove(&own.name),
                        };
                    }
                    _ if own.value.eq_ignore_ascii_case("initial") => {
                        raw.remove(&own.name);
                    }
                    _ => {
                        raw.insert(own.name.clone(), own.value.clone());
                    }
                }
            }
            let names: Vec<_> = raw.keys().cloned().collect();
            let mut done = HashMap::new();
            for name in names {
                if self.watch.is_over() {
                    break;
                }
                let mut value = String::new();
                if substitute(&raw[&name], &raw, &mut value) {
                    done.insert(name, value);
                }
            }
            style.text.variables = Rc::new(done);
        }
        let root_size = self.root_size.unwrap_or(16.0);
        let mut units = Units::new(style.text.size, root_size, self.viewport);
        let mut last_font = None;
        for is_font in [true, false] {
            let mut is_measured = false;
            for (index, own) in order.iter().enumerate() {
                let name = match &*own.name {
                    // Its part for the font comes before the others.
                    "all" if is_font => "font",
                    name => name,
                };
                if own.is_variable() || property::is_font(name) != is_font {
                    continue;
                }
                let is_reset = last_font.is_some_and(|last| index < last);
                if is_reset && property::is_reset_by_font(name) {
                    continue;
                }
                let has_variables = own.has_variables();
                let mut value = String::new();
                let value = match has_variables {
                    false => &own.value,
                    // As if nobody had set it.
                    true if !substitute(&own.value, &style.text.variables, &mut value) => {
                        value.clear();
                        value.push_str("unset");
                        report_problem(diagnostics, Problem::Invalid, own, None);
                        &value
                    }
                    true => &value,
                };
                if !is_measured
                    && has_font_units(value)
                    && let (Some(measure), Some(assets)) = (self.measure, assets.as_deref_mut())
                {
                    // Those of the parent count for the font itself.
                    let text = if is_font { &parent.text } else { &style.text };
                    [units.zero, units.x] = measure.zero_and_x(text, assets);
                    is_measured = true;
                }
                if name != own.name && !property::is_keyword(value) {
                    continue;
                }
                let result = if property::goes_back(value) {
                    let size = (!is_font).then_some(style.text.size);
                    let from = self.reverted(&order[..usual], size, parent);
                    property::take(name, &mut style, &from)
                } else {
                    // What is wrong can show after a part has changed the style.
                    let before = (has_variables || !own.is_checked).then(|| style.clone());
                    let result = property::apply(name, value, &mut style, parent, &units);
                    if let (Err(_), Some(before)) = (&result, before) {
                        style = before;
                    }
                    result
                };
                match result {
                    Ok(()) if name == "font" => last_font = Some(index),
                    Err(problem) if !own.name.starts_with('-') => {
                        report_problem(diagnostics, problem, own, None);
                    }
                    _ => {}
                }
            }
            if is_font && !style.text.is_absolute_size {
                // Browsers show letters of one width smaller, unless a style sheet has its
                // own size.
                let is_mono = |own: &Style| matches!(own.text.families[..], [Family::Mono]);
                match (is_mono(&style), is_mono(parent)) {
                    (true, false) => style.text.size *= MONO_SIZE,
                    (false, true) => style.text.size /= MONO_SIZE,
                    _ => {}
                }
            }
            style.text.size = style.text.size.min(MAX_SIZE);
            units.em = style.text.size;
            units.rem = self.root_size.unwrap_or(style.text.size);
        }
        Self::finish(&mut style);
        style
    }

    /// The style that the declarations of this engine make alone, for `revert`. Its font can
    /// have a size that is known by then.
    fn reverted(&self, usual: &[&Declaration], size: Option<f32>, parent: &Style) -> Style {
        let size = size.map(|size| Declaration {
            name: "font-size".to_owned(),
            value: format!("{size}px"),
            important: false,
            is_checked: true,
        });
        let order: Vec<_> = usual.iter().copied().chain(&size).collect();
        self.apply(&order, 0, parent, None, &mut Diagnostics::default())
    }

    /// Values that follow from several properties.
    fn finish(style: &mut Style) {
        // Nothing scrolls on paper, so it stays where it is.
        if style.position == Position::Sticky {
            (style.position, style.inset) = (Position::Relative, [None; 4]);
        }
        if style.is_out_of_flow() || style.float.is_floated() {
            style.display = match style.display {
                Display::None | Display::Contents => style.display,
                other => other.as_block(),
            };
        }
        if matches!(style.display, Display::Table | Display::InlineTable) && style.text.moves_boxes
        {
            (style.text.align, style.text.moves_boxes) = (TextAlign::Start, false);
        }
        if style.is_out_of_flow() {
            style.float = taffy::Float::None;
        }
        // Lines through text go on in what is inside, but not in separate boxes.
        let is_apart = style.display != Display::Inline
            && (style.display.is_inline() || style.is_out_of_flow() || style.float.is_floated());
        if is_apart {
            style.text.decorations = Rc::new([]);
        }
        if !style.decoration_places.is_empty() {
            let color = style.decoration_color.unwrap_or(style.text.color);
            let own = style.decoration_places.iter().map(|place| Decoration {
                place: *place,
                style: style.decoration_style,
                color,
                width: style.decoration_width,
                offset: style.decoration_offset,
            });
            style.text.decorations = style.text.decorations.iter().copied().chain(own).collect();
        }
    }
}

/// The style of a box that belongs to a page and not to an element.
pub(crate) fn page_style(
    declarations: &[Declaration],
    parent: &Style,
    viewport: [f32; 2],
    diagnostics: &mut Diagnostics,
) -> Style {
    let document = Document {
        nodes: Vec::new(),
        quirks: false,
    };
    let sheets = Sheets::default();
    let watch = Watch::default();
    let mut cascade = Cascade::new(&document, &sheets, viewport, &watch);
    cascade.root_size = Some(parent.text.size);
    let order: Vec<_> = declarations.iter().collect();
    cascade.apply(&order, 0, parent, None, diagnostics)
}

/// Replaces `var()` by the values of variables. Fails if one is missing or refers to
/// itself.
fn substitute(value: &str, variables: &HashMap<String, String>, out: &mut String) -> bool {
    let mut left = MAX_WORK.max(value.len() + 1);
    substitute_in(value, variables, 0, &mut left, out)
}

/// Does so inside of others, while there are bytes left that can be read.
fn substitute_in(
    value: &str,
    variables: &HashMap<String, String>,
    depth: usize,
    left: &mut usize,
    out: &mut String,
) -> bool {
    match left.checked_sub(value.len() + 1) {
        Some(rest) if depth <= MAX_DEPTH => *left = rest,
        _ => return false,
    }
    if !value.to_ascii_lowercase().contains("var(") {
        out.push_str(value);
        return out.len() <= MAX_VALUE;
    }
    tokens(&mut Parser::new(value), variables, depth, left, out)
}

fn tokens(
    input: &mut Parser,
    variables: &HashMap<String, String>,
    depth: usize,
    left: &mut usize,
    out: &mut String,
) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    loop {
        let start = input.position();
        let token = match input.next_including_whitespace_and_comments() {
            Ok(token) => token.clone(),
            Err(_) => return true,
        };
        let end = match &token {
            Token::Function(name) if name.eq_ignore_ascii_case("var") => {
                let inner = input.parse_nested_block(|input| {
                    let name = input.expect_ident()?.to_string();
                    let fallback = input.try_parse(Parser::expect_comma).is_ok();
                    let start = input.position();
                    while input.next().is_ok() {}
                    let rest = input.slice_from(start).to_owned();
                    Parsed::Ok((name, fallback.then_some(rest)))
                });
                let Ok((name, fallback)) = inner else {
                    return false;
                };
                let before = out.len();
                let known = variables.get(&name);
                let is_done = known
                    .is_some_and(|value| substitute_in(value, variables, depth + 1, left, out))
                    || fallback.is_some_and(|value| {
                        out.truncate(before);
                        substitute_in(&value, variables, depth + 1, left, out)
                    });
                if !is_done || out.len() > MAX_VALUE {
                    return false;
                }
                continue;
            }
            Token::Function(_) | Token::ParenthesisBlock => ')',
            Token::SquareBracketBlock => ']',
            Token::CurlyBracketBlock => '}',
            Token::Comment(_) => {
                out.push(' ');
                continue;
            }
            _ => {
                out.push_str(input.slice_from(start));
                continue;
            }
        };
        out.push_str(input.slice_from(start));
        let inner = input
            .parse_nested_block(|input| Parsed::Ok(tokens(input, variables, depth + 1, left, out)));
        if !inner.unwrap_or(false) {
            return false;
        }
        out.push(end);
    }
}

impl Style {
    /// A colour of the style, which is that of the text if it has none.
    pub fn ink(&self, color: Option<Color>) -> Color {
        color.unwrap_or(self.text.color)
    }

    /// Whether a line is drawn with this style.
    pub fn draws(style: LineStyle) -> bool {
        !matches!(style, LineStyle::None | LineStyle::Hidden)
    }
}
