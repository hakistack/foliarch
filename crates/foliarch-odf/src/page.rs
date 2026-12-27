//! Reader for page layouts with their headers and footers.

use foliarch_core::sheet::{MarginText, PageMargins, PrintScale, PrintSetup};
use foliarch_core::word::{Paragraph, RunProps};
use foliarch_core::{DiagnosticKind, Diagnostics, Twips};
use roxmltree::Node;

use crate::style::Styles;
use crate::text::{Facts, paragraph, paragraphs};
use crate::xml::{child, color, get, is_true, length, number};

/// Widest paper and margins in twips, 3 m as in LibreOffice.
const MAX_LENGTH: i32 = 170_079;
/// Page margins and height of a header with its distance from the cells that
/// apply where a document gives none.
const MARGIN: Twips = Twips(1134);
const HEADER: Twips = Twips(425);

/// How a sheet is printed, and which kinds of objects show.
pub(crate) struct Page {
    pub print: PrintSetup,
    pub shows_objects: Shows,
}

#[derive(Clone, Copy)]
pub(crate) struct Shows {
    pub charts: bool,
    pub drawings: bool,
    pub pictures: bool,
}

pub(crate) const ALL: Shows = Shows {
    charts: true,
    drawings: true,
    pictures: true,
};

/// Reads the master page with a name, or the usual one.
pub(crate) fn read<'d, 'x: 'd>(
    name: Option<&str>,
    styles: &Styles<'d, 'x>,
    font: &RunProps,
    facts: &Facts,
    diagnostics: &mut Diagnostics,
) -> Page {
    let named = |name: &str| {
        let mut all = styles.masters.iter();
        all.find(|n| get(**n, "style:name") == Some(name)).copied()
    };
    let master = name.and_then(named).or_else(|| named("Default"));
    let Some(master) = master else {
        return Page {
            print: PrintSetup::of_new_sheet(facts.sheet, font),
            shows_objects: ALL,
        };
    };
    let layout = get(master, "style:page-layout-name").and_then(|name| styles.layouts.get(name));
    let layout = layout.copied();
    let mut print = PrintSetup::default();
    let own = layout.and_then(|n| child(n, "style:page-layout-properties"));
    let property = |name: &str| own.and_then(|n| get(n, name));
    let size = |name: &str| {
        let size = property(name).and_then(length)?;
        (size.0 > 0).then(|| size.min(Twips(MAX_LENGTH)))
    };
    if let (Some(width), Some(height)) = (size("fo:page-width"), size("fo:page-height")) {
        print.paper = [width, height];
    } else if property("style:print-orientation") == Some("landscape") {
        print.paper.reverse();
    }
    let sides = [
        "fo:margin-left",
        "fo:margin-top",
        "fo:margin-right",
        "fo:margin-bottom",
    ];
    print.margins = sides.map(|name| {
        let side = property(name).or_else(|| property("fo:margin"));
        let side = side.and_then(length).unwrap_or(MARGIN);
        Twips(side.0.clamp(0, MAX_LENGTH))
    });
    print.header_margins = [print.margins[1], print.margins[3]];

    let pages = |name: &str| property(name).and_then(|v| v.parse::<u16>().ok());
    let across = pages("style:scale-to-X").or_else(|| pages("loext:scale-to-X"));
    let down = pages("style:scale-to-Y").or_else(|| pages("loext:scale-to-Y"));
    print.scale = if let Some(count) = pages("style:scale-to-pages").filter(|count| *count > 0) {
        PrintScale::Pages(count)
    } else if across
        .or(down)
        .is_some_and(|_| across != down || across != Some(0))
    {
        PrintScale::Fit {
            across: across.unwrap_or(0).min(1000),
            down: down.unwrap_or(0).min(1000),
        }
    } else {
        let scale = property("style:scale-to").and_then(crate::xml::percent);
        let scale = scale.map_or(100.0, |scale| (scale * 100.0).round());
        PrintScale::Percent(if scale > 0.0 {
            scale.clamp(10.0, 400.0) as u16
        } else {
            100
        })
    };
    print.first_page = property("style:first-page-number")
        .and_then(|v| v.parse().ok())
        .filter(|number| (1..=9999).contains(number));
    print.across_first = property("style:print-page-order") == Some("ltr");
    let centered = property("style:table-centering");
    print.centered = ["horizontal", "vertical"]
        .map(|way| matches!(centered, Some(v) if v == way || v == "both"));

    let mut shows_objects = ALL;
    if let Some(list) = property("style:print") {
        let has = |name: &str| list.split_whitespace().any(|word| word == name);
        print.grid_lines = has("grid");
        print.headings = has("headers");
        shows_objects = Shows {
            charts: has("charts"),
            drawings: has("drawings"),
            pictures: has("objects"),
        };
        print.hides_zeros = !has("zero-values");
        if has("annotations") {
            let message = "comments that are printed were dropped";
            diagnostics.report(DiagnosticKind::Unsupported, "ods.comments", message);
        }
        if has("formulas") {
            let message = "a sheet that prints formulas is printed with their results";
            diagnostics.report(DiagnosticKind::Approximated, "ods.show-formulas", message);
        }
    }

    let has_look = |n: Node| {
        let fill = get(n, "fo:background-color").and_then(color);
        let sides = [
            "fo:border",
            "fo:border-top",
            "fo:border-bottom",
            "fo:border-left",
            "fo:border-right",
        ];
        let mut borders = sides.iter().filter_map(|name| get(n, name));
        fill.is_some()
            || borders.any(|border| border != "none")
            || child(n, "style:background-image").is_some_and(|n| get(n, "xlink:href").is_some())
    };
    if own.is_some_and(has_look) {
        let message = "the background or the border of a page was dropped";
        diagnostics.report(DiagnosticKind::Unsupported, "ods.page-look", message);
    }

    // The header is above the cells and the footer below them.
    let mut even = [None, None];
    let mut first = [None, None];
    let mut usual = [None, None];
    let places = [
        (
            "style:header-style",
            ["style:header", "style:header-left", "style:header-first"],
            1,
        ),
        (
            "style:footer-style",
            ["style:footer", "style:footer-left", "style:footer-first"],
            3,
        ),
    ];
    for (i, (style, names, side)) in places.into_iter().enumerate() {
        let is_shown = |n: &Node| get(*n, "style:display") != Some("false");
        let Some(own) = child(master, names[0]).filter(is_shown) else {
            continue;
        };
        let properties = layout
            .and_then(|n| child(n, style))
            .and_then(|n| child(n, "style:header-footer-properties"));
        let Some(properties) = properties else {
            continue;
        };
        let size = |name: &str| get(properties, name).and_then(length);
        let gap = if i == 0 {
            "fo:margin-bottom"
        } else {
            "fo:margin-top"
        };
        let gap = size(gap).unwrap_or_default().0.max(0);
        let fixed = size("svg:height");
        let height = fixed.or_else(|| size("fo:min-height")).unwrap_or(HEADER);
        let height = height.0.clamp(0, MAX_LENGTH);
        print.margins[side].0 += height;
        if has_look(properties) {
            let message = "the background or the border of a header or footer was dropped";
            diagnostics.report(DiagnosticKind::Unsupported, "ods.header-look", message);
        }
        let mut text = |n| MarginText {
            parts: parts(n, styles, font, facts, diagnostics),
            height: Twips((height - gap).max(0)),
            is_fixed: fixed.is_some(),
        };
        usual[i] = Some(text(own));
        even[i] = child(master, names[1]).filter(is_shown).map(&mut text);
        first[i] = child(master, names[2]).filter(is_shown).map(&mut text);
    }
    let both = |own: [Option<MarginText>; 2]| {
        let [header, footer] = own;
        let usual = |i: usize| usual[i].clone().unwrap_or_default();
        PageMargins {
            header: header.unwrap_or_else(|| usual(0)),
            footer: footer.unwrap_or_else(|| usual(1)),
        }
    };
    print.even = even.iter().any(Option::is_some).then(|| both(even));
    print.first = first.iter().any(Option::is_some).then(|| both(first));
    print.odd = both([None, None]);
    Page {
        print,
        shows_objects,
    }
}

