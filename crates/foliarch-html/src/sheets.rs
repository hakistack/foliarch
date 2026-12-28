//! Size, margins and margin boxes of pages, which style sheets set with `@page`.

use std::collections::HashMap;
use std::rc::Rc;

use cssparser::{Parser, Token};
use foliarch_core::{DiagnosticKind, Diagnostics};

use crate::css::cascade::page_style;
use crate::css::sheet::{Declaration, MarginBox, PageKind, PageRule, Sheets};
use crate::css::style::{Style, TextAlign, VerticalAlign};
use crate::css::value::{self, Parsed, Units, wrong};

/// Pixels between the edge of the paper and a header or footer in the margin, and the least
/// distance of this one from the content. Chrome has the first one, too.
const BAND_EDGE: f32 = 20.0;
const BAND_GAP: f32 = 12.0;

/// Heights of the header and footer in the margins for each width of the content.
pub(crate) type BandHeights = Vec<(f32, [f32; 2])>;

/// Size and margins of a page in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PageBox {
    pub size: [f32; 2],
    /// At the top, right, bottom and left.
    pub margins: [f32; 4],
}

impl PageBox {
    /// Width and height inside of the margins.
    pub fn area(&self) -> [f32; 2] {
        let [top, right, bottom, left] = self.margins;
        let [width, height] = self.size;
        [
            (width - left - right).max(1.0),
            (height - top - bottom).max(1.0),
        ]
    }
}

/// How a page looks.
pub(crate) struct PageForm {
    pub page: PageBox,
    /// Pixels of the content in one of the page. More than one makes the content smaller.
    pub scale: f32,
    pub style: Rc<Style>,
    /// Texts in the margins.
    pub boxes: Vec<(MarginBox, Rc<Style>)>,
    /// Heights of the header and footer in the margins.
    pub bands: [f32; 2],
}

impl PageForm {
    /// Left and top edge of the header (0) or footer (1) in the margins.
    pub fn band_origin(&self, side: usize) -> [f32; 2] {
        let top = match side {
            0 => BAND_EDGE,
            _ => self.page.size[1] - BAND_EDGE - self.bands[1],
        };
        [self.page.margins[3], top]
    }

    /// Size of the area inside of the margins in pixels of the content.
    pub fn area(&self) -> [f32; 2] {
        self.page.area().map(|side| side * self.scale)
    }

    /// Left and top edge of that area in pixels of the content.
    pub fn origin(&self) -> [f32; 2] {
        let [top, _, _, left] = self.page.margins;
        [left * self.scale, top * self.scale]
    }
}

/// What of a page decides how it looks.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    name: Option<Rc<str>>,
    is_first: bool,
    is_left: bool,
    is_blank: bool,
}

pub(crate) struct PageForms<'a> {
    sheets: &'a Sheets,
    /// Page without a style sheet.
    usual: PageBox,
    scale: f32,
    /// Style of the document, from which the pages take fonts.
    root: Rc<Style>,
    known: HashMap<Key, Rc<PageForm>>,
    bands: BandHeights,
    diagnostics: Diagnostics,
}

impl<'a> PageForms<'a> {
    pub fn new(sheets: &'a Sheets, usual: PageBox, scale: f32, root: Rc<Style>) -> Self {
        Self {
            sheets,
            usual,
            scale,
            root,
            known: HashMap::new(),
            bands: Vec::new(),
            diagnostics: Diagnostics::default(),
        }
    }

    pub fn into_diagnostics(self) -> Diagnostics {
        self.diagnostics
    }

    /// All widths that the content of pages with these names can have.
    pub fn widths(&mut self, names: &[Option<Rc<str>>]) -> Vec<f32> {
        let mut all = Vec::new();
        for name in names {
            for (index, is_blank) in [0, 1, 2]
                .into_iter()
                .flat_map(|own| [(own, false), (own, true)])
            {
                let width = self.form(name.as_ref(), index, is_blank).page.area()[0];
                if !all.contains(&width) {
                    all.push(width);
                }
            }
        }
        all
    }

    /// Makes room in the margins for a header and footer, whose heights depend on the width.
    pub fn set_bands(&mut self, bands: BandHeights) {
        self.bands = bands;
        self.known.clear();
        self.diagnostics = Diagnostics::default();
    }

