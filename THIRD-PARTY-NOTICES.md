# Third-party notices

## LibreOffice

The layout rules listed in [LIBREOFFICE-MAPPING.md](LIBREOFFICE-MAPPING.md), the
table of font substitutes in `crates/foliarch-layout/src/fonts.rs`, the table styles
in `crates/foliarch-ooxml/src/xlsx/table_styles.txt`, those of presentations in
`crates/foliarch-ooxml/src/docx/drawing_table_styles.txt` the preset shapes in
`crates/foliarch-core/src/presets.txt` and the names and signs of languages in
`crates/foliarch-calc/src/locales.txt` are derived from LibreOffice 26.8.3.1,
as are the outlines for text in the latter. The preset shapes were first published with the standard ECMA-376.

Copyright the LibreOffice contributors. Licensed under the Mozilla Public
License 2.0, whose text is in [LICENSE](LICENSE). Source:
<https://git.libreoffice.org/core>.

LibreOffice's name is used only to describe origin and comparison. The
LibreOffice project has not reviewed or endorsed Foliarch. No file of its test
suite is part of this repository.

## WordCraft

Rules for lines, lists, raised text and tables in `crates/foliarch-layout` follow measurements of Word that this project published in its notes and
code; [LIBREOFFICE-MAPPING.md](LIBREOFFICE-MAPPING.md) marks them. Copyright 2026
ArtCraft Team and the WordCraft contributors, MIT License or Apache License 2.0.
Source: <https://github.com/storytold/wordcraft>.

## craft-libs

The readers for files of Word, Excel and PowerPoint 97 to 2003 in `crates/foliarch-doc`,
`crates/foliarch-xls`, `crates/foliarch-ppt` and `crates/foliarch-art` were written with [MS-DOC],
[MS-XLS], [MS-PPT] and [MS-ODRAW], which Microsoft publishes, and with the crates
`doc-binary`, `xls` and `ppt-binary` of this project as guides to the structures. Copyright 2026 ArtCraft Team and the craft-libs
contributors, MIT License or Apache License 2.0. Source:
<https://github.com/storytold/craft-libs>.

The reader for binary workbooks (XLSB) in `crates/foliarch-ooxml` was written with [MS-XLSB].

[MS-DOC]: https://learn.microsoft.com/openspecs/office_file_formats/ms-doc
[MS-XLS]: https://learn.microsoft.com/openspecs/office_file_formats/ms-xls
[MS-XLSB]: https://learn.microsoft.com/openspecs/office_file_formats/ms-xlsb
[MS-PPT]: https://learn.microsoft.com/openspecs/office_file_formats/ms-ppt
[MS-ODRAW]: https://learn.microsoft.com/openspecs/office_file_formats/ms-odraw

## HTML standard

