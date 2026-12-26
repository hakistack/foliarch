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
        byte[] images,
        nuint imagesLength,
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
    string Now,
    string? InputPath,
    string? OutputPath);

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
    DiagnosticMessage[] Diagnostics);

internal sealed record DiagnosticMessage(string Kind, string Code, string Message, long Count);

[JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.SnakeCaseLower)]
[JsonSerializable(typeof(SettingsMessage))]
[JsonSerializable(typeof(RequestMessage))]
[JsonSerializable(typeof(PageMessage))]
[JsonSerializable(typeof(PreviewMessage))]
[JsonSerializable(typeof(ReportMessage))]
internal sealed partial class Messages : JsonSerializerContext;
