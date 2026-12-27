namespace Foliarch.Documents;

/// <summary>Edge of a chart where its legend is.</summary>
public enum Side
{
    /// <summary>Left.</summary>
    Left,

    /// <summary>Top.</summary>
    Top,

    /// <summary>Right.</summary>
    Right,

    /// <summary>Bottom.</summary>
    Bottom,
}

/// <summary>
/// A chart, drawn as sharp lines at any size:
/// <c>Chart.Columns("Q1", "Q2").Series("2026", 35, 39.5).Format("$0.0 M")</c>.
/// </summary>
public sealed class Chart : Element
{
    private readonly string kind;
    private readonly string[] categories;
    private readonly List<(string Name, double?[] Values)> series = [];
    private string? title;
    private string? description;
    private string? categoryTitle;
    private string? valueTitle;
    private string? legend;
    private Color[]? colors;
    private bool stacked;
    private bool labels;
    private string? format;
    private double? min;
    private double? max;
    private Style? style;
    private float? width;
    private float? height;
    private string? align;

    private Chart(string kind, IEnumerable<string> categories) =>
        (this.kind, this.categories) = (kind, categories.ToArray());

    /// <summary>Upright bars for these categories.</summary>
    public static Chart Columns(params string[] categories) => new("columns", categories);

    /// <summary>Upright bars for these categories.</summary>
    public static Chart Columns(IEnumerable<string> categories) => new("columns", categories);

    /// <summary>Bars from left to right, with the first category at the top.</summary>
    public static Chart Bars(params string[] categories) => new("bars", categories);

    /// <summary>Bars from left to right, with the first category at the top.</summary>
    public static Chart Bars(IEnumerable<string> categories) => new("bars", categories);

    /// <summary>Points joined by lines.</summary>
    public static Chart Lines(params string[] categories) => new("lines", categories);

    /// <summary>Points joined by lines.</summary>
    public static Chart Lines(IEnumerable<string> categories) => new("lines", categories);

    /// <summary>Areas below lines.</summary>
    public static Chart Areas(params string[] categories) => new("areas", categories);

    /// <summary>Areas below lines.</summary>
    public static Chart Areas(IEnumerable<string> categories) => new("areas", categories);

    /// <summary>A circle whose sectors are the categories. It shows one series.</summary>
    public static Chart Pie(params string[] categories) => new("pie", categories);

    /// <summary>A circle whose sectors are the categories. It shows one series.</summary>
    public static Chart Pie(IEnumerable<string> categories) => new("pie", categories);

    /// <summary>Like a pie with a hole. Every series is a ring.</summary>
    public static Chart Doughnut(params string[] categories) => new("doughnut", categories);

    /// <summary>Like a pie with a hole. Every series is a ring.</summary>
    public static Chart Doughnut(IEnumerable<string> categories) => new("doughnut", categories);

    /// <summary>
    /// Adds a series with one value for each category. Null leaves a gap, and so does a value
    /// that is not a number or is infinite.
    /// </summary>
    public Chart Series(string name, params double?[] values)
    {
        series.Add((name, values));
        return this;
    }

    /// <summary>Adds a series with one value for each category.</summary>
    public Chart Series(string name, IEnumerable<double> values) =>
        Series(name, values.Select(value => (double?)value).ToArray());

    /// <summary>Adds a series with one value for each category.</summary>
    public Chart Series(string name, IEnumerable<decimal> values) =>
        Series(name, values.Select(value => (double?)value).ToArray());

    /// <summary>Title above it.</summary>
    public Chart Title(string title)
    {
        this.title = title;
        return this;
    }

    /// <summary>
    /// What the chart tells, for people who do not see it. <see cref="PdfStandards.PdfUA1"/>
    /// needs it.
    /// </summary>
    public Chart Description(string text)
    {
        description = text;
        return this;
    }

    /// <summary>Title of the axis with the categories.</summary>
    public Chart CategoryTitle(string title)
    {
        categoryTitle = title;
        return this;
    }

    /// <summary>Title of the axis with the values.</summary>
    public Chart ValueTitle(string title)
    {
        valueTitle = title;
        return this;
    }

    /// <summary>
    /// Where the legend is. By default it is at the bottom if there are several series or
    /// sectors.
    /// </summary>
    public Chart Legend(Side side)
    {
        legend = side switch
        {
            Side.Left => "left",
            Side.Top => "top",
            Side.Right => "right",
            _ => "bottom",
        };
        return this;
    }

    /// <summary>Leaves out the legend.</summary>
    public Chart WithoutLegend()
    {
        legend = "none";
        return this;
    }

    /// <summary>
    /// Colours of the series, or of the sectors of a pie. They start again after the last one.
    /// </summary>
    public Chart Colors(params Color[] colors)
    {
        this.colors = colors;
        return this;
    }

    /// <summary>Puts the series on top of each other instead of side by side.</summary>
    public Chart Stacked()
    {
        stacked = true;
        return this;
    }

    /// <summary>
    /// Writes the values at the bars and points, and the shares in the sectors of a pie.
    /// </summary>
    public Chart Labels()
    {
        labels = true;
        return this;
    }

    /// <summary>
    /// How numbers look, as a code of Excel such as <c>$#,##0.00</c> or <c>0%</c>. Unlike in
    /// Excel, letters stand for themselves and not for parts of a date: <c>0.0 M</c>.
    /// </summary>
    public Chart Format(string code)
    {
        format = code;
        return this;
    }

    /// <summary>Lowest value on the axis.</summary>
    public Chart Min(double value)
    {
        min = value;
        return this;
    }

    /// <summary>Highest value on the axis.</summary>
    public Chart Max(double value)
    {
        max = value;
        return this;
    }

    /// <summary>Formatting of all its text.</summary>
    public Chart Style(Style style)
    {
        this.style = style;
        return this;
    }

    /// <summary>Width in points, instead of all the room there is.</summary>
    public Chart Width(float points)
    {
        width = points;
        return this;
    }

    /// <summary>Height in points, 200 by default.</summary>
    public Chart Height(float points)
    {
        height = points;
        return this;
    }

    /// <summary>In the middle.</summary>
    public Chart Center()
    {
        align = "center";
        return this;
    }

    /// <summary>At the right.</summary>
    public Chart Right()
    {
        align = "right";
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("chart");
        to.Member("kind", kind);
        to.Members("categories", categories, static (to, name) => to.Text(name));
        to.Members("series", series, static (to, own) =>
        {
            to.Start();
            to.Member("name", own.Name);
            to.Members("values", own.Values, static (to, value) => to.Amount(value));
            to.End();
        });
        to.Member("title", title);
        to.Member("description", description);
        to.Member("category_title", categoryTitle);
        to.Member("value_title", valueTitle);
        to.Member("legend", legend);
        if (colors is not null)
        {
            to.Members("colors", colors, static (to, color) => to.Number(color.Number));
        }
        to.Member("stacked", stacked);
        to.Member("labels", labels);
        to.Member("format", format);
        to.Member("min", min);
        to.Member("max", max);
        if (style is not null)
        {
            to.Member("style", style.Format);
        }
        to.Member("width", width);
        to.Member("height", height);
        to.Member("align", align);
        to.End("chart");
    }
}
