//! Fonts, fills, borders and the formats of cells.

use foliarch_core::excel::{LINES, PATTERNS};
use foliarch_core::{Limits, Result};

use super::write::Xml;
use super::{Bytes, Facts, Header, Records};

/// Names of horizontal alignments, by number.
const HORIZONTAL: [&str; 8] = [
    "general",
    "left",
    "center",
    "right",
    "fill",
    "justify",
    "centerContinuous",
    "distributed",
];

/// Names of vertical alignments, by number.
const VERTICAL: [&str; 5] = ["top", "center", "bottom", "justify", "distributed"];

/// Names of the parts of tables and pivot tables that styles are about, by
/// number.
const PARTS: [&str; 28] = [
    "wholeTable",
    "headerRow",
    "totalRow",
    "firstColumn",
    "lastColumn",
    "firstRowStripe",
    "secondRowStripe",
    "firstColumnStripe",
    "secondColumnStripe",
    "firstHeaderCell",
    "lastHeaderCell",
    "firstTotalCell",
    "lastTotalCell",
    "firstSubtotalColumn",
    "secondSubtotalColumn",
    "thirdSubtotalColumn",
    "firstSubtotalRow",
    "secondSubtotalRow",
    "thirdSubtotalRow",
    "blankRow",
    "firstColumnSubheading",
    "secondColumnSubheading",
    "thirdColumnSubheading",
    "firstRowSubheading",
    "secondRowSubheading",
    "thirdRowSubheading",
    "pageFieldLabels",
    "pageFieldValues",
];

/// A colour as an element, unless it is the automatic one.
pub(super) fn color(bytes: &mut Bytes, name: &'static str, xml: &mut Xml) -> Option<()> {
    let [kind, index, low, high, red, green, blue, _] = bytes.array()?;
    let tint = f64::from(i16::from_le_bytes([low, high])) / 32_767.0;
    // The lowest bit says whether the last bytes are up to date.
    let (attribute, value) = match kind >> 1 {
        1 => ("indexed", index.to_string()),
        2 => ("rgb", format!("FF{red:02X}{green:02X}{blue:02X}")),
        3 => ("theme", index.to_string()),
        _ => return Some(()),
    };
    let tag = xml.tag(name).attr(attribute, value);
    tag.some("tint", (tint != 0.0).then_some(tint)).end();
    Some(())
}

fn font(mut bytes: Bytes, xml: &mut Xml) -> Option<()> {
    let [size, flags, weight, script] = [bytes.u16()?, bytes.u16()?, bytes.u16()?, bytes.u16()?];
    let [underline, family, _, _] = bytes.array()?;
    let mut own = Xml::default();
    color(&mut bytes, "color", &mut own)?;
    bytes.u8()?;
    let name = bytes.text()?;
    let mut set = |name, is_set| {
        if is_set {
            xml.tag(name).end();
        }
    };
    set("b", weight > 450);
    set("i", flags & 2 != 0);
    set("strike", flags & 8 != 0);
    set("outline", flags & 0x10 != 0);
    set("shadow", flags & 0x20 != 0);
    decoration(underline.into(), script, xml);
    let size = f64::from(size) / 20.0;
    xml.tag("sz").attr("val", size).end();
    xml.0.push_str(&own.0);
    xml.tag("name").attr("val", name).end();
    xml.tag("family").attr("val", family).end();
    Some(())
}

/// Writes how text is underlined and raised, if it is.
fn decoration(underline: u16, script: u16, xml: &mut Xml) {
    let underline = match underline {
        0 => None,
        2 => Some("double"),
        0x21 => Some("singleAccounting"),
        0x22 => Some("doubleAccounting"),
        _ => Some("single"),
    };
    if let Some(name) = underline {
        xml.tag("u").attr("val", name).end();
    }
    if let 1 | 2 = script {
        let names = ["superscript", "subscript"];
        let name = names[usize::from(script) - 1];
        xml.tag("vertAlign").attr("val", name).end();
    }
}

/// The name of a pattern by its number.
fn pattern(number: usize) -> &'static str {
    match number.checked_sub(1) {
        Some(index) => PATTERNS.get(index).copied().unwrap_or("none"),
        None => "none",
    }
}

fn fill(mut bytes: Bytes, xml: &mut Xml) -> Option<()> {
    /// The number of gradients.
    const GRADIENT: u32 = 0x28;
    let kind = bytes.u32()?;
    let mut own = Xml::default();
    if kind != GRADIENT {
        color(&mut bytes, "fgColor", &mut own)?;
        color(&mut bytes, "bgColor", &mut own)?;
        let name = pattern(kind as usize);
        xml.tag("patternFill").attr("patternType", name).open();
        xml.0.push_str(&own.0);
        xml.close("patternFill");
        return Some(());
    }
    bytes.take(16 + 4 + 5 * 8)?;
    for _ in 0..bytes.u32()? {
        own.tag("stop").open();
        color(&mut bytes, "color", &mut own)?;
        own.close("stop");
        bytes.f64()?;
    }
    xml.wrap("gradientFill", &own);
    Some(())
}

