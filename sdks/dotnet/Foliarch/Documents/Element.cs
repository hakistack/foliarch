namespace Foliarch.Documents;

/// <summary>
/// A piece of a <see cref="Document"/>. Text becomes one by itself. The methods of all
/// elements change them and return them, so that calls can follow each other. An element can
/// be in several places. Null shows nothing, as in <c>isPaid ? new Text("Paid") : null</c>.
/// </summary>
public abstract class Element
{
    private protected Element()
    {
    }

    /// <summary>
    /// Goes on at the top of the next page. It is only allowed directly in the document, and in
    /// panels there that have no look of their own.
    /// </summary>
    public static Element PageBreak { get; } = new Break();

    /// <summary>
    /// The same, but only if less than this height in points is left on the page.
    /// </summary>
    public static Element PageBreakUnless(float points) => new Distance("page_break_unless", points);

    /// <summary>
    /// More space between what is above and below, in points. It disappears where a page ends.
    /// </summary>
    public static Element Space(float points) => new Distance("space", points);

    /// <summary>A paragraph.</summary>
    public static implicit operator Element(string? text) => new Text(text);

    /// <summary>Writes it as an object with one member, whose name is the kind.</summary>
    internal abstract void Write(DocumentWriter to);

    private sealed class Break : Element
    {
        internal override void Write(DocumentWriter to) => to.Text("page_break");
    }

    private sealed class Distance(string kind, float points) : Element
    {
        internal override void Write(DocumentWriter to)
        {
            to.Start();
            to.Member(kind, (float?)points);
            to.End();
        }
    }
}

/// <summary>
/// Content one below the other, in a box that can have a background, a border and space inside.
/// </summary>
public sealed class Panel : Element
{
    private readonly List<Element> content = [];
    private (float, float)? padding;
    private Color? background;
    private (float, Color)? border;
    private float? round;
    private float? height;
    private string? align;
    private float? gap;
    private bool keepTogether;
    private float? width;
    private string? across;
    private float? ratio;
    private ((float, float) Offset, float Blur, Color Color, float Opacity)? shadow;
    private bool? rightToLeft;

    /// <summary>A box with this content.</summary>
    public Panel(params Element?[] content) => Add(content);

    /// <summary>Adds content at the end.</summary>
    public Panel Add(params Element?[] elements) => Add((IEnumerable<Element?>)elements);

    /// <summary>Adds content at the end.</summary>
    public Panel Add(IEnumerable<Element?> elements)
    {
        content.AddRange(elements.OfType<Element>());
        return this;
    }

    /// <summary>Space between the edges and the content in points, on all sides.</summary>
    public Panel Padding(float points) => Padding(points, points);

    /// <summary>
    /// Space between the edges and the content in points: above and below, and at the sides.
    /// </summary>
    public Panel Padding(float vertical, float horizontal)
    {
        padding = (vertical, horizontal);
        return this;
    }

    /// <summary>Colour behind the content.</summary>
    public Panel Background(Color color)
    {
        background = color;
        return this;
    }

    /// <summary>Line around it, with its width in points.</summary>
    public Panel Border(float width, Color color)
    {
        border = (width, color);
        return this;
    }

    /// <summary>Round corners with a radius in points.</summary>
    public Panel Round(float radius)
    {
        round = radius;
        return this;
    }

    /// <summary>Least height in points. It gets higher with its content.</summary>
    public Panel Height(float points)
    {
        height = points;
        return this;
    }

    /// <summary>
    /// Width in points, instead of that of its place, which is also the most. In a cell or a part
    /// of a row, the box is inside of it.
    /// </summary>
    public Panel Width(float points)
    {
        width = points;
        return this;
    }

    /// <summary>Puts a box with a <see cref="Width"/> in the middle of its place.</summary>
    public Panel Center()
    {
        across = "center";
        return this;
    }

    /// <summary>Puts a box with a <see cref="Width"/> at the right of its place.</summary>
    public Panel Right()
    {
        across = "right";
        return this;
    }

    /// <summary>
    /// Gives it a least height that follows from its width: with 1 it is a square, and with 2 it
    /// is half as high as wide.
    /// </summary>
    public Panel Ratio(float widthToHeight)
    {
        ratio = widthToHeight;
        return this;
    }

    /// <summary>
    /// Shadow behind it. The box has to have a background to hide the middle of it.
    /// </summary>
    /// <param name="blur">Distance over which its edge fades away. With 0 it is sharp.</param>
    /// <param name="right">Distance to the right.</param>
    /// <param name="down">Distance down.</param>
    /// <param name="color">Its colour, by default black.</param>
    /// <param name="opacity">How dark it is, from 0 to 1.</param>
    public Panel Shadow(
        float blur = 8, float right = 0, float down = 2, Color? color = null, float opacity = 0.25f)
    {
        shadow = ((right, down), blur, color ?? Color.Black, opacity);
        return this;
    }

