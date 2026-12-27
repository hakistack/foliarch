//! Matches selectors with elements of a [`Document`].

use std::fmt;

use cssparser::{ParseError, ToCss, serialize_identifier, serialize_string};
use html5ever::{LocalName, Namespace, ns};
use precomputed_hash::PrecomputedHash;
use selectors::attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint};
use selectors::bloom::BloomFilter;
use selectors::context::{
    MatchingContext, MatchingForInvalidation, MatchingMode, NeedsSelectorFlags, QuirksMode,
    SelectorCaches,
};
use selectors::matching::{ElementSelectorFlags, matches_selector};
use selectors::parser::{
    Component, NonTSPseudoClass, ParseRelative, Selector, SelectorList, SelectorParseErrorKind,
};
use selectors::{OpaqueElement, SelectorImpl};

use crate::dom::{Content, Document, NodeId};

/// The kinds of names in selectors.
#[derive(Clone, Debug)]
pub(crate) struct Kinds;

impl SelectorImpl for Kinds {
    type ExtraMatchingData<'a> = ();
    type AttrValue = Value;
    type Identifier = Name;
    type LocalName = Name;
    type NamespaceUrl = Namespace;
    type NamespacePrefix = Name;
    type BorrowedNamespaceUrl = Namespace;
    type BorrowedLocalName = Name;
    type NonTSPseudoClass = PseudoClass;
    type PseudoElement = PseudoElement;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Name(pub LocalName);

impl From<&str> for Name {
    fn from(name: &str) -> Self {
        Self(name.into())
    }
}

impl PrecomputedHash for Name {
    fn precomputed_hash(&self) -> u32 {
        self.0.precomputed_hash()
    }
}

impl ToCss for Name {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        serialize_identifier(&self.0, dest)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Value(String);

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}

impl AsRef<str> for Value {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl ToCss for Value {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        serialize_string(&self.0, dest)
    }
}

/// Classes that do not follow from the place of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PseudoClass {
    /// An address that nobody has visited, as on paper.
    Link,
    /// Something that only happens on a screen.
    Never,
    Checked,
    Disabled,
    Enabled,
}

impl ToCss for PseudoClass {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        write!(dest, ":{self:?}")
    }
}

impl NonTSPseudoClass for PseudoClass {
    fn is_active_or_hover(&self) -> bool {
        false
    }
    fn is_user_action_state(&self) -> bool {
        false
    }
}

/// Boxes that style sheets add to elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PseudoElement {
    Before,
    After,
    Marker,
}

impl ToCss for PseudoElement {
    fn to_css<W: fmt::Write>(&self, dest: &mut W) -> fmt::Result {
        write!(dest, "::{self:?}")
    }
}

impl selectors::parser::PseudoElement for PseudoElement {}

struct Parser;

impl<'i> selectors::Parser<'i> for Parser {
    type Impl = Kinds;
    type Error = SelectorParseErrorKind;

    fn parse_is_and_where(&self) -> bool {
        true
    }

    fn parse_has(&self) -> bool {
        true
    }

    fn parse_parent_selector(&self) -> bool {
        true
    }

    fn parse_nth_child_of(&self) -> bool {
        true
    }

    fn parse_non_ts_pseudo_class(
        &self,
        name: &str,
    ) -> Result<PseudoClass, ParseError<SelectorParseErrorKind>> {
        Ok(match &*name.to_ascii_lowercase() {
            "link" | "any-link" => PseudoClass::Link,
            "checked" => PseudoClass::Checked,
            "disabled" => PseudoClass::Disabled,
            "enabled" => PseudoClass::Enabled,
            "visited" | "hover" | "active" | "focus" | "focus-within" | "focus-visible"
            | "target" => PseudoClass::Never,
            _ => return Err(unsupported()),
        })
    }

    fn parse_pseudo_element(
        &self,
        name: &str,
    ) -> Result<PseudoElement, ParseError<SelectorParseErrorKind>> {
        Ok(match &*name.to_ascii_lowercase() {
            "before" => PseudoElement::Before,
            "after" => PseudoElement::After,
            "marker" => PseudoElement::Marker,
            _ => return Err(unsupported()),
        })
    }
}

