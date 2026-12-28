//! Text in shapes, where lists and indents work as in drawings.

use foliarch_core::Twips;
use foliarch_core::slide;
use foliarch_core::word::{
    Alignment, Color, EdgeTab, Inline, NumberFormat, Paragraph, ParagraphProps, ParagraphSpace,
    Rgb, Run, RunProps, TabAlign, TabStop, TabStops,
};
use foliarch_core::{DiagnosticKind, Diagnostics};
use roxmltree::Node;

use crate::graphic::GRAPHIC;
use crate::list::{self, Level};
use crate::paragraph::{PARAGRAPH, properties, turned};
use crate::style::{Chain, Styles};
use crate::text::{Facts, runs};
use crate::xml::{child, get, is, local, number};

/// Levels of lists in drawings.
const MAX_LEVELS: usize = 10;
/// How much the middles of lines with letters of two sizes differ, as a share
/// of the difference between the sizes.
const MIDDLE: f32 = 0.33;
/// Colour of addresses on slides, whatever their style.
const LINK: Rgb = Rgb(0, 0, 0x80);

/// A paragraph with its place in a list.
struct Item<'d, 'x> {
    n: Node<'d, 'x>,
    member: Option<Member<'d>>,
}

#[derive(Clone, Copy)]
struct Member<'d> {
    style: Option<&'d str>,
    level: usize,
    has_label: bool,
    /// Number of the item, if it starts to count again.
    start: Option<u32>,
}

/// Reads the text of a shape.
pub(crate) struct ShapeText<'s, 'd, 'x> {
    pub styles: &'s Styles<'d, 'x>,
    /// Styles of the shape, the nearest first.
    pub chain: &'s Chain<'d, 'x>,
    /// Paragraph style that the shape names.
    pub text_style: Option<&'d str>,
    /// Whether that style is only for paragraphs that name none.
    pub is_text_style_usual: bool,
    /// Formatting where the styles say nothing.
    pub base: RunProps,
    /// Distance between the usual tab stops.
    pub default_tab: Option<Twips>,
    /// Whether the space below a paragraph and that above the next one add up.
    /// Otherwise the larger one counts.
    pub adds_spacing: bool,
    /// What is behind the text, which decides about its automatic colour.
    pub back: Option<Rgb>,
    pub facts: &'s Facts<'s>,
}

/// Colour of text without one (`ImpEditEngine::GetAutoColor`).
fn automatic(back: Option<Rgb>) -> Rgb {
    const WHITE: Rgb = Rgb(255, 255, 255);
    /// Interior of shapes in LibreOffice, on which text stays black.
    const USUAL: Rgb = Rgb(0x72, 0x9F, 0xCF);
    let Rgb(r, g, b) = back.unwrap_or(WHITE);
    let part = |own: u8| {
        let own = f64::from(own) / 255.0;
        match own <= 0.03928 {
            true => own / 12.92,
            false => ((own + 0.055) / 1.055).powf(2.4),
        }
    };
    let light = 255.0 * (part(r) * 0.2126 + part(g) * 0.7152 + part(b) * 0.0722);
    match light < 88.0 && back != Some(USUAL) {
        true => WHITE,
        false => Rgb(0, 0, 0),
    }
}

impl<'d, 'x: 'd> ShapeText<'_, 'd, 'x> {
    pub fn read(&self, n: Node<'d, 'x>, diagnostics: &mut Diagnostics) -> Vec<Paragraph> {
        let mut items = Vec::new();
        collect(n, None, &mut items);
        let mut counts = Counts::default();
        let mut out = Vec::new();
        // No space is above the first paragraph.
        let mut below = None;
        for item in items {
            let mut own = self.paragraph(&item, &mut counts, diagnostics);
            let fixed = |space| match space {
                Some(ParagraphSpace::Fixed(space)) => space,
                _ => Twips::ZERO,
            };
            let above = match below {
                None => Twips::ZERO,
                Some(below) => (fixed(own.props.space_before) - below).max(Twips::ZERO),
            };
            if below.is_none() || !self.adds_spacing {
                own.props.space_before = Some(ParagraphSpace::Fixed(above));
            }
            below = Some(fixed(own.props.space_after));
            out.push(own);
        }
        out
    }

    /// The styles for text on a deeper level of an outline, which has one for
    /// each level.
    fn at_level(&self, level: usize) -> Option<Vec<Node<'d, 'x>>> {
        const FIRST: &str = "-outline1";
        let all = &self.chain.styles;
        let name = |n: &Node<'d, 'x>| get(*n, "style:name").unwrap_or_default();
        let place = all.iter().position(|n| name(n).ends_with(FIRST));
        let place = place.filter(|_| level > 0)?;
        let first = name(&all[place]);
        let own = format!("{}{}", &first[..first.len() - 1], (level + 1).min(9));
        let own = get(self.styles.named("presentation", &own)?, "style:name")?;
        let mut out = all[..place].to_vec();
        out.extend(self.styles.chain("presentation", Some(own)).styles);
        // Those that all shapes share follow.
        let is_default = |n: &&Node| is(**n, "style:default-style");
        out.extend(all[place..].iter().filter(is_default));
        Some(out)
    }

