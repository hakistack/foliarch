//! Reader for the styles of cells.

use std::collections::HashMap;

use foliarch_calc::value_format::is_general;
use foliarch_core::sheet::{CellFormat, FormatChange, HorizontalAlign, Indent, VerticalPlace};
use foliarch_core::word::RunProps;
use foliarch_core::{DiagnosticKind, Diagnostics, Twips};
use roxmltree::Node;

use crate::number::{code, is_truth, usual_code};
use crate::style::{Chain, Styles, border, degrees};
use crate::xml::{child, color, get, length};

const CELL: &str = "style:table-cell-properties";
const PARAGRAPH: &str = "style:paragraph-properties";
/// Name of the style of cells that name none.
pub(crate) const USUAL: &str = "Default";
const FONT: &str = "Liberation Sans";
const FONT_SIZE: Twips = Twips(200);
/// Widest indent and padding in twips.
const MAX_SPACE: i32 = 30_000;

/// What the content of a cell adds to its style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Plain,
    /// Text with more than one line.
    Lines,
    Percent,
    Date,
    /// A date with a time of day.
    Moment,
    Time,
    Truth,
    Error,
}

/// The formats of the cells of a workbook.
pub(crate) struct Formats<'s, 'd, 'x> {
    styles: &'s Styles<'d, 'x>,
    known: HashMap<(&'d str, Kind), usize>,
    pub list: Vec<CellFormat>,
    /// Whether numbers in a format show as truth values.
    truths: Vec<bool>,
}

impl<'s, 'd, 'x: 'd> Formats<'s, 'd, 'x> {
    pub fn new(styles: &'s Styles<'d, 'x>, diagnostics: &mut Diagnostics) -> Self {
        let mut out = Self {
            styles,
            known: HashMap::new(),
            list: Vec::new(),
            truths: Vec::new(),
        };
        out.find(None, Kind::Plain, diagnostics);
        out
    }

    /// Index of the format of a style.
    pub fn find(
        &mut self,
        name: Option<&'d str>,
        kind: Kind,
        diagnostics: &mut Diagnostics,
    ) -> usize {
        let name = name.unwrap_or(USUAL);
        if let Some(index) = self.known.get(&(name, kind)) {
            return *index;
        }
        let (mut format, is_truth) = read(self.styles, name, diagnostics);
        let own = is_general(&format.number);
        let number = match kind {
            Kind::Percent => "0%",
            Kind::Date => "mm/dd/yy",
            Kind::Moment => "mm/dd/yy hh:mm AM/PM",
            Kind::Time => "hh:mm:ss AM/PM",
            _ => "",
        };
        if own && !is_truth && !number.is_empty() {
            format.number = usual_code(number).into();
        }
        // Excel centres them, unlike LibreOffice.
        let is_value = is_truth || matches!(kind, Kind::Truth | Kind::Error);
        if is_value && format.horizontal == HorizontalAlign::General {
            format.horizontal = HorizontalAlign::Right;
        }
        format.keeps_lines = kind == Kind::Lines;
        let index = self.list.iter().zip(&self.truths);
        let index = index
            .into_iter()
            .position(|(other, truth)| *other == format && *truth == is_truth);
        let index = index.unwrap_or_else(|| {
            self.list.push(format);
            self.truths.push(is_truth);
            self.list.len() - 1
        });
        self.known.insert((name, kind), index);
        index
    }

    /// Whether a number in a format shows as a truth value.
    pub fn is_truth(&self, index: usize) -> bool {
        self.truths[index]
    }
}

/// The font of a style of cells.
pub(crate) fn font<'d, 'x: 'd>(styles: &Styles<'d, 'x>, chain: &Chain<'d, 'x>) -> RunProps {
    let mut out = RunProps {
        font: Some(FONT.to_owned()),
        size: Some(FONT_SIZE),
        ..Default::default()
    };
    out.overlay(&styles.run_props(chain));
    out.size_complex = out.size_complex.or(out.size);
    out
}

/// The nearest values of a property that is there for each side and for all.
fn sides<'d, 'x: 'd>(chain: &Chain<'d, 'x>, kind: &str) -> [Option<&'d str>; 4] {
    ["left", "top", "right", "bottom"].map(|side| {
        let own = format!("{kind}-{side}");
        let mut all = chain.properties(CELL);
        all.find_map(|n| get(n, &own).or_else(|| get(n, kind)))
    })
}

