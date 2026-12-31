using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;

namespace Foliarch;

/// <summary>
/// Converts documents to PDF and text. Create one and keep it: it lists the fonts on the
/// first conversion and then shares them. Any number of threads can use it at once.
/// </summary>
public sealed class DocumentConverter : IDisposable
{
    private static readonly Lazy<DocumentConverter> LazyShared = new(() => new());

    private readonly EngineHandle engine;

    /// <summary>
    /// HTML and Word templates, which become PDF files with the fonts and limits of this converter.
    /// <code>
    /// var invoice = converter.Templates.FromFile("templates/invoice.html");
    /// invoice.WithModel(order).RenderPdf().Save("invoice.pdf");
    /// </code>
    /// </summary>
    public TemplateLoader Templates { get; }

    /// <summary>Creates a converter.</summary>
    /// <param name="settings">Fonts and limits; by default the fonts of the system.</param>
    /// <exception cref="PlatformNotSupportedException">
    /// The package has no native library for this system and processor.
    /// </exception>
    public DocumentConverter(ConverterSettings? settings = null)
    {
        Templates = new TemplateLoader(this);
        settings ??= new ConverterSettings();
        var request = JsonSerializer.SerializeToUtf8Bytes(
            new SettingsMessage(
                settings.UseSystemFonts,
                settings.FontDirectories,
                settings.ReadingModels,
                settings.MaxInputBytes,
                settings.MaxExpandedBytes,
                settings.MaxPages,
                (long?)settings.MaxLayoutTime?.TotalMilliseconds),
            Messages.Default.SettingsMessage);
        NativeBuffer report;
        try
        {
            engine = Native.NewEngine(request, (nuint)request.Length, out report);
        }
        catch (Exception e) when (e is DllNotFoundException or BadImageFormatException)
        {
            throw new PlatformNotSupportedException(
                $"Foliarch has no native library for {RuntimeInformation.RuntimeIdentifier}. "
                    + "The package has those for win-x64 and linux-x64.",
                e);
        }
        if (engine.IsInvalid)
        {
            throw Failure(ReadReport(report));
        }
        Native.FreeBuffer(report);
    }

    /// <summary>The one that <see cref="Documents.Document.ToPdf"/> uses.</summary>
    internal static DocumentConverter Shared => LazyShared.Value;

    /// <summary>Converts a document in memory.</summary>
    /// <param name="document">Content of the file.</param>
    /// <param name="options">What to convert to, and how; by default to PDF.</param>
    /// <exception cref="FoliarchException">The document cannot be converted.</exception>
    public ConversionResult Convert(ReadOnlySpan<byte> document, ConversionOptions? options = null)
    {
        options ??= new ConversionOptions();
        var (output, report) = Run(document, options, options.To ?? OutputFormat.Pdf, null, null);
        return new ConversionResult(output, report);
    }

    /// <summary>Returns the text of a document.</summary>
    /// <param name="document">Content of the file.</param>
    /// <param name="options">How to read it. <see cref="ConversionOptions.To"/> does not count.</param>
    /// <exception cref="FoliarchException">The document cannot be read.</exception>
    public string ExtractText(ReadOnlySpan<byte> document, ConversionOptions? options = null)
    {
        options ??= new ConversionOptions();
        var (output, _) = Run(document, options, OutputFormat.Text, null, null);
        return Encoding.UTF8.GetString(output);
    }

    /// <summary>
    /// Converts a file. The output appears only when it is complete, so a conversion that
    /// fails leaves an existing file as it was.
    /// </summary>
    /// <param name="input">Path of the document.</param>
    /// <param name="output">Path of the new file.</param>
    /// <param name="options">
    /// How to convert it. Without <see cref="ConversionOptions.To"/>, a name that ends in
    /// <c>.txt</c> gets text, one that ends in <c>.html</c> HTML and any other a PDF.
    /// </param>
    /// <exception cref="FoliarchException">
    /// The document cannot be converted, or the output exists and
    /// <see cref="ConversionOptions.Overwrite"/> is off.
    /// </exception>
    public ConversionReport ConvertFile(string input, string output, ConversionOptions? options = null)
    {
        ArgumentException.ThrowIfNullOrEmpty(input);
        ArgumentException.ThrowIfNullOrEmpty(output);
        options ??= new ConversionOptions();
        var to = options.To ?? Path.GetExtension(output).ToLowerInvariant() switch
        {
            ".txt" => OutputFormat.Text,
            ".html" or ".htm" => OutputFormat.Html,
            _ => OutputFormat.Pdf,
        };
        return Run([], options, to, input, output).Report;
    }

