//! How list items, pages and notes write their numbers.
//!
//! The alphabets come from LibreOffice's `defaultnumberingprovider.cxx` and
//! `bullet.h` in `i18npool` (MPL-2.0).

/// Text of a number, as in `ST_NumberFormat` of ECMA-376.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NumberFormat {
    /// 1, 2, 3.
    #[default]
    Decimal,
    /// 01, 02, 03.
    DecimalZero,
    /// The same with this many digits, such as 001, 002, 003.
    DecimalZeros(u8),
    /// - 1 -, - 2 -, - 3 -.
    DecimalInDash,
    /// 1, 2, 3 in the width of an ideograph.
    DecimalFullWidth,
    /// 1, 2, 3 in circles.
    DecimalInCircle,
    /// 1., 2., 3. in the width of an ideograph.
    DecimalWithStop,
    /// (1), (2), (3) in the width of an ideograph.
    DecimalInParentheses,
    /// Base 16.
    Hexadecimal,
    /// a, b, c.
    LowerLetter,
    /// A, B, C.
    UpperLetter,
    /// i, ii, iii.
    LowerRoman,
    /// I, II, III.
    UpperRoman,
    /// 1st, 2nd, 3rd.
    Ordinal,
    /// One, Two, Three.
    CardinalText,
    /// First, Second, Third.
    OrdinalText,
    /// *, †, ‡, §, **.
    Chicago,
    /// а, б, в.
    LowerRussian,
    /// А, Б, В.
    UpperRussian,
    /// Hebrew letters with the values of numerals.
    HebrewNumeral,
    /// Hebrew letters in the order of the alphabet.
    HebrewLetter,
    /// Arabic letters in the order of the alphabet.
    ArabicLetter,
    /// Arabic letters in abjad order.
    ArabicAbjad,
    /// Thai letters.
    ThaiLetter,
    /// Thai digits.
    ThaiDigit,
    /// Devanagari consonants.
    HindiConsonant,
    /// Devanagari vowels.
    HindiVowel,
    /// Devanagari digits.
    HindiDigit,
    /// Heavenly stems.
    Stem,
    /// Earthly branches.
    Branch,
    /// Pairs of a stem and a branch.
    StemAndBranch,
    /// Ideographs in circles.
    IdeographInCircle,
    /// Chinese or Japanese digits, one for each decimal digit.
    IdeographDigit,
    /// Chinese numerals: 一百零五.
    ChineseCounting,
    /// Japanese numerals: 百五.
    JapaneseCounting,
    /// Formal numerals in simplified Chinese.
    ChineseLegal,
    /// Formal numerals in traditional Chinese.
    TaiwaneseLegal,
    /// Formal Japanese numerals.
    JapaneseLegal,
    /// Korean digits, one for each decimal digit.
    KoreanDigit,
    /// Sino-Korean numerals.
    KoreanCounting,
    /// Native Korean numerals.
    KoreanLegal,
    /// Korean syllables.
    KoreanSyllable,
    /// Korean consonants.
    KoreanConsonant,
    /// Katakana in the order of the syllabary.
    Aiueo,
    /// The same in half the width.
    AiueoHalfWidth,
    /// Katakana in the order of the iroha poem.
    Iroha,
    /// The same in half the width.
    IrohaHalfWidth,
    /// Fixed text.
    Bullet,
    /// No number.
    None,
}

const RUSSIAN: &str = "абвгдежзиклмнопрстуфхцчшщыэюя";
const HEBREW: &str = "אבגדהוזחטיכלמנסעפצקרשת";
const ARABIC: &str = "أبتثجحخدذرزسشصضطظعغفقكلمنهوى";
const ABJAD: &str = "ابجدهوزحطيكلمنسعفصقرشتثخذضظغ";
const THAI: &str = "กขคงจฉชซฌญฎฏฐฑฒณดตถทธนบปผฝพฟภมยรลวศษสหฬอฮ";
const HINDI_CONSONANTS: &str = "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसह";
const HINDI_VOWELS: &str = "अआइईउऊऋऌऍऎएऐऑऒओऔ";
const STEMS: &str = "甲乙丙丁戊己庚辛壬癸";
const BRANCHES: &str = "子丑寅卯辰巳午未申酉戌亥";
const SYLLABLES: &str = "가나다라마바사아자차카타파하";
const CONSONANTS: &str = "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ";
const AIUEO: &str =
    "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン";
