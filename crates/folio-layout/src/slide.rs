//! Lays out the pages of a presentation.

use std::collections::HashMap;
use std::time::Instant;

use folio_core::drawing::{Drawing, DrawingContent, Fill, Shape, ShapeOutline};
use folio_core::slide::{Presentation, SlideObject};
use folio_core::word::{NumberFormat, RunProps, WordDocument};
use folio_core::{Diagnostics, Error, Limits, Result, Twips};

use crate::display::{Area, Destination, Heading, Item, Layout, Page};
use crate::drawing_table::RECTANGLE;
use crate::flow::{Column, Flow};
use crate::fonts::{FontLibrary, FontSet};
use crate::halo::PIXEL_BUDGET;
use crate::numbering::Counters;
use crate::shape::FieldValues;

/// Lays out the visible slides of a presentation, one on each page.
///
/// The diagnostics describe content that is drawn differently from the
/// source, such as text in a substituted font.
pub fn layout_presentation<'l>(
    presentation: &Presentation,
    library: &'l FontLibrary,
    limits: &Limits,
) -> Result<(Layout<'l>, Diagnostics)> {
    let started = Instant::now();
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
    let mut flow = Flow {
        doc: &doc,
        fonts: FontSet::new(library, presentation.fonts.clone()),
        diagnostics: Diagnostics::default(),
        counters: Counters::default(),
        shows_page_count: false,
        notes_before: HashMap::new(),
        endnotes: Vec::new(),
        halo_pixels: PIXEL_BUDGET,
        text_spills: true,
    };
    let [width, height] = presentation.size;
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
        let fields = FieldValues {
            // Hidden slides count, too.
            page: presentation.first_number.saturating_add(*index as u32),
            page_format: NumberFormat::Decimal,
            page_count: presentation.slides.len() as u32,
        };
        let layout = slide.layout.and_then(|i| presentation.layouts.get(i));
        let mut items = Vec::new();
        let background = slide.background.as_ref();
        if let Some(fill) = background.or_else(|| layout?.background.as_ref()) {
            items.extend(flow.background(fill, [width, height], fields)?);
        }
        let shared = layout.filter(|_| slide.shows_layout);
        let shared = shared.map_or(&[][..], |layout| &layout.objects);
        for object in shared.iter().chain(&slide.objects) {
            items.extend(flow.slide_object(object, fields)?);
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
        pages.push(Page {
            width,
            height,
            items,
        });
    }
    // A document needs a page.
    if pages.is_empty() {
        pages.push(Page {
            width,
            height,
            items: Vec::new(),
        });
    }
    let layout = Layout {
        pages,
        fonts: flow.fonts,
        headings,
        bookmarks,
    };
    Ok((layout, flow.diagnostics))
}

impl Flow<'_, '_> {
    fn background(
        &mut self,
        fill: &Fill,
        [width, height]: [Twips; 2],
        fields: FieldValues,
    ) -> Result<Vec<Item>> {
        let shape = Shape {
            outlines: vec![ShapeOutline {
                path: RECTANGLE.to_vec(),
                fill: Some(fill.clone()),
                stroke: None,
                ends: [None; 2],
            }],
            ..Default::default()
        };
        let drawing = Drawing::new(DrawingContent::Shape(shape), width, height);
        let column = Column::new(width.0, fields);
        Ok(self.draw_box(&drawing, &column)?.items)
    }

    fn slide_object(&mut self, object: &SlideObject, fields: FieldValues) -> Result<Vec<Item>> {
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
            items.push(Item::Link(area, link.clone()));
        }
        Ok(items)
    }
}
