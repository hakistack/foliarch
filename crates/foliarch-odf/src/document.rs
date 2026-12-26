//! Import of text documents.

use std::collections::HashMap;

use foliarch_core::sheet::Surroundings;
use foliarch_core::word::{
    Hyphenation, LineNumberRestart, LineNumbers, PageEndHyphen, RunProps, Settings, Style,
    StyleKind, WordDocument,
};
use foliarch_core::{Diagnostics, Error, Limits, Result, Twips};
use foliarch_package::parse_xml;
use roxmltree::Node;

use crate::body::Reader;
use crate::graphic::Files;
use crate::paragraph::common;
use crate::style::{Styles, lists};
use crate::xml::{child, get, is, length, number};
use crate::{CONTENT, META, STYLES, metadata, open, optional};

pub(crate) const SETTINGS: &str = "settings.xml";

/// Settings of LibreOffice in a document that the reader itself needs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rules {
    /// Show the document as if all changes had been accepted.
    pub accepts_changes: bool,
    /// Space below the last paragraph of a cell and of a header counts.
    pub space_in_cells: bool,
    pub space_in_headers: bool,
    /// Space above the first paragraph of a page, a cell or a frame counts.
    pub space_at_start: bool,
    /// Indents of the first lines of paragraphs do not count in lists.
    pub lists_set_first_lines: bool,
    /// Rows stay with the next one if their first paragraph does.
    pub rows_keep: bool,
    /// Endnotes follow the text instead of starting a page.
    pub continuous_endnotes: bool,
    /// Tab stops count from the indent of the paragraph.
    pub tabs_from_indent: bool,
    /// Headings get numbers by their level, whatever their style.
    pub levels_yield_numbers: bool,
    /// The text of a note follows its number without a gap.
    pub notes_have_no_gap: bool,
    pub page_fills: PageFills,
}

/// How far the backgrounds of pages reach that do not say it themselves.
#[derive(Clone, Copy, Debug)]
pub(crate) enum PageFills {
    /// To the edges of the paper.
    Whole,
    /// The same, except for a picture that does not repeat.
    PicturesInside,
    /// To the margins.
    Inside,
}

/// The program that wrote a document.
pub(crate) fn generator<'d>(meta: Node<'d, '_>) -> &'d str {
    let own = child(meta, "office:meta").and_then(|n| child(n, "meta:generator")?.text());
    own.unwrap_or_default().trim()
}

/// The version of the program that wrote a document.
fn version(generator: &str) -> (u32, u32) {
    let version = generator.split('/').nth(1).unwrap_or_default();
    let mut numbers = version
        .split(|c: char| !c.is_ascii_digit())
        .map(str::parse::<u32>);
    let mut next = || numbers.next().and_then(Result::ok).unwrap_or_default();
    (next(), next())
}

/// `PageStyleContext::FillPropertySet`: a guess by the version of the program.
fn page_fills(generator: &str) -> PageFills {
    let is_known = generator.starts_with("LibreOffice") || generator.starts_with("Collabora");
    match version(generator) {
        (0, 0) => PageFills::Whole,
        version if is_known && version >= (7, 0) => PageFills::Whole,
        version if is_known && version >= (6, 3) => PageFills::PicturesInside,
        _ if is_known || generator.contains("Office") => PageFills::Inside,
        _ => PageFills::Whole,
    }
}

/// Whether the program that wrote a document meant the left side by the start
/// of a line (`SvXMLImportPropertyMapper::importXML`, tdf#37128).
pub(crate) fn is_before_start(generator: &str) -> bool {
    let version = version(generator);
    match generator {
        _ if version == (0, 0) => false,
        _ if generator.starts_with("LibreOffice") || generator.starts_with("Collabora") => {
            version < (26, 2)
        }
        _ if generator.contains("OpenOffice") => version < (4, 0),
        _ => generator.starts_with("StarOffice"),
    }
}

/// Whether a program wrote the angles of gradients in tenths of a degree
/// without a unit. `root` has the version of the format
/// (`XMLGradientStyleImport::importXML`, tdf#89475).
pub(crate) fn has_tenths(root: Node, generator: &str) -> bool {
    let is_known = generator.starts_with("LibreOffice") || generator.starts_with("Collabora");
    let is_old = is_known && version(generator) < (7, 0)
        || generator.contains("OpenOffice")
        || generator.starts_with("StarOffice");
    let format = get(root, "office:version").unwrap_or_default();
    format < "1.2" || format == "1.2" && is_old
}

