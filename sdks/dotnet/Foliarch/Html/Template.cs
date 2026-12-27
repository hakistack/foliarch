using System.Diagnostics.CodeAnalysis;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization.Metadata;
using Foliarch.Documents;

namespace Foliarch;

/// <summary>What templates can do, and how their data are written.</summary>
public sealed record TemplateOptions
{
    /// <summary>
    /// Images, fonts, style sheets and other templates that the template can use.
    /// <see cref="TemplateLoader.FromFile"/> takes the folder of the template without this option.
    /// </summary>
    public Assets? Assets { get; init; }

    /// <summary>
    /// Size and margins of the pages of HTML; by default US Letter with margins of one
    /// centimetre. A rule <c>@page</c> in a style sheet wins over them. Word documents have their own.
    /// </summary>
    public Page? Page { get; init; }

    /// <summary>
    /// Standards that the PDF files follow; none by default. Their title is the <c>title</c> of the
    /// template and their language the <c>lang</c> of <c>html</c>. A Word document has both in its
    /// properties and styles.
    /// </summary>
    public PdfStandards Standards { get; init; }

    /// <summary>
    /// Write nothing for names that the model does not have. By default they are an error.
    /// </summary>
    public bool AllowMissing { get; init; }

    /// <summary>
    /// Let <c>sb-html</c> and <c>sb-raw</c> write values without escaping them. The model can
    /// then change the document, so turn it on only for models you trust.
    /// </summary>
    public bool AllowRawHtml { get; init; }

    /// <summary>
    /// What <c>date.now</c> gives; by default the time at which the template is filled.
    /// </summary>
    public DateTime? Now { get; init; }

    /// <summary>
    /// Names of properties in the template. By default <c>UnitPrice</c> is <c>unit_price</c>; with
    /// null it keeps its name. Keys of dictionaries always keep theirs.
    /// </summary>
    public JsonNamingPolicy? Naming { get; init; } = JsonNamingPolicy.SnakeCaseLower;
}

/// <summary>Compiles HTML and Word templates. See <see cref="DocumentConverter.Templates"/>.</summary>
public sealed class TemplateLoader
{
    private readonly DocumentConverter converter;

    internal TemplateLoader(DocumentConverter converter) => this.converter = converter;

    /// <summary>
    /// Reads and compiles a template. Keep it to fill it many times: it does not notice when the
    /// file changes.
    /// </summary>
    /// <param name="path">Path of the file: HTML in UTF-8, or a Word document (.docx or .dotx).</param>
    /// <param name="options">What the template can do.</param>
    /// <exception cref="FoliarchException">
    /// The template has mistakes; <see cref="FoliarchException.Problems"/> has their places.
    /// </exception>
    public Template FromFile(string path, TemplateOptions? options = null)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        options ??= new TemplateOptions();
        if (options.Assets is null)
        {
            options = options with { Assets = new Assets(Path.GetDirectoryName(Path.GetFullPath(path))) };
        }
        var content = File.ReadAllBytes(path);
        return converter.Compile(path, content, options);
    }

    /// <summary>Compiles a Word document (.docx or .dotx), or HTML in UTF-8.</summary>
    /// <param name="template">Content of the file.</param>
    /// <param name="options">What the template can do.</param>
    /// <exception cref="FoliarchException">
    /// The template has mistakes; <see cref="FoliarchException.Problems"/> has their places.
    /// </exception>
    public Template FromBytes(byte[] template, TemplateOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(template);
        return converter.Compile("template", template, options ?? new TemplateOptions());
    }

    /// <summary>Compiles a template that is given as text.</summary>
    /// <param name="template">The template, in HTML.</param>
    /// <param name="options">What the template can do.</param>
    /// <exception cref="FoliarchException">
    /// The template has mistakes; <see cref="FoliarchException.Problems"/> has their places.
    /// </exception>
    public Template FromString(string template, TemplateOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(template);
        return converter.Compile("template", Encoding.UTF8.GetBytes(template), options ?? new TemplateOptions());
    }
}

/// <summary>
/// A compiled template. Any number of threads can fill it at the same time. It needs its
/// <see cref="DocumentConverter"/>, but does not have to be disposed of.
/// </summary>
public sealed class Template : IDisposable
{
    private readonly DocumentConverter converter;
    private readonly TemplateHandle handle;
    private readonly TemplateOptions options;
    private readonly JsonSerializerOptions serializer;

