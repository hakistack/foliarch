//! Finds out what the content of a text document means.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use foliarch_core::drawing::{Drawing, DrawingContent, Shape, Table as DrawingTable};
use foliarch_core::slide::Slide;
use foliarch_core::word::{
    Block, FieldKind, Inline, LinkTarget, Note, NumberFormat, NumberingRef, Paragraph,
    ParagraphProps, Run, Table, TableCell, VerticalMerge, WordDocument,
};
use foliarch_core::{DiagnosticKind, Diagnostics};

use crate::chart::chart_text;
use crate::display::{Item, Tagged};
use crate::flow::{paragraph_props, plain_text};
use crate::insert::Inserts;
use crate::structure::{ContentId, Element, Numbering, Part, Role, Scope, Span, Structure};
use crate::symbols::SymbolFont;

/// Names the content of a document and returns what it means, in the order in which it is read.
/// Headers, footers, and what is on every page are decoration.
///
/// A document without a language gets that of its default formatting or of most of its text.
/// `is_foreign` tells whether another program wrote it, so that nobody can be asked for the
/// descriptions that are missing; its charts are then described by their values. `inserts` has
/// what the document shows of others.
pub fn read_structure(
    doc: &mut WordDocument,
    is_foreign: bool,
    inserts: Option<&Inserts>,
) -> (Structure, Diagnostics) {
    let mut sections = std::mem::take(&mut doc.sections);
    let mut objects = std::mem::take(&mut doc.page_objects);
    let notes = std::mem::take(&mut doc.notes);
    if doc.metadata.language.is_none() {
        let styles = &doc.styles;
        let usual = styles.paragraph_run_props(&styles.default_run, &ParagraphProps::default());
        let blocks = sections.iter().flat_map(|section| &section.blocks);
        doc.metadata.language = usual.language.or_else(|| most_used(blocks));
    }
    let mut reader = Reader {
        notes: notes.into_iter().map(|note| (note, false)).collect(),
        is_foreign,
        inserts: inserts.map(Inserts::parts).unwrap_or_default(),
        ..Reader::new(doc).after(inserts.map_or(Counts::default(), |own| own.counts))
    };
    let mut parts = Vec::new();
    for section in &mut sections {
        parts.append(&mut reader.blocks(&mut section.blocks));
    }
    for object in objects.iter_mut().filter(|own| own.page.is_some()) {
        let Drawn { figure, mut inside } = reader.drawing(Arc::make_mut(&mut object.drawing));
        parts.extend(figure);
        parts.append(&mut inside);
    }
    let Reader {
        notes, diagnostics, ..
    } = reader;
    doc.notes = notes.into_iter().map(|(note, _)| note).collect();
    (doc.sections, doc.page_objects) = (sections, objects);
    (Structure { parts }, diagnostics)
}

/// The language of most of the text on the slides, if they say it.
pub fn slides_language(slides: &[Slide]) -> Option<String> {
    let shown = slides.iter().filter(|slide| !slide.hidden);
    let objects = shown.flat_map(|slide| &slide.objects);
    let mut blocks = Vec::new();
    objects.for_each(|own| text_of(&own.drawing.content, &mut blocks));
    most_used(blocks.into_iter())
}

/// Collects the text in shapes, groups, tables and diagrams.
fn text_of<'d>(content: &'d DrawingContent, out: &mut Vec<&'d Block>) {
    match content {
        DrawingContent::Shape(shape) => {
            out.extend(shape.text.iter().flat_map(|own| own.blocks.iter()));
        }
        DrawingContent::Group(items) => {
            items
                .iter()
                .for_each(|item| text_of(&item.drawing.content, out));
        }
        DrawingContent::Table(table) => {
            let cells = table.rows.iter().flat_map(|row| &row.cells);
            out.extend(cells.flat_map(|cell| cell.text.blocks.iter()));
        }
        DrawingContent::Diagram(diagram) => {
            let texts = diagram.nodes.iter().filter_map(|node| node.text.as_ref());
            out.extend(texts.flat_map(|text| &text.blocks));
        }
        DrawingContent::Stage(stage) => out.extend(stage.blocks.iter()),
        DrawingContent::Picture(_)
        | DrawingContent::Canvas(_)
        | DrawingContent::Chart(_)
        | DrawingContent::PdfPage(..)
        | DrawingContent::Insert(_) => {}
    }
}