/// Reads an ODT file, or one in a single XML file. `accept_changes` shows it as
/// if all tracked changes had been accepted.
///
/// # Errors
///
/// Fails if the document is encrypted, damaged beyond use or exceeds a limit.
pub fn import_odt(
    bytes: &[u8],
    limits: &Limits,
    accept_changes: bool,
) -> Result<(WordDocument, Diagnostics)> {
    let mut parts = open(bytes, limits)?;
    let content = parse_xml(CONTENT, &parts.content, limits)?;
    let content = content.root_element();
    let mut diagnostics = Diagnostics::default();
    let own_settings = match &mut parts.package {
        Some(package) => package.read_xml(SETTINGS).ok().flatten(),
        None => None,
    };
    let styles = optional(STYLES, parts.styles.as_deref(), limits, &mut diagnostics)?;
    let meta = optional(META, parts.meta.as_deref(), limits, &mut diagnostics)?;
    let own_settings = optional(SETTINGS, own_settings.as_deref(), limits, &mut diagnostics)?;
    // A single file has everything in one root.
    let shared = styles.as_ref().map_or(content, |doc| doc.root_element());
    let meta = meta.as_ref().map_or(content, |doc| doc.root_element());
    let setting_root = own_settings
        .as_ref()
        .map_or(content, |doc| doc.root_element());
    let body = child(content, "office:body");
    let text = body.and_then(|n| child(n, "office:text"));
    let text = text.ok_or_else(|| Error::invalid(CONTENT, "not a text document"))?;

    const SHARED: &[&str] = &["office:font-face-decls", "office:styles"];
    const OWN: &[&str] = &["office:font-face-decls", "office:automatic-styles"];
    const MASTERS: &[&str] = &["office:automatic-styles", "office:master-styles"];
    let mut master_styles = Styles::read(lists(shared, SHARED).chain(lists(shared, MASTERS)));
    let mut body_styles = Styles::read(lists(shared, SHARED).chain(lists(content, OWN)));
    let generator = generator(meta);
    for styles in [&mut master_styles, &mut body_styles] {
        styles.start_is_left = is_before_start(generator);
        styles.angles_in_tenths = has_tenths(content, generator);
    }

    let mut base = RunProps {
        font: Some("Liberation Serif".to_owned()),
        size: Some(Twips(240)),
        ..Default::default()
    };
    base.overlay(&body_styles.run_props(&body_styles.chain("paragraph", None)));
    let mut metadata = child(meta, "office:meta").map(metadata).unwrap_or_default();
    if metadata.language.is_none() {
        metadata.language.clone_from(&base.language);
    }
    let (mut settings, mut rules) = settings(setting_root);
    rules.accepts_changes |= accept_changes;
    rules.page_fills = page_fills(generator);
    let usual = child(shared, "office:styles").or_else(|| child(content, "office:styles"));
    let usual = usual.into_iter().flat_map(|n| n.children());
    let numbering = usual
        .clone()
        .find(|n| is(*n, "text:linenumbering-configuration"));
    let distance = body_styles
        .chain("paragraph", None)
        .get("style:paragraph-properties", "style:tab-stop-distance");
    let distance = distance.and_then(length).filter(|v| *v > Twips::ZERO);
    settings.default_tab = distance.unwrap_or(settings.default_tab);
    let hyphenates = |n: Node| get(n, "fo:hyphenate") == Some("true");
    let all = lists(shared, &SHARED[1..]).chain(lists(content, &OWN[1..]));
    if all.flat_map(|n| n.descendants()).any(hyphenates) {
        settings.hyphenation = Some(Hyphenation {
            zone: Twips::ZERO,
            max_lines: 0,
            skip_capitals: false,
            at_page_end: PageEndHyphen::Allowed,
        });
    }

    let mut model = WordDocument {
        fonts: Styles::font_info(lists(shared, &OWN[..1]).chain(lists(content, &OWN[..1]))),
        settings,
        ..Default::default()
    };
    model.styles.default_run = base.clone();
    for (name, chain) in body_styles.all("paragraph") {
        if common(&chain).is_none_or(|n| get(n, "style:name") != Some(name)) {
            continue;
        }
        let mut run = base.clone();
        run.overlay(&body_styles.run_props(&chain));
        let display = chain
            .styles
            .first()
            .and_then(|n| get(*n, "style:display-name"));
        let style = Style {
            kind: StyleKind::Paragraph,
            name: display.unwrap_or(name).to_owned(),
            based_on: None,
            paragraph: Default::default(),
            run,
            table: Default::default(),
            regions: Vec::new(),
        };
        model.styles.by_id.insert(name.to_owned(), style);
    }

    let around = Surroundings::default();
    let mut reader = Reader::new(
        [&body_styles, &master_styles],
        base,
        rules,
        Files::new(parts.package, limits),
        &around,
        metadata.title.as_deref(),
        &mut diagnostics,
    );
    reader.line_numbers = numbering.and_then(line_numbers);
    let sections = reader.document(text)?;
    let found = reader.finish();
    model.lists = found.lists;
    model.bullets = found.bullets;
    model.notes = found.notes;
    model.change_authors = found.change_authors;
    model.settings.even_and_odd_headers = found.has_even_headers;
    model.settings.mirror_margins = found.mirrors_margins;
    model.page_objects = found.page_objects;
    model.sections = sections;
    model.metadata = metadata;
    Ok((model, diagnostics))
}

