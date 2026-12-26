namespace Foliarch.Documents;

/// <summary>Something whose text can be formatted: see <see cref="Formatting"/>.</summary>
public interface IFormatted
{
    internal Format Format { get; }
}

/// <summary>What <see cref="Formatting"/> sets.</summary>
internal sealed class Format
{
    internal string? Font;
    internal float? Size;
    internal bool Regular;
    internal bool Bold;
    internal bool Italic;
    internal bool Underline;
    internal bool Strike;
    internal Color? Color;
    internal Color? Highlight;
    internal float? LetterSpacing;

    internal bool IsEmpty =>
        Font is null && Size is null && Color is null && Highlight is null && LetterSpacing is null
        && !(Regular || Bold || Italic || Underline || Strike);

    internal void Write(DocumentWriter to)
    {
        to.Start();
        to.Member("font", Font);
        to.Member("size", Size);
        to.Member("regular", Regular);
        to.Member("bold", Bold);
        to.Member("italic", Italic);
        to.Member("underline", Underline);
        to.Member("strike", Strike);
        to.Member("color", Color);
        to.Member("highlight", Highlight);
        to.Member("letter_spacing", LetterSpacing);
        to.End();
    }
}

/// <summary>
/// Formats a <see cref="Text"/>, a <see cref="Span"/> or a <see cref="Style"/>, which is
/// changed and returned.
/// </summary>
public static class Formatting
{
    /// <summary>
    /// Family of the font, such as <c>Arial</c>. If it is not installed, a similar one is
    /// used and reported.
    /// </summary>
    public static T Font<T>(this T text, string family)
        where T : IFormatted
    {
        text.Format.Font = family;
        return text;
    }

    /// <summary>Size of the letters in points.</summary>
    public static T Size<T>(this T text, float points)
        where T : IFormatted
    {
        text.Format.Size = points;
        return text;
    }

    /// <summary>Bold.</summary>
    public static T Bold<T>(this T text)
        where T : IFormatted
    {
        text.Format.Bold = true;
        return text;
    }

    /// <summary>Italic.</summary>
    public static T Italic<T>(this T text)
        where T : IFormatted
    {
        text.Format.Italic = true;
        return text;
    }

    /// <summary>Neither bold nor italic, in a place where text would be.</summary>
    public static T Regular<T>(this T text)
        where T : IFormatted
    {
        text.Format.Regular = true;
        text.Format.Bold = false;
        text.Format.Italic = false;
        return text;
    }

    /// <summary>With a line below.</summary>
    public static T Underline<T>(this T text)
        where T : IFormatted
    {
        text.Format.Underline = true;
        return text;
    }

    /// <summary>Crossed out.</summary>
    public static T Strike<T>(this T text)
        where T : IFormatted
    {
        text.Format.Strike = true;
        return text;
    }

    /// <summary>Colour of the letters.</summary>
    public static T Color<T>(this T text, Color color)
        where T : IFormatted
    {
        text.Format.Color = color;
        return text;
    }

    /// <summary>Colour behind the letters.</summary>
    public static T Highlight<T>(this T text, Color color)
        where T : IFormatted
    {
        text.Format.Highlight = color;
        return text;
    }

    /// <summary>More space between letters in points, or less if it is negative.</summary>
    public static T LetterSpacing<T>(this T text, float points)
        where T : IFormatted
    {
        text.Format.LetterSpacing = points;
        return text;
    }
}

/// <summary>Formatting for all the text of a place.</summary>
public sealed class Style : IFormatted
{
    private readonly Format format = new();

    Format IFormatted.Format => format;

    internal Format Format => format;
}

/// <summary>A piece of a <see cref="Text"/> with formatting of its own.</summary>
public sealed class Span : IFormatted
{
    private readonly Format format = new();
    private readonly string text;
    private readonly string? field;
    private string? link;
    private string? linkTo;
    private bool isSuperscript;
    private bool isSubscript;

    /// <summary>
    /// Text. A line feed starts a new line in the same paragraph, and a tab goes to the
    /// next tab stop.
    /// </summary>
    public Span(string? text)
        : this(text, null)
    {
    }

    private Span(string? text, string? field) => (this.text, this.field) = (text ?? "", field);

    /// <summary>Number of the page where it stands.</summary>
    public static Span PageNumber() => new(null, "page_number");

    /// <summary>Number of pages of the document.</summary>
    public static Span PageCount() => new(null, "page_count");