/// The language of most runs of the paragraphs, unless most of them name none.
fn most_used<'b>(blocks: impl Iterator<Item = &'b Block>) -> Option<String> {
    let runs = blocks.flat_map(|block| match block {
        Block::Paragraph(own) => &own.runs[..],
        _ => &[],
    });
    let mut counts: Vec<(Option<&str>, usize)> = Vec::new();
    for own in runs.map(|run| run.props.language.as_deref()) {
        match counts.iter_mut().find(|(known, _)| *known == own) {
            Some((_, count)) => *count += 1,
            None => counts.push((own, 1)),
        }
    }
    let most = counts.into_iter().rev().max_by_key(|(_, count)| *count);
    most.and_then(|(own, _)| own).map(str::to_owned)
}

/// How much has been named so far.
#[derive(Clone, Copy, Default)]
pub(crate) struct Counts {
    /// The last name.
    last: u32,
    images: usize,
}

pub(crate) struct Reader<'d> {
    doc: &'d WordDocument,
    /// Notes, and whether they have their place already.
    notes: Vec<(Note, bool)>,
    counts: Counts,
    /// Whether another program wrote the document.
    is_foreign: bool,
    /// What inserts mean that have no place yet.
    inserts: HashMap<usize, Vec<Part>>,
    pub diagnostics: Diagnostics,
}

/// The name of a link around a whole object, and what it says.
pub(crate) struct NamedLink {
    pub id: ContentId,
    pub description: Arc<str>,
}

impl NamedLink {
    /// The area of the link with its name.
    pub fn around(&self, link: Item) -> Item {
        Item::Tagged(Box::new(Tagged {
            id: self.id,
            at: 0,
            description: Some(self.description.clone()),
            text: None,
            items: vec![link],
        }))
    }
}

/// A list whose end was not reached.
struct OpenList {
    item: NumberingRef,
    indent: i32,
    numbering: Numbering,
    items: Vec<Element>,
}

impl OpenList {
    /// The content of the last item.
    fn body(&mut self) -> Option<&mut Vec<Part>> {
        match self.items.last_mut()?.parts.last_mut()? {
            Part::Element(body) => Some(&mut body.parts),
            Part::Content(_) => None,
        }
    }
}

/// What an object means.
struct Drawn {
    /// An image.
    figure: Option<Part>,
    /// Text in it, which cannot be a part of a line.
    inside: Vec<Part>,
}

/// The content of a paragraph.
struct Line {
    parts: Vec<Part>,
    /// Whether it is more than images and blanks.
    has_text: bool,
    /// What is read after it.
    after: Vec<Part>,
}

impl<'d> Reader<'d> {
    /// For a workbook or a presentation, whose text is laid out like that of `doc`.
    pub fn new(doc: &'d WordDocument) -> Self {
        Self {
            doc,
            notes: Vec::new(),
            counts: Counts::default(),
            is_foreign: true,
            inserts: HashMap::new(),
            diagnostics: Diagnostics::default(),
        }
    }

