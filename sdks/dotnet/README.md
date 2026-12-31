# Foliarch for .NET

Converts DOCX, DOC, XLSX, XLSB, XLS, PPTX, PPT, ODT, ODS, ODP, ODG, RTF and CSV to PDF and plain
text, [reads scans](#scanned-pages-and-pictures), and makes PDF documents from
[HTML and Word templates](#html-templates) and [from code](#pdf-documents-from-code). It runs
inside your process, needs neither Microsoft Office nor LibreOffice nor a browser, and starts no other program.

```bash
dotnet add package Foliarch
```

```csharp
using Foliarch;

using var converter = new DocumentConverter();

// Files
converter.ConvertFile("contract.docx", "contract.pdf");

// Memory, such as an upload
byte[] pdf = converter.Convert(File.ReadAllBytes("budget.xlsx")).Output;
string text = converter.ExtractText(File.ReadAllBytes("slides.pptx"));

// CSV in memory needs its format, because the content does not show it
converter.Convert(csv, new ConversionOptions { From = "csv" });
```

Create one `DocumentConverter` and keep it, for example as a singleton in ASP.NET Core. It
lists the fonts once, and any number of threads can use it at the same time. A conversion
keeps its thread busy until it ends, so use `Task.Run` to keep a window responsive.

## HTML templates

Write a document in HTML with CSS, and fill it with an object:

```html
<h1>Invoice {{ number }}</h1>
<table>
  <tr sb-for="line in lines">
    <td>{{ line.name }}</td>
    <td>{{ line.count * line.unit_price | math.format "N2" }}</td>
  </tr>
</table>
<p>Due on {{ due | date.to_string '%d/%m/%Y' }}</p>
```

```csharp
record Line(string Name, int Count, decimal UnitPrice);
record Invoice(string Number, DateOnly Due, IReadOnlyList<Line> Lines);

using var template = converter.Templates.FromFile("templates/invoice.html");

PdfResult pdf = template.WithModel(invoice).RenderPdf();
pdf.Save("invoice.pdf");
```

`UnitPrice` is `unit_price` in the template; `TemplateOptions.Naming` changes that. Decimals keep
all their digits, and dates stay dates. The template can use the images, fonts, style sheets and
other templates in its folder, and nothing from a network.
[The guide](https://github.com/hakistack/foliarch/blob/main/docs/html-templates.md) describes
templates, headers and footers, and what CSS works.

| | |
|---|---|
| `Templates.FromFile`, `FromString`, `FromBytes` | Compile a template. Keep it: any number of threads can fill it |
| `WithModel`, `WithJson` | A record, class, dictionary or anonymous object, or a text in JSON |
| `RenderPdf`, `RenderPdfAsync`, `RenderHtml` | The PDF file, or the HTML that would become it |
| `RenderDocx` | The Word document, from a Word template |
| `Assets` | Another folder, or files from memory |
| `converter.CreatePdf(new HtmlDocument(html))` | HTML from elsewhere, without a template |

Mistakes in a template or names that the model does not have throw a `FoliarchException`, whose
`Problems` have the file, the line and the column.

### Word documents as templates

A `.docx` or `.dotx` file with `{{ customer.name }}` in its text is a template, too. It becomes a PDF
file or a Word document:

```csharp
using var template = converter.Templates.FromFile("templates/contract.docx");

var filled = template.WithModel(contract);
filled.RenderPdf().Save("contract.pdf");
File.WriteAllBytes("contract.docx", filled.RenderDocx());
```

[The guide to Word templates](https://github.com/hakistack/foliarch/blob/main/docs/word-templates.md)
shows how to repeat rows and to place pictures and QR codes.

## PDF documents from code

Invoices, reports and letters also work without a template or HTML:

```csharp
using Foliarch.Documents;

record Item(string Name, int Count, decimal Price);

static Document Invoice(IReadOnlyList<Item> items) =>
    new Document("Invoice 42")
        .Style(new Style().Font("Calibri").Size(10.5f))
        .Footer(Text.PageNumbers("Page {page} of {pages}").Center())
        .Add(
            new Text("Invoice 42").Heading(1),
            Table.Of(items)
                .Column("Item", x => x.Name)
                .Column("Count", x => x.Count, width: 50, align: Align.Right)
                .Column("Total", x => x.Count * x.Price, width: 80, align: Align.Right, format: "C2")
                .HeaderBackground("#E8EEF5")
                .Stripes("#F6F8FB"),
            new Panel(new Text($"Total: {items.Sum(x => x.Count * x.Price):C2}").Bold().Right())
                .Padding(8)
                .KeepTogether());

Invoice(items).Save("invoice.pdf");
```

A table repeats its header on every page. A text can stand wherever content is expected, and
`null` shows nothing, which suits parts that depend on a condition. Lengths are in points, of
which an inch has 72.

| | |
|---|---|
| `Text`, `Span`, `Style` | Paragraphs with fonts, colours, links, headings and page numbers |
| `Panel` | A box with a background, a border, round corners, a shadow, a width and a least height |
| `Row` | Parts side by side |
| `Wrap` | Boxes that go on in the next line, such as tags |
| `Table` | From a list with `Table.Of(items)`, or cell by cell, also over several rows and columns, with a header and a footer for every page |
| `Figure` | A piece that is turned, scaled, mirrored, made to fit, or has something on top |
| `List`, `Image`, `Line`, `Contents` | Lists, pictures (PNG, JPEG, GIF, WebP and SVG), lines and a table of contents |
| `Chart` | Columns, bars, lines, areas, pies and doughnuts |
| `Code` | QR codes, Code 128, EAN-13, EAN-8 and UPC-A |
| `Sheet`, `Slide` | Cells of a workbook and slides of a presentation |
| `Layer` | Content behind or in front of every page or of a `Figure`, such as a watermark |
| `Part` | Pages with their own size, header, footer and numbers |

```csharp
new Row()
    .Fill(Chart.Columns("Q1", "Q2", "Q3", "Q4").Series("2026", 35, 39.5, 36, 48).Format("$0.0 M"))
    .Fixed(110, Code.Qr("https://example.com/invoices/42").Width(100));
```

`Save` and `ToPdf` use the fonts of the system. `DocumentConverter.CreatePdf` uses the fonts
and limits of a converter, and also tells the number of pages and what looks different from
what you asked for. Content without room at the sides is an error, and so is a code that would
be too small to read. `DrawPage` draws a page of a PDF file as a PNG image.

```csharp
document
    .Part(new Part(wideTable).Page(Page.Letter.Landscape()).Header("Appendix"))
    .Part(new Part(receipt).Page(Page.Continuous(200).Margins(12)));

new Figure(new Panel("Total due: $1,240.00").Padding(14).Border(1, "#888888"))
    .InFront(new Layer(new Panel(new Text("PAID").Size(34).Bold().Center()).Middle(), -14));
```

`Page.Continuous` makes one page that is as high as its content. `Document.ShowBoxes` draws a
line around every box, to find out why something is where it is. `Document.RightToLeft` is for
Arabic and Hebrew.

### Excel sheets and slides in a document

```csharp
byte[] review = File.ReadAllBytes("review.pptx");

document.Add(
    new Text("Budget").Heading(1),
    Sheet.FromFile("budget.xlsx", "2026").Range("A1:F40"),
    new Row()
        .Fill(new Slide(review, 1))
        .Fill(new Slide(review, 3)));
```

A sheet keeps its formats, charts and pictures, and goes on over the pages like a table. The first
row of an Excel table, or the rows that the sheet repeats in print, are on each of them;
`HeaderRows` sets another number. `Range` takes cells, or the name of a table or area. A sheet that
is wider than its place gets smaller, and below half of its size `Diagnostics` tells so. A slide
keeps its proportions. XLS, XLSB, ODS, CSV, PPT, ODP and ODG files work, too.

### See it while you write it

```csharp
Preview.Show(() => Invoice(items));
```

Run the program with `dotnet watch`. The document opens in the browser and changes when you
save the code. If the code fails, the page shows the error and keeps the last pages that worked. The preview
only answers your own computer. Leave it out of what you ship.

## PDF/A and accessible files

`Standards` makes PDF files for archives (PDF/A-2) and for screen readers (PDF/UA-1):

```csharp
const PdfStandards Both = PdfStandards.PdfA2a | PdfStandards.PdfUA1;

converter.ConvertFile("contract.docx", "contract.pdf",
    new ConversionOptions { Standards = Both, Title = "Contract", Language = "en" });

converter.Templates.FromFile("templates/invoice.html", new TemplateOptions { Standards = Both });

new Document("Invoice 42").Language("en").Standards(Both).Add(
    new Text("Invoice 42").Heading(1),
    Image.FromFile("logo.png").Description("Logo of the company"));
```

A document that cannot follow them throws a `FoliarchException` of the kind `Export`, whose message
says what is missing. PDF/UA-1 needs a title, a language, descriptions of images, and headings that
skip no level. `PdfA2a` and `PdfUA1` work with everything but scans. Excel files seldom say their
language, so set `Language` for them.

## Scanned pages and pictures

Text in scans and photos is read on the processor, by models that
[a script](https://github.com/hakistack/foliarch/blob/main/tools/ocr_models.py) downloads once:

```csharp
using var converter = new DocumentConverter(new ConverterSettings { ReadingModels = "models" });

// The same pages, with text that can be searched and copied
converter.ConvertFile("scan.pdf", "searchable.pdf");

// Tables with their cells, doubtful words in <mark>, and the header and footer of each page
// in <header> and <footer>
var report = converter.ConvertFile("invoice.png", "invoice.html");
if (report.Reading is { ExpectedErrors: > 3 } reading)
    Console.WriteLine($"About {reading.ExpectedErrors:0} of {reading.Words} words may be wrong");
```

`ExpectedErrors` was made for print. Of handwriting, up to twice as many words are wrong
as it says.

## Requirements

.NET 8 or later, on Windows x64 or Linux x64 with glibc 2.28 or later. .NET Framework,
macOS, ARM and Alpine are not supported.

Documents look right only with the fonts they use. Windows has most of them. On a server or
in a container, install fonts or name a directory:

```csharp
new DocumentConverter(new ConverterSettings
{
    UseSystemFonts = false,
    FontDirectories = ["/app/fonts"],
});
```

## What differs from the document

`Report.Diagnostics` lists what is missing, looks different or got another font. With
`Strict = true` the conversion fails instead of returning such a file.

```csharp
var result = converter.Convert(document);
foreach (var found in result.Report.Diagnostics)
{
    Console.WriteLine($"{found.Kind}: {found.Message} ({found.Count})");
}
```

## Errors

A document that cannot be converted throws a `FoliarchException`. Its `Kind` tells an
encrypted document from a damaged one, one of an unknown format or one that exceeds a limit.
`ConvertFile` does not replace a file unless `Overwrite` is on.

For documents from strangers, set `MaxInputBytes`, `MaxExpandedBytes`, `MaxPages` and
`MaxLayoutTime` in `ConverterSettings`.

## Licence

MPL-2.0. You can use the package in a closed application. If you change files of Foliarch and
distribute the result, you have to offer those files under the same licence.
`THIRD-PARTY-NOTICES.md` and the folder `licences` in the package name the other works in it
and their terms. Keep them with your application if you distribute it.
