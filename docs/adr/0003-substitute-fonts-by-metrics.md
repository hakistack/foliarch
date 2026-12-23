# 3. Replace missing fonts by their metrics

Accepted, 2026-12-23.

## Context

LibreOffice asks fontconfig for a font it does not know. On a usual Linux
system it gets DejaVu Sans if the document declares a sans-serif font, and
DejaVu Serif otherwise. That includes Calibri Light, Helvetica and Consolas.
DejaVu is much wider than most fonts, so lines and pages change.

Folio could copy this, which would raise its score in the comparison, or choose
fonts of similar width.

## Decision

Folio looks for a font of similar width by name, then for one of the class that
the document declares. For East Asian and complex scripts, the substitute must
have a glyph for the text.

## Consequences

- Pages stay closer to those of the author than LibreOffice's do when a font is
  missing.
- A comparison with LibreOffice would mostly measure font choice. The tool
  `tools/compare_reference.py` therefore gives LibreOffice the substitutes that
  Folio chose. [BENCHMARKS.md](../../BENCHMARKS.md) reports both results.