    /// Goes on after another reader, so that no name is used twice.
    pub fn after(self, counts: Counts) -> Self {
        Self { counts, ..self }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn name(&mut self) -> u32 {
        self.counts.last += 1;
        self.counts.last
    }

    /// Names an object that is in no text.
    pub fn object(&mut self, drawing: &mut Drawing) -> Vec<Part> {
        let Drawn { figure, mut inside } = self.drawing(drawing);
        inside.splice(0..0, figure);
        inside
    }

    /// Makes an object with these parts a link.
    pub fn link(&mut self, parts: &mut Vec<Part>, own: &Drawing, to: &LinkTarget) -> NamedLink {
        let id = ContentId(self.name());
        let mut blocks = Vec::new();
        text_of(&own.content, &mut blocks);
        let text = blocks_text(blocks.iter().copied());
        let known = own.description.clone().unwrap_or_default();
        let known = [known, text].into_iter().find(|own| !own.is_empty());
        let (LinkTarget::Uri(target) | LinkTarget::Bookmark(target)) = to;
        // The first text or image is inside of the link.
        let first = parts.iter_mut().find_map(|part| match part {
            Part::Element(own) => match own.role {
                Role::Paragraph | Role::Heading(..) => Some(&mut own.parts),
                _ => None,
            },
            Part::Content(_) => None,
        });
        let is_link = |part: &Part| matches!(part, Part::Element(own) if own.role == Role::Link);
        let is_figure = |part: &Part| matches!(part, Part::Element(own) if matches!(own.role, Role::Figure { .. }));
        let area = Part::Content(id);
        match first.filter(|own| !own.iter().any(is_link)) {
            Some(own) => {
                let mut inside = std::mem::take(own);
                inside.push(area);
                own.push(element(Role::Link, inside));
            }
            None => {
                let mut inside = match parts.iter().all(is_figure) {
                    true => std::mem::take(parts),
                    false => Vec::new(),
                };
                inside.push(area);
                parts.insert(0, element(Role::Link, inside));
            }
        }
        NamedLink {
            id,
            description: known.as_deref().unwrap_or(target).into(),
        }
    }

    fn blocks(&mut self, blocks: &mut [Block]) -> Vec<Part> {
        let mut out = Vec::new();
        let mut open: Vec<OpenList> = Vec::new();
        for block in blocks {
            let (indent, parts) = match block {
                Block::Paragraph(own) if own.runs.is_empty() && !is_numbered(own) => continue,
                Block::Paragraph(own) => {
                    let props = paragraph_props(self.doc, own, &ParagraphProps::default());
                    let indent = props.indent_start.unwrap_or_default().0;
                    let title = plain_text(own);
                    let level = props.outline_level.filter(|level| *level < 9);
                    let level = level.filter(|_| !title.trim().is_empty());
                    let mut item = props.numbering.item();
                    let mut label = item.map(|_| {
                        own.tag = self.name();
                        content(own.tag)
                    });
                    let mut kind = item.map_or(Numbering::None, |item| self.numbering(item));
                    if let Some(level) = own.label
                        && let Some(first) = own.runs.first_mut()
                    {
                        first.tag = self.name();
                        label = Some(content(first.tag));
                        kind = label_kind(first);
                        // Lists of another kind are other lists.
                        let num_id = match kind {
                            Numbering::Decimal => u32::MAX,
                            Numbering::Signs => u32::MAX - 1,
                            _ => u32::MAX - 2,
                        };
                        item = Some(NumberingRef { num_id, level });
                    }
                    let Line {
                        parts: mut line,
                        has_text,
                        mut after,
                    } = self.line(own);
                    if let Some(level) = level {
                        if let Some(label) = label {
                            line.insert(0, element(Role::Label, vec![label]));
                        }
                        let role = Role::Heading(u16::from(level) + 1, title.trim().to_owned());
                        after.insert(0, element(role, line));
                    } else {
                        let mut parts = match has_text {
                            true => vec![element(Role::Paragraph, line)],
                            // An image alone is no paragraph.
                            false => line,
                        };
                        parts.append(&mut after);
                        if let Some(item) = item {
                            let list = self::list(item, kind, indent, &mut open, &mut out);
                            let label = element(Role::Label, label.into_iter().collect());
                            list.items.push(Element {
                                role: Role::Item,
                                language: None,
                                parts: vec![label, element(Role::Body, parts)],
                            });
                            continue;
                        }
                        after = parts;
                    }
                    (indent, after)
                }
                Block::Table(own) => {
                    let indent = own.props.indent.unwrap_or_default().0;
                    (indent, self.table(own))
                }
                Block::Frame(own) => (i32::MAX, self.blocks(&mut own.blocks)),
            };
            if parts.is_empty() {
                continue;
            }
            // What is as far to the right as the text of an item belongs to it.
            close(&mut open, &mut out, |own| indent < own.indent.max(1));
            match open.last_mut().and_then(OpenList::body) {
                Some(body) => body.extend(parts),
                None => out.extend(parts),
            }
        }
        close(&mut open, &mut out, |_| true);
        out
    }

    /// What the items of a list start with.
    fn numbering(&self, item: NumberingRef) -> Numbering {
        let list = self.doc.lists.get(&item.num_id);
        let level = list.and_then(|list| list.levels.get(usize::from(item.level)));
        level.map_or(Numbering::None, |level| numbering(level.format))
    }

    fn line(&mut self, paragraph: &mut Paragraph) -> Line {
        let label = usize::from(paragraph.label.is_some()).min(paragraph.runs.len());
        let mut runs = paragraph.runs.split_off(label);
        divide_runs(&mut runs);
        let mut out = Line {
            parts: Vec::new(),
            has_text: runs.iter().any(has_text),
            after: Vec::new(),
        };
        // Language, link and name of the text right before.
        let mut before: Option<(Option<String>, Option<Arc<LinkTarget>>, u32)> = None;
        // Where the last link is in the line.
        let mut link: Option<(Arc<LinkTarget>, Vec<Part>)> = None;
        for run in &mut runs {
            if link.as_ref().map(|(own, _)| own) != run.link.as_ref() {
                end_link(&mut link, &mut out.parts);
                link = run.link.clone().map(|own| (own, Vec::new()));
            }
            let mut parts = Vec::new();
            let language = run.props.language.clone();
            let language = language.filter(|own| {
                // A document in `en` does not have to say that a part is in `en-US`.
                let usual = self.doc.metadata.language.as_deref().unwrap_or_default();
                let rest = own.strip_prefix(usual).filter(|_| !usual.is_empty());
                rest.is_none_or(|rest| !rest.is_empty() && !rest.starts_with('-'))
            });
            match &mut run.content[..] {
                [Inline::Equation(equation)] => {
                    let text = equation.to_string().replace('\n', " ");
                    run.tag = self.name();
                    parts.push(element(Role::Formula(text), vec![content(run.tag)]));
                    before = None;
                }
                [Inline::Drawing(drawing)] => {
                    let mut own = self.drawing(Arc::make_mut(drawing));
                    if run.link.is_some() {
                        // The link has the area of the object.
                        run.tag = self.name();
                        parts.push(content(run.tag));
                    }
                    match drawing.placement {
                        Some(_) => out.after.extend(own.figure),
                        None => parts.extend(own.figure),
                    }
                    out.after.append(&mut own.inside);
                    before = None;
                }
                _ if !out.has_text => {}
                all => {
                    for item in all {
                        if let Inline::Note(index) = item {
                            out.after.extend(self.note(*index));
                        }
                    }
                    let known = before.as_ref().filter(|(own_language, link, _)| {
                        *own_language == language && *link == run.link
                    });
                    if let Some((.., tag)) = known {
                        run.tag = *tag;
                        continue;
                    }
                    run.tag = self.name();
                    before = Some((language.clone(), run.link.clone(), run.tag));
                    parts.push(match language {
                        Some(_) => Part::Element(Element {
                            role: Role::Span,
                            language,
                            parts: vec![content(run.tag)],
                        }),
                        None => content(run.tag),
                    });
                }
            }
            match &mut link {
                Some((_, inside)) => inside.append(&mut parts),
                None => out.parts.append(&mut parts),
            }
        }
        end_link(&mut link, &mut out.parts);
        paragraph.runs.append(&mut runs);
        out
    }

    /// A note, at the first place that refers to it.
    fn note(&mut self, index: usize) -> Option<Part> {
        let (note, is_placed) = self.notes.get_mut(index)?;
        if std::mem::replace(is_placed, true) {
            return None;
        }
        let mut blocks = std::mem::take(&mut note.blocks);
        let parts = self.blocks(&mut blocks);
        self.notes[index].0.blocks = blocks;
        Some(element(Role::Note, parts))
    }

    fn drawing(&mut self, drawing: &mut Drawing) -> Drawn {
        let mut inside = Vec::new();
        let is_plain = drawing.description.as_deref() == Some("");
        let described = drawing.description.clone().filter(|own| !own.is_empty());
        let mut description = described.clone();
        let mut kind = "image";
        match &mut drawing.content {
            _ if is_plain => return Drawn::nothing(),
            DrawingContent::Shape(shape) => match self.shape(shape) {
                Some(parts) => inside = parts,
                None => {
                    // Letters that are bent are only drawn as shapes.
                    let text = shape
                        .text
                        .as_ref()
                        .map(|own| blocks_text(own.blocks.iter()));
                    description = description.or(text.filter(|text| !text.is_empty()));
                    if description.is_none() {
                        self.diagnostics.report(
                            DiagnosticKind::Approximated,
                            "structure.shape",
                            "shapes without text and without a description are not read out",
                        );
                        return Drawn::nothing();
                    }
                    kind = "shape";
                }
            },
            DrawingContent::Group(items) => {
                if described.is_none() || items.iter().any(|item| has_letters(&item.drawing)) {
                    for item in items {
                        let mut own = self.drawing(&mut item.drawing);
                        inside.extend(own.figure);
                        inside.append(&mut own.inside);
                    }
                    return Drawn {
                        figure: None,
                        inside,
                    };
                }
            }
            DrawingContent::Stage(stage) => {
                let stage = Arc::make_mut(stage);
                let mut layers = |this: &mut Self, is_behind: bool| {
                    let own = stage.layers.iter_mut();
                    let own = own.filter(|layer| layer.is_behind == is_behind);
                    own.filter_map(|layer| this.shape(&mut layer.shape))
                        .flatten()
                        .collect::<Vec<_>>()
                };
                inside.append(&mut layers(self, true));
                let mut front = layers(self, false);
                inside.append(&mut self.blocks(Arc::make_mut(&mut stage.blocks)));
                inside.append(&mut front);
                return Drawn {
                    figure: None,
                    inside,
                };
            }
            DrawingContent::Table(table) => inside = self.drawing_table(Arc::make_mut(table)),
            DrawingContent::Chart(chart) => {
                kind = "chart";
                if description.is_none() && self.is_foreign {
                    description = Some(chart_text(chart)).filter(|text| !text.is_empty());
                    self.diagnostics.report(
                        DiagnosticKind::Approximated,
                        "structure.chart",
                        "charts without a description are described by their values",
                    );
                }
            }
            DrawingContent::Diagram(diagram) => {
                kind = "diagram";
                let nodes = &mut Arc::make_mut(diagram).nodes;
                for text in nodes.iter_mut().filter_map(|node| node.text.as_mut()) {
                    inside.append(&mut self.blocks(&mut text.blocks));
                }
            }
            DrawingContent::Picture(_)
            | DrawingContent::Canvas(_)
            | DrawingContent::PdfPage(..) => {}
            DrawingContent::Insert(index) => {
                // It is read once, where it shows first.
                if let Some(parts) = self.inserts.remove(index) {
                    drawing.tag = self.name();
                    inside = parts;
                }
                return Drawn {
                    figure: None,
                    inside,
                };
            }
        }
        if !inside.is_empty() {
            return Drawn {
                figure: None,
                inside,
            };
        }
        self.counts.images += 1;
        drawing.tag = self.name();
        let role = Role::Figure {
            description,
            name: format!(
                "the {kind} that is number {} of all images",
                self.counts.images
            ),
        };
        Drawn {
            figure: Some(element(role, vec![content(drawing.tag)])),
            inside,
        }
    }

    /// Text in a shape, if it has some that is drawn as letters.
    fn shape(&mut self, shape: &mut Shape) -> Option<Vec<Part>> {
        let text = shape.text.as_mut().filter(|own| own.warp.is_none())?;
        let parts = self.blocks(Arc::make_mut(&mut text.blocks));
        (!parts.is_empty()).then_some(parts)
    }

    fn table(&mut self, table: &mut Table) -> Vec<Part> {
        let is_box = matches!(&table.rows[..], [row] if row.cells.len() < 2);
        if table.is_layout || is_box {
            let mut out = Vec::new();
            for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                let parts = self.cell(cell);
                match parts[..] {
                    [Part::Content(_)] => out.push(element(Role::Paragraph, parts)),
                    _ => out.extend(parts),
                }
            }
            return out;
        }
        let width = |row: &foliarch_core::word::TableRow| {
            let cells = row.cells.iter().map(|cell| cell.grid_span.max(1));
            row.grid_before + cells.sum::<usize>()
        };
        let width = table.rows.iter().map(width).max().unwrap_or(0);
        let count = table.rows.len();
        let mut head = table.rows.iter().take_while(|row| row.header).count();
        if head == count {
            head = 0;
        }
        let foot = table.rows.iter().rev().take_while(|row| row.footer).count();
        let foot = count - foot.min(count - head);
        let mut parts = Vec::new();
        for (role, range) in [
            (Role::TableHead, 0..head),
            (Role::TableBody, head..foot),
            (Role::TableFoot, foot..count),
        ] {
            if !range.is_empty() {
                let is_head = role == Role::TableHead;
                let rows = self.rows(table, range, width, is_head);
                parts.push(element(role, rows));
            }
        }
        vec![element(Role::Table(None), parts)]
    }

