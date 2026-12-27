//! Text and its formatting.

use std::sync::Arc;

use foliarch_core::Twips;
use foliarch_core::word::{
    Alignment, BreakKind, Color, FieldKind, Inline, LineSpacing, LinkTarget, Rgb, RunProps,
    Underline, VerticalAlign,
};

use super::build::{length, size};

/// Gives a type with a field `run` the methods for formatting text.
macro_rules! formatting {
    ($name:ident) => {
        impl $name {
            /// Family of the font, such as `Arial`. If it is not installed, a
            /// similar one is used and reported.
            #[must_use]
            pub fn font(mut self, family: impl Into<String>) -> Self {
                let family = Some(family.into());
                let run = self.run_mut();
                run.font_east_asia = family.clone();
                run.font_complex = family.clone();
                run.font = family;
                self
            }

            /// Size of the letters in points.
            #[must_use]
            pub fn size(mut self, points: f32) -> Self {
                let run = self.run_mut();
                run.size = Some(size(points));
                run.size_complex = run.size;
                self
            }

            /// Bold.
            #[must_use]
            pub fn bold(mut self) -> Self {
                let run = self.run_mut();
                run.bold = Some(true);
                run.bold_complex = Some(true);
                self
            }

            /// Neither bold nor italic, in a place where text would be.
            #[must_use]
            pub fn regular(mut self) -> Self {
                let run = self.run_mut();
                run.bold = Some(false);
                run.bold_complex = Some(false);
                run.italic = Some(false);
                run.italic_complex = Some(false);
                self
            }

            /// Italic.
            #[must_use]
            pub fn italic(mut self) -> Self {
                let run = self.run_mut();
                run.italic = Some(true);
                run.italic_complex = Some(true);
                self
            }

            /// With a line below.
            #[must_use]
            pub fn underline(mut self) -> Self {
                self.run_mut().underline = Some(Some(Underline::default()));
                self
            }

            /// Crossed out.
            #[must_use]
            pub fn strike(mut self) -> Self {
                self.run_mut().strike = Some(true);
                self
            }

            /// Colour behind the letters.
            #[must_use]
            pub fn highlight(mut self, color: Rgb) -> Self {
                self.run_mut().background = Some(Some(color));
                self
            }

            /// More space between letters in points, or less if it is negative.
            #[must_use]
            pub fn letter_spacing(mut self, points: f32) -> Self {
                let space = (points * 20.0).round().clamp(-200.0, 2000.0);
                self.run_mut().spacing = Some(Twips(space as i32));
                self
            }

            /// Colour of the letters.
            #[must_use]
            pub fn color(mut self, color: Rgb) -> Self {
                self.run_mut().color = Some(Color::Rgb(color));
                self
            }
        }
    };
}

/// Formatting for all the text of a place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub(crate) run: RunProps,
}

impl Style {
    /// Changes nothing.
    pub fn new() -> Self {
        Self::default()
    }

    fn run_mut(&mut self) -> &mut RunProps {
        &mut self.run
    }
}

/// A piece of a [`Text`] with formatting of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    /// Most pieces have none.
    pub(crate) run: Option<Box<RunProps>>,
    pub(crate) link: Option<Arc<LinkTarget>>,
    pub(crate) content: Vec<Inline>,
}

impl Span {
    /// Text. A line feed starts a new line in the same paragraph, and a tab
    /// goes to the next tab stop.
    pub fn new(text: impl AsRef<str>) -> Self {
        let mut content = Vec::new();
        for (i, line) in text.as_ref().split('\n').enumerate() {
            if i > 0 {
                content.push(Inline::Break(BreakKind::Line));
            }
            for (i, part) in line.split('\t').enumerate() {
                if i > 0 {
                    content.push(Inline::Tab);
                }
                let part: String = part.chars().filter(|c| !c.is_control()).collect();
                if !part.is_empty() {
                    content.push(Inline::Text(part));
                }
            }
        }
        content.shrink_to_fit();
        Self {
            content,
            ..Self::default()
        }
    }

    fn run_mut(&mut self) -> &mut RunProps {
        self.run.get_or_insert_default()
    }

    fn field(kind: FieldKind) -> Self {
        Self {
            content: vec![Inline::Field(kind)],
            ..Self::default()
        }
    }

    /// Number of the page where it stands.
    pub fn page_number() -> Self {
        Self::field(FieldKind::Page(None))
    }

