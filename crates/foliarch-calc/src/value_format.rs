//! Number formats of spreadsheets.

use std::fmt::Write;

use foliarch_core::calendar::{self, EPOCH_1904, Moment};
use foliarch_core::chart::is_date_format;
use foliarch_core::word::Rgb;

pub use crate::locale::DateKind;
use crate::locale::{ENGLISH, Locale};

/// Longest format code that is read.
const MAX_CODE: usize = 256;
/// Most decimals that a code can ask for.
const MAX_DECIMALS: usize = 30;

pub(crate) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// First day of a Japanese era, and its names in three lengths.
type Era = ((i64, u32, u32), [&'static str; 3]);

const ERAS: [Era; 5] = [
    ((1868, 1, 25), ["M", "明", "明治"]),
    ((1912, 7, 30), ["T", "大", "大正"]),
    ((1926, 12, 25), ["S", "昭", "昭和"]),
    ((1989, 1, 8), ["H", "平", "平成"]),
    ((2019, 5, 1), ["R", "令", "令和"]),
];

/// Stands in formatted text before a character that fills the rest of the
/// cell.
const FILL: char = '\u{1B}';

/// Start and end of the mark before a code whose signs and names are those of a
/// language.
const LOCALIZED: [&str; 2] = ["[$-", ";all]"];

/// Most digits that a cell without a format shows.
pub const MAX_DIGITS: u8 = 15;

/// Text of a cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// What the cell shows, without the character that fills it.
    pub text: String,
    /// Character that fills the rest of the cell, and where in the text.
    pub fill: Option<(usize, char)>,
    /// Colour that the format gives it.
    pub color: Option<Rgb>,
}

impl Shown {
    fn new(mut text: String, section: &str) -> Self {
        let mut fill = None;
        while let Some(at) = text.find(FILL) {
            text.remove(at);
            if let Some(c) = text[at..].chars().next() {
                text.remove(at);
                fill = fill.or(Some((at, c)));
            }
        }
        Self {
            text,
            fill,
            color: color(section),
        }
    }
}

/// Makes a code show the signs and names of a language, such as `de-DE`. The
/// bracket that Excel has for languages only changes names.
pub fn localized(code: &str, language: &str) -> String {
    let [start, end] = LOCALIZED;
    format!("{start}{language}{end}{code}")
}

/// The code that a language such as `de-DE` has for dates.
pub fn date_code(language: &str, kind: DateKind) -> Option<&'static str> {
    Locale::find(language)?.date(kind)
}

/// Divides a code into its language and the rest.
fn language(code: &str) -> (&'static Locale, &str) {
    let [start, end] = LOCALIZED;
    let own = code.strip_prefix(start).and_then(|rest| {
        let (tag, rest) = rest.split_once(end)?;
        (!tag.contains([']', ';'])).then_some((tag, rest))
    });
    match own {
        Some((tag, rest)) => (Locale::find(tag).unwrap_or(ENGLISH), rest),
        None => (ENGLISH, code),
    }
}

/// The short date of Windows for a language and region, if it is known.
fn short_date(language: Option<&str>) -> Option<&'static str> {
    Some(match language.unwrap_or("en-US") {
        "en-US" => "m/d/yyyy",
        "en-GB" | "en-IE" | "es-ES" | "es-MX" | "es-AR" | "fr-FR" | "it-IT" | "pt-BR" | "pt-PT" => {
            "dd/mm/yyyy"
        }
        "de-DE" | "de-AT" | "pl-PL" | "ru-RU" => "dd.mm.yyyy",
        "en-IN" => "dd-mm-yyyy",
        "en-AU" => "d/mm/yyyy",
        "nl-NL" => "d-m-yyyy",
        "sv-SE" | "ko-KR" | "en-CA" => "yyyy-mm-dd",
        "ja-JP" => "yyyy/mm/dd",
        "zh-CN" => "yyyy/m/d",
        _ => return None,
    })
}

/// The text of a date field on a slide for a moment, in one of the 13 formats of
/// PowerPoint. Of those that depend on the language, except for the first, only
/// those for English are known.
pub fn slide_date(format: u32, language: Option<&str>, now: Moment) -> Option<String> {
    let format = match format {
        10 => "hh:mm",
        11 => "hh:mm:ss",
        12 => "h:mm AM/PM",
        13 => "h:mm:ss AM/PM",
        1 => short_date(language)?,
        _ if language.is_some_and(|tag| !tag.starts_with("en")) => return None,
        2 => "dddd, mmmm d, yyyy",
        3 => "d mmmm yyyy",
        4 => "mmmm d, yyyy",
        5 => "d-mmm-yy",
        6 => "mmmm yy",
        7 => "mmm-yy",
        8 => "m/d/yyyy h:mm AM/PM",
        9 => "m/d/yyyy h:mm:ss AM/PM",
        _ => return None,
    };
    let days = now.days() as f64 + f64::from(now.seconds()) / 86_400.0;
    Some(format_number(format, days, false))
}