    /// <summary>
    /// Makes a PDF file of a document that is described in code, with the fonts and limits of
    /// this converter.
    /// </summary>
    /// <param name="document">The document.</param>
    /// <exception cref="FoliarchException">
    /// The document cannot be laid out, for example because content has no room.
    /// </exception>
    public PdfResult CreatePdf(Documents.Document document)
    {
        ArgumentNullException.ThrowIfNull(document);
        var (content, files) = document.Write();
        Native.WriteDocument(
            engine,
            ref MemoryMarshal.GetReference(content.Span),
            (nuint)content.Length,
            files,
            (nuint)files.Length,
            out var output,
            out var found);
        return Pdf(Read(output, found));
    }

    /// <summary>Makes a PDF file of HTML with CSS, without a browser.</summary>
    /// <param name="document">The document.</param>
    /// <param name="cancellation">Ends the work when it is cancelled.</param>
    /// <exception cref="FoliarchException">The document exceeds a limit.</exception>
    /// <exception cref="OperationCanceledException">It was cancelled.</exception>
    public PdfResult CreatePdf(HtmlDocument document, CancellationToken cancellation = default)
    {
        ArgumentNullException.ThrowIfNull(document);
        var (assets, input) = Assets.Write(document.Assets, Encoding.UTF8.GetBytes(document.Html));
        var request = JsonSerializer.SerializeToUtf8Bytes(
            new HtmlMessage(assets, document.Page?.Message, Names(document.Standards), Moment(document.Now)),
            Messages.Default.HtmlMessage);
        return Pdf(Stoppable(cancellation, stop =>
        {
            Native.WriteHtml(
                engine, stop, request, (nuint)request.Length, input, (nuint)input.Length, out var output, out var found);
            return (output, found);
        }));
    }

    /// <summary>
    /// Makes a PDF file of HTML with CSS on a thread of the pool, without a browser.
    /// </summary>
    /// <param name="document">The document.</param>
    /// <param name="cancellation">Ends the work when it is cancelled.</param>
    /// <exception cref="FoliarchException">The document exceeds a limit.</exception>
    /// <exception cref="OperationCanceledException">It was cancelled.</exception>
    public Task<PdfResult> CreatePdfAsync(HtmlDocument document, CancellationToken cancellation = default) =>
        Task.Run(() => CreatePdf(document, cancellation), cancellation);

    internal Template Compile(string name, byte[] template, TemplateOptions options)
    {
        var (assets, input) = Assets.Write(options.Assets, template);
        var request = JsonSerializer.SerializeToUtf8Bytes(
            new TemplateMessage(name, assets, options.AllowMissing, options.AllowRawHtml, Moment(options.Now)),
            Messages.Default.TemplateMessage);
        var handle = Native.NewTemplate(
            engine, request, (nuint)request.Length, input, (nuint)input.Length, out var found);
        var report = ReadReport(found);
        return report.Ok ? new Template(this, handle, options) : throw Failure(report);
    }

    internal PdfResult Fill(
        TemplateHandle template,
        string to,
        byte[] model,
        TemplateOptions options,
        CancellationToken cancellation)
    {
        var request = JsonSerializer.SerializeToUtf8Bytes(
            new FillingMessage(to, Moment(options.Now), options.Page?.Message, Names(options.Standards)),
            Messages.Default.FillingMessage);
        return Pdf(Stoppable(cancellation, stop =>
        {
            Native.RenderTemplate(
                engine,
                template,
                stop,
                request,
                (nuint)request.Length,
                model,
                (nuint)model.Length,
                out var output,
                out var found);
            return (output, found);
        }));
    }

    /// <summary>Makes a call that ends when a token is cancelled.</summary>
    private static (byte[] Output, ReportMessage Report) Stoppable(
        CancellationToken cancellation,
        Func<StopHandle, (NativeBuffer Output, NativeBuffer Report)> call)
    {
        cancellation.ThrowIfCancellationRequested();
        using var stop = Native.NewStop();
        using var registration = cancellation.Register(static stop => Native.RequestStop((StopHandle)stop!), stop);
        var (output, found) = call(stop);
        try
        {
            return Read(output, found);
        }
        catch (OperationCanceledException)
        {
            throw new OperationCanceledException(cancellation);
        }
    }

    private static PdfResult Pdf((byte[] Output, ReportMessage Report) done) => new(
        done.Output,
        done.Report.Pages ?? 0,
        TimeSpan.FromMilliseconds(done.Report.Milliseconds),
        Diagnostics(done.Report));

    /// <summary>The standards as the engine reads them.</summary>
    internal static string? Names(PdfStandards standards)
    {
        (PdfStandards, string)[] known =
        [
            (PdfStandards.PdfA2b, "a-2b"),
            (PdfStandards.PdfA2u, "a-2u"),
            (PdfStandards.PdfA2a, "a-2a"),
            (PdfStandards.PdfUA1, "ua-1"),
        ];
        var names = known.Where(own => standards.HasFlag(own.Item1)).Select(own => own.Item2);
        return standards == PdfStandards.None ? null : string.Join(',', names);
    }

