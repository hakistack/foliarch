//! Formatting of paragraphs and characters in text documents.

use foliarch_core::Twips;
use foliarch_core::word::{
    Alignment, Border, BorderStyle, BreakKind, LineAlign, LineHeight, LineSpacing, ParagraphProps,
    ParagraphSpace, Rgb, RunProps, TabAlign, TabStop, TabStops, VerticalAlign,
};
use roxmltree::Node;

use crate::style::{Chain, Styles, border};
use crate::xml::{child, children, color, get, is, length, number, percent};

pub(crate) const PARAGRAPH: &str = "style:paragraph-properties";
const TEXT: &str = "style:text-properties";
/// Size of raised and lowered text for which the document gives none.
const SCRIPT_SIZE: f64 = 0.58;

/// Final formatting of paragraphs with a style.
#[derive(Clone, Debug, Default)]
pub(crate) struct ParagraphLook<'d> {
    /// Everything that the styles say, with the common style by name.
    pub props: ParagraphProps,
    /// Character formatting beyond that of the common style.
    pub own: RunProps,
    /// All character formatting.
    pub run: RunProps,
    pub break_before: Option<BreakKind>,
    pub break_after: Option<BreakKind>,
    /// Master page that starts with the paragraph.
    pub master: Option<&'d str>,
    pub page_number: Option<u32>,
    /// List style of the common style, and the one of the automatic style.
    pub common_list: Option<&'d str>,
    pub own_list: Option<&'d str>,
    /// Level of headings with the common style, counted from one.
    pub outline_level: Option<u8>,
    /// Whether the indents of the paragraph win over those of a list that its
    /// text is in: the start indent and that of the first line. The outer value
    /// is for a list that the paragraph itself sets, the inner one for that of
    /// its style.
    pub beats_list: [[bool; 2]; 2],
    /// Edges between the margins and the text, which borders take.
    pub edges: [Twips; 2],
    /// Lines and characters of large initials, and the space after them.
    pub drop_cap: Option<(u32, usize, Twips)>,
}

/// The style that a user sees, for one that the program made up.
pub(crate) fn common<'d, 'x: 'd>(chain: &Chain<'d, 'x>) -> Option<Node<'d, 'x>> {
    chain.styles.iter().copied().find(is_common)
}

fn is_common(n: &Node) -> bool {
    is(*n, "style:style") && n.parent_element().is_some_and(|n| is(n, "office:styles"))
}

fn is_automatic(n: &Node) -> bool {
    is(*n, "style:style") && !is_common(n)
}

/// Reads the style of a paragraph. Pages from right to left turn paragraphs
/// that do not choose a direction. In documents of old versions, the start and
/// the end of a line are its left and right sides.
pub(crate) fn look<'d, 'x: 'd>(
    styles: &Styles<'d, 'x>,
    base: &RunProps,
    name: Option<&'d str>,
    page_rtl: bool,
) -> ParagraphLook<'d> {
    const USUAL: &str = "Standard";
    let name = name.filter(|name| styles.has("paragraph", name));
    let name = name.or_else(|| styles.has("paragraph", USUAL).then_some(USUAL));
    let chain = styles.chain("paragraph", name);
    let common = common(&chain);
    let mut out = ParagraphLook {
        run: base.clone(),
        ..Default::default()
    };
    out.run.overlay(&styles.run_props(&chain));
    let automatic: Vec<_> = chain
        .styles
        .iter()
        .copied()
        .take_while(is_automatic)
        .collect();
    let automatic = Chain::of(automatic);
    out.own = styles.run_props_over(&automatic, out.run.size);
    out.props = properties(&chain, out.run.size.unwrap_or_default());
    out.props.style = common.and_then(|n| get(n, "style:name")).map(str::to_owned);
    if out.props.rtl.is_none() && page_rtl {
        out.props.rtl = Some(true);
    }
    if out.props.rtl == Some(true) {
        out.props.alignment = turned(&chain, styles).or(out.props.alignment);
    }
    let hyphenates = chain.get(TEXT, "fo:hyphenate") == Some("true");
    out.props.no_hyphens = Some(!hyphenates);

    let breaks = |name: &str| match chain.get(PARAGRAPH, name) {
        Some("page" | "even-page" | "odd-page") => Some(BreakKind::Page),
        Some("column") => Some(BreakKind::Column),
        _ => None,
    };
    out.break_before = breaks("fo:break-before");
    out.break_after = breaks("fo:break-after");
    let master = chain.attribute("style:master-page-name");
    out.master = master.filter(|name| !name.is_empty());
    let page_number = chain.get(PARAGRAPH, "style:page-number");
    out.page_number = page_number.and_then(|number| number.parse().ok());

    let list = |n: &Node<'d, 'x>| get(*n, "style:list-style-name");
    out.own_list = automatic.styles.iter().find_map(list);
    let commons: Vec<_> = chain.styles.iter().copied().filter(is_common).collect();
    out.common_list = commons.iter().find_map(list);
    out.outline_level = commons
        .iter()
        .find_map(|n| get(*n, "style:default-outline-level"))
        .and_then(|level| level.parse().ok())
        .filter(|level| (1..=10).contains(level));
    let sets = |n: &Node, name: &str| {
        let own = child(*n, PARAGRAPH);
        own.is_some_and(|n| get(n, name).is_some() || get(n, "fo:margin").is_some())
    };
    // `SwTextNode::AreListLevelIndentsApplicable`
    for (i, name) in ["fo:margin-left", "fo:text-indent"].into_iter().enumerate() {
        let own = automatic.styles.iter().any(|n| sets(n, name));
        let mut style = commons.iter().filter_map(|n| match sets(n, name) {
            true => Some(true),
            false => list(n).map(|_| false),
        });
        out.beats_list[0][i] = own;
        out.beats_list[1][i] = own || style.next().unwrap_or(false);
    }
    out.edges = padded(&mut out.props);
    let caps = chain.properties(PARAGRAPH);
    let cap = caps.filter_map(|n| child(n, "style:drop-cap")).next();
    out.drop_cap = cap.and_then(|n| {
        let lines = number(n, "style:lines").filter(|lines| (2..=9).contains(lines))?;
        // Whole words are not told apart from single letters.
        let count = match get(n, "style:length")? {
            "word" => 9,
            count => count.parse::<usize>().ok()?.min(9),
        };
        let distance = get(n, "style:distance").and_then(length);
        (count > 0).then_some((lines, count, distance.unwrap_or_default()))
    });
    out
}

