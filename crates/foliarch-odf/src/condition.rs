//! Reader for conditional formats.
//!
//! What conditions mean follows `sc/source/filter/xml/xmlcondformat.cxx` and
//! `ScConditionEntry` in LibreOffice (MPL-2.0).

use std::collections::BTreeMap;
use std::sync::Arc;

use foliarch_core::sheet::{
    BarAxis, CellRange, Comparison, Condition, DataBar, Icon, IconRule, Limit, Rule, Test,
    column_name,
};
use foliarch_core::word::Rgb;
use foliarch_core::{DiagnosticKind, Diagnostics};
use roxmltree::Node;

use crate::cell::change;
use crate::formula::{area, list, translate};
use crate::style::Styles;
use crate::xml::{child, children, color, get, is_true, local, number};

/// Conditions of a sheet that are read, as every cell can ask for all of them.
const MAX_CONDITIONS: usize = 10_000;

/// Whether a style itself has conditions.
pub(crate) fn has_any(styles: &Styles, name: &str) -> bool {
    let own = styles.named("table-cell", name);
    own.is_some_and(|n| child(n, "style:map").is_some())
}

/// Conditions of styles, with the cells of each style.
pub(crate) fn of_styles<'d, 'x: 'd>(
    cells: &BTreeMap<&'d str, Vec<CellRange>>,
    styles: &Styles<'d, 'x>,
    diagnostics: &mut Diagnostics,
) -> Vec<Condition> {
    let mut out = Vec::new();
    for (name, ranges) in cells {
        let ranges: Arc<[CellRange]> = ranges.as_slice().into();
        for n in children(styles.named("table-cell", name), "style:map") {
            let base = get(n, "style:base-cell-address").and_then(cell);
            let rule = styled(
                get(n, "style:condition"),
                get(n, "style:apply-style-name"),
                base.unwrap_or_default(),
                styles,
                diagnostics,
            );
            add(&mut out, &ranges, base, rule, diagnostics);
        }
    }
    out
}

/// Conditions that a sheet lists with their cells.
pub(crate) fn listed<'d, 'x: 'd>(
    n: Node<'d, 'x>,
    styles: &Styles<'d, 'x>,
    diagnostics: &mut Diagnostics,
) -> Vec<Condition> {
    let mut out = Vec::new();
    for format in children(Some(n), "loext:conditional-format") {
        let cells = get(format, "loext:target-range-address").unwrap_or_default();
        let ranges: Arc<[CellRange]> = list(cells).filter_map(|text| Some(area(text)?.1)).collect();
        let Some(first) = ranges.first() else {
            continue;
        };
        let corner = [first.top, first.left];
        for n in format.children().filter(Node::is_element) {
            let mut base = None;
            let rule = match local(n, "loext") {
                "condition" => {
                    base = get(n, "loext:base-cell-address").and_then(cell);
                    styled(
                        get(n, "loext:value"),
                        get(n, "loext:apply-style-name"),
                        base.unwrap_or(corner),
                        styles,
                        diagnostics,
                    )
                }
                "date-is" => {
                    base = Some(corner);
                    let test = get(n, "loext:date").and_then(|date| in_time(date, corner));
                    let style = get(n, "loext:style").filter(|_| test.is_some());
                    let style = style.map(|name| change(styles, name, diagnostics));
                    test.zip(style)
                        .map(|(test, style)| Rule::Format(test, style.into()))
                }
                "color-scale" => scale(n),
                "data-bar" => bar(n),
                "icon-set" => icons(n),
                _ => None,
            };
            add(&mut out, &ranges, base, rule, diagnostics);
        }
    }
    out
}

fn add(
    out: &mut Vec<Condition>,
    ranges: &Arc<[CellRange]>,
    origin: Option<[u32; 2]>,
    rule: Option<Rule>,
    diagnostics: &mut Diagnostics,
) {
    match rule {
        Some(rule) if out.len() < MAX_CONDITIONS => out.push(Condition {
            ranges: ranges.clone(),
            origin,
            // Only the first style whose condition is met counts.
            stops: matches!(rule, Rule::Format(..)),
            rule,
        }),
        _ => {
            let message = "a conditional format was left out";
            diagnostics.report(
                DiagnosticKind::Unsupported,
                "ods.conditional-format",
                message,
            );
        }
    }
}

/// Row and column of an address.
fn cell(text: &str) -> Option<[u32; 2]> {
    let (_, range) = area(text)?;
    Some([range.top, range.left])
}

/// A condition that applies a style.
fn styled<'d, 'x: 'd>(
    condition: Option<&'d str>,
    style: Option<&'d str>,
    base: [u32; 2],
    styles: &Styles<'d, 'x>,
    diagnostics: &mut Diagnostics,
) -> Option<Rule> {
    let test = test(condition?, base)?;
    let style = change(styles, style?, diagnostics);
    Some(Rule::Format(test, style.into()))
}

