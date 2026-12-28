//! Lists of text documents and the numbers of headings.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use foliarch_core::Twips;
use foliarch_core::word::{
    Alignment, LabelSuffix, List, ListLevel, NumberFormat, ParagraphProps, RunProps,
};
use roxmltree::Node;

use crate::style::{Chain, Styles};
use crate::xml::{child, get, is, length, number, percent};

/// Levels that the model has.
pub(crate) const MAX_LEVELS: usize = 9;
/// Stands for the style of a list without one. Names have no line breaks.
const USUAL: &str = "\n";
/// Definition of the numbers of headings.
const HEADINGS: u32 = 1;

/// A level of a list style, with positions that count from the margin.
#[derive(Clone, Debug)]
pub(crate) struct Level<'d, 'x> {
    pub model: ListLevel,
    /// Start of the text, and of the first line from there.
    pub indents: [Twips; 2],
    /// Whether the indents of paragraphs add to them, as in old documents.
    pub adds_indents: bool,
    /// Tab stop after the label.
    pub tab: Option<Twips>,
    /// Reference to a picture in place of the label.
    pub picture: Option<Node<'d, 'x>>,
}

/// The levels of a style. `scale` is the size of text that sizes in percent
/// refer to.
pub(crate) fn levels<'d, 'x: 'd>(
    styles: &Styles<'d, 'x>,
    style: Node<'d, 'x>,
    size: Twips,
) -> Vec<Level<'d, 'x>> {
    let mut out: Vec<Level> = Vec::new();
    let all = style.children().filter(Node::is_element);
    let mut all: Vec<_> = all
        .filter_map(|n| Some((number::<usize>(n, "text:level")?, n)))
        .collect();
    all.sort_by_key(|(level, _)| *level);
    let find = |level: usize| all.iter().find(|(own, _)| *own == level).map(|(_, n)| *n);
    for level in 1..=MAX_LEVELS {
        let formats: Vec<_> = out.iter().map(|level| level.model.format).collect();
        out.push(match find(level) {
            Some(n) => read(styles, n, level, &formats, size),
            None => missing(),
        });
    }
    out
}

fn missing<'d, 'x>() -> Level<'d, 'x> {
    Level {
        model: ListLevel {
            start: 1,
            format: NumberFormat::None,
            text: String::new(),
            suffix: LabelSuffix::Nothing,
            alignment: Alignment::Start,
            decimal: false,
            restart: None,
            paragraph: ParagraphProps::default(),
            run: RunProps::default(),
            picture: None,
        },
        indents: [Twips::ZERO; 2],
        adds_indents: true,
        tab: None,
        picture: None,
    }
}

/// The bullets of a list without a style (`XMLTextListBlockContext`).
fn usual_levels<'d, 'x>() -> Vec<Level<'d, 'x>> {
    const STEP: i32 = 360;
    let level = |i: usize| {
        let mut out = missing();
        out.model.format = NumberFormat::Bullet;
        out.model.text = "\u{2022}".to_owned();
        out.model.suffix = LabelSuffix::Tab;
        out.adds_indents = false;
        out.indents = [Twips(STEP * (i as i32 + 2)), Twips(-STEP)];
        out
    };
    (0..MAX_LEVELS).map(level).collect()
}

