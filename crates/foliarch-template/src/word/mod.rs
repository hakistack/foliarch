//! Word documents as templates.
//!
//! Whoever writes the template does so in Word: `{{ customer.name }}` writes a value, and
//! `{{ for line in lines }}` … `{{ end }}` repeats rows, paragraphs or words. The result is a
//! Word document again, with the styles, pictures, headers and page setup of the template.

mod compose;
mod finish;
mod picture;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use foliarch_core::{Error, Limits, Result, TemplateProblem};
use foliarch_package::{Package, normalize, parse_xml, rewrite};
use roxmltree::Node;
use scribra::Capabilities;

use self::compose::{Composed, Surroundings, compose};
use self::finish::{Numbers, finish};
use self::picture::Pictures;
use crate::{MAX_OUTPUT, Model, Sources, Templates, hinted, problems, with_clock};

/// These signs, which no document has, are around what gets an identifier or a size.
const MARKS: [char; 2] = ['\u{fdd0}', '\u{fdd1}'];

/// This one stands where a paragraph or a row was left out.
const GAP: char = '\u{fdd2}';

const WORD: [&str; 2] = [
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "http://purl.oclc.org/ooxml/wordprocessingml/main",
];
const MATH: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/math",
    "http://purl.oclc.org/ooxml/officeDocument/math",
];
const RELATIONS: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];
const NO_RELATIONS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
    <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"></Relationships>";

const TYPES: &str = "[Content_Types].xml";
const MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const TEMPLATE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml";

fn is_word(node: Node, name: &str) -> bool {
    let own = node.tag_name();
    own.name() == name && own.namespace().is_some_and(|own| WORD.contains(&own))
}

fn is_math(node: Node) -> bool {
    let own = node.tag_name().namespace();
    own.is_some_and(|own| MATH.contains(&own))
}

/// A compiled Word document, which can be filled many times and by many threads at once.
///
/// Problems have the number of the paragraph as their line, counted in the document, its
/// header or its footer.
#[derive(Clone)]
pub struct WordTemplate(Arc<Compiled>);

struct Compiled {
    name: String,
    file: Vec<u8>,
    sources: Sources,
    parts: Vec<Part>,
    /// Parts that are the same in every document.
    fixed: BTreeMap<String, Vec<u8>>,
    types: String,
    is_strict: bool,
    limits: Limits,
    /// Start of the names of what is added, which nothing in the file has. A document that was
    /// filled before has some already.
    prefix: String,
}

/// A part with tags.
struct Part {
    name: String,
    composed: Composed,
    template: scribra::Template,
    /// Prefix of the elements of Word.
    prefix: String,
    relations: Option<Relations>,
}

/// What a part refers to.
struct Relations {
    /// Name of the part that says it.
    name: String,
    xml: String,
}

struct Relation {
    id: String,
    /// The last word of its kind, such as `header`.
    kind: String,
    target: String,
    is_external: bool,
}

impl std::fmt::Debug for WordTemplate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WordTemplate")
            .field("name", &self.0.name)
            .finish_non_exhaustive()
    }
}

/// Reads what a part refers to, and where that is written.
fn relations(package: &mut Package, part: &str) -> Result<(String, Option<String>, Vec<Relation>)> {
    let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
    let name = normalize(&format!("{folder}/_rels/{file}.rels"));
    let Some(xml) = package.read_xml(&name)? else {
        return Ok((name, None, Vec::new()));
    };
    let parsed = parse_xml(&name, &xml, package.limits())?;
    let read = |node: Node| {
        let target = node.attribute("Target")?;
        let is_external = node.attribute("TargetMode") == Some("External");
        Some(Relation {
            id: node.attribute("Id")?.to_owned(),
            kind: node.attribute("Type")?.rsplit('/').next()?.to_owned(),
            target: match (is_external, target.strip_prefix('/')) {
                (true, _) => target.to_owned(),
                (_, Some(target)) => normalize(target),
                _ => normalize(&format!("{folder}/{target}")),
            },
            is_external,
        })
    };
    let all = parsed.root_element().children().filter_map(read).collect();
    Ok((name, Some(xml), all))
}