/// What a style changes where a condition is met.
pub(crate) fn change<'d, 'x: 'd>(
    styles: &Styles<'d, 'x>,
    name: &'d str,
    diagnostics: &mut Diagnostics,
) -> FormatChange {
    let name = styles.resolve("table-cell", name);
    let chain = styles.chain("table-cell", Some(name)).without_default();
    let is_placed = |n: Node| {
        let names = [
            "style:vertical-align",
            "style:rotation-angle",
            "fo:wrap-option",
        ];
        let cell = child(n, CELL).is_some_and(|n| names.iter().any(|name| get(n, name).is_some()));
        cell || child(n, PARAGRAPH).is_some_and(|n| get(n, "fo:text-align").is_some())
    };
    let own = chain.styles.iter();
    let mut own = own.take_while(|n| get(**n, "style:name") != Some(USUAL));
    if own.any(|n| is_placed(*n)) {
        let message = "a conditional format did not change where the text stands in its cell";
        diagnostics.report(
            DiagnosticKind::Approximated,
            "ods.conditional-format",
            message,
        );
    }
    let number = chain.attribute("style:data-style-name");
    let number = number.and_then(|name| code(styles, name));
    FormatChange {
        font: styles.run_props(&chain),
        number: number.filter(|code| !is_general(code)).map(Into::into),
        fill: chain.get(CELL, "fo:background-color").and_then(color),
        borders: sides(&chain, "fo:border").map(|value| value.and_then(border)),
        inner: Default::default(),
    }
}

/// Reads a style, and whether its numbers are truth values.
fn read<'d, 'x: 'd>(
    styles: &Styles<'d, 'x>,
    name: &'d str,
    diagnostics: &mut Diagnostics,
) -> (CellFormat, bool) {
    let name = match styles.has("table-cell", name) {
        true => name,
        false => USUAL,
    };
    let chain = styles.chain("table-cell", Some(name));
    let cell = |name: &str| chain.get(CELL, name);
    let number = chain.attribute("style:data-style-name");
    let truth = number
        .and_then(|name| styles.data(name))
        .is_some_and(is_truth);

    let padding = sides(&chain, "fo:padding");
    let padding = padding.map(|value| value.and_then(length));
    let has_padding = padding.iter().any(Option::is_some);
    let padding = padding.map(|side| Twips(side.map_or(20, |side| side.0.clamp(0, MAX_SPACE))));

    // The nearest style that says anything about the alignment decides it.
    let horizontal = chain.styles.iter().find_map(|style| {
        let cell = child(*style, CELL);
        let of_cell = |name| cell.and_then(|n| get(n, name));
        if of_cell("style:repeat-content") == Some("true") {
            return Some(HorizontalAlign::Fill);
        }
        if of_cell("style:text-align-source") == Some("value-type") {
            return Some(HorizontalAlign::General);
        }
        let own = child(*style, PARAGRAPH);
        let spread = own.and_then(|n| get(n, "loext:text-justify"));
        Some(match own.and_then(|n| get(n, "fo:text-align"))? {
            "start" | "left" => HorizontalAlign::Left,
            "center" => HorizontalAlign::Center,
            "end" | "right" => HorizontalAlign::Right,
            "justify" if spread == Some("distribute") => HorizontalAlign::Distributed,
            "justify" => HorizontalAlign::Justify,
            _ => return None,
        })
    });
    let horizontal = horizontal.unwrap_or_default();
    let indent = chain.get(PARAGRAPH, "fo:margin-left").and_then(length);
    let vertical = match cell("style:vertical-align") {
        Some("top") => VerticalPlace::Top,
        Some("middle") => VerticalPlace::Center,
        _ => VerticalPlace::Bottom,
    };

    let mut rotation = 0;
    let angle = chain
        .properties(CELL)
        .find_map(|n| degrees(n, "style:rotation-angle"));
    if let Some(angle) = angle {
        let angle = (angle.round().rem_euclid(360.0)) as i32;
        rotation = match angle {
            0..=90 => angle,
            270.. => angle - 360,
            _ => {
                let message = "text that stands on its head in a cell was turned back";
                diagnostics.report(DiagnosticKind::Approximated, "ods.text-angle", message);
                angle - 180
            }
        };
    }
    let leans = matches!(
        cell("style:rotation-align"),
        Some("bottom" | "top" | "center")
    );
    if cell("style:shadow").is_some_and(|shadow| shadow != "none") {
        let message = "the shadow of a cell was dropped";
        diagnostics.report(DiagnosticKind::Unsupported, "ods.cell-shadow", message);
    }
    let format = CellFormat {
        font: font(styles, &chain),
        number: number
            .and_then(|name| code(styles, name))
            .unwrap_or_default()
            .into(),
        fill: cell("fo:background-color").and_then(color),
        borders: sides(&chain, "fo:border").map(|value| value.and_then(border)),
        diagonals: ["style:diagonal-tl-br", "style:diagonal-bl-tr"]
            .map(|name| cell(name).and_then(border)),
        horizontal,
        vertical,
        wrap: cell("fo:wrap-option") == Some("wrap"),
        shrink: cell("style:shrink-to-fit") == Some("true"),
        keeps_lines: false,
        indent: match indent {
            Some(indent) if indent.0 > 0 => Indent::Length(indent.min(Twips(MAX_SPACE))),
            _ => Indent::default(),
        },
        padding: has_padding.then_some(padding),
        rotation,
        leans,
        stacked: cell("style:direction") == Some("ttb"),
        rtl: match chain.get(PARAGRAPH, "style:writing-mode") {
            Some("rl-tb" | "rl") => Some(true),
            Some("lr-tb" | "lr") => Some(false),
            _ => None,
        },
    };
    (format, truth)
}