fn unsupported() -> ParseError<SelectorParseErrorKind> {
    ParseError::custom(SelectorParseErrorKind::UnsupportedPseudoClassOrElement)
}

/// Reads the selectors before a block, which can be inside of that of others.
pub(crate) fn parse(
    input: &mut cssparser::Parser,
    parent: Option<&SelectorList<Kinds>>,
) -> Result<SelectorList<Kinds>, ParseError<SelectorParseErrorKind>> {
    match parent {
        Some(parent) => {
            let own = SelectorList::parse(&Parser, input, ParseRelative::ForNesting)?;
            Ok(own.replace_parent_selector(parent))
        }
        None => SelectorList::parse(&Parser, input, ParseRelative::No),
    }
}

/// The rarest name that an element must have for a selector.
pub(crate) enum Key {
    Id(LocalName),
    Class(LocalName),
    Element(LocalName),
    Any,
}

impl Key {
    pub fn of(selector: &Selector<Kinds>) -> Self {
        let mut key = Self::Any;
        let mut parts = selector.iter();
        loop {
            for part in &mut parts {
                match part {
                    Component::ID(name) => return Self::Id(name.0.clone()),
                    Component::Class(name) => key = Self::Class(name.0.clone()),
                    Component::LocalName(name) if matches!(key, Self::Any) => {
                        key = Self::Element(name.lower_name.0.clone());
                    }
                    _ => {}
                }
            }
            // What is to the right of a pseudo-element's own combinator is the element.
            match parts.next_sequence() {
                Some(next) if next.is_pseudo_element() => {}
                _ => return key,
            }
        }
    }
}

/// Remembers what earlier matches found out about an unchanging document.
pub(crate) struct Matcher<'a> {
    document: &'a Document,
    caches: SelectorCaches,
}

impl<'a> Matcher<'a> {
    pub fn new(document: &'a Document) -> Self {
        Self {
            document,
            caches: SelectorCaches::default(),
        }
    }

    /// Whether an element, or the box that the selector adds to it, matches.
    pub fn matches(&mut self, selector: &Selector<Kinds>, id: NodeId) -> bool {
        let mode = match selector.has_pseudo_element() {
            true => MatchingMode::ForStatelessPseudoElement,
            false => MatchingMode::Normal,
        };
        let quirks = match self.document.quirks {
            true => QuirksMode::Quirks,
            false => QuirksMode::NoQuirks,
        };
        let mut context = MatchingContext::new(
            mode,
            None,
            &mut self.caches,
            quirks,
            NeedsSelectorFlags::No,
            MatchingForInvalidation::No,
        );
        let element = Element {
            document: self.document,
            id,
        };
        matches_selector(selector, 0, None, element, &mut context)
    }
}

#[derive(Clone, Copy)]
struct Element<'a> {
    document: &'a Document,
    id: NodeId,
}

impl fmt::Debug for Element<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.id.fmt(f)
    }
}

impl<'a> Element<'a> {
    fn at(self, id: NodeId) -> Self {
        Self { id, ..self }
    }

    fn get(self) -> Option<&'a crate::dom::Element> {
        self.document.element(self.id)
    }

    fn has_attribute(self, name: &str) -> bool {
        self.document.attribute(self.id, name).is_some()
    }
}