pub(crate) fn read<'d, 'x: 'd>(
    styles: &Styles<'d, 'x>,
    n: Node<'d, 'x>,
    level: usize,
    above: &[NumberFormat],
    size: Twips,
) -> Level<'d, 'x> {
    let mut out = missing();
    let model = &mut out.model;
    model.start = number(n, "text:start-value").unwrap_or(1);
    if let Some(name) = get(n, "text:style-name") {
        let chain = styles.chain("text", Some(name)).without_default();
        model.run = styles.run_props_over(&chain, Some(size));
    }
    model
        .run
        .overlay(&styles.run_props_over(&Chain::of(vec![n]), Some(size)));
    let affix = |name| get(n, name).unwrap_or_default();
    if is(n, "text:list-level-style-bullet") {
        model.format = NumberFormat::Bullet;
        // LibreOffice leaves out the text around bullets, which old versions
        // wrote without showing it.
        model.text = affix("text:bullet-char").to_owned();
        if let Some(share) = get(n, "text:bullet-relative-size").and_then(percent) {
            let size = f64::from(size.0) * share;
            model.run.size = Some(Twips(size.clamp(1.0, 20_000.0) as i32));
        }
    } else if is(n, "text:list-level-style-image") {
        model.format = NumberFormat::Bullet;
        model.text = "\u{2022}".to_owned();
        out.picture = Some(n);
    } else {
        model.format = format(get(n, "style:num-format").unwrap_or_default());
        let count = number(n, "text:display-levels")
            .unwrap_or(1)
            .clamp(1, level);
        let first = level - count;
        let numbers = (first..level).filter(|i| match above.get(*i) {
            Some(format) => !matches!(format, NumberFormat::None | NumberFormat::Bullet),
            None => model.format != NumberFormat::None,
        });
        let numbers: Vec<_> = numbers.map(|i| format!("%{}", i + 1)).collect();
        model.text = match get(n, "loext:num-list-format") {
            // It writes `%1%` for the number of the first level.
            Some(own) if model.format != NumberFormat::None => {
                let is_shown = |i: usize| match above.get(i) {
                    Some(format) => *format != NumberFormat::None,
                    None => i + 1 == level,
                };
                list_format(own, is_shown)
            }
            _ => {
                let numbers = numbers.join(".");
                [
                    affix("style:num-prefix"),
                    &numbers,
                    affix("style:num-suffix"),
                ]
                .concat()
            }
        };
    }

    let Some(own) = child(n, "style:list-level-properties") else {
        return out;
    };
    let side = |n: Node, name: &str| get(n, name).and_then(length).unwrap_or_default();
    out.model.alignment = match get(own, "fo:text-align") {
        Some("center") => Alignment::Center,
        Some("end" | "right") => Alignment::End,
        _ => Alignment::Start,
    };
    if get(own, "text:list-level-position-and-space-mode") == Some("label-alignment") {
        out.adds_indents = false;
        out.model.suffix = LabelSuffix::Tab;
        if let Some(n) = child(own, "style:list-level-label-alignment") {
            out.model.suffix = match get(n, "text:label-followed-by") {
                Some("space") => LabelSuffix::Space,
                Some("nothing") => LabelSuffix::Nothing,
                _ => LabelSuffix::Tab,
            };
            out.indents = [side(n, "fo:margin-left"), side(n, "fo:text-indent")];
            out.tab = get(n, "text:list-tab-stop-position").and_then(length);
        }
    } else {
        // The label has a room of its own, in which it is aligned.
        let (before, width) = (
            side(own, "text:space-before"),
            side(own, "text:min-label-width"),
        );
        out.indents = [before + width, -width];
        let distance = side(own, "text:min-label-distance");
        out.model.suffix = match (width.0 > 0, distance.0 > 0) {
            (false, false) => LabelSuffix::Nothing,
            _ => LabelSuffix::Gap(distance),
        };
        if out.model.alignment != Alignment::Start {
            // Lines that end or are centred there start further to the right.
            let share = if out.model.alignment == Alignment::End {
                1
            } else {
                2
            };
            out.indents[1] = Twips(-width.0 + width.0 / share);
            out.model.suffix = LabelSuffix::Nothing;
        }
    }
    out
}

/// `%1%.%2%` with one sign for each number. A level that shows no number takes
/// the text up to the next one with it (`SwNumRule::MakeNumString`).
fn list_format(own: &str, is_shown: impl Fn(usize) -> bool) -> String {
    let mut out = String::new();
    let mut rest = own;
    while let Some(at) = rest.find('%') {
        let (before, own) = rest.split_at(at);
        out += before;
        let digits = own[1..].find('%').map(|end| &own[1..=end]);
        let level = digits.and_then(|digits| digits.parse::<usize>().ok());
        match digits.zip(level.filter(|level| *level > 0)) {
            Some((digits, level)) if is_shown(level - 1) => {
                out.push('%');
                out += digits;
                rest = &own[digits.len() + 2..];
            }
            Some((digits, _)) => {
                let after = &own[digits.len() + 2..];
                rest = after.find('%').map_or(after, |next| &after[next..]);
            }
            None => {
                out.push('%');
                rest = &own[1..];
            }
        }
    }
    out + rest
}

