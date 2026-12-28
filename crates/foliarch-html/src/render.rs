//! From the text of a document to its pages.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use foliarch_core::word::Metadata;
use foliarch_core::{DiagnosticKind, Diagnostics, Limits, Result, Twips};
use foliarch_layout::{
    Destination, FontLibrary, Group, Heading, Item, Layout, PIXEL_BUDGET, Page, PageSink,
};

use crate::Html;
use crate::assets::Assets;
use crate::boxes::{Boxes, Builder, Known};
use crate::css::cascade::{Cascade, Measure};
use crate::css::sheet::{MarginBox, SheetReader, Sheets, matches_media};
use crate::css::style::{Size, Stored, Style, VerticalAlign};
use crate::dom::{Content, Document, NodeId, ROOT};
use crate::fonts::{FontUnits, Fonts};
use crate::layout::{Tree, right_edge};
use crate::pages::{PageInfo, Paged, Paginator, first_name, names};
use crate::paint::{Fixed, Painter, Pass, Shared, TWIPS, plain_text};
use crate::reading::Reading;
use crate::rows::{Laid, Loader, Placing};
use crate::sheets::{BandHeights, PageBox, PageForm, PageForms};
use crate::watch::Watch;

/// Page numbers in the text can move what they stand for. After this many attempts the
/// last one counts.
const MAX_ATTEMPTS: usize = 5;

/// How much smaller content becomes that is wider than the page. What is even wider is cut
/// off.
const MAX_SCALE: f32 = 2.0;

/// The least number of pages that are drawn together, and the most times that all boxes are
/// looked at for them.
const PAGES_AT_ONCE: usize = 32;
const MAX_PASSES: usize = 8;

/// Boxes that all passes together look at, unless [`MAX_PASSES`] needs more.
const LOOKS: usize = 2_000_000;

/// Rows of long tables that are loaded together to find the places of elements.
const NOTED_AT_ONCE: usize = 500;

/// Height in pixels of what style sheets take for the window if a page has no end.
const USUAL_HEIGHT: f32 = 1056.0;

/// What is drawn on some of the pages.
type PageItems = Vec<(usize, Vec<Item>)>;

/// What does not change between attempts.
struct Run<'r, 'd, 'l> {
    document: &'d Document,
    sheets: &'d Sheets,
    fonts: &'r RefCell<Fonts<'l>>,
    assets: Assets<'d>,
    cascade: Cascade<'d>,
    units: &'d dyn Measure,
    initial: Rc<Style>,
    usual: PageBox,
    is_continuous: bool,
    /// Size of what style sheets take for the window.
    viewport: [f32; 2],
    /// Pixels of the content in one of the page.
    scale: f32,
    limits: &'d Limits,
    watch: &'d Watch,
    reading: Option<&'d Reading<'d>>,
}

/// What is known about the pages.
struct Attempt {
    positions: HashMap<NodeId, (usize, f32)>,
    known: Known,
    /// Whether the text depends on what is known.
    depends: bool,
    /// Parts of tables that style sheets hide.
    unseen: HashSet<NodeId>,
    diagnostics: Diagnostics,
}

