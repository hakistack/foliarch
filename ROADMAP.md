# Roadmap

State on 2026-12-23. The numbers come from [BENCHMARKS.md](BENCHMARKS.md), the
state of each feature from [COMPATIBILITY.md](COMPATIBILITY.md).

## Done: DOCX to PDF and text, first version

Detection, import, layout, PDF and text output, command line, limits, strict
mode, diagnostics, tests, fuzzing and the comparison with LibreOffice.

## Done: XLSX to PDF and text, first version

Cells with their formats, styles of tables and pivot tables, conditional formats,
charts with the types of Office 2016, sparklines, shapes, pictures and controls, on pages that are divided as
in Calc.

## Done: CSV and TSV to PDF and text

The separator and the encoding are found on their own. Values stay as written, on
pages like those of a new sheet in Calc.

## Next: the rest of XLSX

| Work | Files | Notes |
|---|---|---|
| Maps in charts | 1 | The file has no outlines of the countries, only a cache for Bing without a public description |
| More functions | 6 | `FORECAST.ETS`, `LAMBDA`, `FORMULATEXT`, `VDB` from within a period, areas over several sheets, calculations with whole columns. Only cells without a stored result need them |

Known differences without a diagnostic:

- Dates and times in headers look as in the United States, `12/23/2026` and
  `11:04 AM`, like dates in cells. Excel follows the settings of the system.
- The styles of pivot tables follow the text and drawings of ECMA-376. Pages
  that Excel printed are needed to check them.
- The charts of Office 2016 follow pictures and descriptions by Microsoft.
  Pages that Excel printed are needed to check them.
- Shadows in charts were compared with one picture of bars in Excel. That those
  of lines, sectors and areas lie behind all points, too, is an assumption, and
  so is the exact angle of shadows that lean.
- Some charts have other steps on an axis, or turn or wrap long labels
  differently (`tdf90839-3`, `chart_label_text_break`).
- Calculated cells follow Excel where it differs from Calc. The results were
  compared with those that Excel stored; the details of functions that no file
  had come from Microsoft's descriptions, whose examples are tests. Prices of
  bonds follow the library ExcelFinancialFunctions, whose results of Excel 2010
  agree (BENCHMARKS.md).
- Text is sorted and compared letter by letter, not by the rules of a language.
- The printed area does not grow for the shadow of an object
  (`ConditionalFormattingSamples`).

## Next: the rest of DOCX

The number is that of files in the corpus that contain the feature. Many of
them contain other unsupported features as well.

| Work | Files | Notes |
|---|---|---|
| Comments | 37 | LibreOffice leaves them out by default, so this is an option |
| Shadows, glows, outlines and gradients of ordinary letters | 36 | LibreOffice leaves them out too |
| Spacing between table cells | 20 | LibreOffice ignores it |
| Reflections, inner shadows and soft edges | 6 | |
| Bevels and inner shadows in charts | 1 | |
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

1. Presentations: PPTX to PDF. The DrawingML reader and shapes can be reused, as
   workbooks do, but should move out of the DOCX importer first.
2. ODS to PDF, with the same model and layout as XLSX.
3. ODT to PDF, with the same model and layout.
4. RTF and the binary formats DOC, XLS and PPT.
5. Writing: DOCX and ODT from the model.
6. Images and SVG as output, from the display list.
7. PDF/A and tagged PDF. The layout has to keep the structure of the document.
8. HTTP server and bindings for C, Python and WebAssembly.

## Technical debt

- Workbooks use the readers for themes, shapes and charts in
  `folio-ooxml::docx`. Their diagnostics therefore start with `docx.`, also for
  workbooks.
- The importer and the layout keep a whole document in memory.
- The time limit covers page layout only, and there is no cancellation.
- System fonts are listed on every start.
- Tests use the fonts of the system, so they compare positions with each other
  and not with fixed values.
- `.github/workflows/ci.yml` has never run. Windows and macOS builds are
  type-checked but not tested.
