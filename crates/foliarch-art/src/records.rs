//! Records of drawings (MS-ODRAW): shapes with their properties, and the store
//! of pictures.

use std::collections::BTreeMap;
use std::io::Read;

use foliarch_core::word::Rgb;

use crate::bytes::{i32_at, u8_at, u16_at, u32_at, utf16};

/// Groups inside of others that are read.
const MAX_DEPTH: usize = 16;
/// Records of all drawings that are read.
const MAX_RECORDS: usize = 200_000;

const ALL_DRAWINGS: u16 = 0xF000;
const PICTURE_STORE: u16 = 0xF001;
const DRAWING: u16 = 0xF002;
const GROUP: u16 = 0xF003;
const SHAPE: u16 = 0xF004;
const PICTURE_ENTRY: u16 = 0xF007;
const GROUP_SPACE: u16 = 0xF009;
const SHAPE_HEADER: u16 = 0xF00A;
const PROPERTIES: [u16; 3] = [0xF00B, 0xF121, 0xF122];
const TEXT: u16 = 0xF00D;
const PLACE_IN_GROUP: u16 = 0xF00F;
const ANCHOR: u16 = 0xF010;
const DATA: u16 = 0xF011;

/// A record: its kind, a number whose meaning depends on it, and its content.
#[derive(Clone, Copy, Debug)]
pub struct Record<'a> {
    /// Its kind.
    pub kind: u16,
    /// A number whose meaning depends on the kind.
    pub instance: u16,
    /// Its content, which can consist of records.
    pub body: &'a [u8],
}

impl<'a> Record<'a> {
    /// The first record in the content that has this kind.
    pub fn part(&self, kind: u16) -> Option<Self> {
        Records(self.body).find(|part| part.kind == kind)
    }

    /// All records in the content.
    pub fn parts(&self) -> Records<'a> {
        Records(self.body)
    }
}

/// The records in some bytes, one after the other.
#[derive(Clone, Copy, Debug)]
pub struct Records<'a>(pub &'a [u8]);

impl<'a> Iterator for Records<'a> {
    type Item = Record<'a>;

    fn next(&mut self) -> Option<Record<'a>> {
        let (next, rest) = record(self.0)?;
        self.0 = rest;
        Some(next)
    }
}

/// Reads the record at the start of some bytes and returns what follows it.
fn record(bytes: &[u8]) -> Option<(Record<'_>, &[u8])> {
    let head = u16_at(bytes, 0)?;
    let kind = u16_at(bytes, 2)?;
    let len = u32_at(bytes, 4)? as usize;
    let rest = &bytes[8..];
    let (body, rest) = rest.split_at(len.min(rest.len()));
    let instance = head >> 4;
    Some((
        Record {
            kind,
            instance,
            body,
        },
        rest,
    ))
}

/// The records in some bytes. All readers of a document share `budget`.
fn records<'a>(mut bytes: &'a [u8], budget: &mut usize) -> Vec<Record<'a>> {
    let mut out = Vec::new();
    while *budget > 0
        && let Some((next, rest)) = record(bytes)
    {
        *budget -= 1;
        out.push(next);
        bytes = rest;
    }
    out
}

/// Properties of a shape by their number.
#[derive(Clone, Debug, Default)]
pub struct Properties<'a> {
    values: BTreeMap<u16, (u32, &'a [u8])>,
    /// Colours that others refer to by number.
    palette: &'a [Rgb],
}

impl<'a> Properties<'a> {
    /// Reads a record of properties that is not part of a shape.
    pub fn of_record(bytes: &'a [u8], palette: &'a [Rgb]) -> Self {
        let mut out = Self {
            palette,
            ..Default::default()
        };
        if let Some((record, _)) = record(bytes) {
            out.read(record.body, record.instance);
        }
        out
    }

