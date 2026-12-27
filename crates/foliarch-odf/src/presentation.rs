//! Import of presentations and drawings.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::drawing::{Drawing, DrawingContent, GroupItem, Shape};
use foliarch_core::geometry::rectangle;
use foliarch_core::sheet::Surroundings;
use foliarch_core::slide::{Presentation, Purpose, Slide, SlideLayout, SlideObject};
use foliarch_core::word::{LinkTarget, Rgb};
use foliarch_core::{Diagnostics, Error, Limits, Result, Twips, decode_base64};
use foliarch_package::parse_xml;
use roxmltree::Node;

use crate::document::{SETTINGS, generator, has_tenths, is_before_start, items};
use crate::graphic::{Files, GRAPHIC, Look};
use crate::number::SlideDate;
use crate::object::{FILL, Objects, twips};
use crate::page::ALL;
use crate::source::Source;
use crate::style::{Chain, SHOW_LAYER, Styles, lists};
use crate::text::{Facts, SlideFacts, target};
use crate::xml::{child, children, get, is_true, length, local, number};
use crate::{CONTENT, META, STYLES, metadata, open, optional};

const PAGE: &str = "style:drawing-page-properties";
/// Size of slides for which the document gives none, 28 cm by 15.75 cm.
const SIZE: [Twips; 2] = [Twips(15874), Twips(8929)];
/// Size of the pages of drawings for which the document gives none, A4.
const PAPER: [Twips; 2] = [Twips(11906), Twips(16838)];
/// Longest side of a slide in twips, 5 m.
const MAX_LENGTH: i32 = 283_465;

/// What a slide takes from its master.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Shared<'d> {
    master: &'d str,
    facts: SlideFacts,
    shows: Shows,
}

/// Which of the common fields show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Shows {
    header: bool,
    footer: bool,
    date: bool,
    number: bool,
}

