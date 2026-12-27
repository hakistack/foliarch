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

- krilla checks PDF/A and PDF/UA while it writes, and Foliarch turns what it finds into
  messages. `Layout::structure` says what the content is; the layout only gives it names
  (`Item::Tagged`), and `foliarch-pdf` puts both together. Without a standard there are no names,
  and files stay as small as before.
- EMF, WMF and TIFF images need a converter before krilla can draw them.
