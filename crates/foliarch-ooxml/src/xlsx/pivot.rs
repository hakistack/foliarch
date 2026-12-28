//! Reader for the look of pivot tables.
//!
//! Which cells belong to a part and which part covers another follow ECMA-376
//! Part 1, 18.8.40 and the drawings of 18.8.41. The cells themselves store
//! their content and the formats that somebody gave to parts of the table.

use foliarch_core::excel::range;
use foliarch_core::sheet::{CellRange, FormatChange, MAX_COLUMNS, PivotPart, PivotTable};
use roxmltree::Node;

use super::sheet::flag;
use super::styles::{Styles, items};
use super::table::{elements, preset};
use crate::docx::drawing::child;
use crate::docx::xml::integer;

/// The styles that every workbook knows, made by `tools/pivot_styles.py` from
/// the presetTableStyles.xml of ECMA-376.
const STYLES: &str = include_str!("pivot_styles.txt");

/// Levels of columns whose headings have a look. Excel allows as many fields.
const MAX_LEVELS: u32 = 256;

/// A style by the names of the parts.
#[derive(Clone, Default)]
pub(super) struct Style(Vec<(String, u32, FormatChange)>);

impl Style {
    fn part(&self, name: &str) -> Option<&(String, u32, FormatChange)> {
        self.0.iter().find(|(own, ..)| own == name)
    }

    /// The number of rows or columns in a stripe.
    fn size(&self, name: &str) -> u32 {
        self.part(name).map_or(1, |(_, size, _)| *size)
    }
}

/// Reads a style that the workbook defines.
pub(super) fn style(node: Node, changes: &[FormatChange]) -> Style {
    let parts = elements(node, changes);
    let parts = parts.map(|(name, size, change)| {
        let change = change.cloned().unwrap_or_default();
        (name.to_owned(), size, change)
    });
    Style(parts.collect())
}

/// What a row or column of data stands for.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Data,
    Subtotal,
    GrandTotal,
    Blank,
}

/// A row or column of data.
struct Item {
    kind: Kind,
    /// How many of its levels it shares with the one before.
    shared: u32,
    /// Number of its levels.
    depth: u32,
}

/// Reads the rows or columns of data.
fn list(node: Option<Node>) -> Vec<Item> {
    let items = items(node, "i").map(|n| {
        let shared = n.attribute("r").and_then(integer).unwrap_or(0).max(0) as u32;
        let kind = match n.attribute("t") {
            None | Some("data") => Kind::Data,
            Some("grand") => Kind::GrandTotal,
            Some("blank") => Kind::Blank,
            // The function of the total.
            Some(_) => Kind::Subtotal,
        };
        Item {
            kind,
            shared,
            depth: shared.saturating_add(items(Some(n), "x").count() as u32),
        }
    });
    items.collect()
}

/// The place in names such as `secondRowSubheading` of a level that counts from
/// 1. Those after the third take turns with the names of the second and third.
fn place(level: u32) -> usize {
    match level {
        0 | 1 => 0,
        _ => 1 + (level % 2) as usize,
    }
}

/// Collects the parts of a pivot table in the order in which they cover each
/// other.
struct Parts<'s> {
    style: &'s Style,
    out: Vec<PivotPart>,
}

impl Parts<'_> {
    fn add(&mut self, name: &str, areas: impl IntoIterator<Item = CellRange>) {
        if let Some((_, _, change)) = self.style.part(name) {
            let areas: Vec<_> = areas.into_iter().collect();
            if !areas.is_empty() {
                let change = change.clone();
                self.out.push(PivotPart { areas, change });
            }
        }
    }

    /// Adds the areas of three parts for the levels of rows or columns.
    fn levels(&mut self, names: [&str; 3], areas: impl Iterator<Item = (u32, CellRange)>) {
        let mut all = [const { Vec::new() }; 3];
        for (level, area) in areas {
            all[place(level)].push(area);
        }
        for (name, areas) in names.into_iter().zip(all) {
            self.add(name, areas);
        }
    }
}

