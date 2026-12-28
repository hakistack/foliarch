//! Reader for number styles, which become format codes such as `#,##0.00`.

use foliarch_calc::value_format::{DateKind, date_code, localized};
use foliarch_core::chart::is_date_format;
use foliarch_core::word::Rgb;
use roxmltree::Node;

use crate::style::Styles;
use crate::xml::{child, children, color, get, is, is_true, local, number};

/// Language of formats that name none: that of the system, which is unknown.
const USUAL: &str = "en-US";
/// Most places that a format can ask for.
const MAX_PLACES: usize = 30;

/// The code for a number style with its conditions.
pub(crate) fn code(styles: &Styles, name: &str) -> Option<String> {
    let style = styles.data(name)?;
    let own = match is_truth(style) {
        true => "General".to_owned(),
        false => automatic_date(style).unwrap_or_else(|| section(style)),
    };
    let maps = children(Some(style), "style:map").filter_map(|n| {
        let condition = get(n, "style:condition")?;
        let condition = condition
            .trim()
            .strip_prefix("value()")?
            .replace("!=", "<>");
        let other = styles.data(get(n, "style:apply-style-name")?)?;
        Some((condition.replace(' ', ""), section(other)))
    });
    let maps: Vec<_> = maps.take(3).collect();
    let conditions: Vec<_> = maps
        .iter()
        .map(|(condition, _)| condition.as_str())
        .collect();
    let code = match conditions[..] {
        [] => own,
        // These are what the sections of a code mean without conditions, in
        // which numbers lose their sign.
        [">=0"] => format!("{};{own}", maps[0].1),
        [">0", "<0"] => format!("{};{};{own}", maps[0].1, maps[1].1),
        [">0", "<0", "=0"] => format!("{};{};{};{own}", maps[0].1, maps[1].1, maps[2].1),
        _ => {
            let sections = maps.iter().map(|(c, code)| format!("[{c}]{code};"));
            sections.collect::<String>() + &own
        }
    };
    let language = language(style).filter(|tag| tag != USUAL);
    Some(match language {
        Some(language) => localized(&code, &language),
        None => usual_code(&code),
    })
}

/// A code in the usual language. Dates name it, as Excel counts the first days
/// differently.
pub(crate) fn usual_code(code: &str) -> String {
    match is_date_format(code) {
        true => localized(code, USUAL),
        false => code.to_owned(),
    }
}

