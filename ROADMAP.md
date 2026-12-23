# Roadmap

State on 2026-12-23. The numbers come from [BENCHMARKS.md](BENCHMARKS.md), the
state of each feature from [COMPATIBILITY.md](COMPATIBILITY.md).

## Done: DOCX to PDF and text, first version

Detection, import, layout, PDF and text output, command line, limits, strict
mode, diagnostics, tests, fuzzing and the comparison with LibreOffice.

## Next: the rest of DOCX

The number is that of files in the corpus that contain the feature. Many of
them contain other unsupported features as well.

| Work | Files | Notes |
|---|---|---|
| Comments | 37 | LibreOffice leaves them out by default, so this is an option |
| Shadows, glows, outlines and gradients of ordinary letters | 36 | LibreOffice leaves them out too |
| Spacing between table cells | 20 | LibreOffice ignores it |
| Reflections, inner shadows and soft edges | 6 | |
| Lines of linked text boxes with different widths | 4 | |
| 23 details in one or two files each | 28 | Among them surface charts, `w:eastAsianLayout`, `w:mirrorIndents` and formatting in embedded web pages |

Folio reports each of these when it meets one.

Known differences without a diagnostic:

- Folio divides a few words that LibreOffice leaves whole, such as `Ih-res`,
  because the patterns of both differ.
- LibreOffice counts the space around a hidden paragraph twice; Folio counts it
  once, so text below is higher.
- 39 files of the corpus have another number of pages. LibreOffice moves some
  objects to the next page with their anchor that Folio keeps (`tdf115719`),
  and splits some tables at another row (`tdf119054`).
- An object placed above its own paragraph can cover the text there
  (`floattable-negative-vert-offset`).

## Later

1. Spreadsheets: XLSX and ODS to PDF and CSV. Evaluate IronCalc for formulas.
2. Presentations: PPTX to PDF. The DrawingML reader and shapes can be reused
   once they move out of the DOCX importer.
3. ODT to PDF, with the same model and layout.
4. RTF and the binary formats DOC, XLS and PPT.
5. Writing: DOCX and ODT from the model.
6. Images and SVG as output, from the display list.
7. PDF/A and tagged PDF. The layout has to keep the structure of the document.
8. HTTP server and bindings for C, Python and WebAssembly.

## Technical debt

- The importer and the layout keep a whole document in memory.
- The time limit covers page layout only, and there is no cancellation.
- System fonts are listed on every start.
- Tests use the fonts of the system, so they compare positions with each other
  and not with fixed values.
- `.github/workflows/ci.yml` has never run. Windows and macOS builds are
  type-checked but not tested.
