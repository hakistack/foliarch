//! Translates formulas and references of OpenFormula, such as
//! `of:=SUM([.A1:.B2];[$Sheet2.C3])`, to those of Excel, which `foliarch-calc`
//! calculates.

use foliarch_core::sheet::{CellRange, MAX_COLUMNS, MAX_ROWS};

/// Prefixes of functions that OpenFormula does not define.
const PREFIXES: [&str; 5] = [
    "COM.MICROSOFT.",
    "COM.SUN.STAR.SHEET.ADDIN.ANALYSIS.GET",
    "ORG.LIBREOFFICE.",
    "ORG.OPENOFFICE.",
    "LEGACY.",
];

/// The formula without the name of its grammar and its equals sign.
pub(crate) fn body(formula: &str) -> &str {
    let start = formula.find('=').filter(|at| {
        let before = &formula[..*at];
        before.is_empty()
            || before.strip_suffix(':').is_some_and(|name| {
                !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric())
            })
    });
    let own = &formula[start.map_or(0, |at| at + 1)..];
    // Conditions have no equals sign.
    own.strip_prefix("of:").unwrap_or(own)
}

/// Errors with a sign that means something else outside of them.
const ERRORS: [&str; 5] = ["#DIV/0!", "#REF!", "#VALUE!", "#NUM!", "#NULL!"];

/// Translates a formula. `None` stands for one that Excel cannot express.
pub(crate) fn translate(formula: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = body(formula);
    let mut depth = 0;
    while let Some(c) = rest.chars().next() {
        if let Some(error) = ERRORS.iter().find(|error| rest.starts_with(**error)) {
            out += error;
            rest = &rest[error.len()..];
            continue;
        }
        let mut length = c.len_utf8();
        match c {
            '"' => {
                length = quoted(rest)?;
                out += &rest[..length];
            }
            '[' => {
                length = bracket(rest)?;
                out += &reference(&rest[1..length - 1])?;
            }
            '{' => {
                depth += 1;
                out.push(c);
            }
            '}' => {
                depth -= 1;
                out.push(c);
            }
            ';' => out.push(','),
            '|' if depth > 0 => out.push(';'),
            '!' => out.push(' '),
            // Excel has no labels in formulas, and no other sign for areas that
            // belong together than the one between arguments.
            '\'' | '~' | '|' => return None,
            c if c.is_alphabetic() || c == '_' => {
                let end = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.')));
                length = end.unwrap_or(rest.len());
                let name = &rest[..length];
                let is_function = rest[length..].trim_start().starts_with('(');
                let short = PREFIXES.iter().find_map(|prefix| name.strip_prefix(prefix));
                out += short.filter(|_| is_function).unwrap_or(name);
            }
            c => out.push(c),
        }
        rest = &rest[length..];
    }
    Some(out)
}

/// Length of a text in quotes, in which two quotes stand for one.
fn quoted(text: &str) -> Option<usize> {
    let quote = text.chars().next()?;
    let mut at = quote.len_utf8();
    loop {
        at += text[at..].find(quote)? + 1;
        match text[at..].starts_with(quote) {
            true => at += 1,
            false => return Some(at),
        }
    }
}

/// Length of a reference in brackets, whose name of a sheet can contain them.
fn bracket(text: &str) -> Option<usize> {
    let mut at = 1;
    loop {
        match text[at..].chars().next()? {
            ']' => return Some(at + 1),
            '\'' => at += quoted(&text[at..])?,
            c => at += c.len_utf8(),
        }
    }
}

/// Translates a reference such as `$Sheet1.A1:.B2`.
fn reference(text: &str) -> Option<String> {
    if text.contains("#REF!") {
        return Some("#REF!".to_owned());
    }
    let Address { sheet, cells } = address(text)?;
    Some(match sheet {
        Some(sheet) => format!("'{}'!{cells}", sheet.replace('\'', "''")),
        None => cells,
    })
}

/// A reference to cells.
struct Address {
    sheet: Option<String>,
    /// Such as `A1:$B$2`.
    cells: String,
}