/// The word for a truth value in the language of a code.
pub fn show_truth(code: &str, value: bool) -> String {
    let (locale, _) = language(code);
    locale.truth[usize::from(!value)].to_uppercase()
}

/// Formats a number with a code such as `#,##0.00` or `d-mmm-yy`.
pub fn format_number(code: &str, value: f64, date_1904: bool) -> String {
    show_with(code, value, date_1904, 10).text
}

/// Formats the number in a cell.
pub fn show_number(code: &str, value: f64, date_1904: bool) -> Shown {
    show_with(code, value, date_1904, MAX_DIGITS)
}

/// `digits` limits numbers in the general format.
fn show_with(code: &str, value: f64, date_1904: bool, digits: u8) -> Shown {
    let (locale, own) = language(code);
    // Formats with a language are from other programs than Excel.
    let day = match own.len() == code.len() {
        true => calendar::excel_date,
        false => calendar::date,
    };
    let (section, value) = section(own, value);
    let tokens = tokens(&section);
    let text = if tokens.iter().any(|t| matches!(t, Token::Date(..))) {
        let epoch = if date_1904 { EPOCH_1904 } else { 0 };
        // Workbooks that count from 1904 have times before it, with a sign.
        let is_before = date_1904 && value < 0.0;
        let days = if is_before { -value } else { value } + epoch as f64;
        // Office knows the years up to 9999.
        match (0.0..2_958_466.0).contains(&days) {
            true => {
                // Only Japanese writes the year of the emperor without a name.
                let has_era = section.contains("-411]")
                    || tokens.iter().any(|t| matches!(t, Token::Date('g', ..)));
                let text = date(&tokens, days, epoch, has_era, day, locale);
                if is_before { format!("-{text}") } else { text }
            }
            false => localize(rounded(value, digits), locale),
        }
    } else {
        number(&tokens, value, digits, locale)
    };
    Shown::new(text, &section)
}

/// Formats the text in a cell, for which a code can have a fourth section.
pub fn show_text(code: &str, text: &str) -> Shown {
    let sections = sections(language(code).1);
    let section = match &sections[..] {
        [_, _, _, own, ..] => own,
        [.., last] if last.contains('@') => last,
        _ => {
            return Shown {
                text: text.to_owned(),
                ..Default::default()
            };
        }
    };
    let mut out = String::new();
    for token in tokens(section) {
        match token {
            Token::Literal(literal) => out += &literal,
            Token::General => out += text,
            _ => {}
        }
    }
    Shown::new(out, section)
}

/// Whether a code is that for text, which keeps numbers as they are typed.
pub fn is_text_format(code: &str) -> bool {
    language(code).1 == "@"
}

/// Whether a code is the general format.
pub fn is_general(code: &str) -> bool {
    let (_, code) = language(code);
    code.is_empty() || code.eq_ignore_ascii_case("general")
}

/// The colour in brackets at the start of a section.
fn color(section: &str) -> Option<Rgb> {
    section.split('[').skip(1).find_map(|part| {
        let name = part.split(']').next()?.to_ascii_lowercase();
        Some(match name.as_str() {
            "black" => Rgb(0, 0, 0),
            "blue" => Rgb(0, 0, 255),
            "green" => Rgb(0, 255, 0),
            "cyan" => Rgb(0, 255, 255),
            "red" => Rgb(255, 0, 0),
            "magenta" => Rgb(255, 0, 255),
            "yellow" => Rgb(255, 255, 0),
            "white" => Rgb(255, 255, 255),
            _ => return None,
        })
    })
}

/// How many spaces are as wide as a character
/// (`SvNumberformat::InsertBlanks`).
fn blanks(c: char) -> usize {
    match c {
        ' '..='"'
        | '\''..='*'
        | ','..='/'
        | ':'
        | ';'
        | 'I'
        | '['..=']'
        | '`'
        | 'f'
        | 'i'
        | 'j'
        | 'l'
        | 'r'
        | 't'
        | '{'..='}' => 1,
        '%' | '@' | 'G' | 'M'..='O' | 'Q' | 'W' | 'm' => 3,
        _ => 2,
    }
}

/// A number without a format: up to ten digits.
pub fn general(value: f64) -> String {
    rounded(value, 10)
}

/// A number without a format, with up to this many digits.
pub fn rounded(value: f64, digits: u8) -> String {
    let size = value.abs();
    if value == 0.0 || !value.is_finite() {
        return "0".to_owned();
    }
    if !(1e-9..1e15).contains(&size) {
        let text = format!("{value:.4E}");
        let (digits, exponent) = text.split_once('E').unwrap_or((&text, "0"));
        let digits = trim_zeros(digits);
        let sign = if exponent.starts_with('-') { '-' } else { '+' };
        let exponent = exponent.trim_start_matches('-');
        return format!("{digits}E{sign}{exponent:0>2}");
    }
    let decimals = (f64::from(digits) - 1.0 - size.log10().floor()).clamp(0.0, 23.0) as usize;
    let text = format!("{value:.decimals$}");
    match text.contains('.') {
        true => trim_zeros(&text).to_owned(),
        false => text,
    }
}

