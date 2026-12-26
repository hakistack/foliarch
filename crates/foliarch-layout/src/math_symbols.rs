//! Characters of formulas: their spacing and the styled forms of letters.

use foliarch_core::math::{MathAlphabet, MathStyle};

/// Role of a symbol, which decides the space around it (chapter 18 of the
/// TeXbook).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Class {
    /// Letter, digit or other sign.
    #[default]
    Ordinary,
    /// Large operator or function name.
    Operator,
    /// Binary operator, such as a plus sign.
    Binary,
    /// Relation, such as an equals sign.
    Relation,
    Opening,
    Closing,
    Punctuation,
    /// Fraction or ellipsis.
    Inner,
}

impl Class {
    pub fn of(c: char) -> Self {
        match u32::from(c) {
            0x21 | 0x29 | 0x3F | 0x5D | 0x7D => Self::Closing,
            0x28 | 0x5B | 0x7B => Self::Opening,
            0x2C | 0x3B => Self::Punctuation,
            0x2A | 0x2B | 0x2D | 0xB1 | 0xB7 | 0xD7 | 0xF7 | 0x2020..=0x2022 => Self::Binary,
            0x3A | 0x3C..=0x3E | 0x7E => Self::Relation,
            0x2026 | 0x22EE..=0x22F1 => Self::Inner,
            0x220F..=0x2211 | 0x222B..=0x2233 | 0x22C0..=0x22C3 | 0x2A00..=0x2A1C => Self::Operator,
            0x2212..=0x2219
            | 0x2227..=0x222A
            | 0x2238
            | 0x223E
            | 0x2240
            | 0x228C..=0x228E
            | 0x2293..=0x22A1
            | 0x22BA..=0x22BD
            | 0x22C4..=0x22C7
            | 0x22C9..=0x22CC
            | 0x22CE..=0x22CF
            | 0x22D2..=0x22D3
            | 0x2A1D..=0x2A65 => Self::Binary,
            0x2190..=0x21FF
            | 0x2208..=0x220D
            | 0x221D
            | 0x2223..=0x2226
            | 0x2234..=0x22ED
            | 0x22F2..=0x22FF
            | 0x27C2
            | 0x27F0..=0x27FF
            | 0x2900..=0x297F
            | 0x2A66..=0x2AF7
            | 0x2B00..=0x2BFF => Self::Relation,
            0x2308 | 0x230A | 0x3008 | 0x300A | 0x27E6..=0x27EF | 0x2983..=0x2998 => {
                // Opening and closing brackets alternate.
                match c {
                    '\u{2983}'..='\u{2998}' if u32::from(c) % 2 == 0 => Self::Closing,
                    '\u{27E6}'..='\u{27EF}' if u32::from(c) % 2 == 1 => Self::Closing,
                    _ => Self::Opening,
                }
            }
            0x2309 | 0x230B | 0x3009 | 0x300B => Self::Closing,
            _ => Self::Ordinary,
        }
    }

    /// Space between two symbols in eighteenths of the font size. Scripts
    /// leave most of it out.
    pub fn space(self, next: Self, script: bool) -> f32 {
        use Class::{Binary, Closing, Inner, Opening, Operator, Ordinary, Punctuation, Relation};
        let (space, in_scripts) = match (self, next) {
            (Ordinary | Closing, Operator)
            | (Operator, Ordinary | Operator)
            | (Inner, Operator) => (3.0, true),
            (Ordinary | Closing | Inner, Binary)
            | (Binary, Ordinary | Operator | Opening | Inner) => (4.0, false),
            (Ordinary | Operator | Closing | Inner, Relation)
            | (Relation, Ordinary | Operator | Opening | Inner) => (5.0, false),
            (Ordinary | Operator | Closing, Inner)
            | (Inner, Ordinary | Opening | Punctuation | Inner) => (3.0, false),
            (Punctuation, next) if next != Binary => (3.0, false),
            _ => (0.0, true),
        };
        if script && !in_scripts { 0.0 } else { space }
    }
}