    /// The form of a page, which is counted from zero.
    pub fn form(&mut self, name: Option<&Rc<str>>, index: usize, is_blank: bool) -> Rc<PageForm> {
        let key = Key {
            name: name.cloned(),
            is_first: index == 0,
            is_left: index % 2 == 1,
            is_blank,
        };
        if let Some(known) = self.known.get(&key) {
            return known.clone();
        }
        let form = Rc::new(self.make(&key));
        self.known.insert(key, form.clone());
        form
    }

    /// The form that decides the width of all pages with a name.
    pub fn usual(&mut self, name: Option<&Rc<str>>) -> Rc<PageForm> {
        self.form(name, 2, false)
    }

    fn make(&mut self, key: &Key) -> PageForm {
        let matches = |rule: &&PageRule| {
            let is_named = match (&rule.name, &key.name) {
                (None, _) => true,
                (Some(own), Some(name)) => **own == **name,
                (Some(_), None) => false,
            };
            is_named
                && rule.kinds.iter().all(|kind| match kind {
                    PageKind::First => key.is_first,
                    PageKind::Left => key.is_left,
                    PageKind::Right => !key.is_left,
                    PageKind::Blank => key.is_blank,
                })
        };
        let mut rules: Vec<_> = self.sheets.pages.iter().filter(matches).collect();
        rules.sort_by_key(|rule| {
            let special = |kind: &&PageKind| matches!(kind, PageKind::First | PageKind::Blank);
            let first = rule.kinds.iter().filter(special).count();
            (rule.name.is_some(), first, rule.kinds.len() - first)
        });
        let all = rules.iter().flat_map(|rule| &rule.declarations);
        let mut declarations: Vec<Declaration> = all.cloned().collect();
        declarations.sort_by_key(|own| own.important);

        let mut page = self.usual;
        declarations.retain(|own| match &*own.name {
            "size" => {
                match page_size(&own.value, page.size) {
                    Ok(size) => page.size = size,
                    Err(_) => self.diagnostics.report(
                        DiagnosticKind::Unsupported,
                        "html.css-value",
                        format!("`size: {}` of `@page` has no effect", own.value),
                    ),
                }
                false
            }
            // Marks for cutting paper.
            "marks" | "bleed" => false,
            _ => true,
        });
        let style = page_style(&declarations, &self.root, page.size, &mut self.diagnostics);
        let sets = |side: &str| {
            let names = ["margin".to_owned(), format!("margin-{side}")];
            declarations.iter().any(|own| names.contains(&own.name))
        };
        for (side, name) in ["top", "right", "bottom", "left"].into_iter().enumerate() {
            if sets(name) {
                let basis = page.size[usize::from(side % 2 == 0)];
                page.margins[side] = style.margin[side].map_or(0.0, |own| own.at(basis));
            }
            let own = style.border[side].used() + style.padding[side].at(page.size[0]);
            page.margins[side] += own;
            if !page.margins[side].is_finite() {
                page.margins[side] = self.usual.margins[side];
            }
        }
        let width = page.area()[0];
        let bands = self.bands.iter().find(|(own, _)| *own == width);
        let bands = bands.map_or([0.0; 2], |(_, heights)| *heights);
        for (side, height) in [0, 2].into_iter().zip(bands) {
            if height > 0.0 {
                let room = (BAND_EDGE + height + BAND_GAP).ceil();
                page.margins[side] = page.margins[side].max(room);
            }
        }
        // Margins that leave nothing would give pages without content.
        for axis in 0..2 {
            let sides = if axis == 0 { [1, 3] } else { [0, 2] };
            let sum: f32 = sides.iter().map(|side| page.margins[*side]).sum();
            if sum > page.size[axis] - 1.0 {
                self.diagnostics.report(
                    DiagnosticKind::Unsupported,
                    "html.page-margins",
                    "the margins of a page leave no room, so they became smaller",
                );
                let factor = (page.size[axis] * 0.5 / sum).max(0.0);
                sides.iter().for_each(|side| page.margins[*side] *= factor);
            }
        }

        let mut boxes: Vec<(MarginBox, Vec<Declaration>)> = Vec::new();
        for (place, own) in rules.iter().flat_map(|rule| &rule.boxes) {
            match boxes.iter_mut().find(|(known, _)| known == place) {
                Some((_, known)) => known.extend(own.iter().cloned()),
                None => boxes.push((*place, own.clone())),
            }
        }
        let boxes = boxes.into_iter().filter_map(|(place, own)| {
            let mut parent = Style::inside(&style);
            let (align, vertical) = usual_place(place);
            parent.text.align = align;
            let mut own_style = page_style(&own, &parent, page.size, &mut self.diagnostics);
            own_style.content.as_ref()?;
            if !own.iter().any(|own| own.name == "vertical-align") {
                own_style.vertical_align = vertical;
            }
            Some((place, Rc::new(own_style)))
        });
        PageForm {
            page,
            scale: self.scale,
            boxes: boxes.collect(),
            bands,
            style: Rc::new(style),
        }
    }
}