/// Puts the sign of a language before the decimals.
fn localize(number: String, locale: &Locale) -> String {
    match locale.decimal {
        "." => number,
        sign => number.replace('.', sign),
    }
}

fn trim_zeros(text: &str) -> &str {
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.'),
        false => text,
    }
}

/// Whether a format shows names of months or days in another language than
/// English.
pub fn needs_translation(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    let Some((_, locale)) = lower.split_once("[$-") else {
        return false;
    };
    let locale = locale.split([']', ',']).next().unwrap_or_default();
    let is_english = locale.ends_with("09") || locale.starts_with("en") || locale == "f800";
    !is_english && is_date_format(code) && (lower.contains("mmm") || lower.contains("ddd"))
}

/// The parts of a code for different kinds of values.
fn sections(code: &str) -> Vec<String> {
    let mut sections = vec![String::new()];
    let mut chars = code.chars().take(MAX_CODE);
    let mut end = None;
    while let Some(c) = chars.next() {
        let last = sections.len() - 1;
        if c == ';' && end.is_none() {
            sections.push(String::new());
            continue;
        }
        sections[last].push(c);
        match (end, c) {
            (Some(close), c) if c == close => end = None,
            (Some(_), _) => {}
            (None, '"') => end = Some('"'),
            (None, '[') => end = Some(']'),
            (None, '\\') => sections[last].extend(chars.next()),
            _ => {}
        }
    }
    sections
}

/// The part of a code that applies to a value, and the value to format.
fn section(code: &str, value: f64) -> (String, f64) {
    let mut sections = sections(code);
    let conditions: Vec<_> = sections.iter().map(|s| condition(s)).collect();
    let conditions = &conditions[..];
    let index = if conditions.iter().any(Option::is_some) {
        let holds = |c: &Option<(String, f64)>| match c {
            None => true,
            Some((operator, limit)) => match operator.as_str() {
                "<" => value < *limit,
                "<=" => value <= *limit,
                ">" => value > *limit,
                ">=" => value >= *limit,
                "<>" => value != *limit,
                _ => value == *limit,
            },
        };
        match conditions.iter().position(holds) {
            Some(index) => index,
            None => return ("General".to_owned(), value),
        }
    } else {
        match sections.len() {
            1 => 0,
            2 => usize::from(value < 0.0),
            _ if value == 0.0 => 2,
            _ => usize::from(value < 0.0),
        }
    };
    // A section for negative numbers writes the sign itself.
    let value = if index == 1 && conditions[0].is_none() {
        value.abs()
    } else {
        value
    };
    (sections.swap_remove(index), value)
}

/// The operator and number of a condition such as `[>=100]`.
fn condition(section: &str) -> Option<(String, f64)> {
    section.split('[').skip(1).find_map(|part| {
        let text = part.split(']').next()?;
        let digits = text.trim_start_matches(['<', '>', '=']);
        let operator = &text[..text.len() - digits.len()];
        let limit = digits.trim().parse().ok()?;
        (!operator.is_empty()).then(|| (operator.to_owned(), limit))
    })
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Literal(String),
    /// Place of a digit: `0`, `#` or `?`.
    Digit(char),
    Point,
    /// `[.]`, which no program writes: the point after it only shows with
    /// decimals.
    SparePoint,
    Comma,
    Percent,
    /// Exponent, and whether positive ones have a sign.
    Exponent(bool),
    /// Lowercase letter and how often it occurs; elapsed time in brackets.
    Date(char, usize, bool),
    /// `AM/PM` or `A/P`.
    Noon(bool),
    General,
}

fn tokens(section: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut chars = section.chars().peekable();
    let dates = is_date_format(section);
    while let Some(c) = chars.next() {
        let lower = c.to_ascii_lowercase();
        let token = match c {
            '"' => Token::Literal(chars.by_ref().take_while(|c| *c != '"').collect()),
            '\\' => Token::Literal(chars.next().into_iter().collect()),
            '_' => Token::Literal(" ".repeat(chars.next().map_or(1, blanks))),
            '*' => match chars.next() {
                Some(c) => Token::Literal([FILL, c].iter().collect()),
                None => continue,
            },
            '[' => {
                let text: String = chars.by_ref().take_while(|c| *c != ']').collect();
                let first = text.chars().next().unwrap_or_default().to_ascii_lowercase();
                if let Some(currency) = text.strip_prefix('$') {
                    let symbol = currency.split('-').next().unwrap_or_default();
                    Token::Literal(symbol.to_owned())
                } else if matches!(first, 'h' | 'm' | 's')
                    && text.chars().all(|c| c.eq_ignore_ascii_case(&first))
                {
                    Token::Date(first, text.len(), true)
                } else if text == "." {
                    Token::SparePoint
                } else {
                    // A colour or a condition.
                    continue;
                }
            }
            'G' | 'g' if section_rest(&mut chars, "eneral") => Token::General,
            'A' | 'a' if dates && section_rest(&mut chars, "m/pm") => Token::Noon(true),
            'A' | 'a' if dates && section_rest(&mut chars, "/p") => Token::Noon(false),
            _ if dates && matches!(lower, 'y' | 'm' | 'd' | 'h' | 's' | 'g' | 'e' | 'b') => {
                let mut count = 1;
                while chars.next_if(|c| c.eq_ignore_ascii_case(&lower)).is_some() {
                    count += 1;
                }
                Token::Date(lower, count, false)
            }
            '0' | '#' | '?' => Token::Digit(c),
            '.' => Token::Point,
            ',' if !dates => Token::Comma,
            '%' => Token::Percent,
            'E' | 'e' if matches!(chars.peek(), Some('+' | '-')) => {
                Token::Exponent(chars.next() == Some('+'))
            }
            '@' => Token::General,
            c => Token::Literal(c.to_string()),
        };
        out.push(token);
    }
    out
}

