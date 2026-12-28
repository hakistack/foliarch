# Security

Foliarch is meant for documents from strangers. Please report vulnerabilities in
private to the maintainers, not in a public issue.

## What the engine does

- It opens only the files you name. Links, external images and templates in a
  document are never followed, and macros are never run.
- Formulas in a CSV file are shown as text and never run.
- The name of the folder that a workbook is in is only printed on request
  (`ConvertOptions::folder`, `--show-folder`), even if its header asks for it.
- Parts are read by name from the archive in memory. Nothing is extracted to
  disk, so a path in an archive cannot leave a directory.
- The models for reading pictures are only loaded from the directory you name, and
  nothing is ever downloaded.
- XML that defines entities is refused, which rules out their expansion. A DTD that a file
  names is never read. SVG images may define entities, as some programs write them, but not in
  a loop.
- SVG images for documents from code never open files or addresses. One that asks for more than
  about two million shapes, for example with masks inside of masks, or that has more than 200
  elements inside of each other is an error before anything is drawn.
- HTML never runs scripts and never loads anything from a network. It gets images, fonts and
  style sheets from `data:` addresses and from what the program allows: a folder, files in
  memory, or a function. A path or a symbolic link that leads out of the folder is refused.
- Templates cannot read files or the clock on their own. Values are escaped for the place where
  they land; `sb-html` and `sb-raw`, which do not escape, are off unless the program allows them.
  Values in styles can only have letters, digits and signs that cannot end a declaration or load
  anything. Links with other schemes than `http`, `https`, `mailto`, `tel` and `data` are blocked.
- A Word template takes values as text only: they cannot add elements, fields or tags. Links that
  come from data can only have the schemes `http`, `https`, `mailto` and `tel`. Pictures come from what the
  program allows, up to 256 MB for a document. Files with macros are refused, and the result has none.
- A template stops after 10 seconds, 100 million steps, a million rounds of a loop or 64 MB of
  HTML or XML, and its files can include each other 32 deep. A template that includes itself is an error.
- Foliarch's own crates forbid `unsafe` code ([CONTRIBUTING.md](CONTRIBUTING.md) has the
  rule). Only `sdks/native` has some, to take and return memory when another language
  calls it; it does not look into documents. Dependencies contain some, mostly for the vector instructions of processors.
- The preview of the .NET library is a small web server for the time of development. It only
  listens on the own computer (`localhost`) and only shows the document of the program.
- Output goes to a temporary file in the target directory and is renamed when it
  is complete.

## Limits

`foliarch::Limits` sets them, and the command line has options for the first four.

| Limit | Default | Applies to |
|---|---|---|
| `max_input_bytes` | 256 MiB | the input file |
| `max_expanded_bytes` | 1 GiB | all parts read from the archive together, or the cells of a CSV file or of an OpenDocument spreadsheet at 100 bytes each plus their text, however short the file says that they repeat |
| `max_pages` | 20,000 | pages |
| `max_duration` | none | page layout, checked before every paragraph, table and page; for HTML also styles, boxes and lines |
| `max_container_entries` | 20,000 | files in the archive |
| `max_xml_nodes` | 20,000,000 | one XML part |
| `max_xml_depth` | 256 | nesting of elements, also in HTML |
| `max_image_pixels` | 100,000,000 | one image |

The defaults suit a desktop. A service should lower them.

A small file can also name the same content many times. Some fixed numbers keep that in bounds,
and what is left out is reported: 128 MiB for the formulas of a binary workbook, whose stored
results stay; 256 MiB of formatting and 16 text boxes inside of each other in a DOC file;
400,000 shapes in a DOC, XLS or PPT file, fewer if they are complicated; 5 million characters in
a PPT file; 256 styles that follow each other; and 64 fields inside of each other.

## What the limits do not cover

- Formulas without a stored result can read 100 million cells per workbook, those
  of conditions as many per sheet, and names can stand for each other 200 times
  deep, before Foliarch gives up on them. Hostile workbooks of a few megabytes took up
  to ten seconds and less than 2 GB for that.
- SmartArt without a stored drawing is dropped and reported when it has more than
  2,000 parts or needs more than 20 million steps. The largest diagram of the
  reference corpus needs 82,000.
- `max_duration` does not stop the import, the PDF export or the division of one
  very long paragraph into lines. A paragraph with an object is laid out again for
  each page that it goes on to, so that the time grows with the square of its pages:
  one of 390 pages takes 2 seconds. A service should also run conversions in a process that it can
  stop, with a memory limit.
- PDF files are read and drawn by hayro, whose authors warn that hostile files can
  take long or much memory. `max_duration` is checked before each page that is read.
