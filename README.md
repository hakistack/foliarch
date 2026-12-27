# Foliarch

**The native document engine.**

Foliarch is a high-performance, embeddable document processing engine written in Rust. It
provides native document conversion, PDF generation, OCR, text extraction, document indexing,
and semantic search without requiring LibreOffice, Microsoft Office, Java, a browser, or
Node.js at runtime.

Convert. Render. Extract. Search.

It is an early version. It reads DOCX, DOCM, DOTX and DOTM; DOC and DOT of Word 97 to
2003; XLSX, XLSM, XLTX, XLTM and XLSB; XLS and XLT of Excel 97 to 2003; PPTX, PPTM, POTX,
POTM, PPSX and PPSM; PPT, PPS and POT of PowerPoint 97 to 2003; ODT, OTT, ODS, OTS,
ODP, OTP, ODG and OTG, also as a single XML file (FODT, FODS, FODP, FODG); RTF; CSV and TSV;
HTML; PDF, PNG, JPEG, TIFF, BMP and GIF. [COMPATIBILITY.md](COMPATIBILITY.md)
lists what works and what does not; [ROADMAP.md](ROADMAP.md) says what comes next.

## Command line

```sh
cargo build --release    # needs Rust 1.94 or later

target/release/foliarch convert report.docx --to pdf
target/release/foliarch convert documents/ -r --to pdf --outdir out/ --json
target/release/foliarch inspect report.docx
target/release/foliarch extract-text report.docx
target/release/foliarch formats
```

`convert` runs one conversion per processor, keeps going after a bad file and
exits with 1 if any file failed. It exits with 2, before any work, if the
command itself is wrong. Existing files stay unless you pass `--overwrite`, and
an output file appears only once it is complete.

Tracked changes appear as in LibreOffice: in the colour of their author, with a
bar beside the line. `--accept-changes` prints the final text instead. Text
output always has the changes applied.

Workbooks are printed with the page setup of each sheet. Cells show the results
that the file stores, even if they are out of date. Files that a program wrote
without Excel often store none; Foliarch calculates those formulas with about 460
of Excel's functions. A cell with any other function stays empty and is reported.

Each slide of a presentation becomes a page that shows everything on it, whatever
its animations do. Hidden slides are left out. Each page of a drawing keeps its own size, and
layers that are not for the printer are left out.

Headers, conditional formats and slides can ask for the date and time. They get the local
time, or the one in `--now 2026-12-23T11:04`, which gives the same output every
day. The folder of the file is left out and reported unless you pass
`--show-folder`, so that a document from a stranger cannot reveal your paths.

CSV and TSV files are recognised by their extension. Foliarch finds the separator and
the encoding and shows every value as it is written.

### Scanned pages and pictures

```sh
GITHUB_TOKEN=$(gh auth token) python3 tools/ocr_models.py models/    # once; 39 MB

target/release/foliarch convert scan.pdf --ocr-models models/ -o searchable.pdf
target/release/foliarch extract-text photo.jpg --ocr-models models/
```

The text comes from neural networks that Foliarch runs itself, on the processor. They
are separate files, and Foliarch never downloads anything on its own. A searchable
PDF keeps its pages as they are and gets invisible text over them. Text that a PDF
already has is taken from the file, without the models.

The token is for the reader of handwriting, which lies in a release of this private
repository. Without access to it the script says so and downloads the other models,
27 MB, which are enough for print.

The networks read Latin letters with their accents, Chinese and Japanese, but not
Cyrillic, Greek, Korean or Arabic. They read print well and handwriting badly: even in
tidy lines, about one letter in seven is wrong, and slanted notes and signatures seldom come
out. Check names and numbers that were written by hand.

### Searching many documents

```sh
target/release/foliarch index archive.idx documents/ -r --ocr-models models/
target/release/foliarch search archive.idx 'contrato arendamiento'
target/release/foliarch search archive.idx '"lease of land" -draft' --json
target/release/foliarch search archive.idx renta --folder documents/2025 --kind pdf,docx --since 2025-06-01
```

`index` reads documents, scans and pictures into one file, and replaces those that are
in it already. `search` finds words in spite of typing errors, missing accents and
letters that look alike in a scan, such as `rn` for `m`. The last word may be unfinished.
Documents with more of the words come first. For scanned pages, `--json` also says where
on the page each word is, in points. The rules are in the documentation of
`foliarch-search`.

