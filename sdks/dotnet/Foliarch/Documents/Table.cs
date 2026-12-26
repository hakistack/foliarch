using System.Globalization;

namespace Foliarch.Documents;

/// <summary>Where the text of a <see cref="Column"/> is.</summary>
public enum Align
{
    /// <summary>At the left.</summary>
    Left,

    /// <summary>In the middle.</summary>
    Center,

    /// <summary>At the right.</summary>
    Right,
}

/// <summary>A column of a <see cref="Table"/>.</summary>
public sealed class Column
{
    private readonly string kind;
    private readonly float size;
    private readonly string? align;

    private Column(string kind, float size, Align align)
    {
        this.kind = kind;
        this.size = size;
        this.align = align switch
        {
            Align.Center => "center",
            Align.Right => "right",
            _ => null,
        };
    }

    /// <summary>Takes the same share of the free width as others.</summary>
    public static Column Fill(Align align = Align.Left) => Share(1, align);

    /// <summary>
    /// Takes a share of the free width: with 2 it is twice as wide as one with 1.
    /// </summary>
    public static Column Share(float share, Align align = Align.Left) => new("share", share, align);

    /// <summary>Has a width in points.</summary>
    public static Column Fixed(float points, Align align = Align.Left) => new("fixed", points, align);

    internal void Write(DocumentWriter to)
    {
        to.Start();
        to.Name("width");
        to.Start();
        to.Member(kind, (float?)size);
        to.End();
        to.Member("align", align);
        to.End();
    }
}

/// <summary>A cell of a <see cref="Table"/>. Text and elements become one by themselves.</summary>
/// <param name="content">
/// Its content. The background, the border and the padding of a <see cref="Panel"/> are those of
/// the whole cell, unless its corners are round.
/// </param>
/// <param name="columns">How many columns it covers.</param>
/// <param name="rows">How many rows it covers. The rows below leave it out.</param>
public sealed class Cell(Element? content, int columns = 1, int rows = 1)
{
    /// <summary>A cell with a paragraph.</summary>
    public static implicit operator Cell(string? text) => new(text);

    /// <summary>A cell with an element.</summary>
    public static implicit operator Cell(Element? content) => new(content);

    internal void Write(DocumentWriter to)
    {
        to.Start();
        to.Name("content");
        Panel.WriteAs(to, content);
        if (columns != 1 || rows != 1)
        {
            to.Member("columns", (int?)Math.Max(columns, 1));
            to.Member("rows", (int?)Math.Max(rows, 1));
        }
        to.End();
    }
}

/// <summary>
/// A table. Its header appears again on every page, also if the table is inside of something
/// else, unless it is as high as half of the page.
/// </summary>
public class Table : Element
{
    private protected readonly List<Column> columns = [];
    private protected readonly List<Cell?[]> header = [];
    private readonly List<Cell?[]> rows = [];
    private readonly List<Cell?[]> footer = [];
    private Style? headerStyle;
    private Color? headerBackground;
    private Color? stripes;
    private (float, Color)? lines;
    private (float, Color)? grid;
    private (float, float)? padding;
    private bool divideRows;

    /// <summary>A table with these columns.</summary>
    public Table(params Column[] columns) => this.columns.AddRange(columns);

    /// <summary>
    /// A table with a row for each item. Add its columns first:
    /// <c>Table.Of(lines).Column("Item", x => x.Name).Column("Price", x => x.Price, format: "C2")</c>.
    /// </summary>
    public static Table<T> Of<T>(IEnumerable<T> items) => new(items);

    /// <summary>Adds a row to the header.</summary>
    public Table Header(params Cell?[] cells)
    {
        header.Add(cells);
        return this;
    }

    /// <summary>Adds a row.</summary>
    public Table Row(params Cell?[] cells)
    {
        rows.Add(cells);
        return this;
    }

    /// <summary>Adds rows.</summary>
    public Table Rows(IEnumerable<Cell?[]> rows)
    {
        this.rows.AddRange(rows);
        return this;
    }

    /// <summary>
    /// Adds a row that is below the table on every page where it is. These rows are only at the
    /// end if they take a third of the page, or if something in the table needs their place, such
    /// as an image as high as the page. For a total that is only there, add a usual row.
    /// </summary>
    public Table Footer(params Cell?[] cells)
    {
        footer.Add(cells);
        return this;
    }

