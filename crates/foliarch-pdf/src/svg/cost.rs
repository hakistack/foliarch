//! How much work an SVG image takes, before anything is done for it.
//!
//! Patterns, masks, clip paths and markers can use each other, so that a small file asks
//! for more shapes than a computer can draw. `usvg` limits only what `use` repeats.

use std::collections::HashMap;

use usvg::roxmltree::{Document, Node, NodeId, ParsingOptions};

/// More than this takes seconds. Large maps and plans have less than a tenth of it.
pub(super) const MAX_COST: u64 = 2_000_000;

/// How deep uses can be inside of others.
const MAX_NESTING: usize = 32;

/// Bytes of an attribute that take about as long as an element.
const BYTES: usize = 64;

/// Elements that take about as long as a letter, which becomes a shape with many points.
const LETTER: u64 = 40;

/// Rules of style sheets times elements. `usvg` tries each rule for each element.
const MAX_TRIALS: usize = 20_000_000;

/// Whether an image has a width or height of its own, or nothing else to take them from.
pub(super) fn is_sized(data: &[u8]) -> bool {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let text = std::str::from_utf8(data).unwrap_or_default();
    let Ok(xml) = Document::parse_with_options(text, options) else {
        return true;
    };
    let get = |name: &str| xml.root_element().attribute(name);
    let is_length = |own: &str| !matches!(own.trim(), "" | "auto") && !own.trim().ends_with('%');
    get("viewBox").is_none()
        || ["width", "height"]
            .into_iter()
            .filter_map(get)
            .any(is_length)
}

/// Estimates the number of elements to draw, with those that are used again. It is more
/// than [`MAX_COST`] if that is not worth finding out.
pub(super) fn cost(text: &str) -> Result<u64, String> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let xml = Document::parse_with_options(text, options).map_err(|error| error.to_string())?;
    let elements = xml.descendants().filter(Node::is_element);
    let ids = elements
        .clone()
        .filter_map(|own| Some((own.attribute("id")?, own)));
    let styles = elements.filter(|own| own.tag_name().name() == "style");
    let styles: Vec<_> = styles.filter_map(|own| own.text()).collect();
    let selectors = |sheet: &&str| -> usize {
        let rules = sheet.split('}').filter_map(|rule| rule.rsplit_once('{'));
        rules.map(|(own, _)| own.split(',').count()).sum()
    };
    let count = xml.descendants().filter(Node::is_element).count();
    if count.saturating_mul(styles.iter().map(selectors).sum()) > MAX_TRIALS {
        return Ok(MAX_COST + 1);
    }
    let mut targets = Vec::new();
    let mut rules: HashMap<&str, Vec<usize>> = HashMap::new();
    for (names, own) in styles.into_iter().flat_map(self::rules) {
        for name in names {
            rules.entry(name).or_default().push(targets.len());
        }
        targets.push(own);
    }
    let mut estimate = Estimate {
        ids: ids.collect(),
        rules,
        targets,
        known: HashMap::new(),
        looked_at: 0,
    };
    Ok(estimate.of(xml.root(), 0))
}

/// Names in the selector of a style sheet's rule, and what the rule refers to.
type Rule<'a> = (Vec<&'a str>, Vec<&'a str>);

struct Estimate<'a, 'i> {
    ids: HashMap<&'a str, Node<'a, 'i>>,
    /// Rules by the names in their selectors.
    rules: HashMap<&'a str, Vec<usize>>,
    /// What each rule refers to.
    targets: Vec<Vec<&'a str>>,
    known: HashMap<NodeId, u64>,
    looked_at: u64,
}

impl<'a, 'i: 'a> Estimate<'a, 'i> {
    /// Cost of drawing an element with its content once.
    fn of(&mut self, node: Node<'a, 'i>, nesting: usize) -> u64 {
        if let Some(known) = self.known.get(&node.id()) {
            return *known;
        }
        if nesting > MAX_NESTING {
            return MAX_COST + 1;
        }
        // One that uses itself is not drawn.
        self.known.insert(node.id(), 0);
        let mut total: u64 = 0;
        for own in node.descendants() {
            self.looked_at += 1;
            if self.looked_at.max(total) > MAX_COST {
                total = MAX_COST + 1;
                break;
            }
            let own = self.of_one(own, nesting);
            total = total.saturating_add(own);
        }
        self.known.insert(node.id(), total);
        total
    }

    /// The same without its content.
    fn of_one(&mut self, own: Node<'a, 'i>, nesting: usize) -> u64 {
        if own.is_text() {
            let letters = own.text().map_or(0, str::len) as u64;
            let is_shown = own
                .ancestors()
                .any(|above| above.tag_name().name() == "text");
            return if is_shown { letters * LETTER } else { 0 };
        }
        if !own.is_element() {
            return 0;
        }
        let mut total = 1;
        for attribute in own.attributes() {
            let value = attribute.value();
            total += (value.len() / BYTES) as u64;
            if attribute.name() == "href"
                && let Some(target) = value.trim().strip_prefix('#')
            {
                total = total.saturating_add(self.of_id(target, nesting));
            }
            for target in urls(value) {
                let used = self.of_id(target, nesting);
                let times = self.times(own, attribute.name());
                total = total.saturating_add(used.saturating_mul(times));
            }
        }
        if self.rules.is_empty() {
            return total;
        }
        let classes = own.attribute("class").unwrap_or_default();
        let names = ["*", own.tag_name().name()].into_iter();
        let names = names.chain(classes.split_ascii_whitespace());
        let names = names.chain(own.attribute("id"));
        let rules = names.filter_map(|name| self.rules.get(name));
        let mut rules: Vec<usize> = rules.flatten().copied().collect();
        rules.sort_unstable();
        rules.dedup();
        for index in rules {
            self.looked_at += 1;
            if self.looked_at > MAX_COST {
                return MAX_COST + 1;
            }
            for target in self.targets[index].clone() {
                let used = self.of_id(target, nesting);
                let times = self.times(own, "style");
                total = total.saturating_add(used.saturating_mul(times));
            }
        }
        total
    }

    fn of_id(&mut self, id: &str, nesting: usize) -> u64 {
        match self.ids.get(id) {
            Some(target) => self.of(*target, nesting + 1),
            None => 0,
        }
    }

    /// How often an element and its content use what one of its attributes refers to.
    fn times(&mut self, own: Node, attribute: &str) -> u64 {
        if matches!(attribute, "mask" | "clip-path" | "filter") {
            return 1;
        }
        let mut times = 0;
        for inner in own.descendants().filter(Node::is_element) {
            self.looked_at += 1;
            times += 1;
            if attribute.starts_with("marker") || attribute == "style" {
                // At every point, which takes at least four letters.
                let points = inner.attribute("d").or(inner.attribute("points"));
                times += points.map_or(0, |points| points.len() / 4) as u64;
            }
            if self.looked_at > MAX_COST {
                break;
            }
        }
        times
    }
}

/// What a value refers to with `url(#...)`.
fn urls(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|rest| {
        let (target, _) = rest.split_once(')')?;
        let target = target.trim().trim_matches(['"', '\'']);
        target.strip_prefix('#')
    })
}

/// The rules of a style sheet that refer to something.
fn rules(sheet: &str) -> impl Iterator<Item = Rule<'_>> {
    sheet.split('}').filter_map(|rule| {
        let (selector, body) = rule.rsplit_once('{')?;
        let is_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '*');
        let names = selector
            .split(|c| !is_name(c))
            .filter(|name| !name.is_empty());
        let targets: Vec<_> = urls(body).collect();
        (!targets.is_empty()).then(|| (names.collect(), targets))
    })
}