/// Where lines from right to left start, if the style names a side.
pub(crate) fn turned(chain: &Chain, styles: &Styles) -> Option<Alignment> {
    match chain.get(PARAGRAPH, "fo:text-align")? {
        "left" => Some(Alignment::End),
        "right" => Some(Alignment::Start),
        "start" if styles.start_is_left => Some(Alignment::End),
        "end" if styles.start_is_left => Some(Alignment::Start),
        _ => None,
    }
}

/// The formatting that paragraph properties add up to.
pub(crate) fn properties(chain: &Chain, size: Twips) -> ParagraphProps {
    let mut out = ParagraphProps {
        widow_control: Some(false),
        ..Default::default()
    };
    let mut borders = [None; 4];
    let mut padding = [Twips::ZERO; 4];
    let mut least_lines = [0u32; 2];
    let mut indent = Twips::ZERO;
    let mut automatic_indent = false;
    for n in chain.properties(PARAGRAPH).rev() {
        let own = |name: &str| get(n, name);
        // Lengths in the size of the text (`SvxFontUnitMetrics`).
        let in_letters = |name: &str| {
            let letters: f64 = get(n, name)?
                .trim_end_matches(char::is_alphabetic)
                .parse()
                .ok()?;
            let share = match get(n, name)?.trim_start_matches(|c: char| !c.is_alphabetic()) {
                "ic" | "em" => 1.0,
                "ch" => 0.5,
                _ => return None,
            };
            Some(Twips(
                (letters.clamp(-1e3, 1e3) * share * f64::from(size.0)) as i32,
            ))
        };
        // A share is one of the margin that the parent style has.
        let margin = |name: &str, above: Twips| {
            let value = own(name).or_else(|| own("fo:margin"))?;
            match percent(value) {
                Some(share) => Some(Twips((f64::from(above.0) * share) as i32)),
                None => length(value),
            }
        };
        let fixed = |space| match space {
            Some(ParagraphSpace::Fixed(space)) => space,
            _ => Twips::ZERO,
        };
        let start = margin("fo:margin-left", out.indent_start.unwrap_or_default());
        let start = in_letters("loext:margin-left").or(start);
        out.indent_start = start.or(out.indent_start);
        let end = margin("fo:margin-right", out.indent_end.unwrap_or_default());
        let end = in_letters("loext:margin-right").or(end);
        out.indent_end = end.or(out.indent_end);
        let top = margin("fo:margin-top", fixed(out.space_before));
        out.space_before = top.map(ParagraphSpace::Fixed).or(out.space_before);
        let bottom = margin("fo:margin-bottom", fixed(out.space_after));
        out.space_after = bottom.map(ParagraphSpace::Fixed).or(out.space_after);
        if let Some(value) = own("fo:text-indent") {
            indent = match percent(value) {
                Some(share) => Twips((f64::from(indent.0) * share) as i32),
                None => length(value).unwrap_or(indent),
            };
        }
        indent = in_letters("loext:text-indent").unwrap_or(indent);
        if let Some(value) = own("style:auto-text-indent") {
            automatic_indent = value == "true";
        }
        let flag = |name: &str, on: &str| own(name).map(|value| value == on);
        let contextual = flag("style:contextual-spacing", "true");
        let contextual = contextual.or_else(|| flag("loext:contextual-spacing", "true"));
        out.contextual_spacing = contextual.or(out.contextual_spacing);
        out.keep_next = flag("fo:keep-with-next", "always").or(out.keep_next);
        out.keep_lines = flag("fo:keep-together", "always").or(out.keep_lines);
        out.snap_to_grid = flag("style:snap-to-layout-grid", "true").or(out.snap_to_grid);
        out.on_base_lines = flag("style:register-true", "true").or(out.on_base_lines);
        out.fixed_lines = flag("style:font-independent-line-spacing", "true").or(out.fixed_lines);
        out.hang_punctuation = flag("style:punctuation-wrap", "hanging").or(out.hang_punctuation);
        let spaced = flag("style:text-autospace", "ideograph-alpha");
        (out.space_letters, out.space_digits) =
            (spaced.or(out.space_letters), spaced.or(out.space_digits));
        let is_counted = own("text:number-lines").map(|value| value == "false");
        out.no_line_numbers = is_counted.or(out.no_line_numbers);
        for (least, name) in least_lines.iter_mut().zip(["fo:orphans", "fo:widows"]) {
            *least = number(n, name).unwrap_or(*least);
        }
        out.alignment = match own("fo:text-align") {
            Some("justify") if own("fo:text-align-last") == Some("justify") => {
                Some(Alignment::Distribute)
            }
            Some(value) => crate::text::alignment(value),
            None => out.alignment,
        };
        match own("style:writing-mode") {
            Some("rl-tb" | "rl") => out.rtl = Some(true),
            Some("page") | None => {}
            Some(_) => out.rtl = Some(false),
        }
        if let Some(value) = own("fo:background-color") {
            out.background = Some(color(value));
        }
        out.line_align = match own("style:vertical-align") {
            Some("top") => Some(LineAlign::Top),
            Some("middle") => Some(LineAlign::Center),
            Some("bottom") => Some(LineAlign::Bottom),
            Some("baseline") => Some(LineAlign::Baseline),
            _ => out.line_align,
        };
        if let Some(height) = line_height(n) {
            out.line_height = height;
        }
        sides(n, &mut borders, &mut padding);
        if let Some(stops) = child(n, "style:tab-stops") {
            out.tabs = tab_stops(stops);
        }
        if let Some(distance) = own("style:tab-stop-distance").and_then(length) {
            out.default_tab = Some(distance).filter(|distance| *distance > Twips::ZERO);
        }
    }
    out.widow_control = Some(least_lines.iter().any(|least| *least > 1));
    out.first_line = Some(match automatic_indent {
        // About as wide as the letter M.
        true => size,
        false => indent,
    });
    let side = |i: usize| {
        let border: Option<Border> = borders[i];
        // Space without a line counts too.
        let border = border.or((padding[i] > Twips::ZERO).then_some(Border {
            style: BorderStyle::Single,
            width: Twips::ZERO,
            color: Rgb(0, 0, 0),
            space: Twips::ZERO,
        }));
        border.map(|border| Border {
            space: padding[i],
            ..border
        })
    };
    [
        out.borders.top,
        out.borders.end,
        out.borders.bottom,
        out.borders.start,
    ] = [side(0), side(1), side(2), side(3)];
    out
}

