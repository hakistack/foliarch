using System.Buffers.Binary;
using System.Globalization;
using System.IO.Compression;
using System.Net;
using System.Text;
using System.Text.Json;
using Foliarch.Documents;

namespace Foliarch.Tests;

public sealed class DocumentTests : IDisposable
{
    private static readonly CultureInfo American = CultureInfo.GetCultureInfo("en-US");
    private readonly DocumentConverter converter = new();

    public void Dispose() => converter.Dispose();

    [Fact]
    public void TheEngineKnowsEverythingThatADocumentCanHave()
    {
        // The engine refuses names that it does not know, so that this fails if both sides differ.
        var style = new Style().Font("Liberation Sans").Size(9).Bold().Italic().Regular().Underline().Strike()
            .Color("#102030").Highlight(new Color(250, 240, 200)).LetterSpacing(0.5f);
        var chart = Chart.Columns("North", "South").Series("2025", 1, null).Series("2026", [2.5, double.NaN])
            .Title("Orders").CategoryTitle("Regions").ValueTitle("Amounts").Legend(Side.Left)
            .Colors("#112233", Color.Black).Stacked().Labels().Format("0.0").Min(0).Max(9)
            .Style(style).Width(300).Height(150).Center();
        var document = new Document("Everything")
            .Author("Ana").Language("es").Page(Page.A4.Landscape().Margins(60, 50))
            .Style(new Style().Font("Liberation Sans")).HeadingStyle(3, new Style().Color("#aa0000")).Gap(6)
            .Header("top").Footer(Text.PageNumbers("{page} of {pages}, {pager}"))
            .FirstHeader(new Panel()).FirstFooter("first")
            .Behind(new Layer(new Panel("below").Middle(), -45)).InFront(new Text("above"))
            .Add(
                new Contents(2),
                new Text("Title").Heading(1).Anchor("start"),
                new Text(
                    "plain ",
                    new Span("link").Link("https://example.com"),
                    new Span("back").LinkTo("start"),
                    new Span("2").Superscript(),
                    new Span("i").Subscript()).Justify().LineHeight(1.2f).KeepWithNext(),
                new Text("styled").Font("Liberation Serif").Size(12).Center(),
                new Panel("boxed").Background("#eeeeee").Border(1, "#333333").Round(5).Padding(4, 6).Gap(3)
                    .Height(40).Bottom().KeepTogether(),
                new Row().Fill("a").Share(2, "b").Fixed(80, new Text("c").Right()).Gap(4).KeepTogether(),
                new Table(Column.Fill(), Column.Share(2, Align.Center), Column.Fixed(90, Align.Right))
                    .Header("x", "y", "z").Row(new Cell("tall", rows: 2), new Cell("wide", columns: 2))
                    .Rows([["1", new Text("2").Left()]])
                    .HeaderStyle(style).HeaderBackground("#dddddd").Stripes("#f5f5f5").Lines(0.5f, "#999999")
                    .Grid(0.5f, "#999999").Padding(2, 3).DivideRows(),
                List.Bullets("dot", List.NumbersFrom(7, "seven")).Add("more").Gap(2),
                List.Numbers("one"),
                new Image(Png(40, 20)).Width(60).Height(60).Center(),
                new Image(Png(40, 20)).Right(),
                chart,
                Chart.Bars("a").Series("s", 1).WithoutLegend().Right(),
                Chart.Lines("a", "b").Series("s", [1m, 2m]).Legend(Side.Top),
                Chart.Areas("a", "b").Series("s", 1, 2).Legend(Side.Right),
                Chart.Pie("a", "b").Series("s", 1, 2).Legend(Side.Bottom),
                Chart.Doughnut(new List<string> { "a", "b" }).Series("s", 1, 2),
                Code.Qr("https://example.com", Correction.High).Width(60).Color("#000033").Center(),
                Code.Code128("ABC-123").Height(30).WithoutText().Right(),
                Code.Ean13("401234512345"),
                Code.Ean8("9638507"),
                Code.UpcA("03600029145"),
                new Line(1, "#000000"),
                Element.Space(20),
                Element.PageBreak,
                new Panel("placed").Width(120).Center().Ratio(3).Background("#ffffff")
                    .Shadow(6, 1, 2, "#000040", 0.3f).RightToLeft(),
                new Panel("other").Width(90).Right().LeftToRight(),
                new Row("p", "q").Line(1, "#333333"),
                new Table(Column.Fill()).Row("body").Footer("below-table"),
                new Figure("turned").Width(80).Height(30).Turn(-90).Scale(0.8f).Mirror().Shift(2, 3).Fit()
                    .Behind("back").InFront(new Layer("stamp", 15)).Center(),
                new Figure(null).Right(),
                new Wrap("t1", new Panel("t2").Padding(8)).Add("t3").Gap(4, 5).Middle().Center(),
                new Wrap("t4").Bottom().Right(),
                Image.FromSvg("<svg xmlns='http://www.w3.org/2000/svg' width='20' height='10'><path d='M0 0h20v10z'/></svg>"),
                Element.PageBreakUnless(200),
                "last")
            .Part(
                new Part("wide page").Page(new Page(500, 300)).NumberFrom(70).Header("own top").Footer(Text.PageNumbers("no. {page}"))
                    .FirstHeader("own first").FirstFooter(Text.PageNumbers("no. {page}")).Behind("own back").InFront("own front"),
                new Part().Add("receipt").Page(Page.Continuous(200).Margins(10).Landscape()));

        var pdf = converter.CreatePdf(document);

        Assert.True(pdf.Pages > 2);
        Assert.Empty(pdf.Diagnostics);
        var text = converter.ExtractText(pdf.Output);
        string[] expected =
        [
            "below", "above", "first", "link", "boxed", "tall", "seven", "Orders", "last", "placed", "below-table",
            "back", "stamp", "t1", "t4", "wide page", "own first", "own back", "own front", "no. 70", "receipt",
        ];
        Assert.All(expected, word => Assert.Contains(word, text));
        // Page 71 is the last one.
        Assert.Contains($"71 of {pdf.Pages}, {{pager}}", text);
    }