/// Where the text of a margin box is without other rules.
fn usual_place(place: MarginBox) -> (TextAlign, VerticalAlign) {
    let sides = [TextAlign::Left, TextAlign::Center, TextAlign::Right];
    let heights = [
        VerticalAlign::Top,
        VerticalAlign::Middle,
        VerticalAlign::Bottom,
    ];
    match place {
        MarginBox::Top(at) | MarginBox::Bottom(at) => {
            (sides[usize::from(at).min(2)], VerticalAlign::Middle)
        }
        MarginBox::Left(at) | MarginBox::Right(at) => {
            (TextAlign::Center, heights[usize::from(at).min(2)])
        }
        MarginBox::Corner(at) => match at {
            0 | 3 => (TextAlign::Right, VerticalAlign::Middle),
            _ => (TextAlign::Left, VerticalAlign::Middle),
        },
    }
}

/// Reads `size`: one or two lengths, or the name of a format with a direction.
pub(crate) fn page_size(text: &str, usual: [f32; 2]) -> Parsed<[f32; 2]> {
    let units = Units::new(16.0, 16.0, usual);
    let mut input = Parser::new(text);
    if let Ok(width) = input.try_parse(|input| value::fixed(input, &units)) {
        let height = input.try_parse(|input| value::fixed(input, &units));
        input.expect_exhausted()?;
        let size = [width, height.unwrap_or(width)];
        return match size.iter().all(|side| (1.0..=19_200.0).contains(side)) {
            true => Ok(size),
            false => wrong(),
        };
    }
    let (mut size, mut is_wide) = (None, None);
    while let Ok(token) = input.next() {
        let Token::Ident(word) = token else {
            return wrong();
        };
        match &*word.to_ascii_lowercase() {
            "auto" => {}
            "landscape" => is_wide = Some(true),
            "portrait" => is_wide = Some(false),
            name => match named_size(name) {
                Some(own) => size = Some(own),
                None => return wrong(),
            },
        }
    }
    let [a, b] = size.unwrap_or(usual);
    Ok(match is_wide {
        Some(true) => [a.max(b), a.min(b)],
        Some(false) => [a.min(b), a.max(b)],
        None => [a, b],
    })
}

/// Width and height in pixels of a format of paper.
pub(crate) fn named_size(name: &str) -> Option<[f32; 2]> {
    let mm = |width: f32, height: f32| [width, height].map(|side| side * 96.0 / 25.4);
    let inches = |width: f32, height: f32| [width * 96.0, height * 96.0];
    Some(match &*name.to_ascii_lowercase() {
        "a3" => mm(297.0, 420.0),
        "a4" => mm(210.0, 297.0),
        "a5" => mm(148.0, 210.0),
        "a6" => mm(105.0, 148.0),
        "b4" => mm(250.0, 353.0),
        "b5" => mm(176.0, 250.0),
        "jis-b4" => mm(257.0, 364.0),
        "jis-b5" => mm(182.0, 257.0),
        "letter" => inches(8.5, 11.0),
        "legal" => inches(8.5, 14.0),
        "ledger" => inches(11.0, 17.0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_sizes_have_names_directions_and_lengths() {
        let usual = [816.0, 1056.0];
        let size = |text| page_size(text, usual).ok();
        assert_eq!(size("letter landscape"), Some([1056.0, 816.0]));
        assert_eq!(size("landscape"), Some([1056.0, 816.0]));
        assert_eq!(size("5in 3in"), Some([480.0, 288.0]));
        assert_eq!(size("80mm"), Some([80.0 * 96.0 / 25.4; 2]));
        assert_eq!(size("huge"), None);
        assert_eq!(size("0 0"), None);
    }
}