/// Consumes `rest` if the text goes on with it.
fn section_rest(chars: &mut std::iter::Peekable<std::str::Chars>, rest: &str) -> bool {
    let mut ahead = chars.clone();
    let matches = rest.chars().all(|expected| {
        ahead
            .next()
            .is_some_and(|c| c.eq_ignore_ascii_case(&expected))
    });
    if matches {
        *chars = ahead;
    }
    matches
}

fn number(tokens: &[Token], value: f64, digits: u8, locale: &Locale) -> String {
    let is_digit = |t: &Token| matches!(t, Token::Digit(_));
    if !tokens.iter().any(is_digit) {
        let mut out = String::new();
        for token in tokens {
            match token {
                Token::Literal(text) => out += text,
                Token::General => out += &localize(rounded(value, digits), locale),
                Token::Percent => out.push('%'),
                _ => {}
            }
        }
        // An empty code means no format, while an empty literal hides the
        // value.
        return if tokens.is_empty() {
            localize(rounded(value, digits), locale)
        } else {
            out
        };
    }

    if let Some(text) = fraction(tokens, value, locale) {
        return text;
    }

    let point = tokens.iter().position(|t| *t == Token::Point);
    let exponent = tokens.iter().position(|t| matches!(t, Token::Exponent(_)));
    let end = exponent.unwrap_or(tokens.len());
    let whole = &tokens[..point.unwrap_or(end).min(end)];
    let decimals = match point {
        Some(point) if point < end => &tokens[point..end],
        _ => &[],
    };
    let places = |tokens: &[Token], kinds: &str| {
        let matches = |t: &&Token| matches!(t, Token::Digit(c) if kinds.contains(*c));
        tokens.iter().filter(matches).count()
    };
    let last_digit = tokens[..end].iter().rposition(is_digit).unwrap_or(0);
    let is_comma = |t: &&Token| **t == Token::Comma;
    let thousands = tokens[last_digit..end].iter().filter(is_comma).count();
    let first_digit = tokens.iter().position(is_digit).unwrap_or(0);
    let last_whole = whole.iter().rposition(is_digit).unwrap_or(0);
    let groups =
        first_digit < last_whole && tokens[first_digit..last_whole].contains(&Token::Comma);
    let percents = tokens.iter().filter(|t| **t == Token::Percent).count();

    let mut scaled = value.abs() * 100f64.powi(percents.min(4) as i32);
    scaled /= 1000f64.powi(thousands.min(8) as i32);
    let (most, least) = (
        places(decimals, "0#?").min(MAX_DECIMALS),
        places(decimals, "0").min(MAX_DECIMALS),
    );
    let mut power = 0;
    // With several places before the point, the exponent is a multiple of their number.
    let step = places(whole, "0#?").clamp(1, 15) as i32;
    if exponent.is_some() && scaled > 0.0 {
        power = (scaled.log10().floor() as i32).div_euclid(step) * step;
        scaled /= 10f64.powi(power);
    }
    if !scaled.is_finite() || scaled >= 1e18 {
        return localize(rounded(value, digits), locale);
    }
    let mut text = decimal(scaled, most);
    let length = text.find('.').unwrap_or(text.len());
    if exponent.is_some() && length > step as usize {
        power += step;
        text = decimal(scaled / 10f64.powi(step), most);
    }
    let (integer, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut fraction = fraction.to_owned();
    while fraction.len() > least && fraction.ends_with('0') {
        fraction.pop();
    }
    let is_zero = integer.chars().chain(fraction.chars()).all(|c| c == '0');
    let least_whole = places(whole, "0").min(30);
    let integer = match integer {
        "0" if least_whole == 0 && (point.is_some() || is_zero) => "",
        integer => integer,
    };
    let mut integer = format!("{integer:0>least_whole$}");
    // Unused places of the kind `?` are as wide as digits.
    let blank = |place: &&Token| **place == Token::Digit('?');
    let unused = whole
        .iter()
        .filter(|t| is_digit(t))
        .rev()
        .skip(integer.len());
    let before = " ".repeat(unused.filter(blank).count());
    if groups {
        integer = grouped(&integer, locale.group);
    }

    let mut out = String::new();
    if value < 0.0 && !is_zero {
        out.push('-');
    }
    integer = before + &integer;
    // Literals between places divide the digits, counted from the right.
    let between = tokens.get(first_digit..last_whole).unwrap_or_default();
    if between.iter().any(|t| matches!(t, Token::Literal(_))) {
        integer = divided(&integer, &tokens[first_digit..=last_whole]);
    }
    let mut written = false;
    let mut in_exponent = false;
    // What is left to write after the point.
    let mut rest = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Literal(_) if (first_digit..last_whole).contains(&index) => {}
            Token::Literal(text) => out += text,
            Token::Digit(_) if !written => {
                written = true;
                out += &integer;
            }
            Token::Point if !in_exponent => {
                if !written {
                    written = true;
                    out += &integer;
                }
                let is_spare = index > 0 && tokens[index - 1] == Token::SparePoint;
                if !(is_spare && fraction.is_empty()) {
                    out += locale.decimal;
                }
                rest = Some(fraction.chars());
            }
            Token::Digit(kind) if !in_exponent => {
                if let Some(rest) = &mut rest {
                    let blank = (*kind == '?').then_some(' ');
                    out.extend(rest.next().or(blank));
                }
            }
            Token::Percent => out.push('%'),
            Token::Exponent(sign) => {
                in_exponent = true;
                let digits = places(&tokens[end..], "0#?").min(4);
                let sign = match power {
                    ..0 => "-",
                    _ if *sign => "+",
                    _ => "",
                };
                let _ = write!(out, "E{sign}{:0>digits$}", power.abs());
            }
            _ => {}
        }
    }
    out
}

