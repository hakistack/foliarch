//! Worksheets and sheets with charts.

use std::collections::HashMap;

use foliarch_core::sheet::{MAX_COLUMNS, MAX_ROWS};
use foliarch_core::{Limits, Result};
use foliarch_xls::formula::{Form, Tokens, error_name};

use super::write::Xml;
use super::{Bytes, Facts, Record, Records, area_name, cell_name, table};

/// A formula that several cells use.
enum Common<'a> {
    /// Its references move with the cell.
    Shared(Tokens<'a>),
    /// The cells share the result.
    Array,
}

/// A cell while it is read.
struct Place<'a> {
    row: u32,
    column: u32,
    /// The common formulas of the sheet, by row and column of the first cell.
    common: HashMap<[u32; 2], Common<'a>>,
    /// Whether the results of formulas are missing.
    lacks_results: bool,
}

/// Lists that XLSX files have at the end of a sheet.
#[derive(Default)]
struct Lists {
    columns: Xml,
    merges: Xml,
    links: Xml,
    tables: Xml,
    row_breaks: Xml,
    column_breaks: Xml,
    /// Single elements.
    others: Xml,
    /// Features of newer versions.
    extensions: Xml,
}

/// A number that takes four bytes.
fn small_number(bits: u32) -> f64 {
    let value = match bits & 2 {
        0 => f64::from_bits(u64::from(bits & !3) << 32),
        _ => f64::from(bits as i32 >> 2),
    };
    match bits & 1 {
        0 => value,
        _ => value / 100.0,
    }
}

/// Some programs leave the results out: all are empty texts, 0 or `#N/A`, and
/// formulas are marked to be calculated when a program opens the file.
fn lacks_results(records: Records) -> bool {
    let mut is_marked = false;
    for (id, mut bytes) in records.filter(|(id, _)| matches!(id, 8..=11)) {
        let is_missing = bytes.take(8).and_then(|_| match id {
            8 => bytes.text().map(|text| text.is_empty()),
            9 => bytes.f64().map(|value| value == 0.0),
            10 => Some(false),
            _ => bytes.u8().map(|error| error == 0x2A),
        });
        if is_missing != Some(true) {
            return false;
        }
        is_marked |= id != 9 && bytes.u16().is_some_and(|flags| flags & 2 != 0);
    }
    is_marked
}

/// The record with a formula for several cells is after that of the first cell.
fn common<'a>(mut next: Records<'a>) -> Option<([u32; 4], u16, Bytes<'a>)> {
    let is_note = |id: u16| matches!(id, 35..=38) || id >= 1024;
    let (id, mut bytes) = next.find(|(id, _)| !is_note(*id))?;
    match id {
        426 | 427 => Some((bytes.area()?, id, bytes)),
        _ => None,
    }
}

