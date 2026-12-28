//! Text of shapes: its characters, their formatting, and the paragraphs that
//! they make.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use foliarch_art::bytes::{u8_at, u16_at, u32_at, utf16};
use foliarch_art::{Records, picture_file};
use foliarch_calc::value_format::slide_date;
use foliarch_core::calendar::Moment;
use foliarch_core::drawing::Drawing;
use foliarch_core::slide::{self, Numbers};
use foliarch_core::word::{
    self, Alignment, BreakKind, Color, FieldKind, FontClass, FontInfo, Inline, LineHeight,
    LineSpacing, LinkTarget, Paragraph, ParagraphProps, ParagraphSpace, Relief, Run, RunProps,
    TabAlign, TabStop, TabStops, Underline, VerticalAlign,
};
use foliarch_core::{DiagnosticKind, Twips};

use crate::Reader;
use crate::file::{ShownDate, kind, text};
use crate::style::{LEVELS, Letters, Lines, OTHER, Ruler, addition_list, language};

/// Colour of links among those of a slide.
const LINK_COLOR: usize = 6;
/// Paragraphs and runs of a presentation.
const MAX_ITEMS: usize = 1_000_000;
/// Characters of a presentation. Many shapes can show the same text of an outline.
const MAX_UNITS: usize = 5_000_000;

/// Names of the schemes for numbers (MS-PPT 2.13.32), as OOXML has them.
const NUMBER_KINDS: [&str; 41] = [
    "alphaLcPeriod",
    "alphaUcPeriod",
    "arabicParenR",
    "arabicPeriod",
    "romanLcParenBoth",
    "romanLcParenR",
    "romanLcPeriod",
    "romanUcPeriod",
    "alphaLcParenBoth",
    "alphaLcParenR",
    "alphaUcParenBoth",
    "alphaUcParenR",
    "arabicParenBoth",
    "arabicPlain",
    "romanUcParenBoth",
    "romanUcParenR",
    "ea1ChsPlain",
    "ea1ChsPeriod",
    "circleNumDbPlain",
    "circleNumWdWhitePlain",
    "circleNumWdBlackPlain",
    "ea1ChtPlain",
    "ea1ChtPeriod",
    "arabic1Minus",
    "arabic2Minus",
    "hebrew2Minus",
    "ea1JpnKorPlain",
    "ea1JpnKorPeriod",
    "arabicDbPlain",
    "arabicDbPeriod",
    "thaiAlphaPeriod",
    "thaiAlphaParenR",
    "thaiAlphaParenBoth",
    "thaiNumPeriod",
    "thaiNumParenR",
    "thaiNumParenBoth",
    "hindiAlphaPeriod",
    "hindiNumPeriod",
    "ea1JpnChsDbPeriod",
    "hindiNumParenR",
    "hindiAlpha1Period",
];

/// A font by its number.
pub(crate) struct Font {
    pub name: String,
    /// Whether its characters are signs without a meaning of their own.
    is_symbol: bool,
    pub info: FontInfo,
}

impl Font {
    /// Reads `FontEntityAtom` (MS-PPT 2.9.10).
    pub fn read(bytes: &[u8]) -> Self {
        let name = utf16(bytes.get(..64).unwrap_or(bytes));
        let kind = u8_at(bytes, 67).unwrap_or(0);
        Self {
            name: name.split('\0').next().unwrap_or_default().to_owned(),
            is_symbol: u8_at(bytes, 64) == Some(2),
            info: FontInfo {
                class: match (kind >> 4, kind & 3) {
                    (3, _) | (_, 1) => Some(FontClass::Mono),
                    (1, _) => Some(FontClass::Serif),
                    (2, _) => Some(FontClass::Sans),
                    _ => None,
                },
                ..Default::default()
            },
        }
    }
}

/// What a character stands for that is a sign for something else.
#[derive(Clone, Copy)]
enum Field {
    SlideNumber,
    /// The present date in one of the formats.
    Date(u32),
    /// What the slide says.
    SharedDate,
    SharedHeader,
    SharedFooter,
}

/// Values that apply from a position on, in order.
struct Spans<T>(Vec<(usize, T)>);

