//! Formats, their detection and the conversions between them.

use std::fmt;
use std::io::Cursor;
use std::path::Path;

use foliarch_core::{Error, Limits, Result};

/// A document format that Foliarch can recognise. Recognising a format does not
/// mean that it can be converted; see [`Format::conversions`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[expect(missing_docs, reason = "the variants are file extensions")]
pub enum Format {
    Docx,
    Docm,
    Dotx,
    Dotm,
    Doc,
    Odt,
    Ott,
    Rtf,
    Txt,
    Xlsx,
    Xlsm,
    Xltx,
    Xltm,
    Xlsb,
    Xls,
    Ods,
    Ots,
    Csv,
    Tsv,
    Pptx,
    Pptm,
    Potx,
    Potm,
    Ppsx,
    Ppsm,
    Ppt,
    Odp,
    Otp,
    Odg,
    Otg,
    Pdf,
    Png,
    Jpg,
    Gif,
    Bmp,
    Tif,
    Html,
}

/// Extension and MIME type of every format.
const FORMATS: &[(Format, &str, &str)] = &[
    (
        Format::Docx,
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (
        Format::Docm,
        "docm",
        "application/vnd.ms-word.document.macroEnabled.12",
    ),
    (
        Format::Dotx,
        "dotx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
    ),
    (
        Format::Dotm,
        "dotm",
        "application/vnd.ms-word.template.macroEnabled.12",
    ),
    (Format::Doc, "doc", "application/msword"),
    (
        Format::Odt,
        "odt",
        "application/vnd.oasis.opendocument.text",
    ),
    (
        Format::Ott,
        "ott",
        "application/vnd.oasis.opendocument.text-template",
    ),
    (Format::Rtf, "rtf", "application/rtf"),
    (Format::Txt, "txt", "text/plain"),
    (
        Format::Xlsx,
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (
        Format::Xlsm,
        "xlsm",
        "application/vnd.ms-excel.sheet.macroEnabled.12",
    ),
    (
        Format::Xltx,
        "xltx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
    ),
    (
        Format::Xltm,
        "xltm",
        "application/vnd.ms-excel.template.macroEnabled.12",
    ),
    (
        Format::Xlsb,
        "xlsb",
        "application/vnd.ms-excel.sheet.binary.macroEnabled.12",
    ),
    (Format::Xls, "xls", "application/vnd.ms-excel"),
    (
        Format::Ods,
        "ods",
        "application/vnd.oasis.opendocument.spreadsheet",
    ),
    (
        Format::Ots,
        "ots",
        "application/vnd.oasis.opendocument.spreadsheet-template",
    ),
    (Format::Csv, "csv", "text/csv"),
    (Format::Tsv, "tsv", "text/tab-separated-values"),
    (
        Format::Pptx,
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    (
        Format::Pptm,
        "pptm",
        "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
    ),
    (
        Format::Potx,
        "potx",
        "application/vnd.openxmlformats-officedocument.presentationml.template",
    ),
    (
        Format::Potm,
        "potm",
        "application/vnd.ms-powerpoint.template.macroEnabled.12",
    ),
    (
        Format::Ppsx,
        "ppsx",
        "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
    ),
    (
        Format::Ppsm,
        "ppsm",
        "application/vnd.ms-powerpoint.slideshow.macroEnabled.12",
    ),
    (Format::Ppt, "ppt", "application/vnd.ms-powerpoint"),
    (
        Format::Odp,
        "odp",
        "application/vnd.oasis.opendocument.presentation",
    ),
    (
        Format::Otp,
        "otp",
        "application/vnd.oasis.opendocument.presentation-template",
    ),
    (
        Format::Odg,
        "odg",
        "application/vnd.oasis.opendocument.graphics",
    ),
    (
        Format::Otg,
        "otg",
        "application/vnd.oasis.opendocument.graphics-template",
    ),
    (Format::Pdf, "pdf", "application/pdf"),
    (Format::Png, "png", "image/png"),
    (Format::Jpg, "jpg", "image/jpeg"),
    (Format::Gif, "gif", "image/gif"),
    (Format::Bmp, "bmp", "image/bmp"),
    (Format::Tif, "tif", "image/tiff"),
    (Format::Html, "html", "text/html"),
];

/// What a conversion preserves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Fidelity {
    /// The appearance of the pages.
    Visual,
    /// Only the text.
    Text,
}

/// A conversion the engine implements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Conversion {
    /// Input format.
    pub from: Format,
    /// Output format.
    pub to: Format,
    /// What the output preserves.
    pub fidelity: Fidelity,
}

impl Format {
    /// Every format that can be recognised.
    pub fn all() -> impl Iterator<Item = Self> {
        FORMATS.iter().map(|(format, ..)| *format)
    }

    /// Every conversion the engine implements.
    pub fn conversions() -> impl Iterator<Item = Conversion> {
        let targets = [
            (Format::Pdf, Fidelity::Visual),
            (Format::Txt, Fidelity::Text),
        ];
        Self::all()
            .filter(|format| {
                format.is_word_ooxml()
                    || *format == Self::Doc
                    || format.is_word_odf()
                    || *format == Self::Rtf
                    || format.is_sheet_ooxml()
                    || *format == Self::Xls
                    || format.is_slide_ooxml()
                    || *format == Self::Ppt
                    || format.is_sheet_odf()
                    || format.is_slide_odf()
                    || format.is_table()
                    || format.is_picture()
                    || *format == Self::Pdf
                    || (*format == Self::Html && cfg!(feature = "html"))
            })
            .flat_map(move |from| {
                // What was read on pages has places and tables that plain text has not.
                let is_scan = from.is_picture() || from == Self::Pdf;
                let html = is_scan.then_some((Self::Html, Fidelity::Text));
                let targets = targets.into_iter().chain(html);
                targets.map(move |(to, fidelity)| Conversion { from, to, fidelity })
            })
    }

    pub(crate) fn is_word_ooxml(self) -> bool {
        matches!(self, Self::Docx | Self::Docm | Self::Dotx | Self::Dotm)
    }

    pub(crate) fn is_sheet_ooxml(self) -> bool {
        matches!(
            self,
            Self::Xlsx | Self::Xlsm | Self::Xltx | Self::Xltm | Self::Xlsb
        )
    }

    pub(crate) fn is_slide_ooxml(self) -> bool {
        matches!(
            self,
            Self::Pptx | Self::Pptm | Self::Potx | Self::Potm | Self::Ppsx | Self::Ppsm
        )
    }

    pub(crate) fn is_word_odf(self) -> bool {
        matches!(self, Self::Odt | Self::Ott)
    }

    pub(crate) fn is_slide_odf(self) -> bool {
        matches!(self, Self::Odp | Self::Otp | Self::Odg | Self::Otg)
    }

    pub(crate) fn is_sheet_odf(self) -> bool {
        matches!(self, Self::Ods | Self::Ots)
    }

    /// Whether the format is a table in a text file, which nothing in the
    /// content shows for sure.
    pub(crate) fn is_table(self) -> bool {
        matches!(self, Self::Csv | Self::Tsv)
    }

    /// Whether the format is a picture.
    pub fn is_picture(self) -> bool {
        matches!(
            self,
            Self::Png | Self::Jpg | Self::Gif | Self::Bmp | Self::Tif
        )
    }

    /// Usual file extension, without the dot.
    pub fn extension(self) -> &'static str {
        self.entry().1
    }

    /// MIME type.
    pub fn mime(self) -> &'static str {
        self.entry().2
    }

    fn entry(self) -> &'static (Self, &'static str, &'static str) {
        // Variants and rows have the same order, which a test checks.
        &FORMATS[self as usize]
    }

    /// The format with this extension, without the dot, in any case.
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = match extension.to_ascii_lowercase().as_str() {
            "dot" => "doc",
            "xlt" => "xls",
            "pps" | "pot" => "ppt",
            "fodt" => "odt",
            "fods" => "ods",
            "fodp" => "odp",
            "fodg" => "odg",
            "jpeg" => "jpg",
            "tiff" => "tif",
            "htm" | "xhtml" => "html",
            _ => extension,
        };
        let is_match = |entry: &&(_, &str, _)| entry.1.eq_ignore_ascii_case(extension);
        FORMATS.iter().find(is_match).map(|(format, ..)| *format)
    }

    /// The format that a file name suggests.
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        Self::from_extension(path.as_ref().extension()?.to_str()?)
    }

    /// Recognises a document by its content or, if that says nothing, by the
    /// format that it is expected to have. This is the only way to recognise
    /// [`Format::Csv`], [`Format::Tsv`] and HTML that does not start with a
    /// document type or the element `html`.
    ///
    /// # Errors
    ///
    /// Fails if neither the content nor `expected` tells the format, or the container is damaged.
    pub fn detect_or(bytes: &[u8], expected: Option<Self>, limits: &Limits) -> Result<Self> {
        match (Self::detect(bytes, limits), expected) {
            // Text can mention the mark of PDF files, which can be after other content.
            (Err(Error::UnknownFormat(_)) | Ok(Self::Pdf), Some(format))
                if (format.is_table() || format == Self::Html)
                    && !bytes.starts_with(PDF)
                    && foliarch_csv::is_text(bytes) =>
            {
                Ok(format)
            }
            (found, _) => found,
        }
    }

    fn picture(bytes: &[u8]) -> Option<Self> {
        Some(match bytes {
            [0x89, b'P', b'N', b'G', ..] => Self::Png,
            [0xFF, 0xD8, 0xFF, ..] => Self::Jpg,
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Self::Gif,
            // Text can start with these letters, too, but not with zeros.
            [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => Self::Bmp,
            [b'I', b'I', 0x2A, 0, ..] | [b'M', b'M', 0, 0x2A, ..] => Self::Tif,
            _ => return None,
        })
    }

    /// Recognises a document by its content.
    ///
    /// # Errors
    ///
    /// Fails if the format is not known or the container is damaged.
    pub fn detect(bytes: &[u8], limits: &Limits) -> Result<Self> {
        let unknown = |why: String| Err(Error::UnknownFormat(why));
        // Readers accept a PDF header within the first 1024 bytes.
        let start = &bytes[..bytes.len().min(1024)];
        // Text can start with these letters, too.
        if bytes.starts_with(b"PK") && bytes.get(2).is_none_or(|byte| *byte < b' ') {
            let Some(mime) = foliarch_ooxml::declared_type(bytes, limits)? else {
                return unknown("a ZIP archive that is not a document".into());
            };
            // The main part's type is the document's with a suffix. The part
            // of a binary workbook is not XML.
            let base = mime.strip_suffix("+xml").unwrap_or(&mime);
            let base = base.strip_suffix(".main").unwrap_or(&mime);
            // LibreOffice also knows drawings by a name that is not a standard.
            let base = match base {
                "application/vnd.oasis.opendocument.drawing" => Self::Odg.mime(),
                _ => base,
            };
            // MIME types of macro formats end in a version; part types do not.
            let known = FORMATS.iter().find(|(.., mime)| {
                let mime = mime.strip_suffix(".12").unwrap_or(mime);
                mime.eq_ignore_ascii_case(base.strip_suffix(".12").unwrap_or(base))
            });
            match known {
                Some((format, ..)) => Ok(*format),
                None => unknown(format!("a package of type {mime:?}")),
            }
        } else if bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
            let file = cfb::CompoundFile::open(Cursor::new(bytes))
                .map_err(|e| Error::invalid("container", e))?;
            let has = |name| file.is_stream(name);
            match () {
                () if has("/EncryptedPackage") => Err(Error::Encrypted),
                () if has("/WordDocument") => Ok(Self::Doc),
                () if has("/Workbook") || has("/Book") => Ok(Self::Xls),
                () if has("/PowerPoint Document") => Ok(Self::Ppt),
                () => unknown("an OLE file that is not a document".into()),
            }
        } else if bytes.starts_with(b"{\\rtf") {
            Ok(Self::Rtf)
        } else if is_html(start) {
            Ok(Self::Html)
        } else if start.windows(PDF.len()).any(|window| window == PDF) {
            Ok(Self::Pdf)
        } else if let Some(format) = Self::picture(bytes) {
            Ok(format)
        } else if let Some(mime) = foliarch_odf::flat_type(bytes) {
            let known = FORMATS.iter().find(|entry| entry.2 == mime);
            match known {
                Some((format, ..)) => Ok(*format),
                None => unknown(format!("a document of type {mime:?}")),
            }
        } else {
            unknown("the content matches no known format".into())
        }
    }
}