/// Reads a condition such as `between(1,[.B2])`, or in styles
/// `cell-content-is-between(1,[.B2])`. `base` is the cell that it is about.
fn test(text: &str, [row, column]: [u32; 2]) -> Option<Test> {
    let text = text.trim();
    let text = text.strip_prefix("of:").unwrap_or(text);
    let text = text.strip_prefix("cell-content()").unwrap_or(text).trim();
    let own = format!("{}{}", column_name(column), row + 1);

    let comparisons = [
        ("<=", Comparison::LessOrEqual),
        (">=", Comparison::GreaterOrEqual),
        ("!=", Comparison::NotEqual),
        ("<", Comparison::Less),
        ("=", Comparison::Equal),
        (">", Comparison::Greater),
    ];
    for (sign, comparison) in comparisons {
        if let Some(formula) = text.strip_prefix(sign) {
            return Some(Test::Compare(comparison, translate(formula)?));
        }
    }

    let (name, rest) = text.split_once('(').unwrap_or((text, ")"));
    let inside = rest.trim_end().strip_suffix(')')?;
    let mut arguments = arguments(inside).into_iter();
    let mut formula = || translate(arguments.next()?);
    let average = |comparison| Some(Test::Average(comparison));
    let rank = |lowest, percent| {
        let count: f64 = inside.trim().parse().ok()?;
        Some(Test::Rank {
            count: count.clamp(0.0, 1e6) as u32,
            percent,
            lowest,
        })
    };
    match name.trim() {
        "unique" => Some(Test::Duplicate(false)),
        "duplicate" => Some(Test::Duplicate(true)),
        "between" | "cell-content-is-between" => {
            Some(Test::Between(true, [formula()?, formula()?]))
        }
        "not-between" | "cell-content-is-not-between" => {
            Some(Test::Between(false, [formula()?, formula()?]))
        }
        "formula-is" | "is-true-formula" => Some(Test::Formula(translate(inside)?)),
        "top-elements" => rank(false, false),
        "bottom-elements" => rank(true, false),
        "top-percent" => rank(false, true),
        "bottom-percent" => rank(true, true),
        "above-average" => average(Comparison::Greater),
        "below-average" => average(Comparison::Less),
        "above-equal-average" => average(Comparison::GreaterOrEqual),
        "below-equal-average" => average(Comparison::LessOrEqual),
        "is-error" => Some(Test::Formula(format!("ISERROR({own})"))),
        "is-no-error" => Some(Test::Formula(format!("NOT(ISERROR({own}))"))),
        "begins-with" => {
            let part = formula()?;
            Some(Test::Formula(format!("LEFT({own},LEN({part}))=({part})")))
        }
        "ends-with" => {
            let part = formula()?;
            Some(Test::Formula(format!("RIGHT({own},LEN({part}))=({part})")))
        }
        "contains-text" => {
            let part = formula()?;
            Some(Test::Formula(format!("ISNUMBER(SEARCH({part},{own}))")))
        }
        "not-contains-text" => {
            let part = formula()?;
            Some(Test::Formula(format!("ISERROR(SEARCH({part},{own}))")))
        }
        _ => None,
    }
}

/// Divides arguments at the commas outside of brackets and quotes.
fn arguments(text: &str) -> Vec<&str> {
    let mut depth = 0;
    let mut quote = None;
    text.split(|c: char| {
        match (quote, c) {
            (Some(own), c) if own == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            (None, ',') => return depth == 0,
            _ => {}
        }
        false
    })
    .collect()
}

/// Whether the date in a cell is in a time such as `last-week`.
fn in_time(name: &str, [row, column]: [u32; 2]) -> Option<Test> {
    let day = format!("INT({}{})", column_name(column), row + 1);
    let between =
        |first: &str, last: &str| format!("AND({day}>=TODAY(){first},{day}<=TODAY(){last})");
    // Weeks start on Sunday.
    let week = |first: i32| {
        let from = format!("-WEEKDAY(TODAY())+{}", first + 1);
        let to = format!("-WEEKDAY(TODAY())+{}", first + 7);
        between(&from, &to)
    };
    let month = |shift: i32| {
        let end = format!("EOMONTH(TODAY(),{shift})");
        format!("EOMONTH({day},0)={end}")
    };
    let year = |shift: i32| format!("YEAR({day})=YEAR(TODAY())+{shift}");
    let formula = match name {
        "today" => between("", ""),
        "yesterday" => between("-1", "-1"),
        "tomorrow" => between("+1", "+1"),
        "last-7-days" => between("-6", ""),
        "last-week" => week(-7),
        "this-week" => week(0),
        "next-week" => week(7),
        "last-month" => month(-1),
        "this-month" => month(0),
        "next-month" => month(1),
        "last-year" => year(-1),
        "this-year" => year(0),
        "next-year" => year(1),
        _ => return None,
    };
    Some(Test::Formula(formula))
}