    internal static string Moment(DateTime? now) => (now ?? DateTime.Now)
        .ToString("yyyy-MM-dd'T'HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture);

    /// <summary>Draws a page of a PDF file as a PNG image.</summary>
    /// <param name="pdf">Content of the PDF file.</param>
    /// <param name="page">The page, from 1.</param>
    /// <param name="dotsPerInch">
    /// Its resolution. A page of more than 100 million pixels gets a lower one.
    /// </param>
    /// <exception cref="FoliarchException">
    /// It is no PDF file, it is encrypted, or it has no such page.
    /// </exception>
    public byte[] DrawPage(ReadOnlySpan<byte> pdf, int page = 1, float dotsPerInch = 150)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(page);
        var request = JsonSerializer.SerializeToUtf8Bytes(
            new PageMessage(page - 1, dotsPerInch),
            Messages.Default.PageMessage);
        Native.DrawPage(
            engine,
            request,
            (nuint)request.Length,
            ref MemoryMarshal.GetReference(pdf),
            (nuint)pdf.Length,
            out var output,
            out var found);
        return Read(output, found).Output;
    }

    /// <summary>Frees the fonts and models. Conversions that are running still finish.</summary>
    public void Dispose() => engine.Dispose();

    private (byte[] Output, ConversionReport Report) Run(
        ReadOnlySpan<byte> document,
        ConversionOptions options,
        OutputFormat to,
        string? input,
        string? output)
    {
        var request = JsonSerializer.SerializeToUtf8Bytes(
            new RequestMessage(
                to switch { OutputFormat.Text => "txt", OutputFormat.Html => "html", _ => "pdf" },
                options.From?.TrimStart('.'),
                options.Strict,
                options.Overwrite,
                options.AcceptChanges,
                options.FileName,
                options.Folder,
                options.Assets,
                Names(options.Standards),
                options.Title,
                options.Language,
                Moment(options.Now),
                input,
                output),
            Messages.Default.RequestMessage);
        Native.Convert(
            engine,
            request,
            (nuint)request.Length,
            ref MemoryMarshal.GetReference(document),
            (nuint)document.Length,
            out var content,
            out var found);
        var (bytes, report) = Read(content, found);
        return (bytes, new ConversionReport(
            report.From!,
            to,
            report.Pages,
            TimeSpan.FromMilliseconds(report.Milliseconds),
            Diagnostics(report))
        {
            Reading = report.Reading,
        });
    }

    /// <summary>Takes over what a call returned, and throws if it failed.</summary>
    private static (byte[] Output, ReportMessage Report) Read(NativeBuffer content, NativeBuffer found)
    {
        byte[] bytes;
        ReportMessage report;
        try
        {
            bytes = content.ToArray();
        }
        finally
        {
            Native.FreeBuffer(content);
            report = ReadReport(found);
        }
        if (!report.Ok)
        {
            throw report.Error == "cancelled"
                ? new OperationCanceledException(report.Message)
                : Failure(report);
        }
        return (bytes, report);
    }

    private static ReportMessage ReadReport(NativeBuffer buffer)
    {
        try
        {
            return JsonSerializer.Deserialize(buffer.ToArray(), Messages.Default.ReportMessage)!;
        }
        finally
        {
            Native.FreeBuffer(buffer);
        }
    }

    private static FoliarchException Failure(ReportMessage report)
    {
        var kind = report.Error switch
        {
            "invalid-argument" => FoliarchErrorKind.InvalidArgument,
            "io" => FoliarchErrorKind.InputOutput,
            "unknown-format" => FoliarchErrorKind.UnknownFormat,
            "unsupported-conversion" => FoliarchErrorKind.UnsupportedConversion,
            "encrypted" => FoliarchErrorKind.Encrypted,
            "invalid-document" => FoliarchErrorKind.InvalidDocument,
            "limit-exceeded" => FoliarchErrorKind.LimitExceeded,
            "no-font" => FoliarchErrorKind.NoFont,
            "recognition" => FoliarchErrorKind.Recognition,
            "export" => FoliarchErrorKind.Export,
            "template" => FoliarchErrorKind.Template,
            "strict" => FoliarchErrorKind.Strict,
            _ => FoliarchErrorKind.Internal,
        };
        return new FoliarchException(kind, report.Message ?? "unknown error", Diagnostics(report), report.Problems ?? []);
    }

    private static Diagnostic[] Diagnostics(ReportMessage report) =>
        Array.ConvertAll(report.Diagnostics, found => new Diagnostic(
            found.Kind switch
            {
                "unsupported" => DiagnosticKind.Unsupported,
                "approximated" => DiagnosticKind.Approximated,
                "font-substitution" => DiagnosticKind.FontSubstitution,
                "malformed" => DiagnosticKind.Malformed,
                _ => DiagnosticKind.Other,
            },
            found.Code,
            found.Message,
            found.Count));
}