/// Width of a space character as a fraction of the font size.
pub(crate) fn space_width(c: char) -> Option<f32> {
    Some(match c {
        '\u{2002}' => 1.0 / 2.0,
        '\u{2003}' | '\u{3000}' => 1.0,
        '\u{2004}' => 1.0 / 3.0,
        ' ' | '\u{A0}' | '\u{2005}' | '\u{2008}' => 1.0 / 4.0,
        '\u{2006}' | '\u{2009}' | '\u{202F}' => 1.0 / 6.0,
        '\u{2007}' => 1.0 / 2.0,
        '\u{200A}' => 1.0 / 18.0,
        '\u{205F}' => 4.0 / 18.0,
        '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' => 0.0,
        c if c.is_whitespace() || c.is_control() => 0.0,
        _ => return None,
    })
}

/// The character to draw for one that people type in formulas.
pub(crate) fn typeset(c: char) -> char {
    match c {
        '-' => '\u{2212}',
        '*' => '\u{2217}',
        '\'' => '\u{2032}',
        // Editors insert the East Asian brackets for the mathematical ones.
        '\u{3008}' | '\u{2329}' => '\u{27E8}',
        '\u{3009}' | '\u{232A}' => '\u{27E9}',
        c => c,
    }
}

/// The combining form of an accent.
pub(crate) fn combining(c: char) -> char {
    match c {
        '`' => '\u{300}',
        '\u{B4}' => '\u{301}',
        '^' | '\u{2C6}' => '\u{302}',
        '~' | '\u{2DC}' => '\u{303}',
        '\u{AF}' | '\u{203E}' | '\u{304}' => '\u{305}',
        '\u{2D8}' => '\u{306}',
        '.' | '\u{2D9}' => '\u{307}',
        '\u{A8}' => '\u{308}',
        '\u{2DA}' => '\u{30A}',
        '\u{2C7}' => '\u{30C}',
        '\u{2190}' => '\u{20D6}',
        '\u{2192}' => '\u{20D7}',
        '\u{2194}' => '\u{20E1}',
        '\u{5F}' => '\u{332}',
        c => c,
    }
}

/// The accent as a character of its own, for fonts without the other form.
pub(crate) fn spacing(c: char) -> Option<char> {
    Some(match c {
        '\u{300}' => '`',
        '\u{301}' => '\u{B4}',
        '\u{302}' => '\u{2C6}',
        '\u{303}' => '\u{2DC}',
        '\u{306}' => '\u{2D8}',
        '\u{307}' => '\u{2D9}',
        '\u{308}' => '\u{A8}',
        '\u{30A}' => '\u{2DA}',
        '\u{30C}' => '\u{2C7}',
        '\u{20D6}' => '\u{2190}',
        '\u{20D7}' => '\u{2192}',
        '\u{20E1}' => '\u{2194}',
        _ => return None,
    })
}