/// A positive number below 1e18 with this many decimals. Office only knows its
/// first 15 digits, and rounds up from the middle.
fn decimal(value: f64, places: usize) -> String {
    let text = format!("{value:.14e}");
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let whole = exponent.parse::<i32>().unwrap_or(0) + 1;
    let digits = digits.bytes().filter(u8::is_ascii_digit);
    // Zeros between the point and the first digit, and one to carry to.
    let before = 1 + usize::try_from(-whole).unwrap_or(0);
    let mut all = vec![0; before];
    all.extend(digits.map(|digit| digit - b'0'));
    let whole = 1 + usize::try_from(whole).unwrap_or(0);
    let end = whole + places;
    let rounds_up = all.get(end).is_some_and(|digit| *digit >= 5);
    all.resize(end, 0);
    let mut carry = u8::from(rounds_up);
    for digit in all.iter_mut().rev() {
        *digit += carry;
        carry = *digit / 10;
        *digit %= 10;
    }
    let text = |digits: &[u8]| -> String {
        let digits = digits.iter();
        digits.map(|digit| char::from(b'0' + digit)).collect()
    };
    let integer = text(&all[..whole]);
    let integer = match integer.trim_start_matches('0') {
        "" => "0",
        integer => integer,
    };
    match places {
        0 => integer.to_owned(),
        _ => format!("{integer}.{}", text(&all[whole..])),
    }
}