/// Reads an ODP or ODG file, or one in a single XML file, into the model of
/// presentations. Fields with the present date use the clock of `around`.
///
/// A drawing has a slide for every page.
///
/// # Errors
///
/// Fails if the document is encrypted, damaged beyond use or exceeds a limit.
pub fn import_odp(
    bytes: &[u8],
    around: &Surroundings,
    limits: &Limits,
) -> Result<(Presentation, Diagnostics)> {
    let mut parts = open(bytes, limits)?;
    let content = parse_xml(CONTENT, &parts.content, limits)?;
    let content = content.root_element();
    let mut diagnostics = Diagnostics::default();
    let settings = match &mut parts.package {
        Some(package) => package.read_xml(SETTINGS).ok().flatten(),
        None => None,
    };
    let styles = optional(STYLES, parts.styles.as_deref(), limits, &mut diagnostics)?;
    let meta = optional(META, parts.meta.as_deref(), limits, &mut diagnostics)?;
    let settings = optional(SETTINGS, settings.as_deref(), limits, &mut diagnostics)?;
    // A single file has everything in one root.
    let shared = styles.as_ref().map_or(content, |doc| doc.root_element());
    let meta = meta.as_ref().map_or(content, |doc| doc.root_element());
    let settings = settings.as_ref().map_or(content, |doc| doc.root_element());
    let body = child(content, "office:body");
    let find = |name| body.and_then(|n| child(n, name));
    let drawing = find("office:drawing");
    let show = drawing.or_else(|| find("office:presentation"));
    let show = show.ok_or_else(|| Error::invalid(CONTENT, "not a presentation or drawing"))?;

    const SHARED: &[&str] = &["office:font-face-decls", "office:styles"];
    const OWN: &[&str] = &["office:font-face-decls", "office:automatic-styles"];
    const MASTERS: &[&str] = &["office:automatic-styles", "office:master-styles"];
    let mut master_styles = Styles::read(lists(shared, SHARED).chain(lists(shared, MASTERS)));
    let mut slide_styles = Styles::read(lists(shared, SHARED).chain(lists(content, OWN)));
    for styles in [&mut master_styles, &mut slide_styles] {
        styles.start_is_left = is_before_start(generator(meta));
        styles.angles_in_tenths = has_tenths(content, generator(meta));
    }

    let mut metadata = child(meta, "office:meta").map(metadata).unwrap_or_default();
    if metadata.language.is_none() {
        let usual = slide_styles.chain("graphic", None);
        metadata.language = slide_styles.run_props(&usual).language;
    }
    let settings = items(settings);
    if let Some(mask) = settings
        .get("PrintableLayers")
        .and_then(|mask| decode_base64(mask))
    {
        let own = child(shared, "office:master-styles");
        let own = own.and_then(|n| child(n, "draw:layer-set"));
        for (index, n) in children(own, "draw:layer").enumerate() {
            let is_off = mask
                .get(index / 8)
                .is_some_and(|byte| byte >> (index % 8) & 1 == 0);
            let name = get(n, "draw:name").filter(|name| is_off && *name != SHOW_LAYER);
            master_styles.hidden_layers.extend(name);
        }
    }
    slide_styles.hidden_layers = master_styles.hidden_layers.clone();
    let default_tab = settings.get("DefaultTabStop").and_then(|tab| {
        let hundredths: f64 = tab.parse().ok()?;
        (hundredths > 0.0).then(|| twips(hundredths * 1440.0 / 2540.0))
    });
    let mut reader = Reader {
        show,
        is_drawing: drawing.is_some(),
        around,
        title: metadata.title.clone(),
        default_tab,
        adds_spacing: settings.get("ParagraphSummation") == Some(&"true"),
        files: Files::new(parts.package, limits),
        diagnostics: &mut diagnostics,
        layouts: Vec::new(),
        known: HashMap::new(),
    };
    let mut slides = Vec::new();
    let mut size = None;
    for page in children(Some(show), "draw:page") {
        let index = slides.len();
        let (mut slide, own) = reader.slide(page, index, &slide_styles, &master_styles)?;
        // All slides have the size of the first one, but pages have their own.
        size = size.or(own);
        slide.size = own.filter(|_| drawing.is_some());
        slides.push(slide);
    }
    let layouts = reader.layouts;
    let fonts = Styles::font_info(lists(shared, &OWN[..1]).chain(lists(content, &OWN[..1])));
    let out = Presentation {
        size: size.unwrap_or(match drawing {
            Some(_) => PAPER,
            None => SIZE,
        }),
        slides,
        layouts,
        first_number: 1,
        fonts,
        metadata,
    };
    Ok((out, diagnostics))
}

struct Reader<'a, 'd, 'x> {
    show: Node<'d, 'x>,
    is_drawing: bool,
    around: &'a Surroundings<'a>,
    title: Option<String>,
    default_tab: Option<Twips>,
    adds_spacing: bool,
    files: Files<'a>,
    diagnostics: &'a mut Diagnostics,
    layouts: Vec<SlideLayout>,
    known: HashMap<Shared<'d>, usize>,
}

