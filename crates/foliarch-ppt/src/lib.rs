//! Reads the binary presentations of PowerPoint 97 to 2003 (MS-PPT).
//!
//! The formats of the structures are those of Microsoft's specification. Where
//! it leaves open what PowerPoint does, the reader follows LibreOffice's
//! importer in `filter/source/msfilter/svdfppt.cxx` (MPL-2.0) and craft-libs'
//! `ppt-binary` (MIT or Apache-2.0).

mod file;
mod style;
mod text;

use std::collections::HashMap;
use std::rc::Rc;

use foliarch_art::bytes::{i32_at, u8_at, u16_at, u32_at};
use foliarch_art::{
    FILL_SWITCHES, Host, LINE_SWITCHES, PICTURE, PICTURE_FRAME, Page, Painter, Properties, Record,
    Records, Shape, Store, object, summary, text_box, upright,
};
use foliarch_core::calendar::Moment;
use foliarch_core::drawing::{DrawingContent, TextBox};
use foliarch_core::slide::{Presentation, Purpose, Slide, SlideLayout, SlideObject};
use foliarch_core::word::{Block, Inline, Paragraph, Rgb, TextDirection};
use foliarch_core::{DiagnosticKind, Diagnostics, Limits, Result, Twips};

use crate::file::{Headers, Listed, kind};
use crate::style::{Lines, StyleSheet};
use crate::text::Font;

const TEXT_BOX: u16 = 202;

/// Numbers of properties.
const TEXT_WRAPPING: u16 = 0x85;
const LETTER_DIRECTION: u16 = 0x89;
const MASTER_SHAPE: u16 = 0x301;
const DESCRIPTION: u16 = 0x381;
const SHAPE_SWITCHES: u16 = 0x3BF;

/// The colours of a presentation that has none.
const USUAL_COLORS: [Rgb; 8] = [
    Rgb(255, 255, 255),
    Rgb(0, 0, 0),
    Rgb(128, 128, 128),
    Rgb(0, 0, 0),
    Rgb(187, 224, 227),
    Rgb(51, 51, 153),
    Rgb(0, 153, 153),
    Rgb(153, 204, 0),
];

/// Placeholders (MS-PPT 2.13.23) on masters.
const MASTER_DATE: u8 = 7;
const MASTER_NUMBER: u8 = 8;
const MASTER_FOOTER: u8 = 9;
const MASTER_HEADER: u8 = 10;

/// What a slide or master takes from the master that it follows.
#[derive(Clone, Copy)]
struct Follows {
    /// Kind of its layout.
    layout: u32,
    master: u32,
    objects: bool,
    colors: bool,
    background: bool,
}

impl Follows {
    /// Reads `SlideAtom` (MS-PPT 2.5.10).
    fn read(container: &Record) -> Self {
        let atom = container.part(kind::SLIDE_ATOM).map(|atom| atom.body);
        let atom = atom.unwrap_or_default();
        let flags = u16_at(atom, 20).unwrap_or(7);
        Self {
            layout: u32_at(atom, 0).unwrap_or(u32::MAX),
            master: u32_at(atom, 12).unwrap_or(0),
            objects: flags & 1 != 0,
            colors: flags & 2 != 0,
            background: flags & 4 != 0,
        }
    }
}

/// A master, or a title master, which follows another one.
struct Master<'a> {
    id: u32,
    follows: Follows,
    /// Index of the one that a title master follows.
    parent: Option<usize>,
    texts: Vec<&'a [u8]>,
    page: Page<'a>,
    /// What the shapes that follow its own look like, by their number.
    looks: HashMap<u32, Properties<'a>>,
    /// Numbers of the shapes for the title and the text.
    title: Option<u32>,
    body: Option<u32>,
    styles: Rc<StyleSheet>,
}

/// What is known where a text is.
struct Scope<'a> {
    /// Number of the slide in the file.
    id: u32,
    /// Its index; none for a master.
    index: Option<usize>,
    /// Its texts in the list of slides.
    texts: Vec<&'a [u8]>,
    styles: Rc<StyleSheet>,
    colors: &'a [Rgb],
    headers: Headers,
}

/// Reads the shapes and texts of slides.
struct Reader<'a> {
    painter: Painter<'a>,
    fonts: Vec<Font>,
    links: HashMap<u32, [String; 2]>,
    outline_numbers: HashMap<(u32, u32), Vec<Lines>>,
    /// Pictures in the place of bullets.
    bullets: HashMap<u16, &'a [u8]>,
    slide_ids: Vec<u32>,
    now: Option<Moment>,
    masters: Vec<Master<'a>>,
    scope: Scope<'a>,
    /// Paragraphs and runs so far.
    items: usize,
    /// Characters of all texts so far.
    units: usize,
}

