//! An invoice: `cargo run -p oficrab-pdf --example invoice -- invoice.pdf`

use oficrab_pdf::document::{
    Cell, Column, Document, FontLibrary, Limits, Line, Panel, Rgb, Row, Span, Style, Table, Text,
};

const BLUE: Rgb = Rgb(24, 78, 140);
const GREY: Rgb = Rgb(110, 118, 130);

struct Item {
    name: &'static str,
    count: u32,
    cents: u64,
}

fn money(cents: u64) -> String {
    let mut out = format!(".{:02}", cents % 100);
    let mut whole = cents / 100;
    while whole >= 1000 {
        out = format!(",{:03}{out}", whole % 1000);
        whole /= 1000;
    }
    format!("${whole}{out}")
}

fn invoice(items: &[Item]) -> Document {
    let total: u64 = items.iter().map(|i| u64::from(i.count) * i.cents).sum();
    let tax = total * 115 / 1000;
    let small = |text: &str| Text::new(text).size(9.0).color(GREY);
    let sum = |name: &str, cents: u64| [Text::new(name), Text::new(money(cents))];

    let head = Row::new()
        .fill(
            Panel::new()
                .gap(2.0)
                .with(Text::new("Factura 2026-0042").size(22.0).bold().color(BLUE))
                .with(small("26 de diciembre de 2026")),
        )
        .fixed(
            180.0,
            Panel::new()
                .gap(2.0)
                .with(Text::new("Empresa de ejemplo").bold().right())
                .with(small("Calle Ejemplo 1, San Juan, PR").right()),
        );
    let client = Panel::new()
        .background(Rgb(240, 244, 249))
        .padding(8.0, 10.0)
        .gap(2.0)
        .with(small("Cliente"))
        .with(Text::new("Cliente de ejemplo, S. A.").bold())
        .with("Avenida Prueba 200, Ponce, PR");
    let rows = items.iter().enumerate().map(|(i, item)| {
        [
            (i + 1).to_string(),
            item.name.to_owned(),
            item.count.to_string(),
            money(item.cents),
            money(u64::from(item.count) * item.cents),
        ]
    });
    let lines = Table::new([
        Column::fixed(26.0),
        Column::fill(),
        Column::fixed(44.0).right(),
        Column::fixed(74.0).right(),
        Column::fixed(84.0).right(),
    ])
    .header(["#", "Descripción", "Cant.", "Precio", "Importe"])
    .header_style(Style::new().bold().color(Rgb(255, 255, 255)))
    .header_background(BLUE)
    .stripes(Rgb(246, 248, 251))
    .lines(0.5, Rgb(222, 228, 236))
    .rows(rows);
    let sums = Table::new([Column::fill().right(), Column::fixed(84.0).right()])
        .row(sum("Subtotal", total))
        .row(sum("IVU 11.5%", tax))
        .row(sum("Total", total + tax).map(|text| Cell::new(text.bold().size(13.0).color(BLUE))));

    Document::new()
        .title("Factura 2026-0042")
        .language("es")
        .style(Style::new().font("Carlito").size(10.5))
        .gap(12.0)
        .footer(
            small("Página ")
                .span(Span::page_number())
                .span(" de ")
                .span(Span::page_count())
                .center(),
        )
        .with(head)
        .with(client)
        .with(lines)
        .with(Panel::new().keep_together().with(sums))
        .with(Line::new(0.5, GREY))
        .with(
            Text::new("Pague en ")
                .span(
                    Span::new("example.com/pagos")
                        .link("https://example.com/pagos")
                        .color(BLUE),
                )
                .span(" antes del 25 de enero de 2027."),
        )
}

/// The invoice with this many items.
fn sample(count: usize) -> Document {
    let names = [
        "Instalación de equipo",
        "Licencia anual",
        "Soporte técnico, por hora",
        "Configuración del servidor",
    ];
    let items = (0..count).map(|i| Item {
        name: names[i % names.len()],
        count: i as u32 % 7 + 1,
        cents: 1999 + i as u64 * 3571 % 90_000,
    });
    invoice(&items.collect::<Vec<_>>())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or("invoice.pdf".into());
    let count = args.next().map_or(Ok(12), |count| count.parse())?;
    let fonts = FontLibrary::new(true, &[""; 0])?;
    let (pdf, diagnostics) = sample(count).pdf(&fonts, &Limits::default())?;
    std::fs::write(path, pdf)?;
    for problem in &diagnostics {
        eprintln!("{}: {}", problem.code, problem.message);
    }
    Ok(())
}
