//! Instructions of fields in text documents.

use std::sync::Arc;

use crate::number_format::NumberFormat;
use crate::word::{FieldKind, LinkTarget, RunProps};

/// A field whose end has not been reached. Fields can span paragraphs.
#[derive(Clone, Debug, Default)]
pub struct Field {
    /// Its English name, if the file gives it apart from the instruction, which
    /// can be in the language of the author.
    pub name: Option<&'static str>,
    /// Pieces of the instruction with their formatting.
    pub instruction: Vec<(String, RunProps)>,
    /// State of a check box, which has no stored result.
    pub check_box: Option<bool>,
    /// Whether the stored result has started.
    pub in_result: bool,
    /// Set when layout computes the value, which replaces the stored result.
    pub computed: Option<FieldKind>,
    /// Whether the computed value is already in the text.
    pub emitted: bool,
    /// Whether the instruction contains what the field shows.
    pub is_equation: bool,
    /// Whether it is a table of contents, an index or a bibliography.
    pub is_index: bool,
    /// Whether it only stores something.
    pub is_hidden: bool,
    /// Link around the result.
    pub link: Option<Arc<LinkTarget>>,
}

impl Field {
    /// Ends the instruction and reads it. `unknown` gets the name of a number
    /// format that is not known.
    pub fn start_result(&mut self, unknown: impl FnMut(&str)) {
        self.in_result = true;
        let pieces = self.instruction.iter().map(|(text, _)| text.as_str());
        match Instruction::read(self.name, &pieces.collect::<String>(), unknown) {
            Instruction::Hidden => self.is_hidden = true,
            Instruction::Equation => self.is_equation = true,
            Instruction::Index => self.is_index = true,
            Instruction::Value(kind) => self.computed = Some(kind),
            Instruction::Link(target) => self.link = target.map(Arc::new),
            Instruction::Other => {}
        }
    }

    /// Whether content in it is not shown as it is.
    fn blocks(&self) -> bool {
        !self.in_result || self.is_hidden || self.computed.is_some()
    }
}

/// What happens to content at a place in nested fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gate {
    /// It is shown.
    Keep,
    /// It is not.
    Drop,
    /// This value replaces it.
    Replace(FieldKind),
}

/// Most fields around a place that count.
const MAX_OPEN: usize = 64;

/// The fields around a place.
#[derive(Clone, Debug, Default)]
pub struct Fields {
    /// The outermost first.
    open: Vec<Field>,
    /// How many more are inside of these.
    extra: usize,
}

impl Fields {
    /// Starts a field. Returns `false` if too many are around it: then it only has its
    /// end, and what it contains is shown.
    #[must_use]
    pub fn begin(&mut self, field: Field) -> bool {
        let fits = self.open.len() < MAX_OPEN;
        match fits {
            true => self.open.push(field),
            false => self.extra += 1,
        }
        fits
    }

    /// The innermost field, unless it is one too many.
    pub fn innermost(&mut self) -> Option<&mut Field> {
        self.open.last_mut().filter(|_| self.extra == 0)
    }

    /// Ends the innermost field and returns it, unless it is one too many.
    pub fn end(&mut self) -> Option<Field> {
        if self.extra > 0 {
            self.extra -= 1;
            return None;
        }
        self.open.pop()
    }

    /// The fields, outermost first.
    pub fn iter(&self) -> std::slice::Iter<'_, Field> {
        self.open.iter()
    }

    /// Whether content here is shown, and not hidden or replaced.
    pub fn keep_content(&self) -> bool {
        !self.open.iter().any(Field::blocks)
    }

    /// Decides about the next content. Its value replaces the first content of
    /// a computed field.
    pub fn gate(&mut self) -> Gate {
        match self.open.iter_mut().find(|field| field.blocks()) {
            None => Gate::Keep,
            Some(field) => match field.computed {
                Some(kind) if field.in_result && !field.emitted => {
                    field.emitted = true;
                    Gate::Replace(kind)
                }
                _ => Gate::Drop,
            },
        }
    }

    /// Whether the content belongs to the entries of an index.
    pub fn in_index(&self) -> bool {
        self.open
            .iter()
            .any(|field| field.is_index && field.in_result)
    }

    /// The link of the innermost field that has one.
    pub fn link(&self) -> Option<&Arc<LinkTarget>> {
        self.open.iter().rev().find_map(|field| field.link.as_ref())
    }
}

/// What a field is for, as far as that changes how it looks.
#[derive(Clone, Debug, PartialEq)]
pub enum Instruction {
    /// Only stores something.
    Hidden,
    /// Describes an equation or something similar itself.
    Equation,
    /// Table of contents, index or bibliography.
    Index,
    /// A value that layout computes.
    Value(FieldKind),
    /// Link around the result.
    Link(Option<LinkTarget>),
    /// Shows the result that the document stores.
    Other,
}

