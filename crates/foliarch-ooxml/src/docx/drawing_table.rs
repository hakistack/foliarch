//! Reader for the tables of DrawingML, which are objects on slides.

use foliarch_core::drawing::{
    DrawingContent, Fill, Table, TableCell, TableLine, TableRow, TextBox, TextFit,
};
use foliarch_core::word::{Alignment, CellAlign, Rgb, TextDirection};
use foliarch_core::{Result, Twips};
use roxmltree::{Document, Node};

use super::body::BodyReader;
use super::color;
use super::drawing::{child, emu, has_paint};
use super::geometry::WHOLE;
use super::linked::INSETS;
use super::paint::style_reference;
use super::plain_text::TextLook;
use super::xml::{integer, is_on};

/// The table styles of Office, which files refer to without defining them. In
/// them, `@1` stands for a colour of the theme and `@2` for the next one.
///
/// Written by `tools/drawing_table_styles.py`, which says where they come from.
const STYLES: &str = include_str!("drawing_table_styles.txt");

/// Most columns and rows, which are more than PowerPoint allows.
const MAX_CELLS: usize = 1000;

/// Which special parts of a table have formatting of their own.
struct Look {
    first_row: bool,
    last_row: bool,
    first_column: bool,
    last_column: bool,
    row_bands: bool,
    column_bands: bool,
}

/// A cell in the file and where it is.
struct Place<'a, 'i> {
    node: Node<'a, 'i>,
    row: usize,
    column: usize,
    span: [usize; 2],
}

/// Rows and columns from the first to the last one of a part of a table.
#[derive(Clone, Copy)]
struct Region {
    rows: [usize; 2],
    columns: [usize; 2],
}

/// A border with the rank of what sets it.
type Edge = (usize, Option<TableLine>);

/// The rank of the formatting of a cell itself.
const OWN: usize = 100;

impl Look {
    fn read(props: Option<Node>) -> Self {
        let is_set = |name| {
            let value = props.and_then(|n| n.attribute(name));
            value.is_some_and(|v| is_on(Some(v)))
        };
        Self {
            first_row: is_set("firstRow"),
            last_row: is_set("lastRow"),
            first_column: is_set("firstCol"),
            last_column: is_set("lastCol"),
            row_bands: is_set("bandRow"),
            column_bands: is_set("bandCol"),
        }
    }

    /// The parts of a style that a cell belongs to, the weakest first.
    fn parts(
        &self,
        [row, column]: [usize; 2],
        [rows, columns]: [usize; 2],
    ) -> Vec<(&'static str, Region)> {
        let all_rows = [0, rows - 1];
        let all_columns = [0, columns - 1];
        let own_row = Region {
            rows: [row; 2],
            columns: all_columns,
        };
        let own_column = Region {
            rows: all_rows,
            columns: [column; 2],
        };
        let corner = Region {
            rows: [row; 2],
            columns: [column; 2],
        };
        let is_first_row = self.first_row && row == 0;
        let is_last_row = self.last_row && row + 1 == rows && !is_first_row;
        let is_first_column = self.first_column && column == 0;
        let is_last_column = self.last_column && column + 1 == columns && !is_first_column;
        let is_odd = |index: usize, first: bool| (index - usize::from(first)).is_multiple_of(2);
        let mut out = vec![(
            "wholeTbl",
            Region {
                rows: all_rows,
                columns: all_columns,
            },
        )];
        let in_row = !is_first_row && !is_last_row;
        let in_column = !is_first_column && !is_last_column;
        if self.column_bands && in_row && in_column {
            out.push(match is_odd(column, self.first_column) {
                true => ("band1V", own_column),
                false => ("band2V", own_column),
            });
        }
        if self.row_bands && in_row {
            out.push(match is_odd(row, self.first_row) {
                true => ("band1H", own_row),
                false => ("band2H", own_row),
            });
        }
        if is_last_column {
            out.push(("lastCol", own_column));
        }
        if is_first_column {
            out.push(("firstCol", own_column));
        }
        if is_last_row {
            out.push(("lastRow", own_row));
        }
        if is_first_row {
            out.push(("firstRow", own_row));
        }
        let name = match (is_first_row, is_last_row, is_first_column, is_last_column) {
            (true, _, true, _) => "nwCell",
            (true, _, _, true) => "neCell",
            (_, true, true, _) => "swCell",
            (_, true, _, true) => "seCell",
            _ => return out,
        };
        out.push((name, corner));
        out
    }
}

