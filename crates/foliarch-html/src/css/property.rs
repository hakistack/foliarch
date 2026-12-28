//! What each property of CSS does.

use std::collections::HashMap;
use std::rc::Rc;

use cssparser::{ParseError, Parser, Token};
use taffy::style_helpers::{line, minmax, span};
use taffy::{
    AlignContent, AlignContentKeyword, AlignItems, AlignItemsKeyword, AlignmentSafety, Clear,
    FlexDirection, FlexWrap, Float, GridAutoFlow, GridPlacement, GridTemplateArea,
    GridTemplateAreas, GridTemplateComponent, GridTemplateRepetition, LengthPercentage,
    MaxTrackSizingFunction, MinTrackSizingFunction, RepetitionCount, TrackSizingFunction,
};

use super::style::*;
use super::value::*;

/// Properties that change nothing on paper.
const IGNORED: &[&str] = &[
    "accent-color",
    "animation",
    "animation-delay",
    "animation-direction",
    "animation-duration",
    "animation-fill-mode",
    "animation-iteration-count",
    "animation-name",
    "animation-play-state",
    "animation-timing-function",
    "appearance",
    "backface-visibility",
    "caret-color",
    "color-adjust",
    "color-scheme",
    "contain-intrinsic-size",
    "content-visibility",
    "cursor",
    "font-display",
    "font-optical-sizing",
    "font-smooth",
    "forced-color-adjust",
    "image-rendering",
    "interpolate-size",
    "overscroll-behavior",
    "pointer-events",
    "print-color-adjust",
    "resize",
    "scroll-behavior",
    "scroll-margin",
    "scroll-margin-top",
    "scroll-padding",
    "scroll-padding-top",
    "scroll-snap-align",
    "scroll-snap-type",
    "scrollbar-color",
    "scrollbar-gutter",
    "scrollbar-width",
    "speak",
    "tap-highlight-color",
    "text-decoration-skip-ink",
    "text-rendering",
    "text-size-adjust",
    "text-underline-position",
    "touch-action",
    "transition",
    "transition-delay",
    "transition-duration",
    "transition-property",
    "transition-timing-function",
    "user-select",
    "will-change",
    "overflow-scrolling",
    "font-smoothing",
    "osx-font-smoothing",
];

/// Properties that stand for several others, and those.
const SHORTHANDS: &[(&str, &[&str])] = &[
    ("inset", &["top", "right", "bottom", "left"]),
    ("inset-block", &["top", "bottom"]),
    ("inset-inline", &["left", "right"]),
    (
        "margin",
        &["margin-top", "margin-right", "margin-bottom", "margin-left"],
    ),
    ("margin-block", &["margin-top", "margin-bottom"]),
    ("margin-inline", &["margin-left", "margin-right"]),
    (
        "padding",
        &[
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
        ],
    ),
    ("padding-block", &["padding-top", "padding-bottom"]),
    ("padding-inline", &["padding-left", "padding-right"]),
    (
        "border",
        &["border-top", "border-right", "border-bottom", "border-left"],
    ),
    ("border-block", &["border-top", "border-bottom"]),
    ("border-inline", &["border-left", "border-right"]),
    ("overflow", &["overflow-x", "overflow-y"]),
    ("gap", &["row-gap", "column-gap"]),
    ("columns", &["column-width", "column-count"]),
    ("grid-gap", &["row-gap", "column-gap"]),
    ("flex", &["flex-grow", "flex-shrink", "flex-basis"]),
    ("flex-flow", &["flex-direction", "flex-wrap"]),
    ("place-items", &["align-items", "justify-items"]),
    ("place-self", &["align-self", "justify-self"]),
    ("place-content", &["align-content", "justify-content"]),
    ("grid-column", &["grid-column-start", "grid-column-end"]),
    ("grid-row", &["grid-row-start", "grid-row-end"]),
    (
        "grid-area",
        &[
            "grid-row-start",
            "grid-column-start",
            "grid-row-end",
            "grid-column-end",
        ],
    ),
    (
        "grid-template",
        &[
            "grid-template-rows",
            "grid-template-columns",
            "grid-template-areas",
        ],
    ),
    (
        "font",
        &[
            "font-family",
            "font-size",
            "font-weight",
            "font-style",
            "font-variant",
            "line-height",
        ],
    ),
    (
        "list-style",
        &["list-style-type", "list-style-position", "list-style-image"],
    ),
    (
        "text-decoration",
        &[
            "text-decoration-line",
            "text-decoration-style",
            "text-decoration-color",
            "text-decoration-thickness",
        ],
    ),
    (
        "border-radius",
        &[
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
        ],
    ),
];

/// Why a declaration has no effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    /// This engine does not know the property.
    Unknown,
    /// The value has the wrong form, or this engine does not know it.
    Invalid,
}

/// Whether a property must be known before others that refer to it.
pub(crate) fn is_font(name: &str) -> bool {
    matches!(
        name,
        "font" | "font-size" | "font-family" | "font-weight" | "font-style"
    )
}

/// Whether `font` sets a property that is not part of [`is_font`] to its usual value.
pub(crate) fn is_reset_by_font(name: &str) -> bool {
    name == "line-height" || name.starts_with("font-")
}

/// Whether a value is a word that every property has.
pub(crate) fn is_keyword(value: &str) -> bool {
    let words = ["inherit", "initial", "unset"];
    goes_back(value)
        || words
            .iter()
            .any(|own| value.trim().eq_ignore_ascii_case(own))
}

/// Whether a value stands for that without the style sheets of authors. Other layers than the
/// own one are taken for these.
pub(crate) fn goes_back(value: &str) -> bool {
    let words = ["revert", "revert-layer"];
    words
        .iter()
        .any(|own| value.trim().eq_ignore_ascii_case(own))
}

/// Takes a property from another style.
pub(crate) fn take(name: &str, to: &mut Style, from: &Style) -> Result<(), Problem> {
    let name = plain_name(name);
    match IGNORED.contains(&name) {
        true => Ok(()),
        false => copy_all(name, to, from, None),
    }
}

/// Applies a declaration. The parent is where inherited values come from. After an error, a part
/// of the value can be in the style.
pub(crate) fn apply(
    name: &str,
    value: &str,
    style: &mut Style,
    parent: &Style,
    units: &Units,
) -> Result<(), Problem> {
    let name = plain_name(name);
    if IGNORED.contains(&name) {
        return Ok(());
    }
    let is = |keyword: &str| value.trim().eq_ignore_ascii_case(keyword);
    if is_keyword(value) {
        let source = match is("inherit") {
            true => parent,
            false => &Style::initial(),
        };
        let unset = !is("inherit") && !is("initial");
        return copy_all(name, style, source, unset.then_some(parent));
    }
    let mut input = Parser::new(value);
    let result = input.parse_entirely(|input| read(name, input, style, parent, units));
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(Problem::Unknown),
        // A name that nobody knows is only found out at the start.
        Err(_) => Err(match is_known(name) {
            true => Problem::Invalid,
            false => Problem::Unknown,
        }),
    }
}

/// The name without the prefix of a browser, and today's name of some old ones.
fn plain_name(name: &str) -> &str {
    let name = ["-webkit-", "-moz-", "-ms-", "-o-"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name);
    match name {
        "page-break-before" => "break-before",
        "page-break-after" => "break-after",
        "page-break-inside" => "break-inside",
        "word-wrap" => "overflow-wrap",
        "grid-row-gap" => "row-gap",
        "grid-column-gap" => "column-gap",
        "margin-inline-start" => "margin-left",
        "margin-inline-end" => "margin-right",
        "margin-block-start" => "margin-top",
        "margin-block-end" => "margin-bottom",
        "padding-inline-start" => "padding-left",
        "padding-inline-end" => "padding-right",
        "padding-block-start" => "padding-top",
        "padding-block-end" => "padding-bottom",
        "border-inline-start" => "border-left",
        "border-inline-end" => "border-right",
        "border-block-start" => "border-top",
        "border-block-end" => "border-bottom",
        "inset-inline-start" => "left",
        "inset-inline-end" => "right",
        "inset-block-start" => "top",
        "inset-block-end" => "bottom",
        "inline-size" => "width",
        "block-size" => "height",
        "min-inline-size" => "min-width",
        "max-inline-size" => "max-width",
        "min-block-size" => "min-height",
        "max-block-size" => "max-height",
        other => other,
    }
}

fn is_known(name: &str) -> bool {
    let initial = Style::initial();
    copy_all(name, &mut initial.clone(), &initial, None).is_ok()
        || matches!(name, "background" | "grid")
}

fn copy_all(
    name: &str,
    to: &mut Style,
    from: &Style,
    unset: Option<&Style>,
) -> Result<(), Problem> {
    let parts = SHORTHANDS.iter().find(|(own, _)| *own == name);
    if let Some((_, parts)) = parts {
        return parts
            .iter()
            .try_for_each(|part| copy_all(part, to, from, unset));
    }
    if name == "all" {
        let text = &unset.unwrap_or(from).text;
        *to = Style {
            // The font has its turn before the others, and the rest is no part of it.
            text: Text {
                families: to.text.families.clone(),
                size: to.text.size,
                is_absolute_size: to.text.is_absolute_size,
                weight: to.text.weight,
                italic: to.text.italic,
                rtl: to.text.rtl,
                language: to.text.language.clone(),
                decorations: to.text.decorations.clone(),
                variables: to.text.variables.clone(),
                ..text.clone()
            },
            ..from.clone()
        };
        return Ok(());
    }
    // Inherited properties are inherited again when they are unset.
    let from = match unset {
        Some(parent) if is_inherited(name) => parent,
        _ => from,
    };
    match copy(name, to, from) {
        true => Ok(()),
        false => Err(Problem::Unknown),
    }
}

fn is_inherited(name: &str) -> bool {
    matches!(
        name,
        "color"
            | "line-height"
            | "letter-spacing"
            | "word-spacing"
            | "text-align"
            | "text-align-last"
            | "text-indent"
            | "text-transform"
            | "white-space"
            | "overflow-wrap"
            | "word-break"
            | "hyphens"
            | "tab-size"
            | "direction"
            | "visibility"
            | "quotes"
            | "border-collapse"
            | "border-spacing"
            | "caption-side"
            | "empty-cells"
            | "orphans"
            | "widows"
    ) || name.starts_with("font")
        || name.starts_with("list-style")
}

