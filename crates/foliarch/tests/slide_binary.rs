//! What the pages of PowerPoint 97 to 2003 presentations show, and where. The
//! presentations are built from the records of MS-PPT and MS-ODRAW.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::io::{Cursor, Read, Write};
use std::sync::LazyLock;

use common::{Word, close, find_words, word};
use foliarch::layout::{FontLibrary, Item, Layout, layout_presentation};
use foliarch::{ConvertOptions, Engine, Error, Format, Moment};
use foliarch_core::drawing::{Drawing, DrawingContent, GradientShape, Paint};
use foliarch_core::slide::Presentation;
use foliarch_core::word::{LinkTarget, Rgb};

/// Kinds of records, by their names in MS-PPT and MS-ODRAW.
const DOCUMENT: u16 = 0x3E8;
const DOCUMENT_ATOM: u16 = 0x3E9;
const SLIDE: u16 = 0x3EE;
const SLIDE_ATOM: u16 = 0x3EF;
const ENVIRONMENT: u16 = 0x3F2;
const SLIDE_PERSIST: u16 = 0x3F3;
const MASTER: u16 = 0x3F8;
const SLIDE_SHOW: u16 = 0x3F9;
const LINKS: u16 = 0x409;
const DRAWING: u16 = 0x40C;
const FONTS: u16 = 0x7D5;
const COLORS: u16 = 0x7F0;
const PLACEHOLDER: u16 = 0xBC3;
const OUTLINE_REF: u16 = 0xF9E;
const TEXT_HEADER: u16 = 0xF9F;
const TEXT_BYTES: u16 = 0xFA8;
const TEXT_FORMATS: u16 = 0xFA1;
const TEXT_STYLE: u16 = 0xFA3;
const NUMBERS: u16 = 0xFAC;
const FONT: u16 = 0xFB7;
const STRING: u16 = 0xFBA;
const LINK_ATOM: u16 = 0xFD3;
const LINK: u16 = 0xFD7;
const SLIDE_NUMBER: u16 = 0xFD8;
const HEADERS: u16 = 0xFD9;
const HEADERS_ATOM: u16 = 0xFDA;
const LINK_RANGE: u16 = 0xFDF;
const SLIDE_LIST: u16 = 0xFF0;
const CLICK: u16 = 0xFF2;
const CLICK_ATOM: u16 = 0xFF3;
const EDIT: u16 = 0xFF5;
const CURRENT_USER: u16 = 0xFF6;
const SHARED_DATE: u16 = 0xFF8;
const SHARED_FOOTER: u16 = 0xFFA;
const TAGS: u16 = 0x1388;
const TAG: u16 = 0x138A;
const TAG_DATA: u16 = 0x138B;
const PLACES: u16 = 0x1772;
const PAGE: u16 = 0xF002;
const GROUP: u16 = 0xF003;
const SHAPE: u16 = 0xF004;
const GROUP_SPACE: u16 = 0xF009;
const SHAPE_ATOM: u16 = 0xF00A;
const PROPERTIES: u16 = 0xF00B;
const TEXT: u16 = 0xF00D;
const ANCHOR: u16 = 0xF010;
const DATA: u16 = 0xF011;

const RECTANGLE: u16 = 1;
const TEXT_BOX: u16 = 202;
/// Kinds of text.
const TITLE: u32 = 0;
const BODY: u32 = 1;
const OTHER: u32 = 4;

/// Numbers of properties.
const ROTATION: u16 = 4;
const FILL_KIND: u16 = 0x180;
const FILL_COLOR: u16 = 0x181;
const FILL_SWITCHES: u16 = 0x1BF;
const LINE_SWITCHES: u16 = 0x1FF;
/// No space around text.
const TIGHT: [(u16, u32); 4] = [(0x81, 0), (0x82, 0), (0x83, 0), (0x84, 0)];
const FILLED: (u16, u32) = (FILL_SWITCHES, 0x10_0010);
const NO_LINE: (u16, u32) = (LINE_SWITCHES, 0x8_0000);

