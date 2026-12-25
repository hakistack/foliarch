//! Reader for paragraphs.

use std::sync::Arc;

use oficrab_core::calendar::date;
use oficrab_core::sheet::Surroundings;
use oficrab_core::word::{
    Alignment, BreakKind, FieldKind, Inline, LinkTarget, NumberFormat, Paragraph, Run, RunProps,
};
use oficrab_core::{DiagnosticKind, Diagnostics};
use roxmltree::Node;

use crate::style::Styles;
use crate::xml::{get, is, local, number};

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
    /// A field by its name, with the text that the document stores.
    Field(&'d str, String),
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
const SPACE: char = '\u{E000}';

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
        "" | "bookmark" | "bookmark-start" | "bookmark-end" | "ruby-text" | "note"
        | "soft-page-break" => {}
        name => {
            let stored = n.descendants().filter(Node::is_text);
            let stored = stored.filter_map(|n| n.text()).collect();
            push(Content::Field(name, stored));
        }
    }
    if let Some((style, link)) = inside {
        for n in n.children() {
            collect(n, style, link, collapses, out);
        }
    }
}

/// What fields show.
pub(crate) struct Facts<'a> {
    pub sheet: &'a str,
    pub title: Option<&'a str>,
    pub around: &'a Surroundings<'a>,
}

impl Facts<'_> {
    /// Text of a field, or the reason why it is not known.
    pub fn field(
        &self,
        name: &str,
        stored: String,
        diagnostics: &mut Diagnostics,
    ) -> Option<String> {
        let mut missing = |code, what: &str| {
            let message = format!("{what} was left out, because it is not known");
            diagnostics.report(DiagnosticKind::Unsupported, code, message);
            None
        };
        match name {
            "sheet-name" => Some(self.sheet.to_owned()),
            "title" => match self.title.or(self.around.file_name) {
                Some(title) => Some(title.to_owned()),
                None => missing("ods.field-file-name", "the name of the file"),
            },
            "file-name" => match self.around.file_name {
                Some(name) => Some(name.to_owned()),
                None => missing("ods.field-file-name", "the name of the file"),
            },
            "date" => match self.around.now {
                Some(now) => {
                    let (year, month, day) = date(now.days());
                    Some(format!("{month:02}/{day:02}/{year}"))
                }
                None => missing("ods.field-date", "the date or time of printing"),
            },
            "time" => match self.around.now {
                Some(now) => {
                    let seconds = now.seconds();
                    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
                    let half = if hour < 12 { "AM" } else { "PM" };
                    let hour = (hour + 11) % 12 + 1;
                    Some(format!("{hour:02}:{minute:02}:{second:02} {half}"))
                }
                None => missing("ods.field-date", "the date or time of printing"),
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
        mark: mark.clone(),
        ..Default::default()
    };
    out.props.alignment = own
        .get("style:paragraph-properties", "fo:text-align")
        .and_then(alignment);
    for piece in pieces(n, true) {
        let mut props = mark.clone();
        if let Some(name) = piece.style {
            let style = styles.chain("text", Some(name)).without_default();
            props.overlay(&styles.run_props(&style));
        }
        let content = match piece.content {
            Content::Text(text) if text.is_empty() => continue,
            Content::Text(text) => Inline::Text(text),
            Content::Tab => Inline::Tab,
            Content::Line => Inline::Break(BreakKind::Line),
            Content::Field("page-number", _) => Inline::Field(FieldKind::Page(None)),
            Content::Field("page-count", _) => {
                Inline::Field(FieldKind::PageCount(NumberFormat::Decimal))
            }
            Content::Field(name, stored) => match facts.field(name, stored, diagnostics) {
                Some(text) => Inline::Text(text),
                None => continue,
            },
        };
        out.runs.push(Run {
            props,
            link: piece
                .link
                .map(|uri| Arc::new(LinkTarget::Uri(uri.to_owned()))),
            content: vec![content],
            ..Default::default()
        });
    }
    out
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