/// The definition of one of Office's styles.
fn built_in(id: &str) -> Option<String> {
    let mut families = "";
    let mut found = None;
    for line in STYLES.lines() {
        if let Some((name, source)) = line.split_once(" <") {
            if found.is_some_and(|(family, _)| family == name) {
                families = source;
            }
        } else if let Some((known, rest)) = line.split_once(' ')
            && known == id
        {
            found = rest.split_once(' ');
        }
    }
    let (_, first) = found?;
    let next = match first {
        "accent1" => "accent2",
        "accent3" => "accent4",
        "accent5" => "accent6",
        _ => first,
    };
    let source = families.replace("@1", first).replace("@2", next);
    Some(format!("<{source}"))
}

/// Which side of a cell is `side`, for the left, top, right and bottom, in a
/// region: one of its edges, or a line inside it.
fn side_name(side: usize, place: &Place, region: &Region) -> &'static str {
    let ends = [
        place.column == region.columns[0],
        place.row == region.rows[0],
        place.column + place.span[0] > region.columns[1],
        place.row + place.span[1] > region.rows[1],
    ];
    match (ends[side], side) {
        (true, 0) => "left",
        (true, 1) => "top",
        (true, 2) => "right",
        (true, _) => "bottom",
        (false, 0 | 2) => "insideV",
        (false, _) => "insideH",
    }
}

/// The stronger of two borders between cells, or the visible one.
fn stronger(own: Option<Edge>, other: Option<Edge>) -> Option<Edge> {
    let rank = |edge: &Option<Edge>| edge.map(|(rank, line)| (rank, line.is_some()));
    if rank(&other) > rank(&own) {
        other
    } else {
        own
    }
}

