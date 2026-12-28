//! Reader for the tables on slides.

use foliarch_core::drawing::{Fill, LineCap, Stroke, Table, TableCell, TableLine, TableRow};
use foliarch_core::geometry::WHOLE;
use foliarch_core::word::{Border, BorderStyle};
use foliarch_core::{DiagnosticKind, Result, Twips};
use roxmltree::Node;

use crate::graphic::{GRAPHIC, Look};
use crate::object::{FILL, Objects, twips};
use crate::page::repeated;
use crate::paragraph::{PARAGRAPH, sides};
use crate::xml::{child, color, get, is, is_true, length, local};

/// Properties of cells that programs other than LibreOffice use.
const CELL: &str = "style:table-cell-properties";
/// Most columns and rows, whatever a document repeats.
const MOST: u32 = 1000;
/// Most cells. PowerPoint has at most 75 rows and columns.
const MAX_CELLS: usize = 50_000;

/// What a table says about the cells at its edges.
struct Design<'d, 'x> {
    template: Option<Node<'d, 'x>>,
    /// Whether the first and last rows, and the first and last columns, look
    /// different, and then rows and columns in turn.
    uses: [bool; 6],
}

impl<'d, 'x: 'd> Design<'d, 'x> {
    /// The style of a cell that names none.
    fn style(&self, [row, column]: [usize; 2], [rows, columns]: [usize; 2]) -> Option<&'d str> {
        let is_there = [
            row == 0,
            row + 1 == rows,
            column == 0,
            column + 1 == columns,
            true,
            true,
        ];
        let names = [
            "table:first-row",
            "table:last-row",
            "table:first-column",
            "table:last-column",
            match row % 2 == 0 {
                true => "table:even-rows",
                false => "table:odd-rows",
            },
            match column % 2 == 0 {
                true => "table:even-columns",
                false => "table:odd-columns",
            },
        ];
        // LibreOffice reads both (`XMLTableTemplateContext` in
        // `xmloff/source/table/XMLTableImport.cxx`), and older programs wrote the second.
        let own = |name: &str| {
            let n = child(self.template?, name)?;
            get(n, "table:style-name").or_else(|| get(n, "text:style-name"))
        };
        let mut all = names.iter().zip(is_there).zip(self.uses);
        let special = all.find_map(|((name, is_there), is_used)| {
            (is_there && is_used).then(|| own(name)).flatten()
        });
        special.or_else(|| own("table:body"))
    }
}

/// Rows of a table with those in groups.
fn rows<'d, 'x: 'd>(n: Node<'d, 'x>, out: &mut Vec<Node<'d, 'x>>) {
    for n in n.children() {
        match local(n, "table") {
            "table-row" => {
                let count = repeated(n, "table:number-rows-repeated", MOST) as usize;
                let room = (MOST as usize).saturating_sub(out.len());
                out.extend(std::iter::repeat_n(n, count.min(room)));
            }
            "table-header-rows" | "table-rows" | "table-row-group" => rows(n, out),
            _ => {}
        }
    }
}

