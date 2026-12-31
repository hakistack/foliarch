using System.Runtime.InteropServices;
using System.Text.Json.Serialization;
using Microsoft.Win32.SafeHandles;

namespace Foliarch;

/// <summary>The functions of <c>sdks/native</c>, which says what they expect.</summary>
internal static class Native
{
    private const string Library = "foliarch_native";

    [DllImport(Library, EntryPoint = "foliarch_engine_new")]
    internal static extern EngineHandle NewEngine(byte[] settings, nuint length, out NativeBuffer report);

    [DllImport(Library, EntryPoint = "foliarch_convert")]
    internal static extern void Convert(
        EngineHandle engine,
        byte[] request,
        nuint requestLength,
        ref byte input,
        nuint inputLength,
        out NativeBuffer output,
        out NativeBuffer report);

    [DllImport(Library, EntryPoint = "foliarch_write_document")]
    internal static extern void WriteDocument(
        EngineHandle engine,
        ref byte document,
        nuint documentLength,
        byte[] files,
        nuint filesLength,
        out NativeBuffer output,
        out NativeBuffer report);

    [DllImport(Library, EntryPoint = "foliarch_draw_page")]
    internal static extern void DrawPage(
        EngineHandle engine,
        byte[] request,
        nuint requestLength,
        ref byte pdf,
        nuint pdfLength,
        out NativeBuffer output,
        out NativeBuffer report);

    [DllImport(Library, EntryPoint = "foliarch_write_html")]
    internal static extern void WriteHtml(
        EngineHandle engine,
        StopHandle stop,
        byte[] request,
        nuint requestLength,
        byte[] html,
        nuint htmlLength,
        out NativeBuffer output,
        out NativeBuffer report);

    [DllImport(Library, EntryPoint = "foliarch_template_new")]
    internal static extern TemplateHandle NewTemplate(
        EngineHandle engine,
        byte[] request,
        nuint requestLength,
        byte[] source,
        nuint sourceLength,
        out NativeBuffer report);

    [DllImport(Library, EntryPoint = "foliarch_template_render")]
    internal static extern void RenderTemplate(
        EngineHandle engine,
        TemplateHandle template,
        StopHandle stop,
        byte[] request,
        nuint requestLength,
        byte[] data,
        nuint dataLength,
        out NativeBuffer output,
        out NativeBuffer report);

    [DllImport(Library, EntryPoint = "foliarch_template_free")]
    internal static extern void FreeTemplate(nint template);

    [DllImport(Library, EntryPoint = "foliarch_stop_new")]
    internal static extern StopHandle NewStop();

    [DllImport(Library, EntryPoint = "foliarch_stop_request")]
    internal static extern void RequestStop(StopHandle stop);

    [DllImport(Library, EntryPoint = "foliarch_stop_free")]
    internal static extern void FreeStop(nint stop);

    [DllImport(Library, EntryPoint = "foliarch_engine_free")]
    internal static extern void FreeEngine(nint engine);

    [DllImport(Library, EntryPoint = "foliarch_buffer_free")]
    internal static extern void FreeBuffer(NativeBuffer buffer);
}

/// <summary>
/// An engine. The runtime keeps it alive while a call uses it, also if another thread
/// disposes of it.
/// </summary>
internal sealed class EngineHandle() : SafeHandleZeroOrMinusOneIsInvalid(true)
{
    protected override bool ReleaseHandle()
    {
        Native.FreeEngine(handle);
        return true;
    }
}

/// <summary>A compiled template.</summary>
internal sealed class TemplateHandle() : SafeHandleZeroOrMinusOneIsInvalid(true)
{
    protected override bool ReleaseHandle()
    {
        Native.FreeTemplate(handle);
        return true;
    }
}

/// <summary>What another thread can end work with.</summary>
internal sealed class StopHandle() : SafeHandleZeroOrMinusOneIsInvalid(true)
{
    protected override bool ReleaseHandle()
    {
        Native.FreeStop(handle);
        return true;
    }
}

[StructLayout(LayoutKind.Sequential)]
internal readonly struct NativeBuffer
{
    private readonly nint data;
    private readonly nuint length;

    internal byte[] ToArray()
    {
        if (length == 0)
        {
            return [];
        }
        var bytes = new byte[checked((int)length)];
        Marshal.Copy(data, bytes, 0, bytes.Length);
        return bytes;
    }
}

internal sealed record SettingsMessage(
    bool SystemFonts,
    IReadOnlyList<string> FontDirectories,
    string? ReadingModels,
    long? MaxInputBytes,
    long? MaxExpandedBytes,
    int? MaxPages,
    long? MaxMilliseconds);

internal sealed record RequestMessage(
    string To,
    string? From,
    bool Strict,
    bool Overwrite,
    bool AcceptChanges,
    string? FileName,
    string? Folder,
    string? Assets,
    string? Standards,
    string? Title,
    string? Language,
    string Now,
    string? InputPath,
    string? OutputPath);

internal sealed record AssetsMessage(string? Folder, IReadOnlyList<FileMessage> Files);

internal sealed record FileMessage(string Name, int Length);

/// <summary>Size of a page. Without a height it is as high as its content.</summary>
internal sealed record PageSizeMessage(float Width, float? Height, float[] Margins);

internal sealed record HtmlMessage(AssetsMessage? Assets, PageSizeMessage? Page, string? Standards, string Now);

internal sealed record TemplateMessage(
    string Name,
    AssetsMessage? Assets,
    bool AllowMissing,
    bool AllowRawHtml,
    string Now);

internal sealed record FillingMessage(string To, string Now, PageSizeMessage? Page, string? Standards);

internal sealed record PageMessage(int Page, float DotsPerInch);

internal sealed record PreviewMessage(
    string Id,
    int Version,
    int Pages,
    string? Error,
    double Milliseconds,
    string[] Diagnostics);

internal sealed record ReportMessage(
    bool Ok,
    string? From,
    int? Pages,
    double Milliseconds,
    string? Error,
    string? Message,
    DiagnosticMessage[] Diagnostics,
    TemplateProblem[]? Problems,
    ReadingQuality? Reading);

internal sealed record DiagnosticMessage(string Kind, string Code, string Message, long Count);

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.SnakeCaseLower,
    DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull)]
[JsonSerializable(typeof(SettingsMessage))]
[JsonSerializable(typeof(RequestMessage))]
[JsonSerializable(typeof(HtmlMessage))]
[JsonSerializable(typeof(TemplateMessage))]
[JsonSerializable(typeof(FillingMessage))]
[JsonSerializable(typeof(PageMessage))]
[JsonSerializable(typeof(PreviewMessage))]
[JsonSerializable(typeof(ReportMessage))]
internal sealed partial class Messages : JsonSerializerContext;
