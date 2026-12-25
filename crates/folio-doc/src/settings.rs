//! Settings and metadata of the whole document.

use folio_core::Twips;
use folio_core::word::{Hyphenation, Metadata, NumberFormat, PageEndHyphen, Settings};

use crate::bytes::{i32_at, u8_at, u16_at, u32_at, utf16};
use crate::format::Context;
use crate::list::number_format;

/// Where the numbers of notes start again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Restart {
    Never,
    Section,
    Page,
}

impl Restart {
    pub fn new(number: u8) -> Self {
        match number & 3 {
            1 => Self::Section,
            2 => Self::Page,
            _ => Self::Never,
        }
    }
}

/// How the notes of one kind are numbered.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoteRule {
    pub format: NumberFormat,
    pub start: u32,
    pub restart: Restart,
}

/// What the document says about itself (`Dop` in MS-DOC 2.7).
pub(crate) struct DocumentSettings {
    pub model: Settings,
    pub gutter_at_top: bool,
    /// Whether the document is saved without a view of its tracked changes.
    pub hides_changes: bool,
    /// Rules for footnotes and endnotes.
    pub notes: [NoteRule; 2],
}

pub(crate) fn settings(bytes: &[u8], ctx: &mut Context) -> DocumentSettings {
    let byte = |at| u8_at(bytes, at).unwrap_or(0);
    let word = |at| u16_at(bytes, at).unwrap_or(0);
    // Word 2000 repeats the older options and adds more.
    let options = u32_at(bytes, 508).or_else(|| u32_at(bytes, 84));
    let options = options.unwrap_or(0);
    let later = u32_at(bytes, 512);
    let has = |bit: u32| later.is_some_and(|later| later & bit != 0);

    let formats = word(54);
    let mut format = |at, old: u16| {
        let number = u16_at(bytes, at).unwrap_or(old & 0xF);
        number_format(number, ctx)
    };
    let (footnotes, endnotes) = (format(492, formats >> 2), format(494, formats >> 6));
    let rule = |at, format| NoteRule {
        format,
        start: u32::from(word(at) >> 2).max(1),
        restart: Restart::new(byte(at)),
    };

    let tab = Twips(word(10).into());
    let model = Settings {
        // Word 2003.
        compatibility_mode: 11,
        default_tab: if tab > Twips::ZERO { tab } else { Twips(720) },
        even_and_odd_headers: byte(0) & 1 != 0,
        no_leading: options & 0x8_0000 != 0,
        no_column_balance: options & 0x20 != 0,
        no_justify_before_break: options & 0x2000 != 0,
        // Word 97 has none of the later options.
        add_paragraph_spacing: later.is_none() || has(4),
        grid_in_tables: later.is_some() && !has(8),
        keep_floating_tables: has(0x400),
        split_page_break_and_mark: has(0x800_0000),
        endnotes_after_section: byte(54) & 3 == 0,
        mirror_margins: byte(6) & 0x20 != 0,
        hyphenation: (byte(5) & 0x10 != 0).then(|| Hyphenation {
            zone: Twips(word(14).into()),
            max_lines: word(16).into(),
            skip_capitals: byte(5) & 8 == 0,
            at_page_end: PageEndHyphen::MovesWord,
        }),
        ..Default::default()
    };
    DocumentSettings {
        model,
        hides_changes: byte(7) & 8 == 0,
        gutter_at_top: word(82) & 0x8000 != 0,
        notes: [rule(2, footnotes), rule(52, endnotes)],
    }
}

/// Reads title, author and the like from a property set (MS-OLEPS 2.21).
pub(crate) fn metadata(bytes: &[u8]) -> Metadata {
    let set = u32_at(bytes, 44).and_then(|at| bytes.get(at as usize..));
    let set = set.unwrap_or_default();
    let count = u32_at(set, 4).unwrap_or(0) as usize;
    let property = |id: u32| {
        let entries = set.get(8..).unwrap_or_default().as_chunks::<8>().0;
        let entry = entries
            .iter()
            .take(count)
            .find(|e| u32_at(*e, 0) == Some(id))?;
        set.get(u32_at(entry, 4)? as usize..)
    };
    let page = property(1).and_then(|value| u16_at(value, 4));
    let text = |id| {
        let value = property(id)?;
        let len = usize::try_from(i32_at(value, 4)?).ok()?;
        let rest = value.get(8..)?;
        let text = match u32_at(value, 0)? {
            31 => utf16(rest.get(..len.checked_mul(2)?)?),
            30 if page == Some(1200) => utf16(rest.get(..len)?),
            30 => {
                let encoding = encoding(page.unwrap_or(1252));
                encoding.decode(rest.get(..len)?).0.into_owned()
            }
            _ => return None,
        };
        let text = text.split('\0').next()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    Metadata {
        title: text(2),
        subject: text(3),
        author: text(4),
        keywords: text(5),
        language: None,
    }
}

/// The encoding of a Windows code page.
fn encoding(page: u16) -> &'static encoding_rs::Encoding {
    match page {
        874 => encoding_rs::WINDOWS_874,
        932 => encoding_rs::SHIFT_JIS,
        936 => encoding_rs::GBK,
        949 => encoding_rs::EUC_KR,
        950 => encoding_rs::BIG5,
        1250 => encoding_rs::WINDOWS_1250,
        1251 => encoding_rs::WINDOWS_1251,
        1253 => encoding_rs::WINDOWS_1253,
        1254 => encoding_rs::WINDOWS_1254,
        1255 => encoding_rs::WINDOWS_1255,
        1256 => encoding_rs::WINDOWS_1256,
        1257 => encoding_rs::WINDOWS_1257,
        1258 => encoding_rs::WINDOWS_1258,
        10000 => encoding_rs::MACINTOSH,
        65001 => encoding_rs::UTF_8,
        _ => encoding_rs::WINDOWS_1252,
    }
}
