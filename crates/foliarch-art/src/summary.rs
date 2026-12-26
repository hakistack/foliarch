//! Title, author and the like of a document (MS-OLEPS).

use foliarch_core::word::Metadata;

use crate::bytes::{i32_at, u16_at, u32_at, utf16};

/// Reads title, author and the like from a property set (MS-OLEPS 2.21).
pub fn metadata(bytes: &[u8]) -> Metadata {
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
pub fn encoding(page: u16) -> &'static encoding_rs::Encoding {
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