    internal Template(DocumentConverter converter, TemplateHandle handle, TemplateOptions options)
    {
        this.converter = converter;
        this.handle = handle;
        this.options = options;
        serializer = Models.Options(options.Naming);
    }

    /// <summary>
    /// Fills the template with a model: a record, a class, an anonymous object, a dictionary, or
    /// an object of <c>System.Text.Json</c>. Dates and decimals keep what they are, and
    /// enumerations are written by their names.
    /// </summary>
    [RequiresUnreferencedCode("Without trimming only. Use the overload with JsonTypeInfo or WithJson.")]
    [RequiresDynamicCode("Not for native AOT. Use the overload with JsonTypeInfo or WithJson.")]
    public FilledTemplate WithModel<T>(T model) =>
        new(this, JsonSerializer.SerializeToUtf8Bytes(model, serializer));

    /// <summary>Fills the template with a model whose type is known when the program is built.</summary>
    /// <param name="model">The model.</param>
    /// <param name="type">
    /// Its type from a <c>JsonSerializerContext</c>. The names of <see cref="TemplateOptions.Naming"/>
    /// count, and not those of the context.
    /// </param>
    public FilledTemplate WithModel<T>(T model, JsonTypeInfo<T> type)
    {
        ArgumentNullException.ThrowIfNull(type);
        var own = Models.Options(options.Naming, type.Options);
        return new(this, JsonSerializer.SerializeToUtf8Bytes(model, (JsonTypeInfo<T>)own.GetTypeInfo(typeof(T))));
    }

    /// <summary>
    /// Fills the template with an object in JSON. In it, <c>{"$date": "2026-12-26"}</c> is a date
    /// and <c>{"$decimal": "12.50"}</c> a number that keeps all its digits.
    /// </summary>
    public FilledTemplate WithJson(string json)
    {
        ArgumentNullException.ThrowIfNull(json);
        return new(this, Encoding.UTF8.GetBytes(json));
    }

    /// <summary>Frees the template. Documents that are being made still finish.</summary>
    public void Dispose() => handle.Dispose();

    internal PdfResult RenderPdf(byte[] model, CancellationToken cancellation) =>
        converter.Fill(handle, "pdf", model, options, cancellation);

    internal byte[] RenderDocx(byte[] model) => converter.Fill(handle, "docx", model, options, default).Output;

    internal string RenderHtml(byte[] model) =>
        Encoding.UTF8.GetString(converter.Fill(handle, "html", model, options, default).Output);
}

/// <summary>A template with its data.</summary>
public sealed class FilledTemplate
{
    private readonly Template template;
    private readonly byte[] model;

    internal FilledTemplate(Template template, byte[] model)
    {
        this.template = template;
        this.model = model;
    }

    /// <summary>Makes the PDF file.</summary>
    /// <param name="cancellation">
    /// Ends the work on the pages when it is cancelled. The pages of a Word document are not
    /// interrupted once they are begun.
    /// </param>
    /// <exception cref="FoliarchException">
    /// The model does not fit the template, or the document cannot be laid out.
    /// </exception>
    /// <exception cref="OperationCanceledException">It was cancelled.</exception>
    public PdfResult RenderPdf(CancellationToken cancellation = default) => template.RenderPdf(model, cancellation);

    /// <summary>Makes the PDF file on a thread of the pool.</summary>
    /// <param name="cancellation">Ends the work on the pages when it is cancelled.</param>
    /// <exception cref="FoliarchException">
    /// The model does not fit the template, or the document cannot be laid out.
    /// </exception>
    /// <exception cref="OperationCanceledException">It was cancelled.</exception>
    public Task<PdfResult> RenderPdfAsync(CancellationToken cancellation = default) =>
        Task.Run(() => RenderPdf(cancellation), cancellation);

    /// <summary>
    /// Returns the filled Word document (.docx), to be edited or sent. Only for Word templates.
    /// </summary>
    /// <exception cref="FoliarchException">
    /// The model does not fit the template, or the template is HTML.
    /// </exception>
    public byte[] RenderDocx() => template.RenderDocx(model);

    /// <summary>Returns the HTML that would become the PDF file. Only for HTML templates.</summary>
    /// <exception cref="FoliarchException">
    /// The model does not fit the template, or the template is a Word document.
    /// </exception>
    public string RenderHtml() => template.RenderHtml(model);
}