const WHITE: Rgb = Rgb(255, 255, 255);
const RED: Rgb = Rgb(255, 0, 0);
const GREEN: Rgb = Rgb(0, 255, 0);
const BLUE: Rgb = Rgb(0, 0, 255);

fn shorts(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn longs(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A record. `instance` depends on the kind.
fn atom(kind: u16, instance: u16, content: impl AsRef<[u8]>) -> Vec<u8> {
    let content = content.as_ref();
    let len = (content.len() as u32).to_le_bytes();
    [&shorts(&[instance << 4, kind])[..], &len, content].concat()
}

/// A record of records.
fn container(kind: u16, instance: u16, parts: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let content = parts.into_iter().collect::<Vec<_>>().concat();
    let mut out = atom(kind, instance, content);
    out[0] |= 0xF;
    out
}

fn string(instance: u16, text: &str) -> Vec<u8> {
    let units: Vec<_> = text.encode_utf16().collect();
    atom(STRING, instance, shorts(&units))
}

/// Text with the records that follow its characters.
fn text(kind: u32, characters: &str, rest: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let start = [
        atom(TEXT_HEADER, 0, longs(&[kind])),
        atom(TEXT_BYTES, 0, characters),
    ];
    start.into_iter().chain(rest).collect::<Vec<_>>().concat()
}

/// A shape. Its place is that of the left, top, right and bottom edge in tenths
/// of an inch.
fn shape(
    kind: u16,
    [left, top, right, bottom]: [u32; 4],
    properties: &[(u16, u32)],
    data: &[u8],
    text: Vec<u8>,
) -> Vec<u8> {
    let units = |tenths: u32| tenths * 576 / 10;
    let anchor = [top, left, right, bottom].map(units);
    let list = properties
        .iter()
        .flat_map(|(number, value)| [shorts(&[*number]), longs(&[*value])].concat());
    let list: Vec<_> = list.collect();
    container(
        SHAPE,
        0,
        [
            atom(SHAPE_ATOM, kind, longs(&[1025, 0xA00])),
            atom(PROPERTIES, properties.len() as u16, list),
            atom(ANCHOR, 0, longs(&anchor)),
            container(DATA, 0, [data.to_vec()]),
            container(TEXT, 0, [text]),
        ],
    )
}

fn placeholder(kind: u8) -> Vec<u8> {
    atom(PLACEHOLDER, 0, [0, 0, 0, 0, kind, 0, 0, 0])
}

/// A bullet with hanging lines, the size of characters in points and the number
/// of their colour, as a level of a style or for so many characters of a text.
fn formats(count: Option<u32>, bullet: Option<u16>, size: u16, color: u8) -> Vec<u8> {
    let count_only = count.map(|count| longs(&[count])).unwrap_or_default();
    let level = count.map(|_| shorts(&[0])).unwrap_or_default();
    let lines = match bullet {
        // Whether there is one, its character, and where text and bullet start.
        Some(bullet) => [longs(&[0x581]), shorts(&[1, bullet, 288, 0])].concat(),
        None => longs(&[0]),
    };
    let letters = [longs(&[0x6_0000]), shorts(&[size]), vec![0, 0, 0, color]].concat();
    [count_only.clone(), level, lines, count_only, letters].concat()
}

/// A slide or master.
struct Sheet {
    /// Shapes and groups, the lowest first.
    shapes: Vec<Vec<u8>>,
    background: Vec<(u16, u32)>,
    colors: [Rgb; 8],
    /// Whether it takes objects, colours and background from the master.
    follows: u16,
    /// Texts of its placeholders in the list of slides.
    texts: Vec<Vec<u8>>,
    rest: Vec<Vec<u8>>,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            shapes: Vec::new(),
            background: vec![(FILL_COLOR, 0x0800_0000)],
            // Background, text, two others, and what fills shapes.
            colors: [WHITE, Rgb(0, 0, 0), RED, GREEN, BLUE, RED, GREEN, BLUE],
            follows: 7,
            texts: Vec::new(),
            rest: Vec::new(),
        }
    }
}