impl Facts {
    pub(super) fn sheet(
        &mut self,
        records: &mut Records,
        xml: &mut Xml,
        limits: &Limits,
    ) -> Result<()> {
        xml.root("worksheet");
        xml.tag("sheetData").open();
        let mut lists = Lists::default();
        let mut place = None;
        let lacks_results = lacks_results(records.clone());
        // Cells are only in the part for them.
        let mut in_cells = false;
        let mut has_charts = false;
        let mut breaks_columns = false;
        while let Some((id, bytes)) = records.next() {
            let result = match id {
                145 => {
                    in_cells = true;
                    Some(())
                }
                146 => {
                    in_cells = false;
                    Some(())
                }
                0 if in_cells => {
                    if place.is_some() {
                        xml.close("row");
                    }
                    let common = place.map(|place: Place| place.common).unwrap_or_default();
                    let row = row(bytes, xml);
                    place = row.map(|row| Place {
                        row,
                        // The first one comes after it.
                        column: u32::MAX,
                        common,
                        lacks_results,
                    });
                    place.as_ref().map(|_| ())
                }
                1..=18 | 62 if in_cells => match &mut place {
                    Some(place) => {
                        let start = xml.0.len();
                        let result = self.cell((id, bytes), records, place, xml, limits);
                        if result.is_none() {
                            xml.0.truncate(start);
                        }
                        result
                    }
                    None => None,
                },
                392 | 394 => {
                    breaks_columns = id == 394;
                    Some(())
                }
                396 => {
                    let list = match breaks_columns {
                        true => &mut lists.column_breaks,
                        false => &mut lists.row_breaks,
                    };
                    let index = { bytes }.u32();
                    index.map(|index| list.tag("brk").attr("id", index).end())
                }
                1041 => {
                    let xml = &mut lists.extensions;
                    if std::mem::take(&mut has_charts) {
                        xml.close("sparklines");
                        xml.close("x14:sparklineGroup");
                    }
                    let result = self.sparklines(bytes, xml);
                    has_charts = result.is_some();
                    result
                }
                1043 if has_charts => self.sparkline(bytes, &mut lists.extensions),
                _ => self.other((id, bytes), records, &mut lists),
            };
            self.known(result, "a part of a sheet");
            xml.check(limits)?;
            lists.extensions.check(limits)?;
        }
        if place.is_some() {
            xml.close("row");
        }
        xml.close("sheetData");
        if has_charts {
            lists.extensions.close("sparklines");
            lists.extensions.close("x14:sparklineGroup");
        }
        for (name, list) in [
            ("cols", lists.columns),
            ("mergeCells", lists.merges),
            ("hyperlinks", lists.links),
            ("tableParts", lists.tables),
            ("rowBreaks", lists.row_breaks),
            ("colBreaks", lists.column_breaks),
            ("extLst", lists.extensions),
        ] {
            xml.wrap(name, &list);
        }
        xml.0.push_str(&lists.others.0);
        xml.close("worksheet");
        xml.check(limits)
    }