/// Dates that Impress offers for slides, as it writes them for all languages
/// (`aSdXMLFixedDateFormats`), and whether their order is automatic.
const SLIDE_DATES: [(&str, bool, DateKind); 8] = [
    (r#"dd"."mm"."yyyy"#, true, DateKind::Short),
    (r#"dddd", "d". "mmmm yyyy"#, true, DateKind::Long),
    (r#"dd"."mm"."yy"#, false, DateKind::ShortYear),
    (r#"dd"."mm"."yyyy"#, false, DateKind::LongYear),
    (r#"d". "mmm yyyy"#, false, DateKind::ShortMonth),
    (r#"d". "mmmm yyyy"#, false, DateKind::Month),
    (r#"ddd", "d". "mmmm yyyy"#, false, DateKind::ShortDay),
    (r#"dddd", "d". "mmmm yyyy"#, false, DateKind::Day),
];
/// Its times (`aSdXMLFixedTimeFormats`), and what they look like. The first one
/// is the usual time of the language.
const SLIDE_TIMES: [(&str, &str); 6] = [
    ("h:m", "hh:mm"),
    ("h:m:s", "hh:mm:ss"),
    ("h:m:s.00", "hh:mm:ss.00"),
    ("h:mAM/PM", "hh:mm AM/PM"),
    ("h:m:sAM/PM", "hh:mm:ss AM/PM"),
    ("h:m:s.00AM/PM", "hh:mm:ss.00 AM/PM"),
];

/// The format of a date or time on a slide, and whether its language decides
/// the order of its parts.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SlideDate(String, bool);

impl SlideDate {
    pub fn read(styles: &Styles, name: &str) -> Option<Self> {
        let style = styles.data(name)?;
        let is_automatic = is_true(get(style, "number:automatic-order"));
        Some(Self(section(style), is_automatic))
    }

    /// The code in the language of a text. The formats of Impress stand for what
    /// the language has, others for themselves.
    pub fn code(&self, language: Option<&str>) -> String {
        let Self(own, is_automatic) = self;
        let language = language.unwrap_or(USUAL);
        let time =
            |code: &str, is_automatic: bool| match SLIDE_TIMES.iter().find(|t| t.0 == code)? {
                ("h:m:sAM/PM", _) if is_automatic => date_code(language, DateKind::Time),
                (_, shown) => Some(*shown),
            };
        let dated = SLIDE_DATES.iter().find_map(|(code, automatic, kind)| {
            let rest = own
                .strip_prefix(code)
                .filter(|_| automatic == is_automatic)?;
            let date = date_code(language, *kind)?;
            match rest.strip_prefix(' ') {
                Some(rest) => Some(format!("{date} {}", time(rest, false)?)),
                None => rest.is_empty().then(|| date.to_owned()),
            }
        });
        let code = dated.or_else(|| time(own, *is_automatic).map(str::to_owned));
        localized(code.as_deref().unwrap_or(own), language)
    }
}

/// The language of a style, such as `de-DE`.
fn language(style: Node) -> Option<String> {
    let language = get(style, "number:language")?;
    let country = get(style, "number:country").filter(|v| *v != "none");
    Some(match country {
        Some(country) => format!("{language}-{country}"),
        None => language.to_owned(),
    })
}

/// The code for a date in digits whose order and signs its language decides, as
/// `SvXMLNumFmtDefaults::GetDefaultDateFormat` finds it. A style that names no
/// language keeps its own order, as nothing says which language was meant.
fn automatic_date(style: Node) -> Option<String> {
    if !is(style, "number:date-style") || !is_true(get(style, "number:automatic-order")) {
        return None;
    }
    let is_long = |n: Node| get(n, "number:style") == Some("long");
    let mut parts = [None; 3];
    for n in style.children().filter(Node::is_element) {
        let index = match local(n, "number") {
            "day" => 0,
            "month" if !is_true(get(n, "number:textual")) => 1,
            "year" => 2,
            "text" => continue,
            _ => return None,
        };
        parts[index] = Some(is_long(n));
    }
    let is_usual = get(style, "number:format-source") == Some("language");
    let kind = match parts {
        [Some(_), Some(_), Some(_)] if is_usual => DateKind::Short,
        [Some(true), Some(true), Some(false)] => DateKind::ShortYear,
        [Some(true), Some(true), Some(true)] => DateKind::LongYear,
        _ => return None,
    };
    date_code(&language(style)?, kind).map(str::to_owned)
}

/// Whether a style is for truth values.
pub(crate) fn is_truth(style: Node) -> bool {
    is(style, "number:boolean-style")
}

/// Text that is written as it is.
fn literal(text: &str) -> String {
    match text {
        "" => String::new(),
        "-" | " " | ":" | "/" | "(" | ")" => text.to_owned(),
        _ => {
            // Quotes cannot stand in quotes.
            let quoted = |part: &str| match part {
                "" => String::new(),
                _ => format!("\"{part}\""),
            };
            let parts: Vec<_> = text.split('"').map(quoted).collect();
            parts.join("\\\"")
        }
    }
}

fn color_name(Rgb(r, g, b): Rgb) -> Option<&'static str> {
    Some(match (r, g, b) {
        (0, 0, 0) => "[Black]",
        (0, 0, 255) => "[Blue]",
        (0, 255, 0) => "[Green]",
        (0, 255, 255) => "[Cyan]",
        (255, 0, 0) => "[Red]",
        (255, 0, 255) => "[Magenta]",
        (255, 255, 0) => "[Yellow]",
        (255, 255, 255) => "[White]",
        _ => return None,
    })
}

fn section(style: Node) -> String {
    let mut out = String::new();
    let own = child(style, "style:text-properties").and_then(|n| get(n, "fo:color"));
    out += own.and_then(color).and_then(color_name).unwrap_or_default();
    let is_percentage = is(style, "number:percentage-style");
    // Only the first unit of a time counts beyond its usual end.
    let mut overflows = get(style, "number:truncate-on-overflow") == Some("false");
    let mut has_percent = false;
    for n in style.children().filter(Node::is_element) {
        let is_long = get(n, "number:style") == Some("long");
        let is_textual = is_true(get(n, "number:textual"));
        let mut time = |letter: &str| {
            let letters = letter.repeat(1 + usize::from(is_long));
            match std::mem::take(&mut overflows) {
                true => format!("[{letters}]"),
                false => letters,
            }
        };
        match local(n, "number") {
            "number" => out += &digits(n),
            "scientific-number" => {
                out += &digits(n);
                let places = places(n, "number:min-exponent-digits", 1);
                let sign = match get(n, "number:forced-exponent-sign") {
                    Some("false") => "E-",
                    _ => "E+",
                };
                out += sign;
                out += &"0".repeat(places);
            }
            "fraction" => out += &fraction(n),
            "text" => {
                let text = n.text().unwrap_or_default();
                if is_percentage
                    && !has_percent
                    && let Some((before, after)) = text.split_once('%')
                {
                    has_percent = true;
                    out += &format!("{}%{}", literal(before), literal(after));
                } else {
                    out += &literal(text);
                }
            }
            "currency-symbol" => out += &literal(n.text().unwrap_or_default()),
            "text-content" => out.push('@'),
            "fill-character" => {
                if let Some(c) = n.text().and_then(|text| text.chars().next()) {
                    out.push('*');
                    out.push(c);
                }
            }
            "day" => out += if is_long { "dd" } else { "d" },
            "month" => {
                out += match (is_textual, is_long) {
                    (true, true) => "mmmm",
                    (true, false) => "mmm",
                    (false, true) => "mm",
                    (false, false) => "m",
                }
            }
            "year" => out += if is_long { "yyyy" } else { "yy" },
            "era" => out += if is_long { "ggg" } else { "g" },
            "day-of-week" => out += if is_long { "dddd" } else { "ddd" },
            "hours" => out += &time("h"),
            "minutes" => out += &time("m"),
            "seconds" => {
                out += &time("s");
                let places = places(n, "number:decimal-places", 0);
                if places > 0 {
                    out.push('.');
                    out += &"0".repeat(places);
                }
            }
            "am-pm" => out += "AM/PM",
            _ => {
                // Extensions of LibreOffice that a later version can contain.
                if is(n, "loext:fill-character")
                    && let Some(c) = n.text().and_then(|text| text.chars().next())
                {
                    out.push('*');
                    out.push(c);
                } else if is(n, "loext:text") {
                    out += &literal(n.text().unwrap_or_default());
                }
            }
        }
    }
    // An empty code would mean the general format.
    if out.is_empty() {
        "\"\"".to_owned()
    } else {
        out
    }
}

fn places(n: Node, name: &str, usual: usize) -> usize {
    number(n, name).unwrap_or(usual).min(MAX_PLACES)
}

/// The places of a number before the point, with texts at positions from the right.
fn whole(n: Node, mut texts: Vec<(usize, &str)>) -> String {
    let groups = is_true(get(n, "number:grouping"));
    // Blanks count among the least digits, and stand before the zeros.
    let blanks = places(n, "loext:max-blank-integer-digits", 0);
    let least = places(n, "number:min-integer-digits", 0).max(blanks);
    let zeros = least - blanks;
    texts.sort_by_key(|(position, _)| std::cmp::Reverse(*position));
    let count = match groups {
        true => least.max(4),
        false => least.max(1),
    };
    let count = match is(n, "number:scientific-number") {
        // A sign without need for a digit would still show one there.
        true if least == 0 && !groups && texts.is_empty() => 0,
        true => count.max(places(n, "number:exponent-interval", 1)),
        false => count,
    };
    let widest = texts.iter().map(|(position, _)| position + 1).max();
    let count = count.max(widest.unwrap_or(0).min(MAX_PLACES));
    let mut out = String::new();
    let mut texts = texts.into_iter().peekable();
    for position in (0..count).rev() {
        out.push(match position {
            p if p < zeros => '0',
            p if p < least => '?',
            _ => '#',
        });
        if groups && position > 0 && position % 3 == 0 {
            out.push(',');
        }
        while let Some((_, text)) = texts.next_if(|(p, _)| *p >= position) {
            out += &literal(text);
        }
    }
    out
}

/// The places of a number with its decimals.
fn digits(n: Node) -> String {
    let groups = is_true(get(n, "number:grouping"));
    let least = places(n, "number:min-integer-digits", 0);
    let decimals: Option<usize> = number(n, "number:decimal-places");
    let is_general = decimals.is_none() && !groups && least <= 1 && is(n, "number:number");
    let texts: Vec<(usize, &str)> = children(Some(n), "number:embedded-text")
        .filter_map(|n| Some((number(n, "number:position")?, n.text()?)))
        .collect();
    if is_general && texts.is_empty() {
        return "General".to_owned();
    }
    let mut out = whole(n, texts);
    let decimals = decimals.unwrap_or(0).min(MAX_PLACES);
    if decimals > 0 {
        let least =
            get(n, "number:min-decimal-places").or_else(|| get(n, "loext:min-decimal-places"));
        let least = least
            .and_then(|v| v.parse().ok())
            .unwrap_or(decimals)
            .min(decimals);
        let replacement = get(n, "number:decimal-replacement");
        // The sign goes with the decimals if none of them is needed.
        if replacement == Some("") || (replacement.is_none() && least == 0) {
            out += "[.]";
        }
        out.push('.');
        match replacement {
            Some("") => out += &"#".repeat(decimals),
            Some(" ") => out += &"?".repeat(decimals),
            // Such as the dashes in 5.--
            Some(text) => out += &literal(text),
            None => {
                out += &"0".repeat(least);
                out += &"#".repeat(decimals - least);
            }
        }
    }
    let factor: f64 = number(n, "number:display-factor").unwrap_or(1.0);
    if factor >= 1000.0 {
        out += &",".repeat(((factor.log10() / 3.0).round() as usize).min(6));
    }
    out
}

fn fraction(n: Node) -> String {
    let mut out = String::new();
    if get(n, "number:min-integer-digits").is_some() {
        out += &whole(n, Vec::new());
        let between = get(n, "loext:integer-fraction-delimiter").unwrap_or(" ");
        out += &literal(between);
    }
    let most = places(n, "loext:max-numerator-digits", 0);
    let least = places(n, "number:min-numerator-digits", 1);
    out += &"?".repeat(least.max(most).max(1));
    out.push('/');
    match get(n, "number:denominator-value") {
        Some(value) => out += value,
        None => {
            let most: usize = number(n, "number:max-denominator-value").unwrap_or(0);
            let digits = if most > 0 { most.to_string().len() } else { 1 };
            let least = places(n, "number:min-denominator-digits", 1);
            out += &"?".repeat(least.max(digits).clamp(1, 9));
        }
    }
    out
}
