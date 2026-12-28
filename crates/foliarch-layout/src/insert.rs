//! Slides and sheets that another document shows.
//!
//! They are laid out before the document, each with the settings of its own kind but with the
//! fonts of the document. The layout of the document then only gives them their places.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use foliarch_core::slide::Presentation;
use foliarch_core::word::{FontInfo, Rgb, WordDocument};
use foliarch_core::{Diagnostics, Error, Limits, Result, Twips};

use crate::display::{Area, Group, Item, untag};
use crate::flow::Flow;
use crate::fonts::{FontLibrary, FontSet, OwnFonts};
use crate::reading::{Counts, Reader, slides_language};
use crate::sheet::clipped;
use crate::slide;
use crate::structure::{Element, Part, Role};

pub use crate::sheet::{SheetPart, SheetRow, SheetView};

/// Something that was laid out, with its width and height.
pub(crate) struct Insert {
    pub size: [f32; 2],
    pub items: Vec<Item>,
}

impl Insert {
    /// Stretches it to an area. Unless it is read there, it is decoration.
    pub fn draw(&self, area: Area, is_read: bool) -> Item {
        let mut items = self.items.clone();
        if !is_read {
            untag(&mut items);
        }
        let [width, height] = self.size.map(|side| side.max(1.0));
        let scale = [area.width / width, area.height / height];
        Item::Group(Group {
            transform: [scale[0], 0.0, 0.0, scale[1], area.x, area.y],
            clip: None,
            opacity: 1.0,
            items,
        })
    }
}

/// Slides and parts of sheets that a document shows, by their numbers in
/// [`DrawingContent::Insert`].
///
/// None can be added after an error.
///
/// [`DrawingContent::Insert`]: foliarch_core::drawing::DrawingContent::Insert
pub struct Inserts<'l> {
    /// Those of all inserts, which the document goes on with.
    pub(crate) fonts: FontSet<'l>,
    pub(crate) all: Vec<Insert>,
    /// What they mean, with the first of those that belong together. The others have nothing.
    parts: HashMap<usize, Vec<Part>>,
    pub(crate) counts: Counts,
    /// Whether somebody needs to know what they mean.
    pub(crate) is_read: bool,
    /// Language of the document that shows them.
    pub(crate) language: Option<String>,
    /// The files so far, and what was found for the fonts that they name.
    sources: HashMap<*const (), (Arc<Source>, OwnFonts)>,
    pub(crate) limits: Limits,
    pub(crate) started: Instant,
    /// What looks different from the files.
    pub diagnostics: Diagnostics,
}

impl std::fmt::Debug for Inserts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inserts")
            .field("fonts", &self.fonts)
            .field("all", &self.all.len())
            .field("diagnostics", &self.diagnostics)
            .finish_non_exhaustive()
    }
}

type Source = dyn Any + Send + Sync;

impl<'l> Inserts<'l> {
    /// For a document in a language. `is_read` tells whether [`read_structure`] will ask for
    /// their meaning.
    ///
    /// [`read_structure`]: crate::read_structure
    pub fn new(
        library: &'l FontLibrary,
        limits: &Limits,
        language: Option<String>,
        is_read: bool,
    ) -> Self {
        Self {
            fonts: FontSet::new(library, HashMap::new()),
            all: Vec::new(),
            parts: HashMap::new(),
            counts: Counts::default(),
            is_read,
            language,
            sources: HashMap::new(),
            limits: limits.clone(),
            started: Instant::now(),
            diagnostics: Diagnostics::default(),
        }
    }