/// Lays out a document and gives its pages to the sink. Their size counts if no style sheet has
/// another one.
pub(crate) fn render<'l>(
    own: &Html,
    fonts: &'l FontLibrary,
    limits: &Limits,
    watch: &Watch,
    sink: &mut dyn PageSink,
) -> Result<(Layout<'l>, Metadata, Diagnostics)> {
    let (html, usual) = (&*own.text, own.page_box());
    let is_continuous = own.page.is_continuous();
    let document = Document::parse(html, limits)?;
    let mut assets = Assets::new(&own.sources, fonts, limits);
    assets.keeps_svg = !own.standards.is_empty();
    let mut diagnostics = Diagnostics::default();
    let initial = Rc::new(Style::initial());

    let window = |area: [f32; 2]| match is_continuous {
        true => [area[0], area[1].min(USUAL_HEIGHT)],
        false => area,
    };
    let texts = sheet_texts(&document, html, window(usual.area()), &mut assets);
    let mut viewport = window(usual.area());
    let mut found = Diagnostics::default();
    let quirks = document.quirks;
    let mut sheets = read_sheets(&texts, quirks, viewport, &mut assets, &mut found, watch)?;
    // Conditions depend on the size of the page, which a style sheet can set.
    let form = PageForms::new(&sheets, usual, 1.0, initial.clone()).usual(None);
    if window(form.area()) != viewport {
        viewport = window(form.area());
        found = Diagnostics::default();
        sheets = read_sheets(&texts, quirks, viewport, &mut assets, &mut found, watch)?;
    }
    diagnostics.extend(found);
    forget_unused_fonts(&mut sheets, &document, &texts);

    let own_fonts = RefCell::new(Fonts::new(fonts));
    let units = FontUnits {
        fonts: &own_fonts,
        faces: &sheets.fonts,
    };
    let reading = own
        .standards
        .needs_structure()
        .then(|| Reading::new(&document));
    let mut run = Run {
        document: &document,
        sheets: &sheets,
        fonts: &own_fonts,
        assets,
        cascade: Cascade::new(&document, &sheets, viewport, watch).measured(&units),
        units: &units,
        initial,
        usual,
        is_continuous,
        viewport,
        scale: 1.0,
        limits,
        watch,
        reading: reading.as_ref(),
    };
    let mut known = Known::default();
    let mut attempts = 1;
    let last = loop {
        let mut attempt = run.attempt(&known, attempts == 1, sink)?;
        if !attempt.depends || attempt.known == known {
            break attempt;
        }
        if attempts == MAX_ATTEMPTS {
            attempt.diagnostics.report(
                DiagnosticKind::Approximated,
                "html.page-numbers",
                "page numbers in the text move what they stand for",
            );
            break attempt;
        }
        known = attempt.known;
        attempts += 1;
        sink.restart();
    };
    diagnostics.extend(run.assets.found);
    diagnostics.extend(last.diagnostics);
    if run.scale > 1.0 {
        diagnostics.report(
            DiagnosticKind::Approximated,
            "html.scale",
            format!(
                "the content is wider than the page, so it was drawn at {:.0}% of its size",
                100.0 / run.scale
            ),
        );
    }

    let bookmarks = places(&last.positions, run.scale);
    let mut headings = Vec::new();
    for id in document.descendants(ROOT) {
        let name = document.html_name(id).map_or("", |name| &**name);
        let level = match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => name.as_bytes()[1] - b'1',
            _ => continue,
        };
        let text = plain_text(&document, id);
        if let Some(target) = bookmarks.get(&id.to_string()).filter(|_| !text.is_empty()) {
            headings.push(Heading {
                level,
                text,
                target: *target,
            });
        }
    }
    let structure = reading.map(|own| own.structure(&last.unseen, &mut diagnostics).into());
    let metadata = metadata(&document);
    let layout = Layout {
        pages: Vec::new(),
        fonts: own_fonts.into_inner().set,
        headings,
        bookmarks,
        structure,
    };
    Ok((layout, metadata, diagnostics))
}

/// Places of elements by the names that links to them have.
fn places(positions: &HashMap<NodeId, (usize, f32)>, scale: f32) -> HashMap<String, Destination> {
    let place = |(page, y): (usize, f32)| Destination {
        page,
        y: y * TWIPS / scale,
    };
    let all = positions.iter();
    all.map(|(id, own)| (id.to_string(), place(*own))).collect()
}

/// The style sheets of a document, with the lines at which they start.
pub(crate) fn sheet_texts(
    document: &Document,
    html: &str,
    viewport: [f32; 2],
    assets: &mut Assets,
) -> Vec<(String, u32)> {
    let mut all = Vec::new();
    // The parser reads all ends of lines as this one.
    let html = match html.contains('\r') {
        true => Cow::Owned(html.replace("\r\n", "\n").replace('\r', "\n")),
        false => Cow::Borrowed(html),
    };
    // What follows the last style sheet, and the line on which that is.
    let mut rest = Some((&*html, 1));
    for id in document.descendants(ROOT) {
        let get = |name: &str| document.attribute(id, name);
        let is_for_paper = get("media").is_none_or(|media| matches_media(media, viewport));
        match document.html_name(id).map(|name| &**name) {
            Some("style") => {
                let is_css = get("type").is_none_or(|kind| {
                    kind.trim().is_empty() || kind.trim().eq_ignore_ascii_case("text/css")
                });
                let text = document.text(id);
                // The parser keeps no lines, but the text is in the source as it is.
                rest = rest.and_then(|(own, line)| {
                    let (before, after) = own.split_once(&*text)?;
                    let line = line + before.matches('\n').count();
                    Some((after, line + text.matches('\n').count()))
                });
                let line = rest.map_or(1, |(_, line)| line - text.matches('\n').count());
                if is_css && is_for_paper {
                    all.push((text, u32::try_from(line).unwrap_or(1)));
                }
            }
            Some("link") => {
                let words = get("rel").unwrap_or("").to_ascii_lowercase();
                let mut words = words.split_ascii_whitespace();
                let is_sheet = words.clone().any(|word| word == "stylesheet")
                    && !words.any(|word| word == "alternate");
                if let (true, true, Some(address)) = (is_sheet, is_for_paper, get("href"))
                    && let Some(text) = assets.sheet(address)
                {
                    all.push((text, 1));
                }
            }
            _ => {}
        }
    }
    all
}

pub(crate) fn read_sheets(
    texts: &[(String, u32)],
    is_old: bool,
    viewport: [f32; 2],
    assets: &mut Assets,
    diagnostics: &mut Diagnostics,
    watch: &Watch,
) -> Result<Sheets> {
    let mut sheets = Sheets::default();
    let mut reader = SheetReader {
        sheets: &mut sheets,
        import: assets,
        diagnostics,
        viewport,
        is_author: false,
        watch,
        open: Vec::new(),
        imports: 0,
    };
    reader.read(include_str!("usual.css"), 0);
    if is_old {
        reader.read(include_str!("quirks.css"), 0);
    }
    reader.is_author = true;
    for (text, line) in texts {
        reader.read(text, *line);
    }
    watch.check()?;
    sheets.finish();
    Ok(sheets)
}

