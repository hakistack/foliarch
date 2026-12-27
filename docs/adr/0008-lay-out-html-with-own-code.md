# 8. Lay out HTML with own code

Accepted, 2026-12-26.

## Context

Templates in HTML have to look in a PDF file as they do on a screen, on pages with headers,
numbers and repeated table headers. Foliarch runs without a browser and in one process. The
choices were:

- Turn HTML into a `WordDocument`, which exists already. Its layout follows Word and Writer: it
  has no flex or grid, and other rules for margins, lines and tables.
- Take a whole engine: Blitz, or fulgur, which is built on it. It lays out for windows. Pages have
  to be cut out of the result, and Stylo, its style system, is a large part of Firefox.
- Take small parts for problems with a clear answer, and write the rest.

## Decision

`foliarch-html` reads HTML with html5ever, tokens and selectors with crates of Servo, and sizes
blocks, floats, flex and grid with Taffy. The cascade, the properties, lines, tables, pages and
drawing are own code. The result is the same `Layout` that converted documents have, so fonts,
shaping, codes and PDF output are shared.

`foliarch-template` fills templates with Scribra, whose HTML mode escapes each value for its
place. There is no JavaScript: a template that needs a script would also need a simulated page
around it.

## Consequences

- The size of what works is ours to decide and to test. What does not work is reported.
- Pages are divided with knowledge of rows, lines and boxes, and not by cutting a picture.
- Chrome is the reference for places of words, and the specifications where Chrome is weak in
  print.
- Charts that a script would draw have to be SVG images in the template.
