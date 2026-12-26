//! Reader for tables and their styles.

use std::sync::Arc;

use foliarch_core::excel::{THEME_COLORS, line_of, range, tinted};
use foliarch_core::sheet::{FormatChange, Table, TablePart, TableStyle};
use foliarch_core::word::{Border, Color, Rgb};
use roxmltree::Node;

use super::sheet::{flag, unescaped};
use super::styles::{Colors, Styles, items};
use crate::docx::drawing::child;
use crate::docx::xml::integer;

/// The styles that every workbook knows, made by `tools/table_styles.py` from
/// LibreOffice's list (MPL-2.0).
const STYLES: &str = include_str!("table_styles.txt");

/// Reads a table. Its parts look like the other cells if it has no style that
/// is known.
pub(super) fn read(root: Node, styles: &Styles) -> Option<Table> {
    let info = child(root, "tableStyleInfo");
    let flag = |name| info.is_some_and(|n| flag(n, name));
    let name = info.and_then(|n| n.attribute("name")).unwrap_or_default();
    let own = styles.tables.iter().find(|(own, _)| own == name);
    let style = match own {
        Some((_, style)) => style.clone(),
        None => {
            let parts = preset(STYLES, name, &styles.colors).unwrap_or_default();
            let parts = parts.into_iter();
            Arc::new(sorted(
                parts.filter_map(|(name, own)| Some((part(name)?, own))),
            ))
        }
    };
    let count = |name, usual| root.attribute(name).and_then(integer).unwrap_or(usual);
    let mut shown = vec![TablePart::Whole];
    let mut show = |is_shown: bool, parts: &[TablePart]| {
        if is_shown {
            shown.extend(parts);
        }
    };
    use TablePart::*;
    show(
        count("headerRowCount", 1) > 0,
        &[HeaderRow, FirstHeaderCell, LastHeaderCell],
    );
    show(count("totalsRowCount", 0) > 0, &[TotalRow]);
    show(flag("showFirstColumn"), &[FirstColumn]);
    show(flag("showLastColumn"), &[LastColumn]);
    show(flag("showRowStripes"), &[FirstRowStripe, SecondRowStripe]);
    show(
        flag("showColumnStripes"),
        &[FirstColumnStripe, SecondColumnStripe],
    );
    let name = root.attribute("displayName").or(root.attribute("name"));
    let columns = items(child(root, "tableColumns"), "tableColumn");
    let columns = columns.map(|n| unescaped(n.attribute("name").unwrap_or_default()));
    Some(Table {
        name: name.unwrap_or_default().to_owned(),
        columns: columns.collect(),
        range: root.attribute("ref").and_then(range)?,
        style,
        shown,
    })
}

fn part(name: &str) -> Option<TablePart> {
    Some(match name {
        "wholeTable" => TablePart::Whole,
        "headerRow" => TablePart::HeaderRow,
        "totalRow" => TablePart::TotalRow,
        "firstColumn" => TablePart::FirstColumn,
        "lastColumn" => TablePart::LastColumn,
        "firstRowStripe" => TablePart::FirstRowStripe,
        "secondRowStripe" => TablePart::SecondRowStripe,
        "firstColumnStripe" => TablePart::FirstColumnStripe,
        "secondColumnStripe" => TablePart::SecondColumnStripe,
        "firstHeaderCell" => TablePart::FirstHeaderCell,
        "lastHeaderCell" => TablePart::LastHeaderCell,
        _ => return None,
    })
}

fn sorted(parts: impl Iterator<Item = (TablePart, FormatChange)>) -> TableStyle {
    let mut parts: Vec<_> = parts.collect();
    parts.sort_by_key(|(part, _)| *part);
    TableStyle {
        parts,
        row_stripes: [1; 2],
        column_stripes: [1; 2],
    }
}

/// The parts of a style that the workbook defines: their names, the sizes of
/// stripes and what they change.
pub(super) fn elements<'a>(
    node: Node<'a, '_>,
    changes: &'a [FormatChange],
) -> impl Iterator<Item = (&'a str, u32, Option<&'a FormatChange>)> {
    items(Some(node), "tableStyleElement").filter_map(|n| {
        let size = n.attribute("size").and_then(integer).unwrap_or(1);
        let index = n.attribute("dxfId").and_then(integer);
        let change = index.and_then(|index| changes.get(usize::try_from(index).ok()?));
        Some((n.attribute("type")?, size.clamp(1, 9) as u32, change))
    })
}

/// Reads a style that the workbook defines.
pub(super) fn style(node: Node, changes: &[FormatChange]) -> TableStyle {
    let mut sizes = Vec::new();
    let parts = elements(node, changes).filter_map(|(name, size, change)| {
        let part = part(name)?;
        sizes.push((part, size));
        Some((part, change?.clone()))
    });
    let mut out = sorted(parts);
    for (part, size) in sizes {
        match part {
            TablePart::FirstRowStripe => out.row_stripes[0] = size,
            TablePart::SecondRowStripe => out.row_stripes[1] = size,
            TablePart::FirstColumnStripe => out.column_stripes[0] = size,
            TablePart::SecondColumnStripe => out.column_stripes[1] = size,
            _ => {}
        }
    }
    out
}

/// The parts of a style in a list of those that every workbook knows.
pub(super) fn preset(
    styles: &'static str,
    name: &str,
    colors: &Colors,
) -> Option<Vec<(&'static str, FormatChange)>> {
    let mut lines = styles.lines().filter_map(|line| line.split_once('|'));
    let (_, parts) = lines.find(|(own, _)| *own == name)?;
    let color = |text: &str| -> Option<Rgb> {
        let (index, tint) = text.split_once(':').unwrap_or((text, "0"));
        let color = colors
            .theme
            .color(THEME_COLORS.get(index.parse::<usize>().ok()?)?)?;
        Some(tinted(color, tint.parse().ok()?))
    };
    let line = |text: &str| -> Option<Border> {
        let (style, own) = text.split_once(':')?;
        line_of(style, color(own)?)
    };
    let parts = parts.split('|').filter_map(|text| {
        let mut words = text.split(' ');
        let part = words.next()?;
        let mut out = FormatChange::default();
        for word in words {
            let (name, value) = word.split_once('=').unwrap_or((word, ""));
            match name {
                "bold" => out.font.bold = Some(true),
                "font" => out.font.color = color(value).map(Color::Rgb),
                "fill" => out.fill = color(value),
                "left" => out.borders[0] = line(value),
                "top" => out.borders[1] = line(value),
                "right" => out.borders[2] = line(value),
                "bottom" => out.borders[3] = line(value),
                "vertical" => out.inner[0] = line(value),
                "horizontal" => out.inner[1] = line(value),
                _ => {}
            }
        }
        out.font.bold_complex = out.font.bold;
        Some((part, out))
    });
    Some(parts.collect())
}
