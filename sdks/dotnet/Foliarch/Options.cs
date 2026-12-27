namespace Foliarch;

/// <summary>Fonts and limits of a <see cref="DocumentConverter"/>.</summary>
public sealed record ConverterSettings
{
    /// <summary>
    /// Whether to use the fonts of the system. Turn it off and name directories for the
    /// same result on every machine.
    /// </summary>
    public bool UseSystemFonts { get; init; } = true;

    /// <summary>Directories with more fonts, which are searched recursively.</summary>
    public IReadOnlyList<string> FontDirectories { get; init; } = [];

    /// <summary>
    /// Directory with the models that read text in pictures and scanned pages. Without it,
    /// that text stays unread, which is reported.
    /// </summary>
    public string? ReadingModels { get; init; }

    /// <summary>Largest input, 256 MiB by default.</summary>
    public long? MaxInputBytes { get; init; }

    /// <summary>Most bytes that a document may have when it is unpacked, 1 GiB by default.</summary>
    public long? MaxExpandedBytes { get; init; }

    /// <summary>Most pages, 20,000 by default.</summary>
    public int? MaxPages { get; init; }

    /// <summary>
    /// Most time to lay out pages; no limit by default. Reading the document and writing
    /// the PDF do not count.
    /// </summary>
    public TimeSpan? MaxLayoutTime { get; init; }
}

/// <summary>What a document can be converted to.</summary>
public enum OutputFormat
{
    /// <summary>PDF.</summary>
    Pdf,

    /// <summary>Plain text in UTF-8.</summary>
    Text,
}

/// <summary>What to convert to, and how.</summary>
public sealed record ConversionOptions
{
    /// <summary>
    /// Output format. By default PDF; <see cref="DocumentConverter.ConvertFile"/> looks at
    /// the name of the output.
    /// </summary>
    public OutputFormat? To { get; init; }

    /// <summary>
    /// File extension of the input, such as <c>csv</c>. Only needed for CSV and TSV in
    /// memory, whose content does not show what it is.
    /// </summary>
    public string? From { get; init; }

    /// <summary>Fail if the output would differ from the document in any known way.</summary>
    public bool Strict { get; init; }

    /// <summary>
    /// Whether <see cref="DocumentConverter.ConvertFile"/> may replace an existing file.
    /// </summary>
    public bool Overwrite { get; init; }

    /// <summary>
    /// Apply tracked changes instead of showing them. Text always has them applied.
    /// </summary>
    public bool AcceptChanges { get; init; }

    /// <summary>
    /// Name of the document, which headers of workbooks can show.
    /// <see cref="DocumentConverter.ConvertFile"/> knows it.
    /// </summary>
    public string? FileName { get; init; }

    /// <summary>
    /// Folder of the document with a separator at the end, which headers of workbooks can
    /// ask for. It is left out and reported unless you set it.
    /// </summary>
    public string? Folder { get; init; }

    /// <summary>
    /// Folder with the images, fonts and style sheets that an HTML document can use. Without it
    /// the document has only what it brings itself, and what is missing is reported.
    /// </summary>
    public string? Assets { get; init; }

    /// <summary>
    /// Date and time for headers, conditions and slides that show the present; by default
    /// that of the conversion. Set it for the same output every time.
    /// </summary>
    public DateTime? Now { get; init; }
}