    /// Adds the properties of a table: entries, then the data of those that
    /// have more than a number.
    fn read(&mut self, table: &'a [u8], count: u16) {
        let count = usize::from(count).min(table.len() / 6);
        let (entries, mut data) = table.split_at(count * 6);
        for entry in entries.as_chunks::<6>().0 {
            let number = u16::from_le_bytes([entry[0], entry[1]]);
            let value = u32::from_le_bytes([entry[2], entry[3], entry[4], entry[5]]);
            let has_data = number & 0x8000 != 0;
            let number = number & 0x3FFF;
            let mut own: &[u8] = &[];
            if has_data {
                let mut len = value as usize;
                // Some programs do not count the header of a list.
                let is_list = matches!(
                    number,
                    0x145 | 0x146 | 0x151 | 0x152 | 0x155..=0x157 | 0x197 | 0x383
                );
                if is_list && len > 0 && Some(len) == list_size(data) {
                    len += LIST_HEADER;
                }
                (own, data) = data.split_at(len.min(data.len()));
            }
            let value = match self.values.get(&number) {
                Some((below, _)) if has_switches(number) => joined(value, *below),
                _ => value,
            };
            self.values.insert(number, (value, own));
        }
    }

    /// Adds what `other` has and this lacks. The colours stay those of this one.
    pub fn inherit(&mut self, other: &Self) {
        for (number, (value, data)) in &other.values {
            let own = self.values.entry(*number).or_insert((*value, data));
            if has_switches(*number) {
                own.0 = joined(own.0, *value);
            }
        }
    }

    /// Changes the colours that numbers refer to.
    pub fn set_palette(&mut self, palette: &'a [Rgb]) {
        self.palette = palette;
    }

    /// Sets a property that has only a number.
    pub fn set(&mut self, number: u16, value: u32) {
        self.values.insert(number, (value, &[]));
    }

    /// Sets a property that has more than a number.
    pub fn set_data(&mut self, number: u16, data: &'a [u8]) {
        self.values.insert(number, (data.len() as u32, data));
    }

    /// Sets a switch: a bit of a property that says whether something is on.
    pub fn set_switch(&mut self, number: u16, bit: u32, is_on: bool) {
        let below = self.get(number).unwrap_or(0);
        let own = 1 << (bit + 16) | u32::from(is_on) << bit;
        self.set(number, joined(own, below));
    }

    /// The number of a property.
    pub fn get(&self, number: u16) -> Option<u32> {
        self.values.get(&number).map(|(value, _)| *value)
    }

    /// The same with a sign.
    pub fn signed(&self, number: u16) -> Option<i32> {
        self.get(number).map(u32::cast_signed)
    }

    /// A number with 16 bits after the point.
    pub fn fixed(&self, number: u16) -> Option<f32> {
        self.signed(number).map(|value| value as f32 / 65536.0)
    }

    /// A switch: a bit of a property whose upper half tells which bits count.
    pub fn switch(&self, number: u16, bit: u32) -> Option<bool> {
        let value = self.get(number)?;
        (value >> (bit + 16) & 1 != 0).then_some(value >> bit & 1 != 0)
    }

