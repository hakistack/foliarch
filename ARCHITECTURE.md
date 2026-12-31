# Architecture

A document passes through four steps. Each has a crate of its own, and none
knows the ones after it.

```text
bytes ──► foliarch-ooxml ──► WordDocument ──► foliarch-layout ──► Layout ──► foliarch-pdf ──► PDF
          reads parts      Workbook,       breaks lines     pages of     writes with
          and styles       Presentation    and pages        glyphs       krilla
                           or Scan
```

| Crate | Owns | Must not |
|---|---|---|
| `foliarch-core` | Models of documents, workbooks and presentations, outlines of preset shapes, units, limits, errors, diagnostics | read or write any format |
| `foliarch-package` | ZIP containers and XML with limits for hostile files | know what the parts mean |
| `foliarch-image` | Metafiles of Windows and StarView as vector drawings; BMP and TIFF as PNG | know about documents, pages or fonts |
| `foliarch-ooxml` | OPC packages, WordprocessingML, SpreadsheetML, PresentationML, DrawingML, VML | know about pages or fonts |
| `foliarch-doc` | Documents of Word 97 to 2003: streams, pieces of text, formatting, shapes | know about pages or fonts |
| `foliarch-xls` | Workbooks of Excel 97 to 2003: records, formulas, formats, charts | know about pages or fonts |
| `foliarch-ppt` | Presentations of PowerPoint 97 to 2003: saved versions, masters, styles, text | know about pages or fonts |
| `foliarch-art` | What binary Office files share: drawings and their pictures, title and author | know which program wrote the file |
| `foliarch-odf` | OpenDocument: styles, texts, spreadsheets, presentations, drawings, shapes, charts | know about pages or fonts |
| `foliarch-rtf` | RTF: groups, code pages, formatting, tables, shapes | know about pages or fonts |
| `foliarch-csv` | Tables in text files: encoding, separator, fields | know about pages or fonts |
| `foliarch-scan` | Pages that are finished: PDF files and pictures | know about fonts of the output |
| `foliarch-ocr` | Text in pictures: finding lines, reading them, their order | know about documents or files |
| `foliarch-net` | Neural networks for pictures, from ONNX files; products of matrices | know what a network is for |
| `foliarch-embed` | What texts are about, as vectors: tokens, the network, its file | know about documents |
| `foliarch-search` | Finding words in many documents, with errors, and passages by their vectors | read files, run networks |
| `foliarch-calc` | Formulas of conditions and of cells without a stored result; number formats | change a workbook or know how it looks |
| `foliarch-layout` | Fonts, shaping, lines, tables, pages, plain text, what the content means (`structure`) | know about file formats |
| `foliarch-pdf` | PDF output; documents described in code (`document`) | move anything on the page |
| `foliarch-html` | HTML and CSS: elements, styles, boxes, lines, pages | run scripts, open what the caller does not allow |
| `foliarch-template` | HTML templates of several files, Word templates, their data, and Scribra, which fills them | know about pages |
| `foliarch` | Detection, conversion table, `Engine`, files | contain conversion logic |
| `foliarch-cli` | Arguments, batches, JSON | contain conversion logic |
| `foliarch-native` in `sdks/native` | C functions for other languages: memory, threads, JSON | contain conversion logic |

`sdks/dotnet` is the library for .NET, on `foliarch-native`.

## The model keeps what the document says

`WordDocument` stores styles, lists and direct formatting separately, as the
file does. Layout resolves them, because the result depends on the place: a
table style changes the paragraphs of its cells. Properties are optional
everywhere, and `overlay` puts one layer over another. Paragraphs, runs and cells keep
theirs in `Shared`, so that thousands of cells that look the same have them in memory once.