    /// Number of pages of the document.
    pub fn page_count() -> Self {
        Self::field(FieldKind::PageCount(Default::default()))
    }

    /// Opens an address, such as `https://example.com`.
    #[must_use]
    pub fn link(mut self, address: impl Into<String>) -> Self {
        self.link = Some(Arc::new(LinkTarget::Uri(address.into())));
        self
    }

    /// Goes to the text with this [`Text::anchor`].
    #[must_use]
    pub fn link_to(mut self, anchor: impl Into<String>) -> Self {
        self.link = Some(Arc::new(LinkTarget::Bookmark(anchor.into())));
        self
    }

    /// Smaller and raised.
    #[must_use]
    pub fn superscript(mut self) -> Self {
        self.run_mut().vertical_align = Some(VerticalAlign::Superscript);
        self
    }

    /// Smaller and lowered.
    #[must_use]
    pub fn subscript(mut self) -> Self {
        self.run_mut().vertical_align = Some(VerticalAlign::Subscript);
        self
    }
}

impl<T: AsRef<str>> From<T> for Span {
    fn from(text: T) -> Self {
        Self::new(text)
    }
}

/// A paragraph.
///
/// ```
/// use foliarch_pdf::document::{Span, Text};
///
/// let text = Text::new("Total: ").span(Span::new("$120.00").bold()).right();
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    /// Formatting of the pieces that set none.
    pub(crate) run: Option<Box<RunProps>>,
    pub(crate) spans: Vec<Span>,
    pub(crate) alignment: Option<Alignment>,
    pub(crate) line_height: Option<LineSpacing>,
    pub(crate) keep_next: bool,
    pub(crate) heading: Option<u8>,
    pub(crate) anchor: Option<String>,
}

impl Text {
    /// A paragraph with this text or [`Span`].
    pub fn new(text: impl Into<Span>) -> Self {
        Self::default().span(text)
    }

    /// Adds a piece at the end.
    #[must_use]
    pub fn span(mut self, span: impl Into<Span>) -> Self {
        if self.spans.is_empty() {
            // Most texts have no other one.
            self.spans.reserve_exact(1);
        }
        self.spans.push(span.into());
        self
    }

    fn run_mut(&mut self) -> &mut RunProps {
        self.run.get_or_insert_default()
    }

    fn aligned(mut self, alignment: Alignment) -> Self {
        self.alignment = Some(alignment);
        self
    }

    /// At the left, also in a column of a table that is aligned otherwise.
    #[must_use]
    pub fn left(self) -> Self {
        self.aligned(Alignment::Start)
    }

    /// In the middle.
    #[must_use]
    pub fn center(self) -> Self {
        self.aligned(Alignment::Center)
    }

    /// At the right.
    #[must_use]
    pub fn right(self) -> Self {
        self.aligned(Alignment::End)
    }

    /// With lines of the same width, except the last one.
    #[must_use]
    pub fn justify(self) -> Self {
        self.aligned(Alignment::Justify)
    }

    /// Distance between lines, as a multiple of the usual one.
    #[must_use]
    pub fn line_height(mut self, multiple: f32) -> Self {
        self.line_height = Some(LineSpacing::Multiple(length(multiple * 12.0).0.max(1)));
        self
    }

    /// Never ends a page before what follows starts.
    #[must_use]
    pub fn keep_with_next(mut self) -> Self {
        self.keep_next = true;
        self
    }

    /// Makes it a heading of a level from 1 to 9. Headings are in the outline
    /// of the PDF and in [`Contents`](super::Contents), and they never end a
    /// page.
    #[must_use]
    pub fn heading(mut self, level: u8) -> Self {
        self.heading = Some(level.clamp(1, 9));
        self
    }

    /// A name for [`Span::link_to`].
    #[must_use]
    pub fn anchor(mut self, name: impl Into<String>) -> Self {
        self.anchor = Some(name.into());
        self
    }

    /// Its characters.
    pub(crate) fn plain(&self) -> String {
        let content = self.spans.iter().flat_map(|span| &span.content);
        let text = content.map(|item| match item {
            Inline::Text(text) => text.as_str(),
            _ => " ",
        });
        text.collect()
    }
}

impl<T: AsRef<str>> From<T> for Text {
    fn from(text: T) -> Self {
        Self::new(text)
    }
}

formatting!(Style);
formatting!(Span);
formatting!(Text);
