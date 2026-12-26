//! The streams of a presentation, and where its slides are in them.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use foliarch_art::bytes::{u16_at, u32_at, utf16};
use foliarch_art::{Record, Records};
use foliarch_core::{Error, Limits, Result};

/// Kinds of records (MS-PPT 2.13.24).
pub(crate) mod kind {
    pub const DOCUMENT: u16 = 0x3E8;
    pub const DOCUMENT_ATOM: u16 = 0x3E9;
    pub const SLIDE: u16 = 0x3EE;
    pub const SLIDE_ATOM: u16 = 0x3EF;
    pub const ENVIRONMENT: u16 = 0x3F2;
    pub const SLIDE_PLACE: u16 = 0x3F3;
    pub const MASTER: u16 = 0x3F8;
    pub const SLIDE_SHOW: u16 = 0x3F9;
    pub const LINKS: u16 = 0x409;
    pub const DRAWINGS: u16 = 0x40B;
    pub const DRAWING: u16 = 0x40C;
    pub const INFO: u16 = 0x7D0;
    pub const FONTS: u16 = 0x7D5;
    pub const COLORS: u16 = 0x7F0;
    pub const BULLET_PICTURES: u16 = 0x7F8;
    pub const BULLET_PICTURE: u16 = 0x7F9;
    pub const PLACEHOLDER: u16 = 0xBC3;
    pub const OUTLINE_TEXT: u16 = 0xF9E;
    pub const TEXT_HEADER: u16 = 0xF9F;
    pub const TEXT_WIDE: u16 = 0xFA0;
    pub const TEXT_FORMATS: u16 = 0xFA1;
    pub const TEXT_STYLE: u16 = 0xFA3;
    pub const USUAL_CHARACTERS: u16 = 0xFA4;
    pub const USUAL_PARAGRAPHS: u16 = 0xFA5;
    pub const RULER: u16 = 0xFA6;
    pub const TEXT_NARROW: u16 = 0xFA8;
    pub const USUAL_LANGUAGES: u16 = 0xFA9;
    pub const LANGUAGES: u16 = 0xFAA;
    pub const USUAL_RULER: u16 = 0xFAB;
    pub const NUMBERS: u16 = 0xFAC;
    pub const STYLE_NUMBERS: u16 = 0xFAD;
    pub const OUTLINE_NUMBERS: u16 = 0xFAE;
    pub const OUTLINE_NUMBERS_HEADER: u16 = 0xFAF;
    pub const FONT: u16 = 0xFB7;
    pub const STRING: u16 = 0xFBA;
    pub const LINK_ATOM: u16 = 0xFD3;
    pub const LINK: u16 = 0xFD7;
    pub const SLIDE_NUMBER: u16 = 0xFD8;
    pub const HEADERS: u16 = 0xFD9;
    pub const HEADERS_ATOM: u16 = 0xFDA;
    pub const LINK_RANGE: u16 = 0xFDF;
    pub const SLIDE_LIST: u16 = 0xFF0;
    pub const CLICK: u16 = 0xFF2;
    pub const CLICK_ATOM: u16 = 0xFF3;
    pub const EDIT: u16 = 0xFF5;
    pub const DATE: u16 = 0xFF7;
    pub const SHARED_DATE: u16 = 0xFF8;
    pub const SHARED_HEADER: u16 = 0xFF9;
    pub const SHARED_FOOTER: u16 = 0xFFA;
    pub const TAGS: u16 = 0x1388;
    pub const TAG: u16 = 0x138A;
    pub const TAG_DATA: u16 = 0x138B;
    pub const PLACES: u16 = 0x1772;
}

/// Numbers that tell in the header whether a presentation is encrypted.
const PLAIN: u32 = 0xE391_C05F;
const ENCRYPTED: u32 = 0xF3D1_C4DF;
/// Name of the stream with the pictures.
const PICTURES: &str = "/Pictures";
/// Name of the storage with the streams of the newer version in files for both
/// PowerPoint 95 and 97.
const NEWER: &str = "/PP97_DUALSTORAGE";
/// Times that a presentation was saved without writing it anew.
const MAX_EDITS: usize = 4096;

/// The streams of a presentation.
#[derive(Default)]
pub(crate) struct Streams {
    pub user: Vec<u8>,
    pub document: Vec<u8>,
    pub pictures: Vec<u8>,
    /// Title, author and the like.
    pub summary: Vec<u8>,
}

/// A slide or master as the presentation lists it.
pub(crate) struct Listed<'a> {
    pub record: Record<'a>,
    /// The number that others refer to.
    pub id: u32,
    /// Texts of its placeholders, each from its header on.
    pub texts: Vec<&'a [u8]>,
}