impl<T> Default for Spans<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Spans<T> {
    fn index(&self, position: usize) -> Option<usize> {
        let after = self.0.partition_point(|(start, _)| *start <= position);
        after.checked_sub(1)
    }

    fn at(&self, position: usize) -> Option<&T> {
        Some(&self.0[self.index(position)?].1)
    }

    /// Reads values with the number of their characters in front.
    fn read<'a>(
        bytes: &mut Cursor<'a>,
        len: usize,
        mut read: impl FnMut(&mut Cursor<'a>) -> Option<T>,
    ) -> Self {
        let mut out = Vec::new();
        let mut start = 0_usize;
        // The end of the last paragraph counts, too.
        while start <= len
            && let Some(count) = bytes.double()
            && let Some(value) = read(bytes)
        {
            out.push((start, value));
            start = start.saturating_add(count.max(1) as usize);
        }
        Self(out)
    }
}

use crate::style::Cursor;

/// A text as it is in the file.
#[derive(Default)]
struct Source {
    /// Its kind.
    kind: usize,
    units: Vec<u16>,
    lines: Spans<(usize, Lines)>,
    letters: Spans<Letters>,
    languages: Spans<Option<u16>>,
    ruler: Ruler,
    fields: HashMap<usize, Field>,
    /// Links with where they lead, if that is known.
    links: Vec<(Range<usize>, Option<Arc<LinkTarget>>)>,
    additions: Vec<Lines>,
}

impl<'a> Reader<'a> {
    /// The paragraphs of a shape from the text and the data that it has.
    pub fn paragraphs(&mut self, text: &'a [u8], data: &'a [u8]) -> Vec<Paragraph> {
        if self.units > MAX_UNITS {
            return Vec::new();
        }
        let mut source = Source {
            kind: OTHER,
            ..Default::default()
        };
        // The texts of titles and outlines can be in the list of slides.
        let outline = Records(text).find(|part| part.kind == kind::OUTLINE_TEXT);
        let number = outline.and_then(|part| u32_at(part.body, 0));
        if let Some(number) = number {
            let own = self.scope.texts.get(number as usize).copied();
            self.read_text(own.unwrap_or_default(), &mut source);
            if let Some(numbers) = self.outline_numbers.get(&(self.scope.id, number)) {
                source.additions.clone_from(numbers);
            }
        }
        let ruler = std::mem::take(&mut source.ruler);
        self.read_text(text, &mut source);
        let own = std::mem::replace(&mut source.ruler, ruler);
        source.ruler.apply(&own);
        let data = foliarch_art::Record {
            kind: 0,
            instance: 0,
            body: data,
        };
        let mut additions = crate::file::additions(&data).into_iter().flatten();
        if let Some(numbers) = additions.find(|part| part.kind == kind::NUMBERS) {
            source.additions = addition_list(numbers.body);
        }
        self.units += source.units.len();
        if self.units > MAX_UNITS {
            self.too_much_text();
            return Vec::new();
        }
        self.divided(&source)
    }