/// The name of a line by its number.
fn line(number: u16) -> Option<&'static str> {
    LINES.get(usize::from(number).checked_sub(1)?).copied()
}

fn border(mut bytes: Bytes, xml: &mut Xml) -> Option<()> {
    let flags = bytes.u8()?;
    let mut own = Xml::default();
    for name in ["top", "bottom", "left", "right", "diagonal"] {
        let kind = bytes.u16()? & 0xFF;
        own.tag(name).some("style", line(kind)).open();
        color(&mut bytes, "color", &mut own)?;
        own.close(name);
    }
    let tag = xml.tag("border").flag("diagonalDown", flags & 1 != 0);
    tag.flag("diagonalUp", flags & 2 != 0).open();
    xml.0.push_str(&own.0);
    xml.close("border");
    Some(())
}

fn format(mut bytes: Bytes, xml: &mut Xml) -> Option<()> {
    bytes.u16()?;
    let [number, font, fill, border] = [bytes.u16()?, bytes.u16()?, bytes.u16()?, bytes.u16()?];
    let [rotation, indent] = bytes.array()?;
    let flags = bytes.u16()?;
    let tag = xml.tag("xf").attr("numFmtId", number).attr("fontId", font);
    tag.attr("fillId", fill).attr("borderId", border).open();
    let horizontal = HORIZONTAL[usize::from(flags & 7)];
    let vertical = VERTICAL.get(usize::from(flags >> 3 & 7));
    let tag = xml.tag("alignment").attr("horizontal", horizontal);
    tag.some("vertical", vertical)
        .attr("textRotation", rotation)
        .attr("indent", indent)
        .flag("wrapText", flags & 0x40 != 0)
        .flag("shrinkToFit", flags & 0x100 != 0)
        .attr("readingOrder", flags >> 10 & 3)
        .end();
    xml.close("xf");
    Some(())
}

/// Writes what a condition or a part of a table style changes, which is a list
/// of properties.
fn change(mut bytes: Bytes) -> Option<Xml> {
    bytes.u32()?;
    let [mut font, mut number, mut colors, mut borders] = [const { Xml(String::new()) }; 4];
    let mut kind = None;
    let mut diagonals = [false; 2];
    for _ in 0..bytes.u16()? {
        let id = bytes.u16()?;
        let len = usize::from(bytes.u16()?);
        // The length includes that of the head.
        let mut own = Bytes(bytes.take(len.checked_sub(4)?)?);
        let mut set = |name| {
            let is_set = own.u8()? != 0;
            font.tag(name).flag("val", is_set).end();
            Some(())
        };
        match id {
            0 => kind = Some(pattern(own.u8()?.into())),
            1 => color(&mut own, "fgColor", &mut colors)?,
            2 => color(&mut own, "bgColor", &mut colors)?,
            5 => color(&mut own, "color", &mut font)?,
            6..=0xC => {
                let names = [
                    "top",
                    "bottom",
                    "left",
                    "right",
                    "diagonal",
                    "vertical",
                    "horizontal",
                ];
                let name = names[usize::from(id) - 6];
                let mut color = Xml::default();
                self::color(&mut own, "color", &mut color)?;
                let style = line(own.u16()?);
                borders.tag(name).some("style", style).open();
                borders.0.push_str(&color.0);
                borders.close(name);
            }
            0xD | 0xE => diagonals[usize::from(id) - 0xD] = own.u8()? != 0,
            0x18 => {
                let count = own.u16()?;
                let name = String::from_utf16_lossy(&own.units(count.into())?);
                font.tag("name").attr("val", name).end();
            }
            0x19 => {
                let is_bold = own.u16()? > 450;
                font.tag("b").flag("val", is_bold).end();
            }
            0x1A => match own.u16()? {
                0 => font.tag("u").attr("val", "none").end(),
                underline => decoration(underline, 0, &mut font),
            },
            0x1B => match own.u16()? {
                0 => font.tag("vertAlign").attr("val", "baseline").end(),
                script => decoration(0, script, &mut font),
            },
            0x1C => set("i")?,
            0x1D => set("strike")?,
            0x1E => set("outline")?,
            0x1F => set("shadow")?,
            0x24 => {
                let size = f64::from(own.u32()?) / 20.0;
                font.tag("sz").attr("val", size).end();
            }
            0x26 => {
                let count = own.u16()?;
                let code = String::from_utf16_lossy(&own.units(count.into())?);
                number.tag("numFmt").attr("formatCode", code).end();
            }
            _ => {}
        }
    }
    let mut out = Xml::default();
    out.wrap("font", &font);
    out.0.push_str(&number.0);
    if kind.is_some() || !colors.0.is_empty() {
        out.tag("fill").open();
        out.tag("patternFill").some("patternType", kind).open();
        out.0.push_str(&colors.0);
        out.close("patternFill");
        out.close("fill");
    }
    if !borders.0.is_empty() {
        let [up, down] = diagonals;
        let tag = out.tag("border").flag("diagonalUp", up);
        tag.flag("diagonalDown", down).open();
        out.0.push_str(&borders.0);
        out.close("border");
    }
    Some(out)
}

