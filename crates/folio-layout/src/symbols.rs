//! Unicode for the characters of symbol fonts.
//!
//! Such fonts have pictures at Latin or private-use codes. The table of Symbol
//! follows Adobe's list at unicode.org (`VENDORS/ADOBE/symbol.txt`), with
//! public characters in place of its private ones. The other tables follow
//! the lists at `alanwood.net/demos`, and that of Dingbats Adobe's list
//! (`zdingbat.txt`), except that the hollow arrows 0xF5 and
//! 0xF6 of Wingdings have the directions their glyph names give.

/// Fonts whose characters are pictures.
#[derive(Clone, Copy)]
pub(crate) enum SymbolFont {
    Symbol,
    Wingdings,
    Wingdings2,
    Wingdings3,
    Webdings,
    /// Named Monotype Sorts in older documents.
    Dingbats,
}

impl SymbolFont {
    pub fn of(family: &str) -> Option<Self> {
        match family.to_ascii_lowercase().as_str() {
            "symbol" => Some(Self::Symbol),
            "wingdings" => Some(Self::Wingdings),
            "wingdings 2" => Some(Self::Wingdings2),
            "wingdings 3" => Some(Self::Wingdings3),
            "webdings" => Some(Self::Webdings),
            "monotype sorts" | "zapfdingbats" | "zapf dingbats" | "itc zapf dingbats" => {
                Some(Self::Dingbats)
            }
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Symbol => "Symbol",
            Self::Wingdings => "Wingdings",
            Self::Wingdings2 => "Wingdings 2",
            Self::Wingdings3 => "Wingdings 3",
            Self::Webdings => "Webdings",
            Self::Dingbats => "Zapf Dingbats",
        }
    }

    /// The code in such a font that a character stands for.
    pub fn code(c: char) -> Option<u8> {
        match u32::from(c) {
            code @ 0xF020..=0xF0FF => Some((code - 0xF000) as u8),
            code @ 0x20..=0xFF => Some(code as u8),
            _ => None,
        }
    }

    pub fn to_unicode(self, code: u8) -> Option<char> {
        let table = match self {
            Self::Symbol => SYMBOL,
            Self::Wingdings => WINGDINGS,
            Self::Wingdings2 => WINGDINGS_2,
            Self::Wingdings3 => WINGDINGS_3,
            Self::Webdings => WEBDINGS,
            Self::Dingbats => DINGBATS,
        };
        let (first, characters) = table.iter().rfind(|(first, _)| *first <= code)?;
        characters.chars().nth(usize::from(code - first))
    }
}

/// A common character that looks like `c`, for when no font has `c`.
pub(crate) fn lookalike(c: char) -> Option<char> {
    LOOKALIKES
        .iter()
        .find(|(_, rare)| rare.contains(c))
        .map(|(common, _)| *common)
}

// Each entry has the code of its first character; the codes of the others
// follow.

const SYMBOL: &[(u8, &str)] = &[
    (
        0x20,
        " !∀#∃%&∋()∗+,−./0123456789:;<=>?≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_‾αβχδεφγηιϕκλμνοπθρστυϖωξψζ{|}∼",
    ),
    (
        0xA0,
        "€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓°±″≥×∝∂•÷≠≡≈…⏐⎯↵ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓◊⟨®©™∑⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪",
    ),
    (0xF1, "⟩∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭"),
];

const WINGDINGS: &[(u8, &str)] = &[
    (
        0x20,
        " 🖉✂✁👓🕭🕮🕯🕿✆🖂🖃📪📫📬📭📁📂📄🗏🗐🗄⌛🖮🖰🖲🖳🖴🖫🖬✇✍🖎✌👌👍👎☜☞☝☟🖐☺😐☹💣☠🏳🏱✈☼💧❄🕆✞🕈✠✡☪☯ॐ☸♈♉♊♋♌♍♎♏♐♑♒♓🙰🙵●🔾■□🞐❑❒⬧⧫◆❖⬥⌧⮹⌘🏵🏶🙶🙷",
    ),
    (
        0x80,
        "⓪①②③④⑤⑥⑦⑧⑨⑩⓿❶❷❸❹❺❻❼❽❾❿🙢🙠🙡🙣🙞🙜🙝🙟·•▪⚪🞆🞈◉◎🔿▪◻🟂✦★✶✴✹✵⯐⌖⟡⌑⯑✪✰🕐🕑🕒🕓🕔🕕🕖🕗🕘🕙🕚🕛⮰⮱⮲⮳⮴⮵⮶⮷🙪🙫🙕🙔🙗🙖🙐🙑🙒🙓⌫⌦⮘⮚⮙⮛⮈⮊⮉⮋🡨🡪🡩🡫🡬🡭🡯🡮🡸🡺🡹🡻🡼🡽🡿🡾⇦⇨⇧⇩⬄⇳⬁⬀⬃⬂🢬🢭🗶✔🗷🗹",
    ),
];