`--folder`, `--kind`, `--since` and `--until` limit the search. A folder includes those
in it and has to be written as it was for `index`: `documents/2025` does not find what
was read as `/home/ana/documents`. The days are those on which the files were last
changed, not dates in their text.

A document that was deleted stays in the index; make the index anew to leave it out.

### Asking questions

```sh
python3 tools/meaning_model.py meaning.model
target/release/foliarch index archive.idx documents/ -r --ocr-models models/ --meaning-model meaning.model
target/release/foliarch search archive.idx --ask '¿quién paga las reparaciones?' --meaning-model meaning.model
```

With a model, the index also keeps what each passage is about. `--ask` then finds the
passages that fit a question best, also when they use other words or another language.
It shows one passage of each document and does not write answers of its own. There is
always a best passage, even if none answers the question.

The script needs Python with NumPy and downloads 490 MB, from which it writes a file of
128 MB. The model is multilingual-e5-small, under the MIT License, and Foliarch runs it on
the processor.

An index needs the model from the start: one that was made without it has to be made
anew.

## Library

```rust
use foliarch::{ConvertOptions, Engine, Format};

let engine = Engine::builder().build();
let options = ConvertOptions::new(Format::Pdf);
let (pdf, report) = engine.convert(&docx, &options)?;
for problem in &report.diagnostics {
    eprintln!("{}: {}", problem.code, problem.message);
}
```

`EngineBuilder::reading_models` names the directory of the models for pictures, and
`Engine::read_scan` returns every word with its place and how sure the reader is.

One `Engine` can serve many threads and shares loaded fonts between them. It never
reads the clock: pass `ConvertOptions::now` for workbooks and slides that show the date.

### .NET

`sdks/dotnet` makes the NuGet package `Foliarch` for .NET 8 and later, on Windows x64 and Linux
x64. It is not on nuget.org yet; `sdks/dotnet/build.sh` puts it in `sdks/dotnet/artifacts`, a
folder that `dotnet add package Foliarch --source` takes.

```csharp
using var converter = new Foliarch.DocumentConverter();
converter.ConvertFile("report.docx", "report.pdf");
```

[Its README](sdks/dotnet/README.md) has the rest.

## PDF files from HTML templates