/// Where the parts of a presentation are.
pub(crate) struct Structure<'a> {
    pub document: Record<'a>,
    pub masters: Vec<Listed<'a>>,
    pub slides: Vec<Listed<'a>>,
    /// Number of slides that are listed but not in the file.
    pub lost: usize,
}

fn damaged(what: &str) -> Error {
    Error::invalid("PowerPoint Document", what)
}

/// Reads the streams of the file.
pub(crate) fn streams(input: &[u8], limits: &Limits) -> Result<Streams> {
    if input.len() as u64 > limits.max_input_bytes {
        return Err(Error::LimitExceeded {
            limit: "max_input_bytes",
            max: limits.max_input_bytes,
        });
    }
    let mut container =
        cfb::CompoundFile::open(Cursor::new(input)).map_err(|e| Error::invalid("container", e))?;
    let folder = if container.is_storage(NEWER) {
        NEWER
    } else {
        ""
    };
    let mut left = limits.max_expanded_bytes;
    let mut stream = |name: &str| -> Result<Option<Vec<u8>>> {
        let path = format!("{folder}{name}");
        if !container.is_stream(&path) {
            return Ok(None);
        }
        let stream = container
            .open_stream(&path)
            .map_err(|e| Error::invalid(name, e))?;
        let len = stream.len();
        left = left.checked_sub(len).ok_or(Error::LimitExceeded {
            limit: "max_expanded_bytes",
            max: limits.max_expanded_bytes,
        })?;
        let mut out = Vec::new();
        let read = stream.take(len).read_to_end(&mut out);
        match read {
            // A part of the pictures is better than none.
            Err(_) if name == PICTURES => {}
            read => {
                read.map_err(|e| Error::invalid(name, e))?;
            }
        }
        Ok(Some(out))
    };
    let document = stream("/PowerPoint Document")?;
    Ok(Streams {
        document: document.ok_or_else(|| damaged("the stream is missing"))?,
        // Without these a presentation is still of use.
        user: stream("/Current User").ok().flatten().unwrap_or_default(),
        pictures: stream(PICTURES)?.unwrap_or_default(),
        summary: stream("/\u{5}SummaryInformation")
            .ok()
            .flatten()
            .unwrap_or_default(),
    })
}

/// The record at a position of the stream, if it has this kind.
fn at(stream: &[u8], position: u32, kind: u16) -> Option<Record<'_>> {
    let rest = stream.get(position as usize..)?;
    Records(rest).next().filter(|record| record.kind == kind)
}