    fn paragraph(
        &self,
        item: &Item<'d, 'x>,
        counts: &mut Counts,
        diagnostics: &mut Diagnostics,
    ) -> Paragraph {
        let styles = self.styles;
        let own = |name| styles.chain("paragraph", name).without_default().styles;
        let mut all = own(get(item.n, "text:style-name"));
        let has_own = self.is_text_style_usual && !all.is_empty();
        match self.at_level(item.member.map_or(0, |member| member.level)) {
            Some(level) => all.extend(level),
            None => {
                all.extend(own(self.text_style.filter(|_| !has_own)));
                all.extend(self.chain.styles.iter().copied());
            }
        }
        let chain = Chain::of(all);
        let mut mark = self.base.clone();
        mark.overlay(&styles.run_props_over(&chain, mark.size));
        let size = mark.size.unwrap_or_default();
        // The formatting of letters that are not there makes an empty line as
        // high as them.
        let mut inside = item.n.descendants().skip(1);
        if inside.all(|n| is(n, "text:span"))
            && let Some(last) = item.n.descendants().skip(1).last()
        {
            let own = styles.chain("text", get(last, "text:style-name"));
            mark.overlay(&styles.run_props_over(&own.without_default(), mark.size));
        }
        let read = properties(&chain, size);
        let mut props = ParagraphProps {
            alignment: read.alignment,
            rtl: chain.styles.iter().copied().find_map(right_to_left),
            indent_start: read.indent_start,
            indent_end: read.indent_end,
            first_line: read.first_line,
            space_before: read.space_before,
            space_after: read.space_after,
            line_height: read.line_height,
            fixed_lines: Some(read.fixed_lines == Some(true)),
            tabs: read.tabs,
            default_tab: read.default_tab.or(self.default_tab),
            hang_punctuation: read.hang_punctuation,
            space_letters: read.space_letters,
            space_digits: read.space_digits,
            ..Default::default()
        };
        if props.rtl == Some(true) {
            props.alignment = turned(&chain, styles).or(props.alignment);
        }
        let automatic = Color::Rgb(automatic(self.back));
        let mut runs = runs(item.n, styles, &mark, self.facts, diagnostics);
        for run in &mut runs {
            let own = run.props.color.filter(|color| *color != Color::Auto);
            run.props.color = Some(match &run.link {
                Some(_) if self.facts.slide.is_some() => Color::Rgb(LINK),
                _ => own.unwrap_or(automatic),
            });
        }
        if item.member.is_none() {
            counts.end(0);
        }
        let mut own_label = None;
        if let Some(member) = item.member
            && let Some((level, n)) = self.level(member, size)
        {
            let is_off = chain.get(PARAGRAPH, "text:enable-numbering") == Some("false");
            let label = counts.next(&level, n, member, member.has_label && !is_off);
            let label = label.filter(|label| !label.is_empty());
            if level.picture.is_some() && label.is_some() {
                let message = "a list has a usual sign instead of a picture";
                let kind = DiagnosticKind::Approximated;
                diagnostics.report(kind, "odf.picture-bullet", message);
            }
            let first = runs.first().map_or(&mark, |run| &run.props);
            let label = label.map(|label| label_run(label, &level, first, automatic));
            own_label = label.as_ref().map(|_| member.level as u8);
            place(&mut props, label, &level, &mut runs);
        }
        Paragraph {
            props: props.into(),
            mark: mark.into(),
            label: own_label,
            runs,
            ..Default::default()
        }
    }

    /// The format of a level in the style that a list names, or else in that of
    /// the shape.
    fn level(&self, member: Member<'d>, size: Twips) -> Option<(Level<'d, 'x>, Node<'d, 'x>)> {
        let named = member.style.and_then(|name| self.styles.lists.get(name));
        let style = named.copied().or_else(|| {
            let mut own = self.chain.properties(GRAPHIC);
            own.find_map(|n| child(n, "text:list-style"))
        })?;
        let mut all = style.children().filter(Node::is_element);
        let n = all.find(|n| number(*n, "text:level") == Some(member.level + 1))?;
        Some((list::read(self.styles, n, member.level + 1, &[], size), n))
    }
}

/// The direction that a style gives to paragraphs. A shape that says `lr-tb`
/// only says that its lines are horizontal.
fn right_to_left(n: Node) -> Option<bool> {
    let own = child(n, PARAGRAPH).and_then(|n| get(n, "style:writing-mode"))?;
    let is_shape = local(n, "style") == "style" && get(n, "style:family") != Some("paragraph");
    match own {
        "rl-tb" | "rl" => Some(true),
        "page" => None,
        _ => (!is_shape).then_some(false),
    }
}