impl Sheet {
    fn new(shapes: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self {
            shapes: shapes.into_iter().collect(),
            ..Default::default()
        }
    }

    fn build(&self, kind: u16) -> Vec<u8> {
        let master = if kind == MASTER { 0 } else { 1 };
        let head = [
            atom(GROUP_SPACE, 0, [0; 16]),
            atom(SHAPE_ATOM, 0, longs(&[1024, 5])),
        ];
        let shapes = std::iter::once(container(SHAPE, 0, head)).chain(self.shapes.clone());
        let background = shape(RECTANGLE, [0; 4], &self.background, &[], Vec::new());
        let page = container(PAGE, 0, [container(GROUP, 0, shapes), background]);
        let colors = self
            .colors
            .iter()
            .flat_map(|color| [color.0, color.1, color.2, 0]);
        let slide = [longs(&[16, 0, 0, master, 0]), shorts(&[self.follows, 0])].concat();
        let parts = [
            atom(SLIDE_ATOM, 0, slide),
            container(DRAWING, 0, [page]),
            atom(COLORS, 1, colors.collect::<Vec<_>>()),
        ];
        container(kind, 0, parts.into_iter().chain(self.rest.clone()))
    }
}

/// A presentation of 10 by 5 inches in Liberation Sans with one master.
#[derive(Default)]
struct Ppt {
    master: Sheet,
    slides: Vec<Sheet>,
    /// Records in the document.
    rest: Vec<Vec<u8>>,
    /// Versions of the first slide that were saved after the rest.
    later: Vec<Sheet>,
}

impl Ppt {
    fn new(shapes: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self {
            slides: vec![Sheet::new(shapes)],
            ..Default::default()
        }
    }

    fn document(&self) -> Vec<u8> {
        let size = longs(&[5760, 2880, 0, 0, 0, 0, 0, 0]);
        let mut font: Vec<_> = "Liberation Sans".encode_utf16().collect();
        font.resize(34, 0);
        let font = atom(FONT, 0, shorts(&font));
        // A place, and the texts that belong to it.
        let place = |number: u32, id: u32, texts: &[Vec<u8>]| {
            let place = atom(SLIDE_PERSIST, 0, longs(&[number, 0, 0, id, 0]));
            [place, texts.concat()].concat()
        };
        let slides = (3..).zip(256..).zip(&self.slides);
        let slides = slides.map(|((number, id), slide)| place(number, id, &slide.texts));
        let parts = [
            atom(DOCUMENT_ATOM, 0, [size, shorts(&[1, 0, 0, 0])].concat()),
            container(ENVIRONMENT, 0, [container(FONTS, 0, [font])]),
            container(SLIDE_LIST, 1, [place(2, 1, &[])]),
            container(SLIDE_LIST, 0, slides),
        ];
        container(DOCUMENT, 0, parts.into_iter().chain(self.rest.clone()))
    }

    /// The file. `session` is a number that only encrypted ones have.
    fn build(&self, session: Option<u32>) -> Vec<u8> {
        let mut stream = Vec::new();
        let mut before = 0;
        let mut save = |first: u32, parts: Vec<Vec<u8>>| {
            let mut places = vec![(parts.len() as u32) << 20 | first];
            for part in parts {
                places.push(stream.len() as u32);
                stream.extend(part);
            }
            let list = stream.len() as u32;
            stream.extend(atom(PLACES, 0, longs(&places)));
            let edit = stream.len() as u32;
            let mut content = vec![0, 0, before, list, 1, 0, 0];
            content.extend(session);
            stream.extend(atom(EDIT, 0, longs(&content)));
            before = edit;
        };
        let slides = self.slides.iter().map(|slide| slide.build(SLIDE));
        let parts = [self.document(), self.master.build(MASTER)];
        save(1, parts.into_iter().chain(slides).collect());
        for slide in &self.later {
            save(3, vec![slide.build(SLIDE)]);
        }
        let user = atom(CURRENT_USER, 0, longs(&[20, 0xE391_C05F, before]));
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        for (name, content) in [("/Current User", user), ("/PowerPoint Document", stream)] {
            let mut stream = file.create_stream(name).unwrap();
            stream.write_all(&content).unwrap();
        }
        file.into_inner().into_inner()
    }