DOCX, DOC, RTF and ODT files become the same `WordDocument`, so layout has no code for any
of them. What several formats say in the same words has one reader in `foliarch-core`: instructions of
fields (`field.rs`), `EQ` fields (`equation.rs`), tracked changes (`changes.rs`) and
outlines in the language of VML (`geometry.rs`). `foliarch-doc` opens a file in three steps:
`file.rs` puts the pieces of text in order and finds the formatting of every position,
`format.rs` and `table.rs` apply its modifiers, and `body.rs` makes paragraphs. Tables and
frames come from `foliarch-core::flow`, which RTF files share, as both formats only mark where
cells and rows end.

`foliarch-rtf` reads a file once from start to end with a stack of open groups (`body.rs`).
Each group keeps the formatting that its words change. Drawings become the records that
`foliarch-art` reads, and equations the markup that `foliarch-ooxml` reads.

An ODT file names a style for almost everything. `foliarch-odf` turns named styles into styles
of the model and automatic ones into direct formatting (`paragraph.rs`), and master pages into
sections (`master.rs`). Frames get a place that counts from the page, the paragraph or the
character (`anchor.rs`). Where Writer and Word disagree, settings of the model say which rule
holds instead of naming the program, as for spreadsheets.

## Lengths are whole twips

A twip is 1/1440 inch. Word stores twips and LibreOffice Writer lays out in
them. Using the same integers reproduces Writer's rounding, which decides
whether a line still fits on a page. Glyph advances are `f32` fractions of the
font size.

The importer keeps every length within 91 inches, so that sums cannot overflow.

## Layout works in strips

`flow.rs` turns a block into strips, which are lines of text or table rows
across a column. `pages.rs` stacks strips into columns and pages, and
`columns.rs` balances columns.

A strip says how much space it wants above it, whether a page may end before it
and which footnotes it needs. When one does not fit, the paginator goes back to
the last place where a break is allowed. Table rows can also be divided.

Text beside floating objects depends on its position on the page. The paginator
therefore tells each column where its next strip goes, and lays a block out
again if it ends up elsewhere.

A document that shows its number of pages is laid out up to three times, until
the number settles.

## Sheets are divided first and drawn later

`sheet/grid.rs` finds the size of every row and column, and `sheet/paging.rs` the
printed area, the scale and the cells of each page. Only then `sheet.rs` draws
each page: fills, lines, text and objects. `sheet/look.rs` applies the
styles of tables and pivot tables and conditions when a cell is asked for, so
cells outside the printed area cost nothing.

Text in cells, shapes and headers uses the same shaping, line breaking and
drawing code as text documents. Charts and shapes have the same reader and the
same layout in both.

XLSX and XLS files become the same `Workbook`, and the same content has to look the same
from both. What does not depend on the file is in `foliarch-core::excel`: colours and fill
patterns, number formats, paper sizes, references, codes in headers, the cells behind a
chart, and how form controls look. `foliarch-xls` turns stored formulas back into text like
that in XLSX files, so that `foliarch-calc` has one parser.

An XLSB file is an XLSX file whose workbook, sheets, styles, shared strings, tables and pivot
tables are records instead of XML. `foliarch-ooxml` writes such a part as the XML that says the
same (`xlsx/binary`) and gives it to the readers for XLSX files, so that conditions, page
setup, tables and sparklines have one reader. That costs memory for the XML, as an XLSX file
does. The formulas are nearly those of XLS files, which is why `foliarch-ooxml` uses the
formula reader of `foliarch-xls`.

Word, Excel and PowerPoint keep drawings in the same records. `foliarch-art` reads them for all
three and asks its caller, a `Host`, for what differs: the text of a shape and the objects of
the program.

A CSV file becomes a workbook with one sheet whose columns are `Fitted`: layout
finds their width, as only it can measure text. `foliarch-csv` marks what looks like a
number, but keeps the text, because the file does not say in which language it is.

An OpenDocument spreadsheet becomes the same `Workbook`. Where Calc and Excel
disagree, the model says which rule holds instead of naming the program: whether
rows keep their stored height (`Sheet::keeps_heights`), who owns the borders of a
merged area (`Sheet::merges_share_borders`) and whether truth values are numbers in
conditions (`Workbook::truth_is_number`). `foliarch-odf` turns data styles into number
format codes and formulas into the syntax of Excel, so that `foliarch-calc` needs to
know one of each.

