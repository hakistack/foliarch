//! What Word 97 to 2003 documents show, and where. The documents are built
//! from the structures of MS-DOC.
#![allow(clippy::unwrap_used, reason = "a failed setup fails the test")]

mod common;

use std::io::{Cursor, Write};
use std::sync::LazyLock;

use common::{Word, close, codes, find_words, flatten_pages, word};
use foliarch::layout::{FontLibrary, Layout, layout_word};
use foliarch::word::{ParagraphProps, WordDocument};
use foliarch::{ConvertOptions, Engine, Error, Format};

/// Left margin and right edge of the text area.
const LEFT: f32 = 1440.0;
const RIGHT: f32 = 7200.0;
/// Space between the edge of a cell and its text.
const PADDING: f32 = 108.0;

/// Modifiers, by their names in MS-DOC.
const P_JC_80: u16 = 0x2403;
const P_JC: u16 = 0x2461;
const P_F_BIDI: u16 = 0x2441;
const P_F_IN_TABLE: u16 = 0x2416;
const P_F_TTP: u16 = 0x2417;
const P_DXA_ABS: u16 = 0x8418;
const P_DYA_ABS: u16 = 0x8419;
const P_PC: u16 = 0x261B;
const T_DXA_GAP_HALF: u16 = 0x9602;
const T_PC: u16 = 0x360D;
const T_DXA_ABS: u16 = 0x940E;
const T_DYA_ABS: u16 = 0x940F;
const C_F_ITALIC: u16 = 0x0836;
const C_PIC_LOCATION: u16 = 0x6A03;
const C_F_SPEC: u16 = 0x0855;