    [Fact]
    public void ATableHasARowForEachItem()
    {
        var items = new[]
        {
            (Name: "Paper", Count: 1200, Price: 4.5m, Day: new DateTime(2026, 12, 26), Note: (string?)null),
            (Name: "Ink", Count: 3, Price: 21m, Day: new DateTime(2027, 1, 5), Note: "dry"),
        };
        var table = Table.Of(items)
            .Column("Item", x => new Text(x.Name).Bold())
            .Column("Count", x => x.Count, width: 60, format: "N0", culture: American)
            .Column("Price", x => x.Price, align: Align.Right, format: "C2", culture: American)
            .Column("Day", x => x.Day, format: "yyyy/MM/dd", culture: CultureInfo.InvariantCulture)
            .Column(null, x => x.Note)
            .Row(new Cell("Total", columns: 2), "$25.50", "", "");

        var text = converter.ExtractText(converter.CreatePdf(new Document().Add(table)).Output);

        string[] expected = ["Item", "Count", "Price", "Day", "Paper", "1,200", "$4.50", "2026/12/26"];
        Assert.Equal(expected, text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).Take(8));
        Assert.Contains("dry", text);
        Assert.Contains("$25.50", text);
    }

    [Fact]
    public void TextArrivesAsItIs()
    {
        const string Special = "\"<a> & \\ 'ñ' € “x”";
        var document = new Document().Style(new Style().Font("Liberation Sans")).Add(Special, "half \ud83d pair", null, "")
            .Add(new Row("a", null), new Table(Column.Fill(), Column.Fill()).Row("b", null));
        var text = converter.ExtractText(converter.CreatePdf(document).Output);
        Assert.Contains(Special, text);
    }

    [Fact]
    public void AContinuousPageIsAsHighAsItsContent()
    {
        int Height(int lines)
        {
            var document = new Document().Page(Page.Continuous(200).Margins(10))
                .Add(Enumerable.Range(0, lines).Select(line => (Element)$"line {line}"));
            var pdf = converter.CreatePdf(document);
            Assert.Equal(1, pdf.Pages);
            var page = converter.DrawPage(pdf.Output, 1, 72);
            Assert.Equal(200, BinaryPrimitives.ReadInt32BigEndian(page.AsSpan(16)));
            return BinaryPrimitives.ReadInt32BigEndian(page.AsSpan(20));
        }
        // Each line has 11.5 points and 8 above it.
        Assert.InRange(Height(200) - Height(100), 1945, 1955);
    }

    [Fact]
    public void AnImageIsInTheFileOnce()
    {
        var file = Png(300, 300);
        int Size(params byte[][] files) =>
            converter.CreatePdf(new Document().Add(files.Select(own => new Image(own).Width(50)))).Output.Length;
        var one = Size(file);
        Assert.InRange(Size(file, file, file), one, one + 1000);
    }

    [Fact]
    public void SheetsAndSlidesOfFilesAreContent()
    {
        var rows = string.Concat(Enumerable.Range(1, 100).Select(row => $"{row},value {row}\n"));
        var table = Encoding.UTF8.GetBytes("Number,Value\n" + rows);
        PdfResult Create(params Element[] content) => converter.CreatePdf(new Document().Add(content));
        var whole = Create(new Sheet(table, format: "csv").HeaderRows(1).Center());
        Assert.InRange(whole.Pages, 2, 3);
        Assert.Equal(1, Create(new Sheet(table, format: "csv").Range("A1:B9").Width(100).Right()).Pages);

        var slides = Deck("Hello");
        Assert.Equal(1, Create(new Row().Fill(new Slide(slides, 1)).Fill(new Slide(slides, 1).Height(50).Center())).Pages);

        FoliarchErrorKind Kind(Element element) =>
            Assert.Throws<FoliarchException>(() => Create(element)).Kind;
        Assert.Equal(FoliarchErrorKind.UnknownFormat, Kind(new Sheet(table)));
        Assert.Equal(FoliarchErrorKind.UnsupportedConversion, Kind(new Sheet(slides)));
        Assert.Equal(FoliarchErrorKind.InvalidDocument, Kind(new Slide(slides, 2)));
        Assert.Equal(FoliarchErrorKind.InvalidDocument, Kind(new Sheet(table, "Other", "csv")));
        Assert.Throws<ArgumentOutOfRangeException>(() => new Slide(slides, 0));
    }

    /// <summary>A presentation in the flat form of OpenDocument with one slide.</summary>
    private static byte[] Deck(string text) => Encoding.UTF8.GetBytes($"""
        <?xml version="1.0" encoding="UTF-8"?>
        <office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
          xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
          xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
          xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
          office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation">
          <office:body><office:presentation><draw:page draw:name="one">
            <draw:frame svg:x="2cm" svg:y="2cm" svg:width="9cm" svg:height="3cm">
              <draw:text-box><text:p>{text}</text:p></draw:text-box>
            </draw:frame>
          </draw:page></office:presentation></office:body>
        </office:document>
        """);

    [Fact]
    public void WhatCannotBeLaidOutIsAnError()
    {
        FoliarchErrorKind Kind(Element element) =>
            Assert.Throws<FoliarchException>(() => converter.CreatePdf(new Document().Add(element))).Kind;
        Assert.Equal(FoliarchErrorKind.InvalidDocument, Kind(new Row().Fixed(900, "wide")));
        Assert.Equal(FoliarchErrorKind.InvalidDocument, Kind(new Table(Column.Fill()).Row("a", "b")));
        Assert.Equal(FoliarchErrorKind.InvalidDocument, Kind(new Image([1, 2, 3])));
        Assert.Equal(FoliarchErrorKind.InvalidDocument, Kind(Code.Ean13("4012345123457")));

        Assert.Throws<FormatException>(() => new Text("a").Color("red"));
        Assert.Throws<ArgumentException>(() => converter.CreatePdf(new Document().Gap(float.NaN)));

        var self = new Panel();
        self.Add(self);
        Assert.ThrowsAny<Exception>(() => converter.CreatePdf(new Document().Add(self)));
    }

    [Fact]
    public void DrawsPages()
    {
        var pdf = new Document().Page(new Page(144, 72).Margins(10)).Add("a", Element.PageBreak, "b").ToPdf();
        var page = converter.DrawPage(pdf, 2, 144);
        Assert.Equal("PNG", Encoding.ASCII.GetString(page, 1, 3));
        Assert.Equal(288, BinaryPrimitives.ReadInt32BigEndian(page.AsSpan(16)));
        Assert.Equal(144, BinaryPrimitives.ReadInt32BigEndian(page.AsSpan(20)));

        Assert.Throws<FoliarchException>(() => converter.DrawPage(pdf, 3));
        Assert.Throws<ArgumentOutOfRangeException>(() => converter.DrawPage(pdf, 0));
        Assert.Throws<FoliarchException>(() => converter.DrawPage("no pdf"u8));
    }

    [Fact]
    public async Task ThePreviewShowsTheNewDocument()
    {
        var stop = TestContext.Current.CancellationToken;
        var pages = 1;
        Document Create() => pages > 0
            ? new Document().Add(Enumerable.Repeat(Element.PageBreak, pages - 1).Prepend("a").Append("b"))
            : throw new InvalidOperationException("no data");
        using var preview = Preview.Start(Create, converter, 5180);
        using var http = new HttpClient { BaseAddress = preview.Address };
        async Task<JsonElement> State(string known) =>
            JsonDocument.Parse(await http.GetStringAsync("state" + known, stop)).RootElement;

        Assert.Contains("<main>", await http.GetStringAsync("", stop));
        var first = await State("");
        Assert.Equal(1, first.GetProperty("pages").GetInt32());
        var page = await http.GetByteArrayAsync("page.png?page=1&dpi=30", stop);
        Assert.Equal("PNG", Encoding.ASCII.GetString(page, 1, 3));
        Assert.Equal(HttpStatusCode.NotFound, (await http.GetAsync("page.png?page=2&dpi=30", stop)).StatusCode);

        // Who has seen this version waits for the next one.
        var next = State($"?id={first.GetProperty("id")}&version={first.GetProperty("version")}");
        await Task.Delay(100, stop);
        Assert.False(next.IsCompleted);
        pages = 0;
        preview.Refresh();
        var failed = await next.WaitAsync(TimeSpan.FromSeconds(10), stop);
        Assert.Contains("no data", failed.GetProperty("error").GetString());
        Assert.Equal(1, failed.GetProperty("pages").GetInt32());
        Assert.StartsWith("%PDF-", await http.GetStringAsync("document.pdf", stop));
    }

    /// <summary>A grey image whose bytes do not compress well.</summary>
    private static byte[] Png(int width, int height)
    {
        var random = new Random(1);
        using var pixels = new MemoryStream();
        using (var packed = new ZLibStream(pixels, CompressionLevel.Fastest, true))
        {
            var row = new byte[width + 1];
            for (var y = 0; y < height; y++)
            {
                random.NextBytes(row);
                row[0] = 0;
                packed.Write(row);
            }
        }
        var head = new byte[13];
        BinaryPrimitives.WriteInt32BigEndian(head, width);
        BinaryPrimitives.WriteInt32BigEndian(head.AsSpan(4), height);
        head[8] = 8;
        using var file = new MemoryStream();
        file.Write([0x89, .. "PNG\r\n\x1a\n"u8]);
        Chunk("IHDR", head);
        Chunk("IDAT", pixels.ToArray());
        Chunk("IEND", []);
        return file.ToArray();

        void Chunk(string kind, byte[] content)
        {
            byte[] all = [.. Encoding.ASCII.GetBytes(kind), .. content];
            Span<byte> number = stackalloc byte[4];
            BinaryPrimitives.WriteInt32BigEndian(number, content.Length);
            file.Write(number);
            file.Write(all);
            var check = uint.MaxValue;
            foreach (var value in all)
            {
                check ^= value;
                for (var i = 0; i < 8; i++)
                {
                    check = (check & 1) == 1 ? check >> 1 ^ 0xEDB88320 : check >> 1;
                }
            }
            BinaryPrimitives.WriteUInt32BigEndian(number, ~check);
            file.Write(number);
        }
    }
}