/// The format of numbers that `style:num-format` names by its first ones.
pub(crate) fn format(value: &str) -> NumberFormat {
    let first = value.split(',').next().unwrap_or_default().trim();
    match first {
        "" => NumberFormat::None,
        "1" => NumberFormat::Decimal,
        "a" => NumberFormat::LowerLetter,
        "A" => NumberFormat::UpperLetter,
        "i" => NumberFormat::LowerRoman,
        "I" => NumberFormat::UpperRoman,
        "01" => NumberFormat::DecimalZero,
        "001" => NumberFormat::DecimalZeros(3),
        "0001" => NumberFormat::DecimalZeros(4),
        "00001" => NumberFormat::DecimalZeros(5),
        "1st" => NumberFormat::Ordinal,
        "One" => NumberFormat::CardinalText,
        "First" => NumberFormat::OrdinalText,
        "１" => NumberFormat::DecimalFullWidth,
        "①" => NumberFormat::DecimalInCircle,
        "一" => NumberFormat::ChineseCounting,
        "壹" => NumberFormat::ChineseLegal,
        "壱" => NumberFormat::JapaneseLegal,
        "ア" => NumberFormat::Aiueo,
        "ｱ" => NumberFormat::AiueoHalfWidth,
        "イ" => NumberFormat::Iroha,
        "ｲ" => NumberFormat::IrohaHalfWidth,
        "甲" => NumberFormat::Stem,
        "子" => NumberFormat::Branch,
        "일" => NumberFormat::KoreanDigit,
        "하나" => NumberFormat::KoreanLegal,
        "가" => NumberFormat::KoreanSyllable,
        "ㄱ" => NumberFormat::KoreanConsonant,
        "أ" => NumberFormat::ArabicLetter,
        "א" => NumberFormat::HebrewNumeral,
        "ก" => NumberFormat::ThaiLetter,
        "๑" => NumberFormat::ThaiDigit,
        "१" => NumberFormat::HindiDigit,
        "а" => NumberFormat::LowerRussian,
        "А" => NumberFormat::UpperRussian,
        "*" => NumberFormat::Chicago,
        _ => NumberFormat::Decimal,
    }
}

/// A list that the reader is in.
#[derive(Clone, Debug)]
pub(crate) struct Place<'d> {
    /// Definition whose numbers it counts.
    list: u32,
    style: Option<&'d str>,
    pub level: usize,
    /// Number that the next item gets.
    pub start: Option<u32>,
    /// Whether the next paragraph has a label.
    pub is_item: bool,
}

/// What the levels of a list depend on: whether it is in a margin, as the text and the margins can
/// have different styles of the same name, the name, and the size of the text around.
type StyleKey<'d> = (bool, &'d str, Twips);