    /// <summary>Formatting of the header, which is bold by default.</summary>
    public Table HeaderStyle(Style style)
    {
        headerStyle = style;
        return this;
    }

    /// <summary>Colour behind the header.</summary>
    public Table HeaderBackground(Color color)
    {
        headerBackground = color;
        return this;
    }

    /// <summary>Colour behind every second row.</summary>
    public Table Stripes(Color color)
    {
        stripes = color;
        return this;
    }

    /// <summary>Lines below the rows, with their width in points.</summary>
    public Table Lines(float width, Color color)
    {
        lines = (width, color);
        return this;
    }

    /// <summary>Lines around all cells, with their width in points.</summary>
    public Table Grid(float width, Color color)
    {
        grid = (width, color);
        return this;
    }

    /// <summary>
    /// Space between the edges of cells and their content in points: above and below, 3 by
    /// default, and at the sides, 5 by default.
    /// </summary>
    public Table Padding(float vertical, float horizontal)
    {
        padding = (vertical, horizontal);
        return this;
    }

    /// <summary>
    /// Lets a page end inside of a row. Otherwise only rows that are higher than a page are
    /// divided.
    /// </summary>
    public Table DivideRows()
    {
        divideRows = true;
        return this;
    }

    internal override void Write(DocumentWriter to)
    {
        to.Start("table");
        to.Members("columns", columns, static (to, column) => column.Write(to));
        to.Members("header", header, Write);
        to.Members("rows", AllRows(), Write);
        to.Members("footer", footer, Write);
        if (headerStyle is not null)
        {
            to.Member("header_style", headerStyle.Format);
        }
        to.Member("header_background", headerBackground);
        to.Member("stripes", stripes);
        to.Member("lines", lines);
        to.Member("grid", grid);
        to.Member("padding", padding);
        to.Member("divide_rows", divideRows);
        to.End("table");

        static void Write(DocumentWriter to, Cell?[] row) => to.List(() =>
        {
            foreach (var cell in row)
            {
                (cell ?? Empty).Write(to);
            }
        });
    }

    private static Cell Empty { get; } = new(null);

    private protected virtual IEnumerable<Cell?[]> AllRows() => rows;
}

/// <summary>A <see cref="Table"/> with a row for each item. Make it with <see cref="Table.Of"/>.</summary>
/// <typeparam name="T">Type of the items.</typeparam>
public sealed class Table<T> : Table
{
    private readonly IEnumerable<T> items;
    private readonly List<Func<T, Cell>> values = [];

    internal Table(IEnumerable<T> items) => this.items = items;

    /// <summary>Adds a column.</summary>
    /// <param name="header">Its name in the header; none of them gives a table without one.</param>
    /// <param name="value">
    /// What it shows of an item: an element, a cell, or anything that can be written as text.
    /// </param>
    /// <param name="width">Its width in points. Without one it takes a share of the rest.</param>
    /// <param name="align">Where its text is.</param>
    /// <param name="format">How numbers and dates look, such as <c>C2</c> or <c>d</c>.</param>
    /// <param name="culture">Its signs and names; by default those of the current culture.</param>
    public Table<T> Column(
        string? header,
        Func<T, object?> value,
        float? width = null,
        Align align = Align.Left,
        string? format = null,
        CultureInfo? culture = null)
    {
        columns.Add(width is { } points
            ? Documents.Column.Fixed(points, align)
            : Documents.Column.Fill(align));
        this.header.Clear();
        names.Add(header);
        if (names.Exists(name => !string.IsNullOrEmpty(name)))
        {
            this.header.Add(names.ConvertAll(name => (Cell)name).ToArray());
        }
        values.Add(item => value(item) switch
        {
            Cell cell => cell,
            Element element => element,
            IFormattable own => own.ToString(format, culture ?? CultureInfo.CurrentCulture),
            var other => other?.ToString(),
        });
        return this;
    }

    private readonly List<string?> names = [];

    private protected override IEnumerable<Cell?[]> AllRows()
    {
        var own = items.Select(item => values.ConvertAll(value => (Cell?)value(item)).ToArray());
        return own.Concat(base.AllRows());
    }
}