impl Templates {
    /// Reads and compiles a Word document by its name in the sources.
    ///
    /// # Errors
    ///
    /// Fails if the document is missing or damaged, or one of its tags is wrong.
    pub fn load_word(&self, name: &str) -> Result<WordTemplate> {
        let max = self.limits.max_input_bytes;
        let file = self
            .sources
            .read(name, max)
            .map_err(|message| crate::unreadable(name, &message))?;
        self.compile_word(name, &file)
    }

    /// Compiles a Word document (DOCX or DOTX), with a name for messages.
    ///
    /// # Errors
    ///
    /// Fails if the document is damaged or one of its tags is wrong.
    pub fn compile_word(&self, name: &str, file: &[u8]) -> Result<WordTemplate> {
        let limits = &self.limits;
        let mut package = Package::open(file, limits)?;
        let (_, _, root) = relations(&mut package, "")?;
        let of_kind = |all: &[Relation], kind: &str| -> Vec<String> {
            let own = all
                .iter()
                .filter(|own| own.kind == kind && !own.is_external);
            own.map(|own| own.target.clone()).collect()
        };
        let main = of_kind(&root, "officeDocument").into_iter().next();
        let main = main.ok_or_else(|| Error::invalid(name, "it is not a Word document"))?;
        let types = package.read_xml(TYPES)?;
        let types = types.ok_or_else(|| Error::invalid(TYPES, "the part is missing"))?;
        if !types.contains(MAIN) && !types.contains(TEMPLATE) {
            let message = "it is not a Word document without macros; save it as .docx or .dotx";
            return Err(Error::invalid(name, message));
        }
        let types = types.replace(TEMPLATE, MAIN);

        let mut out = Compiled {
            name: name.to_owned(),
            file: file.to_vec(),
            sources: self.sources.clone(),
            parts: Vec::new(),
            fixed: BTreeMap::new(),
            types,
            is_strict: false,
            limits: limits.clone(),
            prefix: String::new(),
        };
        let mut found = Vec::new();
        let (_, _, own) = relations(&mut package, &main)?;
        let mut names = vec![main];
        for kind in ["header", "footer", "footnotes", "endnotes"] {
            names.extend(of_kind(&own, kind));
        }
        names.extend(of_kind(&root, "core-properties"));
        for (index, part) in names.into_iter().enumerate() {
            let Some(xml) = package.read_xml(&part)? else {
                continue;
            };
            let parsed = parse_xml(&part, &xml, limits)?;
            let is_strict = parsed.root_element().tag_name().namespace() == Some(WORD[1]);
            out.is_strict |= index == 0 && is_strict;
            self.part(
                &mut out,
                &mut package,
                &part,
                (&xml, parsed.root()),
                &mut found,
            )?;
        }
        // Comments are for those who write the template.
        for kind in [
            "comments",
            "commentsExtended",
            "commentsIds",
            "commentsExtensible",
        ] {
            for part in of_kind(&own, kind) {
                if let Some(xml) = package.read_xml(&part)? {
                    let parsed = parse_xml(&part, &xml, limits)?;
                    let root = parsed.root_element();
                    let start = root
                        .first_child()
                        .map_or(root.range().end, |n| n.range().start);
                    let name = xml[root.range()].trim_start_matches('<');
                    let end = name.find([' ', '>', '/', '\n', '\r', '\t']);
                    let mut empty = xml[..start].to_owned();
                    if root.has_children() {
                        let _ = write!(empty, "</{}>", &name[..end.unwrap_or(name.len())]);
                    }
                    out.fixed.insert(part, empty.into_bytes());
                }
            }
        }
        let relations = out.parts.iter().filter_map(|own| own.relations.as_ref());
        let relations: Vec<_> = relations.map(|own| &*own.xml).collect();
        let is_free = |own: &String| !relations.iter().any(|xml| xml.contains(&**own));
        let more = (2..).map(|number| format!("folio{number}x"));
        let mut prefixes = std::iter::once("folio".to_owned()).chain(more);
        out.prefix = prefixes.find(is_free).unwrap_or_default();
        match found.is_empty() {
            true => Ok(WordTemplate(Arc::new(out))),
            false => Err(Error::Template(found)),
        }
    }

