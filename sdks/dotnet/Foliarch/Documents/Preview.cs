using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Reflection.Metadata;
using System.Text.Json;
using Foliarch.Documents;

[assembly: MetadataUpdateHandler(typeof(CodeUpdates))]

namespace Foliarch.Documents;

/// <summary>
/// Shows a document in the browser while you write its code. Run the program with
/// <c>dotnet watch</c>, and the pages change when you save. It is for development: it only
/// answers this computer.
/// </summary>
public sealed class Preview : IDisposable
{
    /// <summary>How long a request for news waits for them.</summary>
    private static readonly TimeSpan Patience = TimeSpan.FromSeconds(15);

    private readonly HttpListener listener;
    private readonly Func<Document> create;
    private readonly DocumentConverter converter;
    private readonly string id = Guid.NewGuid().ToString("N");
    private readonly object making = new();
    private readonly TaskCompletionSource visited = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private volatile State state = new(0, [], 0, null, 0, []);

    private Preview(Func<Document> create, DocumentConverter converter, int port)
    {
        (this.create, this.converter) = (create, converter);
        (listener, Address) = Listen(port);
        CodeUpdates.Happened += Refresh;
        Refresh();
        _ = AnswerAsync();
    }

    /// <summary>Where the browser finds it.</summary>
    public Uri Address { get; }

    /// <summary>Shows a document until the program is stopped, for example with Ctrl+C.</summary>
    /// <param name="create">
    /// Makes the document. It runs again for every change of the code, so read the data in it that
    /// should be new each time.
    /// </param>
    /// <param name="converter">Fonts and limits; by default the fonts of the system.</param>
    /// <param name="port">Port of the address. If it is taken, one of the next is used.</param>
    /// <param name="openBrowser">Whether to open the browser, unless it shows the page already.</param>
    public static void Show(
        Func<Document> create,
        DocumentConverter? converter = null,
        int port = 5120,
        bool openBrowser = true)
    {
        using var preview = Start(create, converter, port);
        Console.WriteLine($"The document is at {preview.Address} until you press Ctrl+C.");
        // A page that is open from the last run finds the new one by itself.
        if (openBrowser && !preview.visited.Task.Wait(TimeSpan.FromSeconds(2)))
        {
            preview.OpenBrowser();
        }
        using var stop = new ManualResetEventSlim();
        ConsoleCancelEventHandler onCancel = (_, e) =>
        {
            e.Cancel = true;
            stop.Set();
        };
        Console.CancelKeyPress += onCancel;
        stop.Wait();
        Console.CancelKeyPress -= onCancel;
    }

    /// <summary>Shows a document until it is disposed of, and returns at once.</summary>
    /// <param name="create">Makes the document. It runs again for every change of the code.</param>
    /// <param name="converter">Fonts and limits; by default the fonts of the system.</param>
    /// <param name="port">Port of the address. If it is taken, one of the next is used.</param>
    public static Preview Start(Func<Document> create, DocumentConverter? converter = null, int port = 5120)
    {
        ArgumentNullException.ThrowIfNull(create);
        return new Preview(create, converter ?? DocumentConverter.Shared, port);
    }

    /// <summary>
    /// Makes the document again, for example after its data changed. An error is shown on the
    /// page instead of being thrown.
    /// </summary>
    public void Refresh()
    {
        lock (making)
        {
            var old = state;
            State next;
            try
            {
                var pdf = converter.CreatePdf(create());
                next = new State(
                    old.Version + 1,
                    pdf.Output,
                    pdf.Pages,
                    null,
                    pdf.Duration.TotalMilliseconds,
                    pdf.Diagnostics);
            }
#pragma warning disable CA1031 // The code of the document can throw anything.
            catch (Exception error)
#pragma warning restore CA1031
            {
                // The last pages stay, so that the place on them is not lost.
                var text = error is FoliarchException ? error.Message : error.ToString();
                next = new State(old.Version + 1, old.Pdf, old.Pages, text, old.Milliseconds, []);
            }
            state = next;
            old.Replaced.TrySetResult();
        }
    }

    /// <summary>Stops showing it.</summary>
    public void Dispose()
    {
        CodeUpdates.Happened -= Refresh;
        listener.Close();
    }

