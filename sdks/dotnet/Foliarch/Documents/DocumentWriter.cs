using System.Buffers;
using System.Text.Encodings.Web;
using System.Text.Json;

namespace Foliarch.Documents;

/// <summary>
/// Writes a document in the form that <c>sdks/native/src/document.rs</c> reads. Members
/// without a value are left out.
/// </summary>
internal sealed class DocumentWriter
{
    private readonly ArrayBufferWriter<byte> buffer = new(4096);
    private readonly Utf8JsonWriter json;
    private readonly Dictionary<byte[], int> numbers = [];
    private readonly List<byte[]> files = [];

    internal DocumentWriter() => json = new Utf8JsonWriter(buffer, new JsonWriterOptions
    {
        // The result is not part of a web page.
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
    });

    /// <summary>What it wrote, and the files one after the other.</summary>
    internal (ReadOnlyMemory<byte> Document, byte[] Files) Finish()
    {
        json.Flush();
        var all = new byte[files.Sum(file => file.Length)];
        var at = 0;
        foreach (var file in files)
        {
            file.CopyTo(all, at);
            at += file.Length;
        }
        return (buffer.WrittenMemory, all);
    }

    /// <summary>The number of a file, which is the same for the same array.</summary>
    internal int File(byte[] file)
    {
        if (!numbers.TryGetValue(file, out var number))
        {
            number = files.Count;
            numbers.Add(file, number);
            files.Add(file);
        }
        return number;
    }

    internal void FileLengths()
    {
        json.WriteStartArray("files");
        files.ForEach(file => json.WriteNumberValue(file.Length));
        json.WriteEndArray();
    }

    internal void Start() => json.WriteStartObject();

    internal void End() => json.WriteEndObject();

    /// <summary>Starts an object with one member, which is an object as well.</summary>
    internal void Start(string kind)
    {
        json.WriteStartObject();
        json.WriteStartObject(kind);
    }

    /// <summary>Ends both. The name is there to be compared with the start.</summary>
    internal void End(string kind)
    {
        json.WriteEndObject();
        json.WriteEndObject();
    }

    /// <summary>A workbook or presentation.</summary>
    internal void Source(byte[] file, string? format)
    {
        json.WriteStartObject("source");
        Member("file", (int?)File(file));
        Member("format", format);
        json.WriteEndObject();
    }

    internal void Name(string name) => json.WritePropertyName(name);

    internal void Number(int value) => json.WriteNumberValue(value);

    internal void Switch(bool value) => json.WriteBooleanValue(value);

    internal void Text(string value) => json.WriteStringValue(value);

    internal void Member(string name, string? value)
    {
        if (value is not null)
        {
            json.WriteString(name, value);
        }
    }

    internal void Member(string name, bool value)
    {
        if (value)
        {
            json.WriteBoolean(name, true);
        }
    }

    internal void Member(string name, int? value)
    {
        if (value is { } number)
        {
            json.WriteNumber(name, number);
        }
    }

    internal void Member(string name, float? value)
    {
        if (value is { } number)
        {
            json.WriteNumber(name, Finite(number));
        }
    }

    internal void Member(string name, double? value)
    {
        if (value is { } number)
        {
            json.WriteNumber(name, double.IsFinite(number)
                ? number
                : throw new ArgumentException($"{number} is no end of an axis"));
        }
    }

    internal void Member(string name, Color? value) => Member(name, (int?)value?.Number);

    internal void Member(string name, (float, float)? value)
    {
        if (value is var (first, second))
        {
            json.WriteStartArray(name);
            json.WriteNumberValue(Finite(first));
            json.WriteNumberValue(Finite(second));
            json.WriteEndArray();
        }
    }

    /// <summary>A line with its width and colour.</summary>
    internal void Member(string name, (float, Color)? value)
    {
        if (value is var (width, color))
        {
            json.WriteStartObject(name);
            Member("width", (float?)width);
            Member("color", color);
            json.WriteEndObject();
        }
    }

    internal void Member(string name, Format format)
    {
        if (!format.IsEmpty)
        {
            json.WritePropertyName(name);
            format.Write(this);
        }
    }

    internal void Members<T>(string name, IEnumerable<T> values, Action<DocumentWriter, T> write)
    {
        json.WriteStartArray(name);
        foreach (var value in values)
        {
            write(this, value);
        }
        json.WriteEndArray();
    }

    /// <summary>An array of what an action writes.</summary>
    internal void List(Action write)
    {
        json.WriteStartArray();
        write();
        json.WriteEndArray();
    }

    /// <summary>A number of a chart, or nothing where there is none.</summary>
    internal void Amount(double? value)
    {
        if (value is { } number && double.IsFinite(number))
        {
            json.WriteNumberValue(number);
        }
        else
        {
            json.WriteNullValue();
        }
    }

    private static float Finite(float number) => float.IsFinite(number)
        ? number
        : throw new ArgumentException($"{number} is no length, size or angle in a document");
}
