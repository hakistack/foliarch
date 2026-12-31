using System.IO.Compression;
using System.Text;

namespace Foliarch.Tests;

public sealed class DocumentConverterTests : IDisposable
{
    private readonly DocumentConverter converter = new();
    private readonly string folder = Directory.CreateTempSubdirectory("foliarch").FullName;

    public void Dispose()
    {
        converter.Dispose();
        Directory.Delete(folder, true);
    }

    [Fact]
    public void ConvertsMemoryToPdfAndText()
    {
        var document = Docx("Factura de José", "Total: 25 €");

        var result = converter.Convert(document);
        Assert.Equal("%PDF-", Encoding.ASCII.GetString(result.Output, 0, 5));
        Assert.Equal("docx", result.Report.From);
        Assert.Equal(OutputFormat.Pdf, result.Report.To);
        Assert.Equal(1, result.Report.Pages);
        Assert.True(result.Report.Duration > TimeSpan.Zero);

        Assert.Equal(["Factura de José", "Total: 25 €"], Lines(converter.ExtractText(document)));
    }

    [Fact]
    public void ReadsCsvOnlyWithItsFormat()
    {
        var csv = "name,amount\nAna,10\n"u8;
        Assert.StartsWith("%PDF-", Encoding.Latin1.GetString(
            converter.Convert(csv, new ConversionOptions { From = ".csv" }).Output));

        var error = Assert.Throws<FoliarchException>(() => converter.Convert("name,amount\nAna,10\n"u8));
        Assert.Equal(FoliarchErrorKind.UnknownFormat, error.Kind);
    }

    [Fact]
    public void ConvertsFilesByTheirNames()
    {
        var input = Path.Combine(folder, "año nuevo.docx");
        File.WriteAllBytes(input, Docx("Hola"));

        var pdf = Path.Combine(folder, "salida ñ.pdf");
        Assert.Equal(1, converter.ConvertFile(input, pdf).Pages);
        Assert.StartsWith("%PDF-", File.ReadAllText(pdf, Encoding.Latin1));

        var text = Path.Combine(folder, "salida.TXT");
        var report = converter.ConvertFile(input, text);
        Assert.Equal(OutputFormat.Text, report.To);
        Assert.Null(report.Pages);
        Assert.Equal(["Hola"], Lines(File.ReadAllText(text)));

        var html = Path.Combine(folder, "salida.html");
        Assert.Equal(OutputFormat.Html, converter.ConvertFile(pdf, html).To);
        Assert.Contains("<p>Hola</p>", File.ReadAllText(html));
    }

    [Fact]
    public void ReplacesFilesOnlyOnRequest()
    {
        var input = Path.Combine(folder, "in.docx");
        var output = Path.Combine(folder, "out.txt");
        File.WriteAllBytes(input, Docx("new"));
        File.WriteAllText(output, "old");

        var error = Assert.Throws<FoliarchException>(() => converter.ConvertFile(input, output));
        Assert.Equal(FoliarchErrorKind.InputOutput, error.Kind);
        Assert.Equal("old", File.ReadAllText(output));

        converter.ConvertFile(input, output, new ConversionOptions { Overwrite = true });
        Assert.Equal(["new"], Lines(File.ReadAllText(output)));
    }

    [Fact]
    public void TellsWhyADocumentFails()
    {
        var whole = Docx("Hola");
        Assert.Equal(FoliarchErrorKind.InvalidDocument, Failure(whole[..(whole.Length / 2)], new() { From = "docx" }));
        Assert.Equal(FoliarchErrorKind.UnknownFormat, Failure([], new()));
        Assert.Equal(FoliarchErrorKind.InvalidArgument, Failure(whole, new() { From = "nonsense" }));

        var missing = Assert.Throws<FoliarchException>(
            () => converter.ConvertFile(Path.Combine(folder, "missing.docx"), Path.Combine(folder, "a.pdf")));
        Assert.Equal(FoliarchErrorKind.InputOutput, missing.Kind);
    }

    [Fact]
    public void ReportsDifferencesAndRefusesThemWhenStrict()
    {
        var document = Docx("<w:rPr><w:rFonts w:ascii=\"No Such Font\" w:hAnsi=\"No Such Font\"/></w:rPr>", ["Hola"]);

        var differences = converter.Convert(document).Report.Diagnostics;
        var found = Assert.Single(differences, one => one.Message.Contains("No Such Font"));
        Assert.Equal(DiagnosticKind.FontSubstitution, found.Kind);
        Assert.Equal("font.substitution", found.Code);
        Assert.Equal(1, found.Count);

        var error = Assert.Throws<FoliarchException>(
            () => converter.Convert(document, new ConversionOptions { Strict = true }));
        Assert.Equal(FoliarchErrorKind.Strict, error.Kind);
        Assert.Equal(differences, error.Diagnostics);
    }

