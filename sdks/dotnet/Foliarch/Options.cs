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

    /// <summary>
    /// HTML in UTF-8, for pictures and PDF files only. Tables of pictures keep their cells,
    /// words that the reader doubts are in <c>mark</c> elements, and the header and footer of
    /// each page in <c>header</c> and <c>footer</c>.
    /// </summary>
    Html,
}

/// <summary>
/// Standards that a PDF file follows. A document that cannot follow them fails with
/// <see cref="FoliarchErrorKind.Export"/> and says why; it never becomes a file that only claims to.
/// One level of PDF/A can be combined with <see cref="PdfUA1"/>.
/// </summary>
[Flags]
public enum PdfStandards
{
    /// <summary>A usual PDF file.</summary>
    None = 0,

    /// <summary>PDF/A-2b, for archives: the pages always look the same.</summary>
    PdfA2b = 1,

    /// <summary>PDF/A-2u: their text can also be found and copied.</summary>
    PdfA2u = 2,

    /// <summary>PDF/A-2a: the structure of the document is in the file, too.</summary>
    PdfA2a = 4,

    /// <summary>
    /// PDF/UA-1, so that people who cannot see the pages can read them. The document needs a title,
    /// a language, descriptions of its images, and headings that skip no level.
    /// </summary>
    PdfUA1 = 8,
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

    /// <summary>Standards that the PDF file follows; none by default.</summary>
    public PdfStandards Standards { get; init; }

    /// <summary>Title in the properties of the PDF file instead of that of the document.</summary>
    public string? Title { get; init; }

    /// <summary>
    /// Language of the text as a tag, such as <c>es-PR</c>, instead of that of the document.
    /// </summary>
    public string? Language { get; init; }

    /// <summary>
    /// Date and time for headers, conditions and slides that show the present; by default
    /// that of the conversion. Set it for the same output every time.
    /// </summary>
    public DateTime? Now { get; init; }
}