const WINGDINGS_2: &[(u8, &str)] = &[
    (0x20, " "),
    (
        0x22,
        "🖋🖌🖍✄✀🕾🕽🗅🗆🗇🗈🗉🗊🗋🗌🗍📋🗑🗔🖵🖶🖷🖸🖭🖯🖱🖒🖓🖘🖙🖚🖛👈👉🖜🖝🖞🖟🖠🖡👆👇🖢🖣🖑🗴✓🗵☑☒☒⮾⮿⦸⦸🙱🙴🙲🙳‽🙹🙺🙻🙦🙤🙥🙧🙚🙘🙙🙛⓪①②③④⑤⑥⑦⑧⑨⑩⓿❶❷❸❹❺❻❼❽❾❿",
    ),
    (
        0x80,
        "☉🌕☽☾⸿✝🕇🕜🕝🕞🕟🕠🕡🕢🕣🕤🕥🕦🕧🙨🙩•●⚫⬤🞅🞆🞇🞈🞊⦿◾■◼⬛⬜🞑🞒🞓🞔▣🞕🞖🞗⬩⬥◆◇🞚◈🞛🞜🞝⬪⬧⧫◊🞠◖◗⯊⯋◼⬥⬟⯂⬣⬢⯃⯄🞡🞢🞣🞤🞥🞦🞧🞨🞩🞪🞫🞬🞭🞮🞯🞰🞱🞲🞳🞴🞵🞶🞷🞸🞹🞺🞻🞼🞽🞾🞿🟀🟂🟄✦🟉★✶🟋✷🟏🟒✹🟃🟇✯🟍🟔⯌⯍※⁂",
    ),
];

const WINGDINGS_3: &[(u8, &str)] = &[
    (
        0x20,
        " ⭠⭢⭡⭣⭦⭧⭩⭨⭰⭲⭱⭳⭶⭸⭻⭽⭤⭥⭪⭬⭫⭭⭍⮠⮡⮢⮣⮤⮥⮦⮧⮐⮑⮒⮓⮀⮃⭾⭿⮄⮆⮅⮇⮏⮍⮎⮌⭮⭯⎋⌤⌃⌥⎵⍽⇪⮸🢠🢡🢢🢣🢤🢥🢦🢧🢨🢩🢪🢫←→↑↓↖↗↙↘🡘🡙▲▼△▽◄►◁▷◣◢◤◥🞀🞂🞁",
    ),
    (
        0x80,
        "🞃▲▼◀▶⮜⮞⮝⮟🠐🠒🠑🠓🠔🠖🠕🠗🠘🠚🠙🠛🠜🠞🠝🠟🠀🠂🠁🠃🠄🠆🠅🠇🠈🠊🠉🠋🠠🠢🠤🠦🠨🠪🠬🢜🢝🢞🢟🠮🠰🠲🠴🠶🠸🠺🠹🠻🢘🢚🢙🢛🠼🠾🠽🠿🡀🡂🡁🡃🡄🡆🡅🡇⮨⮩⮪⮫⮬⮭⮮⮯🡠🡢🡡🡣🡤🡥🡧🡦🡰🡲🡱🡳🡴🡵🡷🡶🢀🢂🢁🢃🢄🢅🢇🢆🢐🢒🢑🢓🢔🢖🢕🢗",
    ),
];

const WEBDINGS: &[(u8, &str)] = &[
    (
        0x20,
        " 🕷🕸🕲🕶🏆🎖🖇🗨🗩🗰🗱🌶🎗🙾🙼🗕🗖🗗⏴⏵⏶⏷⏪⏩⏮⏭⏸⏹⏺🗚🗳🛠🏗🏘🏙🏚🏜🏭🏛🏠🏖🏝🛣🔍🏔👁👂🏞🏕🛤🏟🛳🕬🕫🕨🔈🎔🎕🗬🙽🗭🗪🗫⮔✔🚲□🛡📦🛱■🚑🛈🛩🛰🟈🕴⚫🛥🚔🗘🗙❓🛲🚇🚍⛳🛇⊖🚭🗮|🗯🗲",
    ),
    (
        0x80,
        "🚹🚺🛉🛊🚼👽🏋⛷🏂🏌🏊🏄🏍🏎🚘🗠🛢💰🏷💳👪🗡🗢🗣✯🖄🖅🖃🖆🖹🖺🖻🕵🕰🖽🖾📋🗒🗓📖📚🗞🗟🗃🗂🖼🎭🎜🎘🎙🎧💿🎞📷🎟🎬📽📹📾📻🎚🎛📺💻🖥🖦🖧🕹🎮🕻🕼📟🖁🖀🖨🖩🖿🖪🗜🔒🔓🗝📥📤🕳🌣🌤🌥🌦☁🌧🌨🌩🌪🌬🌫🌜🌡🛋🛏🍽🍸🛎🛍Ⓟ♿🛆🖈🎓🗤🗥🗦🗧🛪🐿🐦🐟🐕🐈🙬🙮🙭🙯🗺🌍🌏🌎🕊",
    ),
];