Cells keep their formula and the result that the file stores. Conditions have no
stored result, and neither do cells that a program wrote without calculating, so
`foliarch-calc` evaluates their formulas. The reader does that before charts and
conditions look at the cells. Formulas that need each other are calculated in
that order with a stack of its own, so a chain can be as long as a sheet. What
`foliarch-calc` does not know is reported and never guessed.

The engine reads neither the clock nor the path of a workbook's folder. Whoever
calls it passes them in `ConvertOptions`; they reach the readers as
`Surroundings`. Without them, headers that show them are reported.

## Slides are boxes at fixed places

`Presentation` keeps slides apart from what they share: a `SlideLayout` has the
background and the objects of a layout together with those of its master. The
reader resolves placeholders, colours and list styles, because they depend on
the file and not on the page. Each object is a `Drawing`, as in documents, so
`slide.rs` only puts it where it belongs.

A shape on a slide looks for each property in itself, in its own style, in the
placeholder of the layout and in that of the master. Text looks in the run, the
paragraph, the lists of the shape and of both placeholders, and at last in the
styles of the master and the presentation (`docx/plain_text.rs`).

ODP files become the same `Presentation`, one slide for each page and one `SlideLayout` for each
master and the fields it shows (`presentation.rs`). Their shapes and charts have the reader
that spreadsheets use (`object.rs`). ODG files are read in the same way; each of their pages has
a size of its own (`Slide::size`). The reader works out what a drawing only describes: the way of
a connector (`connector.rs`), the parts of a dimension line (`measure.rs`) and the marks at the
ends of a line (`marker.rs`), so that the layout gets plain outlines.

PPT files become the same `Presentation`. Every save adds the parts that it changed to the
end of such a file, so `foliarch-ppt` first finds the newest version of each (`file.rs`). A
paragraph takes what it lacks from the styles of its master (`style.rs`), and a shape from the
shape of the master that it names.

Lines on slides are 1.2 times as high as their font size, whatever the font says
(`Settings::fixed_lines`).

## Finished pages keep their picture and get text

A PDF file or a picture has pages already, so nothing is laid out. `Scan` keeps for
each page its picture, which can be a page of the PDF file itself, and `TextLine`s with
the place of every word. `scan.rs` in `foliarch-layout` puts the words over the picture as
invisible text, each as wide as in the picture, and `foliarch-pdf` copies the page of the
PDF file without drawing it anew.

`foliarch-scan` first collects the letters of a PDF page. If they are the text of the page,
they become lines and nobody looks at the picture. Otherwise the page is drawn with
hayro and read. Several pages are read at once, and all share the threads of the reader.

`foliarch-ocr` works in four steps, and spends time only where a page needs it:

1. `detect.rs` leaves out the empty edges of the page, lets a network mark the pixels of
   lines and puts a rectangle around each group of them, in any direction. A line that makes
   no sense and is unusually high, such as one with a signature over it, is divided at the
   surest pixels.
2. `read.rs` cuts the lines out and lets a small network read them. A larger one reads
   words with a doubtful letter again, together with their neighbours. A letter is as sure as
   the network is at its surest place, not at its edge, where it wavers. Words that
   are still doubtful go to a third one that has learned from handwriting, whose reading
   stays unless it is clearly less sure. Lines that make little sense are also tried upside down.
3. A network says where tables, headers and footers are. `margins.rs` takes the lines of
   headers and footers out if they are at the edge of the page and apart from the text.
   `table.rs` finds the columns of tables as the
   cheapest cuts through the gaps between phrases, and their cells from drawn lines and
   from how the text goes on. Ink that no line of text has is read once more, because the
   first network passes over single digits. Columns of prose that look like a table are
   given back.