/// Drops the parts of fonts whose characters are nowhere, so that nobody looks for their files.
fn forget_unused_fonts(sheets: &mut Sheets, document: &Document, texts: &[(String, u32)]) {
    if sheets.fonts.iter().all(|face| face.ranges.is_empty()) {
        return;
    }
    // Rules can add characters, too, and numbers of pages and lists are digits.
    let mut used: HashSet<char> = (' '..='~').collect();
    used.extend(texts.iter().flat_map(|(text, _)| text.chars()));
    for node in &document.nodes {
        match &node.content {
            Content::Text(text) => used.extend(text.chars()),
            Content::Element(own) => {
                let values = own.attributes.iter().map(|own| &own.value);
                used.extend(values.flat_map(|value| value.chars()));
            }
            Content::Other => {}
        }
    }
    let fonts = &mut sheets.fonts;
    fonts.retain(|face| used.iter().any(|c| face.is_for(*c)));
}

fn metadata(document: &Document) -> Metadata {
    let mut out = Metadata::default();
    let root = document.root_element();
    let language = root.and_then(|id| document.attribute(id, "lang"));
    out.language = language
        .map(str::trim)
        .filter(|own| !own.is_empty())
        .map(Into::into);
    for id in document.descendants(ROOT) {
        match document.html_name(id).map(|name| &**name) {
            Some("title") if out.title.is_none() => {
                out.title = Some(plain_text(document, id)).filter(|text| !text.is_empty());
            }
            Some("meta") => {
                let content = document.attribute(id, "content").map(str::trim);
                let Some(content) = content.filter(|own| !own.is_empty()) else {
                    continue;
                };
                let name = document
                    .attribute(id, "name")
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let field = match &*name {
                    "author" => &mut out.author,
                    "description" => &mut out.subject,
                    "keywords" => &mut out.keywords,
                    _ => continue,
                };
                field.get_or_insert_with(|| content.to_owned());
            }
            _ => {}
        }
    }
    out
}

