//! PPTX import.
//!
//! Which placeholder another one follows is decided as in `PPTShape` and
//! `PPTShapeContext` in LibreOffice's `oox/source/ppt` (MPL-2.0).

mod font;

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::calendar::Moment;
use foliarch_core::drawing::{Drawing, DrawingContent};
use foliarch_core::slide::{Presentation, Purpose, Slide, SlideLayout, SlideObject};
use foliarch_core::word::FontInfo;
use foliarch_core::{Diagnostics, Error, Limits, Result, Twips};
use roxmltree::{Document, Node};

use crate::docx::body::BodyReader;
use crate::docx::drawing::{alternative, child, emu, turn};
use crate::docx::plain_text::Surrounding;
use crate::docx::props::{Context, Theme};
use crate::docx::xml::{find, integer, is_on, qualified_attr};
use crate::docx::{damaged_part, metadata, read_optional};
use crate::package::{Package, Relationships, main_part, parse_xml, part_of_kind};

/// A layout or master as it is in the file.
struct Source {
    part: String,
    xml: String,
    relationships: Relationships,
}

/// A part that others follow.
#[derive(Clone, Copy)]
struct Parent<'x> {
    root: Node<'x, 'x>,
    relationships: &'x Relationships,
}

/// The theme of a master.
#[derive(Default)]
struct MasterTheme {
    theme: Theme,
    relationships: Relationships,
}

/// What a slide or layout follows.
struct Parents<'x> {
    layout: Option<Parent<'x>>,
    master: Option<Parent<'x>>,
    /// `p:defaultTextStyle` of the presentation.
    default_style: Option<Node<'x, 'x>>,
}

/// Reads a PPTX file into the model of presentations.
///
/// Dates in it are those of `now`. Content that the model or the importer cannot
/// represent is listed in the returned diagnostics.
///
/// # Errors
///
/// Fails if the file is damaged, is encrypted or exceeds one of the limits.
pub fn import_pptx(
    bytes: &[u8],
    now: Option<Moment>,
    limits: &Limits,
) -> Result<(Presentation, Diagnostics)> {
    let mut package = Package::open(bytes, limits)?;
    let root = package.relationships("")?;
    let main = main_part(&root).ok_or_else(|| Error::invalid("_rels/.rels", "no presentation"))?;
    let xml = package
        .read_xml(&main)?
        .ok_or_else(|| Error::invalid(&main, "the part is missing"))?;
    let doc = parse_xml(&main, &xml, limits)?;
    let presentation = doc.root_element();
    if presentation.tag_name().name() != "presentation" {
        return Err(Error::invalid(&main, "not a PresentationML document"));
    }
    let relationships = package.relationships(&main)?;

    let mut fonts = HashMap::new();
    let mut ctx = Context::default();
    let mut out = Presentation {
        size: slide_size(presentation),
        first_number: presentation
            .attribute("firstSlideNum")
            .and_then(integer)
            .map_or(1, |v| v.max(0) as u32),
        ..Default::default()
    };
    read_optional(
        &mut package,
        limits,
        &root,
        "core-properties",
        &mut ctx,
        &mut |n, _| out.metadata = metadata(n),
    )?;

    // Slides follow layouts and these follow masters, so those are open while
    // the slides are read.
    let mut slides = Vec::new();
    let mut layouts: Vec<(Source, Option<usize>)> = Vec::new();
    let mut masters: Vec<(Source, MasterTheme)> = Vec::new();
    let list = child(presentation, "sldIdLst").into_iter();
    for n in list.flat_map(|n| n.children()).filter(Node::is_element) {
        let target = qualified_attr(n, "id").and_then(|id| relationships.get(id));
        let Some(part) = target.filter(|r| !r.external).map(|r| r.target.clone()) else {
            continue;
        };
        let own = package.relationships(&part)?;
        let layout = match part_of_kind(&own, "slideLayout") {
            Some(name) => open_layout(
                &mut package,
                &name,
                &mut layouts,
                &mut masters,
                &mut ctx,
                limits,
            )?,
            None => None,
        };
        slides.push((part, own, layout));
    }
    let styles = match part_of_kind(&relationships, "tableStyles") {
        Some(part) => open(&mut package, &part)?,
        None => None,
    };
    let mut layout_docs = Vec::new();
    for (source, _) in &layouts {
        layout_docs.push(parse(source, limits, &mut ctx)?);
    }
    let mut master_docs = Vec::new();
    for (source, _) in &masters {
        master_docs.push(parse(source, limits, &mut ctx)?);
    }
    let style_doc = match &styles {
        Some(source) => parse(source, limits, &mut ctx)?,
        None => None,
    };

    let shared = layout_docs.iter().chain(&master_docs).flatten();
    for doc in shared {
        font::describe(doc.root_element(), &mut fonts);
    }
    font::embedded(
        &mut package,
        presentation,
        &relationships,
        &mut fonts,
        &mut ctx,
    )?;

    // The presentation has the theme of slides without a master.
    let mut no_theme = MasterTheme::default();
    read_optional(
        &mut package,
        limits,
        &relationships,
        "theme",
        &mut ctx,
        &mut |n, _| no_theme.theme = Theme::read(n),
    )?;

    let default_style = child(presentation, "defaultTextStyle");
    let mut reader = BodyReader::new(&mut package, limits, ctx);
    let names = slides.iter().enumerate();
    let names: Vec<_> = names
        .map(|(index, (part, ..))| (part.clone(), format!("slide{}", index + 1)))
        .collect();
    reader.slide = Some(Surrounding {
        placeholders: Vec::new(),
        styles: Vec::new(),
        table_styles: style_doc.as_ref().map(Document::root_element),
        slides: names.clone(),
        index: None,
        now,
    });
    // Position of each layout in the result.
    let mut positions: HashMap<usize, usize> = HashMap::new();
    for (index, (part, own, layout)) in slides.into_iter().enumerate() {
        let master = layout.and_then(|index| layouts[index].1);
        let parents = Parents {
            layout: layout.and_then(|i| {
                Some(Parent {
                    root: layout_docs[i].as_ref()?.root_element(),
                    relationships: &layouts[i].0.relationships,
                })
            }),
            master: master.and_then(|i| {
                Some(Parent {
                    root: master_docs[i].as_ref()?.root_element(),
                    relationships: &masters[i].0.relationships,
                })
            }),
            default_style,
        };
        let theme = master.map_or(&no_theme, |i| &masters[i].1);
        let position = match layout {
            Some(layout) => Some(match positions.get(&layout) {
                Some(position) => *position,
                None => {
                    set_index(&mut reader, None);
                    out.layouts.push(read_layout(&mut reader, &parents, theme)?);
                    positions.insert(layout, out.layouts.len() - 1);
                    out.layouts.len() - 1
                }
            }),
            None => None,
        };
        set_index(&mut reader, Some(index));
        let mut slide = Slide {
            name: names[index].1.clone(),
            layout: position,
            shows_layout: true,
            ..Default::default()
        };
        let result = read_slide(
            &mut reader,
            &part,
            own,
            &parents,
            theme,
            &mut slide,
            &mut fonts,
        );
        if let Err(error) = result {
            damaged_part(error, &mut reader.ctx)?;
        }
        out.slides.push(slide);
    }
    out.fonts = fonts;
    Ok((out, reader.ctx.diagnostics))
}