impl<'d, 'x: 'd> Reader<'_, 'd, 'x> {
    /// Reads a slide, and the size that its master gives.
    fn slide(
        &mut self,
        page: Node<'d, 'x>,
        index: usize,
        styles: &Styles<'d, 'x>,
        master_styles: &Styles<'d, 'x>,
    ) -> Result<(Slide, Option<[Twips; 2]>)> {
        let look = Look {
            styles,
            chain: styles.chain("drawing-page", get(page, "draw:style-name")),
            kind: PAGE,
            base: "",
        };
        let is_on = |name: &str, usual: bool| look.get(name).map_or(usual, |own| own == "true");
        let facts = self.facts(page, index, styles);
        let name = get(page, "draw:master-page-name").unwrap_or_default();
        let mut masters = master_styles.masters.iter();
        let master = masters.find(|n| get(**n, "style:name") == Some(name));
        let master = master.or(master_styles.masters.first()).copied();
        let layout = match master {
            Some(master) => {
                let mut facts = facts.clone();
                let has_name = |n: Node| n.tag_name().name() == "page-name";
                if !master.descendants().any(has_name) {
                    // Slides with other names have the same layout.
                    facts.name.clear();
                }
                let shared = Shared {
                    master: get(master, "style:name").unwrap_or_default(),
                    facts,
                    shows: Shows {
                        header: is_on("presentation:display-header", true),
                        footer: is_on("presentation:display-footer", true),
                        date: is_on("presentation:display-date-time", true),
                        number: is_on("presentation:display-page-number", false),
                    },
                };
                Some(self.layout(master, shared, master_styles)?)
            }
            None => None,
        };
        let mut background = self.background(&look)?;
        let has_edge = master.is_some_and(|master| {
            let name = get(master, "draw:style-name");
            let chain = master_styles.chain("drawing-page", name);
            chain.get(PAGE, "draw:background-size") == Some("border")
        });
        if has_edge {
            let layout = master.and_then(|n| layout_of(n, master_styles));
            background = background.map(|own| inside(own, layout));
        }
        let back = color(background.as_ref()).or_else(|| {
            let layout = self.layouts.get(layout?)?;
            color(layout.background.as_ref())
        });
        if background.is_none() && !is_on("presentation:background-visible", true) {
            background = Some(DrawingContent::Shape(Shape::default()));
        }
        let title = page.children().find(|n| {
            get(*n, "presentation:class") == Some("title")
                && !is_true(get(*n, "presentation:placeholder"))
        });
        let title = title.map(|n| {
            let texts = n.descendants().filter(Node::is_text);
            let texts: String = texts.filter_map(|n| n.text()).collect();
            texts.split_whitespace().collect::<Vec<_>>().join(" ")
        });
        let name = get(page, "draw:name").filter(|name| !name.is_empty());
        let size = master.and_then(|n| layout_of(n, master_styles)).map(size);
        let slide = Slide {
            name: name.map_or_else(|| format!("page{}", index + 1), str::to_owned),
            title: title.filter(|title| !title.is_empty()),
            hidden: look.get("presentation:visibility") == Some("hidden"),
            layout,
            shows_layout: is_on("presentation:background-objects-visible", true),
            background,
            objects: self.objects(page, styles, &facts, (name_of(master), back), None)?,
            size: None,
        };
        Ok((slide, size))
    }

