namespace Foliarch.Documents;

/// <summary>Size and margins of the pages, in points, of which an inch has 72.</summary>
/// <param name="Width">Width.</param>
/// <param name="Height">Height.</param>
public sealed record Page(float Width, float Height)
{
    private (float Vertical, float Horizontal) margins = (54, 54);

    /// <summary>US Letter: 8.5 by 11 inches.</summary>
    public static Page Letter { get; } = new(612, 792);

    /// <summary>A4: 210 by 297 millimetres.</summary>
    public static Page A4 { get; } = new(595.3f, 841.9f);

    /// <summary>The same page with width and height exchanged.</summary>
    public Page Landscape() => this with { Width = Height, Height = Width };

    /// <summary>The same page with these margins on all sides, instead of 54 points.</summary>
    public Page Margins(float points) => Margins(points, points);

    /// <summary>
    /// The same page with these margins above and below, and at the sides. The header and the
    /// footer are in the outer half of the first, and move the content if they need more.
    /// </summary>
    public Page Margins(float vertical, float horizontal) => this with { margins = (vertical, horizontal) };

    internal void Write(DocumentWriter to)
    {
        to.Start();
        to.Member("width", (float?)Width);
        to.Member("height", (float?)Height);
        to.Member("margins", margins);
        to.End();
    }
}

/// <summary>
/// A document described in code, which becomes a PDF file:
/// <c>new Document("Invoice 42").Add(new Text("Invoice 42").Heading(1)).Save("invoice.pdf")</c>.
/// It starts on US Letter, in Arial with 10 points. All lengths are in points.
/// </summary>
/// <param name="title">Title in the properties of the PDF.</param>
public sealed class Document(string? title = null)
{
    private readonly List<Element> content = [];
    private readonly SortedDictionary<int, Style> headings = [];
    private string? author;
    private string? language;
    private Page? page;
    private Style? style;
    private float? gap;
    private Element? header;
    private Element? footer;
    private Element? firstHeader;
    private Element? firstFooter;
    private Layer? behind;
    private Layer? inFront;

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

    /// <summary>Size and margins of the pages.</summary>
    public Document Page(Page page)
    {
        this.page = page;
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

    /// <summary>Content at the top of every page.</summary>
    public Document Header(Element content)
    {
        header = content;
        return this;
    }

    /// <summary>Content at the bottom of every page.</summary>
    public Document Footer(Element content)
    {
        footer = content;
        return this;
    }

    /// <summary>
    /// Content at the top of the first page instead of <see cref="Header"/>. With
    /// <c>new Panel()</c> it has none.
    /// </summary>
    public Document FirstHeader(Element content)
    {
        firstHeader = content;
        return this;
    }

    /// <summary>Content at the bottom of the first page instead of <see cref="Footer"/>.</summary>
    public Document FirstFooter(Element content)
    {
        firstFooter = content;
        return this;
    }

    /// <summary>
    /// Content behind that of every page, such as a watermark or a letterhead.
    /// </summary>
    public Document Behind(Layer layer)
    {
        behind = layer;
        return this;
    }

    /// <summary>Content in front of that of every page, such as a stamp.</summary>
    public Document InFront(Layer layer)
    {
        inFront = layer;
        return this;
    }

    /// <summary>Adds content at the end.</summary>
    public Document Add(params Element?[] elements) => Add((IEnumerable<Element?>)elements);

    /// <summary>Adds content at the end.</summary>
    public Document Add(IEnumerable<Element?> elements)
    {
        content.AddRange(elements.OfType<Element>());
        return this;
    }

    /// <summary>
    /// Makes the PDF file with the fonts of the system. For other fonts and limits, and for what
    /// looks different from what was asked for, see
    /// <see cref="DocumentConverter.CreatePdf"/>.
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

    internal (ReadOnlyMemory<byte> Document, byte[] Images) Write()
    {
        var to = new DocumentWriter();
        to.Start();
        to.Member("title", title);
        to.Member("author", author);
        to.Member("language", language);
        if (page is not null)
        {
            to.Name("page");
            page.Write(to);
        }
        if (style is not null)
        {
            to.Member("style", style.Format);
        }
        to.Members("headings", Enumerable.Range(1, headings.Keys.LastOrDefault()), (to, level) =>
        {
            headings.GetValueOrDefault(level, new Style()).Format.Write(to);
        });
        to.Member("gap", gap);
        Panel.WriteAs(to, "header", header);
        Panel.WriteAs(to, "footer", footer);
        Panel.WriteAs(to, "first_header", firstHeader);
        Panel.WriteAs(to, "first_footer", firstFooter);
        WriteLayer("behind", behind);
        WriteLayer("in_front", inFront);
        to.Members("content", content, static (to, element) => element.Write(to));
        // They are known after all elements.
        to.ImageLengths();
        to.End();
        return to.Finish();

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