/// Width and height of slides, by default 10 by 7.5 inches.
fn slide_size(presentation: Node) -> [Twips; 2] {
    let size = |name| {
        let size = child(presentation, "sldSz").and_then(|n| emu(n, name));
        size.filter(|size| *size > Twips::ZERO)
    };
    [
        size("cx").unwrap_or(Twips(14_400)),
        size("cy").unwrap_or(Twips(10_800)),
    ]
}

fn set_index(reader: &mut BodyReader, index: Option<usize>) {
    if let Some(slide) = &mut reader.slide {
        slide.index = index;
    }
}

fn open(package: &mut Package, part: &str) -> Result<Option<Source>> {
    let Some(xml) = package.read_xml(part)? else {
        return Ok(None);
    };
    Ok(Some(Source {
        part: part.to_owned(),
        xml,
        relationships: package.relationships(part)?,
    }))
}

fn parse<'s>(
    source: &'s Source,
    limits: &Limits,
    ctx: &mut Context,
) -> Result<Option<Document<'s>>> {
    match parse_xml(&source.part, &source.xml, limits) {
        Ok(doc) => Ok(Some(doc)),
        Err(error) => damaged_part(error, ctx).map(|()| None),
    }
}

/// Opens a layout with its master and theme, unless they are open. Returns the
/// index of the layout.
fn open_layout(
    package: &mut Package,
    part: &str,
    layouts: &mut Vec<(Source, Option<usize>)>,
    masters: &mut Vec<(Source, MasterTheme)>,
    ctx: &mut Context,
    limits: &Limits,
) -> Result<Option<usize>> {
    if let Some(index) = layouts.iter().position(|(source, _)| source.part == part) {
        return Ok(Some(index));
    }
    let Some(layout) = open(package, part)? else {
        return Ok(None);
    };
    let mut master = None;
    if let Some(part) = part_of_kind(&layout.relationships, "slideMaster") {
        master = masters.iter().position(|(source, _)| source.part == part);
        if master.is_none()
            && let Some(source) = open(package, &part)?
        {
            let mut theme = MasterTheme::default();
            let kind = "theme";
            read_optional(
                package,
                limits,
                &source.relationships,
                kind,
                ctx,
                &mut |n, _| theme.theme = Theme::read(n),
            )?;
            if let Some(part) = part_of_kind(&source.relationships, kind) {
                theme.relationships = package.relationships(&part)?;
            }
            masters.push((source, theme));
            master = Some(masters.len() - 1);
        }
    }
    layouts.push((layout, master));
    Ok(Some(layouts.len() - 1))
}