/// Reads a presentation. Dates in it are those of `now`.
///
/// # Errors
///
/// Fails if the presentation is encrypted, damaged beyond use, of a version
/// before PowerPoint 97 or exceeds a limit.
pub fn import_ppt(
    input: &[u8],
    now: Option<Moment>,
    limits: &Limits,
) -> Result<(Presentation, Diagnostics)> {
    let streams = file::streams(input, limits)?;
    let file = file::structure(&streams.user, &streams.document)?;
    let document = file.document;

    // The colours of every slide come first, because shapes refer to them.
    let mut palettes = vec![USUAL_COLORS.to_vec()];
    let mut add = |colors: Vec<Rgb>| {
        let known = palettes.iter().position(|known| *known == colors);
        known.unwrap_or_else(|| {
            palettes.push(colors);
            palettes.len() - 1
        })
    };
    let mut master_colors: HashMap<u32, usize> = HashMap::new();
    // Title masters come after those that they follow.
    let (main, titles): (Vec<_>, Vec<_>) = file
        .masters
        .into_iter()
        .partition(|master| master.record.kind == kind::MASTER);
    let first = main.first().map(|master| master.id);
    let main_count = main.len();
    let masters: Vec<_> = main.into_iter().chain(titles).collect();
    for (number, listed) in masters.iter().enumerate() {
        let follows = Follows::read(&listed.record);
        let parent = (number >= main_count).then_some(follows.master);
        let above = parent.and_then(|id| master_colors.get(&id).copied());
        let own = text::colors(&listed.record).filter(|_| above.is_none() || !follows.colors);
        let index = own.map(&mut add).or(above).unwrap_or(0);
        master_colors.entry(listed.id).or_insert(index);
    }
    let slide_colors: Vec<usize> = file
        .slides
        .iter()
        .map(|listed| {
            let follows = Follows::read(&listed.record);
            let above = master_colors.get(&follows.master);
            let above = above.or_else(|| master_colors.get(&first?)).copied();
            let own = text::colors(&listed.record).filter(|_| above.is_none() || !follows.colors);
            own.map(&mut add).or(above).unwrap_or(0)
        })
        .collect();

    let drawings = document.part(kind::DRAWINGS).map(|part| part.body);
    let (mut store, _) = Store::read(drawings.unwrap_or_default(), &[]);
    let atom = document.part(kind::DOCUMENT_ATOM).map(|atom| atom.body);
    let atom = atom.unwrap_or_default();
    let slide_ids: Vec<u32> = file.slides.iter().map(|slide| slide.id).collect();
    let environment = document.part(kind::ENVIRONMENT);
    let fonts = environment.and_then(|part| part.part(kind::FONTS));
    let fonts = fonts.into_iter().flat_map(|fonts| fonts.parts());
    let fonts = fonts.filter(|part| part.kind == kind::FONT);
    let styles = Rc::new(StyleSheet::new(&document, None));
    let mut reader = Reader {
        painter: Painter::new(
            std::mem::take(&mut store.pictures),
            &streams.pictures,
            limits,
        ),
        fonts: fonts.map(|font| Font::read(font.body)).collect(),
        links: text::links(&document),
        outline_numbers: text::outline_numbers(&document),
        bullets: text::bullets(&document),
        slide_ids,
        now,
        masters: Vec::new(),
        scope: Scope {
            id: 0,
            index: None,
            texts: Vec::new(),
            styles: styles.clone(),
            colors: &palettes[0],
            headers: Headers::default(),
        },
        items: 0,
        units: 0,
    };
    for listed in masters {
        let page = page(&mut store, &listed.record);
        reader.add_master(&document, &listed, page);
    }

    let mut out = Presentation {
        size: size(atom),
        first_number: u16_at(atom, 32).unwrap_or(1).into(),
        fonts: reader
            .fonts
            .iter()
            .map(|font| (font.name.clone(), font.info.clone()))
            .collect(),
        metadata: summary::metadata(&streams.summary),
        ..Default::default()
    };
    // Title slides can go without what the others show.
    let omits_on_titles = u8_at(atom, 37).is_some_and(|omits| omits != 0);
    let shared_headers = Headers::read(&document, 3).unwrap_or_default();
    // Masters look different with other colours.
    let mut layouts: HashMap<(usize, usize), usize> = HashMap::new();
    for (index, listed) in file.slides.iter().enumerate() {
        let follows = Follows::read(&listed.record);
        let colors = slide_colors[index];
        let mut slide = Slide {
            name: slide_name(index),
            hidden: is_hidden(&listed.record),
            shows_layout: follows.objects,
            ..Default::default()
        };
        if slide.hidden {
            out.slides.push(slide);
            continue;
        }
        let mut masters = reader.masters.iter();
        let master = masters.position(|master| master.id == follows.master);
        let master = master.or_else(|| (main_count > 0).then_some(0));
        let mut headers = Headers::read(&listed.record, 0).unwrap_or(shared_headers.clone());
        if follows.layout == 0 && omits_on_titles {
            (headers.date, headers.number, headers.footer) = (false, false, false);
        }
        if let Some(master) = master {
            let layout = *layouts.entry((master, colors)).or_insert_with(|| {
                out.layouts.push(reader.layout(master, &palettes[colors]));
                out.layouts.len() - 1
            });
            slide.layout = Some(layout);
        }
        let own = page(&mut store, &listed.record);
        reader.scope = Scope {
            id: listed.id,
            index: Some(index),
            texts: listed.texts.clone(),
            styles: master
                .map_or(&styles, |master| &reader.masters[master].styles)
                .clone(),
            colors: &palettes[colors],
            headers,
        };
        let layout = slide.layout.map(|layout| &out.layouts[layout]);
        let behind = layout.and_then(|layout| layout.background.as_ref());
        reader.read_slide(own, master, follows, behind, &mut slide);
        out.slides.push(slide);
    }
    let mut diagnostics = reader.painter.diagnostics;
    if store.is_exhausted() {
        diagnostics.report(
            DiagnosticKind::Unsupported,
            "ppt.shapes",
            "a presentation has too many shapes; the rest was left out",
        );
    }
    for _ in 0..file.lost {
        diagnostics.report(
            DiagnosticKind::Unsupported,
            "ppt.lost-slide",
            "a slide that is not in the file was left out",
        );
    }
    Ok((out, diagnostics))
}