    /// Rows of one part of a table, which merged cells do not leave.
    fn rows(
        &mut self,
        table: &mut Table,
        range: Range<usize>,
        width: usize,
        is_head: bool,
    ) -> Vec<Part> {
        let role = |columns: usize, rows: u32| {
            let columns = u32::try_from(columns).unwrap_or(u32::MAX);
            let span = Span { columns, rows };
            match is_head {
                true => Role::HeaderCell(Scope::Column, span),
                false => Role::Cell(span),
            }
        };
        let empty = |columns: usize| Element {
            role: Role::Cell(Span {
                columns: u32::try_from(columns).unwrap_or(u32::MAX),
                rows: 1,
            }),
            language: None,
            parts: Vec::new(),
        };
        let mut out: Vec<Vec<Element>> = Vec::with_capacity(range.len());
        // Row, position and width of the cell that goes down from a column.
        let mut open: HashMap<usize, (usize, usize, usize)> = HashMap::new();
        for row in &mut table.rows[range] {
            let mut cells = Vec::with_capacity(row.cells.len());
            let mut column = row.grid_before;
            if column > 0 {
                cells.push(empty(column));
                open.retain(|start, _| *start >= column);
            }
            for cell in &mut row.cells {
                let columns = cell.grid_span.max(1);
                let end = column + columns;
                if cell.vertical_merge == VerticalMerge::Continue
                    && let Some((row, at, own)) = open.get(&column)
                    && *own == columns
                {
                    let above: &mut Element = &mut out[*row][*at];
                    if let Role::Cell(span) | Role::HeaderCell(_, span) = &mut above.role {
                        span.rows += 1;
                    }
                    column = end;
                    continue;
                }
                open.retain(|start, (.., own)| *start >= end || *start + *own <= column);
                if cell.vertical_merge != VerticalMerge::None {
                    open.insert(column, (out.len(), cells.len(), columns));
                }
                let parts = self.cell(cell);
                cells.push(Element {
                    role: role(columns, 1),
                    language: None,
                    parts,
                });
                column = end;
            }
            if column < width {
                cells.push(empty(width - column));
                open.retain(|start, _| *start < column);
            }
            out.push(cells);
        }
        let rows = out.into_iter().map(|cells| {
            let cells = cells.into_iter().map(Part::Element);
            element(Role::Row, cells.collect())
        });
        rows.collect()
    }

