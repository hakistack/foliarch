//! Reader for conditional formats.
//!
//! Newer features are in an extension at the end of the worksheet, where they
//! either are rules of their own or add to a data bar by its identifier.

use std::sync::Arc;

use folio_core::sheet::{
    BarAxis, CellRange, Comparison, Condition, DataBar, FormatChange, Icon, IconRule, Limit, Rule,
    Test, Tone,
};
use folio_core::word::Rgb;
use roxmltree::Node;

use super::sheet::{flag, number, range};
use super::styles::{Styles, items};
use crate::docx::drawing::child;
use crate::docx::props::Context;
use crate::docx::xml::{find, integer};

/// Conditions of a sheet that are read. Nobody writes more, and every cell can
/// ask for all of them.
const MAX_CONDITIONS: usize = 10_000;

const BLACK: Rgb = Rgb(0, 0, 0);

/// Reads the conditions of a worksheet, the most important first.
pub(super) fn read(root: Node, styles: &Styles, ctx: &mut Context) -> Vec<Condition> {
    let extensions = child(root, "extLst").into_iter();
    let extensions: Vec<_> = extensions
        .flat_map(|n| n.descendants())
        .filter(|n| n.tag_name().name() == "conditionalFormatting")
        .collect();
    let bars: Vec<_> = extensions
        .iter()
        .flat_map(|n| items(Some(*n), "cfRule"))
        .filter(|n| n.attribute("type") == Some("dataBar"))
        .collect();
    let mut out: Vec<(i32, Condition)> = Vec::new();
    let own = items(Some(root), "conditionalFormatting");
    for format in own.chain(extensions) {
        let listed = format.attribute("sqref");
        let listed = listed.or_else(|| child(format, "sqref").and_then(|n| n.text()));
        let ranges = listed.unwrap_or_default().split_ascii_whitespace();
        let ranges: Arc<[CellRange]> = ranges.filter_map(range).collect();
        if ranges.is_empty() {
            continue;
        }
        for n in items(Some(format), "cfRule") {
            // Data bars without a priority only add to others.
            let Some(priority) = n.attribute("priority").and_then(integer) else {
                continue;
            };
            let id = child(n, "extLst")
                .and_then(|n| find(n, "id"))
                .and_then(|n| n.text());
            let extension = id.and_then(|id| {
                bars.iter()
                    .find(|bar| bar.attribute("id") == Some(id.trim()))
            });
            let Some(rule) = rule(n, extension.copied(), styles) else {
                let kind = n.attribute("type").unwrap_or("unknown");
                ctx.unsupported(
                    "xlsx.conditional-format",
                    format!("a conditional format of the type {kind} was left out"),
                );
                continue;
            };
            let condition = Condition {
                ranges: ranges.clone(),
                stops: flag(n, "stopIfTrue"),
                rule,
            };
            if out.len() < MAX_CONDITIONS {
                out.push((priority, condition));
            }
        }
    }
    out.sort_by_key(|(priority, _)| *priority);
    out.into_iter().map(|(_, condition)| condition).collect()
}

fn rule(n: Node, extension: Option<Node>, styles: &Styles) -> Option<Rule> {
    let kind = n.attribute("type")?;
    match kind {
        "colorScale" => return scale(child(n, kind)?, styles),
        "dataBar" => return bar(child(n, kind)?, extension, styles),
        "iconSet" => return icons(child(n, kind)?),
        _ => {}
    }
    let is_set = |name| flag(n, name);
    let count = |name| n.attribute(name).and_then(integer).unwrap_or(0).max(0) as u32;
    // The first edition calls formulas `formula`, extensions call them `f`.
    let formulas = n
        .children()
        .filter(|n| matches!(n.tag_name().name(), "formula" | "f"));
    let mut formulas = formulas.map(|n| n.text().unwrap_or_default().to_owned());
    let test = match kind {
        "cellIs" => {
            let first = formulas.next()?;
            let comparison = match n.attribute("operator")? {
                "equal" => Comparison::Equal,
                "notEqual" => Comparison::NotEqual,
                "lessThan" => Comparison::Less,
                "lessThanOrEqual" => Comparison::LessOrEqual,
                "greaterThan" => Comparison::Greater,
                "greaterThanOrEqual" => Comparison::GreaterOrEqual,
                name @ ("between" | "notBetween") => {
                    let test = Test::Between(name == "between", [first, formulas.next()?]);
                    return Some(Rule::Format(test, changes(n, styles)));
                }
                _ => return None,
            };
            Test::Compare(comparison, first)
        }
        "duplicateValues" => Test::Duplicate(true),
        "uniqueValues" => Test::Duplicate(false),
        "top10" => Test::Rank {
            count: count("rank"),
            percent: is_set("percent"),
            lowest: is_set("bottom"),
        },
        "aboveAverage" => {
            let is_above = n.attribute("aboveAverage").is_none() || is_set("aboveAverage");
            if count("stdDev") > 0 {
                return None;
            }
            Test::Average(match (is_above, is_set("equalAverage")) {
                (true, false) => Comparison::Greater,
                (true, true) => Comparison::GreaterOrEqual,
                (false, false) => Comparison::Less,
                (false, true) => Comparison::LessOrEqual,
            })
        }
        // Rules about texts, blanks, errors and dates also say in a formula
        // what they mean.
        _ => Test::Formula(formulas.next().filter(|formula| !formula.is_empty())?),
    };
    Some(Rule::Format(test, changes(n, styles)))
}