const AIUEO_HALF: &str = "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜｦﾝ";
const IROHA: &str = "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセスン";
const IROHA_HALF: &str = "ｲﾛﾊﾆﾎﾍﾄﾁﾘﾇﾙｦﾜｶﾖﾀﾚｿﾂﾈﾅﾗﾑｳヰﾉｵｸﾔﾏｹﾌｺｴﾃｱｻｷﾕﾒﾐｼヱﾋﾓｾｽﾝ";

impl NumberFormat {
    /// The format with a number in Word's binary format and in RTF (`MSONFC` in
    /// MS-OSHARED 2.2.1.3).
    pub fn of_word(number: u16) -> Option<Self> {
        Some(match number {
            0 | 15 => Self::Decimal,
            1 => Self::UpperRoman,
            2 => Self::LowerRoman,
            3 => Self::UpperLetter,
            4 => Self::LowerLetter,
            5 => Self::Ordinal,
            6 => Self::CardinalText,
            7 => Self::OrdinalText,
            8 => Self::Hexadecimal,
            9 => Self::Chicago,
            10 | 17 | 36 | 44 => Self::IdeographDigit,
            11 => Self::JapaneseCounting,
            12 => Self::AiueoHalfWidth,
            13 => Self::IrohaHalfWidth,
            14 | 19 => Self::DecimalFullWidth,
            16 => Self::JapaneseLegal,
            18 | 28 => Self::DecimalInCircle,
            20 => Self::Aiueo,
            21 => Self::Iroha,
            22 => Self::DecimalZero,
            23 => Self::Bullet,
            24 => Self::KoreanSyllable,
            25 => Self::KoreanConsonant,
            26 => Self::DecimalWithStop,
            27 => Self::DecimalInParentheses,
            29 => Self::IdeographInCircle,
            30 => Self::Stem,
            31 => Self::Branch,
            32 => Self::StemAndBranch,
            33 | 35 | 37 | 39 => Self::ChineseCounting,
            34 => Self::TaiwaneseLegal,
            38 => Self::ChineseLegal,
            41 => Self::KoreanDigit,
            42 => Self::KoreanCounting,
            43 => Self::KoreanLegal,
            45 => Self::HebrewNumeral,
            46 => Self::ArabicLetter,
            47 => Self::HebrewLetter,
            48 => Self::ArabicAbjad,
            // The names in the standard are the wrong way round.
            49 => Self::HindiConsonant,
            50 => Self::HindiVowel,
            51 => Self::HindiDigit,
            53 => Self::ThaiLetter,
            54 => Self::ThaiDigit,
            57 => Self::DecimalInDash,
            58 => Self::LowerRussian,
            59 => Self::UpperRussian,
            255 => Self::None,
            _ => return None,
        })
    }

