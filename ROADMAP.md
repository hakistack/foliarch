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
| Charts | 120 | Needs a chart model and renderer that spreadsheets and slides can share |
| Tracked changes | 105 | LibreOffice prints them with colours and change bars; Folio shows them as accepted. Decide whether to offer both |
| Floating tables across pages | 56 | They go into the text flow now |
| EMF and WMF images | 60 | Convert to outlines and text of the display list |
| Tight wrap | 42 | Use the wrap polygon of the document |
| Equations | 37 | OMML layout; needs the `MATH` table of a font |
| Comments | 34 | LibreOffice leaves them out by default, so this is an option |
| Rotation of shapes and images | 42 | The display list needs a transform |
| Vertical text | 36 | In cells, text boxes and sections |

Known differences without a diagnostic:

- The last line of a page can end with a divided word. Word and LibreOffice move
  the word to the next page unless `allowHyphenationAtTrackBottom` is set.
- Folio divides a few words that LibreOffice leaves whole, such as `Ih-res`,
  because the patterns of both differ.
- `w:line` without `w:lineRule` should keep the rule of the style
  (`tdf125469_singleSpacing`).
- A floating table followed directly by another table overlaps it (`tdf134227`).
- LibreOffice counts the space around a hidden paragraph twice; Folio counts it
  once, so text below is higher.
- A few floating objects end up on another page or in another order
  (`tdf105035_framePrB`, `fdo78420`, `n830205`).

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
