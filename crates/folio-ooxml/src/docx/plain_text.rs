//! Reader for the text of DrawingML, whose paragraphs are not those of Word.
//!
//! Which bullet and which size a paragraph gets follows `BulletList` and
//! `TextParagraph::insertAt` in LibreOffice's `oox/source/drawingml` (MPL-2.0).

use std::sync::Arc;

use folio_calc::value_format::format_number;
use folio_core::calendar::Moment;
use folio_core::drawing::Drawing;
use folio_core::word::{
    Alignment, Block, BreakKind, Color, EdgeTab, FieldKind, Inline, LineHeight, LineSpacing,
    LinkTarget, NumberFormat, Paragraph, ParagraphProps, ParagraphSpace, Rgb, Run, RunProps,
    TabAlign, TabStop, TabStops, Underline, UnderlinePattern, VerticalAlign,
};
use folio_core::{Result, Twips};
use roxmltree::Node;

use super::body::BodyReader;
use super::color;
use super::drawing::{child, emu};
use super::geometry::fraction;
use super::paint::{gradient, pattern_fill};
use super::xml::{find, integer, is_on, limited, qualified_attr};
use crate::package::Relationships;

/// Height of a line relative to the font size, for spacing in percent.
const LINE: f32 = 1.2;

/// What shapes on slides take from other parts of the presentation.
pub(crate) struct Surrounding<'x> {
    /// The placeholders that the shape follows, on the layout and on the
    /// master, with the relationships of their parts.
    pub placeholders: Vec<(Node<'x, 'x>, &'x Relationships)>,
    /// List styles of the master and of the presentation, the strongest first.
    pub styles: Vec<Node<'x, 'x>>,
    /// Definitions of table styles.
    pub table_styles: Option<Node<'x, 'x>>,
    /// Names of the slides by their part, in order.
    pub slides: Vec<(String, String)>,
    /// Index of the slide that is read; none for a layout.
    pub index: Option<usize>,
    /// Date and time for fields.
    pub now: Option<Moment>,
}

/// Formatting of text by the shape or table that it is in, which ranks above the
/// styles of the presentation.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextLook {
    pub color: Option<(Rgb, f32)>,
    pub font: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

/// Elements that can hold the same property, the strongest first.
struct Sources<'n> {
    /// Those that rank above [`TextLook`].
    own: Vec<Node<'n, 'n>>,
    /// Those that rank below it.
    general: Vec<Node<'n, 'n>>,
}

impl<'n> Sources<'n> {
    fn all(&self) -> impl Iterator<Item = Node<'n, 'n>> {
        self.own.iter().chain(&self.general).copied()
    }

    fn attribute(&self, name: &str) -> Option<&'n str> {
        self.all().find_map(|n| n.attribute(name))
    }

    fn element(&self, name: &str) -> Option<Node<'n, 'n>> {
        self.all().find_map(|n| child(n, name))
    }

    /// The strongest element with one of these names.
    fn choice(&self, names: &[&str]) -> Option<Node<'n, 'n>> {
        self.all().find_map(|n| {
            let mut children = n.children();
            children.find(|n| names.contains(&n.tag_name().name()))
        })
    }

    fn length(&self, name: &str) -> Twips {
        let length = self.all().find_map(|n| emu(n, name));
        length.unwrap_or_default()
    }

    /// The same elements inside these.
    fn inside(&self, name: &str) -> Self {
        let inside = |list: &[Node<'n, 'n>]| list.iter().filter_map(|n| child(*n, name)).collect();
        Self {
            own: inside(&self.own),
            general: inside(&self.general),
        }
    }
}

/// Facts about a text that all its paragraphs share.
struct Body<'n> {
    /// List styles above and below the look.
    styles: Sources<'n>,
    look: TextLook,
    scale: f32,
    less_spacing: f32,
    on_slide: bool,
    /// Size and font of text that says nothing.
    usual_size: f32,
    usual_font: &'static str,
}

/// Numbers of the last item on each level, with the kind and start of its list.
#[derive(Default)]
struct Numbers([Option<(String, u32, u32)>; 9]);