    /// The data of a property that has more than a number.
    pub fn data(&self, number: u16) -> Option<&'a [u8]> {
        let (_, data) = self.values.get(&number)?;
        (!data.is_empty()).then_some(*data)
    }

    /// Text up to its first zero.
    pub fn text(&self, number: u16) -> Option<String> {
        let text = utf16(self.data(number)?);
        let text = text.split('\0').next()?;
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// The entries of a list and the size of each.
    pub fn list(&self, number: u16) -> Option<(std::slice::ChunksExact<'a, u8>, usize)> {
        let data = self.data(number)?;
        let size = entry_size(data)?;
        let count = usize::from(u16_at(data, 0)?);
        let entries = data.get(LIST_HEADER..)?;
        let entries = &entries[..entries.len().min(count * size)];
        Some((entries.chunks_exact(size), size))
    }

    /// Points of a list, each with two numbers of 16 or 32 bits.
    pub fn points(&self, number: u16) -> Option<Vec<[i32; 2]>> {
        let (entries, size) = self.list(number)?;
        let point = |entry: &[u8]| {
            let pair = |i: usize| match size {
                4 => u16_at(entry, 2 * i).map(|v| v.cast_signed().into()),
                _ => i32_at(entry, 4 * i),
            };
            Some([pair(0)?, pair(1)?])
        };
        entries.map(point).collect()
    }

    /// The colour of a property, which can refer to other colours of the shape
    /// (`MSO_CLR_ToColor` in LibreOffice's `msdffimp.cxx`).
    pub fn color(&self, number: u16) -> Option<Rgb> {
        self.resolve(self.get(number)?, 0)
    }

    /// The colour that a number stands for. `depth` counts the references so far.
    pub fn resolve(&self, value: u32, depth: usize) -> Option<Rgb> {
        let [red, green, blue, flags] = value.to_le_bytes();
        if depth > 2 {
            return None;
        }
        // Numbers of the colours in a palette or scheme, which Word has not.
        if flags & 9 != 0 {
            return self.palette.get(usize::from(red)).copied();
        }
        if flags & 0x10 == 0 {
            return Some(Rgb(red, green, blue));
        }
        let has_line = self.switch(LINE_SWITCHES, 3).unwrap_or(true);
        let (number, usual) = match red {
            0xF1 if has_line => (LINE_COLOR, Rgb(0, 0, 0)),
            0xF2 => (LINE_COLOR, Rgb(0, 0, 0)),
            0xF3 => (SHADOW_COLOR, Rgb(128, 128, 128)),
            0xF5 => (FILL_BACK_COLOR, Rgb(255, 255, 255)),
            0xF0 | 0xF1 | 0xF4 | 0xF7 => (FILL_COLOR, Rgb(255, 255, 255)),
            _ => return Some(system_color(red)),
        };
        let base = match self.get(number) {
            Some(value) => self.resolve(value, depth + 1),
            None => None,
        };
        let Rgb(r, g, b) = base.unwrap_or(usual);
        let mut parts = [r, g, b];
        if green & 0x80 != 0 {
            let grey = (u32::from(b) * 29 + u32::from(g) * 151 + u32::from(r) * 76) >> 8;
            parts = [grey as u8; 3];
        }
        let amount = u32::from(blue);
        for part in &mut parts {
            let value = u32::from(*part);
            *part = match green & 0xF {
                1 => (value * amount / 255) as u8,
                2 => (255 - (255 - value) * amount / 255) as u8,
                3 => part.saturating_add(blue),
                4 => part.saturating_sub(blue),
                5 => blue.saturating_sub(*part),
                6 if *part < blue => 0,
                6 => 255,
                _ => *part,
            };
            if green & 0x20 != 0 {
                *part = 255 - *part;
            }
            if green & 0x40 != 0 {
                *part ^= 0x80;
            }
        }
        Some(Rgb(parts[0], parts[1], parts[2]))
    }
}

/// Whether a property consists of switches, as the last one of each group does.
fn has_switches(number: u16) -> bool {
    number & 0x3F == 0x3F
}

/// Switches with those from below that they leave open.
fn joined(own: u32, below: u32) -> u32 {
    let open = below >> 16 & !(own >> 16);
    own & !open | below & open | open << 16
}

/// Numbers of properties that several readers need.
/// Number of the property with the colour of the interior.
pub const FILL_COLOR: u16 = 0x181;
pub(crate) const FILL_BACK_COLOR: u16 = 0x183;
pub(crate) const LINE_COLOR: u16 = 0x1C0;
/// Number of the switches of the interior, of which the fifth turns it on.
pub const FILL_SWITCHES: u16 = 0x1BF;
/// Number of the switches of the line, of which the fourth turns it on.
pub const LINE_SWITCHES: u16 = 0x1FF;
pub(crate) const SHADOW_COLOR: u16 = 0x201;

/// Size of what comes before the entries of a list.
const LIST_HEADER: usize = 6;

fn entry_size(list: &[u8]) -> Option<usize> {
    match u16_at(list, 4)? {
        // Only the lower halves of 8 bytes.
        0xFFF0 => Some(4),
        size => Some(usize::from(size)).filter(|size| *size > 0),
    }
}

/// Bytes that the entries of a list take.
fn list_size(list: &[u8]) -> Option<usize> {
    Some(usize::from(u16_at(list, 0)?) * entry_size(list)?)
}

