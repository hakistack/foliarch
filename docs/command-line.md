# Command line

```sh
cargo install foliarch-cli    # needs Rust 1.95 or later

foliarch convert report.docx --to pdf
foliarch convert documents/ -r --to pdf --outdir out/ --json
foliarch render invoice.html --data invoice.json -o invoice.pdf
foliarch render contract.docx --data contract.json -o contract.pdf
foliarch inspect report.docx
foliarch extract-text report.docx
foliarch formats
```

`foliarch help` and `foliarch convert --help` list all commands and options.
[HTML templates](html-templates.md), [Word templates](word-templates.md) and
[PDF standards](pdf-standards.md) have their own guides.

## Converting

`convert` runs one conversion per processor, keeps going after a bad file and
exits with 1 if any file failed. It exits with 2, before any work, if the
command itself is wrong. Existing files stay unless you pass `--overwrite`, and
an output file appears only once it is complete.

### Text documents

Tracked changes appear as in LibreOffice: in the colour of their author, with a
bar beside the line. `--accept-changes` prints the final text instead. Text
output always has the changes applied.

### Workbooks

Workbooks are printed with the page setup of each sheet. Cells show the results
that the file stores, even if they are out of date. Files that a program wrote
without Excel often store none; Foliarch calculates those formulas with about 460
of Excel's functions. A cell with any other function stays empty and is reported.

CSV and TSV files are recognised by their extension. Foliarch finds the separator and
the encoding and shows every value as it is written.

### Slides and drawings

Each slide of a presentation becomes a page that shows everything on it, whatever
its animations do. Hidden slides are left out. Each page of a drawing keeps its own size, and
layers that are not for the printer are left out.

### Date, time and folder

Headers, conditional formats and slides can ask for the date and time. They get the local
time, or the one in `--now 2026-12-23T11:04`, which gives the same output every
day. The folder of the file is left out and reported unless you pass
`--show-folder`, so that a document from a stranger cannot reveal your paths.

## Scanned pages and pictures

```sh
python3 tools/ocr_models.py models/    # once; 54 MB

foliarch convert scan.pdf --ocr-models models/ -o searchable.pdf
foliarch extract-text photo.jpg --ocr-models models/
foliarch convert invoice.png --ocr-models models/ -o invoice.html
```

The text comes from neural networks that Foliarch runs itself, on the processor. They
are separate files, and Foliarch never downloads anything on its own. A searchable
PDF keeps its pages as they are and gets invisible text over them. Text that a PDF
already has is taken from the file, without the models.

Tables keep their cells. In plain text, tabs separate them; HTML has the rows, columns and
joined cells, and marks each word that the reader doubts, with how sure it is in percent. Only
tables in pictures are found, not yet those of PDF files that have text of their own.

Headers, footers and page numbers of pictures come before and after the text of their page. HTML
has them in `<header>` and `<footer>`, so that whoever wants only the text can leave these out.
Now and then a caption at the edge of the page or the headline of a single article is among them.

`convert` also says how many words it read and about how many of them may be wrong, and `--json`
has both numbers under `reading`. A batch can so send only its doubtful documents to a person.
The estimate was made for print; of handwriting, up to twice as many words are wrong as it says.

The reader of handwriting and `context.bin` lie in releases of this repository. If GitHub refuses
them, for example after too many requests, the script says so and keeps the other models, 32 MB,
which are enough for clear print. `GITHUB_TOKEN=$(gh auth token)` before the command raises
GitHub's limit.

The networks read Latin letters with their accents, Chinese and Japanese, but not
Cyrillic, Greek, Korean or Arabic. They read print well and handwriting badly: even in
tidy lines, about one letter in seven is wrong, and slanted notes and signatures seldom come
out. Check names and numbers that were written by hand.

`context.bin` lets the reader choose between doubtful letters by those before them, in Spanish,
English, French, German, Italian and Portuguese. About a third of the wrong words of print come out
right with it. Without the file, everything else works as before. `tools/ocr_context.py` is the
script that made it.

From Rust, `EngineBuilder::reading_models` names the directory of the models, and
`Engine::read_scan` returns every word with its place and how sure the reader is.

## Searching many documents

```sh
foliarch index archive.idx documents/ -r --ocr-models models/
foliarch search archive.idx 'contrato arendamiento'
foliarch search archive.idx '"lease of land" -draft' --json
foliarch search archive.idx renta --folder documents/2025 --kind pdf,docx --since 2025-06-01
```

`index` reads documents, scans and pictures into one file, and replaces those that are
in it already. `search` finds words in spite of typing errors, missing accents and
letters that look alike in a scan, such as `rn` for `m`. The last word may be unfinished.
Documents with more of the words come first. For scanned pages, `--json` also says where
on the page each word is, in points. The rules are in the documentation of
`foliarch-search`.

`--folder`, `--kind`, `--since` and `--until` limit the search. A folder includes those
in it and has to be written as it was for `index`: `documents/2025` does not find what
was read as `/home/ana/documents`. The days are those on which the files were last
changed, not dates in their text.

A document that was deleted stays in the index; make the index anew to leave it out.

## Asking questions

```sh
python3 tools/meaning_model.py meaning.model
foliarch index archive.idx documents/ -r --ocr-models models/ --meaning-model meaning.model
foliarch search archive.idx --ask '¿quién paga las reparaciones?' --meaning-model meaning.model
```

With a model, the index also keeps what each passage is about. `--ask` then finds the
passages that fit a question best, also when they use other words or another language.
It shows one passage of each document and does not write answers of its own. There is
always a best passage, even if none answers the question.

The script needs Python with NumPy and downloads 490 MB, from which it writes a file of
128 MB. The model is multilingual-e5-small, under the MIT License, and Foliarch runs it on
the processor.

An index needs the model from the start: one that was made without it has to be made
anew.
