namespace Foliarch.Documents;

/// <summary>Size and margins of the pages, in points, of which an inch has 72.</summary>
/// <param name="Width">Width.</param>
/// <param name="Height">Height.</param>
public sealed record Page(float Width, float Height)
{
    private (float Vertical, float Horizontal) margins = (54, 54);
    private bool isContinuous;

    /// <summary>US Letter: 8.5 by 11 inches.</summary>
    public static Page Letter { get; } = new(612, 792);

    /// <summary>A4: 210 by 297 millimetres.</summary>
    public static Page A4 { get; } = new(595.3f, 841.9f);

    /// <summary>
    /// One page of this width that is as high as its content, such as a receipt. After 200
    /// inches, the most that PDF viewers show, the content goes on on another page.
    /// </summary>
    public static Page Continuous(float width) => new(width, 14400) { isContinuous = true };

    /// <summary>
    /// The same page with width and height exchanged, unless it is a <see cref="Continuous"/> one.
    /// </summary>
    public Page Landscape() => isContinuous ? this : this with { Width = Height, Height = Width };

    /// <summary>The same page with these margins on all sides, instead of 54 points.</summary>
    public Page Margins(float points) => Margins(points, points);

    /// <summary>
    /// The same page with these margins above and below, and at the sides. The header and the
    /// footer are in the outer half of the first, and move the content if they need more.
    /// </summary>
    public Page Margins(float vertical, float horizontal) => this with { margins = (vertical, horizontal) };

    internal PageSizeMessage Message => new(
        Finite(Width),
        isContinuous ? null : Finite(Height),
        [Finite(margins.Vertical), Finite(margins.Horizontal)]);

    private static float Finite(float length) => float.IsFinite(length)
        ? length
        : throw new ArgumentException($"{length} is no length");

    internal void Write(DocumentWriter to)
    {
        to.Start();
        to.Member("width", (float?)Width);
        to.Member("height", isContinuous ? null : (float?)Height);
        to.Member("margins", margins);
        to.End();
    }
}

/// <summary>What a <see cref="Document"/> and its <see cref="Part"/>s have in common.</summary>
/// <typeparam name="TSelf">Which of them it is.</typeparam>
public abstract class Pages<TSelf>
    where TSelf : Pages<TSelf>
{
    private readonly List<Element> content = [];
    private Page? page;
    private Element? header;
    private Element? footer;
    private Element? firstHeader;
    private Element? firstFooter;
    private Layer? behind;
    private Layer? inFront;

    private protected Pages()
    {
    }

    private TSelf Self => (TSelf)this;

    /// <summary>Size and margins of the pages.</summary>
    public TSelf Page(Page page)
    {
        this.page = page;
        return Self;
    }

    /// <summary>Content at the top of every page.</summary>
    public TSelf Header(Element content)
    {
        header = content;
        return Self;
    }

    /// <summary>Content at the bottom of every page.</summary>
    public TSelf Footer(Element content)
    {
        footer = content;
        return Self;
    }

    /// <summary>
    /// Content at the top of the first page instead of <see cref="Header"/>. With
    /// <c>new Panel()</c> it has none.
    /// </summary>
    public TSelf FirstHeader(Element content)
    {
        firstHeader = content;
        return Self;
    }

    /// <summary>Content at the bottom of the first page instead of <see cref="Footer"/>.</summary>
    public TSelf FirstFooter(Element content)
    {
        firstFooter = content;
        return Self;
    }

    /// <summary>
    /// Content behind that of every page, such as a watermark or a letterhead.
    /// </summary>
    public TSelf Behind(Layer layer)
    {
        behind = layer;
        return Self;
    }

    /// <summary>Content in front of that of every page, such as a stamp.</summary>
    public TSelf InFront(Layer layer)
    {
        inFront = layer;
        return Self;
    }

    /// <summary>Adds content at the end.</summary>
    public TSelf Add(params Element?[] elements) => Add((IEnumerable<Element?>)elements);

    /// <summary>Adds content at the end.</summary>
    public TSelf Add(IEnumerable<Element?> elements)
    {
        content.AddRange(elements.OfType<Element>());
        return Self;
    }

    private protected void WritePages(DocumentWriter to)
    {
        if (page is not null)
        {
            to.Name("page");
            page.Write(to);
        }
        Panel.WriteAs(to, "header", header);
        Panel.WriteAs(to, "footer", footer);
        Panel.WriteAs(to, "first_header", firstHeader);
        Panel.WriteAs(to, "first_footer", firstFooter);
        WriteLayer("behind", behind);
        WriteLayer("in_front", inFront);
        to.Members("content", content, static (to, element) => element.Write(to));

        void WriteLayer(string name, Layer? layer)
        {
            if (layer is not null)
            {
                to.Name(name);
                layer.Write(to);
            }
        }
    }
}

/// <summary>
/// Pages of a <see cref="Document"/> with a size, margins, header or footer of their own. What a
/// part leaves out is as in the document.
/// </summary>
public sealed class Part : Pages<Part>
{
    private int? firstNumber;

