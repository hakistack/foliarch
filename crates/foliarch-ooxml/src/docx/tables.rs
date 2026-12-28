//! Readers for the parts that body content refers to: styles, lists and
//! settings.

use std::collections::HashMap;

use foliarch_core::Twips;
use foliarch_core::word::{
    Alignment, FontClass, FontInfo, Hyphenation, LabelSuffix, LineSpacing, List, ListLevel,
    NumberFormat, PageEndHyphen, ParagraphProps, ParagraphSpace, RunProps, Settings, Style,
    StyleKind, Styles, TableFormat, TableProps, TableRegion,
};
use roxmltree::Node;

use super::props::{Context, FrameAttributes, alignment};
use super::xml::{attr, child, children, flag, integer, is_on, length, qualified_attr, val};

fn number(value: Option<&str>) -> Option<u32> {
    value.and_then(integer).and_then(|v| u32::try_from(v).ok())
}

/// Styles of a document without a part for them. Word then takes those of its
/// own template, here the one of Word 2024.
pub(super) fn template_styles() -> Styles {
    Styles {
        default_run: RunProps {
            font: Some("Aptos".into()),
            size: Some(Twips(240)),
            size_complex: Some(Twips(240)),
            ..Default::default()
        },
        default_paragraph: ParagraphProps {
            space_after: Some(ParagraphSpace::Fixed(Twips(160))),
            line_height: LineSpacing::Multiple(278).into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Character defaults of a document whose styles declare none or only some.
fn specification_defaults() -> RunProps {
    RunProps {
        font: Some("Times New Roman".into()),
        size: Some(Twips(200)),
        size_complex: Some(Twips(200)),
        ..Default::default()
    }
}

/// Reads the style table.
pub(super) fn styles(root: Node, ctx: &mut Context) -> Styles {
    let mut out = Styles {
        default_run: specification_defaults(),
        ..Default::default()
    };
    for n in children(root) {
        match n.tag_name().name() {
            "docDefaults" => {
                let defaults = |outer, inner| child(child(n, outer)?, inner);
                if let Some(props) = defaults("rPrDefault", "rPr") {
                    out.default_run = specification_defaults();
                    let props = ctx.run_props(props);
                    out.declares_size = props.size.is_some();
                    out.default_run.overlay(&props);
                }
                if let Some(props) = defaults("pPrDefault", "pPr") {
                    out.default_paragraph = ctx.paragraph_props(props);
                }
            }
            "style" => {
                let Some(id) = attr(n, "styleId") else {
                    continue;
                };
                let kind = match attr(n, "type") {
                    None | Some("paragraph") => StyleKind::Paragraph,
                    Some("character") => StyleKind::Character,
                    Some("table") => StyleKind::Table,
                    _ => continue,
                };
                let is_normal = || {
                    child(n, "name")
                        .and_then(val)
                        .is_some_and(|name| name == "Normal")
                };
                if attr(n, "default").is_some_and(|v| is_on(Some(v)))
                    || kind == StyleKind::Paragraph
                        && out.default_paragraph_style.is_none()
                        && is_normal()
                {
                    match kind {
                        StyleKind::Paragraph => out.default_paragraph_style = Some(id.into()),
                        StyleKind::Table => out.default_table_style = Some(id.into()),
                        StyleKind::Character => {}
                    }
                }
                if kind == StyleKind::Paragraph {
                    let frame = child(n, "pPr").and_then(|n| child(n, "framePr"));
                    let frame = frame.map(frame_attributes).unwrap_or_default();
                    let parent = child(n, "basedOn").and_then(val).map(Into::into);
                    ctx.frame_styles.insert(id.into(), (parent, frame));
                }
                out.by_id.insert(id.into(), style(n, kind, ctx));
            }
            _ => {}
        }
    }
    out
}

/// Attributes of `w:framePr`.
pub(super) fn frame_attributes(n: Node) -> FrameAttributes {
    let own = |a: roxmltree::Attribute| (a.name().to_owned(), a.value().to_owned());
    n.attributes().map(own).collect()
}

fn style(n: Node, kind: StyleKind, ctx: &mut Context) -> Style {
    let text = |name| child(n, name).and_then(val).map(str::to_owned);
    let mut paragraph = ParagraphProps::default();
    let mut run = RunProps::default();
    let mut table = TableProps::default();
    if let Some(props) = child(n, "pPr") {
        paragraph = ctx.paragraph_props(props);
    }
    if let Some(props) = child(n, "rPr") {
        run = ctx.run_props(props);
    }
    if let Some(props) = child(n, "tblPr") {
        table = ctx.table_props(props);
    }
    let mut regions = Vec::new();
    if kind == StyleKind::Table {
        let cell = child(n, "tcPr").map(|n| ctx.cell_props(n));
        regions.extend(cell.map(|cell| {
            let format = TableFormat {
                cell,
                ..Default::default()
            };
            (TableRegion::Whole, format)
        }));
        let own = children(n).filter(|n| n.tag_name().name() == "tblStylePr");
        for n in own {
            let Some(region) = attr(n, "type").and_then(table_region) else {
                continue;
            };
            let format = TableFormat {
                paragraph: child(n, "pPr")
                    .map_or_else(Default::default, |n| ctx.paragraph_props(n)),
                run: child(n, "rPr").map_or_else(Default::default, |n| ctx.run_props(n)),
                cell: child(n, "tcPr").map_or_else(Default::default, |n| ctx.cell_props(n)),
            };
            regions.push((region, format));
        }
    }
    Style {
        kind,
        name: text("name").unwrap_or_default(),
        based_on: text("basedOn"),
        paragraph,
        run,
        table,
        regions,
    }
}

fn table_region(name: &str) -> Option<TableRegion> {
    Some(match name {
        "wholeTable" => TableRegion::Whole,
        "band1Horz" => TableRegion::OddRows,
        "band2Horz" => TableRegion::EvenRows,
        "band1Vert" => TableRegion::OddColumns,
        "band2Vert" => TableRegion::EvenColumns,
        "firstRow" => TableRegion::FirstRow,
        "lastRow" => TableRegion::LastRow,
        "firstCol" => TableRegion::FirstColumn,
        "lastCol" => TableRegion::LastColumn,
        "nwCell" => TableRegion::TopStart,
        "neCell" => TableRegion::TopEnd,
        "swCell" => TableRegion::BottomStart,
        "seCell" => TableRegion::BottomEnd,
        _ => return None,
    })
}

/// A list definition while its links are unresolved.
#[derive(Default)]
struct AbstractList {
    levels: Vec<ListLevel>,
    /// Paragraph style that selects each level.
    level_styles: Vec<Option<String>>,
    style_link: Option<String>,
    num_style_link: Option<String>,
}

/// Levels that a list has at most.
const MAX_LEVELS: usize = 9;
/// Longest label that is read. Every list has a copy of it.
const MAX_LABEL: usize = 1024;

/// Reads the list table. A paragraph style that belongs to a list gets the
/// level that names it, which `styles` cannot know on its own.
pub(super) fn numbering(root: Node, styles: &mut Styles, ctx: &mut Context) -> HashMap<u32, List> {
    let mut definitions: HashMap<u32, AbstractList> = HashMap::new();
    for n in children(root).filter(|n| n.tag_name().name() == "abstractNum") {
        let Some(id) = number(attr(n, "abstractNumId")) else {
            continue;
        };
        let text = |name| child(n, name).and_then(val).map(str::to_owned);
        let mut list = AbstractList {
            style_link: text("styleLink"),
            num_style_link: text("numStyleLink"),
            ..Default::default()
        };
        for level in children(n).filter(|n| n.tag_name().name() == "lvl") {
            let index = number(attr(level, "ilvl")).map_or(list.levels.len(), |i| i as usize);
            if index >= MAX_LEVELS {
                continue;
            }
            while list.levels.len() <= index {
                // One that the file leaves out shows nothing.
                list.levels.push(ListLevel {
                    suffix: LabelSuffix::Nothing,
                    ..empty_level()
                });
                list.level_styles.push(None);
            }
            list.levels[index] = list_level(level, ctx);
            list.level_styles[index] = child(level, "pStyle").and_then(val).map(Into::into);
        }
        definitions.insert(id, list);
    }

    let mut lists = HashMap::new();
    let mut level_by_style = HashMap::new();
    for n in children(root).filter(|n| n.tag_name().name() == "num") {
        let reference = child(n, "abstractNumId").and_then(val);
        let (Some(id), Some(mut abstract_id)) = (number(attr(n, "numId")), number(reference))
        else {
            continue;
        };
        let link = definitions
            .get(&abstract_id)
            .and_then(|d| d.num_style_link.as_ref());
        if let Some(link) = link {
            let linked = definitions
                .iter()
                .find(|(_, d)| d.style_link.as_ref() == Some(link));
            abstract_id = linked.map_or(abstract_id, |(id, _)| *id);
        }
        let Some(definition) = definitions.get(&abstract_id) else {
            continue;
        };
        for (level, style) in definition.level_styles.iter().enumerate() {
            if let Some(style) = style {
                level_by_style.insert((id, style.clone()), level as u8);
            }
        }
        let mut list = List {
            abstract_id,
            levels: definition.levels.clone(),
            restarts: Vec::new(),
        };
        for n in children(n).filter(|n| n.tag_name().name() == "lvlOverride") {
            let index = number(attr(n, "ilvl")).unwrap_or(0);
            let Some(level) = list.levels.get_mut(index as usize) else {
                continue;
            };
            if let Some(replacement) = child(n, "lvl") {
                *level = list_level(replacement, ctx);
            }
            if let Some(start) = number(child(n, "startOverride").and_then(val)) {
                level.start = start;
                list.restarts.push(index as u8);
            }
        }
        lists.insert(id, list);
    }

    for (id, style) in &mut styles.by_id {
        let numbering = &mut style.paragraph.numbering;
        if let Some(num_id) = numbering.num_id
            && let Some(level) = level_by_style.get(&(num_id, id.clone()))
        {
            numbering.level = Some(*level);
        }
    }
    lists
}

fn empty_level() -> ListLevel {
    ListLevel {
        start: 0,
        format: NumberFormat::Decimal,
        text: String::new(),
        suffix: LabelSuffix::Tab,
        alignment: Alignment::Start,
        decimal: false,
        restart: None,
        // A level always sets the indent, which hides that of the style.
        paragraph: ParagraphProps {
            indent_start: Some(Twips::ZERO),
            first_line: Some(Twips::ZERO),
            ..Default::default()
        },
        run: RunProps::default(),
        picture: None,
    }
}

fn list_level(node: Node, ctx: &mut Context) -> ListLevel {
    let mut out = empty_level();
    for n in children(node) {
        match n.tag_name().name() {
            "start" => out.start = number(val(n)).unwrap_or(0),
            "numFmt" => out.format = number_format(val(n).unwrap_or("decimal"), ctx),
            "lvlText" => {
                let text = val(n).unwrap_or_default().chars();
                out.text = text.take(MAX_LABEL).collect();
            }
            "suff" => {
                out.suffix = match val(n) {
                    Some("space") => LabelSuffix::Space,
                    Some("nothing") => LabelSuffix::Nothing,
                    _ => LabelSuffix::Tab,
                }
            }
            "lvlJc" => out.alignment = val(n).map(alignment).unwrap_or_default(),
            "pPr" => {
                let props = ctx.paragraph_props(n);
                out.paragraph.overlay(&props);
            }
            "rPr" => out.run = ctx.run_props(n),
            "lvlPicBulletId" => out.picture = number(val(n)),
            "isLgl" => out.decimal = flag(n),
            "lvlRestart" => out.restart = number(val(n)).map(|v| v.min(9) as u8),
            _ => {}
        }
    }
    out
}

pub(super) fn number_format(value: &str, ctx: &mut Context) -> NumberFormat {
    let format = match value {
        "decimal" | "decimalHalfWidth" => NumberFormat::Decimal,
        "decimalZero" => NumberFormat::DecimalZero,
        "numberInDash" => NumberFormat::DecimalInDash,
        "decimalFullWidth" | "decimalFullWidth2" => NumberFormat::DecimalFullWidth,
        "decimalEnclosedCircle" | "decimalEnclosedCircleChinese" => NumberFormat::DecimalInCircle,
        "decimalEnclosedFullstop" => NumberFormat::DecimalWithStop,
        "decimalEnclosedParen" => NumberFormat::DecimalInParentheses,
        "hex" => NumberFormat::Hexadecimal,
        "lowerLetter" => NumberFormat::LowerLetter,
        "upperLetter" => NumberFormat::UpperLetter,
        "lowerRoman" => NumberFormat::LowerRoman,
        "upperRoman" => NumberFormat::UpperRoman,
        "ordinal" => NumberFormat::Ordinal,
        "cardinalText" => NumberFormat::CardinalText,
        "ordinalText" => NumberFormat::OrdinalText,
        "chicago" => NumberFormat::Chicago,
        "russianLower" => NumberFormat::LowerRussian,
        "russianUpper" => NumberFormat::UpperRussian,
        "hebrew1" => NumberFormat::HebrewNumeral,
        "hebrew2" => NumberFormat::HebrewLetter,
        "arabicAlpha" => NumberFormat::ArabicLetter,
        "arabicAbjad" => NumberFormat::ArabicAbjad,
        "thaiLetters" => NumberFormat::ThaiLetter,
        "thaiNumbers" => NumberFormat::ThaiDigit,
        // The names in the standard are the wrong way round.
        "hindiVowels" => NumberFormat::HindiConsonant,
        "hindiConsonants" => NumberFormat::HindiVowel,
        "hindiNumbers" => NumberFormat::HindiDigit,
        "ideographTraditional" => NumberFormat::Stem,
        "ideographZodiac" => NumberFormat::Branch,
        "ideographZodiacTraditional" => NumberFormat::StemAndBranch,
        "ideographEnclosedCircle" => NumberFormat::IdeographInCircle,
        "ideographDigital"
        | "japaneseDigitalTenThousand"
        | "taiwaneseDigital"
        | "koreanDigital2" => NumberFormat::IdeographDigit,
        "chineseCounting"
        | "chineseCountingThousand"
        | "taiwaneseCounting"
        | "taiwaneseCountingThousand" => NumberFormat::ChineseCounting,
        "japaneseCounting" => NumberFormat::JapaneseCounting,
        "chineseLegalSimplified" => NumberFormat::ChineseLegal,
        "ideographLegalTraditional" => NumberFormat::TaiwaneseLegal,
        "japaneseLegal" => NumberFormat::JapaneseLegal,
        "koreanDigital" => NumberFormat::KoreanDigit,
        "koreanCounting" => NumberFormat::KoreanCounting,
        "koreanLegal" => NumberFormat::KoreanLegal,
        "ganada" => NumberFormat::KoreanSyllable,
        "chosung" => NumberFormat::KoreanConsonant,
        "aiueoFullWidth" => NumberFormat::Aiueo,
        "aiueo" => NumberFormat::AiueoHalfWidth,
        "irohaFullWidth" => NumberFormat::Iroha,
        "iroha" => NumberFormat::IrohaHalfWidth,
        "bullet" => NumberFormat::Bullet,
        "none" => NumberFormat::None,
        other => {
            ctx.approximated(
                "docx.number-format",
                format!("number format {other} is written as decimal"),
            );
            NumberFormat::Decimal
        }
    };
    english_words(format, ctx);
    format
}

/// Reports number formats with words, which are only known in English.
pub(super) fn english_words(format: NumberFormat, ctx: &mut Context) {
    use NumberFormat::{CardinalText, Ordinal, OrdinalText};
    if matches!(format, Ordinal | CardinalText | OrdinalText) && !ctx.is_english {
        ctx.approximated(
            "docx.number-format",
            format!("number format {format:?} is written in English"),
        );
    }
}

/// Reads the font table.
pub(super) fn fonts(root: Node) -> HashMap<String, FontInfo> {
    let font = |n| {
        let text = |name| child(n, name).and_then(val);
        let info = FontInfo {
            alternative: text("altName").map(Into::into),
            class: match (text("family"), text("pitch")) {
                (Some("modern"), _) | (_, Some("fixed")) => Some(FontClass::Mono),
                (Some("roman"), _) => Some(FontClass::Serif),
                (Some("swiss"), _) => Some(FontClass::Sans),
                _ => None,
            },
            embedded: Vec::new(),
        };
        Some((attr(n, "name")?.to_owned(), info))
    };
    children(root).filter_map(font).collect()
}

/// A font file in the package.
pub(super) struct FontFile {
    /// Family it belongs to.
    pub family: String,
    /// Relationship to the part with its data.
    pub id: String,
    pub bold: bool,
    pub italic: bool,
    /// Number that the start of its data is combined with, last byte first.
    key: Option<u128>,
}

impl FontFile {
    /// Restores the first 32 bytes (ECMA-376 part 4, 2.8.1).
    pub fn reveal(&self, data: &mut [u8]) {
        let key = self.key.unwrap_or_default().to_le_bytes();
        for (byte, key) in data.iter_mut().take(32).zip(key.iter().cycle()) {
            *byte ^= key;
        }
    }
}

/// Lists the font files that the font table refers to.
pub(super) fn font_files(root: Node) -> Vec<FontFile> {
    let faces = [
        ("embedRegular", false, false),
        ("embedBold", true, false),
        ("embedItalic", false, true),
        ("embedBoldItalic", true, true),
    ];
    let files = children(root).flat_map(|font| {
        faces.iter().filter_map(move |(name, bold, italic)| {
            let n = child(font, name)?;
            let key = attr(n, "fontKey").map(|key| key.replace(['{', '}', '-'], ""));
            Some(FontFile {
                family: attr(font, "name")?.to_owned(),
                id: qualified_attr(n, "id")?.to_owned(),
                bold: *bold,
                italic: *italic,
                key: key.and_then(|key| u128::from_str_radix(&key, 16).ok()),
            })
        })
    });
    files.collect()
}

/// Whether the document is saved without a view of its tracked changes, by the
/// rules of LibreOffice's `SettingsTable::ApplyProperties`.
pub(super) fn hides_changes(root: Node) -> bool {
    let view = child(root, "revisionView");
    let shows = |name, default| {
        let value = view.and_then(|n| attr(n, name));
        value.map_or(default, |value| is_on(Some(value)))
    };
    !(shows("insDel", true) && shows("markup", true) || shows("formatting", false))
}

/// Word 2013 moves whole lines, later versions only the word.
fn page_end_hyphen(root: Node) -> PageEndHyphen {
    let compat = child(root, "compat");
    let is_set = |name| {
        let mut settings = compat.into_iter().flat_map(children);
        settings.any(|n| attr(n, "name") == Some(name) && flag(n))
    };
    if is_set("allowHyphenationAtTrackBottom") {
        PageEndHyphen::Allowed
    } else if is_set("useWord2013TrackBottomHyphenation") {
        PageEndHyphen::MovesLine
    } else {
        PageEndHyphen::MovesWord
    }
}

pub(super) fn settings(root: Node) -> Settings {
    let mut out = Settings::default();
    if child(root, "autoHyphenation").is_some_and(flag) {
        let limit = child(root, "consecutiveHyphenLimit").and_then(val);
        out.hyphenation = Some(Hyphenation {
            zone: child(root, "hyphenationZone")
                .and_then(|n| length(n, "val"))
                .unwrap_or(Twips(360)),
            max_lines: limit.and_then(|v| v.parse().ok()).unwrap_or(0),
            skip_capitals: child(root, "doNotHyphenateCaps").is_some_and(flag),
            at_page_end: page_end_hyphen(root),
        });
    }
    for n in children(root) {
        match n.tag_name().name() {
            "defaultTabStop" => {
                let tab = length(n, "val").filter(|v| v.0 > 0);
                out.default_tab = tab.unwrap_or(out.default_tab);
            }
            "decimalSymbol" => {
                let symbol = val(n).and_then(|v| v.chars().next());
                out.decimal_symbol = symbol.unwrap_or(out.decimal_symbol);
            }
            "endnotePr" => {
                let position = child(n, "pos").and_then(val);
                out.endnotes_after_section = position == Some("sectEnd");
            }
            "evenAndOddHeaders" => out.even_and_odd_headers = flag(n),
            "mirrorMargins" => out.mirror_margins = flag(n),
            "compat" => {
                for n in children(n) {
                    match n.tag_name().name() {
                        "splitPgBreakAndParaMark" => {
                            out.split_page_break_and_mark = flag(n);
                        }
                        "noColumnBalance" => out.no_column_balance = flag(n),
                        "doNotExpandShiftReturn" => out.no_justify_before_break = flag(n),
                        "noLeading" => out.no_leading = flag(n),
                        "doNotBreakWrappedTables" => out.keep_floating_tables = flag(n),
                        "adjustLineHeightInTable" => out.grid_in_tables = flag(n),
                        "doNotUseHTMLParagraphAutoSpacing" => {
                            out.add_paragraph_spacing = flag(n);
                        }
                        "compatSetting"
                            if attr(n, "name")
                                == Some("overrideTableStyleFontSizeAndJustification") =>
                        {
                            out.default_style_wins_in_tables = flag(n);
                        }
                        "compatSetting"
                            if attr(n, "name") == Some("allowTextAfterFloatingTableBreak") =>
                        {
                            out.text_beside_divided_tables = flag(n);
                        }
                        "compatSetting" if attr(n, "name") == Some("compatibilityMode") => {
                            let mode = number(val(n));
                            out.compatibility_mode = mode.unwrap_or(out.compatibility_mode);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}
