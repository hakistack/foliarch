<div align="center">

<img src="docs/templates/assets/logo.svg" width="72" height="72" alt="">

# Foliarch

**The native document engine: convert, make, read and search documents from Rust, .NET or the command line.**

![Rust 1.95 or later](https://img.shields.io/badge/Rust-1.95%2B-0f766e)
![.NET 8 or later](https://img.shields.io/badge/.NET-8%2B-0f766e)
![Licence: MPL 2.0](https://img.shields.io/badge/licence-MPL--2.0-0f766e)

[Quick start](#quick-start) ·
[HTML templates](#pdf-from-html-templates) ·
[Word templates](#pdf-and-word-files-from-word-templates) ·
[Documents from code](#pdf-from-code) ·
[Scans and search](#read-and-search) ·
[Compatibility](COMPATIBILITY.md) ·
[Benchmarks](BENCHMARKS.md)

</div>

![A Word document, a PowerPoint slide and an Excel sheet as PDF pages](docs/images/office.png)

<p align="center"><sub>A Word document, a slide and a workbook, converted to PDF by Foliarch. The files are in
<a href="docs/samples">docs/samples</a>.</sub></p>

Foliarch is written in Rust and does its work inside your process. It needs no LibreOffice, no
Microsoft Office, no Java, no browser and no Node.js.

| Task | What Foliarch does |
|---|---|
| **Convert** | Word, Excel, PowerPoint, OpenDocument, RTF, CSV and HTML to PDF or plain text |
| **Make** | PDF files from HTML or Word templates with data, or from code, with tables, charts and QR codes |
| **Archive** | PDF/A for the long term and PDF/UA for screen readers |
| **Read** | Text from scanned pages and pictures, with networks that run on your processor |
| **Search** | Thousands of documents in one index, in spite of typing errors, or by asking a question |

It is an early version. [COMPATIBILITY.md](COMPATIBILITY.md) lists feature by feature what works
and what does not, and [ROADMAP.md](ROADMAP.md) says what comes next.

## Quick start

```sh
cargo install foliarch-cli    # needs Rust 1.95 or later

foliarch convert docs/samples/proposal.docx -o proposal.pdf
foliarch convert documents/ -r --to pdf --outdir out/
foliarch extract-text docs/samples/budget.xlsx
```

[The guide to the command line](docs/command-line.md) has the rest.

**From Rust**

```rust
use foliarch::{ConvertOptions, Engine, Format};

let engine = Engine::builder().build();
let options = ConvertOptions::new(Format::Pdf);
let (pdf, report) = engine.convert(&docx, &options)?;
for problem in &report.diagnostics {
    eprintln!("{}: {}", problem.code, problem.message);
}
```

One `Engine` can serve many threads and shares the loaded fonts between them.

**From C#**

```csharp
using var converter = new Foliarch.DocumentConverter();
converter.ConvertFile("report.docx", "report.pdf");
```

The package is for .NET 8 and later on Windows x64 and Linux x64. It is not on nuget.org yet:
`sdks/dotnet/build.sh` puts it in `sdks/dotnet/artifacts`, a folder that
`dotnet add package Foliarch --source` takes. [Its README](sdks/dotnet/README.md) shows all it does.

## What it reads

| | Formats |
|---|---|
| Text documents | DOCX, DOCM, DOTX, DOTM · DOC, DOT (Word 97 to 2003) · ODT, OTT, FODT · RTF |
| Workbooks | XLSX, XLSM, XLTX, XLTM, XLSB · XLS, XLT (Excel 97 to 2003) · ODS, OTS, FODS · CSV, TSV |
| Presentations | PPTX, PPTM, POTX, POTM, PPSX, PPSM · PPT, PPS, POT (PowerPoint 97 to 2003) · ODP, OTP, FODP |
| Drawings | ODG, OTG, FODG |
| Web | HTML with CSS |
| Scans | PDF, PNG, JPEG, TIFF, BMP, GIF |

All of them become PDF or plain text. Formulas without a stored result are calculated, with about
460 of Excel's functions.

## PDF from HTML templates

![An invoice, a report, an account statement and a certificate](docs/images/templates.png)

Write a document in HTML and CSS, and fill it with data. It looks in the PDF as it does on the
screen, with flex, grid, web fonts, shadows and gradients. Paper gets what screens lack: repeated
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
foliarch render docs/templates/invoice.html --data docs/templates/invoice.json -o invoice.pdf
```

The four documents above are [complete templates](docs/templates) to start from.
[The guide](docs/html-templates.md) explains templates, pages, the CSS that works, and the use from
Rust and .NET. [Scribra](https://crates.io/crates/scribra) fills in the data. Foliarch is not a
browser: scripts never run, and nothing is loaded from a network.

## PDF and Word files from Word templates

![A contract with its tags, and the same contract filled](docs/images/word.png)

Whoever writes the contract does so in Word: `{{ customer.name }}` writes a value, and
`{{ for line in lines }}` … `{{ end }}` repeats rows, paragraphs or words. Sample pictures become
logos and QR codes. The result is a PDF file or a Word document again.

```sh
foliarch render docs/templates/contract.docx --data docs/templates/contract.json -o contract.pdf
```

[The guide](docs/word-templates.md) has all tags and what they cannot do.

## PDF from code

![Charts with a watermark, an invoice, and a report with cells of a workbook and a slide](docs/images/code.png)

Invoices, reports and letters also work without HTML, from Rust or C#:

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

There are texts, lists, tables, images and SVG, charts, QR codes and barcodes, boxes with round
corners and shadows, parts side by side, links, a table of contents, watermarks and stamps. They
can hold each other, and any piece can be turned, scaled or made to fit. Tables repeat their header
and footer on every page. A document can mix page sizes, and a receipt gets one page as high as its
content. Text from right to left works too.

Cells of a workbook and slides of a presentation can be part of the text, with their formats and
charts. A long sheet goes on over the pages and repeats the header of its table:

```rust
let (budget, _) = engine.read_workbook(&xlsx, &options)?;
let (review, _) = engine.read_presentation(&pptx, &options)?;
let report = Document::new()
    .with(Text::new("Report to the board").heading(1))
    .with(Sheet::new(budget).name("Budget 2026").range("A4:E17"))
    .with(Slide::new(review, 1).width(330.0).center());
let pdf = engine.write_document(&report)?;
```

Content without room at the sides is an error, and content that a page cuts off is reported. The
pages above come from `cargo run -p foliarch-pdf --example gallery` and `--example invoice`, and
from `cargo run -p foliarch --example board`. In C#,
tables also come from lists of objects, and
[a preview follows the changes in your code](sdks/dotnet/README.md#pdf-documents-from-code).

## PDF for archives and for screen readers

```sh
foliarch convert contract.docx --pdf-standard a-2a,ua-1 --title "Contract" --language en -o contract.pdf
```

| Name | Standard | What it adds | From |
|---|---|---|---|
| `a-2b` | PDF/A-2b | The pages look the same in many years | every format |
| `a-2u` | PDF/A-2u | Their text can also be found and copied | every format |
| `a-2a` | PDF/A-2a | The structure is in the file, too | every format but scans |
| `ua-1` | PDF/UA-1 | A screen reader can read the document | every format but scans |

A document that cannot follow a standard fails and says why. It never becomes a file that only
claims to. [The guide to the standards](docs/pdf-standards.md) says what each needs.

## Read and search

```sh
foliarch convert scan.pdf --ocr-models models/ -o searchable.pdf
foliarch convert invoice.png --ocr-models models/ -o invoice.html
foliarch index archive.idx documents/ -r --ocr-models models/
foliarch search archive.idx 'contrato arendamiento'
```

A scan becomes a PDF file that looks the same and can be searched, or an HTML file with its
tables, in which headers and footers are apart from the text and doubtful words are marked. The
index finds words in spite of typing errors, missing accents and letters that a scan mixes up. With a second model, `--ask`
finds the passages that fit a question, also in another language.

The models are separate files, and Foliarch never downloads anything on its own. They read print
well and handwriting badly.
[Scans](docs/command-line.md#scanned-pages-and-pictures) and
[search](docs/command-line.md#searching-many-documents) have their own instructions.

## Fast and small

Each line is a new process, from start to end:

| Document | Foliarch | The other |
|---|---|---|
| Word document with 23 pages | **0.12 s**, 38 MB | LibreOffice: 2.57 s, 236 MB |
| Workbook with 87 pages | **0.27 s**, 38 MB | LibreOffice: 6.32 s, 211 MB |
| Presentation with 30 slides | **0.67 s**, 69 MB | LibreOffice: 5.37 s, 509 MB |
| HTML table with 10,000 rows | **1.2 s**, 89 MB | Chrome: 4.5 s, 1,917 MB |

These are single documents, and the lead varies: some old workbooks take seven tenths of
LibreOffice's time. [BENCHMARKS.md](BENCHMARKS.md) has all the measurements, also of how close the pages come to
those of Word, LibreOffice and Chrome.

## It tells you what it could not do

Every conversion returns diagnostics: content that was dropped, content that was drawn differently,
and fonts that were replaced. With `--strict`, or `ConvertOptions::strict`, a conversion with any of
these fails and writes nothing.

Fonts decide where lines break. If the fonts of a document are not installed, Foliarch uses the
closest it knows, for example Carlito for Calibri. For the same output on every machine, pass your
own:

```sh
foliarch convert report.docx --to pdf --font-dir fonts/ --no-system-fonts
```

## Safe with documents from strangers

Foliarch treats input as hostile. It limits sizes, nesting, pages and time, and never opens links or
external files. It has no `unsafe` code of its own but for the interface to other languages.
[SECURITY.md](SECURITY.md) describes the limits and what they do not cover.

## Documentation

| Guide | What it covers |
|---|---|
| [Command line](docs/command-line.md) | Conversions, scans, search and questions |
| [HTML templates](docs/html-templates.md) | PDF files from HTML and data |
| [Word templates](docs/word-templates.md) | PDF and Word files from Word documents and data |
| [PDF standards](docs/pdf-standards.md) | PDF/A and PDF/UA |
| [.NET](sdks/dotnet/README.md) | The library for C# |
| [Architecture](ARCHITECTURE.md) | The crates and the path of a document |
| [Benchmarks](BENCHMARKS.md) | Speed, memory and distance from the pages of others |
| [LibreOffice mapping](LIBREOFFICE-MAPPING.md) | Which rules come from where |
| [Dependencies](DEPENDENCY-EVALUATION.md) | The crates that were considered |
| [Contributing](CONTRIBUTING.md) | Tests and the comparison with LibreOffice |

<details>
<summary><b>Foliarch was called Oficrab until version 0.3.0</b></summary>

The crates `oficrab*` on crates.io stay as they are, and new versions come out as `foliarch*`. Only
names changed:

| | Before | Now |
|---|---|---|
| Command | `oficrab` | `foliarch` |
| Crates and modules | `oficrab-pdf`, `oficrab_pdf` | `foliarch-pdf`, `foliarch_pdf` |
| .NET package and namespace | `Oficrab` | `Foliarch` |
| .NET errors | `OficrabException`, `OficrabErrorKind` | `FoliarchException`, `FoliarchErrorKind` |
| Functions of the C interface | `oficrab_convert` | `foliarch_convert` |

Search indexes and models for questions that were made with Oficrab still work. An index gets the
new name when `foliarch index` changes it, and Oficrab cannot read it from then on.

</details>

## Licence

[Mozilla Public License 2.0](LICENSE), because the layout rules are ported from LibreOffice. See
[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