4. `order.rs` finds the order of reading from the rectangles alone: rows of tables,
   blocks, bands and columns. The header comes first and the footer last. The text
   of PDF files goes through the same step.

## Questions compare vectors

`foliarch-search` divides documents into passages of about 100 words, and `foliarch-embed`
turns each into a vector of 384 numbers. The caller connects the two, so the index works
with any model and only remembers its name. A question becomes a vector as well, and its
score for a passage is the cosine between them, plus up to 0.07 for the words that both
have. Rare words count more there. That share fits the narrow range of the cosines of
this model. All passages are compared, one after the other.

`foliarch-embed` has the network, a BERT, written out in code, and divides words into tokens
as SentencePiece does.

## SmartArt is arranged only where Office stored no drawing

Office stores the finished shapes of a diagram next to its data, and those are
drawn as they are. Where they are missing, `docx/diagram/definition.rs` in
`foliarch-ooxml` finds each part that the data name in the layout definition, with the
algorithm, constraints and rules that apply to it. It drops nothing silently: an
unknown algorithm makes the whole diagram unsupported.

Sizes depend on the size of text, so `foliarch-layout` solves them. `diagram/solve.rs`
arranges all parts for one set of font sizes and searches for the largest that
fit; `diagram/connect.rs` adds arrows and lines. A result with shapes outside of
the diagram, or with too much work, is dropped and reported.

## Backends receive finished pages

`Layout` contains pages of positioned glyphs, rectangles, outlines, images and
links. A backend draws them and decides nothing about layout. An image or SVG
backend can use the same pages.

`write_pdf` does not wait for all pages. The layouts of texts, workbooks and HTML give each finished
page to a `PageSink`, which writes it and forgets it. `pages.rs` lays out tables of more than 200 rows in parts
for the same reason, and `render.rs` draws at least 32 pages of HTML at a time, in more passes the
longer the document is. All pages stay
together only if a later one can change them or a link leads to a place that is not known yet. The
file is the same in both ways.

## Documents from code use the layout of Word documents

`foliarch_pdf::document` turns a description into a `WordDocument` (`build.rs`), so it gets
the pages, fonts and tables of the converter. Boxes and rows with parts side by side become
tables. Widths are worked out before the layout, from the page to the innermost box, so
that content without room is an error.

Three rules differ from Word (`Settings::cells_are_boxes`). Cells keep their own margins
above and below, as boxes do that stand side by side, while Word gives all cells of a row
the largest ones. A table in a cell repeats its header on every page, while in converted
documents only tables do that are not in others. And a page does not end between two rows if
a line or picture of a merged cell crosses from one to the other. If such rows are together
higher than a page, they grow until each ends below the line that starts in it
(`table::loosened`), so that a page can end between them.

The footer of a table is drawn where a page ends the table (`Closing` in `flow.rs`), like the
line below it. It gives way to a row or picture that would not fit on any page above it.

A figure is laid out on its own and then placed as one drawing (`DrawingContent::Stage`), so it
can be turned and scaled, but no page ends inside. Bookmarks and headings in it still count.
Boxes that go on in the next line are such drawings in a paragraph. Shadows are up to 24 boxes
on top of each other, because PDF has no blur.

Sheets and slides of files are laid out before the document, each with the settings of its own
kind, and then placed as drawings (`Inserts` in `insert.rs`, `DrawingContent::Insert`). A slide is
one drawing. A sheet becomes a table with one drawing for each row, or for the rows that a merged
cell or a chart joins, so that pages can end between them and the rows of its header repeat. What
crosses from one piece to the next is cut there and drawn in both. Their fonts are found with those
of the document and are in the file once. The structure for screen readers gets a sheet as one
table, however many pieces it has.

Each part is a section. A page as high as its content is laid out once on the highest page that
a PDF can have, measured, and laid out again.