fn address(text: &str) -> Option<Address> {
    let mut rest = text.trim();
    let mut sheet = None;
    let mut cells = String::new();
    for part in 0..2 {
        // Other files have their name before a number sign.
        let end = match rest.strip_prefix('$').unwrap_or(rest).starts_with('\'') {
            true => {
                let start = rest.find('\'')?;
                start + quoted(&rest[start..])?
            }
            false => rest.find(['.', ':']).unwrap_or(0),
        };
        let (name, after) = rest.split_at(end);
        let after = match after.strip_prefix('.') {
            Some(after) => after,
            // In lists of areas, the second one can have no sheet and no dot.
            None if name.is_empty() => after,
            None => return None,
        };
        let name = name.strip_prefix('$').unwrap_or(name);
        let name = match name.strip_prefix('\'').and_then(|n| n.strip_suffix('\'')) {
            Some(name) => name.replace("''", "'"),
            None => name.to_owned(),
        };
        if !name.is_empty() {
            match &sheet {
                None if part == 0 => sheet = Some(name),
                // Areas over several sheets.
                Some(first) if *first != name => return None,
                None => return None,
                Some(_) => {}
            }
        }
        let end = after.find(':').unwrap_or(after.len());
        let own = &after[..end];
        let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '$';
        if own.is_empty() || !own.chars().all(is_plain) {
            return None;
        }
        cells += own;
        rest = match after[end..].strip_prefix(':') {
            Some(more) if part == 0 => {
                cells.push(':');
                more
            }
            Some(_) => return None,
            None => return Some(Address { sheet, cells }),
        };
    }
    None
}

/// Translates an address without brackets, such as that of a named area.
pub(crate) fn named_area(text: &str) -> Option<String> {
    reference(text)
}

/// Reads an area such as `$Sheet1.$A$1:.B2` with the name of its sheet.
pub(crate) fn area(text: &str) -> Option<(Option<String>, CellRange)> {
    let Address { sheet, cells } = address(text)?;
    let (first, last) = cells.split_once(':').unwrap_or((&cells, &cells));
    let (first, last) = (place(first)?, place(last)?);
    let (top, bottom) = (first.0.unwrap_or(0), last.0.unwrap_or(MAX_ROWS - 1));
    let (left, right) = (first.1.unwrap_or(0), last.1.unwrap_or(MAX_COLUMNS - 1));
    let range = CellRange {
        left: left.min(right),
        top: top.min(bottom),
        right: left.max(right),
        bottom: top.max(bottom),
    };
    Some((sheet, range))
}

/// Row and column of a reference such as `$B$7`, `B` or `7`.
fn place(text: &str) -> Option<(Option<u32>, Option<u32>)> {
    let (mut row, mut column) = (0u32, 0u32);
    let mut has_digits = false;
    for c in text.bytes().filter(|c| *c != b'$') {
        match c {
            b'A'..=b'Z' | b'a'..=b'z' if !has_digits => {
                let letter = u32::from(c.to_ascii_uppercase() - b'A') + 1;
                column = column.checked_mul(26)?.checked_add(letter)?;
            }
            b'0'..=b'9' => {
                has_digits = true;
                row = row.checked_mul(10)?.checked_add(u32::from(c - b'0'))?;
            }
            _ => return None,
        }
    }
    if has_digits && row == 0 || row > MAX_ROWS || column > MAX_COLUMNS || row + column == 0 {
        return None;
    }
    Some((row.checked_sub(1), column.checked_sub(1)))
}

/// Divides a list of areas at its spaces, except those in quoted names.
pub(crate) fn list(text: &str) -> impl Iterator<Item = &str> {
    let mut is_quoted = false;
    let parts = text.split(move |c: char| {
        is_quoted ^= c == '\'';
        c == ' ' && !is_quoted
    });
    parts.filter(|part| !part.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_become_those_of_excel() {
        let cases = [
            ("of:=SUM([.A1:.B2];3)", Some("SUM(A1:B2,3)")),
            ("oooc:=[$Sheet1.$A$1]", Some("'Sheet1'!$A$1")),
            (
                "of:=['a ]''b'.C3]&\"x;[\"\"\"",
                Some("'a ]''b'!C3&\"x;[\"\"\""),
            ),
            ("of:=MMULT({1;2|3;4};[.A:.B])", Some("MMULT({1,2;3,4},A:B)")),
            ("of:=COM.MICROSOFT.CONCAT([.A1])", Some("CONCAT(A1)")),
            ("of:=[.A1:$Sheet2.B2]", None),
            ("of:=[.#REF!1]+1", Some("#REF!+1")),
            ("of:=[.A1]=[.B1]", Some("A1=B1")),
            ("of:=['file:///x.ods'#$Sheet1.A1]", None),
            ("of:='Sales'*2", None),
        ];
        for (formula, expected) in cases {
            assert_eq!(translate(formula).as_deref(), expected, "{formula}");
        }
    }

    #[test]
    fn areas_can_repeat_the_sheet() {
        let found: Vec<_> = list("$'a b'.$A$1:$'a b'.C5 Sheet2.B:.B .D4")
            .map(area)
            .collect();
        let range = |left, top, right, bottom| CellRange {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(found[0], Some((Some("a b".into()), range(0, 0, 2, 4))));
        let whole = range(1, 0, 1, MAX_ROWS - 1);
        assert_eq!(found[1], Some((Some("Sheet2".into()), whole)));
        assert_eq!(found[2], Some((None, range(3, 3, 3, 3))));
    }
}
