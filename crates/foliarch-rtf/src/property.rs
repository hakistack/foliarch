//! Properties of shapes. RTF writes their names, which are those of the
//! numbers in the binary format (MS-ODRAW 2.3).

/// Number of the property with the vertices of a shape.
pub(crate) const VERTICES: u16 = 325;
/// Number of the property with the area that text does not enter.
pub(crate) const WRAP_POLYGON: u16 = 899;

const NUMBERS: &[(&str, u16)] = &[
    ("rotation", 4),
    ("relRotation", 4),
    ("dxTextLeft", 129),
    ("dyTextTop", 130),
    ("dxTextRight", 131),
    ("dyTextBottom", 132),
    ("WrapText", 133),
    ("anchorText", 135),
    ("txflTextFlow", 136),
    ("gtextUNICODE", 192),
    ("gtextAlign", 194),
    ("gtextSize", 195),
    ("gtextSpacing", 196),
    ("gtextFont", 197),
    ("cropFromTop", 256),
    ("cropFromBottom", 257),
    ("cropFromLeft", 258),
    ("cropFromRight", 259),
    ("pib", 260),
    ("pictureTransparent", 263),
    ("pictureContrast", 264),
    ("pictureBrightness", 265),
    ("geoLeft", 320),
    ("geoTop", 321),
    ("geoRight", 322),
    ("geoBottom", 323),
    ("shapePath", 324),
    ("pVerticies", VERTICES),
    ("pSegmentInfo", 326),
    ("adjustValue", 327),
    ("adjust2Value", 328),
    ("adjust3Value", 329),
    ("adjust4Value", 330),
    ("adjust5Value", 331),
    ("adjust6Value", 332),
    ("adjust7Value", 333),
    ("adjust8Value", 334),
    ("adjust9Value", 335),
    ("adjust10Value", 336),
    ("pGuides", 342),
    ("pInscribe", 343),
    ("fillType", 384),
    ("fillColor", 385),
    ("fillOpacity", 386),
    ("fillBackColor", 387),
    ("fillBackOpacity", 388),
    ("fillBlip", 390),
    ("fillAngle", 395),
    ("fillFocus", 396),
    ("fillToLeft", 397),
    ("fillToTop", 398),
    ("fillToRight", 399),
    ("fillToBottom", 400),
    ("fillShadeColors", 407),
    ("lineColor", 448),
    ("lineOpacity", 449),
    ("lineBackColor", 450),
    ("lineWidth", 459),
    ("lineStyle", 461),
    ("lineDashing", 462),
    ("lineStartArrowhead", 464),
    ("lineEndArrowhead", 465),
    ("lineStartArrowWidth", 466),
    ("lineStartArrowLength", 467),
    ("lineEndArrowWidth", 468),
    ("lineEndArrowLength", 469),
    ("lineEndCapStyle", 471),
    ("shadowType", 512),
    ("shadowColor", 513),
    ("shadowOpacity", 516),
    ("shadowOffsetX", 517),
    ("shadowOffsetY", 518),
    ("shadowScaleXToX", 521),
    ("shadowScaleYToX", 522),
    ("shadowScaleXToY", 523),
    ("shadowScaleYToY", 524),
    ("shadowOriginX", 528),
    ("shadowOriginY", 529),
    ("wzDescription", 897),
    ("pWrapPolygonVertices", WRAP_POLYGON),
    ("dxWrapDistLeft", 900),
    ("dyWrapDistTop", 901),
    ("dxWrapDistRight", 902),
    ("dyWrapDistBottom", 903),
    ("posh", 911),
    ("posrelh", 912),
    ("posv", 913),
    ("posrelv", 914),
    ("pctHR", 915),
    ("alignHR", 916),
    ("dxHeightHR", 917),
    ("dxWidthHR", 918),
    ("pctHoriz", 1984),
    ("pctVert", 1985),
    ("sizerelh", 1988),
    ("sizerelv", 1989),
];

/// The names of switches, which the binary format puts together in the last
/// property of each group.
const SWITCHES: &[(&str, u16)] = &[
    ("fAutoTextMargin", 188),
    ("fRotateText", 189),
    ("fFitShapeToText", 190),
    ("fFitTextToShape", 191),
    ("fGtext", 241),
    ("gtextFStretch", 245),
    ("gtextFBold", 250),
    ("gtextFItalic", 251),
    ("pictureGray", 317),
    ("pictureBiLevel", 318),
    ("fUseShapeAnchor", 442),
    ("fFilled", 443),
    ("fillShape", 445),
    ("fArrowheadsOK", 507),
    ("fLine", 508),
    ("fShadow", 574),
    ("f3D", 700),
    ("fHorizRule", 948),
    ("fBehindDocument", 954),
    ("fHidden", 958),
];

/// How the value of a property is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Property {
    Number(u16),
    /// A property with switches, and the bit of this one.
    Switch(u16, u32),
    Text(u16),
    /// A list whose entries have this many numbers with this many bytes.
    List(u16, usize, usize),
    Picture(u16),
}

pub(crate) fn property(name: &str) -> Option<Property> {
    let find = |all: &[(&str, u16)]| all.iter().find(|(own, _)| *own == name).map(|own| own.1);
    if let Some(number) = find(SWITCHES) {
        let last = number | 0x3F;
        return Some(Property::Switch(last, u32::from(last - number)));
    }
    let number = find(NUMBERS)?;
    Some(match number {
        192 | 197 | 897 => Property::Text(number),
        260 | 390 => Property::Picture(number),
        VERTICES | WRAP_POLYGON | 407 => Property::List(number, 2, 4),
        326 => Property::List(number, 1, 2),
        342 => Property::List(number, 4, 2),
        343 => Property::List(number, 4, 4),
        _ => Property::Number(number),
    })
}

/// Reads the text of a list, such as `8;2;(0,0);(5,7)`, whose first number is
/// the size of an entry and the second one their count, into the form of the
/// binary format.
pub(crate) fn list(text: &str, width: usize, size: usize) -> Vec<u8> {
    let is_part = |c: char| c.is_ascii_digit() || c == '-';
    let numbers = text
        .split(|c| !is_part(c))
        .filter_map(|part| part.parse::<i64>().ok());
    let numbers: Vec<_> = numbers.skip(2).collect();
    let entries = numbers.chunks_exact(width).take(0xFFFF);
    let count = (entries.len() as u16).to_le_bytes();
    let entry_size = ((width * size) as u16).to_le_bytes();
    let mut out = [count, count, entry_size].concat();
    for value in entries.flatten() {
        // Numbers of guides have the highest bit.
        out.extend(&(*value as u32).to_le_bytes()[..size]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_become_those_of_the_binary_format() {
        let expected = [
            2, 0, 2, 0, 8, 0, 1, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF, 3, 0, 0, 0, 4, 0, 0, 0,
        ];
        assert_eq!(list("8;2;(1,-2);(3,4)", 2, 4), expected);
        assert_eq!(list("2;1;16384", 1, 2), [1, 0, 1, 0, 2, 0, 0, 64]);
    }

    #[test]
    fn switches_are_bits_of_the_last_property_of_their_group() {
        assert_eq!(property("fFilled"), Some(Property::Switch(0x1BF, 4)));
        assert_eq!(property("fLine"), Some(Property::Switch(0x1FF, 3)));
        assert_eq!(
            property("fBehindDocument"),
            Some(Property::Switch(0x3BF, 5))
        );
    }
}