/// Colours of the surface of Windows, as Word 2003 had them.
fn system_color(number: u8) -> Rgb {
    match number {
        // Text and frames.
        1 | 9 | 14 | 15 | 18 => Rgb(0, 0, 0),
        // Shadows, grey text and inactive titles.
        8 | 10 | 11 => Rgb(128, 128, 128),
        // Selections and titles.
        3 | 6 => Rgb(0, 0, 128),
        // Buttons, menus and bars.
        0 | 2 | 12 | 16 => Rgb(192, 192, 192),
        13 => Rgb(255, 255, 225),
        _ => Rgb(255, 255, 255),
    }
}

/// A shape, or a group of shapes.
#[derive(Clone, Debug, Default)]
pub struct Shape<'a> {
    /// Its number in the document.
    pub id: u32,
    /// Number of its geometry.
    pub kind: u16,
    flags: u32,
    /// How it looks.
    pub properties: Properties<'a>,
    /// Left, top, right and bottom edge in the units of the group around it.
    pub place: Option<[i32; 4]>,
    /// The edges of a group in the units of its members.
    pub space: Option<[i32; 4]>,
    /// Where the program puts it.
    pub anchor: Option<&'a [u8]>,
    /// What the program knows about it.
    pub data: Option<&'a [u8]>,
    /// Its text in the format of the program.
    pub text: Option<&'a [u8]>,
    /// The shapes of a group.
    pub members: Vec<Shape<'a>>,
}

impl<'a> Shape<'a> {
    /// A shape that is not in the binary format, with its flips.
    pub fn new(id: u32, kind: u16, properties: Properties<'a>, mirror: [bool; 2]) -> Self {
        Self {
            id,
            kind,
            flags: u32::from(mirror[0]) << 6 | u32::from(mirror[1]) << 7,
            properties,
            ..Default::default()
        }
    }

    /// Makes it a group of shapes.
    pub fn set_members(&mut self, members: Vec<Self>) {
        self.flags |= 1;
        self.members = members;
    }

    /// Whether it is a group.
    pub fn is_group(&self) -> bool {
        self.flags & 1 != 0
    }

    fn is_deleted(&self) -> bool {
        self.flags & 8 != 0
    }

    /// Whether it is flipped horizontally and vertically.
    pub fn mirror(&self) -> [bool; 2] {
        [self.flags & 0x40 != 0, self.flags & 0x80 != 0]
    }
}

/// The shapes of a page, sheet or story.
#[derive(Clone, Debug, Default)]
pub struct Page<'a> {
    /// The shapes from the lowest to the highest.
    pub shapes: Vec<Shape<'a>>,
    /// The shape behind all others that fills the page.
    pub background: Option<Shape<'a>>,
}

/// What all drawings of a document share.
#[derive(Debug)]
pub struct Store<'a> {
    /// Entries for the pictures of the document.
    pub pictures: Vec<&'a [u8]>,
    /// Colours that shapes refer to by number.
    palette: &'a [Rgb],
    budget: usize,
}

impl<'a> Store<'a> {
    /// Reads the record that all drawings share and returns what follows it.
    /// The properties in it are for shapes that the user will draw, so they are
    /// not read. What an existing shape leaves out has the default value of the
    /// specification.
    /// `palette` has the colours that shapes refer to by number.
    pub fn read(bytes: &'a [u8], palette: &'a [Rgb]) -> (Self, &'a [u8]) {
        let mut out = Self {
            pictures: Vec::new(),
            palette,
            budget: MAX_RECORDS,
        };
        let Some((all, rest)) = record(bytes) else {
            return (out, &[]);
        };
        if all.kind != ALL_DRAWINGS {
            return (out, rest);
        }
        for part in records(all.body, &mut out.budget) {
            if part.kind == PICTURE_STORE {
                let entries = records(part.body, &mut out.budget).into_iter();
                let entries = entries.filter(|entry| entry.kind == PICTURE_ENTRY);
                out.pictures = entries.map(|entry| entry.body).collect();
            }
        }
        (out, rest)
    }

    /// Whether there were more records than are read.
    pub fn is_exhausted(&self) -> bool {
        self.budget == 0
    }