    /// Reads the text that starts at a header, up to the next one.
    fn read_text(&self, bytes: &'a [u8], out: &mut Source) {
        let mut formats = None;
        let mut languages = None;
        let mut click = None;
        let mut has_header = false;
        for part in Records(bytes) {
            let position = || u32_at(part.body, 0).unwrap_or(u32::MAX) as usize;
            match part.kind {
                kind::SLIDE_PLACE => break,
                kind::TEXT_HEADER if has_header => break,
                kind::TEXT_HEADER => {
                    has_header = true;
                    out.kind = position();
                }
                kind::TEXT_WIDE => {
                    let units = part.body.as_chunks().0.iter();
                    out.units = units.map(|unit| u16::from_le_bytes(*unit)).collect();
                }
                kind::TEXT_NARROW => {
                    out.units = part.body.iter().map(|unit| u16::from(*unit)).collect();
                }
                kind::TEXT_FORMATS => formats = Some(part.body),
                kind::LANGUAGES => languages = Some(part.body),
                kind::RULER => out.ruler = Ruler::read(part.body),
                kind::SLIDE_NUMBER => {
                    out.fields.insert(position(), Field::SlideNumber);
                }
                kind::DATE => {
                    let format = u32::from(u8_at(part.body, 4).unwrap_or(0)).min(12) + 1;
                    out.fields.insert(position(), Field::Date(format));
                }
                kind::SHARED_DATE => {
                    out.fields.insert(position(), Field::SharedDate);
                }
                kind::SHARED_HEADER => {
                    out.fields.insert(position(), Field::SharedHeader);
                }
                kind::SHARED_FOOTER => {
                    out.fields.insert(position(), Field::SharedFooter);
                }
                // The first instance is for clicks, the other for the pointer.
                kind::CLICK if part.instance == 0 => {
                    let action = part.part(kind::CLICK_ATOM);
                    let action = action.and_then(|atom| u8_at(atom.body, 8));
                    let acts = action.is_some_and(|action| action != 0);
                    click = acts.then(|| self.click(&part));
                }
                kind::LINK_RANGE if part.instance == 0 => {
                    let end = u32_at(part.body, 4).unwrap_or(0) as usize;
                    let target = click.take().filter(|_| position() < end);
                    let link = |target: Option<_>| (position()..end, target.map(Arc::new));
                    out.links.extend(target.map(link));
                }
                _ => {}
            }
        }
        out.links.sort_by_key(|(range, _)| range.start);
        let len = out.units.len();
        if let Some(formats) = formats {
            let mut cursor = Cursor(formats);
            out.lines = Spans::read(&mut cursor, len, |cursor| {
                Some((cursor.word()?.into(), Lines::read(cursor)?))
            });
            out.letters = Spans::read(&mut cursor, len, Letters::read);
        }
        if let Some(languages) = languages {
            out.languages = Spans::read(&mut Cursor(languages), len, language);
        }
    }

    fn too_much_text(&mut self) {
        self.painter.diagnostics.report(
            DiagnosticKind::Unsupported,
            "ppt.text",
            "a presentation has too much text; the rest was left out",
        );
    }

    /// Counts paragraphs and runs, of which a small file can have many.
    fn take_item(&mut self) -> bool {
        if self.items == MAX_ITEMS {
            self.too_much_text();
            return false;
        }
        self.items += 1;
        true
    }

    fn divided(&mut self, source: &Source) -> Vec<Paragraph> {
        let mut out: Vec<Paragraph> = Vec::new();
        let mut numbers = Numbers::default();
        let mut start = 0;
        loop {
            if !self.take_item() {
                break;
            }
            let rest = &source.units[start..];
            let len = rest.iter().position(|unit| *unit == 0xD);
            let end = start + len.unwrap_or(rest.len());
            out.push(self.paragraph(source, start..end, &mut numbers));
            if len.is_none() {
                break;
            }
            start = end + 1;
        }
        // The space around paragraphs does not count at the edges.
        if let Some(first) = out.first_mut() {
            first.props.space_before = None;
        }
        if let Some(last) = out.last_mut() {
            last.props.space_after = None;
        }
        out
    }