/// Takes one property from another style.
fn copy(name: &str, to: &mut Style, from: &Style) -> bool {
    macro_rules! take {
        ($($field:ident).+) => {
            to.$($field).+ = from.$($field).+.clone()
        };
        ($($field:ident).+ [$index:expr]) => {
            to.$($field).+[$index] = from.$($field).+[$index].clone()
        };
    }
    if let Some((side, part)) = border_part(name) {
        let (to, from) = (&mut to.border[side], &from.border[side]);
        match part {
            "width" => to.width = from.width,
            "style" => to.style = from.style,
            _ => to.color = from.color,
        }
        return true;
    }
    match name {
        "color" => take!(text.color),
        "font-family" => take!(text.families),
        "font-size" => {
            take!(text.size);
            take!(text.is_absolute_size);
        }
        "font-weight" => take!(text.weight),
        "font-style" => take!(text.italic),
        "font-variant"
        | "font-variant-numeric"
        | "font-feature-settings"
        | "font-kerning"
        | "font-variant-ligatures" => {
            take!(text.features);
            take!(text.small_caps);
        }
        "font-variant-caps" => take!(text.small_caps),
        "font-stretch" => {}
        "line-height" => take!(text.line_height),
        "letter-spacing" => take!(text.letter_spacing),
        "word-spacing" => take!(text.word_spacing),
        "text-align" => {
            take!(text.align);
            take!(text.moves_boxes);
        }
        "text-align-last" => take!(text.align_last),
        "text-indent" => take!(text.indent),
        "text-transform" => take!(text.transform),
        "white-space" | "text-wrap" | "text-wrap-mode" => take!(text.white_space),
        "overflow-wrap" | "word-break" | "line-break" => take!(text.word_break),
        "hyphens" => take!(text.hyphens),
        "tab-size" => take!(text.tab_size),
        "direction" => take!(text.rtl),
        "visibility" => take!(text.visible),
        "list-style-type" => take!(text.list_style),
        "list-style-position" => take!(text.list_inside),
        "list-style-image" => take!(text.list_image),
        "quotes" => take!(text.quotes),
        "border-collapse" => take!(text.border_collapse),
        "border-spacing" => take!(text.border_spacing),
        "caption-side" => take!(text.caption_below),
        "empty-cells" => take!(text.hides_empty_cells),
        "orphans" => take!(text.orphans),
        "widows" => take!(text.widows),
        "display" => take!(display),
        "position" => take!(position),
        "float" => take!(float),
        "clear" => take!(clear),
        "top" => take!(inset[0]),
        "right" => take!(inset[1]),
        "bottom" => take!(inset[2]),
        "left" => take!(inset[3]),
        "z-index" => take!(z_index),
        "width" => take!(width),
        "height" => take!(height),
        "min-width" => take!(min_width),
        "min-height" => take!(min_height),
        "max-width" => take!(max_width),
        "max-height" => take!(max_height),
        "aspect-ratio" => take!(aspect_ratio),
        "box-sizing" => take!(border_box),
        "margin-top" => take!(margin[0]),
        "margin-right" => take!(margin[1]),
        "margin-bottom" => take!(margin[2]),
        "margin-left" => take!(margin[3]),
        "padding-top" => take!(padding[0]),
        "padding-right" => take!(padding[1]),
        "padding-bottom" => take!(padding[2]),
        "padding-left" => take!(padding[3]),
        "border-top" => take!(border[0]),
        "border-right" => take!(border[1]),
        "border-bottom" => take!(border[2]),
        "border-left" => take!(border[3]),
        "border-width" => (0..4).for_each(|i| to.border[i].width = from.border[i].width),
        "border-style" => (0..4).for_each(|i| to.border[i].style = from.border[i].style),
        "border-color" => (0..4).for_each(|i| to.border[i].color = from.border[i].color),
        "border-top-left-radius" => take!(radius[0]),
        "border-top-right-radius" => take!(radius[1]),
        "border-bottom-right-radius" => take!(radius[2]),
        "border-bottom-left-radius" => take!(radius[3]),
        "overflow-x" => take!(clips[0]),
        "overflow-y" => take!(clips[1]),
        "text-overflow" => take!(ellipsis),
        "background" => {
            take!(background_color);
            take!(backgrounds);
            take!(background_clip);
            take!(background_origin);
        }
        "background-color" => take!(background_color),
        "background-image"
        | "background-position"
        | "background-size"
        | "background-repeat"
        | "background-attachment" => take!(backgrounds),
        "background-clip" => take!(background_clip),
        "background-origin" => take!(background_origin),
        "box-shadow" => take!(shadows),
        "outline" | "outline-width" | "outline-style" | "outline-color" => take!(outline),
        "outline-offset" => take!(outline_offset),
        "opacity" => take!(opacity),
        "transform" => take!(transform),
        "translate" => take!(moves[0]),
        "rotate" => take!(moves[1]),
        "scale" => take!(moves[2]),
        "transform-origin" => take!(transform_origin),
        "vertical-align" => take!(vertical_align),
        "text-decoration-line" => take!(decoration_places),
        "text-decoration-style" => take!(decoration_style),
        "text-decoration-color" => take!(decoration_color),
        "text-decoration-thickness" => take!(decoration_width),
        "text-underline-offset" => take!(decoration_offset),
        "content" => take!(content),
        "string-set" => take!(string_set),
        "counter-reset" => take!(counter_reset),
        "counter-set" => take!(counter_set),
        "counter-increment" => take!(counter_increment),
        "flex-direction" => take!(flex_direction),
        "flex-wrap" => take!(flex_wrap),
        "flex-grow" => take!(flex_grow),
        "flex-shrink" => take!(flex_shrink),
        "flex-basis" => take!(flex_basis),
        "order" => take!(order),
        "align-items" => take!(align_items),
        "align-self" => take!(align_self),
        "align-content" => take!(align_content),
        "justify-items" => take!(justify_items),
        "justify-self" => take!(justify_self),
        "justify-content" => take!(justify_content),
        "column-gap" => take!(gap[0]),
        "column-width" => take!(columns.width),
        "column-count" => take!(columns.count),
        "column-rule" | "column-rule-width" | "column-rule-style" | "column-rule-color" => {
            take!(columns.rule);
        }
        "column-fill" => take!(columns.fills_first),
        "column-span" => take!(spans_columns),
        "row-gap" => take!(gap[1]),
        "grid-template-columns" => take!(grid_columns),
        "grid-template-rows" => take!(grid_rows),
        "grid-template-areas" => take!(grid_areas),
        "grid-auto-columns" => take!(grid_auto_columns),
        "grid-auto-rows" => take!(grid_auto_rows),
        "grid-auto-flow" => take!(grid_auto_flow),
        "grid-column-start" => take!(grid_column[0]),
        "grid-column-end" => take!(grid_column[1]),
        "grid-row-start" => take!(grid_row[0]),
        "grid-row-end" => take!(grid_row[1]),
        "table-layout" => take!(fixed_table),
        "break-before" => take!(break_before),
        "break-after" => take!(break_after),
        "break-inside" => take!(break_inside_avoid),
        "page" => take!(page),
        "object-fit" => take!(object_fit),
        "object-position" => take!(object_position),
        _ => return false,
    }
    true
}

/// Side and part of a border that a name such as `border-top-color` is about.
fn border_part(name: &str) -> Option<(usize, &str)> {
    let (side, part) = name.strip_prefix("border-")?.split_once('-')?;
    let side = ["top", "right", "bottom", "left"]
        .iter()
        .position(|own| *own == side)?;
    matches!(part, "width" | "style" | "color").then_some((side, part))
}

const LINE_STYLES: &[(&str, LineStyle)] = &[
    ("none", LineStyle::None),
    ("hidden", LineStyle::Hidden),
    ("solid", LineStyle::Solid),
    ("dashed", LineStyle::Dashed),
    ("dotted", LineStyle::Dotted),
    ("double", LineStyle::Double),
    ("groove", LineStyle::Groove),
    ("ridge", LineStyle::Ridge),
    ("inset", LineStyle::Inset),
    ("outset", LineStyle::Outset),
];

const DECORATION_STYLES: &[(&str, LineStyle)] = &[
    ("solid", LineStyle::Solid),
    ("dashed", LineStyle::Dashed),
    ("dotted", LineStyle::Dotted),
    ("double", LineStyle::Double),
    ("wavy", LineStyle::Wavy),
];

const BREAKS: &[(&str, BreakAround)] = &[
    ("auto", BreakAround::Auto),
    ("avoid", BreakAround::Avoid),
    ("avoid-page", BreakAround::Avoid),
    ("avoid-column", BreakAround::Avoid),
    ("column", BreakAround::Column),
    ("page", BreakAround::Page),
    ("always", BreakAround::Page),
    ("all", BreakAround::Page),
    ("left", BreakAround::Left),
    ("verso", BreakAround::Left),
    ("right", BreakAround::Right),
    ("recto", BreakAround::Right),
];

/// Reads the value of a property. Returns whether this engine knows it.
fn read(
    name: &str,
    input: &mut Parser,
    style: &mut Style,
    parent: &Style,
    units: &Units,
) -> Parsed<bool> {
    Ok(read_box(name, input, style, units)?
        || read_paint(name, input, style, units)?
        || read_text(name, input, style, parent, units)?
        || read_container(name, input, style, units)?)
}

fn column_count(input: &mut Parser) -> Parsed<usize> {
    match usize::try_from(input.expect_integer()?) {
        Ok(count) if count > 0 => Ok(count),
        _ => wrong(),
    }
}

fn auto_length(input: &mut Parser, units: &Units) -> Parsed<Option<Length>> {
    match word(input, "auto") {
        true => Ok(None),
        false => length(input, units).map(Some),
    }
}

/// A length that is not negative.
fn positive(input: &mut Parser, units: &Units) -> Parsed<Length> {
    let is_negative = |input: &mut Parser| match input.next()? {
        Token::Percentage { unit_value, .. } if *unit_value < 0.0 => Parsed::Ok(()),
        _ => wrong(),
    };
    if input.try_parse(is_negative).is_ok() {
        return wrong();
    }
    let length = length(input, units)?;
    match length.fixed().is_some_and(|px| px < 0.0) {
        true => wrong(),
        false => Ok(length),
    }
}

fn size(input: &mut Parser, units: &Units) -> Parsed<Size> {
    let words = [
        ("auto", Size::Auto),
        ("none", Size::Auto),
        ("min-content", Size::MinContent),
        ("max-content", Size::MaxContent),
        ("fit-content", Size::FitContent),
        ("stretch", Size::Length(Length::fraction(1.0))),
        ("fill-available", Size::Length(Length::fraction(1.0))),
        (
            "-webkit-fill-available",
            Size::Length(Length::fraction(1.0)),
        ),
    ];
    match input.try_parse(|input| keyword(input, &words)) {
        Ok(size) => Ok(size),
        Err(_) => positive(input, units).map(Size::Length),
    }
}