impl BodyReader<'_, '_, '_> {
    /// Reads `a:tbl`.
    pub fn drawing_table(&mut self, node: Node) -> Result<DrawingContent> {
        let props = child(node, "tblPr");
        let look = Look::read(props);
        let children = |n: Node<'_, '_>, name: &'static str| {
            let found = n.children().filter(move |n| n.tag_name().name() == name);
            found.take(MAX_CELLS).map(|n| n.id()).collect::<Vec<_>>()
        };
        let document = node.document();
        let at = |id| document.get_node(id);
        let grid = child(node, "tblGrid").map_or_else(Vec::new, |n| children(n, "gridCol"));
        let widths = grid.into_iter().filter_map(at);
        let columns: Vec<_> = widths
            .map(|n| emu(n, "w").unwrap_or_default().max(Twips::ZERO))
            .collect();
        let rows: Vec<_> = children(node, "tr").into_iter().filter_map(at).collect();
        if columns.is_empty() || rows.is_empty() {
            return Ok(DrawingContent::Table(Table::default().into()));
        }

        let id = props.and_then(|n| child(n, "tableStyleId"));
        let id = id.and_then(|n| n.text()).map(str::trim);
        let defined = self.slide.as_ref().and_then(|slide| slide.table_styles);
        let defined = defined.and_then(|list| {
            let mut styles = list.children();
            styles.find(|n| id.is_some() && n.attribute("styleId") == id)
        });
        let source = match (defined, id) {
            (None, Some(id)) => built_in(id),
            _ => None,
        };
        let known = source.as_deref().map(Document::parse).and_then(Result::ok);
        let style = props
            .and_then(|n| child(n, "tableStyle"))
            .or(defined)
            .or(known.as_ref().map(|doc| doc.root_element()));
        if style.is_none() && id.is_some() {
            self.ctx.approximated(
                "pptx.table-style",
                "the style of a table is not in the file and not one of Office",
            );
        }

        let mut places = Vec::new();
        // Which cell covers each position.
        let mut owners = vec![vec![None; columns.len()]; rows.len()];
        for (row, n) in rows.iter().enumerate() {
            let cells = children(*n, "tc").into_iter().filter_map(at);
            for (column, node) in cells.enumerate().take(columns.len()) {
                let is_covered = ["hMerge", "vMerge"].into_iter().any(|name| {
                    let value = node.attribute(name);
                    value.is_some_and(|v| is_on(Some(v)))
                });
                if is_covered || owners[row][column].is_some() {
                    continue;
                }
                let span = |name, most: usize| {
                    let span = node.attribute(name).and_then(integer).unwrap_or(1);
                    (span.max(1) as usize).min(most)
                };
                let span = [
                    span("gridSpan", columns.len() - column),
                    span("rowSpan", rows.len() - row),
                ];
                for owners in &mut owners[row..row + span[1]] {
                    owners[column..column + span[0]].fill(Some(places.len()));
                }
                places.push(Place {
                    node,
                    row,
                    column,
                    span,
                });
            }
        }

        let size = [rows.len(), columns.len()];
        let mut edges = Vec::new();
        for place in &places {
            let parts = look.parts([place.row, place.column], size);
            let props = child(place.node, "tcPr");
            let mut own = [None; 4];
            for (side, name) in ["lnL", "lnT", "lnR", "lnB"].into_iter().enumerate() {
                for (rank, (part, region)) in parts.iter().enumerate() {
                    let name = side_name(side, place, region);
                    if let Some(line) = self.style_border(style, part, name)? {
                        own[side] = Some((rank, line));
                    }
                }
                if let Some(n) = props.and_then(|n| child(n, name)).filter(has_paint) {
                    own[side] = Some((OWN, self.table_line(Some(n), None)?));
                }
            }
            edges.push(own);
        }

        let mut out: Vec<_> = rows
            .iter()
            .map(|n| TableRow {
                height: emu(*n, "h").unwrap_or_default().max(Twips::ZERO),
                cells: Vec::new(),
            })
            .collect();
        for (index, place) in places.iter().enumerate() {
            let (row, column) = (place.row, place.column);
            let owner = |row: Option<usize>, column: Option<usize>| {
                let owner = *owners.get(row?)?.get(column?)?;
                owner.map(|owner: usize| edges[owner])
            };
            let next = [
                owner(Some(row), column.checked_sub(1)).and_then(|e| e[2]),
                owner(row.checked_sub(1), Some(column)).and_then(|e| e[3]),
                owner(Some(row), Some(column + place.span[0])).and_then(|e| e[0]),
                owner(Some(row + place.span[1]), Some(column)).and_then(|e| e[1]),
            ];
            let mut borders = [None; 4];
            for (side, border) in borders.iter_mut().enumerate() {
                let edge = stronger(edges[index][side], next[side]);
                *border = edge.and_then(|(_, line)| line);
            }
            let parts = look.parts([row, column], size);
            let cell = self.table_cell(place, style, &parts, borders)?;
            out[row].cells.push(cell);
        }

        let mut background = match props {
            Some(n) => self.fill(n)?.flatten(),
            None => None,
        };
        if background.is_none()
            && let Some(n) = style.and_then(|n| child(n, "tblBg"))
        {
            background = self.style_fill(n)?.flatten();
        }
        Ok(DrawingContent::Table(
            Table {
                columns,
                rows: out,
                background,
                has_headers: [look.first_row, look.first_column],
            }
            .into(),
        ))
    }

    /// The border that a part of a style sets. The inner `None` means that it
    /// removes that of weaker parts.
    fn style_border(
        &mut self,
        style: Option<Node>,
        part: &str,
        side: &str,
    ) -> Result<Option<Option<TableLine>>> {
        let part = style.and_then(|n| child(n, part));
        let cell = part.and_then(|n| child(n, "tcStyle"));
        let border = cell.and_then(|n| child(child(n, "tcBdr")?, side));
        let Some(border) = border else {
            return Ok(None);
        };
        if let Some(line) = child(border, "ln") {
            return Ok(Some(self.table_line(Some(line), None)?));
        }
        match style_reference(Some(border), "lnRef") {
            Some(reference) => Ok(Some(self.table_line(None, Some(reference))?)),
            None => Ok(None),
        }
    }

    fn table_line(
        &mut self,
        line: Option<Node>,
        style: Option<(Node, i32)>,
    ) -> Result<Option<TableLine>> {
        let double = line.and_then(|n| n.attribute("cmpd")) == Some("dbl");
        let (stroke, _) = match double {
            true => self.single_line(line, style)?,
            false => self.line(line, style)?,
        };
        Ok(stroke.map(|stroke| TableLine { stroke, double }))
    }

    /// The fill of a part of a style.
    fn style_fill(&mut self, node: Node) -> Result<Option<Option<Fill>>> {
        if let Some(fill) = child(node, "fill") {
            return self.fill(fill);
        }
        Ok(style_reference(Some(node), "fillRef").map(|(n, index)| {
            let color = color::read(n, &self.ctx.theme).unwrap_or(Rgb(0, 0, 0));
            Some(self.theme_fill(color, index as usize - 1))
        }))
    }

    fn table_cell(
        &mut self,
        place: &Place,
        style: Option<Node>,
        parts: &[(&str, Region)],
        borders: [Option<TableLine>; 4],
    ) -> Result<TableCell> {
        let mut look = TextLook::default();
        let mut fill = None;
        for (name, _) in parts {
            let Some(part) = style.and_then(|n| child(n, name)) else {
                continue;
            };
            if let Some(cell) = child(part, "tcStyle") {
                fill = self.style_fill(cell)?.or(fill);
            }
            let Some(text) = child(part, "tcTxStyle") else {
                continue;
            };
            let on = |name| match text.attribute(name) {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            };
            (look.bold, look.italic) = (on("b").or(look.bold), on("i").or(look.italic));
            let theme = &self.ctx.theme;
            let reference = child(text, "fontRef");
            let color = color::read_transparent(text, theme);
            let color = color.or_else(|| color::read_transparent(reference?, theme));
            look.color = color.or(look.color);
            let own = child(text, "font").and_then(|n| child(n, "latin")?.attribute("typeface"));
            let font = own.or_else(|| match reference?.attribute("idx")? {
                "major" => Some("+mj-lt"),
                "minor" => Some("+mn-lt"),
                _ => None,
            });
            look.font = font.map(Into::into).or(look.font);
        }

        let props = child(place.node, "tcPr");
        if let Some(props) = props {
            fill = self.fill(props)?.or(fill);
        }
        let attribute = |name| props.and_then(|n| n.attribute(name));
        let mut insets = INSETS;
        for (inset, name) in insets.iter_mut().zip(["marL", "marT", "marR", "marB"]) {
            *inset = props.and_then(|n| emu(n, name)).unwrap_or(*inset);
        }
        let blocks = match child(place.node, "txBody") {
            Some(text) => self.plain_text(text, look)?,
            None => Vec::new(),
        };
        let mut diagonals = [None; 2];
        for (diagonal, name) in diagonals.iter_mut().zip(["lnTlToBr", "lnBlToTr"]) {
            if let Some(n) = props.and_then(|n| child(n, name)) {
                *diagonal = self.line(Some(n), None)?.0;
            }
        }
        Ok(TableCell {
            column: place.column,
            span: place.span,
            fill: fill.flatten(),
            borders,
            diagonals,
            text: TextBox {
                blocks: blocks.into(),
                before: Vec::new(),
                continues: false,
                area: WHOLE,
                insets,
                direction: self.text_direction(attribute("vert").unwrap_or("horz")),
                stays_upright: false,
                rotation: 0.0,
                clips: false,
                align: match attribute("anchor") {
                    Some("ctr") => CellAlign::Center,
                    Some("b") => CellAlign::Bottom,
                    _ => CellAlign::Top,
                },
                place: attribute("anchorCtr")
                    .is_some_and(|v| is_on(Some(v)))
                    .then_some(Alignment::Center),
                columns: None,
                fit: TextFit::Spill,
                color: None,
                warp: None,
            },
        })
    }

    /// Reads `ST_TextVerticalType`.
    pub fn text_direction(&mut self, name: &str) -> TextDirection {
        if name.starts_with("wordArt") {
            self.ctx.approximated(
                "docx.vertical-text",
                "letters that stand upright below each other are turned",
            );
        }
        match name {
            "horz" => TextDirection::Horizontal,
            "vert270" => TextDirection::Up,
            "eaVert" => TextDirection::Upright,
            "mongolianVert" => TextDirection::UprightFromLeft,
            _ => TextDirection::Down,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_style_of_office_is_defined() {
        let ids = STYLES.lines().filter(|line| line.starts_with('{'));
        let mut count = 0;
        for id in ids.filter_map(|line| line.split(' ').next()) {
            let source = built_in(id).unwrap();
            let doc = Document::parse(&source).unwrap();
            assert!(child(doc.root_element(), "wholeTbl").is_some(), "{id}");
            assert!(!source.contains('@'), "{id}");
            count += 1;
        }
        assert_eq!(count, 73);
    }

    #[test]
    fn stronger_parts_come_last() {
        let look = Look {
            first_row: true,
            last_row: false,
            first_column: true,
            last_column: false,
            row_bands: true,
            column_bands: false,
        };
        let names = |cell| {
            let parts = look.parts(cell, [4, 3]);
            parts.iter().map(|(name, _)| *name).collect::<Vec<_>>()
        };
        assert_eq!(
            names([0, 0]),
            ["wholeTbl", "firstCol", "firstRow", "nwCell"]
        );
        assert_eq!(names([1, 0]), ["wholeTbl", "band1H", "firstCol"]);
        assert_eq!(names([2, 2]), ["wholeTbl", "band2H"]);
    }
}