/// Space for borders at the start and the end. Space above and below without a
/// line becomes part of that between paragraphs.
fn padded(props: &mut ParagraphProps) -> [Twips; 2] {
    let edge = |border: &mut Option<Border>| {
        let own = border.map_or(Twips::ZERO, |border| border.width + border.space);
        *border = border.filter(|border| border.width > Twips::ZERO);
        own
    };
    let borders = &mut props.borders;
    let edges = [edge(&mut borders.start), edge(&mut borders.end)];
    let bare = |border: &mut Option<Border>| {
        let own = border.is_some_and(|border| border.width == Twips::ZERO);
        if own { edge(border) } else { Twips::ZERO }
    };
    for (space, more) in [
        (&mut props.space_before, bare(&mut borders.top)),
        (&mut props.space_after, bare(&mut borders.bottom)),
    ] {
        let own = match space {
            Some(ParagraphSpace::Fixed(own)) => *own,
            _ => Twips::ZERO,
        };
        if more > Twips::ZERO {
            *space = Some(ParagraphSpace::Fixed(own + more));
        }
    }
    edges
}

/// Reads borders and the space inside of them: top, right, bottom and left.
pub(crate) fn sides(n: Node, borders: &mut [Option<Border>; 4], padding: &mut [Twips; 4]) {
    const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
    if let Some(all) = get(n, "fo:border") {
        *borders = [border(all); 4];
    }
    if let Some(all) = get(n, "fo:padding").and_then(length) {
        *padding = [all; 4];
    }
    for (i, side) in SIDES.into_iter().enumerate() {
        if let Some(own) = get(n, &format!("fo:border-{side}")) {
            borders[i] = border(own);
        }
        if let Some(own) = get(n, &format!("fo:padding-{side}")).and_then(length) {
            padding[i] = own;
        }
    }
}