/// Start of PDF files.
const PDF: &[u8] = b"%PDF-";

/// Whether text starts as only HTML does, after blanks and comments.
fn is_html(start: &[u8]) -> bool {
    let mut rest = start
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(start)
        .trim_ascii_start();
    while let Some(comment) = rest.strip_prefix(b"<!--") {
        let Some(end) = comment.windows(3).position(|end| end == b"-->") else {
            return false;
        };
        rest = comment[end + 3..].trim_ascii_start();
    }
    let has = |name: &[u8]| {
        let own = rest.get(..name.len());
        let next = rest.get(name.len()).copied();
        own.is_some_and(|own| own.eq_ignore_ascii_case(name))
            && next.is_some_and(|next| next == b'>' || next.is_ascii_whitespace())
    };
    has(b"<!doctype html") || has(b"<html")
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.extension())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_rows_follow_the_variants() {
        for (i, (format, extension, _)) in FORMATS.iter().enumerate() {
            assert_eq!(*format as usize, i);
            assert_eq!(format!("{format:?}").to_lowercase(), *extension);
        }
    }

    #[test]
    fn other_extensions_name_the_same_formats() {
        for (name, format) in [
            ("a.FODT", Format::Odt),
            ("b.fods", Format::Ods),
            ("c.fodp", Format::Odp),
            ("d.fodg", Format::Odg),
            ("e.HTM", Format::Html),
        ] {
            assert_eq!(Format::from_path(name), Some(format));
        }
    }
}
