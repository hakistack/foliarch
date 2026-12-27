//! The tree of an HTML document.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use foliarch_core::{Error, Limits, Result};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tree_builder::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::{
    Attribute, LocalName, Namespace, ParseOpts, QualName, local_name, ns, parse_document,
};

/// Position of a node in its [`Document`].
pub(crate) type NodeId = usize;

/// The node that holds all others.
pub(crate) const ROOT: NodeId = 0;

pub(crate) enum Content {
    /// The document itself, comments and other nodes that nobody sees.
    Other,
    Text(String),
    Element(Box<Element>),
}

pub(crate) struct Element {
    pub name: QualName,
    pub attributes: Vec<Attribute>,
    /// Words of the attribute `class`.
    pub classes: Vec<String>,
}

impl Element {
    pub fn attribute(&self, name: &str) -> Option<&str> {
        let mut all = self.attributes.iter();
        let found = all.find(|a| a.name.ns == ns!() && *a.name.local == *name)?;
        Some(&found.value)
    }
}

pub(crate) struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub content: Content,
    /// Position among the children of the parent. It is only right once the document is
    /// complete.
    pub index: u32,
    /// How many nodes are around it, when it got its place.
    depth: u32,
}

pub(crate) struct Document {
    pub nodes: Vec<Node>,
    /// Whether the document asks for the behaviour of very old browsers.
    pub quirks: bool,
}

impl Document {
    /// Reads HTML as browsers do, so no text is refused for its form.
    pub fn parse(html: &str, limits: &Limits) -> Result<Self> {
        let sink = Sink {
            document: RefCell::new(Self {
                nodes: vec![Node {
                    parent: None,
                    children: Vec::new(),
                    content: Content::Other,
                    index: 0,
                    depth: 0,
                }],
                quirks: false,
            }),
            max_nodes: limits.max_xml_nodes as usize,
            max_depth: limits.max_xml_depth,
            exceeded: Cell::new(None),
        };
        let mut options = ParseOpts::default();
        // As scripts never run, `noscript` has its content.
        options.tree_builder.scripting_enabled = false;
        let mut parser = parse_document(sink, options);
        // In parts, so that a document that is too large or too deep ends early: the time for an
        // element grows with the number of those around it.
        let mut rest = html;
        while !rest.is_empty() && parser.tokenizer.sink.sink.exceeded.get().is_none() {
            let mut end = rest.len().min(1 << 14);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            let (part, after) = rest.split_at(end);
            parser.process(part.into());
            rest = after;
        }
        if let Some(limit) = parser.tokenizer.sink.sink.exceeded.get() {
            let max = match limit {
                "max_xml_nodes" => limits.max_xml_nodes.into(),
                _ => limits.max_xml_depth as u64,
            };
            return Err(Error::LimitExceeded { limit, max });
        }
        let mut document = parser.finish();
        document.number(limits)?;
        Ok(document)
    }