fn changes(n: Node, styles: &Styles) -> Box<FormatChange> {
    if let Some(own) = child(n, "dxf") {
        return styles.change(own).into();
    }
    let index = n.attribute("dxfId").and_then(integer);
    let index = index.and_then(|index| usize::try_from(index).ok());
    let change = index.and_then(|index| styles.changes.get(index));
    change.cloned().unwrap_or_default().into()
}

/// Reads a limit and whether it belongs to the values above it. Limits of an
/// extension can leave their value to those of the first edition, `older`.
fn limit(n: Node, older: Option<Node>) -> Option<(Limit, bool)> {
    let value = |n: Node| {
        let value = child(n, "f").and_then(|n| n.text());
        value.or_else(|| n.attribute("val")).map(str::to_owned)
    };
    let value = value(n).or_else(|| older.and_then(value));
    let value = value.unwrap_or_default();
    let limit = match n.attribute("type")? {
        "min" => Limit::Lowest(false),
        "max" => Limit::Highest(false),
        "autoMin" => Limit::Lowest(true),
        "autoMax" => Limit::Highest(true),
        "percent" => Limit::Percent(number(&value).unwrap_or(0.0)),
        "percentile" => Limit::Percentile(number(&value).unwrap_or(0.0)),
        "num" | "formula" => Limit::Formula(value),
        _ => return None,
    };
    let is_included = n.attribute("gte").is_none() || flag(n, "gte");
    Some((limit, is_included))
}

fn limits(n: Node, older: Option<Node>) -> Option<Vec<(Limit, bool)>> {
    let mut older = items(older, "cfvo");
    let limits = items(Some(n), "cfvo");
    limits.map(|n| limit(n, older.next())).collect()
}

fn scale(n: Node, styles: &Styles) -> Option<Rule> {
    let limits = limits(n, None)?;
    let colors = items(Some(n), "color").map(|n| styles.colors.read(n).unwrap_or(BLACK));
    let stops: Vec<_> = limits
        .into_iter()
        .map(|(limit, _)| limit)
        .zip(colors)
        .collect();
    (stops.len() >= 2).then_some(Rule::Scale(stops))
}

fn bar(n: Node, extension: Option<Node>, styles: &Styles) -> Option<Rule> {
    let color = |n: Option<Node>, name| styles.colors.read(child(n?, name)?);
    let positive = color(Some(n), "color").or_else(|| color(Some(n), "fillColor"));
    let positive = positive.unwrap_or(BLACK);
    let mut out = DataBar {
        limits: [Limit::Lowest(false), Limit::Highest(false)],
        lengths: [10.0, 90.0],
        colors: [positive; 2],
        axis: BarAxis::Edge,
        axis_color: BLACK,
        fades: true,
        shows_value: true,
    };
    // Rules that only exist in the extension are one themselves.
    let is_new = n
        .tag_name()
        .namespace()
        .is_some_and(|name| name.contains("2009/9"));
    let newer = extension.and_then(|n| child(n, "dataBar"));
    let newer = newer.or(is_new.then_some(n));
    for part in [Some(n), newer].into_iter().flatten() {
        if let Some(Ok([low, high])) = limits(part, Some(n)).map(<[(Limit, bool); 2]>::try_from) {
            out.limits = [low.0, high.0];
        }
        let length = |name| part.attribute(name).and_then(number);
        for (length, name) in out
            .lengths
            .iter_mut()
            .zip([length("minLength"), length("maxLength")])
        {
            *length = name.map_or(*length, |value| value.clamp(0.0, 100.0));
        }
        if part.attribute("showValue").is_some() {
            out.shows_value = flag(part, "showValue");
        }
    }
    if let Some(newer) = newer {
        out.fades = newer.attribute("gradient").is_none() || flag(newer, "gradient");
        out.axis = match newer.attribute("axisPosition") {
            Some("none") => BarAxis::Edge,
            Some("middle") => BarAxis::Middle,
            _ => BarAxis::Zero,
        };
        out.axis_color = color(Some(newer), "axisColor").unwrap_or(BLACK);
        if !flag(newer, "negativeBarColorSameAsPositive") {
            let negative = color(Some(newer), "negativeFillColor");
            out.colors[1] = negative.unwrap_or(Rgb(255, 0, 0));
        }
        if let Some(own) = color(Some(newer), "fillColor") {
            out.colors[0] = own;
        }
    }
    Some(Rule::Bar(out))
}