    /// Writes a number.
    pub fn format(self, value: u32) -> String {
        let letters = |alphabet: &str| nth_letter(alphabet, value, true);
        let cycle = |alphabet: &str| nth_letter(alphabet, value, false);
        // A character of a consecutive range that ends with `count`.
        let symbol = |first: u32, count: u32| match value {
            1.. if value <= count => char::from_u32(first + value - 1).map(String::from),
            _ => None,
        };
        let text = match self {
            Self::Decimal => None,
            Self::DecimalZero => Some(format!("{value:02}")),
            Self::DecimalZeros(digits) => Some(format!(
                "{value:0width$}",
                width = usize::from(digits.min(9))
            )),
            Self::DecimalInDash => Some(format!("- {value} -")),
            Self::DecimalFullWidth => Some(digits(value, '０')),
            Self::DecimalInCircle => match value {
                ..=20 => symbol(0x2460, 20),
                21..=35 => char::from_u32(0x3251 + value - 21).map(String::from),
                36..=50 => char::from_u32(0x32B1 + value - 36).map(String::from),
                _ => None,
            },
            Self::DecimalWithStop => symbol(0x2488, 20),
            Self::DecimalInParentheses => symbol(0x2474, 20),
            Self::Hexadecimal => Some(format!("{value:X}")),
            Self::LowerLetter => letters("abcdefghijklmnopqrstuvwxyz"),
            Self::UpperLetter => letters("ABCDEFGHIJKLMNOPQRSTUVWXYZ"),
            Self::LowerRoman => roman(value).map(|text| text.to_ascii_lowercase()),
            Self::UpperRoman => roman(value),
            Self::Ordinal => Some(ordinal(value)),
            Self::CardinalText => Some(capitalized(&english(value, false))),
            Self::OrdinalText => Some(capitalized(&english(value, true))),
            Self::Chicago => letters("*†‡§"),
            Self::LowerRussian => letters(RUSSIAN),
            Self::UpperRussian => letters(RUSSIAN).map(|text| text.to_uppercase()),
            Self::HebrewNumeral => hebrew(value),
            Self::HebrewLetter => letters(HEBREW),
            Self::ArabicLetter => letters(ARABIC),
            Self::ArabicAbjad => letters(ABJAD),
            Self::ThaiLetter => letters(THAI),
            Self::ThaiDigit => Some(digits(value, '๐')),
            Self::HindiConsonant => letters(HINDI_CONSONANTS),
            Self::HindiVowel => letters(HINDI_VOWELS),
            Self::HindiDigit => Some(digits(value, '०')),
            Self::Stem => (value <= 10).then(|| cycle(STEMS)).flatten(),
            Self::Branch => (value <= 12).then(|| cycle(BRANCHES)).flatten(),
            Self::StemAndBranch => cycle(STEMS)
                .zip(cycle(BRANCHES))
                .map(|(stem, branch)| stem + &branch),
            Self::IdeographInCircle => symbol(0x3280, 10),
            Self::IdeographDigit => Some(spelled(value, "〇一二三四五六七八九")),
            Self::ChineseCounting => CHINESE.write(value),
            Self::JapaneseCounting => JAPANESE.write(value),
            Self::ChineseLegal => CHINESE_LEGAL.write(value),
            Self::TaiwaneseLegal => TAIWANESE_LEGAL.write(value),
            Self::JapaneseLegal => JAPANESE_LEGAL.write(value),
            Self::KoreanDigit => Some(spelled(value, "영일이삼사오육칠팔구")),
            Self::KoreanCounting => KOREAN.write(value),
            Self::KoreanLegal => native_korean(value).or_else(|| KOREAN.write(value)),
            Self::KoreanSyllable => cycle(SYLLABLES),
            Self::KoreanConsonant => cycle(CONSONANTS),
            Self::Aiueo => cycle(AIUEO),
            Self::AiueoHalfWidth => cycle(AIUEO_HALF),
            Self::Iroha => cycle(IROHA),
            Self::IrohaHalfWidth => cycle(IROHA_HALF),
            Self::Bullet | Self::None => Some(String::new()),
        };
        text.unwrap_or_else(|| value.to_string())
    }
}

/// A letter for the number: after the last one the first again, twice if
/// `repeat` is set, then three times and so on, as Word counts.
fn nth_letter(alphabet: &str, value: u32, repeat: bool) -> Option<String> {
    let index = value.checked_sub(1)? as usize;
    let count = alphabet.chars().count();
    let letter = alphabet.chars().nth(index % count)?.to_string();
    // Word repeats a letter at most 30 times.
    let times = if repeat { index / count % 30 + 1 } else { 1 };
    Some(letter.repeat(times))
}

/// Decimal digits in a script whose digits follow `zero`.
fn digits(value: u32, zero: char) -> String {
    let digit = |c: char| {
        let digit = u32::from(c) - u32::from('0');
        char::from_u32(u32::from(zero) + digit).unwrap_or(c)
    };
    value.to_string().chars().map(digit).collect()
}

