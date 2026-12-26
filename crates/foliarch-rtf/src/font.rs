//! Fonts, colours and code pages.

use std::collections::HashMap;

use encoding_rs::Encoding;
use foliarch_art::summary::encoding;
use foliarch_core::word::{FontClass, FontInfo, Rgb};

use crate::lex::{Node, Token, words};
use crate::text::plain;

/// The upper half of the code pages of MS-DOS that fonts can name.
const PAGE_437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐\
└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{A0}";
const PAGE_850: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐\
└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\u{AD}±‗¾¶§÷¸°¨·¹³²■\u{A0}";

/// What the codes of characters mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Coding {
    /// A code page of Windows or of the Macintosh.
    Page(&'static Encoding),
    /// Characters from 128 on.
    Table(&'static str),
    /// Signs of a font, which have no meaning outside of it.
    Signs,
}

impl Coding {
    /// The code page with a number.
    pub fn of_page(number: i32) -> Self {
        match number {
            42 => Self::Signs,
            437 => Self::Table(PAGE_437),
            850 => Self::Table(PAGE_850),
            _ => Self::Page(encoding(u16::try_from(number).unwrap_or(1252))),
        }
    }

    /// The code page of a character set (RTF 1.9.1, `\fcharset`), or `None` for
    /// that of the document.
    fn of_charset(number: i32) -> Option<Self> {
        let page = match number {
            0 => 1252,
            2 => 42,
            77 => 10_000,
            78 | 128 => 932,
            79 | 129 | 130 => 949,
            80 | 134 => 936,
            81 | 136 => 950,
            83 | 177 => 1255,
            84 | 178 => 1256,
            85 | 161 => 1253,
            86 | 162 => 1254,
            87 | 222 => 874,
            88 | 238 => 1250,
            89 | 204 => 1251,
            163 => 1258,
            186 => 1257,
            254 => 437,
            255 => 850,
            _ => return None,
        };
        Some(Self::of_page(page))
    }

    /// The code page that the end of a font name stands for.
    fn of_name(name: &str) -> Option<Self> {
        let page = match name.rsplit(' ').next()? {
            "Baltic" => 1257,
            "CE" => 1250,
            "Cyr" | "CYR" => 1251,
            "Greek" => 1253,
            "Tur" | "TUR" => 1254,
            "(Hebrew)" => 1255,
            "(Arabic)" => 1256,
            "(Vietnamese)" => 1258,
            _ => return None,
        };
        Some(Self::of_page(page))
    }

    pub fn decode(self, bytes: &[u8]) -> String {
        match self {
            Self::Page(encoding) => encoding.decode_without_bom_handling(bytes).0.into_owned(),
            Self::Table(upper) => {
                let decode = |byte: &u8| match byte.checked_sub(128) {
                    None => char::from(*byte),
                    Some(at) => upper.chars().nth(at.into()).unwrap_or('\u{FFFD}'),
                };
                bytes.iter().map(decode).collect()
            }
            Self::Signs => {
                let decode = |byte: &u8| match byte {
                    ..=0x20 => char::from(*byte),
                    _ => char::from_u32(0xF000 + u32::from(*byte)).unwrap_or(' '),
                };
                bytes.iter().map(decode).collect()
            }
        }
    }
}

/// A font of the font table.
#[derive(Clone, Debug)]
pub(crate) struct Font {
    pub name: String,
    pub coding: Option<Coding>,
}

/// The fonts, colours and the code page of a document.
pub(crate) struct Tables {
    pub fonts: HashMap<i32, Font>,
    pub infos: HashMap<String, FontInfo>,
    /// `None` is the automatic colour.
    pub colors: Vec<Option<Rgb>>,
    pub default_font: i32,
    pub coding: Coding,
}

impl Default for Tables {
    fn default() -> Self {
        Self {
            fonts: HashMap::new(),
            infos: HashMap::new(),
            colors: Vec::new(),
            default_font: 0,
            coding: Coding::of_page(1252),
        }
    }
}

impl Tables {
    pub fn color(&self, number: i32) -> Option<Rgb> {
        let index = usize::try_from(number).ok()?;
        self.colors.get(index).copied().flatten()
    }

    /// The code page of a font.
    pub fn coding_of(&self, font: i32) -> Coding {
        let own = self.fonts.get(&font).and_then(|font| font.coding);
        own.unwrap_or(self.coding)
    }

    /// Reads the table of colours. Each ends with a semicolon.
    pub fn read_colors(&mut self, nodes: &[Node]) {
        let mut own: Option<[u8; 3]> = None;
        for node in nodes {
            match node {
                Node::Token(Token::Word(name, Some(value))) => {
                    let part = match *name {
                        "red" => 0,
                        "green" => 1,
                        "blue" => 2,
                        _ => continue,
                    };
                    own.get_or_insert([0; 3])[part] = (*value).clamp(0, 255) as u8;
                }
                Node::Token(Token::Text(text)) => {
                    for _ in text.iter().filter(|c| **c == b';') {
                        self.colors.push(own.take().map(|[r, g, b]| Rgb(r, g, b)));
                    }
                }
                _ => {}
            }
        }
    }

    /// Reads the font table, where fonts have groups of their own or only end
    /// with a semicolon.
    pub fn read_fonts(&mut self, nodes: &[Node]) {
        let mut loose = Vec::new();
        for node in nodes {
            match node {
                // The number can follow other words, as in `\flomajor\f31500`.
                Node::Group(entry) if words(entry).any(|(name, _)| name == "f") => {
                    self.read_font(entry);
                }
                // Groups of a font that has none itself.
                node => {
                    let ends =
                        matches!(node, Node::Token(Token::Text(text)) if text.ends_with(b";"));
                    loose.push(node.clone());
                    if ends {
                        self.read_font(&loose);
                        loose.clear();
                    }
                }
            }
        }
        self.read_font(&loose);
    }

    fn read_font(&mut self, nodes: &[Node]) {
        let mut number = None;
        let mut class = None;
        let mut coding = None;
        for (name, value) in words(nodes) {
            match name {
                "f" => number = value,
                "froman" => class = Some(FontClass::Serif),
                "fswiss" => class = Some(FontClass::Sans),
                "fmodern" => class = Some(FontClass::Mono),
                "fcharset" => coding = value.and_then(Coding::of_charset),
                "cpg" => coding = value.map(Coding::of_page),
                _ => {}
            }
        }
        let Some(number) = number else {
            return;
        };
        let clean = |text: String| {
            let name = text.split(';').next().unwrap_or_default().trim();
            name.to_owned()
        };
        let own = coding.filter(|coding| *coding != Coding::Signs);
        let own = own.unwrap_or(self.coding);
        let name = clean(plain(nodes, own));
        let alternative = nodes.iter().find_map(|node| node.part("falt"));
        let alternative = alternative.map(|nodes| clean(plain(nodes, own)));
        let coding = coding.or_else(|| Coding::of_name(&name));
        if !name.is_empty() {
            let info = FontInfo {
                alternative: alternative.filter(|name| !name.is_empty()),
                class,
                embedded: Vec::new(),
            };
            self.infos.entry(name.clone()).or_insert(info);
        }
        self.fonts.insert(number, Font { name, coding });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lex::Lexer;

    #[test]
    fn tables_of_code_pages_are_complete() {
        assert_eq!(PAGE_437.chars().count(), 128);
        assert_eq!(PAGE_850.chars().count(), 128);
        assert_eq!(Coding::of_page(850).decode(&[0x9B, b'a', 0xE1]), "øaß");
    }

    #[test]
    fn fonts_can_do_without_groups() {
        let mut tables = Tables::default();
        let table = b"\\f0\\froman Times;\\f3\\fswiss\\fcharset204 Arial Cyr;\
            {\\flomajor\\f31500 Theme;}";
        tables.read_fonts(&Lexer::new(table).group());
        assert_eq!(tables.fonts[&0].name, "Times");
        assert_eq!(tables.fonts[&3].name, "Arial Cyr");
        assert_eq!(tables.fonts[&31500].name, "Theme");
        assert_eq!(tables.coding_of(3), Coding::of_page(1251));
    }

    #[test]
    fn a_color_without_parts_is_automatic() {
        let mut tables = Tables::default();
        let table = b";\\red1\\green2\\blue3;\\red9;";
        tables.read_colors(&Lexer::new(table).group());
        let expected = [None, Some(Rgb(1, 2, 3)), Some(Rgb(9, 0, 0))];
        assert_eq!(tables.colors, expected);
    }
}
