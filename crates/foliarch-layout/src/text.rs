//! Plain text of a document, with its list labels.

use foliarch_core::drawing::{Drawing, DrawingContent};
use foliarch_core::slide::Presentation;
use foliarch_core::word::{
    Block, BreakKind, FieldKind, Inline, LabelSuffix, ParagraphProps, RunProps, Table,
    VerticalMerge, WordDocument,
};

use crate::flow::paragraph_props;
use crate::numbering::Counters;
use crate::symbols::SymbolFont;

/// The text of the document body, with one line per paragraph. Table cells
/// follow each other row by row, text boxes follow their paragraph, and notes
/// come last. Headers, footers and page numbers are absent. Text that a
/// tracked change deletes is present, so accept changes before.
pub fn word_text(doc: &WordDocument) -> String {
    let mut writer = Writer {
        doc,
        counters: Counters::default(),
        out: String::new(),
        boxes: Vec::new(),
        notes: Vec::new(),
    };
    for section in &doc.sections {
        writer.blocks(&section.blocks);
    }
    for index in std::mem::take(&mut writer.notes) {
        if let Some(note) = doc.notes.get(index) {
            writer.blocks(&note.blocks);
        }
    }
    writer.out
}

/// The text of the visible slides without that of their layouts, with an empty
/// line between slides.
pub fn presentation_text(presentation: &Presentation) -> String {
    let doc = WordDocument::default();
    let mut writer = Writer {
        doc: &doc,
        counters: Counters::default(),
        out: String::new(),
        boxes: Vec::new(),
        notes: Vec::new(),
    };
    for slide in presentation.slides.iter().filter(|slide| !slide.hidden) {
        if !writer.out.is_empty() {
            writer.out.push('\n');
        }
        for object in &slide.objects {
            writer.drawing(&object.drawing);
            for blocks in std::mem::take(&mut writer.boxes) {
                writer.blocks(blocks);
            }
        }
    }
    writer.out
}

struct Writer<'d> {
    doc: &'d WordDocument,
    counters: Counters,
    out: String,
    /// Text boxes that wait for the end of their paragraph.
    boxes: Vec<&'d [Block]>,
    /// Notes in the order of their references.
    notes: Vec<usize>,
}

impl<'d> Writer<'d> {
    /// Adds text, in public characters if its font is one of symbols.
    fn text(&mut self, text: &str, props: &RunProps) {
        let font = props.font.as_deref().and_then(SymbolFont::of);
        self.out.extend(text.chars().map(|c| {
            let code = font.and_then(|_| SymbolFont::code(c));
            match font
                .zip(code)
                .and_then(|(font, code)| font.to_unicode(code))
            {
                Some(symbol) => symbol,
                None if matches!(c, '\u{F020}'..='\u{F0FF}') => '\u{2022}',
                None => c,
            }
        }));
    }

    fn drawing(&mut self, drawing: &'d Drawing) {
        match &drawing.content {
            DrawingContent::Picture(_)
            | DrawingContent::Canvas(_)
            | DrawingContent::Chart(_)
            | DrawingContent::PdfPage(..) => {}
            DrawingContent::Stage(stage) => self.boxes.push(&stage.blocks),
            DrawingContent::Shape(shape) => {
                // Linked boxes repeat the text of the first one.
                let text = shape.text.as_ref().filter(|text| text.before.is_empty());
                self.boxes.extend(text.map(|text| &text.blocks[..]));
            }
            DrawingContent::Diagram(diagram) => {
                let texts = diagram.nodes.iter().filter_map(|node| node.text.as_ref());
                self.boxes.extend(texts.map(|text| &text.blocks[..]));
            }
            DrawingContent::Table(table) => {
                let cells = table.rows.iter().flat_map(|row| &row.cells);
                self.boxes.extend(cells.map(|cell| &cell.text.blocks[..]));
            }
            DrawingContent::Group(items) => {
                items.iter().for_each(|item| self.drawing(&item.drawing));
            }
        }
    }

    fn blocks(&mut self, blocks: &'d [Block]) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    let props = paragraph_props(self.doc, paragraph, &ParagraphProps::default());
                    let label = props.numbering.item().and_then(|item| {
                        let change = paragraph.start_change;
                        self.counters.next(&self.doc.lists, item, change)
                    });
                    if let Some(label) = label.filter(|label| !label.text.is_empty()) {
                        self.text(&label.text, &label.level.run);
                        if label.level.suffix != LabelSuffix::Nothing {
                            self.out.push(' ');
                        }
                    }
                    for run in &paragraph.runs {
                        let styles = &self.doc.styles;
                        let base =
                            styles.paragraph_run_props(&styles.default_run, &paragraph.props);
                        let props = styles.resolve_run(&base, &run.props);
                        if props.hidden == Some(true) {
                            continue;
                        }
                        for item in &run.content {
                            match item {
                                Inline::Text(text) => self.text(text, &props),
                                Inline::Tab | Inline::EdgeTab(_) => self.out.push('\t'),
                                Inline::Break(BreakKind::Line | BreakKind::Clear) => {
                                    self.out.push('\n')
                                }
                                Inline::Field(FieldKind::Note {
                                    overall, format, ..
                                }) => self.out.push_str(&format.format(*overall)),
                                Inline::Break(_) | Inline::Field(_) => {}
                                Inline::Drawing(drawing) => self.drawing(drawing),
                                Inline::Equation(equation) => {
                                    self.out.push_str(&equation.to_string());
                                }
                                Inline::Ruby(ruby) => {
                                    let (base, text) = (ruby.base_text(), ruby.ruby_text());
                                    self.text(&format!("{base}({text})"), &props);
                                }
                                Inline::Note(note) => {
                                    if !self.notes.contains(note) {
                                        self.notes.push(*note);
                                    }
                                }
                            }
                        }
                    }
                    self.out.push('\n');
                    for blocks in std::mem::take(&mut self.boxes) {
                        self.blocks(blocks);
                    }
                }
                Block::Table(table) => self.table(table),
                Block::Frame(frame) => self.blocks(&frame.blocks),
            }
        }
    }

    fn table(&mut self, table: &'d Table) {
        let cells = table.rows.iter().flat_map(|row| &row.cells);
        for cell in cells.filter(|cell| cell.vertical_merge != VerticalMerge::Continue) {
            self.blocks(&cell.blocks);
        }
    }
}