    fn paragraph(
        &mut self,
        source: &Source,
        range: Range<usize>,
        numbers: &mut Numbers,
    ) -> Paragraph {
        let own = source.lines.at(range.start);
        let level = own.map_or(0, |(level, _)| *level).min(LEVELS - 1);
        let styles = self.scope.styles.clone();
        let (mut lines, usual) = styles.level(source.kind, level).clone();
        lines.apply(&source.ruler.levels[level]);
        if let Some((_, own)) = own {
            lines.apply(own);
        }
        let letters = |position| {
            let mut out = usual.clone();
            if let Some(own) = source.letters.at(position) {
                out.apply(own);
            }
            out
        };
        let addition = letters(range.start).addition.unwrap_or(0);
        if let Some(addition) = source.additions.get(usize::from(addition)) {
            lines.apply(addition);
        }

        let mut runs = Vec::new();
        let mut at = range.start;
        while at < range.end && self.take_item() {
            let link_at = |position| {
                let after = source
                    .links
                    .partition_point(|(range, _)| range.start <= position);
                let index = after.checked_sub(1)?;
                source.links[index].0.contains(&position).then_some(index)
            };
            let state = |position| {
                (
                    source.letters.index(position),
                    source.languages.index(position),
                    link_at(position),
                )
            };
            let own = state(at);
            let field = source.fields.get(&at);
            let next = |position: &usize| {
                field.is_none() && !source.fields.contains_key(position) && state(*position) == own
            };
            let end = (at + 1..range.end)
                .take_while(next)
                .last()
                .map_or(at + 1, |last| last + 1);
            let letters = letters(at);
            let own_language = source.languages.at(at).copied().flatten();
            let tag = own_language.or(styles.language).and_then(word::language);
            let mut props = self.run_props(&letters, tag);
            let link = own.2.and_then(|index| source.links[index].1.clone());
            if own.2.is_some() {
                let color = self.scope.colors.get(LINK_COLOR);
                props.color = color.copied().map(Color::Rgb).or(props.color);
                props.underline = Some(Some(Underline::default()));
            }
            let units = &source.units[at..end];
            let pieces = match field {
                Some(field) => self.field(*field, tag),
                None => self.pieces(units, &letters),
            };
            for (font, content) in pieces {
                let mut props = props.clone();
                if let Some(font) = font {
                    props.font = Some(font);
                }
                runs.push(Run {
                    props: props.into(),
                    link: link.clone(),
                    content: vec![content],
                    ..Default::default()
                });
            }
            at = end;
        }
        let mark = match runs.first() {
            Some(first) => first.props.clone(),
            None => self.run_props(&letters(range.start), None).into(),
        };
        let sizes = runs.iter().filter_map(|run| run.props.size);
        let size = sizes.max().or(mark.size).unwrap_or_default().0 as f32;

        let start = distance(lines.text_start.unwrap_or(0));
        let mut first = distance(lines.bullet_start.unwrap_or(0)) - start;
        let mut tabs = TabStops::default();
        for [position, kind] in lines.tabs.iter().flatten() {
            tabs.set(TabStop {
                position: distance(position.cast_signed()),
                align: match kind {
                    1 => TabAlign::Center,
                    2 => TabAlign::End,
                    3 => TabAlign::Decimal,
                    _ => TabAlign::Start,
                },
                leader: None,
            });
        }
        let mut own_label = None;
        // Empty paragraphs have no bullet and do not end a list.
        if !runs.is_empty() {
            if let Some(mut label) = self.label(&lines, level, numbers, &mark) {
                slide::hang(&mut label, start, &mut first, &mut tabs, true);
                runs.insert(0, label);
                own_label = Some(level as u8);
            }
            first = first.max(-start);
        }
        // Distances are in percent of the size of the text if they have no sign.
        let space = |value: Option<i16>| {
            let value = value.unwrap_or(0);
            Some(ParagraphSpace::Fixed(match value < 0 {
                true => distance(value.saturating_neg()),
                false => Twips((f32::from(value) * size / 100.0) as i32),
            }))
        };
        let rtl = lines.is_rtl == Some(true);
        let props = ParagraphProps {
            // The names of alignments are those of the sides of the page.
            alignment: Some(match lines.align.unwrap_or(0) {
                1 => Alignment::Center,
                2 if rtl => Alignment::Start,
                2 => Alignment::End,
                3 | 6 => Alignment::Justify,
                4 | 5 => Alignment::Distribute,
                _ if rtl => Alignment::End,
                _ => Alignment::Start,
            }),
            indent_start: Some(start),
            first_line: Some(first),
            space_before: space(lines.before),
            space_after: space(lines.after),
            line_height: LineHeight::from(match lines.line.unwrap_or(100) {
                exact @ ..0 => LineSpacing::Exact(distance(exact.saturating_neg())),
                part => LineSpacing::Multiple((i32::from(part) * 240 / 100).max(24)),
            }),
            rtl: Some(rtl),
            tabs,
            default_tab: lines
                .tab_size
                .map(|size| distance(size.cast_signed()))
                .filter(|size| *size > Twips::ZERO),
            // Lines stay together only on pages.
            widow_control: Some(false),
            ..Default::default()
        };
        Paragraph {
            props: props.into(),
            mark,
            label: own_label,
            runs,
            ..Default::default()
        }
    }

    fn font(&self, number: Option<u16>) -> Option<&Font> {
        let font = self.fonts.get(usize::from(number?))?;
        (!font.name.is_empty()).then_some(font)
    }