    /// Texts of the fields on a slide, which it chooses by their names.
    fn facts(&self, page: Node<'d, 'x>, index: usize, styles: &Styles) -> SlideFacts {
        let find = |list: &'static str, name: &str| {
            let name = get(page, name)?;
            let mut all = children(Some(self.show), list);
            all.find(|n| get(*n, "presentation:name") == Some(name))
        };
        let text = |n: Option<Node<'d, 'x>>| {
            let text = n.and_then(|n| n.text()).unwrap_or_default();
            text.to_owned()
        };
        let date = find(
            "presentation:date-time-decl",
            "presentation:use-date-time-name",
        );
        let header = find("presentation:header-decl", "presentation:use-header-name");
        let footer = find("presentation:footer-decl", "presentation:use-footer-name");
        let is_present = |n: &Node| get(*n, "presentation:source") == Some("current-date");
        let format = |n| get(n, "style:data-style-name").unwrap_or_default();
        // These names stand for slides without one.
        let name = get(page, "draw:name").filter(|name| {
            let number = name.strip_prefix("page");
            !name.is_empty() && !number.is_some_and(|rest| rest.parse::<u32>().is_ok())
        });
        SlideFacts {
            name: name.map_or_else(
                || {
                    let kind = if self.is_drawing { "Page" } else { "Slide" };
                    format!("{kind} {}", index + 1)
                },
                str::to_owned,
            ),
            header: text(header),
            footer: text(footer),
            date: text(date),
            date_format: date
                .filter(is_present)
                .map(|n| SlideDate::read(styles, format(n))),
        }
    }

    /// Reads what a master gives to a slide.
    fn layout(
        &mut self,
        master: Node<'d, 'x>,
        shared: Shared<'d>,
        styles: &Styles<'d, 'x>,
    ) -> Result<usize> {
        if let Some(known) = self.known.get(&shared) {
            return Ok(*known);
        }
        let look = Look {
            styles,
            chain: styles.chain("drawing-page", get(master, "draw:style-name")),
            kind: PAGE,
            base: "",
        };
        let mut background = self.background(&look)?;
        if background.is_none() {
            // Older programs keep it in a style of its own.
            let name = format!("{}-background", shared.master);
            if let Some(own) = styles.named("presentation", &name) {
                let mut chain = Chain::of(vec![own]);
                // Without a kind of fill it has the usual colour.
                if chain.get(GRAPHIC, "draw:fill").is_none() {
                    chain.styles.extend(styles.chain("graphic", None).styles);
                }
                let look = Look {
                    styles,
                    chain,
                    kind: GRAPHIC,
                    base: "",
                };
                background = match look.get("draw:fill") {
                    Some("none") => None,
                    _ => Some(self.filled(&look)?),
                };
            }
        }
        let layout = layout_of(master, styles);
        let back = color(background.as_ref());
        if look.get("draw:background-size") == Some("border") {
            background = background.map(|own| inside(own, layout));
        }
        let page = (shared.master, back);
        let objects = self.objects(master, styles, &shared.facts, page, Some(shared.shows))?;
        self.layouts.push(SlideLayout {
            name: shared.master.to_owned(),
            background,
            objects,
        });
        let index = self.layouts.len() - 1;
        self.known.insert(shared, index);
        Ok(index)
    }

    /// The fill of a page, if it has one of its own.
    fn background(&mut self, look: &Look<'_, 'd, 'x>) -> Result<Option<DrawingContent>> {
        match look.get("draw:fill") {
            None | Some("none") => Ok(None),
            Some(_) => self.filled(look).map(Some),
        }
    }

    fn filled(&mut self, look: &Look<'_, 'd, 'x>) -> Result<DrawingContent> {
        let fill = look.fill(FILL, &mut self.files, self.diagnostics)?;
        Ok(DrawingContent::Shape(Shape {
            outlines: rectangle().outlines(fill.as_ref(), (None, [None; 2])),
            text: None,
            halos: Vec::new(),
        }))
    }

    /// The objects on a page, of which `shows` chooses those of a master. The
    /// name of the master and the colour of the page help to read them.
    fn objects(
        &mut self,
        page: Node<'d, 'x>,
        styles: &Styles<'d, 'x>,
        facts: &SlideFacts,
        (master, back): (&str, Option<Rgb>),
        shows: Option<Shows>,
    ) -> Result<Vec<SlideObject>> {
        let mut objects = Objects {
            styles,
            source: Source {
                sheets: &[],
                formats: &[],
            },
            sheet: 0,
            facts: Facts {
                sheet: "",
                slide: Some(facts),
                title: self.title.as_deref(),
                around: self.around,
            },
            shows: ALL,
            in_text: false,
            default_tab: self.default_tab,
            adds_spacing: self.adds_spacing,
            back,
            master,
            shapes: shapes(page),
            files: &mut self.files,
            diagnostics: self.diagnostics,
        };
        let mut out = Vec::new();
        for (index, n) in page.children().filter(Node::is_element).enumerate() {
            let mut n = n;
            let mut link = None;
            // Links around a shape.
            if local(n, "draw") == "a" {
                link = get(n, "xlink:href");
                match n.children().find(Node::is_element) {
                    Some(inside) => n = inside,
                    None => continue,
                }
            }
            if matches!(local(n, "draw"), "" | "glue-point" | "layer-set") {
                let is_scene = n.tag_name().name() == "scene";
                if is_scene {
                    objects.dropped("odf.scene", "a scene with solid bodies was dropped");
                }
                continue;
            }
            let is_shown = match (shows, get(n, "presentation:class")) {
                (None, _) | (_, None) => true,
                (Some(shows), Some(class)) => match class {
                    "header" => shows.header,
                    "footer" => shows.footer,
                    "date-time" => shows.date,
                    "page-number" => shows.number,
                    // The others only show where slides have theirs.
                    _ => false,
                },
            };
            if !is_shown {
                continue;
            }
            let Some(placed) = objects.object(n, 0)? else {
                continue;
            };
            let link = link.or_else(|| action(n)).filter(|link| !link.is_empty());
            let link: Option<Arc<LinkTarget>> = link.map(|link| target(link).into());
            let [x, y, ..] = placed.area.map(twips);
            let object = SlideObject {
                x,
                y,
                drawing: placed.drawing(),
                link,
                purpose: match get(n, "presentation:class") {
                    Some("title") => Purpose::Title,
                    Some("header" | "footer" | "date-time" | "page-number") => Purpose::Margin,
                    _ => Purpose::Content,
                },
            };
            let order: i64 = number(n, "draw:z-index").unwrap_or(index as i64);
            out.push((order, object));
        }
        out.sort_by_key(|(order, _)| *order);
        Ok(out.into_iter().map(|(_, object)| object).collect())
    }
}

