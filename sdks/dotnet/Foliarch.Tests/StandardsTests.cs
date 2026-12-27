using System.Text;
using Foliarch.Documents;

namespace Foliarch.Tests;

public sealed class StandardsTests : IDisposable
{
    private const PdfStandards Both = PdfStandards.PdfA2a | PdfStandards.PdfUA1;
    private const string Pixel = "<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'><path d='M0 0h9v9z'/></svg>";
    private static readonly DateTime Now = new(2026, 12, 27, 10, 30, 0);

    private readonly DocumentConverter converter = new();

    public void Dispose() => converter.Dispose();

    [Fact]
    public void EveryWayToAPdfFileCanFollowThem()
    {
        var csv = new ConversionOptions { From = "csv", Standards = PdfStandards.PdfA2u, Now = Now };
        Follows(converter.Convert("a,b"u8, csv).Output, "<pdfaid:conformance>U<");

        const string Html = "<html lang='es'><title>Informe</title><h1>Hola</h1></html>";
        Follows(converter.CreatePdf(new HtmlDocument(Html) { Standards = Both, Now = Now }).Output, Both2a);
        var html = new ConversionOptions { From = "html", Standards = Both, Title = "Otro", Language = "es", Now = Now };
        Follows(converter.Convert("<p>Hola</p>"u8, html).Output, [.. Both2a, ">Otro<"]);
        var options = new TemplateOptions { Standards = Both, Now = Now };
        Follows(converter.Templates.FromString(Html, options).WithModel(new { }).RenderPdf().Output, Both2a);

        var document = new Document("Informe").Language("es").Standards(Both, Now).Add(
            new Text("Hola").Heading(1),
            Image.FromSvg(Pixel).Description("Un punto"),
            Image.FromSvg(Pixel).Decoration(),
            Chart.Columns("a").Series("s", 1).Description("Uno solo"));
        Follows(converter.CreatePdf(document).Output, Both2a);
    }

    [Fact]
    public void WhatCannotFollowThemSaysWhy()
    {
        var document = new Document().Standards(Both).Add(new Text("Deep").Heading(2), Image.FromSvg(Pixel));
        var error = Assert.Throws<FoliarchException>(() => converter.CreatePdf(document));
        Assert.Equal(FoliarchErrorKind.Export, error.Kind);
        Assert.All(["title", "language", "level 2", "image"], word => Assert.Contains(word, error.Message));

        var two = new Document().Standards(PdfStandards.PdfA2a | PdfStandards.PdfA2b);
        error = Assert.Throws<FoliarchException>(() => converter.CreatePdf(two));
        Assert.Equal(FoliarchErrorKind.InvalidArgument, error.Kind);
    }

    private static string[] Both2a => ["<pdfaid:conformance>A<", "<pdfuaid:part>1<"];

    private static void Follows(byte[] pdf, params string[] claims)
    {
        var text = Encoding.Latin1.GetString(pdf);
        Assert.All([.. claims, "<pdfaid:part>2<", "2026-12-27T10:30:00"], claim => Assert.Contains(claim, text));
    }
}