    fn run_props(&self, letters: &Letters, language: Option<&str>) -> RunProps {
        let name = |number| self.font(number).map(|font| font.name.clone());
        let font = name(letters.font).or_else(|| name(Some(0)));
        let size = Twips(i32::from(letters.size.unwrap_or(18).clamp(1, 4000)) * 20);
        let bold = Some(letters.bold == Some(true));
        let italic = Some(letters.italic == Some(true));
        let scheme = self.scope.colors;
        // The second colour of a slide is that of text.
        let color = match letters.color {
            Some(color) => Some(color.resolve(scheme)),
            None => scheme.get(1).copied(),
        };
        RunProps {
            font_east_asia: name(letters.east_asian_font).or_else(|| font.clone()),
            font_complex: name(letters.complex_font).or_else(|| font.clone()),
            font,
            size: Some(size),
            size_complex: Some(size),
            bold,
            bold_complex: bold,
            italic,
            italic_complex: italic,
            underline: Some((letters.underline == Some(true)).then(Underline::default)),
            shadow: letters.shadow,
            relief: (letters.embossed == Some(true)).then_some(Relief::Embossed),
            vertical_align: Some(match letters.raise.unwrap_or(0) {
                1.. => VerticalAlign::Superscript,
                0 => VerticalAlign::Baseline,
                _ => VerticalAlign::Subscript,
            }),
            color: color.map(Color::Rgb),
            kerning: Some(true),
            language: language.map(Into::into),
            language_east_asia: language.map(Into::into),
            ..Default::default()
        }
    }

    /// Text with its tabs and breaks, and the font of characters that have
    /// another one.
    fn pieces(&self, units: &[u16], letters: &Letters) -> Vec<(Option<String>, Inline)> {
        let symbols = self.font(letters.symbol_font);
        let is_symbol = self.font(letters.font).is_some_and(|font| font.is_symbol);
        let mut out: Vec<(Option<String>, Inline)> = Vec::new();
        for c in char::decode_utf16(units.iter().copied()) {
            let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
            let item = match c {
                '\t' => Inline::Tab,
                '\u{B}' => Inline::Break(BreakKind::Line),
                '\0'..' ' => continue,
                _ => {
                    let c = if is_symbol { symbol(c) } else { c };
                    let own = symbols.filter(|_| ('\u{F000}'..='\u{F0FF}').contains(&c));
                    let font = own.map(|font| font.name.clone());
                    if let Some((last, Inline::Text(text))) = out.last_mut()
                        && *last == font
                    {
                        text.push(c);
                        continue;
                    }
                    out.push((font, Inline::Text(c.into())));
                    continue;
                }
            };
            out.push((None, item));
        }
        out
    }

    fn field(&mut self, field: Field, language: Option<&str>) -> Vec<(Option<String>, Inline)> {
        let headers = &self.scope.headers;
        let text = match field {
            Field::SlideNumber => return vec![(None, Inline::Field(FieldKind::Page(None)))],
            Field::Date(format) => self.date(format, language),
            Field::SharedDate => match headers.shown_date.clone() {
                ShownDate::Present(format) => self.date(format, language),
                ShownDate::Text(text) => text,
            },
            Field::SharedHeader => headers.header_text.clone(),
            Field::SharedFooter => headers.footer_text.clone(),
        };
        match text.is_empty() {
            true => Vec::new(),
            false => vec![(None, Inline::Text(text))],
        }
    }

    /// The present date, which the file does not store.
    fn date(&mut self, format: u32, language: Option<&str>) -> String {
        let shown = |now: Moment| slide_date(format, language, now);
        self.now.and_then(shown).unwrap_or_else(|| {
            self.painter.diagnostics.report(
                DiagnosticKind::Unsupported,
                "ppt.date",
                "a date was left out, because its format or the present time is not known",
            );
            String::new()
        })
    }