    /// Reads a drawing and returns what follows it; `None` if there is none.
    pub fn page(&mut self, bytes: &'a [u8]) -> Option<(Page<'a>, &'a [u8])> {
        let (drawing, rest) = record(bytes)?;
        if drawing.kind != DRAWING {
            return None;
        }
        let mut out = Page::default();
        for part in records(drawing.body, &mut self.budget) {
            // One group has all shapes.
            if part.kind == GROUP {
                let group = group(part.body, self.palette, 0, &mut self.budget);
                out.shapes
                    .extend(group.into_iter().flat_map(|group| group.members));
            } else if part.kind == SHAPE {
                let shape = shape(part.body, self.palette, &mut self.budget);
                out.background = Some(shape);
            }
        }
        Some((out, rest))
    }
}

/// Reads a shape in the text of a document with the pictures that follow it.
pub fn inline(bytes: &[u8]) -> Option<(Shape<'_>, Vec<&[u8]>)> {
    let mut budget = MAX_RECORDS / 100;
    let parts = records(bytes, &mut budget);
    let first = parts.iter().find(|part| part.kind == SHAPE)?;
    let shape = shape(first.body, &[], &mut budget);
    let entries = parts.iter().filter(|part| part.kind == PICTURE_ENTRY);
    Some((shape, entries.map(|entry| entry.body).collect()))
}

fn shape<'a>(bytes: &'a [u8], palette: &'a [Rgb], budget: &mut usize) -> Shape<'a> {
    let mut out = Shape {
        properties: Properties {
            palette,
            ..Default::default()
        },
        ..Default::default()
    };
    for part in records(bytes, budget) {
        let edges = || {
            let edge = |i: usize| i32_at(part.body, 4 * i);
            Some([edge(0)?, edge(1)?, edge(2)?, edge(3)?])
        };
        match part.kind {
            SHAPE_HEADER => {
                out.kind = part.instance;
                out.id = u32_at(part.body, 0).unwrap_or(0);
                out.flags = u32_at(part.body, 4).unwrap_or(0);
            }
            GROUP_SPACE => out.space = edges(),
            PLACE_IN_GROUP => out.place = edges(),
            ANCHOR => out.anchor = Some(part.body),
            DATA => out.data = Some(part.body),
            TEXT => out.text = Some(part.body),
            kind if PROPERTIES.contains(&kind) => out.properties.read(part.body, part.instance),
            _ => {}
        }
    }
    out
}

/// Reads a group, whose first shape describes the group itself.
fn group<'a>(
    bytes: &'a [u8],
    palette: &'a [Rgb],
    depth: usize,
    budget: &mut usize,
) -> Option<Shape<'a>> {
    let mut parts = records(bytes, budget).into_iter();
    let head = parts.find(|part| part.kind == SHAPE)?;
    let mut out = shape(head.body, palette, budget);
    for part in parts {
        let member = match part.kind {
            SHAPE => Some(shape(part.body, palette, budget)),
            GROUP if depth < MAX_DEPTH => group(part.body, palette, depth + 1, budget),
            _ => None,
        };
        out.members
            .extend(member.filter(|member| !member.is_deleted()));
    }
    Some(out)
}

/// The record with the picture of a store's entry, which `outside` has if it
/// does not follow the entry (`OfficeArtFBSE` in MS-ODRAW 2.2.32).
pub fn stored_picture<'a>(entry: &'a [u8], outside: &'a [u8]) -> Option<&'a [u8]> {
    let name = usize::from(u8_at(entry, 33)?);
    let inside = entry.get(36 + name..).filter(|rest| rest.len() > 8);
    inside.or_else(|| outside.get(u32_at(entry, 28)? as usize..))
}