impl selectors::Element for Element<'_> {
    type Impl = Kinds;

    fn opaque(&self) -> OpaqueElement {
        OpaqueElement::new(&self.document.nodes[self.id])
    }

    fn parent_element(&self) -> Option<Self> {
        let parent = self.document.nodes[self.id].parent?;
        self.document.element(parent).map(|_| self.at(parent))
    }

    fn parent_node_is_shadow_root(&self) -> bool {
        false
    }

    fn containing_shadow_host(&self) -> Option<Self> {
        None
    }

    fn is_pseudo_element(&self) -> bool {
        false
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        Some(self.at(self.document.sibling(self.id, false)?))
    }

    fn next_sibling_element(&self) -> Option<Self> {
        Some(self.at(self.document.sibling(self.id, true)?))
    }

    fn first_element_child(&self) -> Option<Self> {
        let mut children = self.document.nodes[self.id].children.iter();
        let first = children.find(|id| self.document.element(**id).is_some())?;
        Some(self.at(*first))
    }

    fn is_html_element_in_html_document(&self) -> bool {
        self.get().is_some_and(|own| own.name.ns == ns!(html))
    }

    fn has_local_name(&self, name: &Name) -> bool {
        self.get().is_some_and(|own| own.name.local == name.0)
    }

    fn has_namespace(&self, namespace: &Namespace) -> bool {
        self.get().is_some_and(|own| own.name.ns == *namespace)
    }

    fn is_same_type(&self, other: &Self) -> bool {
        let name = |element: &Self| Some(element.get()?.name.expanded());
        name(self) == name(other)
    }

    fn attr_matches(
        &self,
        namespace: &NamespaceConstraint<&Namespace>,
        name: &Name,
        operation: &AttrSelectorOperation<&Value>,
    ) -> bool {
        let Some(own) = self.get() else { return false };
        own.attributes.iter().any(|attribute| {
            attribute.name.local == name.0
                && match namespace {
                    NamespaceConstraint::Any => true,
                    NamespaceConstraint::Specific(url) => attribute.name.ns == **url,
                }
                && operation.eval_str(&attribute.value)
        })
    }

    fn match_non_ts_pseudo_class(
        &self,
        class: &PseudoClass,
        _: &mut MatchingContext<Kinds>,
    ) -> bool {
        match class {
            PseudoClass::Never => false,
            PseudoClass::Link => self.is_link(),
            PseudoClass::Checked => self.has_attribute("checked") || self.has_attribute("selected"),
            PseudoClass::Disabled => self.has_attribute("disabled"),
            PseudoClass::Enabled => {
                let name = self.document.html_name(self.id);
                let is_control = name.is_some_and(|name| {
                    matches!(&**name, "input" | "button" | "select" | "textarea")
                });
                is_control && !self.has_attribute("disabled")
            }
        }
    }

    fn match_pseudo_element(&self, _: &PseudoElement, _: &mut MatchingContext<Kinds>) -> bool {
        false
    }

    fn apply_selector_flags(&self, _: ElementSelectorFlags) {}

    fn is_link(&self) -> bool {
        let name = self.document.html_name(self.id);
        name.is_some_and(|name| matches!(&**name, "a" | "area")) && self.has_attribute("href")
    }

    fn is_html_slot_element(&self) -> bool {
        false
    }

    fn has_id(&self, id: &Name, case_sensitivity: CaseSensitivity) -> bool {
        let own = self.document.attribute(self.id, "id");
        own.is_some_and(|own| case_sensitivity.eq(own.as_bytes(), id.0.as_bytes()))
    }

    fn has_class(&self, name: &Name, case_sensitivity: CaseSensitivity) -> bool {
        let is_it = |own: &String| case_sensitivity.eq(own.as_bytes(), name.0.as_bytes());
        self.get().is_some_and(|own| own.classes.iter().any(is_it))
    }

    fn has_custom_state(&self, _: &Name) -> bool {
        false
    }

    fn imported_part(&self, _: &Name) -> Option<Name> {
        None
    }

    fn is_part(&self, _: &Name) -> bool {
        false
    }

    fn is_empty(&self) -> bool {
        let mut children = self.document.nodes[self.id].children.iter();
        children.all(|id| match &self.document.nodes[*id].content {
            Content::Element(_) => false,
            Content::Text(text) => text.is_empty(),
            Content::Other => true,
        })
    }

    fn is_root(&self) -> bool {
        self.document.root_element() == Some(self.id)
    }

    fn add_element_unique_hashes(&self, _: &mut BloomFilter) -> bool {
        false
    }
}