/// The theme with the names that a slide or layout, or else its parents, gives
/// to the colours.
fn themed(theme: &Theme, root: Node, parents: &Parents) -> Theme {
    let own = |root| child(child(root, "clrMapOvr")?, "overrideClrMapping");
    let layout = parents.layout.and_then(|parent| own(parent.root));
    let master = parents
        .master
        .and_then(|parent| child(parent.root, "clrMap"));
    let mut theme = theme.clone();
    if let Some(map) = own(root).or(layout).or(master) {
        let names = map.attributes();
        theme.names = names
            .map(|a| (a.name().to_owned(), a.value().to_owned()))
            .collect();
    }
    theme
}

fn shows_master(root: Node) -> bool {
    root.attribute("showMasterSp")
        .is_none_or(|v| is_on(Some(v)))
}

fn read_layout(
    reader: &mut BodyReader<'_, '_, '_>,
    parents: &Parents<'_>,
    theme: &MasterTheme,
) -> Result<SlideLayout> {
    let mut out = SlideLayout::default();
    let Some(layout) = parents.layout else {
        return Ok(out);
    };
    reader.ctx.theme = themed(&theme.theme, layout.root, parents);
    if let Some(n) = child(layout.root, "cSld") {
        out.name = n.attribute("name").unwrap_or_default().to_owned();
    }
    if let Some(master) = parents.master {
        reader.relationships = master.relationships.clone();
        out.background = background(reader, master.root, theme)?;
        if shows_master(layout.root) {
            out.objects = objects(reader, master.root, None)?;
        }
    }
    reader.relationships = layout.relationships.clone();
    out.background = background(reader, layout.root, theme)?.or(out.background);
    out.objects.extend(objects(reader, layout.root, None)?);
    Ok(out)
}

fn read_slide<'x>(
    reader: &mut BodyReader<'_, '_, 'x>,
    part: &str,
    relationships: Relationships,
    parents: &Parents<'x>,
    theme: &MasterTheme,
    out: &mut Slide,
    fonts: &mut HashMap<String, FontInfo>,
) -> Result<()> {
    let xml = reader.package.read_xml(part)?;
    let xml = xml.ok_or_else(|| Error::invalid(part, "the part is missing"))?;
    let doc = parse_xml(part, &xml, reader.limits)?;
    let root = doc.root_element();
    out.hidden = root.attribute("show").is_some_and(|v| !is_on(Some(v)));
    out.shows_layout = shows_master(root);
    if out.hidden {
        return Ok(());
    }
    font::describe(root, fonts);
    reader.ctx.theme = themed(&theme.theme, root, parents);
    reader.relationships = relationships;
    out.background = background(reader, root, theme)?;
    out.title = title(root);
    out.objects = objects(reader, root, Some(parents))?;
    Ok(())
}

