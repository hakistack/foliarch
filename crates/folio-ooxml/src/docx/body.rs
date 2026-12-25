//! Reader for block and inline content.

use std::collections::HashMap;
use std::sync::Arc;

use folio_core::drawing::{
    Drawing, DrawingContent, Fill, Offset, Placement, VerticalAnchor, Wrap, WrapSide,
};
use folio_core::word::{
    Alignment, Block, BorderPages, BreakKind, CellAlign, ChangeKind, EdgeTab, FieldKind, Frame,
    GridCells, HeaderFooter, Inline, LineNumberRestart, LineNumbers, LinkTarget, Note,
    NumberFormat, PageBorders, PageGeometry, Paragraph, ParagraphSpace, Rgb, RowHeight, Run,
    RunProps, Section, SectionStart, Table, TableCell, TableRow, TextColumn, TextDirection,
    VerticalMerge, Width,
};
use folio_core::{Limits, Result, Twips};
use roxmltree::{Node, NodeId};

use super::changes::{Changes, agrees, change_kind, drop_own_formatting, reformat, row_change};
use super::chart::Charts;
use super::damaged_part;
use super::drawing::{horizontal_anchor, vertical_anchor};
use super::embedded::Definitions;
use super::image::StoredImage;
use super::linked::{PartAddress, Places};
use super::math::is_equation;
use super::notes::{NotePart, NoteRules};
use super::plain_text::Surrounding;
use super::props::{Context, FrameAttributes, merge_frames, tab_leader, width};
use super::tables::{frame_attributes, number_format};
use super::xml::{
    attr, child, children, find, flag, integer, is_on, is_word, length, measure, qualified_attr,
    val,
};
use crate::package::{Package, Relationships, parse_xml};

/// A field whose end has not been reached. Fields can span paragraphs.
#[derive(Default)]
struct Field {
    /// Pieces of the instruction with their formatting.
    instruction: Vec<(String, RunProps)>,
    /// Whether the cached result has started.
    in_result: bool,
    /// Set when layout computes the value, which replaces the cached result.
    computed: Option<FieldKind>,
    /// Set for fields that only store their result.
    hidden: bool,
    /// Set for fields whose instruction contains what they show.
    is_equation: bool,
    /// Set for tables of contents, indexes and bibliographies.
    is_index: bool,
    emitted: bool,
    link: Option<Arc<LinkTarget>>,
    /// State of a check box, which has no cached result.
    check_box: Option<bool>,
}

/// Most items of all vector images, counted for every place that shows them.
const MAX_IMAGE_ITEMS: usize = 10_000_000;

/// What happens to content at the current position in nested fields.
enum Gate {
    Keep,
    Drop,
    Replace(FieldKind),
}

pub(crate) struct BodyReader<'p, 'a, 'x> {
    pub package: &'p mut Package<'a>,
    pub limits: &'a Limits,
    pub ctx: Context,
    /// Relationships of the part being read.
    pub relationships: Relationships,
    pub images: HashMap<String, StoredImage>,
    /// Items of vector images that may still be used.
    pub image_items: usize,
    /// Pixels of images whose colours may still be changed.
    pub recolor_pixels: u64,
    pub charts: Charts,
    /// What shapes take from the presentation, if it is one.
    pub slide: Option<Surrounding<'x>>,
    /// The fill of the group that is read, which its shapes can ask for.
    pub group_fill: Option<Fill>,
    /// Colour that a diagram gives to the text of the shape that is read.
    pub diagram_color: Option<Rgb>,
    /// Open footnote and endnote parts.
    pub note_parts: [Option<NotePart<'x>>; 2],
    /// Numbering of notes in the document and in the current section.
    pub note_rules: NoteRules,
    pub section_note_rules: NoteRules,
    pub note_counts: [u32; 2],
    /// Number of the note that is being read.
    pub note_label: Option<Option<Inline>>,
    pub notes: Vec<Note>,
    fields: Vec<Field>,
    /// Bookmarks found between paragraphs; they belong to the next one.
    pub pending_bookmarks: Vec<String>,
    /// Whether there was a page break between paragraphs.
    pending_break: bool,
    /// Whether the last paragraph ended with a style separator.
    join_next: bool,
    pub changes: Changes,
    /// Runs of paragraphs whose end was deleted; they continue in the next.
    unfinished: Vec<Run>,
    /// Attributes of the frame that the last paragraph belongs to.
    open_frame: Option<FrameAttributes>,
    /// Nesting depth of tables.
    table_depth: usize,
    /// What embedded documents define, and how many more are read.
    pub definitions: Definitions,
    pub embedded_left: usize,
    /// Linked text boxes by their part.
    pub linked_boxes: HashMap<PartAddress, Places>,
    /// The text of each chain by its part and first box.
    pub linked_text: HashMap<(PartAddress, NodeId), Arc<[Block]>>,
    /// VML shape types by their part and name.
    pub shape_types: HashMap<PartAddress, HashMap<String, NodeId>>,
}