    /// Numbers siblings and checks how deep nodes are inside of others.
    fn number(&mut self, limits: &Limits) -> Result<()> {
        let mut open = vec![(ROOT, 0)];
        while let Some((id, depth)) = open.pop() {
            if depth > limits.max_xml_depth {
                return Err(Error::LimitExceeded {
                    limit: "max_xml_depth",
                    max: limits.max_xml_depth as u64,
                });
            }
            self.nodes[id].children.shrink_to_fit();
            for index in 0..self.nodes[id].children.len() {
                let child = self.nodes[id].children[index];
                self.nodes[child].index = index as u32;
                open.push((child, depth + 1));
            }
        }
        self.nodes.shrink_to_fit();
        Ok(())
    }

    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.nodes[id].content {
            Content::Element(element) => Some(element),
            _ => None,
        }
    }

    /// Name of an element of HTML.
    pub fn html_name(&self, id: NodeId) -> Option<&LocalName> {
        let element = self.element(id)?;
        (element.name.ns == ns!(html)).then_some(&element.name.local)
    }

    pub fn attribute(&self, id: NodeId, name: &str) -> Option<&str> {
        self.element(id)?.attribute(name)
    }

    /// The element `html`.
    pub fn root_element(&self) -> Option<NodeId> {
        let mut children = self.nodes[ROOT].children.iter().copied();
        children.find(|id| self.element(*id).is_some())
    }

    /// Every node below another one, in the order of the document.
    pub fn descendants(&self, id: NodeId) -> Descendants<'_> {
        Descendants {
            document: self,
            open: self.nodes[id].children.iter().rev().copied().collect(),
        }
    }

    /// All text below a node.
    pub fn text(&self, id: NodeId) -> String {
        let mut out = String::new();
        for id in self.descendants(id) {
            if let Content::Text(text) = &self.nodes[id].content {
                out.push_str(text);
            }
        }
        out
    }

    /// The nearest element before or after another one with the same parent.
    pub fn sibling(&self, id: NodeId, forwards: bool) -> Option<NodeId> {
        let node = &self.nodes[id];
        let all = &self.nodes[node.parent?].children;
        let is_element = |id: &&NodeId| self.element(**id).is_some();
        let index = node.index as usize;
        match forwards {
            true => all[index + 1..].iter().find(is_element).copied(),
            false => all[..index].iter().rev().find(is_element).copied(),
        }
    }

    /// Writes an element with its content as XML, for readers of SVG.
    pub fn to_xml(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.write_xml(id, true, &mut out);
        out
    }

    fn write_xml(&self, id: NodeId, is_outermost: bool, out: &mut String) {
        match &self.nodes[id].content {
            Content::Text(text) => escape(text, out),
            Content::Other => {}
            Content::Element(element) => {
                out.push('<');
                out.push_str(&element.name.local);
                if is_outermost {
                    out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
                    out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
                }
                for attribute in &element.attributes {
                    let name = &attribute.name;
                    let prefix = match name.ns {
                        ns!() => "",
                        ns!(xlink) => "xlink:",
                        ns!(xml) => "xml:",
                        _ => continue,
                    };
                    // HTML allows names that XML does not.
                    let is_name = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
                    if &*name.local == "xmlns" || !name.local.chars().all(is_name) {
                        continue;
                    }
                    out.push(' ');
                    out.push_str(prefix);
                    out.push_str(&name.local);
                    out.push_str("=\"");
                    escape(&attribute.value, out);
                    out.push('"');
                }
                out.push('>');
                for child in &self.nodes[id].children {
                    self.write_xml(*child, false, out);
                }
                out.push_str("</");
                out.push_str(&element.name.local);
                out.push('>');
            }
        }
    }
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML has no other control characters.
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            _ => out.push(c),
        }
    }
}

pub(crate) struct Descendants<'a> {
    document: &'a Document,
    open: Vec<NodeId>,
}

impl Iterator for Descendants<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let id = self.open.pop()?;
        let children = self.document.nodes[id].children.iter();
        self.open.extend(children.rev());
        Some(id)
    }
}

/// What html5ever builds the tree with.
struct Sink {
    document: RefCell<Document>,
    max_nodes: usize,
    max_depth: usize,
    /// Which limit the document exceeds.
    exceeded: Cell<Option<&'static str>>,
}

impl Sink {
    fn add(&self, content: Content) -> NodeId {
        let nodes = &mut self.document.borrow_mut().nodes;
        if nodes.len() >= self.max_nodes {
            self.exceeded.set(Some("max_xml_nodes"));
        }
        nodes.push(Node {
            parent: None,
            children: Vec::new(),
            content,
            index: 0,
            depth: 0,
        });
        nodes.len() - 1
    }