impl Numbers {
    /// The label of the next item.
    fn next(&mut self, level: usize, n: Node) -> String {
        let kind = n.attribute("type").unwrap_or("arabicPeriod");
        let start = n.attribute("startAt").and_then(integer).unwrap_or(1);
        let start = start.clamp(1, 32_767) as u32;
        let number = match &self.0[level] {
            Some((old, first, number)) if old == kind && *first == start => number + 1,
            _ => start,
        };
        self.0[level] = Some((kind.to_owned(), start, number));
        numbered(kind, number)
    }

    /// Ends the lists that a paragraph on this level interrupts.
    fn end(&mut self, from: usize) {
        self.0[from.min(9)..].fill(None);
    }
}

/// A number as `ST_TextAutonumberScheme` names it.
fn numbered(kind: &str, number: u32) -> String {
    let (name, before, after) = if let Some(name) = kind.strip_suffix("ParenBoth") {
        (name, "(", ")")
    } else if let Some(name) = kind.strip_suffix("ParenR") {
        (name, "", ")")
    } else if let Some(name) = kind.strip_suffix("Period") {
        (name, "", ".")
    } else if let Some(name) = kind.strip_suffix("Minus") {
        (name, "", "-")
    } else {
        (kind.strip_suffix("Plain").unwrap_or(kind), "", "")
    };
    let format = match name {
        "alphaLc" => NumberFormat::LowerLetter,
        "alphaUc" => NumberFormat::UpperLetter,
        "romanLc" => NumberFormat::LowerRoman,
        "romanUc" => NumberFormat::UpperRoman,
        "arabicDb" => NumberFormat::DecimalFullWidth,
        "circleNumDb" | "circleNumWdWhite" | "circleNumWdBlack" => NumberFormat::DecimalInCircle,
        "ea1Chs" | "ea1Cht" => NumberFormat::ChineseCounting,
        "ea1JpnChsDb" | "ea1JpnKor" => NumberFormat::JapaneseCounting,
        "thaiAlpha" => NumberFormat::ThaiLetter,
        "thaiNum" => NumberFormat::ThaiDigit,
        "hindiAlpha" => NumberFormat::HindiVowel,
        "hindiAlpha1" => NumberFormat::HindiConsonant,
        "hindiNum" => NumberFormat::HindiDigit,
        "hebrew2" => NumberFormat::HebrewLetter,
        "arabic1" => NumberFormat::ArabicLetter,
        "arabic2" => NumberFormat::ArabicAbjad,
        _ => NumberFormat::Decimal,
    };
    format!("{before}{}{after}", format.format(number))
}

/// The short date of Windows for a language and region, if it is known.
fn short_date(language: Option<&str>) -> Option<&'static str> {
    Some(match language.unwrap_or("en-US") {
        "en-US" => "m/d/yyyy",
        "en-GB" | "en-IE" | "es-ES" | "es-MX" | "es-AR" | "fr-FR" | "it-IT" | "pt-BR" | "pt-PT" => {
            "dd/mm/yyyy"
        }
        "de-DE" | "de-AT" | "pl-PL" | "ru-RU" => "dd.mm.yyyy",
        "en-IN" => "dd-mm-yyyy",
        "en-AU" => "d/mm/yyyy",
        "nl-NL" => "d-m-yyyy",
        "sv-SE" | "ko-KR" | "en-CA" => "yyyy-mm-dd",
        "ja-JP" => "yyyy/mm/dd",
        "zh-CN" => "yyyy/m/d",
        _ => return None,
    })
}

/// The text of a date field for a moment. Of the other formats that depend on
/// the language, only those for English are known.
fn date(kind: &str, language: Option<&str>, now: Moment) -> Option<String> {
    let format = match kind.strip_prefix("datetime")? {
        "10" => "hh:mm",
        "11" => "hh:mm:ss",
        "12" => "h:mm AM/PM",
        "13" => "h:mm:ss AM/PM",
        "" | "1" | "FigureOut" => short_date(language)?,
        _ if language.is_some_and(|tag| !tag.starts_with("en")) => return None,
        "2" => "dddd, mmmm d, yyyy",
        "3" => "d mmmm yyyy",
        "4" => "mmmm d, yyyy",
        "5" => "d-mmm-yy",
        "6" => "mmmm yy",
        "7" => "mmm-yy",
        "8" => "m/d/yyyy h:mm AM/PM",
        "9" => "m/d/yyyy h:mm:ss AM/PM",
        _ => return None,
    };
    let days = now.days() as f64 + f64::from(now.seconds()) / 86_400.0;
    Some(format_number(format, days, false))
}

