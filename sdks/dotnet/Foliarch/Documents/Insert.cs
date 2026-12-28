namespace Foliarch.Documents;

/// <summary>
/// The cells of a sheet with their formats, charts and pictures, as Excel prints them:
/// <c>Sheet.FromFile("budget.xlsx", "2026").Range("A1:F40")</c>. They go on over the pages like a
/// <see cref="Table"/>.
/// </summary>
/// <remarks>
/// A sheet that is wider than its place gets smaller, with all of its letters. A merged cell or an
/// object keeps its rows together as long as a page has room for them. The first row of a table with
/// a header, or the rows that the sheet repeats on each printed page, are repeated here, too. Its
/// own page breaks, headers and footers do not count.
/// </remarks>
/// <param name="file">
/// Content of an Excel, OpenDocument or CSV file. It is read once, however often the same array is
/// used.
/// </param>
/// <param name="name">
/// Name of the sheet, which can be hidden. By default it is the first one that is not.
/// </param>
/// <param name="format">
/// File extension, such as <c>csv</c>. Only needed for CSV and TSV, whose content does not show what
/// it is.
/// </param>
public sealed class Sheet(byte[] file, string? name = null, string? format = null) : Element
{
    private readonly byte[] file = file ?? throw new ArgumentNullException(nameof(file));
    private string? range;
    private int? headerRows;
    private float? width;
    private string? align;

    /// <summary>
    /// Reads a file. To show several sheets of it, read its bytes once and give them to each.
    /// </summary>
    /// <param name="path">Path of an Excel, OpenDocument, CSV or TSV file.</param>
    /// <param name="name">
    /// Name of the sheet, which can be hidden. By default it is the first one that is not.
    /// </param>
    public static Sheet FromFile(string path, string? name = null) =>
        new(File.ReadAllBytes(path), name, TextFormat(path));

    /// <summary>The extension if the content cannot tell the format, as that of other files does.</summary>
    private static string? TextFormat(string path)
    {
        var extension = Path.GetExtension(path).TrimStart('.').ToLowerInvariant();
        return extension is "csv" or "tsv" ? extension : null;
    }

    /// <summary>
    /// Only these cells, such as <c>A1:F40</c> or <c>A:F</c>, or those that the name of a table or of
    /// an area stands for. Otherwise it is the area that the sheet prints, which is all of it if it
    /// says nothing else.
    /// </summary>
    public Sheet Range(string cells)
    {
        range = cells;
        return this;
    }

    /// <summary>Repeats this many of the first rows on every page. With 0 there are none.</summary>
    public Sheet HeaderRows(int count)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(count);
        headerRows = count;
        return this;
    }

    /// <summary>
    /// Width in points, which is never more than that of its place. Letters and rows get larger or
    /// smaller with it.
    /// </summary>
    public Sheet Width(float points)
    {
        width = points;
        return this;
    }

    /// <summary>In the middle.</summary>
    public Sheet Center()
    {
        align = "center";
        return this;
    }

    /// <summary>At the right.</summary>
    public Sheet Right()
    {
        align = "right";
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("sheet");
        to.Source(file, format);
        to.Member("name", name);
        to.Member("range", range);
        to.Member("header_rows", headerRows);
        to.Member("width", width);
        to.Member("align", align);
        to.End("sheet");
    }
}

/// <summary>
/// A slide of a presentation, or a page of a drawing: <c>Slide.FromFile("review.pptx", 3)</c>. It
/// keeps its proportions and stays sharp at every size.
/// </summary>
/// <param name="file">
/// Content of a PowerPoint or OpenDocument file. It is read once, however often the same array is
/// used.
/// </param>
/// <param name="number">
/// Number of the slide, from 1. Hidden slides count, and can be shown.
/// </param>
public sealed class Slide(byte[] file, int number) : Element
{
    private readonly byte[] file = file ?? throw new ArgumentNullException(nameof(file));
    private readonly int number = number > 0
        ? number
        : throw new ArgumentOutOfRangeException(nameof(number), number, "The first slide is 1.");
    private float? width;
    private float? height;
    private string? align;

    /// <summary>
    /// Reads a file. To show several slides of it, read its bytes once and give them to each.
    /// </summary>
    /// <param name="path">Path of a PowerPoint or OpenDocument file.</param>
    /// <param name="number">
    /// Number of the slide, from 1. Hidden slides count, and can be shown.
    /// </param>
    public static Slide FromFile(string path, int number) => new(File.ReadAllBytes(path), number);

    /// <summary>
    /// Width in points, instead of that of its place. With a height too, it is the largest one.
    /// </summary>
    public Slide Width(float points)
    {
        width = points;
        return this;
    }

    /// <summary>Height in points. With a width too, it is the largest one.</summary>
    public Slide Height(float points)
    {
        height = points;
        return this;
    }

    /// <summary>In the middle.</summary>
    public Slide Center()
    {
        align = "center";
        return this;
    }

    /// <summary>At the right.</summary>
    public Slide Right()
    {
        align = "right";
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("slide");
        to.Source(file, null);
        to.Member("number", (int?)number);
        to.Member("width", width);
        to.Member("height", height);
        to.Member("align", align);
        to.End("slide");
    }
}