/// Name that links to a slide use.
fn slide_name(index: usize) -> String {
    format!("slide{}", index + 1)
}

/// Width and height of slides, by default 10 by 7.5 inches.
fn size(atom: &[u8]) -> [Twips; 2] {
    let side = |at, usual| {
        let units = i32_at(atom, at).filter(|units| (1..=32_256).contains(units));
        Twips(units.map_or(usual, |units| units * 5 / 2))
    };
    [side(0, 14_400), side(4, 10_800)]
}

/// Whether the show leaves a slide out (`SlideShowSlideInfoAtom` in MS-PPT
/// 2.6.6).
fn is_hidden(slide: &Record) -> bool {
    let show = slide.part(kind::SLIDE_SHOW);
    let flags = show.and_then(|show| u16_at(show.body, 10));
    flags.is_some_and(|flags| flags & 4 != 0)
}

/// Reads the shapes of a slide or master.
fn page<'a>(store: &mut Store<'a>, container: &Record<'a>) -> Page<'a> {
    let drawing = container.part(kind::DRAWING);
    let page = drawing.and_then(|drawing| store.page(drawing.body));
    page.map(|(page, _)| page).unwrap_or_default()
}

/// Which placeholder a shape is.
fn placeholder(shape: &Shape) -> Option<u8> {
    text::placeholder(shape.data?)
}

impl<'a> Reader<'a> {
    fn add_master(&mut self, document: &Record<'a>, listed: &Listed<'a>, page: Page<'a>) {
        let follows = Follows::read(&listed.record);
        let is_title = listed.record.kind != kind::MASTER;
        let mut masters = self.masters.iter();
        let parent = masters.position(|master| is_title && master.id == follows.master);
        let styles = match parent {
            Some(parent) => self.masters[parent].styles.clone(),
            None => Rc::new(StyleSheet::new(document, Some(&listed.record))),
        };
        let mut looks = HashMap::new();
        let mut open: Vec<_> = page.shapes.iter().collect();
        while let Some(shape) = open.pop() {
            let mut look = shape.properties.clone();
            if let Some(above) = parent.and_then(|parent| self.look(parent, shape)) {
                look.inherit(above);
            }
            looks.insert(shape.id, look);
            open.extend(&shape.members);
        }
        let find = |wanted: [u8; 2]| {
            let mut shapes = page.shapes.iter();
            let is_wanted =
                |shape: &&Shape| placeholder(shape).is_some_and(|p| wanted.contains(&p));
            shapes.find(is_wanted).map(|shape| shape.id)
        };
        self.masters.push(Master {
            id: listed.id,
            follows,
            parent,
            texts: listed.texts.clone(),
            looks,
            title: find([1, 3]),
            body: find([2, 4]),
            page,
            styles,
        });
    }

