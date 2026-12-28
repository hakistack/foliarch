//! Conditional formats and the small charts in cells.

use foliarch_xls::formula::{Form, Tokens};

use super::styles::color;
use super::write::Xml;
use super::{Bytes, Facts, Header, Records, area_name};

/// Names of the sets of icons, by number.
const ICONS: [&str; 20] = [
    "3Arrows",
    "3ArrowsGray",
    "3Flags",
    "3TrafficLights1",
    "3TrafficLights2",
    "3Signs",
    "3Symbols",
    "3Symbols2",
    "4Arrows",
    "4ArrowsGray",
    "4RedToBlack",
    "4Rating",
    "4TrafficLights",
    "5Arrows",
    "5ArrowsGray",
    "5Rating",
    "5Quarters",
    "3Stars",
    "3Triangles",
    "5Boxes",
];

/// Names of comparisons, from number 1 on.
const COMPARISONS: [&str; 8] = [
    "between",
    "notBetween",
    "equal",
    "notEqual",
    "greaterThan",
    "lessThan",
    "greaterThanOrEqual",
    "lessThanOrEqual",
];

/// What the colours of newer data bars are for, in their order.
const BAR_COLORS: [&str; 5] = [
    "fillColor",
    "borderColor",
    "negativeFillColor",
    "negativeBorderColor",
    "axisColor",
];

/// What a rule draws in cells, up to its last record.
#[derive(Default)]
struct Content {
    /// Data bars and others, as one element.
    drawing: Xml,
    /// Its content while it is read.
    limits: Xml,
    colors: Xml,
    /// Which colours of a data bar follow.
    uses: std::vec::IntoIter<&'static str>,
    /// Whether a newer rule adds to an older one, which has the colour of the
    /// bars.
    is_addition: bool,
    is_icons: bool,
    is_closed: bool,
}

/// The identifier of a data bar that has a newer version.
fn identifier(bytes: &mut Bytes) -> Option<String> {
    let id = bytes.take(16)?.iter();
    Some(id.map(|byte| format!("{byte:02X}")).collect())
}

impl Facts {
    /// Writes the rules for some cells up to the last record of them. Those of
    /// newer versions have other records with nearly the same content.
    pub(super) fn conditions(
        &self,
        mut bytes: Bytes,
        records: &mut Records,
        is_new: bool,
        xml: &mut Xml,
    ) -> Option<()> {
        let areas = match is_new {
            true => Header::read(&mut bytes)?.areas,
            false => {
                bytes.take(8)?;
                bytes.areas()?
            }
        };
        let sides = |side: usize| areas.iter().map(move |area| area[side]).min();
        // Formulas are written for the top left corner of all cells.
        let base = (sides(0)?, sides(2)?);
        let names: Vec<_> = areas.iter().map(|area| area_name(*area)).collect();
        let tag = xml.tag("conditionalFormatting");
        tag.attr("sqref", names.join(" ")).open();
        let mut is_known = Some(());
        while let Some((id, bytes)) = records.next() {
            match id {
                462 | 1047 => break,
                463 | 1048 => {
                    let rule = self.rule(bytes, records, base, is_new);
                    is_known = is_known.and(rule.map(|rule| xml.0.push_str(&rule.0)));
                }
                _ => {}
            }
        }
        xml.close("conditionalFormatting");
        is_known
    }