    fn cell(&mut self, cell: &mut TableCell) -> Vec<Part> {
        if let Some(own) = &mut cell.text {
            let is_plain = matches!(&*own.like, Block::Paragraph(own)
                if own.props.style.is_none()
                    && own.props.outline_level.is_none()
                    && !is_numbered(own)
                    && own.runs.iter().all(|run| run.link.is_none() && run.props.language.is_none()));
            if is_plain {
                if own.text.is_empty() {
                    return Vec::new();
                }
                own.tag = self.name();
                return vec![content(own.tag)];
            }
            cell.blocks = cell.content().into_owned();
            cell.text = None;
        }
        self.blocks(&mut cell.blocks)
    }

    /// A table whose cells are text boxes.
    fn drawing_table(&mut self, table: &mut DrawingTable) -> Vec<Part> {
        let width = table.columns.len();
        let count = table.rows.len();
        let [has_head, has_names] = table.has_headers;
        let mut free = vec![vec![true; width]; count];
        let mut rows = Vec::with_capacity(count);
        for (index, row) in table.rows.iter_mut().enumerate() {
            let mut cells: Vec<(usize, Element)> = Vec::new();
            for cell in &mut row.cells {
                let columns = cell.column..(cell.column + cell.span[0].max(1)).min(width);
                let down = index..(index + cell.span[1].max(1)).min(count);
                for own in &mut free[down.clone()] {
                    own[columns.clone()].fill(false);
                }
                let parts = self.blocks(Arc::make_mut(&mut cell.text.blocks));
                let mut own = empty_cell(columns.len(), down.len(), parts);
                let scope = scope([has_head && index == 0, has_names && columns.start == 0]);
                if let (Some(scope), Role::Cell(span)) = (scope, &own.role) {
                    own.role = Role::HeaderCell(scope, *span);
                }
                cells.push((columns.start, own));
            }
            let missing = (0..width).filter(|column| free[index][*column]);
            cells.extend(missing.map(|column| (column, empty_cell(1, 1, Vec::new()))));
            cells.sort_by_key(|(column, _)| *column);
            let cells = cells.into_iter().map(|(_, own)| Part::Element(own));
            rows.push(element(Role::Row, cells.collect()));
        }
        // Cells do not reach out of the head.
        let is_short =
            |row: &foliarch_core::drawing::TableRow| row.cells.iter().all(|cell| cell.span[1] < 2);
        let has_head = has_head && count > 1 && is_short(&table.rows[0]);
        let body = rows.split_off(usize::from(has_head));
        let head = has_head.then(|| element(Role::TableHead, rows));
        let parts = head.into_iter().chain([element(Role::TableBody, body)]);
        vec![element(Role::Table(None), parts.collect())]
    }
}

