# Dependency evaluation

Versions, licences and dates are from crates.io on 2026-12-23. The rule: take a
crate for a hard, well-defined problem with a maintained solution, and write the
parts where Word's or Writer's behaviour matters.

## In use

| Crate | Version | Licence | Updated | Why |
|---|---|---|---|---|
| zip | 9.10.1 | MIT | 2026-12 | Reads and checks archives; only deflate, in pure Rust |
| roxmltree | 0.21.3 | MIT/Apache | 2026-12 | A tree suits WordprocessingML, where meaning depends on neighbours. Refuses entities and limits nodes |
| cfb | 0.17.0 | MIT | 2026-12 | OLE containers, to detect old and encrypted files |
| fontdb | 0.24.0 | MIT | 2026-07 | Finds system fonts, also through fontconfig |
| harfrust | 0.16.2 | MIT | 2026-11 | Shaping; the maintained port of HarfBuzz |
| read-fonts | 0.47.0 | MIT/Apache | 2026-11 | Metric tables, already needed by harfrust |
| unicode-bidi | 0.3.18 | MIT/Apache | 2024-12 | The bidirectional algorithm |
| unicode-linebreak | 0.1.5 | Apache | 2023-07 | Line break opportunities. Old, but small and stable |
| hypher | 0.1.8 | MIT/Apache | 2026-09 | Divides words. Contains the TeX patterns with free licences for about 45 languages |
| krilla | 0.8.2 | MIT/Apache | 2026-06 | PDF: [ADR 2](docs/adr/0002-krilla-for-pdf.md) |
| imagesize | 0.14.0 | MIT | 2025-04 | Size of an image before krilla unpacks it; krilla already contains it |
| png | 0.18.1 | MIT/Apache | 2026-02 | Writes converted bitmaps; krilla already contains it |
| flate2 | 1.1.11 | MIT/Apache | 2026-11 | Unpacks EMZ and WMZ; zip already contains it |
| tiff | 0.11.3 | MIT | 2026-02 | Reads TIFF with deflate, fax, JPEG and LZW. Refuses palettes, which `foliarch-image` works around |
| gif | 0.14.2 | MIT/Apache | 2026-04 | Pixels of GIF images whose colours change; krilla already contains it |
| zune-jpeg | 0.5.17 | MIT/Apache/Zlib | 2026-12 | The same for JPEG; tiff already contains it |
| skrifa | 0.42.1 | MIT/Apache | 2026-04 | Reads the outlines of letters that are bent; krilla already contains it |
| subsetter | 0.2.6 | MIT/Apache | 2026 | Checks that fonts inside documents can be copied into a PDF; krilla already contains it |
| tiny-skia | 0.12.0 | BSD | 2026-02 | Draws the outlines of soft shadows and glows |
| hayro | 0.7.1 | MIT/Apache | 2026 | Reads and draws PDF pages in pure Rust. krilla uses the same parser to copy pages, so this version and not the newest avoids a second one: [ADR 5](docs/adr/0005-read-pictures-with-pp-ocr.md) |
| pulp | 0.22.3 | MIT | 2026 | Safe access to the wide registers of the processor, chosen while Foliarch runs, for the networks that read pictures: [ADR 6](docs/adr/0006-run-networks-with-own-code.md) |
| rayon | 1.12.0 | MIT/Apache | 2026 | Shares the work on pictures among threads |
| encoding_rs | 0.8.44 | Apache/MIT, BSD | 2026-10 | Old code pages in metafiles and CSV files |
| libm | 0.2.16 | MIT | 2026 | The error, gamma and Bessel functions for statistics in workbooks; the standard library has none on stable Rust |
| jiff | 1.1.1 | Unlicense/MIT | 2026-12 | The local time, for the command line only; the standard library knows no time zones |
| tempfile | 3.27.0 | MIT/Apache | 2026-03 | Atomic output |
| qrcode | 0.15.0 | MIT/Apache | 2026 | The squares of QR codes. No `unsafe` code, and without its default features no other crates. Foliarch draws them itself |
| usvg | 0.51.0 | Apache/MIT | 2026 | Reads SVG images for documents from code: styles, `use`, units and text as outlines. Without its `system-fonts` and `svgz`. It brings a second version of `skrifa` and `imagesize`. Foliarch draws the result with krilla. `krilla-svg` 0.8.1 does that too, but needs an older `usvg`, `fontdb` and `resvg`; how it turns clip paths into masks was followed |
| html5ever | 0.40.1 | MIT/Apache | 2026 | Reads HTML as browsers do, also when tags are missing. The tree is our own |
| cssparser, selectors | 0.38.0, 0.44.0 | MPL-2.0 | 2026 | Tokens of CSS, and matching of selectors with `:has()`, `:is()` and `:nth-child()`, both from Servo. What properties mean is our own. `selectors` needs `precomputed-hash` 0.1.1 (MIT) for names |
| taffy | 0.17.0 | MIT | 2026 | Sizes of blocks, floats, flex and grid. Lines, tables and pages are our own: [ADR 8](docs/adr/0008-lay-out-html-with-own-code.md) |
| wuff | 0.2.10 | MIT | 2026 | Unpacks fonts in WOFF and WOFF2 files. No `unsafe` code. It limits the size of WOFF2 fonts; Foliarch does so for WOFF. It brings a second version of `brotli-decompressor`. 2,500 damaged fonts gave no panic |
| scribra | 0.1.0 | BSD-2-Clause | 2026-12 | Fills templates with data: compiled once, with limits, places of mistakes and escaping by context. It belongs to the owner of this project |
| rust_decimal | 1.43.0 | MIT | 2026 | Amounts in templates; Scribra calculates with it |
| thiserror, clap, serde, serde_json | | MIT/Apache | 2026 | Errors, arguments, JSON; `serde` reads the documents that other languages send |

