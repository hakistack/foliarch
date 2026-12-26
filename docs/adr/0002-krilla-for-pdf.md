# 2. Write PDF with krilla

Accepted, 2026-12-22.

## Context

PDF output needs font subsetting, text that can be copied, links, an outline
and later tagged PDF and PDF/A. `pdf-writer` and `lopdf` write objects and leave
all of this to the caller. `printpdf` has less control over glyphs. krilla does
it, takes positioned glyphs, and is maintained for Typst.

## Decision

`foliarch-pdf` uses krilla without its `simple-text` feature, because Foliarch shapes
text itself.

## Consequences

- PDF/A and tagged PDF are options of krilla, once the layout keeps the
  structure of the document.
- EMF, WMF and TIFF images need a converter before krilla can draw them.
