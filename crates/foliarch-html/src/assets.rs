//! Images, fonts and style sheets that a document names.
//!
//! Nothing is loaded from a network, and files only from a folder that the caller allows.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use foliarch_core::drawing::Picture;
use foliarch_core::{DiagnosticKind, Diagnostics, Limits};
use foliarch_layout::FontLibrary;
use foliarch_pdf::document::{Code, Correction};
use foliarch_pdf::svg;

use crate::css::sheet::Import;
use crate::dom::{Document, NodeId};
use crate::fonts::short;

/// Gives a document what it names, such as images from a database.
///
/// It gets the address as the document has it, and returns nothing if it does not know it.
pub type Loader = dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync;

/// Where images, fonts and style sheets come from.
///
/// By default a document can only use what it brings itself in `data:` addresses.
#[derive(Clone, Default)]
pub struct Sources {
    folder: Option<PathBuf>,
    named: HashMap<String, Arc<[u8]>>,
    loader: Option<Arc<Loader>>,
}

impl std::fmt::Debug for Sources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sources")
            .field("folder", &self.folder)
            .field("named", &self.named.keys())
            .field("loader", &self.loader.is_some())
            .finish()
    }
}

impl Sources {
    /// Nothing but what the document brings itself.
    pub fn new() -> Self {
        Self::default()
    }

    /// Allows files in a folder and the folders inside of it. Addresses in the document are
    /// relative to it. Links that lead out of it are refused.
    #[must_use]
    pub fn folder(mut self, folder: impl Into<PathBuf>) -> Self {
        self.folder = Some(folder.into());
        self
    }

    /// Adds an image, a font or a style sheet under the address that the document uses.
    #[must_use]
    pub fn with(mut self, address: impl Into<String>, data: impl Into<Arc<[u8]>>) -> Self {
        self.named.insert(address.into(), data.into());
        self
    }

    /// Asks a function for what is neither in the folder nor added by name. Code that is
    /// trusted has to decide what an address may name.
    #[must_use]
    pub fn loader(
        mut self,
        loader: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static,
    ) -> Self {
        self.loader = Some(Arc::new(loader));
        self
    }

    /// Reads what an address names, up to a size in bytes, or tells why it cannot.
    ///
    /// # Errors
    ///
    /// Fails with an explanation if the address is unknown, not allowed or names too much.
    pub fn read(&self, address: &str, max: u64) -> Result<Arc<[u8]>, String> {
        let address = address.trim();
        if let Some(rest) = strip_scheme(address, "data:") {
            return data(rest, max);
        }
        if let Some(own) = self.named.get(address) {
            return Ok(own.clone());
        }
        let is_remote = address.starts_with("//")
            || address.split_once(':').is_some_and(|(scheme, _)| {
                let mut letters = scheme.chars();
                scheme.len() > 1
                    && letters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            });
        if !is_remote
            && let Some(folder) = &self.folder
            && let Some(own) = file(folder, address, max)?
        {
            return Ok(own);
        }
        if let Some(loader) = &self.loader
            && let Some(own) = loader(address)
        {
            return match own.len() as u64 > max {
                true => Err("it is too large".to_owned()),
                false => Ok(own.into()),
            };
        }
        Err(match (is_remote, &self.folder) {
            (true, _) => "nothing is loaded from other computers",
            (false, None) => "no folder is allowed for files",
            (false, Some(_)) => "there is no such file in the allowed folder",
        }
        .to_owned())
    }
}

fn strip_scheme<'a>(address: &'a str, scheme: &str) -> Option<&'a str> {
    let (start, rest) = address.split_at_checked(scheme.len())?;
    start.eq_ignore_ascii_case(scheme).then_some(rest)
}

/// Reads a file below a folder; none if there is none.
fn file(folder: &Path, address: &str, max: u64) -> Result<Option<Arc<[u8]>>, String> {
    let path = address.split(['?', '#']).next().unwrap_or("");
    let path = decoded(path);
    let path = String::from_utf8(path).map_err(|_| "its name is not valid")?;
    let path = Path::new(path.trim_start_matches('/'));
    if path.as_os_str().is_empty() {
        return Err("it has no name".to_owned());
    }
    let mut depth = 0;
    for part in path.components() {
        depth += match part {
            Component::Normal(_) => 1,
            Component::CurDir => 0,
            Component::ParentDir => -1,
            // On Windows a name such as `C:` or `\\\\server` leads elsewhere.
            Component::Prefix(_) | Component::RootDir => i32::MIN / 2,
        };
        if depth < 0 {
            return Err("it is outside of the allowed folder".to_owned());
        }
    }
    let Ok(root) = folder.canonicalize() else {
        return Err("the allowed folder does not exist".to_owned());
    };
    let Ok(full) = root.join(path).canonicalize() else {
        return Ok(None);
    };
    if !full.starts_with(&root) {
        return Err("it is outside of the allowed folder".to_owned());
    }
    let read = |path: &Path| -> std::io::Result<Option<Vec<u8>>> {
        use std::io::Read;
        let file = std::fs::File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::other("it is not a file"));
        }
        let mut data = Vec::new();
        file.take(max + 1).read_to_end(&mut data)?;
        Ok((data.len() as u64 <= max).then_some(data))
    };
    match read(&full) {
        Ok(Some(data)) => Ok(Some(data.into())),
        Ok(None) => Err("it is too large".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}

/// Replaces `%20` and the like.
fn decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten();
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    out
}