    [Fact]
    public void AppliesSettings()
    {
        var document = Docx("Hola");
        using (var small = new DocumentConverter(new ConverterSettings { MaxInputBytes = 100 }))
        {
            var error = Assert.Throws<FoliarchException>(() => small.Convert(document));
            Assert.Equal(FoliarchErrorKind.LimitExceeded, error.Kind);
        }
        using (var bare = new DocumentConverter(new ConverterSettings { UseSystemFonts = false, FontDirectories = [folder] }))
        {
            var error = Assert.Throws<FoliarchException>(() => bare.Convert(document));
            Assert.Equal(FoliarchErrorKind.NoFont, error.Kind);
        }
        var wrong = Assert.Throws<FoliarchException>(
            () => new DocumentConverter(new ConverterSettings { MaxPages = -1 }));
        Assert.Equal(FoliarchErrorKind.InvalidArgument, wrong.Kind);
    }

    [Fact]
    public void GivesTheSameOutputAtTheSameTime()
    {
        var document = Docx("Hola");
        var options = new ConversionOptions { Now = new DateTime(2026, 1, 2, 3, 4, 5) };
        Assert.Equal(converter.Convert(document, options).Output, converter.Convert(document, options).Output);
    }

    [Fact]
    public void ServesManyThreads()
    {
        Parallel.For(0, 64, new ParallelOptions { MaxDegreeOfParallelism = 16 }, number =>
        {
            var document = Docx($"Document {number}");
            Assert.Equal(1, converter.Convert(document).Report.Pages);
            Assert.Equal([$"Document {number}"], Lines(converter.ExtractText(document)));
        });
    }

    [Fact]
    public async Task FinishesConversionsWhenDisposed()
    {
        var document = Docx([.. Enumerable.Range(0, 20_000).Select(line => $"Line {line} of a long document")]);
        using var started = new CountdownEvent(4);
        var running = Enumerable.Range(0, 4).Select(_ => Task.Factory.StartNew(
            () =>
            {
                started.Signal();
                return converter.Convert(document).Report.Pages;
            },
            TaskCreationOptions.LongRunning)).ToArray();
        var stop = TestContext.Current.CancellationToken;
        started.Wait(stop);
        await Task.Delay(50, stop);
        Assert.DoesNotContain(running, task => task.IsCompleted);

        converter.Dispose();
        var pages = await Task.WhenAll(running);
        Assert.All(pages, count => Assert.True(count > 100));
        Assert.Throws<ObjectDisposedException>(() => converter.Convert(document));
    }

    private FoliarchErrorKind Failure(byte[] document, ConversionOptions options) =>
        Assert.Throws<FoliarchException>(() => converter.Convert(document, options)).Kind;

    private static string[] Lines(string text) =>
        text.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries);

    private static byte[] Docx(params string[] paragraphs) => Docx("", paragraphs);

    private static byte[] Docx(string look, string[] paragraphs)
    {
        const string Types = "http://schemas.openxmlformats.org/package/2006/content-types";
        const string Package = "http://schemas.openxmlformats.org/package/2006/relationships";
        const string Office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        const string Word = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        const string Main = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
        var body = string.Concat(paragraphs.Select(text => $"<w:p><w:r>{look}<w:t>{text}</w:t></w:r></w:p>"));

        using var file = new MemoryStream();
        using (var archive = new ZipArchive(file, ZipArchiveMode.Create, true))
        {
            Add("[Content_Types].xml", $"""
                <Types xmlns="{Types}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{Main}"/></Types>
                """);
            Add("_rels/.rels", $"""
                <Relationships xmlns="{Package}"><Relationship Id="r1" Type="{Office}/officeDocument" Target="word/document.xml"/></Relationships>
                """);
            Add("word/document.xml", $"""<w:document xmlns:w="{Word}"><w:body>{body}</w:body></w:document>""");

            void Add(string name, string content)
            {
                using var writer = new StreamWriter(archive.CreateEntry(name).Open());
                writer.Write(content);
            }
        }
        return file.ToArray();
    }
}
