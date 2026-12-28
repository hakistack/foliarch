//! Lays out the pages of a presentation.

use std::collections::HashMap;
use std::time::Instant;

use foliarch_core::drawing::{Drawing, DrawingContent};
use foliarch_core::slide::{Presentation, Purpose, SlideObject};
use foliarch_core::word::{NumberFormat, RunProps, WordDocument};
use foliarch_core::{Diagnostics, Error, Limits, Result, Twips};

use crate::display::{Area, Destination, Heading, Item, Layout, Page};
use crate::flow::{Column, Flow};
use crate::fonts::{FontLibrary, FontSet};
use crate::reading::{NamedLink, Reader, element, heading};
use crate::shape::FieldValues;
use crate::structure::{Part, Role, Structure};

/// Lays out the visible slides of a presentation, one on each page.
///
/// The diagnostics describe content that is drawn differently from the
/// source, such as text in a substituted font. With `is_read`, the layout says what the
/// content means; what slides have in common is decoration.
///
/// # Errors
///
/// Fails if the document exceeds one of the limits or no font can be used.
pub fn layout_presentation<'l>(
    presentation: &Presentation,
    library: &'l FontLibrary,
    limits: &Limits,
    is_read: bool,
) -> Result<(Layout<'l>, Diagnostics)> {
    let started = Instant::now();
    let doc = settings(presentation);
    let mut reader = is_read.then(|| Reader::new(&doc));
    let mut structure = Structure::default();
    let fonts = FontSet::new(library, presentation.fonts.clone());
    let mut flow = Flow::for_objects(&doc, fonts, limits.max_duration.map(|max| (started, max)));
    let visible = presentation.slides.iter().enumerate();
    let visible: Vec<_> = visible.filter(|(_, slide)| !slide.hidden).collect();
    if visible.len() > limits.max_pages {
        return Err(Error::LimitExceeded {
            limit: "max_pages",
            max: limits.max_pages as u64,
        });
    }
    let mut pages = Vec::new();
    let mut headings = Vec::new();
    let mut bookmarks = HashMap::new();
    for (index, slide) in &visible {
        if let Some(max) = limits.max_duration
            && started.elapsed() > max
        {
            return Err(Error::LimitExceeded {
                limit: "max_duration (milliseconds)",
                max: max.as_millis() as u64,
            });
        }
        let (items, parts) = draw(&mut flow, presentation, *index, reader.as_mut(), true)?;
        if reader.is_some() {
            structure.parts.push(element(Role::Section, parts));
        }
        let target = Destination {
            page: pages.len(),
            y: 0.0,
        };
        bookmarks.insert(slide.name.clone(), target);
        if let Some(title) = &slide.title {
            headings.push(Heading {
                level: 0,
                text: title.clone(),
                target,
            });
        }
        let [width, height] = slide.size.unwrap_or(presentation.size);
        pages.push(Page {
            number: pages.len() as u32 + 1,
            width,
            height,
            items,
        });
    }
    // A document needs a page.
    if pages.is_empty() {
        let [width, height] = presentation.size;
        pages.push(Page {
            number: pages.len() as u32 + 1,
            width,
            height,
            items: Vec::new(),
        });
    }
    let structure = reader.map(|reader| {
        flow.diagnostics.extend(reader.diagnostics);
        structure.into()
    });
    let layout = Layout {
        pages,
        fonts: flow.fonts,
        headings,
        bookmarks,
        structure,
    };
    Ok((layout, flow.diagnostics))
}

/// A document whose text is laid out like that on slides.
pub(crate) fn settings(presentation: &Presentation) -> WordDocument {
    let mut doc = WordDocument::default();
    doc.settings.no_leading = true;
    doc.settings.word_lines = false;
    doc.settings.fixed_lines = true;
    // Spaces between words do not shrink.
    doc.settings.compatibility_mode = 14;
    doc.settings.default_tab = Twips(1440);
    // The space below a paragraph and that above the next one add up.
    doc.settings.add_paragraph_spacing = true;
    doc.styles.default_run = RunProps {
        size: Some(Twips(360)),
        size_complex: Some(Twips(360)),
        ..Default::default()
    };
    doc.metadata.language = presentation.metadata.language.clone();
    doc
}

/// Draws a slide, and tells what is on it if there is a reader. With `has_heading` its title
/// is one.
pub(crate) fn draw(
    flow: &mut Flow,
    presentation: &Presentation,
    index: usize,
    mut reader: Option<&mut Reader>,
    has_heading: bool,
) -> Result<(Vec<Item>, Vec<Part>)> {
    let slide = &presentation.slides[index];
    let fields = FieldValues {
        // Hidden slides count, too.
        page: presentation.first_number.saturating_add(index as u32),
        page_format: NumberFormat::Decimal,
        page_count: presentation.slides.len() as u32,
    };
    let layout = slide.layout.and_then(|i| presentation.layouts.get(i));
    let [width, height] = slide.size.unwrap_or(presentation.size);
    let mut items = Vec::new();
    let background = slide.background.as_ref();
    if let Some(content) = background.or_else(|| layout?.background.as_ref()) {
        items.extend(flow.background(content, [width, height], fields)?);
    }
    let shared = layout.filter(|_| slide.shows_layout);
    let shared = shared.map_or(&[][..], |layout| &layout.objects);
    for object in shared {
        items.extend(flow.slide_object(object, None, fields)?);
    }
    let mut parts = Vec::new();
    let mut title = slide.title.as_ref();
    for object in &slide.objects {
        let reader = reader
            .as_mut()
            .filter(|_| object.purpose != Purpose::Margin);
        let Some(reader) = reader else {
            items.extend(flow.slide_object(object, None, fields)?);
            continue;
        };
        let mut object = object.clone();
        let mut own = reader.object(&mut object.drawing);
        let title = title.take_if(|_| object.purpose == Purpose::Title && !own.is_empty());
        if let Some(title) = title.filter(|_| has_heading) {
            own = heading(title, own);
        }
        let link = object.link.as_ref();
        let link = link.map(|link| reader.link(&mut own, &object.drawing, link));
        items.extend(flow.slide_object(&object, link, fields)?);
        // The title tells what the others are about.
        let place = if title.is_some() { 0 } else { parts.len() };
        parts.splice(place..place, own);
    }
    Ok((items, parts))
}

impl Flow<'_, '_> {
    fn background(
        &mut self,
        content: &DrawingContent,
        [width, height]: [Twips; 2],
        fields: FieldValues,
    ) -> Result<Vec<Item>> {
        let drawing = Drawing::new(content.clone(), width, height);
        let column = Column::new(width.0, fields);
        Ok(self.draw_box(&drawing, &column)?.items)
    }

    fn slide_object(
        &mut self,
        object: &SlideObject,
        name: Option<NamedLink>,
        fields: FieldValues,
    ) -> Result<Vec<Item>> {
        let drawing = &object.drawing;
        let column = Column::new(drawing.width.0, fields);
        let drawn = self.draw_box(drawing, &column)?;
        let (x, y) = (object.x.0 as f32, object.y.0 as f32);
        let mut items = drawn.items;
        for item in &mut items {
            item.translate(x, y);
        }
        if let Some(link) = &object.link {
            let area = Area {
                x,
                y,
                width: drawn.width as f32,
                height: drawn.height as f32,
            };
            let link = Item::Link(area, link.clone());
            items.push(match name {
                Some(name) => name.around(link),
                None => link,
            });
        }
        Ok(items)
    }
}
