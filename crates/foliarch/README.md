# Foliarch

**The native document engine.**

Foliarch is a high-performance, embeddable document processing engine written in Rust. It
provides native document conversion, PDF generation, OCR, text extraction, document indexing,
and semantic search without requiring LibreOffice, Microsoft Office, Java, a browser, or
Node.js at runtime.

Convert. Render. Extract. Search.

It was called Oficrab until version 0.3.0. Search indexes and models made with it still work.

It is an early version. It reads:

- Word: DOCX, DOCM, DOTX, DOTM, and DOC and DOT of Word 97 to 2003
- Excel: XLSX, XLSM, XLTX, XLTM, XLSB, and XLS and XLT of Excel 97 to 2003
- PowerPoint: PPTX, PPTM, POTX, POTM, PPSX, PPSM, and PPT, PPS and POT of PowerPoint 97
  to 2003
- OpenDocument: ODT, OTT, ODS, OTS, ODP, OTP, ODG and OTG, also as a single XML file
- RTF, CSV and TSV
- HTML with CSS, laid out without a browser
- PDF, PNG, JPEG, TIFF, BMP and GIF

## Command line

```sh
cargo install foliarch-cli

foliarch convert report.docx --to pdf
foliarch convert documents/ -r --to pdf --outdir out/
foliarch extract-text report.docx
```

## Library

```sh
cargo add foliarch
```

```rust
use foliarch::{ConvertOptions, Engine, Format};

let engine = Engine::builder().build();
let options = ConvertOptions::new(Format::Pdf);
let report = engine.convert_file("report.docx", "report.pdf", &options)?;
for problem in &report.diagnostics {
    eprintln!("{}: {}", problem.code, problem.message);
}
```

## PDF files from HTML templates

With the feature `templates`, Foliarch fills HTML with data and lays it out itself:

```rust
use foliarch::template::{Model, Sources, Templates};

let template = Templates::new()
    .sources(Sources::new().folder("templates"))
    .load("invoice.html")?;
let pdf = engine.write_html(&template.html(&Model::new(&invoice)?)?)?;
std::fs::write("invoice.pdf", pdf.bytes)?;
```

The command does the same: `foliarch render invoice.html --data invoice.json -o invoice.pdf`.
[The guide](https://github.com/hakistack/foliarch/blob/main/docs/html-templates.md) has the rest.

## What to expect

Every conversion reports what it dropped, drew differently or replaced, such as fonts
that are not installed. Fonts decide where lines break, so install those of your
documents or name a directory with `--font-dir`.

Pages can differ from those of Microsoft Office. Encrypted files and files older than
Office 97 are refused. Tests ran on Linux; this version was not tested on Windows or
macOS.

Text in scanned pages and pictures needs neural networks, and so do searches by meaning.
They are separate files that these crates do not contain, and the scripts that prepare
them are not public yet. Everything else works without them.

The other crates whose names start with `foliarch-` are parts of this one. Their
interfaces can change in any version.

## Licence

Mozilla Public License 2.0. `THIRD-PARTY-NOTICES.md` in each crate names the projects
that Foliarch builds on.