    private static (HttpListener Listener, Uri Address) Listen(int port)
    {
        for (var next = port; ; next++)
        {
            // The listener refuses requests for any other host, also those that a web page
            // sends under a name of its own.
            var address = $"http://localhost:{next}/";
            var listener = new HttpListener();
            listener.Prefixes.Add(address);
            try
            {
                listener.Start();
                return (listener, new Uri(address));
            }
            catch (HttpListenerException) when (next < port + 20)
            {
                listener.Close();
            }
        }
    }

    private void OpenBrowser()
    {
        try
        {
            Process.Start(new ProcessStartInfo(Address.ToString()) { UseShellExecute = true })?.Dispose();
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or PlatformNotSupportedException)
        {
            // There is none, as on a server. The address is on the console.
        }
    }

    private async Task AnswerAsync()
    {
        while (true)
        {
            HttpListenerContext context;
            try
            {
                context = await listener.GetContextAsync().ConfigureAwait(false);
            }
            catch (Exception e) when (e is HttpListenerException or ObjectDisposedException)
            {
                return;
            }
            _ = Task.Run(() => AnswerAsync(context));
        }
    }

    private async Task AnswerAsync(HttpListenerContext context)
    {
        try
        {
            var (type, content) = await ContentAsync(context.Request).ConfigureAwait(false);
            var response = context.Response;
            response.StatusCode = content is null ? 404 : 200;
            response.ContentType = type;
            // Addresses of pages have their version in them, and everything else changes.
            response.Headers["Cache-Control"] = type == "image/png" ? "max-age=86400" : "no-store";
            response.Headers["X-Content-Type-Options"] = "nosniff";
            response.Close(content ?? [], false);
        }
        catch (Exception e) when (e is HttpListenerException or ObjectDisposedException or IOException)
        {
            // The browser is gone, or the preview.
        }
        catch (FoliarchException)
        {
            context.Response.StatusCode = 500;
            context.Response.Close();
        }
    }

    private async Task<(string Type, byte[]? Content)> ContentAsync(HttpListenerRequest request)
    {
        var query = request.QueryString;
        var current = state;
        switch (request.Url?.AbsolutePath)
        {
            case "/":
                return ("text/html; charset=utf-8", Html());
            case "/document.pdf" when current.Pages > 0:
                return ("application/pdf", current.Pdf);
            case "/page.png"
                when int.TryParse(query["page"], NumberStyles.None, CultureInfo.InvariantCulture, out var page)
                    && page >= 1
                    && page <= current.Pages
                    && int.TryParse(query["dpi"], NumberStyles.None, CultureInfo.InvariantCulture, out var dpi)
                    && dpi is >= 10 and <= 600:
                return ("image/png", converter.DrawPage(current.Pdf, page, dpi));
            case "/state":
                visited.TrySetResult();
                if (query["id"] == id && query["version"] == Text(current.Version))
                {
                    await Task.WhenAny(current.Replaced.Task, Task.Delay(Patience)).ConfigureAwait(false);
                }
                current = state;
                var message = new PreviewMessage(
                    id,
                    current.Version,
                    current.Pages,
                    current.Error,
                    current.Milliseconds,
                    current.Diagnostics.Select(found => found.Message).ToArray());
                return ("application/json", JsonSerializer.SerializeToUtf8Bytes(
                    message,
                    Messages.Default.PreviewMessage));
            default:
                return ("text/plain", null);
        }
    }

    private static string Text(int number) => number.ToString(CultureInfo.InvariantCulture);

    private static byte[] Html()
    {
        using var resource = typeof(Preview).Assembly.GetManifestResourceStream("preview.html")!;
        using var content = new MemoryStream();
        resource.CopyTo(content);
        return content.ToArray();
    }

    /// <summary>What it shows.</summary>
    private sealed class State(
        int version,
        byte[] pdf,
        int pages,
        string? error,
        double milliseconds,
        IReadOnlyList<Diagnostic> diagnostics)
    {
        internal int Version => version;

        internal byte[] Pdf => pdf;

        internal int Pages => pages;

        internal string? Error => error;

        internal double Milliseconds => milliseconds;

        internal IReadOnlyList<Diagnostic> Diagnostics => diagnostics;

        /// <summary>Is complete when there is a newer one.</summary>
        internal TaskCompletionSource Replaced { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
    }
}

/// <summary>What <c>dotnet watch</c> calls when it has changed the code of a running program.</summary>
internal static class CodeUpdates
{
    internal static event Action? Happened;

    internal static void UpdateApplication(Type[]? types) => Happened?.Invoke();
}
