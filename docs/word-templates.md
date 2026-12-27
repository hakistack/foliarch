# Word documents as templates

Write a contract, a letter or an offer in Word, put `{{ customer.name }}` where a name belongs, and
fill it with data as often as you like. The result is a PDF file or a Word document, with the
styles, headers, tables and page setup of the template. Word is not needed to fill it.

![A contract with its tags, and the same contract filled](images/word.png)

[`contract.docx`](templates/contract.docx) is the template above, and
[`contract.json`](templates/contract.json) has its data.

```sh
foliarch render docs/templates/contract.docx --data docs/templates/contract.json -o contract.pdf
foliarch render docs/templates/contract.docx --data docs/templates/contract.json -o contract.docx
```

## Values

`{{ … }}` writes a value with the format of the text around it. It can stand anywhere in the text:
in paragraphs, tables, text boxes, headers, footers, notes, and in the title and the other
properties of the document. It does not matter if Word makes the quotes curly or changes the
format in the middle of a tag; the format of its first letter counts.

| | |
|---|---|
| `{{ customer.name }}` | A value of the data |
| `{{ total \| math.format "N2" }}` | An amount with two decimals |
| `{{ signed \| date.to_string "%d/%m/%Y" }}` | A date |
| `{{ hours * price }}` | A calculation |
| `{{ note ?? "none" }}` | Something else if the value is `null` |

Ends of lines and tabs in a value stay. Everything else is plain text: a value cannot add
formats, fields or more tags.

[Scribra](https://crates.io/crates/scribra) fills in the values, as in
[HTML templates](html-templates.md#filling-in-the-data). That guide says how dates and exact
amounts are written in JSON.

## Repeating and leaving out

`{{ for line in lines }}` and `{{ end }}` repeat what is between them, and `{{ if paid }}`, `{{ else }}`
and `{{ end }}` leave it out. Where you put them decides what that is:

| Tags | What they repeat or leave out |
|---|---|
| In one paragraph | The words between them |
| Each in a paragraph of its own | The paragraphs, tables and pictures between them |
| In two cells of a row | The row |
| In two rows of a table | The rows from one to the other |

So a table with lines needs one row, with `{{ for line in lines }}{{ line.name }}` in its first cell
and `{{ line.price }}{{ end }}` in the last. Paragraphs and rows that have nothing but tags leave no
gap. A table all of whose rows are left out disappears. Repeated numbered paragraphs go on
counting, and header rows are repeated on every page, as Word does.

`{{ with customer }}`, `{{ case }}` with `{{ when }}`, and `{{ while }}` work in the same places.
`{{ total = 0 }}` keeps a value for later.

## Pictures, codes and links

Insert a picture as a sample, with the place and size that you want, and write into its
alternative text (*Edit Alt Text*) what takes its place:

| Alternative text | |
|---|---|
| `{{ image customer.logo }}` | A PNG, JPEG or GIF file from the folder of the template, or its content in Base64 |
| `{{ qr url }}` | A QR code |
| `{{ barcode "ean13" product.code }}` | A barcode: `code128`, `ean13`, `ean8` or `upca` |

What comes after the tag describes the picture for people who cannot see it. The picture fits
into the size of the sample without changing its shape. If the value is `null`, there is no
picture.

A link can have tags in its address, such as `https://example.com/orders/{{ number }}`. Links to
other addresses than `http`, `https`, `mailto` and `tel` are refused.

## Mistakes

`foliarch template check contract.docx --data contract.json` finds mistakes without making a
document. Each one has the number of its paragraph, the place in it, and its text:

```text
contract.docx:14:4: The variable or function `custmer` was not found, in the paragraph `{{ custmer.name }} pays` [SBR2001]
```

A name that the data does not have is an error, unless you allow missing names
(`--allow-missing`).

## What does not work

- Tags in fields of Word, such as `MERGEFIELD` or `DATE`, are an error. Put the tag into the text.
- Footnotes and endnotes cannot be in what is repeated.
- A block has to end where it starts: in the same text, the same cell, or the same table.
- `break`, `continue`, `ret`, `capture`, `wrap` and functions over several tags are errors.
- Charts keep the numbers of the template, and tags in them are not filled.
- A table of contents keeps the headings and page numbers that Word last stored, also in the PDF
  file. Page numbers in headers and footers are always right.
- Documents with macros (`.docm`, `.dotm`) are refused. Save them as `.docx` or `.dotx`.
- Comments are left out, as they are for those who write the template.

The PDF file is made like that of any Word document, so
[COMPATIBILITY.md](../COMPATIBILITY.md) says what it can show.

## From Rust

```toml
foliarch = { version = "0.3", features = ["templates"] }
```

```rust
use foliarch::template::{Model, Sources, Templates};
use foliarch::{ConvertOptions, Engine, Format};

let engine = Engine::builder().build();
let template = Templates::new()
    .sources(Sources::new().folder("templates"))
    .load_word("contract.docx")?;

let docx = template.render(&Model::new(&contract)?)?;
let (pdf, _report) = engine.convert(&docx, &ConvertOptions::new(Format::Pdf))?;
```

`compile_word` takes a file from memory. Keep the template: any number of threads can fill it.

## From .NET

```csharp
using var converter = new DocumentConverter();
using var template = converter.Templates.FromFile("templates/contract.docx");

var filled = template.WithModel(contract);
filled.RenderPdf().Save("contract.pdf");
File.WriteAllBytes("contract.docx", filled.RenderDocx());
```

`Templates.FromBytes` takes a file from memory.

## Archives and screen readers

`--pdf-standard a-2a,ua-1`, or `TemplateOptions.Standards` in .NET, work as for
[every Word document](pdf-standards.md). Give the template a title in its properties, use the
heading styles of Word, and describe the pictures after their tags.
