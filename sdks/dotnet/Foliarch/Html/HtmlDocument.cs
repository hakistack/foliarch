using System.Text;
using Foliarch.Documents;

namespace Foliarch;

/// <summary>A document in HTML with CSS, for <see cref="DocumentConverter.CreatePdf(HtmlDocument, CancellationToken)"/>.</summary>
/// <param name="Html">The text of the document. Scripts in it never run.</param>
public sealed record HtmlDocument(string Html)
{
    /// <summary>
    /// Size and margins of the pages; by default US Letter with margins of one centimetre. A rule
    /// <c>@page</c> in a style sheet wins over them.
    /// </summary>
    public Page? Page { get; init; }

    /// <summary>
    /// Images, fonts and style sheets that the document can use. Without them it has only what it
    /// brings itself in <c>data:</c> addresses.
    /// </summary>
    public Assets? Assets { get; init; }

    /// <summary>
    /// Standards that the PDF file follows; none by default. Its title is the <c>title</c> of the
    /// document and its language the <c>lang</c> of <c>html</c>.
    /// </summary>
    public PdfStandards Standards { get; init; }

    /// <summary>
    /// When the file is made, which is only in files that follow <see cref="Standards"/>; by default
    /// the present.
    /// </summary>
    public DateTime? Now { get; init; }

    /// <summary>Reads a document that can use the files in its folder.</summary>
    /// <param name="path">Path of the file, in UTF-8.</param>
    public static HtmlDocument FromFile(string path)
    {
        var full = Path.GetFullPath(path);
        return new HtmlDocument(File.ReadAllText(full))
        {
            Assets = new Assets(Path.GetDirectoryName(full)),
        };
    }
}

/// <summary>
/// Images, fonts, style sheets and templates that a document can use by their names. Nothing is
/// ever loaded from a network.
/// </summary>
public sealed class Assets
{
    private readonly string? folder;
    private readonly List<(string Name, byte[] Content)> files = [];

    /// <summary>Allows nothing but what <see cref="Add(string, byte[])"/> adds, and a folder.</summary>
    /// <param name="folder">
    /// A folder whose files can be used, also those in folders inside of it. Names in the
    /// document are relative to it, and links that lead out of it are refused.
    /// </param>
    public Assets(string? folder = null) => this.folder = folder is null ? null : Path.GetFullPath(folder);

    /// <summary>Adds a file from memory.</summary>
    /// <param name="name">The address that the document uses, such as <c>logo.png</c>.</param>
    /// <param name="content">Content of the file.</param>
    public Assets Add(string name, byte[] content)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        ArgumentNullException.ThrowIfNull(content);
        files.Add((name, content));
        return this;
    }

    /// <summary>Adds a file with text from memory, such as a style sheet or a template.</summary>
    /// <param name="name">The address that the document uses.</param>
    /// <param name="text">Content of the file.</param>
    public Assets Add(string name, string text) => Add(name, Encoding.UTF8.GetBytes(text));

    /// <summary>What a request says about them, and their content with the text after it.</summary>
    internal static (AssetsMessage? Message, byte[] Input) Write(Assets? assets, string text)
    {
        if (assets is null)
        {
            return (null, Encoding.UTF8.GetBytes(text));
        }
        using var input = new MemoryStream();
        foreach (var (_, content) in assets.files)
        {
            input.Write(content);
        }
        input.Write(Encoding.UTF8.GetBytes(text));
        var files = assets.files.ConvertAll(file => new FileMessage(file.Name, file.Content.Length));
        return (new AssetsMessage(assets.folder, files), input.ToArray());
    }
}