## Considered and not used

| Crate | Version | Licence | Reason |
|---|---|---|---|
| office2pdf | 0.12.1 | Apache-2.0 | Generates Typst source, so pages follow Typst's rules. Used for comparison only |
| typst | 0.15.1 | Apache-2.0 | The same: [ADR 1](docs/adr/0001-port-layout-rules-from-writer.md) |
| rwml | 0.1.5 | MIT | Reads DOC and DOCX, edits, and draws preview PDFs with parley. Its public paragraph model has no tab stops, no exact line heights and no rules for keeping lines together. Candidate for reading DOC |
| docx-rs, rdocx | 0.4.22, 0.18.0 | MIT, MIT/Apache | Not examined in depth: both centre on writing or editing documents |
| quick-xml | 0.43.0 | MIT | Faster and smaller in memory, but every reader would keep its own state. Candidate for spreadsheets |
| rustybuzz | 0.20.1 | MIT | No release since 2024; harfrust continues it |
| cosmic-text, parley | 0.19.0, 0.14.0 | MIT/Apache | Break lines by their own rules, without tab stops or pages |
| chrono, time | 0.4.46, 0.3.55 | MIT/Apache | The local time as well, with more crates than jiff |
| ironcalc_base | 0.9.1 | MIT/Apache | A whole engine that calculates a workbook in its own model, with bitcode, chrono, regex, statrs and others. Tried on the workbooks of the corpus without their stored results: 24,650 cells as in Excel, 4,145 different, 11 files with a panic and one without an end. It reads the clock itself, and functions that it does not know result in `#NAME?` instead of a report. `foliarch-calc` only needs `libm` |
| formualizer-eval | 0.18.0 | MIT/Apache | The same, on top of eight arrow crates and rayon |
| pdf-writer, lopdf, printpdf | 0.16.0, 0.48.0, 0.14.0 | MIT and others | Lower level than krilla, or less control over glyphs |
| rten | 0.28.0 | MIT/Apache | Ran the networks of the first version. Its filters for single channels use no wide registers: [ADR 6](docs/adr/0006-run-networks-with-own-code.md) |
| tract | | MIT/Apache | Runs the same networks, not faster than rten |
| ort (bindings) | | MIT/Apache | Needs the native ONNX Runtime, which is about twice as fast as `foliarch-net` |
| ocrs | | MIT/Apache | Reads pictures on rten with models of its own, which know no accents: 79.6% of the words of the test pages |
| rusto | | Apache | PP-OCRv6 on another runtime. The words are as good as Foliarch's, but only two thirds are in the order of reading |
| tesseract (bindings) | 5 | Apache | Needs the native library. Foliarch finds as many words on clean pages and far more on poor photos (BENCHMARKS.md) |
| barcoders | | MIT/Apache | Barcodes. Code 128 and the EAN family need a table and a check digit each, which `document/code.rs` has |
| blitz | 0.3.0-beta | MIT/Apache | Lays out HTML for windows with Stylo, Taffy and Parley. It has no pages, and Stylo is a large part of Firefox |
| fulgur | 0.45.0 | MIT/Apache | HTML to PDF on Blitz and krilla. Its pages follow Blitz, which Foliarch could not change |
| lightningcss | 1.0.0-alpha.72 | MPL-2.0 | Reads all of CSS into its own types, of which a layout needs few; `cssparser` is what it uses itself |
| minijinja, tera, handlebars | 3.1.0, 2.4.0, 6.4.4 | Apache, MIT | Templates as text, which know no HTML and escape every place in the same way |
| pdfium-render | 0.9.8 | MIT/Apache | Needs the native PDFium library |

## Candidates for later phases

Not evaluated beyond licence and activity.

| Crate | Version | Licence | For |
|---|---|---|---|
| calamine | 0.40.0 | MIT | Reading cell values of XLS and ODS; keeps little formatting |
| umya-spreadsheet | 3.1.1 | MIT | Writing XLSX |
| rust_xlsxwriter | 0.107.0 | MIT/Apache | Writing XLSX |
| hayro | 0.10.0 | Apache/MIT | Reading PDF, and rendering it for visual tests |
| vello_cpu, resvg | 0.5.0, 0.51.0 | Apache/MIT | PNG and SVG |
| icu_segmenter | 2.4.0 | Unicode-3.0 | Line breaks in Thai, Lao and Khmer |
| moxcms | 0.9.3 | BSD/Apache | Colour profiles |
| rtf-parser | 0.5.0 | MIT | RTF |
