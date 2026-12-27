//! Writes `pieces.pdf`: parts with pages of their own, table footers, figures, boxes in
//! lines, shadows, SVG images and text from right to left.

use foliarch_pdf::document::{
    Cell, Column, Document, Element, Error, Figure, FontLibrary, Image, Layer, Limits, Line, List,
    Page, Panel, Part, Rgb, Row, Shadow, Span, Table, Text, Wrap,
};

const BLUE: Rgb = Rgb(30, 80, 160);
const PALE: Rgb = Rgb(230, 238, 250);
const GREY: Rgb = Rgb(120, 125, 135);

const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="60" viewBox="0 0 160 60">
  <defs>
    <linearGradient id="sky" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#1e50a0"/><stop offset="1" stop-color="#3cc8b4"/>
    </linearGradient>
    <clipPath id="round"><circle cx="30" cy="30" r="26"/></clipPath>
    <pattern id="dots" width="6" height="6" patternUnits="userSpaceOnUse">
      <circle cx="2" cy="2" r="1.2" fill="#ffffff"/>
    </pattern>
  </defs>
  <g clip-path="url(#round)">
    <rect width="60" height="60" fill="url(#sky)"/>
    <rect y="30" width="60" height="30" fill="url(#dots)" opacity="0.6"/>
  </g>
  <text x="64" y="38" font-family="Arial" font-size="22" font-weight="bold" fill="#1e50a0">Harbor</text>
</svg>"##;

fn main() -> Result<(), Error> {
    let logo = || {
        Image::new(LOGO.as_bytes().to_vec())
            .height(36.0)
            .description("Logo of the company")
    };
    let small = |text: &str| Text::new(text).size(8.0).color(GREY);
    let tag = |text: &str| {
        let label = Text::new(text).size(9.0).color(BLUE);
        Panel::new()
            .padding(3.0, 8.0)
            .round(8.0)
            .background(PALE)
            .with(label)
    };
    let card = |title: &str, value: &str| {
        Panel::new()
            .padding(12.0, 14.0)
            .round(8.0)
            .background(Rgb(255, 255, 255))
            .shadow(Shadow::new())
            .gap(2.0)
            .with(small(title))
            .with(Text::new(value).size(18.0).bold())
    };
    let paid = Text::new("PAID")
        .size(34.0)
        .bold()
        .color(Rgb(200, 40, 40))
        .center();
    let stamped = Figure::new(
        Panel::new()
            .padding(14.0, 14.0)
            .border(0.75, GREY)
            .with("Total due: $1,240.00")
            .with("Thank you for your order."),
    )
    .width(220.0)
    .in_front(Layer::new(Panel::new().middle().with(paid)).turn(-14.0));

    let table = Table::new([
        Column::fixed(40.0).right(),
        Column::fill(),
        Column::fixed(80.0).right(),
    ])
    .header(["No.", "Item", "Price"])
    .header_background(PALE)
    .rows((1..=44).map(|row| {
        [
            row.to_string(),
            format!("Article {row}"),
            format!("${row}.00"),
        ]
    }))
    .footer([
        Cell::new(small("Prices without tax. The total is at the end.")).columns(2),
        Cell::new(small("USD").right()),
    ])
    .lines(0.5, Rgb(210, 214, 220));

    let first = Document::new()
        .title("Pieces")
        .page(Page::letter())
        .header(Row::new().fill(logo()).fixed(120.0, small("Pieces of a page").right()))
        .footer(small("").span("Page ").span(Span::page_number()).center())
        .with(Text::new("Cards, tags and figures").heading(1))
        .with(
            Row::new()
                .gap(16.0)
                .fill(card("Orders", "1,284"))
                .fill(card("Income", "$84,210"))
                .fill(card("Returned", "1.8%")),
        )
        .with(Element::Space(8.0))
        .with(
            Wrap::new().items(
                ["Paper", "Ink", "Pens and pencils", "Folders", "Desk lamps", "Chairs", "Printers",
                 "Envelopes", "Staplers", "Whiteboards", "Notebooks", "Cables"]
                .map(tag),
            ),
        )
        .with(
            Row::new()
                .line(0.75, GREY)
                .fixed(24.0, Figure::new(Text::new("Sideways").bold()).turn(-90.0))
                .fill(stamped)
                .fill(
                    Figure::new(Panel::new().padding(6.0, 6.0).background(PALE).with(
                        "This text is too long for the height that it has, so all of it gets \
                         smaller until it fits into the box beside the others, and no word is lost.",
                    ))
                    .height(40.0)
                    .fit(),
                ),
        )
        .with(
            Row::new()
                .fill(Figure::new(logo()).mirror())
                .fill(Figure::new(Text::new("Half").size(24.0)).scale(0.5))
                .fill(Figure::new(Panel::new().border(0.5, GREY).with("Turned by 30")).turn(30.0)),
        )
        .with(Panel::new().width(200.0).center().ratio(4.0).middle().background(PALE)
            .with(Text::new("200 wide, 4 to 1").center()))
        .with(Element::PageBreakUnless(300.0))
        .with(Text::new("A table with a footer").heading(1))
        .with(table);

    let wide = Part::new()
        .page(Page::letter().landscape())
        .number_from(100)
        .header(Text::new("A part of its own").right())
        .with(Text::new("A wide page").heading(1))
        .with(
            Panel::new()
                .right_to_left()
                .with(Text::new("הזמנה מספר 42"))
                .with(List::numbers().item("ראשון").item("שני"))
                .with(
                    Table::new([Column::fill(), Column::fixed(90.0)])
                        .header(["פריט", "מחיר"])
                        .row(["נייר", "$4.00"])
                        .grid(0.5, GREY),
                ),
        );

    let receipt = Part::new()
        .page(Page::continuous(200.0).margins(12.0, 12.0))
        .header(Panel::new())
        .footer(small("Thank you").center())
        .with(Text::new("Receipt").bold().center())
        .with(Line::new(0.5, GREY))
        .with_all((1..=6).map(|item| {
            Row::new()
                .fill(format!("Coffee {item}"))
                .fixed(50.0, Text::new("$3.00").right())
        }));

    let fonts = FontLibrary::new(true, &[""; 0])?;
    let document = first.part(wide).part(receipt);
    let boxes = std::env::args().any(|argument| argument == "--boxes");
    let document = if boxes {
        document.show_boxes()
    } else {
        document
    };
    let pdf = document.pdf(&fonts, &Limits::default())?;
    std::fs::write("pieces.pdf", &pdf.bytes)?;
    for problem in &pdf.diagnostics {
        eprintln!("{}: {}", problem.code, problem.message);
    }
    Ok(())
}