The rules in `crates/foliarch-html/src/usual.css` and `quirks.css`, which browsers have for elements
without a style, follow the section "Rendering" of the [HTML standard](https://html.spec.whatwg.org/),
Copyright WHATWG (Apple, Google, Mozilla, Microsoft), Creative Commons Attribution 4.0
International License.

## Encodings of symbol fonts

The tables of Symbol and Zapf Dingbats in `crates/foliarch-layout/src/symbols.rs` are derived
from the files `symbol.txt` and `zdingbat.txt`. Copyright 1991-2011 Unicode, Inc., which
"grants the right to freely use the information supplied in this file in the creation of
products supporting the Unicode Standard". Source:
<https://www.unicode.org/Public/MAPPINGS/VENDORS/ADOBE/>.

## ECMA-376

The styles for pivot tables in `crates/foliarch-ooxml/src/xlsx/pivot_styles.txt` are
derived from presetTableStyles.xml, which Ecma International publishes with
ECMA-376 Part 1, fifth edition. The file itself states no licence. Source:
<https://ecma-international.org/publications-and-standards/standards/ecma-376/>.

## ExcelFinancialFunctions

The rules for days, accrued interest, prices of securities, `AMORLINC` and
`AMORDEGRC` in `crates/foliarch-calc/src/bonds.rs`, and for parts of periods in
`finance.rs`, follow this library, which its authors compared with Excel.
Copyright 2010-2013, Apache License 2.0. Source: <https://github.com/fsprojects/ExcelFinancialFunctions>.

## PP-OCRv6

`tools/ocr_models.py` downloads networks of PaddlePaddle that read pictures. They are
not part of this repository or of a build. The limits in `crates/foliarch-ocr/src/detect.rs`
and the way pictures are prepared for the networks follow the configurations that
are published with them. Copyright PaddlePaddle Authors, Apache License 2.0. Source:
<https://huggingface.co/PaddlePaddle>.

## PP-DocLayout-S

The same script downloads PP-DocLayout-S, a network of PaddlePaddle that finds tables, as
stefanj0 converted it to ONNX. Its weights are those that PaddlePaddle publishes. It is not
part of this repository or of a build. Copyright PaddlePaddle Authors, Apache License 2.0.
Sources: <https://huggingface.co/PaddlePaddle/PP-DocLayout-S> and
<https://huggingface.co/stefanj0/PP-DocLayout-S-ONNX>.

## multilingual-e5-small

`tools/meaning_model.py` downloads multilingual-e5-small, a network that turns texts into
vectors, with its list of tokens. They are not part of this repository or of a build. The
file that the script writes has the numbers of the network with 8 bits. Liang Wang, Nan
Yang, Xiaolong Huang, Linjun Yang, Rangan Majumder and Furu Wei, MIT License. Source:
<https://huggingface.co/intfloat/multilingual-e5-small>.

By its card, it was made from
[Multilingual MiniLM](https://huggingface.co/microsoft/Multilingual-MiniLM-L12-H384) of
Microsoft, which has the tokens of
[XLM-RoBERTa](https://huggingface.co/FacebookAI/xlm-roberta-large) of Facebook AI. Both
are under the MIT License, too.

## Training material of the reader for handwriting

`hand.onnx`, in the release `ocr-hand-1`, is the small reader of PP-OCRv6 (Apache License
2.0, see above), changed by further training. Neither the network nor this material is
part of this repository or of a build. It learned from:

| Material | Authors | Licence |
|---|---|---|
| [GNHK](https://github.com/GoodNotes/GNHK-dataset), training part | Alex W. C. Lee, Jonathan Chung, Marco Lee | CC BY 4.0 |
| [Belfort](https://zenodo.org/records/8041668), without the lines that measure it | Solène Tarride, Tristan Faine, Mélodie Boillet, Harold Mouchère, Christopher Kermorvant | CC BY 4.0 |
| [School notebooks](https://huggingface.co/datasets/ai-forever/school_notebooks_EN), training part | ai-forever | MIT |
| [AIDA handwritten](https://huggingface.co/datasets/caveman273/aida-handwritten) | caveman273 | MIT |
| [German handwriting](https://huggingface.co/datasets/fhswf/german_handwriting) | Fachhochschule Südwestfalen | AFL 3.0 |
| [Handwritten names](https://www.kaggle.com/datasets/landlord/handwriting-recognition) | landlord | CC0 |
| Sentences of [Tatoeba](https://tatoeba.org), written with fonts | Contributors of Tatoeba | CC BY 2.0 FR |
| About 450 families of [Google Fonts](https://github.com/google/fonts) | Their designers | OFL 1.1, Apache 2.0, UFL 1.0 |

The pictures were cut into lines, resized and spoiled as scanners and forms do.

## Texts behind the context of letters

`context.bin`, in the release `ocr-context-1`, says which letters follow others;
`tools/ocr_context.py` counts them. Neither the texts nor the file are part of this repository or of
a build. The file has no run longer than six letters. The texts are:

| Texts | Authors | Licence |
|---|---|---|
| 90 books each in Spanish, English, French, German, Italian and Portuguese; the script has their numbers | Authors who died in 1955 or before; typed by volunteers of [Project Gutenberg](https://www.gutenberg.org) | Free of copyright in the United States and where it ends 70 years after death |
| [Wikinews](https://www.wikinews.org) in the same languages, without French articles changed since 2 January 2025 | Contributors of Wikinews | [CC BY 2.5](https://creativecommons.org/licenses/by/2.5/) and [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |

Notes of Project Gutenberg and the markup of Wikinews were removed.

## Fonts and tables inside hayro

A build contains what hayro needs to read PDF files that lack it: the 14 Foxit fonts
of PDFium (Copyright 2014 PDFium Authors, BSD-3-Clause), the character maps of Adobe (Copyright 1990-2023,
BSD-3-Clause) and a colour profile (CC0). Their licences are in the folders `assets` of the packages
`hayro-interpret` and `hayro-cmap`.

## Crates

A build of Foliarch contains these crates, depending on the platform. Their licence
texts are in the packages on <https://crates.io>. This list was written with
`cargo metadata` and `cargo tree` on 2026-12-26.

| Crate | Version | Licence |
|---|---|---|
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| aho-corasick | 1.1.5 | Unlicense OR MIT |
| alloc-no-stdlib | 2.0.4 | BSD-3-Clause |
| alloc-no-stdlib | 3.0.0 | BSD-3-Clause |
| alloc-stdlib | 0.2.4 | BSD-3-Clause |
| allocator-api2 | 0.2.22 | MIT OR Apache-2.0 |
| anstyle | 1.0.15 | MIT OR Apache-2.0 |
| arrayref | 0.3.9 | BSD-2-Clause |
| arrayvec | 0.7.9 | MIT OR Apache-2.0 |
| base64 | 0.22.1 | MIT OR Apache-2.0 |
| base64 | 0.23.1 | MIT OR Apache-2.0 |
| bitflags | 2.13.2 | MIT OR Apache-2.0 |
| block-buffer | 0.12.3 | MIT OR Apache-2.0 |
| brotli | 8.0.4 | BSD-3-Clause AND MIT |
| brotli-decompressor | 5.0.3 | BSD-3-Clause/MIT |
| brotli-decompressor | 6.4.2 | BSD-3-Clause/MIT |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT |
| bytemuck_derive | 1.12.1 | Zlib OR Apache-2.0 OR MIT |
| byteorder-lite | 0.1.0 | Unlicense OR MIT |
| bytes | 1.12.2 | MIT |
| cfb | 0.17.0 | MIT |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 |
| clap | 4.6.10 | MIT OR Apache-2.0 |
| clap_builder | 4.6.10 | MIT OR Apache-2.0 |
| clap_derive | 4.6.9 | MIT OR Apache-2.0 |
| clap_lex | 1.1.2 | MIT OR Apache-2.0 |
| cmov | 0.5.4 | Apache-2.0 OR MIT |
| color | 0.3.3 | Apache-2.0 OR MIT |
| color_quant | 1.1.0 | MIT |
| constant_time_eq | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| core_detect | 1.0.0 | MIT/Apache-2.0 |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 |
| crossbeam-deque | 0.8.8 | MIT OR Apache-2.0 |
| crossbeam-epoch | 0.9.21 | MIT OR Apache-2.0 |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 |
| crunchy | 0.2.4 | MIT |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 |
| cssparser | 0.38.0 | MPL-2.0 |
| cssparser-macros | 0.7.1 | MPL-2.0 |
| ctutils | 0.4.9 | Apache-2.0 OR MIT |
| data-url | 0.3.2 | MIT OR Apache-2.0 |
| derive_more | 2.1.1 | MIT |
| derive_more-impl | 2.1.1 | MIT |
| digest | 0.11.3 | MIT OR Apache-2.0 |
| dtoa | 1.0.11 | MIT OR Apache-2.0 |
| dtoa-short | 0.3.5 | MPL-2.0 |
| either | 1.19.0 | MIT OR Apache-2.0 |
| encoding_rs | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| equivalent | 1.0.3 | Apache-2.0 OR MIT |
| errno | 0.3.15 | MIT OR Apache-2.0 |
| euclid | 0.22.14 | MIT OR Apache-2.0 |
| fastrand | 2.5.0 | Apache-2.0 OR MIT |
| fax | 0.2.7 | MIT |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 |
| fearless_simd | 0.4.1 | Apache-2.0 OR MIT |
| fearless_simd | 1.4.0 | Apache-2.0 OR MIT |
| filtra_types | 0.1.1 | Apache-2.0 OR MIT |
| flate2 | 1.1.11 | MIT OR Apache-2.0 |
| float-cmp | 0.9.0 | MIT |
| fnv | 1.0.7 | Apache-2.0 / MIT |
| foldhash | 0.2.0 | Zlib |
| font-types | 0.11.3 | MIT OR Apache-2.0 |
| font-types | 0.12.7 | MIT OR Apache-2.0 |
| fontconfig-parser | 0.5.9 | MIT |
| fontdb | 0.24.0 | MIT |
| futures-core | 0.3.34 | MIT OR Apache-2.0 |
| futures-task | 0.3.34 | MIT OR Apache-2.0 |
| futures-util | 0.3.34 | MIT OR Apache-2.0 |
| getrandom | 0.4.4 | MIT OR Apache-2.0 |
| gif | 0.14.2 | MIT OR Apache-2.0 |
| guillotiere | 0.7.0 | MIT/Apache-2.0 |
| half | 2.7.1 | MIT OR Apache-2.0 |
| harfrust | 0.16.2 | MIT |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 |
| hayro | 0.7.1 | Apache-2.0 OR MIT |
| hayro-ccitt | 0.3.0 | Apache-2.0 OR MIT |
| hayro-ccitt | 0.4.0 | Apache-2.0 OR MIT |
| hayro-cmap | 0.1.2 | Apache-2.0 OR MIT |
| hayro-interpret | 0.7.0 | Apache-2.0 OR MIT |
| hayro-jbig2 | 0.3.1 | Apache-2.0 OR MIT |
| hayro-jpeg2000 | 0.3.5 | Apache-2.0 OR MIT |
| hayro-postscript | 0.2.0 | Apache-2.0 OR MIT |
| hayro-syntax | 0.7.2 | Apache-2.0 OR MIT |
| hayro-write | 0.7.0 | Apache-2.0 OR MIT |
| heck | 0.5.0 | MIT OR Apache-2.0 |
| hmac | 0.13.0 | MIT OR Apache-2.0 |
| html5ever | 0.40.1 | MIT OR Apache-2.0 |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 |
| hypher | 0.1.8 | MIT OR Apache-2.0 |
| image | 0.25.10 | MIT OR Apache-2.0 |
| image-webp | 0.2.5 | MIT OR Apache-2.0 |
| imagesize | 0.14.0 | MIT |
| imagesize | 0.15.0 | MIT |
| indexmap | 2.15.0 | Apache-2.0 OR MIT |
| itoa | 1.0.19 | MIT OR Apache-2.0 |
| jiff | 1.1.1 | Unlicense OR MIT |
| jiff-core | 1.1.1 | Unlicense OR MIT |
| jiff-static | 1.1.1 | Unlicense OR MIT |
| jiff-tzdb | 1.0.0 | Unlicense OR MIT |
| jiff-tzdb-platform | 1.0.0 | Unlicense OR MIT |
| js-sys | 0.3.107 | MIT OR Apache-2.0 |
| krilla | 0.8.2 | MIT OR Apache-2.0 |
| kurbo | 0.13.2 | Apache-2.0 OR MIT |
| libc | 0.2.192 | MIT OR Apache-2.0 |
| libm | 0.2.16 | MIT |
| linebender_resource_handle | 0.1.1 | Apache-2.0 OR MIT |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| lock_api | 0.4.14 | MIT OR Apache-2.0 |
| log | 0.4.35 | MIT OR Apache-2.0 |
| markup5ever | 0.40.0 | MIT OR Apache-2.0 |
| md-5 | 0.11.0 | MIT OR Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| moxcms | 0.8.2 | BSD-3-Clause OR Apache-2.0 |
| multiversion_no_op | 1.0.0 | Apache-2.0 OR MIT |
| new_debug_unreachable | 1.0.6 | MIT |
| nix | 0.32.0 | MIT |
| num-bigint | 0.5.1 | MIT OR Apache-2.0 |
| num-complex | 0.4.6 | MIT OR Apache-2.0 |
| num-integer | 0.1.47 | MIT OR Apache-2.0 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 |
| once_cell | 1.21.4 | MIT OR Apache-2.0 |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 |
| paste | 1.0.15 | MIT OR Apache-2.0 |
| pdf-writer | 0.15.0 | MIT OR Apache-2.0 |
| peniko | 0.6.1 | Apache-2.0 OR MIT |
| phf | 0.13.1 | MIT |
| phf | 0.14.0 | MIT |
| phf_generator | 0.13.1 | MIT |
| phf_generator | 0.14.0 | MIT |
| phf_macros | 0.13.1 | MIT |
| phf_macros | 0.14.0 | MIT |
| phf_shared | 0.13.1 | MIT |
| phf_shared | 0.14.0 | MIT |
| pic-scale | 0.7.18 | BSD-3-Clause OR Apache-2.0 |
| pico-args | 0.5.0 | MIT |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT |
| png | 0.18.1 | MIT OR Apache-2.0 |
| polycool | 0.4.0 | MIT OR Apache-2.0 |
| portable-atomic | 1.15.0 | Apache-2.0 OR MIT |
| portable-atomic-util | 0.2.8 | Apache-2.0 OR MIT |
| precomputed-hash | 0.1.1 | MIT |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 |
| psm | 0.1.32 | MIT OR Apache-2.0 |
| pulp | 0.22.3 | MIT |
| pulp-wasm-simd-flag | 0.1.1 | MIT |
| pxfm | 0.2.3 | BSD-3-Clause OR Apache-2.0 |
| qrcode | 0.15.0 | MIT OR Apache-2.0 |
| quick-error | 2.0.1 | MIT/Apache-2.0 |
| quote | 1.0.47 | MIT OR Apache-2.0 |
| r-efi | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| raw-cpuid | 11.6.0 | MIT |
| rayon | 1.12.0 | MIT OR Apache-2.0 |
| rayon-core | 1.13.0 | MIT OR Apache-2.0 |
| read-fonts | 0.39.2 | MIT OR Apache-2.0 |
| read-fonts | 0.47.0 | MIT OR Apache-2.0 |
| reborrow | 0.5.5 | MIT |
| regex | 1.13.2 | MIT OR Apache-2.0 |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 |
| roxmltree | 0.21.3 | MIT OR Apache-2.0 |
| rust_decimal | 1.43.0 | MIT |
| rustc-hash | 2.1.5 | Apache-2.0 OR MIT |
| rustix | 1.1.7 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 |
| scribra | 0.1.0 | BSD-2-Clause |
| scribra-html | 0.1.0 | BSD-2-Clause |
| scribra-runtime | 0.1.0 | BSD-2-Clause |
| scribra-stdlib | 0.1.0 | BSD-2-Clause |
| scribra-syntax | 0.1.0 | BSD-2-Clause |
| selectors | 0.44.0 | MPL-2.0 |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_core | 1.0.230 | MIT OR Apache-2.0 |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| servo_arc | 0.7.0 | MIT OR Apache-2.0 |
| sha1 | 0.11.0 | MIT OR Apache-2.0 |
| sha2 | 0.11.3 | MIT OR Apache-2.0 |
| simd-adler32 | 0.3.10 | MIT |
| simdutf8 | 0.1.5 | MIT OR Apache-2.0 |
| simplecss | 0.2.2 | Apache-2.0 OR MIT |
| siphasher | 1.0.5 | MIT OR Apache-2.0 |
| skrifa | 0.42.1 | MIT OR Apache-2.0 |
| skrifa | 0.50.0 | MIT OR Apache-2.0 |
| slab | 0.4.12 | MIT |
| slotmap | 1.1.1 | Zlib |
| smallvec | 1.16.7 | MIT OR Apache-2.0 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 |
| stacker | 0.1.25 | MIT OR Apache-2.0 |
| strict-num | 0.1.1 | MIT |
| string_cache | 0.11.0 | MIT OR Apache-2.0 |
| strsim | 0.11.1 | MIT |
| subsetter | 0.2.6 | MIT OR Apache-2.0 |
| svgtypes | 0.16.2 | Apache-2.0 OR MIT |
| syn | 2.0.119 | MIT OR Apache-2.0 |
| syn | 3.0.10 | MIT OR Apache-2.0 |
| synstructure | 0.14.0 | MIT |
| taffy | 0.17.0 | MIT |
| tempfile | 3.27.0 | MIT OR Apache-2.0 |
| tendril | 0.5.1 | MIT OR Apache-2.0 |
| thiserror | 2.0.21 | MIT OR Apache-2.0 |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 |
| tiff | 0.11.3 | MIT |
| tiny-skia | 0.12.0 | BSD-3-Clause |
| tiny-skia-path | 0.12.0 | BSD-3-Clause |
| tinyvec | 1.13.3 | Zlib OR Apache-2.0 OR MIT |
| typed-path | 0.13.0 | MIT OR Apache-2.0 |
| typenum | 1.20.1 | MIT OR Apache-2.0 |
| unicode-bidi | 0.3.18 | MIT OR Apache-2.0 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| unicode-linebreak | 0.1.5 | Apache-2.0 |
| unicode-script | 0.5.9 | MIT OR Apache-2.0 |
| unicode-vo | 0.1.0 | MIT OR Apache-2.0 |
| usvg | 0.51.0 | Apache-2.0 OR MIT |
| uuid | 1.30.0 | Apache-2.0 OR MIT |
| vello_common | 0.0.8 | Apache-2.0 OR MIT |
| vello_cpu | 0.0.8 | Apache-2.0 OR MIT |
| wasm-bindgen | 0.2.130 | MIT OR Apache-2.0 |
| wasm-bindgen-macro | 0.2.130 | MIT OR Apache-2.0 |
| wasm-bindgen-macro-support | 0.2.130 | MIT OR Apache-2.0 |
| wasm-bindgen-shared | 0.2.130 | MIT OR Apache-2.0 |
| web-time | 1.1.0 | MIT OR Apache-2.0 |
| web_atoms | 0.3.0 | MIT OR Apache-2.0 |
| weezl | 0.1.12 | MIT OR Apache-2.0 |
| windows-link | 0.101.0 | MIT OR Apache-2.0 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 |
| write-fonts | 0.48.1 | MIT OR Apache-2.0 |
| wuff | 0.2.10 | MIT |
| xmlwriter | 0.1.0 | MIT |
| xmp-writer | 0.3.4 | MIT OR Apache-2.0 |
| yoke | 0.8.4 | Unicode-3.0 |
| yoke-derive | 0.8.4 | Unicode-3.0 |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| zerofrom | 0.1.8 | Unicode-3.0 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 |
| zeroize | 1.9.2 | Apache-2.0 OR MIT |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT |
| zip | 9.10.1 | MIT |
| zlib-rs | 0.6.10 | Zlib |
| zmij | 1.0.23 | MIT |
| zune-core | 0.5.5 | MIT OR Apache-2.0 OR Zlib |
| zune-jpeg | 0.5.17 | MIT OR Apache-2.0 OR Zlib |
