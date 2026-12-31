namespace Foliarch;

/// <summary>A converted document.</summary>
/// <param name="Output">Content of the new file.</param>
/// <param name="Report">What the conversion did.</param>
public sealed record ConversionResult(byte[] Output, ConversionReport Report);

/// <summary>What a conversion did.</summary>
/// <param name="From">Format of the document, as a file extension.</param>
/// <param name="To">Output format.</param>
/// <param name="Pages">Number of pages; null for text.</param>
/// <param name="Duration">Time taken, without reading or writing files.</param>
/// <param name="Diagnostics">Known differences between the document and the output.</param>
public sealed record ConversionReport(
    string From,
    OutputFormat To,
    int? Pages,
    TimeSpan Duration,
    IReadOnlyList<Diagnostic> Diagnostics)
{
    /// <summary>How well the text of pictures was read; null if there was none to read.</summary>
    public ReadingQuality? Reading { get; init; }
}

/// <summary>How well the text of pictures was read.</summary>
/// <param name="Words">Number of words that were read.</param>
/// <param name="ExpectedErrors">
/// How many of them are probably wrong. This was measured on print; of handwriting, more are.
/// </param>
public sealed record ReadingQuality(int Words, double ExpectedErrors);

/// <summary>A PDF file of a <see cref="Documents.Document"/>, an <see cref="HtmlDocument"/> or a <see cref="Template"/>.</summary>
/// <param name="Output">Content of the file.</param>
/// <param name="Pages">Number of pages.</param>
/// <param name="Duration">Time taken.</param>
/// <param name="Diagnostics">
/// What looks different from what was asked for, such as text in another font.
/// </param>
public sealed record PdfResult(
    byte[] Output,
    int Pages,
    TimeSpan Duration,
    IReadOnlyList<Diagnostic> Diagnostics)
{
    /// <summary>
    /// Writes the file, and replaces one that is there. An old file stays whole if this fails.
    /// </summary>
    public void Save(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        OutputFile.Write(path, Output);
    }
}

/// <summary>What is wrong in a template, or why a model does not fit it.</summary>
/// <param name="File">
/// The template, which can be one that another includes; empty for a problem of the whole model.
/// </param>
/// <param name="Line">Line, from 1.</param>
/// <param name="Column">Character in the line, from 1.</param>
/// <param name="Code">Stable identifier, such as <c>SBR2001</c> or <c>template.include</c>.</param>
/// <param name="Message">Explanation in English.</param>
public sealed record TemplateProblem(string File, int Line, int Column, string Code, string Message);

/// <summary>A way in which the output differs from the document.</summary>
/// <param name="Kind">What it does to the output.</param>
/// <param name="Code">Stable identifier, such as <c>font.substitution</c>.</param>
/// <param name="Message">Explanation in English.</param>
/// <param name="Count">How often it occurred.</param>
public sealed record Diagnostic(DiagnosticKind Kind, string Code, string Message, long Count);

/// <summary>What a difference does to the output.</summary>
public enum DiagnosticKind
{
    /// <summary>Something else.</summary>
    Other,

    /// <summary>Content is missing.</summary>
    Unsupported,

    /// <summary>Content is there, but looks different.</summary>
    Approximated,

    /// <summary>A font is not installed, and another one was used.</summary>
    FontSubstitution,

    /// <summary>The document is damaged and was read as far as possible.</summary>
    Malformed,
}

/// <summary>Why a document could not be converted.</summary>
public enum FoliarchErrorKind
{
    /// <summary>An error in Foliarch.</summary>
    Internal,

    /// <summary>A setting or an option has a wrong value.</summary>
    InvalidArgument,

    /// <summary>A file could not be read or written, or the output exists already.</summary>
    InputOutput,

    /// <summary>The content is of no known format.</summary>
    UnknownFormat,

    /// <summary>The format is known, but cannot be converted.</summary>
    UnsupportedConversion,

    /// <summary>The document is encrypted.</summary>
    Encrypted,

    /// <summary>The document is damaged.</summary>
    InvalidDocument,

    /// <summary>The document exceeds a limit of <see cref="ConverterSettings"/>.</summary>
    LimitExceeded,

    /// <summary>There is no font that can be used.</summary>
    NoFont,

    /// <summary>The text of a picture could not be read.</summary>
    Recognition,

    /// <summary>The output could not be written.</summary>
    Export,

    /// <summary>
    /// A template has mistakes, or its model does not fit it. See
    /// <see cref="FoliarchException.Problems"/>.
    /// </summary>
    Template,

    /// <summary><see cref="ConversionOptions.Strict"/> is on, and the output would differ.</summary>
    Strict,
}

/// <summary>A document could not be converted.</summary>
public sealed class FoliarchException : Exception
{
    internal FoliarchException(FoliarchErrorKind kind, string message, IReadOnlyList<Diagnostic> diagnostics, IReadOnlyList<TemplateProblem> problems)
        : base(message)
    {
        Problems = problems;
        Kind = kind;
        Diagnostics = diagnostics;
    }

    /// <summary>Why.</summary>
    public FoliarchErrorKind Kind { get; }

    /// <summary>With <see cref="FoliarchErrorKind.Strict"/>, how the output would differ.</summary>
    public IReadOnlyList<Diagnostic> Diagnostics { get; }

    /// <summary>With <see cref="FoliarchErrorKind.Template"/>, what is wrong and where.</summary>
    public IReadOnlyList<TemplateProblem> Problems { get; }
}