/// Reads what follows `data:`.
fn data(rest: &str, max: u64) -> Result<Arc<[u8]>, String> {
    let (head, body) = rest.split_once(',').ok_or("it has no content")?;
    if body.len() as u64 > max.saturating_mul(2) {
        return Err("it is too large".to_owned());
    }
    let is_base64 = head.to_ascii_lowercase().trim_end().ends_with("base64");
    let body = decoded(body);
    let out = match is_base64 {
        true => {
            let text = String::from_utf8(body).map_err(|_| "it is damaged")?;
            // Both alphabets are in use.
            let text = text.replace('-', "+").replace('_', "/");
            foliarch_core::decode_base64(&text).ok_or("it is damaged")?
        }
        false => body,
    };
    if out.len() as u64 > max {
        return Err("it is too large".to_owned());
    }
    Ok(out.into())
}

/// An image that can be drawn.
pub(crate) struct Loaded {
    pub content: LoadedContent,
    /// Width and height in pixels, as far as the image says them.
    pub size: [Option<f32>; 2],
    pub ratio: Option<f32>,
}

pub(crate) enum LoadedContent {
    Picture(Picture),
    /// An SVG image as a page of a PDF file.
    Page(Arc<[u8]>),
}

/// Bytes of a font in a WOFF file, which `wuff` limits itself only for WOFF2.
const MAX_FONT: u64 = 128 << 20;

/// Bytes that a WOFF file says its tables have. Several of them can be the same part of the
/// file.
fn unpacked_woff(data: &[u8]) -> u64 {
    let count = data.get(12..14).map_or(0, |own| {
        usize::from(u16::from_be_bytes(own.try_into().unwrap_or_default()))
    });
    let directory = data.get(44..).unwrap_or_default();
    let (tables, _) = directory.as_chunks::<20>();
    let sizes = tables.iter().take(count).flat_map(|table| {
        let (numbers, _) = table.as_chunks::<4>();
        [numbers[2], numbers[3]]
    });
    sizes.map(|size| u64::from(u32::from_be_bytes(size))).sum()
}

/// What the documents of one run have loaded.
pub(crate) struct Assets<'a> {
    sources: &'a Sources,
    fonts: &'a FontLibrary,
    limits: &'a Limits,
    images: HashMap<String, Option<Rc<Loaded>>>,
    drawings: HashMap<Vec<u8>, Option<Rc<Loaded>>>,
    /// Whether the PDF file follows a standard, so that it cannot contain others.
    pub keeps_svg: bool,
    /// Elements by their `id`.
    names: Option<HashMap<String, NodeId>>,
    sheets: HashMap<String, Option<String>>,
    /// Bytes that can still be loaded.
    budget: u64,
    /// What is missing. It is here and not with the pages, because several attempts at the
    /// pages load everything only once.
    pub found: Diagnostics,
}

impl<'a> Assets<'a> {
    pub fn new(sources: &'a Sources, fonts: &'a FontLibrary, limits: &'a Limits) -> Self {
        Self {
            sources,
            fonts,
            limits,
            images: HashMap::new(),
            drawings: HashMap::new(),
            keeps_svg: false,
            names: None,
            sheets: HashMap::new(),
            budget: limits.max_expanded_bytes,
            found: Diagnostics::default(),
        }
    }

    fn load(&mut self, address: &str, kind: &str) -> Option<Arc<[u8]>> {
        let max = self.limits.max_input_bytes.min(self.budget);
        match self.sources.read(address, max) {
            Ok(data) => {
                // What the caller adds by name can be larger.
                self.budget = self.budget.saturating_sub(data.len() as u64);
                Some(data)
            }
            Err(error) => {
                self.found.report(
                    DiagnosticKind::Unsupported,
                    "html.resource",
                    format!("the {kind} `{}` was not loaded: {error}", short(address)),
                );
                None
            }
        }
    }