/// Modifiers with their operands.
fn list(sprms: &[(u16, i32)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (code, value) in sprms {
        out.extend(code.to_le_bytes());
        let size = match code >> 13 {
            0 | 1 => 1,
            3 => 4,
            _ => 2,
        };
        out.extend(&value.to_le_bytes()[..size]);
    }
    out
}

/// A paragraph with its mark, and the modifiers of the paragraph and of its
/// characters.
struct Paragraph {
    text: String,
    props: Vec<u8>,
    run: Vec<u8>,
}

fn p(text: &str, props: &[(u16, i32)]) -> Paragraph {
    Paragraph {
        text: format!("{text}\r"),
        props: list(props),
        run: Vec::new(),
    }
}

/// The paragraphs of a row. Each cell is its text and its flags.
fn row(
    edges: &[i16],
    cells: &[(&str, u16)],
    inner: &[(u16, i32)],
    end: &[(u16, i32)],
) -> Vec<Paragraph> {
    let mut out: Vec<_> = cells
        .iter()
        .map(|(text, _)| Paragraph {
            text: format!("{text}\u{7}"),
            props: list(&[&[(P_F_IN_TABLE, 1)], inner].concat()),
            run: Vec::new(),
        })
        .collect();
    let mut props = list(&[&[(P_F_IN_TABLE, 1), (P_F_TTP, 1)], end].concat());
    let mut table = vec![cells.len() as u8];
    table.extend(edges.iter().flat_map(|edge| edge.to_le_bytes()));
    for (_, flags) in cells {
        table.extend(flags.to_le_bytes());
        table.extend([0; 18]);
    }
    props.extend(0xD608u16.to_le_bytes());
    props.extend((table.len() as u16 + 1).to_le_bytes());
    props.extend(table);
    out.push(Paragraph {
        text: "\u{7}".into(),
        props,
        run: Vec::new(),
    });
    out
}

/// A document with pages of 6 by 4 inches and margins of one inch.
#[derive(Default)]
struct Doc {
    body: Vec<Paragraph>,
    /// Text of the footnotes, one for each reference in the body.
    notes: Vec<&'static str>,
    header: Option<&'static str>,
    /// Kinds of the fields in the body.
    fields: Vec<u8>,
    /// Paragraph styles from number 0 on: parent and modifiers of characters.
    styles: Vec<(Option<u16>, Vec<u8>)>,
    /// First bytes of the main stream and flags in its header.
    magic: u16,
    flags: u16,
    /// Other streams: name and content.
    streams: Vec<(&'static str, Vec<u8>)>,
}

impl Doc {
    fn new(body: impl IntoIterator<Item = Paragraph>) -> Self {
        Self {
            body: body.into_iter().collect(),
            magic: 0xA5EC,
            ..Default::default()
        }
    }

    fn build(&self) -> Vec<u8> {
        /// Pages of the main stream with formatting.
        const PAGE: usize = 512;
        /// Where the text starts.
        const TEXT: usize = 1024;
        let len = |text: &str| text.encode_utf16().count() as u32;

        // The stories follow each other, and an empty paragraph ends them.
        let mut all: Vec<(String, &[u8], &[u8])> = Vec::new();
        for paragraph in &self.body {
            all.push((paragraph.text.clone(), &paragraph.props, &paragraph.run));
        }
        let mut note_starts = vec![0u32];
        let mark = list(&[(C_F_SPEC, 1)]);
        for note in &self.notes {
            let text = format!("\u{2}{note}\r");
            note_starts.push(note_starts[note_starts.len() - 1] + len(&text));
            all.push((text, &[], &mark));
        }
        let header = self.header.map(|text| format!("{text}\r\r"));
        if let Some(header) = &header {
            all.push((header.clone(), &[], &[]));
        }
        let body_len: u32 = self.body.iter().map(|p| len(&p.text)).sum();
        let notes_len = note_starts[note_starts.len() - 1];
        let header_len = header.as_deref().map_or(0, len);
        if notes_len + header_len > 0 {
            all.push(("\r".into(), &[], &[]));
        }

        let mut word = vec![0; TEXT];
        let mut spans = Vec::new();
        for (text, props, run) in &all {
            let start = word.len() as u32;
            word.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            spans.push((start, word.len() as u32, *props, *run));
        }
        let total = (word.len() - TEXT) as u32 / 2;
        let mut table = Vec::new();
        let mut parts: Vec<(usize, u32, u32)> = Vec::new();
        let mut part = |table: &mut Vec<u8>, number: usize, bytes: &[u8]| {
            parts.push((number, table.len() as u32, bytes.len() as u32));
            table.extend(bytes);
        };
        let positions = |values: &[u32]| {
            values
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>()
        };

        // A page for the formatting of every paragraph, once for characters and
        // once for the paragraph.
        for (number, is_paragraph) in [(12, false), (13, true)] {
            let mut pages = positions(&spans.iter().map(|s| s.0).collect::<Vec<_>>());
            pages.extend(spans[spans.len() - 1].1.to_le_bytes());
            for (start, end, props, run) in &spans {
                word.resize(word.len().next_multiple_of(PAGE), 0);
                pages.extend(((word.len() / PAGE) as u32).to_le_bytes());
                let mut page = [0; PAGE];
                page[..4].copy_from_slice(&start.to_le_bytes());
                page[4..8].copy_from_slice(&end.to_le_bytes());
                page[PAGE - 1] = 1;
                let mut content = Vec::new();
                if is_paragraph {
                    let size = props.len() + 2;
                    match size % 2 {
                        0 => content.extend([0, (size / 2) as u8]),
                        _ => content.push(size.div_ceil(2) as u8),
                    }
                    content.extend([0, 0]);
                    content.extend(*props);
                } else {
                    content.push(run.len() as u8);
                    content.extend(*run);
                }
                let at = (PAGE - 1 - content.len()) / 2 * 2;
                page[8] = (at / 2) as u8;
                page[at..at + content.len()].copy_from_slice(&content);
                word.extend(page);
            }
            part(&mut table, number, &pages);
        }

        let mut pieces = vec![2];
        pieces.extend(16u32.to_le_bytes());
        pieces.extend(positions(&[0, total]));
        pieces.extend([0, 0]);
        pieces.extend((TEXT as u32).to_le_bytes());
        pieces.extend([0, 0]);
        part(&mut table, 33, &pieces);

        let section = list(&[
            (0xB01F, 8640),
            (0xB020, 5760),
            (0xB021, 1440),
            (0xB022, 1440),
            (0x9023, 1440),
            (0x9024, 1440),
            (0xB017, 720),
            (0xB018, 720),
        ]);
        let mut sections = positions(&[0, body_len]);
        sections.extend([0, 0]);
        sections.extend((word.len() as u32).to_le_bytes());
        sections.extend([0; 6]);
        part(&mut table, 6, &sections);
        word.extend((section.len() as u16).to_le_bytes());
        word.extend(section);

        if !self.notes.is_empty() {
            let text: String = self.body.iter().map(|p| p.text.as_str()).collect();
            let units = text.encode_utf16().zip(0u32..);
            let mut places: Vec<u32> = units.filter(|(c, _)| *c == 2).map(|(_, i)| i).collect();
            places.push(body_len);
            let mut references = positions(&places);
            references.extend(self.notes.iter().flat_map(|_| [1, 0]));
            part(&mut table, 2, &references);
            note_starts.push(notes_len + 1);
            part(&mut table, 3, &positions(&note_starts));
        }
        if !self.fields.is_empty() {
            let text: String = self.body.iter().map(|p| p.text.as_str()).collect();
            let mut places = Vec::new();
            let mut marks = Vec::new();
            let mut kinds = self.fields.iter();
            for (unit, place) in text.encode_utf16().zip(0u32..) {
                if let mark @ 0x13..=0x15 = unit as u8 {
                    places.push(place);
                    marks.extend([
                        mark,
                        if mark == 0x13 {
                            *kinds.next().unwrap()
                        } else {
                            0
                        },
                    ]);
                }
            }
            places.push(body_len);
            part(&mut table, 16, &[positions(&places), marks].concat());
        }
        if header_len > 0 {
            // Six separators of notes, then the headers of even pages and of
            // the others; the rest is empty.
            let mut starts = vec![0; 8];
            starts.extend([header_len - 1; 5]);
            starts.push(header_len);
            part(&mut table, 11, &positions(&starts));
        }
        if !self.styles.is_empty() {
            part(&mut table, 1, &self.style_sheet());
        }

        // The header of the main stream.
        let mut put = |at: usize, bytes: &[u8]| word[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, &self.magic.to_le_bytes());
        put(2, &0xC1u16.to_le_bytes());
        put(10, &(0x0200 | self.flags).to_le_bytes());
        put(32, &14u16.to_le_bytes());
        put(62, &22u16.to_le_bytes());
        for (i, len) in [body_len, notes_len, header_len].into_iter().enumerate() {
            put(76 + 4 * i, &len.to_le_bytes());
        }
        put(152, &93u16.to_le_bytes());
        for (number, start, len) in parts {
            put(154 + 8 * number, &start.to_le_bytes());
            put(158 + 8 * number, &len.to_le_bytes());
        }

        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        let streams = [("/WordDocument", word), ("/1Table", table)];
        for (name, content) in streams.iter().chain(&self.streams) {
            if let Some((folder, _)) = name
                .rsplit_once('/')
                .filter(|(folder, _)| !folder.is_empty())
            {
                file.create_storage_all(folder).unwrap();
            }
            file.create_stream(name)
                .unwrap()
                .write_all(content)
                .unwrap();
        }
        file.into_inner().into_inner()
    }

    fn style_sheet(&self) -> Vec<u8> {
        let mut out = 18u16.to_le_bytes().to_vec();
        out.extend((self.styles.len() as u16).to_le_bytes());
        out.extend(10u16.to_le_bytes());
        out.extend([0; 14]);
        for (i, (parent, run)) in self.styles.iter().enumerate() {
            let mut entry = Vec::new();
            // Number of a style of the user, kind and parent, lists.
            for value in [0xFFE, 1 | parent.unwrap_or(0xFFF) << 4, 2, 0, 0] {
                entry.extend(value.to_le_bytes());
            }
            entry.extend([1, 0, b'a' + i as u8, 0, 0, 0]);
            entry.extend([2, 0, i as u8, 0]);
            entry.extend((run.len() as u16).to_le_bytes());
            entry.extend(run);
            out.extend((entry.len() as u16).to_le_bytes());
            out.extend(entry);
        }
        out
    }

    fn read(&self) -> WordDocument {
        Engine::builder()
            .build()
            .read_word(&self.build())
            .unwrap()
            .0
    }

    fn pages(&self) -> Layout<'static> {
        static LIBRARY: LazyLock<FontLibrary> =
            LazyLock::new(|| FontLibrary::new(true, &[""; 0]).unwrap());
        let engine = Engine::builder().build();
        let mut layout = layout_word(&self.read(), &LIBRARY, engine.limits())
            .unwrap()
            .0;
        flatten_pages(&mut layout);
        layout
    }

    fn words(&self) -> Vec<Word> {
        find_words(&self.pages())
    }

    fn convert(&self, format: Format) -> Result<(Vec<u8>, Vec<&'static str>), Error> {
        let engine = Engine::builder().build();
        let (out, report) = engine.convert(&self.build(), &ConvertOptions::new(format))?;
        Ok((out, codes(report.diagnostics.iter())))
    }
}

#[test]
fn old_alignment_names_a_side_and_the_new_one_an_end_of_the_line() {
    let words = Doc::new([
        p("right", &[(P_JC_80, 2)]),
        p("both", &[(P_JC_80, 2), (P_F_BIDI, 1)]),
        p("end", &[(P_JC_80, 0), (P_F_BIDI, 1), (P_JC, 2)]),
    ])
    .words();
    assert!(close(word(&words, "right").end, RIGHT));
    // The old one alone also means the right side in lines that start there.
    assert!(close(word(&words, "both").end, RIGHT));
    assert!(close(word(&words, "end").x, LEFT));
}

#[test]
fn cells_follow_their_edges_and_merged_cells_share_one_text_area() {
    let gap = [(T_DXA_GAP_HALF, 108)];
    let mut body = row(
        &[-108, 1892, 3892, 4892],
        &[("a", 0), ("b", 0), ("c", 0)],
        &[],
        &gap,
    );
    // The first of the merged cells has the lower bit.
    body.extend(row(
        &[-108, 1892, 3892, 4892],
        &[("one two", 1), ("", 2), ("d", 0)],
        &[],
        &gap,
    ));
    body.push(p("after", &[]));
    let doc = Doc::new(body);
    let words = doc.words();
    for (text, x) in [
        ("a", 0.0),
        ("b", 2000.0),
        ("c", 4000.0),
        ("one", 0.0),
        ("d", 4000.0),
    ] {
        assert!(close(word(&words, text).x, LEFT + x), "{text}");
    }
    assert_eq!(word(&words, "one").y, word(&words, "two").y);
    assert!(word(&words, "after").y > word(&words, "d").y);
    let (text, _) = doc.convert(Format::Txt).unwrap();
    assert!(String::from_utf8(text).unwrap().contains("one two"));
}

#[test]
fn a_table_with_a_position_takes_it_once() {
    // Word repeats the position in every paragraph of the table.
    let place = |x, y| [(P_DXA_ABS, x), (P_DYA_ABS, y), (P_PC, 0x90)];
    let own = [(T_PC, 0x90), (T_DXA_ABS, 3000), (T_DYA_ABS, 2500)];
    let mut body = row(&[0, 1500], &[("inside", 0)], &place(3000, 2500), &own);
    body.push(p("outside", &[]));
    let words = Doc::new(body).words();
    let inside = word(&words, "inside");
    assert!(
        close(inside.x, 3000.0) || close(inside.x, 3000.0 + PADDING),
        "{inside:?}"
    );
    assert!(inside.y > 2500.0 && inside.y < 2900.0, "{inside:?}");
    let outside = word(&words, "outside");
    assert!(close(outside.x, LEFT) && outside.y < 1800.0, "{outside:?}");
}

#[test]
fn styles_invert_what_a_parent_with_a_higher_number_gives() {
    let invert = list(&[(C_F_ITALIC, 0x81)]);
    let doc = Doc {
        styles: vec![
            (None, Vec::new()),
            (Some(2), invert.clone()),
            (Some(0), invert),
        ],
        ..Doc::new([p("text", &[])])
    };
    let styles = doc.read().styles;
    let is_italic = |style: &str| {
        let props = ParagraphProps {
            style: Some(style.into()),
            ..Default::default()
        };
        styles
            .paragraph_run_props(&styles.default_run, &props)
            .italic
            == Some(true)
    };
    assert_eq!(["0", "1", "2"].map(is_italic), [false, false, true]);
}

#[test]
fn notes_and_headers_are_on_the_page() {
    let mut paragraph = p("text\u{2}", &[]);
    paragraph.run = list(&[(C_F_SPEC, 1)]);
    let words = Doc {
        notes: vec![" remark"],
        header: Some("heading"),
        ..Doc::new([paragraph])
    }
    .words();
    let y = |text| word(&words, text).y;
    assert!(y("heading") > 720.0 && y("heading") < 1440.0);
    assert!(y("remark") > 3500.0 && y("remark") < 4320.0);
    let numbers = words.iter().filter(|word| word.text.ends_with('1'));
    assert_eq!(numbers.count(), 2);
}

#[test]
fn fields_are_known_by_their_number_in_any_language() {
    // NUMPAGES in French, and a field that shows its stored result.
    let text = "\u{13} NBPAGES \u{14}9\u{15} \u{13} REMPLIR \u{14}stored\u{15}";
    let words = Doc {
        fields: vec![26, 39],
        ..Doc::new([p(text, &[])])
    }
    .words();
    let words: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    assert_eq!(words, ["1", "stored"]);
}

#[test]
fn embedded_objects_show_their_metafile() {
    let number = 1234;
    let mut paragraph = p("\u{1}", &[]);
    paragraph.run = list(&[(C_PIC_LOCATION, number), (0x080A, 1), (C_F_SPEC, 1)]);
    // Width and height are at 20, and the scale in thousandths at 44.
    let mut size = vec![0; 76];
    for (at, value) in [(20, 1000), (24, 500), (44, 2000), (48, 1000)] {
        size[at..at + 4].copy_from_slice(&i32::to_le_bytes(value));
    }
    // A metafile with one filled rectangle, after eight bytes of its own.
    let mut metafile = vec![8, 0, 0, 0, 0, 0, 0, 0];
    let records: [&[u16]; 6] = [
        &[1, 9, 0x300, 34, 0, 0, 7, 0, 0],
        &[5, 0, 0x20B, 0, 0],
        &[5, 0, 0x20C, 100, 100],
        &[7, 0, 0x2FC, 0, 0xFF, 0, 0],
        &[4, 0, 0x12D, 0],
        &[7, 0, 0x41B, 90, 90, 10, 10],
    ];
    let end: &[u16] = &[3, 0, 0];
    for value in records.into_iter().flatten().chain(end) {
        metafile.extend(value.to_le_bytes());
    }
    let doc = Doc {
        streams: vec![
            ("/ObjectPool/_1234/\u{3}PIC", size),
            ("/ObjectPool/_1234/\u{3}META", metafile),
        ],
        ..Doc::new([paragraph, p("below", &[])])
    };
    let below = word(&doc.words(), "below").y;
    let alone = word(&Doc::new([p("", &[]), p("below", &[])]).words(), "below").y;
    assert!(
        below - alone > 250.0 && below - alone < 500.0,
        "{}",
        below - alone
    );
    assert_eq!(doc.convert(Format::Pdf).unwrap().1, [""; 0]);
}

#[test]
fn documents_that_cannot_be_read_say_why() {
    let text = || Doc::new([p("text", &[])]);
    let encrypted = Doc {
        flags: 0x0100,
        ..text()
    };
    assert!(matches!(
        encrypted.convert(Format::Pdf),
        Err(Error::Encrypted)
    ));
    let word_6 = Doc {
        magic: 0xA5DC,
        ..text()
    };
    let error = word_6.convert(Format::Pdf).unwrap_err().to_string();
    assert!(error.contains("not supported"), "{error}");
}