    fn cell<'a>(
        &self,
        (id, mut bytes): Record<'a>,
        records: &Records<'a>,
        place: &mut Place<'a>,
        xml: &mut Xml,
        limits: &Limits,
    ) -> Option<()> {
        // Cells without a column are after the one before.
        let next = place.column.wrapping_add(1);
        let column = match id {
            12..=18 => next,
            _ => bytes.u32()?,
        };
        place.column = column;
        let row = place.row;
        if column >= MAX_COLUMNS {
            return None;
        }
        // The highest byte has flags.
        let style = bytes.u32()? & 0xFF_FFFF;
        let mut tag = xml.tag("c").attr("s", style);
        if column != next {
            tag = tag.attr("r", cell_name(row, column));
        }
        let mut content = Xml::default();
        let mut set = |kind, value: &str| {
            content.tag("v").value(value);
            kind
        };
        let number = |value: f64| match value.is_finite() {
            true => ("n", value.to_string()),
            false => ("e", "#NUM!".to_owned()),
        };
        let kind = match id {
            1 | 12 => None,
            8..=11 if place.lacks_results => {
                match id {
                    8 => bytes.text().map(drop)?,
                    9 => bytes.f64().map(drop)?,
                    _ => bytes.u8().map(drop)?,
                }
                None
            }
            2 | 13 => {
                let (kind, value) = number(small_number(bytes.u32()?));
                Some(set(kind, &value))
            }
            5 | 9 | 16 => {
                let (kind, value) = number(bytes.f64()?);
                Some(set(kind, &value))
            }
            3 | 11 | 14 => {
                let name = error_name(bytes.u8()?).unwrap_or("#VALUE!");
                Some(set("e", name))
            }
            4 | 10 | 15 => Some(set("b", if bytes.u8()? == 0 { "0" } else { "1" })),
            6 | 8 | 17 => Some(set("str", &bytes.text()?)),
            7 | 18 => Some(set("s", &bytes.u32()?.to_string())),
            62 => {
                content.tag("is").open();
                self.rich_text(bytes, &mut content, limits)?;
                content.close("is");
                Some("inlineStr")
            }
            _ => return None,
        };
        tag.some("t", kind).open();
        if let 8..=11 = id {
            bytes.u16()?;
            let tokens = bytes.tokens()?;
            self.cell_formula(tokens, records, place, xml);
        }
        xml.0.push_str(&content.0);
        xml.close("c");
        Some(())
    }

    fn cell_formula<'a>(
        &self,
        tokens: Tokens<'a>,
        records: &Records<'a>,
        place: &mut Place<'a>,
        xml: &mut Xml,
    ) {
        let base = (place.row, place.column);
        let own = [place.row, place.column];
        // Formulas for several cells only name the first one here.
        let first = match (tokens.main, tokens.extra) {
            (&[1, a, b, c, d], &[e, f, g, h, ..]) => {
                Some([[a, b, c, d], [e, f, g, h]].map(u32::from_le_bytes))
            }
            _ => None,
        };
        let Some(first) = first else {
            let text = self.formula(tokens, base, Form::Cell);
            if let Some(text) = text {
                xml.tag("f").text(text);
            }
            return;
        };
        if first == own
            && let Some((area, id, mut bytes)) = common(records.clone())
        {
            if id == 426 {
                place.common.insert(own, Common::Array);
                // Whether it is always calculated.
                bytes.u8();
                let tokens = bytes.tokens();
                let text = tokens.and_then(|own| self.formula(own, base, Form::Cell));
                let tag = xml.tag("f").attr("t", "array").attr("ref", area_name(area));
                tag.text(text.unwrap_or_default());
                return;
            }
            if let Some(tokens) = bytes.tokens() {
                place.common.insert(own, Common::Shared(tokens));
            }
        }
        if let Some(Common::Shared(tokens)) = place.common.get(&first)
            && let Some(text) = self.formula(*tokens, base, Form::Cell)
        {
            xml.tag("f").text(text);
        }
    }

    /// Reads a record that is not about cells.
    fn other<'a>(
        &mut self,
        (id, mut bytes): Record<'a>,
        records: &mut Records<'a>,
        lists: &mut Lists,
    ) -> Option<()> {
        let others = &mut lists.others;
        let mut related = |name| {
            let id = { bytes }.text()?;
            others.tag(name).attr("r:id", id).end();
            Some(())
        };
        match id {
            147 => {
                let fits = bytes.u16()? & 0x100 != 0;
                others.tag("sheetPr").open();
                others.tag("pageSetUpPr").flag("fitToPage", fits).end();
                others.close("sheetPr");
            }
            137 => {
                let flags = bytes.u16()?;
                others.tag("sheetViews").open();
                let tag = others.tag("sheetView").flag("showFormulas", flags & 2 != 0);
                tag.flag("rightToLeft", flags & 0x20 != 0).end();
                others.close("sheetViews");
            }
            485 => {
                let width = bytes.u32()?;
                let [digits, height, flags] = [bytes.u16()?, bytes.u16()?, bytes.u16()?];
                let width = (width != u32::MAX).then_some(f64::from(width) / 256.0);
                others
                    .tag("sheetFormatPr")
                    .some("defaultColWidth", width)
                    .attr("baseColWidth", digits)
                    .attr("defaultRowHeight", f64::from(height) / 20.0)
                    .flag("customHeight", flags & 1 != 0)
                    .flag("zeroHeight", flags & 2 != 0)
                    .end();
            }
            60 => {
                let [first, last, width] = [bytes.u32()?, bytes.u32()?, bytes.u32()?];
                let (style, flags) = (bytes.u32()?, bytes.u16()?);
                let tag = lists.columns.tag("col").attr("min", u64::from(first) + 1);
                tag.attr("max", u64::from(last) + 1)
                    .attr("width", f64::from(width) / 256.0)
                    .attr("style", style)
                    .flag("hidden", flags & 1 != 0)
                    .end();
            }
            176 => {
                let area = area_name(bytes.area()?);
                lists.merges.tag("mergeCell").attr("ref", area).end();
            }
            494 => {
                let area = area_name(bytes.area()?);
                let (id, place) = (bytes.text()?, bytes.text()?);
                let tag = lists.links.tag("hyperlink").attr("ref", area);
                tag.some("r:id", Some(id).filter(|id| !id.is_empty()))
                    .some("location", Some(place).filter(|place| !place.is_empty()))
                    .end();
            }
            476 => {
                let mut tag = others.tag("pageMargins");
                for name in ["left", "right", "top", "bottom", "header", "footer"] {
                    tag = tag.some(name, bytes.f64());
                }
                tag.end();
            }
            477 => {
                let flags = bytes.u16()?;
                let tag = others.tag("printOptions");
                tag.flag("horizontalCentered", flags & 1 != 0)
                    .flag("verticalCentered", flags & 2 != 0)
                    .flag("headings", flags & 4 != 0)
                    .flag("gridLines", flags & 8 != 0)
                    .end();
            }
            478 | 652 => page_setup(bytes, id == 652, others)?,
            479 => {
                let flags = bytes.u16()?;
                let tag = others.tag("headerFooter");
                tag.flag("differentOddEven", flags & 1 != 0)
                    .flag("differentFirst", flags & 2 != 0)
                    .flag("alignWithMargins", flags & 8 != 0)
                    .open();
                let names = [
                    "oddHeader",
                    "oddFooter",
                    "evenHeader",
                    "evenFooter",
                    "firstHeader",
                    "firstFooter",
                ];
                let mut is_known = Some(());
                for name in names {
                    let text = bytes.text();
                    is_known = is_known.and(text.map(|text| others.tag(name).text(text)));
                }
                others.close("headerFooter");
                is_known?;
            }
            161 => table::filter(bytes, records, others)?,
            550 => related("drawing")?,
            551 => related("legacyDrawing")?,
            562 => related("picture")?,
            661 => {
                let id = bytes.text()?;
                lists.tables.tag("tablePart").attr("r:id", id).end();
            }
            461 => self.conditions(bytes, records, false, others)?,
            1046 => self.conditions(bytes, records, true, &mut lists.extensions)?,
            _ => {}
        }
        Some(())
    }
}

