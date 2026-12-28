//! Standards that a PDF file can promise to follow.

use std::fmt;
use std::str::FromStr;

use foliarch_core::calendar::{Moment, date};
use krilla::configure::{Accessibility, Archival, ConfigurationBuilder, ValidationError};
use krilla::metadata::DateTime;
use krilla::text::Font;

/// Most problems that one message lists.
const MOST_PROBLEMS: usize = 8;

/// A level of PDF/A-2, for files that have to look the same in many years.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Archive {
    /// PDF/A-2b: the pages always look the same.
    A2b,
    /// PDF/A-2u: their text can also be found and copied.
    A2u,
    /// PDF/A-2a: their structure is in the file, too.
    A2a,
}

/// The standards that a PDF file follows. Without any, it is a usual PDF file.
///
/// A document that cannot follow them is an error; it never becomes a file that only claims
/// to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Standards {
    pub(crate) archive: Option<Archive>,
    pub(crate) is_accessible: bool,
    pub(crate) date: Option<Moment>,
}

impl Standards {
    /// No standard.
    pub fn new() -> Self {
        Self::default()
    }

    /// Follows PDF/A-2, which also needs a [`date`](Self::date).
    #[must_use]
    pub fn archive(mut self, level: Archive) -> Self {
        self.archive = Some(level);
        self
    }

    /// Follows PDF/UA-1, so that people who do not see the pages can read them.
    #[must_use]
    pub fn accessible(mut self) -> Self {
        self.is_accessible = true;
        self
    }

    /// Sets when the file was made. The clock is never read, so that the same document always
    /// gives the same file.
    #[must_use]
    pub fn date(mut self, date: Moment) -> Self {
        self.date = Some(date);
        self
    }

    /// Whether the date is set.
    pub fn has_date(&self) -> bool {
        self.date.is_some()
    }

    /// Whether there is no standard to follow.
    pub fn is_empty(&self) -> bool {
        self.archive.is_none() && !self.is_accessible
    }

    /// Whether the file needs its structure.
    pub fn needs_structure(&self) -> bool {
        self.is_accessible || self.archive == Some(Archive::A2a)
    }

    pub(crate) fn configure(&self, mut to: ConfigurationBuilder) -> ConfigurationBuilder {
        if let Some(level) = self.archive {
            to = to.with_archival_validator(match level {
                Archive::A2b => Archival::A2_B,
                Archive::A2u => Archival::A2_U,
                Archive::A2a => Archival::A2_A,
            });
        }
        if self.is_accessible {
            to = to.with_accessibility_validator(Accessibility::UA1);
        }
        to
    }

    /// The date for the file, which only has one if it follows a standard.
    pub(crate) fn date_time(&self) -> Option<DateTime> {
        let moment = self.date.filter(|_| !self.is_empty())?;
        let (year, month, day) = date(moment.days());
        let seconds = moment.seconds();
        let part = |value: u32| u8::try_from(value).unwrap_or(0);
        Some(
            DateTime::new(u16::try_from(year).ok()?)
                .month(part(month))
                .day(part(day))
                .hour(part(seconds / 3600))
                .minute(part(seconds / 60 % 60))
                .second(part(seconds % 60)),
        )
    }
}

impl fmt::Display for Standards {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let archive = self.archive.map(|level| match level {
            Archive::A2b => "PDF/A-2b",
            Archive::A2u => "PDF/A-2u",
            Archive::A2a => "PDF/A-2a",
        });
        let accessible = self.is_accessible.then_some("PDF/UA-1");
        let names: Vec<_> = archive.into_iter().chain(accessible).collect();
        f.write_str(&names.join(" and "))
    }
}

/// Why text does not name standards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseStandardsError(String);

impl fmt::Display for ParseStandardsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseStandardsError {}

impl FromStr for Standards {
    type Err = ParseStandardsError;