    fn insert(&self, parent: NodeId, index: usize, child: NodeOrText<NodeId>) {
        let id = match child {
            NodeOrText::AppendNode(id) => {
                self.remove_from_parent(&id);
                id
            }
            NodeOrText::AppendText(text) => {
                let mut document = self.document.borrow_mut();
                let nodes = &mut document.nodes;
                let before = index.checked_sub(1).map(|i| nodes[parent].children[i]);
                if let Some(before) = before
                    && let Content::Text(own) = &mut nodes[before].content
                {
                    own.push_str(&text);
                    return;
                }
                drop(document);
                self.add(Content::Text(text.into()))
            }
        };
        let nodes = &mut self.document.borrow_mut().nodes;
        let depth = nodes[parent].depth + 1;
        if depth as usize > self.max_depth {
            self.exceeded.set(Some("max_xml_depth"));
        }
        nodes[id].depth = depth;
        nodes[id].parent = Some(parent);
        let children = &mut nodes[parent].children;
        children.insert(index.min(children.len()), id);
    }
}

/// A name that outlives the borrow of its element.
#[derive(Debug)]
struct OwnName(QualName);

impl ElemName for OwnName {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }

    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

impl TreeSink for Sink {
    type Handle = NodeId;
    type Output = Document;
    type ElemName<'a> = OwnName;

    fn finish(self) -> Document {
        self.document.into_inner()
    }

    fn parse_error(&self, _: Cow<'static, str>) {}

    fn get_document(&self) -> NodeId {
        ROOT
    }

    fn elem_name<'a>(&'a self, target: &'a NodeId) -> OwnName {
        OwnName(match self.document.borrow().element(*target) {
            Some(element) => element.name.clone(),
            None => QualName::new(None, ns!(), local_name!("")),
        })
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _: ElementFlags) -> NodeId {
        let class = attrs.iter().find(|a| a.name.local == local_name!("class"));
        let classes = class.map(|a| a.value.split_ascii_whitespace().map(str::to_owned));
        let classes = classes.into_iter().flatten().collect();
        self.add(Content::Element(Box::new(Element {
            name,
            attributes: attrs,
            classes,
        })))
    }

    fn create_comment(&self, _: StrTendril) -> NodeId {
        self.add(Content::Other)
    }

    fn create_pi(&self, _: StrTendril, _: StrTendril) -> NodeId {
        self.add(Content::Other)
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        let end = self.document.borrow().nodes[*parent].children.len();
        self.insert(*parent, end, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        let has_parent = self.document.borrow().nodes[*element].parent.is_some();
        match has_parent {
            true => self.append_before_sibling(element, child),
            false => self.append(prev_element, child),
        }
    }

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    fn get_template_contents(&self, target: &NodeId) -> NodeId {
        // The style sheet of browsers hides the element, and so its content.
        *target
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.document.borrow_mut().quirks = mode == QuirksMode::Quirks;
    }

    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        let place = {
            let nodes = &self.document.borrow().nodes;
            nodes[*sibling].parent.and_then(|parent| {
                // It is one of the last ones.
                Some((
                    parent,
                    nodes[parent]
                        .children
                        .iter()
                        .rposition(|id| id == sibling)?,
                ))
            })
        };
        if let Some((parent, index)) = place {
            self.insert(parent, index, new_node);
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        let nodes = &mut self.document.borrow_mut().nodes;
        let Content::Element(element) = &mut nodes[*target].content else {
            return;
        };
        for new in attrs {
            if !element.attributes.iter().any(|own| own.name == new.name) {
                if new.name.local == local_name!("class") {
                    let words = new.value.split_ascii_whitespace();
                    element.classes = words.map(str::to_owned).collect();
                }
                element.attributes.push(new);
            }
        }
    }

    fn remove_from_parent(&self, target: &NodeId) {
        let nodes = &mut self.document.borrow_mut().nodes;
        if let Some(parent) = nodes[*target].parent.take() {
            nodes[parent].children.retain(|id| id != target);
        }
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        let nodes = &mut self.document.borrow_mut().nodes;
        let children = std::mem::take(&mut nodes[*node].children);
        for child in &children {
            nodes[*child].parent = Some(*new_parent);
        }
        nodes[*new_parent].children.extend(children);
    }
}