    /// The properties of the shape on a master, or on the one that it follows,
    /// that another shape takes its look from.
    fn look(&self, master: usize, shape: &Shape) -> Option<&Properties<'a>> {
        let named = shape.properties.get(MASTER_SHAPE);
        let mut next = Some(master);
        while let Some(master) = next.map(|master| &self.masters[master]) {
            // Not all programs name the shape.
            let id = named.or_else(|| match placeholder(shape)? {
                1 | 3 | 13 | 15 | 17 => master.title,
                2 | 4 | 14 | 16 | 18 => master.body,
                _ => None,
            });
            if let Some(look) = id.and_then(|id| master.looks.get(&id)) {
                return Some(look);
            }
            next = master.parent;
        }
        None
    }

    /// A shape with everything that it takes from a master.
    fn completed(&self, mut shape: Shape<'a>, master: Option<usize>) -> Shape<'a> {
        let look = master.and_then(|master| self.look(master, &shape)).cloned();
        let is_plain =
            placeholder(&shape).is_some() || matches!(shape.kind, TEXT_BOX | PICTURE_FRAME);
        let properties = &mut shape.properties;
        properties.set_palette(self.scope.colors);
        if let Some(look) = look {
            properties.inherit(&look);
        }
        if is_plain {
            // These have neither an interior nor a line unless they say so.
            let mut plain = Properties::default();
            plain.set(FILL_SWITCHES, 1 << 20);
            plain.set(LINE_SWITCHES, 1 << 19);
            properties.inherit(&plain);
        }
        let members = std::mem::take(&mut shape.members).into_iter();
        shape.members = members
            .map(|mut member| {
                // Some programs place the members of a group on the slide.
                let on_slide = || text::edges(member.anchor?);
                member.place = member.place.or_else(on_slide);
                self.completed(member, master)
            })
            .collect();
        shape
    }

    /// The background of a slide or master.
    fn background(&mut self, page: &Page<'a>, master: Option<usize>) -> Option<DrawingContent> {
        let shape = self.completed(page.background.clone()?, master);
        self.painter.background(&shape.properties)
    }

    /// What slides of a master have in common, in the colours of one of them.
    fn layout(&mut self, index: usize, colors: &'a [Rgb]) -> SlideLayout {
        let mut out = SlideLayout::default();
        let master = &self.masters[index];
        let (follows, parent) = (master.follows, master.parent);
        self.scope = Scope {
            id: master.id,
            index: None,
            texts: master.texts.clone(),
            styles: master.styles.clone(),
            colors,
            headers: Headers::default(),
        };
        if let Some(parent) = parent {
            let page = self.masters[parent].page.clone();
            out.background = self.background(&page, Some(parent));
        }
        if parent.is_none() || !follows.background {
            let page = self.masters[index].page.clone();
            out.background = self.background(&page, Some(index)).or(out.background);
        }
        self.painter.behind.clone_from(&out.background);
        for master in [parent, Some(index)].into_iter().flatten() {
            let page = self.masters[master].page.clone();
            if master == index || follows.objects {
                for shape in &page.shapes {
                    // Placeholders only tell where the content of slides is.
                    if placeholder(shape).is_none() {
                        out.objects.extend(self.object(shape, Some(master)));
                    }
                }
            }
        }
        out
    }

    fn read_slide(
        &mut self,
        page: Page<'a>,
        master: Option<usize>,
        follows: Follows,
        behind: Option<&DrawingContent>,
        out: &mut Slide,
    ) {
        if !follows.background || master.is_none() {
            out.background = self.background(&page, master);
        }
        let behind = out.background.as_ref().or(behind);
        self.painter.behind = behind.cloned();
        if let Some(master) = master.filter(|_| follows.objects) {
            let headers = &self.scope.headers;
            let shown = [
                (MASTER_DATE, headers.date),
                (MASTER_FOOTER, headers.footer),
                (MASTER_NUMBER, headers.number),
            ];
            for (wanted, _) in shown.into_iter().filter(|(_, is_shown)| *is_shown) {
                let is_wanted = |shape: &&Shape| placeholder(shape) == Some(wanted);
                // The slide can have its own.
                if page.shapes.iter().any(|shape| is_wanted(&shape)) {
                    continue;
                }
                let mut shapes = self.masters[master].page.shapes.iter();
                if let Some(shape) = shapes.find(is_wanted).cloned() {
                    out.objects.extend(self.object(&shape, Some(master)));
                }
            }
        }
        for shape in &page.shapes {
            let object = self.object(shape, master);
            if out.title.is_none() {
                let object = object.as_ref();
                let object = object.filter(|own| own.purpose == Purpose::Title);
                out.title = object.and_then(title);
            }
            out.objects.extend(object);
        }
    }

    fn object(&mut self, shape: &Shape<'a>, master: Option<usize>) -> Option<SlideObject> {
        let twips = |edge: i32| (i64::from(edge) * 5 / 2).clamp(-1_000_000, 1_000_000) as i32;
        let edges = text::edges(shape.anchor?)?.map(twips);
        let is_empty = shape.text.is_none_or(|text| !has_text(text));
        let shape = self.completed(shape.clone(), master);
        let properties = &shape.properties;
        if properties.switch(SHAPE_SWITCHES, 1) == Some(true) {
            return None;
        }
        // Placeholders without content only show in the editor.
        if placeholder(&shape).is_some()
            && is_empty
            && !shape.is_group()
            && properties.get(PICTURE).is_none()
        {
            return None;
        }
        let [x, y, width, height] = upright(edges, properties);
        let mut drawing = object(self, &shape, [width, height]);
        drawing.description = properties.text(DESCRIPTION);
        let mut clicks = Records(shape.data.unwrap_or_default());
        let click = clicks.find(|part| part.kind == kind::CLICK && part.instance == 0);
        Some(SlideObject {
            x,
            y,
            drawing,
            link: click.and_then(|click| self.click(&click)).map(Into::into),
            purpose: match placeholder(&shape) {
                Some(13 | 15 | 17) => Purpose::Title,
                Some(MASTER_DATE | MASTER_NUMBER | MASTER_FOOTER | MASTER_HEADER) => {
                    Purpose::Margin
                }
                _ => Purpose::Content,
            },
        })
    }
}