/// Finds the paragraphs among the children of an element, also those in lists.
fn collect<'d, 'x: 'd>(
    n: Node<'d, 'x>,
    mut member: Option<Member<'d>>,
    out: &mut Vec<Item<'d, 'x>>,
) {
    for n in n.children() {
        match local(n, "text") {
            "p" | "h" => {
                out.push(Item { n, member });
                // Only the first paragraph of an item has a label.
                if let Some(member) = &mut member {
                    member.has_label = false;
                    member.start = None;
                }
            }
            "section" => collect(n, member, out),
            "list" => {
                let style = get(n, "text:style-name").filter(|name| !name.is_empty());
                let outer = member.map(|member| (member.style, member.level + 1));
                let (usual, level) = outer.unwrap_or_default();
                let inner = Member {
                    style: style.or(usual),
                    level: level.min(MAX_LEVELS - 1),
                    has_label: false,
                    start: None,
                };
                for n in n.children() {
                    let is_item = is(n, "text:list-item");
                    if is_item || is(n, "text:list-header") {
                        let start = number(n, "text:start-value").filter(|_| is_item);
                        let own = Member {
                            has_label: is_item,
                            start,
                            ..inner
                        };
                        collect(n, Some(own), out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Number of the last item on each level, with what its label looks like.
#[derive(Default)]
struct Counts([Option<(String, u32)>; MAX_LEVELS]);

impl Counts {
    /// Ends the lists that a paragraph on this level interrupts.
    fn end(&mut self, from: usize) {
        self.0[from..].fill(None);
    }

    /// The label of an item. Labels show the number of their own level only.
    fn next(&mut self, level: &Level, n: Node, member: Member, has_label: bool) -> Option<String> {
        self.end((member.level + 1).min(MAX_LEVELS));
        if !has_label {
            return None;
        }
        let model = &level.model;
        let own = &mut self.0[member.level];
        if model.format == NumberFormat::Bullet {
            *own = None;
            return Some(model.text.clone());
        }
        let affix = |name| get(n, name).unwrap_or_default();
        let (before, after) = (affix("style:num-prefix"), affix("style:num-suffix"));
        if model.format == NumberFormat::None {
            return Some(format!("{before}{after}"));
        }
        let look = format!("{:?} {before} {after}", model.format);
        let number = match (&*own, member.start) {
            (_, Some(start)) => start,
            (Some((last, number)), None) if *last == look => number.saturating_add(1),
            _ => model.start,
        };
        *own = Some((look, number));
        Some(format!("{before}{}{after}", model.format.format(number)))
    }
}

/// The label of an item whose text looks like `mark` at its start. Labels do
/// not take the colour of the text.
fn label_run(label: String, level: &Level, mark: &RunProps, automatic: Color) -> Run {
    let mut props = slide::label_props(mark);
    let mut own = level.model.run.clone();
    let color = own.color.filter(|color| *color != Color::Auto);
    own.color = Some(color.unwrap_or(automatic));
    props.overlay(&own);
    if level.model.format == NumberFormat::Bullet
        && let (Some(text), Some(sign)) = (mark.size, props.size)
    {
        // Signs are in the middle of the line, numbers stand on it.
        let shift = (text.0 - sign.0) as f32 * MIDDLE;
        props.raise = Some(Twips(shift.round() as i32));
    }
    Run {
        props: props.into(),
        content: vec![Inline::Text(label)],
        ..Default::default()
    }
}

/// Moves a paragraph to where its list has it, and puts its label in front of
/// it (`Outliner::ImpCalcBulletArea`).
fn place(props: &mut ParagraphProps, label: Option<Run>, level: &Level, runs: &mut Vec<Run>) {
    let [start, back] = level.indents;
    let first = props.first_line.unwrap_or_default();
    let left = props.indent_start.unwrap_or_default() + start;
    props.indent_start = Some(left);
    // Tab stops count from the text of the list.
    let mut tabs = TabStops::default();
    for stop in props.tabs.active() {
        tabs.set(TabStop {
            position: stop.position + start,
            ..*stop
        });
    }
    props.tabs = tabs;
    let Some(mut label) = label else {
        return;
    };
    props.first_line = Some(first + back);
    if back < Twips::ZERO {
        label.content.push(match first {
            Twips::ZERO => Inline::EdgeTab(EdgeTab {
                align: Alignment::Start,
                indented: true,
                gap: None,
                leader: None,
            }),
            _ => {
                props.tabs.set(TabStop {
                    position: left + first,
                    align: TabAlign::Start,
                    leader: None,
                });
                Inline::Tab
            }
        });
    }
    runs.insert(0, label);
}
