//! Text boxes that share one text.
//!
//! The first box of a chain contains the whole text, which goes on in the
//! others. DrawingML gives the boxes the number of the chain, VML names the
//! next box. Boxes can come in any order.

use std::collections::HashMap;
use std::sync::Arc;

use foliarch_core::word::Block;
use foliarch_core::{Result, Twips};
use roxmltree::{Document, Node, NodeId};

use super::body::BodyReader;
use super::drawing::{child, css, emu, vml_length};

/// Most boxes that share a text.
const MAX_BOXES: usize = 100;

/// Space between the edges of a box and its text, unless the file sets it.
pub(super) const INSETS: [Twips; 4] = [Twips(144), Twips(72), Twips(144), Twips(72)];

/// The place of a box in its chain.
#[derive(Clone)]
pub(crate) struct Place {
    /// The box with the text.
    first: NodeId,
    /// Boxes with the start of the text.
    before: Vec<NodeId>,
    continues: bool,
}

/// Address and length of the text of a part, which identify it.
pub(crate) type PartAddress = (usize, usize);

/// The places of the linked boxes in a part.
pub(crate) type Places = HashMap<NodeId, Place>;

/// What a text box shows of a text.
pub(crate) struct SharedText {
    pub blocks: Arc<[Block]>,
    /// Length and number of lines, as distances, of the boxes with its start.
    pub before: Vec<[Twips; 2]>,
    pub continues: bool,
}

impl BodyReader<'_, '_, '_> {
    /// Forgets the boxes of a part, because the next one can have its address.
    pub fn close_linked_boxes(&mut self, document: &Document) {
        let closed = address(document);
        self.linked_boxes.remove(&closed);
        self.linked_text.retain(|(part, _), _| *part != closed);
    }

    /// The text of a shape, whose own content is `content`.
    pub fn box_text(&mut self, shape: Node, content: Option<Node>) -> Result<Option<SharedText>> {
        let document = shape.document();
        let part = address(document);
        let places = self.linked_boxes.entry(part);
        let places = places.or_insert_with(|| places_in(document));
        let Some(place) = places.get(&shape.id()).cloned() else {
            let Some(content) = content else {
                return Ok(None);
            };
            return Ok(Some(SharedText {
                blocks: self.separate_blocks(content)?.into(),
                before: Vec::new(),
                continues: false,
            }));
        };
        let key = (part, place.first);
        let blocks = match self.linked_text.get(&key) {
            Some(blocks) => blocks.clone(),
            None => {
                // A box inside its own text stays empty.
                self.linked_text.insert(key, Arc::new([]));
                let first = document.get_node(place.first).and_then(content_of);
                let blocks = match first {
                    Some(content) => self.separate_blocks(content)?.into(),
                    None => Arc::new([]) as Arc<[Block]>,
                };
                self.linked_text.insert(key, blocks.clone());
                blocks
            }
        };
        let before = place.before.iter();
        let before = before.filter_map(|id| document.get_node(*id)).map(room);
        Ok(Some(SharedText {
            blocks,
            before: before.collect(),
            continues: place.continues,
        }))
    }
}

/// Identifies a part while it is open.
fn address(document: &Document) -> PartAddress {
    let text = document.input_text();
    (text.as_ptr().addr(), text.len())
}

/// The text inside a shape of either kind.
fn content_of<'a, 'i>(shape: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let text = child(shape, "txbx").or_else(|| child(shape, "textbox"))?;
    child(text, "txbxContent")
}