/// The text of the title.
fn title(root: Node) -> Option<String> {
    let is_title = |n: &Node| matches!(n.attribute("type"), Some("title" | "ctrTitle"));
    let mut placeholders = root
        .descendants()
        .filter(|n| n.tag_name().name() == "ph" && is_title(n));
    let shape = placeholders.next()?.ancestors().nth(3)?;
    let texts = child(shape, "txBody")?.descendants();
    let mut out = String::new();
    for n in texts {
        match n.tag_name().name() {
            "t" => out.push_str(n.text().unwrap_or_default()),
            "p" | "br" if !out.is_empty() => out.push(' '),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    (!out.is_empty()).then_some(out)
}

/// Reads `p:bg`. The relationships are those of its part.
fn background(
    reader: &mut BodyReader,
    root: Node,
    theme: &MasterTheme,
) -> Result<Option<DrawingContent>> {
    let Some(n) = child(root, "cSld").and_then(|n| child(n, "bg")) else {
        return Ok(None);
    };
    let fill = match (child(n, "bgPr"), child(n, "bgRef")) {
        (Some(n), _) => reader.fill(n)?.flatten(),
        (None, Some(n)) => reader.background_style(n, &theme.relationships)?,
        (None, None) => None,
    };
    Ok(fill.map(Into::into))
}

/// The `p:ph` of an object.
fn placeholder<'a, 'i>(object: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let mut children = object.children().filter_map(|n| child(n, "nvPr"));
    child(children.next()?, "ph")
}

/// The kind of placeholder on a master that a kind follows.
fn general(kind: &str) -> &str {
    match kind {
        "ctrTitle" | "title" => "title",
        "dt" | "ftr" | "sldNum" | "hdr" | "sldImg" => kind,
        _ => "body",
    }
}

/// Finds the placeholder in `root` that one with this kind and index follows.
fn follow<'x>(root: Node<'x, 'x>, kind: Option<&str>, index: Option<&str>) -> Option<Node<'x, 'x>> {
    let tree = child(child(root, "cSld")?, "spTree")?;
    let shapes = tree.descendants().filter(Node::is_element);
    let found: Vec<_> = shapes
        .filter_map(|n| {
            let own = placeholder(n)?;
            let kind = own.attribute("type").unwrap_or("obj");
            Some((n, kind, own.attribute("idx").unwrap_or("0")))
        })
        .collect();
    let last = |fits: &dyn Fn(&str, &str) -> bool| {
        let mut found = found.iter().rev();
        found.find(|(_, kind, index)| fits(kind, index))
    };
    let own = kind.unwrap_or("obj");
    let at = index.unwrap_or("0");
    let same_index = |index: &str| index == at;
    let exact = match (kind, index) {
        (None, Some(_)) => last(&|_, index| same_index(index)),
        _ => last(&|kind, index| kind == own && same_index(index)),
    };
    let found = exact
        .or_else(|| last(&|kind, _| kind == own))
        .or_else(|| last(&|kind, index| general(kind) == general(own) && same_index(index)))
        // Such as the subtitle of a layout for another one, but not for a body.
        .or_else(|| last(&|kind, _| kind == general(own)));
    found.map(|(n, ..)| *n)
}

/// Whether an object has text that is visible or computed.
fn has_text(object: Node) -> bool {
    let text = child(object, "txBody");
    let mut parts = text.into_iter().flat_map(|n| n.descendants());
    parts.any(|n| match n.tag_name().name() {
        "t" => n.text().is_some_and(|text| !text.is_empty()),
        "fld" | "oMath" => true,
        _ => false,
    })
}

/// The element with the place and size of an object.
fn transform<'a, 'i>(object: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let inside = ["spPr", "grpSpPr"];
    let inside = inside
        .iter()
        .find_map(|name| child(child(object, name)?, "xfrm"));
    let transform = inside.or_else(|| child(object, "xfrm"))?;
    child(transform, "ext").and(Some(transform))
}

/// Reads the objects of a slide, or of a layout or master, of which slides show
/// no placeholders.
fn objects<'x>(
    reader: &mut BodyReader<'_, '_, 'x>,
    root: Node,
    parents: Option<&Parents<'x>>,
) -> Result<Vec<SlideObject>> {
    let mut out = Vec::new();
    let Some(tree) = child(root, "cSld").and_then(|n| child(n, "spTree")) else {
        return Ok(out);
    };
    for n in tree.children().filter(Node::is_element) {
        let object = match n.tag_name().name() {
            "AlternateContent" => alternative(n).and_then(|n| n.first_element_child()),
            "sp" | "pic" | "cxnSp" | "grpSp" | "graphicFrame" => Some(n),
            "contentPart" => {
                reader
                    .ctx
                    .unsupported("pptx.ink", "a drawing made with a pen was dropped");
                None
            }
            _ => None,
        };
        let Some(object) = object else { continue };
        out.extend(read_object(reader, object, parents)?);
    }
    let controls = child(root, "cSld").and_then(|n| child(n, "controls"));
    for n in controls.into_iter().flat_map(|n| n.children()) {
        let control = match n.tag_name().name() {
            "AlternateContent" => alternative(n).and_then(|n| n.first_element_child()),
            "control" => Some(n),
            _ => continue,
        };
        match control.and_then(|n| child(n, "pic")) {
            Some(picture) => out.extend(read_object(reader, picture, parents)?),
            None => reader.ctx.unsupported(
                "pptx.control",
                "a form control without a picture was dropped",
            ),
        }
    }
    Ok(out)
}