    /// Reads names such as `a-2b`, `PDF/A-2b` or `a-2a,ua-1`.
    fn from_str(text: &str) -> Result<Self, ParseStandardsError> {
        let mut out = Self::new();
        for name in text.split(',') {
            let name = name.trim().to_ascii_lowercase();
            let level = match name.strip_prefix("pdf/").unwrap_or(&name) {
                "a-2b" => Archive::A2b,
                "a-2u" => Archive::A2u,
                "a-2a" => Archive::A2a,
                "ua-1" => {
                    out.is_accessible = true;
                    continue;
                }
                _ => {
                    return Err(ParseStandardsError(format!(
                        "unknown PDF standard {name:?}; there are a-2b, a-2u, a-2a and ua-1"
                    )));
                }
            };
            if out.archive.is_some_and(|other| other != level) {
                let message = "a file can only follow one level of PDF/A";
                return Err(ParseStandardsError(message.into()));
            }
            out.archive = Some(level);
        }
        Ok(out)
    }
}

/// A problem that the writer of the file does not look for.
pub(crate) const NO_LANGUAGE: &str = "the document does not say its language";

/// Tells why a document cannot follow the standards.
pub(crate) fn explain(standards: Standards, all: Vec<String>) -> String {
    let mut problems: Vec<String> = Vec::new();
    for problem in all {
        if !problems.contains(&problem) {
            problems.push(problem);
        }
    }
    let more = problems.len().saturating_sub(MOST_PROBLEMS);
    problems.truncate(MOST_PROBLEMS);
    let problems = problems.join("; ");
    let more = match more {
        0 => String::new(),
        more => format!("; and {more} more"),
    };
    format!("the document cannot follow {standards}: {problems}{more}")
}

/// Describes a problem with the names of the images and what gives that of a font.
pub(crate) fn problem(
    error: &ValidationError,
    figures: &[String],
    name: impl Fn(&Font) -> String,
) -> String {
    use ValidationError as E;
    match error {
        E::ContainsNotDefGlyph(font, _, text) => {
            format!(
                "no font has the characters {text:?}, last tried {}",
                name(font)
            )
        }
        E::NoCodepointMapping(font, ..) => {
            format!("a glyph of {} stands for no character", name(font))
        }
        E::InvalidCodepointMapping(font, _, c, _) => format!(
            "the text has the character U+{:04X} in {}, which is not allowed",
            u32::from(*c),
            name(font)
        ),
        E::UnicodePrivateArea(font, _, c, _) => format!(
            "the text has the character U+{:04X} in {}, whose meaning only that font knows",
            u32::from(*c),
            name(font)
        ),
        E::RestrictedLicense(font) => {
            format!(
                "the licence of {} does not let files contain it",
                name(font)
            )
        }
        E::MissingDocumentDate => "the date of the file is not set".into(),
        E::NoDocumentTitle => "the document has no title".into(),
        E::NoDocumentLanguage => NO_LANGUAGE.into(),
        E::MissingAltText(place) => {
            let index = place.and_then(|place| usize::try_from(place.get() - 1).ok());
            let figure = index.and_then(|index| figures.get(index));
            let figure = figure.map_or("an image", |name| name);
            format!("{figure} has no text that describes it")
        }
        E::MissingAnnotationAltText(_) => "a link has no text that describes it".into(),
        E::MissingHeadingTitle => "a heading has no text".into(),
        E::MissingDocumentOutline => "the document has no outline".into(),
        E::MissingTagging => "the structure of the document is not known".into(),
        E::ContainsPostScript(_) => "an SVG image has a gradient that repeats".into(),
        E::EmbeddedPDF(_) => "it contains pages of another PDF file".into(),
        E::MissingCMYKProfile => "an image has CMYK colours without a profile".into(),
        E::TooHighQNestingLevel => "too many clipped areas are inside of each other".into(),
        E::TooLongString => "a text of its properties is too long".into(),
        other => format!("{other:?}"),
    }
}