fn places_in(document: &Document) -> Places {
    let mut chains: Vec<Vec<NodeId>> = Vec::new();

    let mut numbered: HashMap<&str, Vec<(u32, NodeId)>> = HashMap::new();
    let mut named = HashMap::new();
    let mut next = Vec::new();
    for shape in document.descendants().filter(Node::is_element) {
        match shape.tag_name().name() {
            "wsp" => {
                let first = child(shape, "txbx").and_then(|n| Some((n.attribute("id")?, 0)));
                let linked = || {
                    let n = child(shape, "linkedTxbx")?;
                    Some((n.attribute("id")?, n.attribute("seq")?.parse().ok()?))
                };
                if let Some((chain, number)) = first.or_else(linked) {
                    let boxes = numbered.entry(chain).or_default();
                    boxes.push((number, shape.id()));
                }
            }
            "shape" | "rect" | "roundrect" => {
                named.extend(shape.attribute("id").map(|name| (name, shape.id())));
                let style = child(shape, "textbox").and_then(|n| n.attribute("style"));
                let target = css(style.unwrap_or_default())
                    .get("mso-next-textbox")
                    .and_then(|name| name.strip_prefix('#'));
                next.extend(target.map(|name| (shape.id(), name)));
            }
            _ => {}
        }
    }
    for mut boxes in numbered.into_values() {
        boxes.sort_by_key(|(number, _)| *number);
        if boxes[0].0 == 0 {
            chains.push(boxes.into_iter().map(|(_, shape)| shape).collect());
        }
    }
    let mut next: HashMap<_, _> = next
        .into_iter()
        .filter_map(|(shape, name)| Some((shape, *named.get(name)?)))
        .collect();
    let mut firsts: Vec<_> = next.keys().copied().collect();
    firsts.retain(|shape| !next.values().any(|target| target == shape));
    for first in firsts {
        let mut chain = vec![first];
        while let Some(shape) = next.remove(&chain[chain.len() - 1]) {
            chain.push(shape);
        }
        chains.push(chain);
    }

    let mut places = HashMap::new();
    for chain in chains.iter_mut().filter(|chain| chain.len() > 1) {
        chain.truncate(MAX_BOXES);
        for (i, shape) in chain.iter().enumerate() {
            let place = Place {
                first: chain[0],
                before: chain[..i].to_vec(),
                continues: i + 1 < chain.len(),
            };
            places.insert(*shape, place);
        }
    }
    places
}

/// Length of the lines of a box, and the room for them.
fn room(shape: Node) -> [Twips; 2] {
    let mut insets = INSETS;
    let (size, vertical) = match child(shape, "textbox") {
        Some(text) => {
            let values = text.attribute("inset").unwrap_or_default();
            for (inset, value) in insets.iter_mut().zip(values.split(',')) {
                *inset = vml_length(value).unwrap_or(*inset);
            }
            let style = css(shape.attribute("style").unwrap_or_default());
            let length = |name| style.get(name).and_then(|value| vml_length(value));
            let flow = css(text.attribute("style").unwrap_or_default());
            let flow = flow.get("layout-flow").copied().unwrap_or_default();
            let size = [length("width"), length("height")];
            (size, flow.starts_with("vertical"))
        }
        None => {
            let body = child(shape, "bodyPr");
            for (inset, name) in insets.iter_mut().zip(["lIns", "tIns", "rIns", "bIns"]) {
                *inset = body.and_then(|n| emu(n, name)).unwrap_or(*inset);
            }
            let extent = child(shape, "spPr").and_then(|n| child(child(n, "xfrm")?, "ext"));
            let outer = || shape.ancestors().find_map(|n| child(n, "extent"));
            let extent = extent.or_else(outer);
            let size = ["cx", "cy"].map(|name| extent.and_then(|n| emu(n, name)));
            let vertical = body.and_then(|n| n.attribute("vert"));
            (size, vertical.is_some_and(|value| value != "horz"))
        }
    };
    let [width, height] = size.map(|length| length.unwrap_or_default().0);
    let [left, top, right, bottom] = insets.map(|inset| inset.0);
    let room = [width - left - right, height - top - bottom];
    let [length, depth] = room.map(|v| Twips(v.max(0)));
    if vertical {
        [depth, length]
    } else {
        [length, depth]
    }
}