- The models for reading pictures are trusted. Do not let strangers write to their
  directory.
- The model for questions is checked for damage when it is loaded, but it decides what
  is found. Take it from `tools/meaning_model.py`, which checks what it downloads.
- The checksum of a search index finds damage, not intent. A crafted index can hold
  strange documents, but no more than its size.
- Only HTML can be cancelled from another thread, with a `Stop`. Filling a template cannot, but it
  has its own time limit. The pages of a Word template are not interrupted either; they have
  `max_duration`.
- Style sheets with thousands of rules that each have to be tried for each element take long:
  2,000 such rules and 2,000 elements took 39 seconds. Set `max_duration` for HTML from
  strangers.
- Fonts are trusted. Do not add directories that strangers can write to. Fonts
  embedded in documents are checked before they are used.

## Tests

`cargo test` converts damaged and truncated documents. `fuzz/` has fourteen targets for
`cargo fuzz`: `convert` takes whole files, `document_xml` the main part of a document,
`sheet_xml` a worksheet with its styles, a table and a pivot table, also inside of a report, `sheet_records` the
same parts of a binary workbook, `slide_xml` a slide
with its layout, master and SmartArt, also inside of a report, `open_xml` an OpenDocument spreadsheet with its
styles and a chart, `word_binary` the streams of a DOC file, `workbook_binary` that of
an XLS file, `slide_binary` that of a PPT file, `table_text` CSV files, `metafile`
images that Foliarch converts, `html_text` HTML with its CSS, `template_text` HTML templates, and `template_word` the main part of
a Word template.
On 2026-12-23 the first two ran for ten minutes, `metafile` for five, `sheet_xml` and `slide_xml` for seven, and on 2026-12-24 `open_xml` for seven.
On 2026-12-25 `word_binary`, `workbook_binary` and `slide_binary` ran for 15 minutes
each, in five processes. None of these runs found a crash, time-out or memory error. On the
same day `convert` ran with RTF and OpenDocument files and found two mistakes, a word divided
in a line from right to left and a distance without limit. Two runs of 20 minutes
in four processes followed. The first found a file that took 12 seconds although the limit
was 5, which is now also checked before every page. The second found a picture of a few bytes
that ended the process, because memory was taken for the size that it claims. That is
corrected too: `max_image_pixels` is checked before a picture is unpacked. A last run of the
same length on 2026-12-26 found nothing.

On the same day `sheet_records` ran in five processes. A first run found a nearly empty
sheet that took too long, because the time was not checked while pages without content were
searched. A second one found an area in a column that no sheet has, which stopped builds
that check for overflow. Both are corrected. A last run of 15 minutes, with 50,614 inputs,
found nothing.

Documents that other languages describe were tried on 2026-12-26 with 36,000 changed
descriptions. None ended the process or gave an internal error. Two took 28 seconds in spite of
a limit of 4, because a word of 3,000 letters below a chart was measured again for each of its
lines. That is corrected, in charts of all formats. Another 18,000 then took at most 0.9
seconds each.

On 2026-12-26 `html_text` ran twice for ten minutes in five processes, the second time with 25,079
inputs, and `template_text` for seven minutes with 391,372 inputs. On 2026-12-27, after tables
were changed to need less memory, `html_text` ran for ten minutes in six processes with 28,378
inputs, with 29,167 after pages were written one by one, and with 26,859 after long tables were laid
out in parts. No run found a crash, time-out or memory error. Another 3,000 damaged tables, each
laid out whole and in parts, found a crash with shared borders and rows without cells, which is
corrected. On the same day `template_word` ran for ten minutes in five processes, 727,000 times in
all, and found nothing. It also checks that a document that could be read before can be read after
it was filled. When sheets and slides could be put into reports, `sheet_xml` and `slide_xml` ran for
ten minutes each in four processes, with 120,860 and 106,580 inputs, and found nothing.

On 2026-12-28 the whole project was reviewed, and what was found is corrected. About 32,000
conversions of real and damaged files then ran in a build that checks for overflow. They found
lengths and shares without limit in OpenDocument files, and a coordinate in SVG that stopped such
builds. Both are corrected, and the last 10,116 of them found nothing. Nine targets then ran for
four or five minutes each in five or six processes: `word_binary` with 31,128 inputs,
`workbook_binary` with 34,153, `slide_binary` with 40,326, `metafile` with 371,122, `convert`
with 24,233, `document_xml` with 144,939, `html_text` with 13,674, `sheet_xml` with 63,107 and
`slide_xml` with 54,238. None found a crash, time-out or memory error.