    /// Reads the presentation on 2026-12-23.
    fn read(&self) -> Presentation {
        let now = Moment::parse("2026-12-23T00:05").unwrap();
        let options = ConvertOptions::new(Format::Pdf).now(now);
        let engine = Engine::builder().build();
        engine
            .read_presentation(&self.build(None), &options)
            .unwrap()
            .0
    }

    fn pages(&self) -> Layout<'static> {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        layout_presentation(&self.read(), &LIBRARY, engine.limits(), false)
            .unwrap()
            .0
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
    }

    /// The words of every page, in the order in which they are drawn.
    fn texts(&self) -> Vec<String> {
        let layout = self.pages();
        let mut out = vec![Vec::new(); layout.pages.len()];
        for word in find_words(&layout) {
            out[word.page].push(word.text);
        }
        out.into_iter().map(|words| words.join(" ")).collect()
    }
}

/// Colour and size of the text that starts with a word.
fn look_of(layout: &Layout, text: &str) -> (Rgb, f32) {
    let mut items = layout.pages.iter().flat_map(|page| &page.items);
    let found = items.find_map(|item| {
        let Item::Text(run) = item else { return None };
        // The text can be that of several runs.
        let own = &run.text[run.glyphs.first()?.text.start..];
        let is_wanted = own.trim_start().starts_with(text);
        is_wanted.then_some((run.color, run.size))
    });
    found.unwrap()
}

/// The colours of what is filled on a page, from the lowest.
fn fills(layout: &Layout, page: usize) -> Vec<Rgb> {
    let items = layout.pages[page].items.iter();
    let color = |item: &Item| match item {
        Item::Path(_, outline) => match outline.fill.as_ref()?.paint {
            Paint::Solid(color) => Some(color),
            _ => None,
        },
        _ => None,
    };
    items.filter_map(color).collect()
}

#[test]
fn text_takes_what_it_lacks_from_the_styles_and_colors_of_the_master() {
    let style = |kind: u32, size, color| {
        let level = formats(None, None, size, color);
        atom(TEXT_STYLE, kind as u16, [shorts(&[1]), level].concat())
    };
    // Placeholders have their text in the list of slides, where one says that
    // it is larger.
    let own = formats(Some(4), None, 30, 4);
    let slide = Sheet {
        texts: vec![
            text(TITLE, "heading", []),
            text(BODY, "big", [atom(TEXT_FORMATS, 0, own)]),
        ],
        colors: [WHITE, BLUE, RED, GREEN, GREEN, RED, RED, RED],
        follows: 5,
        ..Sheet::new([
            shape(
                RECTANGLE,
                [10, 10, 60, 20],
                &TIGHT,
                &placeholder(13),
                atom(OUTLINE_REF, 0, longs(&[0])),
            ),
            shape(
                RECTANGLE,
                [10, 20, 60, 30],
                &TIGHT,
                &placeholder(14),
                atom(OUTLINE_REF, 0, longs(&[1])),
            ),
        ])
    };
    let plain = shape(
        RECTANGLE,
        [10, 10, 60, 20],
        &TIGHT,
        &placeholder(13),
        text(TITLE, "plain", []),
    );
    let deck = Ppt {
        master: Sheet {
            rest: vec![style(TITLE, 20, 2), style(BODY, 10, 3)],
            ..Default::default()
        },
        slides: vec![slide, Sheet::new([plain])],
        ..Default::default()
    };
    let layout = deck.pages();
    // Colour 2 of a slide with colours of its own, and of the master.
    assert_eq!(look_of(&layout, "heading"), (RED, 400.0));
    assert_eq!(look_of(&layout, "big"), (GREEN, 600.0));
    assert_eq!(look_of(&layout, "plain"), (RED, 400.0));
    let words = find_words(&layout);
    assert!(close(word(&words, "heading").x, 1440.0));
    let (above, below) = (word(&words, "heading").y, word(&words, "big").y);
    assert!((1440.0..2880.0).contains(&above) && (2880.0..4320.0).contains(&below));
}

