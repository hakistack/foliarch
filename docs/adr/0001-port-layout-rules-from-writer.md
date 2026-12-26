# 1. Port the layout rules of LibreOffice Writer

Accepted, 2026-12-22.

## Context

Foliarch should replace headless LibreOffice, so its pages must break where
LibreOffice's do. The OOXML standard does not define line heights, page breaks
or the shrinking of spaces. The alternatives were:

- Generate Typst, as office2pdf does. Typst has its own rules for lines and
  pages, which Foliarch could not change where Word differs.
- Use a general text layout crate such as Parley or cosmic-text. They break
  lines, but have no tab stops, pages, footnotes or Word spacing.
- Write a layout engine with the rules of Writer.

## Decision

Foliarch has its own layout engine. Its rules are read from the source of
LibreOffice 26.8.3.1 and rewritten in Rust. Comments name the origin. Shaping,
bidirectional text and line break opportunities come from crates.

## Consequences

- Foliarch is under the MPL 2.0, like the rules it ports.
- The comparison with LibreOffice can measure every rule.
- Where LibreOffice is known to be wrong, Foliarch may differ on purpose. An
  example is the margins of a continuous section.