/// Divides text where characters of symbol fonts begin or end, and says which
/// parts have them.
fn symbol_parts(text: &str) -> impl Iterator<Item = (bool, &str)> {
    let is_symbol = |c: char| ('\u{F020}'..='\u{F0FF}').contains(&c);
    let mut rest = text;
    std::iter::from_fn(move || {
        let kind = is_symbol(rest.chars().next()?);
        let end = rest.find(|c| is_symbol(c) != kind).unwrap_or(rest.len());
        let (part, after) = rest.split_at(end);
        rest = after;
        Some((kind, part))
    })
}

/// Text with the tabs and line breaks that it contains as characters.
fn items(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for part in text.split_inclusive(['\t', '\n', '\u{B}']) {
        let rest = part.trim_end_matches(['\t', '\n', '\u{B}']);
        if !rest.is_empty() {
            out.push(Inline::Text(rest.to_owned()));
        }
        match part[rest.len()..].chars().next() {
            Some('\t') => out.push(Inline::Tab),
            Some(_) => out.push(Inline::Break(BreakKind::Line)),
            None => {}
        }
    }
    out
}

impl BodyReader<'_, '_, '_> {
    /// Reads `a:txBody`.
    pub fn plain_text(&mut self, node: Node, look: TextLook) -> Result<Vec<Block>> {
        let fit = child(node, "bodyPr").and_then(|n| child(n, "normAutofit"));
        let share = |name| fit.and_then(|n| n.attribute(name)).and_then(fraction);
        let mut styles = Sources {
            own: child(node, "lstStyle").into_iter().collect(),
            general: Vec::new(),
        };
        if let Some(slide) = &self.slide {
            let placeholders = slide.placeholders.iter();
            let lists = placeholders.filter_map(|(n, _)| child(child(*n, "txBody")?, "lstStyle"));
            styles.own.extend(lists);
            styles.general.extend(&slide.styles);
        }
        // LibreOffice has 12 pt for shapes on charts, where files often leave
        // the size out, and only a style gives them a font of the theme
        // (`Shape::createAndInsert`).
        let on_chart = self.charts.in_shapes;
        let is_styled = node.parent().is_some_and(|n| child(n, "style").is_some());
        let body = Body {
            styles,
            look,
            scale: share("fontScale").unwrap_or(1.0),
            less_spacing: share("lnSpcReduction").unwrap_or(0.0),
            on_slide: self.slide.is_some(),
            usual_size: if on_chart { 1200.0 } else { 1800.0 },
            usual_font: match on_chart && !is_styled {
                true => "Times New Roman",
                false => "+mn-lt",
            },
        };
        let mut numbers = Numbers::default();
        let paragraphs = node.children().filter(|n| n.tag_name().name() == "p");
        let mut out = Vec::new();
        for n in paragraphs {
            out.push(self.plain_paragraph(n, &body, &mut numbers)?);
        }
        if body.on_slide {
            // The space around paragraphs does not count at the edges.
            if let Some(first) = out.first_mut() {
                first.props.space_before = None;
            }
            if let Some(last) = out.last_mut() {
                last.props.space_after = None;
            }
        }
        Ok(out.into_iter().map(Block::Paragraph).collect())
    }

    /// Reads the fill of letters as one colour and its opacity.
    fn text_color(&mut self, n: Node) -> Option<(Rgb, f32)> {
        let theme = &self.ctx.theme;
        let (color, is_exact) = n.children().find_map(|n| {
            Some(match n.tag_name().name() {
                "solidFill" => (color::read_transparent(n, theme)?, true),
                "noFill" => ((Rgb(0, 0, 0), 0.0), true),
                "gradFill" => {
                    let stops = gradient(n, theme)?.stops;
                    let middle = stops.get(stops.len() / 2)?;
                    ((middle.color, middle.opacity), false)
                }
                "pattFill" => {
                    let fill = pattern_fill(n, theme);
                    ((fill.paint_color()?, fill.opacity), false)
                }
                _ => return None,
            })
        })?;
        if !is_exact {
            self.ctx.approximated(
                "docx.text-effect",
                "letters filled with a gradient or pattern are drawn in one colour",
            );
        }
        Some(color)
    }

    /// Formatting of a run whose properties are in `own`, on a level of a list.
    fn plain_run_props(&mut self, own: Option<Node>, level: &Sources, body: &Body) -> RunProps {
        let mut sources = level.inside("defRPr");
        sources.own.splice(0..0, own);
        let look = &body.look;
        // The look ranks between the two groups.
        let flag = |name, look: Option<bool>| {
            let find = |list: &[Node]| list.iter().find_map(|n| n.attribute(name).map(is_yes));
            let set = find(&sources.own).or(look);
            Some(set.or_else(|| find(&sources.general)).unwrap_or(false))
        };
        let (bold, italic) = (flag("b", look.bold), flag("i", look.italic));
        let size: Option<f32> = sources.attribute("sz").and_then(|v| v.parse().ok());
        let size = size.unwrap_or(body.usual_size);
        let size = match body.scale == 1.0 {
            true => size / 5.0,
            // PowerPoint uses whole points here, as its pictures of text in
            // LibreOffice's `TextFittingComparisonWithMSO` files show.
            false => (size * body.scale / 100.0 + 0.001).round() * 20.0,
        };
        let size = limited(Twips(size as i32)).max(Twips(2));

        let mut color = None;
        for n in &sources.own {
            color = color.or_else(|| self.text_color(*n));
        }
        color = color.or(look.color);
        for n in &sources.general {
            color = color.or_else(|| self.text_color(*n));
        }
        let theme = &self.ctx.theme;
        if body.on_slide {
            color = color.or_else(|| Some((theme.color("tx1")?, 1.0)));
        }
        let find = |list: &[Node], script| {
            let mut faces = list.iter().filter_map(|n| child(*n, script));
            faces.find_map(|n| n.attribute("typeface").map(str::to_owned))
        };
        let font = |script, other: &str| {
            let own = find(&sources.own, script);
            let own = own.or_else(|| look.font.clone().filter(|_| script == "latin"));
            let name = own.or_else(|| find(&sources.general, script));
            let name = name.unwrap_or_else(|| other.to_owned());
            match name.strip_prefix('+') {
                Some(name) => theme.drawing_font(name),
                None => Some(name).filter(|v| !v.is_empty()),
            }
        };
        let attribute = |name| sources.attribute(name);
        let offset = attribute("baseline").and_then(fraction).unwrap_or(0.0);
        let highlight = sources.element("highlight");
        let highlight = highlight.and_then(|n| color::read(n, theme));
        let spacing: Option<f32> = attribute("spc").and_then(|v| v.parse().ok());
        let hollow = sources.own.first().and_then(|n| {
            child(*n, "noFill")?;
            color::read(child(child(*n, "ln")?, "solidFill")?, theme)
        });
        let mut props = RunProps {
            font: font("latin", body.usual_font),
            font_east_asia: font("ea", "+mn-ea"),
            font_complex: font("cs", "+mn-cs"),
            size: Some(size),
            size_complex: Some(size),
            bold,
            bold_complex: bold,
            italic,
            italic_complex: italic,
            underline: Some(attribute("u").and_then(underline)),
            strike: Some(attribute("strike") == Some("sngStrike")),
            double_strike: Some(attribute("strike") == Some("dblStrike")),
            caps: Some(attribute("cap") == Some("all")),
            small_caps: Some(attribute("cap") == Some("small")),
            vertical_align: Some(match offset {
                v if v > 0.0 => VerticalAlign::Superscript,
                v if v < 0.0 => VerticalAlign::Subscript,
                _ => VerticalAlign::Baseline,
            }),
            color: color.map(|(color, _)| Color::Rgb(color)),
            transparency: color
                .filter(|(_, opacity)| *opacity < 1.0)
                .map(|(_, opacity)| 100 - (opacity * 100.0).round() as u8),
            background: highlight.map(Some),
            // Without a limit, letters of any size are kerned.
            kerning: body.on_slide.then(|| {
                let least = attribute("kern").and_then(integer).unwrap_or(0);
                limited(Twips(least / 5)) <= size
            }),
            // Hundredths of a point.
            spacing: spacing.map(|v| limited(Twips((v / 5.0).round() as i32))),
            language: attribute("lang").map(Into::into),
            language_east_asia: attribute("altLang")
                .or_else(|| attribute("lang"))
                .map(Into::into),
            ..Default::default()
        };
        if let Some(color) = hollow {
            props.outline = Some(true);
            props.color = Some(Color::Rgb(color));
            props.transparency = None;
        }
        props
    }

    /// Where a click on text or on an object leads.
    pub fn click(&self, n: Node) -> Option<LinkTarget> {
        let id = qualified_attr(n, "id").filter(|id| !id.is_empty());
        let relationship = id.and_then(|id| self.relationships.get(id));
        if let Some(target) = relationship.filter(|r| r.external) {
            return Some(LinkTarget::Uri(target.target.clone()));
        }
        let slide = self.slide.as_ref()?;
        let count = slide.slides.len();
        let at = |index: Option<usize>| {
            let (_, name) = slide.slides.get(index?)?;
            Some(LinkTarget::Bookmark(name.clone()))
        };
        if let Some(target) = relationship {
            return at(slide
                .slides
                .iter()
                .position(|(part, _)| *part == target.target));
        }
        let jump = n.attribute("action")?.split_once("jump=")?.1;
        at(match jump {
            "firstslide" => Some(0),
            "lastslide" => count.checked_sub(1),
            "nextslide" => slide.index.map(|i| i + 1),
            "previousslide" => slide.index.and_then(|i| i.checked_sub(1)),
            _ => None,
        })
    }

    /// Formatting that DrawingML gives to letters in an equation.
    pub(super) fn letter_props(&mut self, n: Node) -> RunProps {
        let size: Option<f32> = n.attribute("sz").and_then(|v| v.parse().ok());
        let color = self.text_color(n);
        RunProps {
            size: size.map(|v| limited(Twips((v / 5.0) as i32)).max(Twips(2))),
            bold: n.attribute("b").map(is_yes),
            italic: n.attribute("i").map(is_yes),
            color: color.map(|(color, _)| Color::Rgb(color)),
            ..Default::default()
        }
    }

    fn field(&mut self, n: Node, language: Option<&str>) -> Vec<Inline> {
        let kind = n.attribute("type").unwrap_or_default();
        let text = child(n, "t").and_then(|n| n.text()).unwrap_or_default();
        if kind == "slidenum" && self.slide.is_some() {
            return vec![Inline::Field(FieldKind::Page(None))];
        }
        if kind.starts_with("datetime")
            && let Some(slide) = &self.slide
        {
            match slide.now.and_then(|now| date(kind, language, now)) {
                Some(date) => return vec![Inline::Text(date)],
                None => self.ctx.approximated(
                    "pptx.date",
                    "a date is the one that the file stores, not the present one",
                ),
            }
        }
        items(text)
    }

    /// The bullet or number of a paragraph, formatted like its first run.
    fn label(
        &mut self,
        paragraph: Node,
        level: &Sources,
        (numbers, index): (&mut Numbers, usize),
        first: &RunProps,
    ) -> Option<Run> {
        let bullet = level.choice(&["buNone", "buAutoNum", "buChar", "buBlip"]);
        let kind = bullet.map(|n| n.tag_name().name());
        if kind != Some("buAutoNum") {
            numbers.end(index);
        }
        numbers.end(index + 1);
        let bullet = bullet.filter(|_| kind != Some("buNone"))?;
        let mut props = RunProps {
            underline: Some(None),
            strike: Some(false),
            double_strike: Some(false),
            caps: Some(false),
            small_caps: Some(false),
            vertical_align: Some(VerticalAlign::Baseline),
            background: None,
            spacing: None,
            ..first.clone()
        };
        if let Some(n) = level.choice(&["buClr", "buClrTx"])
            && let Some((color, opacity)) = color::read_transparent(n, &self.ctx.theme)
        {
            props.color = Some(Color::Rgb(color));
            props.transparency = Some(100 - (opacity * 100.0).round() as u8);
        }
        if let Some(n) = level.choice(&["buSzPct", "buSzPts", "buSzTx"]) {
            let value = n.attribute("val");
            let old = first.size.unwrap_or_default().0 as f32;
            let size = match n.tag_name().name() {
                "buSzPct" => value.and_then(fraction).map(|part| old * part),
                "buSzPts" => value.and_then(integer).map(|points| points as f32 / 5.0),
                _ => None,
            };
            let size = size.map(|size| limited(Twips(size as i32)).max(Twips(2)));
            props.size = size.or(props.size);
            props.size_complex = props.size;
        }
        if let Some(n) = level.choice(&["buFont", "buFontTx"])
            && let Some(face) = n.attribute("typeface")
        {
            let font = match face.strip_prefix('+') {
                Some(name) => self.ctx.theme.drawing_font(name),
                None => Some(face.to_owned()),
            };
            props.font = font.clone().or(props.font);
            props.font_east_asia = font.or(props.font_east_asia);
        }
        let content = match bullet.tag_name().name() {
            "buAutoNum" => Inline::Text(numbers.next(index, bullet)),
            // Office shows only the first character.
            "buChar" => Inline::Text(bullet.attribute("char")?.chars().next()?.to_string()),
            _ => match self.picture_bullet(bullet, props.size.unwrap_or_default()) {
                // Styles can come from other parts, whose pictures are not those
                // of this one.
                Some(drawing) if std::ptr::eq(bullet.document(), paragraph.document()) => drawing,
                _ => {
                    self.ctx.approximated(
                        "pptx.picture-bullet",
                        "a picture that marks a list item is drawn as a dot",
                    );
                    Inline::Text("\u{2022}".to_owned())
                }
            },
        };
        Some(Run {
            props,
            content: vec![content],
            ..Default::default()
        })
    }

    fn picture_bullet(&mut self, n: Node, size: Twips) -> Option<Inline> {
        let id = qualified_attr(child(n, "blip")?, "embed")?;
        let image = self.related_image(id, &[]).ok().flatten()?;
        let content = image.content([0.0; 4]);
        let drawing = Drawing::new(content, size, size);
        Some(Inline::Drawing(Arc::new(drawing)))
    }

    fn plain_paragraph(
        &mut self,
        node: Node,
        body: &Body,
        numbers: &mut Numbers,
    ) -> Result<Paragraph> {
        let props = child(node, "pPr");
        let index = props.and_then(|n| n.attribute("lvl")).and_then(integer);
        let index = index.unwrap_or(0).clamp(0, 8) as usize;
        let mut level = body.styles.inside(&format!("lvl{}pPr", index + 1));
        level.own.splice(0..0, props);

        let mut runs: Vec<Run> = Vec::new();
        for n in node.children().filter(Node::is_element) {
            let own = child(n, "rPr");
            let content = match n.tag_name().name() {
                "r" => {
                    let text = child(n, "t").and_then(|n| n.text());
                    items(text.unwrap_or_default())
                }
                "fld" => self.field(n, own.and_then(|n| n.attribute("lang"))),
                "br" => vec![Inline::Break(BreakKind::Line)],
                // Equations, which have the extension of Office 2010 around them.
                "m" => {
                    let props = self.plain_run_props(None, &level, body);
                    let first = runs.len();
                    for equation in n.children().filter(Node::is_element) {
                        self.equation(equation, None, &mut runs)?;
                    }
                    for run in &mut runs[first..] {
                        run.props.size = run.props.size.or(props.size);
                        run.props.color = run.props.color.or(props.color);
                    }
                    continue;
                }
                _ => continue,
            };
            let mut props = self.plain_run_props(own, &level, body);
            let click = own.and_then(|n| child(n, "hlinkClick"));
            let link = click.and_then(|n| self.click(n)).map(Arc::new);
            if link.is_some() && body.on_slide {
                // Newer versions let a link keep the colour of its text.
                let kept = click.and_then(|n| find(n, "hlinkClr"));
                if kept.and_then(|n| n.attribute("val")) != Some("tx") {
                    let color = self.ctx.theme.color("hlink");
                    props.color = color.map(Color::Rgb).or(props.color);
                }
                props.underline = Some(Some(Underline::default()));
            }
            let symbols = own.and_then(|n| child(n, "sym")?.attribute("typeface"));
            for part in content {
                let texts: Vec<(bool, Inline)> = match &part {
                    Inline::Text(text) if symbols.is_some() => symbol_parts(text)
                        .map(|(is_symbol, text)| (is_symbol, Inline::Text(text.to_owned())))
                        .collect(),
                    _ => vec![(false, part)],
                };
                for (is_symbol, part) in texts {
                    let mut props = props.clone();
                    if let Some(font) = symbols.filter(|_| is_symbol) {
                        props.font = Some(font.into());
                    }
                    runs.push(Run {
                        props,
                        link: link.clone(),
                        content: vec![part],
                        ..Default::default()
                    });
                }
            }
        }
        let is_empty = runs.iter().all(|run| run.content.is_empty());
        let mark = match runs.iter().find(|run| !run.content.is_empty()) {
            Some(first) => first.props.clone(),
            None => self.plain_run_props(child(node, "endParaRPr"), &level, body),
        };
        let sizes = runs.iter().filter_map(|run| run.props.size);
        let size = match body.on_slide {
            true => sizes.max().or(mark.size),
            false => mark.size,
        };
        let size = size.unwrap_or_default().0 as f32;

        let (start, mut first) = (level.length("marL"), level.length("indent"));
        let mut tabs = TabStops::default();
        let stops = level.element("tabLst").into_iter();
        for n in stops.flat_map(|n| n.children()).filter(Node::is_element) {
            let Some(position) = emu(n, "pos") else {
                continue;
            };
            tabs.set(TabStop {
                position,
                align: match n.attribute("algn") {
                    Some("ctr") => TabAlign::Center,
                    Some("r") => TabAlign::End,
                    Some("dec") => TabAlign::Decimal,
                    _ => TabAlign::Start,
                },
                leader: None,
            });
        }
        // Empty paragraphs have no bullet and do not end a list.
        if !is_empty
            && let Some(mut label) = self.label(node, &level, (&mut *numbers, index), &mark)
        {
            first = first.max(-start);
            if first < Twips::ZERO && body.on_slide {
                label.content.push(Inline::EdgeTab(EdgeTab {
                    align: Alignment::Start,
                    indented: true,
                    leader: None,
                }));
            } else if first != Twips::ZERO {
                // Text that starts further to the right leaves its bullet behind.
                let text = start + first.max(Twips::ZERO);
                first = first.min(Twips::ZERO);
                tabs.set(TabStop {
                    position: text,
                    align: TabAlign::Start,
                    leader: None,
                });
                label.content.push(Inline::Tab);
            }
            runs.insert(0, label);
        }

        // Distances are in points or in percent of the size of the text.
        let spacing = |name| {
            let n = level.element(name)?;
            let value = |name| child(n, name)?.attribute("val");
            match value("spcPts").and_then(integer) {
                Some(points) => Some((None, limited(Twips(points / 5)))),
                None => Some((value("spcPct").and_then(fraction), Twips::ZERO)),
            }
        };
        let line = if body.on_slide { 1.0 } else { LINE };
        let space = |name| {
            let (percent, fixed) = spacing(name).unwrap_or_default();
            let twips = percent.map_or(fixed, |part| limited(Twips((part * size * line) as i32)));
            Some(ParagraphSpace::Fixed(twips))
        };
        let rtl = level.attribute("rtl").is_some_and(is_yes);
        let props = ParagraphProps {
            // The names of alignments are those of the sides of the page.
            alignment: Some(match level.attribute("algn") {
                Some("ctr") => Alignment::Center,
                Some("r") if rtl => Alignment::Start,
                Some("r") => Alignment::End,
                Some("just" | "justLow") => Alignment::Justify,
                Some("dist" | "thaiDist") => Alignment::Distribute,
                Some("l") if rtl => Alignment::End,
                _ => Alignment::Start,
            }),
            indent_start: Some(start),
            indent_end: Some(level.length("marR")),
            first_line: Some(first),
            space_before: space("spcBef"),
            space_after: space("spcAft"),
            line_height: LineHeight::from(match spacing("lnSpc") {
                Some((None, exact)) => LineSpacing::Exact(exact.max(Twips(1))),
                percent => {
                    let part = percent.and_then(|(part, _)| part).unwrap_or(1.0);
                    let part = (part - body.less_spacing).clamp(0.1, 10.0);
                    LineSpacing::Multiple((part * 240.0) as i32)
                }
            }),
            rtl: Some(rtl),
            tabs,
            default_tab: level
                .own
                .iter()
                .chain(&level.general)
                .find_map(|n| emu(*n, "defTabSz"))
                .filter(|size| *size > Twips::ZERO),
            // Lines stay together only on pages.
            widow_control: Some(false),
            ..Default::default()
        };
        Ok(Paragraph {
            props,
            mark,
            runs,
            ..Default::default()
        })
    }
}