/// Reads the file in a picture's record (MS-ODRAW 2.2.23). `budget` is what
/// all pictures together can take when they are unpacked.
///
/// # Errors
///
/// Fails with an explanation if the record is damaged or the budget is not enough.
pub fn picture_file(bytes: &[u8], budget: &mut u64) -> Result<Vec<u8>, String> {
    const BITMAP: u16 = 0xF01F;
    let (record, _) = record(bytes).ok_or("it is missing")?;
    // Some numbers tell that a second identifier precedes the picture.
    let start = match record.instance {
        0x217 | 0x3D5 | 0x46B | 0x543 | 0x6E1 | 0x6E3 | 0x6E5 | 0x7A9 => 32,
        _ => 16,
    };
    let damaged = || "it is damaged".to_owned();
    let body = record.body.get(start..).ok_or_else(damaged)?;
    let mut take = |len: u64| match budget.checked_sub(len) {
        Some(left) => {
            *budget = left;
            Ok(())
        }
        None => Err("the pictures of the document are too large".to_owned()),
    };
    match record.kind {
        0xF01A..=0xF01C => {
            let size = u32_at(body, 0).ok_or_else(damaged)?;
            let stored = u32_at(body, 28).ok_or_else(damaged)? as usize;
            let is_plain = u8_at(body, 32).ok_or_else(damaged)? != 0;
            let data = body.get(34..).ok_or_else(damaged)?;
            let data = &data[..data.len().min(stored)];
            if record.kind == 0xF01C {
                return Err("the PICT format is not supported".into());
            }
            if is_plain {
                take(data.len() as u64)?;
                return Ok(data.to_vec());
            }
            take(size.into())?;
            let mut out = Vec::new();
            let unpacked = flate2::read::ZlibDecoder::new(data)
                .take(size.into())
                .read_to_end(&mut out);
            // What comes before the damage can be of use.
            match unpacked {
                Err(_) if out.is_empty() => Err(damaged()),
                _ => Ok(out),
            }
        }
        0xF01D..=0xF01F | 0xF029 | 0xF02A => {
            // A byte without a meaning comes first.
            let data = body.get(1..).ok_or_else(damaged)?;
            take(data.len() as u64)?;
            let mut out = Vec::new();
            if record.kind == BITMAP {
                // The header of a file, which leaves open where the pixels are.
                out.extend(b"BM");
                out.extend([0; 12]);
            }
            out.extend(data);
            Ok(out)
        }
        kind => Err(format!("its kind {kind:#x} is not known")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn property(number: u16, value: u32) -> Vec<u8> {
        let mut out = number.to_le_bytes().to_vec();
        out.extend(value.to_le_bytes());
        out
    }

    #[test]
    fn data_of_properties_follows_all_numbers() {
        let mut table = property(0x8145, 14);
        table.extend(property(0x181, 0x0000_FF01));
        table.extend(property(0x8381, 4));
        // Two points of 16 bits each, whose header is counted.
        table.extend([2, 0, 2, 0, 0xF0, 0xFF, 1, 0, 0xFE, 0xFF, 3, 0, 4, 0]);
        table.extend([b'a', 0, 0, 0]);
        let mut out = Properties::default();
        out.read(&table, 3);
        assert_eq!(out.points(0x145), Some(vec![[1, -2], [3, 4]]));
        assert_eq!(out.color(FILL_COLOR), Some(Rgb(1, 255, 0)));
        assert_eq!(out.text(0x381).as_deref(), Some("a"));
    }

    #[test]
    fn lists_can_leave_out_the_size_of_their_header() {
        let mut table = property(0x8145, 4);
        table.extend(property(0x8381, 2));
        table.extend([1, 0, 1, 0, 0xF0, 0xFF, 5, 0, 6, 0]);
        table.extend([b'b', 0]);
        let mut out = Properties::default();
        out.read(&table, 2);
        assert_eq!(out.points(0x145), Some(vec![[5, 6]]));
        assert_eq!(out.text(0x381).as_deref(), Some("b"));
    }

    #[test]
    fn switches_that_are_left_open_come_from_below() {
        let (own, below) = (property(0x1BF, 0x0004_0000), property(0x1BF, 0x0015_0014));
        let (mut out, mut other) = (Properties::default(), Properties::default());
        // The third bit is set below, but its value here counts.
        out.read(&own, 1);
        other.read(&below, 1);
        out.inherit(&other);
        let switches = [0, 1, 2, 4].map(|bit| out.switch(0x1BF, bit));
        assert_eq!(switches, [Some(false), None, Some(false), Some(true)]);
    }

    #[test]
    fn colors_can_be_darker_than_another_one() {
        let mut out = Properties::default();
        let table = property(0x181, 0x0000_80FF);
        out.read(&table, 1);
        // The fill colour with half of its brightness.
        assert_eq!(out.resolve(0x1080_01F0, 0), Some(Rgb(128, 64, 0)));
    }
}