Foliarch lays out HTML with CSS itself, without a browser, and
[Scribra](https://crates.io/crates/scribra) fills in the data. Templates look in the PDF as they
do on the screen: with flex, grid, web fonts, shadows and gradients, and besides with repeated
table headers, page numbers, QR codes and barcodes.

```html
<h1>Invoice {{ invoice.number }}</h1>
<table>
  <tr sb-for="line in invoice.lines">
    <td>{{ line.name }}</td>
    <td>{{ line.quantity * line.price | math.format "N2" }}</td>
  </tr>
</table>
```

```sh
foliarch render invoice.html --data invoice.json -o invoice.pdf
```

[The guide](docs/html-templates.md) explains templates, pages, what CSS works, and the use from
Rust and .NET. [Four complete templates](docs/templates) are an invoice, a report, an account
statement and a certificate. It is not a browser: scripts never run, and nothing is loaded from a
network.

## PDF documents from code

The module `document` of the crate `foliarch-pdf` makes invoices, reports and letters
without a template or HTML:

```rust
use foliarch_pdf::document::{Column, Document, FontLibrary, Limits, Span, Table, Text};

let invoice = Document::new()
    .title("Invoice 42")
    .footer(Text::new("Page ").span(Span::page_number()).center())
    .with(Text::new("Invoice 42").heading(1))
    .with(
        Table::new([Column::fill(), Column::fixed(80.0).right()])
            .header(["Item", "Price"])
            .row(["Paper", "$4.00"]),
    );
let fonts = FontLibrary::new(true, &[""; 0])?;
let pdf = invoice.pdf(&fonts, &Limits::default())?;
std::fs::write("invoice.pdf", pdf.bytes)?;
```

There are texts, images (also SVG), lists, tables, charts, QR codes and barcodes, boxes with
round corners and shadows, parts side by side, links and a table of contents. Boxes, parts,
lists and tables can hold each other. Tables repeat their header and footer on every page, and a
watermark can lie behind or in front of all pages. Any piece can be turned, scaled, made to fit
or covered with a stamp. Parts of a document can have pages of another size with their own header
and numbers, and a receipt gets one page as high as its content. Text from right to left works
too. Content without room at the sides is an error, and content that a page cuts off is
reported. Three examples show whole documents: `cargo run -p foliarch-pdf --example invoice`,
`--example gallery` and `--example pieces`.

The library for .NET has the same, with tables from lists of objects and a preview that
follows changes in the code: [its README](sdks/dotnet/README.md) shows how.

## PDF for archives and for screen readers

```sh
foliarch convert contract.docx --pdf-standard a-2a,ua-1 --title "Contract" --language en -o contract.pdf
foliarch render invoice.html --data invoice.json --pdf-standard a-2b -o invoice.pdf
```

| Name | Standard | What it adds | From |
|---|---|---|---|
| `a-2b` | PDF/A-2b | The pages look the same in many years | every format |
| `a-2u` | PDF/A-2u | Their text can also be found and copied | every format |
| `a-2a` | PDF/A-2a | The structure is in the file, too | text documents, HTML, code |
| `ua-1` | PDF/UA-1 | A screen reader can read the document | text documents, HTML, code |

A level of PDF/A can be combined with `ua-1`. A document that cannot follow a standard fails and
says why; it never becomes a file that only claims to. `ua-1` needs a title, a language, a
description of every image, and headings that skip no level. `--title` and `--language` add the
first two if the document has none. Workbooks, slides, drawings and scans have no structure yet,
and a finished PDF file cannot be changed.

The structure has headings, paragraphs, lists, tables with their header cells, links, notes,
equations, images and languages. In text documents, header cells are those of the rows that are
repeated on every page. Headers and footers of pages count as decoration.

A program can check the form of a file, for example veraPDF, which finds no errors in the examples
of this repository. Only a person can tell whether a description is good or an order makes sense.

In the library these are `ConvertOptions::standards`, `Html::standards` and
`Document::standards`. The date in the file is the one you pass, as Foliarch never reads the clock.

## Foliarch was called Oficrab

The name changed after version 0.3.0. The crates `oficrab*` on crates.io stay as they are, and
new versions come out as `foliarch*`. Only names changed:

| | Before | Now |
|---|---|---|
| Command | `oficrab` | `foliarch` |
| Crates and modules | `oficrab-pdf`, `oficrab_pdf` | `foliarch-pdf`, `foliarch_pdf` |
| .NET package and namespace | `Oficrab` | `Foliarch` |
| .NET errors | `OficrabException`, `OficrabErrorKind` | `FoliarchException`, `FoliarchErrorKind` |
| Functions of the C interface | `oficrab_convert` | `foliarch_convert` |

Search indexes and models for questions that were made with Oficrab still work. An index gets
the new name when `foliarch index` changes it, and Oficrab cannot read it from then on.

## Foliarch says what it could not do

Every conversion returns diagnostics: content that was dropped, content that
was drawn differently, and fonts that were replaced. With `--strict`, or
`ConvertOptions::strict`, a conversion with any of these fails and writes
nothing.

Fonts decide where lines break. If the fonts of a document are not installed,
Foliarch uses the closest it knows, for example Carlito for Calibri. For the same
output on every machine, pass your own fonts:

```sh
foliarch convert report.docx --to pdf --font-dir fonts/ --no-system-fonts
```

## Untrusted documents

Foliarch treats input as hostile: it limits sizes, nesting, pages and time, never
opens links or external files, and has no `unsafe` code of its own but for the interface
to other languages.
[SECURITY.md](SECURITY.md) describes the limits and what they do not cover.

## More

- [docs/html-templates.md](docs/html-templates.md): PDF files from HTML and data
- [ARCHITECTURE.md](ARCHITECTURE.md): crates and the path of a document
- [BENCHMARKS.md](BENCHMARKS.md): speed, and distance from LibreOffice's pages
- [LIBREOFFICE-MAPPING.md](LIBREOFFICE-MAPPING.md): which rules come from where
- [DEPENDENCY-EVALUATION.md](DEPENDENCY-EVALUATION.md): crates considered
- [CONTRIBUTING.md](CONTRIBUTING.md): tests and the comparison with LibreOffice

## Licence

[Mozilla Public License 2.0](LICENSE), because the layout rules are ported from
LibreOffice. See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