#[test]
fn the_last_version_of_a_slide_counts() {
    let version = |name| {
        let place = [10, 10, 60, 20];
        Sheet::new([shape(TEXT_BOX, place, &[], &[], text(OTHER, name, []))])
    };
    let deck = Ppt {
        slides: vec![version("first"), version("other")],
        later: vec![version("second"), version("third")],
        ..Default::default()
    };
    assert_eq!(deck.texts(), ["third", "other"]);

    let engine = Engine::builder().build();
    let options = ConvertOptions::new(Format::Pdf);
    let result = engine.convert(&deck.build(Some(7)), &options);
    assert!(matches!(result, Err(Error::Encrypted)));
}

#[test]
fn slides_are_found_in_files_for_two_versions_and_without_a_header() {
    let place = [10, 10, 60, 20];
    let slide = Sheet::new([shape(TEXT_BOX, place, &[], &[], text(OTHER, "slide", []))]);
    let deck = Ppt {
        slides: vec![slide],
        ..Default::default()
    };
    let mut file = cfb::CompoundFile::open(Cursor::new(deck.build(None))).unwrap();
    let mut stream = |name| {
        let mut out = Vec::new();
        let mut stream = file.open_stream(name).unwrap();
        stream.read_to_end(&mut out).unwrap();
        out
    };
    let user = stream("/Current User");
    let newer = stream("/PowerPoint Document");
    let text_of = |streams: &[(&str, &[u8])]| {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        if streams.len() > 1 {
            file.create_storage("/PP97_DUALSTORAGE").unwrap();
        }
        for (name, content) in streams {
            let mut stream = file.create_stream(name).unwrap();
            stream.write_all(content).unwrap();
        }
        let file = file.into_inner().into_inner();
        let options = ConvertOptions::new(Format::Txt);
        let (output, _) = Engine::builder().build().convert(&file, &options).unwrap();
        String::from_utf8(output).unwrap().trim().to_owned()
    };
    // What PowerPoint 95 reads is outside of the storage.
    let both = [
        ("/PowerPoint Document", &b"older"[..]),
        ("/PP97_DUALSTORAGE/PowerPoint Document", &newer),
        ("/PP97_DUALSTORAGE/Current User", &user),
    ];
    assert_eq!(text_of(&both), "slide");

    // A record before the last list that claims to be longer than the file.
    let edit = newer.len() - 36;
    let mut damaged = newer.clone();
    damaged.truncate(edit);
    damaged.extend([0, 0, 1, 0, 255, 255, 255, 0]);
    damaged.extend(&newer[edit..]);
    assert_eq!(text_of(&[("/PowerPoint Document", &damaged)]), "slide");
}

#[test]
fn hidden_slides_and_empty_placeholders_do_not_show() {
    let words = |name| shape(TEXT_BOX, [10, 10, 60, 20], &[], &[], text(OTHER, name, []));
    let filled = [(FILL_COLOR, 0xFF), FILLED];
    let empty = shape(
        RECTANGLE,
        [0, 0, 9, 9],
        &filled,
        &placeholder(14),
        Vec::new(),
    );
    let hidden = Sheet {
        rest: vec![atom(SLIDE_SHOW, 0, shorts(&[0, 0, 0, 0, 0, 4, 0, 0]))],
        ..Sheet::new([words("hidden")])
    };
    let deck = Ppt {
        // Only placeholders of the slide itself have text to show.
        master: Sheet::new([
            words("shared"),
            shape(
                RECTANGLE,
                [10, 30, 60, 40],
                &[],
                &placeholder(1),
                text(TITLE, "prompt", []),
            ),
        ]),
        slides: vec![hidden, Sheet::new([empty, words("shown")])],
        ..Default::default()
    };
    assert_eq!(deck.texts(), ["shared shown"]);
    assert_eq!(fills(&deck.pages(), 0), [WHITE]);
}