/// The lists in the styles of a workbook, in the order of `NAMES`.
const NAMES: [&str; 9] = [
    "numFmts",
    "fonts",
    "fills",
    "borders",
    "cellStyleXfs",
    "cellXfs",
    "cellStyles",
    "dxfs",
    "tableStyles",
];

impl Facts {
    pub(super) fn styles(
        &mut self,
        records: &mut Records,
        xml: &mut Xml,
        limits: &Limits,
    ) -> Result<()> {
        let mut lists = [const { Xml(String::new()) }; NAMES.len()];
        let [
            numbers,
            fonts,
            fills,
            borders,
            parents,
            formats,
            names,
            changes,
            tables,
        ] = &mut lists;
        let mut palette = Xml::default();
        let mut is_parent = false;
        let mut has_table = false;
        // Where the last change starts if another version of it can follow.
        let mut choice = None;
        for (id, mut bytes) in records {
            let result = match id {
                // Lists end with a record that has the next number.
                626 | 627 => {
                    is_parent = id == 626;
                    Some(())
                }
                43 => {
                    let mut own = Xml::default();
                    let result = font(bytes, &mut own);
                    // Others refer to it by its number, even if it is damaged.
                    fonts.tag("font").open();
                    fonts.0.push_str(&own.0);
                    fonts.close("font");
                    self.fonts.push(own.0);
                    result
                }
                44 => (|| {
                    let number = bytes.u16()?;
                    let code = bytes.text()?;
                    let tag = numbers.tag("numFmt").attr("numFmtId", number);
                    tag.attr("formatCode", code).end();
                    Some(())
                })(),
                45 => {
                    fills.tag("fill").open();
                    let result = fill(bytes, fills);
                    fills.close("fill");
                    result
                }
                46 => border(bytes, borders).or_else(|| {
                    borders.tag("border").end();
                    None
                }),
                47 => {
                    let list = if is_parent {
                        &mut *parents
                    } else {
                        &mut *formats
                    };
                    format(bytes, list).or_else(|| {
                        list.tag("xf").end();
                        None
                    })
                }
                48 => (|| {
                    let format = bytes.u32()?;
                    let is_built_in = bytes.u16()? & 1 != 0;
                    let number = bytes.u8()?;
                    let tag = names.tag("cellStyle").attr("xfId", format);
                    let number = is_built_in.then_some(number);
                    tag.some("builtinId", number).end();
                    Some(())
                })(),
                475 => bytes.array().map(|[red, green, blue, _]: [u8; 4]| {
                    let rgb = format!("FF{red:02X}{green:02X}{blue:02X}");
                    palette.tag("rgbColor").attr("rgb", rgb).end();
                }),
                507 => {
                    // Two versions of a change can follow each other, each of
                    // them between marks. The second one is for newer programs.
                    match choice.take() {
                        Some((start, true)) => changes.0.truncate(start),
                        _ => choice = Some((changes.0.len(), false)),
                    }
                    let own = change(bytes);
                    changes.tag("dxf").open();
                    changes.0.push_str(own.as_ref().map_or("", |own| &own.0));
                    changes.close("dxf");
                    own.map(|_| ())
                }
                37 => {
                    if let Some((_, is_other)) = &mut choice {
                        *is_other = true;
                    }
                    Some(())
                }
                1171 => {
                    let own = Header::read(&mut bytes).and_then(|_| change(bytes));
                    let is_known = own.is_some();
                    self.changes.push(own.unwrap_or_default().0);
                    is_known.then_some(())
                }
                510 => (|| {
                    bytes.u16()?;
                    bytes.u32()?;
                    let name = bytes.text()?;
                    if has_table {
                        tables.close("tableStyle");
                    }
                    tables.tag("tableStyle").attr("name", name).open();
                    has_table = true;
                    Some(())
                })(),
                512 if has_table => (|| {
                    let [part, size, change] = [bytes.u32()?, bytes.u32()?, bytes.u32()?];
                    let name = PARTS.get(part as usize)?;
                    let tag = tables.tag("tableStyleElement").attr("type", name);
                    tag.attr("size", size)
                        .some("dxfId", (change != u32::MAX).then_some(change))
                        .end();
                    Some(())
                })(),
                _ => Some(()),
            };
            self.known(result, "a part of the styles");
            let lists = [
                &*numbers, fonts, fills, borders, parents, formats, names, changes, tables,
            ];
            lists.into_iter().try_for_each(|own| own.check(limits))?;
        }
        if has_table {
            tables.close("tableStyle");
        }
        xml.root("styleSheet");
        for (name, list) in NAMES.into_iter().zip(&lists) {
            xml.wrap(name, list);
        }
        if !palette.0.is_empty() {
            xml.tag("colors").open();
            xml.wrap("indexedColors", &palette);
            xml.close("colors");
        }
        xml.close("styleSheet");
        Ok(())
    }
}