    /// The bullet or number of a paragraph, formatted like its first run.
    fn label(
        &mut self,
        lines: &Lines,
        level: usize,
        numbers: &mut Numbers,
        first: &RunProps,
    ) -> Option<Run> {
        let has_bullet = lines.has_bullet == Some(true);
        let is_numbered = has_bullet && lines.is_numbered == Some(true);
        if !is_numbered {
            numbers.end(level);
        }
        numbers.end(level + 1);
        if !has_bullet {
            return None;
        }
        let mut props = slide::label_props(first);
        if let Some(color) = lines.color.filter(|_| lines.has_color == Some(true)) {
            props.color = Some(Color::Rgb(color.resolve(self.scope.colors)));
        }
        if let Some(size) = lines.size.filter(|_| lines.has_size == Some(true)) {
            let text = first.size.unwrap_or_default().0;
            let size = match size < 0 {
                true => i32::from(size.saturating_neg()) * 20,
                false => text * i32::from(size.clamp(25, 400)) / 100,
            };
            props.size = Some(Twips(size.max(2)));
            props.size_complex = props.size;
        }
        if is_numbered {
            // A symbol font has no letters for numbers.
            let [kind, start] = lines.numbers.unwrap_or([3, 1]);
            let kind = NUMBER_KINDS
                .get(usize::from(kind))
                .unwrap_or(&"arabicPeriod");
            let number = numbers.next(level, kind, start.into());
            return Some(Run {
                props: props.into(),
                content: vec![Inline::Text(number)],
                ..Default::default()
            });
        }
        let picture = lines.picture.filter(|number| *number != u16::MAX);
        if let Some(record) = picture.and_then(|number| self.bullets.get(&number).copied())
            && let Some(image) = self.painter.image(record, picture_file)
        {
            let size = props.size.unwrap_or_default();
            let drawing = Drawing::new(image.content([0.0; 4]), size, size);
            return Some(Run {
                props: props.into(),
                content: vec![Inline::Drawing(Arc::new(drawing))],
                ..Default::default()
            });
        }
        let font = self.font(lines.font.filter(|_| lines.has_font == Some(true)));
        let bullet = char::from_u32(lines.bullet.unwrap_or(0x2022).into());
        let mut bullet = bullet.filter(|c| *c >= ' ').unwrap_or('\u{2022}');
        if let Some(font) = font {
            if font.is_symbol {
                bullet = symbol(bullet);
            }
            props.font = Some(font.name.clone());
            props.font_east_asia = Some(font.name.clone());
        }
        Some(Run {
            props: props.into(),
            content: vec![Inline::Text(bullet.into())],
            ..Default::default()
        })
    }

    /// Where a click leads (MS-PPT 2.8.4).
    pub fn click(&self, click: &foliarch_art::Record) -> Option<LinkTarget> {
        /// Kinds of actions.
        const JUMP: u8 = 3;
        const LINK: u8 = 4;
        let atom = click.part(kind::CLICK_ATOM)?;
        let slide = |index: Option<usize>| {
            let index = index.filter(|index| *index < self.slide_ids.len())?;
            Some(LinkTarget::Bookmark(crate::slide_name(index)))
        };
        match u8_at(atom.body, 8)? {
            JUMP => {
                let own = self.scope.index;
                slide(match u8_at(atom.body, 10)? {
                    1 => own.map(|index| index + 1),
                    2 => own.and_then(|index| index.checked_sub(1)),
                    3 => Some(0),
                    4 => self.slide_ids.len().checked_sub(1),
                    _ => None,
                })
            }
            LINK => {
                let [target, place] = self.links.get(&u32_at(atom.body, 4)?)?;
                if !target.is_empty() {
                    let sign = if place.is_empty() { "" } else { "#" };
                    return Some(LinkTarget::Uri(format!("{target}{sign}{place}")));
                }
                // The number of a slide, its place and its title.
                let id: u32 = place.split(',').next()?.trim().parse().ok()?;
                slide(self.slide_ids.iter().position(|slide| *slide == id))
            }
            _ => None,
        }
    }
}

/// Reads the targets of links by their number (MS-PPT 2.10.1): an address, and
/// a place in what it leads to.
pub(crate) fn links(document: &foliarch_art::Record) -> HashMap<u32, [String; 2]> {
    let list = document.part(kind::LINKS);
    let links = list.into_iter().flat_map(|list| list.parts());
    let links = links.filter(|part| part.kind == kind::LINK);
    let read = |link: foliarch_art::Record| {
        let id = u32_at(link.part(kind::LINK_ATOM)?.body, 0)?;
        let string = |instance| {
            let mut parts = link.parts();
            let found = parts.find(|part| part.kind == kind::STRING && part.instance == instance);
            found.map(|found| text(&found)).unwrap_or_default()
        };
        let (target, place) = (string(1), string(3));
        let target = match target.is_empty() && place.is_empty() {
            true => address(&string(0)),
            false => target,
        };
        Some((id, [target, place]))
    };
    links.filter_map(read).collect()
}

