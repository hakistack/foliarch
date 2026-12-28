//! Tables and pivot tables.

use foliarch_core::{Limits, Result};

use super::write::Xml;
use super::{Bytes, Facts, Records, area_name};

/// The names of functions that make subtotals of pivot tables, by number.
const TOTALS: [&str; 15] = [
    "data", "default", "sum", "countA", "avg", "max", "min", "product", "count", "stdDev",
    "stdDevP", "var", "varP", "grand", "blank",
];

/// What the first record of a table says.
pub(super) struct Head {
    area: [u32; 4],
    pub id: u32,
    has_header: bool,
    has_totals: bool,
    pub name: String,
}

impl Head {
    pub fn read(bytes: &mut Bytes) -> Option<Self> {
        let area = bytes.area()?;
        bytes.u32()?;
        let [id, header, totals] = [bytes.u32()?, bytes.u32()?, bytes.u32()?];
        bytes.take(4 + 7 * 4)?;
        let (own, shown) = (bytes.text()?, bytes.text()?);
        Some(Self {
            area,
            id,
            has_header: header != 0,
            has_totals: totals != 0,
            name: if shown.is_empty() { own } else { shown },
        })
    }
}

/// The heading of a column of a table.
pub(super) fn column(bytes: &mut Bytes) -> Option<String> {
    bytes.take(6 * 4)?;
    let (own, shown) = (bytes.text()?, bytes.text()?);
    Some(if shown.is_empty() { own } else { shown })
}

/// Writes a filter up to its last record.
pub(super) fn filter(first: Bytes, records: &mut Records, xml: &mut Xml) -> Option<()> {
    let area = { first }.area();
    let mut own = Xml::default();
    let mut is_used = false;
    for (id, _) in records {
        match id {
            162 => break,
            163 => is_used = false,
            // What the column is filtered by is of no interest.
            164 if is_used => {
                own.tag("filterColumn").open();
                own.tag("filters").end();
                own.close("filterColumn");
            }
            // Notes about versions.
            35..=38 | 1024.. => {}
            _ => is_used = true,
        }
    }
    xml.tag("autoFilter").attr("ref", area_name(area?)).open();
    xml.0.push_str(&own.0);
    xml.close("autoFilter");
    Some(())
}

/// Writes the name of a style and which parts of it are shown.
fn style(mut bytes: Bytes, name: &'static str, xml: &mut Xml) -> Option<()> {
    let flags = bytes.u16()?;
    let own = bytes.text()?;
    let mut tag = xml.tag(name).attr("name", own);
    // Tables and pivot tables have names of their own for the same.
    let names = [
        ["showFirstColumn"].as_slice(),
        &["showLastColumn"],
        &["showRowStripes"],
        &["showColumnStripes", "showColStripes"],
        &["showRowHeaders"],
        &["showColHeaders"],
    ];
    for (bit, names) in names.into_iter().enumerate() {
        for name in names {
            tag = tag.flag(name, flags >> bit & 1 != 0);
        }
    }
    tag.end();
    Some(())
}

impl Facts {
    pub(super) fn table(
        &mut self,
        records: &mut Records,
        xml: &mut Xml,
        limits: &Limits,
    ) -> Result<()> {
        let mut own = Xml::default();
        let mut columns = Xml::default();
        let mut head = None;
        while let Some((id, mut bytes)) = records.next() {
            let result = match id {
                343 => {
                    head = Head::read(&mut bytes);
                    head.is_some().then_some(())
                }
                161 => filter(bytes, records, &mut own),
                347 => column(&mut bytes).map(|name| {
                    // Headings are written like the text of cells.
                    let name = name.replace("_x", "_x005F_x");
                    columns.tag("tableColumn").attr("name", name).end();
                }),
                513 => style(bytes, "tableStyleInfo", &mut own),
                _ => Some(()),
            };
            self.known(result, "a part of a table");
            columns.check(limits)?;
            own.check(limits)?;
        }
        if let Some(head) = head {
            let tag = xml.tag("table").attr("displayName", head.name);
            tag.attr("ref", area_name(head.area))
                .flag("headerRowCount", head.has_header)
                .flag("totalsRowCount", head.has_totals)
                .open();
        } else {
            xml.tag("table").open();
        }
        xml.0.push_str(&own.0);
        xml.wrap("tableColumns", &columns);
        xml.close("table");
        Ok(())
    }

    pub(super) fn pivot(
        &mut self,
        records: &mut Records,
        xml: &mut Xml,
        limits: &Limits,
    ) -> Result<()> {
        let mut own = Xml::default();
        let mut pages = Xml::default();
        let mut items = Xml::default();
        let mut is_across = false;
        // The rows or columns that are listed.
        let mut list = "rowItems";
        for (id, mut bytes) in records {
            let result = match id {
                280 => (|| {
                    bytes.take(5)?;
                    is_across = bytes.u8()? & 8 != 0;
                    Some(())
                })(),
                314 => (|| {
                    let area = bytes.area()?;
                    let [_, row, column] = [bytes.u32()?, bytes.u32()?, bytes.u32()?];
                    let [rows, columns] = [bytes.u32()?, bytes.u32()?];
                    // XLSX files count from the start of the table.
                    let row = row.saturating_sub(area[0]);
                    let column = column.saturating_sub(area[2]);
                    let tag = own.tag("location").attr("ref", area_name(area));
                    tag.attr("firstDataRow", row)
                        .attr("firstDataCol", column)
                        .attr("rowPageCount", rows)
                        .attr("colPageCount", columns)
                        .end();
                    Some(())
                })(),
                309 | 311 => bytes.u32().map(|count| {
                    let name = if id == 309 { "rowFields" } else { "colFields" };
                    own.tag(name).open();
                    for _ in 0..count.min(bytes.0.len() as u32 / 4) {
                        own.tag("field").end();
                    }
                    own.close(name);
                }),
                289 => {
                    pages.tag("pageField").end();
                    Some(())
                }
                299 | 301 => {
                    list = if id == 299 { "rowItems" } else { "colItems" };
                    Some(())
                }
                300 | 302 => {
                    own.wrap(list, &items);
                    items.0.clear();
                    Some(())
                }
                297 => (|| {
                    let shared = bytes.u16()?;
                    let kind = TOTALS.get(usize::from(bytes.u8()?))?;
                    bytes.u8()?;
                    let count = bytes.u32()?;
                    items.tag("i").attr("r", shared).attr("t", kind).open();
                    // Excel allows as many fields.
                    for _ in 0..count.min(256) {
                        items.tag("x").end();
                    }
                    items.close("i");
                    Some(())
                })(),
                513 => style(bytes, "pivotTableStyleInfo", &mut own),
                _ => Some(()),
            };
            self.known(result, "a part of a pivot table");
            items.check(limits)?;
            own.check(limits)?;
        }
        let tag = xml.tag("pivotTableDefinition");
        tag.flag("pageOverThenDown", is_across).open();
        xml.0.push_str(&own.0);
        xml.wrap("pageFields", &pages);
        xml.close("pivotTableDefinition");
        Ok(())
    }
}
