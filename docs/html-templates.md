# PDF files from HTML

Foliarch makes PDF files from HTML with CSS, without a browser. Write invoices, reports and
certificates as you would for a screen, and let [Scribra](https://crates.io/crates/scribra)
fill in the data. The goal is that a template looks in the PDF as it does on the screen, and not
that any page of the web does. Scripts never run.

For documents that someone writes in Word, there are [Word templates](word-templates.md).

[Complete templates](templates) are beside this guide:

| Template | Shows |
|---|---|
| `invoice.html` | A layout with slots, lines from a list, sums, a QR code |
| `report.html` | Headers and footers, a table of contents with page numbers, boxes side by side, signatures from a partial |
| `statement.html` | A table over several pages that repeats its header |
| `certificate.html` | A landscape page with a frame, a gradient and a QR code |

```sh
foliarch render docs/templates/invoice.html --data docs/templates/invoice.json -o invoice.pdf
```

## Filling in the data

A template is HTML with a few attributes. `{{ … }}` writes a value and escapes it for the place
where it lands.

```html
<h1>Invoice {{ invoice.number }}</h1>
<table>
  <tr sb-for="line in invoice.lines">
    <td>{{ line.name }}</td>
    <td>{{ line.quantity * line.price | math.format "N2" }}</td>
  </tr>
</table>
<p sb-if="invoice.paid">Paid on {{ invoice.paid | date.to_string '%d/%m/%Y' }}</p>
<p sb-else>Please pay by {{ invoice.due | date.to_string '%d/%m/%Y' }}</p>
```

| | |
|---|---|
| `sb-for="line in lines"` | Repeats the element. `for.index`, `for.first` and `for.last` tell where it is |
| `sb-if`, `sb-else-if`, `sb-else` | Elements in a row, of which one stays. After `sb-for`, `sb-else` is for an empty list |
| `sb-with="customer"` | Lets its content name the members of `customer` directly |
| `sb-text="name"` | Replaces the content, which can be a sample for whoever designs the template |
| `sb-attr:class="line.kind"` | Computes an attribute. `null` and `false` leave it out |
| `<template sb-for="…">` | Repeats several elements without one around them |

The [description of the HTML mode](https://docs.rs/scribra) of Scribra has the rest.

A name that the data does not have is an error with its line and column, also before `??`. For
optional values, give `null` or allow missing names (`--allow-missing`).

Numbers with a fraction are decimal, so sums of amounts are exact. JSON has no dates, so
`{"$date": "2026-12-26"}` stands for one, and `{"$decimal": "12.50"}` for a number that keeps its
zero. A member that is called `date` hides the functions `date.…`, and so do those with the
names of other groups of functions; the message says so.

Values can also stand in `style` attributes and in `<style>`. Only letters, digits, blanks and
`# . , % + - _ ( ) / *` are allowed there, so that data cannot change the rest of the styles.

## Layouts and parts

One element puts files together. A file that is included sees the same data, also the current
element of a loop.

```html
<!-- letter.html -->
<folio-include src="layouts/document.html">
  <h1 slot="heading">Dear {{ customer.name }}</h1>
  <p>Your order is on its way.</p>
  <folio-include src="partials/signature.html"/>
</folio-include>

<!-- layouts/document.html -->
<!DOCTYPE html>
<html>
  <head><link rel="stylesheet" href="styles/document.css"></head>
  <body>
    <header><folio-slot name="heading">No heading</folio-slot></header>
    <main><folio-slot/></main>
  </body>
</html>
```

`<folio-slot name="…">` takes the elements with that `slot`, or keeps its own content.
`<folio-slot/>` without a name takes the rest. All addresses are relative to the folder of the
sources, and not to the file that has them; only those in a style sheet are relative to it.

## Pages

`@page` sets size, margins, headers and footers. Without it, pages are in Letter format with
margins of one centimetre, or what the program says.

```css
@page {
  size: A4;
  margin: 20mm 15mm;
  @top-left { content: string(chapter) }
  @bottom-right { content: "Page " counter(page) " of " counter(pages) }
}
@page :first { @top-left { content: none } }
@page wide { size: A4 landscape }

h2 { string-set: chapter content() }
.annex { page: wide }
tr, .signature { break-inside: avoid }
h2, h3 { break-after: avoid }
.contents a::after { content: leader('.') target-counter(attr(href url), page) }
```

`<thead>` and `<tfoot>` repeat on every page of a table. Give `tfoot` the style
`display: table-row-group` if it should only be at the end. Headings become the outline of the PDF
file, and links work, also those inside of the document.

A header or footer with more than a line of text is easier to write as an element. Give a
`<header>` or `<footer>` that is directly in `<body>` the attribute `data-repeat`, and it is in the
margin of every page, 20 pixels from the edge of the paper and as wide as the content. Margins that
are too small for it grow. `<span data-rf-page="number">` and `<span data-rf-page="total">` in it
are the numbers of the page and of all pages. Templates of ReportForge use the same attributes.

```html
<body>
  <header data-repeat><img src="logo.svg" alt=""> <strong>{{ company }}</strong></header>
  <footer data-repeat>Page <span data-rf-page="number"></span> of <span data-rf-page="total"></span></footer>
  …
</body>
```

Elements with `position: fixed` are on every page, too. With a negative `z-index`, they are
behind the content and in front of the background of the page, as a watermark should be:

```css
.watermark {
  position: fixed; top: 40%; left: 0; right: 0; z-index: -1;
  text-align: center; font-size: 90px; color: #0001; transform: rotate(-30deg);
}
```

Content that is wider than the page is made smaller, to half its size at the least, and
reported as `html.scale`.

## Elements of Foliarch

| | |
|---|---|
| `<folio-qr value="https://…">` | A QR code. `correction` is `L`, `M`, `Q` or `H` |
| `<folio-barcode type="ean13" value="…">` | A barcode: `code128`, `ean13`, `ean8` or `upca` |
| `<folio-page-number>`, `<folio-total-pages>` | Numbers of the page and of all pages |
| `<folio-page-break>` | Ends the page |

Codes take their colour from `color`, and their size from `width` and `height`. A code that
cannot be made is left out and reported as `html.code`.

## Archives and screen readers

`foliarch render --pdf-standard a-2a,ua-1`, `Html::standards` or `TemplateOptions.Standards` make
files that follow PDF/A-2 and PDF/UA-1. The elements say what the content is, so most of the work is
usual good HTML:

- `<html lang="en">` and `<title>`; `lang` on text in another language.
- `<h1>` to `<h6>` without skipping a level. They can look as you like.
- `<img alt="…">`, and `alt=""` for decoration. An `<svg>` needs a `<title>` or `aria-label`, or
  `aria-hidden="true"`.
- `<th>` for header cells, with `scope="row"` for those of a row.

What `::before` and `::after` write is read, too. Headers and footers of the pages are not, and
neither are elements with `aria-hidden="true"`, which suits a watermark: an element with
`position: fixed` is read once otherwise. A document in which something is missing fails with a list
of it. [The guide to the standards](pdf-standards.md)
describes the standards.

## What works, and what does not

[COMPATIBILITY.md](../COMPATIBILITY.md) has a line for each feature with its limits. In short:
the cascade with layers, nesting, variables, `calc()` and `@media print`; blocks, flex, grid,
floats, tables, columns and positions; borders, shadows, gradients, transforms and opacity;
web fonts, SVG, right-to-left text and automatic hyphens.

Known limits:

- There are no scripts, and nothing moves. `:hover` and the like never apply, and elements with
  `position: sticky` stay where they are.
- `filter`, `backdrop-filter`, `clip-path`, `mask`, `mix-blend-mode`, `shape-outside`,
  `writing-mode`, `text-shadow`, `subgrid`, `@container`, `::first-line` and `::first-letter` have no effect.
- `<canvas>`, `<video>`, `<iframe>`, `<object>` and `<embed>` leave an empty box, and MathML is
  shown as plain text. Charts need an SVG image instead of a script with a `<canvas>`.
- `<legend>` is above the content of its `<fieldset>` and not on the border, and form controls
  are simple boxes.
- A document without `<!DOCTYPE html>` gets most of the old rules of browsers, but not all.

A property, value, rule or selector without effect is reported with its line, unless it only
matters on a screen, such as `cursor` or `transition`. With `--strict`, or `Strict` in the
libraries, such a document fails.

## From Rust

```toml
foliarch = { version = "0.3", features = ["templates"] }   # "html" alone leaves Scribra out
```

```rust
use foliarch::Engine;
use foliarch::template::{Model, Sources, Templates};

let engine = Engine::builder().build();
let template = Templates::new()
    .sources(Sources::new().folder("templates"))
    .load("invoice.html")?;

let pdf = engine.write_html(&template.html(&Model::new(&invoice)?)?)?;
std::fs::write("invoice.pdf", pdf.bytes)?;
```

`Model::new` takes any type with `serde::Serialize`. `foliarch::html::Html::new` takes HTML from
elsewhere. `cargo run -p foliarch --features templates --example invoices` makes several invoices
at once from types.

## From .NET

```csharp
using var converter = new DocumentConverter();
using var template = converter.Templates.FromFile("templates/invoice.html");

template.WithModel(invoice).RenderPdf().Save("invoice.pdf");
```

A property `UnitPrice` is `unit_price` in the template. [The guide for .NET](../sdks/dotnet/README.md#html-templates)
has the rest.

## From the command line

```sh
foliarch render invoice.html --data invoice.json -o invoice.pdf
foliarch render invoice.html --data a.json --data b.json --outdir out/   # one PDF file each
foliarch render invoice.html --data invoice.json --to html               # what Scribra made
foliarch template check invoice.html --data invoice.json                 # only looks for mistakes
foliarch convert page.html --assets . -o page.pdf                        # HTML without data
```

`--page-size "80mm 200mm"` and `--margin 5` say what a template leaves open.

## Images, fonts and style sheets

A document can use `data:` addresses and what the program allows, and nothing else:

- `Sources::folder` allows a folder and those inside of it. `foliarch render` and
  `Templates.FromFile` take the folder of the template.
- `Sources::with` adds a file from memory, and `Sources::loader` asks a function of the program.

Nothing is ever loaded from a network. What was not found is reported as `html.resource`, and an
image leaves a box with its `alt` text.

`@font-face` takes OpenType, TrueType, WOFF and WOFF2 files, variable fonts in every weight, and
fonts in several files with `unicode-range`. To use one of Google Fonts, download its style
sheet with its files, and link to that instead of `fonts.googleapis.com`. Without the font that a
style names, the text gets the nearest one, which is reported as `font.substitution`.

## Data and templates from strangers

Data can come from anyone: values are escaped, addresses with other schemes than `http`,
`https`, `mailto`, `tel` and `data` are blocked, and styles take only harmless signs. Leave
`allow_raw_html` off for that.

A template from a stranger cannot read files outside of its folder, the clock or the network. It
stops after 10 seconds or 100 million steps. Its style sheets can still be made to take long, so
set `max_duration` and `max_pages`. [SECURITY.md](../SECURITY.md) has the limits.

## Speed

Keep one `Engine` (or `DocumentConverter`), which lists the fonts once, and each compiled
template. Both serve any number of threads at the same time. [BENCHMARKS.md](../BENCHMARKS.md) has
times.

Tables of many thousand rows are fast. A simple one with 50,000 rows takes 7 seconds and 220 MB
of memory, and memory grows with the rows. It grows three times as fast if cells of the body
have `rowspan`, tables, columns, SVG images, codes, page breaks of their own, or content with
`position: absolute` or `fixed`. What costs time are thousands of rules whose last part
fits every element, such as `.a .b *`.