fn read_box(name: &str, input: &mut Parser, style: &mut Style, units: &Units) -> Parsed<bool> {
    const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
    let side_of = |prefix: &str| {
        let rest = name.strip_prefix(prefix)?;
        SIDES.iter().position(|side| *side == rest)
    };
    if let Some(side) = SIDES.iter().position(|side| *side == name) {
        style.inset[side] = auto_length(input, units)?;
        return Ok(true);
    }
    if let Some(side) = side_of("margin-") {
        style.margin[side] = auto_length(input, units)?;
        return Ok(true);
    }
    if let Some(side) = side_of("padding-") {
        style.padding[side] = positive(input, units)?;
        return Ok(true);
    }
    match name {
        "display" => style.display = display(input)?,
        "position" => {
            let words = [
                ("static", Position::Static),
                ("relative", Position::Relative),
                ("absolute", Position::Absolute),
                ("fixed", Position::Fixed),
                ("sticky", Position::Sticky),
                ("-webkit-sticky", Position::Sticky),
            ];
            style.position = keyword(input, &words)?;
        }
        "float" => {
            let words = [
                ("none", Float::None),
                ("left", Float::Left),
                ("right", Float::Right),
                ("inline-start", Float::Left),
                ("inline-end", Float::Right),
            ];
            style.float = keyword(input, &words)?;
        }
        "clear" => {
            let words = [
                ("none", Clear::None),
                ("left", Clear::Left),
                ("right", Clear::Right),
                ("both", Clear::Both),
                ("inline-start", Clear::Left),
                ("inline-end", Clear::Right),
            ];
            style.clear = keyword(input, &words)?;
        }
        "inset" => style.inset = sides(input, |input| auto_length(input, units))?,
        "inset-block" | "inset-inline" | "margin-block" | "margin-inline" => {
            let first = auto_length(input, units)?;
            let second = input.try_parse(|input| auto_length(input, units));
            let own = match name.starts_with("inset") {
                true => &mut style.inset,
                false => &mut style.margin,
            };
            let [before, after] = pair(name);
            (own[before], own[after]) = (first, second.unwrap_or(first));
        }
        "padding-block" | "padding-inline" => {
            let first = positive(input, units)?;
            let second = input.try_parse(|input| positive(input, units));
            let [before, after] = pair(name);
            style.padding[before] = first;
            style.padding[after] = second.unwrap_or(first);
        }
        "margin" => style.margin = sides(input, |input| auto_length(input, units))?,
        "padding" => style.padding = sides(input, |input| positive(input, units))?,
        "z-index" => {
            style.z_index = match word(input, "auto") {
                true => None,
                false => Some(input.expect_integer()?),
            };
        }
        "width" => style.width = size(input, units)?,
        "height" => style.height = size(input, units)?,
        "min-width" => style.min_width = size(input, units)?,
        "min-height" => style.min_height = size(input, units)?,
        "max-width" => style.max_width = size(input, units)?,
        "max-height" => style.max_height = size(input, units)?,
        "aspect-ratio" => {
            let auto = word(input, "auto");
            style.aspect_ratio = match input.try_parse(|input| number(input, units)) {
                Ok(width) => {
                    let height = input.try_parse(|input| {
                        input.expect_delim('/')?;
                        number(input, units)
                    });
                    let ratio = width / height.unwrap_or(1.0);
                    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
                }
                Err(_) if auto => None,
                Err(error) => return Err(error),
            };
            let _ = word(input, "auto");
        }
        "box-sizing" => {
            let words = [("border-box", true), ("content-box", false)];
            style.border_box = keyword(input, &words)?;
        }
        "overflow" | "overflow-x" | "overflow-y" => {
            let words = [
                ("visible", false),
                ("hidden", true),
                ("clip", true),
                ("scroll", true),
                ("auto", true),
            ];
            let first = keyword(input, &words)?;
            match name {
                "overflow-x" => style.clips[0] = first,
                "overflow-y" => style.clips[1] = first,
                _ => {
                    let second = input.try_parse(|input| keyword(input, &words));
                    style.clips = [first, second.unwrap_or(first)];
                }
            }
        }
        "vertical-align" => {
            let words = [
                ("baseline", VerticalAlign::Baseline),
                ("sub", VerticalAlign::Sub),
                ("super", VerticalAlign::Super),
                ("text-top", VerticalAlign::TextTop),
                ("text-bottom", VerticalAlign::TextBottom),
                ("middle", VerticalAlign::Middle),
                ("top", VerticalAlign::Top),
                ("bottom", VerticalAlign::Bottom),
            ];
            style.vertical_align = match input.try_parse(|input| keyword(input, &words)) {
                Ok(align) => align,
                Err(_) => VerticalAlign::Raised(length(input, units)?),
            };
        }
        "break-before" => style.break_before = keyword(input, BREAKS)?,
        "break-after" => style.break_after = keyword(input, BREAKS)?,
        "break-inside" => {
            let words = [
                ("auto", false),
                ("avoid", true),
                ("avoid-page", true),
                ("avoid-column", true),
            ];
            style.break_inside_avoid = keyword(input, &words)?;
        }
        "page" => {
            style.page = match word(input, "auto") {
                true => None,
                false => Some(Rc::from(&**input.expect_ident()?)),
            };
        }
        "object-fit" => {
            let words = [
                ("fill", ObjectFit::Fill),
                ("contain", ObjectFit::Contain),
                ("cover", ObjectFit::Cover),
                ("none", ObjectFit::None),
                ("scale-down", ObjectFit::ScaleDown),
            ];
            style.object_fit = keyword(input, &words)?;
        }
        "object-position" => style.object_position = position(input, units)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// The two sides of a property about blocks or lines.
fn pair(name: &str) -> [usize; 2] {
    match name.ends_with("block") {
        true => [0, 2],
        false => [3, 1],
    }
}

fn display(input: &mut Parser) -> Parsed<Display> {
    let words = [
        ("none", Display::None),
        ("contents", Display::Contents),
        ("inline", Display::Inline),
        ("block", Display::Block),
        ("list-item", Display::ListItem),
        ("flow-root", Display::FlowRoot),
        ("inline-block", Display::InlineBlock),
        ("flex", Display::Flex),
        ("-webkit-flex", Display::Flex),
        ("-webkit-box", Display::Flex),
        ("inline-flex", Display::InlineFlex),
        ("grid", Display::Grid),
        ("inline-grid", Display::InlineGrid),
        ("table", Display::Table),
        ("inline-table", Display::InlineTable),
        ("table-header-group", Display::TableHead),
        ("table-row-group", Display::TableBody),
        ("table-footer-group", Display::TableFoot),
        ("table-row", Display::TableRow),
        ("table-cell", Display::TableCell),
        ("table-caption", Display::TableCaption),
        ("table-column", Display::TableColumn),
        ("table-column-group", Display::TableColumnGroup),
    ];
    let first = keyword(input, &words)?;
    // The form with a word for the outside and one for the inside.
    match (first, input.try_parse(|input| keyword(input, &words))) {
        (first, Err(_)) => Ok(first),
        (Display::Block, Ok(inside)) => Ok(inside),
        (Display::Inline, Ok(inside)) => Ok(match inside {
            Display::FlowRoot => Display::InlineBlock,
            Display::Flex => Display::InlineFlex,
            Display::Grid => Display::InlineGrid,
            Display::Table => Display::InlineTable,
            _ => return wrong(),
        }),
        _ => wrong(),
    }
}

fn line_width(input: &mut Parser, units: &Units) -> Parsed<f32> {
    let words = [("thin", 1.0), ("medium", 3.0), ("thick", 5.0)];
    if let Ok(width) = input.try_parse(|input| keyword(input, &words)) {
        return Ok(width);
    }
    let width = fixed(input, units)?;
    match width < 0.0 {
        true => wrong(),
        false => Ok(width),
    }
}

/// Reads width, style and colour in any order.
fn border(input: &mut Parser, units: &Units) -> Parsed<Border> {
    let (mut width, mut style, mut ink) = (None, None, None);
    while !input.is_exhausted() {
        if width.is_none() {
            width = input.try_parse(|input| line_width(input, units)).ok();
            if width.is_some() {
                continue;
            }
        }
        if style.is_none() {
            let own = |input: &mut Parser| {
                match word(input, "auto") {
                    // Browsers draw their own form around what has the focus.
                    true => Ok(LineStyle::Solid),
                    false => keyword(input, LINE_STYLES),
                }
            };
            style = input.try_parse(own).ok();
            if style.is_some() {
                continue;
            }
        }
        if ink.is_some() {
            return wrong();
        }
        ink = Some(color(input)?);
    }
    if width.is_none() && style.is_none() && ink.is_none() {
        return wrong();
    }
    Ok(Border {
        width: width.unwrap_or(3.0),
        style: style.unwrap_or(LineStyle::None),
        color: ink.flatten(),
    })
}

fn read_paint(name: &str, input: &mut Parser, style: &mut Style, units: &Units) -> Parsed<bool> {
    if name.starts_with("border") {
        return read_border(name, input, style, units);
    }
    if name.starts_with("background") {
        return read_background(name, input, style, units);
    }
    match name {
        "opacity" => style.opacity = fraction(input, units)?.clamp(0.0, 1.0),
        "outline" => style.outline = border(input, units)?,
        "outline-width" => style.outline.width = line_width(input, units)?,
        "outline-style" => style.outline.style = keyword(input, LINE_STYLES)?,
        "outline-color" => style.outline.color = color(input)?,
        "outline-offset" => style.outline_offset = fixed(input, units)?,
        "box-shadow" => {
            style.shadows = match word(input, "none") {
                true => Vec::new(),
                false => input.parse_comma_separated(|input| shadow(input, units))?,
            };
        }
        "transform" => {
            style.transform.clear();
            if word(input, "none") {
                return Ok(true);
            }
            while !input.is_exhausted() {
                let step = transform(input, units)?;
                style.transform.push(step);
            }
        }
        "rotate" => {
            style.moves[1] = match word(input, "none") {
                true => None,
                false => Some(turned(angle(input)?)),
            };
        }
        "scale" | "translate" if word(input, "none") => {
            style.moves[if name == "scale" { 2 } else { 0 }] = None;
        }
        "scale" => {
            let x = fraction(input, units)?;
            let y = input.try_parse(|input| fraction(input, units)).unwrap_or(x);
            style.moves[2] = Some(Transform::Matrix([x, 0.0, 0.0, y, 0.0, 0.0]));
        }
        "translate" => {
            let x = length(input, units)?;
            let y = input.try_parse(|input| length(input, units));
            style.moves[0] = Some(Transform::Move([x, y.unwrap_or(Length::ZERO)]));
        }
        "transform-origin" => {
            style.transform_origin = position(input, units)?;
            // A place in front of or behind the paper changes nothing.
            let _ = input.try_parse(|input| fixed(input, units));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn turned(degrees: f32) -> Transform {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Transform::Matrix([cos, sin, -sin, cos, 0.0, 0.0])
}

fn transform(input: &mut Parser, units: &Units) -> Parsed<Transform> {
    let name = input.expect_function()?.to_ascii_lowercase();
    input.parse_nested_block(|input| {
        let comma = |input: &mut Parser| input.try_parse(Parser::expect_comma).is_ok();
        let matrix = |x: [f32; 4]| Transform::Matrix([x[0], x[1], x[2], x[3], 0.0, 0.0]);
        Ok(match &*name {
            "translate" | "translate3d" => {
                let x = length(input, units)?;
                let y = match comma(input) {
                    true => length(input, units)?,
                    false => Length::ZERO,
                };
                if comma(input) {
                    length(input, units)?;
                }
                Transform::Move([x, y])
            }
            "translatex" => Transform::Move([length(input, units)?, Length::ZERO]),
            "translatey" => Transform::Move([Length::ZERO, length(input, units)?]),
            "translatez" => {
                length(input, units)?;
                Transform::Move([Length::ZERO; 2])
            }
            "scale" => {
                let x = fraction(input, units)?;
                let y = match comma(input) {
                    true => fraction(input, units)?,
                    false => x,
                };
                matrix([x, 0.0, 0.0, y])
            }
            "scalex" => matrix([fraction(input, units)?, 0.0, 0.0, 1.0]),
            "scaley" => matrix([1.0, 0.0, 0.0, fraction(input, units)?]),
            "rotate" | "rotatez" => turned(angle(input)?),
            "skew" => {
                let x = angle(input)?;
                let y = if comma(input) { angle(input)? } else { 0.0 };
                let [x, y] = [x, y].map(|angle| angle.to_radians().tan());
                matrix([1.0, y, x, 1.0])
            }
            "skewx" => matrix([1.0, 0.0, angle(input)?.to_radians().tan(), 1.0]),
            "skewy" => matrix([1.0, angle(input)?.to_radians().tan(), 0.0, 1.0]),
            "matrix" => {
                let all = input.parse_comma_separated(|input| number(input, units))?;
                match <[f32; 6]>::try_from(all) {
                    Ok(all) => Transform::Matrix(all),
                    Err(_) => return wrong(),
                }
            }
            _ => return wrong(),
        })
    })
}

fn shadow(input: &mut Parser, units: &Units) -> Parsed<Shadow> {
    let mut is_inside = word(input, "inset");
    let mut ink = input.try_parse(color).ok();
    is_inside |= word(input, "inset");
    let x = fixed(input, units)?;
    let y = fixed(input, units)?;
    let blur = input.try_parse(|input| fixed(input, units)).unwrap_or(0.0);
    let spread = input.try_parse(|input| fixed(input, units)).unwrap_or(0.0);
    is_inside |= word(input, "inset");
    if ink.is_none() {
        ink = input.try_parse(color).ok();
    }
    is_inside |= word(input, "inset");
    if blur < 0.0 {
        return wrong();
    }
    Ok(Shadow {
        color: ink.flatten(),
        offset: [x, y],
        blur,
        spread,
        is_inside,
    })
}

fn read_border(name: &str, input: &mut Parser, style: &mut Style, units: &Units) -> Parsed<bool> {
    const SIDES: [(&str, &[usize]); 7] = [
        ("top", &[0]),
        ("right", &[1]),
        ("bottom", &[2]),
        ("left", &[3]),
        ("block", &[0, 2]),
        ("inline", &[3, 1]),
        ("", &[0, 1, 2, 3]),
    ];
    match name {
        "border-collapse" => {
            let words = [("collapse", true), ("separate", false)];
            style.text.border_collapse = keyword(input, &words)?;
            return Ok(true);
        }
        "border-spacing" => {
            let x = fixed(input, units)?;
            let y = input.try_parse(|input| fixed(input, units)).unwrap_or(x);
            style.text.border_spacing = [x, y];
            return Ok(true);
        }
        "border-radius" => {
            let across = sides(input, |input| positive(input, units))?;
            let down = match input.try_parse(|input| input.expect_delim('/')) {
                Ok(()) => sides(input, |input| positive(input, units))?,
                Err(_) => across,
            };
            style.radius = [0, 1, 2, 3].map(|i| [across[i], down[i]]);
            return Ok(true);
        }
        "border-width" => {
            let all = sides(input, |input| line_width(input, units))?;
            (0..4).for_each(|i| style.border[i].width = all[i]);
            return Ok(true);
        }
        "border-style" => {
            let all = sides(input, |input| keyword(input, LINE_STYLES))?;
            (0..4).for_each(|i| style.border[i].style = all[i]);
            return Ok(true);
        }
        "border-color" => {
            let all = sides(input, color)?;
            (0..4).for_each(|i| style.border[i].color = all[i]);
            return Ok(true);
        }
        _ => {}
    }
    if let Some(corner) = name.strip_suffix("-radius") {
        let corner = match corner {
            "border-top-left" | "border-start-start" => 0,
            "border-top-right" | "border-start-end" => 1,
            "border-bottom-right" | "border-end-end" => 2,
            "border-bottom-left" | "border-end-start" => 3,
            _ => return Ok(false),
        };
        let x = positive(input, units)?;
        let y = input.try_parse(|input| positive(input, units));
        style.radius[corner] = [x, y.unwrap_or(x)];
        return Ok(true);
    }
    let rest = name.trim_start_matches("border").trim_start_matches('-');
    for (side, all) in SIDES {
        let Some(part) = rest.strip_prefix(side) else {
            continue;
        };
        match part {
            "" => {
                let own = border(input, units)?;
                all.iter().for_each(|i| style.border[*i] = own);
            }
            "-width" => {
                let own = line_width(input, units)?;
                all.iter().for_each(|i| style.border[*i].width = own);
            }
            "-style" => {
                let own = keyword(input, LINE_STYLES)?;
                all.iter().for_each(|i| style.border[*i].style = own);
            }
            "-color" => {
                let own = color(input)?;
                all.iter().for_each(|i| style.border[*i].color = own);
            }
            _ => continue,
        }
        return Ok(true);
    }
    Ok(false)
}

const BOX_PARTS: &[(&str, BoxPart)] = &[
    ("border-box", BoxPart::Border),
    ("padding-box", BoxPart::Padding),
    ("content-box", BoxPart::Content),
];

fn background_size(input: &mut Parser, units: &Units) -> Parsed<BackgroundSize> {
    let words = [
        ("cover", BackgroundSize::Cover),
        ("contain", BackgroundSize::Contain),
    ];
    if let Ok(size) = input.try_parse(|input| keyword(input, &words)) {
        return Ok(size);
    }
    let width = auto_length(input, units)?;
    let height = input.try_parse(|input| auto_length(input, units));
    Ok(match (width, height.unwrap_or(None)) {
        (None, None) => BackgroundSize::Auto,
        sides => BackgroundSize::Sides(sides.into()),
    })
}

fn background_repeat(input: &mut Parser) -> Parsed<[bool; 2]> {
    let words = [
        ("repeat", [true, true]),
        ("no-repeat", [false, false]),
        ("repeat-x", [true, false]),
        ("repeat-y", [false, true]),
        ("space", [true, true]),
        ("round", [true, true]),
    ];
    let first = keyword(input, &words)?;
    match input.try_parse(|input| keyword(input, &words)) {
        Ok(second) => Ok([first[0], second[1]]),
        Err(_) => Ok(first),
    }
}

fn read_background(
    name: &str,
    input: &mut Parser,
    style: &mut Style,
    units: &Units,
) -> Parsed<bool> {
    let optional_image = |input: &mut Parser| match word(input, "none") {
        true => Ok(None),
        false => image(input, units).map(Some),
    };
    match name {
        "background-color" => style.background_color = color(input)?,
        "background-image" => {
            let images = input.parse_comma_separated(optional_image)?;
            set_layers(style, images, true, |layer, image| layer.image = image);
        }
        "background-position" => {
            let all = input.parse_comma_separated(|input| position(input, units))?;
            set_layers(style, all, false, |layer, place| layer.position = place);
        }
        "background-size" => {
            let all = input.parse_comma_separated(|input| background_size(input, units))?;
            set_layers(style, all, false, |layer, size| layer.size = size);
        }
        "background-repeat" => {
            let all = input.parse_comma_separated(background_repeat)?;
            set_layers(style, all, false, |layer, repeats| layer.repeats = repeats);
        }
        "background-attachment" => {
            input.parse_comma_separated(|input| {
                keyword(input, &[("scroll", ()), ("local", ()), ("fixed", ())])
            })?;
        }
        "background-clip" => {
            style.background_clip = input.parse_comma_separated(|i| keyword(i, BOX_PARTS))?[0];
        }
        "background-origin" => {
            style.background_origin = input.parse_comma_separated(|i| keyword(i, BOX_PARTS))?[0];
        }
        "background" => {
            let mut own_color = Some(Color::NONE);
            let (mut origin, mut clip) = (BoxPart::Padding, BoxPart::Border);
            let mut count = 0;
            let layers = input.parse_comma_separated(|input| {
                let mut layer = Background::default();
                let mut parts = 0;
                count += 1;
                while !input.is_exhausted() {
                    if let Ok(image) = input.try_parse(|input| image(input, units)) {
                        layer.image = Some(image);
                    } else if word(input, "none")
                        || word(input, "scroll")
                        || word(input, "fixed")
                        || word(input, "local")
                    {
                    } else if let Ok(place) = input.try_parse(|input| position(input, units)) {
                        layer.position = place;
                        if input.try_parse(|input| input.expect_delim('/')).is_ok() {
                            layer.size = background_size(input, units)?;
                        }
                    } else if let Ok(repeats) = input.try_parse(background_repeat) {
                        layer.repeats = repeats;
                    } else if let Ok(part) = input.try_parse(|input| keyword(input, BOX_PARTS)) {
                        parts += 1;
                        if parts == 1 {
                            origin = part;
                        }
                        clip = part;
                    } else {
                        own_color = color(input)?;
                    }
                }
                Parsed::Ok(layer)
            })?;
            style.background_color = own_color;
            style.backgrounds = layers;
            style.backgrounds.retain(|layer| layer.image.is_some());
            (style.background_origin, style.background_clip) = (origin, clip);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Gives the images behind a box their values, which start again if there are fewer.
fn set_layers<T: Clone>(
    style: &mut Style,
    values: Vec<T>,
    are_images: bool,
    set: impl Fn(&mut Background, T),
) {
    let layers = &mut style.backgrounds;
    // Without images yet, the values wait for them.
    let count = match are_images {
        true => values.len(),
        false => layers.len().max(values.len()),
    };
    let last = layers.last().cloned().unwrap_or_default();
    layers.resize(count, last);
    for (layer, value) in layers.iter_mut().zip(values.iter().cycle()) {
        set(layer, value.clone());
    }
}

fn read_text(
    name: &str,
    input: &mut Parser,
    style: &mut Style,
    parent: &Style,
    units: &Units,
) -> Parsed<bool> {
    // Font sizes are relative to that of the parent.
    let outer = Units {
        em: parent.text.size,
        ..*units
    };
    let text = &mut style.text;
    match name {
        "color" => text.color = color(input)?.unwrap_or(parent.text.color),
        "font" => return font(input, style, parent, &outer),
        "font-family" => text.families = families(input)?,
        "font-size" => {
            (text.size, text.is_absolute_size) = font_size(input, &parent.text, &outer)?;
        }
        "font-weight" => text.weight = font_weight(input, parent.text.weight)?,
        "font-style" => text.italic = font_style(input)?,
        "font-stretch" => {
            if input.try_parse(Parser::expect_percentage).is_err() {
                input.expect_ident()?;
            }
        }
        "font-variant"
        | "font-variant-caps"
        | "font-variant-numeric"
        | "font-variant-ligatures" => {
            font_variant(name, input, text)?;
        }
        "font-kerning" => {
            let words = [("auto", 1), ("normal", 1), ("none", 0)];
            set_features(text, &[(*b"kern", keyword(input, &words)?)]);
        }
        "font-feature-settings" => {
            if word(input, "normal") {
                text.features = Rc::new([]);
                return Ok(true);
            }
            let all = input.parse_comma_separated(|input| {
                let tag = input.expect_string()?.to_string();
                let Ok(tag) = <[u8; 4]>::try_from(tag.as_bytes()) else {
                    return wrong();
                };
                let words = [("on", 1), ("off", 0)];
                let value = match input.try_parse(|input| keyword(input, &words)) {
                    Ok(value) => value,
                    Err(_) => match input.try_parse(Parser::expect_integer) {
                        Ok(value) => u32::try_from(value).unwrap_or(0),
                        Err(_) => 1,
                    },
                };
                Ok((tag, value))
            })?;
            set_features(text, &all);
        }
        "line-height" => text.line_height = line_height(input, units)?,
        "letter-spacing" | "word-spacing" => {
            let space = match word(input, "normal") {
                true => 0.0,
                false => length(input, units)?.at(units.em),
            };
            match name {
                "letter-spacing" => text.letter_spacing = space,
                _ => text.word_spacing = space,
            }
        }
        "text-align" => {
            // What the old attribute `align` means, which also moves boxes.
            let words = [
                ("-webkit-left", TextAlign::Left),
                ("-webkit-right", TextAlign::Right),
                ("-webkit-center", TextAlign::Center),
            ];
            let old = input.try_parse(|input| keyword(input, &words));
            text.moves_boxes = old.is_ok();
            text.align = old.or_else(|_| text_align(input))?;
        }
        "text-align-last" => {
            text.align_last = match word(input, "auto") {
                true => None,
                false => Some(text_align(input)?),
            };
        }
        "text-indent" => text.indent = length(input, units)?,
        "text-transform" => {
            let words = [
                ("none", TextTransform::None),
                ("uppercase", TextTransform::Uppercase),
                ("lowercase", TextTransform::Lowercase),
                ("capitalize", TextTransform::Capitalize),
            ];
            text.transform = keyword(input, &words)?;
        }
        "white-space" => {
            let words = [
                ("normal", WhiteSpace::Normal),
                ("nowrap", WhiteSpace::NoWrap),
                ("pre", WhiteSpace::Pre),
                ("pre-wrap", WhiteSpace::PreWrap),
                ("break-spaces", WhiteSpace::PreWrap),
                ("pre-line", WhiteSpace::PreLine),
            ];
            text.white_space = keyword(input, &words)?;
        }
        "text-wrap" | "text-wrap-mode" => {
            let words = [
                ("wrap", true),
                ("balance", true),
                ("pretty", true),
                ("stable", true),
                ("auto", true),
                ("nowrap", false),
            ];
            text.white_space = match (keyword(input, &words)?, text.white_space) {
                (true, WhiteSpace::NoWrap) => WhiteSpace::Normal,
                (true, WhiteSpace::Pre) => WhiteSpace::PreWrap,
                (false, WhiteSpace::PreWrap | WhiteSpace::PreLine) => WhiteSpace::Pre,
                (false, WhiteSpace::Normal) => WhiteSpace::NoWrap,
                (_, own) => own,
            };
        }
        "overflow-wrap" => {
            let words = [
                ("normal", WordBreak::Never),
                ("break-word", WordBreak::IfNeeded),
                ("anywhere", WordBreak::Anywhere),
            ];
            let own = keyword(input, &words)?;
            if text.word_break != WordBreak::Always {
                text.word_break = own;
            }
        }
        "word-break" => {
            let words = [
                ("normal", WordBreak::Never),
                ("keep-all", WordBreak::Never),
                ("auto-phrase", WordBreak::Never),
                ("break-all", WordBreak::Always),
                ("break-word", WordBreak::Anywhere),
            ];
            let own = keyword(input, &words)?;
            if own != WordBreak::Never || text.word_break == WordBreak::Always {
                text.word_break = own;
            }
        }
        "line-break" => {
            if word(input, "anywhere") {
                text.word_break = WordBreak::Always;
            } else {
                input.expect_ident()?;
            }
        }
        "hyphens" => {
            let words = [
                ("none", Hyphens::None),
                ("manual", Hyphens::Manual),
                ("auto", Hyphens::Auto),
            ];
            text.hyphens = keyword(input, &words)?;
        }
        "tab-size" => {
            text.tab_size = match input.try_parse(|input| number(input, units)) {
                Ok(count) => count.max(0.0),
                // In fonts whose blanks are a quarter of the size wide.
                Err(_) => fixed(input, units)?.max(0.0) / (units.em / 4.0).max(0.01),
            };
        }
        "direction" => text.rtl = keyword(input, &[("ltr", false), ("rtl", true)])?,
        "unicode-bidi" => {
            if !word(input, "normal") && !word(input, "embed") && !word(input, "isolate") {
                return wrong();
            }
        }
        "visibility" => {
            let words = [("visible", true), ("hidden", false), ("collapse", false)];
            text.visible = keyword(input, &words)?;
        }
        "list-style-type" => text.list_style = list_style(input)?,
        "list-style-position" => {
            text.list_inside = keyword(input, &[("inside", true), ("outside", false)])?;
        }
        "list-style-image" => text.list_image = list_image(input)?,
        "list-style" => {
            text.list_style = ListStyle::Disc;
            text.list_inside = false;
            text.list_image = None;
            while !input.is_exhausted() {
                let words = [("inside", true), ("outside", false)];
                if let Ok(inside) = input.try_parse(|input| keyword(input, &words)) {
                    text.list_inside = inside;
                } else if let Ok(own) = input.try_parse(list_style) {
                    text.list_style = own;
                } else {
                    text.list_image = list_image(input)?;
                }
            }
        }
        "quotes" => {
            if word(input, "auto") {
                text.quotes = None;
                return Ok(true);
            }
            let mut all = Vec::new();
            if !word(input, "none") {
                while !input.is_exhausted() {
                    let opening = input.expect_string()?.to_string();
                    all.push((opening, input.expect_string()?.to_string()));
                }
            }
            text.quotes = Some(all.into());
        }
        "caption-side" => {
            text.caption_below = keyword(input, &[("top", false), ("bottom", true)])?;
        }
        "empty-cells" => {
            text.hides_empty_cells = keyword(input, &[("show", false), ("hide", true)])?;
        }
        "orphans" | "widows" => {
            let count = usize::try_from(input.expect_integer()?).unwrap_or(0);
            if count == 0 {
                return wrong();
            }
            match name {
                "orphans" => text.orphans = count,
                _ => text.widows = count,
            }
        }
        "text-overflow" => {
            style.ellipsis = keyword(input, &[("clip", false), ("ellipsis", true)])?;
        }
        "text-decoration-line" => style.decoration_places = decoration_places(input)?,
        "text-decoration-style" => style.decoration_style = keyword(input, DECORATION_STYLES)?,
        "text-decoration-color" => style.decoration_color = color(input)?,
        "text-decoration-thickness" => style.decoration_width = decoration_width(input, units)?,
        "text-underline-offset" => {
            style.decoration_offset = auto_length(input, units)?.map(|own| own.at(units.em));
        }
        "text-decoration" => {
            style.decoration_places.clear();
            style.decoration_style = LineStyle::Solid;
            style.decoration_color = None;
            style.decoration_width = None;
            while !input.is_exhausted() {
                if let Ok(places) = input.try_parse(decoration_places) {
                    style.decoration_places = places;
                } else if let Ok(own) = input.try_parse(|input| keyword(input, DECORATION_STYLES)) {
                    style.decoration_style = own;
                } else if let Ok(width) = input.try_parse(|input| decoration_width(input, units)) {
                    style.decoration_width = width;
                } else {
                    style.decoration_color = color(input)?;
                }
            }
        }
        "content" => style.content = content(input)?,
        "string-set" => style.string_set = string_set(input)?,
        "counter-reset" => style.counter_reset = counters(input, 0)?,
        "counter-set" => style.counter_set = counters(input, 0)?,
        "counter-increment" => style.counter_increment = counters(input, 1)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn text_align(input: &mut Parser) -> Parsed<TextAlign> {
    let words = [
        ("start", TextAlign::Start),
        ("end", TextAlign::End),
        ("left", TextAlign::Left),
        ("right", TextAlign::Right),
        ("center", TextAlign::Center),
        ("justify", TextAlign::Justify),
    ];
    keyword(input, &words)
}

fn line_height(input: &mut Parser, units: &Units) -> Parsed<LineHeight> {
    if word(input, "normal") {
        return Ok(LineHeight::Normal);
    }
    if let Ok(number) = input.try_parse(|input| number(input, units)) {
        return match number < 0.0 {
            true => wrong(),
            false => Ok(LineHeight::Number(number)),
        };
    }
    let height = positive(input, units)?.at(units.em);
    Ok(LineHeight::Px(height))
}

fn families(input: &mut Parser) -> Parsed<Rc<[Family]>> {
    let all = input.parse_comma_separated(|input| {
        if let Ok(name) = input.try_parse(Parser::expect_string_cloned) {
            return Parsed::Ok(Family::Named(name.to_string()));
        }
        let mut name = input.expect_ident()?.to_string();
        while let Ok(part) = input.try_parse(Parser::expect_ident_cloned) {
            name.push(' ');
            name.push_str(&part);
        }
        Ok(match &*name.to_ascii_lowercase() {
            "serif" | "ui-serif" | "math" => Family::Serif,
            "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" => {
                Family::System
            }
            "sans-serif" | "ui-rounded" | "cursive" | "fantasy" | "emoji" => Family::Sans,
            "monospace" | "ui-monospace" => Family::Mono,
            _ => Family::Named(name),
        })
    })?;
    Ok(all.into())
}

/// Reads a font size, and whether it does not depend on that of the browser.
fn font_size(input: &mut Parser, parent: &Text, outer: &Units) -> Parsed<(f32, bool)> {
    let is_absolute = parent.is_absolute_size;
    let parent = parent.size;
    let words = [
        ("xx-small", 9.0),
        ("x-small", 10.0),
        ("small", 13.0),
        ("medium", 16.0),
        ("large", 18.0),
        ("x-large", 24.0),
        ("xx-large", 32.0),
        ("xxx-large", 48.0),
        ("smaller", parent / 1.2),
        ("larger", parent * 1.2),
    ];
    if let Ok(size) = input.try_parse(|input| keyword(input, &words)) {
        return Ok((
            size,
            is_absolute && (size == parent / 1.2 || size == parent * 1.2),
        ));
    }
    let is_relative = {
        let start = input.state();
        let is_relative = match input.next() {
            Ok(Token::Percentage { .. }) => true,
            Ok(Token::Dimension { unit, .. }) => {
                matches!(&*unit.to_ascii_lowercase(), "em" | "ex" | "ch" | "rem")
            }
            _ => false,
        };
        input.reset(&start);
        is_relative
    };
    let size = positive(input, outer)?.at(parent).max(0.0);
    Ok((size, is_absolute || !is_relative))
}

fn font_weight(input: &mut Parser, parent: u16) -> Parsed<u16> {
    let bolder = match parent {
        0..350 => 400,
        350..550 => 700,
        _ => parent.max(900),
    };
    let lighter = match parent {
        0..100 => parent,
        100..550 => 100,
        550..750 => 400,
        _ => 700,
    };
    let words = [
        ("normal", 400),
        ("bold", 700),
        ("bolder", bolder),
        ("lighter", lighter),
    ];
    if let Ok(weight) = input.try_parse(|input| keyword(input, &words)) {
        return Ok(weight);
    }
    let weight = input.expect_number()?;
    match (1.0..=1000.0).contains(&weight) {
        true => Ok(weight as u16),
        false => wrong(),
    }
}

fn font_style(input: &mut Parser) -> Parsed<bool> {
    let words = [("normal", false), ("italic", true), ("oblique", true)];
    let italic = keyword(input, &words)?;
    if italic {
        let _ = input.try_parse(angle);
    }
    Ok(italic)
}

fn font(input: &mut Parser, style: &mut Style, parent: &Style, outer: &Units) -> Parsed<bool> {
    let text = &mut style.text;
    let (mut italic, mut weight, mut small_caps) = (false, 400, false);
    let (size, is_absolute_size) = loop {
        if word(input, "normal") {
        } else if let Ok(own) = input.try_parse(font_style) {
            italic = own;
        } else if let Ok(own) = input.try_parse(|input| font_weight(input, parent.text.weight)) {
            weight = own;
        } else if word(input, "small-caps") {
            small_caps = true;
        } else if input
            .try_parse(|input| {
                let words = ["condensed", "expanded", "semi-condensed", "semi-expanded"];
                keyword(input, &words.map(|word| (word, ())))
            })
            .is_err()
        {
            break font_size(input, &parent.text, outer)?;
        }
    };
    let units = Units { em: size, ..*outer };
    let line_height = match input.try_parse(|input| input.expect_delim('/')) {
        Ok(()) => line_height(input, &units)?,
        Err(_) => LineHeight::Normal,
    };
    text.families = families(input)?;
    text.italic = italic;
    text.weight = weight;
    text.small_caps = small_caps;
    text.features = Rc::new([]);
    text.size = size;
    text.is_absolute_size = is_absolute_size;
    text.line_height = line_height;
    Ok(true)
}

fn set_features(text: &mut Text, new: &[([u8; 4], u32)]) {
    let is_new = |tag: &[u8; 4]| new.iter().any(|(own, _)| own == tag);
    let old = text.features.iter().filter(|(tag, _)| !is_new(tag));
    text.features = old.chain(new).copied().collect();
}

fn font_variant(name: &str, input: &mut Parser, text: &mut Text) -> Parsed<()> {
    const NUMBERS: [&[u8; 4]; 8] = [
        b"tnum", b"pnum", b"lnum", b"onum", b"zero", b"ordn", b"frac", b"afrc",
    ];
    if name != "font-variant-caps" {
        // The property says everything, so what it leaves out is as usual.
        let is_own = |tag: &[u8; 4]| NUMBERS.contains(&tag) == (name == "font-variant-numeric");
        let old = text.features.iter();
        text.features = match name {
            "font-variant" => Rc::new([]),
            _ => old.filter(|(tag, _)| !is_own(tag)).copied().collect(),
        };
    }
    if name == "font-variant" || name == "font-variant-caps" {
        text.small_caps = false;
    }
    while !input.is_exhausted() {
        let own: &[([u8; 4], u32)] = match &*input.expect_ident()?.to_ascii_lowercase() {
            "normal" => &[],
            "none" | "no-common-ligatures" => &[(*b"liga", 0), (*b"clig", 0)],
            "small-caps" | "all-small-caps" => {
                text.small_caps = true;
                &[]
            }
            "tabular-nums" => &[(*b"tnum", 1)],
            "proportional-nums" => &[(*b"pnum", 1)],
            "lining-nums" => &[(*b"lnum", 1)],
            "oldstyle-nums" => &[(*b"onum", 1)],
            "slashed-zero" => &[(*b"zero", 1)],
            "ordinal" => &[(*b"ordn", 1)],
            "diagonal-fractions" => &[(*b"frac", 1)],
            "stacked-fractions" => &[(*b"afrc", 1)],
            "common-ligatures" => &[(*b"liga", 1), (*b"clig", 1)],
            "discretionary-ligatures" => &[(*b"dlig", 1)],
            _ => return wrong(),
        };
        set_features(text, own);
    }
    Ok(())
}

fn list_style(input: &mut Parser) -> Parsed<ListStyle> {
    if let Ok(text) = input.try_parse(Parser::expect_string_cloned) {
        return Ok(ListStyle::Text(text.to_string()));
    }
    Ok(match &*input.expect_ident()?.to_ascii_lowercase() {
        "none" => ListStyle::None,
        "disc" => ListStyle::Disc,
        "circle" => ListStyle::Circle,
        "square" => ListStyle::Square,
        "decimal" => ListStyle::Decimal,
        "decimal-leading-zero" => ListStyle::DecimalZero,
        "lower-alpha" | "lower-latin" => ListStyle::LowerAlpha,
        "upper-alpha" | "upper-latin" => ListStyle::UpperAlpha,
        "lower-roman" => ListStyle::LowerRoman,
        "upper-roman" => ListStyle::UpperRoman,
        "lower-greek" => ListStyle::LowerGreek,
        _ => return wrong(),
    })
}

fn list_image(input: &mut Parser) -> Parsed<Option<Rc<str>>> {
    match word(input, "none") {
        true => Ok(None),
        false => Ok(Some(Rc::from(&*input.expect_url()?))),
    }
}

fn decoration_places(input: &mut Parser) -> Parsed<Vec<DecorationPlace>> {
    if word(input, "none") {
        return Ok(Vec::new());
    }
    let words = [
        ("underline", DecorationPlace::Under),
        ("overline", DecorationPlace::Over),
        ("line-through", DecorationPlace::Through),
    ];
    let mut places = vec![keyword(input, &words)?];
    while let Ok(place) = input.try_parse(|input| keyword(input, &words)) {
        places.push(place);
    }
    Ok(places)
}

fn decoration_width(input: &mut Parser, units: &Units) -> Parsed<Option<f32>> {
    if word(input, "auto") || word(input, "from-font") {
        return Ok(None);
    }
    Ok(Some(positive(input, units)?.at(units.em)))
}

fn counters(input: &mut Parser, usual: i32) -> Parsed<Vec<(String, i32)>> {
    let mut all = Vec::new();
    if word(input, "none") {
        return Ok(all);
    }
    while !input.is_exhausted() {
        let name = input.expect_ident()?.to_string();
        let value = input.try_parse(Parser::expect_integer).unwrap_or(usual);
        all.push((name, value));
    }
    Ok(all)
}

/// Reads the target of a function such as `target-counter`: `attr(href)` or an address.
fn target(input: &mut Parser) -> Parsed<String> {
    if let Ok(address) = input.try_parse(Parser::expect_url_or_string) {
        return Ok(address.to_string());
    }
    input.expect_function_matching("attr")?;
    input.parse_nested_block(|input| {
        let name = input.expect_ident()?.to_string();
        // The kind of its value, which style sheets for other programs name.
        let _ = word(input, "url");
        // An attribute cannot have this sign in its name.
        Ok(format!("@{name}"))
    })
}

fn content(input: &mut Parser) -> Parsed<Option<Vec<ContentPart>>> {
    if word(input, "none") || word(input, "normal") {
        return Ok(None);
    }
    let mut parts = Vec::new();
    while !input.is_exhausted() {
        // What comes after it is only for screen readers.
        if input.try_parse(|input| input.expect_delim('/')).is_ok() {
            while input.next().is_ok() {}
            break;
        }
        parts.push(content_part(input)?);
    }
    Ok(Some(parts))
}

fn content_part(input: &mut Parser) -> Parsed<ContentPart> {
    let token = input.next()?.clone();
    let quote = |opens: bool, shows: bool| ContentPart::Quote { opens, shows };
    Ok(match token {
        Token::QuotedString(text) => ContentPart::Text(text.to_string()),
        Token::UnquotedUrl(url) => ContentPart::Image(url.to_string()),
        Token::Ident(name) => match &*name.to_ascii_lowercase() {
            "open-quote" => quote(true, true),
            "close-quote" => quote(false, true),
            "no-open-quote" => quote(true, false),
            "no-close-quote" => quote(false, false),
            _ => return wrong(),
        },
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            input.parse_nested_block(|input| content_function(&name, input))?
        }
        _ => return wrong(),
    })
}

fn string_set(input: &mut Parser) -> Parsed<Vec<(String, Vec<ContentPart>)>> {
    if word(input, "none") {
        return Ok(Vec::new());
    }
    input.parse_comma_separated(|input| {
        let name = input.expect_ident()?.to_string();
        let mut parts = Vec::new();
        while !input.is_exhausted() {
            parts.push(content_part(input)?);
        }
        if parts.is_empty() {
            wrong()
        } else {
            Ok((name, parts))
        }
    })
}

fn content_function(name: &str, input: &mut Parser) -> Parsed<ContentPart> {
    let style = |input: &mut Parser| match input.try_parse(Parser::expect_comma) {
        Ok(()) => list_style(input),
        Err(_) => Ok(ListStyle::Decimal),
    };
    Ok(match name {
        "url" => ContentPart::Image(input.expect_string()?.to_string()),
        "attr" => ContentPart::Attribute(input.expect_ident()?.to_string()),
        "counter" => {
            let counter = input.expect_ident()?.to_string();
            ContentPart::Counter(counter, style(input)?)
        }
        "counters" => {
            let counter = input.expect_ident()?.to_string();
            input.expect_comma()?;
            let between = input.expect_string()?.to_string();
            ContentPart::Counters(counter, between, style(input)?)
        }
        "target-counter" => {
            let target = target(input)?;
            input.expect_comma()?;
            input.expect_ident_matching("page")?;
            ContentPart::PageOf(target)
        }
        "target-text" => ContentPart::TextOf(target(input)?),
        "content" => match input.is_exhausted() || word(input, "text") {
            true => ContentPart::Own,
            false => return wrong(),
        },
        "string" => {
            let name = input.expect_ident()?.to_string();
            let words = [
                ("first", Stored::First),
                ("last", Stored::Last),
                ("start", Stored::Start),
                ("first-except", Stored::FirstExcept),
            ];
            let which = match input.try_parse(Parser::expect_comma) {
                Ok(()) => keyword(input, &words)?,
                Err(_) => Stored::First,
            };
            ContentPart::Stored(name, which)
        }
        "leader" => {
            let words = [("dotted", ". "), ("solid", "_"), ("space", " ")];
            let text = match input.try_parse(|input| keyword(input, &words)) {
                Ok(text) => text.to_owned(),
                Err(_) => input.expect_string()?.to_string(),
            };
            if text.is_empty() {
                return wrong();
            }
            ContentPart::Leader(text)
        }
        _ => return wrong(),
    })
}

fn read_container(
    name: &str,
    input: &mut Parser,
    style: &mut Style,
    units: &Units,
) -> Parsed<bool> {
    const DIRECTIONS: [(&str, FlexDirection); 4] = [
        ("row", FlexDirection::Row),
        ("column", FlexDirection::Column),
        ("row-reverse", FlexDirection::RowReverse),
        ("column-reverse", FlexDirection::ColumnReverse),
    ];
    const WRAPS: [(&str, FlexWrap); 3] = [
        ("nowrap", FlexWrap::NoWrap),
        ("wrap", FlexWrap::Wrap),
        ("wrap-reverse", FlexWrap::WrapReverse),
    ];
    match name {
        "flex-direction" => style.flex_direction = keyword(input, &DIRECTIONS)?,
        "flex-wrap" => style.flex_wrap = keyword(input, &WRAPS)?,
        "flex-flow" => {
            style.flex_direction = FlexDirection::Row;
            style.flex_wrap = FlexWrap::NoWrap;
            while !input.is_exhausted() {
                if let Ok(direction) = input.try_parse(|input| keyword(input, &DIRECTIONS)) {
                    style.flex_direction = direction;
                } else {
                    style.flex_wrap = keyword(input, &WRAPS)?;
                }
            }
        }
        "flex-grow" => style.flex_grow = number(input, units)?.max(0.0),
        "flex-shrink" => style.flex_shrink = number(input, units)?.max(0.0),
        "flex-basis" => style.flex_basis = flex_basis(input, units)?,
        "flex" => {
            if word(input, "none") {
                (style.flex_grow, style.flex_shrink) = (0.0, 0.0);
                style.flex_basis = Some(Size::Auto);
                return Ok(true);
            }
            let (mut grow, mut shrink, mut basis) = (None, None, None);
            while !input.is_exhausted() {
                if grow.is_none()
                    && let Ok(own) = input.try_parse(|input| number(input, units))
                {
                    grow = Some(own.max(0.0));
                    let own = input.try_parse(|input| number(input, units));
                    shrink = own.ok().map(|own| own.max(0.0));
                } else if basis.is_none() {
                    basis = Some(flex_basis(input, units)?);
                } else {
                    return wrong();
                }
            }
            let is_auto = grow.is_none() && basis == Some(Some(Size::Auto));
            style.flex_grow = grow.unwrap_or(1.0);
            style.flex_shrink = shrink.unwrap_or(1.0);
            // A percentage, so that columns without a height have their own.
            let zero = Some(Size::Length(Length::fraction(0.0)));
            style.flex_basis = if is_auto {
                Some(Size::Auto)
            } else {
                basis.unwrap_or(zero)
            };
        }
        "order" => style.order = input.expect_integer()?,
        "align-items" => style.align_items = align(input)?.unwrap_or(AlignItems::NORMAL),
        "align-self" => style.align_self = align(input)?,
        "justify-items" => style.justify_items = align(input)?.unwrap_or(AlignItems::NORMAL),
        "justify-self" => style.justify_self = align(input)?,
        "align-content" => style.align_content = distribute(input)?,
        "justify-content" => style.justify_content = distribute(input)?,
        "place-items" => {
            let first = align(input)?.unwrap_or(AlignItems::NORMAL);
            style.align_items = first;
            style.justify_items = match input.is_exhausted() {
                true => first,
                false => align(input)?.unwrap_or(AlignItems::NORMAL),
            };
        }
        "place-self" => {
            let first = align(input)?;
            style.align_self = first;
            style.justify_self = if input.is_exhausted() {
                first
            } else {
                align(input)?
            };
        }
        "place-content" => {
            let first = distribute(input)?;
            style.align_content = first;
            style.justify_content = match input.is_exhausted() {
                true => first,
                false => distribute(input)?,
            };
        }
        "gap" | "grid-gap" => {
            let gap = |input: &mut Parser| match word(input, "normal") {
                true => Ok(None),
                false => positive(input, units).map(Some),
            };
            let rows = gap(input)?;
            style.gap = [input.try_parse(gap).unwrap_or(rows), rows];
        }
        "column-gap" | "row-gap" => {
            let own = match word(input, "normal") {
                true => None,
                false => Some(positive(input, units)?),
            };
            style.gap[usize::from(name == "row-gap")] = own;
        }
        "columns" => {
            let own = &mut style.columns;
            (own.width, own.count) = (None, None);
            while !input.is_exhausted() {
                if word(input, "auto") {
                    continue;
                }
                match input.try_parse(|input| column_count(input)) {
                    Ok(count) if own.count.is_none() => own.count = Some(count),
                    Err(_) if own.width.is_none() => own.width = Some(fixed(input, units)?),
                    _ => return wrong(),
                }
            }
        }
        "column-width" => {
            style.columns.width = match word(input, "auto") {
                true => None,
                false => Some(fixed(input, units)?),
            };
        }
        "column-count" => {
            style.columns.count = match word(input, "auto") {
                true => None,
                false => Some(column_count(input)?),
            };
        }
        "column-rule" => style.columns.rule = border(input, units)?,
        "column-rule-width" => style.columns.rule.width = line_width(input, units)?,
        "column-rule-style" => style.columns.rule.style = keyword(input, LINE_STYLES)?,
        "column-rule-color" => style.columns.rule.color = color(input)?,
        "column-fill" => {
            let words = [("balance", false), ("balance-all", false), ("auto", true)];
            style.columns.fills_first = keyword(input, &words)?;
        }
        "column-span" => {
            style.spans_columns = keyword(input, &[("none", false), ("all", true)])?;
        }
        "table-layout" => {
            style.fixed_table = keyword(input, &[("fixed", true), ("auto", false)])?;
        }
        "grid-template-columns" => style.grid_columns = tracks(input, units)?,
        "grid-template-rows" => style.grid_rows = tracks(input, units)?,
        "grid-template-areas" => style.grid_areas = areas(input)?,
        "grid-template" => {
            style.grid_areas = None;
            let rows = input.try_parse(|input| {
                let rows = tracks(input, units)?;
                match input.is_exhausted() {
                    true => Parsed::Ok(rows),
                    false => {
                        input.expect_delim('/')?;
                        Ok(rows)
                    }
                }
            });
            match rows {
                Ok(rows) => {
                    style.grid_rows = rows;
                    style.grid_columns = match input.is_exhausted() {
                        true => Tracks::default(),
                        false => tracks(input, units)?,
                    };
                }
                Err(_) => areas_with_tracks(input, style, units)?,
            }
        }
        "grid-auto-columns" => style.grid_auto_columns = track_list(input, units)?,
        "grid-auto-rows" => style.grid_auto_rows = track_list(input, units)?,
        "grid-auto-flow" => {
            let dense = word(input, "dense");
            let words = [("row", false), ("column", true)];
            let own = input.try_parse(|input| keyword(input, &words));
            if own.is_err() && !dense {
                return wrong();
            }
            let dense = dense || word(input, "dense");
            style.grid_auto_flow = match (own.unwrap_or(false), dense) {
                (false, false) => GridAutoFlow::Row,
                (true, false) => GridAutoFlow::Column,
                (false, true) => GridAutoFlow::RowDense,
                (true, true) => GridAutoFlow::ColumnDense,
            };
        }
        "grid-column-start" => style.grid_column[0] = grid_line(input)?,
        "grid-column-end" => style.grid_column[1] = grid_line(input)?,
        "grid-row-start" => style.grid_row[0] = grid_line(input)?,
        "grid-row-end" => style.grid_row[1] = grid_line(input)?,
        "grid-column" | "grid-row" => {
            let first = grid_line(input)?;
            let second = match input.try_parse(|input| input.expect_delim('/')) {
                Ok(()) => grid_line(input)?,
                Err(_) => other_line(&first),
            };
            match name {
                "grid-column" => style.grid_column = [first, second],
                _ => style.grid_row = [first, second],
            }
        }
        "grid-area" => {
            let mut all = vec![grid_line(input)?];
            while input.try_parse(|input| input.expect_delim('/')).is_ok() {
                all.push(grid_line(input)?);
            }
            let row = all[0].clone();
            let column = all.get(1).cloned().unwrap_or_else(|| other_line(&row));
            let row_end = all.get(2).cloned().unwrap_or_else(|| other_line(&row));
            let column_end = all.get(3).cloned();
            let column_end = column_end.unwrap_or_else(|| other_line(&column));
            style.grid_row = [row, row_end];
            style.grid_column = [column, column_end];
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The end of an area in a grid if only its start is given.
fn other_line(first: &GridPlacement<String>) -> GridPlacement<String> {
    match first {
        GridPlacement::NamedLine(..) => first.clone(),
        _ => GridPlacement::Auto,
    }
}

fn flex_basis(input: &mut Parser, units: &Units) -> Parsed<Option<Size>> {
    match word(input, "content") {
        true => Ok(None),
        false => size(input, units).map(Some),
    }
}

fn safety(input: &mut Parser) -> AlignmentSafety {
    let words = [
        ("safe", AlignmentSafety::Safe),
        ("unsafe", AlignmentSafety::Unsafe),
    ];
    let own = input.try_parse(|input| keyword(input, &words));
    own.unwrap_or(AlignmentSafety::Default)
}

fn align(input: &mut Parser) -> Parsed<Option<AlignItems>> {
    use AlignItemsKeyword as Word;
    if word(input, "auto") || word(input, "legacy") {
        return Ok(None);
    }
    let safety = safety(input);
    let _ = word(input, "first");
    let words = [
        ("normal", Word::Normal),
        ("stretch", Word::Stretch),
        ("start", Word::Start),
        ("end", Word::End),
        ("flex-start", Word::FlexStart),
        ("flex-end", Word::FlexEnd),
        ("self-start", Word::SelfStart),
        ("self-end", Word::SelfEnd),
        ("left", Word::Start),
        ("right", Word::End),
        ("center", Word::Center),
        ("baseline", Word::Baseline),
    ];
    let keyword = keyword(input, &words)?;
    Ok(Some(AlignItems { keyword, safety }))
}

fn distribute(input: &mut Parser) -> Parsed<AlignContent> {
    use AlignContentKeyword as Word;
    let safety = safety(input);
    let words = [
        ("normal", Word::Normal),
        ("stretch", Word::Stretch),
        ("start", Word::Start),
        ("end", Word::End),
        ("left", Word::Start),
        ("right", Word::End),
        ("flex-start", Word::FlexStart),
        ("flex-end", Word::FlexEnd),
        ("center", Word::Center),
        ("space-between", Word::SpaceBetween),
        ("space-around", Word::SpaceAround),
        ("space-evenly", Word::SpaceEvenly),
        ("baseline", Word::Start),
    ];
    let keyword = keyword(input, &words)?;
    Ok(AlignContent { keyword, safety })
}

/// A length as Taffy takes it in tracks, which have no formulas here.
fn track_length(input: &mut Parser, units: &Units) -> Parsed<LengthPercentage> {
    match positive(input, units)?.as_linear() {
        Some(Linear { px, fraction: 0.0 }) => Ok(LengthPercentage::length(px)),
        Some(Linear { px: 0.0, fraction }) => Ok(LengthPercentage::percent(fraction)),
        _ => wrong(),
    }
}

fn track_size(input: &mut Parser, units: &Units) -> Parsed<TrackSizingFunction> {
    let least = |input: &mut Parser| -> Parsed<MinTrackSizingFunction> {
        let words = [
            ("auto", MinTrackSizingFunction::auto()),
            ("min-content", MinTrackSizingFunction::min_content()),
            ("max-content", MinTrackSizingFunction::max_content()),
        ];
        match input.try_parse(|input| keyword(input, &words)) {
            Ok(size) => Ok(size),
            Err(_) => Ok(track_length(input, units)?.into()),
        }
    };
    let most = |input: &mut Parser| -> Parsed<MaxTrackSizingFunction> {
        let words = [
            ("auto", MaxTrackSizingFunction::auto()),
            ("min-content", MaxTrackSizingFunction::min_content()),
            ("max-content", MaxTrackSizingFunction::max_content()),
        ];
        if let Ok(size) = input.try_parse(|input| keyword(input, &words)) {
            return Ok(size);
        }
        let part = input.try_parse(|input| match input.next()? {
            Token::Dimension { value, unit, .. }
                if unit.eq_ignore_ascii_case("fr") && *value >= 0.0 =>
            {
                Ok(*value)
            }
            _ => wrong(),
        });
        match part {
            Ok(part) => Ok(MaxTrackSizingFunction::fr(part)),
            Err(_) => Ok(track_length(input, units)?.into()),
        }
    };
    let own = input.try_parse(|input| {
        let name = input.expect_function()?.to_ascii_lowercase();
        input.parse_nested_block(|input| match &*name {
            "minmax" => {
                let least = least(input)?;
                input.expect_comma()?;
                Ok(minmax(least, most(input)?))
            }
            "fit-content" => {
                let limit = track_length(input, units)?;
                Ok(taffy::style_helpers::fit_content(limit))
            }
            _ => wrong(),
        })
    });
    if let Ok(own) = own {
        return Ok(own);
    }
    let start = input.state();
    let most = most(input)?;
    if most.is_fr() {
        return Ok(minmax(MinTrackSizingFunction::auto(), most));
    }
    input.reset(&start);
    Ok(minmax(least(input)?, most))
}

fn line_names(input: &mut Parser) -> Vec<String> {
    let read = |input: &mut Parser| -> Parsed<Vec<String>> {
        input.expect_square_bracket_block()?;
        input.parse_nested_block(|input| {
            let mut names = Vec::new();
            while !input.is_exhausted() {
                names.push(input.expect_ident()?.to_string());
            }
            Ok(names)
        })
    };
    input.try_parse(read).unwrap_or_default()
}

fn track_list(input: &mut Parser, units: &Units) -> Parsed<Vec<TrackSizingFunction>> {
    let mut all = vec![track_size(input, units)?];
    while let Ok(size) = input.try_parse(|input| track_size(input, units)) {
        all.push(size);
    }
    Ok(all)
}

fn tracks(input: &mut Parser, units: &Units) -> Parsed<Tracks> {
    let mut own = Tracks::default();
    if word(input, "none") {
        return Ok(own);
    }
    loop {
        own.names.push(line_names(input));
        let repeated = input.try_parse(|input| {
            input.expect_function_matching("repeat")?;
            input.parse_nested_block(|input| repetition(input, units))
        });
        if let Ok(repetition) = repeated {
            own.tracks.push(GridTemplateComponent::Repeat(repetition));
        } else if let Ok(size) = input.try_parse(|input| track_size(input, units)) {
            own.tracks.push(GridTemplateComponent::Single(size));
        } else {
            break;
        }
    }
    match own.tracks.is_empty() {
        true => wrong(),
        false => Ok(own),
    }
}

fn repetition(input: &mut Parser, units: &Units) -> Parsed<GridTemplateRepetition<String>> {
    let words = [
        ("auto-fill", RepetitionCount::AutoFill),
        ("auto-fit", RepetitionCount::AutoFit),
    ];
    let count = match input.try_parse(|input| keyword(input, &words)) {
        Ok(count) => count,
        // More would only cost time.
        Err(_) => match u16::try_from(input.expect_integer()?) {
            Ok(count @ 1..=1000) => RepetitionCount::Count(count),
            _ => return wrong(),
        },
    };
    input.expect_comma()?;
    let mut tracks = Vec::new();
    let mut names = vec![line_names(input)];
    while !input.is_exhausted() {
        tracks.push(track_size(input, units)?);
        names.push(line_names(input));
    }
    if tracks.is_empty() {
        return wrong();
    }
    Ok(GridTemplateRepetition {
        count,
        tracks,
        line_names: names,
    })
}

fn areas(input: &mut Parser) -> Parsed<Option<GridTemplateAreas<String>>> {
    if word(input, "none") {
        return Ok(None);
    }
    let mut rows = Vec::new();
    while !input.is_exhausted() {
        rows.push(input.expect_string()?.to_string());
    }
    named_areas(&rows).map(Some)
}

fn named_areas(rows: &[String]) -> Parsed<GridTemplateAreas<String>> {
    let rows: Vec<Vec<&str>> = rows
        .iter()
        .map(|row| row.split_ascii_whitespace().collect())
        .collect();
    let width = rows.first().map_or(0, Vec::len);
    if width == 0 || rows.iter().any(|row| row.len() != width) {
        return wrong();
    }
    let [Ok(row_count), Ok(column_count)] = [rows.len(), width].map(u16::try_from) else {
        return wrong();
    };
    let mut areas: Vec<GridTemplateArea<String>> = Vec::new();
    let mut known: HashMap<&str, usize> = HashMap::new();
    for (y, row) in (1..).zip(&rows) {
        for (x, name) in (1..).zip(row) {
            if name.starts_with('.') {
                continue;
            }
            match known.get(name) {
                Some(index) => {
                    let area = &mut areas[*index];
                    area.row_end = area.row_end.max(y + 1);
                    area.column_start = area.column_start.min(x);
                    area.column_end = area.column_end.max(x + 1);
                }
                None => {
                    known.insert(name, areas.len());
                    areas.push(GridTemplateArea {
                        name: (*name).to_owned(),
                        row_start: y,
                        row_end: y + 1,
                        column_start: x,
                        column_end: x + 1,
                    });
                }
            }
        }
    }
    Ok(GridTemplateAreas {
        areas,
        row_count,
        column_count,
    })
}

/// Reads rows with their areas and heights, and then the columns.
fn areas_with_tracks(input: &mut Parser, style: &mut Style, units: &Units) -> Parsed<()> {
    let mut own = Tracks::default();
    let mut rows = Vec::new();
    loop {
        own.names.push(line_names(input));
        let Ok(row) = input.try_parse(Parser::expect_string_cloned) else {
            break;
        };
        rows.push(row.to_string());
        let size = input.try_parse(|input| track_size(input, units));
        let auto = minmax(
            MinTrackSizingFunction::auto(),
            MaxTrackSizingFunction::auto(),
        );
        own.tracks
            .push(GridTemplateComponent::Single(size.unwrap_or(auto)));
    }
    style.grid_areas = Some(named_areas(&rows)?);
    style.grid_rows = own;
    style.grid_columns = match input.try_parse(|input| input.expect_delim('/')) {
        Ok(()) => tracks(input, units)?,
        Err(_) => Tracks::default(),
    };
    Ok(())
}

fn grid_line(input: &mut Parser) -> Parsed<GridPlacement<String>> {
    if word(input, "auto") {
        return Ok(GridPlacement::Auto);
    }
    let spans = word(input, "span");
    let mut number = input.try_parse(Parser::expect_integer).ok();
    let spans = spans || word(input, "span");
    let name = input.try_parse(Parser::expect_ident_cloned).ok();
    if number.is_none() {
        number = input.try_parse(Parser::expect_integer).ok();
    }
    let number = number.map(i16::try_from).transpose();
    let number = number.map_err(|_| ParseError::unexpected_token())?;
    let name = name.map(|name| name.to_string());
    Ok(match (spans, number, name) {
        (_, Some(0), _) | (true, Some(i16::MIN..0), _) | (_, None, None) => return wrong(),
        (true, count, name) => {
            let count = count.map_or(1, i16::unsigned_abs);
            match name {
                Some(name) => GridPlacement::NamedSpan(name, count),
                None => span(count),
            }
        }
        (false, Some(number), None) => line(number),
        (false, number, Some(name)) => GridPlacement::NamedLine(name, number.unwrap_or(0)),
    })
}