#[test]
fn the_document_and_the_slide_say_which_footers_show() {
    let field = |kind, place, mark| {
        let content = text(OTHER, "*", [atom(mark, 0, longs(&[0]))]);
        shape(RECTANGLE, place, &[], &placeholder(kind), content)
    };
    let headers = |instance, flags, footer| {
        let head = atom(HEADERS_ATOM, 0, shorts(&[0, flags]));
        container(
            HEADERS,
            instance,
            [head, string(0, "a day"), string(2, footer)],
        )
    };
    let own = Sheet {
        // A date of today and a number, but no footer.
        rest: vec![headers(0, 0b1011, "unused")],
        ..Default::default()
    };
    let deck = Ppt {
        master: Sheet::new([
            field(7, [10, 40, 30, 45], SHARED_DATE),
            field(9, [40, 40, 60, 45], SHARED_FOOTER),
            field(8, [70, 40, 90, 45], SLIDE_NUMBER),
        ]),
        slides: vec![Sheet::default(), own],
        // A date that is a text and a footer, but no number.
        rest: vec![headers(3, 0b10_0101, "foot")],
        ..Default::default()
    };
    assert_eq!(deck.texts(), ["a day foot", "12/23/2026 2"]);
}

#[test]
fn lists_have_bullets_and_numbers_before_hanging_lines() {
    let bullet = formats(Some(2), Some(u16::from(b'#')), 20, 1);
    let bullets = text(OTHER, "x", [atom(TEXT_FORMATS, 0, bullet)]);
    // The first characters of a paragraph say which addition it has: here the
    // first one, small letters with a bracket from the third on.
    let lines = [
        longs(&[6, 0]),
        longs(&[0x581]),
        shorts(&[1, 0x2022, 288, 0]),
    ];
    let lines = [&lines[0][..4], &[0, 0], &lines[1], &lines[2]].concat();
    let letters = [longs(&[6, 0x2_0000]), shorts(&[20])].concat();
    let numbered = text(
        OTHER,
        "yy\rzz",
        [atom(TEXT_FORMATS, 0, [lines, letters].concat())],
    );
    let addition = [longs(&[0x300_0000]), shorts(&[1, 9, 3]), longs(&[0, 0])].concat();
    let tag = container(
        TAG,
        0,
        [
            string(0, "___PPT9"),
            atom(TAG_DATA, 0, atom(NUMBERS, 0, addition)),
        ],
    );
    let deck = Ppt::new([
        shape(TEXT_BOX, [10, 10, 60, 20], &TIGHT, &[], bullets),
        shape(
            TEXT_BOX,
            [10, 20, 60, 40],
            &TIGHT,
            &container(TAGS, 0, [tag]),
            numbered,
        ),
    ]);
    let words = deck.words();
    let places = ["#", "x", "c)", "yy", "d)", "zz"].map(|name| word(&words, name).x);
    let expected = [1440.0, 2160.0, 1440.0, 2160.0, 1440.0, 2160.0];
    let pairs = places.iter().zip(expected);
    assert!(pairs.clone().all(|(a, b)| close(*a, b)), "{places:?}");
}

