//! Reader for paragraphs.

use std::sync::Arc;

use foliarch_calc::value_format::format_number;
use foliarch_core::calendar::date;
use foliarch_core::sheet::Surroundings;
use foliarch_core::word::{
    Alignment, BreakKind, FieldKind, Inline, LinkTarget, NumberFormat, Paragraph, Run, RunProps,
};
use foliarch_core::{DiagnosticKind, Diagnostics};
use roxmltree::Node;

use crate::number::SlideDate;
use crate::paragraph::TextLook;
use crate::style::Styles;
use crate::xml::{get, is, is_true, local, number};

/// Most spaces that one element stands for.
const MAX_SPACES: usize = 1000;

/// A piece of a paragraph.
pub(crate) struct Piece<'d> {
    /// Name of its character style.
    pub style: Option<&'d str>,
    pub link: Option<&'d str>,
    pub content: Content<'d>,
}

pub(crate) enum Content<'d> {
    Text(String),
    Tab,
    Line,
    Field(Field<'d>),
}

/// A field with the text that the document stores.
pub(crate) struct Field<'d> {
    pub name: &'d str,
    pub stored: String,
    /// Name of the number style.
    pub format: Option<&'d str>,
    /// Which part of a name it shows.
    pub display: Option<&'d str>,
    /// Whether it keeps its text.
    pub is_fixed: bool,
}

/// The pieces of a paragraph in order. Where `collapses` is set, space between
/// words counts once, however it is written.
pub(crate) fn pieces<'d, 'x: 'd>(n: Node<'d, 'x>, collapses: bool) -> Vec<Piece<'d>> {
    let mut out = Vec::new();
    collect(n, None, None, collapses, &mut out);
    if collapses {
        let mut after_space = true;
        for piece in &mut out {
            let Content::Text(text) = &mut piece.content else {
                after_space = false;
                continue;
            };
            // Spaces of their own elements are no-break spaces until here.
            text.retain(|c| {
                let is_space = c == ' ';
                let keeps = !is_space || !after_space;
                after_space = is_space;
                keeps
            });
            *text = text.replace(SPACE, " ");
        }
    }
    out
}

/// Stands for a space that counts, while others are removed.
///
/// No document can have this one.
const SPACE: char = '\u{FFFF}';

fn collect<'d, 'x: 'd>(
    n: Node<'d, 'x>,
    style: Option<&'d str>,
    link: Option<&'d str>,
    collapses: bool,
    out: &mut Vec<Piece<'d>>,
) {
    let mut push = |content| {
        out.push(Piece {
            style,
            link,
            content,
        });
    };
    if n.is_text() {
        let text = n.text().unwrap_or_default();
        push(Content::Text(match collapses {
            true => text.replace(['\n', '\r', '\t'], " "),
            false => text.to_owned(),
        }));
        return;
    }
    let mut inside = None;
    match local(n, "text") {
        "p" | "h" | "ruby" | "ruby-base" | "meta" | "bookmark-ref" => {
            inside = Some((style, link));
        }
        "span" => inside = Some((get(n, "text:style-name").or(style), link)),
        "a" => {
            let own = get(n, "text:style-name").or(style);
            inside = Some((own, get(n, "xlink:href").or(link)));
        }
        "s" => {
            let count = number(n, "text:c").unwrap_or(1).clamp(1, MAX_SPACES);
            let space = if collapses { SPACE } else { ' ' };
            push(Content::Text(std::iter::repeat_n(space, count).collect()));
        }
        "tab" => push(Content::Tab),
        "line-break" => push(Content::Line),
        "" if is(n, "loext:page-name") => push(Content::Field(Field {
            name: "page-name",
            stored: String::new(),
            format: None,
            display: None,
            is_fixed: false,
        })),
        "" => {
            if let name @ ("header" | "footer" | "date-time") = local(n, "presentation") {
                push(Content::Field(Field {
                    name,
                    stored: String::new(),
                    format: None,
                    display: None,
                    is_fixed: false,
                }));
            }
        }
        "bookmark" | "bookmark-start" | "bookmark-end" | "ruby-text" | "note"
        | "soft-page-break" | "script" => {}
        name => {
            let stored = n.descendants().filter(Node::is_text);
            let stored = stored.filter_map(|n| n.text()).collect();
            push(Content::Field(Field {
                name,
                stored,
                format: get(n, "style:data-style-name"),
                display: get(n, "text:display"),
                is_fixed: is_true(get(n, "text:fixed")),
            }));
        }
    }
    if let Some((style, link)) = inside {
        for n in n.children() {
            collect(n, style, link, collapses, out);
        }
    }
}

/// What the fields of a slide show.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct SlideFacts {
    pub name: String,
    pub header: String,
    pub footer: String,
    pub date: String,
    /// Its format, if it is known, when the date is the present one.
    pub date_format: Option<Option<SlideDate>>,
}

/// What fields show.
pub(crate) struct Facts<'a> {
    pub sheet: &'a str,
    pub slide: Option<&'a SlideFacts>,
    pub title: Option<&'a str>,
    pub around: &'a Surroundings<'a>,
}

