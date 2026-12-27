//! What the content of the pages means, for people who do not see them.

/// Names a piece of content on the pages, which a [`Structure`] has in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentId(pub u32);

/// Headings, paragraphs, lists, tables and so on, in the order in which they are read.
#[derive(Clone, Debug, Default)]
pub struct Structure {
    /// The outermost parts.
    pub parts: Vec<Part>,
}

/// Something inside of an element.
#[derive(Clone, Debug)]
pub enum Part {
    /// Another element.
    Element(Element),
    /// Content on the pages. No other part has the same.
    Content(ContentId),
}

/// An element with everything that belongs to it.
#[derive(Clone, Debug)]
pub struct Element {
    /// What it is.
    pub role: Role,
    /// Language tag, if it differs from what is around it.
    pub language: Option<String>,
    /// Parts in the order in which they are read. An element without content is left out,
    /// unless it is a cell of a table that has some.
    pub parts: Vec<Part>,
}

/// What an element is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// A part of the document with a topic of its own.
    Section,
    /// A text that stands on its own.
    Article,
    /// Elements that belong together for no special reason.
    Division,
    /// A quotation of one or more paragraphs.
    Quote,
    /// A paragraph.
    Paragraph,
    /// A heading with its level from 1 and its text.
    Heading(u16, String),
    /// A list.
    List(Numbering),
    /// An item of a list.
    Item,
    /// The sign or number of an item.
    Label,
    /// The content of an item.
    Body,
    /// A table with what it is about, if that is not on the pages.
    Table(Option<String>),
    /// Rows at the head of a table.
    TableHead,
    /// Rows between its head and its foot.
    TableBody,
    /// Rows at its foot.
    TableFoot,
    /// A row of a table.
    Row,
    /// A cell.
    Cell(Span),
    /// A cell that names others.
    HeaderCell(Scope, Span),
    /// The title of a table or a figure.
    Caption,
    /// An image.
    Figure {
        /// Text that describes it.
        description: Option<String>,
        /// What messages call it.
        name: String,
    },
    /// The text of a link.
    Link,
    /// Text in a line.
    Span,
    /// Text of a program.
    Code,
    /// An equation with its text.
    Formula(String),
    /// A footnote or endnote.
    Note,
}

/// What the items of a list start with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Numbering {
    /// Nothing.
    None,
    /// Discs, circles, squares or other signs.
    Signs,
    /// Numbers.
    Decimal,
    /// Letters; the value tells whether they are capital ones.
    Letters(bool),
    /// Roman numbers; the value tells whether they are capital ones.
    Roman(bool),
}

/// Which cells a header cell names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Those below it.
    Column,
    /// Those beside it.
    Row,
    /// Both.
    Both,
}

/// Number of columns and rows that a cell takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// Columns, at least one.
    pub columns: u32,
    /// Rows, at least one.
    pub rows: u32,
}