/// The mathematical alphanumeric symbol for a letter or digit, if the style
/// has one of its own.
pub(crate) fn styled(c: char, style: MathStyle) -> Option<char> {
    use MathAlphabet::{DoubleStruck, Fraktur, Monospace, Roman, SansSerif, Script};
    let MathStyle {
        alphabet,
        bold,
        italic,
    } = style;
    let at = |base: u32, offset: u32| char::from_u32(base + offset);
    match c {
        'A'..='Z' | 'a'..='z' => {
            // Letters that Unicode had before the rest of their alphabet.
            let older = match (alphabet, bold, c) {
                (Roman, false, 'h') if italic => 'ℎ',
                (Script, false, 'B') => 'ℬ',
                (Script, false, 'E') => 'ℰ',
                (Script, false, 'F') => 'ℱ',
                (Script, false, 'H') => 'ℋ',
                (Script, false, 'I') => 'ℐ',
                (Script, false, 'L') => 'ℒ',
                (Script, false, 'M') => 'ℳ',
                (Script, false, 'R') => 'ℛ',
                (Script, false, 'e') => 'ℯ',
                (Script, false, 'g') => 'ℊ',
                (Script, false, 'o') => 'ℴ',
                (Fraktur, false, 'C') => 'ℭ',
                (Fraktur, false, 'H') => 'ℌ',
                (Fraktur, false, 'I') => 'ℑ',
                (Fraktur, false, 'R') => 'ℜ',
                (Fraktur, false, 'Z') => 'ℨ',
                (DoubleStruck, _, 'C') => 'ℂ',
                (DoubleStruck, _, 'H') => 'ℍ',
                (DoubleStruck, _, 'N') => 'ℕ',
                (DoubleStruck, _, 'P') => 'ℙ',
                (DoubleStruck, _, 'Q') => 'ℚ',
                (DoubleStruck, _, 'R') => 'ℝ',
                (DoubleStruck, _, 'Z') => 'ℤ',
                _ => '\0',
            };
            if older != '\0' {
                return Some(older);
            }
            let base = match (alphabet, bold, italic) {
                (Roman, false, false) => return None,
                (Roman, true, false) => 0x1D400,
                (Roman, false, true) => 0x1D434,
                (Roman, true, true) => 0x1D468,
                (Script, false, _) => 0x1D49C,
                (Script, true, _) => 0x1D4D0,
                (Fraktur, false, _) => 0x1D504,
                (Fraktur, true, _) => 0x1D56C,
                (DoubleStruck, ..) => 0x1D538,
                (SansSerif, false, false) => 0x1D5A0,
                (SansSerif, true, false) => 0x1D5D4,
                (SansSerif, false, true) => 0x1D608,
                (SansSerif, true, true) => 0x1D63C,
                (Monospace, ..) => 0x1D670,
            };
            let offset = match c {
                'A'..='Z' => u32::from(c) - u32::from('A'),
                _ => u32::from(c) - u32::from('a') + 26,
            };
            at(base, offset)
        }
        '0'..='9' => {
            let base = match (alphabet, bold) {
                (DoubleStruck, _) => 0x1D7D8,
                (SansSerif, false) => 0x1D7E2,
                (SansSerif, true) => 0x1D7EC,
                (Monospace, _) => 0x1D7F6,
                (_, true) => 0x1D7CE,
                (_, false) => return None,
            };
            at(base, u32::from(c) - u32::from('0'))
        }
        'ı' if italic && !bold => Some('\u{1D6A4}'),
        'ȷ' if italic && !bold => Some('\u{1D6A5}'),
        _ => {
            let offset = match u32::from(c) {
                code @ (0x391..=0x3A1 | 0x3A3..=0x3A9) => code - 0x391,
                0x3F4 => 17,
                code @ 0x3B1..=0x3C9 => code - 0x3B1 + 26,
                0x3F5 => 52,
                0x3D1 => 53,
                0x3F0 => 54,
                0x3D5 => 55,
                0x3F1 => 56,
                0x3D6 => 57,
                _ => return None,
            };
            let base = match (alphabet, bold, italic) {
                (SansSerif, true, true) => 0x1D790,
                (SansSerif, true, false) => 0x1D756,
                (_, true, true) => 0x1D71C,
                (_, true, false) => 0x1D6A8,
                (_, false, true) => 0x1D6E2,
                (_, false, false) => return None,
            };
            at(base, offset)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_have_styled_forms() {
        let form = |c, alphabet, bold, italic| {
            let style = MathStyle {
                alphabet,
                bold,
                italic,
            };
            styled(c, style)
        };
        let roman = MathAlphabet::Roman;
        assert_eq!(form('x', roman, false, true), Some('𝑥'));
        assert_eq!(form('h', roman, false, true), Some('ℎ'));
        assert_eq!(form('x', roman, false, false), None);
        assert_eq!(form('Z', roman, true, true), Some('𝒁'));
        assert_eq!(form('ω', roman, false, true), Some('𝜔'));
        assert_eq!(form('Ω', roman, false, true), Some('𝛺'));
        assert_eq!(form('ϕ', roman, true, true), Some('𝝓'));
        assert_eq!(form('7', roman, true, true), Some('𝟕'));
        let double = MathAlphabet::DoubleStruck;
        assert_eq!(form('E', double, false, true), Some('𝔼'));
        assert_eq!(form('R', double, false, true), Some('ℝ'));
        assert_eq!(form('ж', roman, false, true), None);
    }

    #[test]
    fn signs_have_the_right_role() {
        for (signs, class) in [
            ("+−±×÷∙⋅∘∧∪⊕", Class::Binary),
            ("=<>≤≠≈∼≡∈⊂→⇒:∣⊢⊥", Class::Relation),
            ("([{⟨⌈⟦", Class::Opening),
            (")]}⟩⌋⟧!", Class::Closing),
            ("∑∫∏⋃∮", Class::Operator),
            ("xπ5∞∂∇∅%/|", Class::Ordinary),
        ] {
            for sign in signs.chars() {
                assert_eq!(Class::of(sign), class, "{sign}");
            }
        }
    }
}