/// The address in the shown text of a link that has nothing else.
fn address(shown: &str) -> String {
    let shown = shown.trim();
    if shown.contains("://") || shown.starts_with("mailto:") {
        return shown.to_owned();
    }
    let is_word = !shown.contains(char::is_whitespace);
    match shown {
        _ if shown.starts_with("www.") && is_word => format!("http://{shown}"),
        _ if shown.contains('@') && is_word => format!("mailto:{shown}"),
        _ => String::new(),
    }
}

/// Reads the additions to the texts in the list of slides, by the number of the
/// slide and that of the text (MS-PPT 2.4.22.10).
pub(crate) fn outline_numbers(document: &foliarch_art::Record) -> HashMap<(u32, u32), Vec<Lines>> {
    let mut out = HashMap::new();
    let info = document.part(kind::INFO);
    let parts = info.and_then(|info| crate::file::additions(&info));
    for part in parts.into_iter().flatten() {
        if part.kind != kind::OUTLINE_NUMBERS {
            continue;
        }
        let mut key = None;
        for part in part.parts() {
            match part.kind {
                kind::OUTLINE_NUMBERS_HEADER => {
                    key = u32_at(part.body, 0).map(|id| (id, u32::from(part.instance)));
                }
                kind::NUMBERS => {
                    if let Some(key) = key.take() {
                        out.entry(key).or_insert_with(|| addition_list(part.body));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Reads the pictures that replace bullets, by their number (MS-PPT 2.9.73).
pub(crate) fn bullets<'a>(document: &foliarch_art::Record<'a>) -> HashMap<u16, &'a [u8]> {
    let info = document.part(kind::INFO);
    let parts = info.and_then(|info| crate::file::additions(&info));
    let lists = parts.into_iter().flatten();
    let lists = lists.filter(|part| part.kind == kind::BULLET_PICTURES);
    let pictures = lists.flat_map(|list| list.parts());
    pictures
        .filter(|part| part.kind == kind::BULLET_PICTURE)
        // Two bytes describe the picture.
        .filter_map(|part| Some((part.instance, part.body.get(2..)?)))
        .collect()
}

/// The character of a symbol font at the place of another one.
fn symbol(c: char) -> char {
    let place = u32::from(c);
    match place {
        0x20..=0xFF => char::from_u32(0xF000 | place).unwrap_or(c),
        _ => c,
    }
}

/// A distance in units of 1/576 inch.
fn distance(units: i16) -> Twips {
    Twips(i32::from(units) * 5 / 2)
}

/// The colours of a slide or master (MS-PPT 2.4.17).
pub(crate) fn colors(container: &foliarch_art::Record) -> Option<Vec<word::Rgb>> {
    let mut parts = container.parts();
    let own = parts.find(|part| part.kind == kind::COLORS && part.instance == 1)?;
    let colors = own.body.as_chunks::<4>().0.iter();
    let colors: Vec<_> = colors.map(|c| word::Rgb(c[0], c[1], c[2])).collect();
    (colors.len() >= 8).then_some(colors)
}

/// The number at a place of the shape's data that tells which placeholder it
/// is.
pub(crate) fn placeholder(data: &[u8]) -> Option<u8> {
    let atom = Records(data).find(|part| part.kind == kind::PLACEHOLDER)?;
    u8_at(atom.body, 4).filter(|kind| *kind != 0)
}

/// Left, top, right and bottom edge of a shape on a slide in units of 1/576
/// inch (MS-PPT 2.7.1).
pub(crate) fn edges(anchor: &[u8]) -> Option<[i32; 4]> {
    let is_small = anchor.len() < 16;
    let edge = |i: usize| match is_small {
        true => u16_at(anchor, 2 * i).map(|v| v.cast_signed().into()),
        false => foliarch_art::bytes::i32_at(anchor, 4 * i),
    };
    Some([edge(1)?, edge(0)?, edge(2)?, edge(3)?])
}