impl Instruction {
    /// Reads the text of an instruction. `name` counts instead of the name in
    /// it. `unknown` gets the name of a number format that is not known, which
    /// is then decimal.
    pub fn read(name: Option<&str>, text: &str, unknown: impl FnMut(&str)) -> Self {
        let tokens = tokens(text);
        let own = tokens.first().map(|name| name.to_ascii_uppercase());
        match name.or(own.as_deref()) {
            Some("ASK" | "SET" | "TC" | "XE" | "RD" | "TA" | "PRIVATE") => Self::Hidden,
            Some("EQ") => Self::Equation,
            Some("TOC" | "INDEX" | "BIBLIOGRAPHY") => Self::Index,
            Some("PAGE") => Self::Value(FieldKind::Page(format(&tokens, unknown))),
            Some("NUMPAGES") => {
                let format = format(&tokens, unknown).unwrap_or_default();
                Self::Value(FieldKind::PageCount(format))
            }
            Some("HYPERLINK") => Self::Link(link(&tokens)),
            _ => Self::Other,
        }
    }
}

fn link(tokens: &[String]) -> Option<LinkTarget> {
    let mut uri = None;
    let mut bookmark = None;
    let mut arguments = tokens.iter().skip(1).map(String::as_str);
    while let Some(argument) = arguments.next() {
        match argument {
            "\\l" => bookmark = arguments.next(),
            "\\o" | "\\t" => _ = arguments.next(),
            switch if switch.starts_with('\\') => {}
            address => uri = uri.or(Some(address)),
        }
    }
    match (uri, bookmark) {
        (Some(uri), None) => Some(LinkTarget::Uri(uri.into())),
        (Some(uri), Some(b)) => Some(LinkTarget::Uri(format!("{uri}#{b}"))),
        (None, b) => b.map(|b| LinkTarget::Bookmark(b.into())),
    }
}

/// Splits an instruction at spaces outside quotation marks.
fn tokens(instruction: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    for c in instruction.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !token.is_empty() {
                    tokens.push(std::mem::take(&mut token));
                }
            }
            c => token.push(c),
        }
    }
    if !token.is_empty() {
        tokens.push(token);
    }
    tokens
}

/// The number format that the `\*` switches ask for.
fn format(tokens: &[String], mut unknown: impl FnMut(&str)) -> Option<NumberFormat> {
    let switches = tokens.windows(2).filter(|pair| pair[0] == "\\*");
    let mut names = switches.map(|pair| pair[1].as_str());
    names.find_map(|name| {
        let is_upper = name.starts_with(|c: char| c.is_ascii_uppercase());
        Some(match name.to_ascii_lowercase().as_str() {
            "mergeformat" | "charformat" | "lower" | "upper" | "firstcap" | "caps" => return None,
            "arabic" | "sbchar" => NumberFormat::Decimal,
            "roman" if is_upper => NumberFormat::UpperRoman,
            "roman" => NumberFormat::LowerRoman,
            "alphabetic" if is_upper => NumberFormat::UpperLetter,
            "alphabetic" => NumberFormat::LowerLetter,
            "arabicdash" => NumberFormat::DecimalInDash,
            "ordinal" => NumberFormat::Ordinal,
            "cardtext" => NumberFormat::CardinalText,
            "ordtext" => NumberFormat::OrdinalText,
            "hex" => NumberFormat::Hexadecimal,
            "dbchar" => NumberFormat::DecimalFullWidth,
            "circlenum" | "gb3" => NumberFormat::DecimalInCircle,
            "gb1" => NumberFormat::DecimalWithStop,
            "gb2" => NumberFormat::DecimalInParentheses,
            "gb4" => NumberFormat::IdeographInCircle,
            "aiueo" => NumberFormat::Aiueo,
            "iroha" => NumberFormat::Iroha,
            "zodiac1" => NumberFormat::Stem,
            "zodiac2" => NumberFormat::Branch,
            "zodiac3" => NumberFormat::StemAndBranch,
            "chinesenum1" | "chinesenum3" => NumberFormat::ChineseCounting,
            "chinesenum2" => NumberFormat::ChineseLegal,
            "koreancounting" => NumberFormat::KoreanCounting,
            "koreanlegal" => NumberFormat::KoreanLegal,
            "koreandigital" => NumberFormat::KoreanDigit,
            "koreandigital2" => NumberFormat::IdeographDigit,
            "ganada" => NumberFormat::KoreanSyllable,
            "chosung" => NumberFormat::KoreanConsonant,
            "arabicalpha" => NumberFormat::ArabicLetter,
            "arabicabjad" => NumberFormat::ArabicAbjad,
            "hebrew1" => NumberFormat::HebrewNumeral,
            "hebrew2" => NumberFormat::HebrewLetter,
            "thaiarabic" => NumberFormat::ThaiDigit,
            "thailetter" => NumberFormat::ThaiLetter,
            "hindiarabic" => NumberFormat::HindiDigit,
            "hindiletter1" => NumberFormat::HindiVowel,
            "hindiletter2" => NumberFormat::HindiConsonant,
            _ => {
                unknown(name);
                NumberFormat::Decimal
            }
        })
    })
}
