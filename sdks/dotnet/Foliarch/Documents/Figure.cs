namespace Foliarch.Documents;

/// <summary>
/// Content that is drawn as one piece. It can be turned, scaled, mirrored and moved, and other
/// content can be on top of it. A page never ends inside of it. It is as wide as the place where it
/// stands, or as its text if it is turned.
/// </summary>
/// <param name="content">What it shows.</param>
public sealed class Figure(Element? content) : Element
{
    private readonly List<Layer> behind = [];
    private readonly List<Layer> inFront = [];
    private float? width;
    private float? height;
    private float? turn;
    private float? scale;
    private bool mirror;
    private (float, float)? shift;
    private bool fit;
    private string? align;

    /// <summary>Width of the content in points, before it is turned and scaled.</summary>
    public Figure Width(float points)
    {
        width = points;
        return this;
    }

    /// <summary>
    /// Height of the content in points, before it is turned and scaled. What needs more is cut off,
    /// unless <see cref="Fit"/> makes it smaller.
    /// </summary>
    public Figure Height(float points)
    {
        height = points;
        return this;
    }

    /// <summary>
    /// Turns it clockwise by an angle in degrees. What is around it makes room for it.
    /// </summary>
    public Figure Turn(float degrees)
    {
        turn = degrees;
        return this;
    }

    /// <summary>Draws it larger or smaller: with 0.5 it is half as large.</summary>
    public Figure Scale(float factor)
    {
        scale = factor;
        return this;
    }

    /// <summary>Exchanges its left and right side.</summary>
    public Figure Mirror()
    {
        mirror = true;
        return this;
    }

    /// <summary>
    /// Draws it this far to the right and down in points. Nothing makes room for it there.
    /// </summary>
    public Figure Shift(float right, float down)
    {
        shift = (right, down);
        return this;
    }

    /// <summary>
    /// Makes it as much smaller as it needs to be for its place and <see cref="Height"/>. It never
    /// gets larger.
    /// </summary>
    public Figure Fit()
    {
        fit = true;
        return this;
    }

    /// <summary>Adds content behind it, as large as the figure.</summary>
    public Figure Behind(Layer layer)
    {
        behind.Add(layer);
        return this;
    }

    /// <summary>Adds content in front of it, as large as the figure, such as a stamp.</summary>
    public Figure InFront(Layer layer)
    {
        inFront.Add(layer);
        return this;
    }

    /// <summary>In the middle.</summary>
    public Figure Center()
    {
        align = "center";
        return this;
    }

    /// <summary>At the right.</summary>
    public Figure Right()
    {
        align = "right";
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("figure");
        to.Name("content");
        Panel.WriteAs(to, content);
        to.Member("width", width);
        to.Member("height", height);
        to.Member("turn", turn);
        to.Member("scale", scale);
        to.Member("mirror", mirror);
        to.Member("shift", shift);
        to.Member("fit", fit);
        to.Members("behind", behind, static (to, layer) => layer.Write(to));
        to.Members("in_front", inFront, static (to, layer) => layer.Write(to));
        to.Member("align", align);
        to.End("figure");
    }
}

/// <summary>
/// Boxes side by side that go on in another line where one is full, such as tags. Each is as wide as
/// its text, or as its <see cref="Panel.Width"/>. One with a row or table takes the whole width
/// unless it has one.
/// </summary>
public sealed class Wrap : Element
{
    private readonly List<Element?> items = [];
    private (float, float)? gap;
    private string? align;
    private string? place;

    /// <summary>These boxes.</summary>
    public Wrap(params Element?[] items) => Add(items);

    /// <summary>Adds boxes at the end.</summary>
    public Wrap Add(params Element?[] items) => Add((IEnumerable<Element?>)items);

    /// <summary>Adds boxes at the end.</summary>
    public Wrap Add(IEnumerable<Element?> items)
    {
        this.items.AddRange(items.OfType<Element>());
        return this;
    }

    /// <summary>
    /// Space in points between the boxes of a line and between the lines, 6 by default.
    /// </summary>
    public Wrap Gap(float across, float down)
    {
        gap = (across, down);
        return this;
    }

    /// <summary>Puts lower boxes in the middle of their line.</summary>
    public Wrap Middle()
    {
        place = "middle";
        return this;
    }

    /// <summary>Puts lower boxes at the lower end of their line.</summary>
    public Wrap Bottom()
    {
        place = "bottom";
        return this;
    }

    /// <summary>Puts the lines in the middle.</summary>
    public Wrap Center()
    {
        align = "center";
        return this;
    }

    /// <summary>Puts the lines at the right.</summary>
    public Wrap Right()
    {
        align = "right";
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("wrap");
        to.Members("items", items, Panel.WriteAs);
        to.Member("gap", gap);
        to.Member("align", align);
        to.Member("place", place);
        to.End("wrap");
    }
}