    /// <summary>A part with this content.</summary>
    public Part(params Element?[] content) => Add(content);

    /// <summary>Number of its first page. Otherwise the numbers go on.</summary>
    public Part NumberFrom(int first)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(first);
        firstNumber = first;
        return this;
    }

    internal void Write(DocumentWriter to)
    {
        to.Start();
        WritePages(to);
        to.Member("first_number", firstNumber);
        to.End();
    }
}

/// <summary>
/// A document described in code, which becomes a PDF file:
/// <c>new Document("Invoice 42").Add(new Text("Invoice 42").Heading(1)).Save("invoice.pdf")</c>.
/// It starts on US Letter, in Arial with 10 points. All lengths are in points.
/// </summary>
/// <param name="title">Title in the properties of the PDF.</param>
public sealed class Document(string? title = null) : Pages<Document>
{
    private readonly SortedDictionary<int, Style> headings = [];
    private string? author;
    private string? language;
    private PdfStandards standards;
    private DateTime? made;
    private Style? style;
    private readonly List<Part> parts = [];
    private float? gap;
    private bool rightToLeft;
    private bool showBoxes;

    /// <summary>Author in the properties of the PDF.</summary>
    public Document Author(string author)
    {
        this.author = author;
        return this;
    }

    /// <summary>Language of the text as a tag, such as <c>es</c> or <c>en-US</c>.</summary>
    public Document Language(string tag)
    {
        language = tag;
        return this;
    }

    /// <summary>
    /// Standards that the PDF file follows, such as
    /// <c>PdfStandards.PdfA2a | PdfStandards.PdfUA1</c>.
    /// </summary>
    /// <param name="standards">The standards.</param>
    /// <param name="now">
    /// When the file is made; by default the present. Formulas in a <see cref="Sheet"/> take it as
    /// well.
    /// </param>
    public Document Standards(PdfStandards standards, DateTime? now = null)
    {
        (this.standards, made) = (standards, now);
        return this;
    }

    /// <summary>
    /// Formatting of all text that sets nothing else. What it leaves out stays as it is.
    /// </summary>
    public Document Style(Style style)
    {
        this.style = style;
        return this;
    }

    /// <summary>
    /// Formatting of the headings of a level from 1 to 4. Deeper ones look like those of level
    /// 4. What it leaves out stays as it is.
    /// </summary>
    public Document HeadingStyle(int level, Style style)
    {
        headings[Math.Clamp(level, 1, 4)] = style;
        return this;
    }

    /// <summary>
    /// Space between elements in points, 8 by default. Headings have twice as much above.
    /// </summary>
    public Document Gap(float points)
    {
        gap = points;
        return this;
    }

    /// <summary>
    /// Text, rows, tables and lists start at the right, as in Arabic and Hebrew. Letters of
    /// other scripts still go from left to right.
    /// </summary>
    public Document RightToLeft()
    {
        rightToLeft = true;
        return this;
    }

    /// <summary>
    /// Draws a thin line around every box, part of a row and cell, to find out why something is
    /// where it is.
    /// </summary>
    public Document ShowBoxes()
    {
        showBoxes = true;
        return this;
    }

    /// <summary>Adds pages that start after those of the document and of the parts before.</summary>
    public Document Part(params Part[] parts)
    {
        this.parts.AddRange(parts);
        return this;
    }

    /// <summary>
    /// Makes the PDF file with the fonts of the system. For other fonts and limits, and for what
    /// looks different from what was asked for, see
    /// <see cref="DocumentConverter.CreatePdf(Document)"/>.
    /// </summary>
    /// <exception cref="FoliarchException">
    /// The document cannot be laid out, for example because content has no room.
    /// </exception>
    public byte[] ToPdf() => DocumentConverter.Shared.CreatePdf(this).Output;

    /// <summary>
    /// Writes the PDF file with the fonts of the system, and replaces one that is there.
    /// </summary>
    /// <exception cref="FoliarchException">
    /// The document cannot be laid out, for example because content has no room.
    /// </exception>
    public void Save(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        File.WriteAllBytes(path, ToPdf());
    }

    internal (ReadOnlyMemory<byte> Document, byte[] Files) Write()
    {
        var to = new DocumentWriter();
        to.Start();
        to.Member("title", title);
        to.Member("author", author);
        to.Member("language", language);
        if (standards != PdfStandards.None)
        {
            to.Member("standards", DocumentConverter.Names(standards));
        }
        to.Member("now", DocumentConverter.Moment(made));
        if (style is not null)
        {
            to.Member("style", style.Format);
        }
        to.Members("headings", Enumerable.Range(1, headings.Keys.LastOrDefault()), (to, level) =>
        {
            headings.GetValueOrDefault(level, new Style()).Format.Write(to);
        });
        to.Member("gap", gap);
        to.Member("right_to_left", rightToLeft);
        to.Member("show_boxes", showBoxes);
        WritePages(to);
        to.Members("parts", parts, static (to, part) => part.Write(to));
        // They are known after all elements.
        to.FileLengths();
        to.End();
        return to.Finish();
    }
}