/// Decimal digits by name, from zero to nine.
fn spelled(value: u32, names: &str) -> String {
    let digit = |c: char| names.chars().nth(c.to_digit(10)? as usize);
    value.to_string().chars().filter_map(digit).collect()
}

fn roman(mut value: u32) -> Option<String> {
    const NUMERALS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if value == 0 || value > 32_767 {
        return None;
    }
    let mut out = String::new();
    for (amount, numeral) in NUMERALS {
        while value >= amount {
            out.push_str(numeral);
            value -= amount;
        }
    }
    Some(out)
}

fn hebrew(value: u32) -> Option<String> {
    let mut rest = Some(value).filter(|value| (1..1000).contains(value))?;
    let mut out = String::new();
    // The names of God are avoided, so 15 is 9 + 6 and 16 is 9 + 7.
    let special = matches!(rest % 100, 15 | 16);
    for (letter, index) in HEBREW.chars().rev().zip((0..22u32).rev()) {
        let amount = 10u32.pow(index / 9) * (index % 9 + 1);
        if special && index == 9 {
            continue;
        }
        while rest >= amount {
            out.push(letter);
            rest -= amount;
        }
    }
    Some(out)
}

fn ordinal(value: u32) -> String {
    let suffix = match (value % 10, value % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{value}{suffix}")
}

/// A number in English words.
fn english(value: u32, ordinal: bool) -> String {
    const SMALL: [(&str, &str); 20] = [
        ("zero", "zeroth"),
        ("one", "first"),
        ("two", "second"),
        ("three", "third"),
        ("four", "fourth"),
        ("five", "fifth"),
        ("six", "sixth"),
        ("seven", "seventh"),
        ("eight", "eighth"),
        ("nine", "ninth"),
        ("ten", "tenth"),
        ("eleven", "eleventh"),
        ("twelve", "twelfth"),
        ("thirteen", "thirteenth"),
        ("fourteen", "fourteenth"),
        ("fifteen", "fifteenth"),
        ("sixteen", "sixteenth"),
        ("seventeen", "seventeenth"),
        ("eighteen", "eighteenth"),
        ("nineteen", "nineteenth"),
    ];
    const TENS: [&str; 10] = [
        "", "", "twen", "thir", "for", "fif", "six", "seven", "eigh", "nine",
    ];
    let end = |plain: &str| format!("{plain}{}", if ordinal { "th" } else { "" });
    if let Some((plain, ordered)) = SMALL.get(value as usize) {
        return if ordinal { *ordered } else { *plain }.to_owned();
    }
    if value < 100 {
        let tens = TENS[value as usize / 10];
        return match (value % 10, ordinal) {
            (0, false) => format!("{tens}ty"),
            (0, true) => format!("{tens}tieth"),
            (rest, _) => format!("{tens}ty-{}", english(rest, ordinal)),
        };
    }
    let (unit, name) = match value {
        ..1_000 => (100, "hundred"),
        1_000..1_000_000 => (1_000, "thousand"),
        1_000_000..1_000_000_000 => (1_000_000, "million"),
        _ => (1_000_000_000, "billion"),
    };
    let head = format!("{} {name}", english(value / unit, false));
    match value % unit {
        0 => end(&head),
        rest => format!("{head} {}", english(rest, ordinal)),
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().into_iter().flat_map(char::to_uppercase);
    first.chain(chars).collect()
}

/// Native Korean numerals, which end at 99.
fn native_korean(value: u32) -> Option<String> {
    const TENS: [&str; 10] = [
        "", "열", "스물", "서른", "마흔", "쉰", "예순", "일흔", "여든", "아흔",
    ];
    const ONES: [&str; 10] = [
        "", "하나", "둘", "셋", "넷", "다섯", "여섯", "일곱", "여덟", "아홉",
    ];
    let digits = (1..100).contains(&value).then_some(value as usize)?;
    Some(format!("{}{}", TENS[digits / 10], ONES[digits % 10]))
}

/// Numerals that name each power of ten.
struct Numerals {
    /// Zero to nine.
    digits: &'static str,
    /// Ten, a hundred, a thousand, and ten thousand.
    units: &'static str,
    /// Whether a unit alone means one of it: for ten at the start of the
    /// number, and for every unit below ten thousand.
    omits_one: [bool; 2],
    /// Whether digits left out in the middle leave one zero.
    marks_gaps: bool,
}

const CHINESE: Numerals = Numerals {
    digits: "零一二三四五六七八九",
    units: "十百千万",
    omits_one: [true, false],
    marks_gaps: true,
};
const JAPANESE: Numerals = Numerals {
    digits: "〇一二三四五六七八九",
    units: "十百千万",
    omits_one: [true, true],
    marks_gaps: false,
};
const CHINESE_LEGAL: Numerals = Numerals {
    digits: "零壹贰叁肆伍陆柒捌玖",
    units: "拾佰仟萬",
    omits_one: [false, false],
    marks_gaps: true,
};
const TAIWANESE_LEGAL: Numerals = Numerals {
    digits: "零壹貳參肆伍陸柒捌玖",
    units: "拾佰仟萬",
    omits_one: [false, false],
    marks_gaps: true,
};
const JAPANESE_LEGAL: Numerals = Numerals {
    digits: "〇壱弐参四伍六七八九",
    units: "拾百阡萬",
    omits_one: [false, false],
    marks_gaps: false,
};
const KOREAN: Numerals = Numerals {
    digits: "영일이삼사오육칠팔구",
    units: "십백천만",
    omits_one: [true, true],
    marks_gaps: false,
};

impl Numerals {
    /// Writes a number below a hundred million.
    fn write(&self, value: u32) -> Option<String> {
        let digit = |value: u32| self.digits.chars().nth(value as usize);
        let unit = |power: usize| self.units.chars().nth(power - 1);
        if value == 0 {
            return digit(0).map(String::from);
        }
        if value >= 100_000_000 {
            return None;
        }
        let mut out = String::new();
        let mut gap = false;
        for power in (0..8).rev() {
            let part = value / 10u32.pow(power) % 10;
            let place = power as usize % 4;
            if part == 0 {
                gap = !out.is_empty();
            } else {
                if gap && self.marks_gaps {
                    out.extend(digit(0));
                }
                gap = false;
                let [first_ten, every] = self.omits_one;
                let omitted =
                    part == 1 && place > 0 && (every || first_ten && place == 1 && out.is_empty());
                if !omitted {
                    out.extend(digit(part));
                }
                if place > 0 {
                    out.extend(unit(place));
                }
            }
            if power == 4 && !out.is_empty() {
                out.extend(unit(4));
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::NumberFormat::*;

    #[test]
    fn numbers_are_written_as_word_does() {
        let cases = [
            (UpperRoman, 1994, "MCMXCIV"),
            (UpperLetter, 26, "Z"),
            (LowerLetter, 28, "bb"),
            (DecimalZero, 7, "07"),
            (Ordinal, 112, "112th"),
            (Ordinal, 22, "22nd"),
            (CardinalText, 43, "Forty-three"),
            (OrdinalText, 120, "One hundred twentieth"),
            (OrdinalText, 85, "Eighty-fifth"),
            (Chicago, 6, "††"),
            (HebrewNumeral, 116, "קטז"),
            (HebrewNumeral, 743, "תשמג"),
            (HebrewLetter, 11, "כ"),
            (DecimalInCircle, 21, "㉑"),
            (DecimalInCircle, 51, "51"),
            (Stem, 11, "11"),
            (StemAndBranch, 13, "丙子"),
            (IdeographDigit, 105, "一〇五"),
            (ChineseCounting, 12, "十二"),
            (ChineseCounting, 110, "一百一十"),
            (ChineseCounting, 10_005, "一万零五"),
            (ChineseCounting, 1_005, "一千零五"),
            (JapaneseCounting, 1_105, "千百五"),
            (TaiwaneseLegal, 10, "壹拾"),
            (KoreanCounting, 21, "이십일"),
            (KoreanLegal, 21, "스물하나"),
            (DecimalFullWidth, 30, "３０"),
        ];
        for (format, value, expected) in cases {
            assert_eq!(format.format(value), expected, "{format:?} {value}");
        }
    }
}