fn is_yes(value: &str) -> bool {
    is_on(Some(value))
}

/// Reads `ST_TextUnderlineType`.
fn underline(name: &str) -> Option<Underline> {
    let (pattern, heavy) = match name {
        "none" => return None,
        "dbl" => (UnderlinePattern::Double, false),
        "heavy" => (UnderlinePattern::Single, true),
        "dotted" => (UnderlinePattern::Dotted, false),
        "dottedHeavy" => (UnderlinePattern::Dotted, true),
        "dash" => (UnderlinePattern::Dashed, false),
        "dashHeavy" => (UnderlinePattern::Dashed, true),
        "dashLong" => (UnderlinePattern::LongDashed, false),
        "dashLongHeavy" => (UnderlinePattern::LongDashed, true),
        "dotDash" => (UnderlinePattern::DotDash, false),
        "dotDashHeavy" => (UnderlinePattern::DotDash, true),
        "dotDotDash" => (UnderlinePattern::DotDotDash, false),
        "dotDotDashHeavy" => (UnderlinePattern::DotDotDash, true),
        "wavy" => (UnderlinePattern::Wave, false),
        "wavyHeavy" => (UnderlinePattern::Wave, true),
        "wavyDbl" => (UnderlinePattern::DoubleWave, false),
        _ => (UnderlinePattern::Single, false),
    };
    Some(Underline {
        pattern,
        heavy,
        words: name == "words",
        color: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_the_form_that_their_scheme_names() {
        let labels = [
            ("alphaLcParenBoth", 2, "(b)"),
            ("romanUcPeriod", 4, "IV."),
            ("arabicPlain", 7, "7"),
            ("alphaUcParenR", 27, "AA)"),
        ];
        for (kind, number, label) in labels {
            assert_eq!(numbered(kind, number), label);
        }
    }

    #[test]
    fn lists_go_on_below_deeper_levels_and_stop_at_others() {
        let doc = roxmltree::Document::parse(
            "<a><buAutoNum type='arabicPeriod'/><buAutoNum type='alphaLcPeriod' startAt='3'/></a>",
        );
        let doc = doc.unwrap();
        let nodes: Vec<_> = doc.root_element().children().collect();
        let mut numbers = Numbers::default();
        let mut next = |level: usize, kind: usize| {
            numbers.end(level + 1);
            numbers.next(level, nodes[kind])
        };
        assert_eq!(next(0, 0), "1.");
        assert_eq!(next(1, 1), "c.");
        assert_eq!(next(1, 1), "d.");
        assert_eq!(next(0, 0), "2.");
        assert_eq!(next(1, 1), "c.");
        assert_eq!(next(0, 1), "c.");
    }
}