    Format IFormatted.Format => format;

    /// <summary>Opens an address, such as <c>https://example.com</c>.</summary>
    public Span Link(string address)
    {
        link = address;
        return this;
    }

    /// <summary>Goes to the text with this <see cref="Text.Anchor"/>.</summary>
    public Span LinkTo(string anchor)
    {
        linkTo = anchor;
        return this;
    }

    /// <summary>Smaller and raised.</summary>
    public Span Superscript()
    {
        isSuperscript = true;
        return this;
    }

    /// <summary>Smaller and lowered.</summary>
    public Span Subscript()
    {
        isSubscript = true;
        return this;
    }

    /// <summary>A piece without formatting of its own.</summary>
    public static implicit operator Span(string? text) => new(text);

    internal void Write(DocumentWriter to)
    {
        to.Start();
        if (field is null)
        {
            to.Member("text", text);
        }
        to.Member("field", field);
        to.Member("style", format);
        to.Member("link", link);
        to.Member("link_to", linkTo);
        to.Member("superscript", isSuperscript);
        to.Member("subscript", isSubscript);
        to.End();
    }
}

/// <summary>
/// A paragraph: <c>new Text("Total: ").Add(new Span("$120.00").Bold()).Right()</c>.
/// </summary>
public sealed class Text : Element, IFormatted
{
    private readonly Format format = new();
    private readonly List<Span> spans = [];
    private string? align;
    private float? lineHeight;
    private bool keepWithNext;
    private int? heading;
    private string? anchor;

    /// <summary>A paragraph with these pieces.</summary>
    public Text(params Span[] spans) => this.spans.AddRange(spans);

    /// <summary>
    /// A paragraph in which <c>{page}</c> stands for the number of the page and
    /// <c>{pages}</c> for how many there are, such as <c>"Page {page} of {pages}"</c>.
    /// </summary>
    public static Text PageNumbers(string format)
    {
        ArgumentNullException.ThrowIfNull(format);
        var text = new Text();
        var rest = format.AsSpan();
        while (true)
        {
            var at = rest.IndexOf("{page");
            var after = at < 0 ? [] : rest[(at + "{page".Length)..];
            if (at < 0)
            {
                return text.Add(rest.ToString());
            }
            text.Add(rest[..at].ToString());
            var isCount = after.StartsWith("s}");
            if (!isCount && !after.StartsWith("}"))
            {
                text.Add("{page");
                rest = after;
                continue;
            }
            text.Add(isCount ? Span.PageCount() : Span.PageNumber());
            rest = after[(isCount ? 2 : 1)..];
        }
    }

    Format IFormatted.Format => format;

    /// <summary>Adds a piece at the end.</summary>
    public Text Add(Span span)
    {
        spans.Add(span);
        return this;
    }

    /// <summary>At the left, also in a column of a table that is aligned otherwise.</summary>
    public Text Left() => Aligned("left");

    /// <summary>In the middle.</summary>
    public Text Center() => Aligned("center");

    /// <summary>At the right.</summary>
    public Text Right() => Aligned("right");

    /// <summary>With lines of the same width, except the last one.</summary>
    public Text Justify() => Aligned("justify");

    /// <summary>Distance between lines, as a multiple of the usual one.</summary>
    public Text LineHeight(float multiple)
    {
        lineHeight = multiple;
        return this;
    }

    /// <summary>Never ends a page before what follows starts.</summary>
    public Text KeepWithNext()
    {
        keepWithNext = true;
        return this;
    }

    /// <summary>
    /// Makes it a heading of a level from 1 to 9. Headings are in the outline of the PDF and
    /// in <see cref="Contents"/>, and they never end a page.
    /// </summary>
    public Text Heading(int level)
    {
        heading = Math.Clamp(level, 1, 9);
        return this;
    }

    /// <summary>A name for <see cref="Span.LinkTo"/>.</summary>
    public Text Anchor(string name)
    {
        anchor = name;
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("text");
        to.Members("spans", spans, static (to, span) => span.Write(to));
        to.Member("style", format);
        to.Member("align", align);
        to.Member("line_height", lineHeight);
        to.Member("keep_with_next", keepWithNext);
        to.Member("heading", heading);
        to.Member("anchor", anchor);
        to.End("text");
    }

    private Text Aligned(string how)
    {
        align = how;
        return this;
    }
}
