using System.Collections.Concurrent;
using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.Json.Serialization.Metadata;

namespace Foliarch;

/// <summary>Writes models as the engine reads them, with dates and decimals that keep their type.</summary>
internal static class Models
{
    // Making options is slow, because they keep what they learn about types.
    private static readonly ConcurrentDictionary<(JsonNamingPolicy, JsonSerializerOptions?), JsonSerializerOptions> Known = new();
    private static readonly JsonNamingPolicy Unchanged = new UnchangedNames();

    /// <summary>Options for reflection.</summary>
    [UnconditionalSuppressMessage("Trimming", "IL2026", Justification = "Only WithModel<T>(T) serializes with them, and says so.")]
    [UnconditionalSuppressMessage("AOT", "IL3050", Justification = "Only WithModel<T>(T) serializes with them, and says so.")]
    internal static JsonSerializerOptions Options(JsonNamingPolicy? naming) =>
        Known.GetOrAdd((naming ?? Unchanged, null), static key =>
        {
            var options = new JsonSerializerOptions();
            if (JsonSerializer.IsReflectionEnabledByDefault)
            {
                options.TypeInfoResolver = new DefaultJsonTypeInfoResolver();
                options.Converters.Add(new JsonStringEnumConverter());
            }
            return Complete(options, key.Item1);
        });

    /// <summary>Options with the types of a context.</summary>
    internal static JsonSerializerOptions Options(JsonNamingPolicy? naming, JsonSerializerOptions types) =>
        Known.GetOrAdd((naming ?? Unchanged, types), static key =>
            Complete(new JsonSerializerOptions(key.Item2!), key.Item1));

    private static JsonSerializerOptions Complete(JsonSerializerOptions options, JsonNamingPolicy naming)
    {
        options.PropertyNamingPolicy = naming;
        options.Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping;
        options.Converters.Add(new Tagged<decimal>("$decimal", value => value.ToString(CultureInfo.InvariantCulture)));
        options.Converters.Add(new Tagged<DateTime>("$date", value => value.ToString("s", CultureInfo.InvariantCulture)));
        options.Converters.Add(new Tagged<DateTimeOffset>("$date", value => value.ToString("s", CultureInfo.InvariantCulture)));
        options.Converters.Add(new Tagged<DateOnly>("$date", value => value.ToString("o", CultureInfo.InvariantCulture)));
        // A time has no type of its own there; its day does not show.
        options.Converters.Add(new Tagged<TimeOnly>("$date", value =>
            "2000-01-01T" + value.ToString("HH:mm:ss", CultureInfo.InvariantCulture)));
        return options;
    }

    private sealed class UnchangedNames : JsonNamingPolicy
    {
        public override string ConvertName(string name) => name;
    }

    /// <summary>Writes a value as an object with one member that tells its type.</summary>
    private sealed class Tagged<T>(string tag, Func<T, string> text) : JsonConverter<T>
    {
        public override T Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options) =>
            throw new NotSupportedException();

        public override void Write(Utf8JsonWriter writer, T value, JsonSerializerOptions options)
        {
            writer.WriteStartObject();
            writer.WriteString(tag, text(value));
            writer.WriteEndObject();
        }

        // Keys of dictionaries are names, and not values.
        public override void WriteAsPropertyName(Utf8JsonWriter writer, T value, JsonSerializerOptions options) =>
            writer.WritePropertyName(text(value));
    }
}
