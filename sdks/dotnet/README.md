# Oficrab for .NET

Converts DOCX, DOC, XLSX, XLSB, XLS, PPTX, PPT, ODT, ODS, ODP, ODG, RTF and CSV to PDF and plain
text inside your process. It needs neither Microsoft Office nor LibreOffice, and starts no other program.

```csharp
using Oficrab;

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

A document that cannot be converted throws an `OficrabException`. Its `Kind` tells an
encrypted document from a damaged one, one of an unknown format or one that exceeds a limit.
`ConvertFile` does not replace a file unless `Overwrite` is on.

For documents from strangers, set `MaxInputBytes`, `MaxExpandedBytes`, `MaxPages` and
`MaxLayoutTime` in `ConverterSettings`.

## Licence

MPL-2.0. You can use the package in a closed application. If you change files of Oficrab and
distribute the result, you have to offer those files under the same licence.
`THIRD-PARTY-NOTICES.md` and the folder `licences` in the package name the other works in it
and their terms. Keep them with your application if you distribute it.
