namespace Foliarch.Documents;

/// <summary>How much of a QR code can be dirty or covered while it is still read.</summary>
public enum Correction
{
    /// <summary>About 7 percent.</summary>
    Low,

    /// <summary>About 15 percent, the usual one.</summary>
    Medium,

    /// <summary>About 25 percent.</summary>
    Quartile,

    /// <summary>About 30 percent, which leaves room for a logo.</summary>
    High,
}

/// <summary>
/// A QR code or barcode, drawn as sharp lines at any size. Its size includes the empty edge
/// that readers need. On a dark background put it into a white <see cref="Panel"/>.
/// </summary>
public sealed class Code : Element
{
    private readonly string kind;
    private readonly string content;
    private readonly string? correction;
    private float? width;
    private float? height;
    private Color? color;
    private bool withoutText;
    private string? align;

    private Code(string kind, string content, string? correction = null)
    {
        ArgumentNullException.ThrowIfNull(content);
        (this.kind, this.content, this.correction) = (kind, content, correction);
    }

    /// <summary>A QR code with any text or address, 72 points wide.</summary>
    /// <param name="content">What it says.</param>
    /// <param name="correction">
    /// How much damage it survives. More makes the squares smaller; it is higher anyway if that
    /// costs no room.
    /// </param>
    public static Code Qr(string content, Correction correction = Correction.Medium) =>
        new("qr", content, correction switch
        {
            Correction.Low => "low",
            Correction.Quartile => "quartile",
            Correction.High => "high",
            _ => "medium",
        });

    /// <summary>
    /// Code 128, for numbers of parcels, documents and stock. It takes letters without accents,
    /// digits and signs.
    /// </summary>
    public static Code Code128(string content) => new("code_128", content);

    /// <summary>EAN-13, for goods in shops: 12 digits, or 13 with the check digit.</summary>
    public static Code Ean13(string digits) => new("ean_13", digits);

    /// <summary>EAN-8, for small goods: 7 digits, or 8 with the check digit.</summary>
    public static Code Ean8(string digits) => new("ean_8", digits);

    /// <summary>
    /// UPC-A, for goods in North America: 11 digits, or 12 with the check digit.
    /// </summary>
    public static Code UpcA(string digits) => new("upc_a", digits);

    /// <summary>Width in points. It gets narrower if there is less room.</summary>
    public Code Width(float points)
    {
        width = points;
        return this;
    }

    /// <summary>
    /// Height in points, 50 by default for bars and the text below them. QR codes are square.
    /// </summary>
    public Code Height(float points)
    {
        height = points;
        return this;
    }

    /// <summary>Colour of the bars or squares. Readers need a dark one.</summary>
    public Code Color(Color color)
    {
        this.color = color;
        return this;
    }

    /// <summary>Leaves out the text below bars.</summary>
    public Code WithoutText()
    {
        withoutText = true;
        return this;
    }

    /// <summary>In the middle.</summary>
    public Code Center()
    {
        align = "center";
        return this;
    }

    /// <summary>At the right.</summary>
    public Code Right()
    {
        align = "right";
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("code");
        to.Member("kind", kind);
        to.Member("content", content);
        to.Member("correction", correction);
        to.Member("width", width);
        to.Member("height", height);
        to.Member("color", color);
        to.Member("without_text", withoutText);
        to.Member("align", align);
        to.End("code");
    }
}