impl<'d, 'l> Run<'_, 'd, 'l> {
    /// Lays out the document with what is known. The sink gets no pages from the first attempt if
    /// they need another one.
    fn attempt(
        &mut self,
        known: &Known,
        is_first: bool,
        sink: &mut dyn PageSink,
    ) -> Result<Attempt> {
        let mut diagnostics = Diagnostics::default();
        let mut positions = HashMap::new();
        let mut budget = PIXEL_BUDGET;
        let Some(root) = self.document.root_element() else {
            return Ok(Attempt {
                positions,
                known: Known::default(),
                depends: false,
                unseen: HashSet::new(),
                diagnostics,
            });
        };
        let builder = Builder::new(
            self.document,
            &mut self.cascade,
            &mut self.assets,
            &mut diagnostics,
            known,
        );
        let mut boxes = builder.in_parts().element(root, &self.initial);
        self.watch.check()?;
        let mut depends = boxes.has_total || !boxes.wanted.is_empty();
        let canvas = canvas(self.document, &mut boxes);
        let root_style = boxes.all[boxes.root].style.clone();
        let mut forms = PageForms::new(self.sheets, self.usual, self.scale, root_style);
        if boxes.bands.iter().any(Option::is_some) {
            let widths = forms.widths(&names(&boxes));
            let (heights, has_total) = self.band_heights(&boxes.bands, widths, known)?;
            forms.set_bands(heights);
            depends |= has_total;
        }

        let loader = Loader {
            document: self.document,
            cascade: RefCell::new(&mut self.cascade),
            assets: RefCell::new(&mut self.assets),
            fonts: self.fonts,
            faces: &self.sheets.fonts,
            known,
            watch: self.watch,
        };
        // One layout for each kind of page, because their widths can differ.
        let mut trees = Vec::new();
        let mut widths = Vec::new();
        let mut of_name = HashMap::new();
        let mut kinds: Vec<_> = names(&boxes)
            .into_iter()
            .map(|name| (forms.usual(name.as_ref()), Some(name)))
            .collect();
        // The first page can have margins of its own.
        let name = first_name(&boxes, boxes.root);
        let first = forms.form(name.as_ref(), 0, false);
        let has_first = first.area()[0] != forms.usual(name.as_ref()).area()[0];
        kinds.extend(has_first.then_some((first, None)));
        let first = has_first.then_some(kinds.len() - 1);
        for (form, name) in kinds {
            let [width, mut height] = form.area();
            if self.is_continuous {
                height = height.min(self.viewport[1] * self.scale);
            }
            let mut tree = Tree::with_rows(&boxes, Vec::new(), self.fonts, &loader, self.watch)?;
            tree.find_floats([boxes.root]);
            tree.run([width, height]);
            self.watch.check()?;
            if let Some(name) = name {
                of_name.insert(name, trees.len());
            }
            trees.push(tree.into_nodes()?);
            widths.push(width);
        }
        let paginator = Paginator::new(
            &boxes,
            &trees,
            &of_name,
            first,
            &mut forms,
            self.limits,
            self.watch,
        );
        let mut paged = paginator.with_rows(&loader).run()?;
        let mut excess = 1.0_f32;
        for (index, (tree, width)) in trees.iter().zip(widths).enumerate() {
            let edge = right_edge(&boxes, tree, &mut [boxes.root].into_iter(), &|id| {
                paged.places[id].is_set && paged.places[id].tree == index
            });
            if edge > width + 1.0 {
                excess = excess.max(edge / width);
            }
        }
        if self.scale == 1.0 && excess > 1.0 {
            // Everything becomes smaller, as when browsers print.
            self.scale = excess.min(MAX_SCALE);
            let viewport = self.viewport.map(|side| side * self.scale);
            let cascade = Cascade::new(self.document, self.sheets, viewport, self.watch);
            self.cascade = cascade.measured(self.units);
            return self.attempt(known, is_first, sink);
        }
        if self.is_continuous {
            self.shorten(&mut paged);
        }

        let count = paged.pages.len();
        let is_draft = is_first && depends;
        let mut laid = Laid::new(boxes, trees, paged);
        let passes = (LOOKS / laid.count().max(1)).max(MAX_PASSES);
        let step = count.div_ceil(passes).max(PAGES_AT_ONCE);
        // Boxes on every page can have elements whose places count.
        let only_places = is_draft && laid.boxes.fixed.is_empty();
        let in_parts = count > step || only_places;
        /// Rows of long tables need what makes boxes, which is also needed to draw them.
        macro_rules! with_loader {
            (|$with:ident| $work:expr) => {{
                let loader = Loader {
                    document: self.document,
                    cascade: RefCell::new(&mut self.cascade),
                    assets: RefCell::new(&mut self.assets),
                    fonts: self.fonts,
                    faces: &self.sheets.fonts,
                    known,
                    watch: self.watch,
                };
                let $with = &mut Placing {
                    loader: &loader,
                    forms: &mut forms,
                    limits: self.limits,
                    watch: self.watch,
                };
                $work
            }};
        }
        macro_rules! shared {
            () => {
                Shared {
                    document: self.document,
                    fonts: self.fonts,
                    assets: &mut self.assets,
                    diagnostics: &mut diagnostics,
                    positions: &mut positions,
                    budget: &mut budget,
                    reading: self.reading,
                }
            };
        }
        if in_parts {
            laid.painter(shared!(), None).pass(Pass::Places).run();
            for id in laid.tables() {
                for rows in laid.noted(id).chunks(NOTED_AT_ONCE) {
                    let rows = rows.iter().copied();
                    let cells = with_loader!(|with| laid.load(id, rows, with))?;
                    let painter = laid.painter(shared!(), None);
                    painter.pass(Pass::Places).look_at(&cells);
                    laid.unload();
                }
            }
        }
        let mut strings = Vec::new();
        let starts = (0..count).step_by(step).filter(|_| !only_places);
        for start in starts {
            self.watch.check()?;
            let range = start..count.min(start + step);
            with_loader!(|with| laid.load_pages(range.clone(), with))?;
            let mut shared = shared!();
            let painter = laid.painter(shared.again(), None);
            let mut content = match in_parts {
                true => painter.pass(Pass::Pages(range.clone())).run(),
                false => painter.run(),
            };
            let mut pages = Vec::with_capacity(range.len());
            // Number of items on each page that everything else is in front of.
            let mut backs = Vec::with_capacity(range.len());
            for index in range.clone() {
                let info = &laid.paged.pages[index];
                let [width, height] = info.form.page.size;
                let mut items = Vec::new();
                let mut backdrop =
                    |style: &Style, at: [f32; 2], size: [f32; 2], has_border: bool| {
                        let fixed = Some(Fixed {
                            page: index,
                            at,
                            is_read: false,
                        });
                        let shared = shared.again();
                        let painter = laid.painter(shared, fixed);
                        painter.backdrop(style, size, has_border)
                    };
                let own = &info.form.style;
                items.extend(backdrop(own, [0.0; 2], [width, height], false));
                let [top, right, bottom, left] = info.form.page.margins;
                let [up, end, down, start] =
                    [0, 1, 2, 3].map(|side| own.border[side].used() + own.padding[side].at(width));
                let at = [left - start, top - up];
                let size = [width - at[0] - right + end, height - at[1] - bottom + down];
                items.extend(backdrop(own, at, size, true));
                if let Some(canvas) = &canvas
                    && !info.is_blank
                {
                    let (at, size) = (info.form.origin(), info.form.area());
                    let own = backdrop(canvas, at, size, false);
                    items.extend(scaled(own, info.form.scale));
                }
                backs.push(items.len());
                let inner = content.remove(&index).unwrap_or_default();
                items.extend(scaled(inner, info.form.scale));
                pages.push(Page {
                    width: Twips((width * TWIPS).round() as i32),
                    height: Twips((height * TWIPS).round() as i32),
                    number: u32::try_from(index + 1).unwrap_or(u32::MAX),
                    items,
                });
            }

            // The pages have copies of what they show.
            laid.unload();
            if start == 0 {
                let all = laid.boxes.strings.iter().filter_map(|(id, name, text)| {
                    let (page, _) = positions.get(id)?;
                    Some((*page, name.clone(), text.clone()))
                });
                strings = all.collect();
            }
            let mut small = Small {
                run: self,
                forms: &mut forms,
                positions: &mut positions,
                budget: &mut budget,
                diagnostics: &mut diagnostics,
                pages: count,
                has_total: false,
                strings: &strings,
            };
            small.fixed(
                &laid.boxes,
                &laid.paged.pages,
                range.clone(),
                &backs,
                &mut pages,
            )?;
            small.margins(&laid.paged.pages, range, &mut pages)?;
            depends |= small.has_total && known.pages != count;
            if !is_draft {
                let places = places(&positions, self.scale);
                for page in pages {
                    sink.page(page, &self.fonts.borrow().set, &places);
                }
            }
        }

        diagnostics.extend(forms.into_diagnostics());
        let wanted = laid.boxes.wanted.iter();
        let places = wanted.filter_map(|id| Some((*id, positions.get(id)?.0 + 1)));
        let places = places.collect();
        Ok(Attempt {
            positions,
            known: Known {
                pages: count,
                places,
                ..Known::default()
            },
            depends,
            unseen: laid.boxes.unseen.iter().copied().collect(),
            diagnostics,
        })
    }

    /// Heights of the header and footer in the margins of all pages for each width, and whether
    /// these tell how many pages there are.
    fn band_heights(
        &mut self,
        bands: &[Option<(NodeId, Rc<Style>)>; 2],
        widths: Vec<f32>,
        known: &Known,
    ) -> Result<(BandHeights, bool)> {
        let mut has_total = false;
        let mut all = Vec::with_capacity(widths.len());
        for width in widths {
            let mut heights = [0.0; 2];
            for (height, band) in heights.iter_mut().zip(bands) {
                let Some((id, parent)) = band else { continue };
                // Problems are found again when they are drawn.
                let mut ignored = Diagnostics::default();
                let builder = Builder::new(
                    self.document,
                    &mut self.cascade,
                    &mut self.assets,
                    &mut ignored,
                    known,
                );
                let own = builder.band(*id, parent, width);
                has_total |= own.has_total;
                let faces = &self.sheets.fonts;
                let mut tree = Tree::new(&own, self.fonts, faces, &mut self.assets, self.watch)?;
                tree.run([width, self.usual.size[1]]);
                *height = tree.nodes[own.root].layout.size.height;
            }
            all.push((width, heights));
        }
        Ok((all, has_total))
    }

    /// Makes a page without an end as high as its content.
    fn shorten(&self, paged: &mut Paged) {
        let end = paged.last_height();
        let Some(last) = paged.pages.last_mut() else {
            return;
        };
        if last.form.page.size[1] != self.usual.size[1] {
            // A style sheet says how high it is.
            return;
        }
        let [top, _, bottom, _] = last.form.page.margins;
        let mut page = last.form.page;
        page.size[1] = (top + end / self.scale + bottom).ceil().min(page.size[1]);
        last.form = Rc::new(PageForm {
            page,
            scale: self.scale,
            style: last.form.style.clone(),
            boxes: last.form.boxes.clone(),
            bands: last.form.bands,
        });
        last.height = last.form.area()[1];
    }
}