/// Finds the current version of every part (MS-PPT 2.1.2).
pub(crate) fn structure<'a>(user: &[u8], stream: &'a [u8]) -> Result<Structure<'a>> {
    let user = Records(user).next();
    let token = user.and_then(|user| u32_at(user.body, 4));
    if token == Some(ENCRYPTED) {
        return Err(Error::Encrypted);
    }
    let last = user
        .filter(|_| token == Some(PLAIN))
        .and_then(|user| at(stream, u32_at(user.body, 8)?, kind::EDIT));

    // Every save adds what it changed and refers to the one before.
    let mut edits = Vec::new();
    let mut seen = HashSet::new();
    let mut next = last;
    let mut is_whole = false;
    while let Some(edit) = next.filter(|_| edits.len() < MAX_EDITS) {
        edits.push(edit);
        let before = u32_at(edit.body, 8).unwrap_or(0);
        is_whole = before == 0;
        next = seen
            .insert(before)
            .then(|| at(stream, before, kind::EDIT))
            .flatten()
            .filter(|_| !is_whole);
    }
    if !is_whole {
        // What the chain does not reach counts less. Records between can be
        // damaged, so that only the headers show where they are.
        let [low, high] = kind::EDIT.to_le_bytes();
        let headers = stream.windows(8).enumerate().rev();
        let all = headers.filter(
            |(_, head)| matches!(head, [0, 0, a, b, 28 | 32, 0, 0, 0] if [*a, *b] == [low, high]),
        );
        let all = all.filter_map(|(place, _)| at(stream, u32::try_from(place).ok()?, kind::EDIT));
        edits.extend(all.take(MAX_EDITS));
    }
    let Some(newest) = edits.first() else {
        return Err(match token {
            Some(PLAIN) => damaged("the list of its parts is missing"),
            _ => damaged("no slides of PowerPoint 97 or later were found in it"),
        });
    };
    // Only encrypted presentations have a number there.
    if u32_at(newest.body, 28).is_some_and(|session| session != 0) {
        return Err(Error::Encrypted);
    }

    let mut places: HashMap<u32, u32> = HashMap::new();
    let mut read = HashSet::new();
    // Lists that overlap could be read again and again.
    let mut budget = stream.len() / 4;
    for edit in &edits {
        let Some(place) = u32_at(edit.body, 12).filter(|place| read.insert(*place)) else {
            continue;
        };
        let Some(list) = at(stream, place, kind::PLACES) else {
            continue;
        };
        let mut words = list.body.as_chunks::<4>().0.iter();
        let mut word = || {
            budget = budget.checked_sub(1)?;
            words.next().map(|word| u32::from_le_bytes(*word))
        };
        while let Some(head) = word() {
            let (first, count) = (head & 0xF_FFFF, head >> 20);
            for number in first..first + count {
                let Some(place) = word() else { break };
                places.entry(number).or_insert(place);
            }
        }
    }
    let document = u32_at(newest.body, 16).and_then(|number| places.get(&number));
    let document = document.and_then(|place| at(stream, *place, kind::DOCUMENT));
    let mut out = Structure {
        document: document.ok_or_else(|| damaged("the document is missing"))?,
        masters: Vec::new(),
        slides: Vec::new(),
        lost: 0,
    };
    // A damaged list could name the same slide again and again.
    let mut listed = HashSet::new();
    for list in out.document.parts() {
        if list.kind != kind::SLIDE_LIST || list.instance > 1 {
            continue;
        }
        let is_slides = list.instance == 0;
        let mut found = Vec::new();
        // Whether the texts belong to a slide that was found.
        let mut is_open = false;
        let mut rest = list.body;
        while let Some(part) = Records(rest).next() {
            if part.kind == kind::SLIDE_PLACE {
                let number = u32_at(part.body, 0).unwrap_or(0);
                let place = places.get(&number).copied();
                let record = place.and_then(|place| {
                    let slide = at(stream, place, kind::SLIDE);
                    let master = || at(stream, place, kind::MASTER).filter(|_| !is_slides);
                    slide.or_else(master)
                });
                let record = record.filter(|_| listed.insert(place));
                is_open = record.is_some();
                match record {
                    Some(record) => found.push(Listed {
                        record,
                        id: u32_at(part.body, 12).unwrap_or(0),
                        texts: Vec::new(),
                    }),
                    None => out.lost += usize::from(is_slides),
                }
            } else if part.kind == kind::TEXT_HEADER && is_open {
                let own = found.last_mut();
                own.into_iter().for_each(|own| own.texts.push(rest));
            }
            let mut after = Records(rest);
            after.next();
            rest = after.0;
        }
        match is_slides {
            true => out.slides.append(&mut found),
            false => out.masters.append(&mut found),
        }
    }
    Ok(out)
}

/// The records that PowerPoint 2000 added to a part (`___PPT9` in MS-PPT
/// 2.4.22.5).
pub(crate) fn additions<'a>(part: &Record<'a>) -> Option<Records<'a>> {
    let tags = part.parts().filter(|tags| tags.kind == kind::TAGS);
    let mut tags = tags.flat_map(|tags| tags.parts());
    let tag = tags.find(|tag| {
        let name = tag.part(kind::STRING);
        tag.kind == kind::TAG && name.is_some_and(|name| text(&name) == "___PPT9")
    })?;
    Some(tag.part(kind::TAG_DATA)?.parts())
}

/// The text of a string up to its end or its first zero.
pub(crate) fn text(record: &Record) -> String {
    let text = utf16(record.body);
    text.split('\0').next().unwrap_or_default().to_owned()
}

/// What slides show besides their content (MS-PPT 2.4.15.1).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Headers {
    pub date: bool,
    pub number: bool,
    pub footer: bool,
    /// Number of the format of the present date, counted from 1, or a text.
    pub shown_date: ShownDate,
    pub header_text: String,
    pub footer_text: String,
}

/// The date that a slide shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ShownDate {
    /// The present one in this format.
    Present(u32),
    Text(String),
}

impl Default for ShownDate {
    fn default() -> Self {
        Self::Present(1)
    }
}

impl Headers {
    /// Reads those of a slide or, with another instance, of all slides.
    pub fn read(container: &Record, instance: u16) -> Option<Self> {
        let mut parts = container.parts();
        let own = parts.find(|part| part.kind == kind::HEADERS && part.instance == instance)?;
        let atom = own.part(kind::HEADERS_ATOM)?;
        let flags = u16_at(atom.body, 2)?;
        let string = |instance| {
            let mut parts = own.parts();
            let found = parts.find(|part| part.kind == kind::STRING && part.instance == instance);
            found.map(|found| text(&found)).unwrap_or_default()
        };
        let format = u32::from(u16_at(atom.body, 0)?).min(12) + 1;
        Some(Self {
            date: flags & 1 != 0,
            number: flags & 8 != 0,
            footer: flags & 0x20 != 0,
            shown_date: match flags & 2 != 0 {
                true => ShownDate::Present(format),
                false => ShownDate::Text(string(0)),
            },
            header_text: string(1),
            footer_text: string(2),
        })
    }
}
