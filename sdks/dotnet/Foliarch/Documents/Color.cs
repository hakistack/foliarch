using System.Globalization;

namespace Foliarch.Documents;

/// <summary>A colour. Text such as <c>"#184E8C"</c> becomes one by itself.</summary>
/// <param name="Red">Red, from 0 to 255.</param>
/// <param name="Green">Green.</param>
/// <param name="Blue">Blue.</param>
public readonly record struct Color(byte Red, byte Green, byte Blue)
{
    /// <summary>Black.</summary>
    public static Color Black => default;

    /// <summary>White.</summary>
    public static Color White => new(255, 255, 255);

    internal int Number => Red << 16 | Green << 8 | Blue;

    /// <summary>Reads six hexadecimal digits, with or without <c>#</c>.</summary>
    /// <exception cref="FormatException">It is something else.</exception>
    public static Color Parse(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var digits = text.AsSpan().TrimStart('#');
        if (digits.Length != 6
            || !int.TryParse(digits, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var number))
        {
            throw new FormatException($"\"{text}\" is no colour like \"#184E8C\"");
        }
        return new Color((byte)(number >> 16), (byte)(number >> 8), (byte)number);
    }

    /// <summary>Reads six hexadecimal digits.</summary>
    public static implicit operator Color(string text) => Parse(text);
}