/// All lists of a document.
#[derive(Default)]
pub(crate) struct Lists<'d, 'x> {
    /// Lists for the model.
    pub model: HashMap<u32, List>,
    /// Instances by definition and style, where the last number counts.
    instances: HashMap<(u32, StyleKey<'d>), u32>,
    levels: HashMap<StyleKey<'d>, Vec<Level<'d, 'x>>>,
    /// Definitions by the identifiers of lists, and whether those are in margins.
    named: HashMap<(bool, &'d str), u32>,
    /// The last list outside of others, with its style, in the body and in margins.
    last: [Option<(u32, Option<&'d str>)>; 2],
    count: u32,
}

impl<'d, 'x: 'd> Lists<'d, 'x> {
    pub fn new() -> Self {
        Self {
            count: HEADINGS,
            ..Default::default()
        }
    }

    /// Enters `text:list`, which may be inside of another one.
    pub fn enter(
        &mut self,
        styles: &Styles<'d, 'x>,
        in_margin: bool,
        n: Node<'d, 'x>,
        outer: Option<&Place<'d>>,
    ) -> Place<'d> {
        let style = get(n, "text:style-name").filter(|name| !name.is_empty());
        if let Some(outer) = outer {
            return Place {
                list: outer.list,
                style: style.or(outer.style),
                level: (outer.level + 1).min(MAX_LEVELS - 1),
                start: None,
                is_item: false,
            };
        }
        let id = n.attributes().find(|a| a.name() == "id");
        // Paragraphs with a number of their own name the list that they are in.
        let own = get(n, "text:list-id");
        let continued = get(n, "text:continue-list").or(own);
        let continued = continued.and_then(|id| self.named.get(&(in_margin, id)).copied());
        let id = id.map(|id| id.value()).or(own);
        let continues = get(n, "text:continue-numbering") == Some("true");
        let last = self.last[usize::from(in_margin)].filter(|(_, own)| continues && *own == style);
        // A list can have the style of the headings and then counts with them.
        let outline = styles.outline.and_then(|n| get(n, "style:name"));
        let headings = style.is_some() && style == outline;
        let list = continued.or(last.map(|(list, _)| list));
        let list = headings.then_some(HEADINGS).or(list);
        let list = list.unwrap_or_else(|| {
            self.count += 1;
            self.count
        });
        self.named.extend(id.map(|id| ((in_margin, id), list)));
        self.last[usize::from(in_margin)] = Some((list, style));
        Place {
            list,
            style,
            level: 0,
            start: None,
            is_item: false,
        }
    }

    /// The style that a paragraph in a list follows.
    pub fn style(
        place: &Place<'d>,
        common: Option<&'d str>,
        own: Option<&'d str>,
    ) -> Option<&'d str> {
        let named = |name: &&str| !name.is_empty();
        let own = own.filter(named).or(place.style);
        own.or(common.filter(named)).or(Some(USUAL))
    }

    pub fn levels(
        &mut self,
        styles: &Styles<'d, 'x>,
        in_margin: bool,
        name: &'d str,
        size: Twips,
    ) -> Option<&mut Vec<Level<'d, 'x>>> {
        Some(match self.levels.entry((in_margin, name, size)) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(free) => {
                let style = styles.lists.get(name);
                let own = style.map(|style| levels(styles, *style, size));
                free.insert(own.or_else(|| (name == USUAL).then(usual_levels))?)
            }
        })
    }

    /// The list in the model for an item, whose number can start again.
    pub fn instance(
        &mut self,
        place: &Place<'d>,
        style: StyleKey<'d>,
        levels: &[Level<'d, 'x>],
    ) -> u32 {
        self.of(place.list, style, levels, place.level, place.start)
    }

    fn of(
        &mut self,
        list: u32,
        style: StyleKey<'d>,
        levels: &[Level<'d, 'x>],
        level: usize,
        start: Option<u32>,
    ) -> u32 {
        let known = self.instances.get(&(list, style)).copied();
        if let (Some(known), None) = (known, start) {
            return known;
        }
        let id = self.model.len() as u32 + 1;
        let mut models: Vec<_> = levels.iter().map(|level| level.model.clone()).collect();
        let mut restarts = Vec::new();
        if let Some(start) = start
            && let Some(own) = models.get_mut(level)
        {
            own.start = start;
            restarts.push(level as u8);
        }
        self.model.insert(
            id,
            List {
                abstract_id: list,
                levels: models,
                restarts,
            },
        );
        self.instances.insert((list, style), id);
        id
    }

    /// The list of headings with the format of a level, where levels without a
    /// label are in no list.
    pub fn heading(
        &mut self,
        styles: &Styles<'d, 'x>,
        size: Twips,
        level: usize,
        start: Option<u32>,
    ) -> Option<(Option<u32>, Level<'d, 'x>)> {
        // No list style has an empty name.
        let key = (false, "", size);
        let levels = match self.levels.entry(key) {
            Entry::Occupied(known) => known.get().clone(),
            Entry::Vacant(free) => free.insert(levels(styles, styles.outline?, size)).clone(),
        };
        let own = levels.get(level)?.clone();
        let has_label = !own.model.text.is_empty();
        let list = has_label.then(|| self.of(HEADINGS, key, &levels, level, start));
        Some((list, own))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_of_levels_have_one_sign() {
        let all = |own| list_format(own, |_| true);
        assert_eq!(all("(%1%.%2%)"), "(%1.%2)");
        assert_eq!(all("100% %10%"), "100% %10");
        assert_eq!(all("%"), "%");
        assert_eq!(list_format("%1%.%2%.%3%", |i| i != 1), "%1.%3");
    }
}