/// Items of the content in the size in which they are on the page.
fn scaled(items: Vec<Item>, scale: f32) -> Vec<Item> {
    if scale == 1.0 || items.is_empty() {
        return items;
    }
    let share = 1.0 / scale;
    vec![Item::Group(Group {
        transform: [share, 0.0, 0.0, share, 0.0, 0.0],
        clip: None,
        opacity: 1.0,
        items,
    })]
}

/// Takes the background of the document, which covers the pages, from the box that has it:
/// that of the root, or else of the body.
fn canvas(document: &Document, boxes: &mut Boxes) -> Option<Rc<Style>> {
    let has_background = |style: &Style| {
        style
            .background_color
            .is_none_or(|color| color.is_visible())
            || style.backgrounds.iter().any(|own| own.image.is_some())
    };
    let is_body = |id: &usize| {
        let element = boxes.all[*id].element;
        let name = element.and_then(|id| document.html_name(id));
        name.is_some_and(|name| &**name == "body")
    };
    let mut candidates = vec![boxes.root];
    candidates.extend(boxes.all[boxes.root].children.iter().copied().find(is_body));
    let mut candidates = candidates.into_iter();
    let id = candidates.find(|id| has_background(&boxes.all[*id].style))?;
    let style = boxes.all[id].style.clone();
    let mut plain = Style::clone(&style);
    plain.background_color = Some(crate::css::value::Color::NONE);
    plain.backgrounds = Vec::new();
    boxes.all[id].style = Rc::new(plain);
    Some(style)
}