    /// Loads a font, and unpacks one that is compressed for the web. A damaged one is empty.
    pub fn font(&mut self, address: &str) -> Option<Vec<u8>> {
        let data = self.load(address, "font")?;
        Some(match data.first_chunk() {
            Some(b"wOFF") if unpacked_woff(&data) <= MAX_FONT => {
                wuff::decompress_woff1(&data).unwrap_or_default()
            }
            Some(b"wOFF") => Vec::new(),
            Some(b"wOF2") => wuff::decompress_woff2(&data).unwrap_or_default(),
            _ => data.to_vec(),
        })
    }

    pub fn image(&mut self, address: &str) -> Option<Rc<Loaded>> {
        if let Some(known) = self.images.get(address) {
            return known.clone();
        }
        let data = self.load(address, "image");
        let image = data.and_then(|data| {
            if svg::is_svg(&data) {
                return self.svg(&data);
            }
            let read = foliarch_pdf::image_size(&data);
            let Some(size) = read else {
                self.found.report(
                    DiagnosticKind::Unsupported,
                    "html.image",
                    format!(
                        "the image `{}` is not a PNG, JPEG, GIF, WebP or SVG file",
                        short(address)
                    ),
                );
                return None;
            };
            Some(Rc::new(Loaded {
                content: LoadedContent::Picture(Picture {
                    data,
                    crop: [0.0; 4],
                    mirror: [false; 2],
                }),
                size: size.map(Some),
                ratio: Some(size[0] / size[1]),
            }))
        });
        self.images.insert(address.to_owned(), image.clone());
        image
    }

    pub fn svg(&mut self, data: &[u8]) -> Option<Rc<Loaded>> {
        if let Some(known) = self.drawings.get(data) {
            return known.clone();
        }
        let max = self.limits.max_image_pixels;
        let image = match svg::read(data, self.fonts, max, self.keeps_svg, &mut self.found) {
            Ok(page) => {
                let [width, height] = page.size;
                Some(Rc::new(Loaded {
                    content: LoadedContent::Page(page.file),
                    size: match page.is_sized {
                        true => [Some(width), Some(height)],
                        false => [None; 2],
                    },
                    ratio: (height > 0.0).then(|| width / height),
                }))
            }
            Err(error) => {
                self.found.report(
                    DiagnosticKind::Unsupported,
                    "html.image",
                    format!("an SVG image cannot be read: {error}"),
                );
                None
            }
        };
        self.drawings.insert(data.to_vec(), image.clone());
        image
    }

    pub fn element_named(&mut self, document: &Document, name: &str) -> Option<NodeId> {
        let names = self.names.get_or_insert_with(|| {
            let mut names = HashMap::new();
            for id in document.descendants(crate::dom::ROOT) {
                let own = document.attribute(id, "id").or_else(|| {
                    let is_link = document.html_name(id).is_some_and(|name| &**name == "a");
                    document.attribute(id, "name").filter(|_| is_link)
                });
                if let Some(own) = own {
                    names.entry(own.to_owned()).or_insert(id);
                }
            }
            names
        });
        names.get(name).copied()
    }

    /// The text of a style sheet. Addresses in it become relative to the document.
    pub fn sheet(&mut self, address: &str) -> Option<String> {
        if let Some(known) = self.sheets.get(address) {
            return known.clone();
        }
        let text = self.read_sheet(address);
        self.sheets.insert(address.to_owned(), text.clone());
        text
    }

    fn read_sheet(&mut self, address: &str) -> Option<String> {
        let data = self.load(address, "style sheet")?;
        let text = String::from_utf8_lossy(&data);
        let text = text.trim_start_matches('\u{feff}');
        let is_file = strip_scheme(address, "data:").is_none();
        Some(match address.rsplit_once('/') {
            Some((folder, _)) if is_file => moved(text, folder),
            _ => text.to_owned(),
        })
    }
}

impl Import for Assets<'_> {
    fn load(&mut self, address: &str) -> Option<String> {
        self.sheet(address)
    }
}