fn limit(n: Node) -> Option<Limit> {
    let value = get(n, "loext:value").unwrap_or_default();
    let share = || value.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    Some(match get(n, "loext:type")? {
        "minimum" => Limit::Lowest(false),
        "maximum" => Limit::Highest(false),
        "auto-minimum" => Limit::Lowest(true),
        "auto-maximum" => Limit::Highest(true),
        "percent" => Limit::Percent(share()?),
        "percentile" => Limit::Percentile(share()?),
        "number" | "formula" => Limit::Formula(translate(value)?),
        _ => return None,
    })
}

fn scale(n: Node) -> Option<Rule> {
    let entries = children(Some(n), "loext:color-scale-entry");
    let stops = entries.map(|n| Some((limit(n)?, get(n, "loext:color").and_then(color)?)));
    let stops: Vec<_> = stops.collect::<Option<_>>()?;
    (stops.len() >= 2).then_some(Rule::Scale(stops))
}

/// The limits of bars and pictures.
fn limits<'d, 'x: 'd>(n: Node<'d, 'x>) -> Option<Vec<Limit>> {
    let entries = n.children().filter(|n| {
        let name = local(*n, "loext");
        name == "formatting-entry" || name == "data-bar-entry"
    });
    entries.map(limit).collect()
}

fn bar(n: Node) -> Option<Rule> {
    const BLUE: Rgb = Rgb(0, 0, 255);
    let own = |name: &str| get(n, name).and_then(color);
    let is_set = |name: &str| get(n, name).is_none_or(|value| is_true(Some(value)));
    let length = |name: &str, usual: f64| {
        let length = number::<f64>(n, name).filter(|v| v.is_finite());
        length.unwrap_or(usual).clamp(0.0, 100.0)
    };
    let positive = own("loext:positive-color").unwrap_or(BLUE);
    let longest = length("loext:max-length", 100.0);
    Some(Rule::Bar(DataBar {
        limits: limits(n)?.try_into().ok()?,
        lengths: [
            length("loext:min-length", 0.0),
            if longest == 0.0 { 100.0 } else { longest },
        ],
        colors: [positive, own("loext:negative-color").unwrap_or(positive)],
        axis: match get(n, "loext:axis-position") {
            Some("none") => BarAxis::Edge,
            Some("middle") => BarAxis::Middle,
            _ => BarAxis::Zero,
        },
        axis_color: own("loext:axis-color").unwrap_or(Rgb(0, 0, 0)),
        fades: is_set("loext:gradient"),
        shows_value: is_set("loext:show-value"),
    }))
}

fn icons(n: Node) -> Option<Rule> {
    let set = get(n, "loext:icon-set-type").unwrap_or("3Arrows");
    let entries = children(Some(n), "loext:formatting-entry").enumerate();
    let icons = entries.map(|(index, n)| {
        let is_included = get(n, "loext:greater-equal").is_none_or(|value| is_true(Some(value)));
        Some((limit(n)?, is_included, Some(Icon::of_set(set, index)?)))
    });
    let icons: Vec<_> = icons.collect::<Option<_>>()?;
    (!icons.is_empty()).then_some(Rule::Icons(IconRule {
        icons,
        shows_value: get(n, "loext:show-value").is_none_or(|value| is_true(Some(value))),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_of_both_kinds_are_read() {
        let formula = |text: &str| Some(Test::Formula(text.to_owned()));
        let cases = [
            (
                "cell-content()<=[.$B$1]",
                Some(Test::Compare(Comparison::LessOrEqual, "$B$1".into())),
            ),
            (
                "!=\"a,b\"",
                Some(Test::Compare(Comparison::NotEqual, "\"a,b\"".into())),
            ),
            (
                "between(\"a,b\",MAX([.A1];2))",
                Some(Test::Between(true, ["\"a,b\"".into(), "MAX(A1,2)".into()])),
            ),
            (
                "formula-is(AND([.A1]>0;[.B1]<2))",
                formula("AND(A1>0,B1<2)"),
            ),
            ("begins-with(\"x\")", formula("LEFT(C5,LEN(\"x\"))=(\"x\")")),
            (
                "bottom-percent(20)",
                Some(Test::Rank {
                    count: 20,
                    percent: true,
                    lowest: true,
                }),
            ),
            ("unique", Some(Test::Duplicate(false))),
            ("between(1)", None),
            ("cell-content-is-whole-number()", None),
            ("", None),
        ];
        for (text, expected) in cases {
            assert_eq!(test(text, [4, 2]), expected, "{text}");
        }
    }
}