    /// <summary>
    /// Its text, rows, tables and lists start at the right, as in Arabic and Hebrew.
    /// </summary>
    public Panel RightToLeft()
    {
        rightToLeft = true;
        return this;
    }

    /// <summary>
    /// They start at the left, in a document that is <see cref="Document.RightToLeft"/>.
    /// </summary>
    public Panel LeftToRight()
    {
        rightToLeft = false;
        return this;
    }

    /// <summary>
    /// Puts the content in the middle of the height that <see cref="Height"/> or a higher
    /// neighbour in the same <see cref="Row"/> or row of a <see cref="Table"/> gives it.
    /// </summary>
    public Panel Middle()
    {
        align = "middle";
        return this;
    }

    /// <summary>The same at the lower end.</summary>
    public Panel Bottom()
    {
        align = "bottom";
        return this;
    }

    /// <summary>Space between its elements in points, instead of that of the document.</summary>
    public Panel Gap(float points)
    {
        gap = points;
        return this;
    }

    /// <summary>
    /// Goes to the next page as a whole if it does not fit, unless it is higher than a page.
    /// </summary>
    public Panel KeepTogether()
    {
        keepTogether = true;
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start();
        WriteAs(to, "panel", this);
        to.End();
    }

    /// <summary>Writes a member with a panel; other elements are in one of their own.</summary>
    internal static void WriteAs(DocumentWriter to, string name, Element? element)
    {
        if (element is null)
        {
            return;
        }
        to.Name(name);
        WriteAs(to, element);
    }

    internal static void WriteAs(DocumentWriter to, Element? element)
    {
        to.Start();
        if (element is not Panel panel)
        {
            Element[] single = element is null ? [] : [element];
            to.Members("content", single, static (to, element) => element.Write(to));
            to.End();
            return;
        }
        to.Members("content", panel.content, static (to, element) => element.Write(to));
        to.Member("padding", panel.padding);
        to.Member("background", panel.background);
        to.Member("border", panel.border);
        to.Member("round", panel.round);
        to.Member("height", panel.height);
        to.Member("align", panel.align);
        to.Member("gap", panel.gap);
        to.Member("keep_together", panel.keepTogether);
        to.Member("width", panel.width);
        to.Member("across", panel.across);
        to.Member("ratio", panel.ratio);
        if (panel.shadow is var (offset, blur, color, opacity))
        {
            to.Name("shadow");
            to.Start();
            to.Member("offset", ((float, float)?)offset);
            to.Member("blur", (float?)blur);
            to.Member("color", (Color?)color);
            to.Member("opacity", (float?)opacity);
            to.End();
        }
        if (panel.rightToLeft is { } isRightToLeft)
        {
            to.Name("right_to_left");
            to.Switch(isRightToLeft);
        }
        to.End();
    }
}

/// <summary>
/// Content behind or in front of that of every page, and as large as the page, such as a
/// watermark. What does not fit on the page is cut off.
/// </summary>
/// <param name="content">
/// What it shows. A <see cref="Panel"/> can put it in the middle or at the lower end of the
/// page, and its background covers the whole page.
/// </param>
/// <param name="turn">Degrees by which it is turned clockwise around the middle of the page.</param>
public sealed class Layer(Element content, float turn = 0)
{
    /// <summary>Content that is not turned.</summary>
    public static implicit operator Layer(Element content) => new(content);

    /// <summary>A paragraph that is not turned.</summary>
    public static implicit operator Layer(string text) => new(text);

    internal void Write(DocumentWriter to)
    {
        to.Start();
        to.Name("content");
        Panel.WriteAs(to, content);
        to.Member("turn", (float?)turn);
        to.End();
    }
}

/// <summary>Content side by side.</summary>
public sealed class Row : Element
{
    private readonly List<(string Kind, float Size, Element? Content)> parts = [];
    private float? gap;
    private (float, Color)? line;
    private bool keepTogether;

    /// <summary>A row of these parts, which are as wide as each other.</summary>
    public Row(params Element?[] parts)
    {
        foreach (var part in parts)
        {
            Fill(part);
        }
    }

    /// <summary>Adds a part that takes the same share of the free width as others.</summary>
    public Row Fill(Element? content) => Share(1, content);

    /// <summary>
    /// Adds a part that takes a share of the free width: with 2 it is twice as wide as one
    /// with 1.
    /// </summary>
    public Row Share(float share, Element? content)
    {
        parts.Add(("share", share, content));
        return this;
    }

    /// <summary>Adds a part of a width in points.</summary>
    public Row Fixed(float points, Element? content)
    {
        parts.Add(("fixed", points, content));
        return this;
    }

