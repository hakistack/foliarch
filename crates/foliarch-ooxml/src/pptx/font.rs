//! Descriptions of the fonts of a presentation, and the fonts inside it.

use std::collections::HashMap;

use foliarch_core::Result;
use foliarch_core::word::{EmbeddedFont, FontClass, FontInfo};
use roxmltree::Node;

use crate::docx::drawing::child;
use crate::docx::props::Context;
use crate::docx::xml::{integer, qualified_attr};
use crate::package::{Package, Relationships};

/// Notes which kind of font each name in a part stands for.
pub(super) fn describe(root: Node, fonts: &mut HashMap<String, FontInfo>) {
    for n in root.descendants() {
        let Some(name) = n.attribute("typeface").filter(|v| !v.starts_with('+')) else {
            continue;
        };
        let Some(kind) = n.attribute("pitchFamily").and_then(integer) else {
            continue;
        };
        // The low bits are the pitch, the others the family.
        let class = match (kind & 0xF0, kind & 0x3) {
            (0x30, _) | (_, 1) => FontClass::Mono,
            (0x10, _) => FontClass::Serif,
            (0x20, _) => FontClass::Sans,
            _ => continue,
        };
        let info = fonts.entry(name.to_owned()).or_default();
        info.class.get_or_insert(class);
    }
}

/// Reads the fonts in `p:embeddedFontLst`.
pub(super) fn embedded(
    package: &mut Package,
    presentation: Node,
    relationships: &Relationships,
    fonts: &mut HashMap<String, FontInfo>,
    ctx: &mut Context,
) -> Result<()> {
    let faces = [
        ("regular", false, false),
        ("bold", true, false),
        ("italic", false, true),
        ("boldItalic", true, true),
    ];
    let list = child(presentation, "embeddedFontLst").into_iter();
    for n in list.flat_map(|n| n.children()) {
        let Some(name) = child(n, "font").and_then(|n| n.attribute("typeface")) else {
            continue;
        };
        for (element, bold, italic) in faces {
            let id = child(n, element).and_then(|n| qualified_attr(n, "id"));
            let target = id.and_then(|id| relationships.get(id));
            let Some(target) = target.filter(|target| !target.external) else {
                continue;
            };
            let data = package.read(&target.target)?;
            match data.as_deref().and_then(unpack) {
                Some(data) => {
                    let info = fonts.entry(name.to_owned()).or_default();
                    info.embedded.push(EmbeddedFont {
                        bold,
                        italic,
                        data: data.into(),
                    });
                }
                None => ctx.approximated(
                    "pptx.embedded-font",
                    format!("the font {name} in the file is compressed and was not used"),
                ),
            }
        }
    }
    Ok(())
}

/// The font in an Embedded OpenType file, unless that is compressed.
fn unpack(file: &[u8]) -> Option<Vec<u8>> {
    const COMPRESSED: u32 = 0x4;
    const ENCRYPTED: u32 = 0x1000_0000;
    let number = |at: usize| {
        let bytes = file.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let (size, flags) = (number(4)? as usize, number(12)?);
    if flags & COMPRESSED != 0 {
        return None;
    }
    // The header in front of the font has fields of variable length.
    let mut font = file.get(file.len().checked_sub(size)?..)?.to_vec();
    if flags & ENCRYPTED != 0 {
        for byte in &mut font {
            *byte ^= 0x50;
        }
    }
    Some(font)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_are_taken_out_of_their_wrapping() {
        let file = |flags: u32, font: &[u8]| {
            let mut file = vec![0; 100];
            file[4..8].copy_from_slice(&(font.len() as u32).to_le_bytes());
            file[12..16].copy_from_slice(&flags.to_le_bytes());
            file.extend(font);
            file
        };
        assert_eq!(unpack(&file(0, b"OTTO")).unwrap(), b"OTTO");
        let hidden: Vec<u8> = b"OTTO".iter().map(|byte| byte ^ 0x50).collect();
        assert_eq!(unpack(&file(0x1000_0000, &hidden)).unwrap(), b"OTTO");
        assert_eq!(unpack(&file(4, b"OTTO")), None);
        assert_eq!(unpack(b"short"), None);
    }
}
