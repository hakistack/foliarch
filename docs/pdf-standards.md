# PDF for archives and for screen readers

```sh
foliarch convert contract.docx --pdf-standard a-2a,ua-1 --title "Contract" --language en -o contract.pdf
foliarch render invoice.html --data invoice.json --pdf-standard a-2b -o invoice.pdf
```

| Name | Standard | What it adds | From |
|---|---|---|---|
| `a-2b` | PDF/A-2b | The pages look the same in many years | every format |
| `a-2u` | PDF/A-2u | Their text can also be found and copied | every format |
| `a-2a` | PDF/A-2a | The structure is in the file, too | every format but scans |
| `ua-1` | PDF/UA-1 | A screen reader can read the document | every format but scans |

A level of PDF/A can be combined with `ua-1`. A document that cannot follow a standard fails and
says why; it never becomes a file that only claims to. A finished PDF file cannot be changed to
follow one.

In the library the standards are `ConvertOptions::standards`, `Html::standards` and
`Document::standards`, and in .NET `Standards`. The date in the file is the one you pass, as the
library never reads the clock.

## What PDF/UA-1 needs

- A title and a language. `--title` and `--language` add them if the document has none. Workbooks
  seldom say their language.
- A description of every image.
- Headings that skip no level.

[The guide to HTML templates](html-templates.md#archives-and-screen-readers) says which elements
give a template all of this.

## What a screen reader gets

The structure has headings, paragraphs, lists, tables with their header cells, links, notes,
equations, images and languages. Headers and footers of pages are decoration, which is not read.

| From | How it is read |
|---|---|
| Text documents | In the order of the text. Header cells are those of the rows that are repeated on every page |
| Workbooks | Each printed area is a table with the name of its sheet, and each cell is read once, even if its text goes on over pages. Header cells are repeated rows and columns, the header rows of tables and the top rows of filters. Charts and images come after the table |
| Slides and drawings | The title first, as a heading, then the rest in the order of the file. Date, footer and slide number are decoration |
| HTML | As its elements say |

A chart without a description is described by its title and its values and reported as
`structure.chart`. In documents from code it needs a description of its own.

## What it costs

PDF/A-2b and 2u cost nothing that can be measured. The structure makes files of long tables much
larger, because every cell is an element of its own: a sheet with 50,000 rows and eight columns has
57 MB instead of 2.2 MB. [BENCHMARKS.md](../BENCHMARKS.md) has the numbers.

## How to check a file

A program can check the form of a file, for example [veraPDF](https://verapdf.org), which finds no
errors in the examples of this repository. Only a person can tell whether a description is good or
an order makes sense.
