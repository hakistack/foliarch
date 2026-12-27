//! Presentations: slides with objects at fixed places.

use std::collections::HashMap;
use std::sync::Arc;

use crate::Twips;
use crate::drawing::{Drawing, DrawingContent};
use crate::word::{
    Alignment, EdgeTab, FontInfo, Inline, LinkTarget, Metadata, NumberFormat, Run, RunProps,
    TabAlign, TabStop, TabStops, VerticalAlign,
};

/// A presentation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presentation {
    /// Width and height of the slides.
    pub size: [Twips; 2],
    /// Slides in order.
    pub slides: Vec<Slide>,
    /// What slides have in common, including the content of their masters.
    pub layouts: Vec<SlideLayout>,
    /// Number of the first slide.
    pub first_number: u32,
    /// Descriptions of fonts by name.
    pub fonts: HashMap<String, FontInfo>,
    /// Title, author and so on.
    pub metadata: Metadata,
}

/// One slide.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slide {
    /// Name that links to the slide use.
    pub name: String,
    /// Text of the title.
    pub title: Option<String>,
    /// Whether the slide is left out of the show, and so is not printed.
    pub hidden: bool,
    /// Index in [`Presentation::layouts`].
    pub layout: Option<usize>,
    /// Whether the objects of the layout are drawn below those of the slide.
    pub shows_layout: bool,
    /// Background, instead of that of the layout.
    pub background: Option<DrawingContent>,
    /// Objects, the lowest first.
    pub objects: Vec<SlideObject>,
    /// Width and height, if they are not those of the presentation. Pages of a
    /// drawing can have different sizes.
    pub size: Option<[Twips; 2]>,
}

/// Background and objects that slides have in common.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlideLayout {
    /// Name.
    pub name: String,
    /// Background.
    pub background: Option<DrawingContent>,
    /// Objects, the lowest first. Those of the master come before those of the
    /// layout.
    pub objects: Vec<SlideObject>,
}

/// An object on a slide.
#[derive(Clone, Debug, PartialEq)]
pub struct SlideObject {
    /// Left edge.
    pub x: Twips,
    /// Top edge.
    pub y: Twips,
    /// The object, whose placement has no meaning.
    pub drawing: Drawing,
    /// Where a click on the object leads.
    pub link: Option<Arc<LinkTarget>>,
    /// What it is for.
    pub purpose: Purpose,
}

/// What an object on a slide is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    /// Content.
    #[default]
    Content,
    /// The title of the slide.
    Title,
    /// Date, number, header or footer, which most slides repeat.
    Margin,
}

/// Numbers of the last item on each level, with the kind and start of its list.
#[derive(Debug, Default)]
pub struct Numbers([Option<(String, u32, u32)>; 9]);

impl Numbers {
    /// The label of the next item.
    ///
    /// # Panics
    ///
    /// Panics if there are not as many levels.
    pub fn next(&mut self, level: usize, kind: &str, start: i32) -> String {
        let start = start.clamp(1, 32_767) as u32;
        let number = match &self.0[level] {
            Some((old, first, number)) if old == kind && *first == start => number + 1,
            _ => start,
        };
        self.0[level] = Some((kind.to_owned(), start, number));
        numbered(kind, number)
    }

    /// Ends the lists that a paragraph on this level interrupts.
    pub fn end(&mut self, from: usize) {
        self.0[from.min(9)..].fill(None);
    }
}

/// A number as `ST_TextAutonumberScheme` names it.
fn numbered(kind: &str, number: u32) -> String {
    let (name, before, after) = if let Some(name) = kind.strip_suffix("ParenBoth") {
        (name, "(", ")")
    } else if let Some(name) = kind.strip_suffix("ParenR") {
        (name, "", ")")
    } else if let Some(name) = kind.strip_suffix("Period") {
        (name, "", ".")
    } else if let Some(name) = kind.strip_suffix("Minus") {
        (name, "", "-")
    } else {
        (kind.strip_suffix("Plain").unwrap_or(kind), "", "")
    };
    let format = match name {
        "alphaLc" => NumberFormat::LowerLetter,
        "alphaUc" => NumberFormat::UpperLetter,
        "romanLc" => NumberFormat::LowerRoman,
        "romanUc" => NumberFormat::UpperRoman,
        "arabicDb" => NumberFormat::DecimalFullWidth,
        "circleNumDb" | "circleNumWdWhite" | "circleNumWdBlack" => NumberFormat::DecimalInCircle,
        "ea1Chs" | "ea1Cht" => NumberFormat::ChineseCounting,
        "ea1JpnChsDb" | "ea1JpnKor" => NumberFormat::JapaneseCounting,
        "thaiAlpha" => NumberFormat::ThaiLetter,
        "thaiNum" => NumberFormat::ThaiDigit,
        "hindiAlpha" => NumberFormat::HindiVowel,
        "hindiAlpha1" => NumberFormat::HindiConsonant,
        "hindiNum" => NumberFormat::HindiDigit,
        "hebrew2" => NumberFormat::HebrewLetter,
        "arabic1" => NumberFormat::ArabicLetter,
        "arabic2" => NumberFormat::ArabicAbjad,
        _ => NumberFormat::Decimal,
    };
    format!("{before}{}{after}", format.format(number))
}

/// Formatting of a bullet or number in front of text that has `first`.
pub fn label_props(first: &RunProps) -> RunProps {
    RunProps {
        underline: Some(None),
        strike: Some(false),
        double_strike: Some(false),
        caps: Some(false),
        small_caps: Some(false),
        vertical_align: Some(VerticalAlign::Baseline),
        background: None,
        spacing: None,
        ..first.clone()
    }
}

/// Puts what divides a bullet or number from the text of its paragraph after
/// it. `start` is where the lines start and `first` how much further to the
/// right the first one does. Outside of slides, a hanging label can be longer
/// than its room.
pub fn hang(label: &mut Run, start: Twips, first: &mut Twips, tabs: &mut TabStops, on_slide: bool) {
    *first = (*first).max(-start);
    if *first < Twips::ZERO && on_slide {
        label.content.push(Inline::EdgeTab(EdgeTab {
            align: Alignment::Start,
            indented: true,
            gap: None,
            leader: None,
        }));
    } else if *first != Twips::ZERO {
        // Text that starts further to the right leaves its bullet behind.
        let text = start + (*first).max(Twips::ZERO);
        *first = (*first).min(Twips::ZERO);
        tabs.set(TabStop {
            position: text,
            align: TabAlign::Start,
            leader: None,
        });
        label.content.push(Inline::Tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_the_form_that_their_scheme_names() {
        let labels = [
            ("alphaLcParenBoth", 2, "(b)"),
            ("romanUcPeriod", 4, "IV."),
            ("arabicPlain", 7, "7"),
            ("alphaUcParenR", 27, "AA)"),
        ];
        for (kind, number, label) in labels {
            assert_eq!(numbered(kind, number), label);
        }
    }

    #[test]
    fn lists_go_on_below_deeper_levels_and_stop_at_others() {
        let mut numbers = Numbers::default();
        let mut next = |level: usize, kind: usize| {
            numbers.end(level + 1);
            let (kind, start) = [("arabicPeriod", 1), ("alphaLcPeriod", 3)][kind];
            numbers.next(level, kind, start)
        };
        assert_eq!(next(0, 0), "1.");
        assert_eq!(next(1, 1), "c.");
        assert_eq!(next(1, 1), "d.");
        assert_eq!(next(0, 0), "2.");
        assert_eq!(next(1, 1), "c.");
        assert_eq!(next(0, 1), "c.");
    }
}