impl Drawn {
    fn nothing() -> Self {
        Self {
            figure: None,
            inside: Vec::new(),
        }
    }
}

/// Which cells one names that is in a row or in a column of names.
pub(crate) fn scope(is_in: [bool; 2]) -> Option<Scope> {
    match is_in {
        [true, true] => Some(Scope::Both),
        [true, false] => Some(Scope::Column),
        [false, true] => Some(Scope::Row),
        [false, false] => None,
    }
}

pub(crate) fn empty_cell(columns: usize, rows: usize, parts: Vec<Part>) -> Element {
    let [columns, rows] = [columns, rows].map(|own| u32::try_from(own).unwrap_or(u32::MAX));
    Element {
        role: Role::Cell(Span { columns, rows }),
        language: None,
        parts,
    }
}

/// Makes the paragraphs of a title a heading.
pub(crate) fn heading(title: &str, mut parts: Vec<Part>) -> Vec<Part> {
    let role = Role::Heading(1, title.to_owned());
    match &mut parts[..] {
        [Part::Element(own)] if own.role == Role::Paragraph => {
            own.role = role;
            parts
        }
        _ => vec![element(role, parts)],
    }
}

fn content(tag: u32) -> Part {
    Part::Content(ContentId(tag))
}

pub(crate) fn element(role: Role, parts: Vec<Part>) -> Part {
    Part::Element(Element {
        role,
        language: None,
        parts,
    })
}