    /// Adds a slide by its position in the presentation, even if it is hidden. Returns its
    /// number, and its width and height.
    ///
    /// # Errors
    ///
    /// Fails if the presentation has no such slide, or it cannot be laid out.
    pub fn slide(
        &mut self,
        presentation: &Arc<Presentation>,
        index: usize,
    ) -> Result<(usize, [Twips; 2])> {
        let Some(own) = presentation.slides.get(index) else {
            return Err(Error::invalid(
                "presentation",
                format!("there is no slide {}", index + 1),
            ));
        };
        let size = own.size.unwrap_or(presentation.size);
        let language = presentation.metadata.language.clone();
        let language = language.or_else(|| slides_language(std::slice::from_ref(own)));
        let mut doc = slide::settings(presentation);
        doc.metadata.language = language.clone().or_else(|| self.language.clone());
        let fonts = self.start(presentation.clone(), &presentation.fonts);
        let mut flow = Flow::for_objects(&doc, fonts, self.time());
        let mut reader = self.reader(&doc);
        // The headings are those of the document.
        let (mut items, parts) =
            slide::draw(&mut flow, presentation, index, reader.as_mut(), false)?;
        let [width, height] = size.map(|side| side.0 as f32);
        let area = Area {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        // Its paper, which can lie on something with a colour here.
        items.insert(0, Item::Rect(area, Rgb(255, 255, 255)));
        let insert = Insert {
            size: [width, height],
            items: vec![clipped(items, area)],
        };
        let number = self.add(insert);
        self.mean(number, language, parts);
        let source = Arc::as_ptr(presentation).cast();
        self.end(source, flow, reader);
        Ok((number, size))
    }

    pub(crate) fn add(&mut self, insert: Insert) -> usize {
        self.all.push(insert);
        self.all.len() - 1
    }

    /// Says what an insert and those after it mean.
    pub(crate) fn mean(&mut self, insert: usize, language: Option<String>, parts: Vec<Part>) {
        if parts.is_empty() {
            return;
        }
        let part = Part::Element(Element {
            role: Role::Section,
            language: language.filter(|own| self.language.as_ref() != Some(own)),
            parts,
        });
        self.parts.insert(insert, vec![part]);
        let others = insert + 1..self.all.len();
        self.parts.extend(others.map(|own| (own, Vec::new())));
    }

    pub(crate) fn parts(&self) -> HashMap<usize, Vec<Part>> {
        self.parts.clone()
    }

    pub(crate) fn reader<'d>(&self, doc: &'d WordDocument) -> Option<Reader<'d>> {
        self.is_read.then(|| Reader::new(doc).after(self.counts))
    }

    /// The fonts for content of a file, until [`Self::end`].
    pub(crate) fn start(
        &mut self,
        source: Arc<Source>,
        declared: &HashMap<String, FontInfo>,
    ) -> FontSet<'l> {
        let library = self.fonts.library();
        let mut fonts = std::mem::replace(&mut self.fonts, FontSet::new(library, HashMap::new()));
        let known = self.sources.entry(Arc::as_ptr(&source).cast());
        let (_, own) = known.or_insert_with(|| (source, OwnFonts::new(declared.clone())));
        fonts.exchange(std::mem::take(own));
        fonts
    }

    /// Takes back the fonts, and what was found while laying out content of a file.
    pub(crate) fn end(&mut self, source: *const (), flow: Flow<'_, 'l>, reader: Option<Reader>) {
        self.fonts = flow.fonts;
        let own = self.fonts.exchange(OwnFonts::default());
        if let Some((_, known)) = self.sources.get_mut(&source) {
            *known = own;
        }
        self.diagnostics.extend(flow.diagnostics);
        if let Some(reader) = reader {
            self.counts = reader.counts();
            self.diagnostics.extend(reader.diagnostics);
        }
    }

    pub(crate) fn time(&self) -> Option<(Instant, Duration)> {
        self.limits.max_duration.map(|max| (self.started, max))
    }

    pub(crate) fn check_time(&self) -> Result<()> {
        match self.limits.max_duration {
            Some(max) if self.started.elapsed() > max => Err(Error::LimitExceeded {
                limit: "max_duration (milliseconds)",
                max: max.as_millis() as u64,
            }),
            _ => Ok(()),
        }
    }
}