fn read_object<'x>(
    reader: &mut BodyReader<'_, '_, 'x>,
    object: Node,
    parents: Option<&Parents<'x>>,
) -> Result<Option<SlideObject>> {
    let properties = object.children().find_map(|n| child(n, "cNvPr"));
    let hidden = properties.and_then(|n| n.attribute("hidden"));
    if hidden.is_some_and(|v| is_on(Some(v))) {
        return Ok(None);
    }
    let own = placeholder(object);
    let is_shape = object.tag_name().name() == "sp";
    if own.is_some() && (parents.is_none() || is_shape && !has_text(object)) {
        return Ok(None);
    }

    let mut followed = Vec::new();
    let mut style = "otherStyle";
    // Only the object itself follows the placeholder, not what is inside it.
    let mut follows = own.is_some() && matches!(object.tag_name().name(), "sp" | "pic");
    if let (Some(own), Some(parents)) = (own, parents) {
        let mut kind = own.attribute("type");
        // An object that names neither its kind nor its place in the layout is free
        // text unless the layout has such a placeholder too.
        if kind.is_none() && own.attribute("idx").is_none() {
            let found = parents.layout.and_then(|p| follow(p.root, None, None));
            follows &= found.and_then(placeholder).is_some_and(|n| {
                let is_first = n.attribute("idx").is_none_or(|v| v == "0");
                is_first && general(n.attribute("type").unwrap_or("obj")) == "body"
            });
        }
        let index = own.attribute("idx").filter(|v| *v != "4294967295");
        for parent in [parents.layout, parents.master].into_iter().flatten() {
            let Some(node) = follow(parent.root, kind, index) else {
                continue;
            };
            followed.push((node, parent.relationships));
            // The layout knows the kind that the slide leaves out.
            kind = kind.or_else(|| placeholder(node)?.attribute("type"));
        }
        style = match general(kind.unwrap_or("obj")) {
            _ if !follows => style,
            "title" => "titleStyle",
            "body" => "bodyStyle",
            _ => "otherStyle",
        };
    }
    if let Some(slide) = &mut reader.slide {
        let master = parents.and_then(|parents| parents.master);
        let styles = master.and_then(|parent| child(parent.root, "txStyles"));
        let styles = styles.and_then(|n| child(n, style));
        let general = parents.and_then(|parents| parents.default_style);
        slide.styles = styles.into_iter().chain(general).collect();
        // The presentation has the style of free text, and the master that of
        // tables, as in LibreOffice's `PPTShape::addShape`.
        if !follows && object.tag_name().name() != "graphicFrame" {
            slide.styles.reverse();
        }
    }

    let nodes = [object].into_iter().chain(followed.iter().map(|(n, _)| *n));
    let placed = nodes.clone().find(|n| transform(*n).is_some());
    let transform = placed.and_then(transform);
    let number = |element, name| {
        let value = transform.and_then(|n| emu(child(n, element)?, name));
        value.unwrap_or_default()
    };
    let [x, y] = [number("off", "x"), number("off", "y")];
    let [width, height] = [number("ext", "cx"), number("ext", "cy")];

    let content = match object.tag_name().name() {
        "graphicFrame" => find(object, "graphicData").and_then(|n| n.first_element_child()),
        _ => Some(object),
    };
    let Some(content) = content else {
        return Ok(None);
    };
    if let Some(slide) = &mut reader.slide {
        slide.placeholders = if follows { followed } else { Vec::new() };
    }
    let content = reader.graphic(content, width, height, 0);
    if let Some(slide) = &mut reader.slide {
        slide.placeholders = Vec::new();
    }
    let mut drawing = Drawing::new(content?, width, height);
    if let Some(placed) = placed {
        turn(&mut drawing, placed);
    }
    let description = properties.and_then(|n| n.attribute("descr"));
    drawing.description = description.filter(|d| !d.is_empty()).map(Into::into);
    let click = properties.and_then(|n| child(n, "hlinkClick"));
    Ok(Some(SlideObject {
        x,
        y,
        drawing,
        link: click.and_then(|n| reader.click(n)).map(Arc::new),
        purpose: match own.and_then(|n| n.attribute("type")) {
            Some("title" | "ctrTitle") => Purpose::Title,
            Some("dt" | "ftr" | "hdr" | "sldNum") => Purpose::Margin,
            _ => Purpose::Content,
        },
    }))
}
