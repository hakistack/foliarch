//! Draws vector drawings that have units of their own.

use foliarch_core::drawing::{Canvas, CanvasItem, Label, LabelAlign};
use foliarch_core::word::{RunProps, TabStops};
use foliarch_core::{Result, Twips};

use crate::display::{Area, Group, Item, Outline};
use crate::flow::Flow;
use crate::halo::add_halos;
use crate::lines::{LineFormat, break_lines};
use crate::shape::{AtomKind, FieldValues, Shaper, TextFlow};

/// An area in which the fractions of a path are coordinates.
pub(crate) const UNIT: Area = Area {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

/// Font size that labels are shaped at before they are scaled.
const LABEL_SIZE: i32 = 2000;

/// One line of text whose left end and baseline are at the origin.
pub(crate) struct TextLine {
    pub items: Vec<Item>,
    pub width: f32,
    /// Width of the blanks at the end, which is not part of `width`.
    pub blank: f32,
    /// Height above the baseline.
    pub ascent: f32,
    /// Total height.
    pub height: f32,
}

impl Flow<'_, '_> {
    /// Shapes text without breaking it into lines.
    pub(crate) fn text_line(&mut self, text: &str, props: &RunProps) -> Result<TextLine> {
        let mut shaper = Shaper::new(&mut self.fonts, &mut self.diagnostics, false, true);
        let mark = shaper.line_height(props)?;
        let content = [foliarch_core::word::Inline::Text(text.to_owned())];
        shaper.push(&content, props, None, FieldValues::default())?;
        let tabs = TabStops::default();
        let shaped = shaper.finish(&TextFlow {
            rtl: false,
            tabs: &tabs,
            break_words: false,
            hyphenation: None,
            upright: false,
            cells: None,
            hanging: false,
            spaced: [true; 2],
        })?;
        let lines = break_lines(&shaped, &LineFormat::single(&tabs, mark), &[]);
        let atoms = shaped.atoms.iter().rev();
        let blanks = atoms.take_while(|atom| matches!(atom.kind, AtomKind::Space(_)));
        let blank = blanks.map(|atom| atom.width).sum();
        let mut items = Vec::new();
        let mut width = 0.0;
        for line in lines {
            width = line.extent;
            items.extend(line.items);
        }
        for item in &mut items {
            item.translate(0.0, -mark.0 as f32);
        }
        Ok(TextLine {
            items,
            width,
            blank,
            ascent: mark.0 as f32,
            height: mark.1 as f32,
        })
    }

    /// Stretches a drawing over an area.
    pub(crate) fn canvas(&mut self, canvas: &Canvas, area: Area) -> Result<Option<Item>> {
        let [width, height] = canvas.size;
        if width <= 0.0 || height <= 0.0 {
            return Ok(None);
        }
        let (x, y) = (area.width / width, area.height / height);
        Ok(Some(Item::Group(Group {
            transform: [x, 0.0, 0.0, y, area.x, area.y],
            clip: None,
            opacity: 1.0,
            items: self.canvas_items(&canvas.items)?,
        })))
    }

    fn canvas_items(&mut self, items: &[CanvasItem]) -> Result<Vec<Item>> {
        let mut out = Vec::new();
        for item in items {
            out.push(match item {
                CanvasItem::Path { path, fill, stroke } => Item::Path(
                    UNIT,
                    Box::new(Outline {
                        path: path.as_slice().into(),
                        fill: fill.clone(),
                        stroke: *stroke,
                    }),
                ),
                CanvasItem::Picture([x, y, width, height], picture) => {
                    let area = Area {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                    };
                    Item::Image(area, picture.clone())
                }
                CanvasItem::Group {
                    transform,
                    clip,
                    items,
                } => Item::Group(Group {
                    transform: *transform,
                    clip: clip.as_ref().map(|path| (UNIT, path.as_slice().into())),
                    opacity: 1.0,
                    items: self.canvas_items(items)?,
                }),
                CanvasItem::Halos { halos, items } => {
                    let mut items = self.canvas_items(items)?;
                    let count = items.len();
                    let budget = &mut self.halo_pixels;
                    add_halos(&mut items, None, halos, true, &self.fonts, budget);
                    items.truncate(items.len() - count);
                    out.extend(items);
                    continue;
                }
                CanvasItem::Label(label) => self.label(label)?,
            });
        }
        Ok(out)
    }

    fn label(&mut self, label: &Label) -> Result<Item> {
        let line = self.text_line(&label.text, &label_props(&label.props))?;
        let height = label.size / LABEL_SIZE as f32;
        let width = match label.width {
            Some(width) if line.width > 0.0 => width / line.width,
            _ => height,
        };
        let before = match label.align {
            LabelAlign::Start => 0.0,
            LabelAlign::Center => 0.5,
            LabelAlign::End => 1.0,
        };
        let [x, y] = label.position;
        let x = x - before * line.width * width;
        Ok(Item::Group(Group {
            transform: [width, 0.0, 0.0, height, x, y],
            clip: None,
            opacity: 1.0,
            items: line.items,
        }))
    }
}

fn label_props(props: &RunProps) -> RunProps {
    RunProps {
        size: Some(Twips(LABEL_SIZE)),
        size_complex: Some(Twips(LABEL_SIZE)),
        ..props.clone()
    }
}