/// Puts a folder before the addresses in a style sheet: those of `url()` and `@import`.
fn moved(text: &str, folder: &str) -> String {
    let bytes = text.as_bytes();
    let is_at = |at: usize, word: &str| {
        let own = bytes.get(at..at + word.len());
        own.is_some_and(|own| own.eq_ignore_ascii_case(word.as_bytes()))
    };
    let is_name = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_') || !c.is_ascii();
    // Place after the string that starts at another one.
    let after_string = |start: usize| {
        let mut at = start + 1;
        while let Some(c) = bytes.get(at).filter(|c| **c != b'\n') {
            at += if *c == b'\\' { 2 } else { 1 };
            if *c == bytes[start] {
                break;
            }
        }
        at.min(bytes.len())
    };
    let mut out = String::with_capacity(text.len());
    let (mut at, mut copied) = (0, 0);
    let mut is_import = false;
    while at < bytes.len() {
        let start = match bytes[at] {
            b'/' if is_at(at, "/*") => {
                let end = text[at + 2..].find("*/");
                at = end.map_or(bytes.len(), |end| at + end + 4);
                continue;
            }
            b'"' | b'\'' => {
                let start = at + 1;
                at = after_string(at);
                if !std::mem::take(&mut is_import) {
                    continue;
                }
                start
            }
            b'u' | b'U' if is_at(at, "url(") && (at == 0 || !is_name(bytes[at - 1])) => {
                is_import = false;
                let rest = &text[at + 4..];
                let start = at + 4 + rest.len() - rest.trim_start().len();
                match bytes.get(start) {
                    Some(b'"' | b'\'') => {
                        at = after_string(start);
                        start + 1
                    }
                    _ => {
                        let end = text[start..].find(')');
                        at = end.map_or(bytes.len(), |end| start + end);
                        start
                    }
                }
            }
            c => {
                if is_at(at, "@import") {
                    is_import = true;
                } else if matches!(c, b';' | b'{' | b'}') {
                    is_import = false;
                }
                at += if c == b'\\' { 2 } else { 1 };
                continue;
            }
        };
        let address = text[start..at].trim_end_matches(['"', '\'']);
        if !address.is_empty() && !address.contains(':') && !address.starts_with(['/', '#']) {
            out.push_str(&text[copied..start]);
            out.push_str(folder);
            out.push('/');
            copied = start;
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// The code that an element describes.
pub(crate) fn code(
    name: &str,
    value: &str,
    kind: &str,
    correction: Option<&str>,
) -> Result<Code, String> {
    if value.is_empty() {
        return Err("it has no value".to_owned());
    }
    let code = match (name, &*kind.to_ascii_lowercase()) {
        ("folio-qr", _) => {
            let code = Code::qr(value);
            match correction.map(str::trim) {
                None => code,
                Some("L" | "low") => code.correction(Correction::Low),
                Some("M" | "medium") => code.correction(Correction::Medium),
                Some("Q" | "quartile") => code.correction(Correction::Quartile),
                Some("H" | "high") => code.correction(Correction::High),
                Some(other) => return Err(format!("`{other}` is no correction")),
            }
        }
        (_, "" | "code128" | "code-128") => Code::code_128(value),
        (_, "ean13" | "ean-13") => Code::ean_13(value),
        (_, "ean8" | "ean-8") => Code::ean_8(value),
        (_, "upca" | "upc-a") => Code::upc_a(value),
        (_, other) => return Err(format!("`{other}` is no kind of barcode")),
    };
    // What cannot be encoded shows now.
    code.canvas([1e6, 1e6]).map_err(|error| error.to_string())?;
    Ok(code)
}

/// Usual size of a code in pixels, and its ratio if that is fixed.
pub(crate) fn code_size(code: &Code) -> ([Option<f32>; 2], Option<f32>) {
    let size = code
        .canvas([1e6, 1e6])
        .map_or([0.0; 2], |canvas| canvas.size);
    let pixels = size.map(|side| Some(side * 96.0 / 72.0));
    (pixels, code.is_square().then_some(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_in_a_style_sheet_become_relative_to_the_document() {
        let text = "@import 'a.css';@import url(b.css);x{y:url(\"../i.png\")}z{y:url(data:,1)}";
        assert_eq!(
            moved(text, "css/print"),
            "@import 'css/print/a.css';@import url(css/print/b.css);\
             x{y:url(\"css/print/../i.png\")}z{y:url(data:,1)}"
        );
        let others = "/* url(a) */x{y:\"see url(b)\";z:url( data:image/svg+xml,url(%23g))}\
                      @media x{a{b:my-url(c);d:url()}}@import 'é.css' layer(x);";
        assert_eq!(moved(others, "f"), others.replace("é", "f/é"));
    }

    #[test]
    fn data_addresses_have_two_forms() {
        assert_eq!(
            data("text/plain;base64,Rm9saW8", 99).as_deref(),
            Ok(&b"Folio"[..])
        );
        assert!(data("text/plain;base64,Rm9saW8", 4).is_err());
        assert_eq!(data(",a%20b", 99).as_deref(), Ok(&b"a b"[..]));
        assert!(data("text/plain", 99).is_err());
    }
}