fn line_height(n: Node) -> Option<LineHeight> {
    let own = |name| get(n, name);
    if let Some(value) = own("fo:line-height") {
        let spacing = match (percent(value), length(value)) {
            (Some(share), _) => LineSpacing::Multiple((share * 240.0).round() as i32),
            (_, Some(height)) => LineSpacing::Exact(height),
            _ => LineSpacing::Multiple(240),
        };
        return Some(spacing.into());
    }
    let own = |name| own(name).and_then(length);
    let spacing = match own("style:line-height-at-least") {
        Some(least) => LineSpacing::AtLeast(least),
        None => LineSpacing::Leading(own("style:line-spacing")?),
    };
    Some(spacing.into())
}

fn tab_stops(n: Node) -> TabStops {
    let mut out = TabStops::default();
    for n in children(Some(n), "style:tab-stop") {
        let Some(position) = get(n, "style:position").and_then(length) else {
            continue;
        };
        out.set(TabStop {
            position,
            align: match get(n, "style:type") {
                Some("center") => TabAlign::Center,
                Some("right") => TabAlign::End,
                Some("char") => TabAlign::Decimal,
                _ => TabAlign::Start,
            },
            leader: leader(n),
        });
    }
    out
}

/// The character that fills the space of a tab.
pub(crate) fn leader(n: Node) -> Option<char> {
    let old = get(n, "style:leader-char").and_then(|text| text.chars().next());
    let own = get(n, "style:leader-text").and_then(|text| text.chars().next());
    let leader = match get(n, "style:leader-style") {
        Some("none") => None,
        Some("dotted") => own.or(Some('.')),
        Some(_) => own.or(Some('_')),
        None => old,
    };
    leader.filter(|c| *c != ' ')
}

/// Character formatting of a span over that of the text around it.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextLook {
    /// Formatting beyond that of the common paragraph style.
    pub own: RunProps,
    /// Size of the text, before it is raised.
    pub size: Twips,
}

impl TextLook {
    pub fn of(look: &ParagraphLook) -> Self {
        Self {
            own: look.own.clone(),
            size: look.run.size.unwrap_or_default(),
        }
    }

    /// Adds the style of a span.
    #[must_use]
    pub fn with<'d, 'x: 'd>(&self, styles: &Styles<'d, 'x>, name: Option<&'d str>) -> Self {
        let Some(name) = name else {
            return self.clone();
        };
        let chain = styles.chain("text", Some(name)).without_default();
        if chain.styles.is_empty() {
            return self.clone();
        }
        let mut out = self.clone();
        let props = styles.run_props_over(&chain, Some(self.size));
        out.size = props.size.unwrap_or(self.size);
        out.own.overlay(&props);
        if let Some((raise, share)) = chain.get(TEXT, "style:text-position").and_then(raised) {
            let part = |share: f64| Twips((f64::from(out.size.0) * share).round() as i32);
            out.own.vertical_align = Some(VerticalAlign::Baseline);
            out.own.raise = Some(part(raise));
            out.own.size = Some(part(share));
        }
        out
    }
}

/// How far text is raised and how large it is, in shares of its size. Nothing
/// where that depends on the font.
fn raised(value: &str) -> Option<(f64, f64)> {
    let mut words = value.split_whitespace();
    let raise = percent(words.next()?)?;
    let size = words.next().and_then(percent);
    let usual = if raise == 0.0 { 1.0 } else { SCRIPT_SIZE };
    Some((
        raise.clamp(-1.0, 1.0),
        size.unwrap_or(usual).clamp(0.01, 1.0),
    ))
}

/// Background of a style, where the inner value is nothing for a transparent
/// one.
pub(crate) fn background(chain: &Chain, kind: &'static str) -> Option<Option<Rgb>> {
    chain.get(kind, "fo:background-color").map(color)
}