/// Starts a row.
fn row(mut bytes: Bytes, xml: &mut Xml) -> Option<u32> {
    let row = bytes.u32().filter(|row| *row < MAX_ROWS)?;
    if bytes.0.is_empty() {
        // Some programs only write the number.
        xml.tag("row").attr("r", row + 1).open();
        return Some(row);
    }
    let (style, height, flags) = (bytes.u32()?, bytes.u16()?, bytes.u16()?);
    let is_custom = flags & 0x4000 != 0;
    xml.tag("row")
        .attr("r", row + 1)
        .some("s", is_custom.then_some(style))
        .flag("customFormat", is_custom)
        .some("ht", (height > 0).then_some(f64::from(height) / 20.0))
        .flag("customHeight", flags & 0x2000 != 0)
        .flag("hidden", flags & 0x1000 != 0)
        .open();
    Some(row)
}

fn page_setup(mut bytes: Bytes, is_chart: bool, xml: &mut Xml) -> Option<()> {
    let paper = bytes.u32()?;
    let scale = match is_chart {
        true => None,
        false => Some(bytes.u32()?),
    };
    bytes.take(12)?;
    let (first, fit, flags);
    if is_chart {
        // The other bits are for what sheets with charts do not have.
        first = i32::from(bytes.u16()? as i16);
        let own = bytes.u16()?;
        let has = |from: u16, to: u16| if own & from != 0 { to } else { 0 };
        flags = has(1, 2) | has(8, 0x40) | has(0x10, 0x80);
        fit = None;
    } else {
        first = bytes.i32()?;
        fit = Some([bytes.u32()?, bytes.u32()?]);
        flags = bytes.u16()?;
    }
    let is_set = |bit: u16| flags & bit != 0;
    let mut tag = xml.tag("pageSetup").attr("paperSize", paper);
    tag = tag.some("scale", scale).attr("firstPageNumber", first);
    if let Some([across, down]) = fit {
        tag = tag.attr("fitToWidth", across).attr("fitToHeight", down);
    }
    // The printer decides otherwise.
    if !is_set(0x40) {
        let name = if is_set(2) { "landscape" } else { "portrait" };
        tag = tag.attr("orientation", name);
    }
    if is_set(1) {
        tag = tag.attr("pageOrder", "overThenDown");
    }
    if is_set(0x20) {
        tag = tag.attr("cellComments", "asDisplayed");
    }
    tag.flag("useFirstPageNumber", is_set(0x80)).end();
    Some(())
}