/// Draws what is on a page beside its content: boxes with a fixed place and the texts in
/// the margins.
struct Small<'s, 'r, 'f, 'd, 'l> {
    run: &'s mut Run<'r, 'd, 'l>,
    forms: &'s mut PageForms<'f>,
    positions: &'s mut HashMap<NodeId, (usize, f32)>,
    budget: &'s mut u64,
    diagnostics: &'s mut Diagnostics,
    pages: usize,
    has_total: bool,
    /// Page, name and text of what elements store.
    strings: &'s [(usize, String, String)],
}

/// How the texts of a margin share its length.
#[derive(Clone, Copy)]
struct Slot {
    start: f32,
    length: f32,
}

impl Small<'_, '_, '_, '_, '_> {
    fn known(&self, page: usize) -> Known {
        Known {
            pages: self.pages,
            places: HashMap::new(),
            current: Some(page + 1),
            strings: self.strings_of(page),
        }
    }

    /// What `string()` stands for on a page.
    fn strings_of(&self, page: usize) -> Vec<((String, Stored), String)> {
        // The last text before the page, and the first and last ones on it.
        let mut all: BTreeMap<&str, [Option<&str>; 3]> = BTreeMap::new();
        for (own, name, text) in self.strings {
            let found = all.entry(name).or_default();
            if *own < page {
                found[0] = Some(text);
            } else if *own == page {
                found[1] = found[1].or(Some(text));
                found[2] = Some(text);
            }
        }
        let mut out = Vec::new();
        for (name, [before, first, last]) in all {
            for (which, text) in [
                (Stored::First, first.or(before)),
                (Stored::Last, last.or(before)),
                (Stored::Start, before.or(first)),
                (Stored::FirstExcept, before.filter(|_| first.is_none())),
            ] {
                out.extend(text.map(|text| ((name.to_owned(), which), text.to_owned())));
            }
        }
        out
    }

    /// Lays out boxes on their own and draws them at a place of a page.
    fn draw(
        &mut self,
        boxes: &Boxes,
        area: [f32; 2],
        at: &[(usize, [f32; 2])],
        fit: impl FnOnce(&mut Tree),
        pages: &[PageInfo],
        is_read: bool,
    ) -> Result<PageItems> {
        let run = &mut *self.run;
        let faces = &run.sheets.fonts;
        let mut tree = Tree::new(boxes, run.fonts, faces, &mut run.assets, run.watch)?;
        tree.run(area);
        fit(&mut tree);
        let trees = [tree.into_nodes()?];
        let of_name = HashMap::new();
        let paginator = Paginator::new(
            boxes, &trees, &of_name, None, self.forms, run.limits, run.watch,
        );
        let paged = paginator.on_one_page()?;
        let mut out = Vec::with_capacity(at.len());
        for (page, at) in at {
            let shared = Shared {
                document: run.document,
                fonts: run.fonts,
                assets: &mut run.assets,
                diagnostics: self.diagnostics,
                positions: self.positions,
                budget: self.budget,
                reading: run.reading,
            };
            let fixed = Some(Fixed {
                page: *page,
                at: *at,
                is_read: is_read && *page == 0,
            });
            let items = Painter::new(shared, boxes, &trees, &paged, pages, fixed).run();
            out.push((*page, items.into_values().flatten().collect()));
        }
        Ok(out)
    }

    /// Headers, footers and elements with `position: fixed`, which are on every page, on some of
    /// the pages. `backs` has the number of items on each of these that belong to its background.
    fn fixed(
        &mut self,
        boxes: &Boxes,
        infos: &[PageInfo],
        range: Range<usize>,
        backs: &[usize],
        pages: &mut [Page],
    ) -> Result<()> {
        for (side, band) in boxes.bands.iter().enumerate() {
            let Some((id, parent)) = band else { continue };
            let spot = |form: &PageForm| {
                let area = [form.page.area()[0], form.bands[side]];
                (area, form.band_origin(side))
            };
            let make = |builder: Builder, area: [f32; 2]| builder.band(*id, parent, area[0]);
            let (_, items) = self.repeated(infos, range.clone(), spot, make, false)?;
            for (page, items) in items {
                pages[page - range.start].items.extend(items);
            }
        }
        let mut drawn: Vec<Vec<(i32, Vec<Item>)>> = Vec::new();
        drawn.resize_with(pages.len(), Vec::new);
        let mut open = boxes.fixed.clone();
        let mut done = 0;
        while let Some((id, parent)) = open.get(done).cloned() {
            done += 1;
            let spot = |form: &PageForm| (form.area(), form.origin());
            let make = |builder: Builder, area: [f32; 2]| builder.fixed(id, &parent, area);
            let (last, items) = self.repeated(infos, range.clone(), spot, make, true)?;
            let Some(own) = last else { continue };
            for inner in &own.fixed {
                if !open.iter().any(|(known, _)| known == &inner.0) {
                    open.push(inner.clone());
                }
            }
            let z = own.all[own.all[own.root].children[0]].style.z_index;
            for (page, items) in items {
                let items = scaled(items, self.run.scale);
                drawn[page - range.start].push((z.unwrap_or(0), items));
            }
        }
        for ((page, back), mut own) in pages.iter_mut().zip(backs).zip(drawn) {
            own.sort_by_key(|(z, _)| *z);
            let in_front = own.split_off(own.partition_point(|(z, _)| *z < 0));
            let behind = own.into_iter().flat_map(|(_, items)| items);
            page.items.splice(*back..*back, behind);
            let in_front = in_front.into_iter().flat_map(|(_, items)| items);
            page.items.extend(in_front);
        }
        Ok(())
    }

    /// Draws boxes that are the same on many pages. `spot` tells their area and its place, and
    /// `make` makes them for an area. Returns the last ones, too.
    fn repeated(
        &mut self,
        infos: &[PageInfo],
        range: Range<usize>,
        spot: impl Fn(&PageForm) -> ([f32; 2], [f32; 2]),
        make: impl Fn(Builder, [f32; 2]) -> Boxes,
        is_read: bool,
    ) -> Result<(Option<Boxes>, PageItems)> {
        // Pages that look the same share their boxes.
        let mut groups: Vec<(_, Vec<_>)> = Vec::new();
        for index in range.clone() {
            let (area, at) = spot(&infos[index].form);
            match groups.iter_mut().find(|(own, _)| *own == area) {
                Some((_, places)) => places.push((index, at)),
                None => groups.push((area, vec![(index, at)])),
            }
        }
        let mut last = None;
        let mut all = Vec::with_capacity(range.len());
        for (area, places) in groups {
            let mut rest = &places[..];
            while let Some((first, _)) = rest.first() {
                let known = self.known(*first);
                let before = std::mem::take(self.diagnostics);
                let run = &mut *self.run;
                let builder = Builder::new(
                    run.document,
                    &mut run.cascade,
                    &mut run.assets,
                    self.diagnostics,
                    &known,
                );
                let own = make(builder, area);
                self.has_total |= own.has_total;
                let count = if own.has_page_number { 1 } else { rest.len() };
                let (now, later) = rest.split_at(count);
                rest = later;
                all.extend(self.draw(&own, area, now, |_| {}, infos, is_read)?);
                let found = std::mem::replace(self.diagnostics, before);
                // The same box on later pages has the same problems.
                if range.start == 0 || own.has_page_number {
                    self.diagnostics.extend(found);
                }
                last = Some(own);
            }
        }
        Ok((last, all))
    }

    /// Texts that style sheets put into the margins of some of the pages with `@page`.
    fn margins(
        &mut self,
        infos: &[PageInfo],
        range: Range<usize>,
        pages: &mut [Page],
    ) -> Result<()> {
        for index in range.clone() {
            let info = &infos[index];
            let known = self.known(index);
            let [width, height] = info.form.page.size;
            let [top, right, bottom, left] = info.form.page.margins;
            let area = info.form.page.area();
            let mut own: Vec<(MarginBox, Boxes)> = Vec::new();
            for (place, style) in &info.form.boxes {
                let run = &mut *self.run;
                let builder = Builder::new(
                    run.document,
                    &mut run.cascade,
                    &mut run.assets,
                    self.diagnostics,
                    &known,
                );
                own.push((*place, builder.content(style.clone())));
            }
            let slots = self.slots(&own, area)?;
            for ((place, boxes), slot) in own.iter().zip(slots) {
                let Slot { start, length } = slot;
                // Left, top, width and height.
                let [x, y, wide, high] = match place {
                    MarginBox::Top(_) => [left + start, 0.0, length, top],
                    MarginBox::Bottom(_) => [left + start, height - bottom, length, bottom],
                    MarginBox::Left(_) => [0.0, top + start, left, length],
                    MarginBox::Right(_) => [width - right, top + start, right, length],
                    MarginBox::Corner(0) => [0.0, 0.0, left, top],
                    MarginBox::Corner(1) => [width - right, 0.0, right, top],
                    MarginBox::Corner(2) => [width - right, height - bottom, right, bottom],
                    MarginBox::Corner(_) => [0.0, height - bottom, left, bottom],
                };
                if wide <= 0.0 || high <= 0.0 {
                    continue;
                }
                let style = boxes.all[boxes.root].style.clone();
                let [across, down] = side_of(*place);
                let fit = |tree: &mut Tree| {
                    let [above, end, below, start] =
                        [0, 1, 2, 3].map(|side| style.margin[side].map_or(0.0, |own| own.at(wide)));
                    let content = boxes.all[boxes.root].children.iter();
                    let content = content.map(|id| {
                        let own = &tree.nodes[*id].layout;
                        own.location.y + own.size.height
                    });
                    let content = content.fold(0.0, f32::max);
                    let node = &mut tree.nodes[boxes.root];
                    let layout = &mut node.layout;
                    if matches!(style.height, Size::Auto) {
                        layout.size.height = high - above - below;
                    }
                    // A box with a size of its own is beside the content of the page.
                    let spare = high - above - below - layout.size.height;
                    layout.location.y = above + spare * down;
                    let spare = wide - start - end - layout.size.width;
                    layout.location.x = start + spare * across;
                    let inside = layout.padding.bottom + layout.border.bottom;
                    let spare = layout.size.height - content - inside;
                    node.shift = spare.max(0.0) * share_above(style.vertical_align);
                };
                let at = [(index, [x, y])];
                for (page, items) in self.draw(boxes, [wide, high], &at, fit, infos, false)? {
                    pages[page - range.start].items.extend(items);
                }
            }
        }
        Ok(())
    }

    /// Divides each margin among its texts. The one in the middle stays in the middle, and
    /// longer texts get more room.
    fn slots(&mut self, own: &[(MarginBox, Boxes)], area: [f32; 2]) -> Result<Vec<Slot>> {
        let mut out = Vec::with_capacity(own.len());
        for (place, boxes) in own {
            let (length, at, is_wide) = match *place {
                MarginBox::Top(at) | MarginBox::Bottom(at) => (area[0], at, true),
                MarginBox::Left(at) | MarginBox::Right(at) => (area[1], at, false),
                MarginBox::Corner(_) => {
                    out.push(Slot {
                        start: 0.0,
                        length: 0.0,
                    });
                    continue;
                }
            };
            if is_wide && let Size::Length(_) = boxes.all[boxes.root].style.width {
                // It is as wide as it says, whatever is beside it.
                out.push(Slot { start: 0.0, length });
                continue;
            }
            let mut wants = [None; 3];
            for (other, boxes) in own {
                let index = match (*place, *other) {
                    (MarginBox::Top(_), MarginBox::Top(at))
                    | (MarginBox::Bottom(_), MarginBox::Bottom(at))
                    | (MarginBox::Left(_), MarginBox::Left(at))
                    | (MarginBox::Right(_), MarginBox::Right(at)) => usize::from(at).min(2),
                    _ => continue,
                };
                wants[index] = Some(match is_wide {
                    true => self.wanted_width(boxes, length)?,
                    // Texts beside the content are short.
                    false => 1.0,
                });
            }
            out.push(share(wants, usize::from(at).min(2), length));
        }
        Ok(out)
    }

    /// Width of a text in one line, or the one that its style gives.
    fn wanted_width(&mut self, boxes: &Boxes, basis: f32) -> Result<f32> {
        if let Size::Length(own) = boxes.all[boxes.root].style.width {
            return Ok(own.at(basis).max(1.0));
        }
        let run = &mut *self.run;
        let faces = &run.sheets.fonts;
        let mut tree = Tree::new(boxes, run.fonts, faces, &mut run.assets, run.watch)?;
        Ok(tree.widest().clamp(1.0, basis))
    }
}

