//! Pictures and codes that take the place of samples.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use foliarch_html::Sources;
use foliarch_pdf::document::Code;
use foliarch_pdf::image_size;

/// Bytes of one picture.
const MAX_PICTURE: u64 = 32 << 20;

/// Bytes of all pictures of a document.
const MAX_PICTURES: usize = 256 << 20;

/// Adds the functions that tell which picture a sample stands for. Nothing leaves it out.
pub(super) fn functions(builder: scribra::EngineBuilder) -> scribra::EngineBuilder {
    let mark = |kind: &str, value: Option<String>| {
        let value = value.filter(|value| !value.trim().is_empty())?;
        Some(format!("{kind}:{value}"))
    };
    builder
        .pure_function("folio_image", move |value: Option<String>| {
            mark("image", value)
        })
        .pure_function("folio_qr", move |value: Option<String>| mark("qr", value))
        .pure_function(
            "folio_barcode",
            move |kind: String, value: Option<String>| mark(&format!("barcode:{kind}"), value),
        )
}

/// A picture in the file.
pub(super) struct Picture {
    pub name: String,
    size: [f64; 2],
    /// Bars can be as wide and high as they like.
    can_stretch: bool,
}

impl Picture {
    /// The size that it gets in the place of a sample, which it does not leave.
    pub fn fitted(&self, [width, height]: [u32; 2]) -> [u32; 2] {
        if self.can_stretch {
            return [width, height];
        }
        let room = [width, height].map(f64::from);
        let scale = (room[0] / self.size[0]).min(room[1] / self.size[1]);
        // The sides are no larger than those of the sample.
        self.size.map(|side| (side * scale).round().max(1.0) as u32)
    }
}

/// All pictures that a document gets.
pub(super) struct Pictures<'s> {
    sources: &'s Sources,
    /// Start of the names of the files.
    prefix: &'s str,
    known: HashMap<String, Picture>,
    files: Vec<(String, Arc<[u8]>)>,
    length: usize,
}

impl<'s> Pictures<'s> {
    pub fn new(sources: &'s Sources, prefix: &'s str) -> Self {
        Self {
            sources,
            prefix,
            known: HashMap::new(),
            files: Vec::new(),
            length: 0,
        }
    }

    /// The picture that a mark names, which is loaded once.
    pub fn get(&mut self, mark: &str) -> Result<&Picture, String> {
        if !self.known.contains_key(mark) {
            let picture = self.load(mark)?;
            self.known.insert(mark.to_owned(), picture);
        }
        Ok(&self.known[mark])
    }

    fn load(&mut self, mark: &str) -> Result<Picture, String> {
        let (kind, value) = mark.split_once(':').unwrap_or(("image", mark));
        let shown: String = value.chars().take(80).collect();
        let (data, can_stretch) = match kind {
            "image" => {
                let read = self.sources.read(&address(value), MAX_PICTURE);
                let data =
                    read.map_err(|why| format!("the picture `{shown}` cannot be read: {why}"));
                (data?, false)
            }
            _ => {
                let (kind, value) = match kind {
                    "barcode" => value.split_once(':').unwrap_or(("", value)),
                    _ => (kind, value),
                };
                let data = code_picture(kind, value)
                    .map_err(|why| format!("the code for `{shown}` cannot be made: {why}"))?;
                (data.into(), kind != "qr")
            }
        };
        let extension = match &data[..] {
            [0x89, b'P', b'N', b'G', ..] => "png",
            [0xff, 0xd8, ..] => "jpeg",
            [b'G', b'I', b'F', ..] => "gif",
            _ => {
                return Err(format!(
                    "the picture `{shown}` is no PNG, JPEG or GIF, which are those that Word shows \
                     everywhere"
                ));
            }
        };
        let size = image_size(&data).ok_or_else(|| format!("the picture `{shown}` is damaged"))?;
        self.length += data.len();
        if self.length > MAX_PICTURES {
            return Err("the pictures are too large together".into());
        }
        let number = self.files.len() + 1;
        let name = format!("word/media/{}{number}.{extension}", self.prefix);
        self.files.push((name.clone(), data));
        Ok(Picture {
            name,
            size: size.map(f64::from),
            can_stretch,
        })
    }

    /// Adds the kinds of the pictures to the list of the file.
    pub fn types(&self, types: &str) -> String {
        let small = types.to_ascii_lowercase();
        let mut own = String::new();
        for extension in ["png", "jpeg", "gif"] {
            let is_used = self.files.iter().any(|(name, _)| name.ends_with(extension));
            let is_known = ['"', '\''].map(|q| format!("extension={q}{extension}{q}"));
            if is_used && !is_known.iter().any(|own| small.contains(own)) {
                let _ = write!(
                    own,
                    "<Default Extension=\"{extension}\" ContentType=\"image/{extension}\"/>"
                );
            }
        }
        // They come first, after the start tag of the only element with others in it.
        let root = types.find("Types").unwrap_or(0);
        match types[root..].find('>') {
            Some(end) if !own.is_empty() => {
                let at = root + end + 1;
                format!("{}{own}{}", &types[..at], &types[at..])
            }
            _ => types.to_owned(),
        }
    }

    pub fn into_files(self) -> impl Iterator<Item = (String, Vec<u8>)> {
        self.files
            .into_iter()
            .map(|(name, data)| (name, data.to_vec()))
    }
}

/// Draws a QR code or a barcode as a PNG picture in black and white.
fn code_picture(kind: &str, value: &str) -> Result<Vec<u8>, String> {
    /// Pixels of a square, and of the height of bars.
    const SQUARE: usize = 8;
    const BARS: usize = 160;
    let code = match &*kind.to_ascii_lowercase() {
        "qr" => Code::qr(value),
        "code128" | "code-128" => Code::code_128(value),
        "ean13" | "ean-13" => Code::ean_13(value),
        "ean8" | "ean-8" => Code::ean_8(value),
        "upca" | "upc-a" => Code::upc_a(value),
        _ => {
            return Err(format!(
                "`{kind}` is no kind of barcode, which are code128, ean13, ean8 and upca"
            ));
        }
    };
    let rows = code.squares().map_err(|error| error.to_string())?;
    let height = if rows.len() == 1 { BARS } else { SQUARE };
    let width = rows.first().map_or(0, Vec::len) * SQUARE;
    let mut data = Vec::with_capacity(width / 8 * height * rows.len());
    for row in &rows {
        // A square is as wide as the pixels of one byte, of which the dark ones are 0.
        let line: Vec<u8> = row.iter().map(|own| if *own { 0 } else { 0xff }).collect();
        data.extend(std::iter::repeat_n(line, height).flatten());
    }
    let mut out = Vec::new();
    let size = [width, height * rows.len()].map(|side| u32::try_from(side).unwrap_or(0));
    let mut encoder = png::Encoder::new(&mut out, size[0], size[1]);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::One);
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(&data)
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;
    Ok(out)
}

/// Programs often give pictures in Base64 without saying so.
fn address(value: &str) -> String {
    let is_picture = ["iVBORw0KGgo", "/9j/", "R0lGOD"]
        .iter()
        .any(|start| value.starts_with(start));
    match is_picture && value.len() > 40 {
        true => format!("data:;base64,{value}"),
        false => value.to_owned(),
    }
}

/// Text in an attribute.
pub(super) fn attribute(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}