impl<'p, 'a> BodyReader<'p, 'a, '_> {
    pub fn new(package: &'p mut Package<'a>, limits: &'a Limits, ctx: Context) -> Self {
        Self {
            package,
            limits,
            ctx,
            relationships: Relationships::new(),
            images: HashMap::new(),
            image_items: MAX_IMAGE_ITEMS,
            recolor_pixels: limits.max_image_pixels.saturating_mul(4),
            charts: Charts::default(),
            slide: None,
            group_fill: None,
            diagram_color: None,
            note_parts: [None, None],
            note_rules: NoteRules::default(),
            section_note_rules: NoteRules::default(),
            note_counts: [0; 2],
            note_label: None,
            notes: Vec::new(),
            fields: Vec::new(),
            pending_bookmarks: Vec::new(),
            pending_break: false,
            join_next: false,
            changes: Changes::default(),
            unfinished: Vec::new(),
            open_frame: None,
            table_depth: 0,
            definitions: Definitions::default(),
            embedded_left: 0,
            linked_boxes: HashMap::new(),
            linked_text: HashMap::new(),
            shape_types: HashMap::new(),
        }
    }

    /// Reads `w:body`. Each section's properties follow its content.
    pub fn sections(&mut self, body: Node) -> Result<Vec<Section>> {
        let mut sections: Vec<Section> = Vec::new();
        let mut blocks = Vec::new();
        let mut nodes = Vec::new();
        self.collect_blocks(body, &mut nodes);
        // Damaged files have content after the properties of the last section.
        let is_section = |node: &Node| node.tag_name().name() == "sectPr";
        if let Some(at) = nodes.iter().rposition(is_section) {
            nodes[at..].rotate_left(1);
        }
        // The properties of a section follow its content, but the numbering
        // of its notes must be known before.
        let section_node = |node: Node<'_, '_>| match node.tag_name().name() {
            "sectPr" => true,
            _ => child(node, "pPr").is_some_and(|n| child(n, "sectPr").is_some()),
        };
        let ends: Vec<_> = nodes.iter().copied().filter(|n| section_node(*n)).collect();
        let ends = ends.into_iter().map(|n| match n.tag_name().name() {
            "sectPr" => Some(n),
            _ => child(n, "pPr").and_then(|n| child(n, "sectPr")),
        });
        let mut ends = ends.peekable();
        self.start_note_section(ends.next().flatten());
        let mut nodes = nodes.into_iter().peekable();
        while let Some(node) = nodes.next() {
            let mut properties = None;
            if node.tag_name().name() == "sectPr" {
                // Damaged files have properties of sections without content.
                if blocks.is_empty() && nodes.peek().is_some() {
                    self.start_note_section(ends.next().flatten());
                    continue;
                }
                properties = Some(node);
            } else {
                self.push_block(node, &mut blocks)?;
                if node.tag_name().name() == "p" {
                    properties = child(node, "pPr").and_then(|n| child(n, "sectPr"));
                }
                // A paragraph that only holds the section properties is not
                // visible, unless it is all there is. Since Word 2013 it also
                // keeps a table off the next section on the same page.
                let next = ends.peek().copied().flatten();
                let next = next.and_then(|n| attr(child(n, "type")?, "val"));
                let below_table = matches!(blocks.iter().rev().nth(1), Some(Block::Table(_)));
                if properties.is_some()
                    && blocks.len() > 1
                    && !(below_table && next == Some("continuous") && self.ctx.since_word_2013)
                    && children(node).all(|n| n.tag_name().name() != "r")
                    && let Some(Block::Paragraph(paragraph)) =
                        blocks.pop_if(|b| matches!(b, Block::Paragraph(p) if p.runs.is_empty()))
                {
                    self.pending_bookmarks.extend(paragraph.bookmarks);
                }
            }
            if let Some(node) = properties {
                // The last line break before the next section has no effect.
                if nodes.peek().is_some()
                    && let Some(Block::Paragraph(paragraph)) = blocks.last_mut()
                    && let Some(run) = paragraph.runs.last_mut()
                {
                    let is_line =
                        |item: &mut Inline| matches!(item, Inline::Break(BreakKind::Line));
                    run.content.pop_if(is_line);
                }
                let mut section = self.section(node, sections.last())?;
                section.blocks = std::mem::take(&mut blocks);
                sections.push(section);
                self.start_note_section(ends.next().flatten());
            }
        }
        if !self.unfinished.is_empty() {
            let runs = std::mem::take(&mut self.unfinished);
            blocks.push(Block::Paragraph(Paragraph {
                runs,
                ..Default::default()
            }));
        }
        if !blocks.is_empty() || sections.is_empty() {
            sections.push(Section {
                blocks,
                ..Default::default()
            });
        }
        Ok(sections)
    }

    /// Reads content that is not part of the text around it, such as a
    /// header or text box.
    pub fn separate_blocks(&mut self, parent: Node) -> Result<Vec<Block>> {
        let fields = std::mem::take(&mut self.fields);
        let bookmarks = std::mem::take(&mut self.pending_bookmarks);
        let unfinished = std::mem::take(&mut self.unfinished);
        let join_next = std::mem::take(&mut self.join_next);
        let open_changes = std::mem::take(&mut self.changes.open);
        let mark_above = self.changes.mark_above.take();
        let open_frame = self.open_frame.take();
        let table_depth = std::mem::take(&mut self.table_depth);
        let blocks = self.blocks(parent);
        self.fields = fields;
        self.pending_bookmarks = bookmarks;
        self.unfinished = unfinished;
        self.join_next = join_next;
        self.changes.open = open_changes;
        self.changes.mark_above = mark_above;
        self.open_frame = open_frame;
        self.table_depth = table_depth;
        blocks
    }

    fn blocks(&mut self, parent: Node) -> Result<Vec<Block>> {
        let mut nodes = Vec::new();
        self.collect_blocks(parent, &mut nodes);
        let mut blocks = Vec::new();
        for node in nodes {
            if node.tag_name().name() != "sectPr" {
                self.push_block(node, &mut blocks)?;
            }
        }
        Ok(blocks)
    }

    /// Lists paragraphs, tables and section properties, looking through the
    /// elements that only wrap them.
    fn collect_blocks<'x, 'i>(&mut self, parent: Node<'x, 'i>, out: &mut Vec<Node<'x, 'i>>) {
        for n in parent.children().filter(Node::is_element) {
            match n.tag_name().name() {
                "p" | "tbl" | "sectPr" if is_word(&n) => {
                    out.push(n);
                    // Damaged files have tables inside paragraphs, and page
                    // breaks between them.
                    if n.tag_name().name() == "p" {
                        out.extend(children(n).filter(|n| n.tag_name().name() == "tbl"));
                    }
                }
                "br" if is_word(&n) && attr(n, "type") == Some("page") => out.push(n),
                "oMathPara" | "oMath" if is_equation(&n) => out.push(n),
                "sdt" => {
                    if let Some(content) = child(n, "sdtContent") {
                        self.collect_blocks(content, out);
                    }
                }
                "customXml" | "ins" | "moveTo" => self.collect_blocks(n, out),
                "AlternateContent" => {
                    if let Some(choice) = n.children().find(Node::is_element) {
                        self.collect_blocks(choice, out);
                    }
                }
                "bookmarkStart" => self.pending_bookmarks.extend(bookmark(n)),
                "altChunk" if is_word(&n) => out.push(n),
                _ => {}
            }
        }
    }

    fn push_block(&mut self, node: Node, out: &mut Vec<Block>) -> Result<()> {
        match node.tag_name().name() {
            "br" => {
                self.pending_break = true;
                return Ok(());
            }
            "altChunk" => return self.embedded_document(node, out),
            _ => {}
        }
        if node.tag_name().name() == "tbl" {
            self.join_next = false;
            self.open_frame = None;
            let table = self.table(node)?;
            self.changes.mark_above = None;
            if table.rows.is_empty() {
                return Ok(());
            }
            let position = child(node, "tblPr").and_then(|n| child(n, "tblpPr"));
            let Some(placement) = position.map(table_placement) else {
                out.push(Block::Table(table));
                return Ok(());
            };
            out.push(Block::Frame(Frame {
                placement,
                width: None,
                height: None,
                direction: TextDirection::Horizontal,
                blocks: vec![Block::Table(table)],
            }));
            return Ok(());
        }
        let mut paragraph = self.paragraph(node)?;
        if !self.unfinished.is_empty() {
            let runs = std::mem::take(&mut self.unfinished);
            paragraph.runs.splice(0..0, runs);
        }
        // Once accepted, a paragraph whose mark was deleted goes on in the
        // next one.
        let removed = paragraph.mark_change.filter(|c| c.kind.removes());
        if self.ctx.accept_changes && removed.is_some() {
            self.unfinished = paragraph.runs;
            self.pending_bookmarks.append(&mut paragraph.bookmarks);
            return Ok(());
        }
        // LibreOffice ignores text frames in tables.
        let properties = child(node, "pPr").filter(|_| self.table_depth == 0);
        let position = properties.and_then(|n| child(n, "framePr"));
        // A frame of the style alone has no effect, but completes the
        // paragraph's own (`MakeFrameProperties`).
        let mut attributes = self.ctx.frame_style(paragraph.props.style.as_deref());
        if position.is_none() && self.table_depth == 0 && !attributes.is_empty() {
            self.ctx.approximated(
                "docx.frame-style",
                "a frame that only a style describes is part of the text",
            );
        }
        if let Some(position) = position {
            self.join_next = false;
            attributes = merge_frames(attributes, frame_attributes(position));
            let direction = properties.and_then(|n| child(n, "textDirection"));
            let direction = direction.map(|n| self.ctx.text_direction(n));
            let key = Some(attributes.clone());
            if self.open_frame == key
                && let Some(Block::Frame(frame)) = out.last_mut()
            {
                frame.blocks.push(Block::Paragraph(paragraph));
            } else {
                let direction = direction.unwrap_or_default();
                out.push(Block::Frame(text_frame(&attributes, direction, paragraph)));
            }
            self.open_frame = key;
            return Ok(());
        }
        self.open_frame = None;
        // A style separator: the next paragraph continues on the same line.
        let separator = child(node, "pPr")
            .and_then(|n| child(n, "rPr"))
            .and_then(|n| child(n, "specVanish"))
            .is_some_and(flag);
        let join = std::mem::replace(&mut self.join_next, separator);
        if join && let Some(Block::Paragraph(first)) = out.last_mut() {
            for run in &mut paragraph.runs {
                run.paragraph_style.clone_from(&paragraph.props.style);
                run.paragraph_style.get_or_insert_default();
            }
            first.runs.append(&mut paragraph.runs);
            first.bookmarks.append(&mut paragraph.bookmarks);
            first.mark = paragraph.mark;
            first.mark_change = paragraph.mark_change;
        } else {
            out.push(Block::Paragraph(paragraph));
        }
        Ok(())
    }

    fn paragraph(&mut self, node: Node) -> Result<Paragraph> {
        let mut out = Paragraph {
            bookmarks: std::mem::take(&mut self.pending_bookmarks),
            start_change: self.changes.mark_above.take(),
            ..Default::default()
        };
        let mut reformatted = None;
        if let Some(props) = child(node, "pPr") {
            out.props = self.ctx.paragraph_props(props);
            if let Some(mark) = child(props, "rPr") {
                out.mark = self.ctx.run_props(mark);
                out.mark_change = self.mark_change(mark);
            }
            if let Some(n) = child(props, "pPrChange") {
                reformatted = Some(self.change(n, ChangeKind::Formatted));
            }
        }
        if std::mem::take(&mut self.pending_break) {
            let item = Inline::Break(BreakKind::Page);
            out.runs.push(self.new_run(&out.mark, None, item));
        }
        // An equation between paragraphs is one of its own.
        match is_equation(&node) {
            true => self.equation(node, None, &mut out.runs)?,
            false => self.inlines(node, None, &mut out)?,
        }
        if !self.ctx.accept_changes {
            drop_own_formatting(&mut out);
            self.changes.mark_above = out.mark_change.map(|change| change.kind);
            if let Some(change) = reformatted {
                reformat(&mut out, change);
            }
        }
        Ok(out)
    }

    pub fn inlines(
        &mut self,
        parent: Node,
        link: Option<&Arc<LinkTarget>>,
        out: &mut Paragraph,
    ) -> Result<()> {
        for n in parent.children().filter(Node::is_element) {
            match n.tag_name().name() {
                "r" if is_word(&n) => self.run(n, link, out)?,
                "hyperlink" => {
                    let target = self.hyperlink(n).map(Arc::new);
                    self.inlines(n, target.as_ref().or(link), out)?;
                }
                "ins" | "moveTo" | "del" | "moveFrom" => {
                    let Some(kind) = change_kind(n) else {
                        continue;
                    };
                    if self.ctx.accept_changes {
                        if kind.adds() {
                            self.inlines(n, link, out)?;
                        }
                        continue;
                    }
                    let change = self.change(n, kind);
                    self.changes.open.push(change);
                    self.inlines(n, link, out)?;
                    self.changes.open.pop();
                }
                "smartTag" | "customXml" | "dir" | "bdo" => self.inlines(n, link, out)?,
                "sdt" => {
                    if let Some(content) = child(n, "sdtContent") {
                        self.inlines(content, link, out)?;
                    }
                }
                "fldSimple" => {
                    self.fields.push(Field {
                        instruction: vec![(
                            attr(n, "instr").unwrap_or_default().to_owned(),
                            RunProps::default(),
                        )],
                        ..Default::default()
                    });
                    self.start_result();
                    self.inlines(n, link, out)?;
                    self.end_field(&RunProps::default(), link, &mut out.runs);
                }
                "br" if is_word(&n) && self.keeps_content() => {
                    let item = Inline::Break(break_kind(n));
                    out.runs
                        .push(self.new_run(&RunProps::default(), link, item));
                }
                "bookmarkStart" => out.bookmarks.extend(bookmark(n)),
                "oMathPara" | "oMath" if is_equation(&n) => {
                    self.equation(n, link, &mut out.runs)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn hyperlink(&self, n: Node) -> Option<LinkTarget> {
        let external = qualified_attr(n, "id")
            .and_then(|id| self.relationships.get(id))
            .filter(|r| r.external);
        match external {
            Some(relationship) => Some(LinkTarget::Uri(relationship.target.clone())),
            None => attr(n, "anchor").map(|a| LinkTarget::Bookmark(a.to_owned())),
        }
    }

    fn run(
        &mut self,
        node: Node,
        link: Option<&Arc<LinkTarget>>,
        out: &mut Paragraph,
    ) -> Result<()> {
        let mut props = match child(node, "rPr") {
            Some(n) => self.ctx.run_props(n),
            None => RunProps::default(),
        };
        // Word and LibreOffice show the links of an index as plain text.
        if self.fields.iter().any(|f| f.is_index && f.in_result) {
            props.style = None;
        }
        let reformatted = child(node, "rPr")
            .and_then(|n| child(n, "rPrChange"))
            .filter(|_| !self.ctx.accept_changes);
        if let Some(n) = reformatted {
            let change = self.change(n, ChangeKind::Formatted);
            self.changes.open.push(change);
        }
        self.run_items(node, &props, link, &mut out.runs)?;
        if reformatted.is_some() {
            self.changes.open.pop();
        }
        Ok(())
    }

    pub fn run_items(
        &mut self,
        parent: Node,
        props: &RunProps,
        link: Option<&Arc<LinkTarget>>,
        out: &mut Vec<Run>,
    ) -> Result<()> {
        // Items of one run share a `Run`, which starts at the first item.
        let mut open = false;
        for n in parent.children().filter(Node::is_element) {
            let mut items = Vec::new();
            match n.tag_name().name() {
                "t" | "delText" => text(n, &mut items),
                "tab" => items.push(Inline::Tab),
                "ptab" => items.push(Inline::EdgeTab(EdgeTab {
                    align: match attr(n, "alignment") {
                        Some("center") => Alignment::Center,
                        Some("right") => Alignment::End,
                        _ => Alignment::Start,
                    },
                    indented: attr(n, "relativeTo") == Some("indent"),
                    leader: attr(n, "leader").and_then(tab_leader),
                })),
                "br" => items.push(Inline::Break(break_kind(n))),
                "cr" => items.push(Inline::Break(BreakKind::Line)),
                "noBreakHyphen" => items.push(Inline::Text("\u{2011}".into())),
                "softHyphen" => items.push(Inline::Text("\u{AD}".into())),
                "sym" => {
                    let code = attr(n, "char").and_then(|c| u32::from_str_radix(c, 16).ok());
                    if let Some(c) = code.and_then(char::from_u32)
                        && matches!(self.gate(), Gate::Keep)
                    {
                        let mut props = props.clone();
                        if let Some(font) = attr(n, "font") {
                            props.font = Some(font.into());
                        }
                        out.push(self.new_run(&props, link, Inline::Text(c.into())));
                        open = false;
                    }
                }
                "ruby" => {
                    self.ruby(n, link, out)?;
                    open = false;
                }
                // Damaged files have runs inside runs.
                "r" if is_word(&n) => {
                    let own = child(n, "rPr").map(|n| self.ctx.run_props(n));
                    self.run_items(n, own.as_ref().unwrap_or(props), link, out)?;
                    open = false;
                }
                "drawing" => items.extend(self.drawing(n)?),
                "pict" | "object" => items.extend(self.vml(n)?),
                "AlternateContent" => {
                    if let Some(choice) = n.children().find(Node::is_element) {
                        self.run_items(choice, props, link, out)?;
                        open = false;
                    }
                }
                "footnoteReference" | "endnoteReference" if matches!(self.gate(), Gate::Keep) => {
                    items.extend(self.note(n)?);
                }
                "footnoteRef" | "endnoteRef" => items.extend(self.note_number()),
                "commentReference" => self
                    .ctx
                    .unsupported("docx.comment", "a comment was dropped"),
                "instrText" | "delInstrText" => {
                    if let Some(field) = self.fields.last_mut().filter(|f| !f.in_result) {
                        let text = n.text().unwrap_or_default().to_owned();
                        field.instruction.push((text, props.clone()));
                    }
                }
                "fldChar" => {
                    match attr(n, "fldCharType") {
                        Some("begin") => self.fields.push(Field {
                            check_box: find(n, "checkBox").map(is_checked),
                            ..Default::default()
                        }),
                        Some("separate") => self.start_result(),
                        Some("end") => self.end_field(props, link, out),
                        _ => {}
                    }
                    open = false;
                }
                _ => {}
            }
            for item in items {
                let item = match self.gate() {
                    Gate::Keep => item,
                    Gate::Drop => continue,
                    Gate::Replace(kind) => Inline::Field(kind),
                };
                match out.last_mut().filter(|_| open) {
                    Some(run) => run.content.push(item),
                    None => {
                        out.push(self.new_run(props, link, item));
                        open = true;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn new_run(&self, props: &RunProps, link: Option<&Arc<LinkTarget>>, item: Inline) -> Run {
        let field_link = self.fields.iter().rev().find_map(|f| f.link.as_ref());
        Run {
            props: props.clone(),
            changes: self.changes.open.clone(),
            paragraph_style: None,
            link: field_link.or(link).cloned(),
            content: vec![item],
        }
    }

    /// Whether content here is shown, and not hidden or replaced by a field.
    pub fn keeps_content(&self) -> bool {
        let blocks = |f: &Field| !f.in_result || f.hidden || f.computed.is_some();
        !self.fields.iter().any(blocks)
    }

    fn gate(&mut self) -> Gate {
        let blocking = |f: &&mut Field| !f.in_result || f.hidden || f.computed.is_some();
        match self.fields.iter_mut().find(blocking) {
            None => Gate::Keep,
            Some(field) => match field.computed {
                Some(kind) if field.in_result && !field.emitted => {
                    field.emitted = true;
                    Gate::Replace(kind)
                }
                _ => Gate::Drop,
            },
        }
    }

    fn start_result(&mut self) {
        let Some(field) = self.fields.last_mut() else {
            return;
        };
        field.in_result = true;
        let pieces = field.instruction.iter().map(|(text, _)| text.as_str());
        let tokens = instruction_tokens(&pieces.collect::<String>());
        let mut arguments = tokens.iter().skip(1).map(String::as_str);
        match tokens.first().map(|t| t.to_ascii_uppercase()).as_deref() {
            Some("ASK" | "SET" | "TC" | "XE" | "RD" | "TA" | "PRIVATE") => field.hidden = true,
            Some("EQ") => field.is_equation = true,
            Some("TOC" | "INDEX" | "BIBLIOGRAPHY") => field.is_index = true,
            Some("PAGE") => {
                let format = field_format(&tokens, &mut self.ctx);
                field.computed = Some(FieldKind::Page(format));
            }
            Some("NUMPAGES") => {
                let format = field_format(&tokens, &mut self.ctx);
                field.computed = Some(FieldKind::PageCount(format.unwrap_or_default()));
            }
            Some("HYPERLINK") => {
                let mut uri = None;
                let mut bookmark = None;
                while let Some(argument) = arguments.next() {
                    match argument {
                        "\\l" => bookmark = arguments.next(),
                        "\\o" | "\\t" => _ = arguments.next(),
                        switch if switch.starts_with('\\') => {}
                        address => uri = uri.or(Some(address)),
                    }
                }
                let target = match (uri, bookmark) {
                    (Some(uri), None) => Some(LinkTarget::Uri(uri.into())),
                    (Some(uri), Some(b)) => Some(LinkTarget::Uri(format!("{uri}#{b}"))),
                    (None, b) => b.map(|b| LinkTarget::Bookmark(b.into())),
                };
                field.link = target.map(Arc::new);
            }
            _ => {}
        }
    }

    fn end_field(&mut self, props: &RunProps, link: Option<&Arc<LinkTarget>>, out: &mut Vec<Run>) {
        let without_result = self.fields.last().is_some_and(|f| !f.in_result);
        if without_result {
            self.start_result();
        }
        let Some(field) = self.fields.pop() else {
            return;
        };
        if let Some(checked) = field.check_box
            && matches!(self.gate(), Gate::Keep)
        {
            let symbol = if checked { "\u{2612}" } else { "\u{2610}" };
            out.push(self.new_run(props, link, Inline::Text(symbol.into())));
        }
        if without_result && field.is_equation && matches!(self.gate(), Gate::Keep) {
            self.equation_field(&field.instruction, link, out);
        }
        // A computed field without a cached result still has a value.
        if let Some(kind) = field.computed.filter(|_| !field.emitted)
            && matches!(self.gate(), Gate::Keep)
        {
            out.push(self.new_run(props, link, Inline::Field(kind)));
        }
    }

    /// Reads the pictures that a part with lists defines for labels.
    pub fn picture_bullets(&mut self, part: &str) -> Result<HashMap<u32, Arc<Drawing>>> {
        let mut out = HashMap::new();
        let Some(xml) = self.package.read_xml(part)? else {
            return Ok(out);
        };
        let doc = parse_xml(part, &xml, self.limits)?;
        let relationships = self.package.relationships(part)?;
        let outer = std::mem::replace(&mut self.relationships, relationships);
        for n in children(doc.root_element()) {
            let id = attr(n, "numPicBulletId").and_then(|id| id.parse().ok());
            let Some(id) = id.filter(|_| n.tag_name().name() == "numPicBullet") else {
                continue;
            };
            let mut runs = Vec::new();
            self.run_items(n, &RunProps::default(), None, &mut runs)?;
            let content = runs.into_iter().flat_map(|run| run.content);
            let drawing = content.filter_map(|item| match item {
                Inline::Drawing(drawing) if !is_empty(&drawing) => Some(drawing),
                _ => None,
            });
            for drawing in drawing.take(1) {
                // Only the proportions of the picture count. LibreOffice
                // converts 4.9 mm to twips twice (`ListsManager`).
                let height = Twips(158);
                let ratio = drawing.width.0 as f32 / drawing.height.0.max(1) as f32;
                let width = Twips((height.0 as f32 * ratio.clamp(0.1, 10.0)) as i32);
                let bullet = Drawing {
                    width,
                    height,
                    placement: None,
                    ..Drawing::clone(&drawing)
                };
                out.insert(id, Arc::new(bullet));
            }
        }
        self.relationships = outer;
        Ok(out)
    }

    fn table(&mut self, node: Node) -> Result<Table> {
        let mut out = Table::default();
        if let Some(props) = child(node, "tblPr") {
            out.props = self.ctx.table_props(props);
        }
        if let Some(grid) = child(node, "tblGrid") {
            out.grid = children(grid)
                .filter(|n| n.tag_name().name() == "gridCol")
                .map(|n| length(n, "w").unwrap_or_default().max(Twips::ZERO))
                .collect();
        }
        let mut rows = Vec::new();
        unwrapped(node, "tr", &mut rows);
        self.table_depth += 1;
        for node in rows {
            // Deleted rows are gone once the change is accepted.
            let removed = row_change(node).is_some_and(ChangeKind::removes);
            if !(removed && self.ctx.accept_changes) {
                let row = self.row(node)?;
                if !row.cells.is_empty() || !self.ctx.accept_changes {
                    out.rows.push(row);
                }
            }
        }
        self.table_depth -= 1;
        Ok(out)
    }

    fn row(&mut self, node: Node) -> Result<TableRow> {
        let mut out = TableRow::default();
        for n in child(node, "trPr").into_iter().flat_map(children) {
            match n.tag_name().name() {
                "gridBefore" => out.grid_before = count(n).unwrap_or(0),
                "cantSplit" => out.cant_split = flag(n),
                "tblHeader" => out.header = flag(n),
                "trHeight" => {
                    let height = length(n, "val").filter(|v| v.0 > 0);
                    out.height = height.map(|v| match attr(n, "hRule") {
                        Some("exact") => RowHeight::Exact(v),
                        _ => RowHeight::AtLeast(v),
                    });
                }
                _ => {}
            }
        }
        if let Some(props) = child(node, "tblPrEx") {
            out.overrides = self.ctx.table_props(props);
        }
        let mut cells = Vec::new();
        unwrapped(node, "tc", &mut cells);
        for node in cells {
            let removed = child(node, "tcPr").is_some_and(|n| child(n, "cellDel").is_some());
            if removed && self.ctx.accept_changes {
                continue;
            }
            let mut cell = self.cell(node)?;
            let merge = child(node, "tcPr").and_then(|n| child(n, "hMerge"));
            if merge.is_some_and(|n| val(n) != Some("restart"))
                && let Some(first) = out.cells.last_mut()
            {
                // The older way to write a cell that spans columns.
                first.grid_span += cell.grid_span;
                first.width = match (first.width, cell.width) {
                    (Some(Width::Fixed(a)), Some(Width::Fixed(b))) => Some(Width::Fixed(a + b)),
                    _ => None,
                };
                let is_empty = |b: &Block| matches!(b, Block::Paragraph(p) if p.runs.is_empty());
                cell.blocks.retain(|block| !is_empty(block));
                first.blocks.append(&mut cell.blocks);
                continue;
            }
            out.cells.push(cell);
        }
        let accepts = self.ctx.accept_changes;
        out.change = row_change(node).filter(|kind| !accepts && agrees(*kind, &out.cells));
        Ok(out)
    }

    fn cell(&mut self, node: Node) -> Result<TableCell> {
        let mut out = TableCell {
            grid_span: 1,
            ..Default::default()
        };
        if let Some(props) = child(node, "tcPr") {
            out.props = self.ctx.cell_props(props);
            for n in children(props) {
                match n.tag_name().name() {
                    "gridSpan" => out.grid_span = count(n).unwrap_or(1).max(1),
                    "vMerge" => {
                        out.vertical_merge = match val(n) {
                            Some("restart") => VerticalMerge::Start,
                            _ => VerticalMerge::Continue,
                        }
                    }
                    "tcW" => out.width = width(n),
                    "cellIns" => out.change = Some(ChangeKind::Inserted),
                    "cellDel" => out.change = Some(ChangeKind::Deleted),
                    _ => {}
                }
            }
        }
        self.changes.mark_above = None;
        out.blocks = self.blocks(node)?;
        if child(node, "tcPr").is_some_and(|n| child(n, "hideMark").is_some_and(flag)) {
            self.hide_mark(&mut out.blocks);
        }
        let accepts = self.ctx.accept_changes;
        out.change = out.change.filter(|kind| !accepts && agrees(*kind, [&out]));
        Ok(out)
    }

    /// Takes the line of the last paragraph mark out of a cell, if it has
    /// nothing else in it.
    fn hide_mark(&mut self, blocks: &mut Vec<Block>) {
        // A table keeps the line below it, and an empty cell its only one.
        if matches!(blocks.as_slice(), [.., Block::Table(_), _] | [_]) {
            return;
        }
        let is_empty = |p: &Paragraph| p.runs.is_empty() && p.props.numbering == Default::default();
        if let Some(Block::Paragraph(paragraph)) =
            blocks.pop_if(|b| matches!(b, Block::Paragraph(p) if is_empty(p)))
        {
            self.pending_bookmarks.extend(paragraph.bookmarks);
            return;
        }
        if let Some(Block::Paragraph(paragraph)) = blocks.last_mut()
            && let Some(run) = paragraph.runs.last_mut()
            && run
                .content
                .pop_if(|item| matches!(item, Inline::Break(BreakKind::Line)))
                .is_some()
        {
            paragraph.props.space_after = Some(ParagraphSpace::Fixed(Twips::ZERO));
        }
    }

    fn section(&mut self, node: Node, previous: Option<&Section>) -> Result<Section> {
        let mut out = Section {
            headers: previous.map(|s| s.headers.clone()).unwrap_or_default(),
            footers: previous.map(|s| s.footers.clone()).unwrap_or_default(),
            ..Default::default()
        };
        if let Some(n) = child(node, "textDirection") {
            // Word writes "tbRlV" for lines from left to right in sections.
            out.direction = match val(n) {
                Some("tbRl" | "rl") => TextDirection::Upright,
                Some("tbRlV" | "rlV" | "tbLrV" | "lrV") => {
                    self.ctx.approximated(
                        "docx.vertical-text",
                        "pages with vertical lines start at the right instead of the left",
                    );
                    TextDirection::Upright
                }
                Some("btLr" | "lr") => {
                    self.ctx.approximated(
                        "docx.vertical-text",
                        "pages with lines from bottom to top are horizontal",
                    );
                    TextDirection::Horizontal
                }
                _ => TextDirection::Horizontal,
            };
        }
        for n in children(node) {
            match n.tag_name().name() {
                "type" => {
                    out.start = match val(n) {
                        Some("continuous") => SectionStart::Continuous,
                        Some("evenPage") => SectionStart::EvenPage,
                        Some("oddPage") => SectionStart::OddPage,
                        _ => SectionStart::NextPage,
                    }
                }
                "pgSz" => {
                    // Word's own limits: 0.1 to 22 inches.
                    let size = |name| length(n, name).map(|v| v.clamp(Twips(144), Twips(31680)));
                    out.page.width = size("w").unwrap_or(out.page.width);
                    out.page.height = size("h").unwrap_or(out.page.height);
                }
                "pgMar" => {
                    margins(n, &mut out.page);
                    if self.ctx.gutter_at_top {
                        out.page.top += std::mem::take(&mut out.page.gutter);
                    }
                }
                "rtlGutter" if flag(n) => {
                    out.page.right += std::mem::take(&mut out.page.gutter);
                }
                "headerReference" => self.header_footer(n, &mut out.headers)?,
                "footerReference" => self.header_footer(n, &mut out.footers)?,
                "titlePg" => out.title_page = flag(n),
                "pgNumType" => {
                    let start = attr(n, "start").and_then(integer);
                    out.page_number_start = start.and_then(|v| u32::try_from(v).ok());
                    if let Some(format) = attr(n, "fmt") {
                        out.page_number_format = number_format(format, &mut self.ctx);
                    }
                }
                "cols" => {
                    out.columns = columns(n, &out.page, out.direction);
                    out.column_line = attr(n, "sep").is_some_and(|v| is_on(Some(v)));
                }
                "docGrid" if !matches!(attr(n, "type"), None | Some("default")) => {
                    let legal = |pitch: &Twips| (1..=31680).contains(&pitch.0);
                    out.grid_pitch = length(n, "linePitch").filter(legal);
                    // In 1/4096 of a point. Some files have a negative number
                    // without its sign.
                    let space = attr(n, "charSpace").and_then(|v| v.parse::<i64>().ok());
                    let space = space.map_or(0, |v| {
                        (v as i32) / 4096 * 20 + (v as i32) % 4096 * 20 / 4096
                    });
                    let snaps = attr(n, "type") == Some("snapToChars");
                    let has_cells = space != 0 && attr(n, "type") != Some("lines");
                    out.grid_cells = has_cells.then_some(GridCells {
                        space: Twips(space.clamp(-1000, 31680)),
                        snaps,
                    });
                }
                "pgBorders" => {
                    out.borders = PageBorders {
                        edges: self.ctx.borders(n),
                        from_page: attr(n, "offsetFrom") == Some("page"),
                        pages: match attr(n, "display") {
                            Some("firstPage") => BorderPages::First,
                            Some("notFirstPage") => BorderPages::NotFirst,
                            _ => BorderPages::All,
                        },
                    }
                }
                "lnNumType" => {
                    let number = |name| {
                        let value = attr(n, name).and_then(integer)?;
                        u32::try_from(value).ok()
                    };
                    let every = number("countBy").filter(|every| *every > 0);
                    out.line_numbers = every.map(|every| LineNumbers {
                        every,
                        // Files count from zero.
                        start: number("start").unwrap_or(0).saturating_add(1),
                        // LibreOffice's distance for "automatic".
                        distance: length(n, "distance").unwrap_or(Twips(283)),
                        restart: match attr(n, "restart") {
                            Some("continuous") => LineNumberRestart::Never,
                            Some("newSection") => LineNumberRestart::Section,
                            _ => LineNumberRestart::Page,
                        },
                    });
                }
                "vAlign" => {
                    out.align = match val(n) {
                        Some("center") => CellAlign::Center,
                        Some("bottom") => CellAlign::Bottom,
                        Some("both") => {
                            self.ctx.approximated(
                                "docx.property",
                                "text that is spread over the height of the page is at its top",
                            );
                            CellAlign::Top
                        }
                        _ => CellAlign::Top,
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn header_footer(&mut self, reference: Node, out: &mut HeaderFooter) -> Result<()> {
        let target = qualified_attr(reference, "id")
            .and_then(|id| self.relationships.get(id))
            .filter(|r| !r.external)
            .map(|r| r.target.clone());
        let Some(part) = target else {
            return Ok(());
        };
        match self.header_footer_part(&part, attr(reference, "type"), out) {
            Err(error) => damaged_part(error, &mut self.ctx),
            Ok(()) => Ok(()),
        }
    }

    fn header_footer_part(
        &mut self,
        part: &str,
        variant: Option<&str>,
        out: &mut HeaderFooter,
    ) -> Result<()> {
        let Some(xml) = self.package.read_xml(part)? else {
            return Ok(());
        };
        let doc = parse_xml(part, &xml, self.limits)?;
        let relationships = self.package.relationships(part)?;
        let outer = std::mem::replace(&mut self.relationships, relationships);
        let blocks = self.separate_blocks(doc.root_element());
        self.relationships = outer;
        self.close_linked_boxes(&doc);

        let blocks = Some(Arc::new(blocks?));
        match variant {
            Some("first") => out.first = blocks,
            Some("even") => out.even = blocks,
            _ => out.default = blocks,
        }
        Ok(())
    }
}

/// Finds rows or cells, looking through content controls and custom XML.
fn unwrapped<'x, 'i>(parent: Node<'x, 'i>, name: &str, out: &mut Vec<Node<'x, 'i>>) {
    for n in children(parent) {
        match n.tag_name().name() {
            "sdt" | "sdtContent" | "customXml" => unwrapped(n, name, out),
            own if own == name => out.push(n),
            _ => {}
        }
    }
}

/// The number format that the `\*` switches of a field ask for.
fn field_format(tokens: &[String], ctx: &mut Context) -> Option<NumberFormat> {
    let switches = tokens.windows(2).filter(|pair| pair[0] == "\\*");
    let mut names = switches.map(|pair| pair[1].as_str());
    names.find_map(|name| {
        let is_upper = name.starts_with(|c: char| c.is_ascii_uppercase());
        // The same formats have other names in lists.
        let format = match name.to_ascii_lowercase().as_str() {
            "mergeformat" | "charformat" | "lower" | "upper" | "firstcap" | "caps" => return None,
            "arabic" | "sbchar" => "decimal",
            "roman" if is_upper => "upperRoman",
            "roman" => "lowerRoman",
            "alphabetic" if is_upper => "upperLetter",
            "alphabetic" => "lowerLetter",
            "arabicdash" => "numberInDash",
            "ordinal" => "ordinal",
            "cardtext" => "cardinalText",
            "ordtext" => "ordinalText",
            "hex" => "hex",
            "dbchar" => "decimalFullWidth",
            "circlenum" | "gb3" => "decimalEnclosedCircle",
            "gb1" => "decimalEnclosedFullstop",
            "gb2" => "decimalEnclosedParen",
            "gb4" => "ideographEnclosedCircle",
            "aiueo" => "aiueoFullWidth",
            "iroha" => "irohaFullWidth",
            "zodiac1" => "ideographTraditional",
            "zodiac2" => "ideographZodiac",
            "zodiac3" => "ideographZodiacTraditional",
            "chinesenum1" => "chineseCounting",
            "chinesenum2" => "chineseLegalSimplified",
            "chinesenum3" => "chineseCountingThousand",
            "koreancounting" => "koreanCounting",
            "koreanlegal" => "koreanLegal",
            "koreandigital" => "koreanDigital",
            "koreandigital2" => "koreanDigital2",
            "ganada" => "ganada",
            "chosung" => "chosung",
            "arabicalpha" => "arabicAlpha",
            "arabicabjad" => "arabicAbjad",
            "hebrew1" => "hebrew1",
            "hebrew2" => "hebrew2",
            "thaiarabic" => "thaiNumbers",
            "thailetter" => "thaiLetters",
            "hindiarabic" => "hindiNumbers",
            "hindiletter1" => "hindiConsonants",
            "hindiletter2" => "hindiVowels",
            _ => {
                let message = format!("field format {name} is written as decimal");
                ctx.approximated("docx.field-format", message);
                "decimal"
            }
        };
        Some(number_format(format, ctx))
    })
}

/// Number of grid columns; Word allows 63.
fn count(n: Node) -> Option<usize> {
    let value = usize::try_from(val(n).and_then(integer)?).ok()?;
    Some(value.min(63))
}

fn is_checked(check_box: Node) -> bool {
    let state = child(check_box, "checked").or_else(|| child(check_box, "default"));
    state.is_some_and(flag)
}

fn bookmark(n: Node) -> Option<String> {
    attr(n, "name").map(str::to_owned)
}

fn margins(n: Node, page: &mut PageGeometry) {
    for (name, field) in [
        ("top", &mut page.top),
        ("bottom", &mut page.bottom),
        ("left", &mut page.left),
        ("right", &mut page.right),
        ("header", &mut page.header),
        ("footer", &mut page.footer),
        ("gutter", &mut page.gutter),
    ] {
        *field = length(n, name).unwrap_or(*field);
    }
}

/// Reads `w:cols`. A single column gives no entry.
fn columns(n: Node, page: &PageGeometry, direction: TextDirection) -> Vec<TextColumn> {
    // Word allows 45 columns.
    let count = attr(n, "num").and_then(integer).unwrap_or(1).clamp(1, 45);
    let equal = attr(n, "equalWidth").is_none_or(|v| is_on(Some(v)));
    let gap = length(n, "space").unwrap_or(Twips(720)).max(Twips::ZERO);
    let available = match direction {
        TextDirection::Horizontal => page.width.0 - page.left.0 - page.gutter.0 - page.right.0,
        _ => page.height.0 - page.top.0.abs() - page.bottom.0.abs(),
    };
    if !equal {
        let own: Vec<_> = children(n)
            .filter(|n| n.tag_name().name() == "col")
            .filter_map(|n| {
                Some(TextColumn {
                    width: length(n, "w").filter(|w| w.0 > 0)?,
                    gap: length(n, "space").unwrap_or_default().max(Twips::ZERO),
                })
            })
            .take(45)
            .collect();
        // Writer keeps the proportions, but fills the space between margins.
        let gaps: i64 = own.iter().rev().skip(1).map(|c| i64::from(c.gap.0)).sum();
        let widths: i64 = own.iter().map(|c| i64::from(c.width.0)).sum();
        let free = i64::from(available) - gaps;
        if own.len() > 1 && free > 0 {
            let scale = |c: TextColumn| TextColumn {
                width: Twips((i64::from(c.width.0) * free / widths) as i32),
                gap: c.gap,
            };
            return own.into_iter().map(scale).collect();
        }
    }
    let width = (available - gap.0.saturating_mul(count - 1)) / count;
    match count > 1 && width > 0 {
        true => vec![
            TextColumn {
                width: Twips(width),
                gap,
            };
            count as usize
        ],
        false => Vec::new(),
    }
}

/// Position of a floating table.
fn table_placement(n: Node) -> Placement {
    let size = |name| length(n, name).unwrap_or_default();
    let align = |name| match attr(n, name)? {
        "center" => Some(Offset::Center),
        "right" | "bottom" | "outside" => Some(Offset::End),
        "left" | "top" | "inside" => Some(Offset::Start),
        _ => None,
    };
    let x = align("tblpXSpec").unwrap_or(Offset::Fixed(size("tblpX")));
    let y = align("tblpYSpec").unwrap_or(Offset::Fixed(size("tblpY")));
    Placement {
        horizontal: (
            horizontal_anchor(attr(n, "horzAnchor").unwrap_or("text")),
            x,
        ),
        vertical: (
            vertical_anchor(attr(n, "vertAnchor").unwrap_or("margin")),
            y,
        ),
        relative_width: None,
        relative_height: None,
        wrap: Wrap::Square(WrapSide::Both),
        distance: [
            size("leftFromText"),
            size("topFromText"),
            size("rightFromText"),
            size("bottomFromText"),
        ],
        behind_text: false,
        order: 0,
    }
}

/// A text frame; the defaults follow `MakeFrameProperties` in LibreOffice's
/// `DomainMapper_Impl.cxx` (MPL-2.0).
fn text_frame(n: &FrameAttributes, direction: TextDirection, paragraph: Paragraph) -> Frame {
    let attr = |name: &str| n.get(name).map(String::as_str);
    let length = |name| attr(name).and_then(measure);
    let align = |name| match attr(name)? {
        "center" => Some(Offset::Center),
        "right" | "bottom" | "outside" => Some(Offset::End),
        "left" | "top" | "inside" => Some(Offset::Start),
        _ => None,
    };
    let x = align("xAlign").unwrap_or(Offset::Fixed(length("x").unwrap_or_default()));
    let own_y = length("y");
    let y = match own_y {
        Some(y) => Offset::Fixed(y),
        None => align("yAlign").unwrap_or(Offset::Fixed(Twips::ZERO)),
    };
    let vertical = match attr("vAnchor") {
        Some("text") => (
            VerticalAnchor::Paragraph,
            Offset::Fixed(own_y.unwrap_or_default()),
        ),
        Some(anchor) => (vertical_anchor(anchor), y),
        None if y == Offset::Fixed(Twips::ZERO) => (VerticalAnchor::Paragraph, y),
        None => (VerticalAnchor::Margin, y),
    };
    let (dx, dy) = (
        length("hSpace").unwrap_or_default(),
        length("vSpace").unwrap_or_default(),
    );
    let edge = |distance, at_edge: bool| if at_edge { Twips::ZERO } else { distance };
    let height = length("h").filter(|h| h.0 > 0);
    Frame {
        placement: Placement {
            horizontal: (horizontal_anchor(attr("hAnchor").unwrap_or("text")), x),
            vertical,
            relative_width: None,
            relative_height: None,
            wrap: match (attr("wrap"), attr("dropCap")) {
                (Some("none"), _) => Wrap::None,
                (Some("auto" | "through"), _) => Wrap::Square(WrapSide::Largest),
                (Some("around" | "tight"), _) | (_, Some("drop")) => Wrap::Square(WrapSide::Both),
                _ => Wrap::TopAndBottom,
            },
            distance: [
                edge(dx, x == Offset::Start),
                edge(dy, vertical.1 == Offset::Start),
                edge(dx, x == Offset::End),
                edge(dy, vertical.1 == Offset::End),
            ],
            behind_text: false,
            order: 0,
        },
        width: length("w").filter(|w| w.0 > 0),
        height: height.map(|h| match attr("hRule") {
            Some("exact") => RowHeight::Exact(h),
            _ => RowHeight::AtLeast(h),
        }),
        direction,
        blocks: vec![Block::Paragraph(paragraph)],
    }
}

/// Splits `w:t` content at tab characters. Without `xml:space="preserve"`,
/// surrounding white space is markup, not text.
fn text(n: Node, out: &mut Vec<Inline>) {
    let preserve = n
        .attributes()
        .any(|a| a.name() == "space" && a.value() == "preserve");
    let mut content: String = n.children().filter_map(|c| c.text()).collect();
    if !preserve {
        content = content.trim_matches([' ', '\t', '\r', '\n']).to_owned();
    }
    for (i, piece) in content.split('\t').enumerate() {
        if i > 0 {
            out.push(Inline::Tab);
        }
        if !piece.is_empty() {
            out.push(Inline::Text(piece.replace(['\r', '\n'], " ")));
        }
    }
}

fn break_kind(n: Node) -> BreakKind {
    match attr(n, "type") {
        Some("page") => BreakKind::Page,
        Some("column") => BreakKind::Column,
        _ if matches!(attr(n, "clear"), Some("all" | "left" | "right")) => BreakKind::Clear,
        _ => BreakKind::Line,
    }
}

/// Splits a field instruction at spaces outside quotation marks.
fn instruction_tokens(instruction: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    for c in instruction.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !token.is_empty() {
                    tokens.push(std::mem::take(&mut token));
                }
            }
            c => token.push(c),
        }
    }
    if !token.is_empty() {
        tokens.push(token);
    }
    tokens
}

/// Whether an object is a frame whose image is missing.
fn is_empty(drawing: &Drawing) -> bool {
    let DrawingContent::Shape(shape) = &drawing.content else {
        return false;
    };
    shape.text.is_none() && shape.outlines.iter().all(|o| o.fill.is_none())
}