/// The part of a length that one of three texts gets.
fn share(wants: [Option<f32>; 3], index: usize, length: f32) -> Slot {
    let [first, middle, last] = wants;
    let slot = |start: f32, length: f32| Slot { start, length };
    let Some(middle) = middle else {
        let [first, last] = [first, last].map(|own| own.unwrap_or(0.0));
        let part = length * first / (first + last).max(1.0);
        return match index {
            0 => slot(0.0, part),
            _ => slot(part, length - part),
        };
    };
    let side = first.unwrap_or(0.0).max(last.unwrap_or(0.0));
    let own = length * middle / (middle + 2.0 * side);
    let side = (length - own) / 2.0;
    match index {
        0 => slot(0.0, side),
        1 => slot(side, own),
        _ => slot(side + own, side),
    }
}

/// Shares of the room in a margin that are to the left of a box with a size of its own and
/// above it.
fn side_of(place: MarginBox) -> [f32; 2] {
    let along = |at: u8| f32::from(at.min(2)) / 2.0;
    match place {
        MarginBox::Top(at) => [along(at), 1.0],
        MarginBox::Bottom(at) => [along(at), 0.0],
        MarginBox::Left(at) => [1.0, along(at)],
        MarginBox::Right(at) => [0.0, along(at)],
        MarginBox::Corner(at) => [
            if matches!(at, 0 | 3) { 1.0 } else { 0.0 },
            if at < 2 { 1.0 } else { 0.0 },
        ],
    }
}

/// Share of the spare height that is above a text.
fn share_above(own: VerticalAlign) -> f32 {
    match own {
        VerticalAlign::Top | VerticalAlign::TextTop => 0.0,
        VerticalAlign::Bottom | VerticalAlign::TextBottom => 1.0,
        VerticalAlign::Middle => 0.5,
        _ => 0.5,
    }
}