/// Reads what a style changes in a pivot table, or says why that is not known.
/// There is nothing to change without a style.
pub(super) fn read(root: Node, styles: &Styles) -> Result<Option<PivotTable>, String> {
    let info = child(root, "pivotTableStyleInfo");
    let name = info.and_then(|n| n.attribute("name")).unwrap_or_default();
    let Some(info) = info.filter(|_| !name.is_empty()) else {
        return Ok(None);
    };
    let known;
    let style = match styles.pivots.iter().find(|(own, _)| own == name) {
        Some((_, style)) => style,
        None => {
            let parts = preset(STYLES, name, &styles.colors)
                .ok_or("a pivot table was drawn without its style, which is not known")?;
            let parts = parts.into_iter();
            known = Style(parts.map(|(part, own)| (part.to_owned(), 1, own)).collect());
            &known
        }
    };
    let location = child(root, "location");
    let table = location.and_then(|n| range(n.attribute("ref")?));
    let (Some(location), Some(table)) = (location, table) else {
        return Err("a pivot table was drawn without its style, as its place is missing".into());
    };
    let count = |n: Node, name| n.attribute(name).and_then(integer).unwrap_or(0).max(0) as u32;
    // First row and column of data.
    let top = table.top.saturating_add(count(location, "firstDataRow"));
    let left = table.left.saturating_add(count(location, "firstDataCol"));
    let rows = list(child(root, "rowItems"));
    let columns = list(child(root, "colItems"));
    if rows.is_empty() || columns.is_empty() {
        return Err("a pivot table that does not list its rows was drawn without its style".into());
    }
    // Rows and columns of data with their item, which end with the table.
    let rows = || (top..=table.bottom).zip(&rows);
    let columns = || (left..=table.right).zip(&columns);
    let row = |row: u32| CellRange {
        top: row,
        bottom: row,
        ..table
    };
    let levels = |name| items(child(root, name), "field").count() as u32;
    let (row_levels, column_levels) = (levels("rowFields"), levels("colFields"));
    // The last rows of the header name the levels of the columns.
    let header = |level: u32| top.saturating_sub(column_levels.max(level) - (level - 1));
    // Values of fields are between the levels and never have totals below them.
    let total = |item: &Item, levels: u32| item.depth.min(levels.saturating_sub(1)).max(1);

    let mut parts = Parts {
        style,
        out: Vec::new(),
    };
    let pages = pages(root, location, &table);
    parts.add("wholeTable", [table]);
    parts.add("wholeTable", pages.iter().copied());
    let labels = pages.iter().map(|page| CellRange {
        right: page.left,
        ..*page
    });
    parts.add("pageFieldLabels", labels);
    let values = pages.iter().map(|page| CellRange {
        left: page.right,
        ..*page
    });
    parts.add("pageFieldValues", values);

    // The first and last rows or columns of both kinds of stripes.
    let stripes = |names: [&str; 2], first: u32, count: usize| {
        let [one, two] = names.map(|name| style.size(name));
        let end = first + count as u32;
        [(first, one), (first + one, two)].map(|(start, size)| {
            let starts = (start..end).step_by((one + two) as usize);
            starts.map(move |start| (start, (start + size).min(end) - 1))
        })
    };
    if flag(info, "showColStripes") && top <= table.bottom {
        let names = ["firstColumnStripe", "secondColumnStripe"];
        let spans = stripes(names, left, columns().count());
        for (name, spans) in names.into_iter().zip(spans) {
            let areas = spans.map(|(left, right)| CellRange {
                left,
                right,
                top,
                bottom: table.bottom,
            });
            parts.add(name, areas);
        }
    }
    if flag(info, "showRowStripes") {
        let names = ["firstRowStripe", "secondRowStripe"];
        let spans = stripes(names, top, rows().count());
        for (name, spans) in names.into_iter().zip(spans) {
            let areas = spans.map(|(top, bottom)| CellRange {
                top,
                bottom,
                ..table
            });
            parts.add(name, areas);
        }
    }
    let labels = (left > table.left).then(|| CellRange {
        right: (left - 1).min(table.right),
        ..table
    });
    let has_row_headers = flag(info, "showRowHeaders");
    let has_column_headers = flag(info, "showColHeaders");
    if has_row_headers {
        parts.add("firstColumn", labels);
    }
    if has_column_headers {
        let area = (top > table.top).then(|| CellRange {
            bottom: (top - 1).min(table.bottom),
            ..table
        });
        parts.add("headerRow", area);
        let corner = labels.filter(|_| top > table.top + 1);
        let corner = corner.map(|labels| CellRange {
            bottom: (top - 2).min(table.bottom),
            ..labels
        });
        parts.add("firstHeaderCell", corner);
    }
    let totals = columns().filter(|(_, item)| item.kind == Kind::Subtotal);
    let totals = totals.map(|(column, item)| {
        let level = total(item, column_levels);
        let area = CellRange {
            left: column,
            right: column,
            top: header(level).max(table.top),
            bottom: table.bottom,
        };
        (level, area)
    });
    let names = [
        "firstSubtotalColumn",
        "secondSubtotalColumn",
        "thirdSubtotalColumn",
    ];
    parts.levels(names, totals.filter(|(_, area)| area.top <= area.bottom));
    let of_kind = |kind| rows().filter(move |(_, item)| item.kind == kind);
    parts.add("blankRow", of_kind(Kind::Blank).map(|(own, _)| row(own)));
    parts.levels(
        ["firstSubtotalRow", "secondSubtotalRow", "thirdSubtotalRow"],
        of_kind(Kind::Subtotal).map(|(own, item)| (total(item, row_levels), row(own))),
    );
    if has_column_headers && top <= table.bottom {
        // Every level is a part of its own, as several can share a name.
        let names = [
            "firstColumnSubheading",
            "secondColumnSubheading",
            "thirdColumnSubheading",
        ];
        // Damaged files can have more levels than rows for them.
        let levels = 1..=column_levels.min(MAX_LEVELS);
        for level in levels.filter(|level| header(*level) >= table.top) {
            let mut areas: Vec<CellRange> = Vec::new();
            // Whether the last area goes on.
            let mut is_open = false;
            for (column, item) in columns() {
                let is_total = item.kind == Kind::Subtotal && total(item, column_levels) == level;
                let is_part = item.kind == Kind::Data && item.depth >= level;
                match areas.last_mut() {
                    // The columns that share an item have one heading.
                    Some(area) if is_open && is_part && item.shared >= level => {
                        area.right = column;
                    }
                    _ if is_part || is_total => areas.push(CellRange {
                        left: column,
                        right: column,
                        top: header(level),
                        bottom: if is_total {
                            top.saturating_sub(1)
                        } else {
                            header(level)
                        },
                    }),
                    _ => {}
                }
                is_open = is_part;
            }
            parts.add(names[place(level)], areas);
        }
    }
    if has_row_headers {
        let headings = of_kind(Kind::Data).filter(|(_, item)| item.depth < row_levels);
        parts.levels(
            [
                "firstRowSubheading",
                "secondRowSubheading",
                "thirdRowSubheading",
            ],
            headings.map(|(own, item)| (item.depth, row(own))),
        );
    }
    if flag(info, "showLastColumn") {
        let totals = columns().filter(|(_, item)| item.kind == Kind::GrandTotal);
        let areas = totals.map(|(column, _)| CellRange {
            left: column,
            right: column,
            ..table
        });
        parts.add("lastColumn", areas);
    }
    let totals = of_kind(Kind::GrandTotal).map(|(own, _)| row(own));
    parts.add("totalRow", totals);

    let first = pages.first().unwrap_or(&table);
    let last = pages.last().unwrap_or(&table);
    Ok(Some(PivotTable {
        range: CellRange {
            left: table.left,
            right: table.right.max(last.right),
            top: table.top.min(first.top),
            bottom: table.bottom,
        },
        parts: parts.out,
    }))
}

/// The cells with the names and choices of the page fields. They are in blocks
/// side by side, above an empty row over the table.
fn pages(root: Node, location: Node, table: &CellRange) -> Vec<CellRange> {
    let fields = items(child(root, "pageFields"), "pageField").count() as u32;
    let count = |name, usual| {
        let count = location.attribute(name).and_then(integer);
        count.map_or(usual, |count| count.max(1) as u32)
    };
    let height = count("rowPageCount", fields);
    let blocks = count("colPageCount", 1);
    let Some(top) = table.top.checked_sub(height.saturating_add(1)) else {
        return Vec::new();
    };
    let is_across = flag(root, "pageOverThenDown");
    let blocks = 0..blocks.min(fields);
    let areas = blocks.filter_map(|block| {
        // How many fields the block has.
        let own = match is_across {
            true => (fields - block).div_ceil(count("colPageCount", 1)),
            false => fields.saturating_sub(block.saturating_mul(height)),
        };
        let left = table.left.checked_add(block.checked_mul(3)?)?;
        (own > 0 && left + 1 < MAX_COLUMNS).then(|| CellRange {
            left,
            right: left + 1,
            top,
            bottom: top + own.min(height) - 1,
        })
    });
    areas.collect()
}