/// Writes a number as a fraction if the code has places on both sides of a
/// slash (`SvNumberformat::ImpGetFractionOutput`).
fn fraction(tokens: &[Token], value: f64, locale: &Locale) -> Option<String> {
    let slash = tokens
        .iter()
        .position(|t| matches!(t, Token::Literal(text) if text == "/"))?;
    let is_digit = |t: &Token| matches!(t, Token::Digit(_));
    let is_number =
        |t: &Token| matches!(t, Token::Literal(text) if text.chars().all(|c| c.is_ascii_digit()));
    let below = &tokens[slash + 1..];
    let length = below
        .iter()
        .take_while(|t| is_digit(t) || is_number(t))
        .count();
    let start = tokens[..slash]
        .iter()
        .rposition(|t| !is_digit(t))
        .map_or(0, |at| at + 1);
    let above = &tokens[start..slash];
    if length == 0 || above.is_empty() {
        return None;
    }
    let (below, rest) = below.split_at(length);
    let whole = tokens[..start].iter().rposition(is_digit).map(|at| at + 1);
    let size = value.abs();
    if size >= 1e15 {
        return Some(rounded(value, 10));
    }
    let part = if whole.is_some() { size.fract() } else { size };
    // A denominator with digits of its own is fixed.
    let fixed: String = below
        .iter()
        .map(|t| match t {
            Token::Literal(text) => text.as_str(),
            _ => "0",
        })
        .collect();
    let (mut over, mut under) = match fixed.parse::<u32>() {
        Ok(under @ 1..=99_999) => ((part * f64::from(under)).round(), under),
        _ => {
            let most = 10u32.pow(below.len().min(4) as u32) - 1;
            let distance = |under: &u32| {
                let under = f64::from(*under);
                (part - (part * under).round() / under).abs()
            };
            let closest = (1..=most).min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
            ((part * f64::from(closest)).round(), closest)
        }
    };
    let mut integer = size.trunc();
    if whole.is_some() && over >= f64::from(under) {
        (integer, over, under) = (integer + 1.0, 0.0, 1);
    }
    let needs_part = over != 0.0 || whole.is_none();
    let mut out = String::new();
    if value < 0.0 && (over != 0.0 || integer != 0.0) {
        out.push('-');
    }
    let pad = |digits: String, places: &[Token], left: bool| {
        let missing = places.len().saturating_sub(digits.len());
        let blank = |t: &&Token| **t == Token::Digit('?');
        let spaces = " ".repeat(places.iter().filter(blank).count().min(missing));
        if left {
            spaces + &digits
        } else {
            digits + &spaces
        }
    };
    // Places of the kind `#` leave no gap.
    let is_plain = !tokens.contains(&Token::Digit('?')) && !tokens.contains(&Token::Digit('0'));
    if let Some(end) = whole {
        let gap = |t: &Token| matches!(t, Token::Literal(_));
        out.extend(tokens[..end].iter().filter_map(|t| match t {
            Token::Literal(text) => Some(text.as_str()),
            _ => None,
        }));
        let places = |kind| {
            let is_kind = |t: &&Token| **t == Token::Digit(kind);
            tokens[..end].iter().filter(is_kind).count().min(30)
        };
        let (zeros, blanks) = (places('0'), places('?'));
        let has_whole = integer != 0.0 || !needs_part || zeros > 0;
        let digits = match has_whole {
            true => format!("{integer:0>zeros$.0}"),
            false => String::new(),
        };
        out += &" ".repeat((zeros + blanks).saturating_sub(digits.len()).min(blanks));
        out += &match tokens[..end].contains(&Token::Comma) {
            true => grouped(&digits, locale.group),
            false => digits,
        };
        for token in tokens[end..start].iter().filter(|t| gap(t)) {
            if let Token::Literal(text) = token {
                match has_whole && needs_part {
                    true => out += text,
                    false if is_plain => {}
                    false => out += &" ".repeat(text.len()),
                }
            }
        }
    }
    if needs_part {
        out += &pad(format!("{over:.0}"), above, true);
        out.push('/');
        out += &pad(under.to_string(), below, false);
    } else if !is_plain {
        out += &" ".repeat(above.len() + 1 + below.len());
    }
    for token in rest {
        if let Token::Literal(text) = token {
            out += text;
        }
    }
    Some(out)
}

/// Puts literals between the digits of a whole number, such as `0'000`
/// (`SvNumberformat::ImpNumberFill`).
fn divided(digits: &str, places: &[Token]) -> String {
    let mut rest: Vec<char> = digits.chars().collect();
    let mut out: Vec<char> = Vec::new();
    for (index, place) in places.iter().enumerate().rev() {
        match place {
            Token::Literal(text) => out.extend(text.chars().rev()),
            Token::Digit(_) if index == 0 => out.extend(rest.drain(..).rev()),
            Token::Digit(_) => {
                // A comma belongs to the digit on its right.
                out.extend(rest.pop());
                if rest.last() == Some(&',') {
                    out.extend(rest.pop());
                }
            }
            _ => {}
        }
    }
    out.iter().rev().collect()
}

/// Puts a sign between groups of three digits.
fn grouped(digits: &str, sign: &str) -> String {
    let mut out = String::new();
    for (index, c) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out += sign;
        }
        out.push(c);
    }
    out
}