impl Facts<'_> {
    /// Text of a field, or the reason why it is not known.
    pub fn field(
        &self,
        field: Field,
        styles: &Styles,
        language: Option<&str>,
        diagnostics: &mut Diagnostics,
    ) -> Option<String> {
        let Field { name, stored, .. } = field;
        if let Some(slide) = self.slide {
            return match name {
                "header" => Some(slide.header.clone()),
                "footer" => Some(slide.footer.clone()),
                "page-name" => Some(slide.name.clone()),
                "file-name" => {
                    let known = self.around.file_name.map(|name| match field.display {
                        Some("name") => name.rsplit_once('.').map_or(name, |(name, _)| name),
                        _ => name,
                    });
                    Some(known.map_or(stored, str::to_owned))
                }
                "date-time" | "date" | "time" => {
                    let (format, stored) = match name {
                        "date-time" => (slide.date_format.clone(), slide.date.clone()),
                        _ if field.is_fixed => (None, stored),
                        _ => {
                            let format = field.format.unwrap_or_default();
                            (Some(SlideDate::read(styles, format)), stored)
                        }
                    };
                    let Some(format) = format else {
                        return Some(stored);
                    };
                    let shown = format.zip(self.around.now).map(|(format, now)| {
                        let days = now.days() as f64 + f64::from(now.seconds()) / 86_400.0;
                        format_number(&format.code(language), days, false)
                    });
                    Some(shown.unwrap_or_else(|| {
                        let message = "a date is not the present one, because its format or the \
                                       time is not known";
                        diagnostics.report(DiagnosticKind::Approximated, "odf.date", message);
                        stored
                    }))
                }
                _ => Some(stored),
            };
        }
        let mut missing = |code, what: &str| {
            let message = format!("{what} was left out, because it is not known");
            diagnostics.report(DiagnosticKind::Unsupported, code, message);
            None
        };
        match name {
            "sheet-name" => Some(self.sheet.to_owned()),
            "title" => match self.title.or(self.around.file_name) {
                Some(title) => Some(title.to_owned()),
                None => missing("odf.field-file-name", "the name of the file"),
            },
            "file-name" => match self.around.file_name {
                Some(name) => Some(name.to_owned()),
                None => missing("odf.field-file-name", "the name of the file"),
            },
            "date" => match self.around.now {
                Some(now) => {
                    let (year, month, day) = date(now.days());
                    Some(format!("{month:02}/{day:02}/{year}"))
                }
                None => missing("odf.field-date", "the date or time of printing"),
            },
            "time" => match self.around.now {
                Some(now) => {
                    let seconds = now.seconds();
                    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
                    let half = if hour < 12 { "AM" } else { "PM" };
                    let hour = (hour + 11) % 12 + 1;
                    Some(format!("{hour:02}:{minute:02}:{second:02} {half}"))
                }
                None => missing("odf.field-date", "the date or time of printing"),
            },
            _ => Some(stored),
        }
    }
}

/// Reads a paragraph outside of cells. Its text looks like `base` where its
/// styles say nothing else.
pub(crate) fn paragraph<'d, 'x: 'd>(
    n: Node<'d, 'x>,
    styles: &Styles<'d, 'x>,
    base: &RunProps,
    facts: &Facts,
    diagnostics: &mut Diagnostics,
) -> Paragraph {
    let own = styles.chain("paragraph", get(n, "text:style-name"));
    let own = own.without_default();
    let mut mark = base.clone();
    mark.overlay(&styles.run_props(&own));
    let mut out = Paragraph {
        mark: mark.clone().into(),
        ..Default::default()
    };
    out.props.alignment = own
        .get("style:paragraph-properties", "fo:text-align")
        .and_then(alignment);
    out.runs = runs(n, styles, &mark, facts, diagnostics);
    out
}

/// Reads the text of a paragraph whose formatting is `mark`.
pub(crate) fn runs<'d, 'x: 'd>(
    n: Node<'d, 'x>,
    styles: &Styles<'d, 'x>,
    mark: &RunProps,
    facts: &Facts,
    diagnostics: &mut Diagnostics,
) -> Vec<Run> {
    let usual = TextLook {
        own: mark.clone(),
        size: mark.size.unwrap_or_default(),
    };
    let mut out = Vec::new();
    for piece in pieces(n, true) {
        let props = usual.with(styles, piece.style).own;
        let content = match piece.content {
            Content::Text(text) if text.is_empty() => continue,
            Content::Text(text) => Inline::Text(text),
            Content::Tab => Inline::Tab,
            Content::Line => Inline::Break(BreakKind::Line),
            Content::Field(field) => match field.name {
                "page-number" => Inline::Field(FieldKind::Page(None)),
                "page-count" => Inline::Field(FieldKind::PageCount(NumberFormat::Decimal)),
                _ => match facts.field(field, styles, props.language.as_deref(), diagnostics) {
                    Some(text) if text.is_empty() => continue,
                    Some(text) => Inline::Text(text),
                    None => continue,
                },
            },
        };
        out.push(Run {
            props: props.into(),
            link: piece.link.map(|address| Arc::new(target(address))),
            content: vec![content],
            ..Default::default()
        });
    }
    out
}

/// Where an address leads. Those of slides start with a number sign.
pub(crate) fn target(address: &str) -> LinkTarget {
    match address.strip_prefix('#') {
        Some(name) => LinkTarget::Bookmark(name.to_owned()),
        None => LinkTarget::Uri(address.to_owned()),
    }
}

pub(crate) fn alignment(value: &str) -> Option<Alignment> {
    Some(match value {
        "start" | "left" => Alignment::Start,
        "center" => Alignment::Center,
        "end" | "right" => Alignment::End,
        "justify" => Alignment::Justify,
        _ => return None,
    })
}

/// The paragraphs among the children of an element, also those in lists.
pub(crate) fn paragraphs<'d, 'x: 'd>(n: Node<'d, 'x>) -> Vec<Node<'d, 'x>> {
    let mut out = Vec::new();
    for n in n.children() {
        if is(n, "text:p") || is(n, "text:h") {
            out.push(n);
        } else if matches!(
            local(n, "text"),
            "list" | "list-item" | "list-header" | "section"
        ) {
            out.extend(paragraphs(n));
        }
    }
    out
}
