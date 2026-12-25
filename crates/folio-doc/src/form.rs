//! Fields of forms.

use crate::bytes::{strings, u16_at, u32_at, utf16};

/// What a field shows that has no stored result.
#[derive(Debug, PartialEq)]
pub(crate) enum FormField {
    CheckBox(bool),
    /// The chosen entry of a list.
    Choice(String),
}

/// Reads the data of a form field (`FFData` in MS-DOC 2.9.78) after its header.
pub(crate) fn form_field(data: &[u8]) -> Option<FormField> {
    /// Stands for the default value.
    const UNDEFINED: u16 = 25;
    let size = u32_at(data, 0)? as usize;
    let header = usize::from(u16_at(data, 4)?);
    let data = data.get(header..size)?;
    let bits = u16_at(data, 4)?;
    let kind = bits & 3;
    if kind != 1 && kind != 2 {
        return None;
    }
    // Strings have their length before and a zero after them.
    let skip = |at: usize| Some(at + 4 + 2 * usize::from(u16_at(data, at)?));
    let mut at = skip(10)?;
    let default = u16_at(data, at)?;
    let value = match bits >> 2 & 0x1F {
        UNDEFINED => default,
        value => value,
    };
    if kind == 1 {
        return Some(FormField::CheckBox(value != 0));
    }
    at += 2;
    // Format, two texts of help and two macros.
    for _ in 0..5 {
        at = skip(at)?;
    }
    let entries = strings(data.get(at..)?);
    let (entry, _) = entries.get(usize::from(value))?;
    Some(FormField::Choice(utf16(entry)))
}