fn name_of<'d, 'x: 'd>(master: Option<Node<'d, 'x>>) -> &'d str {
    master
        .and_then(|n| get(n, "style:name"))
        .unwrap_or_default()
}

/// The shapes on a page by their names, if a connector needs them.
fn shapes<'d, 'x: 'd>(page: Node<'d, 'x>) -> HashMap<&'d str, Node<'d, 'x>> {
    let needs_shapes = |n: Node| local(n, "draw") == "connector" && get(n, "svg:d").is_none();
    if !page.descendants().any(needs_shapes) {
        return HashMap::new();
    }
    let all = page.descendants().filter_map(|n| {
        let xml = "http://www.w3.org/XML/1998/namespace";
        let name = get(n, "draw:id").or_else(|| n.attribute((xml, "id")))?;
        Some((name, n))
    });
    all.collect()
}

/// The colour that a background has on the whole.
fn color(background: Option<&DrawingContent>) -> Option<Rgb> {
    match background? {
        DrawingContent::Shape(shape) => shape.outlines.first()?.fill.as_ref()?.color(),
        DrawingContent::Group(items) => color(Some(&items.first()?.drawing.content)),
        _ => None,
    }
}

/// The address that a click on an object opens.
fn action<'d, 'x: 'd>(n: Node<'d, 'x>) -> Option<&'d str> {
    let all = child(n, "office:event-listeners")?;
    let mut all = children(Some(all), "presentation:event-listener");
    all.find_map(|n| match get(n, "presentation:action") {
        Some("show") => get(n, "xlink:href"),
        _ => None,
    })
}

/// The properties of the page format of a master.
fn layout_of<'d, 'x: 'd>(master: Node<'d, 'x>, styles: &Styles<'d, 'x>) -> Option<Node<'d, 'x>> {
    let name = get(master, "style:page-layout-name")?;
    child(*styles.layouts.get(name)?, "style:page-layout-properties")
}

fn size(layout: Node) -> [Twips; 2] {
    let side = |name, usual| {
        let side = get(layout, name).and_then(length);
        let side = side.filter(|side| *side > Twips::ZERO).unwrap_or(usual);
        side.min(Twips(MAX_LENGTH))
    };
    [
        side("fo:page-width", SIZE[0]),
        side("fo:page-height", SIZE[1]),
    ]
}

/// A background that ends at the margins of the page.
fn inside(background: DrawingContent, layout: Option<Node>) -> DrawingContent {
    let Some(layout) = layout else {
        return background;
    };
    let side = |name| {
        let own = get(layout, name).or_else(|| get(layout, "fo:margin"));
        own.and_then(length).unwrap_or_default().max(Twips::ZERO)
    };
    let [left, top] = [side("fo:margin-left"), side("fo:margin-top")];
    let [width, height] = size(layout);
    let width = width - left - side("fo:margin-right");
    let height = height - top - side("fo:margin-bottom");
    let is_whole = left == Twips::ZERO && top == Twips::ZERO && [width, height] == size(layout);
    if is_whole || width <= Twips::ZERO || height <= Twips::ZERO {
        return background;
    }
    DrawingContent::Group(vec![GroupItem {
        x: left,
        y: top,
        drawing: Drawing::new(background, width, height),
    }])
}