    fn part(
        &self,
        out: &mut Compiled,
        package: &mut Package,
        part: &str,
        (xml, root): (&str, Node),
        found: &mut Vec<TemplateProblem>,
    ) -> Result<()> {
        let engine = self.word_engine();
        let file = match out.parts.is_empty() && found.is_empty() {
            true => out.name.clone(),
            false => {
                let own = part.rsplit('/').next().unwrap_or(part);
                format!("{} ({})", out.name, own.trim_end_matches(".xml"))
            }
        };
        let (relations_name, relations, targets) = relations(package, part)?;
        let links = targets.into_iter().filter(|own| own.is_external);
        let links: HashMap<_, _> = links.map(|own| (own.id, own.target)).collect();
        let around = Surroundings {
            engine,
            file: &file,
            links: &links,
        };
        let Some(composed) = compose(xml, root, &around, found) else {
            return Ok(());
        };
        let template = match engine.compile_named(&file, &composed.text) {
            Ok(template) => template,
            Err(error) => {
                let place = |at: usize, code: &str, message: &str| {
                    composed.problem(&file, at, code, message)
                };
                if let Error::Template(own) = problems(&error, place) {
                    found.extend(own);
                }
                return Ok(());
            }
        };
        let prefix = root.descendants().find(|n| {
            n.tag_name()
                .namespace()
                .is_some_and(|own| WORD.contains(&own))
        });
        let prefix = prefix.map_or("", |n| {
            let name = xml[n.range()].trim_start_matches('<');
            &name[..name.find(n.tag_name().name()).unwrap_or(0)]
        });
        out.parts.push(Part {
            name: part.to_owned(),
            composed,
            template,
            prefix: prefix.to_owned(),
            relations: Some(Relations {
                name: relations_name,
                xml: relations.unwrap_or_else(|| NO_RELATIONS.to_owned()),
            }),
        });
        Ok(())
    }

    fn word_engine(&self) -> &scribra::Engine {
        self.word_engine.get_or_init(|| {
            let builder = self.builder(Capabilities {
                include: false,
                clock: self.now.is_some(),
                raw_html: false,
            });
            let mut options = self.options();
            // Values are text, whatever they contain, and keep their lines.
            options.auto_escape = true;
            options.markup_functions = Arc::from([]);
            options.auto_indent = false;
            picture::functions(builder.options(options)).build()
        })
    }
}

impl WordTemplate {
    /// Fills the template and returns a Word document (DOCX).
    ///
    /// # Errors
    ///
    /// Fails if the data does not fit the template.
    pub fn render(&self, data: &Model) -> Result<Vec<u8>> {
        with_clock(data, || self.fill(data))
    }

    fn fill(&self, data: &Model) -> Result<Vec<u8>> {
        let own = &*self.0;
        let mut out = own.fixed.clone();
        let mut numbers = Numbers::default();
        let mut pictures = Pictures::new(&own.sources, &own.prefix);
        let mut length = 0;
        for part in &own.parts {
            let filled = part.template.render_value(&data.value).map_err(|error| {
                let file = part.template.page().source.name();
                let place = |at: usize, code: &str, message: &str| {
                    part.composed.problem(file, at, code, message)
                };
                hinted(problems(&error, place), data)
            })?;
            length += filled.len();
            if length > MAX_OUTPUT {
                return Err(Error::LimitExceeded {
                    limit: "max_output_bytes",
                    max: MAX_OUTPUT as u64,
                });
            }
            let mut added = Added {
                prefix: &own.prefix,
                all: Vec::new(),
                numbers: HashMap::new(),
            };
            let mut resolve = |mark: &str| added.resolve(mark, &mut pictures);
            let xml = finish(&filled, &part.prefix, &mut numbers, &mut resolve);
            let xml = xml.map_err(|message| {
                Error::Template(vec![TemplateProblem {
                    file: String::new(),
                    line: 0,
                    column: 0,
                    code: "template.word".into(),
                    message,
                }])
            })?;
            out.insert(part.name.clone(), xml.into_bytes());
            if let (Some(relations), false) = (&part.relations, added.all.is_empty()) {
                let xml = added.write(&relations.xml, &part.name, own.is_strict);
                out.insert(relations.name.clone(), xml.into_bytes());
            }
        }
        out.insert(TYPES.into(), pictures.types(&own.types).into_bytes());
        for (name, data) in pictures.into_files() {
            out.insert(name, data);
        }
        rewrite(&own.file, &out, &own.limits)
    }