fn line_numbers(n: Node) -> Option<LineNumbers> {
    if get(n, "text:number-lines") == Some("false") {
        return None;
    }
    let every = number(n, "text:increment").unwrap_or(5);
    (every > 0).then(|| LineNumbers {
        every,
        start: 1,
        distance: get(n, "text:offset").and_then(length).unwrap_or(Twips(283)),
        restart: match get(n, "text:restart-on-page") {
            Some("true") => LineNumberRestart::Page,
            _ => LineNumberRestart::Never,
        },
    })
}

/// The settings of OpenOffice.org and its successors by their names. Other
/// programs, such as Lotus Symphony, use the same names with other meanings.
pub(crate) fn items<'d>(root: Node<'d, '_>) -> HashMap<&'d str, &'d str> {
    let all = child(root, "office:settings").into_iter();
    all.flat_map(|n| n.children())
        .filter(|n| get(*n, "config:name").is_some_and(|name| name.starts_with("ooo:")))
        .flat_map(|n| n.descendants())
        .filter(|n| n.tag_name().name() == "config-item")
        .filter_map(|n| {
            let name = n.attributes().find(|a| a.name() == "name")?;
            Some((name.value(), n.text().unwrap_or_default().trim()))
        })
        .collect()
}

/// Reads the settings that LibreOffice stores. For some that are missing, it
/// follows the version that did not have them yet
/// (`SwXMLImport::SetConfigurationSettings`).
fn settings(root: Node) -> (Settings, Rules) {
    let items = items(root);
    let is_on = |name: &str, usual: bool| items.get(name).map_or(usual, |value| *value == "true");
    let is_new = !child(root, "office:settings").is_some_and(|n| {
        let mut names = n.children().filter_map(|n| get(n, "config:name"));
        names.any(|name| name == "ooo:configuration-settings")
    });
    let tabs_from_indent = is_on("TabsRelativeToIndent", true);
    let settings = Settings {
        compatibility_mode: 14,
        default_tab: Twips(709),
        tabs_from_indent,
        tabs_end_with_line: !is_on("TabOverMargin", false) && !is_on("TabOverSpacing", false),
        no_leading: !is_on("AddExternalLeading", is_new)
            || is_on("UnxForceZeroExtLeading", !is_new),
        word_lines: false,
        add_paragraph_spacing: is_on("AddParaTableSpacing", true),
        no_justify_before_break: is_on("DoNotJustifyLinesWithManualBreak", false),
        keep_floating_tables: true,
        ..Default::default()
    };
    let rules = Rules {
        accepts_changes: !is_on("ShowRedlineChanges", true),
        space_in_cells: is_on("AddParaSpacingToTableCells", is_new),
        space_in_headers: is_on("HeaderSpacingBelowLastPara", false),
        space_at_start: is_on("AddParaTableSpacingAtStart", true),
        lists_set_first_lines: is_on("IgnoreFirstLineIndentInNumbering", false),
        rows_keep: is_on("TableRowKeep", false),
        continuous_endnotes: is_on("ContinuousEndnotes", false),
        tabs_from_indent,
        levels_yield_numbers: is_on("OutlineLevelYieldsNumbering", false),
        notes_have_no_gap: is_on("NoGapAfterNoteNumber", false),
        page_fills: PageFills::Whole,
    };
    (settings, rules)
}
