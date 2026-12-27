using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;
using Foliarch.Documents;

namespace Foliarch.Tests;

public sealed class TemplateTests : IDisposable
{
    private readonly DocumentConverter converter = new();
    private readonly string folder = Directory.CreateTempSubdirectory("foliarch").FullName;

    public void Dispose()
    {
        converter.Dispose();
        Directory.Delete(folder, true);
    }

    [Fact]
    public void AModelKeepsItsTypes()
    {
        var template = converter.Templates.FromString(
            "{{ number }}|{{ total }}|{{ tax }}|{{ issued | date.to_string '%d/%m/%Y' }}|{{ paid }}|"
                + "{{ at | date.to_string '%H:%M' }}|{{ state }}|"
                + "<i sb-for=\"line in lines\">{{ line.unit_price }}</i>");
        var order = new Order(
            "A<1>",
            1234567890123456789.10m,
            null,
            new DateOnly(2026, 2, 28),
            null,
            new TimeOnly(14, 5),
            State.Sent,
            [new OrderLine(0.10m), new OrderLine(12)]);
        const string Expected = "A&lt;1&gt;|1234567890123456789.10||28/02/2026||14:05|{0}|<i>0.10</i><i>12</i>";

        Assert.Equal(string.Format(Expected, "Sent"), template.WithModel(order).RenderHtml());
        // Enumerations are written as the context says.
        Assert.Equal(string.Format(Expected, "1"), template.WithModel(order, Context.Default.Order).RenderHtml());
    }

    [Fact]
    public void ModelsCanBeObjectsOfManyKinds()
    {
        var template = converter.Templates.FromString("{{ customer.name }}");
        var name = "Ana";
        Assert.Equal(name, template.WithModel(new { Customer = new { Name = name } }).RenderHtml());
        Assert.Equal(name, template.WithModel(new Dictionary<string, object> { ["customer"] = new { name } }).RenderHtml());
        Assert.Equal(name, template.WithModel(new JsonObject { ["customer"] = new JsonObject { ["name"] = name } }).RenderHtml());
        Assert.Equal(name, template.WithJson("""{"customer": {"name": "Ana"}}""").RenderHtml());

        var unchanged = new TemplateOptions { Naming = null };
        Assert.Equal(name, converter.Templates.FromString("{{ FirstName }}", unchanged)
            .WithModel(new { FirstName = name }).RenderHtml());

        var error = Assert.Throws<FoliarchException>(() => template.WithModel(new[] { 1 }).RenderHtml());
        Assert.Equal(FoliarchErrorKind.Template, error.Kind);
    }

    [Fact]
    public void AFileUsesWhatIsInItsFolder()
    {
        Write("layout.html", "<html><head><link rel=\"stylesheet\" href=\"style.css\"></head><body><folio-slot/></body></html>");
        Write("style.css", "@page { size: 100mm 80mm } p { break-after: page }");
        Write("letter.html", "<folio-include src=\"layout.html\"><p sb-for=\"n in names\">{{ n }}</p></folio-include>");
        var filled = converter.Templates.FromFile(Path.Combine(folder, "letter.html"))
            .WithModel(new { Names = new[] { "one", "two", "three" } });

        var pdf = filled.RenderPdf();
        Assert.Equal(3, pdf.Pages);
        Assert.Equal("one two three", Words(pdf));
        var path = Path.Combine(folder, "letter.pdf");
        pdf.Save(path);
        Assert.Equal(pdf.Output, File.ReadAllBytes(path));

        // The same HTML without the folder reports what it does not find.
        var alone = converter.CreatePdf(new HtmlDocument(filled.RenderHtml()));
        Assert.Contains(alone.Diagnostics, found => found.Message.Contains("style.css"));
    }

    [Fact]
    public void AssetsCanComeFromMemory()
    {
        var assets = new Assets()
            .Add("total.html", "<b>{{ total }}</b>")
            .Add("big.css", "b { font-size: 20pt }");
        var options = new TemplateOptions { Assets = assets, Page = Page.Continuous(200).Margins(10) };
        var pdf = converter.Templates
            .FromString("<link rel=\"stylesheet\" href=\"big.css\"><folio-include src=\"total.html\"/>", options)
            .WithModel(new { Total = 7 })
            .RenderPdf();
        Assert.Equal("7", Words(pdf));
        Assert.DoesNotContain(pdf.Diagnostics, found => found.Kind == DiagnosticKind.Unsupported);
    }