Charts go through the layout of charts in Office documents. QR codes and barcodes are
outlines, so they stay sharp in print. An SVG image becomes a PDF page of its own
(`svg.rs`), which the page then shows. `usvg` reads it and turns its text into shapes
with our choice of fonts. Before that, `svg/cost.rs` estimates how many shapes it asks for,
because patterns and masks inside of each other can multiply without end.

A table of contents needs the pages of the headings, which it can move. The document is laid
out until they stay the same, at most five times, and otherwise reported.

Other languages send such a document as one JSON object and the images as one block of bytes
(`sdks/native/src/document.rs`), so a table costs no call per cell. A name that the library
does not know is an error, because the package and its library always have the same version.
The preview of the .NET library makes the PDF again after a change and shows its pages as
pictures, which `Engine::draw_page` draws.

## HTML has a layout of its own

The rules of CSS and those of Word disagree about nearly everything: margins, heights of lines,
widths of tables. `foliarch-html` therefore does not make a `WordDocument`, but goes from HTML to
the same `Layout` of finished pages, and shares fonts, shaping, codes, SVG images and the PDF
output with everything else ([ADR 8](docs/adr/0008-lay-out-html-with-own-code.md)).

1. `dom.rs` keeps what html5ever reads, and `css/` finds the style of each element: `sheet.rs`
   reads rules, `selector.rs` matches them, `cascade.rs` puts them in order and `property.rs`
   knows each property.
2. `boxes.rs` makes boxes from elements, with counters, list signs and what `::before` and
   `::after` add. `legacy.rs`, `usual.css` and `quirks.css` have what browsers do on their own.
3. `layout.rs` sizes the boxes as if there was one endless page. Taffy does so for blocks, floats,
   flex and grid; lines (`line.rs`) and tables (`table.rs`) are ours.
4. `pages.rs` divides that page. It looks for the last place where a page can end, moves what comes
   after it and repeats the headers of tables. Rows of a grid or a flex box move together.
   `pages/columns.rs` does the same for columns.
5. `paint.rs` finds the places of the elements and then draws the parts of each page, and `sheets.rs` and `render.rs` its margins and what is
   on every page.

The boxes of a table with 5,000 rows or more would take far more memory than its PDF. Rows of its
body therefore keep only their styles, borders and the counters before them, which equal rows
share. `rows.rs` makes their boxes again, 32 rows at a time, for the widths of the columns, for the
heights of the rows, where a page ends within a row, and for the pages that are being drawn. This
costs time and gives the same pages. A table stays whole if its rows depend on each other or on
other parts of the page: with `rowspan`, tables or columns in cells, content with a fixed or
absolute position, page breaks in cells, and SVG images or codes.

Page numbers in the text can change the text. The document is then laid out again until they stay
the same, at most five times. Work runs on a thread with a stack of 128 MB, because elements can
be deep inside of each other.

`foliarch-template` first puts a template together from its files (`compose.rs`) and remembers where
each part comes from, so that a mistake is reported in the file and line that have it. Scribra
then compiles the result once. Values in styles, which Scribra refuses there, are filled in
afterwards and may only have harmless signs.

Word templates (`word/`) stay Word documents. `compose.rs` finds the tags of each part, although Word
divides text into runs as it likes, decides what each block repeats, and moves its tags around those
elements, so that Scribra gets XML with tags in the right places. `finish.rs` reads what comes out
and gives repeated content its own identifiers, and cells the paragraph that they need. All other
parts of the file are copied as they are. The usual reader for DOCX makes the pages, so a
template looks like any other document.

## Differences are data

Each step reports what it drops or approximates to `Diagnostics`, with a stable
code such as `docx.chart`. Strict mode fails if the list is not empty. Code that
ignores content it understands must report it.

## Adding a format

1. Write a reader that produces a model of `foliarch-core`.
2. Add its conversions to the table in `crates/foliarch/src/format.rs`.
3. Connect it in `Engine::convert`.
4. Describe it in `compatibility.json` and run `tools/compatibility.py`.

Decisions with their reasons are in [docs/adr](docs/adr).