    /// <summary>Space between the parts in points, 12 by default.</summary>
    public Row Gap(float points)
    {
        gap = points;
        return this;
    }

    /// <summary>
    /// Vertical line in the middle of the space between the parts, with its width in points.
    /// </summary>
    public Row Line(float width, Color color)
    {
        line = (width, color);
        return this;
    }

    /// <summary>
    /// Goes to the next page as a whole if it does not fit, unless it is higher than a page.
    /// </summary>
    public Row KeepTogether()
    {
        keepTogether = true;
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("row");
        to.Members("parts", parts, static (to, part) => to.List(() =>
        {
            to.Start();
            to.Member(part.Kind, (float?)part.Size);
            to.End();
            Panel.WriteAs(to, part.Content);
        }));
        to.Member("gap", gap);
        to.Member("line", line);
        to.Member("keep_together", keepTogether);
        to.End("row");
    }
}

/// <summary>A list. Items can contain anything, also other lists.</summary>
public sealed class List : Element
{
    private readonly List<Element?> items = [];
    private readonly int? first;
    private float? gap;

    private List(int? first, Element?[] items)
    {
        this.first = first;
        this.items.AddRange(items);
    }

    /// <summary>With a dot before each item.</summary>
    public static List Bullets(params Element?[] items) => new(null, items);

    /// <summary>With numbers from 1.</summary>
    public static List Numbers(params Element?[] items) => new(1, items);

    /// <summary>With numbers from another one.</summary>
    public static List NumbersFrom(int first, params Element?[] items)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(first);
        return new(first, items);
    }

    /// <summary>Adds an item.</summary>
    public List Add(Element? item)
    {
        items.Add(item);
        return this;
    }

    /// <summary>Space between items in points, 3 by default.</summary>
    public List Gap(float points)
    {
        gap = points;
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("list");
        to.Members("items", items, Panel.WriteAs);
        to.Member("first", first);
        to.Member("gap", gap);
        to.End("list");
    }
}

/// <summary>
/// An image: PNG, JPEG, GIF, WebP or SVG. It keeps its proportions and is never larger than the
/// place where it stands. Without a size it gets 96 pixels per inch. An SVG image stays sharp at
/// every size. Its text becomes shapes, and it cannot open other files.
/// </summary>
/// <param name="file">
/// Content of the file. The PDF has it once, however often the same array is used.
/// </param>
public sealed class Image(byte[] file) : Element
{
    private readonly byte[] file = file ?? throw new ArgumentNullException(nameof(file));
    private string? description;
    private float? width;
    private float? height;
    private string? align;

    /// <summary>Reads an image file.</summary>
    public static Image FromFile(string path) => new(File.ReadAllBytes(path));

    /// <summary>An image from the text of an SVG file.</summary>
    public static Image FromSvg(string svg) => new(System.Text.Encoding.UTF8.GetBytes(svg));

    /// <summary>
    /// What the image shows, for people who do not see it. <see cref="PdfStandards.PdfUA1"/>
    /// needs it.
    /// </summary>
    public Image Description(string text)
    {
        description = text;
        return this;
    }

    /// <summary>
    /// Tells that the image is only decoration, which nobody misses who does not see it.
    /// </summary>
    public Image Decoration() => Description("");

    /// <summary>Width in points. With a height too, it is the largest one.</summary>
    public Image Width(float points)
    {
        width = points;
        return this;
    }

    /// <summary>Height in points. With a width too, it is the largest one.</summary>
    public Image Height(float points)
    {
        height = points;
        return this;
    }

    /// <summary>In the middle.</summary>
    public Image Center()
    {
        align = "center";
        return this;
    }

    /// <summary>At the right.</summary>
    public Image Right()
    {
        align = "right";
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("image");
        to.Member("image", (int?)to.Image(file));
        to.Member("description", description);
        to.Member("width", width);
        to.Member("height", height);
        to.Member("align", align);
        to.End("image");
    }
}

/// <summary>A horizontal line across the place where it stands.</summary>
/// <param name="width">Its width in points.</param>
/// <param name="color">Its colour.</param>
public sealed class Line(float width, Color color) : Element
{
    internal override void Write(DocumentWriter to)
    {
        to.Start();
        to.Member("line", (width, color));
        to.End();
    }
}

/// <summary>
/// A table of contents: the headings of the document with their pages, which are links.
/// </summary>
/// <param name="levels">Deepest level that it shows.</param>
public sealed class Contents(int levels = 3) : Element
{
    internal override void Write(DocumentWriter to)
    {
        to.Start("contents");
        to.Member("levels", (int?)Math.Clamp(levels, 0, 9));
        to.End("contents");
    }
}
