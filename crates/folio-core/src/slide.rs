//! Presentations: slides with objects at fixed places.

use std::collections::HashMap;
use std::sync::Arc;

use crate::Twips;
use crate::drawing::{Drawing, Fill};
use crate::word::{FontInfo, LinkTarget, Metadata};

/// A presentation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presentation {
    /// Width and height of every slide.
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
    pub background: Option<Fill>,
    /// Objects, the lowest first.
    pub objects: Vec<SlideObject>,
}

/// Background and objects that slides have in common.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SlideLayout {
    /// Name.
    pub name: String,
    /// Background.
    pub background: Option<Fill>,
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
}
