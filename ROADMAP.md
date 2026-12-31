# Roadmap

State on 2026-12-26. The numbers come from [BENCHMARKS.md](BENCHMARKS.md), the
state of each feature from [COMPATIBILITY.md](COMPATIBILITY.md).

## Done: DOCX to PDF and text, first version

Detection, import, layout, PDF and text output, command line, limits, strict
mode, diagnostics, tests, fuzzing and the comparison with LibreOffice.

## Done: DOC to PDF and text, first version

Documents of Word 97 to 2003: text and its formatting, styles, lists, tables, frames,
headers, notes, fields, tracked changes, pictures, shapes, text boxes and WordArt.

## Done: XLSX to PDF and text, first version

Cells with their formats, styles of tables and pivot tables, conditional formats,
charts with the types of Office 2016, sparklines, shapes, pictures and controls, on pages that are divided as
in Calc.

## Done: XLSB to PDF and text, first version

Binary workbooks of Excel 2007 and later, with everything that Foliarch shows of XLSX files.

## Done: XLS to PDF and text, first version

Workbooks of Excel 97 to 2003: cells with their formats, formulas, conditional formats,
page setup, headers, links, filters, pictures, shapes, form controls, charts and chart
sheets.

## Done: CSV and TSV to PDF and text

The separator and the encoding are found on their own. Values stay as written, on
pages like those of a new sheet in Calc.

## Done: ODS to PDF and text, first version

Cells, styles and data styles with their languages, page styles, conditional
formats, shapes, pictures, form controls, comments that are shown, and charts.

## Done: ODT to PDF and text, first version

Paragraphs, lists, tables, sections with columns, page styles with headers and footers,
notes, fields, tracked changes, frames, shapes, charts and formulas.

## Done: ODP to PDF and text, first version

Masters, placeholders, outlines, tables, shapes, pictures, charts, formulas, and dates
in many languages, one page for each slide.

## Done: ODG to PDF and text, first version

Pages of any size, layers, connectors, dimension lines, arrowheads, hatches, dashes,
gradients in all forms, text along a path, and everything that slides have.

## Done: RTF to PDF and text, first version

Text in all code pages, styles, lists of Word 95 and later, tables, sections, headers,
notes, fields, equations, pictures and shapes.

## Done: PPTX to PDF and text, first version

Masters and layouts, placeholders, lists, tables with the styles of Office,
charts, SmartArt, links and fields, one page for each slide.

## Done: PPT to PDF and text, first version

Presentations of PowerPoint 97 to 2003: masters, colours, styles of text, lists,
placeholders, pictures, shapes, groups, links, headers and footers.

## Done: reading scanned PDF files and pictures, first version

PDF, PNG, JPEG, TIFF, BMP and GIF to text, to PDF files that can be searched and to HTML with
tables. Every word says how likely it is right, and every document how many are probably wrong.

## Done: searching in many documents, first version

An index in one file, words with errors, phrases, excluded words, places on scanned
pages, and filters by folder, kind of document and day of the last change. With a model,
questions find passages that say the same in other words or another language.

## Done: PDF documents from code

Pages, headers and footers, styles, texts, images, links, lists, tables, boxes, parts side
by side, tables of contents, charts, QR codes, barcodes and layers for whole pages, in Rust and
in the library for .NET, which also has a preview that follows changes in the code.

Also pages of different sizes in one document, pages as high as their content, table footers on
every page, pieces that are turned, scaled or covered by others, boxes that go on in the next
line, shadows, SVG images and text from right to left.

## Done: PDF files from HTML templates, first version

HTML with CSS on pages, without a browser: blocks, flex, grid, floats, tables, columns, web fonts,
`@page` with headers and page numbers, QR codes and barcodes. Templates with layouts and
parts that Scribra fills, for Rust, .NET and the command line.

## Done: Word documents as templates, first version