fn icons(n: Node) -> Option<Rule> {
    let set = n.attribute("iconSet").unwrap_or("3TrafficLights1");
    let limits = limits(n, None)?;
    let count = limits.len();
    let custom: Vec<_> = items(Some(n), "cfIcon").collect();
    let is_reversed = flag(n, "reverse");
    let mut out = Vec::new();
    for (i, (limit, is_included)) in limits.into_iter().enumerate() {
        let own = custom.get(i).filter(|_| custom.len() == count);
        let icon = match own {
            Some(own) => match own.attribute("iconSet")? {
                "NoIcons" => None,
                set => {
                    let index = own.attribute("iconId").and_then(integer)?;
                    Some(icon(set, usize::try_from(index).ok()?)?)
                }
            },
            None => Some(icon(set, if is_reversed { count - 1 - i } else { i })?),
        };
        out.push((limit, is_included, icon));
    }
    Some(Rule::Icons(IconRule {
        icons: out,
        shows_value: n.attribute("showValue").is_none() || flag(n, "showValue"),
    }))
}

/// A picture of a set, counted from the one for the lowest values.
fn icon(set: &str, index: usize) -> Option<Icon> {
    use Tone::*;
    const LIGHTS: [Tone; 3] = [Red, Yellow, Green];
    const TURNS: [&[i16]; 3] = [&[180, 90, 0], &[180, 135, 45, 0], &[180, 135, 90, 45, 0]];
    let light = || LIGHTS.get(index).copied();
    let filled = |from: usize, most: usize| {
        let count = from + index;
        (count <= most).then_some(count as u8)
    };
    let arrow = |turns: &[i16], is_gray: bool| {
        let turn = *turns.get(index)?;
        let tone = match turn {
            _ if is_gray => Gray,
            0 => Green,
            180 => Red,
            _ => Yellow,
        };
        Some(Icon::Arrow(turn, tone))
    };
    match set {
        "3Arrows" => arrow(TURNS[0], false),
        "4Arrows" => arrow(TURNS[1], false),
        "5Arrows" => arrow(TURNS[2], false),
        "3ArrowsGray" => arrow(TURNS[0], true),
        "4ArrowsGray" => arrow(TURNS[1], true),
        "5ArrowsGray" => arrow(TURNS[2], true),
        "3Flags" => light().map(Icon::Flag),
        "3TrafficLights1" => light().map(Icon::Disc),
        "3TrafficLights2" => light().map(Icon::TrafficLight),
        "4TrafficLights" => {
            let tones = [Gray, Red, Yellow, Green];
            tones.get(index).copied().map(Icon::Disc)
        }
        "4RedToBlack" => {
            let tones = [Black, LightGray, Pink, Red];
            tones.get(index).copied().map(Icon::Disc)
        }
        "3Signs" => {
            let icons = [
                Icon::Diamond(Red),
                Icon::Triangle(Yellow),
                Icon::Disc(Green),
            ];
            icons.get(index).copied()
        }
        "3Symbols" | "3Symbols2" => [Icon::Cross, Icon::Exclamation, Icon::Check]
            .get(index)
            .copied(),
        "3Triangles" => [Icon::Decrease, Icon::NoChange, Icon::Increase]
            .get(index)
            .copied(),
        "3Stars" => [0, 2, 4].get(index).copied().map(Icon::Star),
        "4Rating" => filled(1, 4).map(Icon::Bars),
        "5Rating" => filled(0, 4).map(Icon::Bars),
        "5Quarters" => filled(0, 4).map(Icon::Pie),
        "5Boxes" => filled(0, 4).map(Icon::Boxes),
        _ => None,
    }
}