/// Puts the text of a link into the line.
fn end_link(link: &mut Option<(Arc<LinkTarget>, Vec<Part>)>, out: &mut Vec<Part>) {
    if let Some((_, parts)) = link.take() {
        out.push(element(Role::Link, parts));
    }
}

/// The list that an item belongs to.
fn list<'o>(
    item: NumberingRef,
    numbering: Numbering,
    indent: i32,
    open: &'o mut Vec<OpenList>,
    out: &mut Vec<Part>,
) -> &'o mut OpenList {
    close(open, out, |own| match own.item.num_id == item.num_id {
        true => item.level < own.item.level,
        false => indent <= own.indent,
    });
    if open.last().is_none_or(|own| own.item != item) {
        open.push(OpenList {
            item,
            indent,
            numbering,
            items: Vec::new(),
        });
    }
    let last = open.len() - 1;
    &mut open[last]
}

/// Ends the innermost lists while they have to.
fn close(open: &mut Vec<OpenList>, out: &mut Vec<Part>, ends: impl Fn(&OpenList) -> bool) {
    while let Some(own) = open.pop_if(|own| ends(own)) {
        let items = own.items.into_iter().map(Part::Element).collect();
        let list = element(Role::List(own.numbering), items);
        match open.last_mut().and_then(OpenList::body) {
            Some(body) => body.push(list),
            None => out.push(list),
        }
    }
}