Values, repeated rows, paragraphs and words, conditions, pictures, QR codes, barcodes and links in
Word documents, which become PDF files or Word documents, for Rust, .NET and the command line.
[The guide](docs/word-templates.md#what-does-not-work) has the known limits.

## Done: PDF/A and accessible PDF files, first version

PDF/A-2b and 2u from every format. PDF/A-2a and PDF/UA-1 from every format but scans, with
headings, lists, tables, links, notes, descriptions and languages. Printed areas of sheets are
tables, and slides are read from their title on.

## Next: the rest of HTML

1. `clip-path`, `filter`, `mix-blend-mode`, `::first-letter`, `writing-mode` and `subgrid`.
2. Looking faster for the rules of an element, by the classes of the elements around it.
3. The text of `<svg>` as text. It is drawn as shapes, which nobody can search or copy.

Known limits are in [the guide](docs/html-templates.md#what-works-and-what-does-not).

## Next: the rest of documents from code

In this order:

1. Sheets and slides inside of HTML and Word templates. Documents from code have them.
2. Electronic invoices (Factur-X), which are PDF/A-3 files with the data in XML.
3. Existing PDF files: joining, dividing, stamping, encrypting, signing, forms.

Known limits: a table in a cell over several rows does not repeat its header where a page
ends between those rows. Content that cannot be divided and is higher than its page is cut
off, which is reported as `document.overflow`. Only the first page of a part can have another
header and footer. Filters in SVG images, such as a blur, are left out, which is reported as
`document.svg`. A sheet that is much wider than the page gets too small to read, which is reported
as `sheet.scale`; its columns never continue on another page.

## Next: the rest of searching

| Work | Notes |
|---|---|
| Counts by folder, date or kind of document | The index has the labels for it |
| Dates of documents | Filters use the day on which the file was changed. Foliarch does not read when a document was written |
| Words that OCR joined or divided | Not found as one word |
| Rare words before common ones | All words of a query count the same, except in questions |
| Several answers from one document | A question finds the best passage of each document only |
| Hundreds of thousands of passages | A question is compared with every passage |
| Pages of documents that are not scans | Their text is one field without pages |
| Chinese and Japanese | The text is not divided into words or passages |
| Removing documents on the command line | The library can do it |

## Next: the rest of reading

| Work | Notes |
|---|---|
| Handwriting | Read only in part, slanted notes and signatures hardly at all. More transcribed lines like those in forms would help most |
| Tables of PDF files with text, and tables turned against the rest of the page | Only tables in pictures that lie like the other text are found |
| Headers and footers of pages | They stay in the text. The network that finds tables also knows them |
| Links, forms and bookmarks of PDF files that get text | Left out and reported as `pdf.extras`; an update of the file instead of a copy of its pages would keep them |
| HEIC and WebP | The formats of many phones |
| The Spanish `¡` | Only the reader for handwriting knows it, and it sees only doubtful words |
| Marks in boxes | Some are read as letters |

## Next: the rest of PPTX

| Work | Files | Notes |
|---|---|---|
| Some layouts of SmartArt without a stored drawing | 0 | Curved lists, gears, step down processes and clusters of hexagons are reported and left out, as are results with shapes outside of the diagram |
| Objects with depth or seen from a side | 27 | Drawn flat. Most are tests of this feature |
| Reflections, inner shadows and soft edges | 7 | The same as in DOCX |
| Letters filled with a gradient or pattern | 4 | Drawn in one colour |
| Compressed fonts inside the file | 3 | MicroType Express |
| Notes and handouts | | As an option |

Known differences without a diagnostic:

- Nothing was compared with PowerPoint itself, except the size of shrunk text,
  which follows pictures of PowerPoint in LibreOffice's tests.
- Shapes of SmartArt that Foliarch arranges are sometimes a few millimetres from
  where Office puts them, and one of five font sizes is another one.
- Text that a camera turns is at another place than in LibreOffice (`tdf128206`).
- Rows of tables do not grow for vertical text (`tdf100926`).
- Small bullets stand on the line of the text. LibreOffice puts them higher.

## Next: the rest of ODS

| Work | Files | Notes |
|---|---|---|
| Hatches | | Drawn as a pattern of squares instead of lines |
| Shapes on charts, data tables, details of 3D charts | | Reported as `odf.chart` |
| Backgrounds and borders of pages and headers | 5 | Reported as `ods.page-look` |
| Sparklines | 2 | |
| Styles of pivot tables, printed lists of comments | | The cells of a pivot table are shown as stored |

Known differences without a diagnostic:

- An object that reaches beyond the printed cells ends with them. Calc also shows
  it in the margin of the page.
- Long names of categories stand on two lines where Calc turns them, in charts
  that Excel wrote (`chart_axis_scaling_import_xml_MSO15`).
- Radio buttons are stretched if the cells below them have another size than
  when the file was written (`tdf129552`).
- In a table from right to left, an object can start on another page (`tdf137082`).
- Numbers below 0.000001 in the general format show fewer digits than in Calc
  (`tdf129410`).

## Next: the rest of ODT

The number is that of files among the 2,087 of LibreOffice's tests.

| Work | Files | Notes |
|---|---|---|
| Comments | 55 | Left out and reported as `odt.comment` |
| Page styles that follow each other more than once | 24 | The first two are used, reported as `odt.page-sequence` |
| Backgrounds of sections | 23 | Left out and reported as `odt.section-look` |
| Text along a path (Fontwork) | 19 | Stands in straight lines, reported as `odf.text-path` |
| Names of chapters in headers | 19 | The same on all pages, reported as `odt.chapter` |
| Encrypted documents | 8 | Refused |
| Columns of a section inside a table or frame | 3 | Joined, reported as `odt.columns` |
| Shadows of frames | 2 | Left out and reported as `odt.shadow` |
| Metafiles of StarView: masks, hatches, lines of text, old containers | | Left out and reported |

Known differences without a diagnostic:

- Lines below notes at the end of a section, instead of the document, are missing.
- Headings without a style look like other text.
- Text beside an object that is nearly as high as the page can reach into the bottom margin.
  LibreOffice moves it to the next page.
- Files in Chinese or Japanese without their fonts have another number of pages
  (`performance_Text1`: 648 instead of 788).
- Some fields show the value that the file stores (`TextFieldSampleDocument`).

## Next: the rest of ODP and ODG

The numbers are those of files among the 386 presentations and 81 drawings of LibreOffice's
tests.

| Work | ODP | ODG | Notes |
|---|---|---|---|
| Solid shapes and scenes | 11 | 5 | Drawn flat, reported as `odf.extrusion`, or left out as `odf.scene` |
| Embedded media and frames | 9 | 0 | Left out and reported as `odf.object` |
| Pictures as bullets | 5 | 0 | A usual sign, reported as `odf.picture-bullet` |
| Text that follows the contour of its shape | 0 | 4 | Has straight sides, reported as `odf.contour` |
| Opacity that changes in another direction than the colours | 0 | 1 | The same everywhere, reported as `odf.opacity` |
| Soft edges | 0 | 1 | Hard, reported as `odf.soft-edge` |
| Notes and handouts | | | As an option, like those of PPTX |

Known differences without a diagnostic:

- Lines can be closer together than in LibreOffice in files of OpenOffice 3 (`SlideTest2`).
- Text of embedded documents is stretched with their frame.
- Drawings without any style, which some programs write, are blue with black text. LibreOffice
  gives them the green and the larger white text of its newest template.
- PDF files as pictures show the picture that the document stores beside them. Without one they are
  left out, which is reported.
- Glows reach half as far as in LibreOffice.
- Elliptical gradients that are transparent shrink in proportion towards a point, not a line.

## Next: the rest of RTF

The number is that of files among the 658 of LibreOffice's tests.

| Work | Files | Notes |
|---|---|---|
| Comments | 6 | Left out and reported as `rtf.comment` |
| Pictures of old Macs | | Left out and reported |
| Date of printing | 1 | Left out and reported as `rtf.date` |

Known differences without a diagnostic:

- Nothing was compared with Word itself.
- Files that write the format of sections inside a note that never ends get other pages
  (`forcepoint80-1`).
- Tables that have more cells than edges look different in LibreOffice.

## Next: the rest of XLSX

| Work | Files | Notes |
|---|---|---|
| Objects with depth or seen from a side | 2 | Drawn flat |
| Maps in charts | 1 | The file has no outlines of the countries, only a cache for Bing without a public description |
| More functions | 6 | `FORECAST.ETS`, `LAMBDA`, `FORMULATEXT`, `VDB` from within a period, areas over several sheets, calculations with whole columns. Only cells without a stored result need them |

Known differences without a diagnostic:

- Dates and times in headers look as in the United States, `12/23/2026` and
  `11:04 AM`, like dates in cells. Excel follows the settings of the system.
- The styles of pivot tables follow the text and drawings of ECMA-376. Pages
  that Excel printed are needed to check them.
- The charts of Office 2016 follow pictures and descriptions by Microsoft.
  Pages that Excel printed are needed to check them.
- Shadows in charts were compared with one picture of bars in Excel. That those
  of lines, sectors and areas lie behind all points, too, is an assumption, and
  so is the exact angle of shadows that lean.
- Some charts have other steps on an axis, or turn or wrap long labels
  differently (`tdf90839-3`, `chart_label_text_break`).
- Calculated cells follow Excel where it differs from Calc. The results were
  compared with those that Excel stored; the details of functions that no file
  had come from Microsoft's descriptions, whose examples are tests. Prices of
  bonds follow the library ExcelFinancialFunctions, whose results of Excel 2010
  agree (BENCHMARKS.md).
- Text is sorted and compared letter by letter, not by the rules of a language.
- The printed area does not grow for the shadow of an object
  (`ConditionalFormattingSamples`).

## Next: the rest of XLSB

What is left of XLSX is also left of XLSB. Besides:

- Macro sheets are left out and reported as `xlsx.sheet-kind`. LibreOffice prints them.
- Whether icons are in reverse order follows the files that Excel wrote. The
  specification of the bit says the opposite.
- Some programs write formulas without results. They mark them to be calculated and store
  an empty text, 0 or `#N/A`. If a sheet has nothing else, Foliarch calculates its formulas.
- The parts of a file take about 20 times their unpacked size in memory. A workbook with
  131 MB of records needed 2.5 GB.

## Next: the rest of DOCX

The number is that of files in the corpus that contain the feature. Many of
them contain other unsupported features as well.

| Work | Files | Notes |
|---|---|---|
| Comments | 37 | LibreOffice leaves them out by default, so this is an option |
| Shadows, glows, outlines and gradients of ordinary letters | 36 | LibreOffice leaves them out too |
| Spacing between table cells | 20 | LibreOffice ignores it |
| Reflections, inner shadows and soft edges | 6 | |
| Objects with depth or seen from a side | 6 | Drawn flat |
| Bevels and inner shadows in charts | 1 | |
| Lines of linked text boxes with different widths | 4 | |
| 23 details in one or two files each | 28 | Among them surface charts, `w:eastAsianLayout`, `w:mirrorIndents` and formatting in embedded web pages |

Foliarch reports each of these when it meets one.

Known differences without a diagnostic:

- Foliarch divides a few words that LibreOffice leaves whole, such as `Ih-res`,
  because the patterns of both differ.
- LibreOffice counts the space around a hidden paragraph twice; Foliarch counts it
  once, so text below is higher.
- 45 files of the corpus have another number of pages. LibreOffice moves some
  objects to the next page with their anchor that Foliarch keeps (`tdf115719`),
  and splits some tables at another row (`tdf119054`).
- An object placed above its own paragraph can cover the text there
  (`floattable-negative-vert-offset`).
- Two floating tables inside each other are up to 12 points left of where Word
  puts them, if they keep some distances from the text.
- In two of the documents compared with Word, a list label also makes the line
  deeper. The condition is unknown.

## Next: the rest of DOC

| Work | Files | Notes |
|---|---|---|
| Word 6 and 95 | 19 | Refused. They have another header and shorter codes, and their text has the code page of the language |
| Encrypted documents | 3 | Refused, like all encrypted files |
| Comments | | Reported as `doc.comment`; an option, as in DOCX |
| Details of tables, shapes and Asian text | | Reported as `doc.table`, `doc.shape` and `doc.property` |

Known differences without a diagnostic:

- Bordered frames without a width are as wide as their text. LibreOffice gives them the
  width of the column (`Bug61268`).
- An empty line after a title keeps its own size, which the file states. LibreOffice
  gives it that of the title in some files, so its text is lower (`60279`).
- An `IF` field without a stored result shows nothing (`tdf43569`).
- Tables inside headers that lie in other tables can need another page (`fdo66692-2`).

## Next: the rest of XLS

The number is that of files in both sets of test files.

| Work | Files | Notes |
|---|---|---|
| Encrypted workbooks | 5 | Refused, also those with the password that Excel uses for protected ones |
| Excel 5 and 95 | 8 | Refused. They have shorter records, and their text has the code page of the language |
| Comments | 5 | Reported as `xls.comments` if the sheet asks to print them |
| Shapes on charts, surface charts, charts without stored cells | | Reported as `xls.chart-shapes`, `xls.chart-type` and `xls.chart-data` |
| Objects of Excel 95 in newer files | | Reported as `xls.object` |

Known differences without a diagnostic:

- Widths in the file count digits of the default font. Foliarch takes its exact width, as
  Calc does, while Excel rounds it to whole pixels. That makes columns up to a few percent
  wider than in Excel. The width that Excel gives to columns without one is exact.
- LibreOffice gives rows without a height twice the usual one in one file (`45322`), and
  repeats areas in two others (`35564`, `35565`). Foliarch does not.
- Text that is thousands of letters long goes on over empty cells and pages. LibreOffice
  cuts it (`46368`).
- If the default font is a Chinese one that is missing, columns are about a tenth narrower
  than in LibreOffice, which takes another substitute (`Mina`).

## Next: the rest of PPT

The number is that of files in both sets of test files.

| Work | Files | Notes |
|---|---|---|
| Encrypted presentations | 10 | Refused |
| PowerPoint 95 and older | 2 | Refused. They have other records. Files for both 95 and 97 are read |
| Pictures in the PICT format of old Macs | 3 | Left out and reported as `art.image` |
| Vector images in other colours | 3 | They keep their own, reported as `art.image-effect` |
| Objects with depth, lines of several parallel ones | 4 | Drawn flat and as one line, reported as `art.depth` and `art.line` |
| Dates with names of months or days in other languages than English | 1 | Left out and reported as `ppt.date` |
| Notes and handouts | | As an option, like those of PPTX |

Known differences without a diagnostic:

- Nothing was compared with PowerPoint itself. Distances between lines, which it counts
  in shares of the font size, are those that Foliarch uses for PPTX.
- Small bullets stand on the line of the text. LibreOffice puts them higher.
- Foliarch shows the slides of a damaged file for which LibreOffice prints empty pages
  (`57272_corrupted_usereditatom`).
- LibreOffice shows bold text and indents in one file (`tdf131269`) in which Foliarch finds
  neither.

## Later

1. Writing: DOCX and ODT from the model.
2. Images and SVG as output, from the display list.
3. HTTP server and libraries for Python and WebAssembly, beside the one for .NET.
   The one for .NET lacks search, scans with the place of every word, macOS and ARM.

## Technical debt

- Workbooks and presentations use the readers for themes, shapes and charts in
  `foliarch-ooxml::docx`, which should move to a module of their own. Their
  diagnostics start with `docx.` for every format.
- The importer keeps a whole document in memory. So does the layout of presentations, and of
  texts with objects beside the text, notes or links to their own places.
  HTML keeps its elements, and its boxes except those of rows in most long tables, but not its
  pages.
- The time limit covers page layout only, and only HTML can be cancelled.
- System fonts are listed on every start.
- Tests use the fonts of the system, so they compare positions with each other
  and not with fixed values.