    /// The name that the template was compiled with.
    pub fn name(&self) -> &str {
        &self.0.name
    }
}

/// What a part refers to besides what it did in the template.
struct Added<'t> {
    /// Start of the identifiers.
    prefix: &'t str,
    /// Identifiers by what they stand for: the name of a picture, or the address of a link.
    all: Vec<(String, bool)>,
    numbers: HashMap<(String, bool), usize>,
}

impl Added<'_> {
    fn id(&mut self, target: String, is_link: bool) -> String {
        let all = &mut self.all;
        let number = self
            .numbers
            .entry((target.clone(), is_link))
            .or_insert_with(|| {
                all.push((target, is_link));
                all.len()
            });
        format!("{}{number}", self.prefix)
    }

    /// The value of an attribute that a mark stands for.
    fn resolve(&mut self, mark: &str, pictures: &mut Pictures) -> Result<String, String> {
        let (kind, rest) = mark.split_once(':').ok_or("the result has a wrong mark")?;
        Ok(match kind {
            "link" => {
                let address = link(rest)?;
                self.id(address, true)
            }
            "picture" => {
                let name = pictures.get(rest)?.name.clone();
                self.id(name, false)
            }
            _ => {
                let mut parts = rest.splitn(3, ':');
                let mut side = || parts.next()?.parse::<u32>().ok();
                let (width, height) = (side().unwrap_or(0), side().unwrap_or(0));
                let picture = pictures.get(parts.next().unwrap_or_default())?;
                let [width, height] = picture.fitted([width, height]);
                if kind == "width" { width } else { height }.to_string()
            }
        })
    }

    /// Adds everything to the part that says what another one refers to.
    fn write(&self, xml: &str, part: &str, is_strict: bool) -> String {
        let folder = part.matches('/').count();
        let mut own = String::new();
        for (index, (target, is_link)) in self.all.iter().enumerate() {
            let kind = if *is_link { "hyperlink" } else { "image" };
            let (up, mode) = match is_link {
                true => (String::new(), " TargetMode=\"External\""),
                false => ("../".repeat(folder), ""),
            };
            let _ = write!(
                own,
                "<Relationship Id=\"{}{}\" Type=\"{}/{kind}\" Target=\"{up}{}\"{mode}/>",
                self.prefix,
                index + 1,
                RELATIONS[usize::from(is_strict)],
                picture::attribute(target),
            );
        }
        // The end tag can have a prefix, and an element without content has none.
        match xml.rfind("</") {
            Some(end) => format!("{}{own}{}", &xml[..end], &xml[end..]),
            None => NO_RELATIONS.replace("></", &format!(">{own}</")),
        }
    }
}

/// Checks the address of a link, which can come from the data.
fn link(address: &str) -> Result<String, String> {
    let address: String = address.trim().chars().filter(|c| !c.is_control()).collect();
    let scheme = address
        .split_once(':')
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    match scheme.as_deref() {
        Some("http" | "https" | "mailto" | "tel") => Ok(address.replace(' ', "%20")),
        _ => Err(format!(
            "the address `{address}` of a link has to start with http, https, mailto or tel"
        )),
    }
}