/// Whether the records of a text have or refer to characters.
fn has_text(text: &[u8]) -> bool {
    Records(text).any(|part| match part.kind {
        kind::OUTLINE_TEXT => true,
        kind::TEXT_WIDE | kind::TEXT_NARROW => !part.body.is_empty(),
        _ => false,
    })
}

/// The words of a title.
fn title(object: &SlideObject) -> Option<String> {
    let DrawingContent::Shape(shape) = &object.drawing.content else {
        return None;
    };
    let mut out = String::new();
    for block in shape.text.as_ref()?.blocks.iter() {
        let Block::Paragraph(paragraph) = block else {
            continue;
        };
        for item in paragraph.runs.iter().flat_map(|run| &run.content) {
            match item {
                Inline::Text(text) => out.push_str(text),
                _ => out.push(' '),
            }
        }
        out.push(' ');
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (!out.is_empty()).then_some(out)
}

impl<'a> Host<'a> for Reader<'a> {
    fn painter(&mut self) -> &mut Painter<'a> {
        &mut self.painter
    }

    fn turns_text(&self) -> bool {
        true
    }

    fn text(&mut self, shape: &Shape<'a>, area: [f32; 4]) -> Option<TextBox> {
        let text = shape.text?;
        let paragraphs = self.paragraphs(text, shape.data.unwrap_or_default());
        let is_empty = |paragraph: &Paragraph| paragraph.runs.is_empty();
        if paragraphs.iter().all(is_empty) {
            return None;
        }
        let blocks = paragraphs.into_iter().map(Block::Paragraph).collect();
        let properties = &shape.properties;
        let mut out = text_box(properties, area, blocks);
        // Letters can be turned instead of lines.
        match properties.get(LETTER_DIRECTION) {
            Some(1) if out.direction == TextDirection::Horizontal => {
                out.direction = TextDirection::Down;
            }
            Some(2) => out.rotation = 180.0,
            Some(3) if out.direction == TextDirection::Horizontal => {
                out.direction = TextDirection::Up;
            }
            _ => {}
        }
        if properties.get(TEXT_WRAPPING) == Some(2) {
            out.unwrap();
        }
        Some(out)
    }
}
