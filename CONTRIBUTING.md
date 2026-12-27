# Contributing

## Checks

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
tools/compatibility.py --check
```

The tests build their documents in code and use the fonts of the system. They
compare positions with each other, not with fixed numbers, so any font works.

## Comparing with LibreOffice

A change to the layout needs a comparison, because one rule often affects many
documents. LibreOffice's own test files are a good corpus:

```sh
git clone --depth 1 -b libreoffice-26.8.3.1 https://github.com/LibreOffice/core
cargo build --release
tools/compare_reference.py core/sw/qa --work /tmp/compare
```

For workbooks, use `core/sc/qa` and `core/chart2/qa` with `--types xlsx xlsm`. For
presentations, use `core/sd/qa` and others with `--types pptx`. For documents of Word 97 to
2003, use `--types doc`, for workbooks of Excel 97 to 2003 `--types xls`, for
OpenDocument `--types odt fodt`, `--types odp fodp` or `--types odg fodg`, for RTF
`--types rtf`, and for presentations of PowerPoint 97 to 2003 `--types ppt`.

It needs `soffice` and `pdftotext`. The first run takes about ten minutes; later
ones take about two, because they reuse the PDFs of LibreOffice until Foliarch
substitutes fonts differently.

Keep `report.json` from before your change and look at the files that got worse.
LibreOffice is sometimes wrong. Then say so in a comment instead of copying it.

## Comparing with Word

Word documents follow Word where it differs from LibreOffice. The tests of
docxide-pdf contain documents with the PDF files that Word made of them:

```sh
git clone --depth 1 https://github.com/sverrejb/docxide-pdf
tools/compare_reference.py docxide-pdf/tests/fixtures --work /tmp/word --pdf reference.pdf
```

Look at the second summary, `with_twins_of_all_fonts`. It covers the files whose fonts
have a free twin with the same widths. In the others the fonts differ, not the layout.
Many of the documents were collected on the web and belong to others, so do not copy
them into this repository.

## Comparing with a browser

HTML follows Chrome, which prints a page with

```sh
chrome --headless --no-pdf-header-footer --print-to-pdf=chrome.pdf page.html
```

A page has to have `@page` with a size and the same fonts for both. Compare the places of the
words (`pdftotext -bbox`) and look at both pages side by side. Where Chrome is weak in print,
such as in repeated headers and margins with content, follow the specification instead.

## Rules

- Content that Foliarch understands but does not draw must be reported as a
  diagnostic. Never drop it silently.
- Name the origin of a rule that comes from LibreOffice: file and function.
- Add a test for behaviour that users can see. State the feature's status and
  limits in `compatibility.json`.
- `foliarch-core`, `foliarch-layout` and `foliarch-ooxml` do not depend on each other's
  internals; see [ARCHITECTURE.md](ARCHITECTURE.md).

## Unsafe code

Foliarch has no `unsafe` code, and the compiler refuses it in every crate under `crates/`
(`unsafe_code = "forbid"` in `Cargo.toml`). The one exception is `sdks/native`, which
other languages call: a C interface takes pointers, and safe code cannot follow them.
Convenience is no reason for another one.
If something cannot be done without it, or measurements show that safe code is too
slow:

- Allow it in that one crate, and say in the change why safe code and existing crates
  do not do.
- Keep the block as small as possible, behind a function that is safe to call with
  any argument.
- Write a `// SAFETY:` comment above the block that names each condition and why it
  holds.

Prefer dependencies without `unsafe` code, too, and name it in
[DEPENDENCY-EVALUATION.md](DEPENDENCY-EVALUATION.md) if a new one has much.

## Libraries for other languages

`sdks/native` is the library that all of them load. Its settings, requests and reports are
JSON, so a new option needs no new function; `sdks/native/src/lib.rs` describes them. An
SDK has a folder of its own beside it.

`sdks/dotnet/build.sh` makes the NuGet package in `sdks/dotnet/artifacts` and tests it. Its
first lines say what it needs. The tests use the package and run on Linux; to try the Windows
library, start `Foliarch.Tests.dll` with the `dotnet.exe` of Windows.

## Reading pictures

The tests of the reader's own steps need no models. This one does:

```sh
python3 tools/ocr_models.py models/
FOLIARCH_OCR_MODELS=$PWD/models cargo test --release -p foliarch --test scan -- --include-ignored
```

A change to `foliarch-ocr` needs a comparison on whole pages whose text is known, because
the order of reading depends on the page. [BENCHMARKS.md](BENCHMARKS.md) names them.

## Fuzzing

```sh
cargo +nightly fuzz run document_xml -- -max_total_time=600
```

Put `word/document.xml` of a few real files in `fuzz/corpus/document_xml` first. The
target `convert` takes whole files of any format; PDF files, pictures, RTF and OpenDocument files
in a single XML file are the most useful ones there, because they are not packed.
The target `sheet_xml` takes the XML of a worksheet, a zero byte and
`xl/styles.xml`. A table, a pivot table and a chart can follow, each after a zero
byte. The target `sheet_records` takes the parts of an XLSB file: five lengths with two bytes
each, then the workbook, the styles, the shared strings, a table, a pivot table and the
sheet. The target `slide_xml` takes the parts of a presentation in the same way; the
file says which. The target `open_xml` takes the content of
an ODS file, its styles and a chart. The target `word_binary` takes the streams of a DOC
file: the lengths of `WordDocument` and the table stream in four bytes each, then both
and `Data`. The target `workbook_binary` takes the stream `Workbook` of an XLS file, and
`slide_binary` the stream `PowerPoint Document` of a PPT file. The target `table_text`
takes CSV files, `html_text` HTML, `template_text` a template, and
`template_word` what is inside of `<w:body>` in a Word template. The target `metafile` needs EMF, WMF, BMP and TIFF files in
`fuzz/corpus/metafile`; LibreOffice has many in `emfio/qa` and `vcl/qa`.