    [Fact]
    public void MistakesHaveTheirPlace()
    {
        Write("bad.html", "<p>\n  {{ total + }}</p>");
        var path = Path.Combine(folder, "bad.html");
        var error = Assert.Throws<FoliarchException>(() => converter.Templates.FromFile(path));
        Assert.Equal(FoliarchErrorKind.Template, error.Kind);
        Assert.Equal((path, 2), (error.Problems[0].File, error.Problems[0].Line));

        var template = converter.Templates.FromString("<p>\n{{ totl }}</p>");
        error = Assert.Throws<FoliarchException>(() => template.WithModel(new { Total = 1 }).RenderPdf());
        Assert.Equal((2, 4, "SBR2001"), (error.Problems[0].Line, error.Problems[0].Column, error.Problems[0].Code));
        Assert.Contains("totl", error.Message);
    }

    [Fact]
    public void ThePresentIsThatOfTheRender()
    {
        const string Text = "{{ date.now | date.to_string '%Y-%m-%d %H:%M' }}";
        var now = new DateTime(2026, 12, 26, 9, 30, 0);
        var fixedTime = converter.Templates.FromString(Text, new TemplateOptions { Now = now });
        Assert.Equal("2026-12-26 09:30", fixedTime.WithModel(new { }).RenderHtml());

        var before = DateTime.Now.AddMinutes(-1);
        var shown = DateTime.Parse(converter.Templates.FromString(Text).WithModel(new { }).RenderHtml());
        Assert.InRange(shown, before, DateTime.Now);
    }

    [Fact]
    public async Task OneTemplateServesManyThreads()
    {
        var template = converter.Templates.FromString("<p>Number {{ number }}</p>");
        var all = Enumerable.Range(0, 40).Select(async number =>
        {
            var pdf = await template.WithModel(new { number }).RenderPdfAsync();
            return (Words(pdf), $"Number {number}");
        });
        Assert.All(await Task.WhenAll(all), pair => Assert.Equal(pair.Item2, pair.Item1));
    }

    [Fact]
    public async Task WorkThatIsCancelledEnds()
    {
        var html = new HtmlDocument(string.Concat(Enumerable.Repeat("<p>word word word</p>", 400_000)));
        using var cancellation = new CancellationTokenSource(TimeSpan.FromMilliseconds(300));
        var start = DateTime.UtcNow;
        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => converter.CreatePdfAsync(html, cancellation.Token));
        Assert.True(DateTime.UtcNow - start < TimeSpan.FromSeconds(5));

        Assert.ThrowsAny<OperationCanceledException>(
            () => converter.CreatePdf(new HtmlDocument("x"), new CancellationToken(true)));
    }

    [Fact]
    public void HtmlFilesConvertLikeOtherDocuments()
    {
        Write("page.html", "<title>T</title><link rel=\"stylesheet\" href=\"hide.css\"><p>shown</p><p class=\"no\">hidden</p>");
        Write("hide.css", ".no { display: none }");
        var input = Path.Combine(folder, "page.html");
        var output = Path.Combine(folder, "page.pdf");
        var report = converter.ConvertFile(input, output, new ConversionOptions { Assets = folder });
        Assert.Equal(("html", 1), (report.From, report.Pages));
        Assert.Equal("shown", converter.ExtractText(File.ReadAllBytes(output)).Trim());
        Assert.Equal("shown", Words(converter.CreatePdf(HtmlDocument.FromFile(input))));
    }

    private void Write(string name, string text) => File.WriteAllText(Path.Combine(folder, name), text);

    private string Words(PdfResult pdf) =>
        string.Join(' ', converter.ExtractText(pdf.Output).Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
}

public enum State
{
    Draft,
    Sent,
}

public sealed record OrderLine(decimal UnitPrice);

public sealed record Order(
    string Number,
    decimal Total,
    decimal? Tax,
    DateOnly Issued,
    DateTime? Paid,
    TimeOnly At,
    State State,
    IReadOnlyList<OrderLine> Lines);

[JsonSerializable(typeof(Order))]
internal sealed partial class Context : JsonSerializerContext;