/// Gives objects and equations runs of their own.
fn divide_runs(runs: &mut Vec<Run>) {
    let stands_alone = |item: &Inline| matches!(item, Inline::Drawing(_) | Inline::Equation(_));
    if !runs
        .iter()
        .any(|run| run.content.len() > 1 && run.content.iter().any(stands_alone))
    {
        return;
    }
    for run in std::mem::take(runs) {
        if !run.content.iter().any(stands_alone) {
            runs.push(run);
            continue;
        }
        let mut run = run;
        let mut rest = Vec::new();
        for item in std::mem::take(&mut run.content) {
            let is_alone = stands_alone(&item);
            if is_alone && !rest.is_empty() {
                runs.push(Run {
                    content: std::mem::take(&mut rest),
                    ..run.clone()
                });
            }
            rest.push(item);
            if is_alone {
                runs.push(Run {
                    content: std::mem::take(&mut rest),
                    ..run.clone()
                });
            }
        }
        if !rest.is_empty() {
            runs.push(Run {
                content: rest,
                ..run
            });
        }
    }
}

/// Whether a run is more than objects and blanks.
fn has_text(run: &Run) -> bool {
    run.content.iter().any(|item| match item {
        Inline::Text(text) => !text.trim().is_empty(),
        Inline::Equation(_) | Inline::Ruby(_) | Inline::Note(_) => true,
        Inline::Field(FieldKind::Page(_) | FieldKind::PageCount(_) | FieldKind::Note { .. }) => {
            true
        }
        Inline::Drawing(_) | Inline::Tab | Inline::EdgeTab(_) | Inline::Break(_) => false,
    })
}

/// Whether an object has text that is drawn as letters.
fn has_letters(drawing: &Drawing) -> bool {
    match &drawing.content {
        DrawingContent::Shape(shape) => shape
            .text
            .as_ref()
            .is_some_and(|own| own.warp.is_none() && !blocks_text(own.blocks.iter()).is_empty()),
        DrawingContent::Group(items) => items.iter().any(|item| has_letters(&item.drawing)),
        DrawingContent::Table(_) | DrawingContent::Stage(_) => true,
        _ => false,
    }
}

/// The text of the paragraphs.
fn blocks_text<'b>(blocks: impl Iterator<Item = &'b Block>) -> String {
    let text = blocks.filter_map(|block| match block {
        Block::Paragraph(own) => Some(plain_text(own)),
        _ => None,
    });
    let text: Vec<_> = text.collect();
    text.join(" ").trim().to_owned()
}

fn is_numbered(paragraph: &Paragraph) -> bool {
    paragraph.props.numbering.item().is_some()
}

/// What a sign or number that is text stands for.
fn label_kind(label: &Run) -> Numbering {
    if label
        .props
        .font
        .as_deref()
        .is_some_and(|font| SymbolFont::of(font).is_some())
    {
        return Numbering::Signs;
    }
    let text = label.content.iter().find_map(|item| match item {
        Inline::Text(text) => text.chars().find(|c| c.is_alphanumeric()),
        _ => None,
    });
    match text {
        Some(c) if c.is_numeric() => Numbering::Decimal,
        Some(c) => Numbering::Letters(c.is_uppercase()),
        None => Numbering::Signs,
    }
}

fn numbering(format: NumberFormat) -> Numbering {
    match format {
        NumberFormat::Bullet => Numbering::Signs,
        NumberFormat::None => Numbering::None,
        NumberFormat::LowerLetter => Numbering::Letters(false),
        NumberFormat::UpperLetter => Numbering::Letters(true),
        NumberFormat::LowerRoman => Numbering::Roman(false),
        NumberFormat::UpperRoman => Numbering::Roman(true),
        _ => Numbering::Decimal,
    }
}