    fn rule(
        &self,
        mut bytes: Bytes,
        records: &mut Records,
        base: (u32, u32),
        is_new: bool,
    ) -> Option<Xml> {
        // The records belong to this rule even if it is damaged.
        let mut ahead = bytes;
        let is_addition = is_new
            && Header::read(&mut ahead)
                .and_then(|_| ahead.take(12))
                .is_some_and(|_| ahead.i32() == Some(-1));
        let mut content = Content {
            is_addition,
            ..Default::default()
        };
        let mut newer = None;
        let mut is_known = Some(());
        for (id, mut bytes) in records {
            if matches!(id, 464 | 1049) {
                break;
            }
            if id == 1146 {
                newer = Header::read(&mut bytes).and_then(|_| identifier(&mut bytes));
            } else {
                is_known = is_known.and(self.content(id, bytes, base, &mut content));
            }
        }
        is_known?;

        let header = match is_new {
            true => Header::read(&mut bytes)?,
            false => Header::default(),
        };
        let [kind, template, change] = [bytes.u32()?, bytes.u32()?, bytes.u32()?];
        let (priority, parameter) = (bytes.i32()?, bytes.u32()?);
        bytes.take(8)?;
        let flags = bytes.u16()?;
        let is_set = |bit: u16| flags & bit != 0;
        let sizes = [bytes.u32()?, bytes.u32()?, bytes.u32()?];
        let mut id = None;
        let mut formulas = header.formulas;
        if is_new {
            bytes.take(4)?;
            id = Some(identifier(&mut bytes)?);
        } else {
            bytes.text()?;
            for _ in sizes.iter().filter(|size| **size > 0) {
                formulas.push(bytes.tokens()?);
            }
        }

        let mut out = Xml::default();
        let mut tag = out.tag("cfRule");
        tag = match (kind, template) {
            (1, _) => {
                let index = (parameter as usize).checked_sub(1)?;
                tag.attr("type", "cellIs")
                    .attr("operator", COMPARISONS.get(index)?)
            }
            (2, 7) => tag.attr("type", "uniqueValues"),
            (2, 27) => tag.attr("type", "duplicateValues"),
            (2, 25 | 26 | 29 | 30) => tag
                .attr("type", "aboveAverage")
                .flag("aboveAverage", matches!(template, 25 | 29))
                .flag("equalAverage", matches!(template, 29 | 30))
                .attr("stdDev", parameter),
            // Rules about texts, blanks, errors and dates are formulas too.
            (2, _) => tag.attr("type", "expression"),
            (3, _) => tag.attr("type", "colorScale"),
            (4, _) => tag.attr("type", "dataBar"),
            (5, _) => tag
                .attr("type", "top10")
                .attr("rank", parameter)
                .flag("bottom", is_set(8))
                .flag("percent", is_set(0x10)),
            (6, _) => tag.attr("type", "iconSet"),
            _ => return None,
        };
        // Newer versions of a data bar only add to the older one.
        tag = tag.some("priority", (priority >= 0).then_some(priority));
        tag = tag.some("id", id);
        let own = (change != u32::MAX && kind != 3 && kind != 4 && kind != 6).then_some(change);
        if !is_new {
            tag = tag.some("dxfId", own);
        }
        tag.flag("stopIfTrue", is_set(2)).open();
        for tokens in formulas {
            // Rules without a formula that can be read are reported later.
            if let Some(text) = self.formula(tokens, base, Form::Cell) {
                out.tag("formula").text(text);
            }
        }
        if let Some(change) = own.filter(|_| is_new) {
            out.tag("dxf").open();
            let change = self.changes.get(change as usize);
            out.0.push_str(change.map_or("", String::as_str));
            out.close("dxf");
        }
        // It can end in the middle of one.
        if content.is_closed {
            out.0.push_str(&content.drawing.0);
        }
        if let Some(id) = newer {
            out.tag("extLst").open();
            out.tag("id").text(id);
            out.close("extLst");
        }
        out.close("cfRule");
        Some(out)
    }

    /// Reads a record of a scale, data bar or set of icons.
    fn content(
        &self,
        id: u16,
        mut bytes: Bytes,
        base: (u32, u32),
        own: &mut Content,
    ) -> Option<()> {
        let name = match id {
            465 | 466 | 1052 | 1155 => "iconSet",
            467 | 468 => "dataBar",
            1051 | 1156 => "x14:dataBar",
            _ => "colorScale",
        };
        match id {
            // Newer scales, bars and icons start with an empty header.
            465 | 1052 => {
                let is_new = id == 1052;
                if is_new {
                    bytes.u32()?;
                }
                let set = ICONS.get(bytes.u32()? as usize);
                // The first bit of the newer ones is for icons of several sets.
                let flags = bytes.u16()?;
                let tag = own.drawing.tag(name).some("iconSet", set);
                tag.flag("showValue", flags & 2 == 0)
                    .flag("reverse", flags & 4 != 0)
                    .open();
                own.is_icons = true;
            }
            467 | 1051 => {
                if id == 1051 {
                    bytes.u32()?;
                }
                let [shortest, longest, shows_value] = bytes.array()?;
                let mut tag = own.drawing.tag(name).attr("minLength", shortest);
                tag = tag.attr("maxLength", longest);
                tag = tag.flag("showValue", shows_value != 0);
                if id == 1051 {
                    let [_, axis] = bytes.array()?;
                    let flags = bytes.u16()?;
                    let [has_border, has_negative, has_negative_border] =
                        [1, 4, 8].map(|bit| flags & bit != 0);
                    let axis_name = ["automatic", "middle", "none"].get(usize::from(axis));
                    tag = tag
                        .flag("gradient", flags & 2 != 0)
                        .flag("negativeBarColorSameAsPositive", !has_negative)
                        .some("axisPosition", axis_name);
                    let uses = [
                        !own.is_addition,
                        has_border,
                        has_negative,
                        has_border && has_negative_border,
                        axis != 2,
                    ];
                    let uses = BAR_COLORS.into_iter().zip(uses);
                    let uses: Vec<_> = uses.filter(|own| own.1).map(|own| own.0).collect();
                    own.uses = uses.into_iter();
                }
                tag.open();
            }
            469 | 1157 => own.drawing.tag(name).open(),
            466 | 468 | 470 | 1155 | 1156 | 1158 => {
                own.drawing.0.push_str(&own.limits.0);
                own.drawing.0.push_str(&own.colors.0);
                own.drawing.close(name);
                own.is_closed = true;
            }
            471 | 1050 => self.limit(bytes, base, id == 1050, own)?,
            564 => color(&mut bytes, "color", &mut own.colors)?,
            1055 => {
                bytes.u32()?;
                // Scales have no list of what their colours are for.
                let name = own.uses.next().unwrap_or("color");
                color(&mut bytes, name, &mut own.colors)?;
            }
            1112 => {
                bytes.u32()?;
                let (set, index) = (bytes.u32()?, bytes.u32()?);
                let set = ICONS.get(set as usize).copied().unwrap_or("NoIcons");
                let tag = own.colors.tag("cfIcon").attr("iconSet", set);
                tag.attr("iconId", index).end();
            }
            _ => {}
        }
        Some(())
    }