/// Formats a date and time. Times that have elapsed count from the day `epoch`.
///
/// `date` gives the year, month and day of a number of days.
fn date(
    tokens: &[Token],
    days: f64,
    epoch: i64,
    has_era: bool,
    date: fn(i64) -> (i64, u32, u32),
    locale: &Locale,
) -> String {
    // Places after the seconds.
    let point = tokens
        .windows(2)
        .position(|pair| matches!(pair, [Token::Date('s', ..), Token::Point]));
    let places = point.map_or(0, |at| {
        let digits = tokens[at + 2..].iter();
        digits
            .take_while(|t| matches!(t, Token::Digit(_)))
            .count()
            .min(3)
    });
    let unit = 10i64.pow(places as u32);
    let parts = (days * 86_400.0 * unit as f64).round() as i64;
    let (seconds, part) = (parts.div_euclid(unit), parts.rem_euclid(unit));
    let (day_number, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let (year, month, day) = date(day_number);
    let weekday = |is_short| locale.day((day_number + 6).rem_euclid(7) as usize, is_short);
    let has_day = tokens
        .iter()
        .any(|t| matches!(t, Token::Date('d', 1 | 2, _)));
    let month_name = |is_short| locale.month(month as usize - 1, is_short, has_day);
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    let noon = tokens.iter().any(|t| matches!(t, Token::Noon(_)));
    let shown_hour = match noon {
        true => (hour + 11) % 12 + 1,
        false => hour,
    };
    // Years of the Japanese emperors.
    let reign = ERAS.iter().rfind(|(first, _)| *first <= (year, month, day));
    let (first, names) = reign.copied().unwrap_or(ERAS[0]);
    let year_of_era = year - first.0 + 1;
    let era = |form: usize| names[form];
    let elapsed = seconds - epoch * 86_400;
    let mut out = String::new();
    let mut previous = ' ';
    for (index, token) in tokens.iter().enumerate() {
        let two = |value: i64, count: usize| match count {
            1 => value.to_string(),
            _ => format!("{value:02}"),
        };
        let next = tokens[index + 1..].iter().find_map(|t| match t {
            Token::Date(c, ..) => Some(*c),
            _ => None,
        });
        match token {
            Token::Date('g', count, _) => out += era(count.min(&3) - 1),
            Token::Date('e', count, _) if has_era => out += &two(year_of_era, *count),
            // Buddhist years.
            Token::Date('b', 1 | 2, _) => out += &two((year + 543) % 100, 2),
            Token::Date('b', ..) => out += &(year + 543).to_string(),
            Token::Date('y', 1 | 2, _) => out += &two(year % 100, 2),
            Token::Date('y' | 'e', ..) => out += &year.to_string(),
            Token::Date('h', _, true) => out += &(elapsed / 3600).to_string(),
            Token::Date('m', _, true) => out += &(elapsed / 60).to_string(),
            Token::Date('s', _, true) => out += &elapsed.to_string(),
            Token::Date('m', count @ (1 | 2), _) if previous == 'h' || next == Some('s') => {
                out += &two(minute, *count);
            }
            Token::Date('m', count, _) => match count {
                1 | 2 => out += &two(i64::from(month), *count),
                3 => out += month_name(true),
                5 => out.extend(month_name(false).chars().next()),
                _ => out += month_name(false),
            },
            Token::Date('d', count, _) => match count {
                1 | 2 => out += &two(i64::from(day), *count),
                3 => out += weekday(true),
                _ => out += weekday(false),
            },
            Token::Date('h', count, _) => out += &two(shown_hour, *count),
            Token::Date('s', count, _) => out += &two(second, *count),
            Token::Noon(long) => {
                out += match (hour < 12, long) {
                    (true, true) => locale.noon[0],
                    (false, true) => locale.noon[1],
                    (true, false) => "A",
                    (false, false) => "P",
                }
            }
            Token::Literal(text) => out += text,
            Token::Point if places > 0 && point.is_some_and(|at| at + 1 == index) => {
                let _ = write!(out, "{}{part:0>places$}", locale.decimal);
            }
            Token::Point if !matches!(tokens.get(index + 1), Some(Token::Digit(_))) => out += ".",
            _ => {}
        }
        if let Token::Date(c, ..) = token {
            previous = *c;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_the_code() {
        let cases = [
            ("General", 0.1 + 0.2, "0.3"),
            ("General", 1_234_567.0, "1234567"),
            ("General", 1e20, "1E+20"),
            ("", 4.5, "4.5"),
            ("0", 2.5, "3"),
            ("0.00", -1.005, "-1.01"),
            ("#,##0", 1_234_567.4, "1,234,567"),
            ("#,##0.0#", 1234.5, "1,234.5"),
            ("0%", 0.256, "26%"),
            ("0.00%", 0.2564, "25.64%"),
            ("\"$\"#,##0", 1500.0, "$1,500"),
            ("[$€-407] #,##0.00", 9.5, "€ 9.50"),
            ("0.0,\"k\"", 12_345.0, "12.3k"),
            ("0.00E+00", 12_345.0, "1.23E+04"),
            ("#,##0;(#,##0)", -1200.0, "(1,200)"),
            ("0;-0;\"none\"", 0.0, "none"),
            ("[<>0]General;\"kt\"", 0.0, "kt"),
            ("[<>0]General;\"kt\"", 7.0, "7"),
            ("[Red]0", 3.0, "3"),
            ("#.##", 0.0, "."),
            ("0\\ \"kg\"", 5.0, "5 kg"),
            ("#\\'##0", 1_400_000.0, "1400'000"),
            ("#\\'##0", 0.0, "'0"),
            ("000-00-0000", 123_456_789.0, "123-45-6789"),
            ("# ?/?", 2.5, "2 1/2"),
            ("# ??/??", 0.3125, "  5/16"),
            ("# ?/?", -3.0, "-3    "),
            ("000 ?/?", 0.125, "000 1/8"),
            ("?00 ?/?", -1.25, "- 01 1/4"),
            ("#,##0 ?/?", 1234.5, "1,234 1/2"),
            ("?/8", 1.25, "10/8"),
            ("0.0??", 1.5, "1.5  "),
            ("???", 7.0, "  7"),
            (
                "#,##0.000\" \"###",
                6_543_210.123_456_78,
                "6,543,210.123 457",
            ),
            ("0.000\" \"000\"m\"", 0.000_25, "0.000 250m"),
            ("0.000000000", 6_543_210.123_456_78, "6543210.123456780"),
            ("0.00", 9.995, "10.00"),
            ("0.0", 0.049_9, "0.0"),
            ("0", 0.5, "1"),
            ("0.0E+0", 9.96, "1.0E+1"),
        ];
        for (code, value, expected) in cases {
            assert_eq!(format_number(code, value, false), expected, "{code}");
        }
    }

    #[test]
    fn dates_follow_the_code() {
        let cases = [
            ("m/d/yyyy", 37_261.0, "1/5/2002"),
            ("dd.mm.yy", 45_292.0, "01.01.24"),
            ("mmm-yy", 45_351.0, "Feb-24"),
            ("dddd, d mmmm yyyy", 45_351.0, "Thursday, 29 February 2024"),
            ("h:mm AM/PM", 0.5, "12:00 PM"),
            ("hh:mm:ss", 0.25, "06:00:00"),
            ("[h]:mm", 1.5, "36:00"),
            ("mm:ss.0", 0.000_706, "01:01.0"),
            ("[$]ggge\"年\"m\"月\"d\"日\";@", 45_440.0, "令和6年5月28日"),
            ("[$-411]ge.m.d", 43_585.0, "H31.4.30"),
            ("[$-411]gge.m.d", 43_586.0, "令1.5.1"),
            ("e/m/d", 45_440.0, "2024/5/28"),
            ("m/d/yyyy", 0.0, "1/0/1900"),
            ("m/d/yyyy", 59.0, "2/28/1900"),
            ("m/d/yyyy", 60.0, "2/29/1900"),
            ("m/d/yyyy", 61.0, "3/1/1900"),
            ("e", 43_585.0, "2019"),
            ("[$-411]e", 43_585.0, "31"),
            ("[$-411]ggge", 43_586.0, "令和1"),
            ("\"Year \"bbbb", 45_306.25, "Year 2567"),
            ("bb/mm/dd", 45_306.0, "67/01/15"),
            ("0\\e", 43_585.25, "43585e"),
            ("0.00E+00", 43_585.25, "4.36E+04"),
        ];
        for (code, value, expected) in cases {
            assert_eq!(format_number(code, value, false), expected, "{code}");
        }
        assert_eq!(format_number("yyyy", 0.0, true), "1904");
        assert_eq!(format_number("[h]:mm", 1.5, true), "36:00");
        assert_eq!(
            calendar::date(calendar::first_of_month(2024, 2)),
            (2024, 2, 1)
        );
    }

    #[test]
    fn codes_can_have_the_signs_and_names_of_a_language() {
        let cases = [
            ("de-DE", "#,##0.00", 1234.5, "1.234,50"),
            ("de-AT", "", 0.5, "0,5"),
            ("de-DE", "d. mmmm yyyy", 45_351.0, "29. Februar 2024"),
            ("de-DE", "dddd", 45_351.0, "Donnerstag"),
            ("pl-PL", "d mmmm", 45_351.0, "29 lutego"),
            ("pl-PL", "mmmm", 45_351.0, "luty"),
            ("en-XX", "0.0", 0.5, "0.5"),
            ("en-US", "m/d/yyyy", 0.0, "12/30/1899"),
            ("xx", "0.0", 0.5, "0.5"),
        ];
        for (language, code, value, expected) in cases {
            let code = localized(code, language);
            assert_eq!(format_number(&code, value, false), expected, "{code}");
        }
        assert!(is_general(&localized("", "de-DE")));
        assert_eq!(show_truth(&localized("", "de-DE"), true), "WAHR");
        assert_eq!(show_truth("", false), "FALSE");
    }

    #[test]
    fn cells_can_be_filled_and_coloured() {
        let code = "_(\"$\"* #,##0.00_);[Red]_(* \\(#,##0\\);_(* \"-\"??_);(@)";
        let shown = show_number(code, 5.0, false);
        assert_eq!(
            (shown.text.as_str(), shown.fill),
            (" $5.00 ", Some((2, ' ')))
        );
        assert_eq!(show_number(code, -5.0, false).color, Some(Rgb(255, 0, 0)));
        assert_eq!(show_number(code, 0.0, false).text, " -   ");
        assert_eq!(show_text(code, "a").text, "(a)");
        assert_eq!(show_text("0.00", "a").text, "a");
        assert_eq!(show_number("", 0.1 + 0.2, false).text, "0.3");
        assert_eq!(show_number("", 1.0 / 3.0, false).text, "0.333333333333333");
    }

    #[test]
    fn hostile_codes_and_values_do_not_fail() {
        let codes = [
            "\"",
            "\\",
            "[",
            "_",
            "*",
            ";;;;",
            "0.0.0",
            "E+",
            "[>",
            "[$",
            "yyyyyyyy",
            "#,,,,,,,,,",
            "%%%%%%%%%0",
            "0E+",
            "é0ü",
            "[h",
            "am/pm",
            "??/??",
            "#,'#\"é\"0,-0.0",
            ".0-0E+0'0",
            "/?",
            "?/",
            "#/#/#",
            "0/0000000000",
            "*",
            "s.00000000",
            "ggggee m",
            "0.0\"é\"??E+0\"é\"0",
        ];
        for code in codes {
            for value in [0.0, -1.0, 1e308, 5e-324, f64::NAN, f64::INFINITY] {
                format_number(code, value, true);
                show_text(code, "é");
            }
        }
    }
}