fn parts<'d, 'x: 'd>(
    n: Node<'d, 'x>,
    styles: &Styles<'d, 'x>,
    font: &RunProps,
    facts: &Facts,
    diagnostics: &mut Diagnostics,
) -> [Vec<Paragraph>; 3] {
    let mut read = |n: Option<Node<'d, 'x>>| -> Vec<Paragraph> {
        let all = n.map(paragraphs).unwrap_or_default().into_iter();
        all.map(|n| paragraph(n, styles, font, facts, diagnostics))
            .collect()
    };
    let regions = [
        "style:region-left",
        "style:region-center",
        "style:region-right",
    ];
    let mut out = regions.map(|name| read(child(n, name)));
    out[1].extend(read(Some(n)));
    // A header without text still takes its room.
    if out[1].is_empty() {
        out[1].push(Paragraph {
            mark: font.clone().into(),
            ..Default::default()
        });
    }
    out
}

/// Whether a table asks to print nothing of it.
pub(crate) fn is_left_out(table: Node) -> bool {
    get(table, "table:print") == Some("false") && get(table, "table:print-ranges").is_none()
}

/// The number of a repetition, at least 1.
pub(crate) fn repeated(n: Node, name: &str, most: u32) -> u32 {
    number::<i64>(n, name).map_or(1, |count| count.clamp(1, i64::from(most)) as u32)
}

/// Whether a display attribute hides something.
pub(crate) fn is_shown(value: Option<&str>) -> bool {
    value.is_none() || is_true(value)
}