const DINGBATS: &[(u8, &str)] = &[
    (
        0x20,
        " ✁✂✃✄☎✆✇✈✉☛☞✌✍✎✏✐✑✒✓✔✕✖✗✘✙✚✛✜✝✞✟✠✡✢✣✤✥✦✧★✩✪✫✬✭✮✯✰✱✲✳✴✵✶✷✸✹✺✻✼✽✾✿❀❁❂❃❄❅❆❇❈❉❊❋●❍■❏❐❑❒▲▼◆❖◗❘❙❚❛❜❝❞",
    ),
    (0x80, "❨❩❪❫❬❭❮❯❰❱❲❳❴❵"),
    (
        0xA1,
        "❡❢❣❤❥❦❧♣♦♥♠①②③④⑤⑥⑦⑧⑨⑩❶❷❸❹❺❻❼❽❾❿➀➁➂➃➄➅➆➇➈➉➊➋➌➍➎➏➐➑➒➓➔→↔↕➘➙➚➛➜➝➞➟➠➡➢➣➤➥➦➧➨➩➪➫➬➭➮➯",
    ),
    (0xF1, "➱➲➳➴➵➶➷➸➹➺➻➼➽➾"),
];

/// Common characters, each with rarer ones that look like it.
const LOOKALIKES: &[(char, &str)] = &[
    ('➢', "⮚"),
    ('➲', "⮊"),
    ('❐', "🞐"),
    ('❍', "🔾🔿"),
    ('○', "⚪🞅🞆"),
    ('◎', "🞈🞊"),
    ('❀', "🏵"),
    ('✿', "🏶"),
    ('❝', "🙶"),
    ('❞', "🙷"),
    ('▭', "🢬"),
    ('▫', "🢭🞑"),
    ('✎', "🖉"),
    ('☎', "🕿🕾🕽🕻🕼🖀"),
    ('✉', "🖂🖃🖄🖅🖆"),
    ('&', "🙵🙴"),
    ('▲', "🟂🟀🟃"),
    ('←', "⮘⮈🡨🡸⭠⭰⭪⮠⮢⮤⮦⮀⮃⮄🢠🢢🢤🢦🢨🢪⮜🠐🠔🠘🠜🠀🠄🠈🠠🠤🠨🠬🠰🠴🠸🢘🠼🡀🡄⮨⮪⮬⮮🡠🡰🢀🢐🢔"),
    ('→', "🡪🡺⭢⭲⭬⮡⮣⮥⮧⮆🢡🢣🢥🢧🢩🢫⮞🠒🠖🠚🠞🠂🠆🠊🠢🠦🠪🠮🠲🠶🠺🢚🠾🡂🡆⮩⮫⮭⮯🡢🡲🢂🢒🢖"),
    ('↑', "⮙⮉🡩🡹⭡⭱⭻⭫⮅⮸⮝🠑🠕🠙🠝🠁🠅🠉🠹🢙🠽🡁🡅🡡🡱🢁🢑🢕"),
    ('↓', "⮛⮋🡫🡻⭣⭳⭽⭭⭍⮇⮟🠓🠗🠛🠟🠃🠇🠋🠻🢛🠿🡃🡇🡣🡳🢃🢓🢗"),
    ('↖', "🡬🡼⭦⭶🡤🡴🢄"),
    ('↗', "🡭🡽⭧🡥🡵🢅"),
    ('↙', "🡯🡿⭩🡧🡷🢇"),
    ('↘', "🡮🡾⭨⭸🡦🡶🢆"),
    ('✗', "🗶🗴"),
    ('☒', "🗷🗵🗳"),
    ('☑', "🗹"),
    ('✚', "🞡🞢🞣🞤🞥🞦🞧"),
    ('✖', "🞨🞩🞪🞫🞬🞭🞮🗙"),
    ('✱', "🞯🞰🞱🞲🞳🞴🞵🞶🞷🞸🞹🞺🞻🞼🞽🞾🞿"),
    ('✦', "🟄🟇⯌⯍🟈"),
    ('★', "🟉"),
    ('✶', "🟋🟍"),
    ('✴', "🟏"),
    ('✹', "🟒🟔"),
    ('↔', "⭤🡘"),
    ('↕', "⭥🡙"),
    ('↺', "⮏⮍⮎⮌⭯⮔"),
    ('↻', "⭮🗘"),
    ('⚡', "🗱🗲🌩"),
];