impl<'a, 'd: 'a, 'x: 'd> Objects<'a, '_, 'd, 'x> {
    /// Reads a table in a frame with an area.
    pub fn table(&mut self, n: Node<'d, 'x>, area: [f64; 4]) -> Result<Table> {
        let styles = self.styles;
        let name = get(n, "table:template-name").unwrap_or_default();
        let is_used = |what| is_true(get(n, what));
        let design = Design {
            template: styles.templates.get(name).copied(),
            uses: [
                "table:use-first-row-styles",
                "table:use-last-row-styles",
                "table:use-first-column-styles",
                "table:use-last-column-styles",
                "table:use-banding-rows-styles",
                "table:use-banding-columns-styles",
            ]
            .map(is_used),
        };
        let mut columns = Vec::new();
        let mut usual = Vec::new();
        let inside = n.descendants().filter(|own| is(*own, "table:table-column"));
        for own in inside {
            let chain = styles.chain("table-column", get(own, "table:style-name"));
            let width = chain.get("style:table-column-properties", "style:column-width");
            let count = repeated(own, "table:number-columns-repeated", MOST) as usize;
            let count = count.min((MOST as usize).saturating_sub(columns.len()));
            columns.extend(std::iter::repeat_n(width.and_then(length), count));
            let name = get(own, "table:default-cell-style-name");
            usual.extend(std::iter::repeat_n(name, count));
        }
        let missing = columns.iter().filter(|width| width.is_none()).count();
        let known = columns.iter().flatten().map(|width| width.0);
        let known = known.fold(0, i32::saturating_add);
        let share = twips(area[2]).0.saturating_sub(known).max(0) / missing.max(1) as i32;
        let columns: Vec<_> = columns
            .into_iter()
            .map(|width| width.unwrap_or(Twips(share)))
            .collect();

        let mut all = Vec::new();
        rows(n, &mut all);
        let most = MAX_CELLS / columns.len().max(1);
        if all.len() > most {
            all.truncate(most);
            self.diagnostics.report(
                DiagnosticKind::Unsupported,
                "odp.table",
                format!("the rows of a table after the first {most} were dropped"),
            );
        }
        let size = [all.len(), columns.len()];
        let [first_row, _, first_column, ..] = design.uses;
        let mut out = Table {
            columns,
            rows: Vec::new(),
            background: None,
            has_headers: [first_row, first_column],
        };
        for (index, row) in all.into_iter().enumerate() {
            let chain = styles.chain("table-row", get(row, "table:style-name"));
            let height = |name| {
                let own = chain.get("style:table-row-properties", name);
                own.and_then(length)
            };
            let height = height("style:row-height").or_else(|| height("style:min-row-height"));
            let mut own = TableRow {
                height: height.unwrap_or_default(),
                cells: Vec::new(),
            };
            let mut column = 0;
            for cell in row.children().filter(Node::is_element) {
                let count = repeated(cell, "table:number-columns-repeated", MOST) as usize;
                let is_covered = is(cell, "table:covered-table-cell");
                if !is_covered && !is(cell, "table:table-cell") {
                    continue;
                }
                for _ in 0..count {
                    if column >= size[1] {
                        break;
                    }
                    if !is_covered {
                        let name = get(cell, "table:style-name")
                            .or_else(|| get(row, "table:default-cell-style-name"))
                            .or(usual[column]);
                        let design = design.style([index, column], size);
                        let names = [name.or(design), design];
                        own.cells.push(self.cell(cell, names, column)?);
                    }
                    column += 1;
                }
            }
            out.rows.push(own);
        }
        // They fill the frame (`TableLayouter::LayoutTableHeight`).
        let whole: i64 = out.rows.iter().map(|row| i64::from(row.height.0)).sum();
        let room = i64::from(twips(area[3]).0);
        if room > whole {
            let count = out.rows.len().max(1) as i64;
            for row in &mut out.rows {
                let own = i64::from(row.height.0);
                let height = match whole > 0 {
                    true => own * room / whole,
                    false => room / count,
                };
                row.height = Twips(height as i32);
            }
        }
        Ok(out)
    }

    fn cell(
        &mut self,
        n: Node<'d, 'x>,
        [name, design]: [Option<&'d str>; 2],
        column: usize,
    ) -> Result<TableCell> {
        let mut chain = self.styles.chain("table-cell", name);
        // The style of the cell only adds to that of the design.
        let is_own = |n: &Node| get(*n, "style:parent-style-name").is_some();
        if name != design && !chain.styles.last().is_some_and(is_own) {
            chain
                .styles
                .extend(self.styles.chain("table-cell", design).styles);
        }
        // Cells without a design look like other shapes where they say nothing.
        let has_design = chain.styles.iter().any(is_own) || chain.styles.len() > 1;
        let usual = match has_design {
            true => self.styles.chain("graphic", None),
            false => self.styles.chain("graphic", Some("standard")),
        };
        chain.styles.extend(usual.styles);
        let look = Look {
            styles: self.styles,
            chain,
            kind: GRAPHIC,
            base: "",
        };
        let has_fill = look.get("draw:fill").is_some_and(|fill| fill != "none")
            || look.get("draw:fill").is_none() && look.get("draw:fill-color").is_some();
        let plain = look.chain.get(CELL, "fo:background-color").and_then(color);
        let fill = match has_fill {
            true => look.fill(FILL, self.files, self.diagnostics)?,
            false => plain.map(Fill::from),
        };
        let mut borders = [None; 4];
        for own in look.chain.properties(CELL).rev() {
            sides(own, &mut borders, &mut Default::default());
        }
        for own in look.chain.properties(PARAGRAPH).rev() {
            sides(own, &mut borders, &mut Default::default());
        }
        let [top, right, bottom, left] = borders;
        let span = |name| repeated(n, name, MOST) as usize;
        Ok(TableCell {
            column,
            span: [
                span("table:number-columns-spanned"),
                span("table:number-rows-spanned"),
            ],
            fill,
            borders: [left, top, right, bottom].map(|border| border.map(line)),
            diagonals: [None; 2],
            text: self.text_box(n, &look, WHOLE),
        })
    }
}

fn line(border: Border) -> TableLine {
    TableLine {
        stroke: Stroke {
            color: border.color,
            opacity: 1.0,
            width: border.width.0 as f32,
            dash: match border.style {
                BorderStyle::Dotted => Stroke::dashes("sysDot").into(),
                BorderStyle::Dashed => Stroke::dashes("sysDash").into(),
                _ => Default::default(),
            },
            dash_unit: None,
            cap: LineCap::Flat,
        },
        double: border.style == BorderStyle::Double,
    }
}