#[test]
fn links_lead_to_addresses_and_look_like_links() {
    // One link has its address only in the text that it shows. The other has no
    // action, so it is none.
    let link = [
        atom(LINK_ATOM, 0, longs(&[5])),
        string(0, "someone@example.com"),
    ];
    let click = |id: u32, action: u8| {
        let content = [longs(&[0, id]), vec![action, 0, 0, 0, 8, 0, 0, 0]].concat();
        container(CLICK, 0, [atom(CLICK_ATOM, 0, content)])
    };
    let range = |from, to| atom(LINK_RANGE, 0, longs(&[from, to]));
    let linked = text(
        OTHER,
        "here there",
        [click(5, 4), range(0, 4), click(0, 0), range(5, 10)],
    );
    let deck = Ppt {
        rest: vec![container(LINKS, 0, [container(LINK, 0, link)])],
        ..Ppt::new([shape(TEXT_BOX, [10, 10, 60, 20], &[], &[], linked)])
    };
    let layout = deck.pages();
    // Colour 6 is that of links.
    assert_eq!(look_of(&layout, "here").0, GREEN);
    assert_eq!(look_of(&layout, "there").0, Rgb(0, 0, 0));
    let items = layout.pages[0].items.iter();
    let targets = items.filter_map(|item| match item {
        Item::Link(_, target) => Some(target.as_ref()),
        _ => None,
    });
    let expected = LinkTarget::Uri("mailto:someone@example.com".into());
    assert_eq!(targets.collect::<Vec<_>>(), [&expected]);
}

#[test]
fn members_of_a_group_can_have_places_on_the_slide() {
    let member = |place, name| {
        let content = text(OTHER, name, []);
        shape(TEXT_BOX, place, &TIGHT, &[], content)
    };
    let edges = [10, 10, 60, 40].map(|tenths: u32| tenths * 576 / 10);
    let [left, top, right, bottom] = edges;
    let head = container(
        SHAPE,
        0,
        [
            atom(GROUP_SPACE, 0, longs(&edges)),
            atom(SHAPE_ATOM, 0, longs(&[1030, 0x201])),
            atom(ANCHOR, 0, longs(&[top, left, right, bottom])),
        ],
    );
    let group = container(
        GROUP,
        0,
        [
            head,
            member([10, 10, 30, 20], "one"),
            member([40, 30, 60, 40], "two"),
        ],
    );
    let words = Ppt::new([group]).words();
    let (one, two) = (word(&words, "one"), word(&words, "two"));
    assert!(close(one.x, 1440.0) && close(two.x, 5760.0));
    assert!(close(two.y - one.y, 2880.0));
}

#[test]
fn shapes_show_the_background_and_turn_below_their_gradients() {
    let turned = |switches| {
        let properties = [
            (ROTATION, 90 << 16),
            (FILL_KIND, 7),
            (FILL_COLOR, 0xFF),
            (FILL_SWITCHES, switches),
            NO_LINE,
        ];
        shape(RECTANGLE, [10, 10, 20, 30], &properties, &[], Vec::new())
    };
    let cover = [(FILL_COLOR, 0xFF), FILLED, NO_LINE];
    let hole = [(FILL_KIND, 9), FILLED, NO_LINE];
    let deck = Ppt {
        slides: vec![Sheet {
            background: vec![(FILL_COLOR, 0x0800_0004)],
            follows: 3,
            ..Sheet::new([
                shape(RECTANGLE, [50, 10, 90, 40], &cover, &[], Vec::new()),
                shape(3, [60, 20, 80, 30], &hole, &[], Vec::new()),
                turned(0x10_0010),
                turned(0x30_0030),
            ])
        }],
        ..Default::default()
    };
    // The hole is as blue as the background below the red rectangle.
    assert_eq!(fills(&deck.pages(), 0)[..3], [BLUE, RED, BLUE]);
    let slides = deck.read();
    let look = |drawing: &Drawing| {
        let DrawingContent::Shape(shape) = &drawing.content else {
            panic!("no shape");
        };
        let Paint::Gradient(gradient) = &shape.outlines[0].fill.as_ref().unwrap().paint else {
            panic!("no gradient");
        };
        let GradientShape::Linear(angle) = gradient.shape else {
            panic!("no direction");
        };
        (drawing.rotation, angle)
    };
    let objects = slides.slides[0].objects[2..].iter();
    let looks: Vec<_> = objects.map(|object| look(&object.drawing)).collect();
    // From top to bottom on the slide, and along with the shape.
    assert_eq!(looks, [(90.0, 0.0), (90.0, 90.0)]);
}