    fn limit(
        &self,
        mut bytes: Bytes,
        base: (u32, u32),
        is_new: bool,
        own: &mut Content,
    ) -> Option<()> {
        let header = match is_new {
            true => Header::read(&mut bytes)?,
            false => Header::default(),
        };
        let kind = match bytes.u32()? {
            1 => "num",
            2 => "min",
            3 => "max",
            4 => "percent",
            5 => "percentile",
            7 => "formula",
            8 => "autoMin",
            9 => "autoMax",
            _ => return None,
        };
        let number = bytes.f64()?;
        bytes.u32()?;
        let is_included = bytes.u32()? != 0;
        let tokens: Option<Tokens> = match (bytes.u32()?, is_new) {
            (0, _) => None,
            (_, true) => header.formulas.first().copied(),
            (_, false) => Some(bytes.tokens()?),
        };
        let value = match tokens {
            Some(tokens) => self.formula(tokens, base, Form::Cell)?,
            None => number.to_string(),
        };
        let mut tag = own.limits.tag("cfvo").attr("type", kind);
        tag = tag.attr("val", value);
        if own.is_icons {
            tag = tag.flag("gte", is_included);
        }
        tag.end();
        Some(())
    }

    /// Writes small charts that share their look, without the end.
    pub(super) fn sparklines(&self, mut bytes: Bytes, xml: &mut Xml) -> Option<()> {
        const COLORS: [&str; 8] = [
            "colorSeries",
            "colorNegative",
            "colorAxis",
            "colorMarkers",
            "colorFirst",
            "colorLast",
            "colorHigh",
            "colorLow",
        ];
        let header = Header::read(&mut bytes)?;
        let flags = bytes.u16()?;
        let is_set = |bit: u32| flags >> bit & 1 != 0;
        let mut own = Xml::default();
        for name in COLORS {
            color(&mut bytes, name, &mut own)?;
        }
        let [highest, lowest, width] = [bytes.f64()?, bytes.f64()?, bytes.f64()?];
        let kind = ["line", "column", "stacked"].get(bytes.u32()? as usize)?;
        let limit = |alone, shared| match () {
            () if is_set(alone) => "individual",
            () if is_set(shared) => "group",
            () => "custom",
        };
        let blanks = ["zero", "gap", "span"].get(usize::from(flags >> 1 & 3));
        let mut tag = xml.tag("x14:sparklineGroup").attr("type", kind);
        let names = [
            (0, "dateAxis"),
            (3, "markers"),
            (4, "high"),
            (5, "low"),
            (6, "first"),
            (7, "last"),
            (8, "negative"),
            (9, "displayXAxis"),
            (10, "displayHidden"),
            (15, "rightToLeft"),
        ];
        for (bit, name) in names {
            tag = tag.flag(name, is_set(bit));
        }
        tag.some("displayEmptyCellsAs", blanks)
            .attr("maxAxisType", limit(11, 13))
            .attr("minAxisType", limit(12, 14))
            .attr("manualMax", highest)
            .attr("manualMin", lowest)
            .attr("lineWeight", width)
            .open();
        xml.0.push_str(&own.0);
        if let Some(tokens) = header.formulas.first() {
            let text = self.formula(*tokens, (0, 0), Form::Cell);
            xml.tag("f").text(text.unwrap_or_default());
        }
        xml.tag("sparklines").open();
        Some(())
    }

    pub(super) fn sparkline(&self, mut bytes: Bytes, xml: &mut Xml) -> Option<()> {
        let header = Header::read(&mut bytes)?;
        let area = header.areas.first()?;
        // Charts without values stay empty.
        let Some(tokens) = header.formulas.first() else {
            return Some(());
        };
        let text = self.formula(*tokens, (area[0], area[2]), Form::Cell);
        xml.tag("sparkline").open();
        xml.tag("f").text(text.unwrap_or_default());
        xml.tag("sqref").text(area_name(*area));
        xml.close("sparkline");
        Some(())
    }
}
