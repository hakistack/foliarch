# 5. Read pictures with PP-OCRv6

Accepted, 2026-12-24.

## Context

Scanned PDF files and pictures have no text. Tesseract is the usual reader, but it
is a C++ library with 25 years of rules, and porting it would bring its weaknesses
with it: on 40 pages made to look like bad photos it found 35% of the words, or
96.5% after careful preparation of the picture. On clean pages it is excellent.

PaddlePaddle publishes the networks of PP-OCRv6 under the Apache License. They find
and read lines, know the accents of Spanish, and are small. Networks need a runtime;
`rten` is one in pure Rust.

## Decision

`folio-ocr` runs three networks of PP-OCRv6 with `rten`: the tiny detector, the tiny
reader, and the small reader for lines in which the tiny one doubts a letter. On
100 pages that finds 98.93% of the words, against 98.95% with the small models alone,
in about two thirds of their time. Everything
around the networks is Folio's own, above all the order of reading, which the models
do not give.

The models stay outside of the repository and of the binary. `tools/ocr_models.py`
downloads fixed revisions and checks them.

`folio-scan` reads and draws PDF files with hayro 0.7.1, because krilla uses the same
version of its parser.

## Consequences

- Folio finds as many words as Tesseract on clean pages and far more on poor photos,
  but it is slower ([BENCHMARKS.md](../../BENCHMARKS.md)).
- Without the models, pictures stay unread, and Folio says so.
- `rten` needs Rust 1.94, so Folio does.
- What the networks cannot do, such as most handwriting, `¡`, and Cyrillic, Greek,
  Korean and Arabic letters, needs other or retrained models.
